//! `GET /api/play` resolves an episode to an embed or HLS target.

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{error::ApiError, session, AppState};
use crate::resolver::{Lang, PlayMode, PlayRequest};

#[derive(Deserialize)]
pub struct PlayQuery {
    anilist_id: i64,
    ep: Option<i64>,
    lang: Option<Lang>,
    provider: Option<String>,
}

#[derive(Serialize)]
pub struct PlayResponse {
    mode: PlayMode,
    url: String,
    provider: String,
    allowed_origin: Option<String>,
    expires_in_secs: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tracks: Vec<PlayTrack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    intro: Option<crate::proxy::SkipRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outro: Option<crate::proxy::SkipRange>,
}

#[derive(Serialize)]
struct PlayTrack {
    label: String,
    lang: String,
    default: bool,
    url: String,
}

pub async fn play(
    State(app): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PlayQuery>,
) -> Result<Json<PlayResponse>, ApiError> {
    let episode = query.ep.unwrap_or(1).max(1);
    let lang = query.lang.unwrap_or(Lang::Sub);
    let target = app
        .resolver
        .resolve_play(PlayRequest {
            anilist_id: query.anilist_id,
            episode,
            lang,
            provider: query.provider.clone(),
        })
        .await?
        .ok_or_else(source_not_found)?;

    let tunnel = tunnel_playback(&app, &headers).await?;
    let mut tracks = Vec::new();
    let mut intro = None;
    let mut outro = None;
    let (mode, url, allowed_origin) = if tunnel && target.mode == PlayMode::Embed {
        let playback = app
            .proxy
            .resolve_embed_playback(&app.config, &target.provider, &target.url, lang)
            .await
            .map_err(tunnel_error)?;
        intro = playback.intro;
        outro = playback.outro;
        tracks = playback
            .tracks
            .into_iter()
            .filter_map(|track| {
                let parsed = reqwest::Url::parse(&track.url).ok()?;
                Some(PlayTrack {
                    label: track.label,
                    lang: track.lang,
                    default: track.default,
                    url: app.proxy.issue_segment(&target.provider, &parsed),
                })
            })
            .collect();
        (PlayMode::Hls, manifest_path(query.anilist_id, episode, lang, query.provider.as_deref(), &target.provider), None)
    } else {
        let url = match target.mode {
            PlayMode::Embed => target.url.clone(),
            PlayMode::Hls => manifest_path(query.anilist_id, episode, lang, query.provider.as_deref(), &target.provider),
        };
        (target.mode, url, target.allowed_origin.clone())
    };

    Ok(Json(PlayResponse {
        mode,
        url,
        provider: target.provider,
        allowed_origin,
        expires_in_secs: None,
        tracks,
        intro,
        outro,
    }))
}

pub async fn tunnel_playback(app: &AppState, headers: &HeaderMap) -> Result<bool, ApiError> {
    Ok(session::session_user(app, headers)
        .await?
        .is_some_and(|account| account.user.tunnel_playback))
}

pub fn manifest_path(anilist_id: i64, episode: i64, lang: Lang, requested: Option<&str>, resolved: &str) -> String {
    let mut path = format!(
        "/api/stream/manifest?anilist_id={anilist_id}&ep={episode}&lang={}",
        lang.as_str()
    );
    let provider = requested.unwrap_or(resolved);
    path.push_str("&provider=");
    path.push_str(provider);
    path
}

fn tunnel_error(error: crate::proxy::ProxyError) -> ApiError {
    let message = match &error {
        crate::proxy::ProxyError::Timeout => "The embed player timed out while Media-Svc opened the stream.".to_owned(),
        crate::proxy::ProxyError::Unavailable(_) => "Media-Svc could not reach the embed player.".to_owned(),
        crate::proxy::ProxyError::Rejected(detail) | crate::proxy::ProxyError::NotPlayable(detail) => detail.clone(),
        crate::proxy::ProxyError::Busy => "The stream proxy is busy. Try again in a moment.".to_owned(),
        crate::proxy::ProxyError::BadToken(_) => "The stream ticket was rejected.".to_owned(),
    };
    ApiError::new(StatusCode::BAD_GATEWAY, "embed_tunnel_failed", message).retryable()
}

pub fn source_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "SOURCE_NOT_FOUND",
        "No source configured for this entry",
    )
}
