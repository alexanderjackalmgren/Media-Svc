-- Cached AniList -> provider identifiers. Survives library refreshes.
CREATE TABLE media_mappings (
    anilist_id          INTEGER PRIMARY KEY,
    mal_id              INTEGER,
    provider_series_id  TEXT,
    updated_at_ms       INTEGER NOT NULL
);

-- Manual playback overrides. episode_num = 0 means series-wide.
CREATE TABLE provider_overrides (
    anilist_id    INTEGER NOT NULL,
    episode_num   INTEGER NOT NULL DEFAULT 0 CHECK (episode_num >= 0),
    provider      TEXT    NOT NULL,
    mode          TEXT    NOT NULL CHECK (mode IN ('embed', 'hls')),
    target_url    TEXT    NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (anilist_id, episode_num, provider)
) WITHOUT ROWID;

-- Preserve existing v1 manual sources as series-wide overrides.
INSERT INTO provider_overrides (anilist_id, episode_num, provider, mode, target_url, updated_at_ms)
SELECT anilist_id,
       0,
       provider,
       CASE WHEN kind = 'url' THEN 'hls' ELSE 'embed' END,
       value,
       updated_at * 1000
FROM provider_sources;
