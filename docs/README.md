# Telepy documentation

<p align="center"><b>English</b> | <a href="./README.zh-TW.md">繁體中文</a> | <a href="./README.ja.md">日本語</a></p>

New here? The [project README](../README.md) covers what Telepy is and how to install it. The documents below go deeper, and each one comes in English, Traditional Chinese and Japanese.

## See it first

[**Telepy in pictures**](./visual-guide.md) collects the diagrams behind the app's info buttons, plus a few recordings. It covers adding a device, the terminal, files, remote desktop, sharing, command rules, keys, notifications, the CLI and server health.

## Using Telepy

| Document | What it covers |
| --- | --- |
| [Installing a server](./install.md) | The one-command install with Docker Compose: what it asks and does, the first sign-in, HTTPS in front, upgrades and backups |
| [Adding a device with one command](./device-join.md) | What the script does, which devices it supports, what it leaves behind, and what to do when it fails |
| [Remote desktop](./remote-desktop.md) | RDP, VNC and RustDesk in the browser: which way to connect, what the computer needs, connecting to RDP or VNC, saved logins |
| [Remote desktop: during a session](./remote-desktop-using.md) | The picture and scaling, one screen out of several, clipboard, sound, keyboard and input methods, the live path and latency |
| [Remote desktop: RustDesk in the browser](./remote-desktop-rustdesk.md) | Getting a computer's RustDesk ready, connecting in the browser, files, or the RustDesk app through a forwarded port |
| [Remote desktop: troubleshooting and reference](./remote-desktop-reference.md) | What to do when it fails, site settings and guacd, how it works, the API |
| [Remote browser](./remote-browser.md) | A Chromium that goes online from the device, its limits, and troubleshooting |
| [Device proxy](./proxy.md) | A tunnel as a network proxy for your own browser, tools and connected apps: turning it on, `telepy proxy`, the app API, what is checked and recorded |
| [The command line and API tokens](./cli.md) | Installing and signing in, and a map of the rest of the CLI guide |
| [Everyday commands](./cli-commands.md) | Tunnels, SSH, your SSH key and `~/.ssh/config`, running commands, copying files, LAN hosts, port forwarding |
| [A device's network](./cli-vpn.md) | `telepy vpn` for the whole network behind a device, `telepy browse` for a scripted browser on it |
| [Tokens, scripts and the call log](./cli-tokens.md) | What a token may do, scopes, tunnel tokens, CI and curl, and the call log |
| [Command reference](./cli-reference.md) | The commands and the scope each needs, exit codes, environment variables, troubleshooting |
| [MCP](./mcp.md) | Connecting MCP clients, approving them, and what agents can and can't do |
| [Webhooks](./webhooks.md) | Personal and site-wide webhooks: events, formats, signatures and retries |
| [Accounts and passwords](./accounts.md) | Creating accounts (a setup link, a Google invite or a temporary password), sign-ups that are closed, open or wait for approval, changing your password, setting a first one, reset links and temporary passwords for someone who can't sign in, and the server command for when no administrator can |
| [Single sign-on (OIDC)](./sso.md) | Signing in with Okta, Entra ID, Google Workspace, Keycloak and others: setup, who gets in, groups and roles, tunnels shared with groups, accounts made by the provider (SCIM), linking accounts |

## How it works inside

| Document | What it covers |
| --- | --- |
| [How the backend reaches devices](./device-connections.md) | The big picture of a connection from the backend to a device's sshd, where ports are used and whether they can run out, what isn't done yet, the tests |
| [The way in: from device to gateway](./device-connections-gateway.md) | The SSH port, the web port (WebSocket), the automatic way, the built-in client, your own carrier, PROXY protocol |
| [Keys, machine identity and shared connections](./device-connections-identity.md) | Tunnels recognised by their key, host-key pinning, one owner per machine, per-tunnel service keys, one shared connection per device and account |
| [What Telepy leaves on the device](./device-connections-names.md) | The install id, surveying what is installed, renaming without going offline, extra copies |
| [Where the latency number comes from](./latency-deep-dive.md) | How each hop is measured and shown |
| [Benchmark: Django vs Rust](./benchmarks.md) | Numbers from the backend rewrite |
| [How the README screenshots are made](./screenshots/README.md) | The demo server behind every picture |

## Engineering notes

Some notes are kept the way they were written, in Traditional Chinese only, including the parts we got wrong:

- [Rust backend migration plan](./engineering/rust-migration-plan.md)
- RustDesk research: [the first spike](./engineering/rustdesk-spike.md) and [Telepy as an ID / relay server](./engineering/rustdesk-id-server.md)
- [Articles](./engineering/articles/)

Letting Dropbear clients through russh's strict key exchange ([issue #804](https://github.com/Eugeny/russh/issues/804), [PR #805](https://github.com/Eugeny/russh/pull/805)) shipped upstream in russh 0.65.1, and Telepy uses it.

Release notes are on [GitHub Releases](https://github.com/NatLee/telepy/releases).
