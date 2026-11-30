# emailflare-rs

Rust rebuild of EmailFlare: HTTP send API plus shared team inbox in one binary.
Private repo `kayiik/emailflare-rs`. Upstream TypeScript app: `0xdps/emailflare`.

## Stack
- Rust 2021 / cargo, axum 0.8, tokio, sqlx + SQLite
- data: one file, `./data/emailflare.db`
- tests: Python 3.12 clients (`requests`, `websockets`); browser suite needs Chrome

## Commands
Taken from `Makefile`, `.github/workflows/ci.yml`, `docs/TESTING.md`.

```sh
cargo build --locked            # exactly what CI runs
cargo run                       # serves http://127.0.0.1:8788
rm -rf data                     # fresh DB; /api/setup succeeds only once
python3 tests/e2e.py            # 152 black-box checks, needs a running server
```

Environment CI sets for a run:
`BIND=127.0.0.1:8788`, `PUBLIC_URL=http://127.0.0.1:8788`,
`DATABASE_URL=sqlite://data/emailflare.db?mode=rwc`, `DATA_DIR=./data`,
`SESSION_SECRET=...`, `MAIL_DRIVER=log`, `AUTO_VERIFY_DOMAINS=1`.

## Definition of done
- `cargo build --locked` clean
- server answers `GET /health` with 200
- `python3 tests/e2e.py` prints `152/152 checks passed, 0 failed`
- diff read by someone other than the author
- this file still true

## Traps
- `tests/e2e.py` needs a **fresh** database: run `rm -rf data` first.
- The suite binds port **8799** for its webhook receiver; 8788 and 8799 must be free.
- Browser suite (`tests/browser`) needs Chrome at `/usr/bin/google-chrome` and
  `npm install` there. Not available on this box; do not claim it ran.
- Build needs a C compiler: `libsqlite3-sys` compiles SQLite and `ring` compiles
  crypto. On a box with none, portable `zig cc` works as `CC`, plus an explicit
  `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER`; no root needed.

## Status
- owner agent: none yet
- current next step: first pass of the server loop (build -> serve -> drive) on a box with cargo
