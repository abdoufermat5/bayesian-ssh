<p align="center">
  <img src="assets/banner.svg" alt="Bayesian SSH: every host, one keystroke away" width="100%">
</p>

# Bayesian SSH

[![License](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![CI](https://github.com/abdoufermat5/bayesian-ssh/workflows/CI/badge.svg)](https://github.com/abdoufermat5/bayesian-ssh/actions/workflows/ci.yml)
[![Docs](https://img.shields.io/badge/docs-bssh.abdoufermat.dev-blue.svg)](https://bssh.abdoufermat.dev)
[![Sponsor](https://img.shields.io/badge/Sponsor-%E2%9D%A4-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/abdoufermat5)

An SSH session manager for people and AI agents, in the terminal and in the desktop Operator Console. Type part of a name and it connects: Bayesian search ranks your hosts by usage and context, while handling bastions, cloud transports, Kerberos, managed tunnels, snippets and session history. **bssh AI** lets MCP agents operate servers under explicit policies and approvals with live terminal handoff, and **bssh Teams** shares connections end-to-end encrypted.

**Documentation: [bssh.abdoufermat.dev](https://bssh.abdoufermat.dev)**

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-terminal.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>bssh AI and terminal handoff</strong><br>
      &nbsp;MCP server for Claude Code, Codex, Cursor, VS Code, omp and Antigravity. Commands are parsed, enforced with policies and Landlock jails, approved out of band, recorded and handed off live to your Console.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-search.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Operator Console and workspaces</strong><br>
      &nbsp;The same hosts in <code>bssh</code> and in the desktop Operator Console: terminal tabs with groups and split panes, saved workspaces, SFTP transfers, tunnels, snippets and a command palette.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-bastion.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Bastions and cloud transports</strong><br>
      &nbsp;Jump hosts, Kerberos bastions and cloud transports (<code>ssm://</code>, <code>iap://</code>, <code>cloudflared://</code>, <code>az-bastion://</code>), backed by 10 inventory providers from SSH config and Ansible to AWS, GCP, Azure, Terraform and Kubernetes.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-fleet.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Managed tunnels and fleet snippets</strong><br>
      &nbsp;Reusable local (<code>-L</code>), remote (<code>-R</code>) and SOCKS5 (<code>-D</code>) tunnel profiles, plus parameterized snippets and runbooks that preview and run across one host or a tagged fleet in parallel.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/icon-history.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>Bayesian search, user certs and history</strong><br>
      &nbsp;Context-aware fuzzy ranking explained by <code>bssh why</code>, OpenSSH user certificate expiry checks, and full session history with asciicast recording and replay.
    </td>
    <td width="50%" valign="top">
      <img src="assets/icon-vault.svg" width="28" height="28" align="left" alt="">
      &nbsp;<strong>bssh Teams</strong><br>
      &nbsp;Share connections through a vault encrypted on your devices, with out-of-band fingerprint verification, a signed audit log and unattended team agents.
    </td>
  </tr>
</table>

## Install

```bash
curl -fsSL https://bssh.abdoufermat.dev/install.sh | bash
```

Add `-s -- --no-gui` for the CLI only. `.deb`, `.rpm`, AppImage and checksums are on the
[releases page](https://github.com/abdoufermat5/bayesian-ssh/releases); there is also a
[snap](https://snapcraft.io/bayesian-ssh) (`sudo snap install bayesian-ssh`), and apt/dnf
repositories that update with the rest of your system. All installation methods, release signature
checks and updates: [Installation](https://bssh.abdoufermat.dev/start/installation/).

## Quick start

```bash
bssh import                                       # bring in hosts from ~/.ssh/config
bssh add web-prod web.example.com -u deploy
bssh connect webprod                              # fuzzy: finds web-prod
bssh tunnel add pg db-prod -L 5432:localhost:5432
bssh snippet add disk "df -h" --tag ops
bssh ai install claude-code                       # configure an MCP client
bayesian-ssh-desktop                              # open the Operator Console
```

`bssh` is the short name for `bayesian-ssh`. Next: [bssh AI](https://bssh.abdoufermat.dev/ai/overview/),
the [Operator Console](https://bssh.abdoufermat.dev/desktop/console/),
the [guides](https://bssh.abdoufermat.dev/guides/connections/),
[bssh Teams](https://bssh.abdoufermat.dev/teams/overview/) and
the [CLI reference](https://bssh.abdoufermat.dev/reference/cli/).

## Build from source

```bash
git clone https://github.com/abdoufermat5/bayesian-ssh.git && cd bayesian-ssh
make release && make install         # `make package` builds .deb and .rpm
```

## Contributing

Pull requests are welcome; open an issue first for anything large. Release notes are in
[CHANGELOG.md](CHANGELOG.md), and the documentation source is in
[bssh-docs](https://github.com/abdoufermat5/bssh-docs).

## Sponsor

If Bayesian SSH saves you time, you can support its development through
[GitHub Sponsors](https://github.com/sponsors/abdoufermat5).

## License

MIT, see [LICENSE](LICENSE).

## Author

[Abdou Yaya Sadiakhou](https://abdoufermat.dev)
