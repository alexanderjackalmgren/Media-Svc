//! Optional authenticator binding and PIN recovery.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{rejection::JsonRejection, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::json;

use super::{error::ApiError, session, AppState};
use crate::{db::users, password, totp};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartBody {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmBody {
    code: String,
    #[serde(default)]
    current_pin: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnbindBody {
    #[serde(default)]
    current_pin: String,
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoverBody {
    user_id: i64,
    code: String,
    #[serde(default)]
    pin: String,
    #[serde(default)]
    remember: bool,
}

pub async fn start(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<StartBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let Json(_) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    if account.user.totp_bound {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "totp_bound",
            "An authenticator is already bound to this account.",
        ));
    }
    let secret = totp::generate_secret();
    let user_id = account.local_id();
    let stored = secret.clone();
    let key = app.db.secrets();
    app.db
        .call(move |c| users::set_totp_pending(c, user_id, &stored, &key))
        .await?;
    Ok(Json(json!({
        "secret": secret,
        "otpauth_url": totp::otpauth_url(&account.user.username, &secret),
    })))
}

pub async fn cancel(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    app.db
        .call(move |c| users::clear_totp_pending(c, user_id))
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn confirm(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ConfirmBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    require_pin_if_set(&app, &account, &body.current_pin).await?;
    let user_id = account.local_id();
    let key = app.db.secrets();
    let pending = app
        .db
        .call(move |c| users::totp_pending(c, user_id, &key))
        .await?
        .filter(|secret| !secret.is_empty())
        .ok_or_else(|| ApiError::bad_request("Start authenticator setup first."))?;
    if !totp::verify(&pending, &body.code, now_secs()) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_totp",
            "That authenticator code is not correct.",
        ));
    }
    app.db.call(move |c| users::bind_totp(c, user_id)).await?;
    let updated = session::session_user(&app, &headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."))?;
    Ok(Json(json!({ "account": session::account_json(&updated) })))
}

pub async fn unbind(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<UnbindBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    if !account.user.totp_bound {
        return Err(ApiError::bad_request("No authenticator is bound to this account."));
    }
    if account.user.pin_set {
        require_pin_if_set(&app, &account, &body.current_pin).await?;
    } else {
        let user_id = account.local_id();
        let key = app.db.secrets();
        let secret = app
            .db
            .call(move |c| users::totp_secret(c, user_id, &key))
            .await?
            .flatten_secret()?;
        if !totp::verify(&secret, &body.code, now_secs()) {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_totp",
                "That authenticator code is not correct.",
            ));
        }
    }
    let user_id = account.local_id();
    app.db.call(move |c| users::clear_totp(c, user_id)).await?;
    let updated = session::session_user(&app, &headers)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "Sign in first."))?;
    Ok(Json(json!({ "account": session::account_json(&updated) })))
}

pub async fn recover(
    State(app): State<AppState>,
    body: Result<Json<RecoverBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    if body.user_id <= 0 {
        return Err(ApiError::bad_request("user_id must be a positive integer."));
    }
    let user = app
        .db
        .call(move |c| users::get(c, body.user_id))
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
    if !user.totp_bound {
        return Err(ApiError::bad_request("This account has no authenticator for PIN recovery."));
    }
    let user_id = body.user_id;
    let key = app.db.secrets();
    let secret = app
        .db
        .call(move |c| users::totp_secret(c, user_id, &key))
        .await?
        .flatten_secret()?;
    if !totp::verify(&secret, &body.code, now_secs()) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_totp",
            "That authenticator code is not correct.",
        ));
    }
    if body.pin.is_empty() {
        app.db.call(move |c| users::clear_pin(c, user_id)).await?;
    } else {
        session::validate_pin(&body.pin).map_err(ApiError::bad_request)?;
        let pin = body.pin.clone();
        let hash = tokio::task::spawn_blocking(move || password::hash_password(&pin))
            .await
            .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Could not save the PIN."))?;
        app.db.call(move |c| users::set_pin(c, user_id, &hash)).await?;
    }
    session::issue_session(&app, user_id, body.remember).await
}

async fn require_pin_if_set(app: &AppState, account: &session::SessionUser, current_pin: &str) -> Result<(), ApiError> {
    if !account.user.pin_set {
        return Ok(());
    }
    let user_id = account.local_id();
    let stored = app
        .db
        .call(move |c| users::password_hash(c, user_id))
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "user_not_found", "That account is not on this server."))?;
    let current = current_pin.to_owned();
    let ok = tokio::task::spawn_blocking(move || password::verify_password(&current, &stored))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "PIN check failed."))?;
    if !ok {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "invalid_pin", "Current PIN is not correct."));
    }
    Ok(())
}

trait SecretExt {
    fn flatten_secret(self) -> Result<String, ApiError>;
}

impl SecretExt for Option<String> {
    fn flatten_secret(self) -> Result<String, ApiError> {
        self.filter(|secret| !secret.is_empty()).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "totp_missing",
                "This account has no authenticator for PIN recovery.",
            )
        })
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}
