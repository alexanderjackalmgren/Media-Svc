//! AniList discover search and authenticated add-to-list.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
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
    anilist::{AniListError, DiscoverFilters, DiscoverMedia, FilterCatalog},
    db::{filters, library, outbox},
};

const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const CACHE_CAP: usize = 64;
const DEFAULT_PER_PAGE: u32 = 50;
const MAX_PER_PAGE: u32 = 50;
const MAX_PAGE_DEPTH: u32 = 5000;
const MAX_QUERY_LEN: usize = 100;
const MAX_FILTERS: usize = 20;
const FILTER_TTL_SECS: i64 = 24 * 60 * 60;
const DEFAULT_MIN_TAG_RANK: i64 = 60;
const BROWSE_SORTS: &[&str] = &["TRENDING_DESC", "POPULARITY_DESC", "SCORE_DESC"];
const LIST_STATUSES: &[&str] = &["CURRENT", "PLANNING", "COMPLETED", "PAUSED", "DROPPED", "REPEATING"];

#[derive(Default)]
pub struct DiscoverCache {
    inner: Mutex<HashMap<String, CacheEntry>>,
}

struct CacheEntry {
    expires: Instant,
    page: CachedPage,
}

#[derive(Clone)]
struct CachedPage {
    has_next_page: bool,
    media: Vec<DiscoverMedia>,
}

#[derive(Deserialize)]
pub struct DiscoverParams {
    q: Option<String>,
    sort: Option<String>,
    page: Option<u32>,
    per_page: Option<u32>,
    genres: Option<String>,
    tags: Option<String>,
    exclude_tags: Option<String>,
    min_tag_rank: Option<i64>,
}

#[derive(Deserialize)]
pub struct FilterParams {
    include_adult: Option<String>,
}

#[derive(Serialize)]
pub struct DiscoverResponse {
    page: u32,
    per_page: u32,
    sort: String,
    has_next_page: bool,
    results: Vec<DiscoverResult>,
}

#[derive(Serialize)]
struct DiscoverResult {
    #[serde(flatten)]
    media: DiscoverMedia,
    list_status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryBody {
    anilist_id: i64,
    status: String,
    progress: Option<i64>,
}

#[derive(Serialize)]
pub struct EntryResponse {
    entry: library::LibraryEntry,
    queued: bool,
}

struct DiscoverQuery {
    search: Option<String>,
    sort: String,
    page: u32,
    per_page: u32,
    filters: DiscoverFilters,
    cache_key: String,
}

pub async fn list_filters(
    State(app): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<FilterParams>, QueryRejection>,
) -> Result<Json<FilterCatalog>, ApiError> {
    let Query(params) = params.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let hide_adult = session::session_user(&app, &headers)
        .await?
        .map(|account| account.user.hide_adult)
        .unwrap_or(true);
    let requested_adult = matches!(
        params.include_adult.as_deref().map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true" | "yes")
    );
    let include_adult = requested_adult && !hide_adult;
    let catalog = load_filter_catalog(&app, &headers).await?;
    Ok(Json(FilterCatalog {
        genres: catalog.genres,
        tags: catalog.tags.into_iter().filter(|tag| include_adult || !tag.is_adult).collect(),
    }))
}

async fn load_filter_catalog(app: &AppState, headers: &HeaderMap) -> Result<FilterCatalog, ApiError> {
    let cached = app.db.call(|c| filters::get(c)).await?;
    if let Some((payload, fetched_at)) = &cached {
        let age = now_secs().saturating_sub(*fetched_at);
        if age < FILTER_TTL_SECS {
            if let Ok(catalog) = serde_json::from_str::<FilterCatalog>(payload) {
                return Ok(catalog);
            }
        }
    }
    let token = session::valid_token(app, headers).await?;
    let access = token.as_ref().map(|t| t.access_token.clone());
    let cfg = app.anilist_config();
    let result = app.anilist.filter_catalog(&cfg, access.as_deref()).await;
    if let (Err(AniListError::Unauthorized), Some(token)) = (&result, token) {
        session::drop_token(app, token.access_token.clone()).await?;
    }
    match result {
        Ok(catalog) => {
            let payload = serde_json::to_string(&catalog).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database_error",
                    "Could not cache AniList filters.",
                )
            })?;
            app.db.call(move |c| filters::put(c, &payload)).await?;
            Ok(catalog)
        }
        Err(e) => {
            if let Some((payload, _)) = cached {
                if let Ok(catalog) = serde_json::from_str::<FilterCatalog>(&payload) {
                    tracing::warn!(error = ?e, "using stale AniList filter catalog");
                    return Ok(catalog);
                }
            }
            Err(e.into())
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub async fn search(
    State(app): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<DiscoverParams>, QueryRejection>,
) -> Result<Json<DiscoverResponse>, ApiError> {
    let Query(params) = params.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let mut query = parse_query(params).map_err(ApiError::bad_request)?;
    let hide_adult = session::session_user(&app, &headers)
        .await?
        .map(|account| account.user.hide_adult)
        .unwrap_or(true);
    query.cache_key.push_str(if hide_adult { "|adult0" } else { "|adult1" });

    let cached = app.discover_cache.get(&query.cache_key);
    let page = if let Some(page) = cached {
        page
    } else {
        let token = session::valid_token(&app, &headers).await?;
        let access = token.as_ref().map(|t| t.access_token.clone());
        let result = app
            .anilist
            .discover(
                &app.anilist_config(),
                access.as_deref(),
                &crate::anilist::DiscoverRequest {
                    page: query.page,
                    per_page: query.per_page,
                    search: query.search.as_deref(),
                    sort: &query.sort,
                    filters: &query.filters,
                    hide_adult,
                },
            )
            .await;
        if let (Err(AniListError::Unauthorized), Some(token)) = (&result, token) {
            session::drop_token(&app, token.access_token.clone()).await?;
        }
        let page = result?;
        let media = if hide_adult {
            page.media.into_iter().filter(|item| !item.is_adult).collect()
        } else {
            page.media
        };
        let cached = CachedPage { has_next_page: page.has_next_page, media };
        app.discover_cache.put(query.cache_key.clone(), cached.clone());
        cached
    };

    let account = session::session_user(&app, &headers).await?;
    let (library_source, statuses) = if let Some(account) = &account {
        let user_id = account.local_id();
        app.db
            .call(move |c| Ok((library::source(c, user_id)?, library::statuses(c, user_id)?)))
            .await?
    } else {
        (None, std::collections::HashMap::new())
    };
    let overlay = account.is_none() || library_source.as_deref() == Some("anilist");
    let results = page
        .media
        .into_iter()
        .map(|media| DiscoverResult {
            list_status: overlay.then(|| statuses.get(&media.anilist_id).cloned()).flatten(),
            media,
        })
        .collect();

    Ok(Json(DiscoverResponse {
        page: query.page,
        per_page: query.per_page,
        sort: query.sort,
        has_next_page: page.has_next_page,
        results,
    }))
}

pub async fn save_entry(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<EntryBody>, JsonRejection>,
) -> Result<Json<EntryResponse>, ApiError> {
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    validate_entry(&body).map_err(ApiError::bad_request)?;

    let account = session::require_account(&app, &headers).await?;
    let token = session::valid_token(&app, &headers).await?.ok_or_else(|| {
        ApiError::new(StatusCode::UNAUTHORIZED, "anilist_not_connected", "Connect AniList first.")
    })?;
    let user_id = account.local_id();

    let result = app
        .anilist
        .save_entry(
            &app.anilist_config(),
            &token.access_token,
            body.anilist_id,
            &body.status,
            body.progress,
        )
        .await;
    if matches!(result, Err(AniListError::Unauthorized)) {
        session::drop_token(&app, token.access_token.clone()).await?;
    }
    match result {
        Ok(entry) => {
            app.db.call({
                let entry = entry.clone();
                move |c| library::upsert(c, user_id, &entry)
            })
            .await?;
            let stored = app
                .db
                .call({
                    let id = body.anilist_id;
                    move |c| library::get(c, user_id, id)
                })
                .await?
                .unwrap_or(entry);
            Ok(Json(EntryResponse { entry: stored, queued: false }))
        }
        Err(e) if retryable(&e) => {
            let status = body.status.clone();
            let progress = body.progress;
            let anilist_id = body.anilist_id;
            app.db
                .call(move |c| outbox::enqueue_list_entry(c, user_id, anilist_id, &status, progress))
                .await?;
            Err(ApiError::from(e))
        }
        Err(e) => Err(e.into()),
    }
}

impl DiscoverCache {
    fn get(&self, key: &str) -> Option<CachedPage> {
        let mut cache = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        match cache.get(key) {
            Some(entry) if entry.expires > Instant::now() => Some(entry.page.clone()),
            Some(_) => {
                cache.remove(key);
                None
            }
            None => None,
        }
    }

    pub fn clear(&self) {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    fn put(&self, key: String, page: CachedPage) {
        let mut cache = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        cache.retain(|_, entry| entry.expires > now);
        if cache.len() >= CACHE_CAP {
            if let Some(oldest) = cache.iter().min_by_key(|(_, entry)| entry.expires).map(|(k, _)| k.clone()) {
                cache.remove(&oldest);
            }
        }
        cache.insert(key, CacheEntry { expires: now + CACHE_TTL, page });
    }
}

fn parse_query(params: DiscoverParams) -> Result<DiscoverQuery, String> {
    let search = params
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| {
            if q.chars().count() > MAX_QUERY_LEN {
                Err(format!("Search must be at most {MAX_QUERY_LEN} characters."))
            } else {
                Ok(q.to_owned())
            }
        })
        .transpose()?;
    let page = params.page.unwrap_or(1);
    if page == 0 {
        return Err("page must be 1 or greater.".into());
    }
    let per_page = params.per_page.unwrap_or(DEFAULT_PER_PAGE);
    if per_page == 0 || per_page > MAX_PER_PAGE {
        return Err(format!("per_page must be between 1 and {MAX_PER_PAGE}."));
    }
    if page.saturating_mul(per_page) > MAX_PAGE_DEPTH {
        return Err("page is past the AniList browse limit.".into());
    }
    let sort = resolve_sort(search.as_deref(), params.sort.as_deref())?;
    let genres = split_filters(params.genres.as_deref(), "genres")?;
    let tags = split_filters(params.tags.as_deref(), "tags")?;
    let exclude_tags = split_filters(params.exclude_tags.as_deref(), "exclude_tags")?;
    let min_tag_rank = match params.min_tag_rank {
        Some(rank) if !(0..=100).contains(&rank) => {
            return Err("min_tag_rank must be between 0 and 100.".into());
        }
        Some(rank) => Some(rank),
        None if !tags.is_empty() => Some(DEFAULT_MIN_TAG_RANK),
        None => None,
    };
    let filters = DiscoverFilters { genres, tags, exclude_tags, min_tag_rank };
    let cache_key = format!(
        "{}|{}|{page}|{per_page}|{}|{}|{}|{}",
        search.as_deref().unwrap_or("").to_lowercase(),
        sort,
        filters.genres.join(","),
        filters.tags.join(","),
        filters.exclude_tags.join(","),
        filters.min_tag_rank.map(|rank| rank.to_string()).unwrap_or_default(),
    );
    Ok(DiscoverQuery { search, sort, page, per_page, filters, cache_key })
}

fn split_filters(raw: Option<&str>, label: &str) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    for part in raw.unwrap_or("").split(',') {
        let value = part.trim();
        if value.is_empty() {
            continue;
        }
        if value.chars().count() > 80 {
            return Err(format!("Each {label} value must be at most 80 characters."));
        }
        if !values.iter().any(|existing: &String| existing.eq_ignore_ascii_case(value)) {
            values.push(value.to_owned());
        }
    }
    if values.len() > MAX_FILTERS {
        return Err(format!("{label} accepts at most {MAX_FILTERS} values."));
    }
    values.sort_by_key(|value| value.to_lowercase());
    Ok(values)
}

fn resolve_sort(search: Option<&str>, sort: Option<&str>) -> Result<String, String> {
    if search.is_some() {
        return Ok("SEARCH_MATCH".into());
    }
    let sort = sort.unwrap_or("TRENDING_DESC").trim().to_ascii_uppercase();
    if BROWSE_SORTS.contains(&sort.as_str()) {
        Ok(sort)
    } else {
        Err("sort must be TRENDING_DESC, POPULARITY_DESC, or SCORE_DESC when q is empty.".into())
    }
}

fn validate_entry(body: &EntryBody) -> Result<(), String> {
    if body.anilist_id <= 0 {
        return Err("anilist_id must be a positive integer.".into());
    }
    if !LIST_STATUSES.contains(&body.status.as_str()) {
        return Err("status must be CURRENT, PLANNING, COMPLETED, PAUSED, DROPPED, or REPEATING.".into());
    }
    if body.progress.is_some_and(|progress| progress < 0) {
        return Err("progress must be 0 or greater.".into());
    }
    Ok(())
}

fn retryable(error: &AniListError) -> bool {
    matches!(error, AniListError::RateLimited { .. } | AniListError::Unavailable(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_forces_match_sort_and_normalizes_cache_key() {
        let query = parse_query(DiscoverParams {
            q: Some("  Frieren  ".into()),
            sort: Some("SCORE_DESC".into()),
            page: None,
            per_page: None,
            genres: None,
            tags: None,
            exclude_tags: None,
            min_tag_rank: None,
        })
        .unwrap();
        assert_eq!(query.sort, "SEARCH_MATCH");
        assert_eq!(query.search.as_deref(), Some("Frieren"));
        assert_eq!(query.page, 1);
        assert_eq!(query.per_page, 50);
        assert_eq!(query.cache_key, "frieren|SEARCH_MATCH|1|50||||");
    }

    #[test]
    fn browse_defaults_and_rejects_bad_sort() {
        let query = parse_query(DiscoverParams {
            q: None,
            sort: None,
            page: Some(2),
            per_page: Some(50),
            genres: None,
            tags: None,
            exclude_tags: None,
            min_tag_rank: None,
        })
        .unwrap();
        assert_eq!(query.sort, "TRENDING_DESC");
        assert!(parse_query(DiscoverParams {
            q: None,
            sort: Some("SEARCH_MATCH".into()),
            page: None,
            per_page: None,
            genres: None,
            tags: None,
            exclude_tags: None,
            min_tag_rank: None,
        })
        .is_err());
        assert!(parse_query(DiscoverParams {
            q: None,
            sort: None,
            page: None,
            per_page: Some(51),
            genres: None,
            tags: None,
            exclude_tags: None,
            min_tag_rank: None,
        })
        .is_err());
    }

    #[test]
    fn filters_trim_blanks_and_default_tag_rank() {
        let query = parse_query(DiscoverParams {
            q: None,
            sort: None,
            page: None,
            per_page: None,
            genres: Some(" Fantasy, Action, ".into()),
            tags: Some(" Isekai, ,Found Family ".into()),
            exclude_tags: Some("Mecha,".into()),
            min_tag_rank: None,
        })
        .unwrap();
        assert_eq!(query.filters.genres, ["Action", "Fantasy"]);
        assert_eq!(query.filters.tags, ["Found Family", "Isekai"]);
        assert_eq!(query.filters.exclude_tags, ["Mecha"]);
        assert_eq!(query.filters.min_tag_rank, Some(60));
        assert!(query.cache_key.contains("Action,Fantasy"));
        assert!(query.cache_key.contains("Found Family,Isekai"));
    }

    #[test]
    fn cache_returns_fresh_pages() {
        let cache = DiscoverCache::default();
        cache.put(
            "k".into(),
            CachedPage { has_next_page: true, media: Vec::new() },
        );
        assert!(cache.get("k").unwrap().has_next_page);
        assert!(cache.get("missing").is_none());
    }

    #[test]
    fn list_status_validation() {
        assert!(validate_entry(&EntryBody { anilist_id: 1, status: "PLANNING".into(), progress: None }).is_ok());
        assert!(validate_entry(&EntryBody { anilist_id: 1, status: "WATCHING".into(), progress: None }).is_err());
        assert!(validate_entry(&EntryBody { anilist_id: 0, status: "CURRENT".into(), progress: Some(0) }).is_err());
    }
}
