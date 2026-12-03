//! `POST /api/v1/mcp`: a Model Context Protocol server, so an AI assistant
//! can look through the library and tag what it sees.
//!
//! Streamable HTTP transport, stateless: every JSON-RPC message is one POST
//! answered with `application/json` (no server-sent events, no session id;
//! `GET` is 405 as the transport allows). It sits behind the ordinary API
//! middleware, so it takes the same API keys (`Authorization: Bearer ugf_…`
//! or `X-API-Key`), scopes, hidden hashtags and rate limits as the REST API.
//! Each tool calls the REST handler it mirrors, so the rules cannot drift.
//!
//! Tools: `list_items`, `view_item` (frames at 10 %, 20 %, … 100 % of an
//! animation or video, the one frame of a still image), `tag_item` and
//! `list_tags`. A key only sees the tools its scopes allow.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Map, Value};

use super::extract::{ApiJson, ApiQuery};
use super::types::GifObject;
use super::{gifs, tags as tag_api};
use crate::app::App;
use crate::auth::{Auth, Principal, Scope};
use crate::error::ApiError;
use crate::media::{self, frames};

/// Newest first. An `initialize` asking for one of these gets it back;
/// anything else is offered the newest.
const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "\
Unigif is a hashtag-first library of GIFs and short videos. Every item should carry hashtags; \
an item without any is \"unsorted\". To tag:
1. `list_items` with `unsorted: true` finds items that still need hashtags.
2. `view_item` shows an item: ten frames (at 10%, 20%, ... 100% of its length) for an animation \
or video, one image for a still.
3. `list_tags` shows the hashtags already in use. Reuse them where they fit, so searches stay \
consistent, and add new ones only for what they do not cover.
4. `tag_item` adds hashtags (and optionally a short description, used as alt text).
Hashtags are lower-case letters, digits and underscores, at most 64 characters, at most 32 per \
item; a leading # is optional. Typical hashtags name the subject (cat, dog), the action \
(dancing, facepalm), the emotion or reaction (happy, shocked, thumbs_up) and the source \
(a film or show) when it is recognisable.";

// JSON-RPC error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

const DEFAULT_EDGE: u32 = 512;
const MAX_LIST: u64 = 50;

/// `POST /mcp`: one JSON-RPC message, or a batch of them.
pub async fn post(State(app): State<App>, Auth(p): Auth, body: Bytes) -> Response {
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return reply(StatusCode::BAD_REQUEST, error(Value::Null, PARSE_ERROR, &e.to_string())),
    };
    match msg {
        Value::Array(batch) if batch.is_empty() => {
            reply(StatusCode::BAD_REQUEST, error(Value::Null, INVALID_REQUEST, "empty batch"))
        }
        Value::Array(batch) => {
            let mut out = Vec::new();
            for m in batch {
                if let Some(r) = handle(&app, &p, m).await {
                    out.push(r);
                }
            }
            if out.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                reply(StatusCode::OK, Value::Array(out))
            }
        }
        m => match handle(&app, &p, m).await {
            None => StatusCode::ACCEPTED.into_response(),
            Some(r) => {
                // A message that was not a request at all has no id to answer.
                let status = if r["error"]["code"] == INVALID_REQUEST || r["error"]["code"] == PARSE_ERROR {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::OK
                };
                reply(status, r)
            }
        },
    }
}

fn reply(status: StatusCode, v: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Answer one message. Notifications and responses get no answer (`None`).
async fn handle(app: &App, p: &Principal, msg: Value) -> Option<Value> {
    let Value::Object(m) = msg else {
        return Some(error(Value::Null, INVALID_REQUEST, "a JSON-RPC message must be an object"));
    };
    let id = m.get("id").cloned();
    if m.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error(id.unwrap_or(Value::Null), INVALID_REQUEST, "jsonrpc must be \"2.0\""));
    }
    let Some(method) = m.get("method").and_then(Value::as_str) else {
        // A response from the client (we never send requests): nothing to do.
        if id.is_some() && (m.contains_key("result") || m.contains_key("error")) {
            return None;
        }
        return Some(error(id.unwrap_or(Value::Null), INVALID_REQUEST, "missing method"));
    };
    let Some(id) = id else {
        // Notifications (`notifications/initialized`, `notifications/cancelled`, …).
        return None;
    };
    if !(id.is_string() || id.is_number()) {
        return Some(error(Value::Null, INVALID_REQUEST, "id must be a string or a number"));
    }
    let params = m.get("params").cloned().unwrap_or(Value::Object(Map::new()));
    Some(match method {
        "initialize" => result(id, initialize(&params)),
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({ "tools": tool_list(p) })),
        "tools/call" => match call_tool(app, p, &params).await {
            Ok(r) => result(id, r),
            Err((code, msg)) => error(id, code, &msg),
        },
        other => error(id, METHOD_NOT_FOUND, &format!("method {other:?} is not supported")),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "unigif", "title": "Unigif", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

// ---------------------------------------------------------------------------
// Tool definitions
// ---------------------------------------------------------------------------

struct Tool {
    name: &'static str,
    scope: Scope,
    def: fn() -> Value,
}

const TOOLS: [Tool; 4] = [
    Tool { name: "list_items", scope: Scope::Read, def: list_items_def },
    Tool { name: "view_item", scope: Scope::Read, def: view_item_def },
    Tool { name: "list_tags", scope: Scope::Read, def: list_tags_def },
    Tool { name: "tag_item", scope: Scope::Tag, def: tag_item_def },
];

fn tool_list(p: &Principal) -> Vec<Value> {
    TOOLS.iter().filter(|t| p.has(t.scope)).map(|t| (t.def)()).collect()
}

fn list_items_def() -> Value {
    json!({
        "name": "list_items",
        "title": "List items",
        "description": "List or search the library's GIFs and videos, newest first. Use `unsorted: true` \
            for items that have no hashtags yet. Returns each item's id, kind, current hashtags, \
            description, size and length, plus `next_cursor` for the next page.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "unsorted": { "type": "boolean", "description": "Only items without hashtags.", "default": false },
                "query": { "type": "string", "description": "Hashtag search: `cat funny` needs both, `-dog` excludes one; the last word matches as a prefix." },
                "kind": { "type": "string", "enum": ["any", "gif", "video"], "default": "any" },
                "sort": { "type": "string", "enum": ["new", "old", "used"], "default": "new" },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST, "default": 20 },
                "cursor": { "type": "string", "description": "`next_cursor` of the previous page." }
            },
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

fn view_item_def() -> Value {
    json!({
        "name": "view_item",
        "title": "View item",
        "description": "Look at one item. An animated GIF or a video comes back as 10 JPEG frames taken at \
            10%, 20%, ... 100% of its length, each labelled with its position; a still image comes back \
            as 1 JPEG. Also returns the item's current hashtags and description.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "The item's id (12 characters)." },
                "size": {
                    "type": "integer", "minimum": frames::MIN_EDGE, "maximum": frames::MAX_EDGE, "default": DEFAULT_EDGE,
                    "description": "Longest side of each frame in pixels. Frames are never enlarged."
                }
            },
            "required": ["id"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

fn list_tags_def() -> Value {
    json!({
        "name": "list_tags",
        "title": "List hashtags",
        "description": "The hashtags already in use, with how many items carry each. Prefer these over \
            inventing near-synonyms.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "prefix": { "type": "string", "description": "Only hashtags starting with this." },
                "sort": { "type": "string", "enum": ["popular", "recent", "alpha"], "default": "popular" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 200 },
                "cursor": { "type": "string" }
            },
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

fn tag_item_def() -> Value {
    json!({
        "name": "tag_item",
        "title": "Tag item",
        "description": "Change an item's hashtags and/or description. `add` and `remove` edit the current \
            hashtags; `set` replaces all of them instead (do not combine it with add/remove). \
            `description` is a short plain-text caption used as alt text; an empty string clears it. \
            Returns the item as it is afterwards.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "add": { "type": "array", "items": { "type": "string" }, "description": "Hashtags to add." },
                "remove": { "type": "array", "items": { "type": "string" }, "description": "Hashtags to remove." },
                "set": { "type": "array", "items": { "type": "string" }, "description": "Replace all hashtags with these." },
                "description": { "type": ["string", "null"], "maxLength": 2000 }
            },
            "required": ["id"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }
    })
}

// ---------------------------------------------------------------------------
// Tool calls
// ---------------------------------------------------------------------------

/// A failed tool call that the model should see and can correct: reported
/// as a result with `isError`, not as a protocol error.
struct ToolError(String);

impl From<ApiError> for ToolError {
    fn from(e: ApiError) -> Self {
        let msg = e.to_string();
        Self(match e {
            ApiError::NotFound(_) => format!("{msg} (or the key may not see it)"),
            ApiError::Internal(_) => "the server failed; try again later".into(),
            _ => msg,
        })
    }
}

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError(msg.into())
}

type ToolResult = Result<Value, ToolError>;

async fn call_tool(app: &App, p: &Principal, params: &Value) -> Result<Value, (i64, String)> {
    let name = params["name"].as_str().ok_or((INVALID_PARAMS, "params.name is required".to_string()))?;
    let tool = TOOLS
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| (INVALID_PARAMS, format!("unknown tool {name:?}")))?;
    let args = match &params["arguments"] {
        Value::Null => Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Err((INVALID_PARAMS, "params.arguments must be an object".into())),
    };
    let outcome = if !p.has(tool.scope) {
        Err(ToolError::from(ApiError::ScopeRequired(tool.scope.as_str())))
    } else {
        match tool.name {
            "list_items" => list_items(app, p, &args).await,
            "view_item" => view_item(app, p, &args).await,
            "list_tags" => list_tags(app, p, &args).await,
            "tag_item" => tag_item(app, p, &args).await,
            _ => unreachable!("every tool in TOOLS is dispatched"),
        }
    };
    Ok(match outcome {
        Ok(r) => r,
        Err(ToolError(msg)) => json!({ "content": [text(&msg)], "isError": true }),
    })
}

fn text(s: &str) -> Value {
    json!({ "type": "text", "text": s })
}

/// A result carrying JSON both as text (for every client) and as
/// `structuredContent` (for clients that read it).
fn structured(v: Value) -> Value {
    json!({ "content": [text(&v.to_string())], "structuredContent": v })
}

fn reject_unknown(args: &Map<String, Value>, known: &[&str]) -> Result<(), ToolError> {
    match args.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("unknown argument {k:?}; expected {}", known.join(", ")))),
        None => Ok(()),
    }
}

fn opt_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad(format!("{key} must be a string"))),
    }
}

fn req_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, ToolError> {
    opt_str(args, key)?.ok_or_else(|| bad(format!("{key} is required")))
}

fn opt_u64(args: &Map<String, Value>, key: &str) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(format!("{key} must be a positive integer"))),
    }
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(format!("{key} must be true or false"))),
    }
}

fn opt_list(args: &Map<String, Value>, key: &str) -> Result<Option<Vec<String>>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be a list of strings"))),
        Some(_) => Err(bad(format!("{key} must be a list of strings"))),
    }
}

/// What a model needs to know about an item, without the media URLs.
fn summary(g: &GifObject) -> Value {
    json!({
        "id": g.id,
        "kind": g.kind,
        "status": g.status,
        "tags": g.tags,
        "description": g.description,
        "width": g.width,
        "height": g.height,
        "duration_ms": g.duration_ms,
        "has_audio": g.has_audio,
        "created_at": g.created_at,
    })
}

async fn list_items(app: &App, p: &Principal, args: &Map<String, Value>) -> ToolResult {
    reject_unknown(args, &["unsorted", "query", "kind", "sort", "limit", "cursor"])?;
    let limit = opt_u64(args, "limit")?.unwrap_or(20).clamp(1, MAX_LIST);
    let mut q: Vec<(&str, String)> = vec![
        ("status", "ready".into()),
        ("kind", opt_str(args, "kind")?.unwrap_or("any").to_string()),
        ("limit", limit.to_string()),
    ];
    if opt_bool(args, "unsorted")?.unwrap_or(false) {
        q.push(("unsorted", "true".into()));
    }
    for key in ["query", "sort", "cursor"] {
        if let Some(v) = opt_str(args, key)? {
            q.push((if key == "query" { "q" } else { key }, v.to_string()));
        }
    }
    let qs = serde_urlencoded::to_string(&q).map_err(|e| bad(e.to_string()))?;
    let Json(page) = gifs::list(State(app.clone()), Auth(p.clone()), RawQuery(Some(qs))).await?;
    let items: Vec<Value> = page.items.iter().map(summary).collect();
    Ok(structured(json!({ "items": items, "next_cursor": page.next_cursor })))
}

async fn view_item(app: &App, p: &Principal, args: &Map<String, Value>) -> ToolResult {
    reject_unknown(args, &["id", "size"])?;
    let id = req_str(args, "id")?.trim();
    let edge = opt_u64(args, "size")?.unwrap_or(u64::from(DEFAULT_EDGE));
    let edge = edge.clamp(u64::from(frames::MIN_EDGE), u64::from(frames::MAX_EDGE)) as u32;
    let Json(g) = gifs::get(State(app.clone()), Auth(p.clone()), Path(id.to_string())).await?;
    match g.status.as_str() {
        "ready" => {}
        "processing" => return Err(bad("the item is still being processed; try again in a moment")),
        _ => return Err(bad("the item failed to process and has no frames to show")),
    }

    let full = media::gif_dir(&app.cfg.media_dir(), &g.id).join(media::Variant::FullMp4.file_name());
    let timeout = Duration::from_secs(app.cfg.media.timeout_secs.max(10));
    let s = frames::sample(&app.ff, &full, &app.cfg.tmp_dir(), edge, timeout).await.map_err(|e| {
        tracing::warn!(gif_id = g.id, error = ?e, "taking frames failed");
        bad("could not take frames from this item")
    })?;

    let mut info = summary(&g);
    info["animated"] = json!(s.animated);
    info["frame_width"] = json!(s.width);
    info["frame_height"] = json!(s.height);
    let mut intro = if s.animated {
        format!(
            "{} {}, {:.1} s long. {} frames follow, at {} of its length.",
            if g.kind == "video" { "A video" } else { "An animated GIF" },
            g.id,
            s.duration_ms as f64 / 1000.0,
            s.frames.len(),
            frames::PERCENTS.iter().map(|p| format!("{p}%")).collect::<Vec<_>>().join(", ")
        )
    } else {
        format!("A still image {}. Its only frame follows.", g.id)
    };
    if g.has_audio {
        intro.push_str(" It has a sound track, which the frames cannot show.");
    }
    intro.push_str(&format!("\n{info}"));

    let mut content = vec![text(&intro)];
    for f in &s.frames {
        if s.animated {
            content.push(text(&format!("Frame at {}% ({:.2} s):", f.percent, f.at_ms as f64 / 1000.0)));
        }
        content.push(json!({ "type": "image", "mimeType": "image/jpeg", "data": STANDARD.encode(&f.jpeg) }));
    }
    Ok(json!({ "content": content }))
}

async fn list_tags(app: &App, p: &Principal, args: &Map<String, Value>) -> ToolResult {
    reject_unknown(args, &["prefix", "sort", "limit", "cursor"])?;
    let mut q = Map::new();
    q.insert("sort".into(), json!(opt_str(args, "sort")?.unwrap_or("popular")));
    q.insert("limit".into(), json!(opt_u64(args, "limit")?.unwrap_or(200).clamp(1, 1000)));
    if let Some(prefix) = opt_str(args, "prefix")? {
        q.insert("q".into(), json!(prefix));
    }
    if let Some(c) = opt_str(args, "cursor")? {
        q.insert("cursor".into(), json!(c));
    }
    let q = serde_json::from_value(Value::Object(q)).map_err(|e| bad(e.to_string()))?;
    let Json(page) = tag_api::list(State(app.clone()), Auth(p.clone()), ApiQuery(q)).await?;
    let tags: Vec<Value> =
        page.items.iter().map(|t| json!({ "name": t.name, "count": t.gif_count })).collect();
    Ok(structured(json!({ "tags": tags, "next_cursor": page.next_cursor })))
}

async fn tag_item(app: &App, p: &Principal, args: &Map<String, Value>) -> ToolResult {
    reject_unknown(args, &["id", "add", "remove", "set", "description"])?;
    let id = req_str(args, "id")?.trim().to_string();
    let add = opt_list(args, "add")?.unwrap_or_default();
    let remove = opt_list(args, "remove")?.unwrap_or_default();
    let set = opt_list(args, "set")?;
    let description = match args.get("description") {
        None => None,
        Some(Value::Null) => Some(Value::Null),
        Some(Value::String(s)) => Some(json!(s)),
        Some(_) => return Err(bad("description must be a string or null")),
    };
    if set.is_some() && !(add.is_empty() && remove.is_empty()) {
        return Err(bad("send either set, or add and/or remove, not both"));
    }
    if set.is_none() && add.is_empty() && remove.is_empty() && description.is_none() {
        return Err(bad("nothing to change: send add, remove, set and/or description"));
    }

    let mut last = None;
    if set.is_some() || description.is_some() {
        let mut body = Map::new();
        if let Some(s) = set {
            body.insert("tags".into(), json!(s));
        }
        if let Some(d) = description {
            body.insert("description".into(), d);
        }
        let body = serde_json::from_value(Value::Object(body)).map_err(|e| bad(e.to_string()))?;
        let Json(g) =
            gifs::patch(State(app.clone()), Auth(p.clone()), Path(id.clone()), ApiJson(body)).await?;
        last = Some(g);
    }
    if !add.is_empty() || !remove.is_empty() {
        let body = serde_json::from_value(json!({ "add": add, "remove": remove }))
            .map_err(|e| bad(e.to_string()))?;
        let Json(g) = gifs::edit_tags(State(app.clone()), Auth(p.clone()), Path(id), ApiJson(body)).await?;
        last = Some(g);
    }
    let g = last.expect("one of the edits ran");
    Ok(structured(summary(&g)))
}
