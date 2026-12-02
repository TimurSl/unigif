//! Videos: items added with `kind=video` keep their sound, have their own
//! limits, and are listed apart from GIFs.
mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::Value;

async fn add_video(h: &Harness, query: &str, bytes: Vec<u8>) -> Value {
    let (status, v) = h.add(query, bytes).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    assert_eq!(v["status"], "ready", "{v}");
    v
}

fn secs(v: &Value) -> f64 {
    v["format"]["duration"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_video_keeps_its_sound() {
    let h = Harness::new().await;
    let src = video_with_sound(h.dir.path(), "clip.mp4", "320x240", 8, "aac", 1);
    let v = add_video(&h, "?kind=video&wait=60", src).await;
    assert_eq!(v["kind"], "video");
    assert_eq!(v["has_audio"], true);
    let id = v["id"].as_str().unwrap();

    let full = probe(&media_path(&h, id, "full.mp4"));
    let audio = audio_stream(&full).expect("full.mp4 keeps the sound");
    assert_eq!(audio["codec_name"], "aac");
    assert_eq!(video_stream(&full)["codec_name"], "h264");
    assert!((secs(&full) - 8.0).abs() < 0.5, "{}", secs(&full));

    // The preview is silent and covers only the first seconds.
    let preview = probe(&media_path(&h, id, "preview.mp4"));
    assert!(audio_stream(&preview).is_none());
    let limit = h.app.cfg.video.preview_secs as f64;
    assert!(secs(&preview) <= limit + 0.5, "preview is {} s", secs(&preview));
    assert!(media_path(&h, id, "poster.webp").exists());
}

#[tokio::test]
async fn non_aac_sound_is_re_encoded_to_aac() {
    let h = Harness::new().await;
    let src = video_with_sound(h.dir.path(), "clip.webm", "160x120", 2, "libopus", 2);
    let v = add_video(&h, "?kind=video&wait=60", src).await;
    let full = probe(&media_path(&h, v["id"].as_str().unwrap(), "full.mp4"));
    assert_eq!(audio_stream(&full).unwrap()["codec_name"], "aac");
    assert_eq!(video_stream(&full)["codec_name"], "h264");
}

#[tokio::test]
async fn a_gif_still_drops_the_sound() {
    let h = Harness::new().await;
    let src = video_with_sound(h.dir.path(), "clip.mp4", "160x120", 2, "aac", 3);
    let v = add_video(&h, "?wait=60", src).await;
    assert_eq!((v["kind"].as_str(), v["has_audio"].as_bool()), (Some("gif"), Some(false)));
    assert!(audio_stream(&probe(&media_path(&h, v["id"].as_str().unwrap(), "full.mp4"))).is_none());
}

#[tokio::test]
async fn auto_makes_a_video_only_of_a_file_with_sound() {
    let h = Harness::new().await;
    let with_sound = video_with_sound(h.dir.path(), "a.mp4", "160x120", 2, "aac", 4);
    assert_eq!(add_video(&h, "?kind=auto&wait=60", with_sound).await["kind"], "video");
    let gif = gif(h.dir.path(), "a.gif", "96x64", 5);
    assert_eq!(add_video(&h, "?kind=auto&wait=60", gif).await["kind"], "gif");
}

#[tokio::test]
async fn kind_is_validated() {
    let h = Harness::new().await;
    let (s, v) = h.add("?kind=video", gif(h.dir.path(), "a.gif", "96x64", 6)).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{v}");
    let (s, _) = h.add("?kind=movie", gif(h.dir.path(), "b.gif", "96x64", 7)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = h.call("GET", "/api/v1/gifs?kind=all", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn videos_have_their_own_length_limit() {
    let h = Harness::with(|c| {
        c.media.max_duration_secs = 3;
        c.video.max_duration_secs = 10;
    })
    .await;
    let src = video_with_sound(h.dir.path(), "long.mp4", "64x48", 6, "aac", 8);
    let (s, v) = h.add("?wait=60", src.clone()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "too long for a GIF: {v}");
    add_video(&h, "?kind=video&wait=60", src).await;
    let too_long = video_with_sound(h.dir.path(), "longer.mp4", "64x48", 12, "aac", 9);
    let (s, v) = h.add("?kind=video", too_long).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
}

#[tokio::test]
async fn lists_show_gifs_unless_asked_for_videos() {
    let h = Harness::new().await;
    let g = h.add_gif(1, "cat").await;
    let src = video_with_sound(h.dir.path(), "v.mp4", "160x120", 2, "aac", 10);
    let v = add_video(&h, "?kind=video&tags=cat&wait=60", src).await;
    let (gid, vid) = (g["id"].as_str().unwrap().to_string(), v["id"].as_str().unwrap().to_string());

    let (_, page) = h.call("GET", "/api/v1/gifs", None).await;
    assert_eq!(Harness::ids(&page), vec![gid.clone()], "the default stays GIFs only");
    let (_, page) = h.call("GET", "/api/v1/gifs?q=cat&kind=gif", None).await;
    assert_eq!(Harness::ids(&page), vec![gid.clone()]);
    let (_, page) = h.call("GET", "/api/v1/gifs?q=cat&kind=video&sort=used", None).await;
    assert_eq!(Harness::ids(&page), vec![vid.clone()]);
    let (_, page) = h.call("GET", "/api/v1/gifs?kind=any", None).await;
    assert_eq!(Harness::ids(&page), vec![vid.clone(), gid.clone()]);
    // By id, a video is found like any item.
    let (s, one) = h.call("GET", &format!("/api/v1/gifs/{vid}"), None).await;
    assert_eq!((s, one["kind"].as_str()), (StatusCode::OK, Some("video")));
}

#[tokio::test]
async fn a_videos_webm_keeps_the_sound_and_its_page_does_not_autoplay() {
    let h = Harness::new().await;
    let src = video_with_sound(h.dir.path(), "v.mp4", "160x120", 2, "aac", 11);
    let v = add_video(&h, "?kind=video&wait=60", src).await;
    let id = v["id"].as_str().unwrap();

    let resp = h.send(h.get(&format!("/m/{id}/full.webm"))).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let webm = h.dir.path().join("out.webm");
    std::fs::write(&webm, bytes(resp).await).unwrap();
    assert_eq!(audio_stream(&probe(&webm)).unwrap()["codec_name"], "opus");

    let resp = h.send(h.get(&format!("/g/{id}"))).await;
    let page = String::from_utf8(bytes(resp).await).unwrap();
    assert!(page.contains("<title>Video</title>"), "{page}");
    assert!(!page.contains("muted") && !page.contains("autoplay"), "{page}");
}

#[tokio::test]
async fn an_export_remembers_which_items_are_videos() {
    let a = Harness::new().await;
    let src = video_with_sound(a.dir.path(), "v.mp4", "160x120", 2, "aac", 12);
    add_video(&a, "?kind=video&tags=clip&wait=60", src).await;
    a.add_gif(1, "loop").await;
    let zip = a.dir.path().join("library.zip");
    unigif::export::export(&a.app, &zip).await.unwrap();

    let b = Harness::new().await;
    let opts = unigif::import::Options { dir: zip, tags_from_folders: false, kind: Default::default() };
    let r = unigif::import::run(&b.app, &opts).await.unwrap();
    assert_eq!((r.added, r.failed), (2, 0));
    let (_, page) = b.call("GET", "/api/v1/gifs?kind=video", None).await;
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0]["tags"][0].as_str(), items[0]["has_audio"].as_bool()), (Some("clip"), Some(true)));
    let (_, page) = b.call("GET", "/api/v1/gifs?kind=gif", None).await;
    assert_eq!(page["items"][0]["tags"][0], "loop");
}
