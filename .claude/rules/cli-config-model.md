---
paths:
  - "src/cli/src/config_cmd.rs"
  - "src/cli/src/managed/blocks.rs"
  - "src/cli/src/managed/header.rs"
  - "src/cli/src/managed/include.rs"
  - "src/cli/src/managed/read.rs"
  - "src/cli/src/managed/tests.rs"
  - "src/cli/src/managed/mod.rs"
  - "src/cli/src/managed/plan.rs"
  - "src/cli/tests/e2e.rs"
---

# The identity model

A part of `cli-config.md`, which loads with every file of its area and lists the other parts.

- **The model (the owner: 「歸納邏輯做正規化，而非一直補洞」, after three review rounds of patches):** identity is never guessed from a name. S = the server's `server.alias` (header `# alias`). S's server block = a Telepy-marked block in the same file whose `HostName` / `Port` equal this server's SSH endpoint (`managed::endpoint`; the alias may be the legacy shared one; with no answer this time, any marked block S's devices jump through); S's device = a Telepy-marked block holding exactly one `Host`, `HostKeyAlias S-device-<id>`, jumping through S's server block in the same file — identity (tunnel, the block's own `User`, the web's `shared` block counted; never ssh's effective `User`: identity is what the block was written for); a copied, edited or stuffed block is other; everything else — hand-written, another server's, another person's telepy.d file, unproven — is other: never touched, it only holds names. The current state is `hosts_in` over every file ssh may read (~/.ssh/config, telepy.conf when any `Include` may reach it — `reads_telepy_conf`, conditional ones too — telepy.d/*, and every file your own `Include`s reach, `included_files`, as other). `plan()` has one set of rules: only proven S hosts leave; afterwards each name (ssh matches case-sensitively, measured) is defined once, since ssh merges same-name hosts option by option (measured); an older host goes on delete-all, or on replace once its identity is written; a wanted host is written when its name isn't held by other or a kept older host (previous owner wins among wanted); the replace set shrinks from all to the greatest fixed point. `apply()` cuts the removed blocks, their names from every `shared` block, and an S server block no line in any other read file names (the new file's lines don't count: it has its own). The previous owner of a name may be in the new file or an older S host. `changes()` pairs by identity, so swapped names are two renames. A file from before `# alias` gets S back from its blocks (`infer_alias`). Before any write every file read is checked unchanged. Every review finding is a row of `the_plan_follows_one_set_of_rules`; a second plan after applying must be empty (a rerun after an interruption converges). The terminal question picks the policy (replace / delete all / keep; no terminal, EOF, an unknown answer or a question that couldn't be written = keep; `--take-over` = replace). `answer()` takes only complete API answers (ssh config, a block per listed host, the server block with devices, every device's tunnel). The server block keeps alias S unless another file has that `Host`, then `S-<tag>` (`rehome`). known_hosts is merged, never rewritten (ssh's own `accept-new` keys live there). Writes: every file read first, re-read before each write (changed meanwhile = stop), backups via `write_backup` (`<name>.bak`, a link there removed first), new file → ~/.ssh/config → telepy.conf; a dangling-link config is refused; Windows writes in place (ACLs). `--check` = 2 for any error but 401/403 (wrapped in `run_command`), `SignInGone` = 3. `uninstall` keep = carrier hop out + `managed::reseal`, remove = the files and the folder when empty.
