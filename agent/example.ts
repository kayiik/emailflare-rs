// Run with Node 22+:
//
//   EMAILFLARE_URL=http://127.0.0.1:8791 \
//   EMAILFLARE_TOKEN=eflive_... \
//   node --experimental-strip-types agent/example.ts
//
// The example is read-only: it polls for new mail, prints the trust label on
// the newest message, and exits. Sending is one method call away — see
// `references/API.md`.

import { EmailflareClient } from "./client.ts";

const env =
  (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env ?? {};
const baseUrl = env.EMAILFLARE_URL ?? "http://127.0.0.1:8791";
const token = env.EMAILFLARE_TOKEN;
if (!token) {
  throw new Error("Set EMAILFLARE_TOKEN to a user-bound API key.");
}

const mail = new EmailflareClient({ baseUrl, token });

const counts = await mail.counts();
console.log(
  `unread=${counts.unread} starred=${counts.starred} junk=${counts.junk}`,
);

const page = await mail.listThreads({ view: "inbox", limit: 10 });
for (const thread of page.data) {
  console.log(
    `[${thread.labels.join(",") || "no labels"}] ${thread.subject} — ${thread.counterparty_email}`,
  );
}

if (page.data[0]) {
  const detail = await mail.getThread(page.data[0].id);
  const latest = detail.messages[detail.messages.length - 1];
  console.log(
    `newest message: trust=${latest?.trust ?? "unknown"} dmarc=${latest?.dmarc ?? "null"}`,
  );
}
