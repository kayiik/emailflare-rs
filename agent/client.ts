// A small, dependency-free client for one emailflare mailbox.
//
// The client is deliberately task-shaped, not a REST mirror: list, read,
// reply, label, and poll. Every method maps to a documented endpoint in
// `references/API.md`. It runs on Node 22 (`--experimental-strip-types`),
// Deno, Bun, and any bundler that understands TypeScript.
//
// Authentication is a user-bound API key:
//
//   const mail = new EmailflareClient({
//     baseUrl: "https://mail.example.com",
//     token: process.env.EMAILFLARE_TOKEN!,
//   });
//
// The token sees only the inboxes that user is a member of. It cannot reach
// admin routes and cannot sign in to the dashboard.

// ── Types ────────────────────────────────────────────────────────────────────

/** Computed per message; identity evidence, never a permission. */
export type TrustLabel =
  | "trusted"
  | "internal"
  | "suspicious"
  | "unauthenticated"
  | "known"
  | "unknown";

export type TrustReason = "declared" | "internal_domain" | "prior_correspondence" | null;

export type ThreadView = "inbox" | "unread" | "starred" | "archived" | "junk";

/** Verdict tokens from the topmost Authentication-Results header, or null. */
export type AuthVerdict = string | null;

export interface ThreadSummary {
  id: string;
  thread_id: string;
  inbox_address: string;
  counterparty_email: string;
  counterparty_name: string | null;
  person_id: string | null;
  subject: string;
  latest_snippet: string | null;
  last_message_at: string;
  unread_count: number;
  total_count: number;
  is_starred: boolean;
  is_archived: boolean;
  labels: string[];
}

export interface Attachment {
  id: string;
  filename: string;
  content_type: string;
  size: number;
}

export interface ThreadMessage {
  id: string;
  direction: "inbound" | "outbound";
  person_id: string;
  from: string;
  to: string;
  inbox_address: string;
  thread_id: string;
  subject: string;
  body_html: string | null;
  body_text: string | null;
  body_r2_key: string | null;
  message_id: string | null;
  in_reply_to: string | null;
  references: string | null;
  spf: AuthVerdict;
  dkim: AuthVerdict;
  dmarc: AuthVerdict;
  spam_score: number | null;
  trust?: TrustLabel;
  trust_reason?: TrustReason;
  is_read: number;
  status?: string;
  timestamp: string;
  attachments: Attachment[];
}

export interface ThreadPerson {
  id: string | null;
  email: string | null;
  name: string | null;
  inbox_address: string | null;
  unread_count: number;
  total_count: number;
  last_email_at: string | null;
}

export interface ThreadDetail {
  id: string;
  thread_id: string;
  labels: string[];
  person: ThreadPerson;
  thread: ThreadMessage[];
  messages: ThreadMessage[];
  attachments: Attachment[];
  is_starred: boolean;
  is_archived: boolean;
  total: number;
  page: number;
  limit: number;
  pages: number;
}

export interface ThreadPage {
  data: ThreadSummary[];
  total: number;
  page: number;
  limit: number;
  pages: number;
  cursor?: string;
  hasMore?: boolean;
}

export interface Counts {
  unread: number;
  starred: number;
  junk: number;
  perInbox: Record<string, number>;
  newSince: number;
  since: string | null;
}

export interface Inbox {
  id: string;
  email: string;
  display_name: string | null;
  mode: string;
  routing: { configured: boolean; error: string | null };
  created_at: string;
}

export interface TrustedSender {
  id: string;
  sender: string;
  scope: "address" | "domain";
  include_subdomains: boolean;
  reason: string | null;
  added_by: string | null;
  added_at: string;
}

export interface ListThreadsParams {
  inbox?: string;
  search?: string;
  view?: ThreadView;
  label?: string;
  since?: string;
  page?: number;
  limit?: number;
}

export interface NotificationPreferences {
  mode: "off" | "all" | "selected";
  origin: string | null;
  authenticatedInbound: boolean;
  senders: string[];
}

export interface NotificationChanges {
  mode?: NotificationPreferences["mode"];
  url?: string;
  secret?: string;
  senders?: string[];
  addSender?: string;
  removeSender?: string;
}

export interface NotificationDelivery {
  id: string;
  emailId: string | null;
  status: "pending" | "delivered" | "failed" | "cancelled";
  attempts: number;
  lastStatus: number | null;
  createdAt: number;
}

export interface SendInput {
  from: string;
  to: string;
  subject: string;
  text?: string;
  html?: string;
  personId?: string;
  inReplyTo?: string;
  references?: string;
  attachments?: Array<{ filename: string; content: string; type?: string }>;
  /**
   * Safe-retry key. Two calls with the same key create at most one message.
   * Generated automatically when omitted; pass your own to retry across
   * process restarts.
   */
  idempotencyKey?: string;
}

export interface ReplyInput {
  /** Defaults to the inbox that received the last inbound message. */
  from?: string;
  text?: string;
  html?: string;
  attachments?: Array<{ filename: string; content: string; type?: string }>;
  idempotencyKey?: string;
}

export interface SendResult {
  ok: boolean;
  id: string;
  threadId: string;
  personId: string;
  cached?: boolean;
}

export interface DownloadedAttachment {
  filename: string;
  contentType: string;
  bytes: Uint8Array;
}

export interface ClientOptions {
  baseUrl: string;
  token: string;
  /** Override for tests or a non-global fetch. */
  fetch?: typeof fetch;
  /** Per-request timeout. Default 30s. */
  timeoutMs?: number;
  userAgent?: string;
}

export interface WaitForNewOptions {
  /** Cursor from a previous `waitForNew` or `counts`. */
  since?: string;
  /** Stop after this long. Default 60s. */
  timeoutMs?: number;
  /** Poll interval. Default 5s. */
  intervalMs?: number;
  /** Optional view filter, e.g. "inbox". */
  view?: ThreadView;
  inbox?: string;
  signal?: AbortSignal;
}

export interface WaitForNewResult {
  cursor: string | null;
  threads: ThreadSummary[];
}

export class EmailflareError extends Error {
  readonly status: number;
  readonly body: unknown;

  constructor(status: number, body: unknown, message?: string) {
    super(message ?? `emailflare request failed with ${status}`);
    this.name = "EmailflareError";
    this.status = status;
    this.body = body;
  }
}

// ── Client ───────────────────────────────────────────────────────────────────

export class EmailflareClient {
  readonly baseUrl: string;
  readonly #token: string;
  readonly #fetch: typeof fetch;
  readonly #timeoutMs: number;
  readonly #userAgent: string;

  constructor(options: ClientOptions) {
    if (!options.baseUrl) throw new Error("baseUrl is required");
    if (!options.token) throw new Error("token is required");
    let baseUrl = options.baseUrl;
    while (baseUrl.endsWith("/")) baseUrl = baseUrl.slice(0, -1);
    this.baseUrl = baseUrl;
    this.#token = options.token;
    this.#fetch = options.fetch ?? globalThis.fetch;
    if (!this.#fetch) throw new Error("no fetch implementation available");
    this.#timeoutMs = options.timeoutMs ?? 30_000;
    this.#userAgent = options.userAgent ?? "emailflare-agent/0.1";
  }

  // ── Reading ────────────────────────────────────────────────────────────────

  /**
   * The inboxes this token's user is a member of. Use `id` for declarations
   * (trusted senders); `email` is what goes in `from` and `inbox` filters.
   */
  listInboxes(): Promise<Inbox[]> {
    return this.#request<Inbox[]>("GET", "/api/inbox/inboxes");
  }

  /** Threads, newest first unless `since` is set (then oldest first). */
  listThreads(params: ListThreadsParams = {}): Promise<ThreadPage> {
    return this.#request<ThreadPage>("GET", "/api/inbox/threads", {
      query: {
        inbox: params.inbox,
        search: params.search,
        view: params.view,
        label: params.label,
        since: params.since,
        page: params.page,
        limit: params.limit,
      },
    });
  }

  /** One thread with every message, attachment and label. */
  getThread(threadId: string): Promise<ThreadDetail> {
    return this.#request<ThreadDetail>(
      "GET",
      `/api/inbox/threads/${encodeURIComponent(threadId)}`,
    );
  }

  /** Cheap "is there anything new?" call. */
  counts(params: { since?: string } = {}): Promise<Counts> {
    return this.#request<Counts>("GET", "/api/inbox/threads/counts", {
      query: { since: params.since },
    });
  }

  /**
   * Poll until something arrives or the timeout passes. Returns the new
   * cursor; feed it into the next call so nothing is read twice.
   */
  async waitForNew(options: WaitForNewOptions = {}): Promise<WaitForNewResult> {
    const deadline = Date.now() + (options.timeoutMs ?? 60_000);
    const interval = options.intervalMs ?? 5_000;
    let cursor = options.since ?? null;

    for (;;) {
      options.signal?.throwIfAborted();
      const page = await this.listThreads({
        since: cursor ?? undefined,
        view: options.view,
        inbox: options.inbox,
        limit: 50,
      });
      if (page.data.length > 0) {
        return { cursor: page.cursor ?? cursor, threads: page.data };
      }
      cursor = page.cursor ?? cursor;
      if (Date.now() + interval > deadline) {
        return { cursor, threads: [] };
      }
      await sleep(interval, options.signal);
    }
  }

  // ── Sending ────────────────────────────────────────────────────────────────

  /**
   * Send a new message. Safe to retry: the client sends an Idempotency-Key and
   * retries once on a network error or 5xx with the same key.
   */
  async send(input: SendInput): Promise<SendResult> {
    const key = input.idempotencyKey ?? randomKey();
    const body = {
      from: input.from,
      to: input.to,
      subject: input.subject,
      text: input.text,
      html: input.html,
      personId: input.personId,
      inReplyTo: input.inReplyTo,
      references: input.references,
      attachments: input.attachments,
    };
    return this.#request<SendResult>("POST", "/api/inbox/compose", {
      body,
      headers: { "idempotency-key": key },
      retry: 1,
    });
  }

  /**
   * Reply in a thread. Derives recipient, subject, In-Reply-To and References
   * from the last inbound message, so the reply threads correctly.
   */
  async reply(threadId: string, input: ReplyInput = {}): Promise<SendResult> {
    const detail = await this.getThread(threadId);
    const inbound = detail.thread.filter((m) => m.direction === "inbound");
    const last = inbound[inbound.length - 1];
    if (!last) throw new Error(`thread ${threadId} has no inbound message to reply to`);
    if (!last.from) throw new Error(`thread ${threadId} has no counterparty address`);

    const from = input.from ?? last.inbox_address;
    const subject = /^\s*re\s*:/i.test(last.subject) ? last.subject : `Re: ${last.subject}`;
    const references = [last.references, last.message_id].filter(Boolean).join(" ") || undefined;

    return this.send({
      from,
      to: last.from,
      subject,
      text: input.text,
      html: input.html,
      personId: last.person_id,
      inReplyTo: last.message_id ?? undefined,
      references,
      attachments: input.attachments,
      idempotencyKey: input.idempotencyKey,
    });
  }

  // ── Workflow state ─────────────────────────────────────────────────────────

  markRead(threadId: string): Promise<{ ok: boolean }> {
    return this.#request<{ ok: boolean }>(
      "POST",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/mark-read`,
    );
  }

  markUnread(threadId: string): Promise<{ ok: boolean }> {
    return this.#request<{ ok: boolean }>(
      "POST",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/mark-unread`,
    );
  }

  setState(
    threadId: string,
    state: { starred?: boolean; archived?: boolean },
  ): Promise<{ ok: boolean }> {
    return this.#request<{ ok: boolean }>(
      "PATCH",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/state`,
      { body: { isStarred: state.starred, isArchived: state.archived } },
    );
  }

  listLabels(threadId: string): Promise<string[]> {
    return this.#request<{ data: string[] }>(
      "GET",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/labels`,
    ).then((r) => r.data);
  }

  addLabel(threadId: string, label: string): Promise<{ ok: boolean; label: string }> {
    return this.#request<{ ok: boolean; label: string }>(
      "POST",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/labels`,
      { body: { label } },
    );
  }

  removeLabel(threadId: string, label: string): Promise<{ ok: boolean; label: string }> {
    return this.#request<{ ok: boolean; label: string }>(
      "DELETE",
      `/api/inbox/threads/${encodeURIComponent(threadId)}/labels/${encodeURIComponent(label)}`,
    );
  }

  // Personal webhooks use this key's account at the selected inbox.
  getNotifications(inboxId: string): Promise<NotificationPreferences> {
    return this.#request("GET", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications`);
  }

  configureNotifications(inboxId: string, changes: NotificationChanges): Promise<NotificationPreferences> {
    return this.#request("PATCH", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications`, { body: changes });
  }

  clearNotifications(inboxId: string): Promise<{ deleted: boolean }> {
    return this.#request("DELETE", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications`);
  }

  testNotifications(inboxId: string): Promise<{ id: string; status: "pending" }> {
    return this.#request("POST", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications/test`);
  }

  notificationHistory(inboxId: string): Promise<NotificationDelivery[]> {
    return this.#request<{ data: NotificationDelivery[] }>(
      "GET", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications/deliveries`,
    ).then((r) => r.data);
  }

  retryNotification(inboxId: string, deliveryId: string): Promise<{ id: string; status: "pending" }> {
    return this.#request(
      "POST", `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/notifications/deliveries/${encodeURIComponent(deliveryId)}/retry`,
    );
  }

  // ── Declarations ───────────────────────────────────────────────────────────

  trustedSenders(inboxId: string): Promise<TrustedSender[]> {
    return this.#request<{ data: TrustedSender[] }>(
      "GET",
      `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/trusted-senders`,
    ).then((r) => r.data);
  }

  addTrustedSender(
    inboxId: string,
    input: {
      sender: string;
      scope?: "address" | "domain";
      include_subdomains?: boolean;
      reason?: string;
    },
  ): Promise<TrustedSender> {
    return this.#request<TrustedSender>(
      "POST",
      `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/trusted-senders`,
      { body: input },
    );
  }

  removeTrustedSender(inboxId: string, senderId: string): Promise<{ deleted: boolean }> {
    return this.#request<{ deleted: boolean }>(
      "DELETE",
      `/api/inbox/inboxes/${encodeURIComponent(inboxId)}/trusted-senders/${encodeURIComponent(senderId)}`,
    );
  }

  // ── Attachments ────────────────────────────────────────────────────────────

  async downloadAttachment(attachmentId: string): Promise<DownloadedAttachment> {
    const response = await this.#raw(
      "GET",
      `/api/inbox/attachments/${encodeURIComponent(attachmentId)}`,
    );
    const disposition = response.headers.get("content-disposition") ?? "";
    // RFC 5987 carries the real name (Unicode, spaces, quotes); the quoted form
    // is the lossy fallback. Prefer the former when both are present.
    const extended = /filename\*\s*=\s*UTF-8''([^;]+)/i.exec(disposition)?.[1];
    const quoted = /filename\s*=\s*"?([^";]+)"?/i.exec(disposition)?.[1];
    const raw = extended ?? quoted;
    return {
      filename: raw ? decodeName(raw) : attachmentId,
      contentType: response.headers.get("content-type") ?? "application/octet-stream",
      bytes: new Uint8Array(await response.arrayBuffer()),
    };
  }

  // ── Transport ──────────────────────────────────────────────────────────────

  async #request<T>(
    method: string,
    path: string,
    options: {
      query?: Record<string, string | number | undefined>;
      body?: unknown;
      headers?: Record<string, string>;
      retry?: number;
    } = {},
  ): Promise<T> {
    let attempt = 0;
    for (;;) {
      try {
        const response = await this.#raw(method, path, options);
        const text = await response.text();
        const body = text ? safeJson(text) : null;
        if (!response.ok) {
          throw new EmailflareError(response.status, body, errorMessage(response.status, body));
        }
        return body as T;
      } catch (error) {
        // A transport failure (no status) or a 5xx is worth one more attempt;
        // a 4xx means the request itself is wrong. Retries reuse the same
        // Idempotency-Key, so a duplicate message cannot be created.
        const status = error instanceof EmailflareError ? error.status : 0;
        const retryable =
          attempt < (options.retry ?? 0) &&
          !isAbort(error) &&
          (status === 0 || status >= 500);
        if (!retryable) throw error;
        attempt += 1;
        await sleep(250 * attempt);
      }
    }
  }

  async #raw(
    method: string,
    path: string,
    options: {
      query?: Record<string, string | number | undefined>;
      body?: unknown;
      headers?: Record<string, string>;
    } = {},
  ): Promise<Response> {
    const url = new URL(this.baseUrl + path);
    for (const [key, value] of Object.entries(options.query ?? {})) {
      if (value !== undefined && value !== null && value !== "") {
        url.searchParams.set(key, String(value));
      }
    }

    const headers: Record<string, string> = {
      authorization: `Bearer ${this.#token}`,
      accept: "application/json",
      "user-agent": this.#userAgent,
      ...options.headers,
    };
    let body: string | undefined;
    if (options.body !== undefined) {
      headers["content-type"] = "application/json";
      body = JSON.stringify(options.body);
    }

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.#timeoutMs);
    try {
      return await this.#fetch(url, {
        method,
        headers,
        body,
        signal: controller.signal,
        redirect: "follow",
      });
    } finally {
      clearTimeout(timer);
    }
  }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(signal.reason);
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(signal?.reason);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function randomKey(): string {
  const c = globalThis.crypto;
  if (c && "randomUUID" in c) return c.randomUUID();
  return `ef-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

function safeJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

function errorMessage(status: number, body: unknown): string {
  if (body && typeof body === "object" && "error" in body) {
    return `emailflare ${status}: ${String((body as { error: unknown }).error)}`;
  }
  return `emailflare ${status}`;
}

function isAbort(error: unknown): boolean {
  return error instanceof Error && error.name === "AbortError";
}

/** RFC 5987 values are percent-encoded; a malformed one keeps its raw text. */
function decodeName(value: string): string {
  try {
    return decodeURIComponent(value.trim());
  } catch {
    return value.trim();
  }
}
