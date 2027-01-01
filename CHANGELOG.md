# Changelog

All notable changes to EmailFlare are documented in this file. Every entry is
sourced from a merged pull request and links to it.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

- Optional signed authentication for shared MCP connectors: short-lived Ed25519 proofs replace reusable mailbox tokens for connectors created with `authMode: "signed"` ([#35](https://github.com/kayiik/emailflare-rs/pull/35)).
- GitHub Actions are pinned to full commit SHAs and Dependabot is configured for Cargo, npm and GitHub Actions updates ([#37](https://github.com/kayiik/emailflare-rs/pull/37)).

## [0.3.0] - 2026-12-13

### Added

- One shared remote MCP app can now serve several agents: a connector key
  authenticates the app, and each call carries `inbox` and `mailboxToken` so it
  is scoped to one mailbox. Admins issue and revoke both kinds of credential in
  **API keys → MCP connectors**, and a secret is shown once. Removing a
  membership or a connector cascades to its grants
  ([#33](https://github.com/kayiik/emailflare-rs/pull/33)).

## [0.2.0] - 2026-12-13

### Added

- Per-account inbox notifications: one signed HTTPS webhook per mailbox,
  off by default, for all mail or exact addresses. The UI adds **Inbox → My
  notifications** with a separate searchable sender list, and REST, the typed
  client and MCP manage the same preferences
  ([#31](https://github.com/kayiik/emailflare-rs/pull/31)).
- The webhook outbox queues `email.received` with IDs only, signs deliveries
  with Standard Webhooks, retries transient failures, and offers a test event,
  history and manual retry ([#31](https://github.com/kayiik/emailflare-rs/pull/31)).
- The stateless Rust `/mcp` endpoint exposes 19 named mailbox operations and
  validates a live member key ([#31](https://github.com/kayiik/emailflare-rs/pull/31)).
- Bundled API docs ship with the release
  ([#31](https://github.com/kayiik/emailflare-rs/pull/31)).
- Replies can target the author of a particular message in a thread
  ([#31](https://github.com/kayiik/emailflare-rs/pull/31)).

### Changed

- Deleting an account is now one transaction: memberships, credentials,
  notification preferences, queued webhooks and unredeemed invitations are
  revoked, pending sends from deleted keys are cancelled, and the audit entry
  commits with the deletion
  ([#32](https://github.com/kayiik/emailflare-rs/pull/32)).
- Personal inboxes are removed only when the service recorded ownership at
  provisioning. Pre-existing and shared inboxes, messages, contacts,
  attachments and audit history are kept, and a new account no longer inherits
  other members' mailboxes, correspondence or settings
  ([#32](https://github.com/kayiik/emailflare-rs/pull/32)).

### Security

- A revoked member or key loses mailbox access, and an account deletion cannot
  leave a pending send or a live webhook behind
  ([#32](https://github.com/kayiik/emailflare-rs/pull/32)).

## [0.1.1] - 2026-12-13

### Security

- Reset links, email addresses, message fields and raw request or webhook URLs
  are no longer written to diagnostics. The public reset response and delivery
  behaviour are unchanged
  ([#30](https://github.com/kayiik/emailflare-rs/pull/30)).

### Fixed

- Internal mail, storage, scheduling and inbound errors report fixed labels
  instead of the values that caused them
  ([#30](https://github.com/kayiik/emailflare-rs/pull/30)).

## [0.1.0] - 2026-12-07

### Added

- Tag-driven releases publish static Linux x86_64 and aarch64 binaries, a
  universal macOS binary, a Windows x86_64 binary, `SHA256SUMS`, and a
  multi-arch `ghcr.io/kayiik/emailflare-rs` image tagged `X.Y.Z`, `X.Y` and
  `latest` ([#23](https://github.com/kayiik/emailflare-rs/pull/23)).
- API keys can be bound to an account and act as that user, with an optional
  `from` restriction on `/v1/send`. Credential routes stay cookie-only
  ([#6](https://github.com/kayiik/emailflare-rs/pull/6)).
- Newer-than polling for inbox threads and counts via `?since=` with a cursor,
  and `Idempotency-Key` support on compose so a retry cannot double-send
  ([#6](https://github.com/kayiik/emailflare-rs/pull/6)).
- Inbound adapters for Cloudflare Email Routing and a Postfix relay, both
  delivering to the MTA-agnostic `POST /api/inbound`, with spam scores stored
  rather than enforced ([#7](https://github.com/kayiik/emailflare-rs/pull/7)).
- Per-inbox trusted-sender declarations for an address or domain, plus a
  computed `trust` and `trust_reason` on inbound messages. A declaration grants
  no capability: it does not bypass spam scoring, skip unknown-recipient
  handling or permit sending
  ([#10](https://github.com/kayiik/emailflare-rs/pull/10)).
- A **Trusted** sheet in Settings → Inboxes to list, add and remove
  trusted-sender declarations, with subdomains off by default
  ([#12](https://github.com/kayiik/emailflare-rs/pull/12)).
- Thread labels and a junk view. Mail whose topmost `Authentication-Results`
  reports `dmarc=fail` or `softfail` gets the `unauthenticated` label, which
  never blocks delivery; junk is a label, never a silent delete
  ([#11](https://github.com/kayiik/emailflare-rs/pull/11)).
- An agent surface: a dependency-free typed client with task-shaped methods,
  a skill with progressive-disclosure references, and evals
  ([#13](https://github.com/kayiik/emailflare-rs/pull/13)).
- A two-tool Code Mode MCP server, `search` and `execute`, over the agent
  client, with a 5 second synchronous and 30 second call budget
  ([#14](https://github.com/kayiik/emailflare-rs/pull/14)).
- `listInboxes()` in the agent client, so an agent holding only the client can
  reach inbox ids for declarations and addresses for `from`
  ([#16](https://github.com/kayiik/emailflare-rs/pull/16)).
- One-call provisioning of an account and its mailbox, a per-key rate budget,
  and a documented setup path that no longer needs `curl`. A duplicate human
  account is refused with `409`
  ([#19](https://github.com/kayiik/emailflare-rs/pull/19)).

### Changed

- The envelope recipient now wins over the `To:` header, which fixes BCC and
  catch-all delivery landing in the wrong inbox
  ([#7](https://github.com/kayiik/emailflare-rs/pull/7)).
- Provisioning is named after what it creates: `POST /api/admin/users` with
  `createInbox`, and **Team → Add account**. The agent-specific endpoint and
  badge are gone ([#20](https://github.com/kayiik/emailflare-rs/pull/20)).
- The agent docs describe the mailbox and its fields rather than prescribing
  judgement; the triage policy reference and policy-based evals were removed
  ([#18](https://github.com/kayiik/emailflare-rs/pull/18)).
- Attachment downloads reduce the declared type to its essence and validate it
  against the RFC 9110 token grammar; a malformed value becomes
  `application/octet-stream` ([#17](https://github.com/kayiik/emailflare-rs/pull/17)).

### Fixed

- The inbound path reads the topmost `Authentication-Results` header instead of
  three non-standard headers, so SPF, DKIM and DMARC verdicts are recorded.
  A missing header is `NULL`, meaning no evidence, never `fail`
  ([#9](https://github.com/kayiik/emailflare-rs/pull/9)).
- The agent client retries a transport failure or a 5xx on send and reuses the
  same `Idempotency-Key`; a 4xx is never retried
  ([#15](https://github.com/kayiik/emailflare-rs/pull/15)).

### Security

- Attachment downloads are always `Content-Disposition: attachment` with
  `X-Content-Type-Options: nosniff` and a `default-src 'none'; sandbox` content
  security policy, so an HTML or SVG attachment cannot render on the instance
  origin ([#17](https://github.com/kayiik/emailflare-rs/pull/17)).

### Docs

- Added `AGENTS.md` with the real build, test and run commands
  ([#1](https://github.com/kayiik/emailflare-rs/pull/1)).
- Documented the trust model behind authentication results and labels
  ([#9](https://github.com/kayiik/emailflare-rs/pull/9)).
- Refreshed the docs after the account and mailbox refactor: 237 functional
  checks, `API_KEY_RPM` in the environment table, and account-bound key auth
  naming ([#21](https://github.com/kayiik/emailflare-rs/pull/21)).

### CI

- The end-to-end suite is self-contained
  ([#2](https://github.com/kayiik/emailflare-rs/pull/2)).
- The browser suite runs on pull requests
  ([#5](https://github.com/kayiik/emailflare-rs/pull/5)).
- Container scripts pin LF line endings
  ([#8](https://github.com/kayiik/emailflare-rs/pull/8)).
- `tests/api-docs.py` compares the endpoint index in `docs/API.md` with the
  router and fails the build when a route has no entry
  ([#22](https://github.com/kayiik/emailflare-rs/pull/22)).
- Release asset collection ignores buildx records, which had broken the first
  release run ([#24](https://github.com/kayiik/emailflare-rs/pull/24)).

[Unreleased]: https://github.com/kayiik/emailflare-rs/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/kayiik/emailflare-rs/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/kayiik/emailflare-rs/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/kayiik/emailflare-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/kayiik/emailflare-rs/releases/tag/v0.1.0
