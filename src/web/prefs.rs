//! Signed-in user preferences, avatar upload, and AniList unlink.

use std::path::PathBuf;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::{error::ApiError, session, AppState};
use crate::{
    db::{tokens, users},
    password,
};

const MAX_AVATAR_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefsBody {
    audio_lang: Option<String>,
    hide_adult: Option<bool>,
    tunnel_playback: Option<bool>,
    skip_update_nag: Option<bool>,
    countdown_secs: Option<i64>,
    playback_countdown: Option<bool>,
    next_episode_countdown: Option<bool>,
    sync_threshold: Option<f64>,
    avatar: Option<String>,
    pin: Option<String>,
    current_pin: Option<String>,
}

pub async fn update(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PrefsBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    if let Some(lang) = body.audio_lang.as_deref() {
        if !matches!(lang, "sub" | "dub") {
            return Err(ApiError::bad_request("Default audio must be sub or dub."));
        }
    }
    if let Some(threshold) = body.sync_threshold {
        if !(0.5..=0.95).contains(&threshold) {
            return Err(ApiError::bad_request("Auto-sync threshold must be between 50% and 95%."));
        }
    }
    if let Some(secs) = body.countdown_secs {
        if !(1..=59).contains(&secs) {
            return Err(ApiError::bad_request("Countdown must be between 1 and 59 seconds."));
        }
    }
    let avatar = match body.avatar.as_deref() {
        Some(value) => Some(session::normalize_avatar(Some(value)).map_err(ApiError::bad_request)?),
        None => None,
    };
    if let Some(new_pin) = body.pin.as_deref() {
        if account.user.pin_set {
            let current = body.current_pin.clone().unwrap_or_default();
            let stored = app
                .db
                .call(move |c| users::password_hash(c, user_id))
                .await?
                .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
            let ok = tokio::task::spawn_blocking(move || password::verify_password(&current, &stored))
                .await
                .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "PIN check failed."))?;
            if !ok {
                return Err(ApiError::new(StatusCode::UNAUTHORIZED, "invalid_pin", "Current PIN is not correct."));
            }
        }
        if new_pin.is_empty() {
            app.db.call(move |c| users::clear_pin(c, user_id)).await?;
        } else {
            session::validate_pin(new_pin).map_err(ApiError::bad_request)?;
            let new_pin = new_pin.to_owned();
            let hash = tokio::task::spawn_blocking(move || password::hash_password(&new_pin))
                .await
                .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Could not save the PIN."))?;
            app.db.call(move |c| users::set_pin(c, user_id, &hash)).await?;
        }
    }
    let lang = body.audio_lang.clone();
    let hide = body.hide_adult;
    let tunnel = body.tunnel_playback;
    let skip_nag = body.skip_update_nag;
    let countdown = body.countdown_secs;
    let playback_countdown = body.playback_countdown;
    let next_episode_countdown = body.next_episode_countdown;
    let threshold = body.sync_threshold;
    app.db
        .call({
            let avatar = avatar.clone();
            move |c| {
                users::update_prefs(c, user_id, lang.as_deref(), hide, tunnel, threshold, skip_nag)?;
                if let Some(secs) = countdown {
                    users::set_countdown_secs(c, user_id, secs)?;
                }
                if let Some(enabled) = playback_countdown {
                    users::set_playback_countdown(c, user_id, enabled)?;
                }
                if let Some(enabled) = next_episode_countdown {
                    users::set_next_episode_countdown(c, user_id, enabled)?;
                }
                if let Some(avatar) = avatar {
                    users::set_avatar(c, user_id, avatar.as_deref())?;
                }
                Ok(())
            }
        })
        .await?;
    let updated = session::session_user(&app, &headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."))?;
    Ok(Json(serde_json::json!({ "account": session::account_json(&updated) })))
}

pub async fn mark_welcomed(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    app.db.call(move |c| users::mark_welcomed(c, user_id)).await?;
    Ok(Json(serde_json::json!({ "welcome_seen": true })))
}

pub async fn unlink(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    let anilist_id = account.user.anilist_user_id;
    if let Some(anilist_id) = anilist_id {
        let key = app.db.secrets();
        app.db
            .call(move |c| {
                if let Some(token) = tokens::get(c, anilist_id, &key)? {
                    tokens::clear(c, &token.access_token, &key)?;
                }
                users::unlink_anilist(c, anilist_id)?;
                Ok(())
            })
            .await?;
    }
    let updated = session::session_user(&app, &headers)
        .await?
        .unwrap_or(account);
    let _ = user_id;
    Ok(Json(serde_json::json!({ "account": session::account_json(&updated) })))
}

pub async fn upload_avatar(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    if body.len() > MAX_AVATAR_BYTES {
        return Err(ApiError::bad_request("Avatar image must be 512 KB or smaller."));
    }
    let Some((ext, mime)) = image_kind(&body) else {
        return Err(ApiError::bad_request("Avatar upload must be a PNG, JPEG, GIF, or WebP image."));
    };
    let user_id = account.local_id();
    let dir = app.data_dir.join("avatars");
    std::fs::create_dir_all(&dir).map_err(|_| {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "io_error", "Could not store the avatar.")
    })?;
    let path = dir.join(format!("{user_id}.{ext}"));
    std::fs::write(&path, &body).map_err(|_| {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "io_error", "Could not store the avatar.")
    })?;
    let avatar = format!("/avatars/{user_id}");
    app.db
        .call({
            let avatar = avatar.clone();
            move |c| users::set_avatar(c, user_id, Some(&avatar))
        })
        .await?;
    let _ = mime;
    let updated = session::session_user(&app, &headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."))?;
    Ok(Json(serde_json::json!({ "account": session::account_json(&updated) })))
}

pub async fn avatar_file(State(app): State<AppState>, Path(user_id): Path<i64>) -> Result<Response, ApiError> {
    if user_id <= 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "No such avatar."));
    }
    let dir = app.data_dir.join("avatars");
    for (ext, mime) in [("png", "image/png"), ("jpg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp")] {
        let path: PathBuf = dir.join(format!("{user_id}.{ext}"));
        if let Ok(bytes) = std::fs::read(&path) {
            let mut response = bytes.into_response();
            response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
            return Ok(response);
        }
    }
    Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "No such avatar."))
}

fn image_kind(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF8") {
        Some(("gif", "image/gif"))
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}
