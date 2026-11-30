# Browser end-to-end test

`ui.js` drives the real React dashboard (the Vite build embedded in the Rust
binary) in headless Chrome through [`puppeteer-core`](https://pptr.dev/). It is
the only browser suite: the earlier `test.js`–`test5.js` scripts targeted the
retired hand-written static UI and were removed with it. Their API coverage
lives in [`../e2e.py`](../e2e.py).

```bash
cd tests/browser
npm install
E2E_BASE=http://127.0.0.1:8791 node ui.js
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `E2E_BASE` | `http://127.0.0.1:8788` | Base URL of a running server |
| `CHROME_PATH` | `C:\Program Files\Google\Chrome\Application\chrome.exe` on Windows, `/usr/bin/google-chrome` elsewhere | Chrome/Chromium binary |
| `E2E_ADMIN_EMAIL` | `admin@example.com` | Admin used to log in |
| `E2E_ADMIN_PASSWORD` | `password123` | Admin password |
| `SHOT_DIR` | `tests/browser/screenshots-ui` | Where screenshots are written |

## What it checks

1. Setup (on a fresh database) or login, then the app shell.
2. Every top-level route renders with no page error and no console error:
   inbox, people, sequences, inbox settings, developer overview/logs/templates/
   playground/deliverability/suppressions/lists, domains, keys, settings,
   settings/users, settings/security, settings/webhooks, settings/audit.
3. An unknown path serves the SPA shell (history fallback) with `200`.
4. The session survives a reload.
5. An API key created through the dialog is usable: the script creates a
   domain, sends a real message with that key through `/v1/send`, and finds the
   subject in the logs page.
6. Inbound mail posted to `/api/inbound` appears as a conversation in the
   inbox.

The suite needs a running server. Start it on a scratch database so the
setup screen is reachable:

```bash
# terminal 1
BIND=127.0.0.1:8791 AUTO_VERIFY_DOMAINS=1 MAIL_DRIVER=log cargo run

# terminal 2
cd tests/browser && E2E_BASE=http://127.0.0.1:8791 node ui.js
```

Screenshots land in `tests/browser/screenshots-ui/`. The run fails on any page
error or console error other than benign noise; there should be none.
