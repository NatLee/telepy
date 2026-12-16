---
paths:
  - "src/cli/src/api.rs"
  - "src/cli/src/cmd/tunnels.rs"
  - "src/cli/src/complete.rs"
  - "src/cli/src/main.rs"
  - "src/frontend/src/lib/cliGuide.test.ts"
  - "src/frontend/src/lib/cliGuide.ts"
  - "src/cli/Cargo.toml"
  - "src/cli/src/cli_def/connect.rs"
  - "src/cli/src/cli_def/local.rs"
  - "src/cli/src/cli_def/manage.rs"
  - "src/cli/src/cli_def/mod.rs"
  - "src/cli/src/cmd/login.rs"
  - "src/cli/src/lib.rs"
  - "src/cli/tests/e2e.rs"
  - "src/frontend/src/components/cli/CliReference.tsx"
---

# Tab completion

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **Tab completion (`src/cli/src/complete.rs`; unit tests there + `lib/cliGuide.test.ts`):** clap_complete's dynamic completion (`unstable-dynamic`, env var `TELEPY_COMPLETE`, run first thing in `main.rs`); `telepy completions [bash|zsh|fish|powershell|elvish]` prints the registration (zsh: a `compinit` guard + `patch_zsh` so `box:` gets no trailing blank; a test fails when clap's zsh script changes), without a shell the setup lines `SETUP` for the shell from `$SHELL` (`eval "$(…)"`, never `source <(…)`: macOS's bash 3.2 ignores it; the web's `COMPLETION_SETUP` must match, the test reads the Rust file). `ArgValueCompleter`s complete tunnel names, `<tunnel>@<account>` / `account@tunnel`, `--label`, `--group`, snippets and `cp` / `scp` device sides (`box:` + local paths); names come from `<config dir>/completion.json` (0600, per server, deleted on logout; `dashboard()` / `accounts_of` refresh it unless the token came from the environment), tunnels fresh 30 s / others 5 min, then one `Api::get_quick` (2 s, never renews an OAuth token — a refresh cut short would lose the rotated token), a failure backs off 30 s; bash gets backslash-escaped values (`_CLAP_COMPLETE_COMP_TYPE` marks bash). Tested by hand in bash 3.2 and zsh 5.9 (zpty).
