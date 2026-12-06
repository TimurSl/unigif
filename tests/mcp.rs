//! The MCP server at `/api/v1/mcp`: protocol, keys and scopes, frames and tagging.
mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use common::*;
use serde_json::{json, Value};
use unigif::auth::{Scope, Scopes};

const MCP: &str = "/api/v1/mcp";

/// Send one JSON-RPC message with `token`; returns (status, body).
async fn rpc(h: &Harness, token: Option<&str>, msg: Value) -> (StatusCode, Value) {
    let mut req = h.req("POST", MCP, token, Some(msg));
    req.headers_mut().insert("accept", "application/json, text/event-stream".parse().unwrap());
    json(h.send(req).await).await
}

async fn call(h: &Harness, token: &str, tool: &str, args: Value) -> Value {
    let (s, v) = rpc(
        h,
        Some(token),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": tool, "arguments": args}}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["id"], 7);
    assert!(v["result"].is_object(), "{v}");
    v["result"].clone()
}

fn is_error(r: &Value) -> bool {
    r["isError"] == true
}

fn error_text(r: &Value) -> String {
    assert!(is_error(r), "expected a tool error: {r}");
    r["content"][0]["text"].as_str().unwrap().to_string()
}

/// The decoded JPEG frames of a `view_item` result.
fn images(r: &Value) -> Vec<Vec<u8>> {
    r["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .map(|c| {
            assert_eq!(c["mimeType"], "image/jpeg");
            base64::engine::general_purpose::STANDARD.decode(c["data"].as_str().unwrap()).unwrap()
        })
        .collect()
}

/// Width and height of a JPEG, read with ffprobe.
fn jpeg_size(h: &Harness, bytes: &[u8], name: &str) -> (u64, u64) {
    let path = h.dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    let v = probe(&path);
    let s = video_stream(&v);
    (s["width"].as_u64().unwrap(), s["height"].as_u64().unwrap())
}

#[tokio::test]
async fn handshake_and_tool_list_follow_the_key() {
    let h = Harness::new().await;
    let (s, v) = rpc(
        &h,
        Some(&h.token),
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}
        }}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["jsonrpc"], "2.0");
    assert_eq!(v["id"], 1);
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(v["result"]["serverInfo"]["name"], "unigif");
    assert!(v["result"]["capabilities"]["tools"].is_object());
    assert!(v["result"]["instructions"].as_str().unwrap().contains("view_item"));

    // An unknown version is offered the newest one.
    let (_, v) =
        rpc(&h, Some(&h.token), json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}))
            .await;
    assert_eq!(v["result"]["protocolVersion"], "2025-11-25");

    // Notifications are accepted without a body.
    let resp = h
        .send(h.req(
            "POST",
            MCP,
            Some(&h.token),
            Some(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
        ))
        .await;
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    assert!(bytes(resp).await.is_empty());

    let (_, v) = rpc(&h, Some(&h.token), json!({"jsonrpc": "2.0", "id": "p", "method": "ping"})).await;
    assert_eq!(v, json!({"jsonrpc": "2.0", "id": "p", "result": {}}));

    let names = |v: &Value| -> Vec<String> {
        v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let (_, v) = rpc(&h, Some(&h.token), json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).await;
    assert_eq!(names(&v), ["list_items", "view_item", "list_tags", "tag_item"]);
    for t in v["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].is_string());
    }

    // A read-only key is not offered tag_item, and cannot call it either.
    let read = h.mint(Scopes::from_slice(&[Scope::Read]), &[]).await;
    let (_, v) = rpc(&h, Some(&read), json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})).await;
    assert_eq!(names(&v), ["list_items", "view_item", "list_tags"]);
    let r = call(&h, &read, "tag_item", json!({"id": "AAAAAAAAAAAA", "add": ["x"]})).await;
    assert!(error_text(&r).contains("`tag` scope"));

    // A tag-only key (no read) only gets tag_item.
    let tagger = h.mint(Scopes::from_slice(&[Scope::Tag]), &[]).await;
    let (_, v) = rpc(&h, Some(&tagger), json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list"})).await;
    assert_eq!(names(&v), ["tag_item"]);
}

#[tokio::test]
async fn needs_a_key_and_speaks_json_rpc_errors() {
    let h = Harness::new().await;
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});

    let resp = h.send(h.req("POST", MCP, None, Some(init.clone()))).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(resp.headers()["www-authenticate"], "Bearer");
    let (s, _) = rpc(&h, Some("ugf_AAAAAAAA_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"), init.clone()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // The key may also come as X-API-Key.
    let req = Request::post(MCP)
        .header("x-api-key", &h.token)
        .header("content-type", "application/json")
        .body(Body::from(init.to_string()))
        .unwrap();
    assert_eq!(h.send(req).await.status(), StatusCode::OK);

    // A client that got a 401 may look for OAuth metadata: a plain 404, not the web app's page.
    for uri in ["/.well-known/oauth-protected-resource/api/v1/mcp", "/.well-known/oauth-authorization-server"]
    {
        let resp = h.send(Request::get(uri).body(Body::empty()).unwrap()).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{uri}");
    }

    // No server-sent event stream.
    let resp = h.send(h.req("GET", MCP, Some(&h.token), None)).await;
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    let req = Request::post(MCP)
        .header("authorization", format!("Bearer {}", h.token))
        .header("content-type", "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    let (s, v) = json(h.send(req).await).await;
    assert_eq!((s, v["error"]["code"].clone()), (StatusCode::BAD_REQUEST, json!(-32700)));

    let (s, v) = rpc(&h, Some(&h.token), json!({})).await;
    assert_eq!((s, v["error"]["code"].clone()), (StatusCode::BAD_REQUEST, json!(-32600)));
    let (s, v) =
        rpc(&h, Some(&h.token), json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"})).await;
    assert_eq!((s, v["error"]["code"].clone(), v["id"].clone()), (StatusCode::OK, json!(-32601), json!(9)));
    let (_, v) = rpc(
        &h,
        Some(&h.token),
        json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "nope", "arguments": {}}}),
    )
    .await;
    assert_eq!(v["error"]["code"], -32602);

    // A batch answers its requests and skips its notifications.
    let (s, v) = rpc(
        &h,
        Some(&h.token),
        json!([
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 1, "method": "ping"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}
        ]),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let ids: Vec<&Value> = v.as_array().unwrap().iter().map(|r| &r["id"]).collect();
    assert_eq!(ids, [&json!(1), &json!(2)]);

    // Bad arguments are tool errors the model can read and fix.
    let r = call(&h, &h.token, "list_items", json!({"limit": "ten"})).await;
    assert!(error_text(&r).contains("limit"));
    let r = call(&h, &h.token, "list_items", json!({"bogus": 1})).await;
    assert!(error_text(&r).contains("unknown argument"));
    let r = call(&h, &h.token, "view_item", json!({"id": "AAAAAAAAAAAA"})).await;
    assert!(error_text(&r).contains("no such GIF"));
    let r = call(&h, &h.token, "view_item", json!({})).await;
    assert!(error_text(&r).contains("id is required"));
}

#[tokio::test]
async fn an_animated_gif_is_ten_frames_across_its_length() {
    let h = Harness::new().await;
    // 3 s at 10 fps, 320×240: a moving test pattern, so every tenth looks different.
    let path = h.dir.path().join("long.gif");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=10:duration=3", path.to_str().unwrap()]);
    let (s, g) = h.add("?wait=30", std::fs::read(&path).unwrap()).await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    let id = g["id"].as_str().unwrap();

    let r = call(&h, &h.token, "view_item", json!({"id": id, "size": 160})).await;
    assert!(!is_error(&r), "{r}");
    let content = r["content"].as_array().unwrap();
    // An intro, then a label and an image per frame.
    assert_eq!(content.len(), 1 + 2 * 10);
    let intro = content[0]["text"].as_str().unwrap();
    assert!(intro.contains("An animated GIF") && intro.contains("3.0 s") && intro.contains(id), "{intro}");
    let labels: Vec<&str> = content.iter().skip(1).step_by(2).map(|c| c["text"].as_str().unwrap()).collect();
    assert_eq!(labels[0], "Frame at 10% (0.30 s):");
    assert_eq!(labels[4], "Frame at 50% (1.50 s):");
    assert_eq!(labels[9], "Frame at 100% (3.00 s):");

    let imgs = images(&r);
    assert_eq!(imgs.len(), 10);
    // Scaled to the requested long edge, aspect kept.
    assert_eq!(jpeg_size(&h, &imgs[0], "f0.jpg"), (160, 120));
    assert_eq!(jpeg_size(&h, &imgs[9], "f9.jpg"), (160, 120));
    // Different moments, different pictures.
    let distinct: std::collections::HashSet<&Vec<u8>> = imgs.iter().collect();
    assert_eq!(distinct.len(), 10);

    // Never enlarged: asking for more than the stored size gives the stored size.
    let r = call(&h, &h.token, "view_item", json!({"id": id, "size": 1280})).await;
    assert_eq!(jpeg_size(&h, &images(&r)[0], "big.jpg"), (320, 240));
}

#[tokio::test]
async fn a_slow_gif_still_gives_ten_frames() {
    let h = Harness::new().await;
    // Three frames of a second each: the later tenths all fall inside the
    // last frame, where a plain seek finds nothing.
    let path = h.dir.path().join("slow.gif");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=size=96x64:rate=1:duration=3", path.to_str().unwrap()]);
    let (s, g) = h.add("?wait=30", std::fs::read(&path).unwrap()).await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    let r = call(&h, &h.token, "view_item", json!({"id": g["id"]})).await;
    assert!(!is_error(&r), "{r}");
    assert_eq!(images(&r).len(), 10);
}

#[tokio::test]
async fn a_still_image_is_one_frame() {
    let h = Harness::new().await;
    let path = h.dir.path().join("still.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=size=200x100", "-frames:v", "1", path.to_str().unwrap()]);
    let (s, g) = h.add("?wait=30", std::fs::read(&path).unwrap()).await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    let r = call(&h, &h.token, "view_item", json!({"id": g["id"]})).await;
    assert!(!is_error(&r), "{r}");
    let imgs = images(&r);
    assert_eq!(imgs.len(), 1);
    assert_eq!(jpeg_size(&h, &imgs[0], "still.jpg"), (200, 100));
    let intro = r["content"][0]["text"].as_str().unwrap();
    assert!(intro.contains("A still image"), "{intro}");
    assert!(intro.contains(r#""animated":false"#), "{intro}");
}

#[tokio::test]
async fn a_video_is_ten_frames_and_mentions_its_sound() {
    let h = Harness::new().await;
    let clip = video_with_sound(h.dir.path(), "clip.mp4", "160x120", 4, "aac", 2);
    let (s, g) = h.add("?kind=video&wait=60", clip).await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    let r = call(&h, &h.token, "view_item", json!({"id": g["id"]})).await;
    assert!(!is_error(&r), "{r}");
    assert_eq!(images(&r).len(), 10);
    let intro = r["content"][0]["text"].as_str().unwrap();
    assert!(intro.starts_with("A video") && intro.contains("sound track"), "{intro}");

    // Videos are listed too (the REST list defaults to GIFs only).
    let r = call(&h, &h.token, "list_items", json!({"kind": "video"})).await;
    assert_eq!(r["structuredContent"]["items"][0]["id"], g["id"]);
}

#[tokio::test]
async fn tagging_from_the_unsorted_queue() {
    let h = Harness::new().await;
    let a = h.add_gif(1, "").await;
    let b = h.add_gif(2, "").await;
    let c = h.add_gif(3, "cat").await;
    let (a, b, c) = (a["id"].as_str().unwrap(), b["id"].as_str().unwrap(), c["id"].as_str().unwrap());

    let r = call(&h, &h.token, "list_items", json!({"unsorted": true})).await;
    let ids: Vec<&str> = r["structuredContent"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [b, a]);
    // The text content carries the same JSON for clients without structured output.
    let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, r["structuredContent"]);
    let first = &r["structuredContent"]["items"][0];
    assert_eq!(first["kind"], "gif");
    assert!(first.get("media").is_none() && first["width"].is_number());

    // Add: normalised, and the item leaves the unsorted queue.
    let r = call(
        &h,
        &h.token,
        "tag_item",
        json!({"id": a, "add": ["#Cat", "funny"], "description": "A cat falls over"}),
    )
    .await;
    assert!(!is_error(&r), "{r}");
    assert_eq!(r["structuredContent"]["tags"], json!(["cat", "funny"]));
    assert_eq!(r["structuredContent"]["description"], "A cat falls over");
    let r = call(&h, &h.token, "list_items", json!({"unsorted": true})).await;
    assert_eq!(r["structuredContent"]["items"].as_array().unwrap().len(), 1);

    // Remove and set.
    let r = call(&h, &h.token, "tag_item", json!({"id": a, "remove": ["funny"]})).await;
    assert_eq!(r["structuredContent"]["tags"], json!(["cat"]));
    let r =
        call(&h, &h.token, "tag_item", json!({"id": b, "set": ["dog", "happy"], "description": null})).await;
    assert_eq!(r["structuredContent"]["tags"], json!(["dog", "happy"]));

    // Search and the hashtag list.
    let r = call(&h, &h.token, "list_items", json!({"query": "cat"})).await;
    let mut ids: Vec<&str> = r["structuredContent"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    ids.sort();
    let mut want = vec![a, c];
    want.sort();
    assert_eq!(ids, want);
    let r = call(&h, &h.token, "list_tags", json!({})).await;
    assert_eq!(r["structuredContent"]["tags"][0], json!({"name": "cat", "count": 2}));
    let r = call(&h, &h.token, "list_tags", json!({"prefix": "ha", "sort": "alpha"})).await;
    assert_eq!(r["structuredContent"]["tags"], json!([{"name": "happy", "count": 1}]));

    // Mistakes come back as readable tool errors.
    let r = call(&h, &h.token, "tag_item", json!({"id": a, "add": ["bad tag!"]})).await;
    assert!(error_text(&r).contains("letters, digits and underscores"));
    let r = call(&h, &h.token, "tag_item", json!({"id": a, "set": ["x"], "add": ["y"]})).await;
    assert!(error_text(&r).contains("not both"));
    let r = call(&h, &h.token, "tag_item", json!({"id": a})).await;
    assert!(error_text(&r).contains("nothing to change"));
}

#[tokio::test]
async fn hidden_hashtags_stay_hidden() {
    let h = Harness::new().await;
    let secret = h.add_gif(1, "private").await;
    let open = h.add_gif(2, "public").await;
    let key = h.mint(Scopes::from_slice(&[Scope::Read, Scope::Tag]), &["private"]).await;

    let r = call(&h, &key, "list_items", json!({})).await;
    let ids: Vec<&Value> =
        r["structuredContent"]["items"].as_array().unwrap().iter().map(|i| &i["id"]).collect();
    assert_eq!(ids, [&open["id"]]);
    let r = call(&h, &key, "view_item", json!({"id": secret["id"]})).await;
    assert!(error_text(&r).contains("no such GIF"));
    let r = call(&h, &key, "tag_item", json!({"id": secret["id"], "add": ["x"]})).await;
    assert!(is_error(&r));
    let r = call(&h, &key, "tag_item", json!({"id": open["id"], "add": ["private"]})).await;
    assert!(error_text(&r).contains("may not use that hashtag"));
    let r = call(&h, &key, "list_tags", json!({})).await;
    assert_eq!(r["structuredContent"]["tags"], json!([{"name": "public", "count": 1}]));
}

#[tokio::test]
async fn mcp_tag_item_puts_items_into_review_list() {
    let h = Harness::new().await;
    let a = h.add_gif(1, "").await;
    let b = h.add_gif(2, "cat").await;
    let clip = video_with_sound(h.dir.path(), "clip.mp4", "160x120", 2, "aac", 1);
    let (s, v) = h.add("?kind=video&wait=60", clip).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (a, b, v) = (a["id"].as_str().unwrap(), b["id"].as_str().unwrap(), v["id"].as_str().unwrap());

    // Nothing in review initially.
    let (_, st) = h.call("GET", "/api/v1/stats", None).await;
    assert_eq!(st["review"], 0);

    // Failed MCP tag_item must not put the item in review.
    let r = call(&h, &h.token, "tag_item", json!({"id": b, "add": ["bad tag!"]})).await;
    assert!(is_error(&r));
    let (_, g) = h.call("GET", &format!("/api/v1/gifs/{b}"), None).await;
    assert!(g["review_at"].is_null());

    // Tagging via MCP (add, set, description) marks each item for review.
    let r = call(&h, &h.token, "tag_item", json!({"id": a, "add": ["cat"], "description": "kitty"})).await;
    assert!(!is_error(&r), "{r}");
    let r = call(&h, &h.token, "tag_item", json!({"id": b, "set": ["dog"]})).await;
    assert!(!is_error(&r), "{r}");
    let r = call(&h, &h.token, "tag_item", json!({"id": v, "add": ["sound"]})).await;
    assert!(!is_error(&r), "{r}");

    let (_, st) = h.call("GET", "/api/v1/stats", None).await;
    assert_eq!(st["review"], 3);

    // Default kind=gif hides videos; kind=any includes them.
    let (_, gifs_only) = h.call("GET", "/api/v1/gifs?review=true", None).await;
    assert_eq!(gifs_only["items"].as_array().unwrap().len(), 2);
    let (_, all_review) = h.call("GET", "/api/v1/gifs?review=true&kind=any", None).await;
    assert_eq!(all_review["items"].as_array().unwrap().len(), 3);
    assert!(all_review["items"][0]["review_at"].is_string());

    // review/next walks all kinds.
    let (_, n1) = h.call("GET", "/api/v1/gifs/review/next", None).await;
    assert_eq!(n1["total"], 3);
    assert_eq!(n1["remaining"], 2);
    let first_id = n1["item"]["id"].as_str().unwrap();
    let (_, n2) = h.call("GET", &format!("/api/v1/gifs/review/next?after={first_id}"), None).await;
    assert_eq!(n2["remaining"], 1);
}
