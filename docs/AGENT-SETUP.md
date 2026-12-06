# Setting up an agent

Three steps, about a minute, all in the dashboard: an account without a login,
an inbox it owns, and a key that is the only way in.

You need admin access, one hosted domain, and the harness that will run the
agent.

## 1. Add the agent

**Team → Add agent.** Give it a name and an address on a domain this instance
hosts, e.g. `agent@yourdomain.com` — that address *is* the mailbox. Leave
**Create the inbox and add the agent** on unless that address already has one.

This creates three things at once:

- a `member` account with `login_disabled: true`. It has a password, but nobody
  knows it and the login route refuses the account anyway;
- the inbox row for the address, with the same routing as any other inbox;
- the membership row that lets the account read that inbox.

If you press the button again with the same address you get the same account
back (`reused: true`), and a missing inbox is created, so a half-finished setup
is fixed by repeating the step. An address that belongs to a person who can
sign in is refused with `409`: an agent is never attached to someone's login.

## 2. Give it a key

**API keys → New API key**, then set **Acts as** to the agent. This is the step
that matters: a key with no user is a send-only credential for `/v1/send` and
cannot read a mailbox at all.

The key is shown once. Copy it then.

## 3. Hand it to the harness

The agent needs two values and one file:

```bash
EMAILFLARE_URL=https://mail.yourdomain.com
EMAILFLARE_TOKEN=eflive_…
```

Point the harness at [`agent/SKILL.md`](../agent/SKILL.md) and
[`agent/client.ts`](../agent/client.ts), or at the MCP server in
[`mcp/`](../mcp/README.md) — the key is the same either way.

A first check that the whole chain works:

```bash
curl -H "Authorization: Bearer $EMAILFLARE_TOKEN" \
  "$EMAILFLARE_URL/api/inbox/inboxes"
```

You should see the mailbox you just created in the list.

## What the agent can and cannot do

Can: read and send from the mailboxes it is a member of, label, star, archive,
move to junk, add or remove a trusted-sender declaration for those inboxes.

Cannot: sign in to the dashboard, reach `/api/admin/*` or `/api/keys`, read an
inbox it is not a member of, send from an address it does not own, change its
own password or TOTP, or manage credentials of any kind.

The account has `access_types: ["inbox"]`. If you also want it to reach the
API-dashboard routes (logs, templates), edit its permissions in **Team** — but
none of that is needed for mail.

## Budget, rotation, revocation

- A bound key gets `API_KEY_RPM` requests per minute (default `600`). Over
  that: `429` with `Retry-After`. The budget is per key, so creating a second
  key for the same agent resets it.
- **Rotate** by creating a new key and revoking the old one; both work for the
  same agent.
- **Revoke** the key to cut the agent off immediately. **Delete** the account
  in **Team** to remove it and its membership; the inbox and its mail stay.
- The inbox a deleted agent owned does not disappear, and any other member can
  read what arrived.

## Doing it without the dashboard

Two calls, both admin session or an admin key:

```bash
curl -b session.txt -H 'content-type: application/json' \
  -d '{"name":"Support agent","email":"agent@yourdomain.com"}' \
  "$BASE/api/admin/agents"
# → {"user":{…,"login_disabled":true},"inboxId":"…","inboxCreated":true,"reused":false}

curl -b session.txt -H 'content-type: application/json' \
  -d "{\"name\":\"Support agent key\",\"type\":\"live\",\"scope\":\"global\",\"userId\":\"$AGENT_ID\"}" \
  "$BASE/api/keys"
# → { "key": "eflive_…", … }
```

`tests/agent-client.mjs` and `tests/rate-limit.mjs` do exactly this, so they
double as executable versions of this page.
