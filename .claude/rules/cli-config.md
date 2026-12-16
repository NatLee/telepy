---
paths:
  - "src/cli/src/managed/**"
  - "src/cli/src/config_cmd.rs"
  - "src/cli/src/sshcfg.rs"
  - "src/cli/tests/e2e.rs"
---

# The CLI's ssh config: `config install` / `update` / `remove`

Covers: `telepy config install / update / remove`: the managed file per (server, user), the identity model and `plan()`, older blocks and the terminal question.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `cli-config-model.md` | The identity model |
| `cli-config-form.md` | Telepy's form of a block |

In these notes S is the server's `server.alias` (header `# alias`); how a block is told to be Telepy's is in `cli-config-model.md` and `cli-config-form.md`.

- **The managed ssh file (`config install` / `update` / `remove`; pure `managed/` (`mod.rs` the identity model, `header.rs`, `read.rs`, `plan.rs`, `blocks.rs`, `include.rs`), glue `config_cmd.rs`; tests `config_update_follows_telepy` + the default-install part of `cli_against_the_server` in `tests/e2e.rs`, samples `configUpdate` / `configRemove`):** the owner asked for `telepy config update` (2026-12-13) and chose one file per (server, user) over per-block markers or a local manifest, and a question instead of a flag for older blocks. `~/.ssh/telepy.d/<host>-<tag>.conf` (`tag` = 8 hex of sha256(server URL, user id)); `~/.ssh/config` gets `INCLUDE_DIR_BLOCK` (`Include telepy.d/*.conf`, its own marker, checked apart from `has_include`). Header: `# telepy-managed v1`, `# digest sha256:` (over the text without that line, CRLF ignored), server, `user <id> <name>`, `via`, `scope all|tunnels`, `tunnel <id> <all|ids> <name>` (all-scope: what went in; doctor compares it with the dashboard, `managed::drift`), `exclude <id> <name>` (`remove` under all). Blocks keep the `# >>> telepy` markers so `uninstall` / `doctor` read the file like telepy.conf. **Rules:** an update rewrites the whole file; hosts leave only when the file is this user's on this server, intact (digest), and the credential has no `tunnel_ids` (profile; else install / update refuse: not visible ≠ deleted); a tunnel token is refused; `--check` = 0 current / 1 out of date / 2 can't tell (edited, nothing installed); an edited file is asked about in a terminal (kept as `.bak`), else left alone; `tunnel@account` pins `username_ids` (never sent empty: empty = all) and a lost account is named; `config tidy` refuses a managed file.
- **Reading and writing (after the fifth review):** every file is read through `tidy::lex_line` (OpenSSH's tokeniser: `Key=value`, quotes, comments) into a `View` (complete marked blocks with each `Host` section, hand-written names outside; an unclosed marker counts as hand-written); references (`ProxyJump` hops `user@host:port`, every argument) decide whether a server block is still used; `apply` acts on identities (a removed device's names leave only its own server's `shared` block; a server block is found by file, name and endpoint). The endpoint is kept in the header (`# endpoint`); with no endpoint nothing is proven. The generated body must pass `hosts_in` itself (every device reads as S's) before it is written. The files ssh reads are one include graph (`include_graph`, 8 levels). Backups go to `<config dir>/backups/<name>.bak` (temp + rename), never next to the file, where an `Include telepy.conf*` would read them. Every read file is re-checked before the first write, known_hosts included after it. `ask()` asks only when stdin and stderr are both terminals and the question could be written. The server block's alias is the first of S, `S-<tag>`, `S-<tag>-2`… no other read file uses.
- **`--file` (after the tenth review) runs the same model** (`config_cmd::into_file`): the named file is the current state, S's older hosts in it are replaced by identity (`plan` with replace), anyone else's — hand-written, another server's, a block edited by hand — is left exactly as it is and its name reported; the old marker-by-marker install (`config_into_file`) is gone. A marked block with stray lines before its first `Host` or an `Include`, or a borrowed shared block with either, is unproven. Include paths: `~user/`, `%d %u %%`, `${VAR}`, per-destination tokens (`%n %h …`) scan as `*`, globs part by part with POSIX classes.
- **Reviews:** seventeen codex rounds; the last found nothing serious for realistic configs. **Known and accepted (need a deliberately built config):** a new tunnel named exactly like an old server alias being freed this run is written one run later; `Include */*/*.conf` whose first level is a link and second doesn't exist yet; a telepy.conf linked to an extension-less file in telepy.d; a Windows write cut off mid-truncate (a backup is in `backups/`); no lock file (every write re-reads first).
