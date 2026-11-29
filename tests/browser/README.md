# Browser end-to-end tests

These scripts drive the real dashboard in headless Chrome through
[`puppeteer-core`](https://pptr.dev/). They use the system Chrome binary at
`/usr/bin/google-chrome`; install Chrome/Chromium or edit `executablePath` in
the scripts if yours lives elsewhere.

```bash
cd tests/browser
npm install
node test.js
```

Screenshots and the generated API key are written to `tests/browser/screenshots/`
(override with `SHOT_DIR=/tmp/shots`).

## Scripts and prerequisites

Each script expects a **fresh database** unless noted, because every run
creates `admin@example.com` / `password123` through the setup screen.

| Script | Covers | Database |
| --- | --- | --- |
| `test.js` | setup, domain, API key, template, inbox, send, inbound, thread reply, logs, stats | fresh |
| `test2.js` | TOTP setup/enable, backup codes, invite creation and acceptance, member view, TOTP login and disable | fresh |
| `test3.js` | domain, playground, suppression add/import, webhook, audit, users, people | fresh |
| `test4.js` | forgot password → reset link from the log → login → change password | run after `test3.js` (needs an existing admin) |
| `test5.js` | list creation and deletion | any database with `admin@example.com` / `password123` |

`test4.js` reads the reset link from the server log:

```bash
LOGFILE=/path/to/server.log node test4.js
```

The server must be started with its stdout/stderr redirected to `LOGFILE` (the
default `log` mail driver prints `password reset link (log driver): …`).

## Suggested sequence

```bash
# terminal 1
rm -rf data && cargo run 2>&1 | tee /tmp/emailflare.log

# terminal 2
cd tests/browser && npm install

# test.js
node test.js

# test2.js — restart with a fresh database first
# test3.js — restart with a fresh database first
LOGFILE=/tmp/emailflare.log node test4.js
node test5.js
```

Each "restart with a fresh database" means stopping the server, `rm -rf data`,
and starting it again. The scripts fail fast if the setup/login screen does not
match the expected state.

Expected benign console noise: `/api/auth/me` returns `401` before login, which
Chrome logs as a failed resource. Anything else is reported under
`PAGE ERRORS`.
