use rusqlite::{Connection, OptionalExtension, Result};

pub fn get(c: &Connection, anilist_id: i64) -> Result<Option<(String, i64)>> {
    c.query_row(
        "SELECT payload, fetched_at FROM series_cache WHERE anilist_id = ?1",
        [anilist_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub fn put(c: &Connection, anilist_id: i64, payload: &str) -> Result<()> {
    c.execute(
        "INSERT INTO series_cache (anilist_id, payload, fetched_at) VALUES (?1, ?2, unixepoch())
         ON CONFLICT(anilist_id) DO UPDATE SET payload = excluded.payload, fetched_at = excluded.fetched_at",
        (anilist_id, payload),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_series_payload() {
        let c = crate::db::test_conn();
        assert!(get(&c, 1).unwrap().is_none());
        put(&c, 1, r#"{"anilist_id":1}"#).unwrap();
        let (payload, fetched_at) = get(&c, 1).unwrap().unwrap();
        assert!(payload.contains("anilist_id"));
        assert!(fetched_at > 0);
    }
}
