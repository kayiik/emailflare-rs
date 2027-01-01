# Testing

There are two independent suites. Both are black-box: they only use HTTP, a
WebSocket, and a local webhook receiver, exactly like a real client.

| Suite | Location | What it proves |
| --- | --- | --- |
| API/functional | `tests/e2e.py` | 237 checks over the complete REST surface, auth, sending, inbound, scheduler, and webhooks |
| Docs | `tests/api-docs.py` | The endpoint index in `docs/API.md` matches the routes resolved from `src/routes/*.rs` |
| Browser | `tests/browser/ui.js` | The React dashboard works in real Chrome: setup/login, every route, API key creation, send, logs, inbound conversation |

## API/functional suite

Requirements: Python 3.9+, `requests`, `websockets`; a running server with a
fresh database; port `8799` free for the local webhook receiver.

```bash
# terminal 1
rm -rf data
cargo run

# terminal 2
pip install requests websockets
python3 tests/e2e.py
```

Expected output ends with:

```
=== 237/237 checks passed, 0 failed ===
```

The script exits non-zero if any check fails and prints the failing name plus a
truncated response body. Environment overrides:

- `BASE_URL` — server origin (default `http://127.0.0.1:8788`)
- `E2E_DB` — SQLite file used for direct assertions (default `data/emailflare.db`)
- `E2E_DATA_DIR` — data directory holding attachment blobs (default: the directory of `E2E_DB`)

The suite deletes nothing between runs; start from a fresh database every time
(setup only succeeds once).

### Coverage

| Area | Checks |
| --- | --- |
| Health, setup status, setup, login/logout, bad password, change password | session lifecycle and validation |
| TOTP | setup secret, enable + 8 backup codes, login blocked without code, code login, backup-code login, single-use enforcement, disable |
| Domains | create, auto-verify, detail, DNS records, verify endpoint, catalog, invalid name |
| API keys | live/test prefixes, global and domain-scoped keys, revoke, invalid key rejection |
| Sending | plain, template by slug, variables, multiple recipients, idempotency replay, test-key capture + rendered body, tracking pixel, click redirect, suppression refusal, list send, unsubscribe token/page/POST, domain-scope allow/deny, scheduled `sendAt` |
| Logs and stats | list, detail, status filter, search, stats ranges |
| Templates | seeded list, themes, create, detail by slug, update, preview with variables, delete by slug |
| Test mailbox | detail, delete one, clear all |
| Suppressions | add, search, delete, import, CSV export |
| Lists | create, delete |
| Inbox | create, duplicate rejection, list, update, routing, members add/list, second inbox |
| Inbound | raw message accepted, thread creation, thread list/detail/counts/search/inbox filter, read/unread, star persistence, reply threading, attachment metadata + on-disk file, envelope recipient (BCC), spam score from header and from the message, malformed score ignored |
| People | creation, counts, detail, thread view, mark read, search |
| Bounce/complaint | DSN classified as bounce and suppressed, ARF classified as complaint and suppressed |
| Compose | reply delivery, outbound message in thread, `sent_inbox_emails` row |
| Inbox templates | create, update, delete |
| Sequences | create, enroll, scheduler sends step 1 and step 2, enrollment completes, delete |
| Webhooks | create with secret, delivery, HMAC signature, event header, JSON envelope, delete |
| Push | subscribe, list, delete (storage only) |
| Playground | send through the dashboard endpoint |
| Cloudflare status | reports `log` driver |
| Audit | entries recorded for mutating actions |
| Errors | unknown API path returns JSON 404 |
| Dashboard | `/` serves the SPA |
| Invites/users | create, inspect, accept, member session, member permissions, reuse rejection, list, update, delete |
| Member scoping | assigned inboxes visible, unassigned inboxes hidden, search and counts respect scope |
| WebSocket | connects with the session cookie, receives `connected`, receives `new_email` for an inbound message, and only receives events for assigned inboxes |
| Password reset | forgot returns generic response, invalid token rejected |
| Scheduler | scheduled send delivered after the 15 s tick |

### Deliberately not covered offline

- Real delivery through Cloudflare Email Sending (requires `CF_API_TOKEN` and
  `CF_ACCOUNT_ID`; see [CLOUDFLARE.md](CLOUDFLARE.md))
- Live DNS verification (the suite uses `AUTO_VERIFY_DOMAINS=1`)
- Cloudflare Email Routing itself (the Worker adapter is unit-tested; the
  routing rule needs a real zone)
- Web Push encryption/delivery (subscriptions are stored; no VAPID sender)
- Browser push permission prompts and service-worker delivery

## Inbound adapters

The app's contract is `POST /api/inbound`; the adapters are tested separately.

```bash
cd integrations/cloudflare && npm test
```

Nine `node --test` checks with a fake Email Worker message object and a fake
`fetch`: forwarding, envelope recipient, spam threshold (including `0` =
disabled), size guard, 4xx bounce vs 5xx retry, and missing configuration.

The Postfix adapter is verified with a real container:

```bash
cd integrations/smtp
docker compose up -d --build
# from another shell, with the app running and an inbox created:
python test/send_bcc.py --host 127.0.0.1 --port 25
```

That path proves the envelope recipient (BCC) and the `X-Spam-Score` fallback
end to end. It needs Docker and a host that allows the container to reach the
app; it is not part of CI.

## Browser suite

See [tests/browser/README.md](../tests/browser/README.md) for prerequisites and
environment overrides. The short version:

```bash
cd tests/browser
npm install
E2E_BASE=http://127.0.0.1:8791 node ui.js
```

`ui.js` walks every route of the React dashboard, creates an API key through
the dialog, sends with it, and checks the logs page and an inbound
conversation. Screenshots go to `tests/browser/screenshots-ui/`. It fails on any
page or console error.

## Agent client suite

`tests/agent-client.mjs` drives [`agent/client.ts`](../agent/client.ts) against a
running server. It creates (or reuses) an admin, a domain, an inbox, a member
user, and a user-bound key, then exercises every client method: counts, send
with an idempotency replay, list/read, labels, star/archive, read state, trusted
senders, an inbound attachment, and a threaded reply that is replayed. The
replay check is what proves the client's retry story.

```bash
BASE_URL=http://127.0.0.1:8788 node --experimental-strip-types tests/agent-client.mjs
```

It is safe to run repeatedly against the same database: it reuses the domain,
inbox, and user, and derives unique idempotency keys per run. Node 22.6 or newer
is required for type stripping.

The client is typechecked separately, using the TypeScript the dashboard already
installs:

```bash
cd ui && ./node_modules/.bin/tsc -p ../agent/tsconfig.json   # or make agent-check
```

The fixtures in [`agent/evals/`](../agent/evals/README.md) are harness-neutral
mechanical checks, not part of this suite.

## Remote MCP and inbox notifications

After `cargo build --locked`, run `python3 tests/inbox-notifications.py`.
This starts disposable loopback servers with temporary databases and the
log mailer. It covers the upgrade path, notifications, account cleanup,
direct member keys and shared connectors. The connector tests include
concurrent calls, two inboxes for one member, revocation and cross-inbox
denials. No external mail delivery or live credentials are needed.

`node tests/mcp-signatures.mjs` starts its own disposable server and tests the
optional signed connector contract using Node's standard Ed25519 implementation.
It checks the existing direct-key and token modes, public-key lifecycle,
request binding, single-mailbox restrictions, concurrent calls and nonce replay,
revocation, replay protection after restart and diagnostics privacy. This is
server testing; it does not configure or certify an OpenBot client integration.

## MCP server suite

`tests/mcp-server.mjs` provisions its own domain, inbox, agent user and bound
key, spawns `mcp/server.mjs` exactly as an MCP client would, and drives it over
newline-delimited JSON-RPC. It checks the handshake, `tools/list`, `search`
(with and without a query), and `execute`: return values, captured logs,
top-level await, a real mailbox call, and the sandbox (no `process`, `require`
or `fetch`; a synchronous loop is stopped; errors carry a status).

```bash
BASE_URL=http://127.0.0.1:8788 node tests/mcp-server.mjs
```

## Continuous integration

`.github/workflows/ci.yml` has two jobs on every push and pull request:

- `build-and-test` — builds the dashboard and binary, typechecks the agent
  client, runs clippy and `cargo test`, the Worker adapter's `node --test`
  suite, then starts the server against a temporary database and runs
  `tests/e2e.py`, the agent client smoke, the MCP server checks, and the rate
  limit suite.
- `browser` — builds the dashboard and runs `tests/browser/ui.js` in headless
  Chrome.

## Agent key rate limit suite

`tests/rate-limit.mjs` starts its own server on port `8797` with
`API_KEY_RPM=5`, creates an account and mailbox through `POST /api/admin/users`,
and checks that five requests pass, the sixth is `429` with `Retry-After`, a
second key for the same account is not blocked, and dashboard sessions are not
counted.

```bash
node tests/rate-limit.mjs        # needs cargo build first
```

The fixed-window counter itself is unit-tested in `src/state.rs`, which is what
the `cargo test` step runs.

The Postfix adapter needs Docker and port 25, so it stays a manual check.

## Docs check

`tests/api-docs.py` resolves the routes from `src/routes/*.rs` (following
`.nest` and `.merge`) and compares them with the endpoint index in
`docs/API.md`. CI runs it, so a route added or removed without updating the
index fails the build. It checks methods and paths, not request/response
schemas; those stay hand-written in `docs/API.md`.

```bash
python3 tests/api-docs.py
```

## Adding checks

Add API checks to `tests/e2e.py` with the `check(name, condition, detail)`
helper. Keep the suite order-dependent only where the flow requires it (setup,
scheduler waits). Prefer asserting through the public API; use the `scalar()`
helper for database facts that the API does not expose (for example the
unsubscribe suppression reason or the sequence enrollment status).
