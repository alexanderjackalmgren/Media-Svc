-- Cached AniList genre and tag catalog. Metadata only; refreshed about once a day.
CREATE TABLE discover_filters (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    payload    TEXT    NOT NULL CHECK (json_valid(payload)),
    fetched_at INTEGER NOT NULL
);
