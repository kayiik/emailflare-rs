// Smoke test for the React dashboard served by the Rust binary.
//
// Unlike test.js–test5.js (written for the old static UI), this drives the
// Vite build: setup/login, every top-level route, and a hard check that no
// page throws or logs an error.
const puppeteer = require("puppeteer-core");
const fs = require("fs");
const path = require("path");

const SHOT_DIR = process.env.SHOT_DIR || path.join(__dirname, "screenshots-ui");
fs.mkdirSync(SHOT_DIR, { recursive: true });
const BASE = process.env.E2E_BASE || "http://127.0.0.1:8788";
const EMAIL = process.env.E2E_ADMIN_EMAIL || "admin@example.com";
const PASSWORD = process.env.E2E_ADMIN_PASSWORD || "password123";

const routes = [
  "/inbox",
  "/inbox/people",
  "/inbox/notifications",
  "/inbox/sequences",
  "/inbox/settings",
  "/developer/overview",
  "/developer/logs",
  "/developer/templates",
  "/developer/playground",
  "/developer/deliverability",
  "/developer/suppressions",
  "/developer/lists",
  "/domains",
  "/keys",
  "/settings",
  "/settings/users",
  "/settings/security",
  "/settings/webhooks",
  "/settings/audit",
];

const failures = [];
const check = (name, ok, detail) => {
  console.log((ok ? "PASS  " : "FAIL  ") + name + (ok ? "" : "  <-- " + (detail || "")));
  if (!ok) failures.push(name);
};

(async () => {
  const browser = await puppeteer.launch({
    executablePath:
      process.env.CHROME_PATH ||
      "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    headless: "new",
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });
  const page = await browser.newPage();
  await page.setViewport({ width: 1400, height: 950 });

  let pageErrors = [];
  page.on("pageerror", (e) => pageErrors.push("pageerror: " + e.message));
  page.on("console", (m) => {
    if (m.type() === "error") pageErrors.push("console: " + m.text());
  });

  const shot = (name) => page.screenshot({ path: `${SHOT_DIR}/${name}.png` });

  // 1. Boot: either the setup form or the login form.
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  const hasSetup = await page.$("#setup-token, #confirm");
  if (hasSetup) {
    await page.type("#name", "Admin");
    await page.type("#email", EMAIL);
    await page.type("#password", PASSWORD);
    await page.type("#confirm", PASSWORD);
    await page.click('button[type="submit"]');
    await page.waitForFunction(() => !location.pathname.startsWith("/setup"), { timeout: 15000 });
    console.log("1. setup completed");
  } else {
    await page.waitForSelector("#email", { timeout: 15000 });
    await page.type("#email", EMAIL);
    await page.type("#password", PASSWORD);
    await page.click('button[type="submit"]');
    await page.waitForFunction(() => location.pathname !== "/login", { timeout: 15000 });
    console.log("1. logged in");
  }
  check("app shell rendered", (await page.$("nav, header, aside")) !== null);
  await shot("1-home");
  await page.goto(BASE + "/inbox", { waitUntil: "networkidle0" });
  check("repository opens this Rust project", !!await page.$('a[href="https://github.com/kayiik/emailflare-rs"]'));
  check("sidebar points to the local API reference", !!await page.$('a[href="/docs"]'));
  await page.goto(BASE + "/docs", { waitUntil: "networkidle0" });
  check("reference covers notification and MCP routes", await page.evaluate(() =>
    !!document.querySelector("#inbox-notifications") && !!document.querySelector("#remote-mcp") &&
    document.body.innerText.includes("/api/inbox/inboxes/{id}/notifications")));
  check("reference credits the original EmailFlare", !!await page.$('a[href="https://github.com/0xdps/emailflare"]'));
  await shot("1-reference");

  // 2. Every route renders without a page error.
  for (const route of routes) {
    pageErrors = [];
    await page.goto(BASE + route, { waitUntil: "networkidle0" });
    await new Promise((r) => setTimeout(r, 250));
    const body = await page.evaluate(() => document.body.innerText);
    const blank = body.trim().length < 20;
    check(`${route} renders`, !blank && pageErrors.length === 0, pageErrors.join(" | ") || "blank page");
  }
  await shot("2-last-route");

  // 3. SPA fallback: an unknown path still serves the app shell.
  const res = await page.goto(BASE + "/totally-unknown-route", { waitUntil: "networkidle0" });
  check("SPA deep link served", res.status() === 200 && (await page.evaluate(() => !!document.querySelector("#root"))));
  check("deep link has no page error", pageErrors.length === 0, pageErrors.join(" | "));

  // 4. API proxy sanity: the session survives a reload.
  await page.goto(BASE + "/inbox", { waitUntil: "networkidle0" });
  check("session persists across reload", !page.url().includes("/login"), page.url());

  // 5. Create an API key through the dialog, then use it as a developer would.
  pageErrors = [];
  await page.goto(BASE + "/keys", { waitUntil: "networkidle0" });
  await page.evaluate(() => {
    const button = [...document.querySelectorAll("button")].find((b) =>
      (b.textContent || "").includes("New API Key"),
    );
    button?.click();
  });
  await page.waitForSelector("#key-name", { timeout: 10000 });
  await page.type("#key-name", "Browser smoke key");
  await page.evaluate(() => {
    const button = [...document.querySelectorAll("button")].find((b) =>
      (b.textContent || "").includes("Create Secret Key"),
    );
    button?.click();
  });
  await page.waitForFunction(() => /eflive_[0-9a-f]{16,}/.test(document.body.innerText), {
    timeout: 15000,
  });
  const apiKey = await page.evaluate(() => document.body.innerText.match(/eflive_[0-9a-f]{16,}/)[0]);
  check("api key created through the UI", apiKey.startsWith("eflive_"));
  await shot("3-api-key");

  // 6. A real send with that key, then the log row in the dashboard.
  const sendResult = await page.evaluate(async (key) => {
    const domain = await fetch("/api/domains", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ name: "ui.example.com" }),
    });
    const send = await fetch("/v1/send", {
      method: "POST",
      headers: { "content-type": "application/json", authorization: "Bearer " + key },
      body: JSON.stringify({
        from: "hello@ui.example.com",
        to: "customer@example.com",
        subject: "UI smoke send",
        text: "sent from the browser suite",
      }),
    });
    return { domain: domain.status, send: send.status, body: await send.text() };
  }, apiKey);
  check(
    "send accepted with the UI-created key",
    sendResult.domain < 300 && sendResult.send === 200,
    JSON.stringify(sendResult),
  );

  pageErrors = [];
  await page.goto(BASE + "/developer/logs", { waitUntil: "networkidle0" });
  await page.waitForFunction(() => document.body.innerText.includes("UI smoke send"), {
    timeout: 15000,
  });
  check("sent email visible in logs", true);
  check("logs page has no page error", pageErrors.length === 0, pageErrors.join(" | "));

  // 7. Provision an agent from the Team page, then bind a key to it from the
  //    link the dialog offers. This is the setup path; it must work in clicks.
  pageErrors = [];
  await page.goto(BASE + "/settings/users", { waitUntil: "networkidle0" });
  await page.evaluate(() => {
    [...document.querySelectorAll("button")].find((b) => (b.textContent || "").trim() === "Add account")?.click();
  });
  await page.waitForSelector("#account-name", { timeout: 10000 });
  await page.type("#account-name", "Browser account");
  await page.type("#account-email", "account-browser@ui.example.com");
  await page.evaluate(() => {
    [...document.querySelectorAll("button")].find((b) => (b.textContent || "").trim() === "Create account")?.click();
  });
  await page.waitForFunction(() => document.body.innerText.includes("One step left"), { timeout: 15000 });
  check("account and mailbox created through the UI", true);
  await shot("4-account");

  await page.evaluate(() => {
    [...document.querySelectorAll("button")]
      .find((b) => (b.textContent || "").includes("Create its API key"))
      ?.click();
  });
  await page.waitForFunction(() => location.pathname === "/keys", { timeout: 15000 });
  await page.evaluate(() => {
    [...document.querySelectorAll("button")].find((b) => (b.textContent || "").includes("New API Key"))?.click();
  });
  await page.waitForSelector("#key-name", { timeout: 10000 });
  // The preset renders once the users fetch resolves, which can land
  // after the dialog opens; wait for it like the other checks do instead
  // of sampling innerText once (a one-shot sample flaked on PR #49's
  // first CI run and passed on the identical head's re-run).
  const preselected = await page
    .waitForFunction(() => document.body.innerText.includes("account-browser@ui.example.com"), { timeout: 15000 })
    .then(() => true)
    .catch(() => false);
  check("account key dialog is preselected", preselected);
  await page.type("#key-name", "Browser account key");
  await page.evaluate(() => {
    [...document.querySelectorAll("button")]
      .find((b) => (b.textContent || "").includes("Create Secret Key"))
      ?.click();
  });
  await page.waitForFunction(() => document.body.innerText.includes("acts as account-browser@ui.example.com"), {
    timeout: 15000,
  });
  check("bound key is listed as the account", true);
  // Let the dialog finish closing before the screenshot, so it shows the list.
  await page.waitForFunction(() => !document.querySelector("#key-name"), { timeout: 5000 });
  check("account pages have no page error", pageErrors.length === 0, pageErrors.join(" | "));
  await shot("5-account-key");

  // 8. Inbound mail shows up as a conversation in the inbox.
  const inbound = await page.evaluate(async () => {
    await fetch("/api/inbox/inboxes", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ email: "support@ui.example.com", name: "Support" }),
    });
    const raw = [
      "From: Alice <alice@example.com>",
      "To: support@ui.example.com",
      "Subject: UI smoke inbound",
      "Message-ID: <ui-smoke-1@example.com>",
      "Content-Type: text/plain; charset=utf-8",
      "",
      "Hello from the inbound path.",
      "",
    ].join("\r\n");
    const res = await fetch("/api/inbound", {
      method: "POST",
      headers: { "content-type": "message/rfc822" },
      body: raw,
    });
    return res.status;
  });
  check("inbound accepted", inbound === 200, inbound);

  pageErrors = [];
  await page.goto(BASE + "/inbox", { waitUntil: "networkidle0" });
  await page.waitForFunction(() => document.body.innerText.includes("UI smoke inbound"), {
    timeout: 15000,
  });
  check("inbound conversation visible in the inbox", true);
  await shot("4-inbox");
  check("inbox page has no page error", pageErrors.length === 0, pageErrors.join(" | "));

  // 9. Trusted senders sheet: a declaration is added and removed from the UI.
  pageErrors = [];
  await page.goto(BASE + "/inbox/settings", { waitUntil: "networkidle0" });
  await page.waitForFunction(() => document.body.innerText.includes("support@ui.example.com"), {
    timeout: 15000,
  });
  await page.evaluate(() => {
    const button = [...document.querySelectorAll("button")].find(
      (b) => (b.textContent || "").trim() === "Trusted",
    );
    button?.click();
  });
  await page.waitForSelector("#trusted-sender", { timeout: 10000 });
  await page.type("#trusted-sender", "partner@partner.test");
  await page.evaluate(() => {
    const button = [...document.querySelectorAll("button")].find((b) =>
      (b.textContent || "").includes("Add trusted sender"),
    );
    button?.click();
  });
  await page.waitForFunction(() => document.body.innerText.includes("partner@partner.test"), {
    timeout: 10000,
  });
  check("trusted sender added through the UI", true);
  await shot("5-trusted-senders");
  check("trusted sheet has no page error", pageErrors.length === 0, pageErrors.join(" | "));

  await page.click('button[aria-label="Remove trusted sender"]');
  await page.waitForFunction(() => !document.body.innerText.includes("partner@partner.test"), {
    timeout: 10000,
  });
  check("trusted sender removed through the UI", true);

  // 10. Keep the personal allowlist inside its own searchable sheet.
  pageErrors = [];
  await page.goto(BASE + "/inbox/notifications", { waitUntil: "networkidle0" });
  const clickName = (name) => page.evaluate((label) => {
    const button = [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === label);
    if (!button) throw new Error("Missing button " + label);
    button.click();
  }, name);
  await page.waitForSelector("#notify-mode");
  await clickName("Configure");
  await page.waitForSelector("#hook-url");
  await page.type("#hook-url", "https://hooks.invalid/private-test-path");
  await page.type("#hook-secret", "whsec_" + Buffer.alloc(32, 7).toString("base64"));
  await clickName("Save webhook");
  await page.waitForFunction(() => document.body.innerText.includes("hooks.invalid") && !document.querySelector("#hook-url"));
  check("webhook path is hidden", !await page.evaluate(() => document.body.innerText.includes("private-test-path")));
  await clickName("Manage");
  await page.waitForSelector('[aria-label="Sender address"]');
  await page.type('[aria-label="Sender address"]', "owner@example.org");
  await clickName("Add");
  const remove = 'button[aria-label="Remove owner@example.org"]';
  await page.waitForSelector(remove);
  await shot("6-senders");
  await page.type('[aria-label="Search allowed senders"]', "absent");
  await page.waitForSelector(remove, { hidden: true });
  await page.keyboard.press("Escape");
  await page.waitForSelector('[aria-label="Sender address"]', { hidden: true, timeout: 3000 }).catch(async () => {
    await page.keyboard.press("Escape");
  });
  await page.waitForSelector('[aria-label="Sender address"]', { hidden: true });
  check("address hidden outside the sheet", !await page.evaluate(() => document.body.innerText.includes("owner@example.org")));
  await page.waitForSelector('[data-slot="sheet-overlay"]', { hidden: true });
  await shot("6-notifications");
  await clickName("Manage");
  await page.waitForSelector(remove);
  await page.click(remove);
  await page.waitForFunction(() => document.body.innerText.includes("Your allowlist is empty."));
  check("notification sender added, filtered and removed", pageErrors.length === 0, pageErrors.join(" | "));

  await browser.close();
  console.log(failures.length === 0 ? "\nUI smoke: all checks passed" : `\nUI smoke: ${failures.length} failed`);
  process.exit(failures.length === 0 ? 0 : 1);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
