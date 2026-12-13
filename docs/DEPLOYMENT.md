# Deployment

One static binary, one SQLite file, one writable data directory. The dashboard
is compiled in; Node is a build-time dependency only.

## Prerequisites

- Linux host with a public HTTPS name (or a tunnel), 1 vCPU / 512 MB is enough
- A Cloudflare-managed domain for mail (Email Routing requires the zone)
- For the self-hosted inbound option only: port 25 open and a PTR record

## Build

```bash
cd ui && npm ci && npm run build && cd ..
cargo build --release --locked
install -m 0755 target/release/emailflare /usr/local/bin/emailflare
```

`build.rs` creates an empty `ui/dist` if it is missing, so a checkout without
the dashboard still compiles — it just serves nothing useful. Build the UI
first.

The Docker image and the release binaries need neither Rust nor Node.

### Docker

```bash
docker build -t emailflare .
docker run -d --name emailflare \
  -p 8788:8788 \
  -v emailflare-data:/data \
  -e SESSION_SECRET="$(openssl rand -hex 32)" \
  -e PUBLIC_URL="https://mail.example.com" \
  emailflare
```

Published images live at `ghcr.io/kayiik/emailflare-rs` with `latest`, `0.1`,
and `0.1.0` tags. The image runs as UID 10001, listens on `0.0.0.0:8788`, and
keeps SQLite, attachments, and spilled bodies under `/data`. Upgrade by pulling
the new tag and recreating the container; migrations run on start.

Package visibility follows the repository. For a private repository,
authenticate first:

```bash
echo "$GITHUB_TOKEN" | docker login ghcr.io -u <user> --password-stdin
```

A named volume inherits the image's `/data` ownership. For a bind mount, make
the host directory writable by UID 10001 (`chown 10001:10001 /srv/emailflare`).

### Prebuilt binaries

Releases attach static Linux binaries (x86_64 and aarch64 musl), a universal
macOS binary, a Windows x86_64 binary, and `SHA256SUMS`. The Linux binaries need
no libc or runtime packages, so they also work on Alpine and minimal hosts. The
macOS binary is unsigned; if Gatekeeper quarantines it, run
`xattr -d com.apple.quarantine emailflare`.

## Configuration

Everything is environment variables; there is no config file.

| Variable | Required | Notes |
|---|---|---|
| `SESSION_SECRET` | **yes** | 32+ random bytes. Without it a new secret is generated per boot and every restart logs everyone out. |
| `PUBLIC_URL` | **yes** | `https://mail.example.com`. Baked into reset, invite, tracking and unsubscribe links. |
| `BIND` | yes | `127.0.0.1:8788` behind a proxy. `0.0.0.0:8788` only if the proxy is on another host. |
| `DATA_DIR` | yes | `data` by default. Holds SQLite, attachments and spilled bodies. Must be writable by the service user. |
| `DATABASE_URL` | no | Defaults to `sqlite://data/emailflare.db?mode=rwc`. Absolute: `sqlite:///var/lib/emailflare/emailflare.db?mode=rwc`. |
| `INBOUND_SECRET` | if inbound is public | Shared secret for `POST /api/inbound`. Without it anyone who finds the URL can inject mail. |
| `MAIL_DRIVER` | no | `auto` (default), `log`, `cloudflare`. `auto` picks Cloudflare when both CF values are set, otherwise `log`. |
| `CF_API_TOKEN` | to send | Token with Email Sending permission. |
| `CF_ACCOUNT_ID` | to send | Cloudflare account id. |
| `CF_DAILY_LIMIT` | no | Dashboard display only (default `1000`). It does not throttle sends. |
| `AUTO_VERIFY_DOMAINS` | no | `1` skips DNS verification. Development only. |
| `SETUP_TOKEN` | first run | When set, `POST /api/setup` requires it. |
| `TRUST_PROXY` | behind a proxy | `1` trusts `cf-connecting-ip` / `x-forwarded-for` for rate limits and audit. |
| `API_KEY_RPM` | no | Per-key request budget for account-bound keys on `/api/*` (default `600`, `0` disables). Counted per key, per process; a restart resets it. |

`MAIL_DRIVER=log` simulates delivery with a local ID. It never delivers mail
or writes reset links to the service log. Password recovery requires a verified
sender domain and a configured Cloudflare driver.

## Inbound mail: choose one

Both adapters POST raw RFC-822 to `/api/inbound` with `x-emailflare-secret`.
The app does not know or care which one is in front.

| Option | Use when | Docs |
|---|---|---|
| Cloudflare Worker | default: no port 25, free, Cloudflare absorbs abuse | [`integrations/cloudflare`](../integrations/cloudflare/README.md) |
| SMTP relay (Postfix) | you do not want Cloudflare in the inbound path, and port 25 is open | [`integrations/smtp`](../integrations/smtp/README.md) |
| None | outbound only | inbound is simply not configured |

Run **one** at a time. Two MX targets do not provide failover: Cloudflare
accepts the message and a failed Worker bounces it; it never falls through to a
second MX. The adapters are an exit path and a deploy-time choice.

### Unknown recipients

Inbound mail to an address with no `inboxes` row is rejected with `404`. The
Worker turns that into an SMTP rejection; the Postfix pipe turns it into a DSN
bounce. Mail is never stored invisibly.

## systemd

```ini
# /etc/systemd/system/emailflare.service
[Unit]
Description=EmailFlare
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=emailflare
Group=emailflare
WorkingDirectory=/var/lib/emailflare
EnvironmentFile=/etc/emailflare/emailflare.env
ExecStart=/usr/local/bin/emailflare
Restart=always
RestartSec=2
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ReadWritePaths=/var/lib/emailflare

[Install]
WantedBy=multi-user.target
```

```bash
useradd --system --home /var/lib/emailflare --shell /usr/sbin/nologin emailflare
install -d -o emailflare -g emailflare /var/lib/emailflare /etc/emailflare
chmod 0600 /etc/emailflare/emailflare.env
systemctl enable --now emailflare
```

## Reverse proxy

Caddy gets a certificate and sets the forwarded headers for you:

```caddyfile
mail.example.com {
    reverse_proxy 127.0.0.1:8788
}
```

With nginx, set `proxy_set_header X-Forwarded-For $remote_addr;` and
`TRUST_PROXY=1`. Cookies are host-scoped: use the same hostname for the UI and
the API.

## First run

```bash
curl -X POST https://mail.example.com/api/setup \
  -H 'content-type: application/json' \
  -d '{"name":"Admin","email":"admin@example.com","password":"..."}'
```

Then register the sending domain (`POST /api/domains`), create inboxes, and
mint keys. See [`API.md`](API.md) and [`AGENT-ACCESS.md`](AGENT-ACCESS.md).

Use [account setup](AGENT-SETUP.md) to provision a mailbox and a live
member key. Remote MCP clients use the signed-in account’s own permissions.

## Backups

Keep the complete `DATA_DIR` together, including SQLite, its WAL files,
`attachments/` and `emails/`. Store the matching secrets separately. Protect
the archive as a credential because SQLite contains webhook signing secrets.
Stop writes before capturing a file-level copy. A SQLite online backup by
itself cannot capture the corresponding attachment files.

## Upgrades

1. Check available disk space for a second copy of the mail table, rebuilt
   indexes and WAL growth. Schedule a quiet window and pause delivery with
   upstream retries enabled.
2. Stop the service and take a consistent snapshot of the data directory.
   Verify it in isolation with the original version, including SQLite integrity,
   a mailbox membership, message and attachment checksum. Block external
   network access on the restored instance to prevent sends and queued callbacks.
3. Rehearse the upgrade on a separate copy. Migration 0008 rebuilds
   `inbox_emails` for per-mailbox deduplication. Migration 0010 rebuilds
   credential and membership tables, removing stale associations. Check
   `PRAGMA integrity_check` and `PRAGMA foreign_key_check` after startup.
4. Upgrade the stopped installation. Verify health, sign-in, mailbox
   isolation and the restored data before resuming writes. Keep selected
   senders disabled until the [inbound trust requirements](API.md#inbox-notifications)
   have been verified for each mail path.

For rollback after migrations, stop the new process and preserve its data
for reconciliation. Restore the original binary, matching secrets and the
entire pre-upgrade snapshot into a fresh directory. Older binaries may
reject later migrations. Reconcile messages received after the snapshot
before bringing the restored instance back online.

## Security checklist

- [ ] `SESSION_SECRET` set, random, stable
- [ ] `PUBLIC_URL` is the real HTTPS origin
- [ ] `INBOUND_SECRET` set and shared only with the adapter
- [ ] `BIND` on loopback, proxy in front
- [ ] `TRUST_PROXY=1` only when a proxy you control sets the headers
- [ ] `SETUP_TOKEN` set until the admin exists
- [ ] `AUTO_VERIFY_DOMAINS` **not** set
- [ ] Admin password changed from the setup value
- [ ] `/api/inbound` reachable but not indexed or advertised

## Known limits

- **One instance.** SQLite is single-writer; do not run two replicas against
  the same file or a shared volume.
- Read/star/archive state is per thread, not per user. Fine for a dedicated
  agent mailbox, surprising for a shared human one.
- No custom folders or labels, no drafts or approvals, no MCP server.
- No built-in spam classifier: the score is recorded, not enforced. Reject at
  the Worker, or run a milter on the SMTP path.
- 25 MiB per inbound message; 50 recipients per outbound message (Cloudflare).
- Outbound is Cloudflare Email Sending only. There is no SMTP submission port.
