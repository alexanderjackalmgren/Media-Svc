-- Several AniList accounts can share one Media-Svc install. Browser sessions
-- pick the active account; library, watch state, and the sync queue are per user.

CREATE TABLE anilist_accounts (
    user_id      INTEGER PRIMARY KEY,
    access_token TEXT    NOT NULL,
    expires_at   INTEGER NOT NULL,
    username     TEXT    NOT NULL,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch())
);
INSERT INTO anilist_accounts (user_id, access_token, expires_at, username, created_at)
SELECT user_id, access_token, expires_at, username, created_at FROM anilist_tokens;
DROP TABLE anilist_tokens;
ALTER TABLE anilist_accounts RENAME TO anilist_tokens;

CREATE TABLE sessions (
    id         TEXT    PRIMARY KEY,
    user_id    INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE library_entries_new (
    user_id             INTEGER NOT NULL,
    anilist_id          INTEGER NOT NULL,
    title_romaji        TEXT,
    title_english       TEXT,
    status              TEXT    NOT NULL,
    progress            INTEGER NOT NULL,
    episodes            INTEGER,
    next_airing_episode INTEGER,
    cover_url           TEXT,
    site_url            TEXT,
    updated_at          INTEGER NOT NULL,
    PRIMARY KEY (user_id, anilist_id)
);
INSERT INTO library_entries_new (
    user_id, anilist_id, title_romaji, title_english, status, progress, episodes,
    next_airing_episode, cover_url, site_url, updated_at
)
SELECT COALESCE((SELECT user_id FROM anilist_tokens LIMIT 1), 0),
       anilist_id, title_romaji, title_english, status, progress, episodes,
       next_airing_episode, cover_url, site_url, updated_at
FROM library_entries;
DROP TABLE library_entries;
ALTER TABLE library_entries_new RENAME TO library_entries;

CREATE TABLE watch_state_new (
    user_id       INTEGER NOT NULL,
    anilist_id    INTEGER NOT NULL,
    episode       INTEGER NOT NULL CHECK (episode >= 0),
    position_secs REAL    NOT NULL DEFAULT 0 CHECK (position_secs >= 0),
    duration_secs REAL,
    updated_at    INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (user_id, anilist_id)
);
INSERT INTO watch_state_new (user_id, anilist_id, episode, position_secs, duration_secs, updated_at)
SELECT COALESCE((SELECT user_id FROM anilist_tokens LIMIT 1), 0),
       anilist_id, episode, position_secs, duration_secs, updated_at
FROM watch_state;
DROP TABLE watch_state;
ALTER TABLE watch_state_new RENAME TO watch_state;

CREATE TABLE sync_meta_new (
    user_id              INTEGER PRIMARY KEY,
    library_refreshed_at INTEGER NOT NULL,
    library_source       TEXT    NOT NULL DEFAULT 'local'
);
INSERT INTO sync_meta_new (user_id, library_refreshed_at, library_source)
SELECT COALESCE((SELECT user_id FROM anilist_tokens LIMIT 1), 0),
       library_refreshed_at,
       library_source
FROM sync_meta;
DROP TABLE sync_meta;
ALTER TABLE sync_meta_new RENAME TO sync_meta;

ALTER TABLE sync_outbox ADD COLUMN user_id INTEGER NOT NULL DEFAULT 0;
UPDATE sync_outbox
SET user_id = COALESCE((SELECT user_id FROM anilist_tokens LIMIT 1), 0)
WHERE user_id = 0;
CREATE INDEX sync_outbox_user ON sync_outbox (user_id, status, next_attempt_at);
