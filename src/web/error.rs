use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

use crate::{anilist::AniListError, db::DbError};

/// The JSON body of every failed API call.
#[derive(Serialize)]
pub struct ApiError {
    #[serde(skip)]
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retryable: false }
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }
}

impl From<DbError> for ApiError {
    fn from(e: DbError) -> Self {
        tracing::error!(error = %e, "database error");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "database_error", "The local database failed. See the server log.")
            .retryable()
    }
}

impl From<crate::resolver::ResolveError> for ApiError {
    fn from(e: crate::resolver::ResolveError) -> Self {
        match e {
            crate::resolver::ResolveError::Db(e) => e.into(),
            crate::resolver::ResolveError::RateLimited { retry_after_secs } => {
                let wait = retry_after_secs.map_or("a minute".into(), |s| format!("{s} seconds"));
                Self::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "catalog_rate_limited",
                    format!("The catalog API is rate limiting requests. Try again in {wait}."),
                )
                .retryable()
            }
            crate::resolver::ResolveError::Unavailable => Self::new(
                StatusCode::BAD_GATEWAY,
                "catalog_unavailable",
                "Could not reach the catalog API.",
            )
            .retryable(),
        }
    }
}

impl From<AniListError> for ApiError {
    fn from(e: AniListError) -> Self {
        match e {
            AniListError::Unauthorized => Self::new(
                StatusCode::UNAUTHORIZED,
                "anilist_unauthorized",
                "AniList no longer accepts this connection. Connect again.",
            ),
            AniListError::RateLimited { retry_after_secs } => {
                let wait = retry_after_secs.map_or("a minute".into(), |s| format!("{s} seconds"));
                let message = format!("AniList is rate limiting requests. Try again in {wait}.");
                Self::new(StatusCode::SERVICE_UNAVAILABLE, "anilist_rate_limited", message).retryable()
            }
            AniListError::Unavailable(detail) => {
                tracing::warn!(%detail, "AniList unavailable");
                Self::new(StatusCode::BAD_GATEWAY, "anilist_unavailable", "Could not reach AniList.").retryable()
            }
            AniListError::Rejected(detail) => {
                Self::new(StatusCode::BAD_GATEWAY, "anilist_error", format!("AniList refused the request: {detail}"))
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        tracing::warn!(status = self.status.as_u16(), code = self.code, message = %self.message, "request failed");
        (self.status, Json(self)).into_response()
    }
}
