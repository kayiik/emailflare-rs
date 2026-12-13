-- SQLite cannot add a foreign key to an existing column in place. Copy
-- only live associations. No migration guesses ownership or drops mail.
CREATE TEMP TABLE old_members AS SELECT * FROM inbox_members;
DROP TABLE inbox_members;
CREATE TABLE inbox_members (
    inbox_id TEXT NOT NULL REFERENCES inboxes(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (inbox_id, user_id)
);
INSERT INTO inbox_members
    SELECT inbox_id, user_id FROM old_members
    WHERE user_id IN (SELECT id FROM users) AND inbox_id IN (SELECT id FROM inboxes);
DROP TABLE old_members;
CREATE INDEX idx_inbox_members_user ON inbox_members(user_id);
-- Replacing the table drops its trigger from 0009.
CREATE TRIGGER forget_member_notifications AFTER DELETE ON inbox_members BEGIN
    DELETE FROM inbox_notifications WHERE inbox_id=OLD.inbox_id AND user_id=OLD.user_id;
END;

CREATE TABLE new_push_subscriptions (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    endpoint TEXT NOT NULL UNIQUE,
    p256dh TEXT NOT NULL,
    auth TEXT NOT NULL,
    created_at TEXT NOT NULL
);
INSERT INTO new_push_subscriptions SELECT * FROM push_subscriptions WHERE user_id IN (SELECT id FROM users);
DROP TABLE push_subscriptions;
ALTER TABLE new_push_subscriptions RENAME TO push_subscriptions;
CREATE INDEX idx_push_subs_user_id ON push_subscriptions(user_id);

CREATE TABLE new_user_backup_codes (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash TEXT NOT NULL,
    used_at TEXT,
    created_at TEXT NOT NULL
);
INSERT INTO new_user_backup_codes SELECT * FROM user_backup_codes WHERE user_id IN (SELECT id FROM users);
DROP TABLE user_backup_codes;
ALTER TABLE new_user_backup_codes RENAME TO user_backup_codes;
CREATE INDEX idx_backup_codes_user ON user_backup_codes(user_id);

CREATE TABLE new_password_resets (
    token_hash TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
INSERT INTO new_password_resets SELECT * FROM password_resets WHERE user_id IN (SELECT id FROM users);
DROP TABLE password_resets;
ALTER TABLE new_password_resets RENAME TO password_resets;
CREATE INDEX idx_password_resets_user ON password_resets(user_id);

CREATE TABLE new_compose_idempotency (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    status INTEGER NOT NULL DEFAULT 0,
    body TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    PRIMARY KEY (user_id, key)
);
INSERT INTO new_compose_idempotency SELECT * FROM compose_idempotency WHERE user_id IN (SELECT id FROM users);
DROP TABLE compose_idempotency;
ALTER TABLE new_compose_idempotency RENAME TO compose_idempotency;

-- Bound keys already cascade from users (0004). Remove their domain
-- associations and cancel queued work while retaining delivery history.
DELETE FROM api_key_domains WHERE NOT EXISTS (SELECT 1 FROM api_keys WHERE id=api_key_id);
CREATE TRIGGER clear_deleted_key AFTER DELETE ON api_keys BEGIN
    DELETE FROM api_key_domains WHERE api_key_id=OLD.id;
    UPDATE scheduled_sends SET status='cancelled' WHERE api_key_id=OLD.id AND status='pending';
END;

DELETE FROM invites WHERE used=0 AND NOT EXISTS (SELECT 1 FROM users WHERE id=created_by);

-- Only mailboxes created with a new account have a known personal owner.
-- A matching address alone never proves ownership of a pre-existing inbox.
ALTER TABLE inboxes ADD COLUMN personal_owner_id TEXT REFERENCES users(id) ON DELETE SET NULL;
CREATE TRIGGER retire_account BEFORE DELETE ON users BEGIN
    DELETE FROM invites WHERE used=0 AND (created_by=OLD.id OR email=OLD.email COLLATE NOCASE);
    DELETE FROM inboxes
    WHERE personal_owner_id=OLD.id AND email=OLD.email
      AND NOT EXISTS (SELECT 1 FROM inbox_members WHERE inbox_id=inboxes.id AND user_id<>OLD.id)
      AND NOT EXISTS (SELECT 1 FROM inbox_notifications WHERE inbox_id=inboxes.id AND user_id<>OLD.id)
      AND NOT EXISTS (SELECT 1 FROM inbox_emails WHERE inbox_address=OLD.email)
      AND NOT EXISTS (SELECT 1 FROM sent_inbox_emails WHERE from_address=OLD.email)
      AND NOT EXISTS (SELECT 1 FROM people WHERE inbox_address=OLD.email)
      AND NOT EXISTS (SELECT 1 FROM trusted_senders WHERE inbox_id=inboxes.id)
      AND NOT EXISTS (SELECT 1 FROM sequence_enrollments WHERE from_address=OLD.email);
END;
