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
  await page.setViewport({ width: 1280, height: 950 });
  const errors = [];
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
  const shot = (name) => page.screenshot({ path: `${SHOT_DIR}/${name}.png` });
  const log = (...a) => console.log(...a);

  // Setup + domain
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#setup:not(.hidden)");
  await page.type('input[name="name"]', "Admin");
  await page.type('input[name="email"]', "admin@example.com");
  await page.type('input[name="password"]', "password123");
  await page.click("#setup-form button.primary");
  await page.waitForSelector("#app:not(.hidden)", { timeout: 8000 });

  await page.click('a[data-nav="domains"]');
  await page.waitForSelector("#domain-name");
  await page.type("#domain-name", "mail.example.com");
  await page.click("#add-domain");
  await page.waitForFunction(() => document.querySelector("#domains")?.textContent.includes("mail.example.com"));
  log("1. admin + domain ready");

  // Playground send
  await page.click('a[data-nav="playground"]');
  await page.waitForSelector("#pg-from");
  await page.type("#pg-from", "hello@mail.example.com");
  await page.type("#pg-to", "casey@example.com");
  await page.type("#pg-subject", "Playground hello");
  await page.type("#pg-html", "<p>Hi from the playground</p>");
  await page.click("#pg-send");
  await page.waitForFunction(() => document.querySelector("#pg-result")?.textContent.includes('"status"'), { timeout: 8000 });
  const pgResult = await page.$eval("#pg-result", (el) => el.textContent);
  log("2. playground send result:", pgResult.replace(/\s+/g, " ").slice(0, 90));
  await shot("20-playground");

  // Logs show it
  await page.click('a[data-nav="logs"]');
  await page.waitForFunction(() => document.querySelector("#logs")?.textContent.includes("Playground hello"));
  log("3. delivery log contains playground message");

  // Suppressions: add + import + delete
  await page.click('a[data-nav="suppressions"]');
  await page.waitForSelector("#sup-email");
  await page.type("#sup-email", "blocked@example.com");
  await page.select("#sup-reason", "manual");
  await page.click("#sup-add");
  await page.waitForFunction(() => document.querySelector("#suppressions")?.textContent.includes("blocked@example.com"));
  log("4. suppression added");

  await page.type("#sup-import", "one@example.com, two@example.com");
  await page.click("#sup-import-go");
  await page.waitForFunction(() => document.querySelector("#suppressions")?.textContent.includes("one@example.com"));
  const supRows = await page.$$eval("#suppressions tr", (rows) => rows.length);
  log("5. bulk import done, rows:", supRows);
  await shot("21-suppressions");

  // Sending to a suppressed address is blocked
  const suppressedSend = await page.evaluate(async () => {
    const res = await fetch("/api/playground/send", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ from: "hello@mail.example.com", to: "blocked@example.com", subject: "Should not arrive", html: "<p>x</p>" }),
    });
    return { status: res.status, body: await res.json() };
  });
  log("6. suppressed send:", JSON.stringify(suppressedSend).slice(0, 120));

  // Remove the manual suppression
  await page.evaluate(() => {
    const row = [...document.querySelectorAll("#suppressions tr")].find((tr) => tr.textContent.includes("blocked@example.com"));
    row.querySelector("[data-remove]").click();
  });
  await page.waitForFunction(() => !document.querySelector("#suppressions")?.textContent.includes("blocked@example.com"));
  log("7. suppression removed");

  // Webhooks
  await page.click('a[data-nav="webhooks"]');
  await page.waitForSelector("#wh-url");
  await page.type("#wh-url", "https://example.com/hooks/emailflare");
  await page.type("#wh-events", "email.sent, email.failed");
  await page.click("#wh-add");
  await page.waitForFunction(() => document.querySelector("#webhooks")?.textContent.includes("example.com/hooks"));
  const secret = await page.$eval("#wh-secret", (el) => el.textContent);
  log("8. webhook created:", secret.slice(0, 40) + "…");
  await shot("22-webhooks");

  // Audit
  await page.click('a[data-nav="audit"]');
  await page.waitForFunction(() => document.querySelectorAll("#audit tr").length > 3);
  const auditRows = await page.$$eval("#audit tr td:first-child", (cells) => cells.map((c) => c.textContent));
  log("9. audit actions:", auditRows.slice(0, 6).join(", "));
  await shot("23-audit");

  // Users
  await page.click('a[data-nav="users"]');
  await page.waitForSelector("#users tr");
  const users = await page.$$eval("#users tr", (rows) => rows.map((r) => r.innerText.replace(/\s+/g, " ").trim()));
  log("10. users:", JSON.stringify(users));
  await shot("24-users");

  // Inbound → People
  await page.evaluate(async () => {
    await fetch("/api/inbound", {
      method: "POST",
      headers: { "content-type": "message/rfc822" },
      body: [
        "From: Dana <dana@example.com>",
        "To: support@mail.example.com",
        "Subject: Question about pricing",
        "Message-ID: <people-1@example.com>",
        "Content-Type: text/plain; charset=utf-8",
        "",
        "Hi, what does the pro plan cost?",
        "",
      ].join("\r\n"),
    });
  });
  await page.click('a[data-nav="people"]');
  await page.waitForFunction(() => document.querySelector("#people")?.textContent.includes("dana@example.com"), { timeout: 5000 });
  await page.click('#people tr[data-id]');
  await page.waitForFunction(() => document.querySelector("#person-panel")?.textContent.includes("pro plan cost"));
  log("11. people list + person thread works");
  await shot("25-people");

  log("PAGE ERRORS:", errors.length ? JSON.stringify(errors, null, 2) : "none");
  await browser.close();
})().catch((error) => {
  console.error("TEST FAILED:", error);
  process.exit(1);
});
