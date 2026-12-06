# Tagging with an AI assistant (MCP)

Unigif runs a [Model Context Protocol](https://modelcontextprotocol.io) server at
`/api/v1/mcp`, so an AI assistant can go through the Unsorted queue, look at each
GIF or video, and give it hashtags.

It is a stateless server on the Streamable HTTP transport: every JSON-RPC message
is one `POST`, answered with JSON. It uses the same API keys, scopes, hidden
hashtags and rate limits as the rest of the API.

## 1. Make a key

In the web UI, **API keys → New key → Tagger** (`read tag`), or on the server:

```bash
unigif key create --name assistant --preset tagger
```

`tagger` lets the assistant look at everything and change hashtags and
descriptions, but not add, trash or delete anything. Give the key hidden
hashtags (`--deny-tags`) to keep some GIFs away from it entirely. A key with
only `read` gets the looking tools and no `tag_item`.

## 2. Connect a client

The URL is `https://<your server>/api/v1/mcp`; the key goes in the
`Authorization` header (`X-API-Key` works too). A key in the URL is refused.

Claude Code:

```bash
claude mcp add --transport http unigif https://gif.example.com/api/v1/mcp --header "Authorization: Bearer ugf_…"
```

Clients that take a JSON configuration with headers (Cursor, VS Code, and others):

```json
{
  "mcpServers": {
    "unigif": {
      "url": "https://gif.example.com/api/v1/mcp",
      "headers": { "Authorization": "Bearer ugf_…" }
    }
  }
}
```

Clients that can only start local (stdio) servers can reach it through a bridge
such as `mcp-remote`:

```json
{
  "mcpServers": {
    "unigif": {
      "command": "npx",
      "args": ["mcp-remote", "https://gif.example.com/api/v1/mcp", "--header", "Authorization: Bearer ugf_…"]
    }
  }
}
```

Then ask something like *"Tag the unsorted GIFs in my Unigif library"*.

## Tools

| Tool | Scope | What it does |
| --- | --- | --- |
| `list_items` | read | List or search GIFs **and** videos (`unsorted: true` for items without hashtags, `query` with the usual hashtag search, `kind`, `sort`, `limit` up to 50, `cursor`). Only ready items are listed. |
| `view_item` | read | Look at one item. An animated GIF or a video comes back as **10 JPEG frames at 10 %, 20 %, … 100 %** of its length, each labelled with its position; a still image comes back as **1 JPEG**. Frames are at most `size` pixels on the long side (default 512, 64 to 1280, never enlarged). The item's current hashtags and description come with them, and a note when a video has sound. |
| `list_tags` | read | The hashtags in use with their counts (`prefix`, `sort`: popular, recent or alpha), so the assistant reuses them rather than inventing near-synonyms. |
| `tag_item` | tag | `add` and/or `remove` hashtags, or `set` to replace them all, and optionally `description` (the alt text; `""` or `null` clears it). The same rules as the API apply: hashtags are normalised (`#Cat` → `cat`), at most 32 per item, and a key may not use a hashtag it is denied. Every item touched by `tag_item` is added to the **Review** list so the owner can verify or edit the AI tags. |

`initialize` returns instructions describing this workflow, which most clients
pass on to the model. Mistakes in arguments come back as tool errors
(`isError: true`) the model can read and correct.

## Review list & import

Items tagged with `tag_item` land in the **Review** tab in the web UI, where you can step through them, adjust their hashtags or description, and approve them out of the queue.

You can also bulk-add existing items to the Review list from a list of Unigif links or IDs (such as `https://gif.example.com/?gif=13VDFm7us4TB`):

- In the web UI: open **Review → Import list** and paste links or upload a `.txt` file.
- Over the API: `POST /api/v1/gifs/review/import` with `{"text": "..."}`, `{"ids": [...]}`, or `text/plain`.
- From the CLI: `unigif review import links.txt` (or `-` for stdin).

## Try it with curl

```bash
curl -s https://gif.example.com/api/v1/mcp \
  -H "Authorization: Bearer ugf_…" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_items","arguments":{"unsorted":true,"limit":5}}}'
```

## Notes

- Each `view_item` runs ffmpeg up to ten times on the stored `full.mp4`, sharing
  `media.concurrency` with the transcoding workers; a still image takes one run.
- Every MCP request counts against the key's per-minute rate limit like any other
  API call (`rateLimit.readPerMin` unless the key has its own).
- There is no event stream and no session: `GET /api/v1/mcp` answers 405, and
  the server never sends requests or notifications of its own.

## Troubleshooting

Ask the server directly, with the same URL and key as the client:

```bash
curl -i https://gif.example.com/api/v1/mcp \
  -H "Authorization: Bearer ugf_…" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"ping"}'
```

- `200` with `{"jsonrpc":"2.0","id":1,"result":{}}`: the server is fine; check the client's configuration
  (the URL, and that the `Authorization` header is really in it).
- `404` with `"detail":"no such endpoint"`: the running binary predates the MCP server. Update and rebuild
  (with the flake: `nix flake update unigif`, then rebuild the host).
- `404` with an empty body or an nginx page: something in front of Unigif does not pass `/api/v1/mcp` through.
- `401`: the key is missing, mistyped, revoked or expired. A client that gets a 401 tries to sign in with OAuth,
  which Unigif does not offer, and may then report the endpoint as not found or not authenticated.

Logs: `journalctl -u unigif -f` on NixOS. Individual requests are logged at debug level; set
`RUST_LOG=info,tower_http=debug` on the service to see each one with its status. nginx logs every request too
(`journalctl -u nginx` or `/var/log/nginx/access.log`).
