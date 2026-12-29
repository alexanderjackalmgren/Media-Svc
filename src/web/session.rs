//! Local LAN accounts and browser sessions.
//! Passwords are hashed on the server. AniList passwords stay on AniList.

use axum::{
    extract::{rejection::JsonRejection, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

use super::{error::ApiError, AppState};
use crate::{
    anilist::{oauth::random_hex, AniListError},
    db::{sessions, tokens, users},
    password,
};

pub const COOKIE: &str = "media_svc_session";

#[derive(Clone)]
pub struct SessionUser {
    pub user: users::LocalUser,
    pub anilist: Option<tokens::Token>,
}

impl SessionUser {
    pub fn local_id(&self) -> i64 {
        self.user.id
    }

    pub fn anilist_valid(&self) -> Option<&tokens::Token> {
        self.anilist.as_ref().filter(|token| token.expires_at > now_secs())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginBody {
    user_id: i64,
    #[serde(default)]
    pin: String,
    #[serde(default)]
    remember: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinBody {
    pin: String,
    #[serde(default)]
    remember: bool,
}

pub async fn refresh_avatar(app: &AppState, local_id: i64) {
    let key = app.db.secrets();
    let token = match app.db.call(move |c| tokens::get_for_local(c, local_id, &key)).await {
        Ok(Some(token)) if token.expires_at > now_secs() => token,
        _ => return,
    };
    let viewer = match app.anilist.viewer(&app.anilist_config(), &token.access_token).await {
        Ok(viewer) => viewer,
        Err(AniListError::Unauthorized) => {
            let _ = drop_token(app, token.access_token).await;
            return;
        }
        Err(_) => return,
    };
    let Some(avatar) = viewer.avatar.filter(|url| url.starts_with("https://") && url.len() <= 512) else {
        return;
    };
    let _ = app
        .db
        .call(move |c| users::set_avatar(c, local_id, Some(&avatar)))
        .await;
}

pub async fn refresh_missing_avatars(app: &AppState) {
    let Ok(ids) = app.db.call(|c| users::missing_anilist_avatars(c)).await else {
        return;
    };
    for id in ids {
        refresh_avatar(app, id).await;
    }
}

pub async fn list_users(State(app): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    refresh_missing_avatars(&app).await;
    let users = app.db.call(|c| users::list(c)).await?;
    let configured = app.anilist_config().is_configured();
    let settings = app.settings();
    let token_count = app.db.call(|c| crate::db::tokens::count(c)).await.unwrap_or(0);
    Ok(Json(json!({
        "users": users,
        "anilist_configured": configured,
        "anilist_recovery": settings.onboarding_complete && token_count == 0,
        "credential_retry": settings.onboarding_complete
            && app.credential_retry.load(std::sync::atomic::Ordering::Relaxed),
        "client_id": settings.anilist.client_id,
        "client_secret_set": !settings.anilist.client_secret.is_empty(),
        "instance_name": settings.instance_name,
        "onboarding_complete": settings.onboarding_complete,
        "allow_lan": crate::mdns::lan_enabled(&settings.bind_host),
        "mdns_host": crate::mdns::host(&settings.instance_name),
        "lan_urls": lan_urls(&settings),
        "redirect_uri": settings.anilist.redirect_uri,
        "port": settings.port,
        "listen_port": app.listen_port,
        "restart_required": settings.bind_host != app.listen_host || settings.port != app.listen_port,
    })))
}

fn lan_urls(settings: &crate::db::settings::RuntimeSettings) -> Vec<String> {
    if !crate::mdns::lan_enabled(&settings.bind_host) {
        return Vec::new();
    }
    let mut urls = vec![format!(
        "http://{}:{}",
        crate::mdns::slug(&settings.instance_name),
        settings.port
    )];
    if let Some(ip) = crate::mdns::lan_ipv4() {
        urls.push(format!("http://{ip}:{}", settings.port));
    }
    urls
}

pub async fn current(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session_user(&app, &headers).await?;
    Ok(Json(json!({ "account": account.as_ref().map(account_json) })))
}

pub async fn login(
    State(app): State<AppState>,
    body: Result<Json<LoginBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    if body.user_id <= 0 {
        return Err(ApiError::bad_request("user_id must be a positive integer."));
    }
    let stored = app
        .db
        .call(move |c| users::password_hash(c, body.user_id))
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
    let user = app
        .db
        .call(move |c| users::get(c, body.user_id))
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
    if user.anilist_user_id.is_none() {
        return Err(ApiError::new(StatusCode::CONFLICT, "anilist_required", "Connect an AniList account first."));
    }
    if !user.pin_set {
        return issue_session(&app, body.user_id, body.remember).await;
    }
    validate_pin(&body.pin).map_err(ApiError::bad_request)?;
    let pin = body.pin;
    let ok = tokio::task::spawn_blocking(move || password::verify_password(&pin, &stored))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "PIN check failed."))?;
    if !ok {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "invalid_pin", "That PIN is not correct."));
    }
    issue_session(&app, body.user_id, body.remember).await
}

pub async fn set_pin(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<PinBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    let account = session_user(&app, &headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Connect AniList first."))?;
    if account.user.pin_set {
        return Err(ApiError::new(StatusCode::CONFLICT, "pin_set", "This account already has a PIN."));
    }
    if account.user.anilist_user_id.is_none() {
        return Err(ApiError::bad_request("Connect an AniList account before setting a PIN."));
    }
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let user_id = account.local_id();
    if body.pin.is_empty() {
        app.db.call(move |c| users::clear_pin(c, user_id)).await?;
    } else {
        validate_pin(&body.pin).map_err(ApiError::bad_request)?;
        let pin = body.pin.clone();
        let hash = tokio::task::spawn_blocking(move || password::hash_password(&pin))
            .await
            .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Could not save the PIN."))?;
        app.db.call(move |c| users::set_pin(c, user_id, &hash)).await?;
    }
    if let Some(id) = session_id(&headers) {
        app.db.call(move |c| sessions::delete(c, &id)).await?;
    }
    issue_session(&app, user_id, body.remember).await
}

pub async fn clear(State(app): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some(id) = session_id(&headers) {
        app.db.call(move |c| sessions::delete(c, &id)).await?;
    }
    let mut response = Json(json!({ "account": null })).into_response();
    response.headers_mut().append(header::SET_COOKIE, clear_cookie());
    Ok(response)
}

pub async fn issue_session(app: &AppState, user_id: i64, remember: bool) -> Result<Response, ApiError> {
    let cookie = issue_cookie(app, user_id, remember).await?;
    let user = load_session_user(app, user_id)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
    let mut response = Json(json!({ "account": account_json(&user) })).into_response();
    response.headers_mut().append(header::SET_COOKIE, cookie);
    Ok(response)
}

pub async fn issue_cookie(app: &AppState, user_id: i64, remember: bool) -> Result<HeaderValue, ApiError> {
    let session_id = random_hex::<32>();
    let ttl = if remember { sessions::REMEMBER_SECS } else { sessions::SESSION_SECS };
    app.db
        .call({
            let session_id = session_id.clone();
            move |c| sessions::create(c, &session_id, user_id, ttl)
        })
        .await?;
    Ok(cookie(&session_id, remember))
}

pub async fn session_user(app: &AppState, headers: &HeaderMap) -> Result<Option<SessionUser>, ApiError> {
    let Some(id) = session_id(headers) else { return Ok(None) };
    let lookup = id.clone();
    let user_id = app.db.call(move |c| sessions::user_id(c, &lookup)).await?;
    let Some(user_id) = user_id else { return Ok(None) };
    load_session_user(app, user_id).await
}

pub async fn require_account(app: &AppState, headers: &HeaderMap) -> Result<SessionUser, ApiError> {
    session_user(app, headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."))
}

pub async fn valid_token(app: &AppState, headers: &HeaderMap) -> Result<Option<tokens::Token>, ApiError> {
    Ok(session_user(app, headers).await?.and_then(|user| user.anilist_valid().cloned()))
}

pub async fn drop_token(app: &AppState, access: String) -> Result<(), ApiError> {
    let key = app.db.secrets();
    app.db.call(move |c| tokens::clear(c, &access, &key)).await?;
    Ok(())
}

async fn load_session_user(app: &AppState, user_id: i64) -> Result<Option<SessionUser>, ApiError> {
    let key = app.db.secrets();
    app.db
        .call(move |c| {
            let Some(user) = users::get(c, user_id)? else { return Ok(None) };
            let anilist = tokens::get_for_local(c, user_id, &key)?;
            let mut user = user;
            if let Some(token) = &anilist {
                user.username = token.username.clone();
            }
            Ok(Some(SessionUser { user, anilist }))
        })
        .await
        .map_err(Into::into)
}

pub fn account_json(user: &SessionUser) -> serde_json::Value {
    json!({
        "id": user.user.id,
        "username": user.user.username,
        "avatar": user.user.avatar,
        "audio_lang": user.user.audio_lang,
        "hide_adult": user.user.hide_adult,
        "tunnel_playback": user.user.tunnel_playback,
        "skip_update_nag": user.user.skip_update_nag,
        "countdown_secs": user.user.countdown_secs,
        "playback_countdown": user.user.playback_countdown,
        "next_episode_countdown": user.user.next_episode_countdown,
        "sync_threshold": user.user.sync_threshold,
        "welcome_seen": user.user.welcome_seen,
        "pin_set": user.user.pin_set,
        "totp_bound": user.user.totp_bound,
        "anilist": user.anilist.as_ref().map(|token| json!({
            "user_id": token.user_id,
            "username": token.username,
            "expires_at": token.expires_at,
            "expired": token.expires_at <= now_secs(),
        })),
        "anilist_linked": user.user.anilist_user_id.is_some(),
    })
}

pub fn session_id(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        let Some(value) = part.strip_prefix("media_svc_session=") else { continue };
        if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn cookie(id: &str, remember: bool) -> HeaderValue {
    let value = if remember {
        format!(
            "{COOKIE}={id}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
            sessions::REMEMBER_SECS
        )
    } else {
        format!("{COOKIE}={id}; Path=/; HttpOnly; SameSite=Lax")
    };
    HeaderValue::from_str(&value).expect("session cookie is a valid header")
}

pub fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static("media_svc_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

pub fn validate_pin(pin: &str) -> Result<(), String> {
    if !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
        return Err("PIN must be 4 to 8 digits.".into());
    }
    Ok(())
}

pub fn normalize_avatar(avatar: Option<&str>) -> Result<Option<String>, String> {
    let Some(avatar) = avatar.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if let Some(name) = avatar.strip_prefix("preset:") {
        if matches!(name, "teal" | "dusk" | "rose" | "gold" | "slate") {
            return Ok(Some(format!("preset:{name}")));
        }
        return Err("Choose one of the preset avatars.".into());
    }
    if avatar.starts_with("/avatars/") {
        return Ok(Some(avatar.to_owned()));
    }
    if avatar.len() > 512 {
        return Err("Avatar URL must be at most 512 characters.".into());
    }
    let url = reqwest::Url::parse(avatar).map_err(|_| "Avatar must be a preset, an uploaded image, or an https URL.")?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err("Avatar URL must start with https://.".into());
    }
    Ok(Some(url.to_string()))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
