// Things you can do to a GIF from more than one place (tile menu, detail view, tag sheet).
import { api, mediaPath, type Gif } from './api';
import { emitGif, errorText, refreshStats, toast } from './app.svelte';
import { ignoreEventsFor } from './live';

/** The address people paste elsewhere: the full MP4, as an absolute URL. */
export function gifUrl(g: Gif): string | null {
  return g.media?.mp4 ? new URL(mediaPath(g.media.mp4.url), location.href).href : null;
}

export type Format = 'mp4' | 'gif' | 'webm' | 'webp';

/** Absolute address of one format. GIF, WebM and WebP are converted the first time they are fetched. */
export function formatUrl(g: Gif, f: Format): string | null {
  const url = f === 'mp4' ? g.media?.mp4?.url : g.media?.[f]?.url;
  return url ? new URL(mediaPath(url), location.href).href : null;
}

/** The share page: it unfurls in chats (OpenGraph), unlike a bare file address. */
export function pageUrl(g: Gif): string {
  return new URL(mediaPath(g.page_url), location.href).href;
}

export async function copyText(label: string, text: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast(`${label} copied`);
  } catch {
    toast('Could not copy', { kind: 'error' });
  }
}

/** Count a use (copy or share), for the "Most used" order. Failures do not matter. */
export function pingUse(g: Gif) {
  api.useGif(g.id).catch(() => {});
}

/**
 * Copy a link to a GIF and count it as a use. For a converted format, start the conversion now so the
 * link already works when someone opens it.
 */
export async function copyGif(g: Gif, label: string, text: string, format?: Format) {
  if (format && format !== 'mp4') api.convert(g.id, [format]).catch(() => {});
  await copyText(label, text);
  pingUse(g);
}

export const canShare = typeof navigator.share === 'function';

export async function shareGif(g: Gif) {
  const url = gifUrl(g);
  if (!url || !canShare) return;
  try {
    await navigator.share({ url });
    pingUse(g);
  } catch (e) {
    // Closing the share sheet is not an error.
    if (!(e instanceof DOMException && e.name === 'AbortError')) toast('Could not share', { kind: 'error' });
  }
}

/** Move to trash with a five-second Undo. Resolves to false if the server refused. */
export async function trashGif(g: Gif): Promise<boolean> {
  try {
    await api.trash(g.id);
  } catch (e) {
    toast(errorText(e), { kind: 'error' });
    return false;
  }
  emitGif('removed', g);
  void refreshStats();
  toast('Moved to trash', {
    action: {
      label: 'Undo',
      run: () =>
        api
          .restore(g.id)
          .then((r) => {
            emitGif('added', r);
            void refreshStats();
          })
          .catch((e) => toast(errorText(e), { kind: 'error' })),
    },
    ms: 5000,
  });
  return true;
}

const BATCH_MAX = 500;

/** Tag changes, review flag, or trash for many GIFs; the server takes 500 ids a request. */
export async function batchChange(ids: string[], change: { add?: string[]; remove?: string[]; review?: boolean; trash?: boolean }) {
  ignoreEventsFor(ids);
  for (let i = 0; i < ids.length; i += BATCH_MAX) await api.batch(ids.slice(i, i + BATCH_MAX), change);
}

/** Restore many GIFs, a few at a time. Resolves to how many came back. */
export async function restoreMany(ids: string[]): Promise<number> {
  ignoreEventsFor(ids);
  let restored = 0;
  const queue = ids.slice();
  const worker = async () => {
    for (let id = queue.shift(); id !== undefined; id = queue.shift()) {
      try {
        emitGif('added', await api.restore(id));
        restored++;
      } catch {
        /* purged or already restored */
      }
    }
  };
  await Promise.all(Array.from({ length: 6 }, worker));
  void refreshStats();
  return restored;
}
