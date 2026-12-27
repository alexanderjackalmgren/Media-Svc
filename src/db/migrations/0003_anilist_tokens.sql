-- Store the AniList access token under the name the playback contract uses.
ALTER TABLE tokens RENAME TO anilist_tokens;

-- `local` covers seeded or manual cache rows. AniList refresh sets `anilist`.
ALTER TABLE sync_meta ADD COLUMN library_source TEXT NOT NULL DEFAULT 'local';
