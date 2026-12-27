//! Local watch-state updates and outbound AniList progress queueing.

use axum::{
    extract::{rejection::JsonRejection, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{error::ApiError, session, AppState};
use crate::db::{library, outbox, watch};


#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressBody {
    anilist_id: i64,
    episode: Option<i64>,
    ep: Option<i64>,
    position_secs: Option<f64>,
    position_sec: Option<f64>,
    duration_secs: Option<f64>,
    #[serde(default)]
    completed: bool,
}

impl ProgressBody {
    fn episode(&self) -> Option<i64> {
        self.episode.or(self.ep)
    }

    fn position(&self) -> f64 {
        self.position_secs.or(self.position_sec).unwrap_or(0.0)
    }
}

pub async fn update(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ProgressBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let user_id = account.local_id();
    let can_sync = account.anilist_valid().is_some();
    let threshold = account.user.sync_threshold;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    validate(&body).map_err(ApiError::bad_request)?;

    let episode = body.episode().expect("validated");
    let position_secs = body.position();
    let completed = body.completed
        || body.duration_secs.is_some_and(|d| d > 0.0 && position_secs / d >= threshold);

    let anilist_id = body.anilist_id;
    let position = if completed { 0.0 } else { position_secs };
    let duration = body.duration_secs;

    let (state, queued) = app
        .db
        .call(move |c| {
            if !library::contains(c, user_id, anilist_id)? {
                return Ok(None);
            }
            let state = watch::put(c, user_id, anilist_id, episode, position, duration)?;
            let mut queued = false;
            if completed {
                watch::bump_progress(c, user_id, anilist_id, episode)?;
                if can_sync {
                    outbox::enqueue_progress(c, user_id, anilist_id, episode)?;
                    queued = true;
                }
            }
            Ok(Some((state, queued)))
        })
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "entry_not_found", "This entry is not in your library."))?;

    Ok(Json(json!({
        "watch_state": state,
        "completed": completed,
        "sync_queued": queued,
    })))
}

fn validate(body: &ProgressBody) -> Result<(), String> {
    if body.anilist_id <= 0 {
        return Err("anilist_id must be positive.".into());
    }
    match body.episode() {
        Some(episode) if episode >= 0 => {}
        Some(_) => return Err("episode must be zero or greater.".into()),
        None => return Err("episode or ep is required.".into()),
    }
    let position = body.position();
    if !position.is_finite() || position < 0.0 {
        return Err("position must be a finite number >= 0.".into());
    }
    if body.duration_secs.is_some_and(|d| !d.is_finite() || d < 0.0) {
        return Err("duration_secs must be a finite number >= 0.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_embed_and_hls_field_names() {
        let hls: ProgressBody = serde_json::from_str(
            r#"{"anilist_id":1,"episode":2,"position_secs":1.0,"duration_secs":10.0}"#,
        )
        .unwrap();
        assert!(validate(&hls).is_ok());
        let embed: ProgressBody =
            serde_json::from_str(r#"{"anilist_id":1,"ep":2,"position_sec":4.5}"#).unwrap();
        assert_eq!(embed.episode(), Some(2));
        assert_eq!(embed.position(), 4.5);
        assert!(validate(&embed).is_ok());
        let bad: ProgressBody = serde_json::from_str(r#"{"anilist_id":1,"ep":2,"position_sec":-1}"#).unwrap();
        assert!(validate(&bad).is_err());
    }
}
