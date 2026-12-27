-- Cached AniList airing schedules and notification reads, per local user.
-- Media segments are never stored here.

CREATE TABLE airing_cache (
    user_id           INTEGER NOT NULL,
    include_planning  INTEGER NOT NULL,
    past_hours        INTEGER NOT NULL,
    ahead_days        INTEGER NOT NULL,
    payload           TEXT    NOT NULL,
    fetched_at        INTEGER NOT NULL,
    PRIMARY KEY (user_id, include_planning, past_hours, ahead_days)
);

CREATE TABLE notification_cache (
    user_id    INTEGER PRIMARY KEY,
    payload    TEXT    NOT NULL,
    fetched_at INTEGER NOT NULL
);

CREATE TABLE notification_reads (
    user_id          INTEGER NOT NULL,
    notification_id  INTEGER NOT NULL,
    read_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (user_id, notification_id)
);
