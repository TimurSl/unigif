//! Still frames of a stored item, for looking at it without playing it: one
//! frame at every tenth of an animation or video (10 %, 20 %, … 100 %), or
//! the single frame of a still image. Used by the MCP server so an AI can tag
//! an item from what it shows.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};

use super::ffmpeg::{input, Ffmpeg};
use super::{fit_long_edge, probe};
use crate::args;

/// Where the frames of an animated item are taken, in percent of its length.
pub const PERCENTS: [u8; 10] = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

/// Smallest and largest long edge a caller may ask for.
pub const MIN_EDGE: u32 = 64;
pub const MAX_EDGE: u32 = 1280;

#[derive(Debug, Clone)]
pub struct Frame {
    /// Position in percent of the length; `0` for the frame of a still image.
    pub percent: u8,
    /// Position in milliseconds from the start.
    pub at_ms: i64,
    pub jpeg: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Sampled {
    /// More than one frame: an animation or a video.
    pub animated: bool,
    pub duration_ms: i64,
    /// Size of the frames as returned.
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Frame>,
}

/// Take the frames of `full` (a stored `full.mp4`), each scaled to at most
/// `max_edge` on its long side (never upscaled). `tmp_dir` holds the one
/// temporary file the last frame needs.
pub async fn sample(
    ff: &Ffmpeg,
    full: &Path,
    tmp_dir: &Path,
    max_edge: u32,
    timeout: Duration,
) -> Result<Sampled> {
    let info = probe::probe(ff, full, Some("mov")).await.context("probing full.mp4")?;
    let (w, h) = fit_long_edge(info.width, info.height, max_edge.clamp(MIN_EDGE, MAX_EDGE));
    let scale = format!("scale={w}:{h}:flags=lanczos");
    let animated = info.estimated_frames() > 1 && info.duration_secs > 0.0;
    let duration_ms = if animated { info.duration_ms() } else { 0 };

    let frames = if animated {
        let mut out = Vec::with_capacity(PERCENTS.len());
        for p in PERCENTS {
            let at = info.duration_secs * f64::from(p) / 100.0;
            // A seek into the last frame's span (or past it) yields nothing:
            // the last frame is what is showing there.
            let jpeg = match p {
                100 => None,
                _ => frame_at(ff, full, at, &scale, timeout).await?,
            };
            let jpeg = match jpeg {
                Some(j) => j,
                None => last_frame(ff, full, &scale, tmp_dir, timeout).await?,
            };
            out.push(Frame { percent: p, at_ms: (at * 1000.0).round() as i64, jpeg });
        }
        out
    } else {
        let jpeg = match frame_at(ff, full, 0.0, &scale, timeout).await? {
            Some(j) => j,
            None => last_frame(ff, full, &scale, tmp_dir, timeout).await?,
        };
        vec![Frame { percent: 0, at_ms: 0, jpeg }]
    };
    Ok(Sampled { animated, duration_ms, width: w, height: h, frames })
}

/// The frame showing at `at` seconds, or `None` when the seek finds none.
async fn frame_at(
    ff: &Ffmpeg,
    full: &Path,
    at: f64,
    scale: &str,
    timeout: Duration,
) -> Result<Option<Vec<u8>>> {
    let mut a = args!["-an", "-ss", format!("{at:.3}")];
    a.extend(input(full, Some("mov")));
    a.extend(jpeg_args(scale));
    a.extend(args!["-frames:v", "1", "-f", "image2pipe", "-"]);
    // A seek that finds no frame ends cleanly with no output in ffmpeg 6, but
    // fails in ffmpeg 8 (the JPEG encoder is opened without a frame and
    // refuses the default limited-range format). Either way the caller falls
    // back to the last frame, which reports any real problem with the file.
    match ff.run(a, timeout).await {
        Ok(out) => Ok(is_jpeg(&out).then_some(out)),
        Err(e) => {
            tracing::debug!(error = ?e, at, "no frame at this position");
            Ok(None)
        }
    }
}

/// The last frame. Decoding starts at the keyframe before the final second
/// (not exactly there, so a long-lasting last frame of a slow GIF is not cut
/// away) and each frame overwrites the previous one in the output file.
async fn last_frame(
    ff: &Ffmpeg,
    full: &Path,
    scale: &str,
    tmp_dir: &Path,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let path = tmp_dir.join(format!("frame-{}.jpg", super::new_id()));
    let mut a = args!["-an", "-noaccurate_seek", "-sseof", "-1"];
    a.extend(input(full, Some("mov")));
    a.extend(jpeg_args(scale));
    a.extend(args!["-update", "1", "-f", "image2", &path]);
    let result = ff.run(a, timeout).await.context("extracting the last frame");
    let bytes = tokio::fs::read(&path).await;
    let _ = tokio::fs::remove_file(&path).await;
    result?;
    let bytes = bytes.context("reading the last frame")?;
    anyhow::ensure!(is_jpeg(&bytes), "the last frame came out empty");
    Ok(bytes)
}

fn jpeg_args(scale: &str) -> Vec<std::ffi::OsString> {
    args!["-vf", scale, "-c:v", "mjpeg", "-q:v", "3"]
}

fn is_jpeg(b: &[u8]) -> bool {
    b.len() > 3 && b[..3] == [0xFF, 0xD8, 0xFF]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_evenly_spaced_positions() {
        assert_eq!(PERCENTS.len(), 10);
        assert!(PERCENTS.windows(2).all(|w| w[1] - w[0] == 10));
        assert_eq!((PERCENTS[0], PERCENTS[9]), (10, 100));
    }

    #[test]
    fn jpeg_magic() {
        assert!(is_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(!is_jpeg(b""));
        assert!(!is_jpeg(b"GIF89a"));
    }
}
