# CLAUDE.md — Telepy

## Project Overview

Telepy is a full-stack web application for managing reverse SSH tunnels. It provides a web UI for creating/managing tunnels, a WebSocket-based terminal console, SFTP file management, remote browser sessions (KasmVNC, see `docs/remote-browser.md`), RDP / VNC remote desktops in the browser (guacd, see `docs/remote-desktop.md`), and tunnel sharing with permission controls.

The backend is a single Rust process (`src/backend-api/`, binary `telepy-server`) that serves the REST API and WebSockets **and terminates the devices' reverse SSH tunnels itself** (in-process SSH gateway). The migration from the previous Django backend is documented in `docs/engineering/rust-migration-plan.md`; the API/WebSocket contract is byte-compatible with it, so the frontend did not change.

## Tech Stack

- **Backend:** Rust (edition 2021) / axum 0.8 + tokio / sqlx (SQLite) / russh (SSH server for the gateway, SSH+SFTP client to devices) / jsonwebtoken / tower-http
- **Frontend:** Next.js 16 (App Router) / TypeScript / Tailwind CSS 4 / Radix UI / xterm.js
- **Database:** SQLite3 (`/data/db.sqlite3`, Django-era table names kept)
- **Auth:** Google OAuth2 (id_token verified against Google JWKS) + OIDC single sign-on (any OpenID Connect provider, see **Single sign-on** in `.claude/rules/auth-sso.md`) + JWT (simplejwt-compatible HS256; `SECRET_KEY` env, else generated into `<DATA_DIR>/secret_key`); sign-in lifetimes are site settings, see **Web sign-in sessions** in `.claude/rules/auth-sessions.md`
- **Infra:** Docker Compose / Traefik v3 (reverse proxy)
- **Browser:** KasmVNC + Chromium in the `kasm-browser` container (per-session Xkasmvnc, WS↔WS relay through the backend; the frontend uses the vendored KasmVNC noVNC fork in `src/frontend/src/vendor/kasm-novnc/`)

## Project Structure

```
src/
  backend-api/        # Rust backend (crate telepy-server)
    src/
      …               # one directory per area; the module-by-module map is in .claude/rules/backend.md
    Dockerfile        # multi-stage build → debian-slim + openssh-client
  cli/                # `telepy` command line (crate telepy-cli, its own Cargo.lock; the server build never sees it; release builds and asset names: `.claude/rules/cli.md`)
  carrier/            # `telepy-carrier` (crate telepy-carrier, lib + bin): the device-side web-port helper and built-in SSH client; the CLI's `_carrier` uses its lib (details in `.claude/rules/carriers.md`)
  frontend/           # Next.js app (unchanged by the backend rewrite)
    src/app/          # Pages: login, first-login, tunnels (create/index/terminal/settings/logs/keys/cheatsheet = Commands/network/mcp/activity); root page.tsx redirects by auth state
    src/components/   # UI components (Shadcn-style + Radix)
    src/fonts/        # Local font files: huninn unicode-range subsets (src/app/huninn.css) + 0xProto (next/font/local) + terminal/ (Nerd Font Mono choices, src/app/terminal-fonts.css)
    src/hooks/        # Custom React hooks (WebSocket, notifications, etc.)
    src/lib/          # API client, auth, WebSocket, i18n, utilities
    src/locales/      # i18n dictionaries, one file per key namespace: en/<namespace>.ts (key source of truth), zh-TW/, ja/; en.ts, zh-TW.ts, ja.ts put them together
    src/types/        # TypeScript type definitions
  configs/traefik/    # Traefik static + dynamic config
docker/kasm-browser/  # KasmVNC + Chromium image and its session-manager
deploy/              # install.sh — the one-command server install (release images on GHCR); notes: `.claude/rules/deploy-install.md`
ssh/                  # ssh_host_keys (gateway host keys; generated, git-ignored) — nothing else: the backend's ssh client takes every option on its command line (`ssh/process.rs`)
docs/                 # user docs in three languages (<name>.md + .zh-TW.md + .ja.md, same headings in the same order — change all three together); what is where: `.claude/rules/docs.md`
```

## Development Commands

### Docker (primary workflow)

A server installed with `deploy/install.sh` runs the release images (`TELEPY_IMAGE_PREFIX` / `TELEPY_VERSION` in its `.env`); a checkout builds them:

```bash
docker compose up -d --build            # Start all services
docker compose up -d --build backend    # Rebuild the Rust backend only
docker compose up -d --build frontend
```

### Everything else

Maintenance is `telepy-server <command>` inside the container (`docker compose exec backend telepy-server doctor`, `create-superuser --username <name> --password <password>`, `keygen`, `geoip`, `oui`, `migrate`; no host-side wrapper scripts, the same on every OS): the list is in `.claude/rules/deploy.md`. Running and testing the backend with cargo, and what its tests need installed: `.claude/rules/backend.md`. The frontend's dev server and build: `.claude/rules/frontend.md`.

### Checks before a merge

```bash
scripts/check   # every check of the areas the branch changed, one line each, a log's end only on failure (`--list` = the plan; `--help`)
```

## Environment Setup

Copy `.env.example` to `.env` and configure it; the example file says what each variable is. The core list, the optional ones, and which are overrides of Site settings → Server: `.claude/rules/deploy.md`.

## Architecture Notes

- **Services:** 5 containers via Docker Compose: Traefik, frontend, backend, kasm-browser, guacd (remote desktop engine, only on the internal `telepy-desktop` network with the backend). No Redis, no separate SSH container, no supervisor.
- **Routing:** Traefik routes `/api/*`, `/ws/*`, and a fixed set of `/tunnels/{share,unshare,shared-users,available-users,update-permission,server}` paths to the backend (`backend:8000`); everything else to the frontend. Traefik applies a `compress` middleware to HTTP routers (not `/ws`); the backend also compresses REST responses.
- **Compatibility rules:** JSON shapes, status codes and error strings mirror the former DRF views (the frontend parses `{detail}` / `{error}` / `{field: [...]}`); keep them unless the frontend is changed in the same PR. DB datetimes are stored as naive UTC with microseconds (Django format) and serialised as `+08:00` ISO (DRF field) or `…Z` (DRF encoder) exactly where the old code did.
- Every feature's notes (design, invariants, tests to run) live in `.claude/rules/` — see **Where the detailed notes live** at the end.

## Internationalization (i18n) — REQUIRED for all frontend UI text

The frontend is fully internationalized (English / 繁體中文 / 日本語, default = browser language).
**Every user-visible string added, changed, or removed MUST go through the i18n system** — never
hardcode display text in components, hooks, or lib error builders. In zh-TW a tunnel is always **通道**
(never 隧道), in documents and CLI text as well. The rules for changing UI text (where a key goes, what is
not translated, backend-provided text, locale-aware formatting) load with every frontend file:
`.claude/rules/frontend.md`.

## Code Conventions

- **License:** AGPL-3.0-only (`LICENSE`), with a commercial license on the side and the pre-October-2026 MIT notice kept in `NOTICE`. New dependencies or vendored code must be AGPL-compatible (MIT / BSD / Apache-2.0 / MPL-2.0 / LGPL are fine; GPL-2.0-only, SSPL, proprietary are not); vendored code keeps its license text next to it (`src/frontend/.gitignore` ignores `*.txt` except `src/vendor/**/LICENSE.txt`). External contributions need the CLA in `CONTRIBUTING.md` (box in `.github/pull_request_template.md`)
- Business logic that is pure (permissions, debounce/throttle, template substitution, path resolution) lives in plain functions with unit tests; I/O stays in `api/`, `ws/`, `gateway/`; tests that would be the same code with other values are one test over a table of cases (`scripts/check-test-shapes.mjs`, part of `scripts/check`)
- Rust, all three crates: nothing that can panic outside tests, and `cargo clippy` prints **no warning at all** in `src/backend-api`, `src/cli` and `src/carrier` (keep it that way: fix a new warning, don't leave it). Which lints are on, the clippy cache trap, the Windows-only code and how to write each case instead: `rust-style.md`, loaded with every Rust file.
- Anything on an SSH path (gateway, device login, terminal, SFTP, laptop ProxyCommand/ProxyJump, sharing/username permissions) gets an end-to-end test on `tests/common/lab.rs` (how the lab is used: `.claude/rules/backend.md`)
- Comments are mixed English and Traditional Chinese

## Where the detailed notes live

This file is loaded in full by every session, so it holds only what every task needs. The per-feature notes are in `.claude/rules/<area>.md`; each starts with a `paths:` list and is loaded only when a file matching one of those globs is read or edited. Before working on an area whose files you have not opened yet, read its file directly. An area's file may list `<area>-<part>.md` files for its larger parts, which load with the files they are about.

`node scripts/check-notes.mjs --for <path>` names the notes that load with a file; `--list` prints every notes file with what it covers. The areas: `backend`, `rust-style`, `database`, `websocket`, `relays`, `logs-audit`, `gateway`, `device-join`, `carriers`, `device-install`, `device-keys`, `tunnel-delete`, `keys-page`, `keys-sources`, `lan`, `network-page`, `cli`, `api-tokens`, `cli-config`, `cli-output`, `cli-update`, `tokens`, `cli-vpn`, `cli-vpn-traffic`, `ssh-config`, `commands`, `notifications`, `terminal`, `files`, `sessions`, `access`, `groups`, `auth`, `accounts`, `signin-look`, `client-ip`, `device-info`, `mcp`, `remote-desktop`, `rustdesk`, `remote-view`, `remote-browser`, `proxy`, `tunnels-ui`, `frontend`, `frontend-ui`, `ui-blocks`, `forms`, `preferences`, `site-settings`, `brand`, `deploy`, `docs`, `windows-lab`.

- Notes refer to each other by their bold title (`**Terminal appearance**`, "the CLI bullet"): `grep -rn '\*\*<title>' .claude/rules/` finds the file.
- **New or changed notes go into the matching rules file, not here.** A new area gets a new file with its own `paths:`, a title, a `Covers:` line under it, and its name in the list above. When a feature adds files, add them to that file's `paths:`.
- **A note says what the code cannot:** the rule that must hold, why it is this way, what was measured or decided, which tests to run; it names the files and functions so a reader can jump to them, and does not retell them. A file for a whole directory starts with a `Where the code is` map.
- **What loads with many files stays small.** `scripts/check-notes.mjs` (part of `scripts/check`) fails on: this file over 25 KB, a rules file over 40 KB, one over 12 KB whose globs match more than 200 source files, a glob that matches nothing, an area missing from the list above, a map naming a path that is gone. `--report` shows what loads with what; split a file that outgrows its limit.
