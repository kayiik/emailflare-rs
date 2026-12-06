# Agent surface

A mailbox an agent can drive: a small typed client, a skill for the agent, and
a fixture or two for the mechanics.

```
agent/
  client.ts        typed client, no dependencies
  example.ts       read-only example
  SKILL.md         the skill an agent loads first
  references/      API and trust fields (progressive disclosure)
  evals/           mechanical fixtures and their schema
```

The surface is access, not judgement. The service stores, threads, and serves
mail; it does not parse bodies or attachments, index content, or decide what a
message means. Whatever the agent already uses to read a document or weigh a
sender is the right tool for that, and it ships with the harness, not here.

Setting up the account, inbox and key is three steps in the dashboard:
[`docs/AGENT-SETUP.md`](../docs/AGENT-SETUP.md).

## Why a client and not a tool list

The REST API is already complete. What an agent gets wrong is not the URL
shape; it is the mechanical parts: a reply sent twice after a timeout, a backlog
skipped because the cursor went the wrong way, a label applied to the wrong
thread, an attachment name mangled on the way out. So the surface here is a
small task-shaped client — list, read, reply, label, poll — plus a description
of the fields it returns.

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
detail: the API surface, and what each authentication and trust field means.

What the agent concludes from a body is the harness's decision and the owner's.
Nothing in this directory encodes one.

## Contract

- The token is user-bound and sees only that user's inboxes. It cannot reach
  admin routes or sign in to the dashboard.
- Trust labels are computed from authentication, declarations and history. They
  grant no capability, and the service enforces no policy on message content.
- Junk is a label plus a view. Nothing is deleted.
- `send` and `reply` accept an idempotency key; reuse it on retry.

The HTTP contract is `docs/API.md`; the trust model is
`docs/TRUST-AND-LABELS.md`.

## MCP

[`../mcp/`](../mcp/README.md) wraps this client in a two-tool Code Mode MCP
server: `search` for the API surface, `execute` for JavaScript with `mail` in
scope. Use it when the harness speaks MCP; use `client.ts` directly when it
does not.
