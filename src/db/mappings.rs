use rusqlite::{params, Connection, OptionalExtension, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct MediaMapping {
    pub anilist_id: i64,
    pub mal_id: Option<i64>,
    pub provider_series_id: Option<String>,
    pub updated_at_ms: i64,
}

pub fn get(c: &Connection, anilist_id: i64) -> Result<Option<MediaMapping>> {
    c.query_row(
        "SELECT anilist_id, mal_id, provider_series_id, updated_at_ms
         FROM media_mappings WHERE anilist_id = ?1",
        [anilist_id],
        |r| {
            Ok(MediaMapping {
                anilist_id: r.get(0)?,
                mal_id: r.get(1)?,
                provider_series_id: r.get(2)?,
                updated_at_ms: r.get(3)?,
            })
        },
    )
    .optional()
}

/// Stores the latest AniList `idMal`. Leaves `provider_series_id` untouched.
pub fn upsert_mal(c: &Connection, anilist_id: i64, mal_id: Option<i64>) -> Result<()> {
    c.execute(
        "INSERT INTO media_mappings (anilist_id, mal_id, provider_series_id, updated_at_ms)
         VALUES (?1, ?2, NULL, ?3)
         ON CONFLICT(anilist_id) DO UPDATE SET
           mal_id = excluded.mal_id,
           updated_at_ms = excluded.updated_at_ms",
        params![anilist_id, mal_id, now_ms()],
    )?;
    Ok(())
}

pub fn put_series_id(c: &Connection, anilist_id: i64, provider_series_id: Option<&str>) -> Result<()> {
    c.execute(
        "INSERT INTO media_mappings (anilist_id, mal_id, provider_series_id, updated_at_ms)
         VALUES (?1, NULL, ?2, ?3)
         ON CONFLICT(anilist_id) DO UPDATE SET
           provider_series_id = excluded.provider_series_id,
           updated_at_ms = excluded.updated_at_ms",
        params![anilist_id, provider_series_id, now_ms()],
    )?;
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_keeps_series_id() {
        let c = crate::db::test_conn();
        upsert_mal(&c, 1, Some(21)).unwrap();
        put_series_id(&c, 1, Some("series-9")).unwrap();
        upsert_mal(&c, 1, Some(22)).unwrap();
        let row = get(&c, 1).unwrap().unwrap();
        assert_eq!(row.mal_id, Some(22));
        assert_eq!(row.provider_series_id.as_deref(), Some("series-9"));
    }
}
