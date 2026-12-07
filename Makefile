.PHONY: build run ui check-port e2e e2e-browser agent-check image clean

# The dashboard is embedded at compile time, so build it before cargo.
ui:
	cd ui && npm ci && npm run build

# Typecheck the agent client with the TypeScript the dashboard already installs.
agent-check:
	cd ui && ./node_modules/.bin/tsc -p ../agent/tsconfig.json

build: ui
	cargo build

run:
	cargo run

# Build the container image locally (dashboard included).
image:
	docker build -t emailflare .

# Self-contained: build the dashboard and binary, start on a throwaway database
# and port, wait for /health, run the suite, always stop the server, and pass on
# the suite's exit status. Refuses to run if E2E_PORT is already in use.
# Override E2E_SUITE, E2E_PORT, or PYTHON to run a copy, another port, or a venv.
E2E_PORT ?= 8788
E2E_SUITE ?= tests/e2e.py
PYTHON ?= python3

# Refuse to run while another server owns the port.
check-port:
	@if command -v ss >/dev/null 2>&1; then \
		busy=$$(ss -H -ltn "sport = :$(E2E_PORT)" 2>/dev/null || true); \
	else \
		busy=$$($(PYTHON) -c 'import socket,sys; s=socket.socket(); sys.exit(0 if s.connect_ex(("127.0.0.1", int(sys.argv[1]))) == 0 else 1)' "$(E2E_PORT)" 2>/dev/null && echo busy); \
	fi; \
	if [ -n "$$busy" ]; then \
		echo "e2e: port $(E2E_PORT) is already in use; refusing to test a server this target did not start" >&2; \
		exit 1; \
	fi

e2e: check-port build
	@set -eu; \
	tmp=$$(mktemp -d "$${TMPDIR:-/tmp}/emailflare-e2e.XXXXXX"); \
	pid=; \
	cleanup() { \
		if [ -n "$$pid" ]; then \
			kill "$$pid" 2>/dev/null || true; \
			wait "$$pid" 2>/dev/null || true; \
		fi; \
		rm -rf "$$tmp"; \
	}; \
	trap cleanup EXIT; \
	trap 'exit 130' INT TERM; \
	export BIND=127.0.0.1:$(E2E_PORT) \
		PUBLIC_URL=http://127.0.0.1:$(E2E_PORT) \
		DATABASE_URL="sqlite://$$tmp/emailflare.db?mode=rwc" \
		DATA_DIR="$$tmp" \
		SESSION_SECRET="$$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')" \
		MAIL_DRIVER=log \
		AUTO_VERIFY_DOMAINS=1; \
	./target/debug/emailflare >"$$tmp/server.log" 2>&1 & \
	pid=$$!; \
	i=0; \
	while [ $$i -lt 300 ]; do \
		if ! kill -0 "$$pid" 2>/dev/null; then \
			echo "server exited before /health became ready" >&2; \
			cat "$$tmp/server.log" >&2; \
			exit 1; \
		fi; \
		if curl -fsS "http://127.0.0.1:$(E2E_PORT)/health" >/dev/null 2>&1; then \
			break; \
		fi; \
		i=$$((i + 1)); \
		sleep 0.1; \
	done; \
	if ! kill -0 "$$pid" 2>/dev/null; then \
		echo "server exited before /health became ready" >&2; \
		cat "$$tmp/server.log" >&2; \
		exit 1; \
	fi; \
	curl -fsS "http://127.0.0.1:$(E2E_PORT)/health" >/dev/null || { \
		echo "server did not become healthy at http://127.0.0.1:$(E2E_PORT)/health" >&2; \
		cat "$$tmp/server.log" >&2; \
		exit 1; \
	}; \
	BASE_URL="http://127.0.0.1:$(E2E_PORT)" E2E_DB="$$tmp/emailflare.db" $(PYTHON) $(E2E_SUITE)

# Requires Chrome and `npm install` in tests/browser. The suite is ui.js.
e2e-browser:
	@chrome="$${CHROME_PATH:-/usr/bin/google-chrome}"; \
	if [ ! -d tests/browser/node_modules ]; then \
		echo "e2e-browser: tests/browser/node_modules is missing; run 'npm install' in tests/browser" >&2; \
		exit 2; \
	fi; \
	if [ ! -x "$$chrome" ]; then \
		echo "e2e-browser: Chrome not found at $$chrome; install Chrome or set CHROME_PATH" >&2; \
		exit 3; \
	fi; \
	cd tests/browser && CHROME_PATH="$$chrome" node ui.js

clean:
	cargo clean
	rm -rf data
