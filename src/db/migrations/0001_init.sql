-- Single AniList account per install.
CREATE TABLE tokens (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    access_token TEXT    NOT NULL,
    expires_at   INTEGER NOT NULL,
    user_id      INTEGER NOT NULL,
    username     TEXT    NOT NULL,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch())
);

-- Cache of the remote list; replaced wholesale on refresh. The tables below
-- deliberately have no foreign key to it, so a refresh never drops local data.
CREATE TABLE library_entries (
    anilist_id          INTEGER PRIMARY KEY,
    title_romaji        TEXT,
    title_english       TEXT,
    status              TEXT    NOT NULL,
    progress            INTEGER NOT NULL,
    episodes            INTEGER,
    next_airing_episode INTEGER,
    cover_url           TEXT,
    site_url            TEXT,
    updated_at          INTEGER NOT NULL
);

CREATE TABLE sync_meta (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    library_refreshed_at INTEGER NOT NULL
);

CREATE TABLE provider_sources (
    anilist_id INTEGER NOT NULL,
    provider   TEXT    NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('url', 'id')),
    value      TEXT    NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (anilist_id, provider)
) WITHOUT ROWID;

CREATE TABLE watch_state (
    anilist_id    INTEGER PRIMARY KEY,
    episode       INTEGER NOT NULL CHECK (episode >= 0),
    position_secs REAL    NOT NULL DEFAULT 0 CHECK (position_secs >= 0),
    duration_secs REAL,
    updated_at    INTEGER NOT NULL DEFAULT (unixepoch())
);

-- Outbound AniList mutations waiting to be delivered.
CREATE TABLE sync_outbox (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    anilist_id      INTEGER NOT NULL,
    kind            TEXT    NOT NULL,
    payload         TEXT    NOT NULL CHECK (json_valid(payload)),
    status          TEXT    NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'dead')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL DEFAULT (unixepoch()),
    last_error      TEXT,
    created_at      INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX sync_outbox_due ON sync_outbox (status, next_attempt_at);
