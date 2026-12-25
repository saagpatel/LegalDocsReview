CARGO_FLAGS := --locked --manifest-path src-tauri/Cargo.toml

.PHONY: build test lint clean check run

build:
	cargo build $(CARGO_FLAGS) --release

# Everything a merge relies on: lint, types, tests and scripts, for Rust and the app.
check:
	@for tool in cargo pnpm node; do command -v $$tool >/dev/null 2>&1 || { echo "Missing $$tool. Install it, then run pnpm install --frozen-lockfile." >&2; exit 127; }; done
	$(MAKE) lint
	pnpm exec tsc -b
	$(MAKE) test
	@set -e; for script in scripts/git/tests/*.sh; do echo "$$script"; bash "$$script"; done

test:
	cargo test $(CARGO_FLAGS)
	pnpm test

lint:
	cargo clippy $(CARGO_FLAGS) --all-targets -- -D warnings

run:
	cargo run $(CARGO_FLAGS)

clean:
	cargo clean --manifest-path src-tauri/Cargo.toml
