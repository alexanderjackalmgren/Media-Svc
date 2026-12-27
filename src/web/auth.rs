//! AniList OAuth2 enrollment. The connected AniList name is the profile name.
//! Failures go back to the UI as `/?auth_error=<code>` instead of JSON.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;

use super::{error::ApiError, session, AppState};
use crate::{
    anilist,
    db::{library, tokens, users},
};

#[derive(Deserialize)]
pub struct CallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub async fn start(State(app): State<AppState>, headers: HeaderMap) -> Redirect {
    let cfg = app.anilist_config();
    if !cfg.is_configured() {
        app.credential_retry.store(true, std::sync::atomic::Ordering::Relaxed);
        return failed("not_configured");
    }
    let local_id = session::session_user(&app, &headers)
        .await
        .ok()
        .flatten()
        .map(|account| account.local_id());
    let now = now_secs();
    let Ok(state) = app.db.call(move |c| crate::db::oauth::issue(c, local_id, now)).await else {
        return failed("anilist_error");
    };
    Redirect::to(&anilist::authorize_url(&cfg, &state))
}

pub async fn callback(State(app): State<AppState>, Query(params): Query<CallbackParams>) -> Response {
    let Some(state) = params.state.as_deref().map(str::to_owned) else {
        return failed("state_invalid").into_response();
    };
    let now = now_secs();
    let Ok(Some(local_user_id)) = app.db.call(move |c| crate::db::oauth::consume(c, &state, now)).await else {
        return failed("state_invalid").into_response();
    };
    let code = match (params.code, params.error) {
        (Some(code), None) => code,
        (_, Some(e)) if e == "access_denied" => return failed("access_denied").into_response(),
        _ => return failed("anilist_error").into_response(),
    };
    match connect(&app, &code, local_user_id).await {
        Ok(ConnectResult::SignedIn { cookie, pin_set }) => {
            let target = if pin_set { "/?connected=1" } else { "/?connected=1&set_pin=1" };
            let mut response = Redirect::to(target).into_response();
            response.headers_mut().append(header::SET_COOKIE, cookie);
            response
        }
        Ok(ConnectResult::NeedsPin { user_id }) => {
            Redirect::to(&format!("/?choose={user_id}")).into_response()
        }
        Err(e) => {
            tracing::warn!(code = e.code, message = %e.message, "AniList connection failed");
            if e.code == "anilist_unauthorized" || e.code == "not_configured" {
                app.credential_retry.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            failed(e.code).into_response()
        }
    }
}

enum ConnectResult {
    SignedIn { cookie: axum::http::HeaderValue, pin_set: bool },
    NeedsPin { user_id: i64 },
}

async fn connect(app: &AppState, code: &str, local_user_id: Option<i64>) -> Result<ConnectResult, ApiError> {
    let cfg = app.anilist_config();
    let token = app.anilist.exchange_code(&cfg, code).await?;
    let viewer = app.anilist.viewer(&cfg, &token.access_token).await?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let avatar = viewer.avatar.clone();
    let token = tokens::Token {
        access_token: token.access_token,
        expires_at: now.saturating_add(token.expires_in),
        user_id: viewer.id,
        username: viewer.name.clone(),
    };
    let anilist_id = token.user_id;
    let username = viewer.name;
    let key = app.db.secrets();
    let saved = app
        .db
        .call(move |c| {
            let owner = users::local_for_anilist(c, anilist_id)?;
            let local_id = match (local_user_id, owner) {
                (Some(local_id), Some(owner)) if owner != local_id => return Ok(Err("taken")),
                (Some(local_id), _) => {
                    if users::get(c, local_id)?.is_none() {
                        return Ok(Err("missing"));
                    }
                    local_id
                }
                (None, Some(owner)) => owner,
                (None, None) => {
                    let created = users::create(c, &username, "", avatar.as_deref())?;
                    created.id
                }
            };
            tokens::save(c, &token, &key)?;
            users::link_anilist(c, local_id, anilist_id)?;
            users::set_username(c, local_id, &username)?;
            if let Some(avatar) = avatar.as_deref() {
                users::set_avatar(c, local_id, Some(avatar))?;
            }
            if library::source(c, local_id)?.is_none() {
                users::rekey_library(c, anilist_id, local_id)?;
            }
            let pin_set = users::get(c, local_id)?.is_some_and(|user| user.pin_set);
            Ok(Ok((local_id, pin_set)))
        })
        .await?
        .map_err(|reason| match reason {
            "taken" => ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "anilist_taken",
                "That AniList account is already connected on this server.",
            ),
            _ => ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "no_session", "Sign in before reconnecting AniList."),
        })?;
    let (local_id, pin_set) = saved;
    if let Err(e) = super::library::pull(app, local_id).await {
        tracing::warn!(code = e.code, "AniList connected, but the library cache was not updated");
    }
    app.credential_retry.store(false, std::sync::atomic::Ordering::Relaxed);
    if local_user_id.is_none() && pin_set {
        return Ok(ConnectResult::NeedsPin { user_id: local_id });
    }
    let cookie = session::issue_cookie(app, local_id, false).await?;
    Ok(ConnectResult::SignedIn { cookie, pin_set })
}

fn failed(code: &str) -> Redirect {
    Redirect::to(&format!("/?auth_error={code}"))
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
