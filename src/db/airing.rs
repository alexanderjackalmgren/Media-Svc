use rusqlite::{params, Connection, OptionalExtension, Result};

pub fn cache_get(
    c: &Connection,
    user_id: i64,
    include_planning: bool,
    past_hours: i64,
    ahead_days: i64,
) -> Result<Option<(String, i64)>> {
    c.query_row(
        "SELECT payload, fetched_at FROM airing_cache
         WHERE user_id = ?1 AND include_planning = ?2 AND past_hours = ?3 AND ahead_days = ?4",
        params![user_id, include_planning as i64, past_hours, ahead_days],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub fn cache_put(
    c: &Connection,
    user_id: i64,
    include_planning: bool,
    past_hours: i64,
    ahead_days: i64,
    payload: &str,
) -> Result<()> {
    c.execute(
        "INSERT INTO airing_cache (user_id, include_planning, past_hours, ahead_days, payload, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())
         ON CONFLICT(user_id, include_planning, past_hours, ahead_days) DO UPDATE SET
           payload = excluded.payload,
           fetched_at = excluded.fetched_at",
        params![user_id, include_planning as i64, past_hours, ahead_days, payload],
    )?;
    Ok(())
}

pub fn notification_cache_get(c: &Connection, user_id: i64) -> Result<Option<(String, i64)>> {
    c.query_row(
        "SELECT payload, fetched_at FROM notification_cache WHERE user_id = ?1",
        [user_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub fn notification_cache_put(c: &Connection, user_id: i64, payload: &str) -> Result<()> {
    c.execute(
        "INSERT INTO notification_cache (user_id, payload, fetched_at) VALUES (?1, ?2, unixepoch())
         ON CONFLICT(user_id) DO UPDATE SET payload = excluded.payload, fetched_at = excluded.fetched_at",
        params![user_id, payload],
    )?;
    Ok(())
}

pub fn read_ids(c: &Connection, user_id: i64) -> Result<Vec<i64>> {
    let mut stmt = c.prepare("SELECT notification_id FROM notification_reads WHERE user_id = ?1")?;
    let rows = stmt.query_map([user_id], |r| r.get(0))?;
    rows.collect()
}

pub fn mark_read(c: &mut Connection, user_id: i64, ids: &[i64], read_at_ms: i64) -> Result<()> {
    let tx = c.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO notification_reads (user_id, notification_id, read_at_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(user_id, notification_id) DO UPDATE SET read_at_ms = excluded.read_at_ms",
        )?;
        for id in ids {
            stmt.execute(params![user_id, id, read_at_ms])?;
        }
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_airing_payload_and_marks_notifications_read() {
        let mut c = crate::db::test_conn();
        assert!(cache_get(&c, 1, false, 24, 7).unwrap().is_none());
        cache_put(&c, 1, false, 24, 7, r#"[{"id":9}]"#).unwrap();
        let (payload, fetched_at) = cache_get(&c, 1, false, 24, 7).unwrap().unwrap();
        assert!(payload.contains("\"id\":9"));
        assert!(fetched_at > 0);
        notification_cache_put(&c, 1, r#"[{"id":4}]"#).unwrap();
        assert!(notification_cache_get(&c, 1).unwrap().unwrap().0.contains("\"id\":4"));
        mark_read(&mut c, 1, &[4, 5], 1_700_000_000_000).unwrap();
        let mut ids = read_ids(&c, 1).unwrap();
        ids.sort();
        assert_eq!(ids, vec![4, 5]);
    }
}
