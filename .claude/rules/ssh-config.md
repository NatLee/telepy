---
paths:
  - "src/frontend/src/lib/sshConfig*.ts"
  - "src/frontend/src/lib/configPath*.ts"
  - "src/frontend/src/lib/transportInfo*.ts"
  - "src/frontend/src/lib/bulkSshConfig*.ts"
  - "src/frontend/src/lib/tunnelSetup*.ts"
  - "src/frontend/src/lib/configDone*.ts"
  - "src/frontend/src/lib/aliasPrefix*.ts"
  - "src/frontend/src/hooks/useConfigModal.ts"
  - "src/frontend/src/hooks/useConfigEditor.ts"
  - "src/frontend/src/hooks/useBulkConfig.ts"
  - "src/frontend/src/hooks/useCreateTunnelWizard.ts"
  - "src/frontend/src/hooks/useCliContext.ts"
  - "src/frontend/src/components/sshconfig/**"
  - "src/frontend/src/components/tunnels/ConfigModal.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/**"
  - "src/frontend/src/app/tunnels/ssh-config/**"
  - "src/frontend/src/app/tunnels/create/**"
  - "src/cli/src/tidy.rs"
  - "src/cli/src/sshcfg.rs"
  - "src/backend-api/tests/ssh_config_bulk.rs"
---

# Create wizard, SSH config dialog + editor

Covers: Create wizard, SSH config dialog, SSH config editor + simplifier.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `ssh-config-wizard.md` | Create wizard |
| `ssh-config-dialog.md` | SSH config dialog |
| `ssh-config-editor.md` | SSH config editor and simplifier |

- **Where the blocks go: `~/.ssh/telepy.conf`, included at the top of `~/.ssh/config`** (2026-12-05; the owner hit a `Host *` at the end of their config overriding the appended blocks' `StrictHostKeyChecking yes` / `ServerAliveInterval`, and asked why the CLI's default wasn't a separate file): every install (sh, PowerShell, CLI default; `lib/sshConfig.ts` `installCommand`, `INCLUDE_AWK` / `INCLUDE_POWERSHELL`, CLI `sshcfg::install_split`) writes the marked blocks into telepy.conf with the same strip / release / filter rules as before, strips the written aliases' complete marked blocks (and their names on shared Host lines) from `~/.ssh/config` — that is the migration of older installs —, prunes the legacy server block there, and puts `INCLUDE_BLOCK` (`# >>> telepy include telepy.conf >>>` / `Include telepy.conf` / close: two words, so one-word strip code never touches it and no device alias can clash) at the very top unless `hasInclude` / `has_include` already finds an `Include` naming `telepy.conf` / `…/.ssh/telepy.conf` before the first `Host` / `Match` (a hand-written one counts; one under a Host doesn't). Same-name detection reads both files; the hand-written-Host note now says Telepy's is read first. Both files get `.bak`; `removeCommand` strips from both; the by-hand flow pastes into telepy.conf and adds the Include line (step 3). `telepy config install --file <f>` keeps the old single-file behaviour. The CLI's own default is no longer telepy.conf: `telepy config install` writes `~/.ssh/telepy.d/<host>-<tag>.conf` and asks before replacing this server's blocks in telepy.conf (see **The managed ssh file** in `cli-config.md`); the web's commands still write telepy.conf. The text of `INCLUDE_BLOCK` is compared word for word between `lib/sshConfig.ts` and `sshcfg.rs` by `sshConfig.test.ts`. Tests: `sshConfig.test.ts` (`flat()` = what ssh reads; `ssh -G` probes point the relative Include at the scratch HOME, because ssh resolves it from the passwd home), CLI unit tests + e2e (old layout with `Host *` → migrated, `ssh -G` says `stricthostkeychecking true`). **PowerShell runs for real** in Windows' own 5.1 by the Windows lab's job `page`, and here in 7 with `PWSH=~/.cache/local-ci/telepy-pwsh/pwsh` (a wrapper around `docker run --platform linux/amd64 mcr.microsoft.com/powershell:lts-debian-12`, the scratch HOME mounted; ~2.5 s per run) — it caught a `-replace '\'` that is an invalid .NET regex. VS Code's Remote - SSH lists included hosts (the owner checked).
- **Only generated stanzas are installed (`lib/sshConfig.ts` `parseServerStanzas` / `trustedStanza`, CLI `sshcfg::server_stanzas` / `trusted`):** the server's `config` text ends up in `~/.ssh/config` (install commands) or goes to `ssh -F` (`telepy ssh / scp / sftp`), so both laptop sides keep a stanza only when (a) its alias is letters, digits, `. _ -` (no pattern such as `*`, no list), (b) every line is one of `CLIENT_CONFIG_KEYWORDS` — the list lives in the backend's `scripts/mod.rs`, the frontend and the CLI hold copies and tests compare all three; a backend test also renders every stanza shape and fails on a keyword outside the list — (c) no keyword repeats (ssh keeps the first value it reads, so a second `ProxyCommand` would win), and (d) the alias is one the response lists itself (`server.alias`, `hosts[].alias`; the CLI skips this for an older server without `hosts`, the bulk dialog already splits by `tunnels[].hosts`). A stanza that fails is dropped whole (the CLI names it on stderr). `parseStanzas` alone is only for text the laptop produced itself (the compact form). **A new keyword in the template needs all three lists**, or laptops silently drop the stanza. Why: see **Account names** in `access-account-names.md`.
- **Command sheet (the Commands page), its search, the telepy CLI guide on it and "How do these tools differ?":** `commands.md`.
