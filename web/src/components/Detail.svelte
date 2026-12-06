<script lang="ts">
  import { onMount } from 'svelte';
  import { api, mediaPath, type Gif } from '../lib/api';
  import { canShare, copyGif, formatUrl, pageUrl, shareGif, trashGif, type Format } from '../lib/actions';
  import { emitGif, errorText, onGifEvent, refreshStats, toast } from '../lib/app.svelte';
  import { formatBytes as size } from '../lib/format';
  import { closeGif, navigate, href } from '../lib/router.svelte';
  import Sorter from './Sorter.svelte';

  let { id }: { id: string } = $props();

  let gif = $state<Gif | null>(null);
  let failed = $state('');
  let editing = $state(false);
  let dialog: HTMLDivElement | undefined = $state();
  const opener = document.activeElement as HTMLElement | null;

  $effect(() => {
    const want = id;
    gif = null;
    failed = '';
    api
      .getGif(want)
      .then((g) => {
        if (want === id) gif = g;
      })
      .catch((e) => (failed = errorText(e)));
  });

  onMount(() => {
    dialog?.focus();
    return () => opener?.focus?.();
  });

  // Keep the detail view in step with edits made through the tag sheet.
  onMount(() =>
    onGifEvent((kind, g) => {
      if (kind === 'changed' && g.id === id) gif = g;
    }),
  );

  const src = $derived(gif?.media?.mp4 ? mediaPath(gif.media.mp4.url) : null);
  function showTag(tag: string) {
    closeGif();
    setTimeout(() => navigate(href('library', tag)), 0);
  }

  async function trash() {
    if (gif && (await trashGif(gif))) closeGif();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape' && !editing) {
      e.preventDefault();
      closeGif();
    }
  }

  const allFormats: { id: Format; label: string }[] = [
    { id: 'mp4', label: 'MP4' },
    { id: 'gif', label: 'GIF' },
    { id: 'webm', label: 'WebM' },
    { id: 'webp', label: 'WebP' },
  ];
  // A video's sound only survives in MP4 and WebM.
  const formats = $derived(gif?.kind === 'video' ? allFormats.filter((f) => f.id === 'mp4' || f.id === 'webm') : allFormats);
  const isVideo = $derived(gif?.kind === 'video');

  function sizes(g: Gif): string {
    const stored = `${size(g.media?.mp4?.bytes ?? 0)} stored`;
    return g.bytes_original ? `${stored} · ${size(g.bytes_original)} original` : stored;
  }

  // The description doubles as alt text. Saved when the field loses focus or on Enter.
  let description = $state('');
  let savedDescription = '';
  let savingDescription = $state(false);
  $effect(() => {
    const d = gif?.description ?? '';
    if (d !== savedDescription) {
      description = d;
      savedDescription = d;
    }
  });

  async function saveDescription() {
    if (!gif) return;
    const next = description.trim();
    if (next === savedDescription) return;
    savingDescription = true;
    try {
      const updated = await api.setDescription(gif.id, next);
      savedDescription = updated.description ?? '';
      description = savedDescription;
      gif = updated;
      emitGif('changed', updated);
    } catch (e) {
      toast(errorText(e), { kind: 'error' });
    } finally {
      savingDescription = false;
    }
  }

  function descriptionKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      (e.currentTarget as HTMLTextAreaElement).blur();
    } else if (e.key === 'Escape') {
      // Undo the edit instead of closing the dialog.
      e.stopPropagation();
      description = savedDescription;
      (e.currentTarget as HTMLTextAreaElement).blur();
    }
  }

  let approving = $state(false);
  async function approveReview() {
    if (!gif || approving) return;
    const id = gif.id;
    approving = true;
    try {
      const updated = await api.patchGif(id, { review: false });
      gif = updated;
      emitGif('changed', updated);
      void refreshStats();
      toast('Marked as reviewed', {
        action: {
          label: 'Undo',
          run: () =>
            void api.patchGif(id, { review: true }).then((restored) => {
              if (gif?.id === id) gif = restored;
              emitGif('changed', restored);
              void refreshStats();
            }),
        },
        ms: 5000,
      });
    } catch (e) {
      toast(errorText(e), { kind: 'error' });
    } finally {
      approving = false;
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="scrim" role="presentation" onmousedown={(e) => e.target === e.currentTarget && closeGif()}>
  <div class="detail" role="dialog" aria-modal="true" aria-label={isVideo ? 'Video details' : 'GIF details'} tabindex="-1" bind:this={dialog}>
    <header>
      <h2>{isVideo ? 'Video' : 'GIF'}</h2>
      <button class="btn ghost" type="button" aria-label="Close" onclick={closeGif}><kbd>Esc</kbd> ✕</button>
    </header>
    {#if failed}
      <p class="status">{failed}</p>
    {:else if !gif}
      <p class="status">Loading…</p>
    {:else}
      <div class="body">
        <div class="player" style:aspect-ratio={gif.width && gif.height ? `${gif.width} / ${gif.height}` : undefined}>
          {#if src}
            {#if isVideo}
              <!-- A video plays with its sound, so it waits for the viewer instead of autoplaying. There are no captions to offer. -->
              <!-- svelte-ignore a11y_media_has_caption -->
              <video {src} playsinline controls preload="metadata" poster={gif.media?.poster ? mediaPath(gif.media.poster.url) : undefined} aria-label={gif.description || undefined} data-testid="video-player"></video>
            {:else}
              <video {src} autoplay muted loop playsinline controls aria-label={gif.description || undefined}></video>
            {/if}
          {:else}
            <p class="status">{gif.status === 'failed' ? 'Could not be processed' : 'Processing…'}</p>
          {/if}
        </div>
        <div class="side">
          {#if gif.review_at}
            <section class="review-box" data-testid="detail-review">
              <div class="row">
                <h3>Review</h3>
                <button class="btn primary" type="button" disabled={approving} onclick={approveReview} data-testid="detail-approve">
                  Approve
                </button>
              </div>
              <p class="muted">Tagged via MCP or imported for review.</p>
            </section>
          {/if}
          <section>
            <div class="row">
              <h3>Hashtags</h3>
              <button class="btn" type="button" onclick={() => (editing = true)}>Edit hashtags</button>
            </div>
            <div class="tags">
              {#each gif.tags as t (t)}
                <button class="chip tag" type="button" onclick={() => showTag(t)}>#{t}</button>
              {:else}
                <span class="muted">None yet. This {isVideo ? 'video' : 'GIF'} is in Unsorted.</span>
              {/each}
            </div>
          </section>
          <section>
            <label class="desc">
              <h3>Description</h3>
              <textarea
                bind:value={description}
                onblur={saveDescription}
                onkeydown={descriptionKey}
                rows="2"
                maxlength="2000"
                placeholder="What happens in it (used as alt text)"
                disabled={savingDescription}
                data-testid="description"
              ></textarea>
            </label>
          </section>
          <section>
            <h3>Copy</h3>
            <div class="row wrap">
              {#if gif.media?.mp4}
                <button class="btn" type="button" onclick={() => copyGif(gif!, 'Share link', pageUrl(gif!))}>Link</button>
                {#each formats as f (f.id)}
                  <button class="btn" type="button" onclick={() => copyGif(gif!, `${f.label} link`, formatUrl(gif!, f.id)!, f.id)}>{f.label}</button>
                {/each}
                {#if canShare}<button class="btn" type="button" onclick={() => shareGif(gif!)}>Share</button>{/if}
              {/if}
            </div>
          </section>
          <section>
            <h3>Info</h3>
            <dl>
              {#if gif.width && gif.height}<dt>Size</dt><dd>{gif.width} × {gif.height}</dd>{/if}
              {#if gif.duration_ms}<dt>Length</dt><dd>{(gif.duration_ms / 1000).toFixed(1)} s</dd>{/if}
              {#if gif.media?.mp4}
                <dt>Stored</dt>
                <dd data-testid="sizes">{sizes(gif)}</dd>
              {/if}
              <dt>Kind</dt><dd data-testid="kind">{isVideo ? (gif.has_audio ? 'Video with sound' : 'Video (no sound)') : 'GIF'}</dd>
              <dt>Source</dt><dd>{gif.source.type}</dd>
              <dt>Added</dt><dd>{new Date(gif.created_at).toLocaleString()}</dd>
            </dl>
          </section>
          <div class="danger-row">
            <button class="btn danger" type="button" onclick={trash}>Delete</button>
          </div>
        </div>
      </div>
    {/if}
  </div>
</div>

{#if editing && gif}
  <Sorter mode="edit" {gif} onclose={() => (editing = false)} />
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: grid;
    /* minmax(0, …): the sheet's 100% is the screen, not the width of its widest row. */
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    padding: 24px;
    background: rgb(0 0 0 / 0.72);
  }
  .detail {
    display: flex;
    flex-direction: column;
    width: min(1040px, 100%);
    max-height: 100%;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-tile);
    outline: none;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 8px 8px 8px 16px;
    border-bottom: 1px solid var(--border);
  }
  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 500;
    color: var(--text-muted);
  }
  h3 {
    margin: 0 0 8px;
    font-size: 12px;
    font-weight: 500;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .status {
    padding: 40px;
    text-align: center;
    color: var(--text-muted);
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1.3fr) minmax(260px, 1fr);
    min-height: 0;
    overflow-y: auto;
  }
  .player {
    display: grid;
    place-items: center;
    padding: 16px;
    background: #000;
    min-height: 220px;
    max-height: 70vh;
  }
  .player video {
    max-width: 100%;
    max-height: 100%;
    border-radius: 6px;
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 20px;
    padding: 16px;
    border-left: 1px solid var(--border);
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .row h3 {
    margin: 0;
  }
  .row.wrap {
    justify-content: flex-start;
    flex-wrap: wrap;
  }
  .tags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
  }
  .chip {
    min-height: 32px;
    padding: 0 10px;
    border: 1px solid var(--border-strong);
    border-radius: 999px;
    background: transparent;
    font-size: 13px;
  }
  .chip:hover {
    background: var(--surface-2);
  }
  .muted {
    color: var(--text-faint);
  }
  .review-box {
    padding: 10px 12px;
    background: var(--surface-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-control);
  }
  .review-box p {
    margin: 6px 0 0;
    font-size: 13px;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 16px;
    margin: 0;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
  }
  .desc {
    display: block;
  }
  .desc textarea {
    display: block;
    width: 100%;
    min-height: 44px;
    padding: 8px 10px;
    resize: vertical;
    background: var(--surface-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-control);
    color: var(--text);
    font: inherit;
    font-size: 16px;
  }
  .danger-row {
    margin-top: auto;
  }
  @media (max-width: 720px) {
    .scrim {
      padding: 0;
    }
    .detail {
      height: 100%;
      border-radius: 0;
      border: 0;
    }
    .body {
      grid-template-columns: 1fr;
    }
    .side {
      border-left: 0;
      border-top: 1px solid var(--border);
    }
  }
</style>
