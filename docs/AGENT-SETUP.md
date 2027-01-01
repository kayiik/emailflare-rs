# Setting up an agent

An agent is not a separate kind of thing here: it is an ordinary account, the
mailbox that account belongs to, and an API key bound to it. Three steps in the
dashboard, about a minute.

You need admin access, one hosted domain, and the harness that will run the
agent.

## 1. Add the account

**Team → Add account.** Give it a name and an address on a domain this instance
hosts, e.g. `agent@yourdomain.com` — that address becomes the mailbox. Leave
**Create the mailbox and add this account** on unless that address already has
one.

This creates three things at once:

- a `member` account with `login_disabled: true`. It has a password, but nobody
  knows it and the login route refuses the account anyway;
- the mailbox row for the address, with the same routing as any other mailbox;
- the membership row that lets the account read that mailbox.

An address that already has an account is refused with `409`. The account may
belong to a person, and setup should never take one over. An existing empty
mailbox can be reused. For an address with prior messages, contacts or
trust declarations, turn off mailbox creation. Review the history before
explicitly adding the new account under **Inbox → Settings**.

## 2. Give it a key

**API keys → New API Key**, then set **Acts as** to the account. This is the
step that matters: a key with no account is a send-only credential for
`/v1/send` and cannot read a mailbox at all.

The key is shown once. Copy it then.

## 3. Hand it to the harness

For remote access add a Streamable HTTP MCP connection at
`https://mail.yourdomain.com/mcp` with the live account key in the Bearer
header. Limit the connection to the intended agent. See [remote MCP](API.md#remote-mcp)
and [inbox notifications](API.md#inbox-notifications).

For one server-side app shared by several agents, use a
[shared MCP connector](API.md#shared-mcp-connectors) with one mailbox token
per inbox and member. The connector key goes in the protected header.
Tool arguments can be visible to your model provider, so only use this
mode if that is acceptable.

EmailFlare also supports an opt-in [signed connector](API.md#signed-shared-connectors)
for callers that can produce a short-lived Ed25519 proof for each tool call.
Public keys are registered through the admin API for one member and mailbox.
Existing account-key and mailbox-token configurations continue working.
Client signing and harness configuration are separate setup decisions.

**Held from production use:** do not create a production signed connector
until a client signer has passed an interop test against the signed
contract in [API.md](API.md#signed-shared-connectors). Signed mode is
available on the server; it is not yet usable end to end.

For the local client, use these environment variables:

```bash
EMAILFLARE_URL=https://mail.yourdomain.com
EMAILFLARE_TOKEN=eflive_…
```

Point the harness at [`agent/SKILL.md`](../agent/SKILL.md) and
[`agent/client.ts`](../agent/client.ts), or at the MCP server in
[`mcp/`](../mcp/README.md) — these local options use the regular API key.

A first check that the whole chain works:

```bash
curl -H "Authorization: Bearer $EMAILFLARE_TOKEN" \
  "$EMAILFLARE_URL/api/inbox/inboxes"
```

You should see the mailbox you just created in the list.

## What the agent can and cannot do

Can: read and send from the mailboxes it is a member of, label, star, archive,
move to junk, add or remove a trusted-sender declaration for those mailboxes.

Cannot: sign in to the dashboard, reach `/api/admin/*` or `/api/keys`, read a
mailbox it is not a member of, send from an address it does not own, change its
own password or TOTP, or manage credentials of any kind.

The account has `access_types: ["inbox"]`. If you also want it to reach the
API-dashboard routes (logs, templates), edit its permissions in **Team** — but
none of that is needed for mail.

## Budget, rotation, revocation

- A bound key gets `API_KEY_RPM` requests per minute (default `600`). Over
  that: `429` with `Retry-After`. The budget is per key, so creating a second
  key for the same account resets it.
- **Rotate** by creating a new key and revoking the old one; both work for the
  same account.
- **Revoke** the key to cut the agent off immediately. **Delete** the account
  in **Team** to remove it and its membership; the mailbox and its mail stay.
- The mailbox a deleted account owned does not disappear, and any other member
  can read what arrived.

## Doing it without the dashboard

Two calls, both with an admin session or an admin key:

```bash
curl -b session.txt -H 'content-type: application/json' \
  -d '{"name":"Support agent","email":"agent@yourdomain.com","userType":"member","accessTypes":["inbox"],"loginDisabled":true,"createInbox":true}' \
  "$BASE/api/admin/users"
# → {"id":"…","login_disabled":true,"inboxId":"…","inboxCreated":true,…}

curl -b session.txt -H 'content-type: application/json' \
  -d "{\"name\":\"Support agent key\",\"type\":\"live\",\"scope\":\"global\",\"userId\":\"$ACCOUNT_ID\"}" \
  "$BASE/api/keys"
# → { "key": "eflive_…", … }
```

`tests/agent-client.mjs` and `tests/rate-limit.mjs` do the same thing, so they
double as executable versions of this page.
