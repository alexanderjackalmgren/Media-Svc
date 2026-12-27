# Media-Svc — Build Instructions for Claude

## Goal
Build **Media-Svc**, a single-binary Rust LAN media relay and AniList sync service with a built-in web UI.
Primary v1 requirement: run effortlessly on **Raspberry Pi / ARM SBCs, mini-PCs, laptops, desktops, or servers** over LAN (with optional Tailscale access), giving the user one web interface to browse, play, and track third-party media.

## Non-Negotiables (v1)
1. **Portability first:** Zero mandatory external services (no Redis, no Postgres, no Docker requirement). Ship a static/self-contained Rust binary plus optional `systemd` unit and Docker Compose.
2. **UI-first vertical slice:** Prioritize a working web UI (library view, AniList auth/progress, stream player, proxy diagnostics) over complex provider-ID reconciliation.
3. **Deferred ID mapping:** Keep provider resolution behind a `ProviderResolver` trait with a minimal/manual/passthrough stub in v1. Do **not** build an elaborate scraper or fuzzy-matching engine yet.
4. **Streaming safety:** Bound concurrency, enforce timeouts, pass required request headers (`User-Agent`, `Referer`, `Origin`) per provider rule, and rewrite relative HLS (`.m3u8`) URIs when needed.
5. **SQLite hygiene:** Enable `WAL` mode and `busy_timeout`; store metadata, tokens, watch state, and an outbound sync queue—never media segments.

## Tech Stack
- Rust (Edition 2021/2024), `tokio`, `axum`, `reqwest` (streaming), `rusqlite` or `sqlx` (SQLite), `serde`/`toml`, `tracing`.
- Frontend: Lightweight embedded web UI (`rust-embed` or static assets served by Axum) so LAN clients need zero extra servers.

## Target Repo Layout
- `src/main.rs` — CLI args, config load, DB init, router, graceful shutdown.
- `src/config.rs` — TOML + env overrides (`bind_addr`, `data_dir`, `providers`).
- `src/db/` — SQLite schema, migrations, repositories (`tokens`, `watch_state`, `sync_outbox`).
- `src/anilist/` — OAuth2 flow, GraphQL client, retryable progress sync.
- `src/resolver/` — `ProviderResolver` trait + v1 stub (manual URL/ID override; future scraper hook).
- `src/proxy/` — Header injection, manifest/stream relay, HLS URI rewrite.
- `src/web/` — REST/JSON API + embedded SPA/MPA web UI.
- `deploy/` — `media-svc.service`, `Dockerfile`, `config.example.toml`.

## Build Rules
- Implement in thin vertical slices (M0 -> M4 below).
- Keep all outbound HTTP calls behind `reqwest` clients with explicit timeouts.
- Return structured JSON errors (`code`, `message`, `retryable`) and log correlation IDs.