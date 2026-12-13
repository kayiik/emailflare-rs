-- One email can legitimately reach two hosted addresses with the same Message-ID.
-- SQLite requires a table rebuild to replace the original inline UNIQUE constraint.
CREATE TABLE inbox_emails_new (
    id TEXT PRIMARY KEY,
    person_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    inbox_address TEXT NOT NULL,
    subject TEXT NOT NULL,
    body_html TEXT,
    body_text TEXT,
    body_r2_key TEXT,
    message_id TEXT,
    in_reply_to TEXT,
    "references" TEXT,
    spf TEXT,
    dkim TEXT,
    dmarc TEXT,
    is_read INTEGER NOT NULL DEFAULT 0,
    received_at TEXT NOT NULL,
    spam_score REAL,
    UNIQUE (inbox_address, message_id)
);
INSERT INTO inbox_emails_new
    SELECT id, person_id, thread_id, inbox_address, subject, body_html, body_text,
           body_r2_key, message_id, in_reply_to, "references", spf, dkim, dmarc,
           is_read, received_at, spam_score FROM inbox_emails;
DROP TABLE inbox_emails;
ALTER TABLE inbox_emails_new RENAME TO inbox_emails;
CREATE INDEX idx_inbox_emails_person_id ON inbox_emails(person_id);
CREATE INDEX idx_inbox_emails_thread_id ON inbox_emails(thread_id);
CREATE INDEX idx_inbox_emails_inbox_addr ON inbox_emails(inbox_address);
CREATE INDEX idx_inbox_emails_received_at ON inbox_emails(received_at DESC);
