# Cloudflare Email Routing inbound

Email Routing can only deliver to a verified mailbox or a Worker. There is no
HTTP destination, so this Worker is the adapter that turns inbound mail into
`POST /api/inbound`. It is deliberately dumb: score gate, envelope recipient,
size guard, forward.

```
sender --SMTP--> Cloudflare MX --Email Routing rule--> this Worker
                                                          |
                                                          v
                                        POST /api/inbound (raw RFC-822)
```

## Setup

1. Run the app with `INBOUND_SECRET` set and reachable over HTTPS.
2. Set the URL in [`wrangler.toml`](wrangler.toml) (`EMAILFLARE_INBOUND_URL`).
3. Store the secret, never in `wrangler.toml`:

   ```bash
   npx wrangler secret put EMAILFLARE_INBOUND_SECRET
   npx wrangler deploy
   ```

4. In the Cloudflare dashboard, enable Email Routing for the zone. If agent
   addresses live on a subdomain (`agent1@mail.example.com`), add the subdomain
   under Email > Email Routing > Settings → **Add subdomain** so its MX records
   point at Cloudflare.
5. Create one **catch-all** rule (`*@example.com`) pointing at this Worker.

### The catch-all covers subdomains

A catch-all rule must be defined on the zone apex, but it **receives mail for
every subdomain in the zone that has no literal rule**. So one apex catch-all is
enough for `agent1@mail.example.com`, `agent2@mail.example.com`, and so on — you
do not need a rule per address. The 200-rules-per-domain limit only applies if
you choose literal rules.

## Spam

Cloudflare computes a score and injects `X-Cf-Spamh-Score` (0-5, higher is
spammier). It does **not** reject on your behalf for Worker routes. This adapter
rejects at `SPAM_REJECT_SCORE` (default `5`; set `0` to disable) with
`message.setReject()`, which is a real SMTP rejection — the sender gets the
bounce and the app never sees the message.

Start at 5. The docs' example rejects at 2, but that example scores its own
keywords and will bounce legitimate "urgent invoice" mail.

Below the threshold the score is forwarded as `x-emailflare-spam-score` and
stored on the message, so agents can filter without you losing mail.

## Envelope recipient

The Worker sends `message.to` as `x-emailflare-rcpt`. The app prefers it over
the `To:` header, which is what makes BCC and catch-all delivery land in the
right inbox.

## Failure behaviour

| App response | Worker does |
|---|---|
| 2xx | done |
| 4xx (unknown inbox, bad secret) | `setReject()` — permanent bounce |
| 5xx / network | throws — Cloudflare fails the SMTP transaction, sender retries |

A missing URL or secret also rejects rather than dropping mail.

The adapter emits a fixed `operation=inbound_mail` and a failure class for
missing bindings, message read failures, transport failures, a confirmed
inbound secret mismatch, or an upstream failure. It leaves ordinary recipient
and policy rejections quiet. No message, address, URL, header, credential,
response body or raw exception is included in those diagnostics.

## Limits

- 25 MiB per message, matching Cloudflare and the app.
- 200 literal routing rules per domain, 200 verified destination addresses per
  account, 30 Email Routing domains per zone. A single catch-all uses one rule.
- Workers Free gives the handler 10 ms CPU; copying a 25 MiB message is the case
  most likely to trip `EXCEEDED_CPU`. Workers Paid removes that concern.

## Test

```bash
cd integrations/cloudflare
npm test          # node --test, no dependencies
```

The tests fake the Email Worker message object and `fetch`; they do not need a
Cloudflare account.
