# EmailFlare — Rust rebuild

EmailFlare RS combines a transactional email API and a team inbox in one Rust
binary. It reimplements the server and builds on the React dashboard from
[EmailFlare](https://github.com/0xdps/emailflare) by Devendra Pratap Singh
(0xdps). See the [Elastic License 2.0](LICENSE).

- **axum** HTTP server, **SQLite** storage (via sqlx), **tokio** runtime
- No Node.js at runtime — the React dashboard is built once and embedded in the binary
- Extends the upstream REST API and SQLite schema with mailbox tools and notifications
- Single static binary, single process, single file database
- The upstream React dashboard (Vite build) served from `/` by the Rust process

```bash
cargo run
# → http://127.0.0.1:8788
```

## API reference

Open **API docs** in the sidebar or visit `/docs` while signed in. The
dashboard build renders [docs/API.md](docs/API.md) into a self-contained
`ui/dist/docs/index.html`. For a standalone site such as GitHub Pages, run
`npm ci && npm run build:docs` in `ui/` and use just `ui/dist/docs/` as the
site root. The page uses no live mailbox data. The build does not publish it.

## Install

Prebuilt binaries are attached to every [release](https://github.com/kayiik/emailflare-rs/releases):
Linux x86_64 and aarch64 (static musl), a universal macOS binary, and Windows
x86_64. Each archive contains the binary, `README.md`, and `LICENSE`.

A multi-arch container image is published to GitHub Container Registry:

```bash
docker run -d --name emailflare \
  -p 8788:8788 \
  -v emailflare-data:/data \
  -e SESSION_SECRET="$(openssl rand -hex 32)" \
  ghcr.io/kayiik/emailflare-rs:latest
```

The image listens on `0.0.0.0:8788`, runs as UID 10001, and keeps SQLite and
attachments in `/data`. Tags follow releases (`0.1`, `0.1.0`, `latest`). See
[Deployment](docs/DEPLOYMENT.md#docker) for TLS and the full environment matrix.

## Building from source

The dashboard lives in `ui/` (the upstream React app). `cargo build` embeds
whatever is in `ui/dist`, so build it first:

```bash
cd ui && npm ci && npm run build && cd ..
cargo build --release
cargo install --path .        # → ~/.cargo/bin/emailflare
```

A fresh checkout without `ui/dist` still compiles and serves the API; only `/`
shows a placeholder until the bundle is built.

## Features

- **Transactional API** — `POST /v1/send` with templates, variables, multiple
  recipients, idempotency keys, scheduled delivery, suppression checks,
  open/click tracking, and RFC 8058 unsubscribe headers.
- **Shared inbox** — multiple inboxes, threaded conversations, people,
  compose/reply, attachments, inbox templates, and multi-step sequences.
- **Inbound mail** — raw RFC-822 ingestion with threading, attachment storage,
  bounce classification, and complaint (ARF) handling.
- **Operations** — domains, API keys with domain scoping, delivery logs, stats,
  suppression lists, webhooks with HMAC signatures, audit log, team invites,
  TOTP two-factor auth, and live WebSocket notifications.
- **Inbox notifications** — personal signed webhooks for all mail or selected
  senders, with durable delivery, retries and history. See [the contract](docs/API.md#inbox-notifications).
- **Remote MCP** — connect a Streamable HTTP client to the [Rust endpoint](docs/API.md#remote-mcp)
  with a live member key and use the 19 named tools for that account's mailboxes.
- **Agent-ready** — a user-bound API key plus a small typed client
  ([`agent/`](agent/README.md)) lets an agent read, reply, label, and poll a
  mailbox. Trust labels describe the sender; they never enforce a policy. A
  two-tool Code Mode MCP server ([`mcp/`](mcp/README.md)) puts the same client
  behind `search` and `execute`.
- **Offline-first** — the default `log` mail driver records every send and logs
  the message, so setup → send → inbox works with no external services.

## Quickstart

```bash
cp .env.example .env          # optional; defaults work out of the box
cargo run

# 1. Create the admin account (first run only)
curl -c jar -X POST localhost:8788/api/setup \
  -H 'content-type: application/json' \
  -d '{"name":"Admin","email":"admin@example.com","password":"password123"}'

# 2. Register a sending domain
curl -b jar -X POST localhost:8788/api/domains \
  -H 'content-type: application/json' -d '{"name":"mail.example.com"}'

# 3. Mint an API key (the raw key is returned once)
curl -b jar -X POST localhost:8788/api/keys \
  -H 'content-type: application/json' \
  -d '{"name":"Local","type":"live","scope":"global"}'

# 4. Send
curl -X POST localhost:8788/v1/send \
  -H 'Authorization: Bearer eflive_…' -H 'content-type: application/json' \
  -d '{"from":"hello@mail.example.com","to":"you@example.com",
       "subject":"Welcome","templateSlug":"welcome",
       "variables":{"name":"Alex","actionUrl":"https://example.com"}}'

# 5. Create a shared inbox and deliver inbound mail to it
curl -b jar -X POST localhost:8788/api/inbox/inboxes \
  -H 'content-type: application/json' -d '{"email":"support@mail.example.com"}'

curl -X POST localhost:8788/api/inbound \
  -H 'content-type: message/rfc822' --data-binary @message.eml
```

Then open <http://localhost:8788> and sign in. With `MAIL_DRIVER=log`,
password-reset links are printed to the server log instead of being emailed.

## Configuration

All settings are environment variables (a `.env` file is loaded when present).

| Variable | Default | Purpose |
| --- | --- | --- |
| `BIND` | `127.0.0.1:8788` | Listen address |
| `DATABASE_URL` | `sqlite://data/emailflare.db?mode=rwc` | SQLite database; created and migrated on start |
| `DATA_DIR` | `data` | Attachments and uploaded bodies |
| `SESSION_SECRET` | random per boot | HS256 secret for `ef_session` cookies; set it in production |
| `PUBLIC_URL` | `http://localhost:8788` | Origin used in tracking, unsubscribe, and reset links |
| `MAIL_DRIVER` | `auto` | `log`, `cloudflare`, or `auto` (Cloudflare when credentials exist) |
| `CF_API_TOKEN` | — | Cloudflare API token (Email Sending + zone read) |
| `CF_ACCOUNT_ID` | — | Cloudflare account id |
| `CF_DAILY_LIMIT` | `1000` | Displayed/reporting limit in stats |
| `TRUST_INBOUND_AUTH_RESULTS` | `0` | Set to `1` for selected-sender alerts only when the authenticated relay supplies trusted MX verdicts |
| `INBOUND_SECRET` | — | If set, `POST /api/inbound` requires `X-EmailFlare-Secret` |
| `AUTO_VERIFY_DOMAINS` | `false` | Treat domains as verified without DNS (local only) |
| `STATIC_DIR` | — | Serve dashboard assets from this directory instead of the embedded bundle |
| `RUST_LOG` | `emailflare=info,tower_http=info` | Log filter |

The checked-in `.env` uses port **8788** because 8787 is commonly taken on dev
machines. Change `BIND` and `PUBLIC_URL` together.

## Documentation

- [API reference](docs/API.md) — every endpoint, payload, and response shape
- [Deployment](docs/DEPLOYMENT.md) — env matrix, systemd, proxy, backups,
  inbound front-ends
- [Trust and labels](docs/TRUST-AND-LABELS.md) — sender authentication, per-inbox
  trust, and why the service does not police instructions
- [Agent access](agent/README.md) — typed client, skill, and mechanical
  fixtures for driving a mailbox from an agent
- [Setting up an agent](docs/AGENT-SETUP.md) — the three dashboard steps, what
  the agent can reach, and how to rotate or revoke its key
- [MCP connections](mcp/README.md) — embedded Rust endpoint or local Node.js client
- [Testing](docs/TESTING.md) — what is covered and how to run the suites
- [Releasing](docs/RELEASING.md) — tag-driven binaries and container images
- [Cloudflare setup](docs/CLOUDFLARE.md) — real delivery, inbound routing,
  and the checklist for testing with live credentials
- [Architecture](docs/ARCHITECTURE.md) — modules, request flow, scheduler,
  storage layout

## Testing

Independent suites:

```bash
# API/functional: 237 black-box checks, fresh database
rm -rf data && AUTO_VERIFY_DOMAINS=1 cargo run   # terminal 1
pip install requests websockets
python3 tests/e2e.py                # terminal 2

# Browser E2E (real Chrome via puppeteer-core)
cd tests/browser && npm install && E2E_BASE=http://127.0.0.1:8788 node ui.js

# Agent client against the same running server
BASE_URL=http://127.0.0.1:8788 node --experimental-strip-types tests/agent-client.mjs

# Personal webhooks and remote MCP, isolated local server
python3 tests/inbox-notifications.py

# Code Mode MCP server (spawns mcp/server.mjs over stdio)
BASE_URL=http://127.0.0.1:8788 node tests/mcp-server.mjs
```

See [docs/TESTING.md](docs/TESTING.md) for the coverage matrix.

## Project layout

```
src/
  main.rs            startup, background scheduler
  config.rs          environment configuration
  db.rs              SQLite pool + migrations
  auth.rs            sessions, API keys, password hashing
  send.rs            send pipeline (templates, suppression, scheduling, tracking)
  mailer.rs          log + Cloudflare Email Sending drivers
  inbound.rs         RFC-822 parsing, threading, bounces, complaints, attachments
  render.rs          template variables, layout wrapper, tracking instrumentation
  webhooks.rs        signed outbound webhooks
  totp.rs            RFC 6238 TOTP + backup codes
  threading.rs       message-id / references threading
  routes/            one module per API area
ui/                  dashboard source; `ui/dist` is embedded at build time
agent/               typed client, skill, and evals for mailbox agents
mcp/                 Code Mode MCP server (search + execute) over the client
migrations/          SQL schema
integrations/        inbound adapters (Cloudflare Worker, Postfix relay)
tests/               functional, browser, agent-client and MCP suites
docs/                API, deployment, testing, Cloudflare, architecture
```

## What is ported

| Area | Upstream | This rebuild |
| --- | --- | --- |
| HTTP API | Hono on Workers | axum 0.8 |
| Database | D1 (SQLite dialect) | SQLite via sqlx, same schema |
| Attachments / raw bodies | R2 | `DATA_DIR` filesystem |
| Rate limits / reset tokens | KV | SQLite tables + in-process limiter |
| Scheduled sends | Queues + cron | tokio background scheduler (15 s tick) |
| Sequences | Queues + cron | same scheduler, `next_at` column |
| Live inbox updates | Durable Object + WebSocket | in-process broadcast + WebSocket |
| Passwords | PBKDF2-SHA256, `$pbkdf2-sha256$v=1$…` | identical format (compatible hashes) |
| Sessions | JWT HS256 cookie | JWT HS256 cookie (`ef_session`) |
| Templates | 50 React Email layouts | 12 seeded HTML templates + generic layout wrapper |
| Dashboard UI | Next.js / React | minimal vanilla-JS SPA (`static/`) |
| TOTP | `worker/inbox/lib/totp.ts` | RFC 6238 SHA-1, 6 digits, 30 s + backup codes |
| Invites | `/api/invites/:token` | admin invite creation, token accept, session on accept |
| Push subscriptions | Web Push (VAPID) | storage + list/delete endpoints (delivery sender not included) |
| Inbound mail | Cloudflare Email Worker | `POST /api/inbound` (raw RFC-822) |

### Deliberate differences

- **Minimal dashboard.** The upstream Next.js UI is not reproduced; `static/`
  is a small vanilla-JS SPA for the core flows (setup/login, forgot/reset
  password, inbox + reply, people, logs, suppressions, stats, domains, keys,
  templates, lists, playground, settings with 2FA + team invites + password
  change, webhooks, audit log, users, and the `/invite?token=…` accept page).
- **Log mail driver by default.** Without Cloudflare credentials, sends are
  recorded in `email_logs` and logged, so the whole flow is testable offline.
  Password-reset links are written to the log in this mode (useful locally;
  switch to the Cloudflare driver in production).
- **Inbound is a webhook**, not a mail server. Point an MTA or Cloudflare Email
  Routing at `POST /api/inbound` with the raw message body. Both adapters ship:
  [`integrations/cloudflare`](integrations/cloudflare/README.md) (Worker) and
  [`integrations/smtp`](integrations/smtp/README.md) (Postfix). Pick one — see
  [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).
- **Web Push delivery is not included** — subscriptions are stored, but sending
  encrypted push payloads needs a VAPID sender.
- **DNS records are guidance**, not provisioning. With Cloudflare credentials
  the zone is looked up, but SPF/DKIM/DMARC records must be created in the
  Cloudflare dashboard (see [docs/CLOUDFLARE.md](docs/CLOUDFLARE.md)).

## License

The upstream project is Elastic License 2.0. This reimplementation is provided
for self-hosting and study; check the upstream license before offering it as a
hosted service.
