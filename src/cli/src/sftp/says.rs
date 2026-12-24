//! 提示底下印出來的：`ls`、`df`、`help`。名稱是裝置給的，全部先拿掉控制字元（`crate::clean`）。純函式。
//! What is printed below the prompt: `ls`, `df`, `help`. Names come from the device, so all of them lose their control
//! characters first (`crate::clean`). Pure.

use std::cmp::Ordering;

use russh_sftp::extensions::Statvfs;
use russh_sftp::protocol::{File, FileAttributes};

use super::words::{Asked, Command, Name, COMMANDS};
use crate::xfer::far::{kind, Kind};
use crate::{clean, color, table, tapi, ui};

/// 欄與欄之間。/ Between two columns.
const GAP: usize = 3;

fn cells(text: &str) -> usize {
    table::width(&tapi::strip_ansi(text))
}

/// 排成好幾欄，先往下再往右，放得下幾欄就幾欄。/ In columns, down first and then across, as many as fit.
pub fn in_columns(names: &[String], width: usize) -> Vec<String> {
    let widths: Vec<usize> = names.iter().map(|n| cells(n)).collect();
    let Some(narrowest) = widths.iter().min() else { return Vec::new() };
    let room = width.saturating_add(GAP);
    let wide = |rows: usize| widths.chunks(rows).map(|c| c.iter().copied().max().unwrap_or(0).saturating_add(GAP)).fold(0usize, usize::saturating_add);
    // 試幾欄，不試幾列：幾萬個名稱時，放得下的也只有幾十欄。/ Numbers of columns are tried, not of rows: with tens of thousands of names it is still only some dozens of columns that can fit.
    let most = room.checked_div(narrowest.saturating_add(GAP)).unwrap_or(1).clamp(1, names.len());
    let rows = (1..=most).rev().map(|columns| names.len().div_ceil(columns)).find(|rows| wide(*rows) <= room).unwrap_or(names.len());
    let columns: Vec<(&[String], &[usize], usize)> = names.chunks(rows).zip(widths.chunks(rows)).map(|(names, widths)| (names, widths, widths.iter().copied().max().unwrap_or(0).saturating_add(GAP))).collect();
    (0..rows)
        .map(|row| {
            let mut out = String::new();
            for (names, widths, room) in &columns {
                let Some(name) = names.get(row) else { break };
                out.push_str(name);
                out.push_str(&" ".repeat(room.saturating_sub(widths.get(row).copied().unwrap_or(0))));
            }
            out.trim_end().to_string()
        })
        .collect()
}

/// 列出來的一筆。/ One thing that is listed.
#[derive(Debug, Clone)]
pub struct Item {
    /// 怎麼寫（資料夾裡的只有名稱，萬用字元找到的帶著路徑）。/ How it is written (a bare name inside a folder, with its path where a wildcard found it).
    pub shown: String,
    pub attrs: FileAttributes,
    /// 裝置自己寫的那一行；沒有就是空的。/ The line the device itself wrote for it; empty without one.
    line: String,
}

impl Item {
    pub fn of(shown: String, attrs: FileAttributes) -> Item {
        Item { shown, attrs, line: String::new() }
    }

    fn folder(&self) -> bool {
        kind(&self.attrs) == Some(Kind::Folder)
    }

    /// 名稱與它是什麼：資料夾 `/`，連結 `@`。/ The name and what it is: `/` for a folder, `@` for a link.
    fn name(&self, colour: bool) -> String {
        let (style, mark) = match kind(&self.attrs) {
            Some(Kind::Folder) => (color::CODE, "/"),
            Some(Kind::Link) => (color::PLAIN, "@"),
            _ => (color::PLAIN, ""),
        };
        color::paint(colour, style, &format!("{}{mark}", clean::line(&self.shown)))
    }

    /// 擁有者與群組的名稱。SFTP 只給號碼，名稱只在裝置寫的那一行裡（`ls -l` 的樣子），而那一行沒有規定的格式：第五欄
    /// 剛好是大小才當它是。
    /// The names of the owner and the group. SFTP gives numbers only; the names are in the line the device wrote (which looks
    /// like `ls -l`), and nothing fixes that line's format: it is taken for that only when its fifth field is the very size.
    fn owners(&self) -> Option<(String, String)> {
        let fields: Vec<&str> = self.line.split_whitespace().collect();
        let [_, _, user, group, size, ..] = fields.as_slice() else { return None };
        (size.parse() == Ok(self.attrs.size?)).then(|| (clean::line(user).into_owned(), clean::line(group).into_owned()))
    }
}

impl From<File> for Item {
    fn from(file: File) -> Item {
        Item { shown: file.filename, attrs: file.attrs, line: file.longname }
    }
}

/// 照名稱排時資料夾在前面；要照時間或大小就整個照那個。/ By name, folders come first; asked for time or size, everything goes by that.
pub fn sort(items: &mut [Item], asked: &Asked) {
    let by_name = |a: &Item, b: &Item| a.shown.as_bytes().cmp(b.shown.as_bytes());
    let order = |a: &Item, b: &Item| -> Ordering {
        if asked.has("t") {
            b.attrs.mtime.cmp(&a.attrs.mtime).then_with(|| by_name(a, b))
        } else if asked.has("S") {
            b.attrs.size.cmp(&a.attrs.size).then_with(|| by_name(a, b))
        } else {
            b.folder().cmp(&a.folder()).then_with(|| by_name(a, b))
        }
    };
    if !asked.has("f") {
        items.sort_by(order);
    }
    if asked.has("r") {
        items.reverse();
    }
}

/// `drwxr-xr-x`；裝置沒說就是 `?`。/ `drwxr-xr-x`; `?` when the device did not say.
fn mode(attrs: &FileAttributes) -> String {
    let Some(mode) = attrs.permissions else { return "?".into() };
    let first = match mode & 0o170_000 {
        0o040_000 => 'd',
        0o120_000 => 'l',
        0o060_000 => 'b',
        0o020_000 => 'c',
        0o010_000 => 'p',
        0o140_000 => 's',
        _ => '-',
    };
    let mut out = String::from(first);
    for (shift, special, lower, upper) in [(6u32, 0o4000, 's', 'S'), (3, 0o2000, 's', 'S'), (0, 0o1000, 't', 'T')] {
        let bits = mode >> shift;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        out.push(match (bits & 1 != 0, mode & special != 0) {
            (true, true) => lower,
            (false, true) => upper,
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    out
}

/// 這台電腦時區的 `2026-12-24 16:24`。/ `2026-12-24 16:24` in this computer's time zone.
fn when(attrs: &FileAttributes) -> String {
    let at = attrs.mtime.and_then(|at| chrono::TimeZone::timestamp_opt(&chrono::Local, i64::from(at), 0).single());
    at.map_or_else(|| "?".into(), |at| at.format("%Y-%m-%d %H:%M").to_string())
}

/// `ls` 印的每一行。/ The lines `ls` prints.
pub fn listing(items: &[Item], asked: &Asked, width: usize, colour: bool) -> Vec<String> {
    if !asked.has("ln") {
        let names: Vec<String> = items.iter().map(|i| i.name(colour)).collect();
        return if asked.has("1") { names } else { in_columns(&names, width) };
    }
    let known = |n: Option<u32>| n.map_or_else(|| "?".into(), |n| n.to_string());
    let rows: Vec<[String; 5]> = items
        .iter()
        .map(|i| {
            let (user, group) = i.owners().filter(|_| !asked.has("n")).unwrap_or_else(|| (known(i.attrs.uid), known(i.attrs.gid)));
            let size = i.attrs.size.map_or_else(|| "?".into(), |n| if asked.has("h") { ui::size(n) } else { n.to_string() });
            [mode(&i.attrs), user, group, size, when(&i.attrs)]
        })
        .collect();
    let widest = |at: usize| rows.iter().filter_map(|r| r.get(at)).map(|c| table::width(c)).max().unwrap_or(0);
    let wide = [widest(0), widest(1), widest(2), widest(3), widest(4)];
    rows.iter()
        .zip(items)
        .map(|([mode, user, group, size, when], item)| {
            let [a, b, c, d, e] = wide;
            let facts = format!("{}  {}  {}  {}{size}  {}", table::pad(mode, a), table::pad(user, b), table::pad(group, c), " ".repeat(d.saturating_sub(table::width(size))), table::pad(when, e));
            format!("{}  {}", color::paint(colour, color::DIM, &facts), item.name(colour))
        })
        .collect()
}

/// 用掉幾成，往上進位（跟 `df` 一樣）。/ How much is used, rounded up as `df` does.
fn used(used: u64, usable: u64) -> String {
    let all = u128::from(used).saturating_add(u128::from(usable));
    let part = u128::from(used).saturating_mul(100);
    if all == 0 { "-".into() } else { format!("{}%", part.div_ceil(all)) }
}

/// `df`：那個磁碟有多大、用了多少、還能放多少。/ `df`: how large that disk is, how much is used, how much still fits.
pub fn disk(v: &Statvfs, inodes: bool, colour: bool) -> String {
    let (headers, row) = if inodes {
        let taken = v.inodes.saturating_sub(v.inodes_free);
        ([ts!("Files at most"), ts!("Used"), ts!("Free"), ts!("Used %")], [v.inodes.to_string(), taken.to_string(), v.inodes_avail.to_string(), used(taken, v.inodes_avail)])
    } else {
        let bytes = |blocks: u64| blocks.saturating_mul(v.fragment_size.max(1));
        let taken = v.blocks.saturating_sub(v.blocks_free);
        ([ts!("Size"), ts!("Used"), ts!("Free"), ts!("Used %")], [ui::size(bytes(v.blocks)), ui::size(bytes(taken)), ui::size(bytes(v.blocks_avail)), used(taken, v.blocks_avail)])
    };
    table::render_styled(&headers, &[row.to_vec()], colour, |_, _| color::PLAIN)
}

// ---------------------------------------------------------------- help

/// 這個指令做什麼。/ What the command does.
fn does(name: Name) -> &'static str {
    match name {
        Name::Ls => ts!("List a folder"),
        Name::Cd => ts!("Go to a folder; alone, back to where you started"),
        Name::Pwd => ts!("Which folder you are in"),
        Name::Get => ts!("Copy to this computer; -r for folders"),
        Name::Put => ts!("Copy to the device; -r for folders"),
        Name::Mkdir => ts!("Make a folder"),
        Name::Rmdir => ts!("Remove an empty folder"),
        Name::Rm => ts!("Remove a file"),
        Name::Rename => ts!("Rename or move; an old file at the new name is replaced"),
        Name::Chmod => ts!("Change permissions, such as 644"),
        Name::Chown => ts!("Change the owner, by number"),
        Name::Chgrp => ts!("Change the group, by number"),
        Name::Ln => ts!("Give a file a second name; -s for a symbolic link"),
        Name::Symlink => ts!("Make a symbolic link, as `ln -s` does"),
        Name::Df => ts!("How full the disk is"),
        Name::Lls => ts!("List a folder here"),
        Name::Lcd => ts!("Go to another folder here; alone, to your home folder"),
        Name::Lpwd => ts!("Which folder this is here"),
        Name::Lmkdir => ts!("Make a folder here"),
        Name::Shell => ts!("Run a command on this computer; `!` alone opens a shell"),
        Name::Help => ts!("This list; `help ls` tells more about one command"),
        Name::Exit => ts!("Leave (Ctrl+D as well)"),
    }
}

/// 一個指令的旗標各是什麼。/ What a command's flags are.
fn flags(name: Name) -> Vec<(&'static str, &'static str)> {
    match name {
        Name::Ls => vec![
            ("-l", ts!("permissions, owner, group, size and time")),
            ("-h", ts!("with -l: sizes in KB, MB, GB")),
            ("-n", ts!("like -l, with the numbers of owner and group")),
            ("-a", ts!("hidden files too")),
            ("-t", ts!("newest first")),
            ("-S", ts!("largest first")),
            ("-r", ts!("the other way round")),
            ("-f", ts!("in the order the device keeps them")),
            ("-1", ts!("one per line")),
        ],
        Name::Get | Name::Put => vec![("-r", ts!("folders, with everything in them")), ("-p", ts!("keep times and permissions"))],
        Name::Ln => vec![("-s", ts!("a symbolic link: it keeps the path as you write it"))],
        Name::Df => vec![("-i", ts!("how many files still fit, instead of bytes"))],
        _ => Vec::new(),
    }
}

/// 全部的指令，照在哪裡做事分組。/ All commands, grouped by where they act.
pub fn help() -> Vec<ui::Group> {
    let part = |title: &str, has: &dyn Fn(Name) -> bool| {
        let mut group = ui::Group::new(title);
        for command in COMMANDS.iter().filter(|c| has(c.name)) {
            group.row(command.usage, does(command.name)).styled(color::PLAIN);
        }
        group
    };
    let copies = |n: Name| matches!(n, Name::Get | Name::Put);
    let here = |n: Name| matches!(n, Name::Lls | Name::Lcd | Name::Lpwd | Name::Lmkdir | Name::Shell);
    let itself = |n: Name| matches!(n, Name::Help | Name::Exit);
    vec![
        part(ts!("Copy"), &copies),
        part(ts!("On the device"), &|n| !copies(n) && !here(n) && !itself(n)),
        part(ts!("On this computer"), &here),
        part(ts!("This prompt"), &itself),
    ]
}

/// 一個指令：怎麼打、做什麼，與每個旗標。兩組分開排，旗標的欄位才不會把說明推到右邊去。
/// One command: how it is typed and what it does, and each of its flags. The two are laid out apart, or the flags' column would push the sentence to the right.
pub fn help_about(command: &'static Command) -> [ui::Group; 2] {
    let mut group = ui::Group::new(command.usage);
    group.row("", does(command.name));
    let mut more = ui::Group::default();
    for (flag, what) in flags(command.name) {
        more.row(flag, what);
    }
    if !command.also.is_empty() {
        more.row(ts!("Also"), command.also.join(", "));
    }
    [group, more]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::words::parse;

    fn asked(line: &str) -> Asked {
        parse(line, false).unwrap().unwrap()
    }

    fn item(name: &str, mode: u32, size: u64, at: u32) -> Item {
        let attrs = FileAttributes { size: Some(size), uid: Some(1000), gid: Some(100), permissions: Some(mode), mtime: Some(at), ..FileAttributes::empty() };
        Item { shown: name.into(), attrs, line: format!("-rw-r--r--    1 pi       users    {size} Dec 24 16:24 {name}") }
    }

    #[test]
    fn names_stand_in_as_many_columns_as_fit() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let five = names(&["app/", "logs/", "site/", "backup.tar.gz", "notes.md"]);
        assert_eq!(in_columns(&five, 80), ["app/   logs/   site/   backup.tar.gz   notes.md"]);
        assert_eq!(in_columns(&five, 30), ["app/    backup.tar.gz", "logs/   notes.md", "site/"]);
        assert_eq!(in_columns(&five, 5), five);
        assert_eq!(in_columns(&names(&["資料", "b", "c"]), 9), ["資料   c", "b"]);
        assert!(in_columns(&[], 80).is_empty());
        // 任何寬度：一個不少，放得下就不超過。/ At any width: none is lost, and nothing is wider than it has to be.
        let many: Vec<String> = (0..97usize).map(|i| "x".repeat(1 + (i * 7) % 23)).collect();
        for width in 1..160 {
            let rows = in_columns(&many, width);
            let mut seen: Vec<&str> = rows.iter().flat_map(|r| r.split_whitespace()).collect();
            let mut all: Vec<&str> = many.iter().map(String::as_str).collect();
            seen.sort_unstable();
            all.sort_unstable();
            assert_eq!(seen, all, "{width}");
            assert!(rows.iter().all(|r| table::width(r) <= width.max(23)), "{width}");
        }
        // 很大的資料夾也馬上排好（以前是名稱數目的平方：六萬個要四十五秒）。/ A very big folder is laid out at once (it used to be the square of the number of names: 45 seconds for sixty thousand).
        let big: Vec<String> = (0..60_000usize).map(|i| format!("file-{i:05}.log")).collect();
        let (begun, rows) = (std::time::Instant::now(), in_columns(&big, 100));
        assert_eq!((rows.len(), rows[0].split_whitespace().count()), (10_000, 6));
        assert!(begun.elapsed().as_secs() < 10, "{:?}", begun.elapsed());
        // 顏色不算寬度。/ Colour takes no room.
        assert_eq!(in_columns(&[color::paint(true, color::CODE, "ab"), "c".into()], 6).len(), 1);
    }

    #[test]
    fn a_listing_is_sorted_as_asked() {
        let all = || vec![item("b.txt", 0o100644, 5, 30), item("zeta", 0o040755, 1, 10), item("a.txt", 0o100644, 9, 20), item("Alpha", 0o040755, 2, 40)];
        for (line, want) in [
            ("ls", "Alpha zeta a.txt b.txt"),
            ("ls -r", "b.txt a.txt zeta Alpha"),
            ("ls -t", "Alpha b.txt a.txt zeta"),
            ("ls -tr", "zeta a.txt b.txt Alpha"),
            ("ls -S", "a.txt b.txt Alpha zeta"),
            ("ls -f", "b.txt zeta a.txt Alpha"),
        ] {
            let mut items = all();
            sort(&mut items, &asked(line));
            assert_eq!(items.iter().map(|i| i.shown.as_str()).collect::<Vec<_>>().join(" "), want, "{line}");
        }
    }

    #[test]
    fn a_long_listing_lines_up_and_cleans_the_names() {
        let mut link = item("current", 0o120777, 4, 0);
        link.line = "something else altogether".into();
        let items = [item("site", 0o042755, 4096, 0), item("run\x1b[2J.sh", 0o104754, 1_234_567, 0), link];
        let lines = |line: &str| listing(&items, &asked(line), 80, false).iter().map(|l| l.split("  ").filter(|p| !p.is_empty()).map(str::trim).filter(|p| !p.starts_with("19")).collect::<Vec<_>>().join("|")).collect::<Vec<_>>();
        assert_eq!(lines("ls -l"), ["drwxr-sr-x|pi|users|4096|site/", "-rwsr-xr--|pi|users|1234567|run[2J.sh", "lrwxrwxrwx|1000|100|4|current@"]);
        assert_eq!(lines("ls -lh")[1], "-rwsr-xr--|pi|users|1.2 MB|run[2J.sh");
        assert_eq!(lines("ls -n")[0], "drwxr-sr-x|1000|100|4096|site/");
        let raw = listing(&items, &asked("ls -l"), 80, false);
        let at = |name: &str| raw.iter().find_map(|l| l.find(name)).unwrap();
        assert_eq!((at("site/"), at("run[2J.sh")), (at("current@"), at("current@")), "the names begin in one column");
        assert_eq!(listing(&items, &asked("ls -1"), 80, false), ["site/", "run[2J.sh", "current@"]);
        let nothing_said = Item::of("x".into(), FileAttributes::empty());
        assert_eq!(listing(&[nothing_said], &asked("ls -l"), 80, false), ["?  ?  ?  ?  ?  x"]);
    }

    #[test]
    fn the_disk_is_told_in_sizes_people_read() {
        let v = Statvfs { block_size: 4096, fragment_size: 1024, blocks: 2_000_000, blocks_free: 700_000, blocks_avail: 500_000, inodes: 1000, inodes_free: 400, inodes_avail: 400, fs_id: 0, flags: 0, name_max: 255 };
        assert_eq!(disk(&v, false, false), "Size    Used    Free      Used %\n1.9 GB  1.2 GB  488.3 MB  73%\n");
        assert_eq!(disk(&v, true, false), "Files at most  Used  Free  Used %\n1000           600   400   60%\n");
        assert_eq!([used(0, 0), used(1, 1_000_000), used(5, 0)], ["-", "1%", "100%"]);
    }

    /// 每個指令都說得出做什麼；每個收的旗標都有說明，系統的 `sftp` 收而這裡沒有意思的除外。/ Every command says what it does, and every flag it takes is explained, but for those taken only because the system's `sftp` takes them.
    #[test]
    fn help_leaves_nothing_out() {
        let shown = ui::render(&help(), false);
        for command in COMMANDS {
            assert!(shown.contains(command.usage) && !does(command.name).is_empty(), "{}", command.word);
            let said: String = flags(command.name).iter().map(|(f, _)| f.trim_start_matches('-')).collect();
            for flag in command.flags.chars().filter(|f| !matches!((command.name, f), (Name::Get | Name::Put, 'R' | 'P') | (Name::Df, 'h'))) {
                assert!(said.contains(flag), "{} -{flag}", command.word);
            }
            assert!(said.chars().all(|f| command.flags.contains(f)), "{}", command.word);
        }
        let ls: String = help_about(super::super::words::find("ls").unwrap()).iter().map(|g| ui::render(std::slice::from_ref(g), false)).collect();
        assert!(ls.starts_with("ls [-1afhlnrSt] [<path>]\n  List a folder\n  -l    permissions") && ls.ends_with("  Also  dir\n"), "{ls}");
    }
}
