-- MCP credentials are never API keys. Only their digests are persisted.
CREATE TABLE mcp_connectors (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    domain_id TEXT NOT NULL REFERENCES domains(id) ON DELETE CASCADE,
    key_hash TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);

CREATE TABLE mcp_mailbox_tokens (
    id TEXT PRIMARY KEY,
    connector_id TEXT NOT NULL REFERENCES mcp_connectors(id) ON DELETE CASCADE,
    inbox_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    FOREIGN KEY (inbox_id, user_id) REFERENCES inbox_members(inbox_id, user_id) ON DELETE CASCADE,
    UNIQUE (connector_id, inbox_id, user_id)
);
CREATE INDEX mcp_tokens_member ON mcp_mailbox_tokens(inbox_id, user_id);

-- Use the same eligibility check for the admin picker, issuance and every call.
CREATE VIEW mcp_eligible_members AS
SELECT d.id AS domain_id, i.id AS inbox_id, i.email AS inbox, u.id AS user_id, u.email AS member
FROM inbox_members m
JOIN inboxes i ON i.id = m.inbox_id
JOIN users u ON u.id = m.user_id
JOIN domains d ON d.name = substr(i.email, instr(i.email, '@') + 1)
WHERE u.user_type = 'member' AND EXISTS (
    SELECT 1 FROM json_each(u.access_types) WHERE value = 'inbox'
);
