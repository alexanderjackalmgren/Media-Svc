//! TOML configuration with environment overrides, validated once at startup.

use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

use reqwest::{header::HeaderValue, Url};
use serde::Deserialize;

pub const CALLBACK_PATH: &str = "/auth/anilist/callback";
/// Provider name for sources that need no header rule.
pub const DIRECT_PROVIDER: &str = "direct";

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub anilist: AniListConfig,
    pub proxy: ProxyConfig,
    /// Optional catalog API root. Unset skips the catalog lookup step.
    pub catalog_api_base: Option<String>,
    pub airing: AiringConfig,
    pub providers: BTreeMap<String, ProviderRule>,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiringConfig {
    /// Hours of already-aired episodes to include. Default 24.
    pub past_hours: i64,
    /// Days of upcoming episodes to include. Default 7.
    pub ahead_days: i64,
    /// SQLite cache lifetime. Clamped to 15–30 minutes.
    pub cache_ttl_secs: i64,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub data_dir: PathBuf,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AniListConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    /// Endpoint overrides, for testing against a mock.
    pub oauth_base_url: String,
    pub graphql_url: String,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyConfig {
    pub request_timeout_secs: u64,
    pub max_concurrent_relays: usize,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderMode {
    Embed,
    #[default]
    Hls,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderRule {
    pub enabled: bool,
    pub mode: ProviderMode,
    pub base_url: Option<String>,
    pub allowed_origin: Option<String>,
    pub direct_template: Option<String>,
    pub anilist_id_template: Option<String>,
    pub catalog_template: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub origin: Option<String>,
    pub allowed_hosts: Vec<String>,
}

impl Default for ProviderRule {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: ProviderMode::Hls,
            base_url: None,
            allowed_origin: None,
            direct_template: None,
            anilist_id_template: None,
            catalog_template: None,
            user_agent: None,
            referer: None,
            origin: None,
            allowed_hosts: Vec::new(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { bind_addr: "0.0.0.0:8080".into(), data_dir: "./data".into() }
    }
}

impl Default for AniListConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            client_secret: String::new(),
            redirect_uri: format!("http://localhost:8080{CALLBACK_PATH}"),
            oauth_base_url: "https://anilist.co/api/v2/oauth".into(),
            graphql_url: "https://graphql.anilist.co".into(),
        }
    }
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self { request_timeout_secs: 20, max_concurrent_relays: 32 }
    }
}

impl Default for AiringConfig {
    fn default() -> Self {
        Self { past_hours: 24, ahead_days: 7, cache_ttl_secs: 20 * 60 }
    }
}

impl AniListConfig {
    pub fn is_configured(&self) -> bool {
        !self.client_id.is_empty() && !self.client_secret.is_empty()
    }
}

impl ProviderRule {
    /// An empty `allowed_hosts` allows any host.
    pub fn allows_host(&self, host: &str) -> bool {
        self.allowed_hosts.is_empty()
            || self.allowed_hosts.iter().any(|rule| match rule.strip_prefix("*.") {
                Some(base) => host
                    .strip_suffix(base)
                    .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
                None => host == rule,
            })
    }
}

impl Config {
    /// Parses `text`, applies overrides from `env`, and validates the result.
    pub fn parse(text: &str, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let mut config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some(v) = env("MEDIA_SVC_DATA_DIR") {
            config.server.data_dir = v.into();
        }
        for (key, field) in [
            ("MEDIA_SVC_BIND_ADDR", &mut config.server.bind_addr),
            ("MEDIA_SVC_ANILIST_CLIENT_ID", &mut config.anilist.client_id),
            ("MEDIA_SVC_ANILIST_CLIENT_SECRET", &mut config.anilist.client_secret),
            ("MEDIA_SVC_ANILIST_REDIRECT_URI", &mut config.anilist.redirect_uri),
        ] {
            if let Some(v) = env(key) {
                *field = v;
            }
        }
        config.validate()?;
        Ok(config)
    }

    pub fn bind_addr(&self) -> Result<SocketAddr, String> {
        self.server.bind_addr.parse().map_err(|_| {
            format!("server.bind_addr: '{}' is not IP:PORT (e.g. 0.0.0.0:8080)", self.server.bind_addr)
        })
    }

    fn validate(&mut self) -> Result<(), String> {
        self.bind_addr()?;
        let redirect = http_url("anilist.redirect_uri", &self.anilist.redirect_uri)?;
        if !redirect.path().ends_with(CALLBACK_PATH) {
            return Err(format!("anilist.redirect_uri must end with {CALLBACK_PATH}"));
        }
        http_url("anilist.oauth_base_url", &self.anilist.oauth_base_url)?;
        http_url("anilist.graphql_url", &self.anilist.graphql_url)?;
        if let Some(base) = self.catalog_api_base.as_deref().map(str::trim).filter(|base| !base.is_empty()) {
            http_url("catalog_api_base", base)?;
            self.catalog_api_base = Some(base.to_owned());
        } else {
            self.catalog_api_base = None;
        }
        if self.proxy.request_timeout_secs == 0 || self.proxy.max_concurrent_relays == 0 {
            return Err("proxy.request_timeout_secs and proxy.max_concurrent_relays must be at least 1".into());
        }
        if !(1..=72).contains(&self.airing.past_hours) {
            return Err("airing.past_hours must be between 1 and 72".into());
        }
        if !(1..=14).contains(&self.airing.ahead_days) {
            return Err("airing.ahead_days must be between 1 and 14".into());
        }
        if !(15 * 60..=30 * 60).contains(&self.airing.cache_ttl_secs) {
            return Err("airing.cache_ttl_secs must be between 900 and 1800".into());
        }
        for (name, rule) in &mut self.providers {
            let key = |field: &str| format!("providers.{name}.{field}");
            if name == DIRECT_PROVIDER {
                return Err(format!("providers.{DIRECT_PROVIDER}: this name is reserved"));
            }
            if let Some(ua) = &rule.user_agent {
                HeaderValue::from_str(ua)
                    .map_err(|_| format!("{}: not a valid header value", key("user_agent")))?;
            }
            if let Some(referer) = &rule.referer {
                http_url(&key("referer"), referer)?;
            }
            if let Some(origin) = &rule.origin {
                validate_origin(&key("origin"), origin)?;
            }
            if let Some(origin) = &rule.allowed_origin {
                validate_origin(&key("allowed_origin"), origin)?;
            }
            if let Some(base) = &rule.base_url {
                http_url(&key("base_url"), base)?;
            }
            for (field, template) in [
                ("direct_template", rule.direct_template.as_deref()),
                ("anilist_id_template", rule.anilist_id_template.as_deref()),
                ("catalog_template", rule.catalog_template.as_deref()),
            ] {
                if let Some(template) = template {
                    validate_template(&key(field), template, rule.base_url.is_some())?;
                }
            }
            for host in &mut rule.allowed_hosts {
                *host = host.to_ascii_lowercase();
            }
        }
        Ok(())
    }
}

fn http_url(key: &str, value: &str) -> Result<Url, String> {
    match Url::parse(value) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(url),
        _ => Err(format!("{key}: '{value}' is not an http(s) URL")),
    }
}

fn validate_origin(key: &str, origin: &str) -> Result<(), String> {
    let url = http_url(key, origin)?;
    if url.origin().ascii_serialization() != origin {
        return Err(format!("{key}: use scheme://host[:port] with no path"));
    }
    Ok(())
}

const TEMPLATE_FIELDS: &[&str] = &["base_url", "mal_id", "anilist_id", "ep", "lang", "episode_embed_id"];

fn validate_template(key: &str, template: &str, has_base_url: bool) -> Result<(), String> {
    if template.trim().is_empty() {
        return Err(format!("{key}: template must not be empty"));
    }
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let end = after.find('}').ok_or_else(|| format!("{key}: unclosed placeholder"))?;
        let name = &after[..end];
        if !TEMPLATE_FIELDS.contains(&name) {
            return Err(format!("{key}: unknown placeholder '{{{name}}}'"));
        }
        if name == "base_url" && !has_base_url {
            return Err(format!("{key}: '{{base_url}}' requires providers.*.base_url"));
        }
        rest = &after[end + 1..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config, String> {
        Config::parse(text, |_| None)
    }

    #[test]
    fn shipped_example_is_valid() {
        let c = parse(include_str!("../deploy/config.example.toml")).unwrap();
        assert!(c.providers.contains_key("example"));
        assert!(!c.anilist.is_configured());
        assert_eq!(c.airing.past_hours, 24);
        assert_eq!(c.airing.ahead_days, 7);
        assert_eq!(c.airing.cache_ttl_secs, 1200);
    }

    #[test]
    fn shipped_config_has_providers_without_anilist_credentials() {
        let c = parse(include_str!("../config.toml")).unwrap();
        assert!(!c.anilist.is_configured());
        assert!(c.anilist.client_id.is_empty());
        assert!(c.anilist.client_secret.is_empty());
        assert!(c.catalog_api_base.as_deref().is_some_and(|base| base.starts_with("https://")));
        let provider = c.providers.get("primary").expect("primary provider");
        assert!(provider.base_url.as_deref().is_some_and(|url| url.starts_with("https://")));
        assert!(provider.direct_template.is_some());
        assert!(provider.catalog_template.is_some());
    }

    #[test]
    fn env_overrides_file() {
        let c = Config::parse("[server]\nbind_addr = '127.0.0.1:1'", |k| {
            (k == "MEDIA_SVC_BIND_ADDR").then(|| "127.0.0.1:2".into())
        })
        .unwrap();
        assert_eq!(c.server.bind_addr, "127.0.0.1:2");
    }

    #[test]
    fn rejects_bad_values() {
        for text in [
            "[server]\nbind_adr = 'typo'",
            "[server]\nbind_addr = 'nope'",
            "[proxy]\nrequest_timeout_secs = 0",
            "[anilist]\nredirect_uri = 'http://x/other'",
            "[providers.p]\nreferer = '[https://a.b/](https://a.b/)'",
            "[providers.p]\norigin = 'https://a.b/path'",
            "[providers.direct]",
            "[providers.p]\nmode = 'dash'",
            "[providers.p]\ndirect_template = '{base_url}/x'",
            "[providers.p]\nbase_url = 'https://example.invalid'\ndirect_template = '{nope}'",
            "[providers.p]\nallowed_origin = 'https://example.invalid/path'",
            "catalog_api_base = 'not-a-url'",
            "[airing]\ncache_ttl_secs = 60",
            "[airing]\npast_hours = 0",
        ] {
            assert!(parse(text).is_err(), "accepted: {text}");
        }
    }

    #[test]
    fn accepts_provider_templates_from_config() {
        let c = parse(
            "[providers.p]\nbase_url = 'https://example.invalid'\n\
             direct_template = '{base_url}/mal/{mal_id}/{ep}/{lang}'\n\
             anilist_id_template = '{base_url}/anilist/{anilist_id}/{ep}/{lang}'",
        )
        .unwrap();
        let rule = &c.providers["p"];
        assert!(rule.enabled);
        assert_eq!(rule.mode, ProviderMode::Hls);
        assert_eq!(rule.direct_template.as_deref(), Some("{base_url}/mal/{mal_id}/{ep}/{lang}"));
    }

    #[test]
    fn host_rules() {
        let rule = ProviderRule {
            allowed_hosts: vec!["a.com".into(), "*.b.com".into()],
            ..Default::default()
        };
        assert!(rule.allows_host("a.com") && rule.allows_host("x.b.com"));
        assert!(!rule.allows_host("x.a.com") && !rule.allows_host("b.com") && !rule.allows_host("evilb.com"));
    }
}
