use rusqlite::{Connection, OptionalExtension, Result, Row};

use crate::resolver::{MediaRef, RefKind};

/// Reads `provider, kind, value` starting at column `first`.
pub fn from_row(r: &Row<'_>, first: usize) -> Result<MediaRef> {
    let kind: String = r.get(first + 1)?;
    Ok(MediaRef {
        provider: r.get(first)?,
        kind: if kind == "url" { RefKind::Url } else { RefKind::Id },
        value: r.get(first + 2)?,
    })
}

pub fn get(c: &Connection, anilist_id: i64, provider: &str) -> Result<Option<MediaRef>> {
    c.query_row(
        "SELECT provider, kind, value FROM provider_sources WHERE anilist_id = ?1 AND provider = ?2",
        (anilist_id, provider),
        |r| from_row(r, 0),
    )
    .optional()
}

pub fn put(c: &Connection, anilist_id: i64, m: &MediaRef) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO provider_sources (anilist_id, provider, kind, value) VALUES (?1, ?2, ?3, ?4)",
        (anilist_id, &m.provider, m.kind.as_str(), &m.value),
    )?;
    Ok(())
}

/// Sources for one entry, most recently updated first.
pub fn list_for(c: &Connection, anilist_id: i64) -> Result<Vec<MediaRef>> {
    let mut stmt = c.prepare(
        "SELECT provider, kind, value FROM provider_sources
         WHERE anilist_id = ?1 ORDER BY updated_at DESC, provider",
    )?;
    let rows = stmt.query_map([anilist_id], |r| from_row(r, 0))?;
    rows.collect()
}
