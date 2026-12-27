-- Optional authenticator secret used only to recover a forgotten PIN.
ALTER TABLE local_users ADD COLUMN totp_secret TEXT;
ALTER TABLE local_users ADD COLUMN totp_pending TEXT;
