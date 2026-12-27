-- Profiles use the linked AniList name. A PIN is set after AniList connects.
ALTER TABLE local_users ADD COLUMN pin_set INTEGER NOT NULL DEFAULT 1 CHECK (pin_set IN (0, 1));

UPDATE local_users
SET username = (
    SELECT username FROM anilist_tokens WHERE anilist_tokens.user_id = local_users.anilist_user_id
)
WHERE anilist_user_id IS NOT NULL
  AND EXISTS (
    SELECT 1 FROM anilist_tokens WHERE anilist_tokens.user_id = local_users.anilist_user_id
  );
