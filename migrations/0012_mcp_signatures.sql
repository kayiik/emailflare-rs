-- Existing connectors retain their token credentials and tool schemas.
ALTER TABLE mcp_connectors ADD COLUMN auth_mode TEXT NOT NULL DEFAULT 'token'
    CHECK (auth_mode IN ('token', 'signed'));

CREATE TABLE mcp_signing_keys (
    id TEXT PRIMARY KEY,
    connector_id TEXT NOT NULL REFERENCES mcp_connectors(id) ON DELETE CASCADE,
    inbox_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL,
    public_key TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (inbox_id, user_id) REFERENCES inbox_members(inbox_id, user_id) ON DELETE CASCADE,
    UNIQUE (connector_id, public_key)
);
CREATE INDEX mcp_signing_keys_member ON mcp_signing_keys(inbox_id, user_id);

-- Persist reservations across restarts and serialize concurrent proof reuse.
CREATE TABLE mcp_signature_nonces (
    key_id TEXT NOT NULL REFERENCES mcp_signing_keys(id) ON DELETE CASCADE,
    nonce TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (key_id, nonce)
);
CREATE INDEX mcp_signature_nonces_expiry ON mcp_signature_nonces(expires_at);
