//! Stream manifest, segment relay, and proxy diagnostics.

use std::time::Instant;

use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{error::ApiError, AppState};
use crate::{
    db::sources,
    proxy::{headers_applied, playable_url, rewrite_playlist, ProxyError, Relay},
    resolver::{Lang, MediaRef, PlayMode, PlayRequest, RefKind},
};

#[derive(Deserialize)]
pub struct ManifestQuery {
    anilist_id: i64,
    provider: Option<String>,
    ep: Option<i64>,
    lang: Option<Lang>,
}

#[derive(Deserialize)]
pub struct SegmentQuery {
    token: String,
}

pub async fn manifest(
    State(app): State<AppState>,
    Query(query): Query<ManifestQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let source = resolve_source(&app, &headers, &query).await?;
    let url = playable_url(&app.config, &source)?;
    relay_response(&app, &source.provider, &url, &headers).await
}

pub async fn segment(
    State(app): State<AppState>,
    Query(query): Query<SegmentQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let ticket = app.proxy.verify_segment(&query.token)?;
    let url = reqwest::Url::parse(&ticket.url)
        .map_err(|_| ApiError::bad_request("The segment token does not contain a valid URL."))?;
    relay_response(&app, &ticket.provider, &url, &headers).await
}

pub async fn diag(
    State(app): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ManifestQuery>,
) -> Result<Json<Value>, ApiError> {
    let started = Instant::now();
    let source = match resolve_source(&app, &headers, &query).await {
        Ok(source) => source,
        Err(e) => {
            return Ok(Json(json!({
                "ok": false,
                "anilist_id": query.anilist_id,
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "code": e.code,
                "message": e.message,
            })));
        }
    };
    let url = match playable_url(&app.config, &source) {
        Ok(url) => url,
        Err(e) => {
            let err = ApiError::from(e);
            return Ok(Json(json!({
                "ok": false,
                "anilist_id": query.anilist_id,
                "source": source,
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "code": err.code,
                "message": err.message,
            })));
        }
    };

    match app.proxy.probe(&app.config, &source.provider, &url).await {
        Ok(probe) => {
            let ok = probe.kind != "error";
            let message = match probe.kind {
                "hls" => "Playlist fetched. Relative URIs will be rewritten through the proxy.",
                "file" => "File fetched. The player can request byte ranges through the proxy.",
                _ => "The media source refused the request.",
            };
            Ok(Json(json!({
                "ok": ok,
                "anilist_id": query.anilist_id,
                "source": source,
                "kind": probe.kind,
                "status": probe.status,
                "content_type": probe.content_type,
                "final_url": probe.final_url,
                "headers_applied": headers_applied(&app.config, &source.provider),
                "timeout_secs": app.proxy.timeout_secs(),
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "message": message,
            })))
        }
        Err(e) => {
            let err = ApiError::from(e);
            Ok(Json(json!({
                "ok": false,
                "anilist_id": query.anilist_id,
                "source": source,
                "headers_applied": headers_applied(&app.config, &source.provider),
                "timeout_secs": app.proxy.timeout_secs(),
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "code": err.code,
                "message": err.message,
            })))
        }
    }
}

async fn resolve_source(app: &AppState, headers: &HeaderMap, query: &ManifestQuery) -> Result<MediaRef, ApiError> {
    let lang = query.lang.unwrap_or(Lang::Sub);
    let request = PlayRequest {
        anilist_id: query.anilist_id,
        episode: query.ep.unwrap_or(1).max(1),
        lang,
        provider: query.provider.clone(),
    };
    if let Some(target) = app.resolver.resolve_play(request).await? {
        if target.mode == PlayMode::Embed {
            if !super::play::tunnel_playback(app, headers).await? {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "source_not_playable",
                    "This source plays in embed mode. Use /api/play.",
                ));
            }
            let url = app
                .proxy
                .resolve_embed(&app.config, &target.provider, &target.url, lang)
                .await
                .map_err(ApiError::from)?;
            return Ok(MediaRef { provider: target.provider, kind: RefKind::Url, value: url });
        }
        return Ok(MediaRef { provider: target.provider, kind: RefKind::Url, value: target.url });
    }

    if let Some(provider) = query.provider.as_deref() {
        return app.resolver.resolve(query.anilist_id, provider).await?.ok_or_else(super::play::source_not_found);
    }
    let anilist_id = query.anilist_id;
    let sources = app.db.call(move |c| sources::list_for(c, anilist_id)).await?;
    sources
        .iter()
        .find(|s| s.kind == RefKind::Url)
        .cloned()
        .or_else(|| sources.into_iter().next())
        .ok_or_else(super::play::source_not_found)
}

async fn relay_response(app: &AppState, provider: &str, url: &reqwest::Url, headers: &HeaderMap) -> Result<Response, ApiError> {
    let range = header_str(headers, header::RANGE);
    let if_range = header_str(headers, header::IF_RANGE);
    match app.proxy.relay(&app.config, provider, url, range, if_range).await? {
        Relay::Playlist { final_url, body } => {
            let rewritten = rewrite_playlist(&body, &final_url, |target| app.proxy.issue_segment(provider, target))
                .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, "playlist_invalid", e))?;
            let mut response = rewritten.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.apple.mpegurl"));
            Ok(response)
        }
        Relay::Body { status, headers, body } => {
            let mut response = Response::new(body);
            *response.status_mut() = status;
            *response.headers_mut() = headers;
            if is_caption_file(url) {
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/vtt; charset=utf-8"),
                );
            }
            Ok(response)
        }
    }
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn is_caption_file(url: &reqwest::Url) -> bool {
    url.path().to_ascii_lowercase().ends_with(".vtt")
}

impl From<ProxyError> for ApiError {
    fn from(e: ProxyError) -> Self {
        match e {
            ProxyError::Busy => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "proxy_busy",
                "Too many streams are already running. Try again in a moment.",
            )
            .retryable(),
            ProxyError::Timeout => {
                Self::new(StatusCode::GATEWAY_TIMEOUT, "proxy_timeout", "The upstream request timed out.").retryable()
            }
            ProxyError::Unavailable(detail) => {
                tracing::warn!(%detail, "upstream unavailable");
                Self::new(StatusCode::BAD_GATEWAY, "proxy_unavailable", "Could not reach the media source.").retryable()
            }
            ProxyError::Rejected(detail) => {
                Self::new(StatusCode::BAD_GATEWAY, "proxy_error", format!("The media source refused the request: {detail}"))
            }
            ProxyError::BadToken(detail) => Self::new(StatusCode::BAD_REQUEST, "invalid_token", detail),
            ProxyError::NotPlayable(detail) => Self::new(StatusCode::CONFLICT, "source_not_playable", detail),
        }
    }
}
