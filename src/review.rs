//! Review list parsing and bulk import from URLs or GIF IDs.

use std::collections::{HashMap, HashSet};

use sqlx::QueryBuilder;
use url::Url;

use crate::db::gifs::Visibility;
use crate::db::{begin_write, Db};
use crate::media;

pub const MAX_IMPORT: usize = 50_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedList {
    pub ids: Vec<String>,
    pub invalid: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportOutcome {
    pub added: usize,
    pub already_in_review: usize,
    pub not_found: Vec<String>,
    pub updated_ids: Vec<String>,
}

/// Extract a 12-char Unigif ID from a bare ID or a Unigif URL (`?gif=<id>`,
/// `/g/<id>[.ext]`, `/m/<id>/…`, `/api/v1/gifs/<id>`).
pub fn extract_id(token: &str) -> Option<String> {
    let trimmed = token.trim().trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | ',' | ';'));
    if trimmed.is_empty() {
        return None;
    }
    if media::valid_id(trimmed) {
        return Some(trimmed.to_string());
    }
    let parsed = if trimmed.starts_with('/') {
        Url::parse(&format!("https://example.invalid{trimmed}")).ok()?
    } else {
        Url::parse(trimmed).ok()?
    };

    for (k, v) in parsed.query_pairs() {
        if k == "gif" && media::valid_id(&v) {
            return Some(v.into_owned());
        }
    }

    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    match segments.as_slice() {
        ["g", slug] => {
            let id = match slug.split_once('.') {
                Some((id, ext))
                    if matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "gif" | "webm" | "webp") =>
                {
                    id
                }
                _ => slug,
            };
            media::valid_id(id).then(|| id.to_string())
        }
        ["m", id, ..] if media::valid_id(id) => Some((*id).to_string()),
        ["api", "v1", "gifs", id] if media::valid_id(id) => Some((*id).to_string()),
        _ => None,
    }
}

/// Parse lines of URLs or IDs (skipping blank lines and `#` comments).
/// Deduplicates IDs while preserving first-seen order. Counts non-empty,
/// non-comment lines that yield zero valid IDs as `invalid`.
pub fn parse_ids(text: &str) -> ParsedList {
    let mut out = ParsedList::default();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut found_on_line = false;
        for tok in trimmed.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()) {
            if let Some(id) = extract_id(tok) {
                found_on_line = true;
                if seen.insert(id.clone()) {
                    out.ids.push(id);
                }
            }
        }
        if !found_on_line {
            out.invalid += 1;
        }
    }
    out
}

/// Mark existing, non-trashed, visible GIFs from `ids` as awaiting review.
pub async fn import_ids(
    db: &Db,
    ids: &[String],
    vis: &Visibility,
    now: i64,
) -> Result<ImportOutcome, sqlx::Error> {
    let mut unique = Vec::with_capacity(ids.len());
    let mut seen = HashSet::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id.clone()) {
            unique.push(id.clone());
        }
    }

    let mut outcome = ImportOutcome::default();
    if unique.is_empty() {
        return Ok(outcome);
    }

    let mut tx = begin_write(db).await?;
    let mut existing: HashMap<String, Option<i64>> = HashMap::with_capacity(unique.len());
    for chunk in unique.chunks(500) {
        let mut qb = QueryBuilder::new(
            "SELECT g.id, g.review_at FROM gifs g WHERE g.deleted_at IS NULL AND g.id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(id.clone());
        }
        qb.push(")");
        vis.push_clause(&mut qb, "g");
        let rows: Vec<(String, Option<i64>)> = qb.build_query_as().fetch_all(&mut *tx).await?;
        for (id, review_at) in rows {
            existing.insert(id, review_at);
        }
    }

    let mut to_add = Vec::new();
    for id in unique {
        match existing.get(&id) {
            None => outcome.not_found.push(id),
            Some(Some(_)) => outcome.already_in_review += 1,
            Some(None) => to_add.push(id),
        }
    }

    for chunk in to_add.chunks(500) {
        let mut qb = QueryBuilder::new("UPDATE gifs SET review_at = ");
        qb.push_bind(now);
        qb.push(" WHERE deleted_at IS NULL AND review_at IS NULL AND id IN (");
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(id.clone());
        }
        qb.push(")");
        qb.build().execute(&mut *tx).await?;
    }
    tx.commit().await?;

    outcome.added = to_add.len();
    outcome.updated_ids = to_add;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_ids_from_urls_and_bare_ids() {
        assert_eq!(
            extract_id("https://gifs.zenisoft.net.ua/?gif=13VDFm7us4TB").as_deref(),
            Some("13VDFm7us4TB")
        );
        assert_eq!(
            extract_id("https://gifs.zenisoft.net.ua/unsorted?foo=1&gif=1gAJ7qn27YxW#top").as_deref(),
            Some("1gAJ7qn27YxW")
        );
        assert_eq!(extract_id("https://example.com/g/1gJHH8qc8Bcu").as_deref(), Some("1gJHH8qc8Bcu"));
        assert_eq!(extract_id("https://example.com/g/1gJHH8qc8Bcu.mp4").as_deref(), Some("1gJHH8qc8Bcu"));
        assert_eq!(extract_id("/g/1gJHH8qc8Bcu.WEBP").as_deref(), Some("1gJHH8qc8Bcu"));
        assert_eq!(
            extract_id("https://example.com/m/1jHpKyMtHxRj/full.mp4").as_deref(),
            Some("1jHpKyMtHxRj")
        );
        assert_eq!(
            extract_id("https://example.com/api/v1/gifs/1LejEwv4VjHZ").as_deref(),
            Some("1LejEwv4VjHZ")
        );
        assert_eq!(extract_id("1oQfqK3YgWcP").as_deref(), Some("1oQfqK3YgWcP"));
        assert_eq!(extract_id("\"1oQfqK3YgWcP\",").as_deref(), Some("1oQfqK3YgWcP"));
        assert_eq!(extract_id("https://example.com/?gif=short"), None);
        assert_eq!(extract_id("https://example.com/g/not-a-valid-id"), None);
        assert_eq!(extract_id("not a gif link"), None);
    }

    #[test]
    fn parses_lines_dedupes_and_counts_invalid() {
        let input = "\n# comment line\nhttps://gifs.zenisoft.net.ua/?gif=13VDFm7us4TB\nhttps://gifs.zenisoft.net.ua/?gif=13VDFm7us4TB\n1gAJ7qn27YxW, /g/1gJHH8qc8Bcu.gif\nnot valid at all\nhttps://example.com/?gif=bad\n";
        let parsed = parse_ids(input);
        assert_eq!(parsed.ids, vec!["13VDFm7us4TB", "1gAJ7qn27YxW", "1gJHH8qc8Bcu"]);
        assert_eq!(parsed.invalid, 2);
    }
}
