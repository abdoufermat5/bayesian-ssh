.PHONY: help build release desktop gui gui-dev test check fmt format clippy lint perimeter file-length file-length-update hooks install uninstall package flatpak-build snap-build clean

INSTALL_DIR ?= /usr/local/bin

# snap-build: release tag to repackage and target architecture.
TAG ?=
ARCH ?= amd64

help: ## Show this help message
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | sort | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-18s\033[0m %s\n", $$1, $$2}'

build: ## Build debug workspace binaries (CLI, GPUI desktop, bssh-mux)
	cargo build --workspace

release: ## Build release binaries (CLI, GPUI desktop, bssh-mux)
	cargo build --release --locked --workspace

desktop: ## Run the native GPUI desktop workstation
	cargo run -p bayesian-ssh-gpui

gui: desktop ## Alias for desktop

gui-dev: desktop ## Alias for desktop

test: ## Run tests for the whole workspace
	cargo test --workspace

check: ## Check code compilation across the workspace
	cargo check --workspace --all-targets

fmt: ## Format Rust code
	cargo fmt --all

format: fmt ## Alias for fmt

clippy: ## Run Clippy linter on the whole workspace
	cargo clippy --workspace --all-targets -- -D warnings

lint: clippy ## Alias for clippy

# Open/closed perimeter (PERIMETER.md rule P1): no dependency on the private
# bssh-cloud server, crates only from crates.io.
perimeter: ## Check that nothing depends on private code
	@./scripts/check-perimeter.sh

file-length: ## Check source file length limits and ratcheting baseline
	@./scripts/check-file-length.sh

file-length-update: ## Ratchet scripts/file-length-baseline.txt down after shrinking legacy files
	@./scripts/check-file-length.sh --update

hooks: ## Enable the repo's git hooks (perimeter, file-length, gitleaks on push)
	git config core.hooksPath .githooks

install: release ## Install bayesian-ssh, bssh alias, bayesian-ssh-gpui, and bssh-mux
	sudo install -m 755 target/release/bayesian-ssh "$(INSTALL_DIR)/bayesian-ssh"
	sudo ln -sf "$(INSTALL_DIR)/bayesian-ssh" "$(INSTALL_DIR)/bssh"
	@if [ -f "target/release/bayesian-ssh-gpui" ]; then \
		sudo install -m 755 target/release/bayesian-ssh-gpui "$(INSTALL_DIR)/bayesian-ssh-gpui"; \
	fi
	@if [ -f "target/release/bssh-mux" ]; then \
		sudo install -m 755 target/release/bssh-mux "$(INSTALL_DIR)/bssh-mux"; \
	fi

uninstall: ## Remove bayesian-ssh, bssh, bayesian-ssh-gpui, and bssh-mux from system
	sudo rm -f "$(INSTALL_DIR)/bayesian-ssh" "$(INSTALL_DIR)/bssh" "$(INSTALL_DIR)/bayesian-ssh-gpui" "$(INSTALL_DIR)/bssh-mux"

package: ## Build unified .deb and .rpm packages
	./scripts/package.sh

flatpak-build: ## Build Flatpak bundle
	flatpak-builder --force-clean --ccache --install-deps-from=flathub target/flatpak-build packaging/flatpak/com.bayesianssh.App.yml

snap-build: ## Build Snap package from a published release (TAG=vX.Y.Z [ARCH=amd64|arm64])
	@if [ -z "$(TAG)" ]; then \
		echo "usage: make snap-build TAG=vX.Y.Z [ARCH=amd64|arm64]"; \
		exit 1; \
	fi
	scripts/snap-stage.sh "$(TAG)" "$(ARCH)" && cd target/snap && snapcraft pack

clean: ## Clean build artifacts
	cargo clean
	rm -rf target/package-stage target/packages target/flatpak-build .flatpak-builder
