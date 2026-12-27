use rusqlite::{params, Connection, OptionalExtension, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogEpisode {
    pub episode_num: i64,
    pub episode_embed_id: String,
}

pub fn get(
    c: &Connection,
    provider: &str,
    anilist_id: i64,
    episode_num: i64,
) -> Result<Option<String>> {
    c.query_row(
        "SELECT episode_embed_id FROM catalog_episodes
         WHERE provider = ?1 AND anilist_id = ?2 AND episode_num = ?3",
        params![provider, anilist_id, episode_num],
        |r| r.get(0),
    )
    .optional()
}

/// Replaces every cached episode for one title and provider.
pub fn replace_series(
    c: &mut Connection,
    provider: &str,
    anilist_id: i64,
    episodes: &[CatalogEpisode],
    fetched_at_ms: i64,
) -> Result<()> {
    let tx = c.transaction()?;
    tx.execute(
        "DELETE FROM catalog_episodes WHERE provider = ?1 AND anilist_id = ?2",
        params![provider, anilist_id],
    )?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO catalog_episodes
               (provider, anilist_id, episode_num, episode_embed_id, fetched_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for episode in episodes {
            stmt.execute(params![
                provider,
                anilist_id,
                episode.episode_num,
                episode.episode_embed_id,
                fetched_at_ms
            ])?;
        }
    }
    tx.commit()
}

pub fn clear_title(c: &Connection, anilist_id: i64) -> Result<()> {
    c.execute("DELETE FROM catalog_episodes WHERE anilist_id = ?1", [anilist_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_series_is_atomic_per_title() {
        let mut c = crate::db::test_conn();
        replace_series(
            &mut c,
            "primary",
            7,
            &[
                CatalogEpisode { episode_num: 1, episode_embed_id: "a".into() },
                CatalogEpisode { episode_num: 2, episode_embed_id: "b".into() },
            ],
            10,
        )
        .unwrap();
        assert_eq!(get(&c, "primary", 7, 2).unwrap().as_deref(), Some("b"));
        replace_series(
            &mut c,
            "primary",
            7,
            &[CatalogEpisode { episode_num: 1, episode_embed_id: "c".into() }],
            11,
        )
        .unwrap();
        assert_eq!(get(&c, "primary", 7, 1).unwrap().as_deref(), Some("c"));
        assert!(get(&c, "primary", 7, 2).unwrap().is_none());
    }
}
