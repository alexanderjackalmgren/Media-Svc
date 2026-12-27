-- Keep AniList sign-in state across a Media-Svc restart.
CREATE TABLE oauth_pending (
    state TEXT PRIMARY KEY,
    local_user_id INTEGER,
    issued_at INTEGER NOT NULL
);
