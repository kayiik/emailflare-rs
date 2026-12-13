CREATE TABLE inbox_notifications (
    inbox_id TEXT NOT NULL REFERENCES inboxes(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    mode TEXT NOT NULL DEFAULT 'off' CHECK (mode IN ('off','all','selected')),
    url TEXT,
    secret TEXT,
    PRIMARY KEY (inbox_id, user_id)
);
CREATE TABLE notification_senders (
    inbox_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    sender TEXT NOT NULL,
    PRIMARY KEY (inbox_id, user_id, sender),
    FOREIGN KEY (inbox_id, user_id) REFERENCES inbox_notifications ON DELETE CASCADE
);
CREATE TABLE notification_deliveries (
    id TEXT PRIMARY KEY,
    inbox_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    email_id TEXT REFERENCES inbox_emails(id) ON DELETE CASCADE, -- NULL for tests
    authenticated_sender TEXT,
    body TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','delivered','failed','cancelled')),
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt INTEGER NOT NULL DEFAULT 0,
    last_status INTEGER,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (inbox_id, user_id, email_id),
    FOREIGN KEY (inbox_id, user_id) REFERENCES inbox_notifications ON DELETE CASCADE
);
CREATE INDEX idx_notification_due ON notification_deliveries(next_attempt) WHERE status='pending';
CREATE INDEX idx_notification_history ON notification_deliveries(inbox_id, user_id, created_at DESC);

-- Removing access also forgets preferences and pending deliveries on re-invitation.
CREATE TRIGGER forget_member_notifications AFTER DELETE ON inbox_members BEGIN
    DELETE FROM inbox_notifications WHERE inbox_id=OLD.inbox_id AND user_id=OLD.user_id;
END;

-- Check access both on receipt and immediately before each delivery attempt.
CREATE VIEW active_notification_accounts AS
    SELECT n.* FROM inbox_notifications n JOIN users u ON u.id=n.user_id
    WHERE n.url IS NOT NULL AND (u.user_type='admin' OR (
        EXISTS (SELECT 1 FROM inbox_members m WHERE m.inbox_id=n.inbox_id AND m.user_id=n.user_id)
        AND EXISTS (SELECT 1 FROM json_each(u.access_types) WHERE value='inbox')
    ));
