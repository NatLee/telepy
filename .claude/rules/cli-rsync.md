---
paths:
  - "src/cli/src/rsync/**"
  - "src/cli/src/picture.rs"
  - "src/cli/src/cmd/cp.rs"
  - "src/cli/tests/rsync.rs"
  - "src/cli/tests/cp.rs"
  - "src/cli/locales/rsync.json"
---

# `telepy rsync` and `telepy cp`: one progress each

Covers: The progress of `telepy rsync` (reading what the system's rsync says) and of a folder download with `telepy cp`, and the tool's name in front.

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **Why (the owner, 2026-12-24):** «cp, sftp, rsync也能夠做進度顯示嗎？我想他們是需要的», then «rsync & cp 我覺得可以，不過要能看出他是cp, scp, rsync哪一個». So the three progresses look alike and **the tool is named right after the spinner and after the ✓** (`ui::headed`, `ui::say_by`); on a terminal too narrow for both, the name goes before the numbers do. Output for scripts has no name in it and is what it was. `telepy sftp` has a prompt of its own (`cli-sftp.md`).
- **rsync still does the copying (`rsync/mod.rs`, `args.rs` `asked`, `cmd/ssh.rs` `rsync`):** telepy adds options that make it say numbers, reads them and draws. Only with stdout and stderr both on a terminal that can show it, in the foreground, not `--plain`, on Unix (there is no rsync for plain Windows), with an rsync that is known (`says::kind`), and when the user did not ask for rsync's own way of telling (`NOT_OURS`: `--progress`, `-P`, `--info`, `-n`, `-q`…). Everything else is the old `exec` with the same arguments to the letter. `-v` prints names as rsync does, above the picture; `-i` and `--out-format` are the user's format and are printed untouched. What rsync says only because of the options telepy adds is left out (`says.rs` `unasked`): every GNU rsync lists what `--delete` removes once `--out-format` is given. `--stats` is printed to the letter. `tests/rsync.rs` `what_rsync_says_is_still_said` compares each of these with `--plain`: an option that changes what rsync prints gets a row there.
- **What each rsync says was measured, not read** (2.6.9, 3.0.9, 3.1.3, 3.2.7, 3.5.0, macOS' openrsync; the head of `says.rs`). From 3.1 on `--info=progress2` speaks of the whole run; older ones and openrsync only of one file at a time (`--progress`), so there the percent is by files, and how much of the large file at hand is done is written after its name.
  - rsync's percent is *sent ÷ size of everything*: with one changed file in a large tree it stays at 0 %. When most things turn out unchanged, the share of entries checked is shown instead (`Far::by_entries`). Going there takes 4 times as many checked as named, going back 2 times: with one threshold a first copy flipped, because top-level folders are counted before they are named.
  - While `ir-chk` is written the list is still growing: no percent.
  - `to-check` is how many are left in rsync and which one it is in openrsync. openrsync leaves the rate out when it was too quick to tell; not knowing that put its raw line on the screen.
  - openrsync says nothing before about a second of copying, and nothing at all when nothing changed.
- **Nothing is drawn before rsync has said something:** until then its ssh may be asking for a password on the terminal. rsync stays in telepy's own foreground group, so prompts and Ctrl+C reach it and its ssh directly; other signals are passed on as SIGTERM. telepy waits, says how many files were copied, and **the exit code is always rsync's** (20 after a stop). The terminal's mode is put back at the end (`xfer::link::Front`): an ssh stopped at a password prompt may not get to turn the echo on again.
- **The drawing itself (`picture.rs`)** came out of `telepy scp`'s: two lines, wiped at the end, the rules for narrower windows, `Ctrl+Z` and the background are in `cli-scp.md` (**Drawing**) and hold here as well. A `Picture` returning no lines draws nothing yet. Going on after a stop (SIGCONT) is heard through `signal_hook`, beside whoever else listens: a handler put in place of tokio's and restored later cost the prompt of `telepy sftp` its own notice of it, and restored without `SA_SIGINFO` it ended the program at the next SIGCONT on Linux.
- **`telepy cp <tunnel>:<folder>`:** the zip is written while it is sent, so its size cannot be known. With a picture to draw, the download asks for `follow=1`; the server answers with a key (`X-Telepy-Progress`) and says on one more request how much of the folder it has dealt with (`files-transfers.md`, **Following a folder download**). The percent and the time left are by the files on the device, the size and the rate by the bytes received; the two differ, because the zip is compressed. No key (a file, an older server) or a stream that breaks off: only what was received, as before.
- **Tests:** `cargo test --lib -- rsync:: ui:: picture::`, `cargo test --test rsync --test cp` (the built telepy in a pseudo-terminal; the terminal, the stand-in `ssh` and the fake Telepy are in `tests/rig/mod.rs`, shared with `scp.rs`). They use this computer's rsync, and one that reads from a script where what it says has to be fixed; on a Mac that is openrsync only, so after a change run them on Linux too (`rust:1-bookworm` with `rsync openssh-sftp-server perl procps`, not as root), once more with an rsync before 3.1 first on `PATH`. Never with a shell's `&` (`cli-scp.md`).
