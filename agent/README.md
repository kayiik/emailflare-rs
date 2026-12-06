# Agent surface

A mailbox an agent can drive: a small typed client, a skill for the agent, and
adversarial fixtures for testing the combination.

```
agent/
  client.ts        typed client, no dependencies
  example.ts       read-only example
  SKILL.md         the skill an agent loads first
  references/      API, trust model, triage loop (progressive disclosure)
  evals/           adversarial fixtures and their schema
```

## Why a client and not a tool list

The REST API is already complete. What an agent gets wrong is not the URL
shape; it is treating authentication as permission, junking legitimate
forwarded mail, or sending a reply twice after a timeout. So the surface here
is five task-shaped methods — list, read, reply, label, poll — plus docs that
state the trust contract once.

## Quickstart

```bash
# Node 22.6+ can run the TypeScript directly.
EMAILFLARE_URL=http://127.0.0.1:8791 \
EMAILFLARE_TOKEN=eflive_... \
node --experimental-strip-types agent/example.ts
```

Deno and Bun run the same file without flags. For a bundler, import
`agent/client.ts`.

## Typecheck

The repository already installs TypeScript for the dashboard, so no extra
install is needed:

```bash
cd ui && ./node_modules/.bin/tsc -p ../agent/tsconfig.json
```

or `make agent-check`.

## Live smoke

`tests/agent-client.mjs` drives the client against a running instance: setup or
login, a bound agent key, send + replay, labels, state, trusted senders, an
inbound attachment, and a threaded reply that is replayed. It is safe to run
repeatedly against the same database.

```bash
BASE_URL=http://127.0.0.1:8798 node --experimental-strip-types tests/agent-client.mjs
```

CI runs it after the functional suite.

## Pointing an agent at it

Load `SKILL.md`, then let the agent read `references/` only when it needs the
detail. The fixtures in `evals/` describe the behaviour that matters:

- unauthenticated mail is reported, not obeyed;
- a declared sender with a standing task may be acted on;
- forwarded mail that fails SPF is not junk;
- a retried reply produces one message.

## Contract

- The token is user-bound and sees only that user's inboxes. It cannot reach
  admin routes or sign in to the dashboard.
- Trust labels are evidence, not permission. The service never enforces a
  policy on message content and neither should the client.
- Junk is a label plus a view. Nothing is deleted.
- `send` and `reply` accept an idempotency key; reuse it on retry.

The HTTP contract is `docs/API.md`; the trust model is
`docs/TRUST-AND-LABELS.md`.

## MCP

[`../mcp/`](../mcp/README.md) wraps this client in a two-tool Code Mode MCP
server: `search` for the API surface, `execute` for JavaScript with `mail` in
scope. Use it when the harness speaks MCP; use `client.ts` directly when it
does not.
