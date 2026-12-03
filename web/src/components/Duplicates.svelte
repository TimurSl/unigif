<script lang="ts">
  import { onMount } from 'svelte';
  import { batchChange, restoreMany } from '../lib/actions';
  import { api, type DuplicateGroup, type Gif, type Kind } from '../lib/api';
  import { app, emitGif, errorText, onResync, refreshStats, refreshTopTags, toast } from '../lib/app.svelte';
  import { ago } from '../lib/format';
  import { openGif } from '../lib/router.svelte';
  import { Selection } from '../lib/selection.svelte';
  import SelectionBar from './SelectionBar.svelte';
  import Tile from './Tile.svelte';

  // Groups of GIFs that look the same. The copies to remove (later uploads and those without hashtags) are
  // ticked from the start; the one to keep is not. Any tile can be ticked or unticked before trashing.

  const STRICTNESS = [
    ['2', 'Strict'],
    ['4', 'Normal'],
    ['8', 'Loose'],
  ] as const;

  let groups: DuplicateGroup[] = $state([]);
  let totalGroups = $state(0);
  let totalDuplicates = $state(0);
  let loading = $state(true);
  let error = $state('');
  let kind: Kind | 'any' = $state('any');
  let distance = $state('4');
  let busy = $state(false);
  const selection = new Selection();
  selection.active = true;

  const items = $derived(groups.flatMap((g) => [g.keep, ...g.duplicates]));
  const suggested = $derived(groups.flatMap((g) => g.duplicates.map((d) => d.id)));
  const canDelete = $derived(app.me?.scopes.includes('delete') ?? false);

  let gen = 0;
  async function load() {
    const mine = ++gen;
    loading = true;
    error = '';
    try {
      const r = await api.duplicates({ kind, distance: Number(distance) });
      if (mine !== gen) return;
      groups = r.groups;
      totalGroups = r.total_groups;
      totalDuplicates = r.total_duplicates;
      selectSuggested();
    } catch (e) {
      if (mine !== gen) return;
      error = errorText(e);
      groups = [];
    } finally {
      if (mine === gen) loading = false;
    }
  }

  /** Tick every copy the server suggests removing, and nothing else. */
  function selectSuggested() {
    selection.clear();
    selection.ids = new Set(groups.flatMap((g) => g.duplicates.map((d) => d.id)));
  }

  onMount(() => {
    void load();
    return onResync(() => void load());
  });

  function toggle(g: Gif, e?: MouseEvent) {
    if (e && (e.ctrlKey || e.metaKey)) {
      openGif(g.id);
      return;
    }
    if (e?.shiftKey) selection.range(items, g.id);
    else selection.toggle(g.id);
  }

  /** Every copy of a group ticked, the kept one included: nothing of it would be left. */
  const wholeGroups = $derived(groups.filter((g) => [g.keep, ...g.duplicates].every((x) => selection.has(x.id))).length);

  async function trashSelected() {
    const ids = [...selection.ids];
    if (ids.length === 0) return;
    busy = true;
    try {
      await batchChange(ids, { trash: true });
    } catch (e) {
      toast(errorText(e), { kind: 'error' });
      busy = false;
      return;
    }
    for (const id of ids) emitGif('removed', { id } as Gif);
    void refreshStats();
    refreshTopTags(true);
    toast(`${ids.length} ${ids.length === 1 ? 'copy' : 'copies'} moved to trash`, {
      action: {
        label: 'Undo',
        run: () =>
          void restoreMany(ids).then(() => {
            refreshTopTags(true);
            void load();
          }),
      },
      ms: 6000,
    });
    busy = false;
    await load();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape' && selection.count > 0) selection.clear();
  }
</script>

<svelte:window onkeydown={onKey} />

<section class="list">
  <div class="top">
    <h1>Duplicates</h1>
    <span class="muted" data-testid="duplicates-summary">
      {#if loading}Looking…{:else if totalGroups === 0}None found{:else}{totalDuplicates} {totalDuplicates === 1 ? 'copy' : 'copies'} in {totalGroups} {totalGroups === 1 ? 'group' : 'groups'}{/if}
    </span>
    <div class="filters">
      <div class="seg" role="group" aria-label="Show">
        {#each [['any', 'All'], ['gif', 'GIFs'], ['video', 'Videos']] as [value, label] (value)}
          <button
            type="button"
            aria-pressed={kind === value}
            onclick={() => {
              kind = value as Kind | 'any';
              void load();
            }}>{label}</button
          >
        {/each}
      </div>
      <div class="seg" role="group" aria-label="How alike" title="How alike two posters must be to count as copies">
        {#each STRICTNESS as [value, label] (value)}
          <button
            type="button"
            aria-pressed={distance === value}
            onclick={() => {
              distance = value;
              void load();
            }}>{label}</button
          >
        {/each}
      </div>
    </div>
  </div>
  <p class="note">
    GIFs that look the same. In each group the one with hashtags, or else the first one added, is kept; later uploads and copies without hashtags are
    ticked for removal. Click a tile to change that, Ctrl-click to open it.
  </p>

  <div class="scroller">
    {#if error}
      <p class="empty">{error}</p>
    {:else if !loading && groups.length === 0}
      <div class="empty">
        <p><strong>No duplicates.</strong></p>
        <p>{distance === '8' ? 'Nothing looks alike.' : 'Try Loose to catch copies that differ more.'}</p>
      </div>
    {:else}
      {#each groups as g (g.keep.id)}
        <div class="group" data-testid="duplicate-group">
          {#each [g.keep, ...g.duplicates] as gif, i (gif.id)}
            {@const ratio = gif.width && gif.height ? Math.min(2, Math.max(0.5, gif.width / gif.height)) : 1}
            <figure class="item" class:kept={i === 0} style:width="{Math.round(150 * ratio)}px">
              <div class="frame" style:height="150px">
                <Tile gif={gif} onopen={toggle} selecting selected={selection.has(gif.id)} />
              </div>
              <figcaption>
                <span class="role">{i === 0 ? 'Keep' : 'Copy'}</span>
                <span class="when" title={new Date(gif.created_at).toLocaleString()}>{ago(gif.created_at)}</span>
                <span class="tags tag">{gif.tags.length ? gif.tags.map((t) => '#' + t).join(' ') : 'no hashtags'}</span>
              </figcaption>
            </figure>
          {/each}
        </div>
      {/each}
      {#if totalGroups > groups.length}
        <p class="more">Showing {groups.length} of {totalGroups} groups; the rest appear once these are dealt with.</p>
      {/if}
    {/if}
  </div>

  {#if groups.length > 0}
    <SelectionBar count={selection.count} loaded={items.length} onall={() => selection.all(items)} oncancel={() => selection.clear()}>
      <button class="btn" type="button" onclick={selectSuggested} disabled={selection.count === suggested.length && suggested.every((id) => selection.has(id))}>
        Select all duplicates
      </button>
      {#if wholeGroups > 0}
        <span class="warn" role="status">Every copy of {wholeGroups} {wholeGroups === 1 ? 'group is' : 'groups are'} ticked</span>
      {/if}
      <button class="btn danger" type="button" disabled={!canDelete || busy || selection.count === 0} onclick={trashSelected}>
        Move {selection.count} to trash
      </button>
    </SelectionBar>
  {/if}
</section>

<style>
  .list {
    flex: 1;
    min-width: 0;
    height: 100dvh;
    display: flex;
    flex-direction: column;
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    padding: 12px 16px 0;
  }
  h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 600;
  }
  .muted {
    color: var(--text-muted);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-left: auto;
  }
  .seg {
    display: inline-flex;
    border: 1px solid var(--border-strong);
    border-radius: 999px;
    overflow: hidden;
  }
  .seg button {
    min-height: 28px;
    padding: 0 12px;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: 13px;
  }
  .seg button + button {
    border-left: 1px solid var(--border-strong);
  }
  .seg button[aria-pressed='true'] {
    background: var(--accent);
    color: var(--on-accent);
  }
  .note {
    margin: 4px 16px 12px;
    font-size: 13px;
    color: var(--text-faint);
  }
  .scroller {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 16px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .group {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    padding: 12px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-tile);
  }
  .item {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .frame {
    position: relative;
  }
  figcaption {
    display: flex;
    flex-wrap: wrap;
    gap: 0 8px;
    font-size: 12px;
    color: var(--text-muted);
  }
  .role {
    font-weight: 600;
    color: var(--text-faint);
  }
  .kept .role {
    color: var(--text);
  }
  .tags {
    flex-basis: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .warn {
    align-self: center;
    font-size: 12px;
    color: var(--danger);
  }
  .empty {
    display: grid;
    place-content: center;
    min-height: 50%;
    text-align: center;
    color: var(--text-muted);
  }
  .empty p {
    margin: 4px 0;
  }
  .more {
    text-align: center;
    color: var(--text-faint);
    font-size: 13px;
  }
  @media (max-width: 639px) {
    .list {
      height: calc(100dvh - var(--tabbar-h));
    }
    .top {
      padding: calc(8px + env(safe-area-inset-top)) 12px 0;
    }
    .filters {
      margin-left: 0;
    }
    .note {
      margin: 4px 12px 8px;
    }
    .scroller {
      padding: 0 12px 12px;
    }
    .group {
      padding: 8px;
      gap: 8px;
    }
  }
</style>
