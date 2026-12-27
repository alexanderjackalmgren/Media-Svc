use rusqlite::{Connection, OptionalExtension, Result};

use crate::{
    config::{AniListConfig, Config, CALLBACK_PATH},
    secrets::SecretsKey,
};

pub struct RuntimeSettings {
    pub onboarding_complete: bool,
    pub instance_name: String,
    pub bind_host: String,
    pub port: u16,
    pub anilist: AniListConfig,
    pub sync_threshold: f64,
}

impl RuntimeSettings {
    pub fn bind_addr(&self) -> String {
        format!("{}:{}", self.bind_host, self.port)
    }
}

pub fn load(c: &Connection, config: &Config, key: &SecretsKey) -> Result<RuntimeSettings> {
    let (host, port) = split_bind(&config.server.bind_addr);
    let mut settings = RuntimeSettings {
        onboarding_complete: false,
        instance_name: "Media-Svc".into(),
        bind_host: host,
        port,
        anilist: config.anilist.clone(),
        sync_threshold: 0.8,
    };
    if let Some(value) = get(c, "onboarding_complete")? {
        settings.onboarding_complete = value == "1";
    }
    if let Some(value) = get(c, "instance_name")? {
        settings.instance_name = value;
    }
    if let Some(value) = get(c, "bind_host")? {
        settings.bind_host = value;
    }
    if let Some(value) = get(c, "port")? {
        if let Ok(port) = value.parse() {
            settings.port = port;
        }
    }
    if let Some(value) = get(c, "anilist_client_id")? {
        settings.anilist.client_id = value;
    }
    if let Some(value) = get(c, "anilist_client_secret")? {
        settings.anilist.client_secret = open_secret(key, &value)?;
    }
    if let Some(value) = get(c, "anilist_redirect_uri")? {
        settings.anilist.redirect_uri = value;
    } else {
        settings.anilist.redirect_uri =
            default_redirect_uri(&settings.bind_host, settings.port, &settings.instance_name);
    }
    if let Some(value) = get(c, "sync_threshold")? {
        if let Ok(threshold) = value.parse::<f64>() {
            settings.sync_threshold = threshold;
        }
    }
    Ok(settings)
}

/// A changed `bind_addr` in the config file replaces the saved port and bind host.
/// The first start after this marker exists only records the current file value,
/// so an older install keeps the port chosen in setup.
pub fn sync_config_bind(
    c: &Connection,
    settings: &mut RuntimeSettings,
    config: &Config,
    locks: EnvLocks,
) -> Result<bool> {
    let current = config.server.bind_addr.trim();
    let Some(previous) = get(c, "config_bind_addr")? else {
        put(c, "config_bind_addr", current)?;
        return Ok(false);
    };
    if previous == current {
        return Ok(false);
    }
    put(c, "config_bind_addr", current)?;
    if locks.bind {
        return Ok(false);
    }
    let (host, port) = split_bind(current);
    let port_changed = port != settings.port;
    settings.bind_host = host.clone();
    settings.port = port;
    put(c, "bind_host", &host)?;
    put(c, "port", &port.to_string())?;
    if port_changed && !locks.redirect {
        let redirect = redirect_with_port(&settings.anilist.redirect_uri, port);
        if redirect != settings.anilist.redirect_uri {
            save_redirect(c, &redirect)?;
            settings.anilist.redirect_uri = redirect;
        }
    }
    Ok(true)
}

/// Port used when opening the firewall before the server starts.
pub fn port_for_config(saved_port: Option<u16>, seen_bind: Option<&str>, config_bind: &str) -> u16 {
    let (_, config_port) = split_bind(config_bind);
    match (saved_port, seen_bind) {
        (Some(_), Some(seen)) if seen != config_bind.trim() => config_port,
        (Some(port), _) => port,
        (None, _) => config_port,
    }
}

fn redirect_with_port(uri: &str, port: u16) -> String {
    let Ok(mut url) = reqwest::Url::parse(uri) else {
        return uri.to_owned();
    };
    if url.set_port(Some(port)).is_err() {
        return uri.to_owned();
    }
    url.to_string()
}

/// Environment overrides stay in force even when SQLite has a saved value.
pub fn apply_env_locks(settings: &mut RuntimeSettings, config: &Config, locks: EnvLocks) {
    if locks.bind {
        let (host, port) = split_bind(&config.server.bind_addr);
        settings.bind_host = host;
        settings.port = port;
    }
    if locks.client_id {
        settings.anilist.client_id = config.anilist.client_id.clone();
    }
    if locks.client_secret {
        settings.anilist.client_secret = config.anilist.client_secret.clone();
    }
    if locks.redirect {
        settings.anilist.redirect_uri = config.anilist.redirect_uri.clone();
    }
}

#[derive(Clone, Copy, Default)]
pub struct EnvLocks {
    pub bind: bool,
    pub client_id: bool,
    pub client_secret: bool,
    pub redirect: bool,
}

pub fn save_network(c: &Connection, instance_name: &str, bind_host: &str, port: u16, redirect_uri: &str) -> Result<()> {
    put(c, "instance_name", instance_name)?;
    put(c, "bind_host", bind_host)?;
    put(c, "port", &port.to_string())?;
    save_redirect(c, redirect_uri)?;
    Ok(())
}

pub fn save_redirect(c: &Connection, redirect_uri: &str) -> Result<()> {
    put(c, "anilist_redirect_uri", redirect_uri)
}

/// Loopback return addresses only work in a browser on the same machine.
pub fn loopback_redirect(uri: &str) -> bool {
    let host = uri
        .trim()
        .strip_prefix("http://")
        .or_else(|| uri.trim().strip_prefix("https://"))
        .unwrap_or(uri)
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]" || host == "::1"
}

pub fn default_redirect_uri(bind_host: &str, port: u16, instance_name: &str) -> String {
    if crate::mdns::lan_enabled(bind_host) {
        if let Some(ip) = crate::mdns::lan_ipv4() {
            return format!("http://{ip}:{port}{CALLBACK_PATH}");
        }
        return format!("http://{}:{port}{CALLBACK_PATH}", crate::mdns::host(instance_name));
    }
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

pub fn save_anilist(c: &Connection, client_id: &str, client_secret: Option<&str>, key: &SecretsKey) -> Result<()> {
    put(c, "anilist_client_id", client_id)?;
    if let Some(secret) = client_secret {
        let sealed = key.seal(secret).map_err(secret_error)?;
        put(c, "anilist_client_secret", &sealed)?;
    }
    Ok(())
}

fn open_secret(key: &SecretsKey, stored: &str) -> Result<String> {
    key.open_value(stored).map_err(secret_error)
}

fn secret_error(message: String) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message)
}

pub fn save_defaults(c: &Connection, sync_threshold: f64) -> Result<()> {
    put(c, "sync_threshold", &sync_threshold.to_string())
}

pub fn mark_complete(c: &Connection) -> Result<()> {
    put(c, "onboarding_complete", "1")
}

pub fn mark_incomplete(c: &Connection) -> Result<()> {
    put(c, "onboarding_complete", "0")
}

fn get(c: &Connection, key: &str) -> Result<Option<String>> {
    c.query_row("SELECT value FROM app_settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

fn put(c: &Connection, key: &str, value: &str) -> Result<()> {
    c.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value),
    )?;
    Ok(())
}

pub fn split_bind(bind: &str) -> (String, u16) {
    bind.rsplit_once(':')
        .and_then(|(host, port)| port.parse().ok().map(|port| (host.to_owned(), port)))
        .unwrap_or_else(|| ("127.0.0.1".into(), 8080))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_redirects_are_recognized() {
        assert!(loopback_redirect("http://127.0.0.1:8080/auth/anilist/callback"));
        assert!(loopback_redirect("http://localhost:8080/auth/anilist/callback"));
        assert!(!loopback_redirect("http://172.16.5.135:8080/auth/anilist/callback"));
        assert!(!loopback_redirect("http://jacksmedia.local:8080/auth/anilist/callback"));
    }

    fn settings_on(port: u16) -> RuntimeSettings {
        RuntimeSettings {
            onboarding_complete: true,
            instance_name: "LivingRoom".into(),
            bind_host: "0.0.0.0".into(),
            port,
            anilist: crate::config::AniListConfig::default(),
            sync_threshold: 0.8,
        }
    }

    #[test]
    fn first_config_marker_keeps_the_saved_port() {
        let c = crate::db::test_conn();
        let config = Config::parse("[server]\nbind_addr = '0.0.0.0:8080'", |_| None).unwrap();
        let mut settings = settings_on(8090);
        settings.anilist.redirect_uri = "http://192.168.1.20:8090/auth/anilist/callback".into();
        assert!(!sync_config_bind(&c, &mut settings, &config, EnvLocks::default()).unwrap());
        assert_eq!(settings.port, 8090);
        assert_eq!(
            get(&c, "config_bind_addr").unwrap().as_deref(),
            Some("0.0.0.0:8080")
        );
    }

    #[test]
    fn changed_config_port_replaces_the_saved_port() {
        let c = crate::db::test_conn();
        put(&c, "config_bind_addr", "0.0.0.0:8080").unwrap();
        put(&c, "port", "8080").unwrap();
        put(&c, "bind_host", "0.0.0.0").unwrap();
        let config = Config::parse("[server]\nbind_addr = '0.0.0.0:8090'", |_| None).unwrap();
        let mut settings = settings_on(8080);
        settings.anilist.redirect_uri = "http://192.168.1.20:8080/auth/anilist/callback".into();
        assert!(sync_config_bind(&c, &mut settings, &config, EnvLocks::default()).unwrap());
        assert_eq!(settings.port, 8090);
        assert_eq!(settings.bind_host, "0.0.0.0");
        assert_eq!(
            settings.anilist.redirect_uri,
            "http://192.168.1.20:8090/auth/anilist/callback"
        );
        assert_eq!(get(&c, "port").unwrap().as_deref(), Some("8090"));
    }

    #[test]
    fn unchanged_config_keeps_a_port_saved_in_setup() {
        let c = crate::db::test_conn();
        put(&c, "config_bind_addr", "0.0.0.0:8080").unwrap();
        let config = Config::parse("[server]\nbind_addr = '0.0.0.0:8080'", |_| None).unwrap();
        let mut settings = settings_on(8090);
        assert!(!sync_config_bind(&c, &mut settings, &config, EnvLocks::default()).unwrap());
        assert_eq!(settings.port, 8090);
    }

    #[test]
    fn firewall_port_follows_a_changed_config_file() {
        assert_eq!(port_for_config(Some(8080), None, "0.0.0.0:8090"), 8080);
        assert_eq!(
            port_for_config(Some(8080), Some("0.0.0.0:8080"), "0.0.0.0:8090"),
            8090
        );
        assert_eq!(
            port_for_config(Some(8090), Some("0.0.0.0:8080"), "0.0.0.0:8080"),
            8090
        );
    }
}

