use rusqlite::{params, Connection, OptionalExtension, Result};
use serde_json::json;

#[derive(Debug, Clone)]
pub struct Job {
    pub id: i64,
    pub user_id: i64,
    pub anilist_id: i64,
    pub kind: String,
    pub progress: Option<i64>,
    pub status: Option<String>,
    pub attempts: i64,
}

/// Queues a progress mutation, replacing any pending job for the same entry
/// with the highest progress seen so far.
pub fn enqueue_progress(c: &Connection, user_id: i64, anilist_id: i64, progress: i64) -> Result<()> {
    let existing: Option<(i64, String)> = c
        .query_row(
            "SELECT id, payload FROM sync_outbox
             WHERE user_id = ?1 AND anilist_id = ?2 AND kind = 'progress' AND status = 'pending'
             ORDER BY id DESC LIMIT 1",
            (user_id, anilist_id),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let progress = existing
        .as_ref()
        .and_then(|(_, payload)| serde_json::from_str::<serde_json::Value>(payload).ok())
        .and_then(|v| v["progress"].as_i64())
        .map_or(progress, |old| old.max(progress));
    let payload = json!({ "progress": progress }).to_string();
    if let Some((id, _)) = existing {
        c.execute(
            "UPDATE sync_outbox SET payload = ?2, next_attempt_at = unixepoch(), last_error = NULL WHERE id = ?1",
            params![id, payload],
        )?;
    } else {
        c.execute(
            "INSERT INTO sync_outbox (user_id, anilist_id, kind, payload) VALUES (?1, ?2, 'progress', ?3)",
            params![user_id, anilist_id, payload],
        )?;
    }
    Ok(())
}

/// Queues a list-entry mutation, replacing any pending job for the same media.
pub fn enqueue_list_entry(
    c: &Connection,
    user_id: i64,
    anilist_id: i64,
    status: &str,
    progress: Option<i64>,
) -> Result<()> {
    let payload = match progress {
        Some(progress) => json!({ "status": status, "progress": progress }).to_string(),
        None => json!({ "status": status }).to_string(),
    };
    let existing: Option<i64> = c
        .query_row(
            "SELECT id FROM sync_outbox
             WHERE user_id = ?1 AND anilist_id = ?2 AND kind = 'list_entry' AND status = 'pending'
             ORDER BY id DESC LIMIT 1",
            (user_id, anilist_id),
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        c.execute(
            "UPDATE sync_outbox SET payload = ?2, next_attempt_at = unixepoch(), last_error = NULL WHERE id = ?1",
            params![id, payload],
        )?;
    } else {
        c.execute(
            "INSERT INTO sync_outbox (user_id, anilist_id, kind, payload) VALUES (?1, ?2, 'list_entry', ?3)",
            params![user_id, anilist_id, payload],
        )?;
    }
    Ok(())
}

pub fn due(c: &Connection, limit: i64) -> Result<Vec<Job>> {
    let mut stmt = c.prepare(
        "SELECT id, user_id, anilist_id, kind, payload, attempts FROM sync_outbox
         WHERE status = 'pending' AND next_attempt_at <= unixepoch()
         ORDER BY next_attempt_at, id LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        let payload: String = r.get(4)?;
        let value = serde_json::from_str::<serde_json::Value>(&payload).ok();
        let progress = value.as_ref().and_then(|v| v["progress"].as_i64());
        let status = value.as_ref().and_then(|v| v["status"].as_str()).map(str::to_owned);
        Ok(Job {
            id: r.get(0)?,
            user_id: r.get(1)?,
            anilist_id: r.get(2)?,
            kind: r.get(3)?,
            progress,
            status,
            attempts: r.get(5)?,
        })
    })?;
    rows.collect()
}

pub fn complete(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM sync_outbox WHERE id = ?1", [id])?;
    Ok(())
}

pub fn retry(c: &Connection, id: i64, attempts: i64, delay_secs: i64, error: &str) -> Result<()> {
    c.execute(
        "UPDATE sync_outbox
         SET attempts = ?2, next_attempt_at = unixepoch() + ?3, last_error = ?4
         WHERE id = ?1",
        params![id, attempts, delay_secs, error],
    )?;
    Ok(())
}

pub fn bury(c: &Connection, id: i64, error: &str) -> Result<()> {
    c.execute(
        "UPDATE sync_outbox SET status = 'dead', last_error = ?2 WHERE id = ?1",
        params![id, error],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_and_complete() {
        let c = crate::db::test_conn();
        enqueue_progress(&c, 1, 7, 2).unwrap();
        enqueue_progress(&c, 1, 7, 4).unwrap();
        enqueue_progress(&c, 1, 7, 3).unwrap();
        enqueue_progress(&c, 2, 7, 1).unwrap();
        let jobs = due(&c, 10).unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].progress, Some(4));
        assert_eq!(jobs[0].kind, "progress");
        assert_eq!(jobs[0].user_id, 1);
        complete(&c, jobs[0].id).unwrap();
        complete(&c, jobs[1].id).unwrap();
        assert!(due(&c, 10).unwrap().is_empty());
    }

    #[test]
    fn list_entry_jobs_coalesce() {
        let c = crate::db::test_conn();
        enqueue_list_entry(&c, 1, 9, "PLANNING", None).unwrap();
        enqueue_list_entry(&c, 1, 9, "CURRENT", Some(2)).unwrap();
        let jobs = due(&c, 10).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].kind, "list_entry");
        assert_eq!(jobs[0].status.as_deref(), Some("CURRENT"));
        assert_eq!(jobs[0].progress, Some(2));
    }
}
