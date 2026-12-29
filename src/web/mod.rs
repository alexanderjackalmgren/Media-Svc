//! HTTP routes and the embedded web UI.

mod airing;
mod auth;
mod discover;
mod friends;
mod error;
mod library;
mod play;
mod prefs;
mod progress;
mod series;
mod session;
mod setup;
mod stream;
mod totp;
pub(crate) mod update;

use std::{
    path::PathBuf,
    sync::{Arc, PoisonError, RwLock},
    time::Instant,
};

use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use tracing::{info, info_span, Instrument};

use crate::{
    anilist::{oauth::random_hex, AniListClient},
    config::{AniListConfig, Config, CALLBACK_PATH},
    db::{settings::EnvLocks, settings::RuntimeSettings, Db},
    resolver::ProviderResolver,
};
use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub settings: Arc<RwLock<RuntimeSettings>>,
    pub locks: EnvLocks,
    pub listen_host: String,
    pub listen_port: u16,
    pub data_dir: PathBuf,
    pub db: Db,
    pub anilist: AniListClient,
    pub resolver: Arc<dyn ProviderResolver>,
    pub proxy: crate::proxy::Proxy,
    /// Held while a library refresh runs, so only one hits AniList at a time.
    pub refresh_lock: Arc<tokio::sync::Mutex<()>>,
    /// Short-lived AniList discover pages, keyed by normalized query/sort/page.
    pub discover_cache: Arc<discover::DiscoverCache>,
    /// Followed AniList users and the titles they have watched.
    pub friends_cache: Arc<std::sync::Mutex<friends::FriendsCache>>,
    /// LAN hostname advertisement, present only while Media-Svc listens on the LAN.
    pub mdns: Arc<std::sync::Mutex<Option<crate::mdns::Advertiser>>>,
    /// Set when AniList refuses a sign-in, so the client ID and secret can be entered again.
    pub credential_retry: Arc<std::sync::atomic::AtomicBool>,
}

impl AppState {
    pub fn settings(&self) -> RuntimeSettings {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn settings_lock(&self) -> std::sync::RwLockWriteGuard<'_, RuntimeSettings> {
        self.settings.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn anilist_config(&self) -> AniListConfig {
        self.settings().anilist
    }
}

impl Clone for RuntimeSettings {
    fn clone(&self) -> Self {
        Self {
            onboarding_complete: self.onboarding_complete,
            instance_name: self.instance_name.clone(),
            bind_host: self.bind_host.clone(),
            port: self.port,
            anilist: self.anilist.clone(),
            sync_threshold: self.sync_threshold,
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(|| asset("text/html; charset=utf-8", include_str!("ui/index.html"))))
        .route("/series/{anilist_id}", get(|| asset("text/html; charset=utf-8", include_str!("ui/index.html"))))
        .route("/app.js", get(|| asset("text/javascript; charset=utf-8", include_str!("ui/app.js"))))
        .route("/player.js", get(|| asset("text/javascript; charset=utf-8", include_str!("ui/player.js"))))
        .route("/hls.js", get(|| asset("text/javascript; charset=utf-8", include_str!("ui/hls.light.min.js"))))
        .route("/qrcode.js", get(|| asset("text/javascript; charset=utf-8", include_str!("ui/qrcode.js"))))
        .route("/style.css", get(|| asset("text/css; charset=utf-8", include_str!("ui/style.css"))))
        .route("/logo.png", get(logo_png))
        .route("/friend-icon.png", get(friend_icon_png))
        .route("/fonts/Inter.woff2", get(inter_font))
        .route("/fonts/MPlusRounded.woff2", get(countdown_font))
        .route("/fonts/OFL.txt", get(|| asset("text/plain; charset=utf-8", include_str!("ui/fonts/OFL.txt"))))
        .route("/fonts/OFL-MPlusRounded.txt", get(|| asset("text/plain; charset=utf-8", include_str!("ui/fonts/OFL-MPlusRounded.txt"))))
        .route("/healthz", get(healthz))
        .route("/api/users", get(session::list_users))
        .route("/api/login", post(session::login))
        .route("/api/pin", post(session::set_pin))
        .route("/api/pin/recover", post(totp::recover))
        .route("/api/totp/start", post(totp::start))
        .route("/api/totp/confirm", post(totp::confirm))
        .route("/api/totp/cancel", post(totp::cancel))
        .route("/api/totp/unbind", post(totp::unbind))
        .route("/api/session", get(session::current).delete(session::clear))
        .route("/api/me", get(session::current).post(prefs::update))
        .route("/api/me/welcomed", post(prefs::mark_welcomed))
        .route("/api/me/unlink", post(prefs::unlink))
        .route("/api/me/avatar", post(prefs::upload_avatar))
        .route("/avatars/{user_id}", get(prefs::avatar_file))
        .route("/api/setup", get(setup::status))
        .route("/api/setup/port", get(setup::port_check))
        .route("/api/setup/network", post(setup::save_network))
        .route("/api/setup/anilist", post(setup::save_anilist))
        .route("/api/setup/defaults", post(setup::save_defaults))
        .route("/api/setup/finish", post(setup::finish))
        .route("/api/setup/reopen", post(setup::reopen))
        .route("/api/setup/restart", post(setup::restart))
        .route("/api/restart", post(setup::restart))
        .route("/api/update", get(update::status))
        .route("/api/update/check", post(update::check))
        .route("/api/update/releases", get(update::releases))
        .route("/api/update/install", post(update::install))
        .route("/api/factory-reset", post(setup::factory_reset))
        .route("/api/recover/anilist", get(setup::recover_status).post(setup::recover_anilist))
        .route("/api/airing", get(airing::schedule))
        .route("/api/notifications", get(airing::notifications))
        .route("/api/notifications/read", post(airing::mark_read))
        .route("/api/library", get(library::list))
        .route("/api/library/refresh", post(library::refresh))
        .route("/api/discover", get(discover::search))
        .route("/api/discover/filters", get(discover::list_filters))
        .route("/api/series/{anilist_id}", get(series::get))
        .route("/api/friends", get(friends::list))
        .route("/api/friends/message", post(friends::message))
        .route("/api/library/entry", post(discover::save_entry))
        .route("/api/library/{anilist_id}/source", post(library::set_source))
        .route("/api/library/{anilist_id}/override", post(library::set_override))
        .route("/api/library/{anilist_id}/series", post(library::set_series))
        .route("/api/progress", post(progress::update))
        .route("/api/play", get(play::play))
        .route("/api/stream/manifest", get(stream::manifest))
        .route("/api/stream/segment", get(stream::segment))
        .route("/api/stream/diag", get(stream::diag))
        .route("/auth/anilist/start", get(auth::start))
        .route(CALLBACK_PATH, get(auth::callback))
        .fallback(|| async { ApiError::new(StatusCode::NOT_FOUND, "not_found", "No such endpoint.") })
        .method_not_allowed_fallback(|| async {
            ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "Method not allowed.")
        })
        .layer(DefaultBodyLimit::max(512 * 1024))
        .layer(middleware::from_fn(correlate))
        .with_state(state)
}

async fn healthz(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let sqlite = state.db.health().await.map_err(|e| {
        tracing::error!(error = %e, "health check failed");
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "database_error", "SQLite check failed.").retryable()
    })?;
    Ok(Json(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION"), "sqlite": sqlite })))
}

const ASSET_CSP: &str = "default-src 'self'; img-src 'self' data: https:; media-src 'self' blob:; worker-src 'self' blob:; font-src 'self'; frame-src 'self' http: https:; frame-ancestors 'none'";

async fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, content_type), (header::CONTENT_SECURITY_POLICY, ASSET_CSP)], body)
}

async fn logo_png() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CONTENT_SECURITY_POLICY, ASSET_CSP),
        ],
        include_bytes!("ui/logo.png").as_slice(),
    )
}

async fn friend_icon_png() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CONTENT_SECURITY_POLICY, ASSET_CSP),
        ],
        include_bytes!("ui/friend-icon.png").as_slice(),
    )
}

async fn inter_font() -> impl IntoResponse {
    woff2_font(include_bytes!("ui/fonts/Inter.woff2"))
}

async fn countdown_font() -> impl IntoResponse {
    woff2_font(include_bytes!("ui/fonts/MPlusRounded.woff2"))
}

fn woff2_font(bytes: &'static [u8]) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CONTENT_SECURITY_POLICY, ASSET_CSP),
        ],
        bytes,
    )
}

/// Tags every request's log lines and response with a correlation ID.
async fn correlate(request: Request, next: Next) -> Response {
    let id = random_hex::<8>();
    // Path only: the OAuth callback's query string carries a secret code.
    let span = info_span!("request", id = %id, method = %request.method(), path = %request.uri().path());
    async move {
        let started = Instant::now();
        let mut response = next.run(request).await;
        info!(status = response.status().as_u16(), ms = started.elapsed().as_millis() as u64, "done");
        let headers = response.headers_mut();
        headers.insert("x-correlation-id", HeaderValue::from_str(&id).expect("hex is a valid header"));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        response
    }
    .instrument(span)
    .await
}
