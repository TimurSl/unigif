<script lang="ts">
  import { app, setPref, toast } from '../lib/app.svelte';
  import type { UploadKind } from '../lib/api';
  import { looksLikeUrl, uploadUrl } from '../lib/upload';
  import Sheet from './Sheet.svelte';

  let { onpick, onclose }: { onpick: () => void; onclose: () => void } = $props();

  let link = $state('');

  function addLink(e: SubmitEvent) {
    e.preventDefault();
    const url = link.trim();
    if (!looksLikeUrl(url)) {
      toast('That does not look like a link (it should start with https://).', { kind: 'error' });
      return;
    }
    uploadUrl(url);
    onclose();
  }
</script>

<Sheet label="Add GIFs and videos" {onclose}>
  <div class="kind" role="radiogroup" aria-label="Add as" data-testid="upload-kind">
    {#each [['gif', 'GIF', 'Silent, loops'], ['video', 'Video', 'Keeps the sound'], ['auto', 'Auto', 'Video if it has sound']] as [value, label, hint] (value)}
      <button
        type="button"
        role="radio"
        aria-checked={app.prefs.upload_kind === value}
        onclick={() => setPref('upload_kind', value as UploadKind)}
      >
        <span>{label}</span>
        <small>{hint}</small>
      </button>
    {/each}
  </div>
  <!-- The file input lives in App; opening its picker must happen inside this click. -->
  <button
    class="btn primary big"
    type="button"
    onclick={() => {
      onpick();
      onclose();
    }}>Choose files</button
  >
  <form onsubmit={addLink}>
    <label>
      <span class="sr-only">Link to a GIF or video</span>
      <input bind:value={link} type="url" inputmode="url" placeholder="Paste a link to a GIF or video" autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go" />
    </label>
    <button class="btn big" type="submit" disabled={!link.trim()}>Add link</button>
  </form>
  <p class="hint">On Android you can also share a GIF to unigif from any app, once it is installed.</p>
</Sheet>

<style>
  .big {
    min-height: 48px;
  }
  .kind {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    border: 1px solid var(--border);
    border-radius: var(--radius-control);
    overflow: hidden;
  }
  .kind button {
    display: grid;
    gap: 2px;
    padding: 8px 6px;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    text-align: center;
  }
  .kind button + button {
    border-left: 1px solid var(--border);
  }
  .kind button[aria-checked='true'] {
    background: var(--surface-2);
    color: var(--text);
  }
  .kind small {
    font-size: 12px;
    color: var(--text-faint);
  }
  form {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 8px;
  }
  input {
    width: 100%;
    min-height: 48px;
    padding: 0 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-control);
    font-size: 16px;
  }
  input:focus {
    border-color: var(--border-strong);
  }
  .hint {
    margin: 4px 0 0;
    font-size: 13px;
    color: var(--text-faint);
  }
</style>
