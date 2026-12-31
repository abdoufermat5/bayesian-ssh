<p align="center">
  <img src="assets/banner.svg" alt="Bayesian SSH: every host, one keystroke away" width="100%">
</p>

# Bayesian SSH

[![License](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![CI](https://github.com/abdoufermat5/bayesian-ssh/workflows/CI/badge.svg)](https://github.com/abdoufermat5/bayesian-ssh/actions/workflows/ci.yml)
[![Docs](https://img.shields.io/badge/docs-bssh.abdoufermat.dev-blue.svg)](https://bssh.abdoufermat.dev)

A native Rust SSH session manager and GPU-accelerated Spatial Workstation for people and AI agents. Type part of a name and it connects: Bayesian search ranks your hosts by usage and context, while handling bastions, cloud transports, Kerberos, post-quantum readiness, managed tunnels, snippets, scheduled fleet automation, encrypted vaults, and session replay. **bssh AI** lets MCP agents operate servers under explicit policies and Landlock jails with live terminal handoff, and **bssh Teams** shares connections and Pair Ops sessions end-to-end encrypted.

**Documentation: [bssh.abdoufermat.dev](https://bssh.abdoufermat.dev)**

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-terminal.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Native GPUI Spatial Workstation</strong><br>
      &nbsp;Pure Rust GPU-accelerated workstation (<code>bayesian-ssh-gpui</code>) with Spatial Canvas topology, multi-split Terminal Focus, customizable Floating Dock, 12 toggleable modules (including Scheduler &amp; In-Session AI), Command Palette (<code>⌘K</code> / <code>^⇧P</code>), SFTP, and 5 WCAG 2.2 AA themes.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-search.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>bssh AI and terminal handoff</strong><br>
      &nbsp;MCP server (28 tools, including Scheduler automation) for Claude Code, Codex, Cursor, VS Code, omp and Antigravity. Commands are parsed, enforced with policies and Landlock jails, approved out of band, recorded and handed off live to your workstation.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-bastion.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Bastions and cloud transports</strong><br>
      &nbsp;Jump hosts, Kerberos bastions, cloud transports (<code>ssm://</code>, <code>iap://</code>, <code>cloudflared://</code>, <code>az-bastion://</code>), and hypervisor/container routes (<code>pve://</code>, <code>vsphere://</code>, <code>k8s://</code>, <code>docker://</code>) backed by 10 inventory providers.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-fleet.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Managed tunnels, snippets and bssh-mux</strong><br>
      &nbsp;Reusable local (<code>-L</code>), remote (<code>-R</code>) and SOCKS5 (<code>-D</code>) tunnel profiles, parameterized fleet snippets, Smart Broadcast with prod safety locks, and persistent remote sessions via <code>bssh-mux</code>.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-history.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Bayesian search, PQC and replay</strong><br>
      &nbsp;Context-aware fuzzy ranking explained by <code>bssh why</code>, hybrid post-quantum readiness (ML-KEM-768 / ML-DSA-65), OSC 133 error diagnosis, and asciicast v2 recording with Markdown runbook export.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-vault.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>bssh Teams and Pair Ops E2E</strong><br>
      &nbsp;Share host vaults encrypted on your devices with out-of-band fingerprint verification, signed audit logs, unattended team agents, and zero-knowledge AES-256-GCM collaborative Pair Ops terminals.
    </td>
  </tr>
</table>

## Install

```bash
curl -fsSL https://bssh.abdoufermat.dev/install.sh | bash
```

Add `-s -- --no-gui` for the CLI only. `.deb`, `.rpm`, release tarballs and Sigstore-signed checksums are on the
[releases page](https://github.com/abdoufermat5/bayesian-ssh/releases); there is also a
[snap](https://snapcraft.io/bayesian-ssh) (`sudo snap install bayesian-ssh`), and apt/dnf
repositories that update with the rest of your system. All installation methods, release signature
checks and updates: [Installation](https://bssh.abdoufermat.dev/en/docs/installation/).

## Quick start

```bash
bssh import                                       # bring in hosts from ~/.ssh/config
bssh add web-prod web.example.com -u deploy
bssh connect webprod                              # fuzzy: finds web-prod
bssh tunnel add pg db-prod -L 5432:localhost:5432
bssh snippet add disk "df -h" --tag ops
bssh schedule add nightly-pqc --preset daily_0200 --pqc-audit --all-hosts
bssh ai install claude-code                       # configure an MCP client
bssh desktop                                      # launch bayesian-ssh-gpui
```

`bssh` is the short name for `bayesian-ssh`. Next:
[GPUI Workstation](https://bssh.abdoufermat.dev/en/docs/workstation/spatial-canvas/),
[bssh AI](https://bssh.abdoufermat.dev/en/docs/ai/overview/),
[bssh Teams](https://bssh.abdoufermat.dev/en/docs/teams/overview/),
[Security & PQC](https://bssh.abdoufermat.dev/en/docs/security/), and
the [CLI reference](https://bssh.abdoufermat.dev/en/docs/reference/cli/).

## Build from source

```bash
git clone https://github.com/abdoufermat5/bayesian-ssh.git && cd bayesian-ssh
make release && make install         # `make package` builds unified .deb and .rpm
```

## Contributing

Pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md) and open an issue first for anything large. Release notes are in
[CHANGELOG.md](CHANGELOG.md), and the documentation source is in
[bssh-docs](https://github.com/abdoufermat5/bssh-docs).

## License

MIT, see [LICENSE](LICENSE).

## Author

[Abdou Yaya Sadiakhou](https://abdoufermat.dev)
