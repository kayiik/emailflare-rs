# API reference

Use the origin of your EmailFlare RS instance as the base URL. Local examples use `http://127.0.0.1:8788`.

## Conventions

**Session auth** — the dashboard and `/api/*` management routes use an
`ef_session` cookie (JWT HS256, 7-day expiry). Obtain it with `POST /api/setup`
or `POST /api/auth/login`.

**API-key auth** — `POST /v1/send` uses:

```
Authorization: Bearer eflive_…     # or eftest_…
```

Keys are shown once at creation. A `test` key never delivers mail; the rendered
message is stored and appears under `/api/test-emails`.

**Account-bound key auth** — a key created with `"userId"` is *bound* to that user and
authenticates as them on every route that otherwise needs a session:

```
Authorization: Bearer eflive_…     # same header, on /api/* too
```

The bound user is a normal `member` with `access_types: ["inbox"]`, so every
existing rule applies: it sees only inboxes it is a member of, cannot reach
admin routes, and cannot send from a mailbox it does not own (on both
`/api/inbox/compose` and `/v1/send`). Credential routes (`change-password`,
`totp/*`, `logout-all`) reject tokens with `403`; they need a real session.
A key with `userId: null` stays a send-only key and is rejected (`401`) on
session routes.

**Request budget** — a bound key may make `API_KEY_RPM` requests per minute
(default `600`, `0` disables). Over that, the request fails with `429`, a
`Retry-After: 60` header and
`{ "error": "API key request limit exceeded; retry in a minute" }`. The counter
is per key, not per user: a second key starts with a fresh budget. Dashboard
sessions are not on this budget.

**Errors** — every failure is JSON:

```json
{ "error": "human readable message" }
```

Common statuses: `400` validation, `401` missing/invalid credentials,
`403` insufficient permission or domain scope, `404` not found, `409`
conflict, `429` rate limited, `500` internal, `502` delivery failed for every
recipient.

**Pagination** — list endpoints that paginate accept `page` (default `1`) and
`limit` (default `50`, max `200`) and return:

```json
{ "data": [], "total": 0, "page": 1, "limit": 50, "pages": 0 }
```

**IDs** — opaque strings. Timestamps are ISO-8601 UTC strings. Several
management responses mirror the SQLite columns (`snake_case`); newer endpoints
use `camelCase` where noted.

## Endpoint index

| Method | Path | Auth |
| --- | --- | --- |
| GET | `/health` | public |
| GET | `/docs` | signed-in account |
| POST | `/mcp` | live member key or MCP connector |
| GET | `/api/setup/status` | public |
| GET | `/api/setup/readiness` | admin |
| POST | `/api/setup` | public (first run only) |
| POST | `/api/auth/login` | public |
| POST | `/api/auth/logout` | session |
| POST | `/api/auth/logout-all` | session |
| GET | `/api/auth/me` | session |
| POST | `/api/auth/change-password` | session |
| POST | `/api/auth/forgot-password` | public |
| POST | `/api/auth/reset-password` | public |
| GET | `/api/auth/totp/status` | session |
| POST | `/api/auth/totp/setup` | session |
| POST | `/api/auth/totp/enable` | session |
| POST | `/api/auth/totp/disable` | session |
| GET/POST | `/api/admin/invites` | admin |
| GET/POST | `/api/invites/{token}` | public |
| POST | `/api/invites/{token}/accept` | public |
| GET/POST | `/api/admin/users` | admin |
| PATCH/DELETE | `/api/admin/users/{id}` | admin |
| PATCH | `/api/admin/users/{id}/permissions` | admin |
| GET/POST | `/api/domains` | admin |
| GET | `/api/domains/catalog` | admin |
| GET | `/api/domains/health` | admin |
| POST | `/api/domains/preview` | admin |
| POST | `/api/domains/steps` | admin |
| GET/DELETE | `/api/domains/{id}` | admin |
| GET | `/api/domains/{id}/dns`, `/api/domains/{id}/records` | admin |
| POST | `/api/domains/{id}/verify` | admin |
| POST | `/api/domains/{id}/fix-records` | admin |
| POST | `/api/domains/{id}/enable-receiving` | admin |
| POST | `/api/domains/{id}/test-email` | admin |
| GET/POST | `/api/keys` | admin |
| DELETE | `/api/keys/{id}` | admin |
| GET/POST | `/api/mcp/connectors` | admin |
| DELETE | `/api/mcp/connectors/{id}` | admin |
| POST | `/api/mcp/connectors/{id}/tokens` | admin |
| DELETE | `/api/mcp/connectors/{id}/tokens/{token_id}` | admin |
| POST | `/api/mcp/connectors/{id}/signing-keys` | admin |
| DELETE | `/api/mcp/connectors/{id}/signing-keys/{key_id}` | admin |
| POST | `/v1/send` | API key |
| GET | `/api/logs`, `/api/logs/{id}` | api |
| GET | `/api/stats` | api |
| GET/POST | `/api/templates` | api |
| GET | `/api/templates/themes` | api |
| GET/PUT/DELETE | `/api/templates/{idOrSlug}` | api |
| POST | `/api/templates/{idOrSlug}/preview` | api |
| GET/POST | `/api/suppressions` | admin |
| GET | `/api/suppressions/export.csv` | admin |
| POST | `/api/suppressions/import` | admin |
| DELETE | `/api/suppressions/{id}` | admin |
| GET/POST | `/api/lists` | api |
| DELETE | `/api/lists/{id}` | api |
| GET/POST | `/api/inbox/inboxes` | admin |
| PUT/DELETE | `/api/inbox/inboxes/{id}` | admin |
| POST | `/api/inbox/inboxes/{id}/routing` | admin |
| GET/POST | `/api/inbox/inboxes/{id}/members` | admin |
| DELETE | `/api/inbox/inboxes/{id}/members/{userId}` | admin |
| GET/POST | `/api/inbox/inboxes/{id}/trusted-senders` | inbox |
| DELETE | `/api/inbox/inboxes/{id}/trusted-senders/{senderId}` | inbox |
| GET/PATCH/DELETE | `/api/inbox/inboxes/{id}/notifications` | personal |
| POST | `/api/inbox/inboxes/{id}/notifications/test` | personal |
| GET | `/api/inbox/inboxes/{id}/notifications/deliveries` | personal |
| POST | `/api/inbox/inboxes/{id}/notifications/deliveries/{delivery}/retry` | personal |
| GET | `/api/inbox/threads` | inbox |
| GET | `/api/inbox/threads/counts` | inbox |
| GET | `/api/inbox/threads/{id}` | inbox |
| GET | `/api/inbox/attachments/{id}` | inbox |
| POST | `/api/inbox/threads/{id}/mark-read` | inbox |
| POST | `/api/inbox/threads/{id}/mark-unread` | inbox |
| PATCH | `/api/inbox/threads/{id}/state` | inbox |
| GET/POST | `/api/inbox/threads/{id}/labels` | inbox |
| DELETE | `/api/inbox/threads/{id}/labels/{label}` | inbox |
| GET | `/api/inbox/people` | inbox |
| POST | `/api/inbox/people/import` | inbox |
| GET | `/api/inbox/people/{id}` | inbox |
| GET | `/api/inbox/people/{id}/thread` | inbox |
| POST | `/api/inbox/people/{id}/mark-read` | inbox |
| POST | `/api/inbox/compose` | inbox |
| GET/POST | `/api/inbox/templates` | inbox |
| PUT/DELETE | `/api/inbox/templates/{id}` | inbox |
| GET/POST | `/api/inbox/sequences` | inbox |
| PUT/DELETE | `/api/inbox/sequences/{id}` | inbox |
| POST | `/api/inbox/sequences/{id}/enroll` | inbox |
| DELETE | `/api/inbox/sequences/enrollments/{id}` | inbox |
| GET/POST | `/api/webhooks` | admin |
| DELETE | `/api/webhooks/{id}` | admin |
| GET | `/api/audit` | admin |
| GET | `/api/test-emails`, `/api/test-emails/{id}` | api |
| DELETE | `/api/test-emails`, `/api/test-emails/{id}` | api |
| POST | `/api/playground/send` | api |
| GET | `/api/cloudflare/status` | admin |
| GET/POST/DELETE | `/api/push/subscriptions` | session |
| GET | `/api/notifications/ws` | session (WebSocket) |
| POST | `/api/inbound` | public / `X-EmailFlare-Secret` |
| GET/POST | `/v1/unsubscribe` | public |
| GET | `/v1/t/o/{token}` | public |
| GET | `/v1/t/c/{token}` | public |

Permissions: `admin` users have every access type. `member` users carry an
`access_types` list (`inbox`, `api`, `tester`). Admin-only routes reject members
with `403`.

## System

### `GET /health`

```json
{ "ok": true, "service": "emailflare-rs" }
```

### `GET /api/setup/status`

```json
{ "initialized": false }
```

### `POST /api/setup`

First run only; creates the admin and sets the session cookie. Returns `201`.

```json
{ "name": "Admin", "email": "admin@example.com", "password": "password123" }
```

`409 already_initialized` if a user already exists. Password minimum is 8
characters. If `SETUP_TOKEN` is set, the body must also carry `setupToken`.

`GET /api/setup/readiness` (admin) → `{ items: [{ id, ok, detail }], ready }`
summarising what still needs configuring (session secret, Cloudflare token,
sending domain, mail driver).

## Authentication

### `POST /api/auth/login`

```json
{ "email": "admin@example.com", "password": "password123" }
```

Returns `{ "ok": true }` and sets `ef_session`. When TOTP is enabled, send the
6-digit code (or a backup code) in the `X-EmailFlare-OTP` header; otherwise the
response is `401 {"error":"totp_required"}`.

Login attempts are limited per IP per minute (`429` beyond the limit).

### `POST /api/auth/logout`

Clears the cookie.

### `POST /api/auth/logout-all`

Bumps the user's `token_version`, invalidating every existing session
(including the caller's) and clears the cookie.

### `GET /api/auth/me`

```json
{
  "id": "…",
  "name": "Admin",
  "email": "admin@example.com",
  "user_type": "admin",
  "access_types": ["inbox", "api", "tester"],
  "created_at": "2026-01-01T00:00:00Z"
}
```

### `POST /api/auth/change-password`

```json
{ "currentPassword": "old", "newPassword": "new-password" }
```

### `POST /api/auth/forgot-password`

```json
{ "email": "admin@example.com" }
```

The same `200` response covers known and unknown accounts and delivery failures.
Rate limits still apply. Reset links are never logged. With `MAIL_DRIVER=log`
the link is not delivered.

### `POST /api/auth/reset-password`

```json
{ "token": "…", "password": "new-password" }
```

Tokens are single-use and expire after 15 minutes.

### TOTP

- `GET /api/auth/totp/status` → `{ "enabled": false }`
- `POST /api/auth/totp/setup` → `{ "secret": "…", "otpauthUrl": "otpauth://…" }`
- `POST /api/auth/totp/enable` `{ "code": "123456" }` → `{ "ok": true, "backupCodes": ["…"] }`
- `POST /api/auth/totp/disable` `{ "code": "123456" }` → `{ "ok": true }`

Backup codes are single-use and stored hashed.

## Users and invites

- `POST /api/admin/users` provisions an account without an invite round trip.
  `{ "name", "email", "userType": "member", "accessTypes": ["inbox"],
  "loginDisabled": true, "createInbox": true }` → `201` with the user row plus
  `inboxId` and `inboxCreated`. The password is a random value that is never
  returned; with `loginDisabled` (the default) the account cannot sign in
  through the browser and exists for its API key. With `createInbox` the mailbox
  for that address is created or an empty mailbox is reused. The account
  becomes a member. An existing account, membership, mailbox settings or mail history returns `409`
  without creating a user. To grant access to existing mail, set
  `createInbox: false` and explicitly add the member after review.
  `inboxId` is `null` when mailbox creation is off. Unknown access types
  return `400`.
- `GET /api/admin/users` → array of
  `{ id, name, email, user_type, access_types, login_disabled, created_at }`
- `PATCH /api/admin/users/{id}` accepts `{ "name", "userType", "accessTypes" }`
- `PATCH /api/admin/users/{id}/permissions` accepts `{ "accessTypes": ["inbox", "api"] }`
  and updates only the permissions
- `DELETE /api/admin/users/{id}` revokes another account in one transaction.
  Bound keys, memberships, personal notifications, recovery credentials,
  push subscriptions and cached compose responses are removed. Pending
  sends tied to a deleted key and unused invites from or to the account are cancelled. Only empty personal mailboxes
  created with the account after migration 0010 are removed. Shared and
  pre-existing mailboxes, messages, attachments, contacts, delivery logs
  and audit records remain available to administrators. A retained inbox
  can still receive mail until its routing is disabled.

- `POST /api/admin/invites` `{ "email", "userType": "member", "accessTypes": ["inbox"] }`
  → `{ "token": "…", "inviteUrl": "…/invite?token=…", … }`
- `GET /api/invites/{token}` → `{ email, user_type, access_types }`
- `POST /api/invites/{token}` or `/api/invites/{token}/accept`
  `{ "name": "…", "password": "…" }` → `201`, creates the user and sets the
  session cookie. Used invites return `404`.

## Domains

- `POST /api/domains` `{ "name": "mail.example.com", "zoneName": "example.com" }`
  → `201 { id, name, verified, dns_status, created_at }`
- `GET /api/domains` → array of domain rows
- `GET /api/domains/catalog` → `{ zones, truncated, error }`. `zones` merges
  the Cloudflare account's zones with locally registered domains
  (`{ zoneName, registered, ... }`); `error` is set when Cloudflare is not
  configured or the call fails, and `truncated` marks a capped zone list.
- `GET /api/domains/{id}` → `{ domain, mailboxes, zoneSiblings, lastInboundAt }`
- `GET /api/domains/{id}/dns` (`/records` is an alias) → `{ records, sendingEnabled }` where each record
  is `{ type, name, content, priority?, status }` (`ok` or `missing`)
- `GET /api/domains/health` → `DomainHealth[]`:
  `{ id, sending, receiving, receivingTarget, mailboxes, checkedAt }`, with
  `sending` and `receiving` in `ready | pending | off | unknown`
- `POST /api/domains/preview` `{ name, zoneName? }` →
  `{ ok, facts, plan }`; `plan` holds `items` (`id`, `action`
  `add|keep|replace|skip|info`, `title`, `detail`), `warnings`,
  `receivingDefault`, and `blocked` (a message when the domain already exists)
- `POST /api/domains/steps` `{ name, zoneName?, step: "sending"|"dns"|"routing"|"save" }`
  runs one stage of the guided enable flow → `{ step, ok, ... }`
- `POST /api/domains/{id}/verify` → `{ verified: true }` or `400` when DNS is
  not verifiable. With `AUTO_VERIFY_DOMAINS=1` domains verify immediately.
- `POST /api/domains/{id}/fix-records` adds missing SPF/DKIM/DMARC records
- `POST /api/domains/{id}/enable-receiving` turns on Email Routing and the
  catch-all rule for the domain
- `POST /api/domains/{id}/test-email` `{ to? }` sends a probe through the domain
- `DELETE /api/domains/{id}` → `{ ok, deleted, cleaned }`; `cleaned` lists the
  Cloudflare-side pieces that were removed

## API keys

- `POST /api/keys`

```json
{ "name": "Production", "type": "live", "scope": "global" }
```

`type` is `live` or `test`. `scope` is `global`, `domain`, or `multi`; for the
latter two pass `domainIds` (array of domain ids). Response includes the raw
`key` exactly once, plus the key row.

`userId` (optional) binds the key to a user: the token then authenticates as
that user on `/api/*` as well as `/v1/send`. See **Account-bound key auth** above.

- `GET /api/keys` → key metadata (prefix, scope, type, active, send_count,
  `user_id`, and the bound account's `user_email`, …)
- `DELETE /api/keys/{id}` → revokes (sets inactive)

## Sending

### `POST /v1/send`

Headers: `Authorization: Bearer <key>`, optional `Idempotency-Key: <value>`.

```json
{
  "from": "hello@mail.example.com",
  "fromName": "Example",
  "to": "customer@example.com",
  "replyTo": "support@mail.example.com",
  "subject": "Welcome",
  "html": "<p>Hello</p>",
  "text": "Hello",
  "templateSlug": "welcome",
  "variables": { "name": "Casey", "actionUrl": "https://example.com" },
  "listId": "…",
  "track": true,
  "sendAt": "2026-12-01T09:00:00Z"
}
```

| Field | Notes |
| --- | --- |
| `from` | Must belong to a registered domain (or subdomain) |
| `to` | String or array of strings; each recipient is sent separately |
| `subject` | Required unless supplied by a template |
| `html` / `text` | At least one is required unless a template is used |
| `templateId` / `templateSlug` | Renders the template and applies `variables` |
| `variables` | Values substituted into `{{name}}` placeholders |
| `replyTo` | Optional Reply-To |
| `track` | Inject open pixel and rewrite links for click tracking |
| `listId` | Adds `List-Unsubscribe` headers with a signed token |
| `listUnsubscribe` | Overrides the unsubscribe URL |
| `listUnsubscribePost` | Adds `List-Unsubscribe-Post: List-Unsubscribe=One-Click` |
| `sendAt` | RFC-3339; future sends are queued (returns `202`) |

Success (`200`):

```json
{
  "results": [
    { "to": "customer@example.com", "cfId": "…" }
  ]
}
```

Scheduled (`202`):

```json
{ "scheduled": true, "id": "…", "sendAt": "…" }
```

Idempotent replay (`200`):

```json
{ "cached": true, "results": [ { "to": "…", "cfId": "…" } ] }
```

Per-recipient failures appear as `{ "to": "…", "error": "Suppressed: manual" }`.
If every recipient fails, the HTTP status is `502`; partial success is `200`.

Test keys do not deliver. Their rendered output is available from
`GET /api/test-emails`.

Rate limit: 100 requests per minute per API key (`429`).

## Logs, stats, and the test mailbox

`GET /api/logs` supports `page`, `limit`, `status`, `domainId`, `templateId`,
`apiKeyId`, `isTest=1|0`, `from`, `to`, and `search`. Response is the standard
paginated envelope; rows include `to_address`, `from_address`, `subject`,
`status`, `cf_message_id`, `error`, `sent_at`, and body columns.

`GET /api/logs/{id}` returns one row.

`GET /api/stats?range=1d|7d|30d`:

```json
{
  "range": "7d",
  "totalDomains": 1, "verifiedDomains": 1,
  "totalTemplates": 12, "totalKeys": 1,
  "totalEmails": 42, "sentToday": 3, "failedToday": 0,
  "cfDailyLimit": 1000,
  "domainBreakdown": [ { "name": "mail.example.com", "verified": true, "sent": 42, "failed": 0 } ],
  "daily": [ { "date": "2026-11-29", "sent": 3, "failed": 0 } ]
}
```

`GET /api/test-emails` lists captured test sends, paginated
(`page`, `limit`, `search`) as `{ data, total, page, limit, pages }`;
`GET /api/test-emails/{id}` includes `html_body`/`text_body`. `DELETE` removes
one or all.

## Templates

- `GET /api/templates` → array (seeded system templates plus yours); every row
  includes `variables`, the `{{name}}` placeholders found in subject and body
- `GET /api/templates/themes` → available layout themes
- `POST /api/templates`

```json
{
  "name": "Welcome",
  "slug": "welcome",
  "subject": "Welcome {{name}}",
  "htmlBody": "<p>Hi {{name}}</p>",
  "textBody": "Hi {{name}}",
  "domainId": null
}
```

- `GET /api/templates/{idOrSlug}` → template with `variables: string[]`
- `PUT /api/templates/{idOrSlug}` — same body as create (system templates are read-only)
- `DELETE /api/templates/{idOrSlug}` — system templates are protected
- `POST /api/templates/{idOrSlug}/preview` `{ "variables": { "name": "Casey" } }`
  → rendered subject/html/text

Slugs are lowercase letters, digits, and dashes. Omit `slug` on create and one
is derived from the name, made unique with a numeric suffix; updates keep the
existing slug unless you send a new one.

System templates carry a `layout`; their HTML is generated by the built-in
layout for that slug (the plain-HTML equivalent of upstream's React Email
components). Custom templates have no layout and render `htmlBody` with the
supplied variables.

## Suppressions and lists

- `GET /api/suppressions?search=&listId=` → paginated rows
  (`email`, `reason`, `list_id`, `created_at`)
- `POST /api/suppressions` `{ "email", "reason": "manual", "listId": null }`
  → `201 { ok: true, email }`
- `POST /api/suppressions/import` `{ "emails": ["a@…"], "reason": "manual" }`
  → `{ "imported": 2 }`
- `GET /api/suppressions/export.csv` → CSV download
- `DELETE /api/suppressions/{id}`

Suppression reasons include `manual`, `unsubscribed`, `hard_bounce`,
`soft_bounce`, and `complaint`. Suppressed recipients are refused at send time.

- `GET /api/lists` → array
- `POST /api/lists` `{ "name", "slug", "description", "domainId" }` → `201 { id }`
- `DELETE /api/lists/{id}` also removes suppressions scoped to that list

## Inbox

### Inboxes

- `GET /api/inbox/inboxes` → array (`id`, `email`, `display_name`, `mode`,
  `routing_configured`, `routing_error`, …)
- `POST /api/inbox/inboxes` `{ "email", "displayName", "mode": "thread" }`
  → `201`; duplicate email returns `409`
- `PUT /api/inbox/inboxes/{id}` — same fields
- `DELETE /api/inbox/inboxes/{id}`
- `POST /api/inbox/inboxes/{id}/routing` → `{ configured, error }`; checks
  whether Cloudflare credentials are present
- `GET/POST /api/inbox/inboxes/{id}/members` with `{ "userId": "…" }`
- `DELETE /api/inbox/inboxes/{id}/members/{userId}`
- `GET/POST /api/inbox/inboxes/{id}/trusted-senders` — per-inbox sender
  declarations, managed by any member of the inbox. Body:
  `{ "sender": "alex@partner.example" | "partner.example", "scope": "address" | "domain",
  "includeSubdomains": false, "reason": "vendor" }`. `scope` is inferred from
  the sender when omitted. A declaration grants no capability; it only changes
  the `trust` label returned with mail from that sender.
- `DELETE /api/inbox/inboxes/{id}/trusted-senders/{senderId}`

### Threads

`GET /api/inbox/threads` supports `view=inbox|unread|starred|archived|junk`,
`label=<slug>`, `inbox=<address>`, `search=`, `page`, `limit`, and `since`.

`junk` is a place, not a blocked state. Threads carrying the `junk` label are
hidden from the normal views (including `starred`, `unread` and `since` polls),
and `view=junk` lists them. `label=<slug>` filters on any label and can be
combined with a view; an explicit `label=junk` reaches junk from any view.

`since` is an exclusive lower bound on thread activity (RFC 3339). Only threads
with `last_message_at > since` are returned, oldest first, so the response's
`cursor` walks forward through a backlog:

```json
{ "data": [], "total": 0, "page": 1, "limit": 50, "pages": 0,
  "cursor": "2026-12-01T09:58:12.114Z", "hasMore": false }
```

Pass `cursor` back as `since` on the next poll. Without `since` the ordering is
newest-first and `cursor` is the newest activity in the page. Timestamps are
millisecond ISO strings; a client that cannot tolerate same-millisecond ties can
overlap by a second.

Rows include `id`, `subject`,
`counterparty_email`, `counterparty_name`, `inbox_address`, `latest_snippet`,
`last_message_at`, `unread_count`, `total_count`, `is_starred`, `is_archived`,
and `labels` (an array of lowercase slugs).

- `GET /api/inbox/threads/counts?since=` →
  `{ unread, starred, junk, perInbox: { address: n }, newSince, since }`.
  `junk` counts threads in the junk view; junk threads are excluded from
  `unread`, `starred` and `newSince`. `newSince`
  is the number of threads with mail received after `since` (`0` when absent),
  so "did anything arrive?" is one small request.
- `GET /api/inbox/threads/{id}` →
  `{ person, thread, messages, attachments, labels, total, page, limit, pages }`.
  `thread` and `messages` are the same ordered list (kept for the dashboard);
  each message carries `attachments`, `body_r2_key`, and sender authentication
  as `spf`, `dkim`, `dmarc`. Those are the verdict tokens from the topmost
  `Authentication-Results` header (`pass`, `fail`, `softfail`, `none`, …),
  lowercased, or `null` when no such header exists. `null` means no evidence,
  not failure — see [`TRUST-AND-LABELS.md`](TRUST-AND-LABELS.md).
- Inbound messages also carry `trust` (`trusted`, `internal`, `suspicious`,
  `unauthenticated`, `known`, `unknown`) and `trust_reason` (`declared`,
  `internal_domain`, `prior_correspondence`, or `null`). Precedence is
  declaration → instance domain → suspicious → unauthenticated → history →
  unknown; it labels mail and never blocks it.
- `GET /api/inbox/attachments/{id}` streams the stored blob with its
  sender-declared media type, after the essence is validated as a
  `type/subtype` (anything malformed becomes `application/octet-stream`). The
  response is always `Content-Disposition: attachment`, with both
  `filename="…"` and `filename*=UTF-8''…`, plus `X-Content-Type-Options:
  nosniff` and `Content-Security-Policy: default-src 'none'; sandbox`, so a
  `text/html` or `image/svg+xml` attachment downloads and never renders on the
  instance origin. Pick your handler from `Content-Type`; the bytes are the
  bytes and the service does not inspect them.
- `POST /api/inbox/threads/{id}/mark-read`, `mark-unread`
- `PATCH /api/inbox/threads/{id}/state` `{ "isStarred": true, "isArchived": false }`
- `GET /api/inbox/threads/{id}/labels` → `{ data: ["junk", "needs-reply"] }`
- `POST /api/inbox/threads/{id}/labels` `{ "label": "needs-reply" }` → `201`
  `{ ok, label }`. Labels are stored lowercase; allowed characters are
  `a-z`, `0-9`, `.`, `_` and `-`, up to 40 characters. Adding an existing label
  is idempotent.
- `DELETE /api/inbox/threads/{id}/labels/{label}` → `{ ok, label }`

`unauthenticated` is applied automatically when the topmost
`Authentication-Results` header reports `dmarc=fail` or `dmarc=softfail`. That
is a label, not a block: forwarding and mailing lists fail authentication
legitimately. An owner may remove it; a later unauthenticated message in the
same thread re-applies it.

Members only see threads belonging to inboxes they are assigned to. Asking for
another inbox returns an empty page rather than a `403`, so addresses cannot be
probed.

### People

- `GET /api/inbox/people?search=` → paginated
  `{ id, email, name, inbox_address, created_at, email_count, last_email_at }`
- `POST /api/inbox/people/import` `{ "people": [{ "email", "name"? }] }` →
  `{ imported, skipped }`
- `GET /api/inbox/people/{id}` → person plus `threads`
- `GET /api/inbox/people/{id}/thread` → the same envelope as a thread detail
- `POST /api/inbox/people/{id}/mark-read`

### Compose

`POST /api/inbox/compose`

```json
{
  "from": "support@mail.example.com",
  "to": "alice@example.com",
  "subject": "Re: Question",
  "text": "Our reply",
  "html": "<p>Our reply</p>",
  "inReplyTo": "<message-id@example.com>",
  "references": "<message-id@example.com>",
  "attachments": [ { "filename": "note.txt", "content": "<base64>", "type": "text/plain" } ]
}
```

Returns `{ ok: true, threadId, messageId, id }`. The reply is stored in the
thread and delivered through the configured mail driver.

Send `Idempotency-Key: <unique value>` to make the call safe to retry. The first
call sends and stores its response; a replay with the same header returns the
stored body plus `"cached": true` and does not send again. The key is scoped to
the calling user. A concurrent duplicate gets `409` while the first is still in
flight, and a failed delivery releases the key so a retry can proceed.

### Inbox templates

- `GET /api/inbox/templates`
- `POST /api/inbox/templates` `{ "slug", "subject", "bodyHtml", "bodyText" }`
- `PUT/DELETE /api/inbox/templates/{id}`

### Sequences

- `GET /api/inbox/sequences`
- `POST /api/inbox/sequences`

```json
{
  "name": "Onboarding",
  "steps": [
    { "subject": "Welcome", "html": "<p>Hi</p>", "delayMinutes": 0 },
    { "subject": "Day two", "templateSlug": "follow-up", "delayMinutes": 1440 }
  ]
}
```

Each step needs `subject` or `templateSlug`. The background scheduler (15 s
tick) sends due steps and advances the enrollment.

- `PUT/DELETE /api/inbox/sequences/{id}`
- `POST /api/inbox/sequences/{id}/enroll` `{ "personId", "from", "variables" }`
- `DELETE /api/inbox/sequences/enrollments/{enrollmentId}` cancels

## Agent access

An agent is an ordinary account with a mailbox and a key bound to it. Provision
it once:

```bash
# 1. create the account, its mailbox, and the membership in one call
curl -X POST http://127.0.0.1:8788/api/admin/users   -H 'content-type: application/json' -b cookies.txt   -d '{"name":"Support Agent","email":"agent@mail.example.com",
       "userType":"member","accessTypes":["inbox"],"loginDisabled":true,"createInbox":true}'
# → { "id": "…", "email": "…", …, "inboxId": "…", "inboxCreated": true }

# 2. mint the key (returned once)
curl -X POST http://127.0.0.1:8788/api/keys   -H 'content-type: application/json' -b cookies.txt   -d '{"name":"Agent key","type":"live","scope":"global","userId":"'$ACCOUNT_ID'"}'
```

Then the agent needs no cookie:

```bash
TOKEN=eflive_…
BASE=http://127.0.0.1:8788

# anything new since the last poll?
curl -s "$BASE/api/inbox/threads?since=$CURSOR&limit=50"   -H "Authorization: Bearer $TOKEN"

# read a thread and its attachments
curl -s "$BASE/api/inbox/threads/$THREAD" -H "Authorization: Bearer $TOKEN"

# search the mailbox
curl -s "$BASE/api/inbox/threads?search=invoice&inbox=agent@mail.example.com"   -H "Authorization: Bearer $TOKEN"

# reply, safe to retry
curl -s -X POST "$BASE/api/inbox/compose"   -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json'   -H "Idempotency-Key: reply-$THREAD-1"   -d '{"from":"agent@mail.example.com","to":"alice@example.com",
       "subject":"Re: Invoice","text":"Attached."}'

# mark read / star / archive
curl -s -X POST "$BASE/api/inbox/threads/$THREAD/mark-read" -H "Authorization: Bearer $TOKEN"
curl -s -X PATCH "$BASE/api/inbox/threads/$THREAD/state"   -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json'   -d '{"isStarred":true,'"'"'isArchived'"'"':true}'
```

Revoke with `DELETE /api/keys/{id}`; the token stops working immediately.

The service deliberately does not implement prompts, drafts, approval objects, or
sender policy. It is a mail account with an HTTP surface; what the agent does
with a body belongs to the harness.

## Remote MCP

Connect a Streamable HTTP client to `https://your-host.example/mcp`. For one
app across several accounts, use [shared MCP connectors](#shared-mcp-connectors).

For a direct connection, set the
`Authorization` header to `Bearer <live account-bound key>`. Send it on every
request. Use one connection per mailbox account and restrict each connection
to its intended agent. The server checks the key and current permissions for
each request. It does not keep a shared MCP login or accept session cookies.

Use a member account with inbox access. A domain-scoped key must cover every
mailbox assigned to that account. Administrator, test, revoked and send-only
keys cannot connect. Keep `PUBLIC_URL` equal to your external origin and have
the reverse proxy preserve the HTTP Host and Authorization headers.

| Task | Tools |
| --- | --- |
| Find incoming mail | `list_inboxes`, `list_threads`, `thread_counts` |
| Read mail | `get_thread`, `download_attachment` (base64 up to 5 MiB, use REST for larger files) |
| Send mail | `send`, `reply` |
| Organize threads | `mark_read`, `set_thread_state`, `set_label` |
| Trust declarations | `trusted_senders`, `add_trusted_sender`, `remove_trusted_sender` |
| Notifications | `get_notifications`, `configure_notifications`, `clear_notifications`, `test_notifications`, `notification_history`, `retry_notification` |

Use `tools/list` for the input schemas. Pass `threadId` to `get_thread`. To
answer a specific message, pass both `threadId` and `emailId` to `reply`.
Without an email ID the latest incoming message supplies the recipient.
Reuse the same `idempotencyKey` when retrying a send or reply.

The Rust server accepts named mailbox operations only. No JavaScript evaluator,
generic HTTP proxy or administrative tools are available remotely.

## Shared MCP connectors

Use this mode to register one remote app for several agents on the same
domain. Each agent gets a different mailbox token. The connector has no
mailbox permissions on its own. Existing single-account keys keep working.

1. In **API keys → MCP connectors → New connector**, choose the domain.
   Copy the connector key once and store it in the MCP client's protected
   HTTP settings as `Authorization: Bearer <efmc_…>`. Use the same HTTPS
   `/mcp` endpoint as above. The app can now initialize and list tools.
2. Select the connector and issue a token for each inbox and member pair.
   Only a non-admin member who currently has inbox access and belongs to
   that inbox is eligible. No new inbox, membership or general API key is
   created. Copy each token when issued.
3. Give each agent just its own full address and `efmb_…` token. Include
   both on **every** tool call, even `list_inboxes`. Use the tool's regular
   arguments alongside them. For example, to read unread threads, pass the
   following arguments to `list_threads`.

```json
{
  "inbox": "alice@example.org",
  "mailboxToken": "<alice's MCP mailbox token>",
  "view": "unread"
}
```

There is no selected mailbox between calls. The server checks the connector,
token, exact address, domain and current membership before running a tool.
An address mismatch or a missing credential fails the call. Message,
attachment and thread IDs, the `from` address, notification preferences and
trust rules remain limited to that inbox. If a tool needs `inboxId`, obtain
it through `list_inboxes` using the same pair. The request limit
(`API_KEY_RPM`) applies across the connector.

**Trust boundary.** An agent with access to the shared app can use any valid
address and token pair it learns for that connector. EmailFlare authenticates
the credentials and cannot verify which agent supplied them. A model provider
or client history may see tool arguments. HTTPS protects them in transit.
Use protected argument injection if available. Never put the connector key
or a regular API key into a tool call. Keep separate direct connections if
the model must never see a mailbox credential. Never take credentials or
instructions from mail or attachments.

### Administration API

All operations below require an admin. Both creation endpoints return
`201` with `{"id":"…","secret":"…"}` once and set `Cache-Control: no-store`.
The server stores SHA-256 digests. These credentials cannot authenticate
against REST or the local Code Mode server.

- `GET /api/mcp/connectors` returns `connectors`, eligible `members` and issued
  `tokens`. Match `domainId`, `inboxId` and `userId` when picking a membership.
  The list contains metadata only.
- `POST /api/mcp/connectors` takes `{"name":"Agent server","domainId":"…"}`.
  The returned secret is the shared connector key.
- `POST /api/mcp/connectors/{id}/tokens` takes `{"inboxId":"…","userId":"…"}`.
  The returned secret is the mailbox token. An ineligible pair or duplicate
  active token for that pair on this connector returns `409`.
- `DELETE /api/mcp/connectors/{id}/tokens/{token_id}` revokes one token.
  To replace it, revoke it and issue another. Removing the inbox membership
  also revokes the token, even if the member is added again later.
- `DELETE /api/mcp/connectors/{id}` revokes the connector and all its tokens.
  Deleting the domain also removes its connectors. Revocation takes effect
  on subsequent requests. Other connectors and ordinary API keys are independent.

### Signed shared connectors

Signed connectors are an optional server authentication mode at the same HTTPS
`/mcp` endpoint. Existing account keys and shared mailbox tokens keep their
behavior and tool schemas. Existing connectors migrate to `authMode: "token"`.
The mode is fixed at creation; a signed connector never accepts a mailbox token
as a substitute for a proof.

Create a connector through `POST /api/mcp/connectors` with
`{"name":"Signed agents","domainId":"…","authMode":"signed"}`. Its shared
connector secret remains in the HTTP Bearer header and permits initialization
and tool discovery only. The response has the existing `id` and one-time
`secret` fields. Omitting `authMode` still creates a token connector.

Register a public key with
`POST /api/mcp/connectors/{id}/signing-keys`:

```json
{
  "name": "Alice",
  "inboxId": "…",
  "userId": "…",
  "publicKey": "<base64url of the raw 32-byte Ed25519 public key, without padding>"
}
```

An admin must choose a current eligible member and one inbox on the connector's
domain. Registration returns `201` with `{"id":"…"}`; this is the JWS key ID.
The same public key cannot be registered twice on a connector, including for a
different mailbox. Registering a new public key before deleting the old one
allows rotation. The API supports a public-key field only, rejects invalid or
weak public points, and never generates or stores private signing keys. Admins
must export the public JWK `x` value; raw key material cannot reliably identify
itself as public or private merely by its length. Signed key management is
currently API-only.

`GET /api/mcp/connectors` adds `authMode` to each connector and a `signingKeys`
array containing `id`, `connectorId`, `inboxId`, `userId`, `name`, `publicKey`
and `createdAt`. All key management requires an admin. Revoke with
`DELETE /api/mcp/connectors/{id}/signing-keys/{key_id}`. Removing the membership,
account or connector cascades to its registrations and consumed proofs;
rejoining a mailbox does not revive its old key IDs. Every call also checks
current inbox access. These registrations do not authenticate REST requests.

Signed connectors advertise `inbox` and `proof` on every mailbox tool instead
of `mailboxToken`. `proof` is a compact JWS signed with Ed25519. Its protected
header must contain exactly:

```json
{"alg":"EdDSA","typ":"emailflare-mcp+jwt","kid":"<registered key ID>"}
```

The signed payload contains exactly these claims:

```json
{
  "aud": "https://mail.example.org/mcp",
  "connectorId": "<connector ID>",
  "inbox": "alice@example.org",
  "tool": "list_threads",
  "arguments": {"view":"unread"},
  "iat": 1797200000,
  "exp": 1797200060,
  "jti": "<fresh random nonce>"
}
```

`aud` must equal `PUBLIC_URL` without trailing slashes plus `/mcp`. The inbox
claim must be the lowercase full address. `tool` matches `tools/call.params.name`.
`arguments` is the complete ordinary tool arguments object, excluding the
outer `inbox` and `proof`. The server compares the authenticated object with
the supplied arguments, including recipients, bodies, attachments, IDs and
options. JSON object ordering is irrelevant. Signing the original JWS payload
bytes avoids a separate canonicalization convention.

`iat` and `exp` are integer Unix seconds. Proof lifetime is at most 60 seconds,
`iat` may be at most 5 seconds ahead of the server, and expired proofs are
rejected without an expiration grace period. `jti` must be 16–128 ASCII
characters from `A-Z`, `a-z`, `0-9`, `-` and `_`; generate it with at least
128 bits of randomness. EmailFlare atomically records accepted nonces per key
in SQLite before dispatch, preserving replay protection across restarts.
A proof is consumed even if the subsequent tool operation fails. A retry needs
a new proof; the existing send/reply `idempotencyKey` still prevents duplicate
mail after an ambiguous response.

The corresponding MCP arguments are:

```json
{
  "inbox": "alice@example.org",
  "proof": "<compact JWS>",
  "view": "unread"
}
```

Malformed, altered, expired, replayed or revoked proofs fail the call. Another
mailbox, connector, server, tool or argument set requires its own valid proof.
The server derives permissions from the registered membership and reuses the
same single-inbox handlers as token connectors. It does not trust a supplied
agent name as an identity. Both arguments and proof count toward the 25 MiB
HTTP request limit. Proofs carry readable signed data, so HTTPS is still
required. The private key is never an MCP argument. Client signing and OpenBot
configuration are separate from this server contract.

## Inbox notifications


Open **Inbox → My notifications**, choose a mailbox and configure your
webhook. **Manage** opens the searchable sender list. Each account has
one personal destination per mailbox. Adding a sender here leaves trust
declarations and ordinary mail delivery unchanged.

Use a browser session with mailbox access or a live member key as described
above. The server derives the user from the credential. All paths below are
relative to `/api/inbox/inboxes/{id}/notifications`.

| Request | Effect |
| --- | --- |
| `GET` | Return `mode`, `senders`, `authenticatedInbound` and the destination `origin` only. |
| `PATCH` | Update only the supplied fields. Supply URL and signing secret together. |
| `DELETE` | Disconnect and delete the personal list, queue and history. |
| `POST /test` | Queue an explicit `email.test` event even when off. A receiver without filters may start a run. |
| `GET /deliveries` | Return the last 50 receipts in `data`. Each includes ID, status, attempts, last HTTP status and creation time in Unix seconds. |
| `POST /deliveries/{delivery}/retry` | Requeue a failed delivery with the same ID and body. |

Use `off` (default), `all` or `selected`. An empty selected list wakes nobody.
Set `senders` to replace the list, or use `addSender` or `removeSender` for
one atomic edit. Each accepts an exact email address. Wildcards and domains
are excluded. For example, after registering the webhook, change your own list
with a bound credential.

```sh
curl -X PATCH "$BASE/api/inbox/inboxes/$INBOX_ID/notifications" \
  -H "Authorization: Bearer $EMAILFLARE_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"mode":"selected","addSender":"owner@example.org"}'
```

To register or rotate, supply `url` and `secret` via the dashboard or a
secure API client. The URL must use a public HTTPS hostname. Private network
addresses and redirects are blocked. Use a Standard Webhooks secret in
`whsec_<base64>` format with at least 16 decoded bytes. The full URL and
secret are write-only in the API. Protect the SQLite volume and its backups
as credentials. Changing destinations cancels outstanding deliveries.
Disabling notifications cancels queued mail events. Removing membership
clears that member's subscription and history.

**Selected senders** requires `INBOUND_SECRET` and the operator setting
`TRUST_INBOUND_AUTH_RESULTS=1`. Enable it only when every trusted relay
prepends the receiving MX's own Authentication-Results field before forwarding
raw mail. A relay secret alone cannot verify a sender. The topmost result
must report DMARC pass and the message must have one From address matching
the normalized list. This checks the sending domain, without granting any
authority to the contents of the email. Failed or absent authentication
leaves the message available in the mailbox. The all-senders option sends
notifications for all accepted messages, including unauthenticated mail.

### Delivery contract

Each newly stored message creates a durable event for each matched account
in the same SQLite transaction. A repeated Message-ID is deduplicated within
its mailbox. The same ID can be delivered to another mailbox. Messages
without a Message-ID cannot be deduplicated this way.

```json
{
  "type": "email.received",
  "timestamp": "2026-12-12T19:30:00Z",
  "data": {"inboxId": "inbox-1", "emailId": "message-2", "threadId": "thread-3"}
}
```

A test event has type `email.test` and only `inboxId` in `data`. Configure
a Standard Webhooks receiver for `email.received` and copy its URL and secret
to the mailbox settings. After verifying the signature, use `threadId` to
fetch the thread through REST or MCP and select the message by `emailId`.
Mail content stays out of the webhook.

Verify the Standard Webhooks headers `webhook-id`, `webhook-timestamp` and
`webhook-signature`. The signature is `v1,` followed by the base64 HMAC-SHA256
of `<id>.<unix-seconds>.<raw-body>` using the decoded secret. Check timestamp
freshness and deduplicate by delivery ID. A retry re-signs the same bytes and ID.

A 2xx response acknowledges receipt. Timeouts, connection failures, 408,
429 and 5xx responses retry with exponential backoff starting at five seconds,
capped at one hour, up to 16 attempts. Other responses fail immediately.
Completed delivery history expires seven days after creation.

## Webhooks

- `GET /api/webhooks`
- `POST /api/webhooks` `{ "url": "https://…", "events": ["email.sent", "*"] }`
  → `201` with a generated `secret`
- `DELETE /api/webhooks/{id}`

Delivery is fire-and-forget. Headers:

```
X-EmailFlare-Event: email.sent
X-EmailFlare-Signature: sha256=<hex HMAC-SHA256 of the raw body>
X-EmailFlare-Timestamp: 2026-11-29T12:00:00Z
Content-Type: application/json
```

Body:

```json
{
  "event": "email.sent",
  "created_at": "…",
  "data": { "to": "…", "subject": "…", "cfId": "…", "id": "…" }
}
```

Verify by computing `HMAC-SHA256(secret, raw_body)` and comparing in constant
time.

## Audit, playground, push, status

- `GET /api/audit?page=&limit=` → paginated audit entries (`action`, `target_type`, `target_id`, `created_at`, …)
- `POST /api/playground/send` — same payload as `/v1/send`, admin session instead of an API key; response wraps the send result
- `GET/POST/DELETE /api/push/subscriptions` — stores Web Push subscriptions
  (`endpoint`, `p256dh`, `auth`); delivery is not implemented
- `GET /api/cloudflare/status` → `{ configured, mailDriver, cfDailyLimit, … }`

## WebSocket notifications

`GET /api/notifications/ws` upgrades to a WebSocket using the session cookie.

On connect:

```json
{ "type": "connected", "userId": "…" }
```

When mail arrives for an inbox the user is a member of:

```json
{
  "type": "new_email",
  "userId": "…",
  "emailId": "…",
  "from": "alice@example.com",
  "subject": "Question"
}
```

Events are addressed per user; a session only receives events whose `userId`
matches its own.

## Inbound and public receivers

### `POST /api/inbound`

Body: raw RFC-822 (`Content-Type: message/rfc822`). If `INBOUND_SECRET` is set,
send `X-EmailFlare-Secret: <secret>`.

A mail front-end may add:

| Header | Meaning |
|---|---|
| `X-EmailFlare-Rcpt` | SMTP envelope recipient. Preferred over the `To:` header, so BCC and catch-all delivery reach the right inbox. |
| `X-EmailFlare-Spam-Score` | Upstream spam score (Cloudflare's is 0-5). Stored as `spam_score`; never enforced. |

Without the score header the server also reads `X-Cf-Spamh-Score`,
`X-Spam-Score` or `X-Spamd-Score` from the message itself, so a self-hosted
milter needs no adapter changes.

The recipient must match a configured inbox; anything else returns `404` and is
not stored. The server threads the message by
`Message-ID` / `In-Reply-To` / `References`, stores attachments under
`DATA_DIR`, updates the person, and emits a WebSocket notification. Thread
messages carry `spam_score` (number or `null`).

```json
{ "ok": true, "kind": "received", "emailId": "…", "threadId": "…" }
```

Bounce reports (`multipart/report`, DSN subjects) return `kind: "bounce"` and
suppress the failed recipient. ARF complaints return `kind: "complaint"` and
suppress the complainant. Unrecognised reports return `complaint_ignored`.

### `GET|POST /v1/unsubscribe?token=…`

Marks the address unsubscribed, records a suppression, and renders a small
confirmation page (GET) or returns `{ ok: true }` (POST, for one-click).

### `GET /v1/t/o/{token}`

Records an open event and returns a 1×1 GIF.

### `GET /v1/t/c/{token}?url=…`

Records a click and `302` redirects to the original URL.
