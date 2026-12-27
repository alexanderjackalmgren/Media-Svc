//! First-run setup and the network details shown again from Settings.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};

use axum::{
    extract::{rejection::JsonRejection, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{error::ApiError, session, AppState};
use crate::{
    config::CALLBACK_PATH,
    db::{settings, users},
};

#[derive(Deserialize)]
pub struct PortQuery {
    port: Option<u16>,
    allow_lan: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkBody {
    instance_name: String,
    port: u16,
    allow_lan: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AniListBody {
    client_id: String,
    client_secret: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultsBody {
    audio_lang: Option<String>,
    sync_threshold: Option<f64>,
}

pub async fn status(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    Ok(Json(setup_json(&app, &headers).await?))
}

pub async fn port_check(
    State(app): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PortQuery>,
) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    let port = query.port.unwrap_or(app.listen_port);
    if !(1024..=65535).contains(&port) {
        return Err(ApiError::bad_request("Port must be between 1024 and 65535."));
    }
    let allow_lan = matches!(query.allow_lan.as_deref(), Some("1" | "true" | "yes"));
    let host = if allow_lan { "0.0.0.0" } else { "127.0.0.1" };
    let available = port_available(&app, host, port);
    Ok(Json(json!({ "port": port, "available": available })))
}

pub async fn save_network(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<NetworkBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let name = validate_instance(&body.instance_name).map_err(ApiError::bad_request)?;
    if !(1024..=65535).contains(&body.port) {
        return Err(ApiError::bad_request("Port must be between 1024 and 65535."));
    }
    if app.locks.bind && (body.port != app.listen_port || body.allow_lan != (app.listen_host == "0.0.0.0")) {
        return Err(ApiError::bad_request(
            "MEDIA_SVC_BIND_ADDR is set, so the bind address and port stay under that override.",
        ));
    }
    let host = if body.allow_lan { "0.0.0.0" } else { "127.0.0.1" };
    if !port_available(&app, host, body.port) {
        return Err(ApiError::new(StatusCode::CONFLICT, "port_in_use", "That port is already in use."));
    }
    let redirect = if app.locks.redirect {
        app.anilist_config().redirect_uri
    } else {
        preferred_redirect(&headers, body.port, body.allow_lan)
    };
    app.db
        .call({
            let name = name.clone();
            let host = host.to_owned();
            let redirect = redirect.clone();
            let port = body.port;
            move |c| settings::save_network(c, &name, &host, port, &redirect)
        })
        .await?;
    {
        let mut settings = app.settings_lock();
        settings.instance_name = name;
        if !app.locks.bind {
            settings.bind_host = host.to_owned();
            settings.port = body.port;
        }
        if !app.locks.redirect {
            settings.anilist.redirect_uri = redirect;
        }
    }
    Ok(Json(setup_json(&app, &headers).await?))
}

pub async fn save_anilist(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<AniListBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let client_id = body.client_id.trim().to_owned();
    if client_id.is_empty() || client_id.len() > 128 {
        return Err(ApiError::bad_request("Client ID must be 1 to 128 characters."));
    }
    let secret = body
        .client_secret
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if secret.as_ref().is_some_and(|value| value.len() > 256) {
        return Err(ApiError::bad_request("Client secret must be at most 256 characters."));
    }
    if app.locks.client_id || app.locks.client_secret {
        return Err(ApiError::bad_request(
            "AniList credentials are set by environment variables and cannot be changed here.",
        ));
    }
    let existing_secret = app.anilist_config().client_secret;
    if secret.is_none() && existing_secret.is_empty() {
        return Err(ApiError::bad_request("Client secret is required."));
    }
    app.db
        .call({
            let client_id = client_id.clone();
            let secret = secret.clone();
            let key = app.db.secrets();
            move |c| settings::save_anilist(c, &client_id, secret.as_deref(), &key)
        })
        .await?;
    {
        let mut settings = app.settings_lock();
        settings.anilist.client_id = client_id;
        if let Some(secret) = secret {
            settings.anilist.client_secret = secret;
        }
    }
    Ok(Json(setup_json(&app, &headers).await?))
}

pub async fn save_defaults(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<DefaultsBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let threshold = body.sync_threshold.unwrap_or(0.8);
    if !(0.5..=0.95).contains(&threshold) {
        return Err(ApiError::bad_request("Auto-sync threshold must be between 50% and 95%."));
    }
    let lang = match body.audio_lang.as_deref().unwrap_or("sub") {
        "dub" => "dub",
        "sub" => "sub",
        _ => return Err(ApiError::bad_request("Default audio must be sub or dub.")),
    };
    app.db.call(move |c| settings::save_defaults(c, threshold)).await?;
    app.settings_lock().sync_threshold = threshold;
    if let Some(account) = session::session_user(&app, &headers).await? {
        let user_id = account.local_id();
        app.db
            .call(move |c| users::update_prefs(c, user_id, Some(lang), None, None, Some(threshold)))
            .await?;
    }
    Ok(Json(setup_json(&app, &headers).await?))
}

pub async fn finish(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    guard_setup(&app, &headers).await?;
    let account = session::require_account(&app, &headers).await?;
    if account.user.anilist_user_id.is_none() {
        return Err(ApiError::bad_request("Connect AniList before finishing setup."));
    }
    app.db.call(|c| settings::mark_complete(c)).await?;
    app.settings_lock().onboarding_complete = true;
    Ok(Json(json!({ "onboarding_complete": true, "account": session::account_json(&account) })))
}

pub async fn reopen(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    app.db.call(|c| settings::mark_incomplete(c)).await?;
    app.settings_lock().onboarding_complete = false;
    Ok(Json(setup_json(&app, &headers).await?))
}

async fn guard_setup(app: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if app.settings().onboarding_complete {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "setup_complete", "Setup is already finished."));
    }
    let users = app.db.call(|c| users::count(c)).await?;
    if users > 0 && session::session_user(app, headers).await?.is_none() {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."));
    }
    Ok(())
}

async fn setup_json(app: &AppState, headers: &HeaderMap) -> Result<Value, ApiError> {
    let settings = app.settings();
    let users = app.db.call(|c| users::list(c)).await?;
    let allow_lan = settings.bind_host == "0.0.0.0" || settings.bind_host == "::";
    let restart_required = settings.bind_host != app.listen_host || settings.port != app.listen_port;
    let host_header = request_host(headers);
    Ok(json!({
        "onboarding_complete": settings.onboarding_complete,
        "instance_name": settings.instance_name,
        "port": settings.port,
        "allow_lan": allow_lan,
        "listen_host": app.listen_host,
        "listen_port": app.listen_port,
        "restart_required": restart_required,
        "bind_locked": app.locks.bind,
        "credentials_locked": app.locks.client_id || app.locks.client_secret,
        "local_url": format!("http://127.0.0.1:{}", settings.port),
        "lan_urls": lan_urls(settings.port),
        "redirect_uri": if app.locks.redirect {
            settings.anilist.redirect_uri.clone()
        } else {
            preferred_redirect(headers, settings.port, allow_lan)
        },
        "request_host": host_header,
        "client_id": settings.anilist.client_id,
        "client_secret_set": !settings.anilist.client_secret.is_empty(),
        "anilist_configured": settings.anilist.is_configured(),
        "sync_threshold": settings.sync_threshold,
        "users": users,
    }))
}

fn preferred_redirect(headers: &HeaderMap, port: u16, allow_lan: bool) -> String {
    if let Some(host) = request_host(headers) {
        let host = host.split(':').next().unwrap_or(&host);
        if !host.is_empty() {
            return format!("http://{host}:{port}{CALLBACK_PATH}");
        }
    }
    if allow_lan {
        if let Some(ip) = lan_ipv4() {
            return format!("http://{ip}:{port}{CALLBACK_PATH}");
        }
    }
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

fn request_host(headers: &HeaderMap) -> Option<String> {
    headers.get(axum::http::header::HOST)?.to_str().ok().map(str::to_owned)
}

fn lan_urls(port: u16) -> Vec<String> {
    let mut urls = Vec::new();
    if let Some(host) = local_hostname() {
        urls.push(format!("http://{host}.local:{port}"));
    }
    if let Some(ip) = lan_ipv4() {
        urls.push(format!("http://{ip}:{port}"));
    }
    urls
}

fn local_hostname() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
}

fn lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

fn port_available(app: &AppState, host: &str, port: u16) -> bool {
    if port == app.listen_port {
        return true;
    }
    let Ok(addr) = format!("{host}:{port}").parse::<SocketAddr>() else { return false };
    TcpListener::bind(addr).is_ok()
}

fn validate_instance(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 48 {
        return Err("Instance name must be 1 to 48 characters.".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("Instance name cannot contain control characters.".into());
    }
    Ok(name.to_owned())
}
