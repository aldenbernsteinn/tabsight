use crate::error::AppError;
use crate::model_manager::DownloadProgress;
use crate::srt;
use crate::transcriber::{self, TranscriberWorker, TranscriptionProgress, TranscriptResult};
use crate::{audio, AppState};
use parakeet_rs::TimestampMode;
use std::path::PathBuf;
use tauri::ipc::Channel;
use tauri::State;
use uuid::Uuid;

#[tauri::command]
pub async fn check_model_status(state: State<'_, AppState>) -> Result<bool, AppError> {
    Ok(state.model_manager.is_ready())
}

#[tauri::command]
pub async fn download_model(
    state: State<'_, AppState>,
    progress: Channel<DownloadProgress>,
) -> Result<(), AppError> {
    state.model_manager.download(progress).await
}

#[tauri::command]
pub async fn check_ffmpeg() -> Result<bool, AppError> {
    Ok(audio::find_ffmpeg().is_ok())
}

#[tauri::command]
pub async fn transcribe_file(
    path: String,
    timestamp_mode: String,
    progress: Channel<TranscriptionProgress>,
    state: State<'_, AppState>,
) -> Result<TranscriptResult, AppError> {
    let input_path = PathBuf::from(&path);
    let mode = match timestamp_mode.as_str() {
        "sentences" => TimestampMode::Sentences,
        "tokens" => TimestampMode::Tokens,
        _ => TimestampMode::Words,
    };

    // Extract audio
    let _ = progress.send(TranscriptionProgress {
        stage: "extracting_audio".into(),
        chunk_index: 0,
        total_chunks: 0,
        percent: 0.0,
        partial_text: String::new(),
    });

    let temp_dir = state.temp_dir.clone();
    std::fs::create_dir_all(&temp_dir)?;
    let wav_path = temp_dir.join(format!("{}.wav", Uuid::new_v4()));

    // Run ffmpeg in a blocking task
    let input_clone = input_path.clone();
    let wav_clone = wav_path.clone();
    tokio::task::spawn_blocking(move || audio::extract_audio(&input_clone, &wav_clone))
        .await
        .map_err(|e| AppError::Other(format!("Task join error: {e}")))??;

    // Ensure worker is ready
    {
        let mut worker_guard = state.worker.lock().map_err(|e| {
            AppError::TranscriptionError(format!("Lock error: {e}"))
        })?;

        if worker_guard.is_none() {
            let model_dir = state.model_manager.model_dir().to_path_buf();
            let w = TranscriberWorker::spawn(model_dir)?;
            *worker_guard = Some(w);
        }
    }

    // Transcribe
    let worker_guard = state.worker.lock().map_err(|e| {
        AppError::TranscriptionError(format!("Lock error: {e}"))
    })?;
    let worker = worker_guard.as_ref().ok_or(AppError::ModelNotLoaded)?;

    let wav_for_transcribe = wav_path.clone();
    let result = transcriber::transcribe_wav(worker, &wav_for_transcribe, mode, &progress)?;

    // Cleanup temp WAV
    let _ = std::fs::remove_file(&wav_path);

    Ok(result)
}

#[tauri::command]
pub fn export_srt(segments: Vec<crate::transcriber::TimedSegment>) -> String {
    srt::to_srt(&segments)
}

/// Extract frames using content accumulation tracking.
/// Captures the "peak" frame — maximum content before removal.
/// Algorithm:
/// 1. Sample every 2 seconds
/// 2. Track JPEG file size per frame (proxy for visual complexity)
/// 3. When complexity drops significantly after rising → capture the peak frame
/// 4. While complexity stays high, capture at least every 10 seconds
/// 5. Condensation sweep over the captures (see `condense_frames`)
#[tauri::command]
pub async fn extract_frames(
    path: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, AppError> {
    let input_path = PathBuf::from(&path);
    let frames_dir = state.temp_dir.join("frames");
    let raw_dir = state.temp_dir.join("frames_raw");
    std::fs::create_dir_all(&frames_dir)?;
    std::fs::create_dir_all(&raw_dir)?;

    // Clear old frames
    for dir in [&frames_dir, &raw_dir] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    let ffmpeg = audio::find_ffmpeg()?;
    let input_str = input_path.to_str().unwrap_or_default();

    // Step 1: Get video duration
    let probe = std::process::Command::new(&ffmpeg)
        .args(["-i", input_str])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| AppError::FfmpegError(format!("Probe failed: {e}")))?;
    let probe_str = String::from_utf8_lossy(&probe.stderr);
    let duration = parse_duration(&probe_str).unwrap_or(60.0);

    // Step 2: Extract frames every 2 seconds
    let interval = 2.0;
    let num_frames = (duration / interval).ceil() as usize;
    let _ = std::process::Command::new(&ffmpeg)
        .args([
            "-i", input_str,
            "-vf", &format!("fps=1/{},scale=480:-1", interval as u32),
            "-q:v", "2",
            "-y",
            raw_dir.join("raw_%04d.jpg").to_str().unwrap_or_default(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();

    // Step 3: Read all raw frames and measure complexity (JPEG file size)
    let mut raw_frames: Vec<(PathBuf, f64, usize)> = Vec::new(); // (path, timestamp, file_size)
    if let Ok(entries) = std::fs::read_dir(&raw_dir) {
        let mut files: Vec<_> = entries.flatten().collect();
        files.sort_by_key(|e| e.file_name());
        for (i, entry) in files.iter().enumerate() {
            let p = entry.path();
            if p.extension().map(|e| e == "jpg").unwrap_or(false) {
                let ts = i as f64 * interval;
                let size = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
                raw_frames.push((p, ts, size));
            }
        }
    }

    if raw_frames.is_empty() {
        let _ = std::fs::remove_dir_all(&raw_dir);
        return Ok(Vec::new());
    }

    // Step 4: Content accumulation + content change tracking
    //
    // Two capture triggers:
    // A) Complexity DROP (20%+) → content was removed/erased → capture peak before drop
    // B) Complexity stays high for `change_interval` seconds without a capture
    //    → capture, so content that is written over or extended is not missed
    //
    // This catches both:
    // - Whiteboard erased then redrawn (trigger A: complexity drops)
    // - Whiteboard written over / new section added (trigger B: timed capture;
    //   the condensation sweep below drops captures that only added content)

    let mut kept: Vec<(PathBuf, f64)> = Vec::new();
    let drop_threshold = 0.20; // 20% drop = content removed
    let min_complexity = 6000usize; // Minimum to be "interesting"
    let change_interval = 10.0f64; // Capture at least every 10 seconds of high-complexity content

    // Smooth complexity
    let smoothed: Vec<usize> = raw_frames.iter().enumerate().map(|(i, _)| {
        let start = if i > 0 { i - 1 } else { 0 };
        let end = (i + 2).min(raw_frames.len());
        let sum: usize = raw_frames[start..end].iter().map(|f| f.2).sum();
        sum / (end - start)
    }).collect();

    let mut peak_idx: Option<usize> = None;
    let mut peak_complexity: usize = 0;
    let mut last_capture_time: f64 = -999.0;

    for i in 0..smoothed.len() {
        let complexity = smoothed[i];
        let ts = raw_frames[i].1;

        // Trigger A: Complexity drop — content was removed
        if let Some(pidx) = peak_idx {
            if complexity < peak_complexity {
                let drop_ratio = 1.0 - (complexity as f64 / peak_complexity.max(1) as f64);
                if drop_ratio >= drop_threshold && peak_complexity > min_complexity {
                    if (raw_frames[pidx].1 - last_capture_time).abs() > 2.0 {
                        kept.push((raw_frames[pidx].0.clone(), raw_frames[pidx].1));
                        last_capture_time = raw_frames[pidx].1;
                    }
                    peak_idx = None;
                    peak_complexity = complexity;
                    continue;
                }
            }
        }

        // Trigger B: still complex and `change_interval` has passed since the last capture
        if complexity > min_complexity && (ts - last_capture_time) >= change_interval {
            // Content has been complex for a while without a capture — grab it
            kept.push((raw_frames[i].0.clone(), ts));
            last_capture_time = ts;
            peak_idx = Some(i);
            peak_complexity = complexity;
            continue;
        }

        // Track peak
        if complexity >= peak_complexity {
            peak_complexity = complexity;
            peak_idx = Some(i);
        }
    }

    // Capture final peak if video ends during accumulation
    if let Some(pidx) = peak_idx {
        if peak_complexity > min_complexity {
            if (raw_frames[pidx].1 - last_capture_time).abs() > 2.0 {
                kept.push((raw_frames[pidx].0.clone(), raw_frames[pidx].1));
            }
        }
    }

    // Also capture first frame if it has content
    if !raw_frames.is_empty() && raw_frames[0].2 > min_complexity {
        if kept.is_empty() || kept[0].1 > interval * 2.0 {
            kept.insert(0, (raw_frames[0].0.clone(), raw_frames[0].1));
        }
    }

    // Step 5: Phase 2 — Condensation sweep
    // Compare consecutive frames: detect additions vs removals.
    // If only additions → condense (drop earlier, keep later with more content).
    // If removals detected → boundary (keep the frame before removal as peak).
    kept.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());

    let condensed = if kept.len() > 1 {
        condense_frames(&kept)
    } else {
        kept
    };
    let mut result: Vec<String> = Vec::new();
    for (i, (src, ts)) in condensed.iter().enumerate() {
        let dst = frames_dir.join(format!("frame_{:03}_{:.0}s.jpg", i, ts));
        if std::fs::copy(src, &dst).is_ok() {
            result.push(dst.to_string_lossy().into_owned());
        }
    }

    // Cleanup raw frames
    let _ = std::fs::remove_dir_all(&raw_dir);

    Ok(result)
}

/// Phase 2: Condensation sweep.
/// Compare consecutive frames using edge maps.
/// If only additions (edges in B not in A) → drop A, keep B (B has more content).
/// If removals (edges in A not in B) → keep A as peak of this section, B starts new group.
fn condense_frames(frames: &[(PathBuf, f64)]) -> Vec<(PathBuf, f64)> {
    use image::GenericImageView;

    let removal_threshold = 0.03; // 3% of pixels show removed edges = real removal

    // Load frame as tiny grayscale edge map
    fn edge_map(path: &PathBuf) -> Option<Vec<u8>> {
        let img = image::open(path).ok()?;
        let gray = img.resize_exact(64, 64, image::imageops::FilterType::Triangle).to_luma8();
        let (w, h) = (64usize, 64usize);
        let pixels = gray.as_raw();

        // Simple Sobel-like gradient magnitude
        let mut edges = vec![0u8; w * h];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let idx = y * w + x;
                let gx = pixels[(y) * w + (x + 1)] as i16 - pixels[(y) * w + (x - 1)] as i16;
                let gy = pixels[(y + 1) * w + (x)] as i16 - pixels[(y - 1) * w + (x)] as i16;
                let mag = ((gx * gx + gy * gy) as f32).sqrt() as u8;
                edges[idx] = if mag > 30 { 255 } else { 0 };
            }
        }
        Some(edges)
    }

    let mut result: Vec<(PathBuf, f64)> = Vec::new();
    let mut group_best: Option<(PathBuf, f64, Vec<u8>)> = None; // best frame in current group

    for (fpath, ts) in frames {
        let current_edges = match edge_map(fpath) {
            Some(e) => e,
            None => {
                // Can't decode — keep it to be safe
                result.push((fpath.clone(), *ts));
                continue;
            }
        };

        match &group_best {
            None => {
                // First frame — start group
                group_best = Some((fpath.clone(), *ts, current_edges));
            }
            Some((_, _, prev_edges)) => {
                let total_pixels = prev_edges.len();

                // Count edges removed (in prev but not in current)
                let removed: usize = prev_edges.iter().zip(current_edges.iter())
                    .filter(|(&p, &c)| p == 255 && c == 0)
                    .count();

                let removal_ratio = removed as f64 / total_pixels as f64;

                if removal_ratio >= removal_threshold {
                    // Content was REMOVED → keep the previous frame (peak of this section)
                    let (best_path, best_ts, _) = group_best.take().unwrap();
                    result.push((best_path, best_ts));
                    // Current frame starts a new group
                    group_best = Some((fpath.clone(), *ts, current_edges));
                } else {
                    // Only additions (or no change) → current frame has more content
                    // Replace the group's best with this newer, more complete frame
                    group_best = Some((fpath.clone(), *ts, current_edges));
                }
            }
        }
    }

    // Keep the last group's best frame
    if let Some((best_path, best_ts, _)) = group_best {
        result.push((best_path, best_ts));
    }

    result
}

fn parse_duration(ffmpeg_output: &str) -> Option<f64> {
    for line in ffmpeg_output.lines() {
        if let Some(idx) = line.find("Duration:") {
            let dur_str = &line[idx + 10..];
            let parts: Vec<&str> = dur_str.split(',').next()?.trim().split(':').collect();
            if parts.len() == 3 {
                let h: f64 = parts[0].parse().ok()?;
                let m: f64 = parts[1].parse().ok()?;
                let s: f64 = parts[2].parse().ok()?;
                return Some(h * 3600.0 + m * 60.0 + s);
            }
        }
    }
    None
}
