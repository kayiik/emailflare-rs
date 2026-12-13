# Architecture

One Rust process, one SQLite database, one `data/` directory. The design mirrors
the upstream Cloudflare deployment while replacing each managed service with a
local equivalent.

| Upstream | Here |
| --- | --- |
| Workers (Hono) | axum 0.8 on tokio |
| D1 | SQLite (sqlx, WAL) |
| R2 | `DATA_DIR/attachments/` |
| KV (tokens, rate limits) | SQLite tables + in-process fixed-window limiter |
| Queues + cron | background scheduler, 15 s tick |
| Durable Object | `tokio::sync::broadcast` + WebSocket |
| Cloudflare Worker or Postfix relay | `POST /api/inbound` |

## Startup

`main.rs`:

1. Load `.env` and environment (`config::Config::from_env`).
2. Open the SQLite pool, enable WAL, foreign keys, and a 5 s busy timeout
   (`db::init`).
3. Run `migrations/` through `sqlx::migrate!` and seed the 12 system templates
   (`INSERT OR IGNORE`, so restarts are idempotent).
4. Build `AppState` (pool, config, HTTP client, rate-limit map, notification
   channel).
5. Spawn the scheduler loop.
6. Serve `routes::router` on `BIND`; dashboard assets come from `ui/dist`,
   embedded at compile time with `rust-embed` (override with `STATIC_DIR`),
   with `index.html` as the SPA fallback.

Graceful shutdown is Ctrl-C only.

## Request flow

### Sending — `POST /v1/send`

`routes/send.rs` → `send::execute_send`:

1. **API key auth** (`auth::ApiKeyAuth`): SHA-256 hash lookup, active check,
   domain scope, `is_test` flag.
2. **Rate limit**: 100 requests per minute per key (`AppState::allow`).
3. **Validation**: sender domain must resolve to a registered domain; `to` may
   be one address or an array; need html/text or a template.
4. **Idempotency**: same `Idempotency-Key` + key id replays the stored
   `email_logs` row and returns `{ cached: true }`.
5. **Scheduling**: a future `sendAt` stores the payload in `scheduled_sends` and
   returns `202`; test keys skip scheduling.
6. **Template**: resolve by id or slug, substitute `{{variables}}`, wrap in the
   layout, fall back to a generic wrapper.
7. **Suppression**: every recipient is checked against `suppressions`; blocked
   recipients become per-recipient errors.
8. **Unsubscribe**: `listId`/`listUnsubscribe` creates an `unsubscribe_tokens`
   row and `List-Unsubscribe` headers.
9. **Tracking**: `track: true` injects a pixel and rewrites links through
   `/v1/t/o/{token}` and `/v1/t/c/{token}?url=…`.
10. **Delivery**: `mailer::deliver` either simulates delivery (`log`) or calls the
    Cloudflare Email Sending API.
11. **Record**: `email_logs` row (`sent`/`failed`, `cf_message_id`, bodies for
    test sends), key counters, `email.sent` webhook, response results.

Partial failure returns `200` with per-recipient errors; total failure returns
`502`.

The HTTP status alone cannot distinguish a refused message from an internal
fault. The service reports failures at their source as `ERROR emailflare::error:
internal failure`, followed by fixed `operation` and `class` labels, source file,
line and release. The service log excludes mail content and credentials.
Delivery details stay in the application. Run `cargo test --locked` to check
the separation with in-memory records and simulated failures.

### Inbound — `POST /api/inbound`

`routes/public.rs` → `inbound::handle_raw`:

1. Optional shared-secret check (`X-EmailFlare-Secret`), plus optional
   `X-EmailFlare-Rcpt` (SMTP envelope recipient) and
   `X-EmailFlare-Spam-Score` from the front-end.
2. Parse with `mail-parser`; extract subject, bodies, message ids, attachments.
3. Classify: complaint (ARF) first, then bounce (DSN), otherwise normal mail.
4. Normal mail: resolve the recipient inbox (envelope recipient first, then the
   `To:` header), return `404` when no inbox matches, find or create the person,
   thread by `In-Reply-To`/`References`/subject (`threading.rs`), insert
   `inbox_emails` with `spam_score`, store attachments, mark unread, emit
   `new_email`.
5. Bounce/complaint: suppress the affected address and return a typed outcome.

### Inbox replies — `POST /api/inbox/compose`

Validates the sender belongs to an inbox, builds `OutboundMessage`, delivers
through the same mailer, and inserts `sent_inbox_emails` into the thread.

## Background scheduler

A single tokio task ticks every 15 seconds:

- `scheduled_sends` with `status = 'pending'` and `send_at <= now` are delivered
  through `send::deliver_scheduled` (max 20 per tick).
- `sequence_enrollments` with `status = 'active'` and `next_at <= now` advance:
  render the current step, deliver, increment `current_step`, schedule
  `next_at` from the step's `delayMinutes`, or mark `completed`.

Failures are logged and retried on the next tick (the row stays pending/active).
There is no distributed locking; run one process per database.

## Auth model

- **Passwords**: PBKDF2-SHA256, upstream-compatible
  `$pbkdf2-sha256$v=1$…` format.
- **Sessions**: JWT HS256 in an HttpOnly, SameSite=Lax `ef_session` cookie,
  7-day expiry. `SESSION_SECRET` signs it.
- **Users**: `user_type` is `admin` or `member`; members carry `access_types`
  (`inbox`, `api`, `tester`). Route handlers call `require_admin()` or
  `require_access(kind)`.
- **API keys**: random `eflive_`/`eftest_` values, stored as SHA-256 hashes with
  a visible prefix. Scope is `global`, `domain`, or `multi`, backed by
  `api_key_domains`.
- **TOTP**: RFC 6238, SHA-1, 6 digits, 30 s; secret per user, 8 hashed
  single-use backup codes.
- **Reset tokens**: SHA-256 hashes in `password_resets`, 15-minute expiry,
  single use.
- **Login limiting**: fixed one-minute window per IP in `login_attempts`
  (20/minute).

## Storage

SQLite tables (see `migrations/0001_init.sql`):

`domains`, `templates`, `api_keys`, `api_key_domains`, `email_logs`,
`suppressions`, `lists`, `unsubscribe_tokens`, `users`, `invites`, `people`,
`inboxes`, `inbox_members`, `inbox_emails`, `sent_inbox_emails`, `attachments`,
`inbox_templates`, `sequences`, `sequence_enrollments`, `push_subscriptions`,
`user_backup_codes`, `audit_log`, `webhooks`, `scheduled_sends`, `email_events`,
`thread_state`, `password_resets`, `login_attempts`.

Filesystem:

```
data/
  emailflare.db        # SQLite (WAL: -wal/-shm alongside)
  attachments/
    <email_id>/<id>_<filename>
```

Attachments keep their original filename in the database; the file path is the
`r2_key` column, which makes the R2-to-filesystem mapping explicit.

## Webhooks

`webhooks::dispatch` spawns a task per event, loads active hooks, filters by
subscribed event (`*` wildcard), and POSTs JSON with
`X-EmailFlare-Signature: sha256=<HMAC-SHA256(secret, body)>` and
`X-EmailFlare-Event`. Delivery is fire-and-forget; failures are logged.

## WebSocket notifications

`GET /api/notifications/ws` authenticates with the session cookie, sends
`{type:"connected", userId}`, then forwards broadcast events whose `userId`
matches the session. Events are produced by inbound mail for the inbox's
members. The broadcast channel is in-process, so a restart drops connections
(clients reconnect).

## Concurrency and failure model

- SQLite runs in WAL mode with a connection pool (8 connections); writes are
  serialized by SQLite.
- The rate limiter is in-memory: it resets on restart and is per process.
- Scheduled work is at-least-once. A crash after delivery but before the status
  update can resend; idempotency keys are the application-level guard.
- Outbound webhooks and notifications are best-effort.
- The app assumes one instance. Running multiple processes against the same
  database is not supported by the scheduler.

## Where to extend

- New send fields: `send::SendInput`, `execute_send`, `mailer::OutboundMessage`.
- New inbound handling: `inbound.rs` classification and `handle_raw`.
- New API area: add `src/routes/<area>.rs`, mount it in `routes/mod.rs`, and add
  checks to `tests/e2e.py`.
- New dashboard page: `ui/src/components/pages/` + a route in `ui/src/App.tsx`,
  then `npm run build` in `ui/` to refresh the embedded bundle.
- Schema changes: add a numbered file under `migrations/`; sqlx applies it on
  start.
