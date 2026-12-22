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
- **The account** is asked only when the tunnel has several and no default (`SeveralAccounts`, the typed error of `account()`; its text is the old message). `prepare_or_ask` also asks for a tunnel that was named; `account()` itself never asks, `exec` calls it from its workers.
- **The picked row is the one connected to:** `target_text` checks that `resolve` reads its text back as that tunnel and account, else it uses the id (two tunnels of one name, a name with `@`).
- **The full command is printed afterwards** (`reusable`), never wrapped; `--token`'s value and everything after `--` become `…` (the shell has expanded any `"$TOKEN"` there). Which options take the next word is asked of clap (`valued`), so `-i box box` changes the right one.
- **Drawing (`pick.rs`; pure `List::press` / `List::frame` / `drawn`):** on stderr, on the terminal's **other screen** (`OPEN` / `CLOSE`, 1049), every line at an absolute place, wrapping off. The first version (#797) drew below the prompt and went back up over the cursor's line by guessing whether a narrower window had folded it. Terminals differ: xterm.js (Telepy's web terminal, VS Code) never folds the cursor's line, others do, and none reports it in a way that tells them apart, so at 65 of 156 widths tried the guess overwrote the line above. The owner chose the other screen over workarounds (2026-12-22): nothing is guessed, the terminal brings the old text back. Don't go back to drawing in place. A terminal without another screen (`one_screen`: Linux console, GNU screen) has its text scrolled into the history first. The signal handler leaves the other screen only while the menu is up (`SHOWN`).
- **Look:** title and count, the filter, the list, the keys, a blank line between them, no boxes; under 11 lines the blank lines go, under 6 the title. The keys' line stays put while filtering. The highlighted row is a band of Tapi's persimmon with dark text (it sets both colours, so it reads on dark and light terminals), the one exemption from `color.rs`'s sixteen colours; `❯` marks it without colour. State = dot + word (`●` / `○`), numbers right-aligned. The cursor sits where the filter is typed: an input method's window follows it. Our own drawing on `crossterm` (keys, size) rather than a prompt library: columns, CJK widths and dimmed rows follow our rules.
- **Keys typed while the list loads are thrown away** (`Raw::on`), so a double Enter picks nothing (Windows: `FlushConsoleInputBuffer`; crossterm's `poll(0)` stops at the first record that is no key press). The first row is highlighted; offline rows are last and skipped, except for `status`.
- **The terminal's mode always comes back:** dropping `Raw`, and a signal handler for TERM / HUP / INT / QUIT that restores it and then dies as before (the old dispositions return afterwards: `vpn` has its own). Cancel = `pick::Cancelled` = exit 130, nothing printed.
- **Tests:** `cargo test --lib pick:: choose::`, `cargo test --test picker` (openpty: keys, cancel, signals, typeahead, resize, scripts unchanged).
