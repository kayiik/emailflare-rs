# Cloudflare setup

The rebuild runs entirely offline with `MAIL_DRIVER=log`. This page covers the
live path: sending through Cloudflare Email Sending and feeding inbound mail to
the inbox.

Two independent pieces:

1. **Outbound** — `MAIL_DRIVER=cloudflare` calls the Email Sending API.
2. **Inbound** — a Cloudflare Email Routing worker forwards raw messages to
   `POST /api/inbound`.

You can enable either one alone.

## 1. Credentials

Create a Cloudflare API token with:

- **Account → Email Sending → Edit** (send mail for the account)
- **Zone → Zone → Read** (resolve the zone for a domain)

Copy the account id from the dashboard URL or the account overview.

```dotenv
MAIL_DRIVER=cloudflare
CF_API_TOKEN=...
CF_ACCOUNT_ID=...
PUBLIC_URL=https://mail.example.com
SESSION_SECRET=<long random string>
```

`MAIL_DRIVER=auto` (the default) switches to Cloudflare automatically when both
`CF_API_TOKEN` and `CF_ACCOUNT_ID` are present. Set it explicitly in production
so a missing variable fails loudly instead of silently falling back to `log`.

Check the effective configuration:

```bash
curl -b jar http://127.0.0.1:8788/api/cloudflare/status
```

```json
{ "configured": true, "mailDriver": "cloudflare", "cfDailyLimit": 1000 }
```

## 2. Sending domain

The sender domain must be onboarded for Email Sending in the Cloudflare
dashboard (Email → Email Sending → Domains). Add the SPF, DKIM, and DMARC
records Cloudflare shows there.

In this app:

```bash
curl -b jar -X POST localhost:8788/api/domains \
  -H 'content-type: application/json' \
  -d '{"name":"mail.example.com","zoneName":"example.com"}'
```

- With credentials, the zone is looked up and stored as `cf_zone_id`.
- `POST /api/domains/{id}/verify` succeeds only when the zone is found (or when
  `AUTO_VERIFY_DOMAINS=1`).
- `GET /api/domains/{id}/dns` returns suggested records. They are **guidance**:
  real DKIM values come from the Cloudflare dashboard and are not provisioned
  by this app.

Sending from a domain that is not verified/onboarded returns the Cloudflare
error message in the `502`/`400` response and is recorded in `email_logs` as
`failed`.

## 3. Inbound mail

Email Routing cannot POST to an HTTP endpoint directly: a routing rule targets
either a verified mailbox or an Email Worker. The Worker adapter in
[`integrations/cloudflare`](../integrations/cloudflare/README.md) is that
target. It forwards the raw RFC-822 body, sends the SMTP envelope recipient as
`x-emailflare-rcpt`, and rejects at a spam threshold.

Set a shared secret on the app:

```dotenv
INBOUND_SECRET=<long random string>
```

Deploy the adapter with `EMAILFLARE_INBOUND_URL` and
`EMAILFLARE_INBOUND_SECRET`, then point one **catch-all** rule at it. A
catch-all must be defined on the zone apex, but it also receives mail for every
subdomain in the zone that has no literal rule — so `agent1@mail.example.com`
needs no per-address rule.

Cloudflare injects `X-Cf-Spamh-Score` (0-5) but does not reject for you. The
adapter rejects at `SPAM_REJECT_SCORE` (default 5) with a real SMTP rejection;
below it the score is stored on the message as `spam_score`.

Create the inbox first so the recipient address exists — mail to an address with
no inbox is rejected with `404` rather than stored invisibly:

```bash
curl -b jar -X POST localhost:8788/api/inbox/inboxes \
  -H 'content-type: application/json' \
  -d '{"email":"support@example.com","displayName":"Support"}'
```

Then add a Cloudflare Email Routing rule that sends `support@example.com` to the
worker. The app threads the message, stores attachments under `DATA_DIR`,
updates the person, and emits a WebSocket `new_email` event.

`POST /api/inbox/inboxes/{id}/routing` reports whether credentials are present.
It does **not** create the Cloudflare routing rule; do that in the dashboard.

## 4. Bounces and complaints

The inbound parser recognises:

- DSN / bounce reports (`multipart/report`, “Delivery Status Notification”,
  “Undelivered Mail”, …) → recipient suppressed as `hard_bounce`/`soft_bounce`
- ARF complaints (`report-type=feedback-report`, “complaint”/“abuse” senders)
  → recipient suppressed as `complaint`

Route the abuse/postmaster mailbox to the worker (or forward those reports to
`/api/inbound`) so suppression happens automatically.

## 5. Live test checklist

Use this when credentials are available.

```bash
# 0. Fresh database, real config
rm -rf data && MAIL_DRIVER=cloudflare cargo run

# 1. Setup + domain + key
curl -c jar -X POST localhost:8788/api/setup -H 'content-type: application/json' \
  -d '{"name":"Admin","email":"admin@example.com","password":"password123"}'
curl -b jar -X POST localhost:8788/api/domains -H 'content-type: application/json' \
  -d '{"name":"mail.example.com","zoneName":"example.com"}'
curl -b jar -X POST localhost:8788/api/keys -H 'content-type: application/json' \
  -d '{"name":"Live","type":"live","scope":"global"}'

# 2. Send to a mailbox you control
curl -X POST localhost:8788/v1/send \
  -H "Authorization: Bearer eflive_…" -H 'content-type: application/json' \
  -d '{"from":"hello@mail.example.com","to":"you@example.com",
       "subject":"Cloudflare live test","text":"It works"}'
```

Verify:

- [ ] Response `200` with a real `cfId` (not `local-…`)
- [ ] Message arrives; inspect headers for SPF/DKIM/DMARC pass
- [ ] `GET /api/logs` shows `status: "sent"` and the same `cf_message_id`
- [ ] A **test** key still returns a local `cfId` and does not call Cloudflare
- [ ] Sending from an unverified domain returns the Cloudflare error and logs
      `status: "failed"`
- [ ] `track: true` rewrites links to `PUBLIC_URL` and records opens/clicks
- [ ] `listId` adds `List-Unsubscribe` headers pointing at `PUBLIC_URL`
- [ ] Inbound: send mail to the routed inbox, confirm the thread appears and
      the WebSocket event fires
- [ ] Bounce: send to a known-bad address, route the DSN back, confirm the
      recipient appears under suppressions
- [ ] Restart the server and confirm data survives (SQLite + `DATA_DIR`)

## 6. Operational notes

- **PUBLIC_URL must be the public HTTPS origin.** Tracking pixels, click
  redirects, unsubscribe links, and reset links are built from it.
- **Set SESSION_SECRET.** Otherwise every restart invalidates sessions.
- **Protect `/api/inbound`.** Without `INBOUND_SECRET` anyone who can reach the
  endpoint can inject mail.
- **Back up `data/`.** It contains the SQLite database, attachments, and raw
  bodies.
- **Rate limiting is local** (100 sends/minute per API key, 20 login attempts/
  minute per IP). `CF_DAILY_LIMIT` is reporting-only.
- **Cloudflare errors are surfaced**, not retried: a failed send is recorded in
  `email_logs` with the upstream message. Retry from your application or build a
  queue on top.

## 7. Troubleshooting

| Symptom | Likely cause |
| --- | --- |
| `Cloudflare credentials are not configured` | `MAIL_DRIVER=cloudflare` but token/account missing |
| `configured: false` in status | empty or whitespace env vars; restart after editing `.env` |
| `401`/`403` from Cloudflare | token lacks Email Sending or Zone Read permission |
| `Could not verify domain` | zone not found by name, or `zoneName` is wrong |
| `502` with “Suppressed: …” | recipient is on the suppression list; remove it first |
| Inbound `404`/`400` | recipient has no matching inbox, or the worker posts a parsed body instead of raw RFC-822 |
| Inbound `401` | `X-EmailFlare-Secret` missing or does not match `INBOUND_SECRET` |
| Links point at `localhost` | `PUBLIC_URL` is still the default |
