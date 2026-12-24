PREFIX ?= $(HOME)/.local
BIN := $(PREFIX)/bin
ARGS ?=

.DEFAULT_GOAL := help
.PHONY: help install uninstall run run-release check format lint test package clean

help: ## Show these commands
	@awk -F ':.*## ' '/^[a-z-]+:.*## / { printf "  make %-12s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

install: ## Build Snitchy and install it for your account
	cargo build --release --locked
	@mkdir -p "$(BIN)"
	@install -m 755 target/release/snitchy "$(BIN)/snitchy"
	@echo "Installed $$("$(BIN)/snitchy" --version) in $(BIN)"
	@case ":$$PATH:" in *":$(BIN):"*) ;; *) echo "Add $(BIN) to your PATH to start it with: snitchy" ;; esac

uninstall: ## Remove Snitchy, but keep its history and country data
	@rm -f "$(BIN)/snitchy"
	@echo "Removed $(BIN)/snitchy"
	@echo "Your history and country data are still in ~/Library/Application Support/snitchy"

run: ## Run from source, for example: make run ARGS="why slack"
	@cargo run --quiet -- $(ARGS)

run-release: ## Like run, but with the faster release build
	@cargo run --quiet --release -- $(ARGS)

check: ## Run every check that GitHub runs
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings
	cargo test --locked

format: ## Format the code
	cargo fmt

lint: ## Look for common mistakes
	cargo clippy --all-targets -- -D warnings

test: ## Run the tests, or some of them: make test ARGS=history
	cargo test $(ARGS)

package: ## Practise publishing to crates.io, without publishing
	cargo publish --dry-run --locked

clean: ## Delete build files
	cargo clean
