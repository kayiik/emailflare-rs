const puppeteer = require("puppeteer-core");

const fs = require("fs");
const path = require("path");
const SHOT_DIR = process.env.SHOT_DIR || path.join(__dirname, "screenshots");
fs.mkdirSync(SHOT_DIR, { recursive: true });
(async () => {
  const browser = await puppeteer.launch({ executablePath: "/usr/bin/google-chrome", headless: "new", args: ["--no-sandbox"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1280, height: 900 });
  page.on("dialog", (d) => d.accept());
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#login:not(.hidden)");
  await page.type('#login-form input[name="email"]', "admin@example.com");
  await page.type('#login-form input[name="password"]', "password123");
  await page.click("#login-form button.primary");
  await page.waitForSelector("#app:not(.hidden)");

  await page.click('a[data-nav="lists"]');
  await page.waitForSelector("#list-name");
  await page.type("#list-name", "Newsletter");
  await page.type("#list-slug", "newsletter");
  await page.type("#list-description", "Monthly product news");
  await page.click("#list-add");
  await page.waitForFunction(() => document.querySelector("#lists")?.textContent.includes("Newsletter"));
  console.log("1. list created via UI");
  await page.screenshot({ path: `${SHOT_DIR}/33-lists.png` });
  await page.click('#lists [data-remove]');
  await page.waitForFunction(() => !document.querySelector("#lists")?.textContent.includes("Newsletter"));
  console.log("2. list deleted via UI");
  console.log("PAGE ERRORS:", errors.length ? errors : "none");
  await browser.close();
})().catch((e) => { console.error("FAILED", e); process.exit(1); });
