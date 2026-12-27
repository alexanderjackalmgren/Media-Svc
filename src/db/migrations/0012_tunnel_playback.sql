-- Per-user opt-in to fetch embed players on the server and relay them through the HLS proxy.
ALTER TABLE local_users ADD COLUMN tunnel_playback INTEGER NOT NULL DEFAULT 0 CHECK (tunnel_playback IN (0, 1));
