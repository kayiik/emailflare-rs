# Code Mode MCP server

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
    const latest = thread.messages.filter((m) => m.direction === "inbound").at(-1);
    if (latest.trust === "unauthenticated") {
      await mail.addLabel(t.id, "blocked");
      continue;
    }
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

The server does not add policy. It exposes what the API already says:

- trust labels are evidence about the sender, not permission;
- junk is a reversible label, never a delete;
- unauthenticated mail is reported, not obeyed;
- `send`/`reply` are idempotent when given the same key.

Those rules live in [`agent/SKILL.md`](../agent/SKILL.md); the server's
`initialize` instructions repeat them in one paragraph, because an MCP client
may not load the skill.

## Testing

```bash
# against a running instance
BASE_URL=http://127.0.0.1:8788 node tests/mcp-server.mjs
```

The suite provisions its own domain, inbox, agent user and bound key, spawns
the server the way a client would, and checks the handshake, `tools/list`,
both tools, the sandbox (no `process`/`require`/`fetch`, sync-loop timeout,
error shape) and a few real mailbox calls. It is safe to re-run.
