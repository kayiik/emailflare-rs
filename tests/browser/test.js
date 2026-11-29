const puppeteer = require("puppeteer-core");

const fs = require("fs");
const path = require("path");
const SHOT_DIR = process.env.SHOT_DIR || path.join(__dirname, "screenshots");
fs.mkdirSync(SHOT_DIR, { recursive: true });

const BASE = "http://127.0.0.1:8788";

(async () => {
  const browser = await puppeteer.launch({
    executablePath: "/usr/bin/google-chrome",
    headless: "new",
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });
  const page = await browser.newPage();
  await page.setViewport({ width: 1280, height: 900 });

  const errors = [];
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });

  const shot = async (name) => page.screenshot({ path: `${SHOT_DIR}/${name}.png` });
  const log = (...a) => console.log(...a);

  // 1. First visit → setup screen
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#setup:not(.hidden)");
  log("1. setup screen visible");
  await shot("1-setup");

  // 2. Create the admin account through the form
  await page.type('input[name="name"]', "Admin");
  await page.type('input[name="email"]', "admin@example.com");
  await page.type('input[name="password"]', "password123");
  await page.click("#setup-form button.primary");
  await page.waitForSelector("#app:not(.hidden)", { timeout: 8000 });
  log("2. logged in, app shell visible");
  await shot("2-inbox-empty");

  // 3. Domains: add one through the UI
  await page.click('a[data-nav="domains"]');
  await page.waitForSelector("#domain-name");
  await page.type("#domain-name", "mail.example.com");
  await page.click("#add-domain");
  await page.waitForFunction(() => document.querySelector("#domains")?.textContent.includes("mail.example.com"));
  log("3. domain added via UI");
  await shot("3-domains");

  // 4. API keys: create one and capture the raw key
  await page.click('a[data-nav="keys"]');
  await page.waitForSelector("#key-name");
  await page.type("#key-name", "Browser key");
  await page.click("#add-key");
  await page.waitForFunction(() => document.querySelector("#new-key")?.textContent.includes("eflive_"));
  const key = await page.$eval("#new-key", (el) => el.textContent.match(/eflive_[a-f0-9]+/)[0]);
  log("4. api key created via UI:", key.slice(0, 14) + "…");
  await shot("4-keys");

  // 5. Templates: add one through the UI
  await page.click('a[data-nav="templates"]');
  await page.waitForSelector("#tpl-name");
  await page.type("#tpl-name", "Browser template");
  await page.type("#tpl-slug", "browser-template");
  await page.type("#tpl-subject", "Hello {{name}}");
  await page.type("#tpl-html", "<p>Hi {{name}}</p>");
  await page.click("#add-tpl");
  await page.waitForFunction(() => document.querySelector("#templates")?.textContent.includes("browser-template"));
  log("5. template created via UI");
  await shot("5-templates");

  // 6. Inbox: create a shared inbox through the UI
  await page.click('a[data-nav="inbox"]');
  await page.waitForSelector("#inbox-email");
  await page.type("#inbox-email", "support@mail.example.com");
  await page.click("#add-inbox");
  await new Promise((r) => setTimeout(r, 600));
  log("6. inbox created via UI");

  // 7. Send a transactional email with the key (what a developer would do)
  const send = await page.evaluate(async (apiKey) => {
    const res = await fetch("/v1/send", {
      method: "POST",
      headers: { "content-type": "application/json", authorization: "Bearer " + apiKey },
      body: JSON.stringify({
        from: "hello@mail.example.com",
        to: "customer@example.com",
        subject: "Hello from the browser test",
        templateSlug: "browser-template",
        variables: { name: "Casey" },
      }),
    });
    return { status: res.status, body: await res.json() };
  }, key);
  log("7. send via API:", JSON.stringify(send));

  // 8. Inbound mail (as if the MTA delivered it)
  const inbound = await fetch(BASE + "/api/inbound", {
    method: "POST",
    headers: { "content-type": "message/rfc822" },
    body: [
      "From: Alice <alice@example.com>",
      "To: support@mail.example.com",
      "Subject: Cannot log in",
      "Message-ID: <ui-1@example.com>",
      "Content-Type: text/plain; charset=utf-8",
      "",
      "Hi team, I cannot log in. Can you help?",
      "",
    ].join("\r\n"),
  });
  log("8. inbound:", inbound.status, await inbound.text());

  // 9. Back to inbox → thread appears → open → reply through the UI
  await page.reload({ waitUntil: "networkidle0" });
  await page.waitForSelector("#app:not(.hidden)");
  await page.waitForSelector(".thread", { timeout: 5000 });
  log("9. thread visible in inbox");
  await shot("6-inbox-thread-list");
  await page.click(".thread");
  await page.waitForSelector("#reply-form");
  await page.type("#reply-form textarea", "Hi Alice, please reset your password — the UI works.");
  await page.click("#reply-form button.primary");
  await page.waitForFunction(() => document.querySelectorAll(".msg").length >= 2, { timeout: 5000 });
  log("10. reply sent through the UI, conversation has", await page.$$eval(".msg", (n) => n.length), "messages");
  await shot("7-thread-reply");

  // 10. Logs
  await page.click('a[data-nav="logs"]');
  await page.waitForSelector("#logs tr");
  const logRows = await page.$$eval("#logs tr", (rows) => rows.length);
  log("11. logs view rows:", logRows);
  await shot("8-logs");

  // 11. Overview
  await page.click('a[data-nav="stats"]');
  await page.waitForSelector(".stat");
  log("12. stats cards:", await page.$$eval(".stat b", (n) => n.map((x) => x.textContent)));
  await shot("9-stats");

  log("PAGE ERRORS:", errors.length ? JSON.stringify(errors, null, 2) : "none");
  fs.writeFileSync(`${SHOT_DIR}/api-key.txt`, key);
  await browser.close();
})().catch((error) => {
  console.error("TEST FAILED:", error);
  process.exit(1);
});