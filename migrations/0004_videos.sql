-- Videos with sound. A "gif" item is stored silent (as before); a "video"
-- item keeps its audio track. Existing rows are all GIFs.
ALTER TABLE gifs ADD COLUMN kind TEXT NOT NULL DEFAULT 'gif' CHECK (kind IN ('gif', 'video'));
ALTER TABLE gifs ADD COLUMN has_audio INTEGER NOT NULL DEFAULT 0;

-- Listing one kind: the client GIF panel (kind=gif) and video panel (kind=video).
CREATE INDEX gifs_kind     ON gifs(kind, created_at DESC, id) WHERE deleted_at IS NULL;
CREATE INDEX gifs_kind_used ON gifs(kind, use_count DESC, created_at DESC, id) WHERE deleted_at IS NULL;
