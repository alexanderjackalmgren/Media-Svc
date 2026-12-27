//! AniList client: OAuth2 code exchange, library query, discover, and list mutations.

pub mod oauth;

use std::{collections::HashMap, time::Duration};

use reqwest::{header::RETRY_AFTER, Client, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

use crate::{config::AniListConfig, db::library::LibraryEntry};

const TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PER_CHUNK: u32 = 500;
/// AniList caps a list at 11,000 entries; this stops a misbehaving server looping us.
const MAX_CHUNKS: u32 = 40;

const LIBRARY_QUERY: &str = "\
query ($userId: Int, $chunk: Int, $perChunk: Int) {
  MediaListCollection(userId: $userId, type: ANIME, chunk: $chunk, perChunk: $perChunk) {
    hasNextChunk
    lists {
      entries {
        mediaId
        status
        progress
        updatedAt
        media {
          idMal
          title { romaji english }
          episodes
          status
          averageScore
          siteUrl
          coverImage { large }
          nextAiringEpisode { episode }
        }
      }
    }
  }
}";

#[derive(Debug)]
pub enum AniListError {
    /// The token (or authorization code) was refused.
    Unauthorized,
    RateLimited { retry_after_secs: Option<u64> },
    /// Network failure, timeout or 5xx.
    Unavailable(String),
    /// AniList answered, but not with something we can use.
    Rejected(String),
}

impl From<reqwest::Error> for AniListError {
    fn from(e: reqwest::Error) -> Self {
        Self::Unavailable(e.without_url().to_string())
    }
}

pub struct AccessToken {
    pub access_token: String,
    pub expires_in: i64,
}

pub struct Viewer {
    pub id: i64,
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Friend {
    pub id: i64,
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Deserialize)]
struct FollowData {
    #[serde(rename = "Page")]
    page: Option<FollowPage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FollowPage {
    page_info: Option<FollowPageInfo>,
    following: Option<Vec<Option<FollowUser>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FollowPageInfo {
    has_next_page: Option<bool>,
}

#[derive(Deserialize)]
struct FollowUser {
    id: i64,
    name: Option<String>,
    avatar: Option<FollowAvatar>,
}

#[derive(Deserialize)]
struct FollowAvatar {
    medium: Option<String>,
}

#[derive(Clone)]
pub struct AniListClient {
    http: Client,
}

impl AniListClient {
    pub fn new() -> reqwest::Result<Self> {
        let http = Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(concat!("Media-Svc/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { http })
    }

    pub async fn exchange_code(&self, cfg: &AniListConfig, code: &str) -> Result<AccessToken, AniListError> {
        #[derive(Deserialize)]
        struct TokenResponse {
            access_token: String,
            expires_in: i64,
        }
        let response = self
            .http
            .post(format!("{}/token", cfg.oauth_base_url.trim_end_matches('/')))
            .header("Accept", "application/json")
            .json(&json!({
                "grant_type": "authorization_code",
                "client_id": cfg.client_id,
                "client_secret": cfg.client_secret,
                "redirect_uri": cfg.redirect_uri,
                "code": code,
            }))
            .send()
            .await?;
        let status = response.status();
        if let Some(e) = transient_error(&response) {
            return Err(e);
        }
        if !status.is_success() {
            return Err(AniListError::Unauthorized);
        }
        let t: TokenResponse = response
            .json()
            .await
            .map_err(|_| AniListError::Rejected("unexpected token response".into()))?;
        Ok(AccessToken { access_token: t.access_token, expires_in: t.expires_in })
    }

    pub async fn viewer(&self, cfg: &AniListConfig, token: &str) -> Result<Viewer, AniListError> {
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "Viewer")]
            viewer: ViewerData,
        }
        #[derive(Deserialize)]
        struct ViewerData {
            id: i64,
            name: String,
            avatar: Option<ViewerAvatar>,
        }
        #[derive(Deserialize)]
        struct ViewerAvatar {
            large: Option<String>,
        }
        let data: Data = self
            .graphql(cfg, Some(token), "{ Viewer { id name avatar { large } } }", json!({}))
            .await?;
        Ok(Viewer {
            id: data.viewer.id,
            name: data.viewer.name,
            avatar: data.viewer.avatar.and_then(|avatar| avatar.large),
        })
    }

    /// The user's whole anime list, one item per media.
    pub async fn library(
        &self,
        cfg: &AniListConfig,
        token: &str,
        user_id: i64,
    ) -> Result<Vec<LibraryEntry>, AniListError> {
        // Custom lists must be read too: entries hidden from the status lists only
        // appear there. That makes duplicates normal, so key by media.
        let mut by_id = HashMap::new();
        for chunk in 1..=MAX_CHUNKS {
            let variables = json!({ "userId": user_id, "chunk": chunk, "perChunk": PER_CHUNK });
            let data: LibraryData = self.graphql(cfg, Some(token), LIBRARY_QUERY, variables).await?;
            let Some(collection) = data.collection else { break };
            for item in collection.lists.into_iter().flatten().flat_map(|l| l.entries).flatten() {
                by_id.insert(item.media_id, LibraryEntry::from(item));
            }
            if !collection.has_next_chunk.unwrap_or(false) {
                break;
            }
        }
        Ok(by_id.into_values().collect())
    }

    /// Sets the user's completed-episode count for one media entry.
    pub async fn save_progress(
        &self,
        cfg: &AniListConfig,
        token: &str,
        media_id: i64,
        progress: i64,
    ) -> Result<(), AniListError> {
        const MUTATION: &str = "\
mutation ($mediaId: Int, $progress: Int) {
  SaveMediaListEntry(mediaId: $mediaId, progress: $progress) { id progress }
}";
        let _: Value = self
            .graphql(cfg, Some(token), MUTATION, json!({ "mediaId": media_id, "progress": progress }))
            .await?;
        Ok(())
    }

    /// Genre names and media tags used by Discover filters.
    pub async fn filter_catalog(
        &self,
        cfg: &AniListConfig,
        token: Option<&str>,
    ) -> Result<FilterCatalog, AniListError> {
        const QUERY: &str = "\
query {
  GenreCollection
  MediaTagCollection { name category description isAdult }
}";
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "GenreCollection")]
            genres: Option<Vec<Option<String>>>,
            #[serde(rename = "MediaTagCollection")]
            tags: Option<Vec<Option<TagData>>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct TagData {
            name: Option<String>,
            category: Option<String>,
            description: Option<String>,
            is_adult: Option<bool>,
        }
        let data: Data = self.graphql(cfg, token, QUERY, json!({})).await?;
        let mut genres: Vec<String> = data
            .genres
            .into_iter()
            .flatten()
            .flatten()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect();
        genres.sort_by_key(|name| name.to_lowercase());
        genres.dedup();
        let mut tags: Vec<MediaTag> = data
            .tags
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|tag| {
                let name = tag.name?.trim().to_owned();
                if name.is_empty() {
                    return None;
                }
                Some(MediaTag {
                    name,
                    category: tag.category.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()),
                    description: tag.description,
                    is_adult: tag.is_adult.unwrap_or(false),
                })
            })
            .collect();
        tags.sort_by(|a, b| {
            a.category
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b.category.as_deref().unwrap_or("").to_lowercase())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(FilterCatalog { genres, tags })
    }

    /// Full series metadata for the detail page.
    pub async fn series(
        &self,
        cfg: &AniListConfig,
        token: Option<&str>,
        anilist_id: i64,
    ) -> Result<SeriesDetails, AniListError> {
        const QUERY: &str = "\
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    id
    idMal
    siteUrl
    title { english romaji native userPreferred }
    bannerImage
    coverImage { extraLarge large }
    format
    status
    episodes
    duration
    season
    seasonYear
    startDate { year month day }
    endDate { year month day }
    averageScore
    popularity
    source
    description(asHtml: false)
    genres
    studios(isMain: true) { nodes { name } }
    nextAiringEpisode { episode }
    relations {
      edges {
        relationType(version: 2)
        node {
          id
          idMal
          type
          format
          status
          episodes
          chapters
          averageScore
          nextAiringEpisode { episode }
          siteUrl
          title { english romaji userPreferred }
          coverImage { large }
        }
      }
    }
  }
}";
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "Media")]
            media: Option<SeriesMedia>,
        }
        let data: Data = self.graphql(cfg, token, QUERY, json!({ "id": anilist_id })).await?;
        data.media
            .map(SeriesDetails::from)
            .ok_or_else(|| AniListError::Rejected("AniList has no anime with that id".into()))
    }

    /// Public anime search / browse. Sends the bearer token when the account is connected.
    pub async fn discover(
        &self,
        cfg: &AniListConfig,
        token: Option<&str>,
        request: &DiscoverRequest<'_>,
    ) -> Result<DiscoverPage, AniListError> {
        let (query, variables) = discover_request(request);
        let data: DiscoverData = self.graphql(cfg, token, &query, variables).await?;
        let Some(page) = data.page else {
            return Err(AniListError::Rejected("discover query returned no page".into()));
        };
        Ok(DiscoverPage {
            has_next_page: page.page_info.and_then(|info| info.has_next_page).unwrap_or(false),
            media: page.media.into_iter().flatten().map(DiscoverMedia::from).collect(),
        })
    }

    /// Airing rows for the given media IDs inside `[from, to]`.
    pub async fn airing_schedules(
        &self,
        cfg: &AniListConfig,
        token: Option<&str>,
        media_ids: &[i64],
        from: i64,
        to: i64,
    ) -> Result<Vec<AiringSchedule>, AniListError> {
        const QUERY: &str = "\
query ($ids: [Int], $from: Int, $to: Int, $page: Int, $perPage: Int) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { hasNextPage }
    airingSchedules(
      mediaId_in: $ids
      airingAt_greater: $from
      airingAt_lesser: $to
      sort: [TIME]
    ) {
      id
      airingAt
      timeUntilAiring
      episode
      mediaId
      media {
        id
        title { english romaji userPreferred }
        coverImage { large }
      }
    }
  }
}";
        if media_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for chunk in media_ids.chunks(50) {
            for page in 1..=20 {
                let data: AiringPageData = self
                    .graphql(
                        cfg,
                        token,
                        QUERY,
                        json!({
                            "ids": chunk,
                            "from": from.saturating_sub(1),
                            "to": to.saturating_add(1),
                            "page": page,
                            "perPage": 50,
                        }),
                    )
                    .await?;
                let Some(page_data) = data.page else { break };
                let has_next = page_data.page_info.and_then(|info| info.has_next_page).unwrap_or(false);
                out.extend(page_data.airing_schedules.into_iter().flatten().map(AiringSchedule::from));
                if !has_next {
                    break;
                }
            }
        }
        out.sort_by_key(|row| (row.airing_at, row.id));
        out.dedup_by_key(|row| row.id);
        Ok(out)
    }

    /// The signed-in user's AniList airing notifications.
    pub async fn airing_notifications(
        &self,
        cfg: &AniListConfig,
        token: &str,
    ) -> Result<Vec<AiringNotification>, AniListError> {
        const QUERY: &str = "\
query ($page: Int, $perPage: Int) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { hasNextPage }
    notifications(type: AIRING, resetNotificationCount: false) {
      ... on AiringNotification {
        id
        animeId
        episode
        createdAt
        media {
          title { english romaji }
          coverImage { large }
        }
      }
    }
  }
}";
        let mut out = Vec::new();
        for page in 1..=4 {
            let data: NotificationPageData =
                self.graphql(cfg, Some(token), QUERY, json!({ "page": page, "perPage": 25 })).await?;
            let Some(page_data) = data.page else { break };
            let has_next = page_data.page_info.and_then(|info| info.has_next_page).unwrap_or(false);
            out.extend(
                page_data
                    .notifications
                    .into_iter()
                    .flatten()
                    .filter_map(AiringNotification::from_raw),
            );
            if !has_next {
                break;
            }
        }
        Ok(out)
    }

    /// Creates or updates the connected user's list entry and returns the saved media.
    pub async fn save_entry(
        &self,
        cfg: &AniListConfig,
        token: &str,
        media_id: i64,
        status: &str,
        progress: Option<i64>,
    ) -> Result<LibraryEntry, AniListError> {
        const MUTATION: &str = "\
mutation ($mediaId: Int, $status: MediaListStatus) {
  SaveMediaListEntry(mediaId: $mediaId, status: $status) {
    mediaId
    status
    progress
    updatedAt
    media {
      idMal
      title { romaji english }
      episodes
      status
      averageScore
      siteUrl
      coverImage { large }
      nextAiringEpisode { episode }
    }
  }
}";
        const MUTATION_PROGRESS: &str = "\
mutation ($mediaId: Int, $status: MediaListStatus, $progress: Int) {
  SaveMediaListEntry(mediaId: $mediaId, status: $status, progress: $progress) {
    mediaId
    status
    progress
    updatedAt
    media {
      idMal
      title { romaji english }
      episodes
      status
      averageScore
      siteUrl
      coverImage { large }
      nextAiringEpisode { episode }
    }
  }
}";
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "SaveMediaListEntry")]
            entry: Option<SavedEntry>,
        }
        let (query, variables) = match progress {
            Some(progress) => (
                MUTATION_PROGRESS,
                json!({ "mediaId": media_id, "status": status, "progress": progress }),
            ),
            None => (MUTATION, json!({ "mediaId": media_id, "status": status })),
        };
        let data: Data = self.graphql(cfg, Some(token), query, variables).await?;
        let entry = data
            .entry
            .ok_or_else(|| AniListError::Rejected("SaveMediaListEntry returned no entry".into()))?;
        Ok(LibraryEntry::from_saved(entry))
    }

    /// People the signed-in user follows. AniList uses following in place of a separate friends list.
    pub async fn following(
        &self,
        cfg: &AniListConfig,
        token: &str,
        user_id: i64,
    ) -> Result<Vec<Friend>, AniListError> {
        const QUERY: &str = "\
query ($userId: Int!, $page: Int) {
  Page(page: $page, perPage: 50) {
    pageInfo { hasNextPage }
    following(userId: $userId) {
      id
      name
      avatar { medium }
    }
  }
}";
        let mut friends = Vec::new();
        for page in 1..=20 {
            let data: FollowData = self
                .graphql(cfg, Some(token), QUERY, json!({ "userId": user_id, "page": page }))
                .await?;
            let Some(page_data) = data.page else { break };
            for user in page_data.following.into_iter().flatten().flatten() {
                friends.push(Friend {
                    id: user.id,
                    name: user.name.unwrap_or_else(|| format!("User {}", user.id)),
                    avatar: user.avatar.and_then(|avatar| avatar.medium),
                });
            }
            if !page_data.page_info.and_then(|info| info.has_next_page).unwrap_or(false) {
                break;
            }
        }
        Ok(friends)
    }

    /// Anime IDs a user has on their list, excluding titles they only plan to watch.
    pub async fn watched_anime(
        &self,
        cfg: &AniListConfig,
        token: &str,
        user_id: i64,
    ) -> Result<Vec<i64>, AniListError> {
        const QUERY: &str = "\
query ($userId: Int, $chunk: Int, $perChunk: Int) {
  MediaListCollection(userId: $userId, type: ANIME, chunk: $chunk, perChunk: $perChunk) {
    hasNextChunk
    lists {
      entries {
        mediaId
        status
      }
    }
  }
}";
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "MediaListCollection")]
            collection: Option<WatchedCollection>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct WatchedCollection {
            has_next_chunk: Option<bool>,
            lists: Option<Vec<Option<WatchedList>>>,
        }
        #[derive(Deserialize)]
        struct WatchedList {
            entries: Option<Vec<Option<WatchedEntry>>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct WatchedEntry {
            media_id: i64,
            status: Option<String>,
        }

        let mut ids = Vec::new();
        for chunk in 1..=MAX_CHUNKS {
            let data: Data = self
                .graphql(cfg, Some(token), QUERY, json!({ "userId": user_id, "chunk": chunk, "perChunk": PER_CHUNK }))
                .await?;
            let Some(collection) = data.collection else { break };
            for entry in collection.lists.into_iter().flatten().flatten().flat_map(|list| list.entries.into_iter().flatten()).flatten() {
                if entry.status.as_deref() != Some("PLANNING") {
                    ids.push(entry.media_id);
                }
            }
            if !collection.has_next_chunk.unwrap_or(false) {
                break;
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    /// Sends a private AniList message to one user.
    pub async fn send_message(
        &self,
        cfg: &AniListConfig,
        token: &str,
        recipient_id: i64,
        message: &str,
    ) -> Result<(), AniListError> {
        const MUTATION: &str = "\
mutation ($recipientId: Int, $message: String, $private: Boolean) {
  SaveMessageActivity(recipientId: $recipientId, message: $message, private: $private) { id }
}";
        let _: Value = self
            .graphql(
                cfg,
                Some(token),
                MUTATION,
                json!({ "recipientId": recipient_id, "message": message, "private": true }),
            )
            .await?;
        Ok(())
    }

    async fn graphql<T: DeserializeOwned>(
        &self,
        cfg: &AniListConfig,
        token: Option<&str>,
        query: &str,
        variables: Value,
    ) -> Result<T, AniListError> {
        let mut request = self.http.post(&cfg.graphql_url).header("Accept", "application/json");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.json(&json!({ "query": query, "variables": variables })).send().await?;
        if let Some(e) = transient_error(&response) {
            return Err(e);
        }
        let status = response.status();
        parse_graphql(status, &response.bytes().await?)
    }
}

fn transient_error(response: &reqwest::Response) -> Option<AniListError> {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        let header = response.headers().get(RETRY_AFTER);
        let retry_after_secs = header.and_then(|v| v.to_str().ok()?.parse().ok());
        return Some(AniListError::RateLimited { retry_after_secs });
    }
    status.is_server_error().then(|| AniListError::Unavailable(format!("AniList returned {status}")))
}

fn parse_graphql<T: DeserializeOwned>(status: StatusCode, body: &[u8]) -> Result<T, AniListError> {
    if status == StatusCode::UNAUTHORIZED {
        return Err(AniListError::Unauthorized);
    }
    let mut body: Value = serde_json::from_slice(body)
        .map_err(|_| AniListError::Rejected(format!("non-JSON response ({status})")))?;
    if let Some(message) = body["errors"][0]["message"].as_str() {
        // An invalid token comes back as 400 "Invalid token", not 401.
        return Err(if message.eq_ignore_ascii_case("invalid token") {
            AniListError::Unauthorized
        } else {
            AniListError::Rejected(message.to_owned())
        });
    }
    serde_json::from_value(body["data"].take())
        .map_err(|e| AniListError::Rejected(format!("unexpected response ({status}): {e}")))
}

/// The page the browser is sent to for approval.
pub fn authorize_url(cfg: &AniListConfig, state: &str) -> String {
    let base = format!("{}/authorize", cfg.oauth_base_url.trim_end_matches('/'));
    let params = [
        ("client_id", cfg.client_id.as_str()),
        ("redirect_uri", &cfg.redirect_uri),
        ("response_type", "code"),
        ("state", state),
    ];
    Url::parse_with_params(&base, params).expect("base URL validated at startup").into()
}

#[derive(Deserialize)]
struct LibraryData {
    #[serde(rename = "MediaListCollection")]
    collection: Option<Collection>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collection {
    has_next_chunk: Option<bool>,
    lists: Vec<Option<List>>,
}

#[derive(Deserialize)]
struct List {
    entries: Vec<Option<ListEntry>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListEntry {
    media_id: i64,
    status: Option<String>,
    progress: Option<i64>,
    updated_at: Option<i64>,
    media: Media,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Media {
    id_mal: Option<i64>,
    title: Option<Title>,
    episodes: Option<i64>,
    status: Option<String>,
    average_score: Option<i64>,
    site_url: Option<String>,
    cover_image: Option<Cover>,
    next_airing_episode: Option<Airing>,
}

#[derive(Deserialize)]
struct Title {
    romaji: Option<String>,
    english: Option<String>,
    #[serde(default)]
    user_preferred: Option<String>,
}

pub struct DiscoverRequest<'a> {
    pub page: u32,
    pub per_page: u32,
    pub search: Option<&'a str>,
    pub sort: &'a str,
    pub filters: &'a DiscoverFilters,
    /// When false, ask AniList for non-adult titles only.
    pub hide_adult: bool,
}

#[derive(Clone, Default)]
pub struct DiscoverFilters {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub min_tag_rank: Option<i64>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct FilterCatalog {
    pub genres: Vec<String>,
    pub tags: Vec<MediaTag>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct MediaTag {
    pub name: String,
    pub category: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "isAdult")]
    pub is_adult: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SeriesDetails {
    pub anilist_id: i64,
    pub mal_id: Option<i64>,
    pub site_url: Option<String>,
    pub title_english: Option<String>,
    pub title_romaji: Option<String>,
    pub title_native: Option<String>,
    pub title_user_preferred: Option<String>,
    pub banner_url: Option<String>,
    pub cover_url: Option<String>,
    pub format: Option<String>,
    pub status: Option<String>,
    pub episodes: Option<i64>,
    pub duration: Option<i64>,
    pub season: Option<String>,
    pub season_year: Option<i64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub average_score: Option<i64>,
    pub popularity: Option<i64>,
    pub source: Option<String>,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub next_airing_episode: Option<i64>,
    pub relations: Vec<SeriesRelation>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SeriesRelation {
    pub relation_type: String,
    pub anilist_id: i64,
    pub mal_id: Option<i64>,
    pub media_type: Option<String>,
    pub format: Option<String>,
    pub status: Option<String>,
    pub site_url: Option<String>,
    pub title_english: Option<String>,
    pub title_romaji: Option<String>,
    pub title_user_preferred: Option<String>,
    pub cover_url: Option<String>,
    #[serde(default)]
    pub episodes: Option<i64>,
    #[serde(default)]
    pub chapters: Option<i64>,
    #[serde(default)]
    pub average_score: Option<i64>,
    #[serde(default)]
    pub next_airing_episode: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeriesMedia {
    id: i64,
    id_mal: Option<i64>,
    site_url: Option<String>,
    title: Option<SeriesTitle>,
    banner_image: Option<String>,
    cover_image: Option<SeriesCover>,
    format: Option<String>,
    status: Option<String>,
    episodes: Option<i64>,
    duration: Option<i64>,
    season: Option<String>,
    season_year: Option<i64>,
    start_date: Option<FuzzyDate>,
    end_date: Option<FuzzyDate>,
    average_score: Option<i64>,
    popularity: Option<i64>,
    source: Option<String>,
    description: Option<String>,
    genres: Option<Vec<Option<String>>>,
    studios: Option<StudioConnection>,
    next_airing_episode: Option<Airing>,
    relations: Option<RelationConnection>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeriesTitle {
    english: Option<String>,
    romaji: Option<String>,
    native: Option<String>,
    user_preferred: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeriesCover {
    extra_large: Option<String>,
    large: Option<String>,
}

#[derive(Deserialize)]
struct FuzzyDate {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
}

#[derive(Deserialize)]
struct StudioConnection {
    nodes: Option<Vec<Option<StudioNode>>>,
}

#[derive(Deserialize)]
struct StudioNode {
    name: Option<String>,
}

#[derive(Deserialize)]
struct RelationConnection {
    edges: Option<Vec<Option<RelationEdge>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelationEdge {
    relation_type: Option<String>,
    node: Option<RelationNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelationNode {
    id: i64,
    id_mal: Option<i64>,
    #[serde(rename = "type")]
    media_type: Option<String>,
    format: Option<String>,
    status: Option<String>,
    episodes: Option<i64>,
    chapters: Option<i64>,
    average_score: Option<i64>,
    next_airing_episode: Option<Airing>,
    site_url: Option<String>,
    title: Option<SeriesTitle>,
    cover_image: Option<SeriesCover>,
}

impl From<SeriesMedia> for SeriesDetails {
    fn from(media: SeriesMedia) -> Self {
        let title = media.title.unwrap_or(SeriesTitle {
            english: None,
            romaji: None,
            native: None,
            user_preferred: None,
        });
        Self {
            anilist_id: media.id,
            mal_id: media.id_mal,
            site_url: media.site_url,
            title_english: title.english,
            title_romaji: title.romaji,
            title_native: title.native,
            title_user_preferred: title.user_preferred,
            banner_url: media.banner_image,
            cover_url: media.cover_image.and_then(|cover| cover.extra_large.or(cover.large)),
            format: media.format,
            status: media.status,
            episodes: media.episodes,
            duration: media.duration,
            season: media.season,
            season_year: media.season_year,
            start_date: media.start_date.and_then(format_date),
            end_date: media.end_date.and_then(format_date),
            average_score: media.average_score,
            popularity: media.popularity,
            source: media.source,
            description: media.description.map(|text| plain_description(&text)),
            genres: media.genres.into_iter().flatten().flatten().filter(|g| !g.is_empty()).collect(),
            studios: media
                .studios
                .and_then(|studios| studios.nodes)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|node| node.name)
                .filter(|name| !name.is_empty())
                .collect(),
            next_airing_episode: media.next_airing_episode.map(|airing| airing.episode),
            relations: media
                .relations
                .and_then(|relations| relations.edges)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|edge| {
                    let node = edge.node?;
                    let title = node.title.unwrap_or(SeriesTitle {
                        english: None,
                        romaji: None,
                        native: None,
                        user_preferred: None,
                    });
                    Some(SeriesRelation {
                        relation_type: edge.relation_type.unwrap_or_else(|| "OTHER".into()),
                        anilist_id: node.id,
                        mal_id: node.id_mal,
                        media_type: node.media_type,
                        format: node.format,
                        status: node.status,
                        site_url: node.site_url,
                        title_english: title.english,
                        title_romaji: title.romaji,
                        title_user_preferred: title.user_preferred,
                        cover_url: node.cover_image.and_then(|cover| cover.large.or(cover.extra_large)),
                        episodes: node.episodes,
                        chapters: node.chapters,
                        average_score: node.average_score,
                        next_airing_episode: node.next_airing_episode.map(|airing| airing.episode),
                    })
                })
                .collect(),
        }
    }
}

fn format_date(date: FuzzyDate) -> Option<String> {
    let year = date.year?;
    Some(match (date.month, date.day) {
        (Some(month), Some(day)) => format!("{year:04}-{month:02}-{day:02}"),
        (Some(month), None) => format!("{year:04}-{month:02}"),
        _ => format!("{year:04}"),
    })
}

fn plain_description(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
                tag.push(next);
            }
            let name = tag.trim().trim_start_matches('/').to_ascii_lowercase();
            if name.starts_with("br") {
                out.push('\n');
            }
            continue;
        }
        out.push(ch);
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&nbsp;", " ")
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone)]
pub struct DiscoverPage {
    pub has_next_page: bool,
    pub media: Vec<DiscoverMedia>,
}

fn discover_request(request: &DiscoverRequest<'_>) -> (String, Value) {
    let DiscoverRequest { page, per_page, search, sort, filters, hide_adult } = *request;
    let mut declarations = vec![
        "$page: Int".to_owned(),
        "$perPage: Int".to_owned(),
        "$search: String".to_owned(),
        "$sort: MediaSort".to_owned(),
    ];
    let mut media_args = vec![
        "type: ANIME".to_owned(),
        "search: $search".to_owned(),
        "sort: [$sort]".to_owned(),
    ];
    if hide_adult {
        media_args.push("isAdult: false".to_owned());
    }
    let mut variables = json!({
        "page": page,
        "perPage": per_page,
        "search": search,
        "sort": sort,
    });
    if !filters.genres.is_empty() {
        declarations.push("$genreIn: [String]".into());
        media_args.push("genre_in: $genreIn".into());
        variables["genreIn"] = json!(filters.genres);
    }
    if !filters.tags.is_empty() {
        declarations.push("$tagIn: [String]".into());
        media_args.push("tag_in: $tagIn".into());
        variables["tagIn"] = json!(filters.tags);
    }
    if !filters.exclude_tags.is_empty() {
        declarations.push("$tagNotIn: [String]".into());
        media_args.push("tag_not_in: $tagNotIn".into());
        variables["tagNotIn"] = json!(filters.exclude_tags);
    }
    if let Some(rank) = filters.min_tag_rank {
        declarations.push("$minimumTagRank: Int".into());
        media_args.push("minimumTagRank: $minimumTagRank".into());
        variables["minimumTagRank"] = json!(rank);
    }
    let query = format!(
        "query ({}) {{
  Page(page: $page, perPage: $perPage) {{
    pageInfo {{ hasNextPage }}
    media({}) {{
      id
      idMal
      title {{ romaji english userPreferred }}
      coverImage {{ large }}
      episodes
      nextAiringEpisode {{ episode }}
      status
      format
      averageScore
      genres
      isAdult
    }}
  }}
}}",
        declarations.join(", "),
        media_args.join(", ")
    );
    (query, variables)
}

#[derive(Clone, serde::Serialize)]
pub struct DiscoverMedia {
    pub anilist_id: i64,
    pub mal_id: Option<i64>,
    pub title_romaji: Option<String>,
    pub title_english: Option<String>,
    pub title_user_preferred: Option<String>,
    pub cover_url: Option<String>,
    pub episodes: Option<i64>,
    pub next_airing_episode: Option<i64>,
    pub status: Option<String>,
    pub format: Option<String>,
    pub average_score: Option<i64>,
    pub genres: Vec<String>,
    #[serde(default)]
    pub is_adult: bool,
}

#[derive(Deserialize)]
struct DiscoverData {
    #[serde(rename = "Page")]
    page: Option<DiscoverPageData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiscoverPageData {
    page_info: Option<PageInfo>,
    media: Vec<Option<DiscoverMediaData>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiscoverMediaData {
    id: i64,
    id_mal: Option<i64>,
    title: Option<Title>,
    cover_image: Option<Cover>,
    episodes: Option<i64>,
    next_airing_episode: Option<Airing>,
    status: Option<String>,
    format: Option<String>,
    average_score: Option<i64>,
    genres: Option<Vec<Option<String>>>,
    is_adult: Option<bool>,
}

impl From<DiscoverMediaData> for DiscoverMedia {
    fn from(m: DiscoverMediaData) -> Self {
        let (title_romaji, title_english, title_user_preferred) =
            m.title.map_or((None, None, None), |t| (t.romaji, t.english, t.user_preferred));
        Self {
            anilist_id: m.id,
            mal_id: m.id_mal,
            title_romaji,
            title_english,
            title_user_preferred,
            cover_url: m.cover_image.and_then(|c| c.large),
            episodes: m.episodes,
            next_airing_episode: m.next_airing_episode.map(|airing| airing.episode),
            status: m.status,
            format: m.format,
            average_score: m.average_score,
            genres: m.genres.into_iter().flatten().flatten().filter(|g| !g.is_empty()).collect(),
            is_adult: m.is_adult.unwrap_or(false),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedEntry {
    media_id: i64,
    status: Option<String>,
    progress: Option<i64>,
    updated_at: Option<i64>,
    media: Option<Media>,
}

impl LibraryEntry {
    fn from_saved(e: SavedEntry) -> Self {
        let media = e.media.unwrap_or(Media {
            id_mal: None,
            title: None,
            episodes: None,
            status: None,
            average_score: None,
            site_url: None,
            cover_image: None,
            next_airing_episode: None,
        });
        let (title_romaji, title_english) = media.title.map_or((None, None), |t| (t.romaji, t.english));
        Self {
            anilist_id: e.media_id,
            title_romaji,
            title_english,
            status: e.status.unwrap_or_else(|| "UNKNOWN".into()),
            progress: e.progress.unwrap_or(0),
            episodes: media.episodes,
            next_airing_episode: media.next_airing_episode.map(|a| a.episode),
            cover_url: media.cover_image.and_then(|c| c.large),
            site_url: media.site_url,
            updated_at: e.updated_at.unwrap_or(0),
            media_status: media.status,
            average_score: media.average_score,
            mal_id: media.id_mal,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AiringSchedule {
    pub id: i64,
    pub anilist_id: i64,
    pub title: String,
    pub cover_image: Option<String>,
    pub episode: i64,
    pub airing_at: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AiringNotification {
    pub id: i64,
    pub anilist_id: i64,
    pub episode: i64,
    pub created_at: i64,
    pub title: String,
    pub cover_image: Option<String>,
}

#[derive(Deserialize)]
struct AiringPageData {
    #[serde(rename = "Page")]
    page: Option<AiringPage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiringPage {
    page_info: Option<PageInfo>,
    airing_schedules: Vec<Option<AiringScheduleData>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiringScheduleData {
    id: i64,
    airing_at: i64,
    episode: i64,
    media_id: i64,
    media: Option<AiringMedia>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiringMedia {
    title: Option<Title>,
    cover_image: Option<Cover>,
}

impl From<AiringScheduleData> for AiringSchedule {
    fn from(row: AiringScheduleData) -> Self {
        let media = row.media.unwrap_or(AiringMedia { title: None, cover_image: None });
        Self {
            id: row.id,
            anilist_id: row.media_id,
            title: preferred_title(media.title, row.media_id),
            cover_image: media.cover_image.and_then(|cover| cover.large),
            episode: row.episode,
            airing_at: row.airing_at,
        }
    }
}

#[derive(Deserialize)]
struct NotificationPageData {
    #[serde(rename = "Page")]
    page: Option<NotificationPage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotificationPage {
    page_info: Option<PageInfo>,
    notifications: Vec<Option<AiringNotificationData>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiringNotificationData {
    id: Option<i64>,
    anime_id: Option<i64>,
    episode: Option<i64>,
    created_at: Option<i64>,
    media: Option<AiringMedia>,
}

impl AiringNotification {
    fn from_raw(row: AiringNotificationData) -> Option<Self> {
        let id = row.id?;
        let anilist_id = row.anime_id?;
        let media = row.media.unwrap_or(AiringMedia { title: None, cover_image: None });
        Some(Self {
            id,
            anilist_id,
            episode: row.episode.unwrap_or(0),
            created_at: row.created_at.unwrap_or(0),
            title: preferred_title(media.title, anilist_id),
            cover_image: media.cover_image.and_then(|cover| cover.large),
        })
    }
}

fn preferred_title(title: Option<Title>, anilist_id: i64) -> String {
    title
        .and_then(|title| {
            title
                .user_preferred
                .filter(|value| !value.is_empty())
                .or(title.english.filter(|value| !value.is_empty()))
                .or(title.romaji.filter(|value| !value.is_empty()))
        })
        .unwrap_or_else(|| format!("AniList #{anilist_id}"))
}

#[derive(Deserialize)]
struct Cover {
    large: Option<String>,
}

#[derive(Deserialize)]
struct Airing {
    episode: i64,
}

impl From<ListEntry> for LibraryEntry {
    fn from(e: ListEntry) -> Self {
        let (title_romaji, title_english) = e.media.title.map_or((None, None), |t| (t.romaji, t.english));
        Self {
            anilist_id: e.media_id,
            title_romaji,
            title_english,
            status: e.status.unwrap_or_else(|| "UNKNOWN".into()),
            progress: e.progress.unwrap_or(0),
            episodes: e.media.episodes,
            next_airing_episode: e.media.next_airing_episode.map(|a| a.episode),
            cover_url: e.media.cover_image.and_then(|c| c.large),
            site_url: e.media.site_url,
            updated_at: e.updated_at.unwrap_or(0),
            media_status: e.media.status,
            average_score: e.media.average_score,
            mal_id: e.media.id_mal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_encodes_parameters() {
        let cfg = AniListConfig { client_id: "42".into(), ..Default::default() };
        assert_eq!(
            authorize_url(&cfg, "s"),
            "https://anilist.co/api/v2/oauth/authorize?client_id=42\
             &redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Fauth%2Fanilist%2Fcallback\
             &response_type=code&state=s"
        );
    }

    #[test]
    fn graphql_errors_are_classified() {
        let parse = |s, b: &str| parse_graphql::<Value>(StatusCode::from_u16(s).unwrap(), b.as_bytes());
        let invalid = r#"{"data":null,"errors":[{"message":"Invalid token","status":400}]}"#;
        assert!(matches!(parse(400, invalid), Err(AniListError::Unauthorized)));
        let other = r#"{"data":null,"errors":[{"message":"Bad","status":400}]}"#;
        assert!(matches!(parse(400, other), Err(AniListError::Rejected(m)) if m == "Bad"));
        assert!(matches!(parse(200, "<html>"), Err(AniListError::Rejected(_))));
    }

    #[test]
    fn plain_description_strips_markup() {
        assert_eq!(
            plain_description("Hello<br>world &amp; friends <i>now</i>"),
            "Hello\nworld & friends now"
        );
    }
}
