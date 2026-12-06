<script lang="ts">
  import { onMount } from 'svelte';
  import { api, mediaPath, type Gif } from '../lib/api';
  import { trashGif } from '../lib/actions';
  import { app, emitGif, errorText, loadRecent, noteSaved, refreshStats, setPref, toast } from '../lib/app.svelte';
  import { trackVisualViewport } from '../lib/viewport';
  import TagSheet from './TagSheet.svelte';

  type Next = { item: Gif | null; remaining: number; total: number };

  let {
    mode,
    startId,
    gif: editGif,
    onclose,
  }: {
    mode: 'queue' | 'review' | 'edit';
    /** Queue mode: open at this GIF instead of the head of the queue. */
    startId?: string;
    /** Edit mode: the GIF whose hashtags are edited. */
    gif?: Gif;
    onclose: () => void;
  } = $props();

  let current: Gif | null = $state(null);
  let finished = $state(false);
  let ready = $state(false);
  let back: Gif[] = $state([]);
  let forward: Gif[] = [];
  let runTotal = $state(0);
  let handled = $state(0);
  let proceed = $state(app.prefs.proceed_to_next);
  let preload: { after: string; promise: Promise<Next> } | null = null;
  const keepAlive: HTMLVideoElement[] = [];
  const opener = document.activeElement as HTMLElement | null;

  $effect(() => {
    if (proceed !== app.prefs.proceed_to_next) setPref('proceed_to_next', proceed);
  });

  const sort = () => (mode === 'review' ? app.prefs.review_sort : app.prefs.unsorted_sort);
  const queueNext = (after: string | undefined) =>
    mode === 'review' ? api.reviewNext(after, sort()) : api.unsortedNext(after, sort());

  function fetchNext(after: string | undefined): Promise<Next> {
    if (after && preload?.after === after) return preload.promise;
    const promise = queueNext(after);
    if (after) preload = { after, promise };
    return promise;
  }

  /** Fetch the item after `g` ahead of time and warm the browser cache with its video. */
  function prefetchAfter(g: Gif) {
    const promise = queueNext(g.id);
    preload = { after: g.id, promise };
    promise
      .then((n) => {
        const url = n.item?.media?.mp4?.url;
        if (!url) return;
        const v = document.createElement('video');
        v.preload = 'auto';
        v.muted = true;
        v.src = mediaPath(url);
        keepAlive.push(v);
        if (keepAlive.length > 2) keepAlive.shift()!.removeAttribute('src');
      })
      .catch(() => {});
  }

  function show(g: Gif | null) {
    current = g;
    finished = g === null;
    if (g) prefetchAfter(g);
  }

  onMount(() => {
    void loadRecent();
    void start();
    const stopViewport = trackVisualViewport();
    document.documentElement.classList.add('sheet-open');
    return () => {
      stopViewport();
      document.documentElement.classList.remove('sheet-open');
      for (const v of keepAlive) v.removeAttribute('src');
      opener?.focus?.();
      void refreshStats();
    };
  });

  async function start() {
    try {
      if (mode === 'edit') {
        current = editGif ?? null;
        ready = true;
        return;
      }
      if (startId) {
        const g = await api.getGif(startId);
        const n = await queueNext(g.id);
        preload = { after: g.id, promise: Promise.resolve(n) };
        runTotal = n.total;
        handled = Math.max(0, n.total - (n.item ? n.remaining + 1 : 0) - 1);
        show(g);
      } else {
        const n = await queueNext(undefined);
        runTotal = n.total;
        show(n.item);
      }
    } catch (e) {
      toast(errorText(e), { kind: 'error' });
      onclose();
      return;
    }
    ready = true;
  }

  async function advance(fromOverride?: Gif) {
    if (!current) return;
    const from = fromOverride ?? current;
    back.push(from);
    handled++;
    const queued = forward.pop();
    if (queued) {
      show(queued);
      return;
    }
    try {
      const n = await fetchNext(from.id);
      show(n.item);
    } catch (e) {
      toast(errorText(e), { kind: 'error' });
    }
  }

  function prev() {
    const p = back.pop();
    if (!p || !current) return;
    forward.push(current);
    handled = Math.max(0, handled - 1);
    show(p);
  }

  function finish(g: Gif) {
    emitGif('changed', g);
    void refreshStats();
  }

  function save(tags: string[], opposite: boolean, description?: string) {
    const g = current;
    if (!g) return;
    // "Same as last" and the recent list must not wait for the round trip.
    if (tags.length > 0) noteSaved(tags);
    const desc = mode === 'review' ? (description?.trim() ? description.trim() : null) : undefined;
    const send = () =>
      (mode === 'review'
        ? api.patchGif(g.id, { tags, description: desc, review: false })
        : api.setTags(g.id, tags)
      )
        .then(finish)
        .catch((e) =>
          toast(`Could not save${tags[0] ? ` #${tags[0]}…` : ''}: ${errorText(e)}`, {
            kind: 'error',
            action: { label: 'Retry', run: send },
            ms: 10000,
          }),
        );
    void send();
    if (mode === 'edit') {
      onclose();
      return;
    }
    const nextBack = mode === 'review' ? { ...g, tags, description: desc ?? null, review_at: null } : { ...g, tags };
    // Optimistic: the next GIF is shown at once while the request runs.
    if (proceed !== opposite) void advance(nextBack);
    else onclose();
  }

  function trash() {
    const g = current;
    if (!g) return;
    void trashGif(g);
    if (mode === 'edit') onclose();
    else void advance();
  }

  const heading = $derived(
    mode === 'edit'
      ? 'Edit hashtags'
      : `${mode === 'review' ? 'Review' : 'Unsorted'} · ${Math.min(handled + 1, Math.max(runTotal, handled + 1))} of ${Math.max(runTotal, handled + 1)}`,
  );
</script>

<div class="scrim" role="presentation" onmousedown={(e) => e.target === e.currentTarget && onclose()}>
  {#if finished}
    <div
      class="done"
      role="dialog"
      aria-modal="true"
      aria-label={mode === 'review' ? 'All reviewed' : 'All sorted'}
      tabindex="-1"
      onkeydown={(e) => e.key === 'Escape' && onclose()}
    >
      <p>{mode === 'review' ? 'All reviewed.' : 'All sorted.'}</p>
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn primary" type="button" autofocus onclick={onclose}>Close</button>
    </div>
  {:else if ready && current}
    {#key current.id}
      <TagSheet
        gif={current}
        {mode}
        {heading}
        bind:proceed
        canGoBack={back.length > 0}
        onsave={save}
        onskip={() => void advance()}
        onprev={prev}
        ontrash={trash}
        {onclose}
      />
    {/key}
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    /* minmax(0, …): the sheet's 100% is the screen, not the width of its widest row. */
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    padding: 24px;
    background: rgb(0 0 0 / 0.72);
  }
  .done {
    display: grid;
    gap: 16px;
    justify-items: center;
    padding: 40px 56px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-tile);
    font-size: 20px;
  }
  .done p {
    margin: 0;
  }
  /* Phone: the sheet is the whole screen and ends above the on-screen keyboard. */
  @media (max-width: 720px) {
    .scrim {
      inset: auto 0 auto 0;
      top: var(--vv-top, 0px);
      height: var(--vv-height, 100dvh);
      padding: 0;
    }
    .done {
      width: 100%;
      height: 100%;
      align-content: center;
      border: 0;
      border-radius: 0;
    }
  }
</style>
