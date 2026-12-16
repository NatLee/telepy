---
paths:
  - "src/cli/src/config_cmd.rs"
  - "src/cli/src/managed/read.rs"
  - "src/cli/src/sshcfg.rs"
  - "src/cli/src/managed/blocks.rs"
  - "src/cli/src/managed/include.rs"
  - "src/cli/src/managed/mod.rs"
  - "src/cli/src/managed/plan.rs"
  - "src/cli/src/managed/tests.rs"
---

# Telepy's form of a block

A part of `cli-config.md`, which loads with every file of its area and lists the other parts. S is the server's `server.alias` (header `# alias`); the identity model is in `cli-config-model.md`.

- **Telepy's form (after the eleventh review):** a device, shared or server section counts only when it holds nothing but the keywords the backend writes (`sshcfg::CLIENT_CONFIG_KEYWORDS`, plus `ServerAliveInterval`), each once, and no `Include` (`telepy_form`) — a line of your own (`IdentityFile`, `LocalForward`, a `ProxyJump`) makes it unproven and it is never replaced. The server block's alias also avoids names unproven blocks jump through (`Host.jump`), so writing it never turns them "proven" on the next run. A name held by an older S host goes only to that host's identity (it wins over the new file's previous owner), so a take-over settles in one run. `--file` reads its own includes too and refuses a managed file; `~user/` comes from `/etc/passwd`, `%u` falls back to the home's last part. `telepy_form` is per part: a device or shared section never holds `ServerAliveInterval` and its `ProxyCommand` is only `ssh -W %h:%p <host>`; a server section's `ProxyCommand` is only telepy's carrier. Every shared block listing a device must be in that form. Only `ProxyJump` / `ProxyCommand` arguments count as references (a `HostKeyAlias` holding the same text doesn't). `--file` on a file `~/.ssh/config` reaches also reads `~/.ssh/config` and its whole include graph. A server section's `ProxyCommand` must be one of Telepy's three carriers argument by argument (`carrier_form`: the CLI's `_carrier`, the web's `telepy-carrier`, the older `telepy-ws.py`), never a wrapper. A name is free for the server block only if no read file defines or references it (`references`: `ProxyJump` / `ProxyCommand` arguments). `--file` decides whether `~/.ssh/config` reads the target by matching Include patterns (`include_patterns` + `pattern_matches`, so a target that doesn't exist yet counts), and follows the target's own `Include ~/.ssh/config`. Values are part of Telepy's form: every value but `ProxyCommand` is one word, `Compression yes`, `UserKnownHostsFile ~/.ssh/telepy_known_hosts`, `StrictHostKeyChecking yes|accept-new|no`, a numeric `Port`, `ServerAliveInterval 30`, the server hop's `User telepy`. `remove` never guesses by name: blocks that don't tell their tunnel only lose the header line. Include patterns and targets are compared with `.` / `..` resolved lexically. `StrictHostKeyChecking` is `yes|accept-new` for a device, `yes|no` for the server hop. Globs skip hidden names like ssh's; `--file` reach expands pattern folders to the real ones (a link at any level), ignores case on macOS / Windows, and recomputes its file graph before writing.
