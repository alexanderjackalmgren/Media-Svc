use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Result};
use serde::Serialize;

use super::{mappings, sources, watch::WatchState};
use crate::resolver::MediaRef;

#[derive(Clone, Serialize)]
pub struct LibraryEntry {
    pub anilist_id: i64,
    pub title_romaji: Option<String>,
    pub title_english: Option<String>,
    pub status: String,
    pub progress: i64,
    pub episodes: Option<i64>,
    pub next_airing_episode: Option<i64>,
    pub cover_url: Option<String>,
    pub site_url: Option<String>,
    pub updated_at: i64,
    pub media_status: Option<String>,
    pub average_score: Option<i64>,
    /// MyAnimeList ID from AniList `idMal`. Cached in `media_mappings`, not the library row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mal_id: Option<i64>,
}

#[derive(Serialize)]
pub struct LibraryItem {
    #[serde(flatten)]
    pub entry: LibraryEntry,
    pub watch_state: Option<WatchState>,
    pub sources: Vec<MediaRef>,
}

/// Swaps one user's cached list for `entries` atomically. Local tables are untouched.
pub fn replace(c: &mut Connection, user_id: i64, entries: &[LibraryEntry]) -> Result<()> {
    let tx = c.transaction()?;
    tx.execute("DELETE FROM library_entries WHERE user_id = ?1", [user_id])?;
    {
        // An entry can appear in several lists, hence OR REPLACE.
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO library_entries
             (user_id, anilist_id, title_romaji, title_english, status, progress, episodes,
              next_airing_episode, cover_url, site_url, updated_at, media_status, average_score)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;
        for e in entries {
            stmt.execute((
                user_id,
                e.anilist_id,
                &e.title_romaji,
                &e.title_english,
                &e.status,
                e.progress,
                e.episodes,
                e.next_airing_episode,
                &e.cover_url,
                &e.site_url,
                e.updated_at,
                &e.media_status,
                e.average_score,
            ))?;
            mappings::upsert_mal(&tx, e.anilist_id, e.mal_id)?;
        }
    }
    tx.execute(
        "INSERT INTO sync_meta (user_id, library_refreshed_at, library_source) VALUES (?1, unixepoch(), 'anilist')
         ON CONFLICT(user_id) DO UPDATE SET
           library_refreshed_at = excluded.library_refreshed_at,
           library_source = excluded.library_source",
        [user_id],
    )?;
    tx.commit()
}

pub fn refreshed_at(c: &Connection, user_id: i64) -> Result<Option<i64>> {
    c.query_row(
        "SELECT library_refreshed_at FROM sync_meta WHERE user_id = ?1",
        [user_id],
        |r| r.get(0),
    )
    .optional()
}

/// `anilist` after a successful list pull; anything else is local or demo cache.
pub fn source(c: &Connection, user_id: i64) -> Result<Option<String>> {
    c.query_row("SELECT library_source FROM sync_meta WHERE user_id = ?1", [user_id], |r| r.get(0))
        .optional()
}

/// Inserts or updates one cached list row and its MAL mapping without dropping the rest.
pub fn upsert(c: &Connection, user_id: i64, e: &LibraryEntry) -> Result<()> {
    c.execute(
        "INSERT INTO library_entries
         (user_id, anilist_id, title_romaji, title_english, status, progress, episodes,
          next_airing_episode, cover_url, site_url, updated_at, media_status, average_score)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(user_id, anilist_id) DO UPDATE SET
           title_romaji = excluded.title_romaji,
           title_english = excluded.title_english,
           status = excluded.status,
           progress = excluded.progress,
           episodes = excluded.episodes,
           next_airing_episode = excluded.next_airing_episode,
           cover_url = excluded.cover_url,
           site_url = excluded.site_url,
           updated_at = excluded.updated_at,
           media_status = excluded.media_status,
           average_score = excluded.average_score",
        (
            user_id,
            e.anilist_id,
            &e.title_romaji,
            &e.title_english,
            &e.status,
            e.progress,
            e.episodes,
            e.next_airing_episode,
            &e.cover_url,
            &e.site_url,
            e.updated_at,
            &e.media_status,
            e.average_score,
        ),
    )?;
    mappings::upsert_mal(c, e.anilist_id, e.mal_id)?;
    c.execute(
        "INSERT INTO sync_meta (user_id, library_refreshed_at, library_source) VALUES (?1, unixepoch(), 'anilist')
         ON CONFLICT(user_id) DO UPDATE SET library_source = excluded.library_source",
        [user_id],
    )?;
    Ok(())
}

pub fn get(c: &Connection, user_id: i64, anilist_id: i64) -> Result<Option<LibraryEntry>> {
    let mut stmt = c.prepare(
        "SELECT anilist_id, title_romaji, title_english, status, progress, episodes,
                next_airing_episode, cover_url, site_url, updated_at, media_status, average_score
         FROM library_entries WHERE user_id = ?1 AND anilist_id = ?2",
    )?;
    let entry = stmt
        .query_row((user_id, anilist_id), |r| {
            Ok(LibraryEntry {
                anilist_id: r.get(0)?,
                title_romaji: r.get(1)?,
                title_english: r.get(2)?,
                status: r.get(3)?,
                progress: r.get(4)?,
                episodes: r.get(5)?,
                next_airing_episode: r.get(6)?,
                cover_url: r.get(7)?,
                site_url: r.get(8)?,
                updated_at: r.get(9)?,
                media_status: r.get(10)?,
                average_score: r.get(11)?,
                mal_id: None,
            })
        })
        .optional()?;
    Ok(entry.map(|mut e| {
        e.mal_id = mappings::get(c, anilist_id).ok().flatten().and_then(|m| m.mal_id);
        e
    }))
}

/// Watching (and optionally planning) entries used by the airing schedule.
pub fn airing_sources(c: &Connection, user_id: i64, include_planning: bool) -> Result<Vec<LibraryEntry>> {
    let sql = if include_planning {
        "SELECT anilist_id, title_romaji, title_english, status, progress, episodes,
                next_airing_episode, cover_url, site_url, updated_at, media_status, average_score
         FROM library_entries
         WHERE user_id = ?1 AND status IN ('CURRENT', 'REPEATING', 'PLANNING')"
    } else {
        "SELECT anilist_id, title_romaji, title_english, status, progress, episodes,
                next_airing_episode, cover_url, site_url, updated_at, media_status, average_score
         FROM library_entries
         WHERE user_id = ?1 AND status IN ('CURRENT', 'REPEATING')"
    };
    let mut stmt = c.prepare(sql)?;
    let rows = stmt.query_map([user_id], |r| {
        Ok(LibraryEntry {
            anilist_id: r.get(0)?,
            title_romaji: r.get(1)?,
            title_english: r.get(2)?,
            status: r.get(3)?,
            progress: r.get(4)?,
            episodes: r.get(5)?,
            next_airing_episode: r.get(6)?,
            cover_url: r.get(7)?,
            site_url: r.get(8)?,
            updated_at: r.get(9)?,
            media_status: r.get(10)?,
            average_score: r.get(11)?,
            mal_id: None,
        })
    })?;
    rows.collect()
}

/// List statuses keyed by AniList ID, for overlaying discover results.
pub fn statuses(c: &Connection, user_id: i64) -> Result<HashMap<i64, String>> {
    let mut stmt = c.prepare("SELECT anilist_id, status FROM library_entries WHERE user_id = ?1")?;
    let rows = stmt.query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

pub fn contains(c: &Connection, user_id: i64, anilist_id: i64) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS (SELECT 1 FROM library_entries WHERE user_id = ?1 AND anilist_id = ?2)",
        (user_id, anilist_id),
        |r| r.get(0),
    )
}

/// All entries, most recently updated first.
pub fn list(c: &Connection, user_id: i64) -> Result<Vec<LibraryItem>> {
    let mut sources_by_id: HashMap<i64, Vec<MediaRef>> = HashMap::new();
    let mut stmt = c.prepare(
        "SELECT anilist_id, provider, kind, value FROM provider_sources ORDER BY updated_at DESC, provider",
    )?;
    for row in stmt.query_map([], |r| Ok((r.get(0)?, sources::from_row(r, 1)?)))? {
        let (id, source) = row?;
        sources_by_id.entry(id).or_default().push(source);
    }

    let mut stmt = c.prepare(
        "SELECT e.anilist_id, e.title_romaji, e.title_english, e.status, e.progress, e.episodes,
                e.next_airing_episode, e.cover_url, e.site_url, e.updated_at,
                w.episode, w.position_secs, w.duration_secs, w.updated_at,
                e.media_status, e.average_score
         FROM library_entries e
         LEFT JOIN watch_state w ON w.user_id = e.user_id AND w.anilist_id = e.anilist_id
         WHERE e.user_id = ?1
         ORDER BY e.updated_at DESC, e.anilist_id",
    )?;
    let rows = stmt.query_map([user_id], |r| {
        let anilist_id = r.get(0)?;
        let watch_state = match r.get(10)? {
            Some(episode) => Some(WatchState {
                episode,
                position_secs: r.get(11)?,
                duration_secs: r.get(12)?,
                updated_at: r.get(13)?,
            }),
            None => None,
        };
        Ok(LibraryItem {
            entry: LibraryEntry {
                anilist_id,
                title_romaji: r.get(1)?,
                title_english: r.get(2)?,
                status: r.get(3)?,
                progress: r.get(4)?,
                episodes: r.get(5)?,
                next_airing_episode: r.get(6)?,
                cover_url: r.get(7)?,
                site_url: r.get(8)?,
                updated_at: r.get(9)?,
                media_status: r.get(14)?,
                average_score: r.get(15)?,
                mal_id: None,
            },
            watch_state,
            sources: sources_by_id.remove(&anilist_id).unwrap_or_default(),
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::RefKind;

    fn entry(id: i64) -> LibraryEntry {
        LibraryEntry {
            anilist_id: id,
            title_romaji: Some(format!("T{id}")),
            title_english: None,
            status: "CURRENT".into(),
            progress: 1,
            episodes: None,
            next_airing_episode: None,
            cover_url: None,
            site_url: None,
            updated_at: id,
            media_status: Some("RELEASING".into()),
            average_score: Some(80),
            mal_id: Some(id + 100),
        }
    }

    #[test]
    fn refresh_keeps_local_data_and_dedupes() {
        let mut c = crate::db::test_conn();
        replace(&mut c, 1, &[entry(1), entry(2), entry(2)]).unwrap();
        c.execute(
            "INSERT INTO watch_state (user_id, anilist_id, episode, position_secs) VALUES (1, 1, 4, 61.5)",
            [],
        )
        .unwrap();
        let source = MediaRef { provider: "p".into(), kind: RefKind::Id, value: "x".into() };
        sources::put(&c, 1, &source).unwrap();

        replace(&mut c, 1, &[entry(1), entry(3)]).unwrap();
        let items = list(&c, 1).unwrap();
        assert_eq!(items.iter().map(|i| i.entry.anilist_id).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(items[1].watch_state.as_ref().unwrap().position_secs, 61.5);
        assert_eq!(items[1].sources, [source]);
        assert!(contains(&c, 1, 3).unwrap() && !contains(&c, 1, 2).unwrap());
        assert!(list(&c, 2).unwrap().is_empty());
        assert_eq!(mappings::get(&c, 1).unwrap().unwrap().mal_id, Some(101));
        // Dropped library rows keep their cached mapping.
        assert_eq!(mappings::get(&c, 2).unwrap().unwrap().mal_id, Some(102));
    }

    #[test]
    fn upsert_keeps_other_entries_and_mal_id() {
        let mut c = crate::db::test_conn();
        replace(&mut c, 1, &[entry(1)]).unwrap();
        let mut updated = entry(1);
        updated.status = "PLANNING".into();
        updated.mal_id = Some(55);
        upsert(&c, 1, &updated).unwrap();
        upsert(&c, 1, &entry(2)).unwrap();
        let items = list(&c, 1).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(get(&c, 1, 1).unwrap().unwrap().status, "PLANNING");
        assert_eq!(get(&c, 1, 1).unwrap().unwrap().mal_id, Some(55));
        assert_eq!(statuses(&c, 1).unwrap().get(&2).map(String::as_str), Some("CURRENT"));
        assert_eq!(source(&c, 1).unwrap().as_deref(), Some("anilist"));
    }
}
