-- Agent access: an API key can authenticate as a user, a user can be barred
-- from interactive sign-in, and compose replies can be replayed safely.

-- NULL keeps today's send-only keys exactly as they were. A non-NULL value
-- turns the key into a principal: the Bearer token authenticates as that user
-- on every route that takes a session.
ALTER TABLE api_keys ADD COLUMN user_id TEXT REFERENCES users(id) ON DELETE CASCADE;

CREATE INDEX IF NOT EXISTS idx_api_keys_user ON api_keys(user_id);

-- Provisioned accounts (agents) keep a random, never-revealed password hash and
-- cannot sign in through the browser.
ALTER TABLE users ADD COLUMN login_disabled INTEGER NOT NULL DEFAULT 0;

-- Idempotent compose. `status = 0` is a reservation made before delivery, so a
-- concurrent retry is rejected instead of sending twice; the real status and
-- body replace it once the first request finishes.
CREATE TABLE IF NOT EXISTS compose_idempotency (
  user_id    TEXT NOT NULL,
  key        TEXT NOT NULL,
  status     INTEGER NOT NULL DEFAULT 0,
  body       TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  PRIMARY KEY (user_id, key)
);
