-- Episode embed IDs fetched from the optional catalog API. Never stores media.
CREATE TABLE catalog_episodes (
    provider          TEXT    NOT NULL,
    anilist_id        INTEGER NOT NULL,
    episode_num       INTEGER NOT NULL CHECK (episode_num >= 0),
    episode_embed_id  TEXT    NOT NULL,
    fetched_at_ms     INTEGER NOT NULL,
    PRIMARY KEY (provider, anilist_id, episode_num)
) WITHOUT ROWID;
