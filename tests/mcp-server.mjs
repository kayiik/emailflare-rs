// Protocol checks for the remote Rust endpoint and the local mcp/server.mjs sandbox.
//
// The server is spawned exactly as an MCP client would spawn it, and driven
// over newline-delimited JSON-RPC. The live checks create their own domain,
// inbox, agent user and bound key, so the suite is self-contained; re-running
// against the same database reuses them.
//
//   BASE_URL=http://127.0.0.1:8798 node tests/mcp-server.mjs
//
// CI runs this after the agent client smoke.

import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, "..");
const BASE = (process.env.BASE_URL ?? process.env.E2E_BASE ?? "http://127.0.0.1:8798").replace(/\/+$/, "");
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

// ── Provision a mailbox and a token ──────────────────────────────────────────

const setup = await fetch(BASE + "/api/setup", {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ name: "Admin", email: "admin@example.com", password: "password123" }),
});
let cookie;
if (setup.status === 201) {
  cookie = (setup.headers.get("set-cookie") ?? "").split(";")[0];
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

await jsonFetch("/api/domains", { method: "POST", body: { name: "mcp.test" }, headers: admin });

const inboxList = await jsonFetch("/api/inbox/inboxes", { headers: admin });
let inbox = (inboxList.data ?? []).find((i) => i.email === "agent@mcp.test");
if (!inbox) {
  const created = await jsonFetch("/api/inbox/inboxes", {
    method: "POST",
    body: { email: "agent@mcp.test", displayName: "Agent" },
    headers: admin,
  });
  check("inbox created", created.res.status < 300, created.res.status + " " + JSON.stringify(created.data));
  inbox = created.data;
}

const users = await jsonFetch("/api/admin/users", { headers: admin });
let agentUser = (users.data ?? []).find((u) => u.email === "agent-user@mcp.test");
if (!agentUser) {
  const created = await jsonFetch("/api/admin/users", {
    method: "POST",
    body: {
      name: "Agent",
      email: "agent-user@mcp.test",
      userType: "member",
      accessTypes: ["inbox"],
      loginDisabled: true,
    },
    headers: admin,
  });
  check("agent user created", created.res.status < 300, created.res.status + " " + JSON.stringify(created.data));
  agentUser = created.data;
}

await jsonFetch(`/api/inbox/inboxes/${inbox.id}/members`, {
  method: "POST",
  body: { userId: agentUser.id },
  headers: admin,
});

const key = await jsonFetch("/api/keys", {
  method: "POST",
  body: { name: `MCP token ${RUN}`, type: "live", scope: "global", userId: agentUser.id },
  headers: admin,
});
check("bound key created", key.res.status < 300 && /^eflive_/.test(key.data?.key ?? ""), key.res.status);
const token = key.data?.key;

// The remote transport must never expose the local code evaluator.
async function remote(method, params, auth = { authorization: `Bearer ${token}` }) {
  return jsonFetch("/mcp", {
    method: "POST",
    headers: { accept: "application/json, text/event-stream", ...auth },
    body: { jsonrpc: "2.0", id: 1, method, params },
  });
}
const sessionOnly = await remote("tools/list", {}, admin);
check("remote MCP rejects browser sessions", sessionOnly.res.status === 401);
const catalog = await remote("tools/list", {});
const names = catalog.data?.result?.tools?.map((tool) => tool.name) ?? [];
check("remote MCP offers named mailbox tools", names.includes("reply") && names.includes("get_notifications"));
check("remote MCP has no execute tool", !names.includes("execute"));
const prefs = await remote("tools/call", { name: "get_notifications", arguments: { inboxId: inbox.id } });
const settings = JSON.parse(prefs.data?.result?.content?.[0]?.text ?? "null");
check("remote MCP reads personal preferences", Array.isArray(settings?.senders));

// Seed one inbound thread so the live search has something to find.
const raw = [
  "From: Alice <alice@customer.example>",
  "To: agent@mcp.test",
  "Subject: MCP smoke invoice",
  `Message-ID: <mcp-smoke-${RUN}@example.com>`,
  "Date: Mon, 01 Jan 2026 16:00:00 +0000",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "Please confirm invoice 9912.",
  "",
].join("\r\n");
const inboundRes = await fetch(BASE + "/api/inbound", {
  method: "POST",
  headers: { "content-type": "message/rfc822" },
  body: raw,
});
check("inbound seeded", inboundRes.status === 200, inboundRes.status);

// ── The server, over stdio ───────────────────────────────────────────────────

const child = spawn(
  process.execPath,
  ["--experimental-strip-types", resolve(ROOT, "mcp/server.mjs")],
  {
    cwd: ROOT,
    env: { ...process.env, EMAILFLARE_URL: BASE, EMAILFLARE_TOKEN: token },
    stdio: ["pipe", "pipe", "pipe"],
  },
);

let stderr = "";
child.stderr.setEncoding("utf8");
child.stderr.on("data", (chunk) => {
  stderr += chunk;
});

let buffer = "";
const pending = new Map();
let nextId = 1;

child.stdout.setEncoding("utf8");
child.stdout.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      continue;
    }
    const waiter = pending.get(message.id);
    if (waiter) {
      pending.delete(message.id);
      waiter.resolve(message);
    }
  }
});

function rpc(method, params, timeoutMs = 20000) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`timeout waiting for ${method}; stderr: ${stderr.slice(-400)}`));
    }, timeoutMs);
    pending.set(id, {
      resolve: (message) => {
        clearTimeout(timer);
        resolve(message);
      },
    });
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
}

function notify(method, params) {
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params }) + "\n");
}

async function callTool(name, args, timeoutMs) {
  const message = await rpc("tools/call", { name, arguments: args }, timeoutMs);
  const text = message.result?.content?.[0]?.text ?? "";
  let parsed = null;
  try {
    parsed = JSON.parse(text);
  } catch {
    parsed = text;
  }
  return { message, parsed };
}

try {
  // 1. Handshake.
  const init = await rpc("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "mcp-server-test", version: "0" },
  });
  check("initialize negotiates a protocol", init.result?.protocolVersion === "2025-06-18", JSON.stringify(init.error));
  check("initialize advertises tools", !!init.result?.capabilities?.tools, JSON.stringify(init.result?.capabilities));
  check("initialize names the server", init.result?.serverInfo?.name === "emailflare", JSON.stringify(init.result?.serverInfo));
  notify("notifications/initialized");

  // 2. Tool list.
  const list = await rpc("tools/list");
  const names = (list.result?.tools ?? []).map((t) => t.name).sort();
  check("tools/list returns search and execute", names.join(",") === "execute,search", names.join(","));

  // 3. search.
  const found = await callTool("search", { query: "reply to a thread" });
  check(
    "search finds reply",
    Array.isArray(found.parsed) && found.parsed[0]?.name === "reply",
    JSON.stringify(found.parsed)?.slice(0, 200),
  );
  check(
    "search returns a runnable example",
    typeof found.parsed?.[0]?.example === "string" && found.parsed[0].example.includes("mail."),
    found.parsed?.[0]?.example,
  );

  const junk = await callTool("search", { query: "junk" });
  check(
    "search finds the junk concept",
    (junk.parsed ?? []).some((row) => row.name === "junk"),
    JSON.stringify((junk.parsed ?? []).map((r) => r.name)),
  );

  const index = await callTool("search", {});
  check(
    "search without a query lists the surface",
    Array.isArray(index.parsed) && index.parsed.length >= 15,
    index.parsed?.length,
  );

  const notifications = await callTool("execute", {
    code: `const [box] = await mail.listInboxes();
      await mail.configureNotifications(box.id, { addSender: "owner@example.org" });
      const prefs = await mail.getNotifications(box.id);
      await mail.clearNotifications(box.id);
      return prefs.senders;`,
  });
  check("local MCP manages personal notifications", notifications.parsed?.result?.includes("owner@example.org"));

  // 4. execute: pure code, no mailbox.
  const arithmetic = await callTool("execute", { code: "return 6 * 7;" });
  check("execute returns a value", arithmetic.parsed?.ok === true && arithmetic.parsed.result === 42, JSON.stringify(arithmetic.parsed));

  const logged = await callTool("execute", {
    code: 'console.log("hello"); return "done";',
  });
  check(
    "execute captures console.log",
    logged.parsed?.ok === true && logged.parsed.logs?.[0] === "hello",
    JSON.stringify(logged.parsed?.logs),
  );

  const asyncCode = await callTool("execute", {
    code: 'await sleep(10); return "awake";',
  });
  check("execute supports top-level await", asyncCode.parsed?.result === "awake", JSON.stringify(asyncCode.parsed));

  // 5. The sandbox has no escape hatch.
  const sandbox = await callTool("execute", {
    code: "return [typeof process, typeof require, typeof fetch, typeof globalThis.process].join(',');",
  });
  check(
    "sandbox has no process, require or fetch",
    sandbox.parsed?.result === "undefined,undefined,undefined,undefined",
    sandbox.parsed?.result,
  );

  const thrown = await callTool("execute", { code: 'throw new Error("boom");' });
  check(
    "execute reports an error",
    thrown.parsed?.ok === false && thrown.parsed.error === "boom",
    JSON.stringify(thrown.parsed),
  );

  const loop = await callTool("execute", { code: "while (true) {}" });
  check(
    "execute stops a synchronous loop",
    loop.parsed?.ok === false && /timed out|exceeded/i.test(loop.parsed.error ?? ""),
    JSON.stringify(loop.parsed),
  );

  // 6. execute against the mailbox.
  const counts = await callTool("execute", {
    code: "const c = await mail.counts(); return { unread: c.unread, junk: c.junk };",
  });
  check(
    "execute reaches the mailbox",
    counts.parsed?.ok === true && typeof counts.parsed.result?.unread === "number",
    JSON.stringify(counts.parsed),
  );

  const searched = await callTool("execute", {
    code: `const page = await mail.listThreads({ search: "MCP smoke", limit: 5 });
return page.data.map((t) => ({ id: t.id, subject: t.subject, labels: t.labels }));`,
  });
  check(
    "execute finds the seeded thread",
    searched.parsed?.ok === true &&
      searched.parsed.result?.some((t) => t.subject === "MCP smoke invoice"),
    JSON.stringify(searched.parsed),
  );

  const labelled = await callTool("execute", {
    code: `const page = await mail.listThreads({ search: "MCP smoke", limit: 1 });
const thread = page.data[0];
await mail.addLabel(thread.id, "mcp-smoke");
const labels = await mail.listLabels(thread.id);
await mail.removeLabel(thread.id, "mcp-smoke");
return labels;`,
  });
  check(
    "execute can label and unlabel",
    labelled.parsed?.ok === true && labelled.parsed.result?.includes("mcp-smoke"),
    JSON.stringify(labelled.parsed),
  );

  const forbidden = await callTool("execute", {
    code: "return await mail.getThread('no-such-thread');",
  });
  check(
    "client errors surface with a status",
    forbidden.parsed?.ok === false && (forbidden.parsed.status === 403 || forbidden.parsed.status === 404),
    JSON.stringify(forbidden.parsed),
  );

  // 7. Unknown methods and tools are reported, not crashed on.
  const unknownMethod = await rpc("nope/nothing");
  check(
    "unknown method returns an error",
    unknownMethod.error?.code === -32601,
    JSON.stringify(unknownMethod),
  );

  const unknownTool = await rpc("tools/call", { name: "nope", arguments: {} });
  check(
    "unknown tool returns an error",
    !!unknownTool.error,
    JSON.stringify(unknownTool),
  );

  const noise = stderr
    .split(/\r?\n/)
    .filter(
      (line) =>
        line.trim() &&
        !/ExperimentalWarning|--experimental-strip-types|Type Stripping/i.test(line),
    );
  check("server wrote nothing unexpected to stderr", noise.length === 0, noise.join(" | ").slice(0, 300));
} finally {
  child.stdin.end();
  child.kill();
}

console.log(
  failures === 0 ? "\nMCP server checks: all checks passed" : `\nMCP server checks: ${failures} failed`,
);
process.exit(failures === 0 ? 0 : 1);
