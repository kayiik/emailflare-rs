// Server contract tests only. Disposable SQLite, Node's standard Ed25519
// implementation and the log mailer; no OpenBot integration or live secrets.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { DatabaseSync } from "node:sqlite";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const folder = mkdtempSync(path.join(tmpdir(), "emailflare-signatures-"));
const socket = createServer().listen(0, "127.0.0.1");
await once(socket, "listening");
const port = socket.address().port;
await new Promise(resolve => socket.close(resolve));
const base = `http://127.0.0.1:${port}`;
let proc, exited, cookie, diagnostics = "", checks = 0;
const proofs = [];

function passed(name) { checks++; console.log(`PASS  ${name}`); }
async function start() {
  proc = spawn(path.join(root, "target/debug/emailflare"), [], {
    cwd: root,
    env: { ...process.env, BIND: `127.0.0.1:${port}`, PUBLIC_URL: base,
      DATABASE_URL: `sqlite://${folder}/mail.db?mode=rwc`, DATA_DIR: folder,
      SESSION_SECRET: "signature-test-session", SETUP_TOKEN: "", INBOUND_SECRET: "test-relay",
      MAIL_DRIVER: "log", AUTO_VERIFY_DOMAINS: "1", API_KEY_RPM: "0",
      RUST_LOG: "emailflare=debug,rmcp=trace" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  exited = once(proc, "exit");
  proc.stdout.on("data", data => { diagnostics += data; });
  proc.stderr.on("data", data => { diagnostics += data; });
  for (let i = 0; i < 100; i++) {
    assert.equal(proc.exitCode, null, "test server exited");
    try { if ((await fetch(base + "/health")).ok) return; } catch { /* not listening */ }
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error("test server startup timed out");
}
async function stop() {
  if (proc && proc.exitCode === null) { proc.kill(); await exited; }
}
async function api(route, { method = "GET", body, admin = true, headers = {} } = {}, status = 200) {
  const res = await fetch(base + route, { method,
    headers: { "content-type": "application/json", connection: "close", ...(admin ? { cookie } : {}), ...headers },
    body: body === undefined ? undefined : JSON.stringify(body) });
  assert.equal(res.status, status, `${method} ${route}: unexpected HTTP status`);
  if (route === "/api/setup") cookie = res.headers.get("set-cookie").split(";")[0];
  const text = await res.text();
  try { return JSON.parse(text); } catch { return text; }
}
const pair = () => {
  const keys = generateKeyPairSync("ed25519");
  return { ...keys, public: keys.publicKey.export({ format: "jwk" }).x };
};
const bearer = key => ({ authorization: `Bearer ${key}` });
async function rpc(secret, method, params) {
  return api("/mcp", { method: "POST", admin: false,
    headers: { ...bearer(secret), accept: "application/json, text/event-stream" },
    body: { jsonrpc: "2.0", id: 1, method, params } });
}
const success = data => !data.error && !data.result?.isError;
const content = data => { assert(success(data), "expected successful MCP call"); return JSON.parse(data.result.content[0].text); };
function compact(keys, header, payload) {
  const enc = data => Buffer.from(JSON.stringify(data)).toString("base64url");
  const input = enc(header) + "." + enc(payload);
  const result = input + "." + sign(null, Buffer.from(input), keys.privateKey).toString("base64url");
  proofs.push(result);
  return result;
}
function proof(keys, registration, connector, inbox, tool, args = {}, overrides = {}, header = {}) {
  const now = Math.floor(Date.now() / 1000);
  const payload = { aud: base + "/mcp", connectorId: connector.id, inbox, tool, arguments: args,
    iat: now, exp: now + 60, jti: randomBytes(16).toString("hex"), ...overrides };
  return compact(keys, { typ: "emailflare-mcp+jwt", alg: "EdDSA", kid: registration.id, ...header }, payload);
}
async function invoke(connector, inbox, tool, args, signature) {
  return rpc(connector.secret, "tools/call", { name: tool, arguments: { ...args, inbox, proof: signature } });
}

try {
  await start();
  await api("/api/setup", { method: "POST", body: { name: "Admin", email: "admin@example.com", password: "password123" } }, 201);
  const domain = await api("/api/domains", { method: "POST", body: { name: "signed.test" } }, 201);
  const account = name => api("/api/admin/users", { method: "POST", body: {
    name, email: `${name}@signed.test`, userType: "member", accessTypes: ["inbox"], loginDisabled: true, createInbox: true } }, 201);
  const [alice, bob] = await Promise.all([account("alice"), account("bob")]);
  const connector = await api("/api/mcp/connectors", { method: "POST", body: { name: "Signed", domainId: domain.id, authMode: "signed" } }, 201);
  const tokenConnector = await api("/api/mcp/connectors", { method: "POST", body: { name: "Existing", domainId: domain.id } }, 201);
  const otherConnector = await api("/api/mcp/connectors", { method: "POST", body: { name: "Other", domainId: domain.id, authMode: "signed" } }, 201);
  const ak = pair(), bk = pair();
  const registration = (conn, who, keys, expected = 201, extra = {}) => api(`/api/mcp/connectors/${conn.id}/signing-keys`, {
    method: "POST", body: { name: "Agent", inboxId: who.inboxId, userId: who.id, publicKey: keys.public, ...extra } }, expected);
  const ar = await registration(connector, alice, ak), br = await registration(connector, bob, bk);
  await registration(connector, alice, ak, 409);
  await registration(connector, bob, ak, 409);
  await registration(tokenConnector, alice, pair(), 409);
  await registration(connector, { ...bob, inboxId: alice.inboxId }, pair(), 409);
  await registration(connector, alice, pair(), 400, { publicKey: "invalid" });
  for (const bytes of [Buffer.alloc(32), Buffer.from([1, ...Array(31).fill(0)]), Buffer.alloc(32, 255)]) {
    await registration(connector, alice, pair(), 400, { publicKey: bytes.toString("base64url") });
  }
  await registration(connector, alice, pair(), 422, { privateKey: "never-accept-private-keys" });
  await api(`/api/mcp/connectors/${connector.id}/tokens`, { method: "POST", body: { inboxId: alice.inboxId, userId: alice.id } }, 409);
  passed("public key registration enforces connector mode, membership, uniqueness and public-only input");

  const listed = await api("/api/mcp/connectors");
  assert.equal(listed.connectors.find(c => c.id === tokenConnector.id).authMode, "token");
  assert.equal(listed.connectors.find(c => c.id === connector.id).authMode, "signed");
  assert.equal(listed.signingKeys.length, 2);
  assert(!JSON.stringify(listed).includes(connector.secret));
  const schemas = (await rpc(connector.secret, "tools/list", {})).result.tools;
  for (const tool of schemas) {
    assert(tool.inputSchema.required.includes("inbox") && tool.inputSchema.required.includes("proof"));
    assert(!tool.inputSchema.properties.mailboxToken);
  }
  await rpc(connector.secret, "initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "test", version: "1" } });
  assert(!success(await rpc(connector.secret, "tools/call", { name: "list_inboxes", arguments: {} })));
  passed("signed discovery requires proofs and connector headers grant no mailbox access");

  const issue = await api(`/api/mcp/connectors/${tokenConnector.id}/tokens`, { method: "POST", body: { inboxId: alice.inboxId, userId: alice.id } }, 201);
  const tokenSchema = (await rpc(tokenConnector.secret, "tools/list", {})).result.tools;
  assert(tokenSchema.every(t => t.inputSchema.required.includes("mailboxToken") && !t.inputSchema.properties.proof));
  const legacyArgs = { inbox: alice.email, mailboxToken: issue.secret };
  assert.equal(content(await rpc(tokenConnector.secret, "tools/call", { name: "list_inboxes", arguments: legacyArgs }))[0].id, alice.inboxId);
  const direct = await api("/api/keys", { method: "POST", body: { name: "Direct", type: "live", scope: "global", userId: alice.id } }, 201);
  assert.equal(content(await rpc(direct.key, "tools/call", { name: "list_inboxes", arguments: {} }))[0].id, alice.inboxId);
  assert(!success(await rpc(connector.secret, "tools/call", { name: "list_inboxes", arguments: legacyArgs })));
  await api(`/api/mcp/connectors/${connector.id}/signing-keys`, { method: "POST", admin: false, headers: bearer(direct.key), body: {} }, 422);
  await api(`/api/mcp/connectors/${connector.id}/signing-keys`, { method: "POST", admin: false, headers: bearer(direct.key), body: { name: "No", inboxId: alice.inboxId, userId: alice.id, publicKey: pair().public } }, 403);
  passed("v0.3.0 direct keys and token connectors remain usable and cannot bypass signed mode");

  const sig = (tool = "list_inboxes", args = {}, overrides = {}, header = {}) => proof(ak, ar, connector, alice.email, tool, args, overrides, header);
  const signed = (tool = "list_inboxes", args = {}, signature = sig(tool, args)) => invoke(connector, alice.email, tool, args, signature);
  const one = sig();
  assert.deepEqual(content(await signed("list_inboxes", {}, one)).map(i => i.id), [alice.inboxId]);
  assert(!success(await signed("list_inboxes", {}, one)));
  const repeated = sig();
  const races = await Promise.all(Array.from({ length: 12 }, () => signed("list_inboxes", {}, repeated)));
  assert.equal(races.filter(success).length, 1);
  passed("a proof succeeds once, including concurrent replay attempts");

  const writer = new DatabaseSync(path.join(folder, "mail.db"));
  const short = sig("list_inboxes", {}, { exp: Math.floor(Date.now() / 1000) + 2 });
  content(await signed("list_inboxes", {}, short));
  writer.exec("BEGIN IMMEDIATE");
  try {
    const queued = signed("list_inboxes", {}, short);
    await new Promise(resolve => setTimeout(resolve, 2300));
    writer.exec("DELETE FROM mcp_signature_nonces WHERE expires_at<=unixepoch(); COMMIT");
    assert(!success(await queued));
  } finally {
    if (writer.isTransaction) writer.exec("ROLLBACK");
    writer.close();
  }
  passed("a proof that expires while waiting for SQLite cannot execute or replay");

  const alternating = await Promise.all(Array.from({ length: 20 }, (_, i) => {
    const [who, keys, reg] = i % 2 ? [bob, bk, br] : [alice, ak, ar];
    return invoke(connector, who.email, "list_inboxes", {}, proof(keys, reg, connector, who.email, "list_inboxes"));
  }));
  assert.deepEqual(alternating.map(r => content(r)[0].id), Array.from({ length: 20 }, (_, i) => i % 2 ? bob.inboxId : alice.inboxId));
  passed("concurrent agents sharing one connector stay in their own mailbox");

  const now = Math.floor(Date.now() / 1000);
  for (const change of [
    { aud: "https://wrong.invalid/mcp" }, { connectorId: otherConnector.id }, { inbox: bob.email },
    { tool: "get_counts" }, { arguments: { unknown: true } }, { iat: now + 30 },
    { iat: now - 70, exp: now + 1 }, { exp: now - 1 }, { exp: now + 3600 },
    { iat: now, exp: now }, { jti: "short" }, { jti: "!".repeat(16) }, { extra: true },
    { exp: "later" }, { exp: 1e30 },
  ]) assert(!success(await signed("list_inboxes", {}, sig("list_inboxes", {}, change))));
  for (const header of [{ alg: "HS256" }, { alg: "none" }, { typ: "JWT" }, { kid: "unknown" }, { crit: ["b64"] }, { jku: "https://wrong.invalid/key" }]) {
    assert(!success(await signed("list_inboxes", {}, sig("list_inboxes", {}, {}, header))));
  }
  assert(!success(await signed("list_inboxes", {}, proof(bk, ar, connector, alice.email, "list_inboxes"))));
  const bad = sig().split("."); bad[2] = (bad[2][0] === "A" ? "B" : "A") + bad[2].slice(1);
  assert(!success(await signed("list_inboxes", {}, bad.join("."))));
  assert(!success(await signed("get_counts", {}, sig("list_inboxes"))));
  assert(!success(await signed("list_threads", { view: "all" }, sig("list_threads", { view: "unread" }))));
  assert(!success(await invoke(connector, bob.email, "list_inboxes", {}, sig())));
  const segments = sig().split(".");
  const parse = segment => JSON.parse(Buffer.from(segment, "base64url"));
  const headerObject = parse(segments[0]), payloadObject = parse(segments[1]);
  assert(!success(await signed("list_inboxes", {}, compact(ak, ["EdDSA", "emailflare-mcp+jwt", ar.id], payloadObject))));
  assert(!success(await signed("list_inboxes", {}, compact(ak, headerObject, Object.values(payloadObject)))));
  passed("wrong signer, server, connector, mailbox, tool, arguments, lifetime and header are rejected");

  // A member with two inboxes still gets exactly the one attached to the key.
  await api(`/api/inbox/inboxes/${bob.inboxId}/members`, { method: "POST", body: { userId: alice.id } }, 201);
  assert.deepEqual(content(await signed()).map(i => i.id), [alice.inboxId]);
  const raw = `From: owner@example.org\r\nTo: bob@signed.test\r\nSubject: Private\r\nMessage-ID: <signed-bob@test>\r\n\r\nPrivate signed mail\r\n`;
  const inbound = await fetch(base + "/api/inbound", { method: "POST", headers: { "x-emailflare-secret": "test-relay", "content-type": "message/rfc822" }, body: raw });
  assert.equal(inbound.status, 200); const mail = await inbound.json();
  assert(!success(await signed("get_thread", { threadId: mail.threadId })));
  assert(!success(await signed("get_notifications", { inboxId: bob.inboxId })));
  assert(!success(await signed("send", { from: bob.email, to: "owner@example.org", subject: "No", text: "No" })));
  const own = proof(bk, br, connector, bob.email, "get_thread", { threadId: mail.threadId });
  assert(content(await invoke(connector, bob.email, "get_thread", { threadId: mail.threadId }, own)).thread.length > 0);
  passed("resource IDs and send-as checks enforce the key's single mailbox even for multi-inbox members");

  const message = { from: alice.email, to: "owner@example.org", subject: "Signed test",
    text: "Private signed mail", idempotencyKey: "signed-send-test" };
  const sent = content(await signed("send", message));
  assert(sent.threadId);
  assert(content(await signed("send", message)).cached);
  assert(content(await signed("get_thread", { threadId: sent.threadId })).thread.length > 0);
  passed("signed mailbox writes and existing send idempotency work with fresh proofs");

  const beforeRestart = sig();
  content(await signed("list_inboxes", {}, beforeRestart));
  await stop(); await start();
  assert(!success(await signed("list_inboxes", {}, beforeRestart)));
  content(await signed());
  passed("used proofs stay rejected after restart and fresh proofs still work");

  const revoked = sig();
  await api(`/api/mcp/connectors/${connector.id}/signing-keys/${ar.id}`, { method: "DELETE" });
  assert(!success(await signed("list_inboxes", {}, revoked)));
  const next = await registration(connector, alice, ak);
  assert(!success(await signed("list_inboxes", {}, sig()))); // old key ID remains revoked
  content(await invoke(connector, alice.email, "list_inboxes", {}, proof(ak, next, connector, alice.email, "list_inboxes")));
  await api(`/api/inbox/inboxes/${alice.inboxId}/members/${alice.id}`, { method: "DELETE" });
  assert(!success(await invoke(connector, alice.email, "list_inboxes", {}, proof(ak, next, connector, alice.email, "list_inboxes"))));
  await api(`/api/inbox/inboxes/${alice.inboxId}/members`, { method: "POST", body: { userId: alice.id } }, 201);
  assert(!success(await invoke(connector, alice.email, "list_inboxes", {}, proof(ak, next, connector, alice.email, "list_inboxes"))));
  assert(!(await api("/api/mcp/connectors")).signingKeys.some(k => k.id === next.id));
  passed("key revocation and membership removal immediately revoke access, including after rejoining");

  await api(`/api/mcp/connectors/${connector.id}`, { method: "DELETE" });
  await api("/mcp", { method: "POST", admin: false, headers: { ...bearer(connector.secret), accept: "application/json, text/event-stream" }, body: { jsonrpc: "2.0", id: 1, method: "tools/list", params: {} } }, 401);
  assert.equal((await api("/api/mcp/connectors")).signingKeys.length, 0);
  assert.equal(content(await rpc(tokenConnector.secret, "tools/call", { name: "list_inboxes", arguments: { inbox: alice.email, mailboxToken: (await api(`/api/mcp/connectors/${tokenConnector.id}/tokens`, { method: "POST", body: { inboxId: alice.inboxId, userId: alice.id } }, 201)).secret } }))[0].id, alice.inboxId);
  passed("connector revocation removes its signing keys while independent token connectors work");

  await stop();
  for (const marker of [...proofs, connector.secret, "Private signed mail", "never-accept-private-keys"]) assert(!diagnostics.includes(marker), "proof or private content leaked into diagnostics");
  passed("proofs and private mail do not appear in diagnostics at trace level");
  console.log(`Signed MCP checks: ${checks}/${checks} passed`);
} finally {
  await stop();
  rmSync(folder, { recursive: true, force: true });
}
