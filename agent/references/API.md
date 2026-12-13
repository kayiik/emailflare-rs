# Client reference

All methods are on `EmailflareClient` (`agent/client.ts`). Errors throw
`EmailflareError` with `status` and the parsed `body`.

## Threads

### `listInboxes()`

The inboxes this token's user is a member of. `id` is what trusted-sender
methods take; `email` is what `from` and the `inbox` filter take.

```ts
const inboxes = await mail.listInboxes();
const id = inboxes.find((i) => i.email === "agent@example.com")?.id;
```

### `listThreads(params?)`

```ts
const page = await mail.listThreads({
  inbox: "agent@example.com",  // optional address filter
  view: "inbox",               // inbox | unread | starred | archived | junk
  label: "needs-review",       // any label slug
  search: "invoice",           // subject, counterparty, body text
  since: "2026-12-01T09:58:12.114Z",
  page: 1,
  limit: 50,
});
```

Returns `{ data, total, page, limit, pages, cursor, hasMore }`. `data` rows
carry `labels` and the usual thread summary fields.

`since` is exclusive and switches ordering to oldest-first, so `cursor` walks
forward through a backlog. Without `since`, newest-first.

### `getThread(id)`

Returns `{ person, thread, messages, attachments, labels, ... }`. Each inbound
message carries:

| Field | Meaning |
| --- | --- |
| `spf`, `dkim`, `dmarc` | verdict token from the topmost `Authentication-Results`, lowercased, or `null` |
| `spam_score` | upstream score, stored only; `null` when absent |
| `trust` | `trusted`, `internal`, `suspicious`, `unauthenticated`, `known`, `unknown` |
| `trust_reason` | `declared`, `internal_domain`, `prior_correspondence`, or `null` |

`null` authentication is "no evidence", not "failed". See `TRUST.md`.

### `counts({ since? })`

`{ unread, starred, junk, perInbox, newSince, since }`. Junk threads are
excluded from `unread`, `starred` and `newSince`; `junk` counts them.

### `waitForNew({ since, timeoutMs, intervalMs, view, inbox, signal })`

Polls `listThreads` until at least one thread appears or the timeout passes.
Returns `{ cursor, threads }`; `threads` is empty on timeout. The cursor is
safe to persist.

## Sending

### `send(input)`

```ts
await mail.send({
  from: "agent@example.com",       // must be one of your inboxes
  to: "alice@example.com",
  subject: "Invoice 42",
  text: "Attached.",
  attachments: [{ filename: "42.pdf", content: "<base64>", type: "application/pdf" }],
  idempotencyKey: "invoice-42-v1",
});
```

Returns `{ ok, id, threadId, personId, cached? }`. Two calls with the same
`idempotencyKey` create one message; the second returns `cached: true`. The
client generates a key when omitted and retries once, with that same key, on a
network error or a 5xx. A 4xx is never retried.

### `reply(threadId, input?)`

Reads the thread, picks the last inbound message, and derives recipient,
`Re:` subject, `In-Reply-To` and `References`. Override `from` when the thread
spans inboxes.

```ts
await mail.reply(threadId, { text: "Confirmed.", idempotencyKey: `reply-${threadId}-1` });
```

## State and labels

| Method | Effect |
| --- | --- |
| `markRead(id)` / `markUnread(id)` | read state for the thread |
| `setState(id, { starred, archived })` | star / archive |
| `listLabels(id)` | `string[]` |
| `addLabel(id, label)` | idempotent; lowercase slug, `a-z0-9._-`, ≤ 40 chars |
| `removeLabel(id, label)` | removes the label |

`junk` is a label. Adding it hides the thread from `inbox`, `unread`,
`starred`, `archived` and `since` results; `view=junk` lists it. Removing it
restores the thread.

## Declarations (trusted senders)

Declarations are per inbox and grant nothing beyond the `trust` label.

```ts
const rows = await mail.trustedSenders(inboxId);
await mail.addTrustedSender(inboxId, {
  sender: "partner.example",          // or "alice@partner.example"
  scope: "domain",                // address | domain
  include_subdomains: false,      // off by default
  reason: "Support partner",
});
await mail.removeTrustedSender(inboxId, rows[0].id);
```

Adding an existing `(sender, scope)` pair updates it. `inboxId` is the inbox
row id, not its address; `listInboxes()` returns both.

## Attachments

```ts
const { filename, contentType, bytes } = await mail.downloadAttachment(attachment.id);
```

`bytes` is a `Uint8Array`, `contentType` is the sender-declared media type, and
`filename` is decoded from `filename*=UTF-8''…` when present, so Unicode names
survive. Attachment metadata (id, filename, content_type, size) is on each
inbound message's `attachments` array. The service does not parse the bytes —
hand `contentType` to whatever you already use for that file type.

## Raw HTTP

The client is a thin wrapper; anything it does can be done directly:

```
GET    /api/inbox/threads
GET    /api/inbox/threads/{id}
GET    /api/inbox/threads/counts
POST   /api/inbox/compose
POST   /api/inbox/threads/{id}/mark-read
POST   /api/inbox/threads/{id}/mark-unread
PATCH  /api/inbox/threads/{id}/state
GET    /api/inbox/threads/{id}/labels
POST   /api/inbox/threads/{id}/labels
DELETE /api/inbox/threads/{id}/labels/{label}
GET    /api/inbox/attachments/{id}
GET    /api/inbox/inboxes/{id}/trusted-senders
POST   /api/inbox/inboxes/{id}/trusted-senders
DELETE /api/inbox/inboxes/{id}/trusted-senders/{senderId}
```

Send `Authorization: Bearer eflive_…`. Compose accepts `Idempotency-Key`.
The full HTTP contract is in `docs/API.md`.
