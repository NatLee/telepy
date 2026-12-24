//! `telepy rsync` 的參數：哪些是路徑、哪一側在裝置上、這次能不能畫進度。純函式。
//! `telepy rsync`'s arguments: which are paths, which side is on the device, and whether this run can have a progress picture. Pure.

use std::path::Path;

use anyhow::{bail, Result};

use crate::lang::noun;
use crate::{clean, target, ui};

/// rsync 的選項裡另外吃一個值的（`--exclude node_modules`、`-f '- *.log'`）：那個值不是路徑，不能當成遠端那一側。
/// 寫成 `--exclude=x` 的本來就是一個字。/ rsync options taking their value as the next word; that word is no path.
const VALUE_OPTS: &[&str] = &[
    "--exclude", "--include", "--filter", "--exclude-from", "--include-from", "--files-from", "--rsync-path", "--chmod", "--chown",
    "--log-file", "--log-file-format", "--temp-dir", "--compare-dest", "--copy-dest", "--link-dest", "--partial-dir", "--backup-dir",
    "--suffix", "--max-size", "--min-size", "--max-delete", "--timeout", "--contimeout", "--block-size", "--port", "--remote-option",
    "--usermap", "--groupmap", "--out-format", "--log-format", "--bwlimit", "--modify-window", "--info", "--debug", "--stderr", "--skip-compress",
    "--compress-choice", "--zc", "--compress-level", "--zl", "--checksum-choice", "--cc", "--checksum-seed", "--sockopts", "--outbuf", "--iconv",
    "--password-file", "--write-batch", "--only-write-batch", "--read-batch", "--protocol", "--address", "--max-alloc", "--copy-as",
    "--stop-after", "--time-limit", "--stop-at", "--early-input", "--compress-threads", "--confine-root",
];
/// 短選項裡吃值的（放在一串短選項最後時，下一個字是它的值）。/ Short options taking a value (the next word, when last in a cluster).
const VALUE_SHORTS: &[char] = &['f', 'T', 'B', 'M', '@'];

/// 參數裡的一個字。/ One word of the arguments.
enum Word<'a> {
    /// `--delete`、`--exclude=x`：等號前的名字。/ The name in front of any `=`.
    Long(&'a str),
    /// `-avz`：吃值的那個之後的不算。/ What follows the one that takes a value is its value.
    Shorts(&'a str),
    Path(usize, &'a str),
}

fn words(args: &[String]) -> Vec<Word<'_>> {
    let (mut out, mut value_next, mut only_paths) = (Vec::new(), false, false);
    for (i, a) in args.iter().enumerate() {
        if std::mem::take(&mut value_next) {
            continue;
        }
        if only_paths || a == "-" || !a.starts_with('-') {
            out.push(Word::Path(i, a));
        } else if a == "--" {
            only_paths = true;
        } else if a.starts_with("--") {
            let name = a.split('=').next().unwrap_or(a);
            value_next = !a.contains('=') && VALUE_OPTS.contains(&name);
            out.push(Word::Long(name));
        } else {
            let shorts = a.trim_start_matches('-');
            let (flags, value) = shorts.split_once(VALUE_SHORTS).map_or((shorts, None), |(flags, value)| (flags, Some(value)));
            value_next = value == Some("");
            out.push(Word::Shorts(flags));
        }
    }
    out
}

/// rsync 的 `-e` 解析：空白分開，單引號保留空白，裡面的單引號寫兩次。/ rsync's `-e` parsing: spaces split, single quotes keep them.
fn quote(word: &str) -> String {
    if !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', "''"))
}

/// 檢查參數，找出遠端那一側（全部要在同一條隧道與帳號），回傳 (目標, 每個遠端參數的位置與路徑)。
/// `-e` 由 Telepy 給（使用者給的要拒絕），`host::module` 與 `rsync://` 是 rsync daemon 不是 ssh，也拒絕。
/// The arguments checked, with the remote side found (all on one tunnel and account) → (target, the position and path of
/// each remote argument). Telepy supplies `-e` (a user's is refused); `host::module` and `rsync://` are the rsync daemon,
/// not ssh, and are refused too.
pub fn remotes(args: &[String]) -> Result<(String, Vec<(usize, String)>)> {
    let mut remotes: Vec<(usize, String, String)> = Vec::new();
    for word in words(args) {
        match word {
            Word::Long("--rsh") => bail!(ts!("telepy rsync sets rsync's -e itself (its ssh through Telepy); put extra ssh options in --ssh-opt before rsync's options.")),
            Word::Shorts(shorts) if shorts.contains('e') => bail!(ts!("telepy rsync sets rsync's -e itself (its ssh through Telepy); put extra ssh options in --ssh-opt before rsync's options.")),
            Word::Path(_, a) if a.starts_with("rsync://") => bail!(tr!("{a} is an rsync daemon address; telepy rsync goes over ssh: write <tunnel>[@account]:<path>.")),
            Word::Path(i, a) => {
                if let Some((t, path)) = target::parse_remote(a) {
                    if path.starts_with(':') {
                        bail!(tr!("{a} is an rsync daemon module; telepy rsync goes over ssh: write <tunnel>[@account]:<path>."));
                    }
                    remotes.push((i, t, path));
                }
            }
            _ => {}
        }
    }
    let Some((_, tgt, _)) = remotes.first() else { bail!(ts!("Write the remote side as <tunnel>[@account]:<path>.")) };
    let tgt = tgt.clone();
    if remotes.iter().any(|(_, t, _)| *t != tgt) {
        bail!(ts!("All remote paths must be on the same tunnel and account."));
    }
    Ok((tgt, remotes.into_iter().map(|(i, _, p)| (i, p)).collect()))
}

/// rsync 的完整參數：先 `-e '<ssh 與產生的 config>'`，再照原樣，遠端那一側換成產生的別名。
/// rsync's whole argument list: `-e '<ssh with the generated config>'` first, then as given, the remote side
/// rewritten to the generated alias.
pub fn argv(args: &[String], remotes: &[(usize, String)], file: &Path, alias: &str, extra_ssh: &[String]) -> Vec<String> {
    let mut rsh = vec!["ssh".to_string(), "-F".to_string(), quote(&file.to_string_lossy())];
    rsh.extend(extra_ssh.iter().map(|w| quote(w)));
    let mut out = vec!["-e".to_string(), rsh.join(" ")];
    for (i, a) in args.iter().enumerate() {
        match remotes.iter().find(|(j, _)| *j == i) {
            Some((_, path)) => out.push(format!("{alias}:{path}")),
            None => out.push(a.clone()),
        }
    }
    out
}

/// 使用者要 rsync 說什麼。/ What the user wants rsync to say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    /// `-v`：檔名與前後那幾句照樣印；沒有的話檔名只拿來寫「現在是哪一個」。/ `-v`: the names and the lines around them are printed as ever; without it the names only tell which file is under way.
    pub names: bool,
    /// 自己的格式（`-i`、`--out-format`）：不碰，照印。/ A format of their own (`-i`, `--out-format`): left alone and printed.
    pub own_format: bool,
    /// `--stats`：最後那一段統計照印。/ `--stats`: the figures at the end are printed as they are.
    pub stats: bool,
}

/// 要畫的這一次。/ A run that gets a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub wants: Wants,
    /// 結果那一行的兩側，照指令裡的寫法。/ Both sides as the result line writes them: as in the command.
    pub from: String,
    pub to: String,
    /// 進度那一行開頭的名稱。/ The name the progress line starts with.
    pub label: String,
    /// 只有一個來源、而且沒有寫成資料夾：rsync 說的檔名就是它時，整趟只有這一個檔案。
    /// The only source, not written as a folder: when the name rsync says is this one, it is the only file of the run.
    pub only: Option<String>,
}

/// 這些選項是使用者自己要看 rsync 說話的樣子，或根本不傳檔：照舊整個交給 rsync。
/// With these the user wants rsync's own way of telling, or nothing is copied at all: it is left to rsync as before.
const NOT_OURS: &[&str] = &["--progress", "--info", "--debug", "--quiet", "--dry-run", "--list-only", "--help", "--version", "--stderr", "--msgs2stderr", "--server", "--daemon"];
const NOT_OURS_SHORT: &[char] = &['P', 'q', 'n', 'V'];

/// 這一次畫不畫、怎麼畫；`None` = 照舊交給 rsync。/ Whether this run gets a picture and how; `None` = left to rsync as before.
pub fn asked(args: &[String]) -> Option<Asked> {
    let (mut wants, mut paths) = (Wants::default(), Vec::new());
    for word in words(args) {
        match word {
            Word::Long(name) if NOT_OURS.contains(&name) => return None,
            Word::Shorts(shorts) if shorts.contains(NOT_OURS_SHORT) => return None,
            Word::Long("--itemize-changes" | "--out-format" | "--log-format") => wants.own_format = true,
            Word::Long("--verbose") => wants.names = true,
            Word::Long("--stats") => wants.stats = true,
            Word::Shorts(shorts) => {
                wants.own_format |= shorts.contains('i');
                wants.names |= shorts.contains('v');
            }
            Word::Path(_, path) => paths.push(path),
            _ => {}
        }
    }
    let (to, froms) = paths.split_last()?;
    let (from, label, only) = match froms {
        [] => return None,
        [one] => {
            let path = target::parse_remote(one).map_or_else(|| one.to_string(), |(_, path)| path);
            let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
            let named = !matches!(last.as_str(), "" | "." | ".." | "~");
            (one.to_string(), if named { last.clone() } else { one.to_string() }, (named && !path.ends_with('/')).then(|| clean::line(&last).into_owned()))
        }
        many => (ui::count(many.len(), noun::ITEM), ui::count(many.len(), noun::ITEM), None),
    };
    let shown = |t: &str| clean::line(t).into_owned();
    Some(Asked { wants, from: shown(&from), to: shown(to), label: shown(&label), only })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(args: &str) -> Vec<String> {
        args.split(' ').map(String::from).collect()
    }

    #[test]
    fn what_the_user_asks_to_see_decides_who_tells() {
        let plain = Wants::default();
        let (verbose, own) = (Wants { names: true, ..plain }, Wants { own_format: true, ..plain });
        for (args, wants) in [
            ("-a ./site box:~/site", Some(plain)),
            ("-avz ./site box:", Some(verbose)),
            ("-a --verbose --delete ./site box:", Some(verbose)),
            ("-ai ./site box:", Some(own)),
            ("-av --out-format=%n ./site box:", Some(Wants { names: true, ..own })),
            ("-a --out-format -v ./site box:", Some(own)),
            ("-a --stats --zl 9 ./site box:", Some(Wants { stats: true, ..plain })),
            // 那些字母與字是別的選項的值。/ These letters and words are values of other options.
            ("-a -f Pinq ./site box:", Some(plain)),
            ("-aB1024 -Tnq ./site box:", Some(plain)),
            ("-a --exclude --progress ./site box:", Some(plain)),
            // 照舊整個交給 rsync。/ Left to rsync as before.
            ("-avzP ./site box:", None),
            ("-avz --progress ./site box:", None),
            ("-a --info=progress2 ./site box:", None),
            ("-a --info stats ./site box:", None),
            ("-an ./site box:", None),
            ("-aq ./site box:", None),
            ("-a --dry-run ./site box:", None),
            ("--list-only box:", None),
            ("box:site", None),
        ] {
            assert_eq!(asked(&split(args)).map(|a| a.wants), wants, "{args}");
        }
    }

    #[test]
    fn the_name_in_front_is_the_sources_own() {
        for (args, from, to, label, only) in [
            ("-a ./site box:~/site", "./site", "box:~/site", "site", Some("site")),
            ("-a ./site/ box:~/site", "./site/", "box:~/site", "site", None),
            ("-a . box:x", ".", "box:x", ".", None),
            ("box:logs/a.log .", "box:logs/a.log", ".", "a.log", Some("a.log")),
            ("-a box: backup", "box:", "backup", "box:", None),
            ("-a box:~ backup", "box:~", "backup", "box:~", None),
            ("a b box:", "2 items", "box:", "2 items", None),
            ("-- -a box:", "-a", "box:", "-a", Some("-a")),
        ] {
            let want = Asked { wants: Wants::default(), from: from.into(), to: to.into(), label: label.into(), only: only.map(String::from) };
            assert_eq!(asked(&split(args)), Some(want), "{args}");
        }
    }

    #[test]
    fn options_stay_and_the_remote_side_points_at_the_generated_alias() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let args = words("-avz --progress --exclude node_modules:x -f - *.log ./site box@pi:~/site");
        let (tgt, found) = remotes(&args).unwrap();
        assert_eq!(tgt, "box@pi");
        assert_eq!(found, [(8, "~/site".to_string())], "values of --exclude and -f are not paths");
        let all = argv(&args, &found, Path::new("/h/.ssh/telepy/box.conf"), "box", &words("-o BatchMode=yes"));
        assert_eq!(all[..2], ["-e".to_string(), "ssh -F /h/.ssh/telepy/box.conf -o BatchMode=yes".to_string()]);
        assert_eq!(all[2..], words("-avz --progress --exclude node_modules:x -f - *.log ./site box:~/site")[..]);
        // 下載、好幾個來源、`--` 之後的路徑。/ A download, several sources, paths after `--`.
        let (_, r) = remotes(&words("-a box:/var/log/a box:/var/log/b ./logs")).unwrap();
        assert_eq!(r.len(), 2);
        let (_, r) = remotes(&words("-a -- -odd-name box:dst/")).unwrap();
        assert_eq!(r, [(3, "dst/".to_string())]);
        // 空白的路徑照 rsync 的 -e 規則加單引號。/ A path with a space, quoted the way rsync's -e reads it.
        let all = argv(&words("a box:b"), &[(1, "b".into())], Path::new("/Users/J Doe/c'f.conf"), "box", &[]);
        assert_eq!(all[1], "ssh -F '/Users/J Doe/c''f.conf'");
    }

    #[test]
    fn what_would_bypass_telepy_is_refused() {
        let refused = |s: &str| remotes(&s.split(' ').map(String::from).collect::<Vec<_>>()).unwrap_err().to_string();
        assert!(refused("-a -e ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("-ave ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("--rsh=ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("./x box::module").contains("daemon module"));
        assert!(refused("./x rsync://box/m").contains("daemon address"));
        assert!(refused("-a ./x ./y").contains("remote side"));
        assert!(refused("box:a nas:b").contains("same tunnel"));
    }
}
