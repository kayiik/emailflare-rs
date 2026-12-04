# SMTP inbound (self-hosted MX)

Use this instead of the Cloudflare Worker when the deployer does not want
Cloudflare in the inbound path. It is the same contract: accept SMTP, POST the
raw RFC-822 message to `/api/inbound`, let the app do everything else.

```
sender MTA --SMTP--> this host (Postfix, port 25)
                         |  pipe, envelope recipient
                         v
                  ef-inbound --POST--> /api/inbound
```

## When to pick this

| | Cloudflare Worker | This |
|---|---|---|
| Port 25 required | no | **yes** (many VPS providers block it) |
| TLS / PTR / spam | Cloudflare's problem | yours |
| Vendor lock-in | 20-line Worker | none |
| BCC / envelope recipient | needs `x-emailflare-rcpt` | native |

If port 25 is blocked on your host, stop here and use
[`../cloudflare`](../cloudflare).

## DNS

| Record | Value |
|---|---|
| `MX mail.example.com` | `10 mail.example.com.` |
| `A mail.example.com` | your server |
| PTR of the server IP | `mail.example.com` |
| `TXT _dmarc` | `v=DMARC1; p=none` (start here) |
| `TXT @` | SPF, only if this host also sends |

Inbound does not strictly need SPF, but the app stores the authentication
results and agents benefit from them. Set a PTR: many senders refuse to deliver
to an IP without one.

## Docker

```bash
cd integrations/smtp
docker compose up -d --build
docker compose logs -f
```

The container writes `/etc/emailflare/inbound.env` (mode 0600, owned by the
`emailflare` user) and Postfix pipes as that user. Nothing else needs the
secret.

Enable STARTTLS by mounting certificates (see `docker-compose.yml`). Without
them Postfix advertises no TLS and large senders may defer.

If the container exits immediately with `exec /entrypoint.sh: no such file or
directory`, the scripts were checked out with CRLF line endings. The image
strips them at build time and `.gitattributes` pins LF, so this only happen if
you copied the files from a Windows share without the repository metadata.

## Bare Postfix

1. Install `postfix` and `curl`.
2. Append [`postfix/master.cf.snippet`](postfix/master.cf.snippet) to
   `/etc/postfix/master.cf`.
3. Merge [`postfix/main.cf.snippet`](postfix/main.cf.snippet) into
   `/etc/postfix/main.cf`, then `postmap /etc/postfix/transport`.
4. Install `ef-inbound` at `/usr/local/bin/ef-inbound` (mode 0755) and create
   the `emailflare` user.
5. Put the URL and secret in `/etc/emailflare/inbound.env` (mode 0600, owned by
   `emailflare`). Postfix does not pass arbitrary environment variables to pipe
   commands, so the file is the reliable path.
6. `postfix check && systemctl reload postfix`.

## Retry semantics

`ef-inbound` maps HTTP to Postfix exit codes:

| Result | Exit | Postfix does |
|---|---|---|
| 2xx | 0 | delivered |
| 4xx (unknown inbox, bad secret) | 67 | permanent failure: bounce |
| 5xx, timeout, connection error | 75 | temporary failure: retry |

One difference from the Worker matters: Postfix has already answered `250` by
the time the pipe runs, so a 4xx produces a **non-delivery report (DSN) to the
envelope sender**, not an inline `550` during the SMTP conversation. The
message is never stored and the sender still learns about it. The Worker, which
runs inside the SMTP transaction, can reject inline with `setReject()`.

That also means the app's spam score cannot reject mail on this path — use a
milter (Rspamd) if you want SMTP-time spam refusal. The app records the score
either way.

## Spam

You own it here. If you run Rspamd or SpamAssassin as a milter, it adds
`X-Spam-Score` / `X-Spamd-Score` and the app stores the leading number — no
relay changes needed. Without a milter, every message is stored with
`spam_score: null`.

The app does not reject on score; it records it. Filtering policy belongs in
your MTA or in the agent's query.

## Limits

- 25 MiB per message (`message_size_limit`), matching Cloudflare and the app's
  request cap.
- One relay domain per container by default. Add more lines to `transport` and
  `relay_domains` for more.
- The app must be reachable over HTTPS with a valid certificate; do not expose
  `/api/inbound` without `INBOUND_SECRET`.
