use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        Path, State,
    },
    http::{HeaderMap, StatusCode},
    Json,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{error::ApiError, session, AppState};
use crate::{
    anilist::AniListError,
    config::{Config, DIRECT_PROVIDER},
    db::{catalog, library, mappings, overrides, sources, tokens},
    resolver::{MediaRef, PlayMode, RefKind},
};

const MAX_VALUE_LEN: usize = 4096;

#[derive(Serialize)]
pub struct LibraryResponse {
    /// False until AniList credentials are in the config.
    anilist_configured: bool,
    account: Option<Value>,
    refreshed_at: Option<i64>,
    /// `anilist` once the cache came from the connected account.
    library_source: Option<String>,
    /// Names a manual source may use.
    providers: Vec<String>,
    entries: Vec<library::LibraryItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceBody {
    provider: Option<String>,
    kind: RefKind,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverrideBody {
    provider: Option<String>,
    mode: PlayMode,
    url: String,
    /// `series` stores episode_num = 0; `episode` stores the given episode.
    scope: OverrideScope,
    episode: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OverrideScope {
    Series,
    Episode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeriesBody {
    provider_series_id: String,
}

pub async fn list(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<LibraryResponse>, ApiError> {
    let mut account = session::session_user(&app, &headers).await?;
    if let Some(current) = &account {
        let stale = !current
            .user
            .avatar
            .as_deref()
            .is_some_and(|avatar| avatar.starts_with("https://"));
        if stale {
            session::refresh_avatar(&app, current.local_id()).await;
            account = session::session_user(&app, &headers).await?;
        }
    }
    let (refreshed_at, library_source, mut entries) = if let Some(account) = &account {
        let user_id = account.local_id();
        app.db
            .call(move |c| {
                Ok((
                    library::refreshed_at(c, user_id)?,
                    library::source(c, user_id)?,
                    library::list(c, user_id)?,
                ))
            })
            .await?
    } else {
        (None, None, Vec::new())
    };
    // A linked account must not keep showing seeded or other local cache rows.
    if account.as_ref().is_some_and(|account| account.user.anilist_user_id.is_some())
        && library_source.as_deref() != Some("anilist")
    {
        entries.clear();
    }
    let configured = app.config.providers.keys().cloned();
    Ok(Json(LibraryResponse {
        anilist_configured: app.anilist_config().is_configured(),
        account: account.as_ref().map(session::account_json),
        refreshed_at,
        library_source,
        providers: std::iter::once(DIRECT_PROVIDER.to_owned()).chain(configured).collect(),
        entries,
    }))
}

/// Fetches the linked AniList user's anime list into the local cache.
pub async fn pull(app: &AppState, user_id: i64) -> Result<usize, ApiError> {
    let key = app.db.secrets();
    let token = app.db.call(move |c| tokens::get_valid_for_local(c, user_id, &key)).await?.ok_or_else(|| {
        ApiError::new(StatusCode::UNAUTHORIZED, "anilist_not_connected", "Connect AniList first.")
    })?;
    let cfg = app.anilist_config();
    let result = app.anilist.library(&cfg, &token.access_token, token.user_id).await;
    if matches!(result, Err(AniListError::Unauthorized)) {
        session::drop_token(app, token.access_token.clone()).await?;
    }
    let entries = result?;
    let count = entries.len();
    tracing::info!(entries = count, user_id, "library refreshed");
    app.db.call(move |c| library::replace(c, user_id, &entries)).await?;
    Ok(count)
}

/// Pulls the list from AniList into the cache and returns the result.
pub async fn refresh(State(app): State<AppState>, headers: HeaderMap) -> Result<Json<LibraryResponse>, ApiError> {
    let account = session::require_account(&app, &headers).await?;
    let Ok(_guard) = app.refresh_lock.try_lock() else {
        let message = "A refresh is already running.";
        return Err(ApiError::new(StatusCode::CONFLICT, "refresh_in_progress", message).retryable());
    };
    pull(&app, account.local_id()).await?;
    session::refresh_avatar(&app, account.local_id()).await;
    drop(_guard);
    list(State(app), headers).await
}

/// Attaches or overrides the manual source for one entry and provider.
pub async fn set_source(
    State(app): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<i64>, PathRejection>,
    body: Result<Json<SourceBody>, JsonRejection>,
) -> Result<Json<MediaRef>, ApiError> {
    let user_id = session::require_account(&app, &headers).await?.local_id();
    let Path(anilist_id) = id.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let source = validate(&app.config, body).map_err(ApiError::bad_request)?;
    let provider = source.provider.clone();
    let mode = app
        .config
        .providers
        .get(&provider)
        .map(|rule| PlayMode::from(rule.mode))
        .unwrap_or(if source.kind == RefKind::Url { PlayMode::Hls } else { PlayMode::Embed });

    let saved = app
        .db
        .call(move |c| {
            let known = library::contains(c, user_id, anilist_id)?;
            if known {
                sources::put(c, anilist_id, &source)?;
                overrides::put(
                    c,
                    &overrides::ProviderOverride {
                        anilist_id,
                        episode_num: overrides::SERIES_EPISODE,
                        provider: source.provider.clone(),
                        mode,
                        target: source.value.clone(),
                        updated_at_ms: overrides::now_ms(),
                    },
                )?;
            }
            Ok(known)
        })
        .await?;
    if !saved {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "entry_not_found", "This entry is not in your library."));
    }
    // Read back through the resolver, the same path playback will use.
    let resolved = app.resolver.resolve(anilist_id, &provider).await?;
    resolved.map(Json).ok_or_else(|| {
        ApiError::new(StatusCode::NOT_FOUND, "source_not_found", "The source could not be resolved.")
    })
}

/// Stores the catalog series ID for one library entry and clears stale episode cache.
pub async fn set_series(
    State(app): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<i64>, PathRejection>,
    body: Result<Json<SeriesBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let user_id = session::require_account(&app, &headers).await?.local_id();
    let Path(anilist_id) = id.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let series_id = body.provider_series_id.trim();
    if series_id.is_empty() || series_id.len() > 256 {
        return Err(ApiError::bad_request("provider_series_id must be 1 to 256 characters."));
    }
    let series_id = series_id.to_owned();
    let saved = app
        .db
        .call({
            let series_id = series_id.clone();
            move |c| {
                let known = library::contains(c, user_id, anilist_id)?;
                if known {
                    mappings::put_series_id(c, anilist_id, Some(&series_id))?;
                    catalog::clear_title(c, anilist_id)?;
                }
                Ok(known)
            }
        })
        .await?;
    if !saved {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "entry_not_found", "This entry is not in your library."));
    }
    Ok(Json(json!({ "anilist_id": anilist_id, "provider_series_id": series_id })))
}

/// Saves a manual playback override and leaves resolution to `/api/play`.
pub async fn set_override(
    State(app): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<i64>, PathRejection>,
    body: Result<Json<OverrideBody>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let user_id = session::require_account(&app, &headers).await?.local_id();
    let Path(anilist_id) = id.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let Json(body) = body.map_err(|e| ApiError::new(e.status(), "invalid_request", e.body_text()))?;
    let provider = body.provider.clone().unwrap_or_else(|| DIRECT_PROVIDER.to_owned());
    let source = validate(
        &app.config,
        SourceBody { provider: Some(provider.clone()), kind: RefKind::Url, value: body.url },
    )
    .map_err(ApiError::bad_request)?;
    let episode_num = match body.scope {
        OverrideScope::Series => overrides::SERIES_EPISODE,
        OverrideScope::Episode => body.episode.filter(|ep| *ep > 0).ok_or_else(|| {
            ApiError::bad_request("Episode-specific overrides need a positive episode number.")
        })?,
    };
    let mode = body.mode;
    let target = source.value.clone();
    let saved = app
        .db
        .call({
            let provider = provider.clone();
            let target = target.clone();
            move |c| {
                let known = library::contains(c, user_id, anilist_id)?;
                if known {
                    overrides::put(
                        c,
                        &overrides::ProviderOverride {
                            anilist_id,
                            episode_num,
                            provider: provider.clone(),
                            mode,
                            target: target.clone(),
                            updated_at_ms: overrides::now_ms(),
                        },
                    )?;
                    if episode_num == overrides::SERIES_EPISODE {
                        sources::put(
                            c,
                            anilist_id,
                            &MediaRef { provider, kind: RefKind::Url, value: target },
                        )?;
                    }
                }
                Ok(known)
            }
        })
        .await?;
    if !saved {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "entry_not_found", "This entry is not in your library."));
    }
    Ok(Json(json!({
        "anilist_id": anilist_id,
        "episode_num": episode_num,
        "provider": source.provider,
        "mode": mode,
        "url": source.value,
    })))
}

fn validate(config: &Config, body: SourceBody) -> Result<MediaRef, String> {
    let provider = body.provider.unwrap_or_else(|| DIRECT_PROVIDER.to_owned());
    let rule = config.providers.get(&provider);
    if rule.is_none() && provider != DIRECT_PROVIDER {
        return Err(format!("Provider '{provider}' is not in the config file."));
    }
    let value = body.value.trim();
    if value.is_empty() || value.len() > MAX_VALUE_LEN {
        return Err(format!("The source must be 1 to {MAX_VALUE_LEN} characters."));
    }
    let value = match body.kind {
        RefKind::Id if provider == DIRECT_PROVIDER => {
            return Err("An ID needs a provider. Use a URL for direct sources.".into());
        }
        RefKind::Id => value.to_owned(),
        RefKind::Url => {
            let url = Url::parse(value).map_err(|_| "That is not a valid URL.")?;
            let host = match url.host_str() {
                Some(host) if matches!(url.scheme(), "http" | "https") => host,
                _ => return Err("The URL must start with http:// or https://.".into()),
            };
            if rule.is_some_and(|r| !r.allows_host(host)) {
                return Err(format!("'{host}' is not in allowed_hosts for provider '{provider}'."));
            }
            url.to_string()
        }
    };
    Ok(MediaRef { provider, kind: body.kind, value })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_validation() {
        let config = Config::parse("[providers.p]\nallowed_hosts = ['a.com']", |_| None).unwrap();
        let check = |provider: Option<&str>, kind, value: &str| {
            validate(&config, SourceBody { provider: provider.map(Into::into), kind, value: value.into() })
        };
        assert_eq!(check(None, RefKind::Url, " https://x.y/v.m3u8 ").unwrap().value, "https://x.y/v.m3u8");
        assert_eq!(check(Some("p"), RefKind::Id, "abc").unwrap().provider, "p");
        assert!(check(Some("p"), RefKind::Url, "https://A.com/v").is_ok());
        assert!(check(Some("p"), RefKind::Url, "https://b.com/v").is_err());
        assert!(check(Some("nope"), RefKind::Id, "abc").is_err());
        assert!(check(None, RefKind::Id, "abc").is_err());
        assert!(check(None, RefKind::Url, "file:///etc/passwd").is_err());
        assert!(check(None, RefKind::Url, "javascript:alert(1)").is_err());
    }
}
