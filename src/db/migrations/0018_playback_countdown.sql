-- Per-user playback countdown toggle. On by default so episode starts still wait.
ALTER TABLE local_users ADD COLUMN playback_countdown INTEGER NOT NULL DEFAULT 1 CHECK (playback_countdown IN (0, 1));
