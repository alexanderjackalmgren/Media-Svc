-- Local LAN accounts, first-run settings, and per-user playback preferences.
-- Existing AniList tokens stay keyed by AniList user id until a local user links them.
-- Old browser sessions pointed at AniList ids, so clear them.

CREATE TABLE app_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE local_users (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    username         TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash    TEXT    NOT NULL,
    avatar           TEXT,
    audio_lang       TEXT    NOT NULL DEFAULT 'sub' CHECK (audio_lang IN ('sub', 'dub')),
    hide_adult       INTEGER NOT NULL DEFAULT 1 CHECK (hide_adult IN (0, 1)),
    sync_threshold   REAL    NOT NULL DEFAULT 0.8 CHECK (sync_threshold > 0 AND sync_threshold <= 1),
    welcome_seen     INTEGER NOT NULL DEFAULT 0 CHECK (welcome_seen IN (0, 1)),
    anilist_user_id  INTEGER UNIQUE,
    created_at       INTEGER NOT NULL DEFAULT (unixepoch())
);

DELETE FROM sessions;
