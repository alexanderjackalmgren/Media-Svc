//! Airing schedule and local read state for AniList airing notifications.

use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Query, State,
    },
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{error::ApiError, session, AppState};
use crate::{
    anilist::{AiringNotification, AiringSchedule, AniListError},
    db::{airing, library},
};

#[derive(Deserialize)]
pub struct AiringParams {
    include_planning: Option<String>,
    past_hours: Option<i64>,
    ahead_days: Option<i64>,
}

#[derive(Serialize)]
pub struct AiringResponse {
    fetched_at: i64,
    include_planning: bool,
    past_hours: i64,
    ahead_days: i64,
    entries: Vec<AiringEntry>,
}

#[derive(Serialize)]
pub struct AiringEntry {
    id: i64,
    anilist_id: i64,
    title: String,
    cover_image: Option<String>,
    episode: i64,
    airing_at: i64,
    time_until_airing: i64,
    user_progress: i64,
}

#[derive(Serialize)]
pub struct NotificationResponse {
    unread: usize,
    fetched_at: i64,
    entries: Vec<NotificationEntry>,
}

#[derive(Serialize)]
struct NotificationEntry {
    id: i64,
    anilist_id: i64,
    title: String,
    cover_image: Option<String>,
    episode: i64,
    created_at: i64,
    read: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadBody {
    #[serde(default)]
    ids: Vec<i64>,
}

pub async fn schedule(
    State(app): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<AiringParams>, QueryRejection>,
) -> Result<Json<AiringResponse>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let token = account.anilist_valid().cloned().ok_or_else(|| {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "anilist_unauthorized",
            "Link AniList to load the airing schedule.",
        )
    })?;
    let Query(params) = query.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let include_planning = flag(params.include_planning.as_deref());
    let defaults = app.config.airing.clone();
    let past_hours = bound(params.past_hours.unwrap_or(defaults.past_hours), 1, 72, "past_hours")?;
    let ahead_days = bound(params.ahead_days.unwrap_or(defaults.ahead_days), 1, 14, "ahead_days")?;
    let user_id = account.local_id();
    let ttl = defaults.cache_ttl_secs;
    let now = now_secs();

    let cached = app
        .db
        .call(move |c| airing::cache_get(c, user_id, include_planning, past_hours, ahead_days))
        .await?;
    let schedules = if let Some((payload, fetched_at)) = cached.filter(|(_, fetched_at)| now - fetched_at < ttl) {
        serde_json::from_str::<Vec<AiringSchedule>>(&payload)
            .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "cache_error", "The airing cache could not be read."))?
            .into_iter()
            .map(|row| (row, fetched_at))
            .collect::<Vec<_>>()
    } else {
        let sources = app
            .db
            .call(move |c| library::airing_sources(c, user_id, include_planning))
            .await?;
        let ids: Vec<i64> = sources.iter().map(|entry| entry.anilist_id).collect();
        let from = now - past_hours * 3600;
        let to = now + ahead_days * 24 * 3600;
        let fetched = match app
            .anilist
            .airing_schedules(&app.anilist_config(), Some(&token.access_token), &ids, from, to)
            .await
        {
            Ok(rows) => rows,
            Err(AniListError::Unauthorized) => {
                session::drop_token(&app, token.access_token.clone()).await?;
                return Err(AniListError::Unauthorized.into());
            }
            Err(e) => return Err(e.into()),
        };
        let payload = serde_json::to_string(&fetched).unwrap_or_else(|_| "[]".into());
        app.db
            .call(move |c| airing::cache_put(c, user_id, include_planning, past_hours, ahead_days, &payload))
            .await?;
        fetched.into_iter().map(|row| (row, now)).collect()
    };

    let fetched_at = schedules.first().map(|(_, fetched_at)| *fetched_at).unwrap_or(now);
    let sources = app
        .db
        .call(move |c| library::airing_sources(c, user_id, include_planning))
        .await?;
    let progress: HashMap<i64, i64> = sources.into_iter().map(|entry| (entry.anilist_id, entry.progress)).collect();
    let mut entries: Vec<AiringEntry> = schedules
        .into_iter()
        .filter_map(|(row, _)| {
            let user_progress = *progress.get(&row.anilist_id)?;
            Some(AiringEntry {
                id: row.id,
                anilist_id: row.anilist_id,
                title: row.title,
                cover_image: row.cover_image,
                episode: row.episode,
                airing_at: row.airing_at,
                time_until_airing: row.airing_at - now,
                user_progress,
            })
        })
        .collect();
    entries.sort_by_key(|row| (row.airing_at, row.id));
    Ok(Json(AiringResponse {
        fetched_at,
        include_planning,
        past_hours,
        ahead_days,
        entries,
    }))
}

pub async fn notifications(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<NotificationResponse>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let token = account.anilist_valid().cloned().ok_or_else(|| {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "anilist_unauthorized",
            "Link AniList to load airing alerts.",
        )
    })?;
    let user_id = account.local_id();
    let ttl = app.config.airing.cache_ttl_secs;
    let now = now_secs();
    let cached = app.db.call(move |c| airing::notification_cache_get(c, user_id)).await?;
    let (rows, fetched_at) = if let Some((payload, fetched_at)) = cached.filter(|(_, fetched_at)| now - fetched_at < ttl) {
        let rows = serde_json::from_str::<Vec<AiringNotification>>(&payload).map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "cache_error",
                "The notification cache could not be read.",
            )
        })?;
        (rows, fetched_at)
    } else {
        let fetched = match app.anilist.airing_notifications(&app.anilist_config(), &token.access_token).await {
            Ok(rows) => rows,
            Err(AniListError::Unauthorized) => {
                session::drop_token(&app, token.access_token.clone()).await?;
                return Err(AniListError::Unauthorized.into());
            }
            Err(e) => return Err(e.into()),
        };
        let payload = serde_json::to_string(&fetched).unwrap_or_else(|_| "[]".into());
        app.db
            .call(move |c| airing::notification_cache_put(c, user_id, &payload))
            .await?;
        (fetched, now)
    };
    let read: HashSet<i64> = app.db.call(move |c| airing::read_ids(c, user_id)).await?.into_iter().collect();
    let entries: Vec<NotificationEntry> = rows
        .into_iter()
        .map(|row| NotificationEntry {
            read: read.contains(&row.id),
            id: row.id,
            anilist_id: row.anilist_id,
            title: row.title,
            cover_image: row.cover_image,
            episode: row.episode,
            created_at: row.created_at,
        })
        .collect();
    let unread = entries.iter().filter(|entry| !entry.read).count();
    Ok(Json(NotificationResponse { unread, fetched_at, entries }))
}

pub async fn mark_read(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ReadBody>, JsonRejection>,
) -> Result<Json<NotificationResponse>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    let ids = match body {
        Ok(Json(body)) => body.ids,
        Err(_) => Vec::new(),
    };
    let ids: Vec<i64> = if ids.is_empty() {
        let cached = app.db.call(move |c| airing::notification_cache_get(c, user_id)).await?;
        cached
            .and_then(|(payload, _)| serde_json::from_str::<Vec<AiringNotification>>(&payload).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|row| row.id)
            .collect()
    } else {
        ids.into_iter().filter(|id| *id > 0).collect()
    };
    let read_at_ms = now_ms();
    app.db
        .call(move |c| airing::mark_read(c, user_id, &ids, read_at_ms))
        .await?;
    notifications(State(app), headers).await
}

fn flag(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "true" | "yes" | "on"))
}

fn bound(value: i64, min: i64, max: i64, name: &str) -> Result<i64, ApiError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(ApiError::bad_request(format!("{name} must be between {min} and {max}.")))
    }
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
