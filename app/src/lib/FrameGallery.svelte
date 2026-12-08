<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";

  interface Props {
    framePaths: string[];
  }

  let { framePaths }: Props = $props();

  function getFilename(path: string): string {
    return path.split("/").pop() || path;
  }

  function handleDragStart(e: DragEvent, path: string) {
    if (e.dataTransfer) {
      e.dataTransfer.setData("text/uri-list", convertFileSrc(path));
      e.dataTransfer.setData("text/plain", path);
      e.dataTransfer.effectAllowed = "copy";
    }
  }
</script>

{#if framePaths.length > 0}
  <div class="gallery">
    <div class="gallery-header">
      <span class="gallery-title">Extracted Frames</span>
      <span class="gallery-count">{framePaths.length} frames</span>
    </div>
    <div class="gallery-hint">Drag any frame out to use in another app</div>
    <div class="grid">
      {#each framePaths as path, i}
        <div
          class="frame-card"
          draggable="true"
          ondragstart={(e) => handleDragStart(e, path)}
        >
          <img
            src={convertFileSrc(path)}
            alt="Frame {i + 1}"
            class="frame-img"
            draggable="false"
          />
          <span class="frame-label">{getFilename(path)}</span>
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .gallery {
    margin-top: 16px;
  }

  .gallery-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 4px;
  }

  .gallery-title {
    font-size: 13px;
    font-weight: 600;
    color: #ccc;
  }

  .gallery-count {
    font-size: 11px;
    color: #666;
  }

  .gallery-hint {
    font-size: 11px;
    color: #555;
    margin-bottom: 12px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
    gap: 8px;
  }

  .frame-card {
    background: #2a2a2a;
    border: 1px solid #333;
    border-radius: 8px;
    overflow: hidden;
    cursor: grab;
    transition: all 0.15s ease;
  }

  .frame-card:hover {
    border-color: #44b89a;
    transform: translateY(-1px);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3);
  }

  .frame-card:active {
    cursor: grabbing;
    transform: scale(0.97);
  }

  .frame-img {
    width: 100%;
    aspect-ratio: 16/9;
    object-fit: cover;
    display: block;
  }

  .frame-label {
    display: block;
    font-size: 9px;
    color: #666;
    padding: 4px 6px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
