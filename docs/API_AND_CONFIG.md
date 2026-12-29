# API & Configuration Contract

## Endpoints
- `GET /healthz` — Liveness + SQLite check.
- `GET /api/users` — Connected AniList accounts (`id`, `username`, `avatar`, `pin_set`, `totp_bound`). PINs, authenticator secrets, and tokens are never returned.
- `POST /api/login` — Sign in. Body: `{ "user_id", "pin?", "remember?" }`. If the account has a PIN, it must be 4 to 8 digits. Accounts with no PIN sign in without one. Sets the HttpOnly `media_svc_session` cookie. Remember lasts 30 days and skips the PIN on that browser; otherwise the cookie ends with the browser session and the server session lasts 12 hours.
- `POST /api/pin` — Set or skip the PIN after AniList connects. Body: `{ "pin?", "remember?" }`. An empty PIN leaves the account unlocked.
- `POST /api/totp/start` — Begin optional authenticator binding for the signed-in account. Returns the secret and otpauth URL once. The bind screen shows a QR code for that URL, with the key available as a fallback. `POST /api/totp/confirm` with `{ "code", "current_pin?" }` finishes binding; a PIN-protected account must send the current PIN. `POST /api/totp/cancel` drops an unfinished pending secret. `POST /api/totp/unbind` removes it; a PIN-protected account must send the current PIN.
- `POST /api/pin/recover` — Reset a forgotten PIN with a bound authenticator. Body: `{ "user_id", "code", "pin?", "remember?" }`. An empty PIN removes it.
- `POST /api/factory-reset` — Emergency wipe when a PIN and authenticator are both lost. No session is required. Body: `{ "confirm": "RESET" }`. Clears accounts, tokens, watch state, caches, and saved setup, then returns the install to first-run onboarding.
- `GET /api/session` — Local account selected by this browser’s session cookie, or `null`. Includes playback preferences and AniList link status, never the client secret or access token.
- `DELETE /api/session` — Clear this browser’s session so the account picker can choose another user.
- `GET /api/setup` — First-run wizard state. The client secret is never returned; `client_secret_set` says whether one is stored.
- `POST /api/setup/network`, `/anilist`, `/user`, `/defaults`, `/finish`, `/reopen` — Save wizard steps. Bind address and port changes need a restart. When LAN access is on, the AniList return address uses the host the browser used to open setup, or the LAN IP, and does not stay on `127.0.0.1`.
- `POST /api/restart` — Restart Media-Svc. A signed-in session is required after setup. During setup, `POST /api/setup/restart` is also available.
- `GET /api/update/releases` — The last 5 published GitHub builds, newest first. `POST /api/update/install` with `{ "tag": "build-..." }` installs one of those builds, including an earlier one.
- `POST /api/me` — Update the signed-in user’s audio, adult filter, tunnel playback, update nag, countdown, threshold, avatar, or password. `tunnel_playback` defaults to on. `skip_update_nag` hides the update banner. `countdown_secs` defaults to 5 and must be from 1 to 59. `playback_countdown` defaults to on and turns the episode-start countdown off when set to false. `next_episode_countdown` defaults to on and turns the countdown before the next episode off when set to false.
- `GET /api/airing` — Airing schedule for the signed-in user’s Watching list. Query: `include_planning=true` to also include Planning, optional `past_hours` (default from `[airing]`, 24) and `ahead_days` (default 7). Each entry is `{ id, anilist_id, title, cover_image, episode, airing_at, time_until_airing, user_progress }`, sorted by `airing_at`. Cached in SQLite for 15–30 minutes.
- `GET /api/notifications` — AniList `AIRING` notifications for the signed-in account. Read state is local (`read_at_ms` in SQLite) and does not change AniList.
- `POST /api/notifications/read` — Mark alerts read locally. Body `{ "ids": [..] }`, or an empty body to mark the cached set read.
- `GET /api/library` — Cached AniList entries + local watch state for the selected account.
- `GET /api/discover` — AniList anime search/browse. Query: `q`, `sort` (`SEARCH_MATCH` when `q` is set, otherwise `TRENDING_DESC` / `POPULARITY_DESC` / `SCORE_DESC`), `page` (default 1), `per_page` (default 50, max 50). The UI loads the next page as the Discover grid is scrolled., optional comma-separated `genres`, `tags`, and `exclude_tags`, and optional `min_tag_rank` (default 60 when tags are set). Blank filter names are dropped. Results are cached in memory for 5 minutes, including the selected filters.
- `GET /api/discover/filters` — AniList genres and tags, cached in SQLite for 24 hours. Adult tags are omitted unless `include_adult=true`.
- `GET /api/series/:anilist_id` — Full AniList series details merged with local list status and progress. Cached in SQLite for 1 hour. Also stores `idMal` in `media_mappings`.
- `POST /api/library/entry` — Add or move a title on the connected AniList list. Body: `{ "anilist_id", "status", "progress?" }` where `status` is `CURRENT`, `PLANNING`, `COMPLETED`, `PAUSED`, `DROPPED`, or `REPEATING`. On success the local library and `media_mappings` rows are upserted. Retryable AniList failures are queued.
- `POST /api/library/:anilist_id/source` — Attach/override manual provider URL or ID (v1 bridge).
- `POST /api/library/:anilist_id/override` — Save a playback override. Body: `{ "url", "mode": "embed"|"hls", "scope": "series"|"episode", "episode?", "provider?" }`.
- `POST /api/library/:anilist_id/series` — Save `provider_series_id` for catalog lookup. Body: `{ "provider_series_id" }`.
- `POST /api/progress` — Update episode/timestamp locally + enqueue AniList sync. Body accepts `{ "anilist_id", "episode"|"ep", "position_secs"|"position_sec", "duration_secs?", "completed?" }`. Completing an episode (flag or playback past the user’s auto-sync threshold, 80% by default) raises local progress and queues a retryable AniList mutation.
- `GET /api/play?anilist_id=...&ep=...&lang=sub|dub` — Resolve a provider target. Returns `{ mode, url, provider, allowed_origin, expires_in_secs }`. HLS mode points `url` at the local manifest proxy. Play through Media-Svc is on by default. An embed source is then resolved on the server and returned as HLS through that same proxy, with caption tracks in `tracks` when the source provides them, plus `intro` and `outro` ranges when the source provides them. Turning `tunnel_playback` off leaves an embed source in the browser player. Unresolved entries return `SOURCE_NOT_FOUND`. Catalog lookup runs only when `catalog_api_base` is set and `provider_series_id` is cached. A catalog HTTP 429 returns retryable `catalog_rate_limited`. Failed embed tunneling returns `embed_tunnel_failed`.
- `GET /api/stream/manifest?anilist_id=...` — Fetch, header-inject, rewrite (if HLS), return manifest. Optional `provider`, `ep`, and `lang` select the resolved source.
- `GET /api/stream/segment?token=...` — Proxied media chunk/byte relay. Tokens are signed by this process and expire.
- `GET /api/stream/diag?anilist_id=...` — Probe the attached source and report kind, status, headers applied, and timing.
- `GET /auth/anilist/start` & `GET /auth/anilist/callback` — Link AniList to the signed-in local user with the server client ID and secret. The callback stores the access token, loads `Viewer { id name }`, and caches that user's anime list. AniList passwords are entered on AniList and are never stored.

## `config.toml`
The committed `config.toml` carries catalog and provider URLs. AniList `client_id` and `client_secret` stay empty in the file. Onboarding saves the client secret in the local database, encrypted with `data/secrets.key`. Access tokens and authenticator keys are stored the same way. GitHub release zips include this same `config.toml` next to the program, so a downloaded install can find video sources. `deploy/config.example.toml` remains a placeholder template.

`server.bind_addr` sets the listen address. The default is `0.0.0.0:8080`. After setup saves a port, a later edit to `bind_addr` is applied on the next start and replaces the saved port. If the AniList return address used the old port, Media-Svc updates that port too.

## `config.example.toml`
```toml
[server]
bind_addr = "0.0.0.0:8080"
data_dir = "./data"

[anilist]
client_id = ""
client_secret = ""
redirect_uri = "http://media-svc:8080/auth/anilist/callback"

[proxy]
request_timeout_secs = 20
max_concurrent_relays = 32

[airing]
past_hours = 24
ahead_days = 7
cache_ttl_secs = 1200

[providers.example]
user_agent = "Mozilla/5.0"
referer = "[https://example.invalid/](https://example.invalid/)"
origin = "[https://example.invalid](https://example.invalid)"