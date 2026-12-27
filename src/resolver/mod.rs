//! Maps an AniList entry + episode to a playable provider target.
//!
//! Lookup order is fixed: manual override, cached IDs, config templates,
//! optional catalog helper, then unresolved. Provider hosts come only from
//! `config.toml`.

mod catalog;
mod template;

use std::{future::Future, pin::Pin, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    config::{Config, ProviderMode, ProviderRule},
    db::{mappings, overrides, sources, Db, DbError},
};
pub use catalog::HttpCatalog;
use template::{render, TemplateVars};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    /// A URL that can be fetched as is.
    Url,
    /// An opaque identifier only the provider understands.
    Id,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Url => "url",
            Self::Id => "id",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    Embed,
    Hls,
}

impl PlayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embed => "embed",
            Self::Hls => "hls",
        }
    }
}

impl From<ProviderMode> for PlayMode {
    fn from(mode: ProviderMode) -> Self {
        match mode {
            ProviderMode::Embed => Self::Embed,
            ProviderMode::Hls => Self::Hls,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Sub,
    Dub,
}

impl Lang {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sub => "sub",
            Self::Dub => "dub",
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MediaRef {
    pub provider: String,
    pub kind: RefKind,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayRequest {
    pub anilist_id: i64,
    pub episode: i64,
    pub lang: Lang,
    pub provider: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayTarget {
    pub provider: String,
    pub mode: PlayMode,
    pub url: String,
    pub allowed_origin: Option<String>,
}

#[derive(Debug)]
pub enum CatalogError {
    Db(DbError),
    RateLimited { retry_after_secs: Option<u64> },
    Unavailable(String),
}

#[derive(Debug)]
pub enum ResolveError {
    Db(DbError),
    RateLimited { retry_after_secs: Option<u64> },
    Unavailable,
}

impl From<DbError> for ResolveError {
    fn from(e: DbError) -> Self {
        Self::Db(e)
    }
}

impl From<CatalogError> for ResolveError {
    fn from(e: CatalogError) -> Self {
        match e {
            CatalogError::Db(e) => Self::Db(e),
            CatalogError::RateLimited { retry_after_secs } => Self::RateLimited { retry_after_secs },
            CatalogError::Unavailable(detail) => {
                tracing::warn!(%detail, "catalog lookup unavailable");
                Self::Unavailable
            }
        }
    }
}

pub type CatalogFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<String>, CatalogError>> + Send + 'a>>;

/// Optional hook for providers that need a catalog lookup.
pub trait CatalogHelper: Send + Sync {
    fn episode_embed_id<'a>(
        &'a self,
        anilist_id: i64,
        episode: i64,
        lang: Lang,
        provider: &'a str,
    ) -> CatalogFuture<'a>;
}

/// Catalog helper that never performs a lookup.
#[cfg(test)]
pub struct NoCatalog;

#[cfg(test)]
impl CatalogHelper for NoCatalog {
    fn episode_embed_id<'a>(
        &'a self,
        _anilist_id: i64,
        _episode: i64,
        _lang: Lang,
        _provider: &'a str,
    ) -> CatalogFuture<'a> {
        Box::pin(async { Ok(None) })
    }
}

pub type ResolveFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<MediaRef>, DbError>> + Send + 'a>>;
pub type PlayFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<PlayTarget>, ResolveError>> + Send + 'a>>;

pub trait ProviderResolver: Send + Sync {
    /// `None` means the resolver has no match for this entry.
    fn resolve<'a>(&'a self, anilist_id: i64, provider: &'a str) -> ResolveFuture<'a>;

    /// Full playback lookup for `(anilist_id, episode, lang)`.
    fn resolve_play<'a>(&'a self, request: PlayRequest) -> PlayFuture<'a>;
}

pub struct ChainResolver {
    db: Db,
    config: Arc<Config>,
    catalog: Arc<dyn CatalogHelper>,
}

impl ChainResolver {
    pub fn new(db: Db, config: Arc<Config>, catalog: Arc<dyn CatalogHelper>) -> Self {
        Self { db, config, catalog }
    }
}

impl ProviderResolver for ChainResolver {
    fn resolve<'a>(&'a self, anilist_id: i64, provider: &'a str) -> ResolveFuture<'a> {
        let provider = provider.to_owned();
        Box::pin(async move {
            self.db
                .call(move |c| {
                    if let Some(over) = overrides::get(c, anilist_id, overrides::SERIES_EPISODE, &provider)? {
                        let kind = over.kind();
                        return Ok(Some(MediaRef { provider: over.provider, kind, value: over.target }));
                    }
                    sources::get(c, anilist_id, &provider)
                })
                .await
        })
    }

    fn resolve_play<'a>(&'a self, request: PlayRequest) -> PlayFuture<'a> {
        Box::pin(async move { self.lookup(request).await })
    }
}

impl ChainResolver {
    async fn lookup(&self, request: PlayRequest) -> Result<Option<PlayTarget>, ResolveError> {
        let episode = request.episode.max(0);
        let provider = request.provider.clone();
        let snapshot = self
            .db
            .call({
                let provider = provider.clone();
                move |c| {
                    let over = match provider.as_deref() {
                        Some(name) => overrides::get(c, request.anilist_id, episode, name)?,
                        None => overrides::find_for_play(c, request.anilist_id, episode)?,
                    };
                    let mapping = mappings::get(c, request.anilist_id)?;
                    Ok((over, mapping))
                }
            })
            .await?;
        let (over, mapping) = snapshot;

        if let Some(over) = over {
            if let Some(target) = self.target_from_override(&over, &request, mapping.as_ref()) {
                return Ok(Some(target));
            }
        }

        let mal_id = mapping.as_ref().and_then(|m| m.mal_id);
        for (name, rule) in self.providers_for(provider.as_deref()) {
            if let Some(url) = self.render_direct(rule, request.anilist_id, episode, request.lang, mal_id) {
                return Ok(Some(self.play_target(name, rule, url)));
            }
        }

        for (name, rule) in self.providers_for(provider.as_deref()) {
            let Some(template) = rule.catalog_template.as_deref() else { continue };
            let Some(embed_id) = self
                .catalog
                .episode_embed_id(request.anilist_id, episode, request.lang, name)
                .await?
            else {
                continue;
            };
            let vars = TemplateVars {
                base_url: rule.base_url.as_deref(),
                mal_id,
                anilist_id: request.anilist_id,
                episode,
                lang: request.lang.as_str(),
                episode_embed_id: Some(&embed_id),
            };
            if let Some(url) = render(template, &vars) {
                return Ok(Some(self.play_target(name, rule, url)));
            }
        }

        Ok(None)
    }

    fn providers_for(&self, provider: Option<&str>) -> Vec<(&str, &ProviderRule)> {
        self.config
            .providers
            .iter()
            .filter(|(name, rule)| rule.enabled && provider.is_none_or(|want| want == name.as_str()))
            .map(|(name, rule)| (name.as_str(), rule))
            .collect()
    }

    fn render_direct(
        &self,
        rule: &ProviderRule,
        anilist_id: i64,
        episode: i64,
        lang: Lang,
        mal_id: Option<i64>,
    ) -> Option<String> {
        let vars = TemplateVars {
            base_url: rule.base_url.as_deref(),
            mal_id,
            anilist_id,
            episode,
            lang: lang.as_str(),
            episode_embed_id: None,
        };
        if mal_id.is_some() {
            if let Some(template) = rule.direct_template.as_deref() {
                if let Some(url) = render(template, &vars) {
                    return Some(url);
                }
            }
        }
        rule.anilist_id_template.as_deref().and_then(|template| render(template, &vars))
    }

    fn target_from_override(
        &self,
        over: &overrides::ProviderOverride,
        request: &PlayRequest,
        mapping: Option<&mappings::MediaMapping>,
    ) -> Option<PlayTarget> {
        let rule = self.config.providers.get(&over.provider);
        let allowed_origin = rule
            .and_then(|r| r.allowed_origin.clone().or_else(|| r.origin.clone()))
            .or_else(|| embed_origin(over.mode, &over.target));
        if over.kind() == RefKind::Url {
            return Some(PlayTarget {
                provider: over.provider.clone(),
                mode: over.mode,
                url: over.target.clone(),
                allowed_origin,
            });
        }
        let rule = rule?;
        let template = rule.catalog_template.as_deref().or(rule.direct_template.as_deref())?;
        let vars = TemplateVars {
            base_url: rule.base_url.as_deref(),
            mal_id: mapping.and_then(|m| m.mal_id),
            anilist_id: request.anilist_id,
            episode: request.episode.max(0),
            lang: request.lang.as_str(),
            episode_embed_id: Some(&over.target),
        };
        render(template, &vars).map(|url| PlayTarget {
            provider: over.provider.clone(),
            mode: over.mode,
            url,
            allowed_origin,
        })
    }

    fn play_target(&self, name: &str, rule: &ProviderRule, url: String) -> PlayTarget {
        PlayTarget {
            provider: name.to_owned(),
            mode: rule.mode.into(),
            url,
            allowed_origin: rule.allowed_origin.clone().or_else(|| rule.origin.clone()),
        }
    }
}

/// Pasted embed URLs have no config origin, so the UI can still filter `postMessage`.
fn embed_origin(mode: PlayMode, target: &str) -> Option<String> {
    if mode != PlayMode::Embed {
        return None;
    }
    let url = reqwest::Url::parse(target).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{mappings, overrides};

    fn config(text: &str) -> Arc<Config> {
        Arc::new(Config::parse(text, |_| None).unwrap())
    }

    fn resolver(config: Arc<Config>) -> (ChainResolver, Db) {
        let db = Db::open_in_memory_for_tests();
        (ChainResolver::new(db.clone(), config, Arc::new(NoCatalog)), db)
    }

    #[tokio::test]
    async fn lookup_order_override_then_mal_then_anilist() {
        let cfg = config(
            "[providers.primary]\nmode = 'embed'\nbase_url = 'https://example.invalid'\n\
             allowed_origin = 'https://example.invalid'\n\
             direct_template = '{base_url}/mal/{mal_id}/{ep}/{lang}'\n\
             anilist_id_template = '{base_url}/anilist/{anilist_id}/{ep}/{lang}'\n\
             [providers.other]\nenabled = false\nbase_url = 'https://other.invalid'\n\
             direct_template = '{base_url}/{mal_id}'",
        );
        let (resolver, db) = resolver(cfg);
        db.call(|c| {
            mappings::upsert_mal(c, 7, Some(21))?;
            Ok(())
        })
        .await
        .unwrap();

        let req = PlayRequest { anilist_id: 7, episode: 5, lang: Lang::Sub, provider: None };
        let hit = resolver.resolve_play(req.clone()).await.unwrap().unwrap();
        assert_eq!(hit.url, "https://example.invalid/mal/21/5/sub");
        assert_eq!(hit.mode, PlayMode::Embed);
        assert_eq!(hit.provider, "primary");

        db.call(|c| {
            overrides::put(
                c,
                &overrides::ProviderOverride {
                    anilist_id: 7,
                    episode_num: 5,
                    provider: "primary".into(),
                    mode: PlayMode::Hls,
                    target: "https://cdn.example.invalid/ep5.m3u8".into(),
                    updated_at_ms: 1,
                },
            )
        })
        .await
        .unwrap();
        let hit = resolver.resolve_play(req).await.unwrap().unwrap();
        assert_eq!(hit.url, "https://cdn.example.invalid/ep5.m3u8");
        assert_eq!(hit.mode, PlayMode::Hls);
    }

    #[tokio::test]
    async fn pasted_embed_url_supplies_its_origin() {
        let (resolver, db) = resolver(config(""));
        db.call(|c| {
            overrides::put(
                c,
                &overrides::ProviderOverride {
                    anilist_id: 3,
                    episode_num: 0,
                    provider: "direct".into(),
                    mode: PlayMode::Embed,
                    target: "http://127.0.0.1:8091/embed.html?ep=1".into(),
                    updated_at_ms: 1,
                },
            )
        })
        .await
        .unwrap();
        let hit = resolver
            .resolve_play(PlayRequest { anilist_id: 3, episode: 1, lang: Lang::Sub, provider: None })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(hit.mode, PlayMode::Embed);
        assert_eq!(hit.allowed_origin.as_deref(), Some("http://127.0.0.1:8091"));
    }

    #[tokio::test]
    async fn skips_mal_template_without_cached_id() {
        let cfg = config(
            "[providers.primary]\nbase_url = 'https://example.invalid'\n\
             direct_template = '{base_url}/mal/{mal_id}/{ep}/{lang}'\n\
             anilist_id_template = '{base_url}/anilist/{anilist_id}/{ep}/{lang}'",
        );
        let (resolver, _) = resolver(cfg);
        let hit = resolver
            .resolve_play(PlayRequest { anilist_id: 7, episode: 2, lang: Lang::Dub, provider: None })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(hit.url, "https://example.invalid/anilist/7/2/dub");
    }

    #[tokio::test]
    async fn catalog_stub_leaves_entry_unresolved() {
        let cfg = config(
            "[providers.primary]\nbase_url = 'https://example.invalid'\n\
             catalog_template = '{base_url}/s/{episode_embed_id}/{lang}'",
        );
        let (resolver, _) = resolver(cfg);
        let hit = resolver
            .resolve_play(PlayRequest { anilist_id: 7, episode: 1, lang: Lang::Sub, provider: None })
            .await
            .unwrap();
        assert!(hit.is_none());
    }

    async fn catalog_server(status: axum::http::StatusCode, body: &'static str) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let hits = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let counter = hits.clone();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/series/{id}",
                axum::routing::get(move || {
                    let counter = counter.clone();
                    async move {
                        counter.fetch_add(1, Ordering::SeqCst);
                        (status, [("retry-after", "30")], body)
                    }
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), hits)
    }

    fn catalog_resolver(base: &str) -> (ChainResolver, Db) {
        let cfg = config(&format!(
            "catalog_api_base = '{base}'\n\
             [providers.primary]\nmode = 'embed'\nbase_url = 'https://example.invalid'\n\
             catalog_template = '{{base_url}}/s/{{episode_embed_id}}/{{lang}}'"
        ));
        let db = Db::open_in_memory_for_tests();
        let catalog = HttpCatalog::new(db.clone(), cfg.clone()).unwrap();
        (ChainResolver::new(db.clone(), cfg, Arc::new(catalog)), db)
    }

    #[tokio::test]
    async fn catalog_fetches_once_and_reuses_cache() {
        let (base, hits) = catalog_server(
            axum::http::StatusCode::OK,
            r#"{"episodes":[{"number":1,"episode_embed_id":"ep-a"},{"number":2,"episode_embed_id":42}]}"#,
        )
        .await;
        let (resolver, db) = catalog_resolver(&base);
        db.call(|c| mappings::put_series_id(c, 9, Some("series-9"))).await.unwrap();
        let req = PlayRequest { anilist_id: 9, episode: 2, lang: Lang::Dub, provider: None };
        let hit = resolver.resolve_play(req.clone()).await.unwrap().unwrap();
        assert_eq!(hit.url, "https://example.invalid/s/42/dub");
        let hit = resolver.resolve_play(req).await.unwrap().unwrap();
        assert_eq!(hit.url, "https://example.invalid/s/42/dub");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn catalog_rate_limit_does_not_refetch_immediately() {
        let (base, hits) =
            catalog_server(axum::http::StatusCode::TOO_MANY_REQUESTS, "slow down").await;
        let (resolver, db) = catalog_resolver(&base);
        db.call(|c| mappings::put_series_id(c, 9, Some("series-9"))).await.unwrap();
        let req = PlayRequest { anilist_id: 9, episode: 1, lang: Lang::Sub, provider: None };
        let err = resolver.resolve_play(req.clone()).await.unwrap_err();
        assert!(matches!(err, ResolveError::RateLimited { retry_after_secs: Some(30) }));
        let err = resolver.resolve_play(req).await.unwrap_err();
        assert!(matches!(err, ResolveError::RateLimited { .. }));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn catalog_skips_without_series_id() {
        let (base, hits) = catalog_server(axum::http::StatusCode::OK, r#"{"episodes":[]}"#).await;
        let (resolver, _) = catalog_resolver(&base);
        let hit = resolver
            .resolve_play(PlayRequest { anilist_id: 9, episode: 1, lang: Lang::Sub, provider: None })
            .await
            .unwrap();
        assert!(hit.is_none());
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}
