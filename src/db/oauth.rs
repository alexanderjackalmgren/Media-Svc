//! Pending AniList OAuth `state` values: single use, short-lived, stored in SQLite.

use rusqlite::{params, Connection, OptionalExtension, Result};

use crate::anilist::oauth::random_hex;

const TTL_SECS: i64 = 600;
const MAX_PENDING: i64 = 64;

pub fn issue(c: &Connection, local_user_id: Option<i64>, now: i64) -> Result<String> {
    expire(c, now)?;
    let pending: i64 = c.query_row("SELECT count(*) FROM oauth_pending", [], |r| r.get(0))?;
    if pending >= MAX_PENDING {
        c.execute(
            "DELETE FROM oauth_pending WHERE state = (
                SELECT state FROM oauth_pending ORDER BY issued_at ASC, state ASC LIMIT 1
             )",
            [],
        )?;
    }
    let state = random_hex::<32>();
    c.execute(
        "INSERT INTO oauth_pending (state, local_user_id, issued_at) VALUES (?1, ?2, ?3)",
        params![state, local_user_id, now],
    )?;
    Ok(state)
}

/// Local user id once for each unexpired state. `None` inside means this sign-in is enrolling an account.
pub fn consume(c: &Connection, state: &str, now: i64) -> Result<Option<Option<i64>>> {
    expire(c, now)?;
    let found = c
        .query_row(
            "SELECT local_user_id FROM oauth_pending WHERE state = ?1",
            [state],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?;
    if found.is_some() {
        c.execute("DELETE FROM oauth_pending WHERE state = ?1", [state])?;
    }
    Ok(found)
}

pub fn clear(c: &Connection) -> Result<()> {
    c.execute("DELETE FROM oauth_pending", [])?;
    Ok(())
}

fn expire(c: &Connection, now: i64) -> Result<()> {
    c.execute("DELETE FROM oauth_pending WHERE issued_at < ?1", [now.saturating_sub(TTL_SECS)])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_conn;

    #[test]
    fn states_survive_until_consumed_once() {
        let c = test_conn();
        let first = issue(&c, Some(7), 1_000).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(consume(&c, &first, 1_010).unwrap(), Some(Some(7)));
        assert!(consume(&c, &first, 1_011).unwrap().is_none());
        let stale = issue(&c, None, 2_000).unwrap();
        assert!(consume(&c, &stale, 2_000 + TTL_SECS + 1).unwrap().is_none());
    }
}
