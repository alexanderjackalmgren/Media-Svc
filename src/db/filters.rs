use rusqlite::{Connection, OptionalExtension, Result};

pub fn get(c: &Connection) -> Result<Option<(String, i64)>> {
    c.query_row("SELECT payload, fetched_at FROM discover_filters WHERE id = 1", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
}

pub fn put(c: &Connection, payload: &str) -> Result<()> {
    c.execute(
        "INSERT INTO discover_filters (id, payload, fetched_at) VALUES (1, ?1, unixepoch())
         ON CONFLICT(id) DO UPDATE SET payload = excluded.payload, fetched_at = excluded.fetched_at",
        [payload],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_replaces_filter_catalog() {
        let c = crate::db::test_conn();
        assert!(get(&c).unwrap().is_none());
        put(&c, r#"{"genres":["Action"],"tags":[]}"#).unwrap();
        let (payload, fetched_at) = get(&c).unwrap().unwrap();
        assert!(payload.contains("Action"));
        assert!(fetched_at > 0);
        put(&c, r#"{"genres":["Drama"],"tags":[]}"#).unwrap();
        assert!(get(&c).unwrap().unwrap().0.contains("Drama"));
    }
}
