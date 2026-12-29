-- Per-user play countdown shown before an episode starts. Default 5 seconds, maximum 59.
ALTER TABLE local_users ADD COLUMN countdown_secs INTEGER NOT NULL DEFAULT 5 CHECK (countdown_secs BETWEEN 1 AND 59);
