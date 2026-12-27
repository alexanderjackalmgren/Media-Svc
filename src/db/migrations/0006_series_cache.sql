-- Cached AniList series detail payloads. Metadata only; library state is merged at read time.
CREATE TABLE series_cache (
    anilist_id  INTEGER PRIMARY KEY,
    payload     TEXT    NOT NULL CHECK (json_valid(payload)),
    fetched_at  INTEGER NOT NULL
);
