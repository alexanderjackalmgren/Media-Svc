//! Return the local database to a first-run state.

use rusqlite::{Connection, Result};

const TABLES: &[&str] = &[
    "sessions",
    "notification_reads",
    "notification_cache",
    "airing_cache",
    "sync_outbox",
    "watch_state",
    "library_entries",
    "sync_meta",
    "anilist_tokens",
    "local_users",
    "provider_overrides",
    "provider_sources",
    "media_mappings",
    "catalog_episodes",
    "discover_filters",
    "series_cache",
    "app_settings",
];

/// Deletes accounts, tokens, caches, and saved settings. Schema and `secret_storage` stay.
pub fn factory_reset(c: &mut Connection) -> Result<()> {
    let tx = c.transaction()?;
    tx.execute_batch("PRAGMA foreign_keys = OFF;")?;
    for table in TABLES {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    let has_sequence: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence')",
        [],
        |r| r.get(0),
    )?;
    if has_sequence {
        tx.execute("DELETE FROM sqlite_sequence", [])?;
    }
    tx.execute(
        "INSERT INTO app_settings (key, value) VALUES ('secret_storage', 'enc:v1')",
        [],
    )?;
    tx.execute_batch("PRAGMA foreign_keys = ON;")?;
    tx.commit()?;
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_conn;
    use rusqlite::OptionalExtension;

    #[test]
    fn factory_reset_clears_accounts_and_settings() {
        let mut c = test_conn();
        c.execute(
            "INSERT INTO app_settings (key, value) VALUES ('onboarding_complete', '1'), ('instance_name', 'LivingRoom')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO local_users (username, password_hash, pin_set) VALUES ('Mel', 'hash', 1)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO sessions (id, user_id, expires_at) VALUES ('abc', 1, 99)",
            [],
        )
        .unwrap();
        factory_reset(&mut c).unwrap();
        let users: i64 = c.query_row("SELECT count(*) FROM local_users", [], |r| r.get(0)).unwrap();
        let sessions: i64 = c.query_row("SELECT count(*) FROM sessions", [], |r| r.get(0)).unwrap();
        let onboarding: Option<String> = c
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'onboarding_complete'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        let storage: String = c
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'secret_storage'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(users, 0);
        assert_eq!(sessions, 0);
        assert_eq!(onboarding, None);
        assert_eq!(storage, "enc:v1");
    }
}
