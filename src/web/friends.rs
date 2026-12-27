//! AniList friends: followed users, the titles they have watched, and private messages.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use axum::{extract::State, http::HeaderMap, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{error::ApiError, session, AppState};
use crate::anilist::{AniListError, Friend};

const CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_MESSAGE: usize = 10_000;

#[derive(Clone, Default)]
pub struct FriendsCache {
    entries: HashMap<i64, CachedFriends>,
}

#[derive(Clone)]
struct CachedFriends {
    loaded_at: Instant,
    friends: Vec<Friend>,
    watched: HashMap<i64, Vec<Friend>>,
}

impl FriendsCache {
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageBody {
    recipient_id: i64,
    message: String,
}

pub async fn list(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let Some(token) = account.anilist_valid().cloned() else {
        return Ok(Json(json!({ "friends": [], "watched": {} })));
    };
    let snapshot = load_friends(&app, token.user_id, &token.access_token).await?;
    let watched = snapshot
        .watched
        .iter()
        .map(|(media_id, friends)| (media_id.to_string(), friends))
        .collect::<HashMap<_, _>>();
    Ok(Json(json!({
        "friends": snapshot.friends,
        "watched": watched,
    })))
}

pub async fn message(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<MessageBody>,
) -> Result<Json<Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let token = account.anilist_valid().cloned().ok_or_else(|| {
        ApiError::bad_request("Connect AniList before sending a message.")
    })?;
    let message = body.message.trim();
    if message.chars().count() < 2 || message.chars().count() > MAX_MESSAGE {
        return Err(ApiError::bad_request("A message must be between 2 and 10000 characters."));
    }
    let snapshot = load_friends(&app, token.user_id, &token.access_token).await?;
    if !snapshot.friends.iter().any(|friend| friend.id == body.recipient_id) {
        return Err(ApiError::bad_request("Choose someone you follow on AniList."));
    }
    app.anilist
        .send_message(&app.anilist_config(), &token.access_token, body.recipient_id, message)
        .await
        .map_err(friend_error)?;
    Ok(Json(json!({ "sent": true })))
}

async fn load_friends(app: &AppState, user_id: i64, token: &str) -> Result<CachedFriends, ApiError> {
    if let Some(cached) = app.friends_cache.lock().unwrap_or_else(|e| e.into_inner()).entries.get(&user_id) {
        if cached.loaded_at.elapsed() < CACHE_TTL {
            return Ok(cached.clone());
        }
    }
    let cfg = app.anilist_config();
    let friends = app.anilist.following(&cfg, token, user_id).await.map_err(friend_error)?;
    let mut watched: HashMap<i64, Vec<Friend>> = HashMap::new();
    for friend in &friends {
        let entries = match app.anilist.watched_anime(&cfg, token, friend.id).await {
            Ok(entries) => entries,
            Err(AniListError::Unauthorized) => return Err(friend_error(AniListError::Unauthorized)),
            Err(AniListError::RateLimited { retry_after_secs }) => {
                return Err(friend_error(AniListError::RateLimited { retry_after_secs }));
            }
            Err(error) => {
                tracing::warn!(friend_id = friend.id, error = %friend_error_text(&error), "could not read a followed AniList list");
                continue;
            }
        };
        for media_id in entries {
            watched.entry(media_id).or_default().push(friend.clone());
        }
    }
    let snapshot = CachedFriends {
        loaded_at: Instant::now(),
        friends,
        watched,
    };
    app.friends_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .insert(user_id, snapshot.clone());
    Ok(snapshot)
}

fn friend_error(error: AniListError) -> ApiError {
    error.into()
}

fn friend_error_text(error: &AniListError) -> String {
    match error {
        AniListError::Unauthorized => "unauthorized".into(),
        AniListError::RateLimited { .. } => "rate limited".into(),
        AniListError::Unavailable(detail) | AniListError::Rejected(detail) => detail.clone(),
    }
}
