use rusqlite::{Connection, OptionalExtension, Result};
use serde::Serialize;

use crate::secrets::SecretsKey;

#[derive(Clone)]
pub struct Token {
    pub access_token: String,
    pub expires_at: i64,
    pub user_id: i64,
    pub username: String,
}

#[allow(dead_code)]
#[derive(Clone, Serialize)]
pub struct AccountSummary {
    pub user_id: i64,
    pub username: String,
    pub expires_at: i64,
    pub expired: bool,
}

fn map_token(key: &SecretsKey, r: &rusqlite::Row<'_>) -> Result<Token> {
    let stored: String = r.get(0)?;
    Ok(Token {
        access_token: key
            .open_value(&stored)
            .map_err(rusqlite::Error::InvalidParameterName)?,
        expires_at: r.get(1)?,
        user_id: r.get(2)?,
        username: r.get(3)?,
    })
}

/// Token linked to a local user, including an expired token.
pub fn get_for_local(c: &Connection, local_user_id: i64, key: &SecretsKey) -> Result<Option<Token>> {
    c.query_row(
        "SELECT t.access_token, t.expires_at, t.user_id, t.username
         FROM local_users u
         JOIN anilist_tokens t ON t.user_id = u.anilist_user_id
         WHERE u.id = ?1",
        [local_user_id],
        |r| map_token(key, r),
    )
    .optional()
}

pub fn get_valid_for_local(c: &Connection, local_user_id: i64, key: &SecretsKey) -> Result<Option<Token>> {
    c.query_row(
        "SELECT t.access_token, t.expires_at, t.user_id, t.username
         FROM local_users u
         JOIN anilist_tokens t ON t.user_id = u.anilist_user_id
         WHERE u.id = ?1 AND t.expires_at > unixepoch()",
        [local_user_id],
        |r| map_token(key, r),
    )
    .optional()
}

/// Stored account, including an expired token. `user_id` is the AniList user id.
pub fn get(c: &Connection, user_id: i64, key: &SecretsKey) -> Result<Option<Token>> {
    c.query_row(
        "SELECT access_token, expires_at, user_id, username FROM anilist_tokens WHERE user_id = ?1",
        [user_id],
        |r| map_token(key, r),
    )
    .optional()
}

/// The stored token for `user_id`, unless it has expired.
#[allow(dead_code)]
pub fn get_valid(c: &Connection, user_id: i64, key: &SecretsKey) -> Result<Option<Token>> {
    c.query_row(
        "SELECT access_token, expires_at, user_id, username
         FROM anilist_tokens WHERE user_id = ?1 AND expires_at > unixepoch()",
        [user_id],
        |r| map_token(key, r),
    )
    .optional()
}

#[allow(dead_code)]
pub fn list(c: &Connection) -> Result<Vec<AccountSummary>> {
    let mut stmt = c.prepare(
        "SELECT user_id, username, expires_at, expires_at <= unixepoch()
         FROM anilist_tokens ORDER BY username COLLATE NOCASE, user_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(AccountSummary {
            user_id: r.get(0)?,
            username: r.get(1)?,
            expires_at: r.get(2)?,
            expired: r.get(3)?,
        })
    })?;
    rows.collect()
}

pub fn save(c: &Connection, t: &Token, key: &SecretsKey) -> Result<()> {
    let sealed = key
        .seal(&t.access_token)
        .map_err(rusqlite::Error::InvalidParameterName)?;
    c.execute(
        "INSERT INTO anilist_tokens (user_id, access_token, expires_at, username)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(user_id) DO UPDATE SET
           access_token = excluded.access_token,
           expires_at = excluded.expires_at,
           username = excluded.username",
        (&t.user_id, &sealed, t.expires_at, &t.username),
    )?;
    Ok(())
}

pub fn count(c: &Connection) -> Result<i64> {
    c.query_row("SELECT count(*) FROM anilist_tokens", [], |r| r.get(0))
}

/// Forgets a token AniList rejected, unless it was replaced in the meantime.
pub fn clear(c: &Connection, access_token: &str, key: &SecretsKey) -> Result<()> {
    let mut stmt = c.prepare("SELECT user_id, access_token FROM anilist_tokens")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut matched = Vec::new();
    for row in rows {
        let (user_id, stored) = row?;
        let opened = key
            .open_value(&stored)
            .map_err(rusqlite::Error::InvalidParameterName)?;
        if opened == access_token {
            matched.push(user_id);
        }
    }
    drop(stmt);
    for user_id in matched {
        c.execute("DELETE FROM anilist_tokens WHERE user_id = ?1", [user_id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_expire_clear_keeps_other_users() {
        let c = crate::db::test_conn();
        let key = crate::secrets::SecretsKey::for_tests();
        let mut first = Token { access_token: "a".into(), expires_at: i64::MAX, user_id: 1, username: "u".into() };
        let second = Token { access_token: "b".into(), expires_at: i64::MAX, user_id: 2, username: "v".into() };
        save(&c, &first, &key).unwrap();
        save(&c, &second, &key).unwrap();
        let stored: String = c
            .query_row("SELECT access_token FROM anilist_tokens WHERE user_id = 1", [], |r| r.get(0))
            .unwrap();
        assert!(crate::secrets::is_sealed(&stored));
        assert!(!stored.contains('a') || stored.starts_with("enc:v1:"));
        clear(&c, "older", &key).unwrap();
        assert_eq!(get_valid(&c, 1, &key).unwrap().unwrap().username, "u");
        first.expires_at = 1;
        save(&c, &first, &key).unwrap();
        assert!(get_valid(&c, 1, &key).unwrap().is_none());
        assert_eq!(get(&c, 1, &key).unwrap().unwrap().username, "u");
        assert_eq!(list(&c).unwrap().len(), 2);
        assert_eq!(get_valid(&c, 2, &key).unwrap().unwrap().username, "v");
    }
}
