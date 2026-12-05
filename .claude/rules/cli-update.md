---
paths:
  - "src/cli/src/update.rs"
  - "src/cli/tests/update.rs"
  - "src/cli/src/ui.rs"
---

- **`telepy update` and the daily release check** (split out of the CLI bullet in `cli.md`): `update [--check] [--to <version>]` — `src/cli/src/update.rs`, pure helpers unit-tested + `src/cli/tests/update.rs` against a fake release server: latest tag from the `<releases>/latest` redirect, this platform's archive from `<releases>/download/<tag>/`, SHA-256 from `SHA256SUMS`, then write beside → (Unix: hard-link the old, one rename over it, so the path is never empty; Windows: move aside, then in) → `--version` in its own process group (a terminal Ctrl+C hits the whole foreground group and would fake a broken binary) → roll back on failure; a terminal gets `ui::with_progress` (bar width fixed per terminal width + total, `back_over` climbs over a line the terminal folded on resize, "no data for N s" after 3 s) and `update::interrupt` (signals registered before returning; Ctrl+C before the swap exits 130 "Nothing was changed", during it waits for the swap; verified by a pty fuzz); cargo / Homebrew installs refused with the right command; Windows leaves `.telepy-old-*` for the next run). Release builds (`TELEPY_VERSION` stamped) also check once a day in a background thread (2 s timeout, cache `update-check.json` in the config dir, only with stderr a terminal, not with `CI` or `TELEPY_NO_UPDATE_CHECK`) and print one line after a successful command; `TELEPY_RELEASES_URL` = a mirror.
