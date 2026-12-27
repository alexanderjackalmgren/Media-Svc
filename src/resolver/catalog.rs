//! Optional catalog lookup. The API base comes only from config.toml.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use reqwest::{header::RETRY_AFTER, Client, StatusCode, Url};
use serde::Deserialize;

use super::{CatalogError, CatalogFuture, CatalogHelper, Lang};
use crate::{
    config::Config,
    db::{catalog, mappings, Db},
};

const DEFAULT_RETRY_SECS: u64 = 60;
const MAX_BODY: usize = 2 * 1024 * 1024;

pub struct HttpCatalog {
    db: Db,
    config: Arc<Config>,
    http: Client,
    backoff_until: Mutex<Option<Instant>>,
    fetch_lock: tokio::sync::Mutex<()>,
}

impl HttpCatalog {
    pub fn new(db: Db, config: Arc<Config>) -> reqwest::Result<Self> {
        let timeout = Duration::from_secs(config.proxy.request_timeout_secs.max(1));
        let http = Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("Media-Svc/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            db,
            config,
            http,
            backoff_until: Mutex::new(None),
            fetch_lock: tokio::sync::Mutex::new(()),
        })
    }

    fn backing_off(&self) -> Option<u64> {
        let guard = self.backoff_until.lock().unwrap_or_else(PoisonError::into_inner);
        let until = (*guard)?;
        until.checked_duration_since(Instant::now()).map(|left| left.as_secs().max(1))
    }

    fn arm_backoff(&self, retry_after_secs: u64) {
        let mut guard = self.backoff_until.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(Instant::now() + Duration::from_secs(retry_after_secs.max(1)));
    }
}

impl CatalogHelper for HttpCatalog {
    fn episode_embed_id<'a>(
        &'a self,
        anilist_id: i64,
        episode: i64,
        _lang: Lang,
        provider: &'a str,
    ) -> CatalogFuture<'a> {
        Box::pin(async move { self.lookup(anilist_id, episode, provider).await })
    }
}

impl HttpCatalog {
    async fn lookup(
        &self,
        anilist_id: i64,
        episode: i64,
        provider: &str,
    ) -> Result<Option<String>, CatalogError> {
        let Some(base) = self.config.catalog_api_base.as_deref().filter(|base| !base.is_empty()) else {
            return Ok(None);
        };
        let provider_owned = provider.to_owned();
        let snapshot = self
            .db
            .call({
                let provider = provider_owned.clone();
                move |c| {
                    let series = mappings::get(c, anilist_id)?
                        .and_then(|row| row.provider_series_id)
                        .filter(|id| !id.is_empty());
                    let cached = catalog::get(c, &provider, anilist_id, episode)?;
                    Ok((series, cached))
                }
            })
            .await
            .map_err(CatalogError::Db)?;
        let (series, cached) = snapshot;
        let Some(series_id) = series else {
            return Ok(None);
        };
        if let Some(embed_id) = cached {
            return Ok(Some(embed_id));
        }
        if let Some(retry_after_secs) = self.backing_off() {
            return Err(CatalogError::RateLimited { retry_after_secs: Some(retry_after_secs) });
        }

        let _guard = self.fetch_lock.lock().await;
        let cached = self
            .db
            .call({
                let provider = provider_owned.clone();
                move |c| catalog::get(c, &provider, anilist_id, episode)
            })
            .await
            .map_err(CatalogError::Db)?;
        if let Some(embed_id) = cached {
            return Ok(Some(embed_id));
        }
        if let Some(retry_after_secs) = self.backing_off() {
            return Err(CatalogError::RateLimited { retry_after_secs: Some(retry_after_secs) });
        }

        let Some(episodes) = self.fetch_series(base, &series_id).await? else {
            return Ok(None);
        };
        let embed_id = episodes
            .iter()
            .find(|item| item.episode_num == episode)
            .map(|item| item.episode_embed_id.clone());
        self.db
            .call({
                let provider = provider_owned;
                move |c| catalog::replace_series(c, &provider, anilist_id, &episodes, catalog_now_ms())
            })
            .await
            .map_err(CatalogError::Db)?;
        Ok(embed_id)
    }

    async fn fetch_series(
        &self,
        base: &str,
        series_id: &str,
    ) -> Result<Option<Vec<catalog::CatalogEpisode>>, CatalogError> {
        let url = series_url(base, series_id).map_err(CatalogError::Unavailable)?;
        let response = self.http.get(url).header("Accept", "application/json").send().await.map_err(|e| {
            CatalogError::Unavailable(e.without_url().to_string())
        })?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after_secs = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_RETRY_SECS);
            self.arm_backoff(retry_after_secs);
            tracing::warn!(retry_after_secs, "catalog API rate limited");
            return Err(CatalogError::RateLimited { retry_after_secs: Some(retry_after_secs) });
        }
        if !status.is_success() {
            tracing::warn!(%status, "catalog API refused the series lookup");
            return Ok(None);
        }
        let body = response.bytes().await.map_err(|e| CatalogError::Unavailable(e.without_url().to_string()))?;
        if body.len() > MAX_BODY {
            return Err(CatalogError::Unavailable("catalog response was too large".into()));
        }
        parse_series(&body).map(Some).map_err(CatalogError::Unavailable)
    }
}

fn series_url(base: &str, series_id: &str) -> Result<Url, String> {
    let mut url = Url::parse(base).map_err(|_| "catalog_api_base is not a valid URL".to_string())?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| "catalog_api_base cannot be a base URL".to_string())?;
        segments.pop_if_empty();
        segments.push("series");
        segments.push(series_id);
    }
    Ok(url)
}

fn parse_series(body: &[u8]) -> Result<Vec<catalog::CatalogEpisode>, String> {
    let parsed: SeriesBody = serde_json::from_slice(body).map_err(|_| "catalog response was not JSON".to_string())?;
    let mut episodes = Vec::new();
    for item in parsed.episodes {
        let Some(embed_id) = item.episode_embed_id.into_string() else { continue };
        if item.number < 0 || embed_id.is_empty() {
            continue;
        }
        episodes.push(catalog::CatalogEpisode { episode_num: item.number, episode_embed_id: embed_id });
    }
    Ok(episodes)
}

fn catalog_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Deserialize)]
struct SeriesBody {
    episodes: Vec<EpisodeBody>,
}

#[derive(Deserialize)]
struct EpisodeBody {
    number: i64,
    episode_embed_id: EmbedId,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EmbedId {
    Text(String),
    Number(i64),
}

impl EmbedId {
    fn into_string(self) -> Option<String> {
        match self {
            Self::Text(value) => Some(value),
            Self::Number(value) => Some(value.to_string()),
        }
    }
}
