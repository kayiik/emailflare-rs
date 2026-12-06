---
name: emailflare
description: Read, send, label, and file mail from an emailflare mailbox with a user-bound API key. Use when an agent has an emailflare inbox, a token, and a task like "check the inbox", "reply to the last message", "file this as junk", or "watch for new mail".
---

# emailflare

You are a member of one or more mailboxes on an emailflare instance. The API
does what a mail client does: list threads, read a thread, send and reply, mark
read/star/archive, label, and move a thread to junk.

The service is storage and transport. It does not read message bodies, parse
attachments, or decide what mail means — that is your existing toolset's job.
This document only describes the surface.

## Setup

```ts
import { EmailflareClient } from "./client.ts";

const mail = new EmailflareClient({
  baseUrl: process.env.EMAILFLARE_URL!,
  token: process.env.EMAILFLARE_TOKEN!,   // eflive_…
});
```

The token belongs to a user. It sees only that user's inboxes, cannot reach
admin routes, and cannot sign in to the dashboard. Never print it, log it, or
put it in a message.

## The loop

```ts
// 1. Is there anything new? `cursor` is your bookmark.
let cursor: string | undefined;

const counts = await mail.counts({ since: cursor });
if (counts.newSince > 0) {
  const page = await mail.listThreads({ since: cursor, limit: 50 });
  cursor = page.cursor;          // persist it; it is exclusive and walks forward

  for (const summary of page.data) {
    const thread = await mail.getThread(summary.id);
    const latest = thread.messages[thread.messages.length - 1];

    // 2. Do the task. `latest` carries the body, the headers, the attachment
    //    metadata and the sender's authentication results.
    await mail.reply(thread.id, {
      text: "Thanks — received.",
      idempotencyKey: `reply-${thread.id}-${latest?.message_id}`,
    });

    // 3. Record what you did, so the next run can tell.
    await mail.addLabel(thread.id, "processed");
    await mail.markRead(thread.id);
  }
}
```

`waitForNew({ since, timeoutMs })` wraps steps 1–2 if you would rather block
than poll.

## Facts about this API

- **Attachments are bytes and a type.** `downloadAttachment` returns the
  filename, the sender-declared `contentType` and a `Uint8Array`. The service
  does not parse, extract or index attachment content; use whatever you already
  use for that file type.
- **Authentication results are tokens, not a verdict.** `spf`, `dkim` and
  `dmarc` are the tokens
  from the topmost `Authentication-Results` header, lowercased, and `null` when
  there is no such header. `trust` is a label the service computes from those
  tokens, this inbox's declarations and its own history. It describes the
  sender; it grants nothing — there is no spam bypass, no access bypass, no
  send right attached to it.
- **Junk is a place, not a delete.** `addLabel(id, "junk")` hides a thread from
  the normal views; `removeLabel(id, "junk")` restores it. Nothing is destroyed
  by this API.
- **Labels are workflow state.** Lowercase slugs (`a-z0-9._-`, 40 chars);
  adding one twice is idempotent. They are the way a run tells a later run what
  it already handled.
- **Retries are safe with the same key.** `send` and `reply` take an
  `idempotencyKey` and return `cached: true` on a replay. Use a new key for a
  new message.
- **`since` is exclusive and oldest-first.** The `cursor` you get back is the
  maximum `last_message_at` in the page. Persist it between runs.

## Read more

- [`references/API.md`](references/API.md) — every method, request and response.
- [`references/TRUST.md`](references/TRUST.md) — the fields, the values, and how
  precedence is computed.
