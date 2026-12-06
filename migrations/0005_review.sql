-- Items tagged through MCP (or imported into the review list) wait for the
-- owner to check their hashtags and description.
ALTER TABLE gifs ADD COLUMN review_at INTEGER;

CREATE INDEX gifs_review ON gifs(created_at DESC, id) WHERE review_at IS NOT NULL AND deleted_at IS NULL;
