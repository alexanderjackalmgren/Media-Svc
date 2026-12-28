# Media-Svc Provider Resolver & Playback Contract

## 1. Purpose
Decouple the web UI from third-party media host details. The frontend only knows the `anilist_id`, episode number (`ep`), and audio preference (`sub` | `dub`). All URL construction and lookup logic lives in the Rust backend and is driven by `config.toml`.

## 2. Lookup Chain (`ProviderResolver`)
When the client calls `GET /api/play?anilist_id={id}&ep={ep}&lang={sub|dub}`, resolve in strict order:

1. **Manual Override (SQLite):**
   Check `provider_overrides` for `(anilist_id, ep)` or series-level override. If a user pasted a direct URL or provider episode ID, return it immediately.
2. **Cached Mapping (SQLite):**
   Check `media_mappings` for cached `mal_id` (populated during AniList GraphQL sync via `idMal`) and any cached `provider_series_id`.
3. **Direct Template Match (Config-driven):**
   For each enabled provider in `config.toml` with `direct_template`:
   - If `mal_id` is available, substitute `{base_url}`, `{mal_id}`, `{ep}`, `{lang}` into `direct_template`.
   - If the provider accepts AniList IDs directly and `anilist_id_template` is set, substitute `{base_url}`, `{anilist_id}`, `{ep}`, `{lang}`.
4. **Catalog Index Fallback (Optional / Future Hook):**
   If no direct ID mapping exists and `catalog_template` is configured, resolve the provider's internal `episode_embed_id` via an optional `CatalogHelper` trait and substitute into `catalog_template`.
5. **Unresolved:**
   Return HTTP `404` with `{"code": "SOURCE_NOT_FOUND", "message": "No source configured for this entry", "retryable": false}` so the UI can display the manual override input.

## 3. Playback Response Contract
`GET /api/play` always returns:

```json
{
  "mode": "hls",
  "url": "/api/stream/manifest?anilist_id=21&ep=5&lang=sub&provider=primary",
  "provider": "primary",
  "allowed_origin": null,
  "expires_in_secs": null
}
```

mode: `"hls"` (route through `/api/stream/manifest` and the header-injected proxy) or `"embed"` (render in an `<iframe>`). Play through Media-Svc is the default, so a resolved player page is returned as `hls` through that proxy. Turning that setting off returns the player page as `embed`.

allowed_origin: Used by the frontend to validate window.addEventListener("message", ...) origin checks before accepting playback telemetry.

## 4. Progress Telemetry (Embed Mode)


The web UI attaches a message listener filtered strictly to event.origin === allowed_origin:

    On event === "time": throttle and POST /api/progress with { anilist_id, ep, position_sec }.

    On event === "complete": POST /api/progress with { anilist_id, ep, completed: true }, triggering local SQLite write and queued AniList mutation.

## 5. SQLite Tables

CREATE TABLE IF NOT EXISTS media_mappings (
    anilist_id          INTEGER PRIMARY KEY,
    mal_id              INTEGER,
    provider_series_id  TEXT,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS provider_overrides (
    anilist_id   INTEGER NOT NULL,
    episode_num  INTEGER, -- NULL means series-wide override
    provider     TEXT NOT NULL,
    mode         TEXT NOT NULL CHECK (mode IN ('embed', 'hls')),
    target_url   TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (anilist_id, episode_num, provider)
);

---

### `config.example.toml` (Provider Section)

```toml
[providers.primary]
enabled = true
mode = "embed" # "embed" or "hls"
base_url = "https://provider.example"
allowed_origin = "https://provider.example"

# Path templates using placeholders: {base_url}, {mal_id}, {anilist_id}, {ep}, {lang}, {episode_embed_id}
direct_template = "{base_url}/stream/mal/{mal_id}/{ep}/{lang}"
catalog_template = "{base_url}/stream/s-2/{episode_embed_id}/{lang}"

# Optional headers for server-side proxy/relay (used when mode = "hls")
user_agent = "Mozilla/5.0"
referer = "https://provider.example/"
origin = "https://provider.example"

