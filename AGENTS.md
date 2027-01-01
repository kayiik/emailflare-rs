# emailflare-rs

Rust rebuild of EmailFlare: HTTP send API plus shared team inbox in one binary.
Public repo `kayiik/emailflare-rs`. Upstream TypeScript app: `0xdps/emailflare`.

## Stack
- Rust 2021 / cargo, axum 0.8, tokio, sqlx + SQLite
- dashboard: `ui/` is the React + Vite app; `npm run build` writes `ui/dist`,
  which `rust-embed` compiles into the binary (see `build.rs`)
- data: one file, `./data/emailflare.db`
- tests: Python 3.12 clients (`requests`, `websockets`); browser suite
  `tests/browser/ui.js` needs Chrome

## Commands
Taken from `Makefile`, `.github/workflows/ci.yml`, `docs/TESTING.md`, `README.md`.

```sh
# 1. build the dashboard first — cargo embeds whatever is in ui/dist
cd ui && npm ci && npm run build && cd ..

cargo build --locked            # exactly what CI runs
cargo clippy --all-targets --locked -- -D warnings   # CI gate

# 2. environment CI uses. AUTO_VERIFY_DOMAINS=1 is required for 237/237:
# without it the two live-DNS checks fail and the suite is 235/237.
export BIND=127.0.0.1:8788 \
  PUBLIC_URL=http://127.0.0.1:8788 \
  DATABASE_URL='sqlite://data/emailflare.db?mode=rwc' \
  DATA_DIR=./data \
  SESSION_SECRET="$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')" \
  MAIL_DRIVER=log \
  AUTO_VERIFY_DOMAINS=1

rm -rf data                     # fresh DB; /api/setup succeeds only once
cargo run                       # terminal 1: serves http://127.0.0.1:8788
```

```sh
# terminal 2: Python test clients. Repo CI uses `pip install requests websockets`;
# this box has no pip, so uv supplies them without touching the system.
uv run --with requests --with websockets python3 tests/e2e.py   # 237 black-box checks
```

`build.rs` creates an empty `ui/dist` when it is missing, so a cold clone still
compiles. The binary then has no `index.html`: `/` returns **503
"Dashboard not built"** until `npm ci && npm run build` runs in `ui/` and the
binary is rebuilt. `ui/dist` is gitignored; it is not in the checkout.

Browser suite (needs Chrome at `/usr/bin/google-chrome`):

```sh
cd tests/browser && npm install
E2E_BASE=http://127.0.0.1:8788 node ui.js   # screenshots-ui/
```

CI sets the same environment values as the export block above. Plain
`python3 tests/e2e.py` works once `requests` and `websockets` are installed.

## Definition of done
- dashboard built: `cd ui && npm ci && npm run build`
- `cargo build --locked` clean
- `cargo clippy --all-targets --locked -- -D warnings` clean
- `cd integrations/cloudflare && npm test` clean (11 Worker adapter checks)
- `python3 tests/api-docs.py` clean (the API endpoint index matches the router)
- server answers `GET /health` with 200
- `GET /` returns 200 with the dashboard HTML (not 503)
- the suite prints `237/237 checks passed, 0 failed` with the environment above;
  with `AUTO_VERIFY_DOMAINS` unset it is `235/237` (two domain checks fail)
- diff read by someone other than the author
- this file still true

## Traps
- Build the dashboard before `cargo build` if `/` must work: without `ui/dist`
  the build is green but `/` is 503. Rebuild after any `ui/` change.
- `tests/e2e.py` needs a **fresh** database: run `rm -rf data` first.
- The suite binds port **8799** for its webhook receiver; 8788 and 8799 must be free.
- Browser suite (`tests/browser/ui.js`) needs Chrome at `/usr/bin/google-chrome`,
  `npm install` in `tests/browser`, and `E2E_BASE`; run it against port 8788.
  Not available on this box; do not claim it ran.
- Build needs a C compiler: `libsqlite3-sys` compiles SQLite and `ring` compiles
  crypto. On a box with none, portable `zig cc` works as `CC`, plus an explicit
  `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER`; no root needed.

## Status
- owner agent: EmailFlare Owner (OSS foundation owner seat, seated 2026-12-31)
- current next step: signed MCP server support is merged (#35) but held from production use until a client signer passes an interop test; issue #36 (inbound Worker diagnostics rollout) waits on Cloudflare access
