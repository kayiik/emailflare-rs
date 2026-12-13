// The searchable surface of the agent client.
//
// `search` reads this instead of the full reference, so an agent does not need
// `agent/references/API.md` in its context to write a correct call. Keep each
// entry short: a signature, one sentence, and one example that runs as-is.

export const SURFACE = [
  {
    name: "listInboxes",
    kind: "method",
    signature: "listInboxes(): Promise<Inbox[]>",
    description:
      "The inboxes this token's user is a member of: { id, email, display_name, mode, routing, created_at }. Use `id` for trusted-sender declarations; use `email` for the `from` field and the `inbox` filter.",
    example: "const inboxes = await mail.listInboxes();",
    keywords: "inbox list addresses mailbox id from send",
  },
  {
    name: "counts",
    kind: "method",
    signature: "counts({ since?: string }): Promise<Counts>",
    description:
      "Cheap check for new mail. Returns { unread, starred, junk, perInbox, newSince, since }. Junk threads are excluded from unread, starred and newSince.",
    example: "const c = await mail.counts({ since: cursor });",
    keywords: "unread new arrived poll count junk",
  },
  {
    name: "listThreads",
    kind: "method",
    signature:
      "listThreads({ inbox?, search?, view?, label?, since?, page?, limit? }): Promise<ThreadPage>",
    description:
      "Threads, newest first, unless `since` is set (then oldest first and `cursor` walks forward). `view` is inbox|unread|starred|archived|junk. `label` filters on a label slug. `search` matches subject, counterparty and body.",
    example:
      'const page = await mail.listThreads({ view: "inbox", label: "needs-review", limit: 50 });',
    keywords: "list search folder inbox filter page cursor since",
  },
  {
    name: "getThread",
    kind: "method",
    signature: "getThread(id: string): Promise<ThreadDetail>",
    description:
      "One thread with every message, attachment and label. Inbound messages carry spf/dkim/dmarc, spam_score, trust and trust_reason.",
    example: "const t = await mail.getThread(summary.id);",
    keywords: "read thread messages attachments trust dmarc",
  },
  {
    name: "waitForNew",
    kind: "method",
    signature:
      "waitForNew({ since?, timeoutMs?, intervalMs?, view?, inbox?, signal? }): Promise<{ cursor, threads }>",
    description:
      "Polls listThreads until a thread appears or the timeout passes (threads is empty on timeout). Persist the returned cursor. The default timeout is 60s; pass a smaller one when the caller has its own deadline.",
    example: "const { cursor, threads } = await mail.waitForNew({ since: cursor, timeoutMs: 20000 });",
    keywords: "poll wait new mail cursor blocking watch",
  },
  {
    name: "send",
    kind: "method",
    signature: "send({ from, to, subject, text?, html?, personId?, inReplyTo?, references?, attachments?, idempotencyKey? }): Promise<SendResult>",
    description:
      "Send a new message from one of your inboxes. Returns { ok, id, threadId, personId, cached? }. Safe to retry with the same idempotencyKey; a replay returns cached: true.",
    example:
      'await mail.send({ from: "agent@example.com", to: "a@b.test", subject: "Hi", text: "Body", idempotencyKey: "greet-1" });',
    keywords: "send compose email new message idempotency retry",
  },
  {
    name: "reply",
    kind: "method",
    signature: "reply(threadId: string, { from?, text?, html?, attachments?, idempotencyKey? }): Promise<SendResult>",
    description:
      "Reply in a thread. Reads the thread, picks the last inbound message, and derives recipient, Re: subject, In-Reply-To and References so the reply threads. Throws when the thread has no inbound message.",
    example:
      'await mail.reply(threadId, { text: "Confirmed.", idempotencyKey: `reply-${threadId}-1` });',
    keywords: "reply answer respond thread idempotency",
  },
  {
    name: "markRead",
    kind: "method",
    signature: "markRead(threadId: string): Promise<{ ok: boolean }>",
    description: "Mark a thread read. markUnread(id) is the inverse.",
    example: "await mail.markRead(threadId);",
    keywords: "read unread state mark",
  },
  {
    name: "markUnread",
    kind: "method",
    signature: "markUnread(threadId: string): Promise<{ ok: boolean }>",
    description: "Mark a thread unread.",
    example: "await mail.markUnread(threadId);",
    keywords: "read unread state mark",
  },
  {
    name: "setState",
    kind: "method",
    signature: "setState(threadId: string, { starred?, archived? }): Promise<{ ok: boolean }>",
    description: "Star or archive a thread. Omitting a field leaves it unchanged.",
    example: "await mail.setState(threadId, { starred: true });",
    keywords: "star archive state",
  },
  {
    name: "listLabels",
    kind: "method",
    signature: "listLabels(threadId: string): Promise<string[]>",
    description: "The labels on a thread, as lowercase slugs.",
    example: "const labels = await mail.listLabels(threadId);",
    keywords: "labels tags list",
  },
  {
    name: "addLabel",
    kind: "method",
    signature: "addLabel(threadId: string, label: string): Promise<{ ok, label }>",
    description:
      "Add a label. Idempotent. The slug is normalized to lowercase a-z0-9._- and capped at 40 chars. `junk` is a label: adding it hides the thread from the normal views.",
    example: 'await mail.addLabel(threadId, "needs-review");',
    keywords: "label tag junk workflow state file",
  },
  {
    name: "removeLabel",
    kind: "method",
    signature: "removeLabel(threadId: string, label: string): Promise<{ ok, label }>",
    description:
      "Remove a label. Removing `junk` restores the thread to the normal views. Nothing is ever deleted.",
    example: 'await mail.removeLabel(threadId, "junk");',
    keywords: "label tag junk restore unfile",
  },
  {
    name: "getNotifications",
    kind: "method",
    signature: "getNotifications(inboxId: string)",
    description: "Get my webhook origin, mode and personal allowed senders.",
    example: "await mail.getNotifications(inboxId);",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "configureNotifications",
    kind: "method",
    signature: "configureNotifications(inboxId: string, changes: NotificationChanges)",
    description: "Set mode (off, all or selected), install url and secret together, replace senders or update one exact address with addSender or removeSender.",
    example: "await mail.configureNotifications(inboxId, { addSender: \"owner@example.com\" });",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "clearNotifications",
    kind: "method",
    signature: "clearNotifications(inboxId: string)",
    description: "Disconnect my webhook and clear the allowlist and history.",
    example: "await mail.clearNotifications(inboxId);",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "testNotifications",
    kind: "method",
    signature: "testNotifications(inboxId: string)",
    description: "Queue a signed email.test event. An unfiltered routine may run.",
    example: "await mail.testNotifications(inboxId);",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "notificationHistory",
    kind: "method",
    signature: "notificationHistory(inboxId: string)",
    description: "Read my most recent 50 webhook deliveries.",
    example: "await mail.notificationHistory(inboxId);",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "retryNotification",
    kind: "method",
    signature: "retryNotification(inboxId: string, deliveryId: string)",
    description: "Retry a failed delivery with the same event ID.",
    example: "await mail.retryNotification(inboxId, deliveryId);",
    keywords: "notifications webhook allowlist delivery",
  },
  {
    name: "trustedSenders",
    kind: "method",
    signature: "trustedSenders(inboxId: string): Promise<TrustedSender[]>",
    description:
      "Declarations for one inbox. A declaration changes the trust label for that inbox only and grants no capability. inboxId is the inbox row id, not its address.",
    example: "const rows = await mail.trustedSenders(inboxId);",
    keywords: "trusted senders declarations allowlist inbox",
  },
  {
    name: "addTrustedSender",
    kind: "method",
    signature:
      'addTrustedSender(inboxId, { sender, scope?: "address"|"domain", include_subdomains?, reason? }): Promise<TrustedSender>',
    description:
      "Declare a sender as trusted for one inbox. Adding an existing (sender, scope) pair updates it; include_subdomains is off by default. The declaration changes the trust label for this inbox only and grants nothing else.",
    example:
      'await mail.addTrustedSender(inboxId, { sender: "partner.example", scope: "domain", reason: "Partner" });',
    keywords: "trusted declaration add allowlist domain",
  },
  {
    name: "removeTrustedSender",
    kind: "method",
    signature: "removeTrustedSender(inboxId: string, senderId: string): Promise<{ deleted: boolean }>",
    description: "Remove a declaration by its row id.",
    example: "await mail.removeTrustedSender(inboxId, row.id);",
    keywords: "trusted declaration remove delete allowlist",
  },
  {
    name: "downloadAttachment",
    kind: "method",
    signature: "downloadAttachment(attachmentId: string): Promise<{ filename, contentType, bytes }>",
    description:
      "Download an attachment. `bytes` is a Uint8Array. Attachment metadata (id, filename, content_type, size) is on each inbound message's attachments array.",
    example: "const file = await mail.downloadAttachment(att.id);",
    keywords: "attachment download file pdf bytes",
  },
  {
    name: "trust",
    kind: "concept",
    signature: "message.trust: 'trusted' | 'internal' | 'suspicious' | 'unauthenticated' | 'known' | 'unknown'",
    description:
      "A label the service computes from the topmost Authentication-Results header, this inbox's declarations and its send history. It grants no capability. Precedence: trusted > internal > suspicious > unauthenticated > known > unknown. null spf/dkim/dmarc means no evidence, not fail.",
    example: 'if (latest.trust === "unauthenticated") await mail.addLabel(id, "needs-review");',
    keywords: "trust dmarc spf dkim authentication evidence suspicious unauthenticated known internal",
  },
  {
    name: "idempotency",
    kind: "concept",
    signature: "idempotencyKey: string",
    description:
      "send and reply accept an Idempotency-Key. The same key returns the first result with cached: true instead of sending twice. Derive it from the thread and the message you are answering, so a retry after a timeout is safe.",
    example: "const key = `reply-${threadId}-${messageId}`;",
    keywords: "idempotency retry duplicate timeout key",
  },
  {
    name: "junk",
    kind: "concept",
    signature: 'addLabel(id, "junk") / removeLabel(id, "junk") / view: "junk"',
    description:
      "Junk is a reversible label plus a view: adding it hides the thread from the normal views, removing it restores it. The service adds an `unauthenticated` label at ingest for failed authentication and never junks on its own.",
    example: 'await mail.addLabel(id, "junk");',
    keywords: "junk spam delete archive reversible",
  },
  {
    name: "cursor",
    kind: "concept",
    signature: "cursor: string",
    description:
      "listThreads returns the maximum last_message_at in the page. Pass it back as `since` to walk forward through a backlog; it is exclusive and ordered oldest-first. Persist it between runs.",
    example: "const next = page.cursor;",
    keywords: "cursor since pagination backlog incremental",
  },
];
