---
paths:
  - "src/cli/src/pick.rs"
  - "src/cli/src/cmd/choose.rs"
  - "src/cli/src/cmd/ssh.rs"
  - "src/cli/src/cmd/tunnels.rs"
  - "src/cli/src/cmd/vpn_start.rs"
  - "src/cli/src/cli_def/connect.rs"
  - "src/cli/src/cli_def/mod.rs"
  - "src/cli/src/main.rs"
  - "src/cli/tests/picker.rs"
---

# The device menu: `ssh`, `sftp`, `status`, `vpn` without a tunnel

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **The rule (the owner, 2026-12-22):** the owner asked whether a missing tunnel could be picked and "other missing things just run", and said something felt off. What was off: picking supplies information, running on an assumption invents it. So **only a missing "which device" asks; a missing "what to do" stays help or an error, and nothing is guessed**: not the last device used, not a direction for `cp`, not `--now` for `rejoin`. `exec`, `run`, `cp`, `scp`, `rsync`, `forward`, `rejoin`, `lan`, `config` never ask; bare `proxy` keeps listing. A mistyped name is an error, never a menu. A new command joins only when the device is all it lacks and it opens something interactive or only looks.
- **Off a terminal nothing changed, to the letter.** `pick::may_ask`: stdin, stdout and stderr all terminals, no `--json` / `--plain` / `TELEPY_PLAIN`, no `CI`, a terminal that takes cursor codes. clap keeps `target` of `ssh` / `sftp` **required**; `cli_def::parse` uses that strict definition when nobody can be asked; on a terminal it parses with a relaxed one and, when the tunnel is missing and `--plain` turns out to be there, again with the strict one, so clap itself prints the old help / error and exits 2. Don't make the field optional in clap instead. Compared with 2.40 line by line: only the argument's help text differs. Clap's `mut_arg` moves an argument to the end, so the positionals carry an explicit `index` (without it `ssh -- uptime` read `uptime` as the tunnel).
- **One usable tunnel:** `status` / `vpn` (like `run`, `exec`) still take it silently, tunnel tokens rely on it; `ssh` / `sftp` show the menu even for one.
- **The account** is asked only when the tunnel has several and no default (`SeveralAccounts`, the typed error of `account()`; its text is the old message). `prepare_or_ask` also asks for a tunnel that was named; `account()` itself never asks, `exec` calls it from its workers. Try first, ask after: `prepare_or_ask` asks only once `prepare_ssh` came back with `SeveralAccounts` (whose account list is the one shown: no second request), so an account that settles by itself costs nothing extra; `ask_account` is the one place that picks and writes the target.
- **The picked row is the one connected to:** `target_text` is the one writer of a target; it tries what was typed, the name, then the id, and takes the first that `resolve` reads back as that tunnel and account (two tunnels of one name, a name with `@`). When none does (a tunnel named like this one's id) it is an error, never another device.
- **The full command is printed afterwards** (`reusable`), never wrapped; `--token`'s value and everything after `--` become `…` (the shell has expanded any `"$TOKEN"` there). Which options take the next word is asked of clap (`valued`), so `-i box box` changes the right one.
- **Drawing (`pick.rs`; pure `List::press` / `List::frame`):** on stderr, in place. The cursor stays on the first line, where the filter is typed: an input method's window follows it, and a redraw only wipes downwards, so a resize can't eat the lines above. Our own drawing on `crossterm` (keys, size) rather than a prompt library: columns, CJK widths, dimmed rows and the redraw follow our rules. The highlighted row is Tapi's persimmon, the one exemption from `color.rs`'s sixteen colours.
- **Keys typed while the list loads are thrown away** (`Raw::on`), so a double Enter picks nothing (Windows: `FlushConsoleInputBuffer`; crossterm's `poll(0)` stops at the first record that is no key press). The first row is highlighted; offline rows are last and skipped, except for `status`.
- **The terminal's mode always comes back:** dropping `Raw`, and a signal handler for TERM / HUP / INT / QUIT that restores it and then dies as before (the old dispositions return afterwards: `vpn` has its own). Cancel = `pick::Cancelled` = exit 130, nothing printed.
- **A command reads the tunnel list once.** `prepare_ssh` / `write_ssh_config` take the list their caller read (`dashboard`), never read it again: after a pick the second read was a visible second "Reading your tunnels" and a round trip, and `vpn <tunnel>` that asked for the account read it three times. Test `the_tunnel_list_is_read_once` counts the fake server's requests for the list and the accounts, and checks whose config was asked for last (also for `forward` and `vpn`, which look the tunnel up themselves first).
- **Tests:** `cargo test --lib pick:: choose::`, `cargo test --test picker` (openpty: keys, cancel, signals, typeahead, resize, scripts unchanged; the terminals are opened one at a time, because macOS's `openpty` is not safe from several threads at once and failed about one run in three).
