# Local quality gates for jaws.
#
# jaws runs no hosted CI by design, so this file and `nix flake check` are the
# gate. `nix flake check` is authoritative -- hermetic, same result on any
# machine. This Makefile is the fast front door for the edit loop: it runs the
# same commands directly in the dev shell, skipping the Nix sandbox round-trip.
#
# Rules go through `nix develop -c` so they work from outside the dev shell,
# and skip it when cargo is already on PATH (inside the shell, or direnv) so
# you are not paying for a nested one. Force either way with `make NIX=` or
# `make NIX="nix develop -c"`.
NIX ?= $(if $(shell command -v cargo 2>/dev/null),,nix develop -c)

# Written by `make docs-check`; see that rule.
DOCS_TMP := $(shell mktemp -u /tmp/jaws-commands-XXXXXX.md)

.DEFAULT_GOAL := check

.PHONY: all check fmt fmt-check lint test audit build docs docs-check hooks flake clean help

all: check

check: fmt-check lint test docs-check audit ## Run the full gate (what pre-push runs)
	@echo
	@echo "All gates passed."

fmt: ## Format Rust and Nix
	$(NIX) cargo fmt --all
	nix fmt

fmt-check: ## Fail if anything is unformatted
	$(NIX) cargo fmt --all --check

lint: ## Clippy, with warnings denied (see [lints] in Cargo.toml)
	$(NIX) cargo clippy --all-targets -- -D warnings

test: ## Run the test suite
	$(NIX) cargo test

audit: ## Dependency licences and advisories (needs network)
	$(NIX) cargo deny check
	$(NIX) cargo audit

build: ## Release build
	$(NIX) cargo build --release

docs: ## Regenerate docs/commands.md from the binary
	$(NIX) scripts/generate-docs.sh

docs-check: ## Fail if docs/commands.md is stale
	@JAWS_DOCS_OUTPUT=$(DOCS_TMP) $(NIX) scripts/generate-docs.sh >/dev/null
	@if ! diff -u docs/commands.md $(DOCS_TMP); then \
		rm -f $(DOCS_TMP); \
		echo; \
		echo "docs/commands.md is out of date. Run 'make docs'."; \
		exit 1; \
	fi
	@rm -f $(DOCS_TMP)
	@echo "docs/commands.md is current."

hooks: ## Install the git hooks (symlinks, so edits take effect immediately)
	@scripts/hooks/install.sh

flake: ## The authoritative gate: fmt, clippy, test and deny, hermetically
	nix flake check

clean: ## Remove build output
	$(NIX) cargo clean
	rm -rf dist result

help: ## List these targets
	@grep -hE '^[a-z-]+:.*?## ' $(MAKEFILE_LIST) \
		| sort \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}'
