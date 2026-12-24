---
paths:
  - "src/cli/src/api.rs"
  - "src/cli/src/cmd/ssh.rs"
  - "src/cli/src/keycheck.rs"
  - "src/cli/tests/ssh.rs"
---

# From Enter to the device's prompt

Covers: What `telepy ssh` (and `scp`, `rsync`, `sftp`, `forward`) does before the system's tool takes over: the questions to Telepy asked all at once, the line that says where it is connecting, and where the rest of the wait goes.

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **Why (the owner, 2026-12-24):** «我看telepy ssh會先卡一下，是不是要提供一些hint或是優化速度», then «SSH 交握 可以優化縮短時間嗎？». To a device 46 ms away it was 1.1 s of empty screen.
- **Where the wait goes (measured there):**
  1. telepy's own part, 0.26 s on the Mac beside the server and 0.29–0.34 s on two laptops: four questions to Telepy (five with a token), one after another. The only part that is telepy's to shorten.
  2. Two whole SSH sign-ins, to Telepy and through it to the device, some 9 round trips each. SSH prescribes them; the relay and `_carrier` add nothing that can be measured.
  3. The device's own shell until its prompt, often the longest (2.1 s there).
- **From the second time on everything is asked at once (`cmd/ssh.rs` `begin`, `ask_ahead`; `Api::ask_early`; `keycheck::ask_early`).** `completion.json` remembers where the words typed last time led to (`complete::Way`), so all the numbers are known at the start. Medians on a calm Mac beside the server, 40 runs in turn with 2.50.0: ssh takes over after 109 ms instead of 227 (188 the first time), the first word is there after 40, and a whole `telepy ssh box -- true` takes 693 instead of 770.
  - Measuring it against an older telepy: that one writes `completion.json` back without the memory, so run in turn every other run of the new one is a first time. Look at the file before each run, or the two get mixed.
  - **The memory is a head start, never an answer.** An early question is the ordinary one sent sooner: used only by whoever asks the very same (method, path, body), once, within 10 s (`EARLY`), and its answer is read by that caller like any other. One that failed counts as never asked, unless it took longer than that to learn: a silent or struggling server would be waited for twice (a 401 is asked again all the same, with the sign-in renewed). A device that was renamed, moved or taken away therefore behaves as it does the first time (tests).
  - Don't go on to skip a question because the memory knows it: the list says whether the device is reachable, the config carries the host keys, the check says whether this computer's key still gets in.
  - A sign-in due for renewal is renewed first, on the calling thread. The asking threads die with the program when it becomes ssh, and a renewal cut half-way loses the sign-in.
  - Which keys ssh will offer is worked out early from the config last left for this way of connecting, and used only when this time's is the same to the letter.
  - A token given for this run (`--token`, `TELEPY_TOKEN`, their files) neither leaves anything in the memory nor uses it (`last_way`): the numbers are those of the sign-in on this computer.
  - Several windows opened together write `completion.json` at the same time, so every write has a temporary file of its own (`creds::write_private`, which the stored sign-in goes through as well); with one shared name the file could end up holding pieces of both.
  - The call log gets these requests in no fixed order; a sample that prints the log is recorded before the commands over SSH (`tests/samples.rs`).
- **What one run gave ssh no other run overwrites (`files_for`; tests `what_one_run_gave_ssh_is_nobody_elses`, e2e `two_devices_at_the_same_time`).** Both files are named after all that decides what is in them: the config `<alias>-<tag>.conf` after server, tunnel, account, key, `--via`, the telepy that wrote it and `TELEPY_WS_URL`; the host keys `known_hosts-<server>-<tunnel>` after server and tunnel. Whatever else comes to decide the content belongs in the name too.
  - ssh reads them late: after the question about the keys, for the hop to the device up to a second later, and once more each time a VPN reconnects. Up to 2.50.0 all runs shared `<alias>.conf` and `known_hosts-<server>`, and Telepy sends only the host keys of the device asked about: of two devices connected to at the same moment one failed with "Host key verification failed", 6 times out of 6.
  - Written only when they say something else, and put in place whole (`write_if_changed`): another telepy going the same way may be reading.
  - Nothing sweeps them: they are small, there are as many as ways used, and a VPN that has been up for days may still need its own. `telepy uninstall` removes the folder.
  - Still open: for a device whose key Telepy has not pinned yet ssh notes the key by itself (`accept-new`), and the next run writes over it.
- **One line says where it is connecting (`ui::busy`, `quiet`, `still`).**
  - Only a shell (no command, no `-N`, stdin a terminal) and the prompt of `telepy sftp` show it at once and keep it, as one dim line, when ssh takes over. The others show it after 350 ms and wipe it before their tool starts: a command's output is what it was, and `-N` or `forward` would look like still connecting for ever. After a pick in the menu it comes after 350 ms too: the picked command is on screen by then. Nothing is said in the background (`telepy ssh box &`).
  - **It stands still from then on.** ssh, and what the device runs, print when they like (a banner, a password prompt, the question about a new host key), and telepy is gone or can't tell; a line that moved would race them and leave pieces behind. `_carrier` is alive during the sign-in and could draw: dropped for the same reason.
  - What asks people something or gives the screen away calls `ui::quiet()` first (`pick::run`, `keycheck::before_ssh`); what only prints goes through `ui::over_spinner`.
- **Left alone on purpose:**
  - **Reusing a signed-in connection** (OpenSSH's `ControlMaster`) is what would shorten the sign-ins: 658 → 133 ms (6 runs). Not on Windows, and a signed-in connection stays in the background for some minutes, which "lost access ends everything" and `telepy logout` would have to reach. Put to the owner on 2026-12-24, not decided.
  - Signing in to Telepy with the token over the web port instead of SSH would save one of the two: a second way in to keep right, for a quarter of a second.
- **Tests:** `cargo test --test ssh` (the built telepy in a pseudo-terminal, a stand-in `ssh`, a fake Telepy that answers nobody until it has all the questions in hand), `cargo test --lib -- ui:: complete:: api:: keycheck::`. Never with a shell's `&` (`cli-scp.md`).
