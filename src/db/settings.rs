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
        settings.anilist.redirect_uri = format!("http://127.0.0.1:{}{CALLBACK_PATH}", settings.port);
    }
    if let Some(value) = get(c, "sync_threshold")? {
        if let Ok(threshold) = value.parse::<f64>() {
            settings.sync_threshold = threshold;
        }
    }
    Ok(settings)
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
    put(c, "anilist_redirect_uri", redirect_uri)?;
    Ok(())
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

