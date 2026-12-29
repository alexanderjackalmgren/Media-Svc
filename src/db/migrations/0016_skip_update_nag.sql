-- Per-user choice to hide the update banner while still allowing manual checks and installs.
ALTER TABLE local_users ADD COLUMN skip_update_nag INTEGER NOT NULL DEFAULT 0 CHECK (skip_update_nag IN (0, 1));
