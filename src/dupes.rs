//! Near-duplicate detection: GIFs whose posters have nearly the same dHash,
//! with the same kind, shape and length, are grouped, and each group names
//! the one to keep. Exact copies never get this far (uploads are deduplicated
//! by content); this finds the same clip encoded or scaled differently. The
//! dHash only sees brightness, so the stored ThumbHash, which carries colour,
//! must agree too: a recoloured version of a clip is not a duplicate.

use std::collections::HashMap;

/// What grouping needs to know about one GIF.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Candidate {
    pub id: String,
    pub phash: i64,
    pub kind: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub tag_count: i64,
    pub created_at: i64,
    pub thumbhash: Option<Vec<u8>>,
}

/// Default and largest Hamming distance between two dHashes that still
/// counts as "the same picture".
pub const DEFAULT_DISTANCE: u32 = 4;
pub const MAX_DISTANCE: u32 = 12;

/// A dHash with this few set (or unset) bits comes from a nearly flat poster
/// (a black or white frame): such posters all look alike, so they are left out.
const MIN_DETAIL_BITS: u32 = 4;

/// Widths over heights may differ by this factor (re-encodes round sizes).
const ASPECT_TOLERANCE: f64 = 1.1;

/// ThumbHashes: the average colour channels (0–63) may differ by this much,
/// and the detail coefficients (0–15) by this much on average.
const COLOUR_DC_TOLERANCE: i32 = 3;
const COLOUR_AC_TOLERANCE: f64 = 1.5;

/// One group: `keep` first, then the duplicates, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub keep: String,
    pub duplicates: Vec<String>,
}

/// The one to keep is the one with hashtags, then the earliest upload: later
/// uploads and untagged copies are the duplicates.
fn keep_order(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    (a.tag_count == 0).cmp(&(b.tag_count == 0)).then(a.created_at.cmp(&b.created_at)).then(a.id.cmp(&b.id))
}

fn detailed(h: i64) -> bool {
    let ones = (h as u64).count_ones();
    (MIN_DETAIL_BITS..=64 - MIN_DETAIL_BITS).contains(&ones)
}

/// Do two ThumbHashes show about the same colours? Its first three bytes hold
/// the average luminance and chroma (6 bits each); after the five header
/// bytes come the detail coefficients, two 4-bit values per byte. Those are
/// only compared when both hashes have the same layout (same length).
fn same_colours(a: &[u8], b: &[u8]) -> bool {
    if a.len() < 5 || b.len() < 5 {
        return true;
    }
    let header = |t: &[u8]| u32::from(t[0]) | u32::from(t[1]) << 8 | u32::from(t[2]) << 16;
    let (ha, hb) = (header(a), header(b));
    for shift in [0, 6, 12] {
        let (ca, cb) = (((ha >> shift) & 63) as i32, ((hb >> shift) & 63) as i32);
        if (ca - cb).abs() > COLOUR_DC_TOLERANCE {
            return false;
        }
    }
    if a.len() != b.len() || a.len() == 5 {
        return true;
    }
    let diff: u32 = a[5..]
        .iter()
        .zip(&b[5..])
        .map(|(x, y)| u32::from((x & 15).abs_diff(y & 15)) + u32::from((x >> 4).abs_diff(y >> 4)))
        .sum();
    f64::from(diff) / ((a.len() - 5) * 2) as f64 <= COLOUR_AC_TOLERANCE
}

fn similar(a: &Candidate, b: &Candidate, distance: u32) -> bool {
    if a.kind != b.kind || ((a.phash ^ b.phash) as u64).count_ones() > distance {
        return false;
    }
    if let (Some(aw), Some(ah), Some(bw), Some(bh)) = (a.width, a.height, b.width, b.height) {
        if aw > 0 && ah > 0 && bw > 0 && bh > 0 {
            let ra = aw as f64 / ah as f64;
            let rb = bw as f64 / bh as f64;
            if ra.max(rb) / ra.min(rb) > ASPECT_TOLERANCE {
                return false;
            }
        }
    }
    if let (Some(da), Some(db)) = (a.duration_ms, b.duration_ms) {
        // Within half a second or a fifth of the longer one.
        let (lo, hi) = (da.min(db), da.max(db));
        if hi - lo > 500.max(hi / 5) {
            return false;
        }
    }
    match (&a.thumbhash, &b.thumbhash) {
        (Some(ta), Some(tb)) => same_colours(ta, tb),
        _ => true,
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Group near-duplicates. Groups come newest first (by their latest upload).
///
/// Pairs are found through the pigeonhole principle: split the 64 bits into
/// `distance + 1` chunks; two hashes at most `distance` bits apart agree
/// exactly on at least one chunk. So only GIFs sharing a chunk are compared.
pub fn group(cands: &[Candidate], distance: u32) -> Vec<Group> {
    let distance = distance.min(MAX_DISTANCE);
    let idx: Vec<usize> = (0..cands.len()).filter(|&i| detailed(cands[i].phash)).collect();
    let mut parent: Vec<usize> = (0..cands.len()).collect();
    let chunks = distance as usize + 1;
    for c in 0..chunks {
        let (lo, hi) = (c * 64 / chunks, (c + 1) * 64 / chunks);
        let mask = if hi - lo == 64 { u64::MAX } else { ((1u64 << (hi - lo)) - 1) << lo };
        let mut buckets: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
        for &i in &idx {
            let key = (cands[i].kind.as_str(), cands[i].phash as u64 & mask);
            buckets.entry(key).or_default().push(i);
        }
        for members in buckets.values() {
            for (n, &a) in members.iter().enumerate() {
                for &b in &members[n + 1..] {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    if ra != rb && similar(&cands[a], &cands[b], distance) {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
    }

    let mut sets: HashMap<usize, Vec<usize>> = HashMap::new();
    for &i in &idx {
        let r = find(&mut parent, i);
        sets.entry(r).or_default().push(i);
    }
    let mut out: Vec<(i64, Group)> = sets
        .into_values()
        .filter(|m| m.len() > 1)
        .map(|mut m| {
            m.sort_by(|&a, &b| keep_order(&cands[a], &cands[b]));
            let keep = m.remove(0);
            m.sort_by_key(|&i| (cands[i].created_at, cands[i].id.clone()));
            let latest = m.iter().map(|&i| cands[i].created_at).max().unwrap_or(0);
            let group = Group {
                keep: cands[keep].id.clone(),
                duplicates: m.iter().map(|&i| cands[i].id.clone()).collect(),
            };
            (latest.max(cands[keep].created_at), group)
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.keep.cmp(&b.1.keep)));
    out.into_iter().map(|(_, g)| g).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 0x0F0F_3C3C_5A5A_A5A5;

    fn c(id: &str, phash: i64, tags: i64, at: i64) -> Candidate {
        Candidate {
            id: id.into(),
            phash,
            kind: "gif".into(),
            width: Some(320),
            height: Some(240),
            duration_ms: Some(2000),
            tag_count: tags,
            created_at: at,
            thumbhash: None,
        }
    }

    #[test]
    fn later_and_untagged_copies_are_the_duplicates() {
        let cands = vec![
            c("a", H, 0, 1),     // oldest but untagged
            c("b", H ^ 1, 2, 2), // tagged: kept
            c("c", H ^ 3, 1, 3), // tagged but later
            c("d", !H, 0, 4),    // a different picture
        ];
        assert_eq!(
            group(&cands, 4),
            vec![Group { keep: "b".into(), duplicates: vec!["a".into(), "c".into()] }]
        );
        // With no hashtags anywhere the oldest one stays.
        let cands = vec![c("x", H, 0, 5), c("y", H, 0, 3), c("z", H ^ 0b111, 0, 4)];
        assert_eq!(
            group(&cands, 4),
            vec![Group { keep: "y".into(), duplicates: vec!["z".into(), "x".into()] }]
        );
    }

    #[test]
    fn distance_kind_shape_length_and_detail_are_respected() {
        let far = H ^ 0b1_1111; // five bits apart
        assert!(group(&[c("a", H, 0, 1), c("b", far, 0, 2)], 4).is_empty());
        assert_eq!(group(&[c("a", H, 0, 1), c("b", far, 0, 2)], 5).len(), 1);

        let mut video = c("v", H, 0, 2);
        video.kind = "video".into();
        assert!(group(&[c("a", H, 0, 1), video], 4).is_empty());

        let mut wide = c("w", H, 0, 2);
        wide.width = Some(480);
        assert!(group(&[c("a", H, 0, 1), wide], 4).is_empty());

        let mut long = c("l", H, 0, 2);
        long.duration_ms = Some(5000);
        assert!(group(&[c("a", H, 0, 1), long], 4).is_empty());

        // Same brightness pattern in other colours (thumbhashes of a testsrc2 clip and of a hue-shifted one).
        let th = |hex: &str| {
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect::<Vec<u8>>()
        };
        let original = "53180a2d8a7685788088887d78a77875bf69092b6a";
        let reencoded = "53180a2d8a7685788088787d78a77875bf69092b6a";
        let recoloured = "55270a25929b948c7098688f77b77873077bf8a985";
        let (mut x, mut y, mut z) = (c("x", H, 0, 1), c("y", H, 0, 2), c("z", H, 0, 3));
        (x.thumbhash, y.thumbhash, z.thumbhash) =
            (Some(th(original)), Some(th(reencoded)), Some(th(recoloured)));
        assert_eq!(group(&[x, y, z], 4), vec![Group { keep: "x".into(), duplicates: vec!["y".into()] }]);

        // Flat posters (all bits equal) are never matched.
        assert!(group(&[c("a", 0, 0, 1), c("b", 0, 0, 2)], 4).is_empty());
        assert!(group(&[c("a", -1, 0, 1), c("b", -1, 0, 2)], 4).is_empty());
    }

    #[test]
    fn groups_are_newest_first_and_chains_join() {
        let other = 0x7777_1111_2222_4444;
        let cands = vec![
            c("a", H, 0, 1),
            c("b", H ^ 0b1111, 0, 2), // 4 from a
            c("c", H ^ 0xFF, 0, 3),   // 4 from b, 8 from a: joined through b
            c("p", other, 0, 10),
            c("q", other, 0, 11),
        ];
        let g = group(&cands, 4);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].keep, "p");
        assert_eq!(g[1], Group { keep: "a".into(), duplicates: vec!["b".into(), "c".into()] });
    }
}
