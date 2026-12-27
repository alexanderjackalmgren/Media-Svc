use rusqlite::{params, Connection, OptionalExtension, Result};
use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct WatchState {
    pub episode: i64,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub updated_at: i64,
}

pub fn get(c: &Connection, user_id: i64, anilist_id: i64) -> Result<Option<WatchState>> {
    c.query_row(
        "SELECT episode, position_secs, duration_secs, updated_at
         FROM watch_state WHERE user_id = ?1 AND anilist_id = ?2",
        (user_id, anilist_id),
        |r| {
            Ok(WatchState {
                episode: r.get(0)?,
                position_secs: r.get(1)?,
                duration_secs: r.get(2)?,
                updated_at: r.get(3)?,
            })
        },
    )
    .optional()
}

pub fn put(
    c: &Connection,
    user_id: i64,
    anilist_id: i64,
    episode: i64,
    position_secs: f64,
    duration_secs: Option<f64>,
) -> Result<WatchState> {
    c.execute(
        "INSERT INTO watch_state (user_id, anilist_id, episode, position_secs, duration_secs, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())
         ON CONFLICT(user_id, anilist_id) DO UPDATE SET
           episode = excluded.episode,
           position_secs = excluded.position_secs,
           duration_secs = excluded.duration_secs,
           updated_at = excluded.updated_at",
        params![user_id, anilist_id, episode, position_secs, duration_secs],
    )?;
    get(c, user_id, anilist_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Raises cached AniList progress when a local episode completion is ahead of it.
pub fn bump_progress(c: &Connection, user_id: i64, anilist_id: i64, progress: i64) -> Result<()> {
    c.execute(
        "UPDATE library_entries SET progress = ?3
         WHERE user_id = ?1 AND anilist_id = ?2 AND progress < ?3",
        (user_id, anilist_id, progress),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_and_bump() {
        let mut c = crate::db::test_conn();
        crate::db::library::replace(
            &mut c,
            1,
            &[crate::db::library::LibraryEntry {
                anilist_id: 1,
                title_romaji: Some("T".into()),
                title_english: None,
                status: "CURRENT".into(),
                progress: 1,
                episodes: Some(12),
                next_airing_episode: None,
                cover_url: None,
                site_url: None,
                updated_at: 1,
                media_status: None,
                average_score: None,
                mal_id: None,
            }],
        )
        .unwrap();
        let first = put(&c, 1, 1, 2, 10.0, Some(100.0)).unwrap();
        assert_eq!(first.episode, 2);
        let second = put(&c, 1, 1, 2, 40.5, Some(100.0)).unwrap();
        assert_eq!(second.position_secs, 40.5);
        bump_progress(&c, 1, 1, 2).unwrap();
        let progress: i64 = c
            .query_row(
                "SELECT progress FROM library_entries WHERE user_id = 1 AND anilist_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(progress, 2);
        bump_progress(&c, 1, 1, 1).unwrap();
        let progress: i64 = c
            .query_row(
                "SELECT progress FROM library_entries WHERE user_id = 1 AND anilist_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(progress, 2);
        assert!(get(&c, 2, 1).unwrap().is_none());
    }
}
