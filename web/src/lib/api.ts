// Typed client for /api/v1. Cookie session, same origin.

export type Scope = 'read' | 'upload' | 'tag' | 'delete' | 'admin';

export interface MediaFile {
  url: string;
  width: number | null;
  height: number | null;
  bytes: number;
}

export interface OnDemandFile {
  url: string;
  on_demand: true;
}

export type Kind = 'gif' | 'video';
/** What an upload becomes: `auto` makes a video of a file with sound. */
export type UploadKind = Kind | 'auto';

export interface Gif {
  id: string;
  /** A GIF is stored silent and loops; a video keeps its sound. */
  kind: Kind;
  status: 'processing' | 'ready' | 'failed';
  tags: string[];
  description: string | null;
  width: number | null;
  height: number | null;
  duration_ms: number | null;
  has_alpha: boolean;
  /** The MP4 has a sound track (videos only). */
  has_audio: boolean;
  /** Size of the file as it was added. */
  bytes_original: number;
  /** Whether that file is kept next to the MP4. */
  original_kept: boolean;
  thumbhash: string | null;
  source: { type: string; id: string | null };
  created_at: string;
  sorted_at: string | null;
  review_at: string | null;
  /** Public share page (OpenGraph tags, so a pasted link unfurls). */
  page_url: string;
  media: {
    mp4: MediaFile | null;
    preview_mp4: MediaFile | null;
    poster: MediaFile | null;
    // Converted the first time the URL is fetched.
    gif: OnDemandFile;
    preview_gif: OnDemandFile;
    webm: OnDemandFile;
    webp: OnDemandFile;
  } | null;
  duplicate?: boolean;
}

/** Items that look the same: `keep` has hashtags or came first; `duplicates` are later or untagged copies. */
export interface DuplicateGroup {
  keep: Gif;
  duplicates: Gif[];
}

export interface Duplicates {
  groups: DuplicateGroup[];
  /** Also the groups past `limit`. */
  total_groups: number;
  total_duplicates: number;
}

export interface Tag {
  name: string;
  gif_count: number;
  last_used_at: string | null;
}

export interface Me {
  kind: 'user' | 'key';
  name: string;
  scopes: Scope[];
  deny_tags: string[];
  prefs?: Record<string, unknown>;
}

export interface Session {
  id: string;
  user_agent: string | null;
  ip: string | null;
  created_at: string;
  last_seen_at: string;
  expires_at: string;
  /** The session making this request. */
  current: boolean;
}

export interface Stats {
  gifs: number;
  unsorted: number;
  review: number;
  tags: number;
  trash: number;
  bytes_stored: number;
  bytes_original: number;
  bytes_saved: number;
  cache_files: number;
  cache_bytes: number;
  cache_limit: number;
}

export type ProviderId = 'klipy' | 'giphy';

export interface SearchProvider {
  id: ProviderId;
  name: string;
  configured: boolean;
  key_source: 'settings' | 'config' | null;
  /** Where to get an API key. */
  keys_url: string;
}

export interface SearchItem {
  id: string;
  title: string;
  width: number | null;
  height: number | null;
  page_url: string | null;
  preview: { url: string; kind: 'video' | 'image' };
  download: { url: string; format: 'gif' | 'mp4'; bytes: number | null };
}

export interface ApiKey {
  id: string;
  name: string;
  scopes: Scope[];
  deny_tags: string[];
  rate_limit: number | null;
  created_at: string;
  expires_at: string | null;
  last_used_at: string | null;
  revoked_at: string | null;
}

export type KeyPreset = 'read_only' | 'uploader' | 'picker' | 'tagger' | 'full';

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    public detail: string,
  ) {
    super(detail || code);
  }
}

let onUnauthorized: () => void = () => {};
export function setUnauthorizedHandler(fn: () => void) {
  onUnauthorized = fn;
}

async function request<T>(method: string, path: string, init: { body?: unknown; raw?: BodyInit; headers?: Record<string, string> } = {}): Promise<T> {
  // Cookie-authenticated writes need JSON or this header (the server's CSRF rule); send it on every call.
  const headers: Record<string, string> = { 'X-Unigif-Request': '1', ...init.headers };
  let body: BodyInit | undefined = init.raw;
  if (init.body !== undefined) {
    headers['Content-Type'] = 'application/json';
    body = JSON.stringify(init.body);
  }
  let res: Response;
  try {
    res = await fetch(`/api/v1${path}`, { method, headers, body, credentials: 'same-origin' });
  } catch {
    throw new ApiError(0, 'network', 'The server is not reachable.');
  }
  if (!res.ok) {
    let code = 'error';
    let detail = res.statusText;
    try {
      const p = await res.json();
      code = p.code ?? code;
      detail = p.detail ?? p.title ?? detail;
    } catch {
      /* not a problem document */
    }
    // A wrong password (at login, or as the current one when changing it) is a 401 too, but not a lost session.
    if (res.status === 401 && code !== 'invalid_credentials') onUnauthorized();
    throw new ApiError(res.status, code, detail);
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

function qs(params: Record<string, string | number | boolean | undefined | null>): string {
  const u = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== '' && v !== false) u.set(k, String(v));
  }
  const s = u.toString();
  return s ? `?${s}` : '';
}

export interface ListParams {
  q?: string;
  unsorted?: boolean;
  review?: boolean;
  /** The server lists GIFs only unless told otherwise. */
  kind?: Kind | 'any';
  /** The trash instead of the library (needs the delete scope). */
  trash?: boolean;
  sort?: 'new' | 'old' | 'used';
  limit?: number;
  cursor?: string | null;
}

export interface ReviewImportResult {
  added: number;
  already_in_review: number;
  not_found: string[];
  invalid: number;
}

export const api = {
  login: (username: string, password: string) =>
    request<{ user: { id: number; username: string } }>('POST', '/auth/login', { body: { username, password } }),
  logout: () => request<void>('POST', '/auth/logout'),
  /** Every other session is signed out; this one stays. */
  changePassword: (current: string, next: string) =>
    request<void>('POST', '/auth/password', { body: { current, new: next } }),
  listSessions: () => request<{ items: Session[] }>('GET', '/auth/sessions'),
  revokeSession: (id: string) => request<void>('DELETE', `/auth/sessions/${encodeURIComponent(id)}`),
  me: () => request<Me>('GET', '/me'),
  setPrefs: (prefs: Record<string, unknown>) => request<Me>('PATCH', '/me', { body: { prefs } }),
  stats: () => request<Stats>('GET', '/stats'),

  listGifs: (p: ListParams) => request<Page<Gif>>('GET', `/gifs${qs({ ...p })}`),
  getGif: (id: string) => request<Gif>('GET', `/gifs/${id}`),
  unsortedNext: (after: string | undefined, sort: 'new' | 'old') =>
    request<{ item: Gif | null; remaining: number; total: number }>('GET', `/gifs/unsorted/next${qs({ after, sort })}`),
  reviewNext: (after: string | undefined, sort: 'new' | 'old') =>
    request<{ item: Gif | null; remaining: number; total: number }>('GET', `/gifs/review/next${qs({ after, sort })}`),
  patchGif: (id: string, body: { tags?: string[]; description?: string | null; review?: boolean }) =>
    request<Gif>('PATCH', `/gifs/${id}`, { body }),
  importReview: (text: string) => request<ReviewImportResult>('POST', '/gifs/review/import', { body: { text } }),
  setTags: (id: string, tags: string[]) => request<Gif>('PATCH', `/gifs/${id}`, { body: { tags } }),
  /** An empty string clears it. */
  setDescription: (id: string, description: string) =>
    request<Gif>('PATCH', `/gifs/${id}`, { body: { description: description || null } }),
  trash: (id: string) => request<void>('DELETE', `/gifs/${id}`),
  restore: (id: string) => request<Gif>('POST', `/gifs/${id}/restore`),
  /** A GIF was sent somewhere: feeds the "Most used" order. */
  useGif: (id: string) => request<void>('POST', `/gifs/${id}/use`),
  /** Start converting these formats now, so the link works at once for whoever opens it. */
  convert: (id: string, variants: ('gif' | 'preview_gif' | 'webm' | 'webp')[]) =>
    request<{ started: string[] }>('POST', `/gifs/${id}/convert`, { body: { variants } }),
  /** Purge everything in the trash now. Cannot be undone. */
  emptyTrash: () => request<{ purged: number }>('POST', '/gifs/trash/empty'),
  /** Drop every cached GIF/WebM/WebP conversion (admin). */
  clearCache: () => request<{ files: number; bytes: number }>('DELETE', '/cache'),
  /** Near-duplicates, grouped. `distance` is how many of the 64 poster-hash bits may differ (0 to 12). */
  duplicates: (p: { kind?: Kind | 'any'; distance?: number; limit?: number } = {}) =>
    request<Duplicates>('GET', `/gifs/duplicates${qs({ ...p })}`),
  /** All or nothing, at most 500 ids. */
  batch: (ids: string[], change: { add?: string[]; remove?: string[]; review?: boolean; trash?: boolean }) =>
    request<{ updated: number; not_found: string[] }>('POST', '/gifs/batch', { body: { ids, ...change } }),

  listTags: (p: { q?: string; sort?: 'recent' | 'popular' | 'alpha'; limit?: number }) =>
    request<Page<Tag>>('GET', `/tags${qs({ ...p })}`),
  suggest: (selected: string[], limit = 12) =>
    request<{ recent: Tag[]; related: Tag[] }>('GET', `/tags/suggest${qs({ selected: selected.join(','), limit })}`),

  renameTag: (name: string, to: string) =>
    request<Tag>('PATCH', `/tags/${encodeURIComponent(name)}`, { body: { name: to } }),
  mergeTag: (name: string, into: string) =>
    request<Tag>('POST', `/tags/${encodeURIComponent(name)}/merge`, { body: { into } }),
  deleteTag: (name: string) => request<void>('DELETE', `/tags/${encodeURIComponent(name)}`),
  listTagsPage: (p: { q?: string; sort?: 'recent' | 'popular' | 'alpha'; limit?: number; cursor?: string | null }) =>
    request<Page<Tag>>('GET', `/tags${qs({ ...p })}`),

  listKeys: (includeRevoked: boolean) =>
    request<{ items: ApiKey[] }>('GET', `/keys${qs({ include_revoked: includeRevoked })}`),
  /** Either a preset or an explicit list of scopes ("Custom"). */
  createKey: (b: { name: string; preset?: KeyPreset; scopes?: Scope[]; deny_tags?: string[]; rate_limit?: number | null; expires_in_days?: number }) =>
    request<ApiKey & { key: string }>('POST', '/keys', { body: b }),
  updateKey: (id: string, b: { name?: string; preset?: KeyPreset; deny_tags?: string[]; rate_limit?: number | null }) =>
    request<ApiKey>('PATCH', `/keys/${id}`, { body: b }),
  revokeKey: (id: string) => request<void>('DELETE', `/keys/${id}`),

  upload: (file: Blob, type: string, kind: UploadKind = 'gif') =>
    request<Gif>('POST', `/gifs${qs({ source: 'web', wait: 0, kind })}`, {
      raw: file,
      headers: { 'Content-Type': type || 'application/octet-stream' },
    }),
  searchProviders: () => request<{ items: SearchProvider[] }>('GET', '/search/providers'),
  search: (p: { provider: ProviderId; q?: string; cursor?: string | null; limit?: number }) =>
    request<Page<SearchItem>>('GET', `/search${qs({ ...p })}`),
  setProviderKey: (id: ProviderId, key: string | null) =>
    request<SearchProvider>('PUT', `/search/providers/${id}/key`, { body: { key } }),
  /** Download a search result into the library. It lands in Unsorted unless hashtags are given. */
  addFromSearch: (provider: ProviderId, item: SearchItem, tags: string[]) =>
    request<Gif>('POST', '/gifs', {
      body: {
        url: item.download.url,
        source: provider,
        source_id: item.id,
        description: item.title || undefined,
        tags: tags.length ? tags : undefined,
        wait: 0,
      },
    }),
  addUrl: (url: string, kind: UploadKind = 'gif') =>
    request<Gif>('POST', '/gifs', { body: { url, source: 'url', wait: 0, kind } }),
};

/** Media URLs are absolute (built from publicUrl); the UI always loads them from its own origin. */
export function mediaPath(url: string): string {
  try {
    const u = new URL(url, location.href);
    return u.pathname + u.search;
  } catch {
    return url;
  }
}
