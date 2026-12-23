---
paths:
  - "src/cli/tr/**"
  - "src/cli/src/lang/**"
  - "src/cli/locales/**"
---

# The CLI in three languages

Covers: How the telepy CLI speaks English, zh-TW and ja: which language, adding and translating a sentence, counts, the checks, what stays English.

A part of `cli.md`, which loads with every file of its area and lists the other parts.

- **Why (the owner, 2026-12-23):** beginners should be able to read `--help`, `telepy examples` and the errors, and know from an error what to do next. The language follows the computer, can be chosen (`telepy language`), and is asked once at the first sign-in, saying it can be changed later. A terminal that cannot show Chinese must never get it: it stays in English.
- **The English sentence is the key.** `tr!("Signed in to {server}.")` / `ts!("…")` (no values, `&'static str`) stay readable where they are; `src/cli/locales/<subject>.json` holds `{ "English": { "zh-TW": "…", "ja": "…" } }`. `{}` is `{0}` in the key, `{x:>5}` is `{x}`; the values arrive already formatted, so a translation may move them, never format them. A new locale file goes into `lang::FILES`. `locales/examples.json` is **generated** from the web's dictionaries (`UPDATE_CLI_EXAMPLES=1 node --test src/lib/cliExamples.test.ts` in `src/frontend`): change the web's text, not that file.
- **`src/cli/tr` is a crate of its own because a proc macro must be one;** it has no dependencies on purpose (syn / quote would be the CLI's slowest build step). `text.rs` is shared with the CLI's tests through `#[path]`, so what the macro takes for the key and what the check looks for cannot differ.
- **Which language (`lang/choose.rs` `decide`, a table in `lang/tests.rs`), first that holds:** a script gets English (stdout or stderr is no terminal, `--plain`, `--json`; `_carrier` is judged by stderr alone, its stdout is ssh's data) → `TELEPY_LANG` → a terminal that may not show Chinese gets English → `prefs.json` `language` → the computer's. Decided once in `main`, before clap parses, because `--help` needs it. Never one stream in Chinese and the other in English in the same run.
- **Can the terminal show it (`Terminal::shows`):** the charset must be UTF-8 (a Mac that sets none counts as UTF-8), `TERM` not `linux` / `dumb`; on Windows a terminal known to draw everything (Windows Terminal, VS Code…) or a system code page of that language. Missing glyphs in the font cannot be detected: the menu shows each language in its own letters for the eye, and says in plain ASCII how to come back.
- **`prefs.json` `language`:** absent = never asked nor told; `auto`, `en`, `zh-TW`, `ja`. `lang::ask::at_login` asks only on a real terminal, never with `CI`, `--with-token` or over a pipe; `noted_after_update` tells an existing user once.
- **`lang::READY`** is the switch: until `--help`, the examples and the errors are all translated, only `TELEPY_LANG` shows translations, nobody is asked or told, and `language` is in debug builds only (hidden is not enough: clap suggests hidden commands to whoever types `telepy lang`).
- **Counts are a `Noun` (`lang/noun.rs`), not `"s"` glued on:** `noun::HOST.count(n)`; Chinese and Japanese have counters (條, 台, 本) and no plural.
- **What stays English:** commands, flags, paths, scopes, `<tunnel>`; the script format to the letter; what the server says; sample output (`telepy examples --output`); completion descriptions. 通道 for a tunnel, never 隧道; other words as in `src/frontend/src/locales/{zh-TW,ja}`.
- **Never compare against a text that is translated:** colour a table's cell or pick a branch by the value, not by the words printed (`cmd/lan.rs` and `cmd/ssh.rs` did).
- **Wrapping:** clap and the old `ui::atoms` broke at blanks only, so a Chinese paragraph was one word. `ui::may_break` breaks between CJK characters, never before 。，）」ー or after （「. Only while telepy speaks zh-TW or ja: an English sentence breaks at blanks alone, so it stays what it was even with a Chinese device name in it. What belongs to the character before it (a closing backtick or quote, a combining mark, an emoji joined with ZWJ) stays with it, and so does a Chinese name in a command after a colon.
- **The checks (`cargo test --lib lang::`)** read the crate's source: every sentence has zh-TW and ja, none is left over, placeholders, `` `commands` `` and `--flags` are the same, no mainland wording. Sentences not in the macro yet are counted per file in `locales/unwrapped.json`, and the count only goes down (`TELEPY_UNWRAPPED=1` prints them, `TELEPY_UNWRAPPED_UPDATE=1` rewrites the file). `TELEPY_MISSING_OUT=<file>` writes what still needs translating.
- **Tests that read the CLI's words set `TELEPY_LANG=en`** (`tests/picker.rs` `command()`): the developer's Mac is not in English.
