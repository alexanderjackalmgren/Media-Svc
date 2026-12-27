use rusqlite::{params, Connection, OptionalExtension, Result};

use crate::resolver::{PlayMode, RefKind};

/// Series-wide overrides use this episode number.
pub const SERIES_EPISODE: i64 = 0;

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderOverride {
    pub anilist_id: i64,
    pub episode_num: i64,
    pub provider: String,
    pub mode: PlayMode,
    pub target: String,
    pub updated_at_ms: i64,
}

impl ProviderOverride {
    pub fn kind(&self) -> RefKind {
        if is_http_url(&self.target) { RefKind::Url } else { RefKind::Id }
    }
}

pub fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

pub fn put(c: &Connection, row: &ProviderOverride) -> Result<()> {
    c.execute(
        "INSERT INTO provider_overrides
           (anilist_id, episode_num, provider, mode, target_url, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(anilist_id, episode_num, provider) DO UPDATE SET
           mode = excluded.mode,
           target_url = excluded.target_url,
           updated_at_ms = excluded.updated_at_ms",
        params![
            row.anilist_id,
            row.episode_num,
            row.provider,
            row.mode.as_str(),
            row.target,
            row.updated_at_ms
        ],
    )?;
    Ok(())
}

/// Episode-specific override first, then the series-wide row.
pub fn get(
    c: &Connection,
    anilist_id: i64,
    episode_num: i64,
    provider: &str,
) -> Result<Option<ProviderOverride>> {
    if episode_num > SERIES_EPISODE {
        if let Some(row) = get_exact(c, anilist_id, episode_num, provider)? {
            return Ok(Some(row));
        }
    }
    get_exact(c, anilist_id, SERIES_EPISODE, provider)
}

/// Best override for playback: any episode match, then any series match.
pub fn find_for_play(c: &Connection, anilist_id: i64, episode_num: i64) -> Result<Option<ProviderOverride>> {
    if episode_num > SERIES_EPISODE {
        if let Some(row) = latest(c, anilist_id, episode_num)? {
            return Ok(Some(row));
        }
    }
    latest(c, anilist_id, SERIES_EPISODE)
}

fn get_exact(
    c: &Connection,
    anilist_id: i64,
    episode_num: i64,
    provider: &str,
) -> Result<Option<ProviderOverride>> {
    c.query_row(
        "SELECT anilist_id, episode_num, provider, mode, target_url, updated_at_ms
         FROM provider_overrides
         WHERE anilist_id = ?1 AND episode_num = ?2 AND provider = ?3",
        params![anilist_id, episode_num, provider],
        from_row,
    )
    .optional()
}

fn latest(c: &Connection, anilist_id: i64, episode_num: i64) -> Result<Option<ProviderOverride>> {
    c.query_row(
        "SELECT anilist_id, episode_num, provider, mode, target_url, updated_at_ms
         FROM provider_overrides
         WHERE anilist_id = ?1 AND episode_num = ?2
         ORDER BY updated_at_ms DESC, provider
         LIMIT 1",
        params![anilist_id, episode_num],
        from_row,
    )
    .optional()
}

fn from_row(r: &rusqlite::Row<'_>) -> Result<ProviderOverride> {
    let mode: String = r.get(3)?;
    Ok(ProviderOverride {
        anilist_id: r.get(0)?,
        episode_num: r.get(1)?,
        provider: r.get(2)?,
        mode: if mode == "embed" { PlayMode::Embed } else { PlayMode::Hls },
        target: r.get(4)?,
        updated_at_ms: r.get(5)?,
    })
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(episode_num: i64, target: &str, updated_at_ms: i64) -> ProviderOverride {
        ProviderOverride {
            anilist_id: 1,
            episode_num,
            provider: "p".into(),
            mode: PlayMode::Hls,
            target: target.into(),
            updated_at_ms,
        }
    }

    #[test]
    fn episode_override_beats_series() {
        let c = crate::db::test_conn();
        put(&c, &row(SERIES_EPISODE, "https://example.invalid/series.m3u8", 1)).unwrap();
        put(&c, &row(5, "https://example.invalid/ep5.m3u8", 2)).unwrap();
        assert_eq!(get(&c, 1, 5, "p").unwrap().unwrap().target, "https://example.invalid/ep5.m3u8");
        assert_eq!(get(&c, 1, 4, "p").unwrap().unwrap().target, "https://example.invalid/series.m3u8");
        assert_eq!(find_for_play(&c, 1, 5).unwrap().unwrap().episode_num, 5);
    }
}
