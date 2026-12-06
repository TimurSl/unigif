<script lang="ts">
  import { api, type ReviewImportResult } from '../lib/api';
  import { errorText, toast } from '../lib/app.svelte';
  import Sheet from './Sheet.svelte';

  let { onimported, onclose }: { onimported: (r: ReviewImportResult) => void; onclose: () => void } = $props();

  let text = $state('');
  let busy = $state(false);
  let fileInput: HTMLInputElement | undefined = $state();

  async function pickFile(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    text = await file.text();
    input.value = '';
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!text.trim() || busy) return;
    busy = true;
    try {
      const res = await api.importReview(text);
      onimported(res);
      onclose();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    } finally {
      busy = false;
    }
  }
</script>

<Sheet label="Import review list" {onclose}>
  <form class="import-form" onsubmit={submit}>
    <p class="hint">Paste Unigif links or 12-character IDs (one per line), or load a <code>.txt</code> file.</p>
    <div class="file-row">
      <input bind:this={fileInput} type="file" accept=".txt,text/plain" hidden onchange={pickFile} />
      <button class="btn" type="button" disabled={busy} onclick={() => fileInput?.click()}>Choose .txt file</button>
    </div>
    <textarea
      bind:value={text}
      rows="7"
      placeholder={'https://example.com/?gif=13VDFm7us4TB\n1gAJ7qn27YxW'}
      aria-label="Links or GIF IDs"
      disabled={busy}
      data-testid="review-import-text"
    ></textarea>
    <div class="foot">
      <button class="btn" type="button" disabled={busy} onclick={onclose}>Cancel</button>
      <button class="btn primary" type="submit" disabled={busy || !text.trim()} data-testid="review-import-submit">
        {busy ? 'Importing…' : 'Import'}
      </button>
    </div>
  </form>
</Sheet>

<style>
  .import-form {
    display: grid;
    gap: 10px;
  }
  .hint {
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
  }
  .file-row {
    display: flex;
    gap: 8px;
  }
  textarea {
    width: 100%;
    padding: 8px 10px;
    resize: vertical;
    background: var(--surface-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-control);
    color: var(--text);
    font: inherit;
    font-size: 14px;
    font-family: ui-monospace, monospace;
  }
  .foot {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
