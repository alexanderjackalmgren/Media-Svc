use rusqlite::{params, Connection, OptionalExtension, Result};
use serde::Serialize;

#[derive(Clone, Serialize)]
pub struct LocalUser {
    pub id: i64,
    pub username: String,
    pub avatar: Option<String>,
    pub audio_lang: String,
    pub hide_adult: bool,
    pub tunnel_playback: bool,
    pub skip_update_nag: bool,
    pub countdown_secs: i64,
    pub playback_countdown: bool,
    pub next_episode_countdown: bool,
    pub sync_threshold: f64,
    pub welcome_seen: bool,
    pub anilist_user_id: Option<i64>,
    pub pin_set: bool,
    pub totp_bound: bool,
}

#[derive(Clone, Serialize)]
pub struct UserSummary {
    pub id: i64,
    pub username: String,
    pub avatar: Option<String>,
    pub pin_set: bool,
    pub totp_bound: bool,
    pub anilist_linked: bool,
}

fn map_user(r: &rusqlite::Row<'_>) -> Result<LocalUser> {
    Ok(LocalUser {
        id: r.get(0)?,
        username: r.get(1)?,
        avatar: r.get(2)?,
        audio_lang: r.get(3)?,
        hide_adult: r.get::<_, i64>(4)? != 0,
        tunnel_playback: r.get::<_, i64>(5)? != 0,
        skip_update_nag: r.get::<_, i64>(6)? != 0,
        countdown_secs: r.get(7)?,
        playback_countdown: r.get::<_, i64>(8)? != 0,
        next_episode_countdown: r.get::<_, i64>(9)? != 0,
        sync_threshold: r.get(10)?,
        welcome_seen: r.get::<_, i64>(11)? != 0,
        anilist_user_id: r.get(12)?,
        pin_set: r.get::<_, i64>(13)? != 0,
        totp_bound: r.get::<_, i64>(14)? != 0,
    })
}

const USER_COLS: &str = "id, username, avatar, audio_lang, hide_adult, tunnel_playback, skip_update_nag, countdown_secs, playback_countdown, next_episode_countdown, sync_threshold, welcome_seen, anilist_user_id, pin_set, (totp_secret IS NOT NULL AND totp_secret != '')";

pub fn list(c: &Connection) -> Result<Vec<UserSummary>> {
    let mut stmt = c.prepare(
        "SELECT u.id, COALESCE(t.username, u.username), u.avatar, u.pin_set,
                (u.totp_secret IS NOT NULL AND u.totp_secret != ''),
                t.user_id IS NOT NULL
         FROM local_users u
         LEFT JOIN anilist_tokens t ON t.user_id = u.anilist_user_id
         ORDER BY COALESCE(t.username, u.username) COLLATE NOCASE, u.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(UserSummary {
            id: r.get(0)?,
            username: r.get(1)?,
            avatar: r.get(2)?,
            pin_set: r.get::<_, i64>(3)? != 0,
            totp_bound: r.get::<_, i64>(4)? != 0,
            anilist_linked: r.get::<_, i64>(5)? != 0,
        })
    })?;
    rows.collect()
}

pub fn get(c: &Connection, id: i64) -> Result<Option<LocalUser>> {
    c.query_row(&format!("SELECT {USER_COLS} FROM local_users WHERE id = ?1"), [id], map_user)
        .optional()
}

pub fn password_hash(c: &Connection, id: i64) -> Result<Option<String>> {
    c.query_row("SELECT password_hash FROM local_users WHERE id = ?1", [id], |r| r.get(0))
        .optional()
}

pub fn create(c: &Connection, username: &str, password_hash: &str, avatar: Option<&str>) -> Result<LocalUser> {
    c.execute(
        "INSERT INTO local_users (username, password_hash, avatar, pin_set, tunnel_playback) VALUES (?1, ?2, ?3, ?4, 1)",
        params![username, password_hash, avatar, !password_hash.is_empty() as i64],
    )?;
    get(c, c.last_insert_rowid())?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

pub fn set_username(c: &Connection, id: i64, username: &str) -> Result<()> {
    c.execute("UPDATE local_users SET username = ?2 WHERE id = ?1", params![id, username])?;
    Ok(())
}

pub fn set_pin(c: &Connection, id: i64, password_hash: &str) -> Result<()> {
    c.execute(
        "UPDATE local_users SET password_hash = ?2, pin_set = 1 WHERE id = ?1",
        params![id, password_hash],
    )?;
    Ok(())
}

pub fn clear_pin(c: &Connection, id: i64) -> Result<()> {
    c.execute("UPDATE local_users SET password_hash = '', pin_set = 0 WHERE id = ?1", [id])?;
    Ok(())
}

pub fn totp_secret(c: &Connection, id: i64, key: &crate::secrets::SecretsKey) -> Result<Option<String>> {
    open_totp(c, id, "totp_secret", key)
}

pub fn totp_pending(c: &Connection, id: i64, key: &crate::secrets::SecretsKey) -> Result<Option<String>> {
    open_totp(c, id, "totp_pending", key)
}

fn open_totp(
    c: &Connection,
    id: i64,
    column: &str,
    key: &crate::secrets::SecretsKey,
) -> Result<Option<String>> {
    let sql = format!("SELECT {column} FROM local_users WHERE id = ?1");
    let stored = c
        .query_row(&sql, [id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten();
    match stored {
        Some(value) if !value.is_empty() => key
            .open_value(&value)
            .map(Some)
            .map_err(rusqlite::Error::InvalidParameterName),
        _ => Ok(None),
    }
}

pub fn set_totp_pending(c: &Connection, id: i64, secret: &str, key: &crate::secrets::SecretsKey) -> Result<()> {
    let sealed = key
        .seal(secret)
        .map_err(rusqlite::Error::InvalidParameterName)?;
    c.execute("UPDATE local_users SET totp_pending = ?2 WHERE id = ?1", params![id, sealed])?;
    Ok(())
}

pub fn clear_totp_pending(c: &Connection, id: i64) -> Result<()> {
    c.execute("UPDATE local_users SET totp_pending = NULL WHERE id = ?1", [id])?;
    Ok(())
}

pub fn bind_totp(c: &Connection, id: i64) -> Result<()> {
    c.execute(
        "UPDATE local_users SET totp_secret = totp_pending, totp_pending = NULL WHERE id = ?1 AND totp_pending IS NOT NULL",
        [id],
    )?;
    Ok(())
}

pub fn clear_totp(c: &Connection, id: i64) -> Result<()> {
    c.execute(
        "UPDATE local_users SET totp_secret = NULL, totp_pending = NULL WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

pub fn set_avatar(c: &Connection, id: i64, avatar: Option<&str>) -> Result<()> {
    c.execute("UPDATE local_users SET avatar = ?2 WHERE id = ?1", params![id, avatar])?;
    Ok(())
}

/// Local accounts whose stored avatar is not an AniList https image.
pub fn missing_anilist_avatars(c: &Connection) -> Result<Vec<i64>> {
    let mut stmt = c.prepare(
        "SELECT u.id
         FROM local_users u
         JOIN anilist_tokens t ON t.user_id = u.anilist_user_id
         WHERE u.avatar IS NULL OR u.avatar NOT LIKE 'https://%'
         ORDER BY u.id",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn update_prefs(
    c: &Connection,
    id: i64,
    audio_lang: Option<&str>,
    hide_adult: Option<bool>,
    tunnel_playback: Option<bool>,
    sync_threshold: Option<f64>,
    skip_update_nag: Option<bool>,
) -> Result<()> {
    if let Some(lang) = audio_lang {
        c.execute("UPDATE local_users SET audio_lang = ?2 WHERE id = ?1", params![id, lang])?;
    }
    if let Some(hide) = hide_adult {
        c.execute("UPDATE local_users SET hide_adult = ?2 WHERE id = ?1", params![id, hide as i64])?;
    }
    if let Some(tunnel) = tunnel_playback {
        c.execute("UPDATE local_users SET tunnel_playback = ?2 WHERE id = ?1", params![id, tunnel as i64])?;
    }
    if let Some(threshold) = sync_threshold {
        c.execute("UPDATE local_users SET sync_threshold = ?2 WHERE id = ?1", params![id, threshold])?;
    }
    if let Some(skip) = skip_update_nag {
        c.execute("UPDATE local_users SET skip_update_nag = ?2 WHERE id = ?1", params![id, skip as i64])?;
    }
    Ok(())
}

pub fn set_countdown_secs(c: &Connection, id: i64, secs: i64) -> Result<()> {
    c.execute("UPDATE local_users SET countdown_secs = ?2 WHERE id = ?1", params![id, secs])?;
    Ok(())
}

pub fn set_playback_countdown(c: &Connection, id: i64, enabled: bool) -> Result<()> {
    c.execute(
        "UPDATE local_users SET playback_countdown = ?2 WHERE id = ?1",
        params![id, enabled as i64],
    )?;
    Ok(())
}

pub fn set_next_episode_countdown(c: &Connection, id: i64, enabled: bool) -> Result<()> {
    c.execute(
        "UPDATE local_users SET next_episode_countdown = ?2 WHERE id = ?1",
        params![id, enabled as i64],
    )?;
    Ok(())
}

pub fn mark_welcomed(c: &Connection, id: i64) -> Result<()> {
    c.execute("UPDATE local_users SET welcome_seen = 1 WHERE id = ?1", [id])?;
    Ok(())
}

pub fn link_anilist(c: &Connection, local_id: i64, anilist_user_id: i64) -> Result<()> {
    c.execute(
        "UPDATE local_users SET anilist_user_id = ?2 WHERE id = ?1",
        params![local_id, anilist_user_id],
    )?;
    Ok(())
}

pub fn unlink_anilist(c: &Connection, anilist_user_id: i64) -> Result<()> {
    c.execute(
        "UPDATE local_users SET anilist_user_id = NULL WHERE anilist_user_id = ?1",
        [anilist_user_id],
    )?;
    Ok(())
}

pub fn local_for_anilist(c: &Connection, anilist_user_id: i64) -> Result<Option<i64>> {
    c.query_row(
        "SELECT id FROM local_users WHERE anilist_user_id = ?1",
        [anilist_user_id],
        |r| r.get(0),
    )
    .optional()
}

/// Moves cached list rows from an old owner id onto the local user.
pub fn rekey_library(c: &Connection, from_user_id: i64, to_user_id: i64) -> Result<()> {
    if from_user_id == to_user_id {
        return Ok(());
    }
    c.execute(
        "DELETE FROM library_entries WHERE user_id = ?1 AND anilist_id IN
         (SELECT anilist_id FROM library_entries WHERE user_id = ?2)",
        params![from_user_id, to_user_id],
    )?;
    c.execute(
        "UPDATE library_entries SET user_id = ?2 WHERE user_id = ?1",
        params![from_user_id, to_user_id],
    )?;
    c.execute(
        "DELETE FROM watch_state WHERE user_id = ?1 AND anilist_id IN
         (SELECT anilist_id FROM watch_state WHERE user_id = ?2)",
        params![from_user_id, to_user_id],
    )?;
    c.execute("UPDATE watch_state SET user_id = ?2 WHERE user_id = ?1", params![from_user_id, to_user_id])?;
    c.execute("UPDATE sync_outbox SET user_id = ?2 WHERE user_id = ?1", params![from_user_id, to_user_id])?;
    c.execute(
        "INSERT INTO sync_meta (user_id, library_refreshed_at, library_source)
         SELECT ?2, library_refreshed_at, library_source FROM sync_meta WHERE user_id = ?1
         ON CONFLICT(user_id) DO UPDATE SET
           library_refreshed_at = excluded.library_refreshed_at,
           library_source = excluded.library_source",
        params![from_user_id, to_user_id],
    )?;
    c.execute("DELETE FROM sync_meta WHERE user_id = ?1", [from_user_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_list_and_link() {
        let c = crate::db::test_conn();
        let user = create(&c, "Jack", "hash", Some("preset:teal")).unwrap();
        assert_eq!(user.audio_lang, "sub");
        assert!(user.hide_adult);
        assert!(user.tunnel_playback);
        assert!(!user.skip_update_nag);
        assert_eq!(user.countdown_secs, 5);
        assert!(user.playback_countdown);
        assert!(user.next_episode_countdown);
        assert!(user.pin_set);
        crate::db::tokens::save(
            &c,
            &crate::db::tokens::Token {
                access_token: "t".into(),
                expires_at: i64::MAX,
                user_id: 99,
                username: "Mel".into(),
            },
            &crate::secrets::SecretsKey::for_tests(),
        )
        .unwrap();
        link_anilist(&c, user.id, 99).unwrap();
        let listed = list(&c).unwrap();
        assert_eq!(listed[0].username, "Mel");
        assert!(listed[0].anilist_linked);
        c.execute("DELETE FROM anilist_tokens WHERE user_id = 99", []).unwrap();
        let listed = list(&c).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].username, "Jack");
        assert!(!listed[0].anilist_linked);
        assert_eq!(local_for_anilist(&c, 99).unwrap(), Some(user.id));
        update_prefs(&c, user.id, Some("dub"), Some(false), Some(true), Some(0.8), Some(true)).unwrap();
        set_countdown_secs(&c, user.id, 12).unwrap();
        set_playback_countdown(&c, user.id, false).unwrap();
        set_next_episode_countdown(&c, user.id, false).unwrap();
        let updated = get(&c, user.id).unwrap().unwrap();
        assert_eq!(updated.audio_lang, "dub");
        assert!(!updated.hide_adult);
        assert!(updated.tunnel_playback);
        assert!(updated.skip_update_nag);
        assert_eq!(updated.countdown_secs, 12);
        assert!(!updated.playback_countdown);
        assert!(!updated.next_episode_countdown);
    }
}
