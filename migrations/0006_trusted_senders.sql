-- Per-inbox sender declarations. A row grants no capability: it only changes
-- the `trust` label returned with mail from that sender. See
-- docs/TRUST-AND-LABELS.md.
CREATE TABLE IF NOT EXISTS trusted_senders (
  id                 TEXT PRIMARY KEY,
  inbox_id           TEXT NOT NULL REFERENCES inboxes(id) ON DELETE CASCADE,
  sender             TEXT NOT NULL,
  scope              TEXT NOT NULL DEFAULT 'address' CHECK (scope IN ('address', 'domain')),
  include_subdomains INTEGER NOT NULL DEFAULT 0,
  reason             TEXT,
  added_by           TEXT REFERENCES users(id) ON DELETE SET NULL,
  added_at           TEXT NOT NULL,
  UNIQUE (inbox_id, sender, scope)
);

CREATE INDEX IF NOT EXISTS idx_trusted_senders_inbox ON trusted_senders (inbox_id);
