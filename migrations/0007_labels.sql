-- Thread labels: system classification plus owner workflow state.
-- `junk` is a place, not a blocked state. See docs/TRUST-AND-LABELS.md.
CREATE TABLE IF NOT EXISTS labels (
  id         TEXT PRIMARY KEY,
  thread_id  TEXT NOT NULL,
  label      TEXT NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE (thread_id, label)
);

CREATE INDEX IF NOT EXISTS idx_labels_label ON labels (label);
CREATE INDEX IF NOT EXISTS idx_labels_thread ON labels (thread_id);
