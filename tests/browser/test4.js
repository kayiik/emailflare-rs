const puppeteer = require("puppeteer-core");

const fs = require("fs");
const path = require("path");
const SHOT_DIR = process.env.SHOT_DIR || path.join(__dirname, "screenshots");
fs.mkdirSync(SHOT_DIR, { recursive: true });

const BASE = "http://127.0.0.1:8788";
const LOGFILE = process.env.LOGFILE;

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
  const shot = (name, p = page) => p.screenshot({ path: `${SHOT_DIR}/${name}.png` });
  const log = (...a) => console.log(...a);

  // 1. Forgot password from the login screen
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#login:not(.hidden)");
  await page.click("#forgot-link");
  await page.waitForSelector("#forgot:not(.hidden)");
  log("1. forgot password screen opened from login");
  await page.type('#forgot-form input[name="email"]', "admin@example.com");
  await shot("30-forgot");
  await page.click("#forgot-form button.primary");
  await page.waitForFunction(() => document.querySelector("#forgot-msg")?.textContent.includes("reset link"));
  log("2. reset email accepted:", await page.$eval("#forgot-msg", (el) => el.textContent));

  // 2. Pull the reset link out of the server log (log mail driver)
  const output = fs.readFileSync(LOGFILE, "utf8");
  const matches = [...output.matchAll(/password reset link[^:]*: (http:\/\/\S+)/g)];
  if (!matches.length) throw new Error("No reset link found in server log");
  const resetUrl = matches[matches.length - 1][1].replace(/[^\x21-\x7e]/g, "");
  log("3. reset link from server log:", resetUrl.slice(0, 60) + "…");

  // 3. Open it in a clean profile and set a new password
  const cleanContext = await browser.createBrowserContext();
  const resetPage = await cleanContext.newPage();
  await resetPage.setViewport({ width: 1280, height: 900 });
  await resetPage.goto(resetUrl, { waitUntil: "networkidle0" });
  await resetPage.waitForSelector("#reset:not(.hidden)");
  log("4. reset screen rendered for token");
  await resetPage.type('#reset-form input[name="password"]', "password456");
  await resetPage.type('#reset-form input[name="confirm"]', "password456");
  await shot("31-reset", resetPage);
  await resetPage.click("#reset-form button.primary");
  await resetPage.waitForFunction(() => document.querySelector("#reset-msg")?.textContent.includes("updated"));
  log("5. password reset submitted");

  // 4. Old password fails, new one works
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#login:not(.hidden)");
  await page.type('#login-form input[name="email"]', "admin@example.com");
  await page.type('#login-form input[name="password"]', "password123");
  await page.click("#login-form button.primary");
  await page.waitForFunction(() => document.querySelector("#login-error")?.textContent.includes("Invalid"));
  log("6. old password rejected:", await page.$eval("#login-error", (el) => el.textContent));

  await page.click('#login-form input[name="password"]', { clickCount: 3 });
  await page.type('#login-form input[name="password"]', "password456");
  await page.click("#login-form button.primary");
  await page.waitForSelector("#app:not(.hidden)", { timeout: 8000 });
  log("7. new password accepted, signed in");

  // 5. Change password back from Settings
  await page.click('a[data-nav="settings"]');
  await page.waitForSelector("#pw-current");
  await page.type("#pw-current", "password456");
  await page.type("#pw-new", "password123");
  await page.click("#pw-change");
  await page.waitForFunction(() => document.querySelector("#pw-msg")?.textContent.includes("updated"));
  log("8. change-password form works:", await page.$eval("#pw-msg", (el) => el.textContent));
  await shot("32-change-password");

  log("PAGE ERRORS:", errors.length ? JSON.stringify(errors, null, 2) : "none");
  await browser.close();
})().catch((error) => {
  console.error("TEST FAILED:", error);
  process.exit(1);
});
