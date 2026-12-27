# Contributing to Bayesian SSH

Thank you for your interest in contributing to **Bayesian SSH**!

## Quick Setup

### Prerequisites
- **Rust** 1.85+ (`rustup update`, Rust 2024 edition)
- **C/C++ Build Tools** (`build-essential`, `pkg-config`, `libssl-dev`)
- **Linux GPUI Dependencies** (Debian/Ubuntu):
  ```bash
  sudo apt-get install -y \
    libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev \
    libwayland-dev libx11-dev libx11-xcb-dev libxcb1-dev \
    libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
    libvulkan-dev
  ```
  *(macOS uses Metal via Xcode Command Line Tools; Windows uses DirectX 12 via MSVC Build Tools.)*

### Workspace Crates
- `crates/cli` (`bayesian-ssh` / `bssh`): CLI, SSH engine, Bayesian search, MCP AI control plane, Teams client, and services
- `crates/gui-core` (`bssh-gui-core`): Framework-agnostic workstation engine (sessions, SFTP, tunnels, Pair Ops E2E, Trust, Replay, settings)
- `crates/gui-gpui` (`bayesian-ssh-gpui`): Native GPU-accelerated Spatial Workstation built on GPUI
- `crates/bssh-mux` (`bssh-mux`): Remote persistent terminal multiplexer daemon
- `crates/teams-proto` (`bssh-teams-proto`): Wire protocol types shared with `bssh-cloud`

### Development Workflow

```bash
# Clone the repository
git clone https://github.com/abdoufermat5/bayesian-ssh.git
cd bayesian-ssh

# Build debug workspace binaries (CLI, GPUI workstation, bssh-mux)
make build

# Run the native GPUI desktop workstation
make desktop

# Run unit and integration tests for the whole workspace
make test

# Format code and run Clippy (whole workspace, warnings are errors)
make format
make lint

# Run CI formatting, perimeter, and file-length checks
cargo fmt --all -- --check
make perimeter
make file-length
```

## Packaging & Builds

```bash
# Build release binaries (bayesian-ssh, bayesian-ssh-gpui, bssh-mux)
make release

# Build unified .deb and .rpm packages
make package

# Build Flatpak bundle
make flatpak-build
```

## Pull Request Guidelines

1. **Keep PRs focused**: One feature or bugfix per PR.
2. **Format code**: Run `make format` before committing.
3. **Verify checks**: Ensure `make test`, `make lint`, `make perimeter`, and `make file-length` pass without warnings.
4. **File length policy**: Keep new Rust source files ≤ 600 lines (hard ceiling 1000).
5. **License**: By contributing, you agree that your contributions will be licensed under the project's [MIT License](LICENSE).
6. **Sign off your commits** ([Developer Certificate of Origin](https://developercertificate.org/)):
   `git commit -s` adds a `Signed-off-by:` line certifying you wrote the change
   or have the right to submit it. PRs with unsigned commits can't be merged.
7. **Enable git hooks**: Run `make hooks` once so `git push` runs the perimeter
   check, file-length check, and a gitleaks secret scan. CI runs the same checks plus `cargo deny`.
