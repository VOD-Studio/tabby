SHELL := bash
.SHELLFLAGS := -euo pipefail -c
.DEFAULT_GOAL := help
.DELETE_ON_ERROR:
MAKEFLAGS += --warn-undefined-variables --no-builtin-rules

CARGO ?= cargo
# Extra cargo flags for every invocation, e.g. `make test CARGO_FLAGS=--offline`.
CARGO_FLAGS ?= --locked
# Arguments forwarded to the binary by `make run`, e.g. `make run ARGS="--url http://127.0.0.1:9090"`.
ARGS ?=
# Arguments forwarded to Criterion, e.g. `make bench BENCH_ARGS="--save-baseline before"`.
BENCH_ARGS ?=
# Rust target triple for `make dist`; empty means the host's.
TARGET ?=
# Version for `make cut-release`, e.g. `make cut-release VERSION=0.2.0`.
VERSION ?=

# Run a command with config/state dirs redirected to a throwaway directory so
# nothing can ever read or write ~/.config/tabby (see AGENTS.md).
# usage: $(call isolated,<command>)
define isolated
tmp="$$(mktemp -d)"; trap 'rm -rf "$$tmp"' EXIT; \
XDG_CONFIG_HOME="$$tmp/config" XDG_STATE_HOME="$$tmp/state" XDG_DATA_HOME="$$tmp/data" $(1)
endef

.PHONY: help build release run fmt fmt-check lint test bench check site-check audit install uninstall dist cut-release aur brew clean

help: ## Show this help
	@awk 'BEGIN {FS = ":.*## "} /^[a-zA-Z_-]+:.*## / {printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Debug build
	$(CARGO) build $(CARGO_FLAGS)

release: ## Optimized build (target/release/tabby)
	$(CARGO) build --release $(CARGO_FLAGS)

run: ## Run with isolated config dirs; pass flags via ARGS="..."
	@$(call isolated,$(CARGO) run $(CARGO_FLAGS) -- $(ARGS))

fmt: ## Format sources
	$(CARGO) fmt

fmt-check: ## Verify formatting
	$(CARGO) fmt --check

lint: ## Clippy, warnings are errors (pedantic is on in Cargo.toml)
	$(CARGO) clippy --all-targets $(CARGO_FLAGS) -- -D warnings

test: ## Run tests with isolated config dirs
	@$(call isolated,$(CARGO) test $(CARGO_FLAGS))

# Ignore any cargo-criterion port inherited from the shell to keep the run local to this process.
bench: ## Measure connection snapshot processing with local fixtures
	@$(call isolated,env -u CARGO_CRITERION_PORT $(CARGO) bench $(CARGO_FLAGS) --bench connections -- $(BENCH_ARGS))

check: fmt-check lint test ## Full per-commit gate: fmt + clippy + test

site-check: ## Install, check and build the website with Bun, then verify its output
	cd site && bun install --frozen-lockfile && bun --bun run check && bun --bun run build && bun run check:output

audit: ## Advisories and sources (cargo-deny, deny.toml), licenses (cargo-about)
	$(CARGO) deny $(CARGO_FLAGS) check advisories sources
	$(CARGO) about generate $(CARGO_FLAGS) --fail --config packaging/about.toml packaging/about.hbs >/dev/null

install: ## Install tabby into ~/.cargo/bin
	$(CARGO) install --path . $(CARGO_FLAGS)

uninstall: ## Remove the installed binary
	$(CARGO) uninstall tabby

dist: ## Release archives in dist/, plain and with mahoro or mihomo; TARGET=<triple> to cross
	scripts/dist.sh $(TARGET)

cut-release: ## Gate, bump, CHANGELOG, commit and tag VERSION=x.y.z (no push; the tag push publishes)
	scripts/release.sh $(VERSION)

aur: ## Point packaging/arch/PKGBUILD at the pushed tag of Cargo.toml's version, write .SRCINFO
	scripts/aur.sh

brew: ## Point packaging/homebrew/tabby-mihomo.rb at the published binaries for Cargo.toml's version
	scripts/brew.sh

clean: ## Remove build artifacts
	$(CARGO) clean
