# Tabsight

Key-frame selection for showing a video to a vision LLM.

A model that takes images can "watch" a video if it is given frames and a transcript, but every frame costs tokens and most frames repeat the one before. Tabsight picks the small set of frames that carry the video's visual information: each distinct slide, diagram, code screen and shot, once.

On a 12.5-minute tutorial it keeps 21 frames. Sampling one frame every 2 seconds gives 377, so Tabsight sends 94% fewer images. Image tokens are charged per image at a given resolution, so the image-token cost falls by the same share.

It uses no ML model and no GPU: Canny edges, a perceptual hash and one clustering pass.

## The problem with the obvious approaches

| Approach | What goes wrong |
|---|---|
| Sample every N seconds | Hundreds of near-identical frames, and a slide shown for one second can still be missed |
| Scene detection alone | Keeps every cut, including every return to the same talking head |
| k-means on thumbnails | Clusters by colour layout. A whiteboard diagram and a face against a light wall land in one cluster, and the diagram is the one thrown away |
| Embedding models (CLIP and similar) | Works, at hundreds of MB of RAM and seconds per frame, for a decision that does not need semantics |

The k-means failure is the one that shaped the design. Frames that hold structured content must never compete with ordinary footage for a cluster slot.

## How it works

Tabsight runs over the scene-change frames that `ffmpeg` produces.

1. **Edge gate.** Compute the Canny edge map of each frame. Text, diagrams, code and charts are dense with edges; faces and backgrounds are not. A frame with at least 5% edge pixels is kept unconditionally.
2. **Duplicate removal among kept frames.** Each kept frame gets a 64-bit perceptual hash. A frame within Hamming distance 4 of one already kept is dropped. This is what thins a screencast, where every frame passes the edge gate, and what removes a slide the speaker returns to.
3. **Leader clustering for the rest.** Low-edge frames are reduced to 64x64 thumbnails. A frame becomes a new representative only if it is farther than a distance threshold from every existing one; otherwise it is already represented. There is no cluster count to choose and no random initialisation.

Long videos are processed in chunks. The hash list and the cluster centroids carry over from chunk to chunk, so a chunked run and a single run select the same frames.

The output is the kept frames in time order, plus a JSON file listing each frame's timestamp, edge density and the reason it was kept.

## Result

Test video: a 12.5-minute educational tutorial that alternates a presenter with whiteboard diagrams, 640x360.

| Method | Frames sent | Diagram frames lost |
|---|---|---|
| One frame every 2 s | 377 | 0 |
| ffmpeg scene detection (threshold 0.3) | 57 | 0 |
| k-means on thumbnails of those 57 | 10 | 3 |
| **Tabsight** | **21** | **0** |

Of the 21 frames, 19 passed the edge gate and 2 are representatives of the low-edge footage. That is 94% fewer frames than 2-second sampling and 63% fewer than scene detection.

Selecting from the 57 scene frames took 248 ms with a 92 MB peak resident set. This excludes ffmpeg's scene-detection pass. Running the same video in 5-minute chunks selected the same 21 frames.

The run is recorded in [`benchmark/results_twopass.json`](benchmark/results_twopass.json), with the scene timestamps in [`benchmark/scene_times.txt`](benchmark/scene_times.txt).

Two heavier approaches were tried on the same video before this one. Scoring frames against the transcript with a MiniLM sentence encoder kept 52 frames and used 554 MB. Running an object detector and an audio-event classifier (YOLO and YAMNet) took 44 s and 1,270 MB and did not reduce the frame count in a useful way. Their code is not in this repository.

## Use

Requires Python 3, `ffmpeg`, and the packages in `requirements.txt`.

```bash
pip install -r requirements.txt

# 1. Scene-change frames and their timestamps
mkdir scenes
ffmpeg -i VIDEO.mp4 -vf "select='gt(scene,0.3)',showinfo" -vsync vfr scenes/scene_%04d.jpg 2>&1 \
  | grep "pts_time" | sed 's/.*pts_time:\([0-9.]*\).*/\1/' > scene_times.txt

# 2. Select
python3 tabsight.py --scenes-dir scenes --scene-times scene_times.txt

# Long videos: process in 15-minute chunks
python3 tabsight.py --chunk-minutes 15
```

Selected frames are written to `frames_twopass/` as `kept_NN_<seconds>s.jpg`, and the run summary to `results_twopass.json`.

| Option | Default | Meaning |
|---|---|---|
| `--scenes-dir` | `scenes` | Directory of scene-change JPEGs |
| `--scene-times` | `scene_times.txt` | One timestamp in seconds per line, in frame order |
| `--output-dir` | `frames_twopass` | Where the kept frames go |
| `--chunk-minutes` | `0` | Chunk length; `0` processes the video in one pass |
| `--leader-threshold` | `15000` | L2 distance between 64x64 thumbnails above which a low-edge frame starts a new cluster |

The edge threshold (5%) and the hash distance (4) are constants at the top of `tabsight.py`.

## Desktop app

`app/` is MacTranscribe, a macOS app built with Tauri 2 (Rust back end, Svelte 5 front end). Drop a video on it and it returns a timestamped transcript and a gallery of key frames that can be dragged into another application.

- **Speech:** Parakeet TDT 0.6B v2 in ONNX form, run on the CPU through `parakeet-rs`. The model (about 1.2 GB) is downloaded from Hugging Face on first launch. Audio is extracted with ffmpeg at 16 kHz mono and transcribed in 4-minute chunks. The transcript exports as text or SRT.
- **Frames:** the app has its own selector, written in Rust in [`app/src-tauri/src/commands.rs`](app/src-tauri/src/commands.rs). It targets content that builds up over time, such as a whiteboard being filled in, which scene detection does not see as a cut. It samples every 2 seconds, uses JPEG size as a proxy for how much is on screen, and captures the fullest frame before the content is erased. A second sweep compares 64x64 edge maps of consecutive captures: when the later frame only adds to the earlier one, the earlier one is dropped.

The app does not call `tabsight.py`. Porting the two-pass selector into the Rust back end has not been done.

```bash
brew install ffmpeg
cd app
npm install
npx tauri build
```

## Layout

```
tabsight.py           two-pass selector (command line)
requirements.txt
benchmark/            recorded run on the test video
app/                  MacTranscribe desktop app
  src/                Svelte front end
  src-tauri/src/      Rust back end: audio, chunking, transcription, frame capture, SRT
```

## Limits

- The numbers above come from one video. There is no labelled test set, and the thresholds were tuned on tutorial-style content. Music videos, sport, animation and other genres are untested.
- The test video's frames and transcript are not redistributed, so the recorded run cannot be reproduced from this repository alone.
- Tabsight only sees frames that ffmpeg's scene detector emits. Content that changes gradually may never become a candidate; the app's selector exists for that case.
- Duplicate removal is deliberately coarse. Two code screens that differ by a line or two hash as the same frame, and the later one is dropped.
- It selects frames; it does not read or describe them. OCR on the 640x360 frames was tried and was not reliable enough to keep.
- `tabsight.py` reports peak memory through the `resource` module, so it runs on macOS and Linux.
