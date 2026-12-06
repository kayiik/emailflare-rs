// Per-key request budget, against a server this script starts itself.
//
// The limit is a deployment setting, so the suite cannot borrow the instance
// that `tests/e2e.py` uses: it needs a server started with a small
// `API_KEY_RPM`. Everything else here is setup and a burst.
//
//   node tests/rate-limit.mjs
//
// Requires a built binary at target/debug/emailflare (cargo build).

import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const BIN = path.join(ROOT, "target", "debug", process.platform === "win32" ? "emailflare.exe" : "emailflare");
const PORT = Number(process.env.PORT ?? 8797);
const BASE = `http://127.0.0.1:${PORT}`;
const LIMIT = 5;

let failures = 0;
const check = (name, ok, detail) => {
  console.log((ok ? "PASS  " : "FAIL  ") + name + (ok ? "" : "  <-- " + (detail ?? "")));
  if (!ok) failures += 1;
};

const dir = mkdtempSync(path.join(tmpdir(), "emailflare-rl-"));
const dbPath = path.join(dir, "emailflare.db").replace(/\\/g, "/");

const server = spawn(BIN, [], {
  cwd: ROOT,
  env: {
    ...process.env,
    BIND: `127.0.0.1:${PORT}`,
    PUBLIC_URL: BASE,
    DATABASE_URL: `sqlite://${dbPath}?mode=rwc`,
    DATA_DIR: dir,
    SESSION_SECRET: "rate-limit-suite-secret",
    MAIL_DRIVER: "log",
    AUTO_VERIFY_DOMAINS: "1",
    API_KEY_RPM: String(LIMIT),
  },
  stdio: ["ignore", "ignore", "pipe"],
});
let serverLog = "";
server.stderr.on("data", (chunk) => {
  serverLog += chunk.toString();
});

function stop() {
  try {
    server.kill();
  } catch {
    // already gone
  }
  setTimeout(() => {
    try {
      rmSync(dir, { recursive: true, force: true });
    } catch {
      // Windows may still hold the database for a moment; the OS cleans temp.
    }
  }, 300);
}

async function jsonFetch(urlPath, { method = "GET", body, headers = {} } = {}) {
  const res = await fetch(BASE + urlPath, {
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

try {
  let ready = false;
  for (let i = 0; i < 200 && !ready; i += 1) {
    try {
      const res = await fetch(BASE + "/health");
      ready = res.ok;
    } catch {
      // not listening yet
    }
    if (!ready) await new Promise((r) => setTimeout(r, 100));
  }
  check("server starts", ready, serverLog.slice(-400));
  if (!ready) throw new Error("server did not start");

  const setup = await jsonFetch("/api/setup", {
    method: "POST",
    body: { name: "Admin", email: "admin@example.com", password: "password123" },
  });
  const cookie = (setup.res.headers.get("set-cookie") ?? "").split(";")[0];
  check("admin ready", setup.res.status === 201 && !!cookie, setup.res.status);
  const admin = { cookie };

  const account = await jsonFetch("/api/admin/users", {
    method: "POST",
    body: { name: "Burst", email: "burst@rate.test", loginDisabled: true, createInbox: true },
    headers: admin,
  });
  check("account provisioned", account.res.status === 201 && !!account.data?.inboxId, account.res.status);

  const key = await jsonFetch("/api/keys", {
    method: "POST",
    body: { name: "Burst key", type: "live", scope: "global", userId: account.data?.id },
    headers: admin,
  });
  check("bound key created", key.res.status < 300 && /^eflive_/.test(key.data?.key ?? ""), key.res.status);
  const keyHeaders = { authorization: `Bearer ${key.data?.key}` };

  const statuses = [];
  for (let i = 0; i < LIMIT; i += 1) {
    const res = await fetch(BASE + "/api/inbox/inboxes", { headers: keyHeaders });
    statuses.push(res.status);
  }
  check(
    `first ${LIMIT} requests pass`,
    statuses.every((s) => s === 200),
    statuses.join(","),
  );

  const over = await fetch(BASE + "/api/inbox/inboxes", { headers: keyHeaders });
  check("over-budget request is 429", over.status === 429, over.status);
  check("429 carries Retry-After", over.headers.get("retry-after") === "60", over.headers.get("retry-after"));
  const overBody = await over.json().catch(() => ({}));
  check("429 explains itself", /limit/i.test(overBody.error ?? ""), JSON.stringify(overBody));

  const stillBlocked = await fetch(BASE + "/api/inbox/inboxes", { headers: keyHeaders });
  check("window stays closed", stillBlocked.status === 429, stillBlocked.status);

  // A second key for the same account starts with its own budget: the limit is
  // per credential, so rotating a key is enough to recover from a runaway.
  const second = await jsonFetch("/api/keys", {
    method: "POST",
    body: { name: "Second key", type: "live", scope: "global", userId: account.data?.id },
    headers: admin,
  });
  const fresh = await fetch(BASE + "/api/inbox/inboxes", {
    headers: { authorization: `Bearer ${second.data?.key}` },
  });
  check("a different key is not blocked", fresh.status === 200, fresh.status);

  // Dashboard sessions are people, not automation: they are not on this budget.
  const sessionStatuses = [];
  for (let i = 0; i < LIMIT + 3; i += 1) {
    const res = await fetch(BASE + "/api/inbox/inboxes", { headers: admin });
    sessionStatuses.push(res.status);
  }
  check(
    "session requests are not budgeted",
    sessionStatuses.every((s) => s === 200),
    sessionStatuses.join(","),
  );
} catch (error) {
  check("suite ran", false, error?.stack ?? String(error));
} finally {
  stop();
}

console.log(failures === 0 ? "Rate limit checks: all passed" : `Rate limit checks: ${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
