---
paths:
  - "src/cli/src/cmd/vpn_socks.rs"
  - "src/cli/src/color.rs"
  - "src/cli/src/main.rs"
  - "src/cli/src/proxy.rs"
  - "src/cli/src/table.rs"
  - "src/cli/src/ui.rs"
  - "src/cli/tests/broken_pipe.rs"
  - "src/cli/src/cli_def/mod.rs"
  - "src/cli/src/cmd/config.rs"
  - "src/cli/src/cmd/exec.rs"
  - "src/cli/src/cmd/sessions.rs"
  - "src/cli/src/cmd/tokens.rs"
  - "src/cli/src/cmd/vpn_up.rs"
  - "src/cli/src/lib.rs"
  - "src/cli/src/tapi.rs"
  - "src/cli/src/tests.rs"
  - "src/cli/src/cmd/mod.rs"
---

# Closed pipes, output that cannot be written, colour

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **Closed pipes and output that cannot be written:** On Unix `main.rs` puts SIGPIPE back to its default, so a closed output pipe (`telepy ls | head`) ends the CLI quietly instead of running on. Except for the long-running commands that clean up after themselves (`keeps_running_on_closed_pipes` in `run()`: `vpn`, `proxy`, the `_vpn` helper, the VPN service helper), which ignore SIGPIPE: a write into a closed pipe (ssh's stdin, a departed parent's stderr) would otherwise kill them before routes and DNS are put back (test `a_vpn_is_not_ended_by_sigpipe`). Rust's `Command` resets SIGPIPE for children, so ssh and the rest start with the default. Output never panics: every write goes through `outln!` and co. (`telepy_carrier::out`, **Output** in `rust-style.md`), and output that could not be written (`/dev/full`, a full disk) turns success into exit 1 with `telepy: could not write the output: …` (`telepy_cli::end`: end a run that succeeded with it, never with `exit(0)`, as `rm --json` does when Ctrl+C ends its last wait; tests `src/cli/tests/broken_pipe.rs`). A pipe its reader closed (`| head`, PowerShell's `Select-Object -First`, Windows has no SIGPIPE) is not lost output: nothing is said and the exit code stays, and output that goes on stops early on `out::failed()` (`telepy api activity --follow`, `telepy recordings play`; `telepy dig` maps its broken pipe to 0). Same rule for `telepy-server` (test `tests/output.rs`).
- **Colour (`src/cli/src/color.rs`, pure `decide` unit-tested):** global `--color auto|always|never` (read before clap parses, so `--help` follows it; flag > `NO_COLOR` > `CLICOLOR_FORCE` > `CLICOLOR=0` > tty + `TERM` not dumb (unset on Unix = none) + a Windows console that takes ANSI (`anstyle_query::windows::enable_ansi_colors`; older consoles = plain text)); only the 16 basic colours + bold / dim (`DIM`, not bright black: invisible in Solarized Dark); `color::out` / `err` build strings printed with std — device output from `exec` is never touched; `table::render_styled` measures widths on the plain text; Tapi uses the same decision (`tapi::choose(…, colour, …)` → Mono) and `telepy dig` only animates where `color::escapes`. When adding output, colour only status words / marks, never data a script might parse.
