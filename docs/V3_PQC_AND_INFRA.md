# Bayesian SSH v3 — Post-Quantum Cryptography & Universal Infrastructure

This document describes the public open-source architecture, wire contracts, URI schemes, and service modules for Bayesian SSH v3 cryptography, hypervisor/container/cloud transports, resilient session multiplexing, and redacted AI synthesis.

> **v3 CLI & Service Coverage (`3.0.0-alpha.1`):** All cryptographic, transport, multiplexer, and synthesis engines documented below are implemented in `crates/cli/src/services/`, `crates/teams-proto/`, and `crates/bssh-mux/`, and wired into the CLI via `bssh audit --pqc`, `bssh diagnose`, `bssh replay --runbook`, `bssh mux`, and `bssh desktop --gpui/--legacy`.

---

## 1. Post-Quantum Cryptography (PQC)

### 1.1 SSH Transport KEX (`crates/cli/src/services/pqc/ssh_kex.rs`, `audit.rs`)

Bayesian SSH classifies and enforces hybrid post-quantum SSH key exchange algorithms:

- **Default preference list (`PREFERRED_OPENSSH_KEX`)**:
  `mlkem768x25519-sha256`, `sntrup761x25519-sha512@openssh.com`, `sntrup761x25519-sha512`, `mlkem768nistp256-sha256`, followed by classical `curve25519-sha256` and `curve25519-sha256@libssh.org` fallbacks.
- **Strict PQ-only list (`REQUIRE_PQ_OPENSSH_KEX`)**:
  `mlkem768x25519-sha256`, `sntrup761x25519-sha512@openssh.com`, `sntrup761x25519-sha512`, `mlkem768nistp256-sha256`, `mlkem1024nistp384-sha384`.

Negotiation policy is controlled by `PqcPolicy`:

| Variant | CLI / Config Value | Behavior |
| --- | --- | --- |
| `PqcPolicy::Prefer` *(default)* | `prefer` | Offers hybrid PQ KEX first; silently falls back to classical if unsupported |
| `PqcPolicy::Require` | `require` | Sends only `REQUIRE_PQ_OPENSSH_KEX`; fails closed on classical-only or unknown peers |
| `PqcPolicy::WarnClassical` | `warn-classical` | Offers hybrid PQ KEX first; emits a harvest-now-decrypt-later warning on classical fallback |

`audit.rs` provides unauthenticated `SSH_MSG_KEXINIT` (RFC 4253 §7.1, message type `20`) fleet scanning via `probe_host_kex` and `summarize_fleet`, returning a `FleetPqcReport` containing `total_hosts`, `pq_count`, `classical_count`, `unreachable_count`, `readiness_percent`, and `remediation_queue`. Exposed via `bssh audit --pqc [--timeout <secs>] [--json]`.

### 1.2 Pure-Rust Hybrid Vault & Teams v2 (`bssh-teams-proto`, `services/pqc/{envelope,signature}.rs`)

Wire contracts and domain-separation tags live in `crates/teams-proto/src/pqc.rs` (zero crypto dependencies) so clients and servers never drift. Every domain tag is NUL-terminated:

- `bssh-pqc/v2/wrap\0` — hybrid key wrapping
- `bssh-pqc/v2/audit\0` — hybrid audit signatures
- `bssh-pqc/v2/pair-ops\0` — Pair Ops E2E session framing

#### Hybrid Envelope v2 (`ML-KEM-768 + X25519`, Suite `0x01`)

Binary wire layout (`HYBRID_WRAP_VERSION = 0x02`):

```text
[version: 0x02][suite: 0x01][x25519_eph_pk: 32][mlkem768_ct: 1088][nonce: 12][aes256gcm_ct: ..]
```

- FIPS 203 ML-KEM-768 encapsulation key: **1184 bytes**; ciphertext: **1088 bytes**.
- Key derivation via `HKDF-SHA256`:
  - `salt = x25519_eph_pk || recipient_x25519_pk`
  - `ikm  = ss_mlkem768 || ss_x25519`
  - `info = "bssh-pqc-v2-wrap" || team_id || epoch_le64`
- Backward compatibility: `unwrap_key_compat` detects leading version byte `0x01` (`[version: 0x01][x25519_eph_pk: 32][nonce: 12][aes256gcm_ct: ..]`) and unwraps legacy classical X25519 envelopes, while all new wraps emit v2.
- All recipient private keys (`StaticSecret`, `DecapsulationKey<MlKem768>`) are zeroized on drop.

#### Hybrid Signatures & Audit Chain (`ML-DSA-65 + Ed25519`, Suite `0x02`)

- Ed25519 verifying key: **32 bytes**; signature: **64 bytes**.
- FIPS 204 ML-DSA-65 verifying key: **1952 bytes**; signature: **3309 bytes**.
- **Fail-closed dual verification**: `HybridVerifyingKey::verify` requires **both** `ed_vk.verify_strict(...)` and `ml_vk.verify(...)` to pass.
- `ChainedAuditEntry` links each record via `seq`, `prev_hash` (anchored at `AUDIT_GENESIS_HASH`), recomputed `entry_hash`, and hybrid signature. `verify_audit_chain` rejects any sequence gap, hash mismatch, or invalid signature.

### 1.3 OIDC PKCE & Ephemeral SSH CA (`crates/cli/src/services/ssh_ca.rs`)

Implements RFC 7636 `S256` PKCE (`PkceChallenge` with zeroized verifier) and zeroized token storage (`OidcTokenResponse`). Issued `EphemeralCert` records track OpenSSH principals, validity window, CA fingerprint, and proactive renewal via `needs_renewal(now, margin)`.

Supported `CaBackend` variants:

| Backend | Endpoint | Notes |
| --- | --- | --- |
| `CaBackend::Vault` | `POST /v1/{mount}/sign/{role}` | HashiCorp Vault SSH secrets engine |
| `CaBackend::Smallstep` | `POST /1.0/sign` | Smallstep CA with optional `provisioner` |
| `CaBackend::BsshTeams` | `POST /v1/ca/sign` | bssh Teams managed SSH CA |

---

## 2. Universal Infrastructure & Out-of-Band Consoles

When direct SSH is unreachable (bootstrap, network outage, or zero-IP workloads), Bayesian SSH routes through native URI-addressed transports in `crates/cli/src/services/inventory/` and `crates/cli/src/services/transport/`.

| Target | URI Syntax | Auth / Discovery | Transport |
| --- | --- | --- | --- |
| **Proxmox VE** | `pve://<node>/<lxc\|qemu>/<vmid>[?serial=<dev>]` | `PVEAPIToken=<id>=<secret>` or ticket (`POST /api2/json/access/ticket`, `PVEAuthCookie` + `CSRFPreventionToken`); LXC `/interfaces` & QEMU Guest Agent `network-get-interfaces` | `termproxy` WebSocket VT |
| **VMware vSphere** | `vsphere://<host>/<vm-id>[?mode=serial\|webmks]` | `vmware-api-session-id` via `POST /api/session` (fallback to `POST /rest/com/vmware/cis/session` for 6.7/7.0); VMware Tools `/api/vcenter/vm/{vm}/guest/networking/interfaces` | Serial-over-TCP (`telnet://`/`tcp://`) or WebMKS ticket |
| **Kubernetes** | `k8s://<namespace>/<pod>` or `k8s://<context>/<namespace>/<pod>/<container>` | Kubeconfig (default or explicit context) | Native `kube-rs` WebSocket PTY `pods/exec` |
| **Docker / Podman** | `docker://<container>` or `docker://<ssh_host>/<container>[?shell=&user=&socket=]` | Local/remote socket via `bollard` | Native `bollard` exec PTY (default shell `/bin/sh`) |
| **AWS SSM** | `ssm://` | AWS Session Manager | Pure-Rust `AgentMessage` binary WebSocket codec |

### Proxmox VE Details (`proxmox.rs`, `proxmox_termproxy.rs`)
- **Discovery**: Queries `/api2/json/cluster/resources?type=vm`, resolves running guest IPs, and falls back to `pve://<node>/<kind>/<vmid>` when no non-loopback IP is available.
- **`termproxy` WebSocket VT framing**:
  - Auth handshake line: `"{username}:{ticket}\n"` (expects `"OK"` prefix response)
  - Input frame: `"0:{byte_len}:{raw_bytes}"`
  - Resize frame: `"1:{cols}:{rows}:"`
  - Keepalive frame: `"2"` (sent every 30 s)
- **Actions**: `Start`, `Shutdown`, `Reboot`, and `Snapshot { name, description }` returning the Proxmox task UPID. Secrets (`token_secret`, `password`, `ticket`) are redacted in `Debug` output.

### VMware vSphere Details (`vmware.rs`, `vmware_console.rs`)
- **Discovery**: Lists VMs via `GET /api/vcenter/vm` (accepts bare JSON arrays and legacy `{"value": [...]}` envelopes), resolves the first non-loopback IPv4 (falling back to non-link-local IPv6), and falls back to `vsphere://<host>/<vm-id>`.
- **Power actions**: `start`, `stop`, `reset`, and `suspend` via `POST /api/vcenter/vm/{vm_id}/power?action=<action>`.
- **Consoles**: Supports `mode=serial` (`SerialPortEndpoint`) and `mode=webmks` (`WebMksTicket`).

### Kubernetes & Docker Details (`k8s_exec.rs`, `docker_exec.rs`)
- **Kubernetes**: Streams interactive PTY I/O via `kube-rs` and encodes terminal resizes on subprotocol channel `4` followed by `{"Width":cols,"Height":rows}`.
- **Docker/Podman**: Connects via `bollard` with optional SSH host tunneling, custom `socket`, `user`, and `shell` query parameters.

### AWS SSM Binary WebSocket Codec (`ssm_ws.rs`)
Implements the big-endian `AgentMessage` wire protocol in pure Rust (no external Go `session-manager-plugin` required):

- **Fixed header (120 bytes, `HeaderLength = 116`)**: `HeaderLength` (`u32`), `MessageType` (32-byte space-padded ASCII), `SchemaVersion` (`u32`), `CreatedDate` (`u64` epoch ms), `SequenceNumber` (`i64`), `Flags` (`u64`: `FLAG_SYN = 1`, `FLAG_FIN = 2`), `MessageId` (16-byte UUID), `PayloadDigest` (32-byte SHA-256 of payload), `PayloadType` (`u32`), `PayloadLength` (`u32`).
- **Payload types (`SsmPayloadType`)**: `Output (1)`, `Error (2)`, `Size (3)`, `Parameter (4)`, `HandshakeRequest (5)`, `HandshakeResponse (6)`, `HandshakeComplete (7)`.

---

## 3. Resilient Sessions (`bssh-mux`)

`crates/bssh-mux` provides a lightweight persistent PTY session multiplexer so active shells survive network drops and client restarts.

### CLI Subcommands (`crates/bssh-mux/src/main.rs`)

```bash
bssh-mux daemon [--socket <path>]
bssh-mux list [--socket <path>]
bssh-mux attach <session-uuid> [--socket <path>]
bssh-mux version
```

Default runtime directory: `$XDG_RUNTIME_DIR/bssh-mux` (falling back to `~/.local/state/bssh-mux`, then `<temp>/bssh-mux`).

### Wire Protocol & Security (`protocol.rs`, `server.rs`)
- **Framing**: Length-prefixed JSON over a Unix domain socket: `[u32 BE length][UTF-8 JSON payload]`, capped at **4 MiB** (`MAX_FRAME_LEN`). Protocol version `1`.
- **Authentication**: Clients authenticate with an **HMAC-SHA256** challenge/nonce (`MuxClientMsg::Auth { token_hmac, nonce }`) within a **10 s** timeout before any session command is accepted.

### Scrollback Ring & OSC Tracking (`ring.rs`)
- Each session maintains a **4 MiB** bounded `ScrollbackRing` (`DEFAULT_RING_CAPACITY_BYTES`).
- Stores raw sequenced `ReplayChunk` byte slices so reattaching clients recover exact terminal state—including Sixel and Kitty graphics escapes—starting from `last_seen_seq`.
- Tracks **OSC 7** (`last_cwd`) and **OSC 133** markers (`A`, `B`, `C`, `D;<code>`), retaining a 4 KiB carry buffer across chunk boundaries.

### Tier-1 Zero-Install Fallback (`tmux_fallback.rs`)
When `bssh-mux` is absent on a remote host, `detect_mux_probe_command()` probes in priority order:

1. `bssh-mux` (`BSSH_MUX:<version>`)
2. `tmux` (`TMUX:<version>`)
3. `screen` (`SCREEN`)
4. `none` (`NONE`)

Managed session names are sanitized to `[a-z0-9_-]` (max 48-char slug) with the `bssh-` prefix and strictly POSIX single-quoted before remote execution.

---

## 4. Redacted AI Synthesis (`crates/cli/src/services/ai/synthesis.rs`)

All LLM/MCP dispatch passes through `redact_for_llm(text, vault_secrets)`—a two-stage, idempotent sanitizer:

1. Core `SecretRedactor` (known vault secrets + default secret patterns).
2. Infrastructure regex sweep replacing credentials with `«redacted:...»` markers:
   - Proxmox API tokens (`PVEAPIToken ...`)
   - VMware session headers (`vmware-api-session-id ...`)
   - Extended JWTs (including 2-part tokens)
   - Database URL credentials (`postgres://`, `postgresql://`, `mysql://`, `mariadb://`, `redis://`, `rediss://`, including empty-user URLs)

Output context sent to external providers is capped at **8,000 characters** (`MAX_OUTPUT_CONTEXT_CHARS`), with a **60 s** request timeout.

- **Error diagnosis** (`bssh diagnose --command ... --exit-code ...`): `diagnose_offline_heuristics` provides instant local analysis without network access; `diagnose_command_error` sends only the redacted prompt/context to the configured LLM or MCP backend.
- **Replay → Markdown runbook** (`bssh replay <SESSION> --runbook [--out <path>]`): `parse_asciicast_v2` and `strip_ansi_escapes` normalize recordings; `synthesize_runbook_offline` and `synthesize_runbook_with_llm` emit clean, secret-free Markdown runbooks.
