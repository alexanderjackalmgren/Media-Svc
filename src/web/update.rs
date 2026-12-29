//! Settings endpoints for checking and installing Media-Svc updates.

use std::time::Duration;

use axum::{extract::State, http::HeaderMap, Json};
use serde_json::{json, Value};

use super::{error::ApiError, session, AppState};
use crate::update;

pub async fn status(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    Ok(Json(status_json()))
}

pub async fn check(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    let client = update::client().map_err(update_error)?;
    let build = update::latest_build(&client).await.map_err(update_error)?;
    let mut body = status_json();
    body["update_available"] = json!(update::update_available(&build));
    body["message"] = json!(if update::update_available(&build) {
        "A newer Media-Svc build is ready to install."
    } else {
        "This install is up to date."
    });
    Ok(Json(body))
}

pub async fn releases(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    let client = update::client().map_err(update_error)?;
    let releases = update::recent_releases(&client).await.map_err(update_error)?;
    Ok(Json(json!({
        "current": update::current_commit(),
        "releases": releases.into_iter().map(|release| json!({
            "tag": release.tag,
            "commit": release.commit,
            "published_at": release.published_at,
            "current": release.current,
        })).collect::<Vec<_>>(),
    })))
}

pub async fn install(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    let tag = install_tag(&body)?;
    let client = update::client().map_err(update_error)?;
    let build = if let Some(tag) = tag.as_deref() {
        update::build_for_tag(&client, tag).await.map_err(update_error)?
    } else {
        update::latest_build(&client).await.map_err(update_error)?
    };
    if tag.is_none() && !update::update_available(&build) {
        return Err(ApiError::bad_request("This install is already up to date."));
    }
    if tag.is_some() && !update::update_available(&build) {
        return Err(ApiError::bad_request("That version is already running."));
    }
    let bytes = update::download_build(&client, &build).await.map_err(update_error)?;
    update::stage_binary(&bytes).map_err(update_error)?;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        if let Err(error) = update::apply_staged_update() {
            tracing::error!(%error, "media-svc update failed");
            return;
        }
        std::process::exit(0);
    });
    Ok(Json(json!({
        "restarting": true,
        "message": if tag.is_some() {
            "Selected version installed. Media-Svc is restarting."
        } else {
            "Update installed. Media-Svc is restarting."
        }
    })))
}

fn install_tag(body: &[u8]) -> Result<Option<String>, ApiError> {
    if body.is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::bad_request("Choose a published Media-Svc version."))?;
    let Some(tag) = value.get("tag").and_then(Value::as_str).map(str::trim).filter(|tag| !tag.is_empty()) else {
        return Ok(None);
    };
    if !update::valid_release_tag(tag) {
        return Err(ApiError::bad_request("That release name is not a Media-Svc build."));
    }
    Ok(Some(tag.to_string()))
}

fn status_json() -> Value {
    json!({
        "version": update::VERSION,
        "docker": update::running_in_docker(),
        "asset": update::asset_name(),
    })
}

fn update_error(message: String) -> ApiError {
    ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "update_failed", message).retryable()
}
