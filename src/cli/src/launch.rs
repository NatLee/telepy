//! 單獨打 `telepy`、後面什麼都沒有：在終端機上是一張可以選的指令清單（方向鍵、打字搜尋），選了有子指令的再選一層，選到
//! 的那條指令就照打出來的樣子跑——它還缺「哪一台」之類的，後面的選單（`cmd/choose.rs`）接著問。Esc 回上一層；在最上層
//! 按 Esc 就照舊印出整份說明。不能問的地方（管線、`--plain`、CI）這裡的東西都不跑：`telepy` 印的說明與結束碼一字不差。
//! `--help` 與 `telepy help` 一直都是純文字：說明要能往上捲、複製、接管線。
//!
//! `telepy` alone, with nothing after it: on a terminal it is a list of the commands to pick from (arrows, typing
//! searches); one that has subcommands asks one level further, and the command arrived at runs as if it had been typed —
//! whatever it still lacks ("which device") is asked by the menus that follow (`cmd/choose.rs`). Esc goes back a level;
//! at the top it prints the whole help, as before. Where nobody can be asked (a pipe, `--plain`, CI) nothing here runs:
//! the help `telepy` prints and its exit code are what they were, to the letter. `--help` and `telepy help` stay plain
//! text always: help has to scroll back, copy and pipe.

use std::sync::OnceLock;

use anyhow::Result;
use clap::Command;

use crate::lang::{self, noun};
use crate::pick::{self, Cell, List, Row, Words};
use crate::{color, help};

/// 從清單選出來的那一行（`telepy` 後面的字）；沒經過清單就是空的。/ The line picked from the list (the words after `telepy`); unset when the list wasn't used.
static PICKED: OnceLock<Vec<String>> = OnceLock::new();

/// 這次執行「打」了什麼：從清單選出來的那一行，不然就是真的命令列。印可以照打的指令時用。
/// What this run was "typed" as: the line picked from the list, else the real command line. For printing a command that
/// can be typed again.
pub fn typed() -> Vec<String> {
    PICKED.get().cloned().unwrap_or_else(|| std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect())
}

/// 清單的一層。/ One level of the list.
#[derive(Debug, Default)]
pub struct Level {
    /// 每一列選了之後是哪個字（None = 就跑這個指令本身，不加子指令）。/ The word each row stands for (None = this command as it is, no subcommand).
    pub words: Vec<Option<String>>,
    pub rows: Vec<Row>,
    /// 分組的標題：在第幾列前面、寫什麼（最上層才有）。/ Group headings: before which row, the text (the top level only).
    pub headings: Vec<(usize, String)>,
}

/// 這個指令底下的那一層：最上層照說明的分組與順序，分組寫成標題；其他的照定義的順序。
/// The level under this command: the top one in the groups and order of the help, each group under its heading; the others in the order they are defined.
pub fn level(cmd: &Command, top: bool) -> Level {
    let cell = |text: String| Cell { text, style: color::DIM, right: false };
    let about = |c: &Command| c.get_about().map(|a| a.to_string()).unwrap_or_default();
    let visible: Vec<&Command> = cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help").collect();
    let mut out = Level::default();
    // 打分組的名字也找得到它底下的指令。/ Typing a group's name finds the commands under it too.
    let push = |out: &mut Level, word: Option<String>, name: String, summary: String, group: &'static str| {
        out.words.push(word);
        out.rows.push(Row { name, cells: vec![cell(summary.clone())], words: vec![summary, lang::get(group).to_string()], enabled: true, ..Row::default() });
    };
    if top {
        // 跟說明一樣的分組與順序；沒分到組的排最後，不會因為忘了分組就選不到。/ The groups and the order of the help; one in no group comes last, so forgetting to group it never hides it.
        let grouped: Vec<&str> = help::GROUPS.iter().flat_map(|(_, names)| names.iter().copied()).collect();
        let named = |name: &str| visible.iter().find(|s| s.get_name() == name).copied();
        let other: Vec<&str> = visible.iter().map(|s| s.get_name()).filter(|n| !grouped.contains(n)).collect();
        for (group, names) in help::GROUPS.iter().copied().chain(std::iter::once(("Other", other.as_slice()))) {
            let subs: Vec<&Command> = names.iter().filter_map(|n| named(n)).collect();
            if !subs.is_empty() {
                out.headings.push((out.rows.len(), lang::get(group).to_string()));
            }
            for sub in subs {
                push(&mut out, Some(sub.get_name().to_string()), sub.get_name().to_string(), about(sub), group);
            }
        }
    } else {
        // 不加子指令也能跑的（`telepy keys` = 列出金鑰）：第一列就是它自己。/ One that runs without a subcommand (`telepy keys` lists the keys): itself is the first row.
        if !cmd.is_subcommand_required_set() {
            push(&mut out, None, cmd.get_name().to_string(), ts!("as it is, with nothing more").to_string(), "");
        }
        for sub in &visible {
            push(&mut out, Some(sub.get_name().to_string()), format!("{} {}", cmd.get_name(), sub.get_name()), about(sub), "");
        }
    }
    out
}

/// 這個指令選了之後還要再選一層子指令嗎。/ Whether picking this command leads to another level, its subcommands.
fn deeper(cmd: &Command) -> bool {
    cmd.get_subcommands().any(|s| !s.is_hide_set() && s.get_name() != "help")
}

/// 一路選到一條指令；回傳 `telepy` 後面的字。在最上層取消就是 None。先問 [`pick::may_ask`]。
/// Pick down to one command; returns the words after `telepy`. None when cancelled at the top. Ask [`pick::may_ask`] first.
pub fn choose(root: &Command) -> Result<Option<Vec<String>>> {
    let mut path: Vec<String> = Vec::new();
    loop {
        let here = path.iter().try_fold(root, |c, word| c.find_subcommand(word));
        let Some(here) = here else { return Ok(None) };
        let Level { words, rows, headings } = level(here, path.is_empty());
        let title = if path.is_empty() { ts!("What would you like to do?").to_string() } else { tr!("telepy {}: choose what to do", path.join(" ")) };
        let said = Words { title, hint: ts!("type to search"), enter: ts!("choose"), noun: noun::COMMAND, none_enabled: "" };
        // 最上層按 Esc 是印出整份說明；底下的是回上一層。/ Esc at the top prints the whole help; below it goes back a level.
        let list = List::new(said, rows).ranked().headed(headings).esc(if path.is_empty() { ts!("help") } else { ts!("back") });
        let at = match pick::pick_from(list) {
            Ok(at) => at,
            // Esc：回上一層；已經在最上層就是不選了（印出說明）。Ctrl+C 是別的錯誤，往外傳：在哪一層都是離開。
            // Esc: back one level; at the top it means no pick (the help is printed). Ctrl+C is another error and goes on out: it leaves at whatever level.
            Err(e) if e.downcast_ref::<pick::Back>().is_some() => {
                if path.pop().is_none() {
                    return Ok(None);
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        match words.get(at) {
            Some(Some(word)) => {
                path.push(word.clone());
                let leaf = here.find_subcommand(word).is_none_or(|sub| !deeper(sub));
                if leaf {
                    return Ok(Some(path));
                }
            }
            // 就跑這個指令本身。/ This command as it is.
            Some(None) => return Ok(Some(path)),
            None => return Ok(None),
        }
    }
}

/// 記下選出來的那一行，之後印指令時當成打的字。/ Remember the picked line: what later prints of the command take as typed.
pub fn remember(words: &[String]) {
    let _ = PICKED.set(words.to_vec());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_level_lists_every_visible_command_once_in_the_order_of_the_help() {
        let root = crate::command();
        let Level { words, rows, headings } = level(&root, true);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        let wanted: Vec<&str> = help::GROUPS.iter().flat_map(|(_, names)| names.iter().copied()).filter(|n| *n != "help").collect();
        assert_eq!(names, wanted);
        assert!(words.iter().zip(&names).all(|(w, n)| w.as_deref() == Some(*n)));
        // 每一列有一句說明，打分組的名字也找得到；分組寫成標題，在它第一個指令前面。
        // Each row has its summary, and typing the group finds it; a group is a heading before its first command.
        let ssh = rows.iter().find(|r| r.name == "ssh").unwrap();
        assert_eq!(ssh.cells[0].text, "A shell or one command on a device, with your system's ssh");
        assert!(ssh.words.contains(&"Devices".to_string()));
        assert_eq!(headings.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), help::GROUPS.iter().map(|(group, _)| *group).collect::<Vec<_>>());
        assert_eq!(headings.iter().map(|(at, _)| names[*at]).collect::<Vec<_>>(), ["login", "ls", "cp", "forward", "sessions", "config", "examples"]);
        assert!(rows.iter().all(|r| r.enabled && !r.cells[0].text.is_empty()), "every command has a summary");
        assert!(!names.contains(&"dig") && !names.iter().any(|n| n.starts_with('_')), "hidden commands stay hidden");
    }

    #[test]
    fn a_command_with_subcommands_asks_one_level_further() {
        let root = crate::command();
        let of = |name: &str| level(root.find_subcommand(name).unwrap(), false);
        // 一定要子指令的：只列子指令。/ One that needs a subcommand: only they are listed.
        let Level { words, rows, headings } = of("lan");
        assert!(words.iter().all(Option::is_some) && rows.iter().any(|r| r.name == "lan wake") && rows.iter().all(|r| r.name.starts_with("lan ")) && headings.is_empty());
        // 不加也能跑的：第一列是它自己。/ One that runs without: itself is the first row.
        let Level { words, rows, .. } = of("keys");
        assert_eq!((words[0].clone(), rows[0].name.as_str()), (None, "keys"));
        assert!(rows.iter().any(|r| r.name == "keys check"));
        for (name, more) in [("ls", false), ("ssh", false), ("lan", true), ("config", true), ("keys", true), ("sessions", true), ("admin", true), ("examples", false)] {
            assert_eq!(deeper(root.find_subcommand(name).unwrap()), more, "{name}");
        }
        // 兩層深的（`admin users approve`）一層一層走得到。/ One two levels down (`admin users approve`) is reached level by level.
        let users = root.find_subcommand("admin").and_then(|a| a.find_subcommand("users")).unwrap();
        assert!(deeper(users) && level(users, false).rows.iter().any(|r| r.name == "users approve"));
    }
}
