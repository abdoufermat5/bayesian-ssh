# Bayesian SSH v3 — Native GPU Workstation Guide (`bayesian-ssh-gpui`)

Bayesian SSH v3 replaces the fixed-sidebar desktop shell with a native GPU-accelerated **Spatial Canvas** built on **`gpui 0.3.0`** and **`alacritty_terminal 0.26.0`**. UI rendering and state live in two focused workspace crates:

| Crate | Path | Responsibility |
| --- | --- | --- |
| `bssh-gui-core` | `crates/gui-core` | Framework-agnostic core engine (`AppCore`, terminal session manager, themes, topology graph, broadcast controller, Pair Ops E2E framing, OSC parser, Extended Bayesian engine) |
| `bayesian-ssh-gpui` | `crates/gui-gpui` | Native GPUI window shell, Spatial Canvas views, floating chrome, keybindings, and platform integration (`gpui_platform`) |

Both crates ship in lockstep with `bayesian-ssh` (`3.0.0`) under the MIT license.

---

## 1. Spatial Canvas Philosophy

The workstation removes persistent sidebars so the terminal and topology stage occupy the full viewport (`1440×900` default, `1080×680` minimum, transparent titlebar with optional compositor blur and subtle sage-teal/steel ambient wash).

### Top 3-Island Bar (`crates/gui-gpui/src/components/top_bar.rs`)

1. **Left — `BrandIsland`**: Geometric Bayesian-Wave + SSH Chevron mark, `bssh` wordmark, and active environment pill (clicking returns to `Canvas` and closes active overlays).
2. **Center — `SessionSpotlightIsland`**: Clickable `^K` Spotlight trigger plus active session tabs displaying cryptographic `PQ` / `CL` negotiation badges.
3. **Right — `TelemetryPqcIsland`**: Active theme indicator, fleet PQC readiness percentage pill, Pair Ops status pill, Tunnels & Snippets drawer triggers, and Settings gear trigger.

### Customizable Floating Dock (`crates/gui-gpui/src/components/dock.rs`)

- **Hover-to-Expand with Pin Toggle**: By default the dock stays compact and expands smoothly on hover (`dock_always_expanded = false`); click the inline pin button (or toggle it in **Settings → Workspace & Deck**) to keep it permanently expanded.
- **Modular Presets & Reordering**: Choose from 3 presets (`MinimalSsh`, `Operator` default, `FullEnterprise`) or independently enable/disable 12 components and pin/reorder items in the dock (`Canvas`, `Fleet`, `Files`, `Tunnels`, `Snippets`, `Pair Ops`, `AI Jail`, `Trust`, `Replay`, `Scheduler`, `Focus`, `Settings`).
- **Focus Mode (`WorkspaceMode::Focus`)**: Collapses into a minimal **Focus Pill** showing active session title, `PQ`/`CL` badge, and pane count. Clicking **Expand Dock** returns to the Spatial Canvas.

---

## 2. Themes & WCAG 2.2 AA Contrast

Five desaturated themes are defined in `bssh_gui_core::theme::ThemeId` (zero neon violet/pink accents):

| `ThemeId` | Display Label | Polarity | `bg_base` | `bg_surface` | `text_primary` | `cta_bg` / `cta_fg` | `accent_sage` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `AetherNight` *(default)* | **Aether Night** | Dark | `#090B0F` | `#11151C` | `#ECEFF4` | `#E8ECF1` / `#0B0D11` | `#67A89E` |
| `TactileCarbon` | **Tactile Carbon** | Dark | `#0C0D10` | `#15171C` | `#ECEEF2` | `#E5E7EB` / `#0C0D10` | `#6BA396` |
| `AtelierPorcelain` | **Atelier Porcelain** | Light | `#F4F5F7` | `#FFFFFF` | `#14181F` | `#14181F` / `#F8FAFC` | `#2B6E65` |
| `ObsidianMono` | **Obsidian Mono** | Dark | `#000000` | `#0B0C0E` | `#F2F4F8` | `#F2F4F8` / `#050608` | `#7EA39D` |
| `NordicBrass` | **Nordic Brass** | Dark | `#101215` | `#181B20` | `#EEEBE4` | `#BFA06A` / `#111316` | `#6D9C94` |

`RgbaColor::contrast_ratio` implements exact WCAG 2.2 sRGB linearization and relative luminance. Unit tests (`all_themes_meet_wcag_aa_contrast`) enforce:

- **≥ 4.5:1** contrast for `text_primary / bg_base`, `text_primary / bg_surface`, `text_secondary / bg_surface`, and `cta_fg / cta_bg`.
- **≥ 3.0:1** contrast for `text_muted / bg_surface`.

Visual effects (`window_blur`, `aurora_opacity`, `reduced_motion`, `font_size_px`, `line_height`) are configured via `GpuEffectsConfig`. When `reduced_motion` is enabled, ambient aurora opacity is halved.

---

## 3. Keyboard Shortcuts

All global shortcuts are registered in `bind_workspace_keys` (`crates/gui-gpui/src/app/keymap.rs`) under the `BsshWorkspace` key context:

| Shortcut | Action | Behavior |
| --- | --- | --- |
| `cmd-k` / `ctrl-shift-p` | `ToggleSpotlight` | Toggle the floating Spotlight command/host overlay |
| `cmd-shift-i` / `ctrl-shift-i` | `ToggleAiAssistant` | Toggle the in-session AI assistant quick palette |
| `escape` | `CloseOverlay` | Close active overlay and dismiss status toast |
| `ctrl-1` | `ModeFocus` | Switch to **Focus** (multi-split GPU terminal & collapsed dock) |
| `ctrl-2` | `ModeCanvas` | Switch to **Canvas** (Mission Control topology & Bayesian Radar) |
| `ctrl-3` | `ModeFleet` | Switch to **Fleet** (multi-source inventory & Batch Exec) |
| `ctrl-4` | `ModeFiles` | Switch to **Files** (SFTP browser & transfer queue) |
| `ctrl-5` | `ModeTrust` | Switch to **Trust** (PQC posture, keys/agent/Kerberos, audit, Teams vault) |
| `ctrl-6` | `ModeAiJail` | Switch to **AI Jail** (live gate, MCP clients, signed audit) |
| `ctrl-7` | `ModeReplay` | Switch to **Replay** (signed asciicast player, connection history & runbooks) |
| `ctrl-8` | `ModeScheduler` | Switch to **Scheduler** (unattended cron/preset jobs, templates & target logs) |
| `ctrl-,` | `ModeSettings` | Switch to **Settings** (workspace/deck, themes, terminal, vault, backups, AI/LLM) |
| `cmd-f` / `ctrl-shift-f` | `FindInTerminal` | Open inline scrollback search inside the active terminal pane |

---

## 4. Core Workstation Features

### Multi-Split Terminal Focus (`views/terminal_focus.rs`)
Supports **1, 2, or 3** side-by-side GPU terminal panes backed by `alacritty_terminal`. Each pane exposes its `PQ`/`CL` badge, progress bar (from OSC 9;4), OSC 133 command status, 1-click error diagnosis, and popout detach action.

### Smart Broadcast (`bssh_gui_core::broadcast`)
Broadcast keystrokes to multiple panes with production safety rails:

- **Production lock by default**: Targets marked `is_prod = true` start locked (`locked = true`) and are excluded from `dispatchable_targets()`.
- **Explicit unlock guardrail**: `BroadcastController::unlock_prod` accepts only the exact confirmation phrase `"UNLOCK PROD"` (case-insensitive, trimmed). Locking again re-locks every `prod` target immediately.
- **Divergence diffing**: Per-target stdout is buffered up to **32 KiB**. `compute_diff()` uses the **`similar`** crate (`TextDiff`) to compute line-level unified diffs against the first active (unlocked) baseline target and surfaces a live divergence alert banner in Terminal Focus.

### Editable Topology Canvas (`bssh_gui_core::topology`, `views/mission_control.rs`)
Mission Control renders an interactive graph linking your workstation to bastions, SSH hosts, hypervisors, containers, and cloud relays:

- **Node badges (`NodeKind`)**: `LOCAL`, `JUMP`, `SSH`, `PVE`, `LXC`, `PVM`, `ESXI`, `VMW`, `K8S`, `POD`, `DOCK`, `SSM`.
- **Edge kinds (`EdgeKind`)**: `Jump`, `-L Tunnel`, `-R Tunnel`, `SOCKS5`, `Console`, `Exec`, `Zero-IP`.
- Supports node selection, click-to-connect launching, and wire-route mode (`wire_route_mode`) to draw or inspect routes across heterogeneous URI schemes (`ssh://`, `pve://`, `vsphere://`, `k8s://`, `docker://`, `ssm://`).

### Extended Bayesian Radar (`bssh_gui_core::bayesian`)
`ExtendedBayesianEngine` models session habits across **6 × 4-hour UTC time buckets** and ranks predictions with confidence scores. Each `PredictedAction` surfaces:

- Target host name & URI
- Predicted port forward / tunnel (e.g., `5432:127.0.0.1:5432`, `1080 (SOCKS5)`)
- Predicted working directory (`cwd`)
- Predicted first command snippet
- Human-readable rationale + 1-click Alabaster Launch CTA

### Pair Ops E2E (`bssh_gui_core::pair_ops`)
Host-side collaborative terminal sharing encrypted with a **zeroized 256-bit `AES-256-GCM` session key** (domain tag `bssh-pqc/v2/pair-ops\0`):

- **Read-only by default**: Every peer joins as `PeerRole::ReadOnly`.
- **Time-bounded write grants**: `grant_input(device_id, duration)` elevates a peer to `PeerRole::CoPilot { expires_at }`.
- **Instant revocation**: `revoke_all_input()` (wired to the red **Revoke Input** button) resets every `CoPilot` back to `ReadOnly` immediately.
- **Session audit**: Room events are logged in a bounded 200-entry ring (`MAX_AUDIT_EVENTS`).

### 1-Click OSC 133 Error Diagnosis (`bssh_gui_core::osc`)
`OscTracker` parses terminal byte streams for:

- **OSC 7**: Working directory changes (`CwdChanged`)
- **OSC 9;4**: Native progress state (`Hidden`, `Normal`, `Error`, `Indeterminate`, `Paused`)
- **OSC 133**: Semantic shell markers (`A` prompt, `B` command start, `C` executed, `D;<code>` finished) storing up to 256 `CommandBlock` entries with an 8 KiB `output_tail`
- **Graphics protocols**: Kitty Graphics (`ESC _ G`) and Sixel (`ESC P q`) detection

Failed command blocks expose a 1-click diagnosis trigger backed by the redacted AI synthesis engine (see [V3_PQC_AND_INFRA.md](./V3_PQC_AND_INFRA.md)).

### Signed Replay → Markdown Runbook (`views/replay/`)
Browse recorded sessions with a timeline scrubber, clickable command markers, and PQC signature verification status badge (`status_ok` for hybrid-signed recordings). The **Export Runbook (MD)** action converts the recording into a structured Markdown runbook.

### Scheduled Jobs & Unattended Automation (`views/scheduler/`)
Manage unattended fleet automation (`Ctrl+8`) backed by SQLite, an in-app background runner, and optional `systemd --user` / `launchd` OS timers (`Install OS Timer`):

- **One-click Starter Templates**: Launch pre-configured drafts for *Nightly PQC Audit*, *Daily Vault Backup*, *Hourly Disk & Uptime*, and *Tunnel Watchdog*.
- **Interactive Target Pickers**: Select Fleet hosts, tags, or groups directly from workspace inventory with production safety guards (`Allow production hosts`, `Allow destructive commands`).
- **Mode-Aware Scheduling & Live Preview**: Choose *Quick Preset*, *Cron Expression*, or *One-Time* schedules with instant next-5-runs preview, collapsible timeout/retry policies, desktop notifications, and vault-stored webhooks (with masked bearer tokens).
- **Split Run History & AI Diagnosis**: Inspect execution timelines, auto-loaded per-target stdout/stderr logs with copy buttons, and redacted AI root-cause diagnosis.

---

## 5. Build & Runtime Prerequisites

`bayesian-ssh-gpui` depends on `gpui_platform = "0.3.0"` with `wayland` and `x11` features enabled on Linux.

### Linux (Wayland / X11 / Vulkan)

Install the windowing, keyboard, and font development libraries:

```bash
# Debian / Ubuntu
sudo apt-get install -y libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev
```

Ensure a working Vulkan driver is available (`mesa-vulkan-drivers` or vendor driver). When running on systems where fontconfig is loaded dynamically at runtime, set:

```bash
RUST_FONTCONFIG_DLOPEN=1 cargo run --release -p bayesian-ssh-gpui
```

### macOS (Metal)

Requires Xcode Command Line Tools (`xcode-select --install`). GPUI renders natively via Metal with no extra system libraries.

```bash
cargo run --release -p bayesian-ssh-gpui
```

### Windows (DirectX 12)

Requires the MSVC Build Tools (`x86_64-pc-windows-msvc` target) and a DX12-capable GPU/driver.

```powershell
cargo run --release -p bayesian-ssh-gpui
```

### Workspace Build Command

```bash
cargo build --release -p bayesian-ssh-gpui
```

Use `RUST_LOG=info,bayesian_ssh_gpui=debug` (the default filter in `main.rs`) to inspect startup, window creation, and GPUI diagnostics.
