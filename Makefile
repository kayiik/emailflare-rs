.PHONY: build run e2e e2e-browser clean

build:
	cargo build

run:
	cargo run

# Requires a running server and a fresh database. See docs/TESTING.md.
e2e:
	python3 tests/e2e.py

# Requires Chrome at /usr/bin/google-chrome and `npm install` in tests/browser.
e2e-browser:
	cd tests/browser && node test.js

clean:
	cargo clean
	rm -rf data
