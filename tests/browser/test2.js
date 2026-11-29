const puppeteer = require("puppeteer-core");

const fs = require("fs");
const path = require("path");
const SHOT_DIR = process.env.SHOT_DIR || path.join(__dirname, "screenshots");
fs.mkdirSync(SHOT_DIR, { recursive: true });
const crypto = require("crypto");

const BASE = "http://127.0.0.1:8788";

function base32Decode(input) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0;
  let value = 0;
  const out = [];
  for (const char of input.replace(/=+$/, "").toUpperCase()) {
    value = (value << 5) | alphabet.indexOf(char);
    bits += 5;
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return Buffer.from(out);
}

function totp(secret) {
  const counter = Math.floor(Date.now() / 1000 / 30);
  const buffer = Buffer.alloc(8);
  buffer.writeBigUInt64BE(BigInt(counter));
  const digest = crypto.createHmac("sha1", base32Decode(secret)).update(buffer).digest();
  const offset = digest[digest.length - 1] & 0x0f;
  const code = (digest.readUInt32BE(offset) & 0x7fffffff) % 1_000_000;
  return String(code).padStart(6, "0");
}

(async () => {
  const browser = await puppeteer.launch({
    executablePath: "/usr/bin/google-chrome",
    headless: "new",
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });
  const log = (...a) => console.log(...a);
  const errors = [];

  const adminContext = await browser.createBrowserContext();
  const page = await adminContext.newPage();
  await page.setViewport({ width: 1280, height: 900 });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
  const shot = (name, p = page) => p.screenshot({ path: `${SHOT_DIR}/${name}.png` });

  // 1. Admin signup
  await page.goto(BASE + "/", { waitUntil: "networkidle0" });
  await page.waitForSelector("#setup:not(.hidden)");
  await page.type('input[name="name"]', "Admin");
  await page.type('input[name="email"]', "admin@example.com");
  await page.type('input[name="password"]', "password123");
  await page.click("#setup-form button.primary");
  await page.waitForSelector("#app:not(.hidden)", { timeout: 8000 });
  log("1. admin created and signed in");

  // 2. Settings page
  await page.click('a[data-nav="settings"]');
  await page.waitForSelector("#totp-panel #totp-start");
  log("2. settings page shows TOTP off and invites form");
  await shot("10-settings");

  // 3. TOTP setup
  await page.click("#totp-start");
  await page.waitForSelector("#totp-setup pre");
  const secret = (await page.$eval("#totp-setup pre", (el) => el.textContent)).trim();
  log("3. TOTP secret shown:", secret.slice(0, 6) + "…");
  await shot("11-totp-setup");
  await page.type("#totp-code", totp(secret));
  await page.click("#totp-enable");
  await page.waitForSelector("#totp-done");
  const backupCodes = (await page.$eval("#totp-panel pre", (el) => el.textContent)).trim().split("\n");
  log("4. TOTP enabled, backup codes:", backupCodes.length, backupCodes[0]);
  await shot("12-totp-backup-codes");
  await page.click("#totp-done");
  await page.waitForSelector("#totp-panel #totp-disable");
  log("5. TOTP status now on");

  // 4. Invite a member through the UI
  await page.type("#invite-new-email", "member@example.com");
  await page.select("#invite-new-type", "member");
  await page.select("#invite-new-access", "inbox");
  await page.click("#invite-new");
  await page.waitForFunction(() => document.querySelector("#invite-link")?.textContent.includes("token="));
  const acceptUrl = (await page.$eval("#invite-link", (el) => el.textContent)).replace(/^Invite link:\s*/, "");
  log("6. invite created via UI:", acceptUrl);
  await page.waitForFunction(() => document.querySelector("#invites")?.textContent.includes("member@example.com"));
  await shot("13-invites");

  // 5. Accept the invite in a clean browser profile
  const memberContext = await browser.createBrowserContext();
  const member = await memberContext.newPage();
  await member.setViewport({ width: 1280, height: 900 });
  member.on("pageerror", (e) => errors.push("member pageerror: " + e.message));
  await member.goto(acceptUrl, { waitUntil: "networkidle0" });
  await member.waitForSelector("#invite:not(.hidden)");
  log("7. invite accept screen:", await member.$eval("#invite-email", (el) => el.textContent));
  await shot("14-invite-accept", member);
  await member.type('#invite-form input[name="name"]', "Member");
  await member.type('#invite-form input[name="password"]', "password123");
  await member.click("#invite-form button.primary");
  await member.waitForSelector("#app:not(.hidden)", { timeout: 8000 });
  const memberWho = await member.$eval("#who", (el) => el.textContent);
  log("8. member accepted invite and is signed in as:", memberWho);
  await member.click('a[data-nav="settings"]');
  await member.waitForSelector("#totp-panel");
  const hasInviteForm = await member.$("#invite-new") !== null;
  log("9. member sees invite admin form?", hasInviteForm);
  await shot("15-member-settings", member);

  // 6. Admin signs out, signs back in with TOTP
  await page.click("#logout");
  await page.waitForSelector("#login:not(.hidden)");
  await page.type('#login-form input[name="email"]', "admin@example.com");
  await page.type('#login-form input[name="password"]', "password123");
  await page.type('#login-form input[name="otp"]', totp(secret));
  await shot("16-login-otp");
  await page.click("#login-form button.primary");
  await page.waitForSelector("#app:not(.hidden)", { timeout: 8000 });
  log("10. admin logged in with TOTP code");
  await page.click('a[data-nav="settings"]');
  await page.waitForSelector("#totp-panel #totp-disable");
  log("11. TOTP still enabled after fresh login");

  // 7. Disable TOTP again
  await page.type("#totp-code", totp(secret));
  await page.click("#totp-disable");
  await page.waitForSelector("#totp-panel #totp-start");
  log("12. TOTP disabled again");
  await shot("17-totp-disabled");

  log("PAGE ERRORS:", errors.length ? JSON.stringify(errors, null, 2) : "none");
  await browser.close();
})().catch((error) => {
  console.error("TEST FAILED:", error);
  process.exit(1);
});
