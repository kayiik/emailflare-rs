-- Sequence steps need a concrete next-run time so the standalone scheduler can
-- replace Cloudflare Queues + cron without changing the public payload shape.

ALTER TABLE sequence_enrollments ADD COLUMN next_at TEXT;

CREATE INDEX IF NOT EXISTS idx_seq_enrollments_next ON sequence_enrollments(status, next_at);