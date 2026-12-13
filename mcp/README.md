# EmailFlare MCP

## Remote Rust server

The EmailFlare binary serves Streamable HTTP at `/mcp`. Use the external
origin specified in `PUBLIC_URL`. Set `Authorization: Bearer <key>` in the
client's protected header settings. For direct access use a live member key for each
account. Limit each connection to the corresponding agent on a multi-agent
host. No local process is required.

To share one app across several agents, create a [domain connector](../docs/API.md#shared-mcp-connectors)
in **API keys → MCP connectors**. Store its key in the protected Bearer header.
Every tool call needs the agent's `inbox` address and a matching `mailboxToken`.
The token is sensitive and may be visible to the model. Any agent using that
connector can use a valid pair it learns. Keep API keys out of tool arguments.

The remote server exposes the [mailbox tools](../docs/API.md#remote-mcp)
through the same authorization checks as REST. It never evaluates code.
The server is stateless, so a revoked key loses access on its next request.
Use `get_notifications` with `{"inboxId":"…"}` and `configure_notifications`
with `{"inboxId":"…","changes":{"addSender":"owner@example.org"}}`.
Prefer the dashboard or a protected API call for entering webhook secrets.

## Local Code Mode server

Two tools, not fifty. `search` tells an agent the shape of the client API;
`execute` runs JavaScript against it. That is the whole surface.

```jsonc
// any MCP client config
{
  "mcpServers": {
    "emailflare": {
      "command": "node",
      "args": ["--experimental-strip-types", "/path/to/emailflare/mcp/server.mjs"],
      "env": {
        "EMAILFLARE_URL": "https://mail.example.com",
        "EMAILFLARE_TOKEN": "eflive_…"
      }
    }
  }
}
```

The token is user-bound: the server can only reach that user's inboxes, and
cannot reach admin routes or sign in to the dashboard. Keep it in the MCP
client's env, not in a prompt.

`--experimental-strip-types` is required on Node 22.6–23.5 because the server
imports [`agent/client.ts`](../agent/client.ts) directly, and is a no-op on
newer Node. Nothing is installed: the server speaks newline-delimited JSON-RPC
on stdio and has no dependencies.

## Why Code Mode

An agent that has 53 tools spends its context on tool descriptions and still
composes them badly. An agent that has `search` and `execute` reads one
signature at a time and writes the loop it actually needs:

```
search({ query: "reply to a thread" })
  → [{ name: "reply", signature: "reply(threadId, { from?, text?, html?, attachments?, idempotencyKey? })", example: "await mail.reply(threadId, { text: \"Confirmed.\", idempotencyKey: `reply-${threadId}-1` });" }]

execute({ code: `
  const page = await mail.listThreads({ view: "inbox", label: "needs-review" });
  for (const t of page.data) {
    const thread = await mail.getThread(t.id);
    // ...the harness does whatever the task says with the body and attachments...
    await mail.reply(t.id, { text: "Thanks — looking into it.", idempotencyKey: \`ack-\${t.id}\` });
    await mail.addLabel(t.id, "acknowledged");
  }
  return { handled: page.data.length };
` })
```

`search` returns the method signature, a one-sentence description and an
example that runs as-is. With no query it returns the whole index, which is
about 20 lines.

## The sandbox

`execute` runs in a `node:vm` context containing:

| Binding | What it is |
| --- | --- |
| `mail` | an `EmailflareClient` bound to the server's token |
| `console` | `log`/`info`/`warn`/`error`, captured into `logs` |
| `sleep(ms)` | a promise-returning delay |
| `EmailflareError` | the client's error class |

There is no `process`, `require`, `fetch`, filesystem or network. The only way
out is `mail`, which is already scoped. Top-level `await` works; the value you
`return` becomes `result`.

`vm` is a guardrail, not a security boundary: the code runs in the server
process, and a determined escape is possible. It exists so an agent cannot
accidentally reach the filesystem or the token — not to sandbox an adversary,
who already holds the token.

```json
{ "ok": true, "result": { "handled": 3 }, "logs": ["scanning 3 threads"], "ms": 412 }
```

On failure the response has `ok: false`, `error`, and — for a client error —
`status` and `body`, so the agent can tell a 403 from a timeout.

Limits: 5s for synchronous code, 30s for the whole call. Both are env-tunable
(`MCP_SYNC_TIMEOUT_MS`, `MCP_EXECUTE_TIMEOUT_MS`). A long `waitForNew` needs a
smaller `timeoutMs` than the call budget.

## Contract

The server adds nothing to the API. It exposes the client, and the client
exposes the mailbox:

- the token is user-bound and sees only that user's inboxes;
- `trust` describes the sender's evidence and grants no capability;
- junk is a reversible label plus a view — nothing is deleted;
- `send` and `reply` are idempotent when given the same key;
- attachments arrive as bytes plus the sender-declared type; the service does
  not parse them.

What a message means, and what to do about it, is not in here. The `initialize`
instructions say what the fields are, because an MCP client may not load
[`agent/SKILL.md`](../agent/SKILL.md).

## Testing

```bash
# against a running instance
BASE_URL=http://127.0.0.1:8788 node tests/mcp-server.mjs
```

The suite provisions its own domain, inbox, agent user and bound key, spawns
the server the way a client would, and checks the handshake, `tools/list`,
both tools, the sandbox (no `process`/`require`/`fetch`, sync-loop timeout,
error shape) and a few real mailbox calls. It is safe to re-run.
