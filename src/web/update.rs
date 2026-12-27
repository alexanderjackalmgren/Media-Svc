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

pub async fn install(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session::require_account(&app, &headers).await?;
    if update::running_in_docker() {
        return Err(ApiError::bad_request(
            "This Media-Svc is running in Docker. Update the Docker image to get a newer build.",
        ));
    }
    let client = update::client().map_err(update_error)?;
    let build = update::latest_build(&client).await.map_err(update_error)?;
    if !update::update_available(&build) {
        return Err(ApiError::bad_request("This install is already up to date."));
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
        "message": "Update installed. Media-Svc is restarting."
    })))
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
