-- Poster pills need the AniList airing status and average score, not just list progress.
ALTER TABLE library_entries ADD COLUMN media_status TEXT;
ALTER TABLE library_entries ADD COLUMN average_score INTEGER;
