// Live smoke for agent/client.ts.
//
// Runs against an emailflare instance that is already serving. If the instance
// is fresh it creates the admin; otherwise it logs in. Re-running against the
// same database reuses the domain, inbox and agent user, and uses unique
// idempotency keys, so it is safe to repeat.
//
//   BASE_URL=http://127.0.0.1:8798 node --experimental-strip-types tests/agent-client.mjs
//
// CI runs this after tests/e2e.py against the same server.

const BASE = (process.env.BASE_URL ?? process.env.E2E_BASE ?? "http://127.0.0.1:8798").replace(/\/+$/, "");
const { EmailflareClient } = await import(
  new URL("../agent/client.ts", import.meta.url).href
);

const RUN = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
let failures = 0;
const check = (name, ok, detail) => {
  console.log((ok ? "PASS  " : "FAIL  ") + name + (ok ? "" : "  <-- " + (detail ?? "")));
  if (!ok) failures += 1;
};

async function jsonFetch(path, { method = "GET", body, headers = {} } = {}) {
  const res = await fetch(BASE + path, {
    method,
    headers: { "content-type": "application/json", ...headers },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  return { res, data };
}

// 0. Transport, without a server: a 5xx is retried once with the same
// Idempotency-Key, a 4xx is not retried at all.
const seenKeys = [];
let flakyCalls = 0;
const flaky = new EmailflareClient({
  baseUrl: "http://fake.test",
  token: "fake",
  fetch: async (_url, init) => {
    flakyCalls += 1;
    seenKeys.push(init?.headers?.["idempotency-key"]);
    if (flakyCalls === 1) {
      return new Response(JSON.stringify({ error: "upstream" }), { status: 503 });
    }
    return new Response(
      JSON.stringify({ ok: true, id: "x", threadId: "t", personId: "p" }),
      { status: 200, headers: { "content-type": "application/json" } },
    );
  },
});
const retried = await flaky.send({
  from: "a@b.test",
  to: "c@d.test",
  subject: "s",
  text: "t",
  idempotencyKey: "k-1",
});
check("client retries a 5xx once", flakyCalls === 2 && retried.ok === true, flakyCalls);
check(
  "retry reuses the idempotency key",
  seenKeys.length === 2 && seenKeys[0] === "k-1" && seenKeys[1] === "k-1",
  seenKeys.join(","),
);

let strictCalls = 0;
const strict = new EmailflareClient({
  baseUrl: "http://fake.test",
  token: "fake",
  fetch: async () => {
    strictCalls += 1;
    return new Response(JSON.stringify({ error: "bad" }), { status: 400 });
  },
});
let strictError = null;
try {
  await strict.send({ from: "a@b.test", to: "c@d.test", subject: "s", text: "t" });
} catch (error) {
  strictError = error;
}
check(
  "client does not retry a 4xx",
  strictCalls === 1 && strictError?.status === 400,
  `${strictCalls} ${strictError?.status}`,
);

// 1. Admin session: create on a fresh instance, log in otherwise.
const setup = await fetch(BASE + "/api/setup", {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ name: "Admin", email: "admin@example.com", password: "password123" }),
});
let cookie;
if (setup.status === 201) {
  cookie = (setup.headers.get("set-cookie") ?? "").split(";")[0];
  check("admin created", !!cookie, setup.status);
} else {
  const login = await fetch(BASE + "/api/auth/login", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ email: "admin@example.com", password: "password123" }),
  });
  cookie = (login.headers.get("set-cookie") ?? "").split(";")[0];
  check("admin login", login.status === 200 && !!cookie, login.status);
}
const admin = { cookie };

// 2. Domain, inbox, agent user, membership, bound key.
const domain = await jsonFetch("/api/domains", {
  method: "POST",
  body: { name: "agent-client.test" },
  headers: admin,
});
check("domain ready", domain.res.status < 300 || domain.res.status === 409, domain.res.status);

const inboxList = await jsonFetch("/api/inbox/inboxes", { headers: admin });
let inbox = (inboxList.data ?? []).find((i) => i.email === "agent@agent-client.test");
if (!inbox) {
  const created = await jsonFetch("/api/inbox/inboxes", {
    method: "POST",
    body: { email: "agent@agent-client.test", displayName: "Agent" },
    headers: admin,
  });
  check("inbox created", created.res.status < 300, created.res.status + " " + JSON.stringify(created.data));
  inbox = created.data;
} else {
  check("inbox reused", true);
}

const users = await jsonFetch("/api/admin/users", { headers: admin });
let agentUser = (users.data ?? []).find((u) => u.email === "agent-user@agent-client.test");
if (!agentUser) {
  const created = await jsonFetch("/api/admin/users", {
    method: "POST",
    body: {
      name: "Agent",
      email: "agent-user@agent-client.test",
      userType: "member",
      accessTypes: ["inbox"],
      loginDisabled: true,
    },
    headers: admin,
  });
  check("agent user created", created.res.status < 300, created.res.status + " " + JSON.stringify(created.data));
  agentUser = created.data;
} else {
  check("agent user reused", true);
}

const member = await jsonFetch(`/api/inbox/inboxes/${inbox.id}/members`, {
  method: "POST",
  body: { userId: agentUser.id },
  headers: admin,
});
check("agent is a member", member.res.status < 300 || member.res.status === 409, member.res.status);

const key = await jsonFetch("/api/keys", {
  method: "POST",
  body: { name: `Agent token ${RUN}`, type: "live", scope: "global", userId: agentUser.id },
  headers: admin,
});
check("bound key created", key.res.status < 300 && /^eflive_/.test(key.data?.key ?? ""), key.res.status);
const token = key.data?.key;

// 3. The client, against the API.
const mail = new EmailflareClient({ baseUrl: BASE, token });
const before = await mail.counts();
check("client counts", typeof before.unread === "number" && typeof before.junk === "number");

const inboxes = await mail.listInboxes();
check(
  "client listInboxes",
  inboxes.some((i) => i.id === inbox.id && i.email === "agent@agent-client.test"),
  JSON.stringify(inboxes.map((i) => i.email)),
);

const sent = await mail.send({
  from: "agent@agent-client.test",
  to: "customer@example.com",
  subject: `Hello from the client ${RUN}`,
  text: "Body.",
  idempotencyKey: `client-send-${RUN}`,
});
check("client send", sent.ok === true && !!sent.threadId, JSON.stringify(sent));

const replay = await mail.send({
  from: "agent@agent-client.test",
  to: "customer@example.com",
  subject: `Hello from the client ${RUN}`,
  text: "Body.",
  idempotencyKey: `client-send-${RUN}`,
});
check("client send replay cached", replay.cached === true && replay.id === sent.id, JSON.stringify(replay));

const page = await mail.listThreads({ view: "inbox", limit: 100 });
check("client listThreads", page.data.some((t) => t.id === sent.threadId), page.total);

const detail = await mail.getThread(sent.threadId);
check("client getThread", detail.messages.length === 1 && detail.messages[0].direction === "outbound");

await mail.addLabel(sent.threadId, "Processed");
check("client addLabel normalizes", (await mail.listLabels(sent.threadId)).includes("processed"));
await mail.removeLabel(sent.threadId, "processed");
check("client removeLabel", (await mail.listLabels(sent.threadId)).length === 0);

await mail.setState(sent.threadId, { starred: true, archived: true });
const afterState = await mail.getThread(sent.threadId);
check("client setState", afterState.is_starred && afterState.is_archived);
await mail.setState(sent.threadId, { starred: false, archived: false });
await mail.markRead(sent.threadId);
check("client markRead", true);

const initial = await mail.getNotifications(inbox.id);
check("client notifications default off", initial.mode === "off" && initial.origin === null);
const changed = await mail.configureNotifications(inbox.id, { addSender: "owner@example.org" });
check("notification sender added", changed.senders.includes("owner@example.org"));
await mail.configureNotifications(inbox.id, { removeSender: "owner@example.org" });
check("notification sender removed", !(await mail.getNotifications(inbox.id)).senders.length);
check("empty notification history", (await mail.notificationHistory(inbox.id)).length === 0);
await mail.clearNotifications(inbox.id);

const trusted = await mail.addTrustedSender(inbox.id, {
  sender: "partner.test",
  scope: "domain",
  include_subdomains: false,
  reason: "smoke",
});
check("client addTrustedSender", trusted.sender === "partner.test" && trusted.scope === "domain");
check("client trustedSenders", (await mail.trustedSenders(inbox.id)).some((t) => t.id === trusted.id));
await mail.removeTrustedSender(inbox.id, trusted.id);
check("client removeTrustedSender", (await mail.trustedSenders(inbox.id)).length === 0);

// 4. Inbound with an attachment, then a threaded reply that is replayed.
const boundary = "b0undary";
const pdf = Buffer.from("%PDF-1.4 smoke").toString("base64");
const raw = [
  "From: Alice <alice@customer.example>",
  "To: agent@agent-client.test",
  "Subject: Question",
  `Message-ID: <client-inbound-${RUN}@example.com>`,
  "Date: Mon, 01 Jan 2026 14:00:00 +0000",
  "MIME-Version: 1.0",
  `Content-Type: multipart/mixed; boundary=${boundary}`,
  "",
  `--${boundary}`,
  "Content-Type: text/plain; charset=utf-8",
  "",
  "Can you confirm?",
  `--${boundary}`,
  "Content-Type: application/pdf",
  "Content-Disposition: attachment; filename*=UTF-8''r%C3%A9sum%C3%A9%20%28final%29.pdf",
  "Content-Transfer-Encoding: base64",
  "",
  pdf,
  `--${boundary}--`,
  "",
].join("\r\n");
const inboundRes = await fetch(BASE + "/api/inbound", {
  method: "POST",
  headers: { "content-type": "message/rfc822" },
  body: raw,
});
const inbound = await inboundRes.json();
check("inbound accepted", inboundRes.status === 200, inboundRes.status);

const inboundDetail = await mail.getThread(inbound.threadId);
const inboundMessage = inboundDetail.messages.filter((m) => m.direction === "inbound").at(-1);
check(
  "inbound message read",
  !!inboundMessage && typeof inboundMessage.trust === "string",
  inboundMessage?.trust,
);

const attachment = inboundDetail.attachments[0];
const downloaded = await mail.downloadAttachment(attachment.id);
check(
  "client downloadAttachment",
  downloaded.filename === "résumé (final).pdf" &&
    downloaded.contentType.includes("pdf") &&
    downloaded.bytes.length > 0,
  `${downloaded.filename} ${downloaded.contentType} ${downloaded.bytes.length}`,
);

const replyKey = `reply-client-inbound-${RUN}`;
const reply1 = await mail.reply(inbound.threadId, { text: "Confirmed.", idempotencyKey: replyKey });
const reply2 = await mail.reply(inbound.threadId, { text: "Confirmed.", idempotencyKey: replyKey });
check("client reply threads", reply1.threadId === inbound.threadId, JSON.stringify(reply1));
check("client reply replay cached", reply2.cached === true && reply2.id === reply1.id, JSON.stringify(reply2));

const replied = await mail.getThread(inbound.threadId);
const repliesToThisMessage = replied.messages.filter(
  (m) => m.direction === "outbound" && m.in_reply_to === inboundMessage.message_id,
);
check(
  "client reply sent once",
  repliesToThisMessage.length === 1 && repliesToThisMessage[0].id === reply1.id,
  `${repliesToThisMessage.map((m) => m.id).join(",")} vs ${reply1.id}`,
);

// 5. Errors carry the status. An unknown thread id hits the IDOR guard, which
// answers 403 rather than 404 so it does not confirm that an id exists.
let notFound = null;
try {
  await mail.getThread("no-such-thread");
} catch (error) {
  notFound = error;
}
check(
  "client throws EmailflareError on a missing thread",
  notFound?.status === 403 || notFound?.status === 404,
  notFound?.message,
);

// 6. Polling: an empty wait returns the cursor, a later inbound is picked up.
const baseline = await mail.listThreads({ limit: 1, view: "inbox" });
const quiet = await mail.waitForNew({
  since: baseline.cursor,
  timeoutMs: 600,
  intervalMs: 150,
});
check(
  "waitForNew returns empty on timeout",
  quiet.threads.length === 0 && quiet.cursor === baseline.cursor,
  JSON.stringify(quiet),
);

await new Promise((resolve) => setTimeout(resolve, 20));
const later = [
  "From: Bob <bob@customer.example>",
  "To: agent@agent-client.test",
  "Subject: A later message",
  `Message-ID: <client-later-${RUN}@example.com>`,
  "Date: Mon, 01 Jan 2026 15:00:00 +0000",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "Arrived after the cursor.",
  "",
].join("\r\n");
const laterRes = await fetch(BASE + "/api/inbound", {
  method: "POST",
  headers: { "content-type": "message/rfc822" },
  body: later,
});
check("later inbound accepted", laterRes.status === 200, laterRes.status);

const arrived = await mail.waitForNew({
  since: quiet.cursor,
  timeoutMs: 10000,
  intervalMs: 300,
});
check(
  "waitForNew returns the new thread",
  arrived.threads.length === 1 && arrived.threads[0].subject === "A later message",
  JSON.stringify(arrived.threads.map((t) => t.subject)),
);

console.log(failures === 0 ? "\nAgent client smoke: all checks passed" : `\nAgent client smoke: ${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
