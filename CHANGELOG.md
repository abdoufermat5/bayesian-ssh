# Changelog

All notable changes to Bayesian SSH will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.0.0] - 2026-12-31

General availability release of **Bayesian SSH v3.0.0**, graduating the native pure-Rust GPUI workstation, in-session AI assistant, unattended Scheduler automation, Post-Quantum Cryptography (PQC) posture & Pair Ops E2E, `bssh-mux` persistence, and all `3.0.0-rc.1`–`rc.3` performance, security, and UX improvements to stable.

### Highlights since v2.19.1
- **Native GPUI Spatial Workstation (`bayesian-ssh-gpui`).** Pure-Rust GPU-accelerated desktop app (`gpui` + `alacritty_terminal`) replacing the legacy Tauri/WebView shell, with Spatial Canvas topology, multi-split Terminal Focus, Smart Broadcast with prod lock, customizable Floating Dock, 12 independently toggleable modules, Linux `ksni` system tray with close-to-tray, 5 WCAG 2.2 AA themes, SFTP browser, and GPU-painted Replay player.
- **In-Session AI Assistant & 28-Tool MCP Server.** Built-in multi-provider BYOK assistant (`genai 0.7`, SSE streaming, dual-session execution, secret redaction, AST/policy approval cards) alongside a 28-tool policy-governed MCP server with Landlock V6 sandboxing and live terminal handoff.
- **Unattended Scheduler Workbench (`Ctrl+8`, `bssh schedule`).** SQLite-backed cron/preset/one-time automation with one-click starter templates, interactive Fleet host/tag/group target pickers, `systemd --user` / `launchd` OS timers, encrypted webhook alerts, split run history with auto-loaded per-target logs, and AI failure diagnosis.
- **Post-Quantum Cryptography, Universal Consoles & `bssh-mux`.** Hybrid `ML-KEM-768 + X25519` key wrapping, `Ed25519 + ML-DSA-65` signed audits, live PQC handshake scanner, E2E Pair Ops rooms, universal `pve://`/`vsphere://`/`k8s://`/`docker://`/`ssm://` consoles, and persistent remote sessions via `bssh-mux`.
- **Documentation & packaging alignment.** Updated `README.md`, `docs/V3_GPUI_GUIDE.md`, Flatpak AppStream metadata (`com.bayesianssh.App.metainfo.xml`), and Snap packaging comments for `3.0.0` GA.

## [3.0.0-rc.3] - 2026-12-31

### Changed
- **Scheduler workbench UI/UX overhaul (`bayesian-ssh-gpui`).** Replaced the raw chip wall and manual UUID entry with a quiet-luxury master-detail workbench featuring a streamlined header, embedded sidebar search and segmented status filters, visual toggle switches with hover tooltips, a one-click Starter Template studio (*Nightly PQC Audit*, *Daily Vault Backup*, *Hourly Disk & Uptime*, *Tunnel Watchdog*), visual action cards, interactive Fleet host/tag/group target pickers, mode-aware schedule configuration (*Quick Preset*, *Cron Expression*, *One-Time*) with live next-5-runs preview, collapsible advanced execution limits, progressive-disclosure webhook configuration with masked bearer tokens and desktop notification toggles, sticky save footer, context-aware `Tab` cycling, confirmation modal protection before deleting jobs (`PendingConfirmAction::DeleteScheduledJob`), and a split Run History timeline with auto-loaded per-target logs and copy-to-clipboard buttons for stdout, stderr, and AI diagnosis fixes.

## [3.0.0-rc.2] - 2026-12-30

### Changed
- **Desktop rendering & concurrency performance (`bayesian-ssh-gpui`, `bssh-gui-core`).** Eliminated 60Hz idle/hidden/toast repaint storms, switched system tray updates to event-driven sync, split `SessionManager` into per-session + dedicated PTY writer locks, added LRU + per-row hashing to `TERMINAL_ROW_CACHE`, virtualized long lists (`Files`, `Replay`, `History`, `Trust Audit`, `AI Jail Audit`, `Scheduler History`) with `gpui::uniform_list`, memoized `TopologyMeshElement` and AI markdown parsing, replaced full-file `.cast` scanning with seek-tail probing, consolidated Tokio runtimes, throttled SFTP snapshot clones, buffered live recorder flushes, and parallelized batch commands.
- **CLI, `bssh-mux`, `teams-proto`, and `ai-jail` performance.** Added `Zeroizing` in-process decryption caches for credential, source, and LLM vaults, parallelized AWS region/source sync/`ai ca trust`/tunnel health loops, offloaded blocking `known_hosts` and key loading off Tokio workers, added `RegexSet` prefiltering to AI redaction, fixed 4 MiB `bssh-mux` scrollback reattach & `RecvError::Lagged` resync, eliminated `teams-proto` base64/hash heap churn, and enabled `ai-jail` Landlock ABI `< 6.12` compatibility with `close_range`.
- **Desktop & CLI UI/UX and accessibility polish.** Fixed WCAG 2.2 AA contrast in `NordicBrass`, `TactileCarbon`, and `AtelierPorcelain` Light Mode, added full keyboard navigation in Spotlight and Replay transport controls, fixed pinned dock occlusion, unified English UI copy in AI Assistant, added theme-aware tooltips, platform-aware shortcut labels (`⌘K`/`^⇧P`, `⌘B`/`^⇧B`, `⌘T`/`^⇧T`), larger window control hit targets, `NO_COLOR`/ASCII fallback fixes, empty `bssh export` JSON purity, and targeted SSH auth/host-key/timeout error hints.

### Security
- **Upgraded `zbus` (`5.19.0 → 5.19.2`, `6.9.0 → 6.10.0`) and `zvariant` (`5.15.1 → 5.15.2`)**, resolving `RUSTSEC-2026-0740`, `RUSTSEC-2026-0741`, and removing the legacy `RUSTSEC-2026-0724` ignore entry from `deny.toml`.

## [3.0.0-rc.1] - 2026-12-27

### Added
- **Native GPU-accelerated desktop workstation (`bayesian-ssh-gpui`).** Replaced the legacy Tauri/Svelte WebView desktop app with a pure-Rust GPUI + `alacritty_terminal` Spatial Canvas workstation featuring 5 WCAG 2.2 AA themes (`Aether Night`, `Tactile Carbon`, `Atelier Porcelain`, `Obsidian Mono`, `Nordic Brass`), bundled `Noto Sans` and `JetBrains Mono` fonts, interactive topology mesh, multi-pane broadcast with prod lock, detachable terminal windows, and persisted `0600` GUI settings (`gui-settings.json`).
- **Modular workspace components, customizable Floating Dock ("Deck"), and Command Palette (`^K`).** Added a 6-section Settings workspace (`Workspace & Deck`, `Appearance`, `Terminal & Logs`, `Credentials & Security`, `Connections & Backup`, `AI & LLM`) with 1-click presets (`Minimal SSH`, `Operator`, `Full Enterprise`), independent enable/disable switches for all 11 optional modules, pin/unpin/reorder Floating Dock builder with optional always-expanded pin toggle, and an upgraded `^K` Command Palette with filtered Actions.
- **Full v2→v3 UI parity in GPUI.** Added full 8-field/cloud-route Add & Edit Host modal (`key_path`, `bastion_user`, `forward_agent`, `use_kerberos`, AWS SSM / GCP IAP / Azure Bastion), Encrypted Password Vault unlock/lock/set/forget UI, SSH keygen / `ssh-add` / `copy-id` / Kerberos `kinit`/`krenew` / Security Audit + `0600` fixer, real Teams vault unlock/sync/pending device approvals, SFTP rename/breadcrumbs/filter, Fleet tag filters/duplicate/Open-in-Files/per-host Batch output, destructive-action & multiline-paste confirmations, Keyboard Shortcuts modal, live in-GUI asciicast session recording, in-terminal Find (`Ctrl+Shift+F`), OSC 133 Copy Cmd/Output, and SQLite Connection History view.
- **Live dual-pane SFTP browser and transfer queue.** Native `russh-sftp` browsing with subprocess fallback, directory navigation, inline `mkdir`, upload/download with live progress bar, and OS drag-and-drop uploads.
- **Universal infrastructure consoles and `bssh-mux`.** Interactive terminal sessions for `pve://` (Proxmox termproxy), `vsphere://` (VMware console), `k8s://` (Kubernetes exec), `docker://` (Docker/Podman exec), and `ssm://` (AWS SSM WebSocket), plus optional `bssh-mux` / `tmux` auto-reattach.
- **Post-Quantum Cryptography (PQC) and Trust Workbench.** Hybrid `ML-KEM-768 + X25519` key wrapping, hybrid `Ed25519 + ML-DSA-65` audit signatures, live bounded-concurrency fleet PQC KEX scanner (`probe_host_kex`), SSH agent / Kerberos / OIDC ephemeral SSH CA status panel, and Teams E2E vault sync and audit chain verification.
- **Blind E2E Pair Ops live rooms.** WebSocket Pair Ops client (`ML-KEM-768 + X25519` room key wrapping + `AES-256-GCM` terminal framing) with read-only peer defaults, time-bounded CoPilot input grants, and instant revoke-all.
- **Live Tunnels, Fleet Sources, Snippets CRUD, and Asciicast v2 Replay.** Real `-L`/`-R`/`-D` supervised tunnel runtime in the desktop drawer, Edit Host modal, inventory source sync (`SshConfig`, `Proxmox`, `Vmware`, `Kubernetes`, `Docker`, `Aws`, `Gcp`, `Tailscale`, `Ansible`, `Terraform`), multi-host Batch Exec, and timed asciicast v2 playback with timeline scrubbing, speed controls, command markers, and redacted Markdown runbook export.

### Changed
- **Retired legacy Tauri/Svelte frontend (`crates/gui`, `desktop/`).** Migrated `Makefile`, `install.sh`, `packaging/` (`.deb`, `.rpm`, Snap, Flatpak), and GitHub Actions CI/Release workflows to build and package `bayesian-ssh`, `bayesian-ssh-gpui`, and `bssh-mux` without Node.js or WebKitGTK. `bssh desktop --legacy` now prints a deprecation notice and launches `bayesian-ssh-gpui`.
- **Modularized v3 codebase.** Split oversized `cli`, `bssh-mux`, `gui-core`, and `gui-gpui` modules into focused submodules satisfying the ratcheting file-length CI gate.

### Security
- **Upgraded `zbus` 6.6.0 → 6.9.0** (`RUSTSEC-2026-0724`) and documented the remaining session-bus `zbus 5.19.0` transitive dependency under `gpui_platform_linux 0.3.0` in `deny.toml`.

## [2.19.1] - 2026-12-19

### Added
- **Desktop password vault.** Settings → Connection can unlock or lock the credential vault and set, replace, or forget stored host and bastion passwords. Vault state is visible; passwords are never written to logs.
- **Vault unlock and lock commands.** `bssh credentials unlock` and `bssh credentials lock` cache or drop the in-process vault passphrase.

### Fixed
- **Locked vault is no longer treated as a missing password.** Console, Files, tunnels, key copy, and AI runs surface a locked-vault error and tell you to unlock.
- **Password hosts can fall back to SCP.** Multi-host upload and recursive transfers use stored passwords through askpass when native SFTP authentication fails, and recursive SCP fallbacks report a real file count.
- **Profile switch reloads scoped state.** Switching environments reloads snippets, tunnels, workspaces, and AI runs, labels leftover sessions, and asks before switching while sessions or tunnels are still live.
- **Clearer credential errors.** Locked vault, missing stored password, rejected stored password, and a missing askpass helper each include a next step.

## [2.19.0] - 2026-12-16

### Added
- **Stored password credentials for SSH.** Hosts that only accept password authentication now work across native and subprocess transports. Manage per-connection passwords with `bssh credentials set [--bastion] [--password-stdin] <target>`, inspect them with `bssh credentials list`, and remove them with `bssh credentials forget <target>`. Unlock the vault non-interactively with `BSSH_CREDENTIAL_PASSPHRASE`, or enter the passphrase on first use.
- **Keyboard-interactive password auth.** The native client answers password-style keyboard-interactive prompts with stored or prompted passwords, and offers a passphrase prompt for passphrase-protected SSH keys.
- **Askpass bridge for OpenSSH subprocesses.** `ssh`, `scp`, `sftp`, PTY sessions, tunnels, `bssh ping`, `bssh key copy`, and the desktop terminal, file browser, key copy and tunnels all obtain stored passwords through the hidden `bssh __askpass` helper without putting passwords in argv or environment variables. Set `BSSH_ASKPASS_BIN` when the CLI helper is not next to the GUI binary or on `PATH`.

### Security
- **Encrypted, route-bound, local-only credential vault.** Passwords are stored per connection in `<environment>/credentials/<uuid>.enc`, encrypted with Argon2id + AES-256-GCM (0600 file in a 0700 directory), bound to the connection's host/port/user/bastion route, and never written to the SQLite database, exports, team sync payloads or command output. Secrets are zeroized where practical.
- **Automatic invalidation.** Editing a connection's route, confirming a team-sync route change, or removing a connection deletes its stored credential; a credential whose route no longer matches is never offered. A rejected stored password is not retried in a loop, and OpenSSH password attempts are capped at one per hop.
- **No secrets in process arguments or environment.** Subprocesses receive an askpass context with routing metadata, not the password; the askpass helper refuses passphrase, OTP, MFA and verification-code prompts.

### Changed
- Interactive-auth errors now point to `bssh credentials set` (and `--bastion` for bastion hosts) when a key or agent is unavailable.

## [2.18.4] - 2026-12-11

### Fixed
- **Onboarding completion on the final step.** `complete_onboarding` now expands leading `~/`/`~\` in SSH config paths, skips missing default `~/.ssh/config` files instead of failing setup when OpenSSH import is left enabled, reuses an existing profile directory rather than erroring on retry, validates inputs before marking `onboarding_complete`, and moves `<Toast />` outside the post-onboarding shell while displaying completion errors inline in `OnboardingModal`.

## [2.18.3] - 2026-12-06

### Security
- **Teams cryptography and trust pinning.** `agent_add` verifies server-returned agent public keys before wrapping the team key; agent credentials and relay approval operations pin admin/agent peers against `team_approved_devices`; `SyncEngine::vet_page` verifies Ed25519 entry signatures before committing pulled entries; `Session::team_keys` verifies and unwraps incoming wrapped keys before persisting them; relay polling enforces `team_id`, `kind`, `expires_at`, and unanimous two-person `Grant` agreement; `aes-gcm` enables the `zeroize` feature.
- **`known_hosts` verification hardening.** A known host presenting a different key type now returns `Mismatch` instead of `Unknown` (closing cross-key-type `accept-new` MITM bypasses); `!pattern` exclusions are evaluated; hostnames/patterns match case-insensitively; HMAC-SHA1 verification is constant-time; `append` rejects whitespace/control/comma injection and creates new files with mode `0600`.
- **Transport, CLI, and database safeguards.** `scp_impl` uses modern SFTP-mode `scp` by default (restricting `-O` to interactive Kerberos bastions with POSIX-quoted remote paths and `0700` wrapper scripts); unparseable `pending_change` JSON fails closed; inventory sync validates `bastion`/`bastion_user`; `bssh key copy` enforces `pending_change` and `StrictHostKeyChecking`; recording retention pruning confines deletions to regular `.cast` files inside `recordings_dir`; `install.sh` enforces `--proto '=https' --tlsv1.2`.
- **AI guardrails and shell analyzer.** Closed classifier bypasses in `rpm --eval`, `watch -x`, `sed` character classes/flags/`r`/`R`, `awk` regex-vs-division and `getline`, `tar` abbreviated long options and old-style `I`/`F`, `bash --rcfile`/`--init-file`, and cross-part brace expansion; hardened `deny_paths`, pipeline/conditional `cd` tracking, and lexical `..`/`.`/`cwd` deny normalization; enforced `read_paths` and symlink resolution in `search_logs`, per-host `Tier::TwoPerson` in `run_many` and `undo`, `pending_change` in SFTP/tunnel tools, root-owned `0755` `.local/bin`, and `Match User bssh-agent`-scoped `TrustedUserCAKeys`.
- **Desktop GUI and frontend hardening.** Eliminated Windows PowerShell command injection in desktop notifications by passing text through environment variables; enforced `AllowedPaths` and bounded reads on `import_connections_payload` and `import_ssh_config` (resetting security-sensitive config fields on backup import); verified directory/socket UID and `peer_cred()` on AI control sockets; guarded `start_tunnel` on `pending_change`; scoped `TeamsState` to the active environment; hardened multi-line snippet insertion (bracketed paste + confirmation), copied SSH commands (`--` and stricter quoting), CSV exports (formula neutralization), and vault-lock state cleanup.

### Fixed
- **Audit upload deadlock and paging truncation.** Capped client audit batches to 512 KiB, truncated oversized AI audit details to fit within the 32 KiB server limit before signing, and clamped `walk_audit_pages` page size to `1..=1000`.
- **SFTP auth result, WAL mode after restore, terminal output ordering, and replay resilience.** `RusshTransport::open_sftp_after` checks the `authenticate_with` boolean; `Database::new` re-enables WAL mode after `bssh restore`; extracted a FIFO-serialized, surrogate-pair-safe `createOutputCoalescer`; fixed reactive `eventIndex` and malformed-line handling in `ReplayModal`; updated yanked `pin-project-lite` to `0.2.19`.

## [2.18.2] - 2026-11-29

### Fixed
- **`yolo` profile still asked for approval.** `run_readonly` and `run_many` asked a human for commands the analyzer could not prove read-only (such as `pct`, `qm` or `pvesh`) on hosts without a read-only jail, even though the `yolo` profile had allowed them. They now run without a prompt in `yolo`; hard deny rules, deny paths and `request_access` still apply, and other profiles are unchanged.

## [2.18.1] - 2026-11-29

### Changed
- **Faster SSH transports, tunnels and SFTP.** The built-in client disables Nagle, uses an 8 MiB flow-control window and 30 s keepalives; `-L`/`-D` tunnels open channels concurrently (no session-wide lock) with `TCP_NODELAY` and 64 KiB copy buffers; SFTP reads and uploads use full 255 KiB RPCs; download progress is throttled; `known_hosts` is parsed once per change.
- **Faster CLI startup and queries.** Commands that need no async work run without a Tokio runtime (completions skip config loading), each command opens the database once, `groups`/`source sync`/`tunnel list` fetch only what they show, exact names and aliases skip fuzzy search, imports run in one transaction, and session-recording and per-source lookups use indexes.
- **Faster AI agent runs.** The sealed CA key and per-host Landlock capabilities are cached, concurrent calls to a cold host share one enforcement probe, `run_many` probes hosts in parallel, and `fetch_artifact` streams one SFTP read (or 2 MiB windows over `ssh`) instead of a round trip per 256 KiB.
- **More responsive desktop app.** Blocking IPC commands run on the blocking pool, file pickers are async, the detached-terminal replay buffer is a fixed byte ring, the terminal output path does less work per chunk, dialogs and AI run events load on demand, and startup avoids duplicate polls and an unused font.

### Fixed
- **Desktop app after a database restore.** A pooled connection could keep the replaced database file open, showing old data and losing writes until restart; connections are now checked against the file on disk and closed when idle.
- **`fetch_artifact` over `ssh`.** Files larger than about 230 KiB were rejected as "output was cut off" because base64 line breaks were not counted.


### Added
- **Cloud-native SSH transports, inventory & user certificates.** Added cloud transport support (route chips, transport selector, and cloud inventory sources) and OpenSSH user certificate inspection with expiry alerts across CLI and Desktop.
- **Managed SSH tunnels.** Added remote port forwarding (`-R`), an in-process tunnel supervisor, `bssh tunnel` subcommands, and a Console **Tunnels** drawer with live tunnel registry.
- **Reusable snippets & runbooks.** Added a template engine and `bssh snippet` CLI commands, plus a Desktop **Snippets** drawer and run modal supporting terminal insertion and fleet execution.
- **Saved Console workspace layouts.** Added `bssh workspace` and Desktop workspace persistence to save and restore multi-session layouts and tab groups across environments.
- **Terminal operator ergonomics.** Added bastion-safe broadcast input, reconnect handling, OSC 7 CWD-synced **Browse files here** jumps to Files (SFTP), OSC 133 command blocks (copy last command/output, save as snippet), and output triggers.
- **AI terminal handoff, new MCP tools & Antigravity support.** Added interactive terminal handoff takeover flow from AI agents to the Console, 6 new policy-governed MCP tools (handoff, transfer, tunnels, snippets), `allow_tunnels` policy UI, `yolo` autonomous profile with **Stop all** MCP action, and Antigravity (`agy`) MCP client installation with symlink-safe config writes.
- **Richer Bayesian ranking & shell completions.** Added richer context signals, dynamic shell completions, and a Desktop **Why this rank?** explanation popover.
- **SQLite v14 schema.** Added schema migration v14 for managed tunnels, snippets, and saved workspaces.

### Changed
- **Codebase modularization & quality gates.** Split oversized Rust and Svelte/TypeScript modules into focused submodules and added ratcheting file-length enforcement in CI, Makefile, and git hooks.
- **Performance & idioms.** Boxed large async futures and streamed relay recipient hashes across CLI and `teams-proto`.

### Fixed
- **SFTP & uploads.** Expanded `~` / `~/` in both shell directory listings and native `russh-sftp` operations (`RusshSftpSession`), and registered OS drag-and-drop paths in `AllowedPaths` so drag-and-drop uploads work.
- **Desktop menus, density & popovers.** Fixed host list right-click context menu actions (capturing target host before closing), prevented WebKitGTK `AnchoredPopover` focusout races on button clicks, suppressed the native WebView right-click menu outside editable inputs, and wired **Settings → Appearance → Density** tokens across tables, navigation, menus, and settings rows.
- **Kerberos & AI bridge.** Scoped Kerberos expiry monitoring and notifications to the active environment, matched `AiEvent::Call` with `Decision::Allow` on the AI handoff IPC bridge, and prevented brace-expansion overflow and exponential glob DoS in the AI analyzer.
- **CLI & GUI stability.** Prevented port truncation, dirty SQLite pool recycling, and mutex-held I/O.

## [2.17.0] - 2026-11-27

### Security
- **Dependency advisories fixed.** Updated `url` and `cookie` in `Cargo.lock` to resolve RustSec advisories.
- **AI jail hardening.** Enforced Landlock V6 scopes, tighter environment isolation, and stricter `--read` path validation in `bssh-ai-jail`.
- **Desktop & GUI hardening.** Enforced an IPC path allowlist for file operations, bounded PTY and AI resources, validated billing URLs before opening, and hardened `teams-proto` with pre-decode base64 length validation and redacted secret `Debug` output.
- **CLI hardening.** Hardened URL handling, SSH config parsing, SFTP transfers, SQLite queries, and async transport paths.
- **Release & CI hardening.** Pinned GitHub Actions to commit SHAs and hardened release and packaging scripts.

### Changed
- **Desktop: faster startup and smaller bundle.** Code-split routes and xterm, trimmed unused font subsets, and parallelized startup IPC calls.
- **GUI backend: lower latency and contention.** Eliminated PTY buffer clones and lock convoys, pooled SQLite connections, cached configuration, and offloaded blocking I/O off the async runtime.
- **CLI: faster startup, search, and audit.** Optimized SQLite startup and indexes, search ranking, audit log streaming, and secret redaction.

### Fixed
- **Desktop: accessibility and keyboard navigation.** Hardened shell landmarks, live regions, accessible labels, and `alertdialog` roles; added roving keyboard navigation to tabs and radiogroups with 24px minimum targets; fixed `CustomSelect` ARIA semantics, form labels, and validation error links; and improved keyboard operability and focus management across popovers, menus, and session replay.
- **Desktop: resource cleanup.** Fixed event listener and xterm leaks and `alertdialog` focus restoration.

## [2.16.2] - 2026-11-21

### Added
- **Desktop: file operations in Files.** Create a folder, rename, delete (with a confirmation naming the file or folder) and download remote entries, copy the remote path, and switch between list and grid layouts.
- **Desktop: copy a public key.** Each key in **Keys** has a button that copies its `.pub` contents; the scan reads only the public half.
- **Desktop: AI agents settings.** **Settings → AI agents** edits the global AI settings (who approves, request expiry, output recording, hiding secrets from the agent, trusted tag sources) and the policies: hosts and tags in scope, readable, writable and never-accessible paths, blocked commands, calls per minute, changes per run, run time limit, pause after denials, and the tags or host globs that need in-client (T1) or two-person (T3) approval. Policies can be created, edited and deleted, and MCP clients installed from the same page, including the Claude Code PreToolUse guard hook.

### Changed
- **Desktop: cool-neutral theme.** The Light and Dark themes move to cool neutral surfaces with an indigo accent, replacing the amber of 2.16.0. The select control was rebuilt.
- **Desktop: safer dialogs and view fixes.** The upload dialog can't be closed while an upload runs, the paste confirmation is an alert dialog (Ctrl/⌘+Enter pastes), and layout and wording fixes land across Console, History, Security check, Teams, AI, onboarding, the host dialog, batch run and Settings.
- **Desktop: sidebar.** Items no longer print their digit shortcut; it stays in the tooltip and the shortcuts sheet (`?`).
- **CLI: grouped, colored help.** `bssh --help` lists commands by area (connections; remote execution, transfers and tunnels; sessions; inventory and backup; teams, organizations and AI; security and setup), and `list`, `history`, `stats`, `why`, `ping`, `audit`, `doctor`, `key`, `close`, `transfer`, `predict` and `teams members` share one terminal output style.
- **CLI: clearer errors.** Errors print as `error:` with each cause on a `caused by:` line and a `hint:` when one applies, with new hints for non-interactive runs, refused connections, unreachable hosts, changed host keys and expired Kerberos tickets.

## [2.16.1] - 2026-11-21

### Security
- **Dependency advisories fixed.** `rusqlite` 0.41 (bundled SQLite 3.54.1, RUSTSEC-2026-0459), `russh` 0.65 (RUSTSEC-2026-0495), `rmcp` 3.11 (bounded Streamable HTTP response bodies, RUSTSEC-2026-0462) and `zip` 9.8 (RUSTSEC-2026-0429/0545/0548). Moving `zip` pulls `tauri` 2.12 and `tauri-plugin-updater` 2.14; `rsa` is now the patched 0.10.0 release. `chrono` is flagged unmaintained with no fixed release and is ignored in `deny.toml` with that reason.

## [2.16.0] - 2026-11-21

### Added
- **Desktop: terminal tab groups.** Right-click a tab (or press Shift+F10) and **Add to new group**: the group gets a name, one of seven colours and a chip in the tab strip; its tabs stay next to each other with a coloured underline. Click the chip to collapse the group to one chip (Ctrl+Tab skips its tabs), right-click it to rename, recolour, ungroup or close its sessions. A group remembers its hosts across restarts: a new session to one of them joins it again, and the **New session** launcher lists saved groups with no open session under **Open <group>**, which connects to each of their hosts.
- **Desktop: split screen.** **Split right** and **Split down** in the terminal toolbar (or in a tab's menu) open a session beside the current one; a tab's menu can also show an open tab right of or below the current one. Splits nest, the divider drags (or moves with the arrow keys, double-click evens it out), clicking a pane focuses its tab, and the pane header's button takes a session back out of the split without closing it. A split left with one pane goes back to a single terminal.
- **Desktop: drag tabs.** Drag a tab along the strip to reorder it; dropped inside a group it joins it, dropped onto a group chip it moves into that group, dropped outside its own group it leaves it. Dragged onto the edge of a terminal pane it splits that pane; dropped in the middle or outside the strip it opens in its own window, as before. Esc cancels a drag. **Move left** and **Move right** in the tab menu do the same from the keyboard.

### Changed
- **Desktop: Operator Console redesign.** **Hosts** and **Terminals** become one **Console**: with no sessions it is the host list, and once sessions exist the list is the strip's pinned **Hosts** home tab while terminal panes stay mounted behind it (the separate terminal empty state is gone). The sidebar regroups into **Operate**, **Secure** and **Review** with digits 1–8 (AI reports moves from 9 to 8), and each host row gets a round patch-bay lamp that lights amber while a session to it is live. The app is restyled as an industrial instrument panel: warm carbon (dark) and paper (light) surfaces, one phosphor-amber signal accent with caution-yellow warnings, hairline rules and tight radii, Archivo condensed uppercase display type, IBM Plex Sans body text and JetBrains Mono for every machine value.

## [2.15.2] - 2026-11-01

### Added
- **`bssh ai prune` cleans up AI data.** Nothing ever removed agent logs, recordings or change backups, and deleting lines from `audit/events.jsonl` by hand broke the log's signature chain. `bssh ai prune --older-than 30d` (also `12h`, `2w`; days round up), `--run <id>` (repeatable) or `--all` removes the log entries, `.cast` recordings, change backups and runs-database rows of ended runs; `--keep-recordings`, `--keep-backups` (they are the undo points) and `--keep-runs-db` narrow it. `--archive [DIR]` first copies everything, byte for byte, to `<ai dir>/archive/<timestamp>/` (or DIR) with a `manifest.json`, fsynced before anything is deleted. `--wipe --all` resets the chain and removes every AI artifact (the audit key stays). `--dry-run` prints the plan, `--yes` skips the question (required without a terminal), `--json` prints the plan or result, `--stats` prints how much space each part takes. Active runs are never touched: a run counts as active until it has ended, or until 24 hours have passed with no live control socket. The prune finishes with a verify line.
- **The audit chain survives pruning.** A pruned entry stays in the log as a stub (same sequence number, hashes and signature, event removed), and the leading stubs fold into a signed `audit/anchor.json` that verification starts from. Tampering with a stub or the anchor is still detected. Pruning rewrites the log under the lock appends use, so a running `bssh ai mcp` never loses an event; appends after a prune or a wipe continue the chain.
- **Desktop: clean up AI data.** A **Clean up…** button in the AI view (and **Delete…** on each report) opens a dialog with the size of the log, recordings, backups, runs database and archives. Choose runs older than 7, 30 or 90 days (or any number), a list of runs, or every ended run; delete, archive to a folder you pick, or wipe everything (type `wipe` to confirm); and what to remove. A live preview lists the runs, the active runs that are skipped and the space freed. The result says whether the audit log still verifies, with **Show in folder** for an archive.
- **Desktop: AI reports are easier to reach and use.** **AI reports** has its own sidebar entry (key `9`) and command palette item, ended runs in the live view link to their report, and the reports list has a search box (agent, run id, user, host, policy) and filters for runs with changes, denials or approvals. After **Download**, **Open** and **Show in folder** open the saved file; **View / Print** opens the report as a web page in your browser. The app only opens or reveals files it wrote itself in this session.

## [2.15.1] - 2026-10-31

### Changed
- **`auth.agent_socket` now applies to every ssh-family command bssh runs.** It used to reach only the built-in SSH client; system `ssh`, `scp`, the Files panel listing, terminal sessions, `bssh ping` and `bssh key copy` now get it as `SSH_AUTH_SOCK` too. Unset, they inherit the environment as before.
- **Rust edition 2024.** The workspace moved to the 2024 edition; no behavior change.

### Fixed
- **The desktop app no longer rewrites its own environment while running.** Starting an agent, adding a key or changing the agent socket in Settings used to set `SSH_AUTH_SOCK` in the process environment while other threads could be reading it. The socket now lives in the app and is passed to each connection and `ssh-add` explicitly; `SSH_AGENT_PID` is no longer exported.

## [2.15.0] - 2026-10-31

### Added
- **Run reports you can read and share.** The desktop app's AI agents view has a Reports tab: past runs from the audit log, each report with its summary, every change step by step (what the plan said, whether it ran, exit code, error, redacted output), policy denials, approvals and every call. **Download** saves it as text, Markdown, HTML, PDF or JSON, and a live run's **Report** button opens its report. On the command line, `bssh ai log <run> --format <txt|md|html|pdf|json>` prints the same document and `-o <file>` writes it (the format follows the extension). Reports are built from the audit log and change records only, never by a model; the PDF is plain A4 text with no external dependency. `bssh ai log --report --json` now also carries each change's title, the agent's stated reason and its steps.
- **`bssh ai install` tells you what to do next.** After writing the MCP entry it prints the client to restart, what the policy allows (the built-in default is observe: read-only), where to approve (`bssh ai watch` in another terminal, or the desktop app), and `bssh ai doctor` for the hosts. The entry is pinned with `--env <environment>`, so `bssh env use` no longer silently changes which hosts and policy an agent gets; for Codex it also writes `tool_timeout_sec` = `ai.approval_timeout_secs` + 30, since Codex's 60 s default dropped tool calls before an approval could arrive.
- **`bssh ai approve --follow`** answers one request after another until Ctrl-C, so one terminal can cover a whole session. `bssh ai approve` and `bssh ai watch` now name the environment they read, and with no agent connected `approve` says so instead of pointing at `bssh ai mcp`, which is not a command to run by hand.
- **`bssh ai resume <run>`** clears a circuit-breaker pause: a paused run is not a stopped one, `status` keeps working, and the desktop app has a Resume button too.
- **A tool call that needs approval no longer blocks.** It returns `{status: "pending", request_id, …}` and the new `wait_approval` tool collects the result; the approved action runs exactly once.
- **`bssh ai doctor` reports each host's route**: direct, jump host, Kerberos bastion, or `ssh_config ProxyJump`. For a Kerberos bastion it states the limits (commands run as your user through the bastion; certificates and the `bssh-agent` user are not available; file reads and edits go over the command channel) and, for any Kerberos host, runs `klist -s` and tells you to run `kinit` when there is no ticket.
- **Policy mistakes are reported, not silently dropped.** `bssh ai policy show`, `bssh ai doctor` and `bssh ai mcp` (on stderr) warn about unknown policy, scope and approval fields (`in-client` instead of `in_client`), an explicit policy with an empty scope that reaches no host, and tags on hosts from an inventory source missing from `ai.trusted_tag_sources`.
- **AI exec now works through interactive (Kerberos) bastions**: commands run over a PTY with `BatchMode`, a `klist` ticket precheck, and fail fast on password/OTP prompts instead of hanging.
- **Jump-hop ssh gets `BatchMode`/`ConnectTimeout` in agent runs**; certificate (`bssh-agent`) logins keep the original bastion user and key and are refused on interactive bastions with an actionable message.
- **`read_file`/`edit_file` work through bastions** (exec-based reads/writes), and enforcement probes are retried instead of cached as "none".
- **Agent execs reuse one SSH connection per run** (`ControlMaster`, 60 s), so bastion handshakes aren't paid per call.
- **`bssh ai policy set`** writes a policy into the active environment's `config.json`: `--profile observe|operate|oncall`, `--tag`/`--host` or `--all-hosts` for the scope, keeping the fields it does not name. It refuses an empty scope, prints the resulting policy and asks you to restart the agent. `bssh ai install` now points at it (`bssh ai policy set default --profile operate --all-hosts`) as the way to let an agent change hosts.
- **`bssh ai watch` is in the CLI reference**, and a new "Bastions and jump hosts" page covers jump hosts, OVH-style Kerberos bastions and `~/.ssh/config` `ProxyJump`, while the policy docs now document the `"*"` scope and `ai.trusted_tag_sources`.

### Changed
- **MCP server instructions name the active policy and profile**, say when change tools are disabled (observe), and state where a human approves (desktop app or `bssh ai watch`). Tool errors route to specific next steps (observe profile, no-jail reads, unknown host, expired approval, circuit breaker) and no longer print Rust Debug output. Calls waiting for approval send MCP progress notifications every 10 s when the client supplies a progress token, and `list_hosts` shows `via_bastion` and the bastion name.
- **Policy denial reasons use plain names** (`landlock`, `run_readonly`, `service`) instead of Rust enum debug output.
- **The circuit breaker pauses a run instead of ending it.** Calls return a paused error that names `bssh ai resume <run-id-prefix>` (or the desktop app's Resume button); `status` always works. It counts policy denials of the agent's own actions only: human denials, expired approvals, unknown-host and argument errors, observe-profile refusals and per-host `run_many` failures no longer count, and `run_many` is one call and one approval for the whole host list.
- **Commands on a host with no jail ask for approval instead of being denied** when they are not provably read-only, and `run_many` asks once, listing every host.
- **The observe profile hides the change tools** (`propose_change`, `apply_change`, `edit_file`, `service`, `run`, `undo`) from `list_tools` instead of offering calls that are always refused. The in-client prompt and the out-of-band approval now share one `approval_timeout_secs` deadline.
- **The desktop app's AI empty state gives the next step** (`bssh ai install <client>`, then restart it), and the read-only policy notice names the exact `config.json` and `bssh ai policy show`.

- **Internal restructuring, no behavior change.** The Rust workspace follows stricter lint rules and was reorganized: typed errors instead of string errors, enums instead of boolean flags, named argument structs, and every source file over about 1,000 lines split into focused modules. The CLI's full `--help` output, the desktop app's command interface and the network formats are unchanged.
### Fixed
- **Kerberos agent logins on a direct host no longer delegate the TGT** (`GSSAPIDelegateCredentials=no`). Through an interactive (Kerberos) bastion they do, and they honour `forward_agent`, because the bastion's hop to the target needs those credentials — without them every AI call died with `Permission denied (gssapi-with-mic)` / `(publickey)`.
- **`TERM=dumb` (common in agent/CI shells) no longer breaks Kerberos bastions.** Those bastions answered with a misleading "add -t" and closed; bssh now forces `TERM=xterm-256color` for ssh children when TERM is missing or dumb, and treats a missing command marker as an error instead of returning the bastion banner as success.
- **`observe memory` shows the `Mem:` line again.** The renderer read a key the parser never emitted, so agents only ever saw swap; a host without swap no longer shows "0 B / 0 B" either.
- **Commands through a Kerberos bastion no longer return its login banner as `stderr`.** Once the command ran, ssh's own output is dropped; it is still used to explain a failed login.
- **Command output behind a Kerberos bastion is exactly the command's output.** The command is now sent as one compound line, so the shell's prompt, its line-editor echo (coloured prompts included) and zsh's end-of-line `%` can no longer leak into results; output without a final newline is kept. Before, `read_file` failed with "got 0 of N bytes" or "could not resolve the path", and `uptime` or `failed_units` came back mixed with prompt lines.
- **`bssh ai doctor` no longer reports `FAIL no user bssh-agent` behind a Kerberos bastion**, where that user and CA trust are never used; it says `skip` instead.
- **Hosts with `ProxyJump`/`ProxyCommand` only in `~/.ssh/config`** are routed to the system `ssh` instead of the built-in client, which timed out on them.
- **`bssh stats` lists tags in a stable order.** Tags with the same number of connections came out in a different order on every run, and the top ten could change; ties are now sorted by name.

## [2.14.0] - 2026-10-29

### Fixed
- **Desktop terminal: copy and paste work again on macOS and Linux.** 2.13.10 moved the terminal's copy and paste (keyboard shortcuts, right-click menu, middle click) onto the webview's clipboard API, which WebKit puts behind a paste prompt or refuses, so they stopped working. They now go through the system clipboard directly.
- **Desktop terminal: pasting several lines works on older macOS.** On macOS before 14.4 the confirmation step failed and blocked every later multi-line paste until restart.

## [2.13.10] - 2026-10-29

### Added
- **Desktop terminal: tab titles, bell and progress.** A tab shows the title the remote shell or program sets (OSC 0/2, e.g. `user@host:~/dir` or vim's file name), a dot when a background tab rings the bell (the window also asks for attention when it isn't focused), and a progress bar for programs that report progress with OSC 9;4. Pop-out windows take the title as their window title and show progress on the taskbar.
- **Desktop terminal: right-click menu.** Copy, Paste, Select all, Find, Clear and Export scrollback. When the program running in the terminal uses the mouse (vim, htop, tmux with mouse on), right-click goes to it; hold Shift to open the menu.
- **Desktop terminal: confirmation before pasting several lines.** Pasting text with line breaks (keyboard, menu or middle click) shows the lines first, since each one runs as a command; single-line pastes go straight through.

### Changed
- **Desktop terminal: middle click pastes the primary selection on Linux**, like other Linux terminals, instead of the clipboard. If the selection can't be read, it pastes the last text selected in a bssh terminal.
- **Desktop terminal: pop-out windows behave like tabs**: middle-click paste and Ctrl+wheel zoom work there too, since both now build their terminal the same way.

### Fixed
- **Desktop terminal: Ctrl+C stops a flood of output at once.** Commands printing a lot (`cat` on a large file, `journalctl` without a pager) used to queue megabytes of output ahead of the terminal, so Ctrl+C only showed up once all of it had scrolled by, and the window's memory grew meanwhile. bssh now reads from ssh only as fast as the terminal displays, and output reaches each terminal over its own channel instead of an app-wide event.
- **Desktop terminal: full-screen programs survive pop-out, dock and detach.** Moving a session running vim, htop or less to another window, or detaching and reattaching it, now restores the screen as it was, modes included, and asks the program to redraw, instead of replaying raw output that could start mid-sequence or miss the switch to the alternate screen.
- **Desktop terminal: many open tabs keep GPU rendering.** Only visible terminals hold a WebGL context now, so opening many tabs no longer exhausts the webview's contexts and drops older tabs to slower rendering.

## [2.13.9] - 2026-10-27

### Added
- **`bssh ai install omp`** configures [omp](https://github.com/can1357/oh-my-pi) (oh-my-pi) in `~/.omp/agent/mcp.json`, and `bssh ai doctor` lists it. omp doesn't read other clients' user configs such as `~/.claude.json` unless they're opted in with `enabledProviders`, so `bssh ai install claude-code` alone didn't reach it.

## [2.13.8] - 2026-10-27

### Fixed
- **`bssh ai explain --host` and `bssh ai policy test --host` find hosts like every other command.** They only accepted a connection's exact name, so `--host up` failed with "host 'up' not found" where `bssh show up` lists the matches. They now resolve the name the same way `connect`, `show` and the rest do: an exact match first, then a fuzzy search that picks a single match on its own and lets you choose among several. The explain report names the host it resolved to, not the text you typed.

## [2.13.7] - 2026-10-26

### Fixed
- **The AppImage starts for every user.** Its launcher (`AppRun.wrapped`) was packed executable only for its owner, so the AppImage failed with "Permission denied" when run under another user or in a sandbox such as the AppImage catalog's test. The release now repacks the AppImage with world-readable files and signs it again for the in-app updater.

## [2.13.6] - 2026-10-25

### Added
- **bssh Teams: revoke a device.** `bssh teams device revoke <DEVICE_ID>` revokes a device for good: the server kills its tokens at once and locks it out of everything, and every team its account is in asks for a new team key that leaves it out. Allowed for the device's own account, and for an admin of a team the device's account is in. The command says so and points at `bssh teams sync`, which is how an admin posts the new key. Revoking the device you are running on asks first and then removes this machine's Teams identity (team connections you already synced stay as local connections). `bssh teams members` now shows each device's id and also lists revoked devices, marked `revoked <date>`.
- **bssh Teams: a full team audit storage is reported.** When the server refuses an audit upload because the team's audit storage is full, `bssh teams sync` (and the desktop's sync) says so once per sync. Your audit events stay queued on the device and upload once the server's operator raises the team's audit storage limit (team admins can't); they aren't retried within the sync.

### Changed
- **`bssh teams audit` verifies the whole log.** It used to check only the newest 1000 events, so a deletion further back could go unseen. It now reads the log in chain order, page by page, and checks every signature and each device's hash chain from its first event, in constant memory; a device whose first events are missing is reported. The listing is the newest 100 events by default: `--limit <N>` shows more (beyond 1000 too) and `--all` shows every matching event. `--host`, `--member` and `--since` only narrow the listing, never the verification. A server too old to page its audit log can only be verified when the whole log fits in one page; otherwise the command says the server needs an update and exits non-zero.

## [2.13.5] - 2026-10-25

### Changed
- **bssh Teams: sharing a connection no longer leaves you two copies.** `bssh teams share` (and the desktop's share) turns the connection you shared into the team's connection, instead of adding the team's copy next to it as `name@team`. Your teammates' edits now reach the connection you actually use, behind the confirmation of route changes, and your key path and agent forwarding stay yours. Sharing a connection again adopts a `name@team` copy left by an earlier version and removes it. Like any team connection, a local edit you don't share again is replaced by the vault's version at the next sync. `bssh teams unshare` removes the connection from the team and keeps it on your machine as a local connection.

## [2.13.4] - 2026-10-25

### Added
- **bssh Teams: email verification and mailed invites.** When the server needs proof that you own the account's address, `bssh teams init` mails a code and asks for it on the terminal (three tries; an empty line mails a new one), and `--email-code <CODE>` does the same for scripts. Without a terminal it mails the code and says to rerun with `--email-code`. The desktop app's setup form and the invite onboarding ask for the code too, and can send a new one. `bssh teams invite` now says when the server emailed the invite to the invitee, still prints the token as a fallback, and repeats that your device fingerprint goes to them personally, out of band: the server never chooses what they trust.

### Security
- **A Teams member can no longer silently redirect a shared host and harvest credentials.** Agent forwarding (`ssh -A`) is now its own per-connection setting, `forward_agent`, off by default and only settable locally (`bssh add/edit --forward-agent`, the desktop form, JSON import, `ForwardAgent yes` in ssh-config exports). `-K` (Kerberos TGT delegation) still follows `use_kerberos`. A Teams sync that changes an existing connection's host, port, user, bastion, bastion user or Kerberos flag now records the previous values (`pending_change`), turns agent forwarding off, and refuses to connect until you confirm: interactive CLI asks y/N, non-interactive paths (batch `exec`, uploads, `bssh ai`) fail with `bssh confirm <name>`, and the desktop shows a dialog with old → new before opening the terminal. New team entries need no confirmation and start with forwarding off. Existing local Kerberos connections keep forwarding (`forward_agent` is backfilled for rows with `use_kerberos` and no source); source-managed rows start without it. The interactive Kerberos bastion no longer hard-codes `-p 22`: a stored `host:port` (or `[v6]:port`) is used, otherwise `~/.ssh/config` applies.
- **bssh AI: host tags can no longer be edited into a wider policy.** A tag widens the policy (scope by tag, in-client approval) only when bssh owns it: the connection was added by hand, or its inventory source is listed in the new `ai.trusted_tag_sources`. Teams vault entries and cloud inventories (AWS/GCP, Tailscale, Ansible) let other people change tags, so by default their tags only tighten. Every tag still counts for `approval.two_person`, and the new `approval.two_person_hosts` globs make two-person approval independent of who can edit a source. Denials and `bssh ai explain` name the ignored tags and the setting that trusts the source. This also applies to `bssh ai serve`: its hosts come from the team vault, so a gateway policy scoped by tags needs the team's source in `ai.trusted_tag_sources` (or `scope.hosts`); the gateway warns at startup when that's missing.
- **bssh AI: deny paths can no longer be dodged around.** `run_readonly` now checks the paths a command actually names, not only arguments that start with `/`: input redirections (`cat < /etc/shadow`, `cat 0</etc/shadow`), unexpanded globs (`cat /etc/sha*`, `/etc/shado?`, `/etc/[s]hadow`), relative paths after a literal `cd` (`cd /etc && cat shadow`), `~`/`$HOME` paths (`cat ~/.ssh/id_rsa`) and paths attached to options (`diff --to-file=/etc/shadow`, `-f/etc/shadow`). A path that is only decided once the shell expands a glob, or that is built at run time from a variable (`$DIR/x`), asks for approval instead of running, and grants don't cover it. The default deny list also covers SSH host private keys (`.pub` files stay readable), `krb5.keytab` and `*.keytab`, `/etc/ssl/private/**`, `/etc/wireguard/**`, `/etc/sudoers`, `/etc/gshadow-`, `/etc/security/opasswd`, `/root/**`, Kubernetes and Rancher admin configs, `.kube/config`, `.netrc`, `.pgpass`, `.my.cnf`, `.docker/config.json`, `.git-credentials`, `/proc/*/environ` and `/proc/*/mem`.
- Glob matching in the policy engine is iterative (no exponential backtracking), and `run`, `run_readonly` and `run_many` reject commands longer than 64 KiB before they are analyzed.
- **An agent could approve for itself.** The Claude Code guard hook now blocks `bssh`/`bayesian-ssh` too, not just raw `ssh`/`scp`: anything that reaches a host (`connect`, `exec`, `upload`, `download`, `forward`, `proxy`, and a bare `bssh <name>`) or decides approvals (`ai approve`, `ai grant`, `ai stop`, …) is refused, while read-only subcommands (`list`, `show`, `why`, `history`, `stats`, `doctor`, `ping`, `ai explain/log/watch`) pass. `bssh ai approve` only decides from a terminal (stdin, stdout and stderr on a TTY); a pipe can just `--list` or `--deny`.
- Approvals over the control socket are checked by the broker instead of trusted: a grant is narrowed to the request's tool and exact host, this run, a server-generated id, and at most 8 hours. A two-person request never completes from local approvals (they all come from one machine): at most one is recorded and it still ends "needs Teams (two approvers)".
- bssh AI: the read-only jail runs as the low-privilege `bssh-agent` principal (a certificate whose forced command is the jail) when the host trusts the bssh CA, and bubblewrap now masks the policy's deny paths (the list was always empty before). A jail alone only auto-allows `run_readonly`/`run_many` when it runs as `bssh-agent`; otherwise the analyzer decides. `read_file` resolves symlinks on the host and checks the policy against the real target.
- `transport.strict_host_key_checking` is parsed the same way everywhere: `yes` used to mean strict for the ssh binary but trust-on-first-use for the built-in transport. An unknown value now falls back to `strict` with a warning, `bssh config --strict-host-key-checking` validates its argument, and the desktop terminal's bastion hop follows the configured policy instead of always `accept-new`.

## [2.13.3] - 2026-10-25

### Fixed
- **bssh AI with current Claude Code.** Claude Code 2.1.310 speaks MCP 2026-07-28, which has no `initialize`: the client names itself in each request. bssh only read the client from `initialize`, so these runs recorded no start, showed the agent as `unknown` and couldn't ask in the agent's client. The first request that names a client now starts the run, and its display name is used (`Claude Code 2.1.310`).
- Tool schemas no longer carry non-standard number formats (`uint64`…), which made Claude Code print a warning per field.
- Approval cards say why the policy asks, show what a read that needs approval would read, name the real risk of checks and undo steps, show a diff once, and read `reload nginx.service` for service steps. `nginx -s reload` reads as reloading nginx.
- `bssh ai watch` follows terminal resizes instead of wrapping every line.
- The approval card in `bssh ai watch` counts a plan's file edits: a plan that edits a config and reloads a service no longer reads as only the reload.
- A change plan that stops at a failed step says so, with the earlier steps still done, instead of "not applied".

## [2.13.2] - 2026-10-24

### Added
- **`bssh ai watch`**: one live feed for every running agent. Each call is one aligned line (time, decision, what kind of call, host, command, duration and whether it ran in the read-only jail); runs of allowed reads fold into one line; an approval request opens a compact card in place, answered with `a` or `d`, and Enter shows the full card. Joining late replays what the run did so far. `--run`, `--host` and `--json`.

### Changed
- **bssh AI looks the same everywhere.** Approval cards, `watch`, `log`, `report`, `status`, `explain` and `policy` share one visual language: the decision first, 8-character ids, local times, color only for decisions and risk, plain text when piped or with `NO_COLOR`. `--json` output is unchanged.
- **The approval card says what a change does**, read by bssh's parser rather than the agent: what it creates, moves, copies, deletes, edits or restarts, with variables like `$A` resolved, and whether it deletes anything, uses sudo or the network. Each step is split into its commands; the agent's explanation comes last, labelled as unchecked. Single-key answers with no default: `a`, `d`, `v` for the full text, `g` to allow a single call for 15 minutes.
- **Agents' clients show readable results.** A tool result's text is now a status line and the host's output between markers with a random tag per call, instead of the result's JSON on one line; the full JSON stays in the structured content. Refusals say what happened, that nothing ran, and what to do next.
- `bssh ai log <run> --report` reads like a ticket: who, when, where and totals that add up, then changes, denials, redactions, and recordings as a count with the replay command. `bssh ai log <run>` uses the watch format.
- Every session now records what it connected to (`user@host:port`), and removing a host, or a sync that drops it, keeps its sessions in the history instead of deleting them. The database moves to schema 10; existing sessions keep their host and get their target filled in.

### Fixed
- `bssh connect` to a host that isn't saved failed with `FOREIGN KEY constraint failed` before opening the session. Direct connections work again and are recorded in the session history like any other, under `user@host:port`.

## [2.13.1] - 2026-10-24

### Fixed
- bssh AI: the built-in deny rule `rm -rf /*` refused every `rm -rf` on an absolute path, so `sudo rm -rf /var/www/cache` was denied outright instead of asking for approval. Deny patterns now match paths the way a shell does: `*` and `?` stay within one directory and `**` crosses directories. `rm -rf /*` still refuses `/` and top-level directories such as `/var`; the built-in device rule is now `dd of=/dev/**`, so nested device paths like `/dev/disk/by-id/…` stay denied. The text matcher only applies to commands bssh can't fully parse.

### Changed
- Desktop: the sidebar no longer prints a shortcut number next to each section. The shortcuts still work and are shown in each item's tooltip.

## [2.13.0] - 2026-10-24

### Added
- **bssh AI**: let AI agents (Claude Code, Codex, Cursor, VS Code, Claude Desktop, CI bots) operate your servers without ever holding your keys. `bssh ai mcp` is an MCP server whose tools (`list_hosts`, `observe`, `read_file`, `search_logs`, `run_readonly`, `run`, `service`, `edit_file`, change plans with `propose_change`/`apply_change`/`undo`, `status`, `request_access`) go through a fixed pipeline: a shell parser tags every command (read, write, destructive, privilege, network...), a policy decides allow, ask or deny (never a model), asks wait for a human, output is capped and secrets are redacted before the agent sees them, and every call, decision and approval goes to a signed, hash-chained local audit log. Design: deterministic decisions, a read-only jail on the host, approval-bound certificates.
- **Approvals**: a change plan is approved once for all its steps (diffs, verify and rollback shown); `bssh ai approve` and the desktop app's approval dialog decide from outside the agent; low-risk changes on hosts tagged for it can be confirmed in the agent's own client (MCP elicitation, opt-in); grants allow a kind of call for a while. `bssh ai status`, `bssh ai stop` (kill switch), `bssh ai log [--report]` and `bssh ai replay` show and control runs; the desktop app has a live view of each run with a Stop button.
- **Policies** in `config.json` (`ai.policies`), with built-in `observe`, `operate` and `oncall` profiles: scope by tags, read/write/deny paths, deny rules matched on the parsed command, budgets (calls per minute, changes per run, run TTL) and a circuit breaker. `bssh ai explain '<cmd>'` shows how a command is parsed and decided; `bssh ai policy list|show|test` (a test file of commands with expected decisions, for CI).
- **Host enforcement**: `bssh ai setup` creates a low-privilege `bssh-agent` user (root once, no firewall or sudo changes); reads run in a read-only, no-network jail (Landlock via `setpriv` or the `bssh-jail` helper, or bubblewrap) and are allowed without prompts; `bssh ai ca init|show|trust` sets up a local CA so each approved step runs with a 2-minute certificate whose forced command is exactly that step; `bssh ai doctor` reports each host's enforcement and suggests narrow sudo rules.
- **`bssh ai install <client> [--guard]`** writes the MCP config for Claude Code, Codex, Cursor, VS Code or Claude Desktop, and with `--guard` a Claude Code hook that steers raw `ssh`/`scp` to known hosts towards the bssh tools.
- **Teams agents**: `bssh teams agent add|list|remove|policy|pending|approve|deny` creates unattended agent identities (one seat each) with an admin-signed policy; their requests are relayed end-to-end encrypted to the team's admins, with two-person approval for hosts that need it; AI events join the team's signed audit log (the server sees who and when, never commands or output). `bssh ai serve --agent <team/agent>` is the gateway that serves MCP over HTTP to those agents, with short-lived tokens from `bssh ai token`.
- `bssh exec --timeout <secs> --max-output <bytes>`.

### Changed
- Remote execution has timeouts and output caps in both transports, and a non-interactive mode that fails instead of prompting for a password.
- Teams protocol: new member kind `agent`, signed agent policies in the vault, the approval relay and AI audit kinds (5 to 8) with an actor and an encrypted detail. Existing events and entries verify and decode as before; servers need bssh-cloud 0.5.0 for the new features.

## [2.12.1] - 2026-10-24

### Fixed
- Organization errors are shown in the server's words instead of a generic hint: a non-owner's checkout says "only an owner of the organization can manage billing" (it said "you don't have permission for that in this team"), and removing the last owner says "the organization must keep at least one owner" (it said "that already exists or was already used"). Found by the end-to-end test against the hosted server.
- `bssh teams billing <team> --checkout/--manage` no longer refuses an organization owner who isn't a team admin: the client checked the old "team admin" rule itself; the server, which knows the owners, now decides.
- `bssh org owners remove` names the organization by its remaining owners in its confirmation.

## [2.12.0] - 2026-10-24

### Added
- **Organizations in the desktop app**: the Teams page lists your organizations (labelled by their owners' emails) and opens one to see its owners, add or remove an owner (never the last), its teams and its plan and seats, with Subscribe and Manage billing for owners. A team's "Plan and seats" card says when seats are shared by its organization and sends owners to the organization's checkout and portal; other members see who the owners are. Creating a team offers an organization picker when you own more than one (the oldest by default). A server without organizations hides all of it and the team billing card works as before.
- **Organizations** (`bssh org`): an organization owns teams and, with billing, their subscription and seats. `bssh org list` shows each organization (labelled by its owners' emails), your role, its teams and which of them are on this machine; `bssh org show [<org>]` adds the owners, teams and the plan and seat summary; `bssh org create` creates one; `bssh org owners add|remove <org> <email>` manages owners; and `bssh org billing [<org>]` reports, subscribes (`--checkout [--seats N] [--yearly]`) or opens the customer portal (`--manage`). Seats are shared across an organization's teams: someone in several of them takes one seat, and a pending invite holds one. `<org>` is an id prefix or one of its team names, and optional when you have a single organization. `bssh teams create <name> --org <org>` chooses the organization, and `bssh teams billing` points to the organization's billing. One organization is free per account (`bssh org create` explains the rule when refused). A server without the organization endpoints is reported as needing an update.

## [2.11.0] - 2026-10-23

### Added
- **apt and dnf repositories**: add `https://bssh.abdoufermat.dev/apt` (Debian, Ubuntu) or `/rpm` (Fedora, RHEL, openSUSE) once, then install and update with the system's package manager. Signed with the project's GPG key (RSA 4096): `InRelease`/`Release.gpg`, signed `.rpm` files and `repomd.xml`. Built by the release when `REPO_GPG_KEY` is set and published by the docs site.
- **`bayesian-ssh-cli` package**: the command line without the desktop app, as `.deb` and `.rpm` for amd64 and arm64, for servers and headless machines. It replaces `bayesian-ssh` and the other way round.

### Changed
- New brand: one mark (a prompt chevron and a block cursor on a graphite tile) for the app icons, the desktop title bar and the docs, one outline icon set, and a README banner whose terminal shows the real `bssh connect` picker.
- The installer stops when the latest version is already installed (the CLI, and the desktop app unless `--no-gui`): nothing is downloaded and `sudo` doesn't ask for a password. `--force` reinstalls anyway. When only the desktop app is missing, it says it's adding it.

### Fixed
- Dependency `tokio` 1.52.3 → 1.54.1 for RUSTSEC-2026-0386 (`AsyncFd::new` violating I/O safety).
- On Debian 12, Ubuntu 22.04, RHEL 9 and other systems older than glibc 2.39, every command printed `weak version 'GLIBC_2.39' not found`. Release binaries and packages are now built on Ubuntu 22.04; they need glibc 2.34 or newer and print nothing extra.

## [2.10.3] - 2026-10-23

### Changed
- The CLI is quiet by default: `log_level` now defaults to `warn`, so normal runs print only the command's own output instead of `INFO` tracing lines. Existing configs that still hold the old default `info` are switched to `warn` once, on the next run; after that, `bssh config --log-level info` (or `debug`) is kept as an explicit choice. `RUST_LOG=info` also overrides the configured level for a single run.

### Fixed
- After `exit` in a `bssh connect` session, the prompt came back only at the next key press, and that key went to the closed session. Keystrokes are now read on a plain thread instead of Tokio's blocking pool, whose pending read kept the process alive.
- `bssh show web1` (and `connect`, `edit`, ...) now finds `web-prod-1`: a word prefix followed by the digits of a later name segment matches, like `wp1` and `prod1` already did. The digits must be a whole segment, so `web1` does not match `web-prod-10`.
- `bssh import` and `ssh-config` inventory sources now honour `ProxyJump`, so imported hosts behind a bastion connect through it instead of failing direct. `user@host:port`, plain hosts and aliases defined in the same config are resolved to their HostName/User/Port; `ProxyJump none` imports a direct connection; and a `ProxyCommand ssh -W %h:%p <host>` is treated like `ProxyJump`. Only one bastion is supported: for a chain (`ProxyJump a,b`) the first hop is kept and a warning names the ignored hops. Other `ProxyCommand` forms are not imported and print a warning.
- The desktop command palette (Ctrl+K), the Terminals "New session" launcher, the Files host picker, the Keys pickers and the batch run and upload host lists now always cover every host of the active profile. They no longer shrink to whatever the Hosts search box or tag filter currently shows.
- `bssh exec` on a host reached through a bastion no longer forces a remote terminal. It used to print `Connection to <host> closed.` under `[STDERR]` and merge the command's stderr into stdout; output now matches direct hosts.
- `bssh upload` to a host reached through a bastion (sent over SCP) no longer leaves stale `0 B/0 B` progress rows. SCP's own progress meter is silenced and the host ends on one status line, such as `✔ 20.0 MiB (via SCP)`. SCP errors are now reported in the result instead of being printed over the progress bars.

## [2.10.2] - 2026-10-23

### Changed
- The installer is easier to read: it says what it will do before `sudo` asks for a password (install, update from version X, or reinstall), shows a progress bar for downloads, reports the signature check, and prints errors with what to do next. Colors follow `NO_COLOR` and are off when the output isn't a terminal.
- The installer has a short address: `curl -fsSL https://bssh.abdoufermat.dev/install.sh | bash`. `install.sh` is now attached to each release and covered by the signed `SHA256SUMS`; the docs site serves the latest release's copy.
- Documentation moved to [bssh.abdoufermat.dev](https://bssh.abdoufermat.dev) (source: the bssh-docs repository). The mdBook in `docs/`, `book.toml`, `make docs` and the CI job that published it are gone; the README is now a short landing page that links to the site.
- Maintainer notes kept in the repository: release channels in `RELEASING.md`, the desktop design rules in `desktop/DESIGN-SYSTEM.md`.

## [2.10.1] - 2026-10-23

### Changed
- `bssh teams billing` and the desktop **Plan and seats** card now say why a team is read-only: more members than paid seats (add seats with `--manage` or **Manage billing**, or remove members), or no active subscription (subscribe, or remove members down to the free seats).
- A `past_due` subscription is shown as a failed payment that Stripe is retrying, with a pointer to `--manage`; a subscription set to cancel shows its end date and that the team then falls back to the free plan.

### Fixed
- Dependency `ctutils` 0.4.3 → 0.4.5 for RUSTSEC-2026-0385 (non-constant-time mask generation and `u128` comparisons), pulled in through the crypto stack (`aes-gcm`, `pkcs8`, `ed25519`).
- `bssh teams remove` no longer looks like it failed when the key rotation can't run (devices never approved on this machine): the member is removed server-side, and the message now says so and how to finish the rotation. The devices that would block it are listed before the confirmation.
- Billing and payment-provider errors from the server (`PaymentRequired`, `SeatLimit`, and Stripe failures) are shown verbatim, in the CLI and the desktop app, instead of a generic hint that could be wrong for the actual cause.

## [2.10.0] - 2026-10-23

### Added
- **Revoke a pending invite** (`bssh teams uninvite <team> <email>`): a pending invite holds a seat until it is accepted or expires, so a lost token no longer blocks a seat for 7 days. `bssh teams members` lists pending invites for admins, and the desktop app shows them on the Members tab with **Revoke**. Needs a Teams server with the invite endpoints (bssh-cloud 0.2.0): on an older one, `members` lists no invites and `uninvite` says the server needs an update.
- **Teams plans and seats** (`bssh teams billing <team>`): see a team's plan, seats in use and renewal; admins subscribe (`--checkout [--seats N] [--yearly]`) or manage billing (`--manage`) on Stripe's pages, opened in the browser. The desktop app shows the plan and a seat meter on the team's Members tab, with **Upgrade…** and **Manage billing**. A team over its free seats without an active subscription is read-only, and both the CLI and the app say so.

### Fixed
- `bssh teams share` and `unshare` no longer say "Shared" or "Removed" when the server refused the change (a read-only team, or a key rotation pending): they say the change is queued, above the server's reason.
- `bssh teams billing` no longer shows a renewal date for a cancelled subscription.

## [2.9.0] - 2026-10-22

### Removed
- **Desktop Tunnels view**: it only held port-forward rules in memory and never started a tunnel. Use `bssh forward` (`-L`) and `bssh proxy` (`-D`) from the CLI. The "Tunnels" setting is gone; an old `enable_tunneling` value in desktop settings is ignored. The number keys now run `1`–`7` (Keys is `4`).
- **Desktop grid layout and Ping on the Hosts view** (and "Ping all hosts" in the command palette): the list is the one host layout, and `bssh ping` remains on the CLI.
- **Snippets** in the desktop app (the sidebar entry, the Snippets modal and the "Confirm snippets" setting). Snippets you had saved stay in the app's local storage but are no longer shown; an old `confirm_snippet_execution` value in desktop settings is ignored.

### Added
- **bssh Teams** (`bssh teams ...`): share connections with your team through an end-to-end encrypted vault. The sync server stores only ciphertext; all cryptography is client-side and in this repo (`crates/teams-proto`, `services/teams`). `init` creates your account and device keys (sealed with a passphrase, or `BSSH_TEAMS_PASSPHRASE`); `create`, `share`, `unshare`, `invite`, `join`, `grant`, `sync`, `members` and `remove` manage teams. Team connections are an inventory source of kind `team`, so they show in `bssh list` and `bssh connect` (as `name@team` when a local name is taken), and connecting to one is recorded in the team's signed, hash-chained audit log at the next sync. A team key only ever goes to devices an admin approved by fingerprint, and removing a member rotates it. See the Teams page in the docs.
- **Team audit log** (`bssh teams audit`, and an Audit log section per team in the desktop app): who connected to which shared host, when and from where. Every event's signature and each device's hash chain are verified on the admin's machine; edited, forged, reordered or deleted events are flagged, and the command exits non-zero so it can gate compliance checks.
- **`bssh teams init --invite <TOKEN>`**: account creation can carry the invite token, for Teams servers that only accept invited accounts. Invites (CLI and desktop) now include it, and the desktop app passes it when you paste an invite. Older servers ignore the field.
- **Desktop: share hosts with a team from the Hosts list** (**Share with a team…** or `S`), a team badge and Source column on hosts, source filter chips on Hosts and History, and a link from a team session in History to that team's audit log.
- **Desktop onboarding for invited members**: "I was invited to a team" pastes the invite, sets the device passphrase, joins with the admin's fingerprint and shows this device's fingerprint to send back. The solo path ends with connecting to a first host.
- **Desktop Light theme** (with a light terminal palette), **Match system**, and a row density setting (32/40/48 px).
- **Desktop terminals**: connection progress with `Esc` to cancel, failures that stay in the tab with Retry and Edit host, and tab shortcuts (next/previous, close, reopen closed).
- **Teams in the desktop app**: a Teams page to set up a device, unlock it once per session, create or join teams, share and unshare connections, invite, remove members and sync. Granting a key requires pasting the fingerprint the member sent; the button stays disabled until it matches.

### Changed
- **Desktop keyboard**: `1`–`7` open views in sidebar order, `Ctrl`/`Cmd` + `,` opens Settings, and the host list has verbs (`Shift`+`Enter`, `Ctrl`/`Cmd`+`Enter` for Files, `C`, `E`, `S`, `Delete`; edit moved from `Ctrl`+`E` to `E`). The shortcut sheet, sidebar hints and command palette come from one table. The palette gains Teams, host and Settings-section commands with CLI equivalents.
- **Desktop Settings** regrouped into six sections: Workspace, Connection, Terminal & files, Privacy & history, Appearance, Sources & updates. A type scale, shared empty states and layouts that hold at 1024 px; the sidebar collapses to icons below 1100 px.
- **Desktop connect reuses an open session**: Connect (and `Enter`) switches to the tab already open or connecting to that host; `Shift`+`Enter`, "Connect in new tab", the Terminals launcher and reopening a closed tab always start a new session. Tag chips that don't fit the Hosts toolbar go behind a `+N` menu.
- **Desktop colors**: two themes, Dark and Light (plus Match system), with one blue accent used only for primary actions, focus and selection; neutral grays elsewhere; team, role and source badges are neutral; a muted ANSI palette in terminals. Graphite, Midnight, OLED black and Slate load as Dark, Paper as Light.
- Database schema v9 (applied automatically): Teams tables for the local vault, outbox and audit chain (v8), and for identity, known author keys, approved devices and pending audit events (v9).
- Inventory hosts can carry their own bastion and Kerberos settings; for team sources the vault is authoritative for them.

### Security
- **Native SSH transport upgraded to russh 0.64** (from 0.44), fixing RUSTSEC-2026-0153 and RUSTSEC-2026-0154 (unbounded allocations from a malicious agent or peer). Connections now negotiate post-quantum hybrid key exchange (`mlkem768x25519-sha256`) with servers that support it, and RSA keys sign with SHA-2 (`rsa-sha2-256/512`) when the server advertises it, which OpenSSH 10 requires. Host certificates are checked like plain host keys against `known_hosts` (their embedded key must match), so a certificate never bypasses host verification.

## [2.8.0] - 2026-10-20

### Added
- **Recorded sessions you can search**: opt-in recording of interactive session *output* (never keystrokes) as asciicast v2 files, from the CLI and the desktop app (`bssh config --recording on`, optionally `--recording-tags prod,db`; per session `bssh connect --record/--no-record`). Recordings live next to the database in `recordings/`, created `0600`, capped at 50 MiB each and pruned after 90 days. The plain text is indexed with SQLite FTS5: `bssh history --grep "systemctl restart nginx"` finds which host and when, `bssh history` shows a session id and a recorded marker, and `bssh replay <id> [--speed] [--idle-cap]` plays it back. The desktop History view gains a recorded marker, a search box over recorded output and a replay player.
- **Predictive connect**: ranking now weighs the context a session is started from — the git repository you run `bssh` in, the hour of day, and the host you connected to just before — as smoothed likelihood ratios multiplied into the Bayesian score (clamped to ×0.25–×8, only with enough evidence). `bssh` with no arguments suggests the top 3 connections with a reason and connects on Enter; `bssh why <host>` prints the score factor by factor. The desktop app shows the suggestions in the Connections view and the command palette. Capture can be limited with `bssh config --capture-cwd off` or disabled with `--prediction off`.
- **Live inventory sync**: `bssh source add|list|sync|remove` keeps connections in sync with an ssh config, an Ansible inventory, a Tailscale tailnet, AWS EC2 or GCP Compute (through each tool's own CLI, never a shell). Hosts are matched on their id inside the source, so IP changes update the same connection and keep its history; hosts that disappear are marked stale and only deleted with `--prune`; `--dry-run` previews a sync. `bssh list` and `bssh connect` flag stale hosts, and the desktop Settings gain an "Inventory sources" panel.

### Changed
- Database schema v7 (applied automatically): `sessions` gains `recording_path` and launch-context columns, a `session_text` FTS5 index and a `sources` table are added, and `connections` gains `source_id`, `external_id` and `stale_since`.
- Bayesian search scores are now the plain product of their factors (the former `×100` scale is gone); ordering is unchanged.

## [2.7.0] - 2026-10-13

### Added
- **Multi-host `upload`**: `bssh upload` now takes a comma-separated target list (`web1,web2,db1`) or the same `--all` / `-t/--tag` selectors as `exec`, and transfers to every host in parallel (`-j/--parallel`, default 16). New `--dry-run` previews the resolved remote paths without connecting. A destination ending in `/` (or an existing remote directory) receives the file under its local basename. A shared `bayesian_ssh::services::upload` service exposes the upload to the desktop GUI.
- **Transfer progress bars**: `upload` and `download` show `indicatif` progress (per-host bars with bytes done/total, throughput and ETA) when stderr is a terminal, and a per-host line plus a summary (bytes, duration, failures) otherwise. `upload` exits non-zero when any host fails.

### Changed
- `transfer` command progress now uses human-readable sizes (KiB/MiB/GiB) and a single shared upload path across the CLI and GUI.

### Fixed
- `install.sh` installs the desktop app by default: the one-liner now installs the CLI (`bayesian-ssh` + `bssh`) and the desktop app (`bayesian-ssh-desktop`, menu entry and icon), as the README describes; `--no-gui` installs the CLI only. The old `--desktop` flag (desktop app without the CLI) is removed, the interactive menu offers CLI + desktop or CLI only, every download is verified before anything is installed, the menu entry no longer fails on systems without `/usr/share/applications`, and a missing WebKitGTK 4.1 runtime is reported.
- Recursive uploads reported the size of the current file instead of the whole tree as the progress total (the percentage jumped around and could exceed 100%); progress is now cumulative across the tree and advances per chunk.
- **Desktop Files view showed raw color codes** (`[01;34mboot[0m`) and `..` entries on hosts whose shell aliases `ls` to a colorized version (typical behind interactive bastions): the listing now bypasses aliases with `command ls --color=never` and strips any remaining ANSI escapes. Modification dates in `--time-style=long-iso` listings, previously shown as "Unknown", are parsed again.
- **History showed closed sessions as "Running"**: the desktop app reloaded history on `pty-exit`, before the session's end was written to the database, and sessions ended by quitting/crashing the app or killing a terminal were never closed. The backend now emits `history-updated` once the end is persisted, and `get_history` / `bssh history` close any open session whose process is gone (exit code left unknown rather than reported as a failure). `bssh close --cleanup` uses the same reconciliation.

## [2.6.0] - 2026-10-08

### Added
- **Desktop end-to-end tests**: a Playwright suite (`desktop/e2e`, run with `npm run e2e` or `make e2e`) boots the SvelteKit SPA against a stubbed Tauri IPC layer and covers the shell and shortcuts, hosts (list, filtering, sort, keyboard, row actions, ping, batch entry), the host modal, terminals, SFTP, tunnels, keys, audit, history, settings, modals, command palette, batch execution, snippets, toasts, onboarding, themes, accessibility (axe) plus a 2,000-host performance smoke. CI installs the chromium browser and runs it in the `test-desktop` job.
- **In-app updates**: the desktop app checks **Settings → Updates** for signed releases and installs the `.AppImage` and `bayesian-ssh-desktop` `.deb`/`.rpm` from GitHub in place (open sessions are closed and the app restarts; the artifact signature is verified against the minisign key baked into the build). The snap, `install.sh` binaries, the unified packages and source builds report how they are updated instead.
- **Snap Store package**: an amd64 + arm64 snap (`bayesian-ssh` CLI and `bayesian-ssh.gui`), published to the Snap Store from the `snap` job in releases on a `core24` base. Kerberos stays optional: tickets obtained in the app work as is, and `sudo snap connect bayesian-ssh:kerberos-tickets` reuses host file caches (`KRB5CCNAME=FILE:/tmp/krb5cc_*`).
- **Signed releases**: keyless `cosign` signing of `SHA256SUMS` (`SHA256SUMS.sigstore.json`) plus Sigstore build-provenance attestations for every release asset.
- **`install.sh` verifies the cosign signature** of `SHA256SUMS` when `cosign` is installed, in addition to the checksum check it always performs.
- **Desktop `.rpm` and updater signatures** (`.sig`) are now published in GitHub releases alongside the `.deb` and `.AppImage`.

### Removed
- **Terminal UI (`bssh tui` / `bssh ui`)**: The ratatui dashboard has been removed. Use the CLI commands or the desktop GUI (`bssh desktop`) instead. The `ratatui` dependency is dropped and `tui.log` is no longer written.
- **`packaging.yml` workflow**: removed; unified package building is folded into the release workflow's `packages` job.

### Security
- **Option injection blocked everywhere**: Host/user/bastion values starting with `-` (e.g. `-oProxyCommand=…`) or containing shell metacharacters are rejected at the database write boundary for CLI, GUI and imports; every ssh/sftp/scp argv now puts `--` before the destination, and ProxyCommand fields are shell-quoted and `%`-escaped.
- **Host-key verification**: RSA known_hosts entries never matched (signature algorithm name was compared instead of key type), so changed RSA keys were silently accepted under `accept-new`. `@revoked` keys are now refused, `@cert-authority` lines no longer cause false mismatches, and non-22 ports only match `[host]:port` entries.
- **Path traversal**: Environment names are validated (`bssh env`, `--env`, GUI, backup import) so `../..` can no longer escape the config directory or `remove_dir_all` outside it; SFTP directory downloads skip remote names that are not a single plain component.
- **Restore/backup/export**: `restore` validates the file (`PRAGMA quick_check`) and takes a VACUUM INTO safety backup before an atomic 0600 swap; backups and exports are created 0600 from the start and never clobber existing files.
- **Desktop**: OSC 52 clipboard *reads* from remote hosts are refused; renderer-supplied env names, imported backups and Kerberos principals are validated; slow ssh/sftp/kinit commands no longer block the UI thread.
- **Installer**: `install.sh` verifies release SHA256SUMS, uses a private `mktemp` directory and reads prompts from `/dev/tty`.

### Fixed
- Desktop: the Settings view and the Terminals view with open sessions had no page heading, so the view title disappeared (found by the new e2e suite).
- Desktop: select controls (`CustomSelect`) had no accessible name; screen readers announced them as unlabeled buttons.
- Desktop: edits to workspace settings (OpenSSH config path and defaults) were saved from a stale copy of the workspace object and could silently revert; they now persist the typed values.
- Removed tags reappearing after `edit --remove-tags`, and tags dropped when editing a connection found via fuzzy search or alias.
- `connect`/`add` no longer force port 22 over the stored or configured port; port 0 is rejected.
- `exec` and `ping` exit non-zero when any host fails and cap parallelism at 16 hosts; `close` refuses PIDs ≤ 1 or outside `i32`.
- Logs go to stderr, so `bssh export > file.json` produces valid JSON.
- `import` parses `~/.ssh/config` like OpenSSH (case-insensitive keywords, `=`, quotes, `Match` blocks, multi-pattern `Host`).
- Truncated SFTP reads/uploads are reported as errors instead of replacing files; `history --days` with huge values no longer panics.
- Copied SSH commands use `-J` for plain jump hosts and quote key paths.
- `--tags`, `--add-tags` and `--remove-tags` accept comma-separated lists, as the docs show.
- Desktop: out-of-order terminal output on tab switches, saved terminal font settings ignored, zoom crash, stale search/SFTP results overwriting newer ones, leaked PTY sessions after remote exit, tray menu refresh, and double-moving arrow-key selection.
- Desktop: database, file and process-spawning commands (connections, history, settings, environments, agent/Kerberos status, PTY spawn/close, tray refresh) no longer run on the UI thread; terminal input is queued to a per-session writer thread instead of blocking on the PTY.
- Desktop: terminal output is emitted once, only to the window that owns the session, instead of twice to every window; multi-byte UTF-8 characters split across PTY reads are no longer corrupted; the replay buffer is trimmed in 64 KiB steps instead of on every chunk.
- The database is created, chmod-ed and migrated once per process; later opens only reconnect.
- Desktop: History showed every session as failed and durations as `NaN` (the backend sends `[secs, nanos]`); the main window could not change its background color or un-minimize (missing capabilities).
- Desktop performance: the Hosts list is windowed (2,000 hosts: re-render ≈3.9 s → ≈0.1 s) and the grid renders progressively; the hidden Terminals panel no longer renders output or blinks cursors behind other views; `resize_pty` is sent only when the terminal grid actually changes (no more tmux/vim redraws on tab switches); terminal runtime objects are no longer deep-proxied by Svelte; startup loads run concurrently; the window-resize IPC storm and `backdrop-filter` blurs over the terminal canvas are gone; Kerberos polling backs off when unused or the window is hidden.
- Desktop: secondary text and primary buttons now meet WCAG AA contrast (4.5:1) in every theme; the e2e accessibility check enforces it.

### Changed
- **Desktop redesign**: new design system (tokens, primitives, bundled Inter/JetBrains Mono fonts — remote fonts were blocked by the CSP) and every screen rebuilt on it. The title bar hosts the command search; the sidebar has a profile switcher, grouped navigation and agent/Kerberos status; each view has a single header with one primary action. Themes are renamed Graphite, Midnight, OLED black and Slate (stored ids unchanged).
- Desktop: the Tunnels view no longer shows fake sample rules; rules are local configuration only (no tunnel is started). Snippets can be created, edited and deleted.
- Database opens with a 5 s busy timeout and refuses databases written by a newer schema; migration v4 purges orphan tags/aliases.
- CI runs `cargo fmt --check`, workspace-wide clippy `-D warnings`, all workspace tests, and `svelte-check`; third-party actions are SHA-pinned with least-privilege tokens.
- Integration tests moved to `crates/cli/tests/` (they were never compiled from the virtual-workspace root).
- **Release pipeline**: builds now run on pinned `ubuntu-24.04` / `ubuntu-24.04-arm` runners, and the unified CLI+GUI `.deb`/`.rpm` (previously built by the separate `packaging.yml` workflow) are built by the release's `packages` job so `SHA256SUMS` covers them.
- **Snap**: rebuilt from the published release assets (CLI tarball + desktop `.deb`) on a `core24` base for amd64 and arm64.
- Desktop: the sidebar Kerberos indicator and ticket-expiry notifications only appear once a connection uses Kerberos, so machines that merely have a Kerberos client installed no longer show a red "No ticket" status.

## [2.5.2] - 2026-09-06

### Fixed
- **Desktop UI responsiveness and overflow**: Enforced minimum window constraints (780x520) in Tauri configuration to prevent UI clipping on resize; added responsive window resize handler auto-collapsing the sidebar below 860px; prevented window control overlap on compact screens.
- **Search & filter split-brain state**: Unified topbar search input, sidebar tag filter, and connections view state with two-way bindings.
- **Long identifier handling**: Added full hover tooltips and truncation across connection names, hostnames, usernames, file paths, and tags; prevented grid card height ballooning with tag count limits (`+N more` chips).
- **Responsive views**: Made table columns in Connections, History, and SFTP views hide gracefully on compact viewports; eliminated rigid horizontal minimum widths (`min-w-[760px]`, `min-w-[780px]`); made SFTP path breadcrumbs wrap cleanly.
- **Audit findings command formatting**: Made remediation command snippets selectable, scrollable horizontally (`overflow-x-auto select-text`), and responsive on small window sizes.

### Changed
- **Modal & dialog architecture**: Standardized modals across ConnectionModal, DetachedSessionsModal, BatchExecModal, KeysView, and TunnelStudio with uniform header, body, and footer structure; enlarged connection edit dialog and added live tag chips preview with quick-delete buttons.
- **Design tokens & styling**: Added missing Tailwind theme tokens (`--color-surface-elevated`, `--color-surface-active`, `--color-surface-subtle`, `--color-border-strong`) and `.badge-subtle` utility class.

## [2.5.1] - 2026-09-05

### Security
- **Encrypted backups/exports rebuilt on AES-256-GCM + Argon2id**: The previous homegrown SHA-256 keystream "encryption" has been replaced with a vetted authenticated construction. New payloads use a versioned format (v2); legacy v1 backups still decrypt. Tampered ciphertext, wrong passphrases, and truncated payloads now fail loudly.
- **Kerberos helpers no longer resolve from user-writable paths**: `klist`/`kinit` are only executed from system-owned directories; a planted binary in `~/bin` or a writable `$PATH` entry can no longer harvest Kerberos passwords.
- **Path traversal defence on transfers**: Remote paths containing `..` segments are rejected, and local download targets are written via a temp file + `O_NOFOLLOW` atomic rename, so a pre-existing symlink cannot redirect the write.
- **Duplicate-name protection**: Adding/renaming a connection onto an existing name now fails with a clear error instead of silently overwriting rows (was `INSERT OR REPLACE`).

### Fixed
- **Tag search false positives**: `bssh list -t <tag>`, `bssh search tag:/@<tag>`, and `bssh exec -t <tag>` matched substrings inside the JSON tag array (e.g. `db` matched `dba`). Tags are now a normalized `connection_tags` join table with exact matching.
- **Transfer hang on slow SFTP writers**: A second progress channel added a back-pressure hop that could block uploads indefinitely; progress is now reported inline via an `on_chunk` callback.
- **Non-atomic partial downloads**: Single-file and recursive downloads previously truncated/overwrote the destination on a mid-transfer error; they now write to a temp file and rename only on success.
- **Concurrent `remove` no longer bricks `connect`**: Recency updates on connect are best-effort, so a connect racing a delete no longer fails.
- **Double write on session start**: SSH sessions were INSERTed as `Starting` then updated to `Active`; they are now recorded Active in a single INSERT.
- **`status` queries are now deterministic**: Session outcome filters use a structured `status_kind` column instead of `LIKE '%Error%'` over a JSON blob.
- **SQLite backups are consistent**: `bssh backup` uses `VACUUM INTO` instead of a raw file copy, safe against WAL-mode checkpoints mid-copy.
- **LIKE wildcard injection**: `%`/`_`/`\` in connection-name filters are escaped instead of acting as wildcards.

### Changed
- **Schema migrations tracked**: The database now uses SQLite `user_version` with ordered migrations (v1 → v2 → v3) instead of ad-hoc column checks; existing databases migrate in place.
- **Atomic config writes**: `config.json` is written via temp file + rename so a crash cannot corrupt settings.
- **Broader `klist` date parsing**: Accepts ISO-8601, `%d/%m/%Y`, long/short month-name formats and more, instead of only American `%m/%d/%Y`.
- **Stats & ranking use single queries**: `bssh stats` and Bayesian ranking batch-aggregate session data (one `GROUP BY`) instead of issuing 2×N queries; tag statistics come from one grouped query.
- **Type-safe search field selection**: Column names for search are now an enum, eliminating any string-interpolated SQL path.

### Added
- **Tamper tests for the encrypted format**: roundtrip, wrong-passphrase, flipped-ciphertext, flipped-AAD, and legacy-v1-decryption tests.
- **Path-traversal unit tests** for the transfer guard.

## [2.5.0] - 2026-08-23

### Security
- **Content Security Policy**: The desktop app previously shipped with `csp: null` (no policy). A strict CSP is now enforced (`default-src 'self'`, IPC/asset protocols only, `object-src 'none'`, `frame-ancestors 'none'`), so a renderer compromise can no longer invoke arbitrary Tauri commands or load remote content.
- **ProxyCommand injection fix**: Bastion host, bastion user, and key path are now POSIX shell-quoted before interpolation into `ssh -o ProxyCommand=…` (which runs through `sh -c`). A connection with a malicious bastion/key path could previously execute arbitrary shell commands on the local machine.
- **Connection input validation**: `add_connection`/`edit_connection` reject control characters, whitespace, quotes, shell metacharacters, and `@` in host/user/bastion fields, and control characters in key paths — preventing ssh argv/ProxyCommand breakage and injection via imported or hand-edited connection data.
- **Key generation hardening**: `generate_ssh_key` validates the key name (no paths, no traversal) and whitelists `ssh-keygen` key types.
- **Notification injection fixes**: Desktop notifications sanitize control characters, escape AppleScript string literals (macOS) and PowerShell single quotes (Windows), closing both script-injection vectors.
- **Terminal web links restricted**: Only `http`/`https` URLs from terminal output reach the system browser; `file:`, `smb:`, and other schemes are ignored.

### Fixed
- **UTF-8 panic in detached-session buffer**: `String::drain` panicked when the 512 KB replay-buffer trim cut a multi-byte character (non-ASCII output), killing the PTY reader thread and silently freezing the session. Trimming now clamps to char boundaries.
- **PTY output flooding**: The read loop emitted one IPC event per 4 KB chunk, freezing the UI during high-throughput output (`yes`, `cat bigfile`). Output is now coalesced (32 KB batches, partial reads flush early) and the frontend batches `term.write` calls per frame.
- **Dropped terminal output on pop-out/reattach**: The pop-out window registered its output listener *after* writing the replay buffer, losing output in between; reattach could lose output while the xterm instance was being created. Both races are fixed (listener-first registration; per-tab pending output queue flushed on mount).
- **WebGL context loss left a blank terminal**: The renderer now falls back to the Canvas renderer on context loss instead of going permanently blank.
- **Write-after-dispose crashes**: `term.write`/`term.input` calls are now guarded against terminals disposed concurrently.
- **Mutex poisoning crash**: All PTY session-map locks survive poisoning (`lock_sessions`) instead of `unwrap()`-panicking the whole app.
- **Resize storm**: Terminal fitting is throttled to one fit + resize IPC per animation frame, and hidden tabs are skipped.
- **Ghost tabs**: Detach/pop-out failures now clean up or keep the tab with an explicit error instead of leaving broken state; failed spawns auto-close the error tab after 8 s.
- **Listener init race**: Terminal event listeners can no longer leak or double-register during startup/teardown races.
- **Sequential ping storm**: "Ping All" now pings hosts concurrently (bounded at 16) instead of serially (N × 3 s worst case).

### Changed
- **Design system foundation**: The desktop UI now runs on a documented, token-driven design system (`tokens.css` / `base.css` / `components.css`, see `docs/design/design-system.md`): semantic color tokens (including new `panel`, `running`, `error`, `on-accent`, `overlay`), a disciplined 10–20 px type scale, radius rules, and shared component primitives (buttons, inputs, tags/badges, status dots, kbd, alerts, empty states, skeletons, toasts, modals). Shared chrome (title bars, sidebar, modals, toasts, custom select, loader, shortcut sheet, delete dialog) already consumes the primitives; raw palette colors in views were mapped to semantic tokens.
- **Focus & motion**: All interactive elements now show a visible accent focus ring on keyboard focus; status dots gained a calm pulse; the app loader was de-cluttered (no gradients/glow/bounce) and honors `prefers-reduced-motion`.
- **Terminal palette fidelity**: xterm now also reads the theme's `--text-primary`/`--text-secondary`/`--text-muted`/`--surface-input` variables (they were previously undefined, so the terminal silently fell back to fixed colors).
- **Dead styles fixed**: `bg-surface-card` (used by SFTP/tunnel/snippets panels) and `scrollbar-none` were silently no-ops; both are now defined tokens/utilities.
- **Full ANSI terminal palette**: xterm now uses a complete 16-color palette + selection color derived from the active app theme (previously the CSS variables were undefined and the terminal silently fell back to fixed colors).
- **Linux font fallbacks**: Terminal font stack now includes Ubuntu Mono / DejaVu Sans Mono / Liberation Mono so the terminal looks right on distros without JetBrains Mono.
- **Snippets "Execute in PTY" now actually executes**: The command is sent to the active terminal (with the configured confirmation gate) instead of showing a no-op toast.
- **Copy button fixed**: In the Hosts list, the copy button copies the ssh command (it was wired to Edit); the duplicate-then-edit flow no longer selects the wrong host.

## [2.4.0] - 2026-08-15

### Added
- **Optional SFTP and Tunneling**: Desktop Settings > Features can hide SFTP and tunneling UI when those workflows are unused.
- **Terminal rendering upgrades**: WebGL GPU acceleration, SIXEL/iTerm2 image rendering, Unicode 11, and scrollback export.
- **Terminal settings**: Dedicated settings section with live font preview, plus xterm web-links, in-terminal search, and OSC52 clipboard support.

### Changed
- **CLI TUI modularization**: Split search, models, modal input, overlay rendering, and SFTP task spawning into domain-scoped modules.
- **Shared backend services**: Agent, Kerberos, PTY, security audit, and subprocess SFTP now live in the CLI crate and are reused by the desktop GUI.
- **Desktop UI structure**: Settings panels, modal chrome (`ModalShell`), and connection/session/settings stores are extracted from monolithic views.

### Fixed
- **SFTP over bastion + Kerberos**: Interactive marker-based stdin/stdout path for listings and transfers.
- **Desktop shortcuts**: Keyboard shortcuts and tab navigation activate reliably across views.

## [2.3.0] - 2026-07-25

### Added
- **GUI Multi-Host Batch Execution (`Batch Exec` modal)**: Select any subset of registered hosts, optionally filter by name/tag/user, enter a remote command, and run it in parallel across all targets directly from the desktop UI. Results are displayed per-host in a tabbed output inspector with exit code, duration, stdout/stderr panels, and one-click copy.
- **Batch Exec: Dry-Run Safety Mode** (enabled by default): Preview which hosts would be targeted and what command would be sent — without executing any remote code. Production hosts are highlighted with amber `PROD` badges and a warning banner is shown when live execution targets production servers.
- **Resizable & Fullscreen Batch Exec Modal**: The Batch Exec dialog is now resizable via a drag handle in the bottom-right corner, and can be maximized to fill the entire viewport via the maximize button (⤢) in the title bar. Pressing `Escape` dismisses the dialog from keyboard.
- **SSH Agent & Environment Auto-Discovery on Desktop Launch**: When launched from an app icon (where the shell environment is not inherited), the desktop app now uses a three-strategy bootstrap:
  1. `systemctl --user show-environment` for session-level vars (`DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR`).
  2. Login-shell `env` output (picks up `.profile`/`.zprofile` exports: nvm, cargo, pyenv, etc.).
  3. Active `/proc` scan + `/tmp/ssh-*/agent.*` glob to locate a running `ssh-agent` socket that is not published to the systemd environment — and write it back to `systemctl --user set-environment` for child processes.
- **Single-Instance Enforcement**: Launching the app a second time brings the existing window to the foreground instead of opening a duplicate.
- **`get_env_status` Tauri command**: Returns `ssh_agent_available`, `ssh_auth_sock`, `kerberos_available`, and a human-readable `warnings` list. The Batch Exec modal uses this to display a **dismissible amber warning banner** when the SSH agent socket is not found at startup.

### Fixed
- **Bastion Host TTY Allocation in GUI subprocess**: Replaced `-J` (ProxyJump) with an explicit `ProxyCommand` that carries `-tt -o RequestTTY=force` on the bastion hop. This ensures the bastion security policy (`[ -t 1 ]` check) is satisfied even when the SSH subprocess is launched from a GUI process where stdin is not a terminal — resolving `"Veuillez ajouter l'option -t à votre commande SSH"` errors.
- **Multiselect unselect regression in Batch Exec**: Replaced the `$effect` length-zero guard (which re-selected all hosts on clear) with an `initialized` boolean flag — allowing users to freely unselect individual hosts or use the Clear button without triggering auto-reselection.
- **Clippy lints**: Fixed `clippy::field_reassign_with_default` in `database/search.rs` and `clippy::items_after_test_module` in `transport/subprocess_impl.rs`.
- **Svelte a11y**: Fixed three accessibility warnings in `BatchExecModal.svelte` — added `tabindex="-1"` to the dialog wrapper, keyboard handler (`Escape`) to the backdrop, and `role="separator"` + `tabindex="0"` to the resize handle.

### Changed
- `build_exec_argv` and `build_shell_argv` now use `ProxyCommand` with forced TTY for all non-Kerberos bastion connections (previously used `-J`).
- SSH agent warning banner in Batch Exec modal is **dismissible** — click ✕ to hide it for the session.

## [2.2.0] - 2026-07-25

### Added
- **SSH Key Management (`bssh key`)**: Subcommand and GUI manager (`KeysView.svelte`) to inspect, list, generate (`Ed25519` / `RSA`), and deploy SSH identity keys to remote servers.
- **Security Auditor (`bssh audit`)**: Comprehensive automated security scanner (`AuditView.svelte`) calculating system grade (`A+` to `F`), security score, and actionable remediation steps.
- **Passphrase-Encrypted Exports & Imports (`bssh export --passphrase` / `import`)**: Database backup export and restore protected with PBKDF2-HMAC-SHA256 and Encrypt-then-MAC AES-256 payload encryption.
- **Dual Binary Build & Installation**: Automatically produces and installs both `bayesian-ssh` and `bssh` binary aliases via `Cargo.toml`, `Makefile`, and `install.sh`.
- **Developer UI/UX Redesign**: High-density Zed/Warp-inspired layout, customizable themes, keyboard shortcuts overlay (`Cmd/Ctrl+/` or `F1`), and dynamic About dialog (`?`).

## [2.1.2] - 2026-07-15

### Added
- **Kerberos client detection**: Desktop app reads `krb5.conf` to detect configured realms, infer default principals, and resolve credential cache paths even when no ticket is present.
- **Branded app icon sync**: Tray, title bar, and favicon now use the custom Bayesian SSH icon consistently.

### Fixed
- **Kerberos Heimdal compatibility**: Fixed false "no ticket" detection when valid tickets use `Credentials cache:` output from Heimdal klist.
- **Modal accessibility**: Resolved Svelte a11y warnings in Kerberos, Detached Sessions, and Onboarding modals; replaced deprecated `<svelte:component>` in Sidebar.
- **Tray icon embedding**: Use dedicated 32×32 compile-time icon asset for reliable Linux system tray display.

## [2.1.1] - 2026-07-14

### Added
- **System Tray Support**: Desktop app minimizes to the system tray instead of quitting on close; tray menu provides Open and Quit actions.
- **Graceful Quit Flow**: Dedicated quit button and confirmation dialog when active terminal sessions are open.
- **Shared Terminal Utilities**: Extracted xterm I/O, clipboard key handling, and Linux IME composition guard into reusable helpers.

### Fixed
- **PTY Terminal Rendering**: Set `TERM=xterm-256color` for spawned PTY sessions so vim, nano, and htop render correctly.
- **PTY Resize**: Implemented `resize_pty` to propagate terminal dimensions to the backend PTY master.
- **Terminal Focus Handling**: Global keyboard shortcuts no longer steal keys when the xterm terminal has focus; active tab auto-focuses on switch.

## [2.1.0] - 2026-07-13

### Added
- **Core Modularization and Refactoring**: Comprehensive codebase-wide refactoring of the CLI parser, TUI state management, and TUI keyboard input dispatcher. Splits monolithic modules into clear, domain-scoped files (`sftp.rs`, `tunnels.rs`, `tabs.rs`, `modals.rs`).
- **Tauri Backend Commands Modularization**: Restructured the monolithic `commands.rs` into a dedicated domain-scoped `commands/` directory resolving connections, PTY terminal spawning, settings, env, ssh-agent, native file dialogues, and configuration imports.
- **Svelte 5 App State custom store**: Extracted reactive UI states, properties, and async Tauri IPC invocations from the presentation page component (`+page.svelte`) into a custom store (`appState.svelte.ts`).
- **Terminal UI/UX Improvements**: Dynamic computed-style terminal themes matching Zinc/OLED/Slate/Cyberpunk backgrounds, auto-retheming on settings update using MutationObservers, keyboard and mouse-wheel font size zoom shortcuts (`Ctrl` + `+` / `-` / `0`), extra viewport padding, custom scrollbars, and active tab glows.
- **Detached GUI Subcommand**: Added `bssh desktop` (and `bssh gui`) command to spawn the Tauri desktop client detached in the background and release prompt control instantly.

### Fixed
- **Terminal Clipboard Handling**: Custom event handlers intercepting copy/paste shortcuts to resolve character scrambling, duplicate pasting, and SIGINT conflicts when copying active selections.

## [2.0.0] - 2026-07-13

### Added
- **Multi-host Split View and Session Management**: Connect to multiple hosts concurrently without closing current terminal sessions. Features a sidebar for quickly searching and spawning terminal sessions in tabs.
- **Popout Terminals & Detached Session Management**: 
  - Move active terminal sessions into standalone windows with full drag-and-drop / tab reattachment support.
  - Custom `DetachedSessionsModal` lists all background/popped-out terminal processes with close, reattach, and kill actions.
- **Kerberos Ticket Management**:
  - Implemented real-time ticket checks, acquisition, and renewal scripts (`kerberos.rs`).
  - Added warning thresholds on ticket expiry and a dedicated interactive `KerberosModal` for quick credential refreshes.
- **App Onboarding Process**: Guided start workflow using an `OnboardingModal` setting up default users, workspace profiles, paths, and themes on first run.
- **Session Logging**: Capture and audit stdout/stderr terminal session logs securely in sqlite history database.
- **SSH Agent & Configuration Defaults**:
  - Automatically detect and pre-fill the custom SSH agent socket from the live `SSH_AUTH_SOCK` environment variable.
  - Option to set a default identity file (SSH private key) globally in Settings.
- **Premium Custom Modals**: Beautiful dialog overlays replacing ugly browser native `confirm()` prompts for connection or profile deletions. Features high-fidelity pulsing warning animations and full dark mode compatibility.
- **Frictionless Connection Cloning**:
  - Fixed arguments parsing issue with `add_connection` on duplicate.
  - Automatically highlights newly duplicated connections using a brief cyan flash animation.
  - Immediately opens the Connection edit drawer upon duplication to prompt for value updates.
- **Aesthetics & Accessibility**: Enhanced sidebar toggle navigation, custom titlebar controls, responsive grid/list styling, and refactored overall project component modularity.

### Fixed
- **PTY Session Isolation**: Kept master PTY descriptor alive in `PtySession` state to prevent closing one tab from triggering EOF and closing all active SSH connections.
- **Manual Close Race**: Suppressed duplicate exit signals when manually closing terminal windows or PTY processes via `close_pty`.

## [1.6.0] - 2026-07-12

### Added
- **Tauri Desktop Application**: A beautiful, performance-oriented standalone desktop GUI built using SvelteKit, TypeScript, and Rust. Features:
  - Vercel/Linear-inspired sleek dark mode layout with Grid and List views.
  - Collapsible drawer sidebar with tags and profiles selection.
  - Interactive tabbed inline terminals powered by Xterm.js and a backend PTY process broker.
  - Connection logs audit table and system metrics monitoring.
  - Global keyboard shortcuts and search bar navigation.
  - Agnostic build and installation system integrated via Makefile and install.sh scripts.
- **Refactored core shared library**: Modularized `bayesian-ssh` into a reusable Rust library target.
- **`doctor` command**: Diagnose the active environment, configuration, SQLite database, SSH client, SSH config, ssh-agent socket, and Kerberos helper tools from the CLI.

### Changed
- **Actionable CLI errors**: Command failures now print a stable `Error:` line and targeted `Suggestion:` hints for common recovery paths.

## [1.5.0] - 2026-04-18

### Added
- **Native russh SSH transport**: Pure-Rust SSH transport layer (`SshTransport` trait) with `russh` backend, known-hosts verification, and multi-method authentication — replaces subprocess-based SSH for supported operations
- **SFTP via russh-sftp**: Full SFTP session implementation (`RusshSftpSession`) built on the native transport for file operations without shelling out
- **`exec`, `upload`, `download` commands**: New CLI commands backed by `TransferService` for remote command execution and file transfers
- **Recursive upload and download**: SFTP upload and download now support entire directory trees recursively
- **Local port-forward tunnel**: `bssh forward -L` establishes SSH local port-forwarding tunnels
- **SOCKS5 dynamic proxy**: `bssh proxy -D` creates a SOCKS5 dynamic forwarding proxy through the SSH connection
- **TUI SFTP file browser**: New Files tab for browsing remote file systems, uploading, deleting, creating directories, and renaming files interactively
- **TUI Tunnels tab**: Start, list, and stop port-forward tunnels directly from the TUI

### Changed
- **Transport architecture refactored**: Extracted `SshTransport` trait with `SubprocessTransport` and `RusshTransport` implementations behind a dispatcher for flexible backend selection

### Fixed
- **CLI argument short flags**: Corrected conflicting short flags for SSH commands

---

## [1.4.1] - 2026-03-05

### Added
- **TUI tab-based navigation**: Three tabs — Connections (`1`), History (`2`), Config (`3`) — switchable with number keys or `Tab`/`Shift+Tab`
- **Add new connection form**: Press `a` in the Connections tab to create a connection directly from the TUI with a 9-field overlay (Name, Host, User, Port, Bastion, Bastion User, Key Path, Kerberos, Tags) and validation
- **Session history view**: History tab with sortable columns (Date, Name, Duration, Status), connection name filter (`/`), failed-only toggle (`f`), and reconnect on `Enter`
- **Environment management**: Config tab listing all environments with the active one highlighted; switch (`Enter`), create (`a`), or delete (`d`) environments without leaving the TUI
- **Connection grouping by tag**: Toggle grouped view with `f` — connections are organized under collapsible tag headers
- **Quick-connect bar**: Press `:` and type `[user@]host[:port]` to connect to an ad-hoc host without saving it
- **Multi-select and batch operations**: `Space` to toggle selection, `Ctrl+A` to select all, `x` to batch-delete selected connections with a confirmation dialog
- **SSH command preview**: Press `p` to see the full SSH command that would be executed, broken down by component (host, port, user, bastion, kerberos flags, key path)
- **Async TCP ping with status indicators**: Press `P` to ping the selected connection in the background; results appear as colored indicators — green `●` with round-trip time for reachable, red `●` for unreachable, yellow `◌` while checking
- **Shared ping service** (`services/ping.rs`): Lightweight TCP-level reachability check using `tokio::net::TcpStream` with timeout — no external process spawning; pings bastion host on port 22 for bastion connections

### Changed
- **TUI modular architecture**: Split monolithic `tui/app.rs` (721 lines) and `tui/ui.rs` (572 lines) into focused modules:
  - `models.rs` — enums and small types (`Tab`, `AppMode`, `EditState`, `PingStatus`, etc.)
  - `state.rs` — `App` struct and state management with `tokio::sync::mpsc` ping channel
  - `input.rs` — keyboard handlers dispatched per tab and mode
  - `event_loop.rs` — terminal setup/teardown and main loop with async ping result draining
  - `ui/mod.rs` — draw dispatcher routing to tab views and overlays
  - `ui/header.rs`, `ui/list.rs`, `ui/detail.rs`, `ui/status.rs`, `ui/overlays.rs`, `ui/history.rs`, `ui/config.rs`, `ui/helpers.rs`
- **Edit overlay extended**: Now supports 9 fields (added Key Path); `EditState` includes `is_new` flag and `validate()` for required-field checks
- **Ping indicators use distinct colors**: Reachable (green), unreachable (red), checking (yellow) — previously all rendered identically

### Fixed
- **Unreachable key binding patterns**: `Ctrl+A` select-all now correctly takes precedence over plain `a` add-connection; removed dead `g` grouping arm that was shadowed by go-to-top

---

## [1.4.0] - 2026-03-05

### Added
- **New commands**: `bssh backup`, `bssh restore`, `bssh duplicate`, `bssh env`, `bssh export`, `bssh groups`, `bssh ping` — expand the CLI with backup/restore, connection cloning, environment management, export, grouping, and latency checks
- **Multi-environment configuration**: Manage separate configs per environment with the `--env` flag; environment name shown in TUI header and logs
- **TUI detail pane**: Side panel (toggled with `Enter`/`d`) displaying all connection fields, full SSH command preview, and contextual hints
- **TUI inline editing**: Edit any connection directly from the TUI with `e` — 8-field overlay with cursor navigation, written back to the database on save
- **TUI sorting**: Cycle sort field with `s` (Name → Host → Last Used → Created) and toggle direction with `S`; indicator shown in header
- **TUI compact view**: Toggle single-line vs two-line row display with `v`
- **Optimized release profile**: `opt-level=3`, thin LTO, single codegen unit, stripped symbols, `panic=abort`

### Changed
- **Database module split**: `database/` refactored into separate submodules (`connection`, `alias`, `session`, `search`) for better organisation
- **Core error handling**: Internal refactoring of error types and propagation across modules
- **TUI visual refresh**: Alternating row backgrounds, `[B]`/`[K]` bastion/Kerberos badges, mode-coloured status bar badge, improved help overlay (50-col popup)

### Fixed
- **TUI log corruption**: Tracing output is now routed to `~/.local/share/bayesian-ssh/tui.log` when the TUI is active, preventing log lines from corrupting the alternate-screen display

### Removed
- **SCP command**: Removed `bssh scp` and the associated config fields `bastion_scp_mode` and `bastion_scp_wrapper`

---

## [1.3.2] - 2025-12-31

### Fixed
- **Log level configuration ignored**: The `log_level` setting in config file was not being applied because logging was initialized before loading the configuration. Now the config is loaded first and the tracing subscriber respects the configured log level (`trace`, `debug`, `info`, `warn`, `error`, `off`/`none`).

## [1.3.1] - 2025-12-30

### Added
- **Bayesian-ranked search**: Smart connection ranking combining:
  - Prior probability (usage frequency with Laplace smoothing)
  - Likelihood (match quality: exact, prefix, word-boundary, contains)
  - Recency (exponential decay based on last use)
  - Success rate (connections that work get boosted)- **Configurable search mode** (`bssh config --search-mode bayesian|fuzzy`)
  - `bayesian`: Smart ranking based on usage patterns (default)
  - `fuzzy`: Simple pattern matching
- **Assets**: SVG icons, banner, architecture and workflow diagrams

### Changed
- Default search mode is now "bayesian" for smarter results

## [1.3.0] - 2025-12-30

### Added- **Interactive TUI mode** (`bssh tui`): Full-screen terminal interface with ratatui
  - Browse, search, and connect to servers
  - Keyboard navigation (vim-style j/k, arrows, PgUp/PgDn)
  - Tag filtering, help overlay, confirmation dialogs
- **Session history command** (`bssh history`): View connection history with statistics
  - Success/failure rates, average duration
  - Filter by connection, days, failed-only
- **Connection aliases** (`bssh alias`): Create shortcuts for connections
  - `bssh alias add db prod-database` → `bssh connect db`
  - Aliases work transparently with connect command
- **Close/kill sessions** (`bssh close`): Manage active SSH sessions
  - List active sessions with PID and stale detection
  - Close specific sessions or all at once
  - `--cleanup` to remove stale sessions (PIDs no longer running)
- **Configurable search mode** (`bssh config --search-mode bayesian|fuzzy`)
  - `bayesian`: Smart ranking based on usage patterns (default)
  - `fuzzy`: Simple pattern matching

### Changed
- Connect command now checks aliases before fuzzy search
- Session tracking improved with accurate active/stale detection
- Default search mode is now "bayesian" for smarter results

### Dependencies
- Added `ratatui` and `crossterm` for TUI
- Enabled `signal` feature in `nix` for process management

## [1.2.0] - 2025-12-22

### Added
- **`--force` flag for remove command**: Skip confirmation prompt with `-f` or `--force`
- **`--clear-bastion` flag for config command**: Clear default bastion settings
- **Shared CLI utilities module**: New `src/cli/utils.rs` for consistent UX across commands
- **Working "search again" feature**: The 's' option in interactive selection now performs actual recursive search
- **Contextual help messages**: Suggestions like "Use 'bssh list' to see all connections" when no matches found

### Changed
- **Single-match auto-connect**: Connect and show commands now auto-select when only one fuzzy match is found (improved UX)
- **Default yes for non-destructive operations**: Confirmation prompts now default to Yes `[Y/n]` for show/connect
- **Simplified remove confirmation**: Changed from typing full connection name to simple y/n prompt (use `--force` to skip)

### Fixed
- **Config update bug**: Fixed double-wrapping of `Option<Option<String>>` for bastion settings that prevented clearing values
- **DateTime parsing panic**: Graceful handling of malformed dates in database instead of crashing
- **Home directory panic**: Better error message when `$HOME` is not set during SSH config import

### Technical
- **Major code deduplication**: Extracted ~300 lines of duplicated code from connect.rs, edit.rs, remove.rs, show.rs into shared utilities
- **Reduced file sizes**: connect.rs (257→65 lines), edit.rs (360→70 lines), remove.rs (235→70 lines), show.rs (246→35 lines)

## [1.1.1] - 2025-08-29

### Fixed
- **Configuration defaults**: Changed default user from hardcoded "admin" to current system user
- **Kerberos default**: Disabled Kerberos by default (changed from `true` to `false`)
- **Documentation**: Updated all examples to reflect new sensible defaults

### Changed
- **Default configuration**: Application now uses current Linux username instead of "admin"
- **Kerberos behavior**: Kerberos authentication is now opt-in rather than default
- **Documentation examples**: Updated configuration commands and JSON examples across all docs

### Technical
- **Dependencies**: Added `whoami` crate for system user detection
- **Configuration**: Updated `AppConfig::default()` implementation
- **Documentation**: Updated README.md, docs/README.md, and docs/advanced-usage.md

## [1.1.0] - 2025-08-28

### Added
- **Intelligent fuzzy search across all commands** - Find connections by partial names, tags, or patterns
  - Enhanced `connect` command with fuzzy search and interactive selection
  - Enhanced `edit` command with fuzzy search for connection management
  - Enhanced `show` command with fuzzy search for connection details
  - Enhanced `remove` command with fuzzy search and extra confirmation

### Fuzzy Search Features
- **Smart pattern matching**: Handles hyphens, underscores, and separators (`webprod` → `web-prod-server`)
- **Tag-based search**: Search within connection tags
- **Recent connections fallback**: Shows recently used connections when no matches found
- **Interactive selection**: Numbered menus for multiple matches with user-friendly prompts
- **Relevance ranking**: Prioritizes recently used and exact matches

### Enhanced Safety
- **Extra confirmation for destructive operations**: `remove` command requires typing full connection name
- **Graceful error handling**: Clear messages and helpful suggestions
- **Backwards compatibility**: All existing functionality preserved

### Documentation
- Updated README with fuzzy search examples across all commands
- Enhanced user guide with practical usage scenarios
- Improved feature descriptions and examples

### Technical Improvements
- Enhanced database layer with fuzzy search algorithms
- Improved error handling and user feedback
- Better code organization and maintainability

## [1.0.0] - 2024-08-23

### Added
- Initial release of Bayesian SSH
- Basic SSH connection management
- Kerberos authentication support
- Bastion host routing
- Tag-based organization
- SQLite database persistence
- Connection history and statistics

### Core Features
- One-click connections to servers
- Automatic Kerberos ticket management
- Smart bastion host routing
- Tag-based organization for easy management
- Complete connection history with statistics
- SQLite database for persistence

---

## Types of changes
- `Added` for new features
- `Changed` for changes in existing functionality
- `Fixed` for any bug fixes
- `Removed` for now removed features
- `Security` in case of vulnerabilities
