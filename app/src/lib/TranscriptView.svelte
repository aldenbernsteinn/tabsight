<script lang="ts">
  interface TimedSegment {
    text: string;
    start: number;
    end: number;
  }

  interface TranscriptResult {
    text: string;
    segments: TimedSegment[];
    duration_secs: number;
  }

  interface Props {
    transcript: TranscriptResult;
    showTimestamps: boolean;
  }

  let { transcript, showTimestamps }: Props = $props();

  function formatTime(secs: number): string {
    const m = Math.floor(secs / 60);
    const s = Math.floor(secs % 60);
    return `${m}:${s.toString().padStart(2, "0")}`;
  }

  // Group segments into 30-second sections
  let sections = $derived.by(() => {
    if (!transcript.segments.length) return [];

    const SECTION_DURATION = 30;
    const result: { start: number; end: number; text: string }[] = [];
    let currentStart = 0;
    let currentTexts: string[] = [];

    for (const seg of transcript.segments) {
      const sectionIndex = Math.floor(seg.start / SECTION_DURATION);
      const sectionStart = sectionIndex * SECTION_DURATION;

      if (sectionStart !== currentStart && currentTexts.length > 0) {
        result.push({
          start: currentStart,
          end: currentStart + SECTION_DURATION,
          text: currentTexts.join(" "),
        });
        currentTexts = [];
        currentStart = sectionStart;
      } else if (currentTexts.length === 0) {
        currentStart = sectionStart;
      }

      currentTexts.push(seg.text);
    }

    // Push last section
    if (currentTexts.length > 0) {
      result.push({
        start: currentStart,
        end: Math.ceil(transcript.duration_secs),
        text: currentTexts.join(" "),
      });
    }

    return result;
  });
</script>

<div class="transcript-view">
  {#if showTimestamps && sections.length > 0}
    <div class="sections">
      {#each sections as section}
        <div class="section">
          <div class="section-header">
            {formatTime(section.start)} - {formatTime(section.end)}
          </div>
          <p class="section-text">{section.text}</p>
        </div>
      {/each}
    </div>
  {:else}
    <div class="plain-text">{transcript.text}</div>
  {/if}
</div>

<style>
  .transcript-view {
    background: #222;
    border-radius: 12px;
    padding: 20px;
    max-height: 400px;
    overflow-y: auto;
    user-select: text;
    line-height: 1.6;
  }

  .plain-text {
    font-size: 14px;
    color: #ddd;
    white-space: pre-wrap;
  }

  .sections {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .section {
    border-left: 2px solid #333;
    padding-left: 12px;
  }

  .section-header {
    color: #44b89a;
    font-size: 11px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    text-transform: uppercase;
    letter-spacing: 0.5px;
    margin-bottom: 4px;
  }

  .section-text {
    font-size: 14px;
    color: #ddd;
    margin: 0;
  }
</style>
