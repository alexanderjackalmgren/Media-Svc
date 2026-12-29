-- Separate next-episode countdown toggle. Copy the old combined playback countdown so existing off stays off.
ALTER TABLE local_users ADD COLUMN next_episode_countdown INTEGER NOT NULL DEFAULT 1 CHECK (next_episode_countdown IN (0, 1));
UPDATE local_users SET next_episode_countdown = playback_countdown;
