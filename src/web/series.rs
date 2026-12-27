//! Series detail page data from AniList, merged with local library state.

use axum::{
    extract::{
        rejection::PathRejection,
        Path, State,
    },
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Serialize;

use super::{error::ApiError, session, AppState};
use crate::{
    anilist::{AniListError, SeriesDetails},
    db::{library, mappings, series},
};

const CACHE_TTL_SECS: i64 = 60 * 60;

#[derive(Serialize)]
pub struct SeriesResponse {
    #[serde(flatten)]
    series: SeriesDetails,
    in_library: bool,
    list_status: Option<String>,
    progress: i64,
}

pub async fn get(
    State(app): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<SeriesResponse>, ApiError> {
    let Path(anilist_id) = id.map_err(|e| ApiError::bad_request(e.body_text()))?;
    if anilist_id <= 0 {
        return Err(ApiError::bad_request("anilist_id must be a positive integer."));
    }
    let details = load_series(&app, &headers, anilist_id).await?;
    let mal_id = details.mal_id;
    app.db
        .call(move |c| mappings::upsert_mal(c, anilist_id, mal_id))
        .await?;

    let account = session::session_user(&app, &headers).await?;
    let (library_source, entry) = if let Some(account) = &account {
        let user_id = account.local_id();
        app.db
            .call(move |c| Ok((library::source(c, user_id)?, library::get(c, user_id, anilist_id)?)))
            .await?
    } else {
        (None, None)
    };
    let overlay = account.is_none() || library_source.as_deref() == Some("anilist");
    let entry = overlay.then_some(entry).flatten();
    Ok(Json(SeriesResponse {
        in_library: entry.is_some(),
        list_status: entry.as_ref().map(|item| item.status.clone()),
        progress: entry.as_ref().map(|item| item.progress).unwrap_or(0),
        series: details,
    }))
}

async fn load_series(app: &AppState, headers: &HeaderMap, anilist_id: i64) -> Result<SeriesDetails, ApiError> {
    let cached = app.db.call(move |c| series::get(c, anilist_id)).await?;
    if let Some((payload, fetched_at)) = &cached {
        if now_secs().saturating_sub(*fetched_at) < CACHE_TTL_SECS {
            if let Ok(details) = serde_json::from_str::<SeriesDetails>(payload) {
                if !relation_meta_missing(payload) {
                    return Ok(details);
                }
            }
        }
    }
    let token = session::valid_token(app, headers).await?;
    let access = token.as_ref().map(|t| t.access_token.clone());
    let result = app.anilist.series(&app.anilist_config(), access.as_deref(), anilist_id).await;
    if let (Err(AniListError::Unauthorized), Some(token)) = (&result, token) {
        session::drop_token(app, token.access_token.clone()).await?;
    }
    match result {
        Ok(details) => {
            let payload = serde_json::to_string(&details).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database_error",
                    "Could not cache series details.",
                )
            })?;
            app.db.call(move |c| series::put(c, anilist_id, &payload)).await?;
            Ok(details)
        }
        Err(AniListError::Rejected(detail)) if missing_series(&detail) => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "series_not_found",
            "AniList has no anime with that id.",
        )),
        Err(e) => {
            if let Some((payload, _)) = cached {
                if let Ok(details) = serde_json::from_str::<SeriesDetails>(&payload) {
                    tracing::warn!(anilist_id, error = ?e, "using stale series cache");
                    return Ok(details);
                }
            }
            Err(e.into())
        }
    }
}

fn relation_meta_missing(payload: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
        return true;
    };
    value
        .get("relations")
        .and_then(|relations| relations.as_array())
        .and_then(|relations| relations.first())
        .is_some_and(|relation| relation.get("average_score").is_none())
}

fn missing_series(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("no anime") || detail.contains("not found")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use crate::anilist::SeriesDetails;

    #[test]
    fn cached_payload_round_trips() {
        let details = SeriesDetails {
            anilist_id: 21,
            mal_id: Some(21),
            site_url: None,
            title_english: Some("One Piece".into()),
            title_romaji: None,
            title_native: None,
            title_user_preferred: None,
            banner_url: None,
            cover_url: None,
            format: Some("TV".into()),
            status: Some("RELEASING".into()),
            episodes: None,
            duration: Some(24),
            season: None,
            season_year: None,
            start_date: None,
            end_date: None,
            average_score: Some(87),
            popularity: Some(1),
            source: Some("MANGA".into()),
            description: Some("Pirates.".into()),
            genres: vec!["Action".into()],
            studios: vec!["Toei".into()],
            next_airing_episode: Some(1100),
            relations: Vec::new(),
        };
        let payload = serde_json::to_string(&details).unwrap();
        let parsed: SeriesDetails = serde_json::from_str(&payload).unwrap();
        assert_eq!(parsed.anilist_id, 21);
        assert_eq!(parsed.studios, ["Toei"]);
    }
}
