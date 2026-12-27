use rusqlite::{Connection, OptionalExtension, Result};

pub const REMEMBER_SECS: i64 = 30 * 24 * 60 * 60;
pub const SESSION_SECS: i64 = 12 * 60 * 60;

pub fn create(c: &Connection, id: &str, user_id: i64, ttl_secs: i64) -> Result<()> {
    let stored = crate::secrets::session_hash(id);
    c.execute("DELETE FROM sessions WHERE expires_at <= unixepoch()", [])?;
    c.execute(
        "INSERT INTO sessions (id, user_id, expires_at) VALUES (?1, ?2, unixepoch() + ?3)",
        (stored, user_id, ttl_secs),
    )?;
    Ok(())
}

pub fn user_id(c: &Connection, id: &str) -> Result<Option<i64>> {
    let stored = crate::secrets::session_hash(id);
    c.query_row(
        "SELECT user_id FROM sessions WHERE id = ?1 AND expires_at > unixepoch()",
        [stored],
        |r| r.get(0),
    )
    .optional()
}

pub fn delete(c: &Connection, id: &str) -> Result<()> {
    let stored = crate::secrets::session_hash(id);
    c.execute("DELETE FROM sessions WHERE id = ?1", [stored])?;
    Ok(())
}

#[allow(dead_code)]
pub fn delete_user(c: &Connection, user_id: i64) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_round_trip_and_expiry() {
        let c = crate::db::test_conn();
        create(&c, "abc", 7, 60).unwrap();
        let stored: String = c.query_row("SELECT id FROM sessions", [], |r| r.get(0)).unwrap();
        assert_ne!(stored, "abc");
        assert_eq!(user_id(&c, "abc").unwrap(), Some(7));
        delete(&c, "abc").unwrap();
        assert_eq!(user_id(&c, "abc").unwrap(), None);
        create(&c, "old", 7, -1).unwrap();
        assert_eq!(user_id(&c, "old").unwrap(), None);
    }
}
