//! `telepy --help` 的排版。三件事：
//! 1. 說明照終端機的寬度折行（clap 的 `wrap_help`），最寬 100 格——以前完全不折，終端機從字中間硬切。
//! 2. 最上層的指令清單照用途分組（[`GROUPS`]），每個指令一句短說明；完整的說明在 `telepy <指令> --help` 最上面。
//! 3. 全域選項（`--server`、`--token`…）在每個子指令的說明裡自成一區（[`GLOBAL`]），不再跟子指令自己的選項交錯。
//!
//! How `telepy --help` is laid out. Three things:
//! 1. Help wraps to the terminal's width (clap's `wrap_help`), 100 cells at most — it used not to wrap at all, so the
//!    terminal cut lines in the middle of words.
//! 2. The top-level command list is grouped by purpose ([`GROUPS`]), one short line per command; the full description
//!    is at the top of `telepy <command> --help`.
//! 3. The global options (`--server`, `--token`…) get a section of their own in every subcommand's help ([`GLOBAL`])
//!    instead of being mixed in with the subcommand's own options.

use std::fmt::Write as _;

use clap::Command;

use crate::{color, lang, table, ui};

/// 最上層指令的分組，順序就是說明裡的順序。每個看得到的指令都要在其中一組（測試會檢查）。
/// The top-level commands by group, in the order the help shows them. Every visible command is in exactly one (tested).
pub const GROUPS: &[(&str, &[&str])] = &[
    ("Sign-in", &["login", "logout", "whoami", "password", "mfa", "admin", "api"]),
    ("Devices", &["ls", "status", "ssh", "exec", "run", "snippets", "keys", "share", "join", "rejoin", "rm"]),
    ("Files", &["cp", "scp", "sftp", "rsync"]),
    ("Network", &["forward", "vpn", "vpn-service", "proxy", "lan", "browse"]),
    ("Sessions", &["sessions", "recordings"]),
    ("This computer", &["config", "language", "completions", "doctor", "update", "uninstall"]),
    ("Help", &["examples", "help"]),
];

/// 全域選項那一區的標題。/ The heading of the global options' section.
pub const GLOBAL: &str = "Global options";

/// 清單裡一句短說明最多幾格：80 格的終端機上，每個指令剛好一行。
/// How long a command's one-line summary may be: on an 80-column terminal every command then takes exactly one line.
pub const SUMMARY_MAX: usize = 62;

/// 說明折到幾格：終端機的寬度（clap 也是這樣找的：標準輸出、標準錯誤、標準輸入，再來 `COLUMNS`），最多 100。
/// How wide help is wrapped: the terminal's width (found the way clap finds it: stdout, stderr, stdin, then `COLUMNS`),
/// 100 at most.
pub fn width() -> usize {
    let tty = terminal_size::terminal_size().map(|(w, _)| usize::from(w.0)).filter(|w| *w > 0);
    ui::columns_from(tty, |k| std::env::var(k).ok()).min(ui::PROSE_MAX)
}

/// 把 clap 的指令排成上面說的樣子。/ Arrange clap's command as described above.
pub fn arrange(cmd: Command, width: usize) -> Command {
    let header = cmd.get_styles().get_header().to_owned();
    let list = command_list(&cmd, width);
    let more = format!("{}{}{}", color::DIM.render(), ts!("More: telepy <command> --help · telepy examples"), color::DIM.render_reset());
    let template = format!("{{before-help}}{{about-with-newline}}\n{{usage-heading}} {{usage}}\n\n{list}\n{}{}{}\n{{options}}\n\n{more}", header.render(), ts!("Options:"), header.render_reset());
    cmd.max_term_width(ui::PROSE_MAX).help_template(template)
}

/// 分好組的指令清單：組名、底下每個指令與它的短說明（太長就在自己那一欄折行）。不在任何一組的指令歸到 Other，
/// 不會因為忘了分組就從說明裡消失。
/// The grouped command list: a group's name, then its commands with their summaries (wrapped inside their own column
/// when too long). A command that is in no group lands under Other, so it never drops out of the help by being forgotten.
pub fn command_list(cmd: &Command, width: usize) -> String {
    let (header, literal) = (cmd.get_styles().get_header().to_owned(), cmd.get_styles().get_literal().to_owned());
    // `help` 是 clap 在 build 時才加的子指令；這裡自己補上同一句。/ clap only adds `help` when it builds; say the same here.
    let mut subs: Vec<(String, String)> = cmd.get_subcommands().filter(|s| !s.is_hide_set()).map(|s| (s.get_name().to_string(), s.get_about().map(|a| a.to_string()).unwrap_or_default())).collect();
    if !subs.iter().any(|(n, _)| n == "help") {
        subs.push(("help".to_string(), ts!("This list, or the help of the command you name").to_string()));
    }
    let name_w = subs.iter().map(|(n, _)| table::width(n)).max().unwrap_or(0);
    let room = width.saturating_sub(name_w.saturating_add(2).saturating_add(2)).max(16);
    let grouped: Vec<&str> = GROUPS.iter().flat_map(|(_, names)| names.iter().copied()).collect();
    let other: Vec<&str> = subs.iter().map(|(n, _)| n.as_str()).filter(|n| !grouped.contains(n)).collect();
    let mut out = String::new();
    for (title, names) in GROUPS.iter().copied().chain(std::iter::once(("Other", other.as_slice()))) {
        let rows: Vec<&(String, String)> = names.iter().filter_map(|n| subs.iter().find(|(name, _)| name == n)).collect();
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{}{}{}{}", header.render(), lang::get(title), ts!(":"), header.render_reset());
        for (name, about) in rows {
            let pad = " ".repeat(name_w.saturating_sub(table::width(name)));
            for (i, line) in ui::wrap(about, room).iter().enumerate() {
                if i == 0 {
                    let _ = writeln!(out, "  {}{name}{}{pad}  {line}", literal.render(), literal.render_reset());
                } else {
                    let _ = writeln!(out, "  {}  {line}", " ".repeat(name_w));
                }
            }
        }
        out.push('\n');
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        crate::tapi::strip_ansi(text)
    }

    /// 每個看得到的指令剛好在一組裡；組裡沒有不存在或隱藏的指令。/ Every visible command is in exactly one group; no group names a missing or hidden one.
    #[test]
    fn every_command_is_in_exactly_one_group() {
        let cmd = crate::command();
        let visible: Vec<String> = cmd.get_subcommands().filter(|s| !s.is_hide_set()).map(|s| s.get_name().to_string()).collect();
        let mut grouped: Vec<&str> = GROUPS.iter().flat_map(|(_, names)| names.iter().copied()).collect();
        let n = grouped.len();
        grouped.sort();
        grouped.dedup();
        assert_eq!(grouped.len(), n, "a command is listed twice");
        for name in &visible {
            assert!(grouped.contains(&name.as_str()), "`{name}` is in no group of help::GROUPS");
        }
        for name in grouped {
            assert!(name == "help" || visible.iter().any(|v| v == name), "help::GROUPS names `{name}`, which is not a visible command");
        }
        assert!(!plain(&command_list(&cmd, 100)).contains("Other:"));
    }

    /// 清單裡的短說明夠短（80 格的終端機上一行一個指令）、沒有句點、沒有會被 clap 當成模板標籤的大括號。
    /// The summaries are short (one line per command on an 80-column terminal), end without a full stop, and carry no
    /// brace clap's template would read as a tag.
    #[test]
    fn summaries_are_one_short_line() {
        fn check(cmd: &Command, path: &str) {
            for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set()) {
                let here = format!("{path} {}", sub.get_name());
                let about = sub.get_about().map(|a| a.to_string()).unwrap_or_default();
                assert!(!about.is_empty(), "`{here}` has no summary");
                assert!(table::width(&about) <= SUMMARY_MAX, "`{here}`: the summary is {} cells, more than {SUMMARY_MAX}: put the detail in a second paragraph\n  {about}", table::width(&about));
                assert!(!about.ends_with('.') && !about.contains('{') && !about.contains('}'), "`{here}`: {about}");
                check(sub, &here);
            }
        }
        check(&crate::command(), "telepy");
    }

    /// 每一行都不超過給的寬度，指令的說明對齊成一欄。/ No line is wider than asked, and the summaries share one column.
    #[test]
    fn the_command_list_fits_the_width() {
        let cmd = crate::command();
        for width in [40usize, 60, 80, 100] {
            let text = plain(&command_list(&cmd, width));
            assert!(text.lines().all(|l| table::width(l) <= width), "{width}:\n{text}");
        }
        let text = plain(&command_list(&cmd, 80));
        assert!(text.starts_with("Sign-in:\n  login        "), "{text}");
        let column = |line: &str| line.find("Sign in:").or_else(|| line.find("List tunnels")).map(|i| table::width(&line[..i]));
        let cols: Vec<usize> = text.lines().filter_map(column).collect();
        assert!(cols.len() == 2 && cols[0] == cols[1], "{cols:?}\n{text}");
        // 80 格時一個指令一行。/ At 80 columns one line per command.
        let commands = GROUPS.iter().map(|(_, n)| n.len()).sum::<usize>();
        assert_eq!(text.lines().filter(|l| l.starts_with("  ")).count(), commands, "{text}");
    }

    /// 整份說明（最上層與每個子指令，`-h` 與 `--help`）在 60、80、100 格都沒有一行超過寬度：都折在空白處。
    /// The whole help (the top level and every subcommand, `-h` and `--help`) has no line wider than the terminal at
    /// 60, 80 and 100 columns: everything wraps at blanks.
    #[test]
    fn help_never_runs_past_the_terminal() {
        fn walk(cmd: &mut Command, width: usize, path: &str) {
            for long in [false, true] {
                let text = if long { cmd.render_long_help() } else { cmd.render_help() }.to_string();
                for line in text.lines() {
                    // 範例裡的指令不折（要能整行複製）。/ Example commands are never wrapped (they must copy whole).
                    if line.trim_start().starts_with("$ ") {
                        continue;
                    }
                    assert!(table::width(line) <= width, "`{path}` {} at {width}: {line:?}", if long { "--help" } else { "-h" });
                }
            }
            let names: Vec<String> = cmd.get_subcommands().filter(|s| !s.is_hide_set()).map(|s| s.get_name().to_string()).collect();
            for name in names {
                if let Some(sub) = cmd.find_subcommand_mut(&name) {
                    walk(sub, width, &format!("{path} {name}"));
                }
            }
        }
        for width in [60usize, 80, 100] {
            let mut cmd = crate::examples::attach(arrange(<crate::Cli as clap::CommandFactory>::command(), width), width).term_width(width);
            cmd.build();
            walk(&mut cmd, width, "telepy");
        }
    }

    /// 全域選項在子指令的說明裡自成一區，排在子指令自己的選項後面。/ The global options have their own section, after the subcommand's own.
    #[test]
    fn global_options_have_their_own_section() {
        let mut cmd = crate::command().term_width(100);
        cmd.build();
        let vpn = cmd.find_subcommand_mut("vpn").unwrap().render_help().to_string();
        let (own, global) = vpn.split_once("Global options:").expect("a Global options section");
        assert!(own.contains("--all") && own.contains("--check") && !own.contains("--server") && !own.contains("--plain"), "{vpn}");
        for flag in ["--server", "--token", "--token-file", "--color", "--plain"] {
            assert!(global.contains(flag), "{flag} is a global option\n{vpn}");
        }
        // 最上層只有一區 Options。/ The top level has one Options section.
        let root = cmd.render_help().to_string();
        assert!(root.contains("Options:") && !root.contains("Global options:") && root.contains("--server"), "{root}");
    }
}
