---
paths:
  - "src/backend-api/src/api/shell_history.rs"
  - "src/backend-api/src/db/shell_history.rs"
  - "src/backend-api/tests/shell_history.rs"
  - "src/frontend/src/lib/shellHistory*.ts"
  - "src/frontend/src/hooks/useShellHistory.ts"
  - "src/frontend/src/components/tunnels/ShellHistory*.tsx"
  - "src/backend-api/src/shell_history.rs"
  - "src/backend-api/src/ws/terminal.rs"
  - "src/backend-api/src/ssh/terminal.rs"
---

# Shell history

A part of `terminal.md`, which loads with every file of its area and lists the other parts.

- **Shell history (`shell_history.rs` (pure plan / probe parsing / notice + the `run` setup over an `Io` trait, unit-tested), `api/shell_history.rs`, `db/shell_history.rs`; test `tests/shell_history.rs` on the lab with a **real** bash / zsh login shell (`MachineOpts { shell: true, login_shell: Some("/bin/bash") }`: exec sees it as `$SHELL`, a PTY shell request spawns it interactive with HOME / `.bashrc` / `.zshrc` / the history file in the account's scratch home); frontend `lib/shellHistory.ts` (tested), `hooks/useShellHistory.ts`, `components/tunnels/ShellHistory{Pref,Setting,InfoDialog}.tsx`):** Telepy's background probes (device facts, LAN scans, platform / resolver / key lists) are exec channels (`sh -c` / `powershell -NonInteractive`) and never write shell history; only text typed into an interactive PTY shell does — the web terminal (Toolbox runs included) and MCP agent shells. The user setting `shell_history` (`keep` default | `skip`, `/api/user/settings`) plus a personal per-tunnel override (`telepy_shell_history_pref`, `GET/PUT /api/reverse/server/{id}/shell-history {mode: keep|skip|null}` → `{mode, default, effective, source}`, anyone who can see the tunnel, deleted with it) decide it per new shell (`shell_history::effective_for`). On `skip`: the login shell is asked with one exec (`echo $SHELL $PSHOME` → bash / zsh / sh / dash = POSIX, fish, cmd.exe (keeps no history file), PowerShell / ksh / others = unsupported; cached 10 min per (port, account) in `DevicePool::login_shell`; agent shells probe on their own connection), then after the first prompt (output quiet 300 ms) Telepy types one leading-space line — POSIX ` if [ -n "$ZSH_VERSION" ]; then unset HISTFILE; else HISTFILE=/dev/null; fi && printf '%s%s\n' telepy-history-off- <nonce>` (zsh must never get `HISTFILE=/dev/null`: as root it renames `/dev/null.new` over /dev/null), fish `set -g fish_history ''; and printf …` — and only when the joined marker comes back drops everything from the typing through the second prompt (screen stays on the first prompt; tracker, backlog, recording never see it); no marker (read-only `HISTFILE` = an enforced history, never bypassed; wrong shell; a startup script reading input) = the held output goes out unchanged. Result `Applied` → a grey `[Telepy] …` notice first in the backlog (like the recording line), `terminal_open` gets `(shell history off, bash)`, agent `shell_open` returns `history: off | failed | unsupported` (null = kept) and its audit detail says so. Not covered: LAN-host terminals (the hop's shell is unknown), shells started inside, PowerShell / ksh; zsh with `INC_APPEND_HISTORY` / `SHARE_HISTORY` but without `HIST_IGNORE_SPACE` keeps the one setup line. UI: Preferences → Terminal (`ShellHistoryPref`, a switch) and the tunnel page's Sessions tab (`ShellHistorySetting`: my default / save / keep out, terminal feature only), both with the info dialog (you ─ Telepy ─ the device's shell ─ history file, keep / skip toggle, the line per shell, limits); copy under `shellHistory.*`.
