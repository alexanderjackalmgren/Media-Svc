//! SQLite access: one connection, used from blocking tasks.

pub mod airing;
pub mod catalog;
pub mod filters;
pub mod library;
pub mod mappings;
pub mod oauth;
pub mod outbox;
pub mod overrides;
pub mod reset;
pub mod series;
pub mod sessions;
pub mod settings;
pub mod users;
pub mod sources;
pub mod tokens;
pub mod watch;

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::secrets::{self, SecretsKey};

/// Applied in order; `PRAGMA user_version` records how many have run.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_resolver.sql"),
    include_str!("migrations/0003_anilist_tokens.sql"),
    include_str!("migrations/0004_catalog.sql"),
    include_str!("migrations/0005_discover_filters.sql"),
    include_str!("migrations/0006_series_cache.sql"),
    include_str!("migrations/0007_multi_user.sql"),
    include_str!("migrations/0008_onboarding.sql"),
    include_str!("migrations/0009_anilist_pin.sql"),
    include_str!("migrations/0010_totp.sql"),
    include_str!("migrations/0011_airing.sql"),
    include_str!("migrations/0012_tunnel_playback.sql"),
    include_str!("migrations/0013_library_media_meta.sql"),
    include_str!("migrations/0014_oauth_pending.sql"),
    include_str!("migrations/0015_tunnel_default.sql"),
    include_str!("migrations/0016_skip_update_nag.sql"),
    include_str!("migrations/0017_countdown_secs.sql"),
    include_str!("migrations/0018_playback_countdown.sql"),
    include_str!("migrations/0019_next_episode_countdown.sql"),
];

#[derive(Debug)]
pub enum DbError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Other(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    secrets: Arc<SecretsKey>,
}

#[derive(Serialize)]
pub struct DbHealth {
    pub schema_version: i64,
    pub journal_mode: String,
    pub outbox_pending: i64,
}

impl Db {
    /// Opens (creating if needed) `media-svc.db` in `data_dir` and migrates it.
    pub fn open(data_dir: &Path) -> Result<Self, DbError> {
        create_private_dir(data_dir).map_err(DbError::Io)?;
        restrict_private_dir(data_dir);
        let secrets = SecretsKey::open(data_dir).map_err(DbError::Other)?;
        let mut conn = Connection::open(data_dir.join("media-svc.db"))?;
        init(&mut conn)?;
        protect_stored_secrets(&mut conn, &secrets)?;
        restrict_db_files(data_dir);
        Ok(Self { conn: Arc::new(Mutex::new(conn)), secrets: Arc::new(secrets) })
    }

    pub fn secrets(&self) -> SecretsKey {
        (*self.secrets).clone()
    }

    /// Startup helper for work that must finish before the listener binds.
    pub fn call_sync<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T, DbError> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut conn).map_err(DbError::from)
    }

    /// Runs `f` with the connection on the blocking pool.
    pub async fn call<T, F>(&self, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            // An interrupted transaction rolls back on drop, so a poisoned lock is safe to reuse.
            let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut conn).map_err(DbError::from)
        })
        .await
        .map_err(|e| DbError::Other(format!("database task failed: {e}")))?
    }

    pub async fn health(&self) -> Result<DbHealth, DbError> {
        self.call(|c| {
            Ok(DbHealth {
                schema_version: c.query_row("PRAGMA user_version", [], |r| r.get(0))?,
                journal_mode: c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?,
                outbox_pending: c.query_row(
                    "SELECT count(*) FROM sync_outbox WHERE status = 'pending'",
                    [],
                    |r| r.get(0),
                )?,
            })
        })
        .await
    }
}

/// The directory holds an AniList token, so keep other local users out.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn restrict_private_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

fn restrict_db_files(data_dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["media-svc.db", "media-svc.db-wal", "media-svc.db-shm", "proxy.key", "secrets.key"] {
            let path = data_dir.join(name);
            if path.exists() {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
    }
}

/// Rewrites plaintext credentials and checkpoints WAL so old copies leave the disk.
fn protect_stored_secrets(conn: &mut Connection, key: &SecretsKey) -> Result<(), DbError> {
    let done: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'secret_storage'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(DbError::from)?;
    let first_pass = done.as_deref() != Some("enc:v1");
    let tx = conn.transaction().map_err(DbError::from)?;
    seal_setting(&tx, key, "anilist_client_secret")?;
    seal_tokens(&tx, key)?;
    seal_totp(&tx, key)?;
    if first_pass {
        hash_sessions(&tx)?;
        tx.execute(
            "INSERT INTO app_settings (key, value) VALUES ('secret_storage', 'enc:v1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )
        .map_err(DbError::from)?;
    }
    tx.commit().map_err(DbError::from)?;
    if first_pass {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
            .map_err(DbError::from)?;
    }
    Ok(())
}

fn seal_setting(conn: &Connection, key: &SecretsKey, name: &str) -> Result<(), DbError> {
    let value: Option<String> = conn
        .query_row("SELECT value FROM app_settings WHERE key = ?1", [name], |r| r.get(0))
        .optional()
        .map_err(DbError::from)?;
    let Some(value) = value.filter(|value| !value.is_empty() && !secrets::is_sealed(value)) else {
        return Ok(());
    };
    let sealed = key.seal(&value).map_err(DbError::Other)?;
    conn.execute("UPDATE app_settings SET value = ?1 WHERE key = ?2", (&sealed, name))
        .map_err(DbError::from)?;
    Ok(())
}

fn seal_tokens(conn: &Connection, key: &SecretsKey) -> Result<(), DbError> {
    let mut stmt = conn
        .prepare("SELECT user_id, access_token FROM anilist_tokens")
        .map_err(DbError::from)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(DbError::from)?;
    let mut pending = Vec::new();
    for row in rows {
        let (user_id, token) = row.map_err(DbError::from)?;
        if !token.is_empty() && !secrets::is_sealed(&token) {
            pending.push((user_id, key.seal(&token).map_err(DbError::Other)?));
        }
    }
    drop(stmt);
    for (user_id, sealed) in pending {
        conn.execute(
            "UPDATE anilist_tokens SET access_token = ?1 WHERE user_id = ?2",
            (&sealed, user_id),
        )
        .map_err(DbError::from)?;
    }
    Ok(())
}

fn seal_totp(conn: &Connection, key: &SecretsKey) -> Result<(), DbError> {
    let mut stmt = conn
        .prepare("SELECT id, totp_secret, totp_pending FROM local_users")
        .map_err(DbError::from)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(DbError::from)?;
    let mut pending = Vec::new();
    for row in rows {
        let (id, secret, totp_pending) = row.map_err(DbError::from)?;
        let secret = seal_optional(key, secret)?;
        let totp_pending = seal_optional(key, totp_pending)?;
        if secret.is_some() || totp_pending.is_some() {
            pending.push((id, secret, totp_pending));
        }
    }
    drop(stmt);
    for (id, secret, totp_pending) in pending {
        if let Some(secret) = secret {
            conn.execute("UPDATE local_users SET totp_secret = ?1 WHERE id = ?2", (&secret, id))
                .map_err(DbError::from)?;
        }
        if let Some(totp_pending) = totp_pending {
            conn.execute("UPDATE local_users SET totp_pending = ?1 WHERE id = ?2", (&totp_pending, id))
                .map_err(DbError::from)?;
        }
    }
    Ok(())
}

fn seal_optional(key: &SecretsKey, value: Option<String>) -> Result<Option<String>, DbError> {
    match value {
        Some(value) if !value.is_empty() && !secrets::is_sealed(&value) => {
            Ok(Some(key.seal(&value).map_err(DbError::Other)?))
        }
        _ => Ok(None),
    }
}

fn hash_sessions(conn: &Connection) -> Result<(), DbError> {
    let mut stmt = conn.prepare("SELECT id FROM sessions").map_err(DbError::from)?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(DbError::from)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(DbError::from)?;
    drop(stmt);
    for id in ids {
        let hashed = secrets::session_hash(&id);
        conn.execute("UPDATE sessions SET id = ?1 WHERE id = ?2", (&hashed, &id))
            .map_err(DbError::from)?;
    }
    Ok(())
}

fn init(conn: &mut Connection) -> Result<(), DbError> {
    conn.busy_timeout(Duration::from_secs(5))?;
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    // In-memory databases (tests) report "memory".
    if mode != "wal" && mode != "memory" {
        return Err(DbError::Other(format!(
            "SQLite could not enable WAL (got '{mode}'); is data_dir on a network share?"
        )));
    }
    conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
    migrate(conn)
}

fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let latest = MIGRATIONS.len() as i64;
    if version > latest {
        return Err(DbError::Other(format!(
            "database schema v{version} is newer than this binary supports (v{latest})"
        )));
    }
    for (number, sql) in (1i64..).zip(MIGRATIONS).skip(version as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", number)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
pub fn test_conn() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    init(&mut conn).unwrap();
    conn
}

#[cfg(test)]
impl Db {
    pub fn open_in_memory_for_tests() -> Self {
        let mut conn = Connection::open_in_memory().unwrap();
        init(&mut conn).unwrap();
        Self { conn: Arc::new(Mutex::new(conn)), secrets: Arc::new(SecretsKey::for_tests()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_encrypts_plaintext_credentials() {
        let dir = std::env::temp_dir().join(format!("media-svc-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        {
            let mut conn = Connection::open(dir.join("media-svc.db")).unwrap();
            init(&mut conn).unwrap();
            conn.execute(
                "INSERT INTO app_settings (key, value) VALUES ('anilist_client_secret', 'plain-secret')",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&dir).unwrap();
        let stored = db
            .call_sync(|c| {
                c.query_row(
                    "SELECT value FROM app_settings WHERE key = 'anilist_client_secret'",
                    [],
                    |r| r.get::<_, String>(0),
                )
            })
            .unwrap();
        assert!(secrets::is_sealed(&stored));
        assert!(!stored.contains("plain-secret"));
        let key = db.secrets();
        assert_eq!(key.open_value(&stored).unwrap(), "plain-secret");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrations_are_idempotent_and_refuse_newer_schema() {
        let mut c = test_conn();
        migrate(&mut c).unwrap();
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        c.pragma_update(None, "user_version", 99).unwrap();
        assert!(migrate(&mut c).is_err());
    }

    #[test]
    fn migrates_legacy_sources_to_series_overrides() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute(
            "INSERT INTO provider_sources (anilist_id, provider, kind, value, updated_at)
             VALUES (9, 'direct', 'url', 'https://example.invalid/a.m3u8', 10)",
            [],
        )
        .unwrap();
        migrate(&mut c).unwrap();
        let (episode, mode, target): (i64, String, String) = c
            .query_row(
                "SELECT episode_num, mode, target_url FROM provider_overrides WHERE anilist_id = 9",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((episode, mode.as_str(), target.as_str()), (0, "hls", "https://example.invalid/a.m3u8"));
        let token_table: String = c
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'anilist_tokens'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(token_table, "anilist_tokens");
    }

    #[test]
    fn outbox_defaults_and_checks() {
        let c = test_conn();
        let insert = "INSERT INTO sync_outbox (user_id, anilist_id, kind, payload) VALUES (1, 1, 'progress', ?1)";
        c.execute(insert, ["{\"progress\":3}"]).unwrap();
        assert!(c.execute(insert, ["not json"]).is_err());
        let (status, attempts): (String, i64) = c
            .query_row("SELECT status, attempts FROM sync_outbox", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((status.as_str(), attempts), ("pending", 0));
    }
}
