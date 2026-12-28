# Media-Svc Technical Specification (v1)

## 1. Deployment Targets
- **Edge / Low-power:** 64-bit Raspberry Pi 4 or Pi 5, a 4 GB Orange Pi Zero 3, thin clients.
- **General hosts:** Linux/macOS/Windows laptops, desktops, home servers.
- **Network model:** Binds to LAN (e.g., `0.0.0.0:8080`, reachable via `http://<host>:8080`, `http://<host>.local:8080`, or LAN IP). Tailscale is an optional transport layer, not a hard dependency.

## 2. Core User Flow (Web UI)
1. Open `http://media-svc:8080` from any LAN browser.
2. Connect AniList (OAuth2) to view library entries and current episode progress.
3. Open an item -> play through Media-Svc by default (`/api/play` returns the local HLS manifest). The watching device loads the source itself only when that setting is turned off.
4. Watch -> UI posts position/episode updates -> backend persists locally and syncs to AniList (queuing on failure).

## 3. Compatibility Layer (Header Injection)
- Configured per provider in `config.toml` (`user_agent`, `referer`, `origin`, `allowed_hosts`).
- Applied server-side during manifest fetches and segment/byte relays to avoid browser CORS and hotlink blocks.
- Strip hop-by-hop headers when forwarding responses to the LAN client.

## 4. Deferred ID Normalization
- v1 stores **user-supplied or direct provider references** per AniList entry (no automated scraping pipeline required).
- Define `resolve(anilist_id, provider)` so a future helper/scraper crate can plug in without refactoring routes or DB tables.