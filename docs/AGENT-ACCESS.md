# Agent access: a mailbox-owned API principal

Status: implemented (migration `0004`, `docs/API.md` § Agent access). Scope
agreed at the time: no draft/approval objects, no prompt-injection policy in
the mail service. The service is a mail account with an API; what the agent
does with a body is the harness's problem.

The harness-facing surface lives in [`agent/`](../agent/README.md): a typed
client, a skill with progressive references, and mechanical fixtures. A Code
Mode MCP server ([`mcp/`](../mcp/README.md)) is a thin wrapper over that client —
`search` and `execute`, not a second API.

Provisioning is one admin call (`POST /api/admin/users` with `createInbox`) or
three dashboard steps; [`AGENT-SETUP.md`](AGENT-SETUP.md) is the operator-facing
version.

## Earlier blockers (all resolved)

| # | Blocker | Resolution |
| --- | --- | --- |
| 1 | Inbox routes required a session cookie | `CurrentUser` accepts a user-bound `Authorization: Bearer` key |
| 2 | No "what is new since X" | `since` + `cursor` on `/api/inbox/threads`, `newSince` on counts |
| 3 | Replies were not idempotent | `Idempotency-Key` on `/api/inbox/compose` |

## Goal

An agent gets **its own user account and mailbox**, exactly like a human gets a
Gmail account, and can do five things over REST:

1. ask whether new mail arrived,
2. search a folder (inbox),
3. read a thread and its attachments,
4. send / reply,
5. mark read/unread, star, archive.

No new permission model. The agent is a normal `member` user with
`access_types = ["inbox"]`, a membership row in its inbox, and a token. Every
existing authorization rule (`inbox_members`, IDOR guards, `require_access`)
applies unchanged.

Non-goals, restated after the surface landed:

- **No content pipeline.** No attachment text extraction, OCR, full-text index
  or relevance ranking. `?search=` stays a `LIKE` filter over subject,
  counterparty and body: a mail-client filter, not a search product. An agent
  that needs attachment content downloads the bytes and uses its own file
  tooling, which it already has.
- **No judgement.** The service reports authentication tokens, a trust label
  and a junk label. It does not decide whether a message deserves trust, it
  enforces no policy on message content, and the skill and MCP server ship no
  policy of their own.
- **No approval objects, drafts or per-message signatures.**
- **No sender allowlist that blocks.** Declarations only change a label.
- **No per-user read state.**

Labels and a junk view exist; see [`TRUST-AND-LABELS.md`](TRUST-AND-LABELS.md).

## Design

**Agent = user. Token = API key bound to that user.**

- `api_keys.user_id` (nullable). `NULL` keeps today's send-only keys
  bit-for-bit. Non-null turns the key into a principal: the token authenticates
  as that user on every route that takes `CurrentUser`.
- The bound user has `login_disabled = 1` and a random, never-revealed password
  hash, so it cannot be used to sign in through the browser. It can still be a
  member of inboxes and is visible in **Team**.
- Least privilege falls out of existing rules: a member only sees inboxes in
  `inbox_members`, cannot reach admin routes, and `compose` already refuses a
  `from` that is not one of its inboxes (`src/routes/inbox.rs`, compose).
- `/v1/send` with a bound key gets the same `from` restriction as compose, so
  an agent token cannot send as an unrelated domain even with a global scope.
- Revocation is `DELETE /api/keys/{id}` (sets `active = 0`); no new mechanism.

## Schema — `migrations/0004_agent_access.sql`

```sql
ALTER TABLE api_keys ADD COLUMN user_id TEXT REFERENCES users(id) ON DELETE CASCADE;
CREATE INDEX IF NOT EXISTS idx_api_keys_user ON api_keys(user_id);

ALTER TABLE users ADD COLUMN login_disabled INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS compose_idempotency (
  user_id    TEXT NOT NULL,
  key        TEXT NOT NULL,
  status     INTEGER NOT NULL,
  body       TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (user_id, key)
);
```

Notes:
- `ADD COLUMN ... REFERENCES` is valid in SQLite with the implicit `NULL`
  default; no table rebuild and no change to existing rows.
- `thread_state` is global per thread, and `inbox_emails.is_read` is global.
  For a dedicated agent mailbox that is fine. Shared-inbox users see the
  agent's read/star/archive actions — same as any other member today. Per-user
  read state is explicitly out of scope.

## Auth extractor

`src/auth.rs`, `impl FromRequestParts<SharedState> for CurrentUser`:

1. Try `ef_session` exactly as today. On success set `source = Session`.
2. Otherwise, if `Authorization: Bearer …` is present: hash it with the same
   `sha256_hex`, load `api_keys` where `key_hash = ? AND active = 1 AND
   user_id IS NOT NULL`, load that user, update `last_used_at`, and build
   `CurrentUser` with `source = ApiKey(key_id)`.
3. A Bearer token with `user_id IS NULL` (a send-only key) stays invalid on
   these routes: `401`, so nothing changes for existing keys.

Add `source` to `CurrentUser` and a `require_session()` guard used by
`/api/auth/change-password`, `/api/auth/totp/*`, and `/api/auth/logout*`.
An agent token must not manage credentials.

Never log the header. The key is stored hashed today; keep it that way.

## Endpoints

### New: `POST /api/admin/users` (admin)

Create a user without an invite so an admin can provision an agent.

```json
{ "name": "Support Agent", "email": "agent@example.com",
  "userType": "member", "accessTypes": ["inbox"], "loginDisabled": true }
```

`201` with the user row (no password, no secret). Server stores a random
PBKDF2 hash. Errors: `409` email exists, `400` unknown access type.

Then, unchanged:

- `POST /api/inbox/inboxes/{id}/members` `{ "userId": "<id>" }`
- `POST /api/keys` `{ "name": "Agent token", "type": "live",
  "scope": "global", "userId": "<id>" }` → raw `eflive_…` returned once

`POST /api/keys` accepts `userId` for admins only. `GET /api/keys` gains
`user_id` and the bound user's email so tokens are attributable.

### Changed: `GET /api/inbox/threads?since=<ISO-8601>&limit=…`

- `since` is exclusive: only threads whose `last_message_at > since`.
- Response gains `"cursor"`: the maximum `last_message_at` in the page (or the
  request's `since` when empty). Callers pass it back verbatim.
- Without `since`, ordering stays `last_message_at DESC` and `page`/`limit`
  keep working. With `since`, results are ordered **oldest-first** so `cursor`
  walks forward through a backlog instead of jumping to the newest thread and
  skipping the ones behind it. (This is the one deviation from the first draft:
  newest-first + page cursor silently drops mail.)
- `GET /api/inbox/threads/counts?since=` additionally returns
  `"newSince"`, so "did anything arrive?" is one small request.
- Tie behaviour: timestamps are millisecond ISO strings. Threads sharing the
  exact cursor millisecond may be skipped by `>`; documented, and clients can
  overlap by a second when they care. Not worth a composite cursor for mail.

### Changed: `POST /api/inbox/compose` accepts `Idempotency-Key`

- Scope: `(user_id, key)`. Same header name as `/v1/send`.
- First call runs normally and stores `{status, body}` in
  `compose_idempotency`; replay returns the stored body with `"cached": true`.
- Concurrent duplicates hit the primary key; the loser reads the winner's row
  and returns it.
- `DELETE` of the stored row is not needed; prune rows older than 7 days in the
  scheduler alongside existing cleanup.

## Agent loop

```bash
# 1. anything new?
curl -H "Authorization: Bearer $TOKEN" \
  'http://127.0.0.1:8791/api/inbox/threads?since=2026-12-01T09:00:00.000Z&limit=50'
# -> { data: [...], cursor: "2026-12-01T09:58:12.114Z" }

# 2. read one
curl -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:8791/api/inbox/threads/$THREAD

# 3. reply (safe to retry)
curl -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -H "Idempotency-Key: reply-$THREAD-1" \
  -d '{"from":"agent@example.com","to":"alice@example.com",
       "subject":"Re: Invoice","text":"Attached.","inReplyTo":"<...>",
       "references":"<...>"}' \
  http://127.0.0.1:8791/api/inbox/compose
```

`GET /api/inbox/threads?inbox=<address>&search=` is the "search a folder" verb;
it already matches subject, counterparty, and body text.

## Tests

Extend `tests/e2e.py`:

1. Admin creates an agent user; `login_disabled` blocks password login (`401`).
2. Agent token lists only its inbox; another inbox returns an empty page, not
   `403` (no address probing).
3. Agent token cannot call `/api/admin/*`, `/api/keys` listing, or another
   user's thread.
4. Agent token cannot change password/TOTP (`require_session`).
5. `compose` as the agent succeeds; `from` outside its inboxes is rejected.
6. `/v1/send` with the bound key rejects a `from` outside its inboxes.
7. Idempotent compose: same header twice → one row in `sent_inbox_emails`,
   second response `cached: true`.
8. Revoked key → `401`.
9. `since`: create two threads, advance the cursor, assert only newer ones
   come back and `cursor` advances; `counts.newSince` agrees.
10. Existing session auth and send-only keys keep passing (regression).

Browser suite unchanged; `ui.js` still has to pass.

## Work breakdown

| PR | Contents | Size |
| --- | --- | --- |
| 1 | `0004` migration, `CurrentUser` bearer path + `require_session`, `POST /api/admin/users`, `userId` on key create, `from` restriction on `/v1/send` for bound keys | M |
| 2 | `since` + `cursor` on threads, `newSince` on counts | S |
| 3 | `Idempotency-Key` on compose + pruning | S |
| 4 | e2e coverage, `docs/API.md` section, optional `docs/openapi.yaml` for code-mode agents | S |

All four shipped. `tests/e2e.py` grew an "agent access" section (192 checks
total); the browser suite is unchanged and still passes.

PR 1 is the only blocker; 2 and 3 are independent and can land in any order.

## Acceptance criteria

- An agent token can run the loop above end to end with no session cookie and
  no admin rights, and sees only its mailbox.
- Replaying a compose request never creates a second outbound message.
- A polling call with `since` returns only threads with newer activity and a
  usable `cursor`.
- Existing keys, sessions, and the browser dashboard behave exactly as before.

## Open questions

- Real folders: labels cover workflow state (`needs-reply`, `processed`,
  `junk`), and `view` covers the inbox axes. Add nested folders only when an
  agent actually needs a second storage axis.
- Rate limiting per token: today only `/v1/send` is limited (100/min per key).
  Read polling has no limit; add a cheap per-token bucket only if a runaway
  agent becomes a real problem.
