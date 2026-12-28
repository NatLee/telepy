//! `telepy config install / update / remove`：這台電腦的 ssh 主機放在 `~/.ssh/telepy.d/<主機>-<標記>.conf`
//! （每個伺服器 + 登入的人一個，整份由這裡產生；格式與純函式在 `managed/`）。`install` 加進範圍再整份重寫，
//! `update` 照檔頭記的範圍整份重寫，`remove` 從範圍拿掉。
//!
//! 會刪東西的規則：只在這三件事都成立時，通道的主機才會從檔案裡消失——這份檔是這個人在這台伺服器上裝的、
//! 沒被改過（摘要對得上）、而且登入的憑證沒有限定通道（限定時「看不到」分不出是刪了還是在限定之外）。
//! `telepy.conf` / `~/.ssh/config` 裡這台伺服器以前裝的區塊，在終端機裡問過才換掉或刪掉；沒有終端機就只提示
//! （`--take-over` 給腳本用）。
//!
//! `telepy config install / update / remove`: this computer's ssh hosts live in `~/.ssh/telepy.d/<host>-<tag>.conf`
//! (one per server + signed-in person, generated whole here; format and pure functions in `managed/`). `install`
//! adds to the scope and rewrites the file, `update` rewrites it for the scope its header records, `remove` takes
//! tunnels out of the scope.
//!
//! When things go: a tunnel's hosts leave the file only when all three hold — the file is this person's on this
//! server, nobody edited it (the digest matches), and the sign-in is not limited to some tunnels (with a limit, "not
//! visible" can't tell deleted from outside the limit). This server's older blocks in `telepy.conf` / `~/.ssh/config`
//! are replaced or deleted after asking in a terminal; without one there is only a hint (`--take-over` is for
//! scripts).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use crate::lang::noun;
use crate::api::Api;
use crate::json::JsonAt;
use crate::managed::{self, Accounts, Change, Entry, Header, Older};
use crate::cmd::choose;
use crate::pick;
use crate::{color, creds, sshcfg, ui};

/// 要做的事。/ What to do.
pub enum Run {
    Install { tunnels: Vec<String>, all: bool, via: Option<String>, print: bool, take_over: bool },
    Update { check: bool, json: bool, take_over: bool },
}

struct Me {
    id: i64,
    username: String,
}

/// 這次登入是誰。`strict` = 要能分辨「刪了」與「看不到」：限定通道的憑證不行。/ Who is signed in. `strict` = deleted
/// must be told from not visible, which a credential limited to some tunnels can't do.
fn me(api: &Api, strict: bool) -> Result<Me> {
    let p = api.get("/api/auth/user/profile")?;
    let id = p.at("id").as_i64().ok_or_else(|| anyhow!(ts!("Telepy's answer about your account has no id; try again, or update telepy (`telepy update`).")))?;
    if strict && p.at("credential").at("tunnel_ids").is_array() {
        bail!(ts!(
            "This sign-in is limited to some tunnels, so Telepy can't tell a deleted tunnel from one outside the limit, and telepy won't keep a file it might empty by mistake.\n\
             Sign in without a tunnel limit (`telepy login`), or write the blocks into a file of your own: telepy config install <tunnel> --file ~/.ssh/config"
        ));
    }
    Ok(Me { id, username: p.at("username").as_str().unwrap_or_default().to_string() })
}

struct Files {
    ssh: PathBuf,
    path: PathBuf,
    config: PathBuf,
    conf: PathBuf,
}

fn files(server: &str, user_id: i64) -> Files {
    let ssh = creds::home_dir().join(".ssh");
    let path = ssh.join(managed::DIR).join(managed::file_name(server, user_id));
    Files { config: ssh.join("config"), conf: ssh.join(sshcfg::INCLUDED_FILE), path, ssh }
}

/// 讀這個人的檔：沒有 = None。不是 telepy 寫的、新版寫的、檔頭壞了、別人的：停下。/ Read this person's file: none = None.
/// One telepy didn't write, a newer telepy's, a damaged header or someone else's: stop.
fn load(text: &str, path: &Path, server: &str, user_id: i64) -> Result<Option<managed::Parsed>> {
    if text.is_empty() {
        return Ok(None);
    }
    let shown = crate::tilde(path);
    let p = match managed::parse(text) {
        Ok(p) => p,
        Err(managed::Unreadable::NotManaged) => bail!(tr!("{shown} wasn't written by telepy; move it elsewhere and run this again.")),
        Err(managed::Unreadable::Newer(v)) => bail!(tr!("{shown} was written by a newer telepy (format {v}); run `telepy update` first.")),
        Err(managed::Unreadable::Broken(why)) => bail!(tr!("{shown} has a damaged header ({why}); move it elsewhere and run `telepy config install` again.")),
    };
    if p.header.server != server || p.header.user_id != user_id {
        bail!(tr!("{shown} belongs to user {} on {}, not to this sign-in; move it elsewhere and run this again.", p.header.user_id, p.header.server));
    }
    let mut p = p;
    // `# alias` 那一行之前寫的檔：從內容推回 S。/ A file from before the `# alias` line: S from its blocks.
    if p.header.alias.is_empty() {
        p.header.alias = managed::infer_alias(&p.body).unwrap_or_default();
    }
    Ok(Some(p))
}

/// 檔案被改過：`--check` 回報（結束碼 2），終端機裡問要不要換掉（舊的留 .bak），沒有終端機就停。回 `Some(結束碼)` = 不做了。
/// An edited file: `--check` reports it (exit 2), a terminal is asked whether to replace it (the old one kept as
/// .bak), no terminal stops. `Some(code)` = stop here.
fn edited(path: &Path, check: bool) -> Result<Option<i32>> {
    let shown = crate::tilde(path);
    if check {
        ui::say(ui::Mark::Warn, &tr!("{shown} was edited by hand, so telepy leaves it as it is."));
        ui::hint(ts!("Run `telepy config update` in a terminal to replace it (your version is kept as .bak), and put your own settings in ~/.ssh/config."));
        return Ok(Some(2));
    }
    match crate::ask(&tr!("\n{shown} was edited by hand. Replace it? Your version is kept as {} [y/N] ", crate::tilde(&backup_of(path)))).as_deref() {
        Some("y") | Some("yes") => Ok(None),
        Some(_) => {
            eoutln!("{}", ts!("Nothing was changed."));
            Ok(Some(1))
        }
        None => bail!(tr!("{shown} was edited by hand, so it was left as it is. Run this in a terminal to replace it (your version is kept as .bak), or move your settings to ~/.ssh/config and delete the file.")),
    }
}

/// `telepy.d` 裡別的檔（其他伺服器、其他人）。讀不到就停：不知道裡面有什麼名字。/ The other files in `telepy.d`;
/// one that can't be read stops this, as its names are unknown.
fn other_files(dir: &Path, mine: &Path) -> Result<Vec<(PathBuf, String)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => bail!(tr!("can't list {}: {e}; nothing was changed\n  Check that you may read that folder.", crate::tilde(dir))),
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        // 指到自己這個檔的連結也是自己。/ A link to this very file is this file.
        let same = |a: &Path, b: &Path| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y);
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if p == mine || same(&p, mine) || hidden || p.extension().is_none_or(|x| x != "conf") {
            continue;
        }
        let text = crate::read_or_empty(&p)?;
        out.push((p, text));
    }
    Ok(out)
}


/// `~/.ssh/config` 透過 `Include` 讀得到的每個檔（往下最多 8 層，telepy.conf 與 telepy.d 的也在內：誰引進來都一樣）。相對路徑從
/// `~/.ssh` 算，`*` / `?` 照 ssh 比對檔名。讀不到（不是不存在）就停：不知道裡面用了哪些名字。
/// Every file `~/.ssh/config` reaches through `Include` (up to 8 levels down, telepy.conf and telepy.d included:
/// whoever includes them). Relative paths count from `~/.ssh`, `*` / `?` match file names as ssh does. One that can't be read
/// (other than missing) stops this: its names would be unknown.
/// 一段文字裡每個 `Include` 參數展開成的完整路徑樣式（`~`、`~user`、`%d`、`${VAR}` 照 ssh；相對路徑從 `~/.ssh` 算）。
/// The full path patterns a text's `Include` arguments expand to (`~`, `~user`, `%d`, `${VAR}` as ssh; relative from
/// `~/.ssh`).
fn include_patterns(text: &str, ssh: &Path) -> Vec<PathBuf> {
    let home = ssh.parent().map(Path::to_path_buf).unwrap_or_default();
    // Include 的參數照 ssh 的讀法（引號裡的空格是路徑的一部分，`#` 之後是註解）。/ Include arguments read the way ssh
    // reads them (a space inside quotes is part of the path, a `#` starts a comment).
    text.lines()
        .filter_map(|raw| crate::tidy::lex_line(raw).flatten())
        .filter(|(k, _)| k == "include")
        .flat_map(|(_, a)| a)
        .map(|p| {
            let p = expand_tokens(&p.replace('\\', "/"), &home);
            // `~/…` 自己的家目錄，`~alice/…` 是 alice 的。/ `~/…` is your home, `~alice/…` alice's.
            if let Some(rest) = p.strip_prefix("~/") {
                home.join(rest)
            } else if let Some((user, rest)) = p.strip_prefix('~').and_then(|r| r.split_once('/')) {
                home_of(user, &home).join(rest)
            } else if p.starts_with('/') {
                PathBuf::from(&p)
            } else {
                ssh.join(&p)
            }
        })
        .collect()
}

/// 能 canonicalize 的那一段上層先 canonicalize，再接上還不存在的部分（經過連結的資料夾也比得到）。/ Canonicalize
/// the longest existing ancestor, then add the parts that don't exist yet (so a linked folder still matches).
fn canon_soft(p: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            return rest.iter().rev().fold(c, |acc, part| acc.join(part));
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// 一個樣式比得到這個路徑嗎（每一層照 ssh 的 glob；檔案不必已經存在）。/ Whether a pattern matches this path (each
/// part by ssh's glob; the file need not exist yet).
fn pattern_matches(pattern: &Path, target: &Path) -> bool {
    // `.` 與 `..` 先照字面消掉（檔案可能還不存在，不能靠 canonicalize）。/ `.` and `..` are resolved lexically first
    // (the file may not exist yet, so canonicalize can't help).
    let parts = |p: &Path| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in p.components() {
            match c {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str().to_string_lossy().into_owned()),
            }
        }
        out
    };
    let a = parts(pattern);
    let b = parts(target);
    a.len() == b.len() && a.iter().zip(&b).all(|(p, t)| managed::glob(p, t))
}

/// 寫好之後說它們怎麼連到 Telepy（與 [`crate::way_in`] 同樣的三種連法，各一整句）。/ How the hosts written reach
/// Telepy (the three ways of [`crate::way_in`], a whole sentence each).
fn reach_said(via: &str) -> &'static str {
    match via {
        "web" => ts!("They reach Telepy only through its web port (carried by telepy)."),
        "ssh" => ts!("They reach Telepy only on its SSH port."),
        _ => ts!("They reach Telepy on its SSH port, and through its web port when that doesn't answer (carried by telepy)."),
    }
}

/// `config` 引進來的每個檔（往下最多 8 層）。`skip_main` = 不跟著回到 `~/.ssh/config`（主流程從它出發）。`ours` 的
/// Include 不往下讀（它整份重寫）。`lenient` = 讀不了的檔當成空的、展不開的樣式跳過（只給「多說一句」用，見
/// [`read_besides`]；會寫檔的流程一律不寬鬆）。/ Every file `config` brings in (up to 8 levels). `skip_main` = never back
/// into `~/.ssh/config` (the main run starts there). `ours`' Includes are not followed (it is rewritten whole).
/// `lenient` = a file that can't be read counts as empty and a pattern that can't be expanded is skipped (only for
/// "one more sentence", see [`read_besides`]; nothing that writes a file is ever lenient).
fn include_graph(config: &str, ssh: &Path, ours: &Path, skip_main: bool, lenient: bool) -> Result<Vec<(PathBuf, String)>> {
    let ours = std::fs::canonicalize(ours).unwrap_or_else(|_| ours.to_path_buf());
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let main = canon(&ssh.join("config"));
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut queue: Vec<(String, usize)> = vec![(config.to_string(), 0)];
    while let Some((text, depth)) = queue.pop() {
        if depth >= 8 {
            continue;
        }
        for full in include_patterns(&text, ssh) {
            let found = match expand(&full) {
                Ok(found) => found,
                Err(_) if lenient => continue,
                Err(e) => return Err(e),
            };
            for f in found {
                // 同一個檔換條路（連結）還是同一個檔。/ The same file by another path (a link) is the same file.
                let c = canon(&f);
                if (skip_main && c == main) || seen.contains(&c) {
                    continue;
                }
                seen.push(c.clone());
                // 寬鬆的讀法只讀一般的檔：FIFO、裝置之類的一開就可能等不到結尾。/ The lenient reading only opens
                // regular files: a FIFO or a device may never reach its end once opened.
                if lenient && !regular(&f) {
                    continue;
                }
                let t = match crate::read_or_empty(&f) {
                    Ok(t) => t,
                    Err(_) if lenient => String::new(),
                    Err(e) => return Err(e),
                };
                // 新檔整份重寫：它（手改進去的）Include 不往下讀。/ The new file is rewritten whole: its (hand-added)
                // Includes are not followed.
                if c != ours {
                    queue.push((t.clone(), depth.saturating_add(1)));
                }
                out.push((c, t));
            }
        }
    }
    Ok(out)
}

/// 某個帳號的家目錄：先查 `/etc/passwd`，查不到就當成跟自己的家目錄放在同一層（macOS 的 `/Users/<帳號>`）。
/// An account's home: `/etc/passwd` first, else beside your own home (macOS' `/Users/<account>`).
fn home_of(user: &str, home: &Path) -> PathBuf {
    let from_passwd = std::fs::read_to_string("/etc/passwd").ok().and_then(|t| {
        t.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.first() == Some(&user)).then(|| f.get(5).map(PathBuf::from)).flatten()
        })
    });
    from_passwd.unwrap_or_else(|| home.parent().map(|h| h.join(user)).unwrap_or_default())
}

/// Include 路徑裡 ssh 會展開的記號：`%d`（家目錄）、`%u`（帳號）、`%%`，以及 `${環境變數}`（沒設就空的）。
/// The tokens ssh expands in an Include path: `%d` (home), `%u` (the user), `%%`, and `${VARIABLE}` (empty when unset).
fn expand_tokens(p: &str, home: &Path) -> String {
    // 帳號名稱：環境變數，沒有的話（排程裡常見）用家目錄的最後一段。/ The account name: the environment, else (common
    // under cron) the last part of the home directory.
    let user = ["USER", "LOGNAME", "USERNAME"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_else(|| home.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut out = String::new();
    let mut rest = p;
    while let Some(i) = rest.find(['%', '$']) {
        let (head, tail) = rest.split_at_checked(i).unwrap_or((rest, ""));
        out.push_str(head);
        if let Some(t) = tail.strip_prefix("%d") {
            out.push_str(&home.display().to_string());
            rest = t;
        } else if let Some(t) = tail.strip_prefix("%u") {
            out.push_str(&user);
            rest = t;
        } else if let Some(t) = tail.strip_prefix("%%") {
            out.push('%');
            rest = t;
        } else if let Some(t) = tail.strip_prefix('%').filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())) {
            // 依連線目標而變的記號（`%n` `%h` `%r` `%l`…）：哪個檔都可能被讀到，掃描時當成 `*`。/ Tokens that depend on
            // the destination (`%n` `%h` `%r` `%l`…): any file may be read, so they scan as `*`.
            out.push('*');
            rest = t.get(1..).unwrap_or_default();
        } else if let Some((name, t)) = tail.strip_prefix("${").and_then(|t| t.split_once('}')) {
            out.push_str(&std::env::var(name).unwrap_or_default());
            rest = t;
        } else {
            let mut chars = tail.chars();
            if let Some(c) = chars.next() {
                out.push(c);
            }
            rest = chars.as_str();
        }
    }
    out.push_str(rest);
    out
}

/// 展開一個 Include 路徑：每一層都可以有 `*` `?` `[…]`（照 ssh 的 glob）。資料夾讀不到（不是不存在）就停。
/// Expand an Include path: every part may hold `*` `?` `[…]` (as ssh's glob). A folder that can't be listed (other
/// than missing) stops this.
fn expand(path: &Path) -> Result<Vec<PathBuf>> {
    Ok(expand_all(path)?.into_iter().filter(|f| !f.is_dir()).collect())
}

/// 同 [`expand`]，資料夾也留著（判斷新檔會不會被讀到用）。/ Like [`expand`], folders kept (to tell whether a new file
/// would be read).
fn expand_all(path: &Path) -> Result<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> = vec![PathBuf::new()];
    for part in path.components() {
        let text = part.as_os_str().to_string_lossy().into_owned();
        if !text.contains(['*', '?', '[']) {
            found = found.into_iter().map(|f| f.join(part.as_os_str())).collect();
            continue;
        }
        let mut next = Vec::new();
        for dir in &found {
            match std::fs::read_dir(dir) {
                Ok(entries) => next.extend(entries.flatten().map(|e| e.path()).filter(|e| e.file_name().is_some_and(|n| managed::glob(&text, &n.to_string_lossy())))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.kind() == std::io::ErrorKind::NotADirectory => {}
                Err(e) => bail!(tr!("can't list {}: {e}; nothing was changed\n  Check that you may read that folder.", crate::tilde(dir))),
            }
        }
        next.sort();
        found = next;
    }
    Ok(found)
}

/// 寫之前再讀一次：跟一開始讀到的不一樣 = 有別的程式在改，停。/ Read again before writing: different from what was
/// read at first = something else is changing it, so stop.
fn unchanged(path: &Path, was: &str) -> Result<()> {
    if crate::read_or_empty(path)? != was {
        bail!(tr!("{} changed while telepy was working; nothing more was written. Run this again.", crate::tilde(path)));
    }
    Ok(())
}

/// 備份放的地方：CLI 的設定目錄裡，ssh 怎麼 Include 都讀不到（`~/.ssh` 裡的 `.bak` 會被 `Include telepy.conf*`
/// 之類的讀到）。/ Where backups go: the CLI's config dir, out of reach of any Include (a `.bak` in `~/.ssh` would be
/// read by something like `Include telepy.conf*`).
fn backup_of(path: &Path) -> PathBuf {
    creds::config_dir().join("backups").join(format!("{}.bak", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

pub(crate) fn keep_backup(path: &Path, text: &str) -> Result<PathBuf> {
    let bak = backup_of(path);
    if let Some(dir) = bak.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::backup_to(&bak, text)?;
    Ok(bak)
}

/// 寫一個檔：有變才寫，舊的（不是空的）先留 `.bak`。/ Write a file when it changed, the old one (if any) kept as `.bak`.
fn replace(path: &Path, was: &str, now: &str) -> Result<bool> {
    if was == now {
        return Ok(false);
    }
    unchanged(path, was)?;
    if !was.is_empty() {
        keep_backup(path, was)?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::write_owner_only(path, now)?;
    Ok(true)
}

/// 刪掉這個檔，先留一份 `<名稱>.bak`（手改過的內容不會就這樣不見）。/ Delete the file, keeping `<name>.bak` first
/// (hand edits never just vanish).
fn delete_with_backup(path: &Path, was: &str) -> Result<()> {
    unchanged(path, was)?;
    keep_backup(path, was)?;
    std::fs::remove_file(path)?;
    Ok(())
}

/// 一個變化給人看的一句。/ One change as a phrase for people.
fn describe(c: &Change, visible: &HashMap<i64, String>, excluded: &[(i64, String)], skipped: &[String], older: &[String]) -> (String, String) {
    match c {
        Change::Added(a) => (a.clone(), ts!("added").into()),
        Change::Changed(a) => (a.clone(), ts!("changed").into()),
        Change::Renamed(from, to) => (to.clone(), tr!("renamed from {from}")),
        Change::Server => ("Telepy".into(), ts!("the way to Telepy changed").into()),
        Change::Removed(a, id) => {
            let why = if older.contains(a) {
                ts!("left to the older host of the same name in ~/.ssh/telepy.conf or ~/.ssh/config").to_string()
            } else if skipped.contains(a) {
                ts!("removed: the name is taken elsewhere").to_string()
            } else {
                match id {
                    Some(id) if excluded.iter().any(|(x, _)| x == id) => ts!("removed with telepy config remove").into(),
                    Some(id) if visible.contains_key(id) => ts!("removed: that account is no longer yours").into(),
                    _ => ts!("removed: the tunnel is gone, or no longer shared with you").into(),
                }
            };
            (a.clone(), why)
        }
    }
}

fn change_json(c: &Change) -> Value {
    match c {
        Change::Added(a) => json!({ "change": "added", "alias": a }),
        Change::Changed(a) => json!({ "change": "changed", "alias": a }),
        Change::Renamed(from, to) => json!({ "change": "renamed", "alias": to, "from": from }),
        Change::Removed(a, id) => json!({ "change": "removed", "alias": a, "tunnel_id": id }),
        Change::Server => json!({ "change": "server" }),
    }
}

/// 一條通道的回答，檢查過的：伺服器別名、伺服器區塊、裝置區塊、主機金鑰、載具。
/// One tunnel's answer, checked: the server alias, the server block, the device blocks, host keys, the carrier.
struct Answer {
    server: String,
    /// 伺服器自己給的別名（`server.alias`；很舊的伺服器沒有）。/ The alias the server gave itself (none from a very old one).
    alias: Option<String>,
    gateway: Option<sshcfg::Stanza>,
    devices: Vec<sshcfg::Stanza>,
    known: Vec<String>,
    carrier: Option<(String, Option<String>)>,
    /// 伺服器對某個別名說的話（`hosts[].also`）：這個字在電腦上還有別的意思（[`also_said`]）。/ What the server says
    /// of an alias (`hosts[].also`): the word means something else on a computer ([`also_said`]).
    also: Vec<(String, String)>,
}

/// 伺服器標出來的名稱（`hosts[].also`，後端 `tunnel_names_refused::also`）裡，這次真的會寫的那幾個：照種類各一句
/// （種類照固定的順序），最後一句說出路。新一點的伺服器說了這裡不認得的種類：不說。純函式，回要印的句子。
/// Of the names the server marked (`hosts[].also`, the backend's `tunnel_names_refused::also`), the ones really
/// written this time: a sentence per kind (kinds in a fixed order), then one on the way out. A kind a newer server
/// says and this telepy doesn't know is not said. Pure: returns the sentences to print.
fn also_said(marked: &[(String, String)], written: &[String]) -> Vec<String> {
    // 同一個別名可能被標兩次（兩條通道算出同一個字，只寫了一個）：說一次。/ An alias may be marked twice (two tunnels
    // came to the same word and one was written): said once.
    let of = |kind: &str| -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for (alias, _) in marked.iter().filter(|(a, k)| k == kind && written.contains(a)) {
            if !names.contains(&alias.as_str()) {
                names.push(alias);
            }
        }
        names
    };
    let mut out = Vec::new();
    for kind in ["address", "localhost", "listed"] {
        let names = of(kind);
        if names.is_empty() {
            continue;
        }
        let names = names.join(ts!(", "));
        out.push(match kind {
            "address" => tr!("{names}: ssh reads this as an IP address, so on this computer a connection to that address goes to the device, not to the machine at the address."),
            "localhost" => tr!("{names}: everywhere else this word is the computer itself; on this computer it goes to the device."),
            _ => tr!("{names}: this server's administrators list it as a name that means something else; on this computer it goes to the device, not to that other host."),
        });
    }
    out
}

/// [`also_said`] 的句子印到 stderr（給人看的提醒；`--json` 另外有 `also` 欄位）。/ Prints [`also_said`]'s sentences on
/// stderr (a note for people; `--json` has the `also` field).
fn say_also(marked: &[(String, String)], written: &[String]) {
    let said = also_said(marked, written);
    for line in &said {
        ui::say(ui::Mark::Warn, line);
    }
    if !said.is_empty() {
        ui::hint(ts!("A name prefix for this server keeps its names apart from other machines': set it in the web's SSH config dialog (Add a prefix), then run this command again."));
    }
}

/// `--json` 的 `also`：別名 → 種類（只有這次會寫的）。/ `also` in `--json`: alias → kind (only what is written).
fn also_json(marked: &[(String, String)], written: &[String]) -> Value {
    Value::Object(marked.iter().filter(|(a, _)| written.contains(a)).map(|(a, k)| (a.clone(), json!(k))).collect())
}

/// 這次拿掉的名稱還有誰經過（[`managed::left_jumping`]）：一句提醒、一句出路，印到 stderr（`--json` 另外有
/// `left_jumping` 欄位）。手寫的區塊 telepy 從不改，所以只說、不動。/ Who still goes through a name this takes away
/// ([`managed::left_jumping`]): one note and one way out, on stderr (`--json` has the `left_jumping` field). telepy
/// never edits a hand-written block, so it says and leaves. `written` = the files were really changed.
fn say_left(left: &[(String, String)], written: bool) {
    if left.is_empty() {
        return;
    }
    let items: Vec<String> = left.iter().map(|(host, name)| tr!("{host} (through {name})")).collect();
    let items = items.join(ts!(", "));
    // 寫了才是「拿掉了」；`--check` / `--print` 只是「會拿掉」。/ "Took away" only once written; `--check` / `--print` say "would".
    ui::say(ui::Mark::Warn, &if written { tr!("Your own hosts that still go through a name this took away were left as they are: {items}.") } else { tr!("Your own hosts that go through a name this would take away (they are left as they are): {items}.") });
    ui::hint(ts!("Point them at a name that exists (their ProxyJump or ProxyCommand line). A machine on a device's network needs no block at all: telepy ssh <tunnel>/<host>."));
}

/// `--json` 的 `left_jumping`：`[{host, through}]`。/ `left_jumping` in `--json`: `[{host, through}]`.
fn left_json(left: &[(String, String)]) -> Value {
    Value::Array(left.iter().map(|(host, name)| json!({ "host": host, "through": name })).collect())
}

/// 是不是一般的檔（跟著連結走；不存在、讀不到屬性都算不是）。/ Whether this is a regular file (links followed; a
/// missing one, or one whose metadata can't be read, is not).
fn regular(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// ssh 還會讀的其他檔的內容：`~/.ssh/config` 與它真的引進來的每個檔（這個檔 `ours` 除外；不像 install 那樣假設
/// `Include telepy.d` 已經加上去，remove 不加它）。只用來多說一句（[`say_left`]），所以在移除**寫完之後**才讀，讀不到的
/// 檔一個一個當成空的（[`include_graph`] 的 `lenient`）：一個讀不了的檔不該讓其他檔的內容也不見，更不該擋住移除。
/// What else ssh reads: `~/.ssh/config` and every file it really brings in (this file, `ours`, excepted; unlike an
/// install it does not assume `Include telepy.d` is there, as remove never adds it). It only feeds one more sentence
/// ([`say_left`]), so it is read **after** the removal is written, and a file that can't be read counts as empty one
/// by one ([`include_graph`]'s `lenient`): one unreadable file must not lose the others, let alone stop a removal.
/// Only regular files are opened ([`regular`]), so a FIFO among them cannot keep the command from ending.
fn read_besides(f: &Files, ours: &Path) -> Vec<String> {
    let config = if regular(&f.config) { crate::read_or_empty(&f.config).unwrap_or_default() } else { String::new() };
    let brought = include_graph(&config, &f.ssh, &f.path, true, true).unwrap_or_default();
    std::iter::once(config).chain(brought.into_iter().filter(|(p, _)| p != ours).map(|(_, t)| t)).collect()
}

/// 回答完整才收：是 ssh config、列出的主機都有區塊、有裝置就有伺服器區塊、伺服器給了別名時每個裝置都認得出是哪條通道。
/// 少一樣都不能拿來覆寫檔案。/ An answer is taken only when complete: an ssh config, a block for every host listed, the
/// server block whenever there are devices, and with a server alias every device telling its tunnel. Missing any of
/// these, it must not overwrite a file.
fn answer(cfg: &Value, name: &str, id: i64, all_accounts: bool) -> Result<Answer> {
    if !cfg.is_object() || !cfg.at("config").is_string() {
        return Err(anyhow!(tr!("Telepy's answer for {name} is not an ssh config; nothing was changed. Try again, or update telepy (`telepy update`).")));
    }
    // 推理要用到的欄位一定要在：沒有帳號清單的回答分不出「沒有帳號」與「少了一段」。/ The fields the reasoning
    // uses must be there: without the account list "no accounts" can't be told from "a part missing".
    if !cfg.at("usernames").is_array() {
        return Err(anyhow!(tr!("Telepy's answer for {name} has no account list; nothing was changed. Try again, or update telepy (`telepy update`).")));
    }
    let server = sshcfg::server_alias(cfg).to_string();
    let alias = cfg.at("server").at("alias").as_str().filter(|a| !a.is_empty()).map(str::to_string);
    let (gateways, devices): (Vec<sshcfg::Stanza>, Vec<sshcfg::Stanza>) = sshcfg::server_stanzas(cfg).into_iter().partition(|s| s.alias == server);
    let listed: Vec<&str> = cfg.at("hosts").as_array().map(|hs| hs.iter().filter_map(|h| h.at("alias").as_str()).collect()).unwrap_or_default();
    if let Some(a) = listed.iter().find(|a| !devices.iter().any(|d| d.alias == **a)) {
        return Err(anyhow!(tr!("Telepy's answer for {name} lists {a} but has no block for it; nothing was changed. Try again, or update telepy (`telepy update`).")));
    }
    if !devices.is_empty() && gateways.is_empty() {
        return Err(anyhow!(tr!("Telepy's answer for {name} has no block for the server itself; nothing was changed. Try again, or update telepy (`telepy update`).")));
    }
    if let Some(s) = &alias {
        if let Some(d) = devices.iter().find(|d| managed::tunnel_in(&d.options, s) != Some(id)) {
            return Err(anyhow!(tr!("Telepy's answer for {name} has a block for {} that isn't this tunnel's; nothing was changed. Try again, or update telepy (`telepy update`).", d.alias)));
        }
    }
    // 有你能用的帳號（而且要的是全部帳號），卻一個裝置區塊都沒有：不完整，不是「沒有」。/ Accounts you can use (all of
    // them wanted) but not one device block: incomplete, not "none".
    let usable = cfg.at("usernames").as_array().is_some_and(|u| !u.is_empty());
    if all_accounts && usable && devices.is_empty() {
        return Err(anyhow!(tr!("Telepy's answer for {name} lists accounts but no block for any of them; nothing was changed. Try again, or update telepy (`telepy update`).")));
    }
    let known = crate::s(cfg, "known_hosts").lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
    let also = cfg.at("hosts").as_array().map(|hs| hs.iter().filter_map(|h| Some((h.at("alias").as_str()?.to_string(), h.at("also").as_str()?.to_string()))).collect()).unwrap_or_default();
    Ok(Answer { server, alias, gateway: gateways.into_iter().next(), devices, known, carrier: crate::carrier_target(cfg), also })
}

/// `install` 與 `update`。/ `install` and `update`.
pub fn run(api: &Api, what: Run) -> Result<i32> {
    let installing = matches!(what, Run::Install { .. });
    crate::refuse_machine(api, if installing { "config install" } else { "config update" })?;
    let (check, as_json, print, take_over) = match &what {
        Run::Install { print, take_over, .. } => (false, false, *print, *take_over),
        Run::Update { check, json, take_over } => (*check, *json, false, *take_over),
    };
    let me = me(api, true)?;
    let f = files(&api.server, me.id);
    let current_text = crate::read_or_empty(&f.path)?;
    let current = load(&current_text, &f.path, &api.server, me.id)?;
    if let Some(p) = &current {
        if !p.intact && as_json {
            crate::print_json(&json!({ "file": f.path.display().to_string(), "up_to_date": false, "written": false, "state": "edited" }))?;
            return Ok(2);
        }
        if !p.intact && !print {
            if let Some(code) = edited(&f.path, check)? {
                return Ok(code);
            }
        }
    }
    let mut header = match (&what, &current) {
        (_, Some(p)) => p.header.clone(),
        (Run::Install { .. }, None) => Header::new(&api.server, me.id, &me.username, "auto"),
        (Run::Update { .. }, None) if as_json => {
            crate::print_json(&json!({ "file": f.path.display().to_string(), "up_to_date": false, "written": false, "state": "not_installed" }))?;
            return Ok(2);
        }
        (Run::Update { .. }, None) => {
            let old = sshcfg::marked(&crate::read_or_empty(&f.conf)?).len();
            ui::say(ui::Mark::Warn, &tr!("Nothing to update: telepy hasn't put this server's hosts in {} yet.", crate::tilde(&f.path)));
            ui::hint(if old > 0 { ts!("Run `telepy config install --all`: it takes over the blocks in ~/.ssh/telepy.conf after asking.") } else { ts!("Run `telepy config install --all` (or name the tunnels) first.") });
            return Ok(if check { 2 } else { 1 });
        }
    };
    header.username = me.username.clone();
    let d = crate::dashboard(api)?;
    // 清單裡少了 id 的一筆不能當成「不在了」：它的主機會被拿掉。/ An entry without an id is not "gone": its hosts would leave.
    if let Some(t) = d.tunnels.iter().find(|t| t.at("id").as_i64().is_none()) {
        bail!(tr!("Telepy's tunnel list has an entry without an id ({}); nothing was changed. Try again, or update telepy (`telepy update`).", crate::name_of(t)));
    }
    let visible: HashMap<i64, String> = d.tunnels.iter().filter_map(|t| Some((t.at("id").as_i64()?, crate::name_of(t).to_string()))).collect();

    // install：給的參數改範圍。/ install: the arguments change the scope.
    let mut from_menu = false;
    if let Run::Install { tunnels, all, via, .. } = &what {
        // 沒說哪幾條。已經裝過、這一行是要改別的（`--via`、`--take-over`、`--print`）：照現在的範圍做，不必再說一次裝了
        // 什麼。不然有人在終端機前就列出來讓他勾，沒有人可以問就照舊報錯。
        // No tunnels named. Installed already and the line is there to change something else (`--via`, `--take-over`,
        // `--print`): the scope as it is, with no need to say again what is installed. Otherwise someone at a terminal
        // ticks them in a list, and with nobody to ask it is the error it always was.
        let ticked;
        let tunnels = if tunnels.is_empty() && !all {
            if current.is_some() && (via.is_some() || take_over || print) {
                ticked = Vec::new();
            } else {
                if !pick::may_ask(false) {
                    bail!(ts!("Name the tunnels to install, or pass --all."));
                }
                if visible.is_empty() {
                    bail!(ts!("There are no tunnels you can use."));
                }
                // 只裝了幾個帳號的（`box@root`）不算裝好了：勾它就是全部帳號。/ One installed for some accounts only (`box@root`) isn't done: ticking it means all its accounts.
                let partly: Vec<i64> = header.tunnels.iter().filter(|e| e.accounts != Accounts::All).map(|e| e.id).collect();
                let within = |id: &i64| if header.all { !header.excluded.iter().any(|(x, _)| x == id) } else { header.tunnels.iter().any(|e| e.id == *id) };
                let have: Vec<i64> = visible.keys().copied().filter(|id| within(id) && !partly.contains(id)).collect();
                if visible.keys().all(|id| have.contains(id)) {
                    ui::say(ui::Mark::Ok, &tr!("Every tunnel you can use is already in {}.", crate::tilde(&f.path)));
                    ui::hint(ts!("`telepy config update` brings it up to date with Telepy."));
                    return Ok(0);
                }
                ticked = choose::tunnels_to_install(&d, &have, &partly)?;
                from_menu = true;
            }
            &ticked
        } else {
            tunnels
        };
        if let Some(v) = via {
            header.via = v.clone();
        }
        if *all {
            header.all = true;
            header.excluded.clear();
        }
        for raw in tunnels {
            let (t, account) = crate::resolve(&d.tunnels, raw)?;
            let name = crate::name_of(&t).to_string();
            let id = t.at("id").as_i64().ok_or_else(|| anyhow!(tr!("Telepy's tunnel list has an entry without an id ({name}); nothing was changed.")))?;
            let accounts = match account {
                None => Accounts::All,
                Some(acc) => {
                    let cfg = api.get(&format!("/tunnels/server/config/{id}"))?;
                    let uid = cfg.at("usernames").as_array().and_then(|list| list.iter().find(|u| u.at("username").as_str() == Some(acc.as_str()))).and_then(|u| u.at("id").as_i64());
                    let uid = uid.ok_or_else(|| anyhow!(tr!("{name} has no account {acc} you can use.")))?;
                    match header.tunnels.iter().find(|e| e.id == id).map(|e| e.accounts.clone()) {
                        Some(Accounts::Ids(mut ids)) => {
                            if !ids.contains(&uid) {
                                ids.push(uid);
                            }
                            Accounts::Ids(ids)
                        }
                        _ => Accounts::Ids(vec![uid]),
                    }
                }
            };
            header.excluded.retain(|(x, _)| *x != id);
            match header.tunnels.iter_mut().find(|e| e.id == id) {
                Some(e) => {
                    e.accounts = accounts;
                    e.name = name;
                }
                None => header.tunnels.push(Entry { id, name, accounts }),
            }
        }
    }

    // 範圍 → 這次要的通道；不在了的記下來。/ The scope → the tunnels wanted now; the ones gone are noted.
    let selected: Vec<Entry> = if header.all {
        let mut all: Vec<Entry> = d
            .tunnels
            .iter()
            .filter_map(|t| {
                let id = t.at("id").as_i64()?;
                (!header.excluded.iter().any(|(x, _)| *x == id)).then(|| Entry { id, name: crate::name_of(t).to_string(), accounts: header.accounts_of(id) })
            })
            .collect();
        // 固定的順序（名稱、再 id）：清單的排列每次可能不同，檔案不能因此看起來變了。/ A fixed order (name, then id): the
        // list may come in another order each time, and the file must not look changed because of it.
        all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
        all
    } else {
        header.tunnels.iter().filter_map(|e| visible.get(&e.id).map(|name| Entry { id: e.id, name: name.clone(), accounts: e.accounts.clone() })).collect()
    };
    let gone: Vec<String> = header.tunnels.iter().filter(|e| !visible.contains_key(&e.id)).map(|e| e.name.clone()).collect();

    // 1. 回答：每條通道問一次，只收完整的（`answer`）。/ The answers: one request per tunnel, complete ones only (`answer`).
    let mut answers: Vec<(Entry, Answer)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for e in &selected {
        let cfg = api.get(&format!("/tunnels/server/config/{}{}", e.id, e.accounts.query()))?;
        if let Accounts::Ids(ids) = &e.accounts {
            let hosts = cfg.at("hosts").as_array().ok_or_else(|| anyhow!(tr!("This Telepy server is too old to keep the accounts chosen for {}; update the server, or install the tunnel without @account.", e.name)))?;
            let got: Vec<i64> = hosts.iter().filter_map(|h| h.at("username_id").as_i64()).collect();
            let lost = ids.iter().filter(|i| !got.contains(i)).count();
            if lost > 0 {
                notes.push(tr!("{}: {lost} of the accounts chosen for it are no longer yours.", e.name));
            }
        }
        answers.push((e.clone(), answer(&cfg, &e.name, e.id, e.accounts == Accounts::All)?));
    }
    header.tunnels = selected.clone();
    // S：伺服器自己給的別名（記在檔頭；這次一條通道都沒有時就用檔頭記的）。/ S: the alias the server gave itself
    // (kept in the header; used from there when no tunnel is asked about this time).
    if let Some(s) = answers.iter().find_map(|(_, a)| a.alias.clone()) {
        header.alias = s;
    }
    let key = header.alias.clone();
    let server = answers.first().map(|(_, a)| a.server.clone()).unwrap_or_else(|| key.clone());
    let mut known: Vec<String> = Vec::new();
    for l in answers.iter().flat_map(|(_, a)| a.known.iter()) {
        if !known.contains(l) {
            known.push(l.clone());
        }
    }
    let devices: Vec<(String, sshcfg::Stanza)> = answers.iter().flat_map(|(e, a)| a.devices.iter().map(move |d| (e.name.clone(), d.clone()))).collect();
    if installing && !selected.is_empty() && devices.is_empty() {
        bail!(ts!("None of these tunnels has an account you can use."));
    }
    let wants: Vec<managed::Want> = devices
        .iter()
        .map(|(_, d)| managed::Want {
            alias: d.alias.clone(),
            tunnel: managed::tunnel_in(&d.options, &key).unwrap_or(-1),
            user: d.options.iter().find(|(k, _)| k.eq_ignore_ascii_case("User")).map(|(_, v)| v.clone()),
        })
        .collect();
    let mut gateway: Vec<sshcfg::Stanza> = answers.iter().find_map(|(_, a)| a.gateway.clone()).into_iter().collect();
    let carried = match (header.via.as_str(), answers.first().and_then(|(_, a)| a.carrier.clone())) {
        // 一條都沒有：沒有伺服器區塊，連法無從談起。/ None at all: no server block, nothing to carry.
        _ if gateway.is_empty() => false,
        ("ssh", _) => false,
        ("web", None) => bail!(ts!("This Telepy server is too old to be reached through its web port; leave out --via web.")),
        (_, None) => false,
        (_, Some((url, tcp))) => {
            let cmd = crate::proxy_for(&crate::exe_for_config()?, &url, tcp.as_deref(), &header.via, &api.server);
            gateway = sshcfg::with_server_proxy(&gateway, &server, &cmd);
            true
        }
    };

    // 2. 現況：ssh 會讀的每個檔裡的每個主機（`managed::hosts_in`）。檔 0 = 這個檔，1 = ~/.ssh/config，2 = telepy.conf
    // （有被引進來才算），3… = telepy.d 裡別人的檔。/ The current state: every host in every file ssh reads. File 0 =
    // this file, 1 = ~/.ssh/config, 2 = telepy.conf (only when included), 3… = other people's files in telepy.d.
    let config_text = crate::read_or_empty(&f.config)?;
    let conf_text = crate::read_or_empty(&f.conf)?;
    let home = creds::home_dir().display().to_string();
    // ssh 從 ~/.ssh/config 讀得到的每個檔（一張引入圖）。telepy.conf 在圖裡才算；telepy.d 的其他檔一定算（Include 這次
    // 就會加上去）；其餘都是你自己的檔。/ Every file ssh reaches from ~/.ssh/config (one include graph). telepy.conf
    // counts only when it is in it; telepy.d's other files always count (the Include is added this time); the rest are
    // your own files.
    // 照「Include telepy.d 已經加上去」的樣子算（這次就會加），telepy.d 裡別的檔引進來的也算。/ Worked out as if the
    // telepy.d Include were there (it is added this time), so what other telepy.d files include counts too.
    let graph = include_graph(&format!("{config_text}\nInclude {}/*.conf\n", managed::DIR), &f.ssh, &f.path, true, false)?;
    let graph_was = graph.clone();
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (conf_c, path_c) = (canon(&f.conf), canon(&f.path));
    // telepy.conf 若其實就是 telepy.d 裡的某個檔（連結），它就是那個檔，不另外算。/ A telepy.conf that is really one of
    // the telepy.d files (a link) is that file, not another one.
    // （只看 ssh 真的會從 telepy.d 讀的：不是隱藏的 `.conf`。/ Only what ssh really reads from telepy.d: visible `.conf`.）
    let read_from_dir = |e: &std::fs::DirEntry| {
        let n = e.file_name().to_string_lossy().into_owned();
        !n.starts_with('.') && n.ends_with(".conf")
    };
    let conf_read = graph.iter().any(|(p, _)| *p == conf_c) && conf_c != path_c && !std::fs::read_dir(f.ssh.join(managed::DIR)).into_iter().flatten().flatten().filter(read_from_dir).any(|e| canon(&e.path()) == conf_c);
    let others = other_files(&f.ssh.join(managed::DIR), &f.path)?;
    let others_c: Vec<PathBuf> = others.iter().map(|(p, _)| canon(p)).collect();
    let mine: Vec<(PathBuf, String)> = graph.into_iter().filter(|(p, _)| *p != conf_c && *p != path_c && !others_c.contains(p)).collect();
    // 這台伺服器的 SSH 端點：這次的回答，否則檔頭記的；兩個都沒有就什麼都證明不了。/ This server's SSH endpoint: this
    // answer's, else the header's; with neither nothing can be proven.
    let ep: Option<(String, String)> = answers.iter().find_map(|(_, a)| a.gateway.as_ref()).map(managed::endpoint).or_else(|| header.endpoint.clone());
    header.endpoint = ep.clone();
    let mut texts: Vec<String> = vec![current_text.clone(), config_text.clone(), if conf_read { conf_text.clone() } else { String::new() }];
    texts.extend(others.iter().map(|(_, t)| t.clone()));
    texts.extend(mine.iter().map(|(_, t)| t.clone()));
    let mut hosts: Vec<managed::Host> = Vec::new();
    for (n, t) in texts.iter().enumerate() {
        hosts.extend(managed::hosts_in(n, t, &key, ep.as_ref(), n >= 3));
    }
    let older: Vec<&managed::Host> = hosts.iter().filter(|h| h.file == 1 || h.file == 2).filter(|h| matches!(h.role, managed::Role::Device { .. })).collect();

    // 3. 以前裝的 S 的主機怎麼辦：終端機裡問。/ What to do with S's older hosts: asked in a terminal.
    let asked = !older.is_empty() && !take_over && !(check || print || as_json) && std::io::IsTerminal::is_terminal(&std::io::stdin()) && std::io::IsTerminal::is_terminal(&std::io::stderr());
    let action = if older.is_empty() || !(take_over || asked) {
        Older::Keep
    } else if take_over {
        Older::Replace
    } else {
        let listed: Vec<String> = older
            .iter()
            .map(|h| match h.role {
                managed::Role::Device { tunnel, .. } if !visible.contains_key(&tunnel) => tr!("{} (gone from Telepy)", h.alias),
                _ => h.alias.clone(),
            })
            .collect();
        let place = match (older.iter().any(|h| h.file == 2), older.iter().any(|h| h.file == 1)) {
            (true, false) => crate::tilde(&f.conf),
            (false, true) => crate::tilde(&f.config),
            _ => [crate::tilde(&f.conf), crate::tilde(&f.config)].join(ts!(" and ")),
        };
        let question = tr!(
            "\nOlder Telepy hosts for this server are in {place}: {}.\n  [r] replace them with the new file (hosts it doesn't have stay)\n  [d] delete them all\n  [k] keep them as they are (the same names are left out of the new file)\nChoose (r): ",
            listed.join(ts!(", "))
        );
        match crate::ask(&question).as_deref() {
            Some("") | Some("r") | Some("replace") => Older::Replace,
            Some("d") | Some("delete") => Older::Delete,
            Some("k") | Some("keep") => Older::Keep,
            // 看不懂的回答、或輸入結束（Ctrl-D）：什麼都不動。/ An answer not understood, or the end of input (Ctrl-D): nothing moves.
            Some(other) => {
                ui::say(ui::Mark::Warn, &tr!("\"{other}\" isn't one of r, d or k, so the older hosts are kept."));
                Older::Keep
            }
            None => Older::Keep,
        }
    };

    // 4. 規劃與套用（規則全在 `managed::plan`）。/ Plan and apply (every rule lives in `managed::plan`).
    let plan = managed::plan(&hosts, 0, &wants, action);
    let applied = managed::apply(&texts, 0, &hosts, &plan.remove, ep.as_ref());
    let dropped_cfg = applied.get(1).cloned().unwrap_or_else(|| config_text.clone());
    let new_config = managed::add_dir_include(&dropped_cfg, &home);
    let new_conf = if conf_read { applied.get(2).cloned().unwrap_or_else(|| conf_text.clone()) } else { conf_text.clone() };
    let to_drop: Vec<String> = plan.remove.iter().filter_map(|i| hosts.get(*i)).map(|h| h.alias.clone()).collect();
    let mut skipped: Vec<String> = Vec::new();
    let mut older_kept_names: Vec<String> = Vec::new();
    let mut clashes: Vec<String> = Vec::new();
    for ((name, d), why) in devices.iter().zip(&plan.skip) {
        match why {
            None => continue,
            Some(managed::Skip::Older) => older_kept_names.push(d.alias.clone()),
            Some(managed::Skip::Clash(winner)) => clashes.push(tr!("{} ({name}; {} has it)", d.alias, devices.get(*winner).map(|(n, _)| n.as_str()).unwrap_or("?"))),
            Some(managed::Skip::Taken) => {}
        }
        if !skipped.contains(&d.alias) {
            skipped.push(d.alias.clone());
        }
    }
    // 伺服器區塊的別名：平常就是 S；別的檔還有同名的 Host 時加上標記（ssh 會把同名的合起來）。/ The server block's
    // alias: S as a rule; tagged while another file still has a `Host` of that name (ssh would merge the two).
    let mut held: Vec<String> = managed::host_names(&new_config, true);
    if conf_read {
        held.extend(managed::host_names(&new_conf, true));
    }
    for (_, t) in others.iter().chain(mine.iter()) {
        held.extend(managed::host_names(t, true));
        held.extend(managed::references(t));
    }
    // 被引用的名字也不是空的（手寫的 `ProxyJump S` 會改走新的區塊）。/ A referenced name isn't free either (a
    // hand-written `ProxyJump S` would start using the new block).
    held.extend(managed::references(&new_config));
    if conf_read {
        held.extend(managed::references(&new_conf));
    }
    // 這次要寫的裝置名字也不能撞；證明不了的區塊正在跳的名字也不行（不然下次它就變成「證明得了」）。/ Nor may it be a
    // device name written this time, or a name an unproven block jumps through (that block would turn "proven" next time).
    held.extend(devices.iter().map(|(_, d)| d.alias.clone()));
    held.extend(hosts.iter().filter(|h| h.file != 0 && h.role == managed::Role::Other).filter_map(|h| h.jump.clone()));
    let own = std::iter::once(server.clone())
        .chain(std::iter::once(managed::gateway_alias(&server, &api.server, me.id)))
        .chain((2..100).map(|n: u32| format!("{}-{n}", managed::gateway_alias(&server, &api.server, me.id))))
        .find(|a| !held.contains(a))
        .ok_or_else(|| anyhow!(tr!("Every name tried for this server's block is already used in your ssh config ({server}, {}…); nothing was changed.", managed::gateway_alias(&server, &api.server, me.id))))?;
    let written: Vec<sshcfg::Stanza> = gateway.into_iter().chain(devices.iter().zip(&plan.skip).filter(|(_, s)| s.is_none()).map(|((_, d), _)| d.clone())).collect();
    let written = managed::rehome(&written, &server, &own);
    // 寫之前每個檔裡的每個名字（[`managed::left_jumping`] 自己會挑出寫完後沒人叫的）。/ Every name in every file before
    // the write ([`managed::left_jumping`] picks the ones nobody carries afterwards).
    let had: Vec<String> = hosts.iter().map(|h| h.alias.clone()).collect();
    let hosts: Vec<String> = written.iter().filter(|s| s.alias != own).map(|s| s.alias.clone()).collect();
    let older: Vec<String> = older.iter().map(|h| h.alias.clone()).collect();
    let body = if written.is_empty() { String::new() } else { sshcfg::marked_blocks(&written) };
    // 寫出去的檔要過模型自己的檢查：每個裝置都認得出是 S 的（不然下次就會把它當成別人的）。/ The file written must pass
    // the model's own check: every device reads as S's (else the next run would take it for someone else's).
    if let (Some(e), false) = (ep.as_ref(), key.is_empty()) {
        let proven = managed::hosts_in(0, &body, &key, Some(e), false);
        if let Some(a) = hosts.iter().find(|a| !proven.iter().any(|h| h.alias == **a && matches!(h.role, managed::Role::Device { .. }))) {
            bail!(tr!("Telepy's answer gave a block for {a} that doesn't go through the server's own block; nothing was changed. Try again, or update telepy (`telepy update`)."));
        }
    }
    let text = managed::render(&header, &body);
    // 你自己的主機還經過這次拿掉的名稱的：每一種回報都說（跟下面標出來的名稱一樣，寫之前就看得到）。/ Your own hosts
    // that still go through a name this takes away: said by every kind of report (like the marked names below, seen
    // before a write).
    let mut after: Vec<String> = vec![text.clone(), new_config.clone(), if conf_read { new_conf.clone() } else { String::new() }];
    after.extend(others.iter().chain(mine.iter()).map(|(_, t)| t.clone()));
    let left = managed::left_jumping(&had, &after);
    // 伺服器標出來的名稱（這個字在電腦上還有別的意思）：每一種回報都說，寫之前看得到（--print、--check）才來得及改。
    // The names the server marked (the word means something else on a computer): said by every kind of report, and
    // seen before a write (--print, --check) while there is still time to change it.
    let marked: Vec<(String, String)> = answers.iter().flat_map(|(_, a)| a.also.iter().cloned()).collect();
    if print {
        out!("{text}");
        say_also(&marked, &hosts);
        say_left(&left, false);
        return Ok(0);
    }
    let old_body = current.as_ref().map(|p| p.body.clone()).unwrap_or_default();
    let changes = managed::changes(&old_body, &body, &key);
    let kh = f.ssh.join("telepy_known_hosts");
    let kh_was = if known.is_empty() { String::new() } else { crate::read_or_empty(&kh)? };
    let kh_now = if known.is_empty() { String::new() } else { sshcfg::merge_known_hosts(&kh_was, &known) };
    let pending = text != current_text || new_conf != conf_text || new_config != config_text || kh_now != kh_was;
    let shown = crate::tilde(&f.path);

    if check || as_json && !pending {
        let skipped_older = older.iter().filter(|a| skipped.contains(a)).count();
        if as_json {
            crate::print_json(&json!({
                "file": f.path.display().to_string(),
                "up_to_date": !pending,
                "written": false,
                "hosts": hosts,
                "also": also_json(&marked, &hosts),
                "left_jumping": left_json(&left),
                "changes": changes.iter().map(change_json).collect::<Vec<_>>(),
                "skipped": skipped,
                "older": older,
                "gone": gone,
            }))?;
        } else if !pending {
            ui::say(ui::Mark::Ok, &tr!("{shown} is up to date ({}).", ui::count(hosts.len(), noun::HOST)));
            say_also(&marked, &hosts);
            say_left(&left, false);
        } else {
            ui::say(ui::Mark::Warn, &tr!("{shown} is out of date:"));
            print_changes(&changes, &visible, &header.excluded, &skipped, &older_kept_names);
            if !managed::has_dir_include(&config_text, &home) {
                ui::hint(&tr!("{} doesn't include {}/*.conf yet, so ssh doesn't read the file.", crate::tilde(&f.config), managed::DIR));
            }
            if skipped_older > 0 {
                ui::hint(&tr!("~/.ssh/telepy.conf or ~/.ssh/config still has {} for this server; `telepy config update` in a terminal asks what to do with that.", ui::count(skipped_older, noun::OLDER_HOST)));
            }
            say_also(&marked, &hosts);
            say_left(&left, false);
        }
        return Ok(if !check || !pending { 0 } else { 1 });
    }

    // 寫：known_hosts（只換這台的行）、這個檔、telepy.conf、最後 ~/.ssh/config（Include 加上去之前這個檔不會被讀）。
    // Write: known_hosts (this server's lines only), this file, telepy.conf, and ~/.ssh/config last (the file is not
    // read until the Include is there).
    // 寫任何一個之前，讀過的每個檔都還是讀到時的樣子（等你回答的時候，可能有別的程式改了它們）。/ Before writing
    // anything, every file read is still as it was read (something may have changed them while you were answering).
    for (path, was) in [(&f.path, &current_text), (&f.config, &config_text), (&f.conf, &conf_text)].into_iter().chain(others.iter().chain(mine.iter()).map(|(p, t)| (p, t))) {
        unchanged(path, was)?;
    }
    // 也不能多出、少了會被讀到的檔（例如等你回答時，`Include conf.d/*.conf` 底下多了一個檔）。/ Nor may a file ssh
    // reads have appeared or gone (say a new file under `Include conf.d/*.conf` while you were answering).
    if include_graph(&format!("{config_text}\nInclude {}/*.conf\n", managed::DIR), &f.ssh, &f.path, true, false)? != graph_was {
        bail!(ts!("The files your ssh config includes changed while telepy was working; nothing more was written. Run this again."));
    }
    if kh_now != kh_was {
        // ssh 可能剛記下別台裝置的金鑰：寫之前再讀一次、照最新的合併。/ ssh may have just learned another device's key:
        // read again right before writing and merge into the latest.
        let latest = crate::read_or_empty(&kh)?;
        std::fs::create_dir_all(&f.ssh)?;
        crate::write_owner_only(&kh, &sshcfg::merge_known_hosts(&latest, &known))?;
    }
    // 新檔、~/.ssh/config（Include 與裡面的舊區塊一次寫好）、最後才清 telepy.conf：中途失敗時，舊主機還讀得到。
    // The new file, ~/.ssh/config (the Include and its older blocks in one write), telepy.conf last: should anything
    // fail on the way, the older hosts are still read.
    replace(&f.path, &current_text, &text)?;
    let config_changed = replace(&f.config, &config_text, &new_config)?;
    let conf_changed = replace(&f.conf, &conf_text, &new_conf)?;

    if as_json {
        crate::print_json(&json!({
            "file": f.path.display().to_string(),
            "up_to_date": false,
            "written": true,
            "hosts": hosts,
            "also": also_json(&marked, &hosts),
            "left_jumping": left_json(&left),
            "changes": changes.iter().map(change_json).collect::<Vec<_>>(),
            "skipped": skipped,
            "older": older,
            "removed_older": to_drop,
            "gone": gone,
        }))?;
        return Ok(0);
    }
    if config_changed && !managed::has_dir_include(&config_text, &home) {
        ui::say(ui::Mark::Ok, &tr!("Added `Include {}/*.conf` at the top of {}, so ssh reads Telepy's hosts before your own `Host *` defaults.", managed::DIR, crate::tilde(&f.config)));
    }
    if !to_drop.is_empty() {
        let wheres: Vec<String> = [(conf_changed, &f.conf), (config_changed && dropped_cfg != config_text, &f.config)].iter().filter(|(c, _)| *c).map(|(_, p)| tr!("{} (kept as {})", crate::tilde(p), crate::tilde(&backup_of(p)))).collect();
        let (n, wheres, names) = (ui::count(to_drop.len(), noun::OLDER_HOST), wheres.join(ts!(" and ")), to_drop.join(ts!(", ")));
        ui::say(ui::Mark::Ok, &if action == Older::Delete { tr!("Deleted {n} in {wheres}: {names}.") } else { tr!("Replaced {n} in {wheres}: {names}.") });
    }
    if installing && hosts.is_empty() {
        // 一台都沒有：沒有可以連的，也沒有「怎麼連到 Telepy」可說；為什麼沒有，後面那幾行會講（不在 Telepy 了、名字被用了）。
        // Not one host: nothing to connect to and no way in to describe; the lines after this say why (no longer in Telepy, the name is taken).
        ui::say(ui::Mark::Warn, &tr!("Wrote {shown} with no hosts in it."));
        if gone.is_empty() && skipped.is_empty() && clashes.is_empty() {
            ui::hint(ts!("`telepy ls` lists the tunnels you can use; `telepy config install <tunnel>` puts one in."));
        }
    } else if installing {
        ui::say(ui::Mark::Ok, &tr!("Wrote {} to {shown}: {}. Connect with: ssh {}", ui::count(hosts.len(), noun::HOST), hosts.join(ts!(", ")), hosts.first().map(String::as_str).unwrap_or("")));
        ui::say(ui::Mark::Ok, reach_said(if carried { &header.via } else { "ssh" }));
    } else if changes.is_empty() {
        ui::say(ui::Mark::Ok, &tr!("{shown} is up to date ({}).", ui::count(hosts.len(), noun::HOST)));
    } else {
        ui::say(ui::Mark::Ok, &tr!("Updated {shown}:"));
        print_changes(&changes, &visible, &header.excluded, &skipped, &older_kept_names);
    }
    let older_kept: Vec<&str> = older_kept_names.iter().map(String::as_str).collect();
    if !older_kept.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("Left out, older Telepy hosts of the same name are still in ~/.ssh/telepy.conf or ~/.ssh/config: {}.", older_kept.join(ts!(", "))));
        ui::hint(if asked { ts!("You chose to keep them; run this again and choose r or d to move them, or add --take-over.") } else { ts!("Run this in a terminal to replace or delete them, or add --take-over.") });
    }
    let taken: Vec<&str> = skipped.iter().filter(|a| !older_kept.contains(&a.as_str())).map(String::as_str).collect();
    if !taken.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("Left out, the name is already used in your ssh config or by another Telepy server: {}. Set a name prefix for this server (web: SSH config dialog, or ssh_alias_prefix in your settings) and run this again.", taken.join(ts!(", "))));
    }
    if !clashes.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("Not written, the name is taken by another tunnel: {}. Rename one of the tunnels to reach both with plain ssh (`telepy ssh <tunnel>` reaches either).", clashes.join(ts!(", "))));
    }
    for n in &notes {
        ui::say(ui::Mark::Warn, n);
    }
    say_also(&marked, &hosts);
    say_left(&left, true);
    if installing && !gone.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("No longer in Telepy, so left out: {} (deleted, or no longer shared with you).", gone.join(ts!(", "))));
    }
    // 勾出來的只有那幾條：說一聲「全部、連以後新的」怎麼裝。/ Ticking installs just those: say how to get all of them, later ones included.
    if from_menu && !header.all {
        ui::hint(ts!("`telepy config install --all` puts in every tunnel you can use, and `telepy config update` then adds new ones."));
    }
    Ok(0)
}

fn print_changes(changes: &[Change], visible: &HashMap<i64, String>, excluded: &[(i64, String)], skipped: &[String], older: &[String]) {
    let mut g = ui::Group::new("");
    for c in changes {
        let (alias, what) = describe(c, visible, excluded, skipped, older);
        let mark = if matches!(c, Change::Removed(..)) { ui::Mark::Off } else { ui::Mark::Ok };
        g.marked(mark, &alias, what);
    }
    ui::eprint(&[g]);
}

/// `--file` 的目標加上 ssh 會跟它一起讀的每個檔：它自己 Include 的；它若是 `~/.ssh/config` 或會被它讀到（照 Include 的
/// 樣式判斷，還不存在的檔也算），再加上 `~/.ssh/config` 與它的整張引入圖。/ The `--file` target plus every file ssh
/// reads with it: what it includes; and when it is `~/.ssh/config` or read through it (by Include patterns, so a file
/// that doesn't exist yet counts), `~/.ssh/config` and its whole include graph.
fn file_graph(text: &str, file: &Path, ssh: &Path) -> Result<Vec<(PathBuf, String)>> {
    // 這個檔 Include 進來的檔也是 ssh 會一起讀的：裡面的名字算其他。/ What this file includes is read by ssh along with
    // it: those names count as other.
    let mut graph = include_graph(text, ssh, file, false, false)?;
    // 這個檔若是 ~/.ssh/config 本身或被它讀到：ssh 也會一起讀 ~/.ssh/config 與它引進來的每個檔。/ When this file is
    // ~/.ssh/config or read through it, ssh also reads ~/.ssh/config and everything it includes.
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let main = ssh.join("config");
    let main_text = crate::read_or_empty(&main)?;
    let main_graph = include_graph(&main_text, ssh, &main, true, false)?;
    let me_c = canon(file);
    // 會被讀到嗎：已經在圖裡，或某個 Include 的樣式比得到它（還不存在的檔也算）。/ Is it read: already in the graph,
    // or some Include pattern matches it (a file that doesn't exist yet counts too).
    let abs = if file.is_absolute() { file.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(file) };
    let patterns: Vec<PathBuf> = std::iter::once(main_text.as_str()).chain(main_graph.iter().map(|(_, t)| t.as_str())).flat_map(|t| include_patterns(t, ssh)).collect();
    // 樣式裡沒有萬用字元的那段上層也經過連結：一起 canonicalize 再比。/ A pattern's wildcard-free leading folders may
    // be links too: canonicalize them before comparing.
    let me_soft = canon_soft(&abs);
    let soft_pattern = |p: &Path| -> PathBuf {
        let parts: Vec<&std::ffi::OsStr> = p.iter().collect();
        let cut = parts.iter().position(|c| c.to_string_lossy().contains(['*', '?', '['])).unwrap_or(parts.len());
        let head: PathBuf = parts.iter().take(cut).collect();
        let tail: PathBuf = parts.iter().skip(cut).collect();
        canon_soft(&head).join(tail)
    };
    // 最一般的判斷：樣式的上層照實展開成真的資料夾（哪一層經過連結都一樣），目標的資料夾是其中之一、檔名又比得到。
    // The general test: a pattern's folders expanded to the real ones (whichever level goes through a link), the
    // target's folder one of them and its name matching.
    let me_dir = me_soft.parent().map(Path::to_path_buf).unwrap_or_default();
    // macOS 與 Windows 的檔案系統不分大小寫：還不存在的檔，名字也照不分大小寫比。/ macOS and Windows file systems
    // ignore case: a file that doesn't exist yet is compared ignoring case too.
    let fold = |n: &str| if cfg!(any(target_os = "macos", windows)) { n.to_lowercase() } else { n.to_string() };
    let me_name = fold(&me_soft.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut by_folder = false;
    for p in &patterns {
        let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue };
        if managed::glob(&fold(&name.to_string_lossy()), &me_name) && expand_all(dir)?.iter().any(|d| canon_soft(d) == me_dir) {
            by_folder = true;
        }
    }
    let reached = by_folder || main_graph.iter().any(|(p, _)| *p == me_c) || patterns.iter().any(|p| pattern_matches(p, &abs) || pattern_matches(p, &me_c) || pattern_matches(&soft_pattern(p), &me_soft));
    if me_c == canon(&main) || reached {
        if me_c != canon(&main) {
            graph.push((canon(&main), main_text.clone()));
        }
        for (p, t) in main_graph {
            if p != me_c && !graph.iter().any(|(q, _)| *q == p) {
                graph.push((p, t));
            }
        }
    }
    Ok(graph)
}

/// `config install --file <檔>`：寫進你指定的那一個檔，用同一套模型——那個檔裡 S 的舊主機照身分換掉，別人的（手寫、
/// 別台伺服器的）一個字都不動，名字被佔的就不寫並說出來。`config update` 不管這個檔。
/// `config install --file <file>`: into the one file you name, through the same model — S's older hosts in it are
/// replaced by identity, anyone else's (hand-written, another server's) is left exactly as it is, and a name already
/// taken is left out and named. `config update` leaves this file alone.
pub fn into_file(api: &Api, tunnels: &[String], all: bool, print: bool, file: &Path, via: &str) -> Result<i32> {
    crate::refuse_machine(api, "config install")?;
    let d = crate::dashboard(api)?;
    if let Some(t) = d.tunnels.iter().find(|t| t.at("id").as_i64().is_none()) {
        bail!(tr!("Telepy's tunnel list has an entry without an id ({}); nothing was changed. Try again, or update telepy (`telepy update`).", crate::name_of(t)));
    }
    let mut selected: Vec<Entry> = Vec::new();
    // 沒說哪幾條：能問就列出來讓人勾（跟不寫 `--file` 時一樣）。/ No tunnels named: ticked in a list when someone can be asked, as without `--file`.
    let ticked;
    let tunnels = if tunnels.is_empty() && !all && pick::may_ask(false) {
        ticked = choose::tunnels_to_install(&d, &[], &[])?;
        &ticked
    } else {
        tunnels
    };
    if all {
        for t in &d.tunnels {
            if let Some(id) = t.at("id").as_i64() {
                selected.push(Entry { id, name: crate::name_of(t).to_string(), accounts: Accounts::All });
            }
        }
        selected.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    } else if tunnels.is_empty() {
        bail!(ts!("Name the tunnels to install, or pass --all."));
    } else {
        for raw in tunnels {
            let (t, account) = crate::resolve(&d.tunnels, raw)?;
            let name = crate::name_of(&t).to_string();
            let id = t.at("id").as_i64().ok_or_else(|| anyhow!(tr!("Telepy's tunnel list has an entry without an id ({name}); nothing was changed.")))?;
            // 同一條通道的幾個帳號（`box@pi box@root`）併成一次：分開問會各得到一個叫 `box` 的區塊。/ Several accounts of
            // one tunnel go in one request: asked apart, each would come back as `box`.
            let accounts = match account {
                None => Accounts::All,
                Some(acc) => {
                    let cfg = api.get(&format!("/tunnels/server/config/{id}"))?;
                    let uid = cfg.at("usernames").as_array().and_then(|l| l.iter().find(|u| u.at("username").as_str() == Some(acc.as_str()))).and_then(|u| u.at("id").as_i64());
                    Accounts::Ids(vec![uid.ok_or_else(|| anyhow!(tr!("{name} has no account {acc} you can use.")))?])
                }
            };
            match selected.iter_mut().find(|e| e.id == id) {
                Some(e) => {
                    e.accounts = match (&e.accounts, accounts) {
                        (Accounts::Ids(have), Accounts::Ids(more)) => Accounts::Ids(have.iter().chain(more.iter()).fold(Vec::new(), |mut v, i| {
                            if !v.contains(i) {
                                v.push(*i);
                            }
                            v
                        })),
                        _ => Accounts::All,
                    };
                }
                None => selected.push(Entry { id, name, accounts }),
            }
        }
    }
    let mut answers: Vec<(Entry, Answer)> = Vec::new();
    for e in &selected {
        let cfg = api.get(&format!("/tunnels/server/config/{}{}", e.id, e.accounts.query()))?;
        answers.push((e.clone(), answer(&cfg, &e.name, e.id, e.accounts == Accounts::All)?));
    }
    let key = answers.iter().find_map(|(_, a)| a.alias.clone()).unwrap_or_default();
    let server = answers.first().map(|(_, a)| a.server.clone()).unwrap_or_default();
    let ep: Option<(String, String)> = answers.iter().find_map(|(_, a)| a.gateway.as_ref()).map(managed::endpoint);
    let devices: Vec<(String, sshcfg::Stanza)> = answers.iter().flat_map(|(e, a)| a.devices.iter().map(move |d| (e.name.clone(), d.clone()))).collect();
    if devices.is_empty() {
        bail!(ts!("None of these tunnels has an account you can use."));
    }
    let wants: Vec<managed::Want> = devices
        .iter()
        .map(|(_, d)| managed::Want { alias: d.alias.clone(), tunnel: managed::tunnel_in(&d.options, &key).unwrap_or(-1), user: d.options.iter().find(|(k, _)| k.eq_ignore_ascii_case("User")).map(|(_, v)| v.clone()) })
        .collect();
    let mut gateway: Vec<sshcfg::Stanza> = answers.iter().find_map(|(_, a)| a.gateway.clone()).into_iter().collect();
    let carried = match (via, answers.first().and_then(|(_, a)| a.carrier.clone())) {
        ("ssh", _) => false,
        ("web", None) => bail!(ts!("This Telepy server is too old to be reached through its web port; leave out --via web.")),
        (_, None) => false,
        (_, Some((url, tcp))) => {
            let cmd = crate::proxy_for(&crate::exe_for_config()?, &url, tcp.as_deref(), via, &api.server);
            gateway = sshcfg::with_server_proxy(&gateway, &server, &cmd);
            true
        }
    };
    // 現況只有這個檔（檔 1；新寫的區塊是檔 0）。S 的舊主機一律換掉。/ The current state is this one file (file 1; the
    // blocks written now are file 0). S's older hosts are replaced.
    let text = crate::read_or_empty(file)?;
    if managed::parse(&text).is_ok() {
        bail!(tr!("{} is a file `telepy config install` keeps itself; leave out --file to update it.", crate::tilde(file)));
    }
    let ssh = creds::home_dir().join(".ssh");
    let graph = file_graph(&text, file, &ssh)?;
    let mut hosts = managed::hosts_in(1, &text, &key, ep.as_ref(), false);
    for (n, (_, t)) in graph.iter().enumerate() {
        hosts.extend(managed::hosts_in(n.saturating_add(2), t, &key, ep.as_ref(), true));
    }
    let plan = managed::plan(&hosts, 0, &wants, Older::Replace);
    let mut texts = vec![String::new(), text.clone()];
    texts.extend(graph.iter().map(|(_, t)| t.clone()));
    let kept = managed::apply(&texts, 0, &hosts, &plan.remove, ep.as_ref()).get(1).cloned().unwrap_or_else(|| text.clone());
    let mut held = managed::host_names(&kept, true);
    held.extend(devices.iter().map(|(_, d)| d.alias.clone()));
    held.extend(hosts.iter().filter(|h| h.role == managed::Role::Other).flat_map(|h| [Some(h.alias.clone()), h.jump.clone()]).flatten());
    held.extend(managed::references(&kept));
    for (_, t) in &graph {
        held.extend(managed::host_names(t, true));
        held.extend(managed::references(t));
    }
    let tag = managed::gateway_alias(&server, &api.server, 0);
    let own = std::iter::once(server.clone())
        .chain(std::iter::once(tag.clone()))
        .chain((2..100).map(|n: u32| format!("{tag}-{n}")))
        .find(|a| !held.contains(a))
        .ok_or_else(|| anyhow!(tr!("Every name tried for this server's block is already used in {}; nothing was changed.", crate::tilde(file))))?;
    let written: Vec<sshcfg::Stanza> = gateway.into_iter().chain(devices.iter().zip(&plan.skip).filter(|(_, s)| s.is_none()).map(|((_, d), _)| d.clone())).collect();
    let written = managed::rehome(&written, &server, &own);
    let aliases: Vec<String> = written.iter().filter(|s| s.alias != own).map(|s| s.alias.clone()).collect();
    let body = if aliases.is_empty() { String::new() } else { sshcfg::marked_blocks(&written) };
    if let (Some(e), false) = (ep.as_ref(), key.is_empty()) {
        let proven = managed::hosts_in(0, &body, &key, Some(e), false);
        if let Some(a) = aliases.iter().find(|a| !proven.iter().any(|h| h.alias == **a && matches!(h.role, managed::Role::Device { .. }))) {
            bail!(tr!("Telepy's answer gave a block for {a} that doesn't go through the server's own block; nothing was changed. Try again, or update telepy (`telepy update`)."));
        }
    }
    let marked: Vec<(String, String)> = answers.iter().flat_map(|(_, a)| a.also.iter().cloned()).collect();
    let new_text = if kept.is_empty() || kept.ends_with('\n') { format!("{kept}{body}") } else { format!("{kept}\n{body}") };
    // 這個檔裡你自己的主機還經過被換掉的名稱的（[`managed::left_jumping`]）。/ Your own hosts in this file that still go
    // through a name that was replaced ([`managed::left_jumping`]).
    let had: Vec<String> = hosts.iter().map(|h| h.alias.clone()).collect();
    let after: Vec<String> = std::iter::once(new_text.clone()).chain(graph.iter().map(|(_, t)| t.clone())).collect();
    let left = managed::left_jumping(&had, &after);
    if print {
        out!("{body}");
        say_also(&marked, &aliases);
        say_left(&left, false);
        return Ok(0);
    }
    let taken: Vec<&str> = devices.iter().zip(&plan.skip).filter(|(_, s)| s.is_some()).map(|((_, d), _)| d.alias.as_str()).collect();
    if aliases.is_empty() {
        bail!(tr!("Nothing was written: every name is already used in {} ({}).", crate::tilde(file), taken.join(ts!(", "))));
    }
    let known: Vec<String> = answers.iter().flat_map(|(_, a)| a.known.iter().cloned()).fold(Vec::new(), |mut v, l| {
        if !v.contains(&l) {
            v.push(l);
        }
        v
    });
    unchanged(file, &text)?;
    // 會被一起讀到的檔也不能在這段時間變了。/ Nor may the files read with it have changed meanwhile.
    for (p, t) in &graph {
        unchanged(p, t)?;
    }
    if file_graph(&text, file, &ssh)? != graph {
        bail!(ts!("The files your ssh config includes changed while telepy was working; nothing was written. Run this again."));
    }
    if !known.is_empty() {
        let kh = ssh.join("telepy_known_hosts");
        let was = crate::read_or_empty(&kh)?;
        let now = sshcfg::merge_known_hosts(&was, &known);
        if now != was {
            std::fs::create_dir_all(&ssh)?;
            crate::write_owner_only(&kh, &now)?;
        }
    }
    replace(file, &text, &new_text)?;
    if !taken.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("Left out, the name is already used in {}: {}.", crate::tilde(file), taken.join(ts!(", "))));
    }
    ui::say(ui::Mark::Ok, &tr!("Wrote {} to {}: {}. Connect with: ssh {}", ui::count(aliases.len(), noun::HOST), crate::tilde(file), aliases.join(ts!(", ")), aliases.first().map(String::as_str).unwrap_or("")));
    ui::say(ui::Mark::Ok, reach_said(if carried { via } else { "ssh" }));
    say_also(&marked, &aliases);
    say_left(&left, true);
    Ok(0)
}

/// `telepy config remove <通道…> | --all`：只動這個檔，不用問伺服器裡面有什麼（通道刪掉了也拿得掉）。
/// `telepy config remove <tunnel…> | --all`: only this file changes, nothing is asked of the server about its content
/// (a deleted tunnel can be taken out too).
pub fn remove(api: &Api, tunnels: &[String], all: bool) -> Result<i32> {
    let me = me(api, false)?;
    let f = files(&api.server, me.id);
    let text = crate::read_or_empty(&f.path)?;
    let shown = crate::tilde(&f.path);
    let Some(p) = load(&text, &f.path, &api.server, me.id)? else {
        ui::say(ui::Mark::Warn, &tr!("Nothing to remove: telepy hasn't put this server's hosts in {shown}."));
        return Ok(1);
    };
    // 手改過的檔：remove 只會拿掉區塊、留下其餘的改動再重新封好，等於替那些改動蓋章——不做，交給 update 或你自己。
    // An edited file: remove would take blocks out and seal the rest of the edits as its own — it doesn't; that is for
    // update or for you.
    if !p.intact && !all {
        bail!(tr!("{shown} was edited by hand, so telepy won't take tunnels out of it. Run `telepy config update` in a terminal to replace the file (your version is kept as .bak), or edit it yourself."));
    }
    // 檔裡現在的每個名字、ssh 還會讀的其他檔：拿掉之後說得出誰還經過那些名字（[`say_left`]）。/ Every name the file
    // holds now and what else ssh reads: after the removal, who still goes through those names can be said ([`say_left`]).
    let had: Vec<String> = managed::host_names(&p.body, true);
    let ours = std::fs::canonicalize(&f.path).unwrap_or_else(|_| f.path.clone());
    // 整個刪掉也一樣問（沒有終端機就停）：手改的內容不會被一個指令悄悄帶走。/ Deleting it whole asks too (no terminal =
    // stop): hand edits never leave quietly with one command.
    if !p.intact && all {
        if let Some(code) = edited(&f.path, false)? {
            return Ok(code);
        }
    }
    if all {
        let stanzas = sshcfg::parse_stanzas(&p.body);
        let servers = managed::jump_targets(&stanzas);
        let n = stanzas.iter().filter(|s| !servers.contains(&s.alias)).count();
        // (伺服器區塊 = 裝置跳過去的那個；其餘都是裝置。/ The server block = the one devices jump through; the rest are devices.)
        delete_with_backup(&f.path, &text)?;
        ui::say(ui::Mark::Ok, &tr!("Removed {shown} ({}). `telepy config install` puts it back.", ui::count(n, noun::HOST)));
        say_left(&managed::left_jumping(&had, &read_besides(&f, &ours)), true);
        return Ok(0);
    }
    // 沒說哪幾條：有人在終端機前就列出檔裡的通道讓他勾，不然照舊報錯。/ No tunnels named: someone at a terminal ticks
    // them in a list of what the file holds, anyone else gets the error as before.
    let ticked;
    let tunnels = if tunnels.is_empty() {
        if !pick::may_ask(false) {
            bail!(ts!("Name the tunnels to remove, or pass --all."));
        }
        ticked = which_to_remove(&p.header, &p.body, &shown)?;
        ticked.as_slice()
    } else {
        tunnels
    };
    let mut header = p.header.clone();
    let key = header.alias.clone();
    let mut body = p.body.clone();
    let mut taken_out: Vec<String> = Vec::new();
    for raw in tunnels {
        let by_entry = match named(&header.tunnels, raw) {
            Named::Two(other) => bail!(tr!("{raw} is the name of one tunnel and the id of another ({}); nothing was changed. Use the name.", other.name)),
            Named::One(e) => Some((e.id, e.name.clone())),
            Named::Nobody => None,
        };
        // 只認通道名稱與 id（ssh 的別名會隨前綴與帳號變，同一個字下次可能指到別條）。/ Tunnel names and ids only (ssh
        // aliases change with the prefix and accounts, so the same word could mean another tunnel next time).
        let Some((id, name)) = by_entry else { bail!(tr!("{raw} isn't a tunnel in {shown} (give its name or id); nothing was changed.")) };
        let (rest, aliases) = managed::without_tunnel(&body, id, &key);
        // 認不出是哪條通道的區塊（很舊的伺服器沒有 `HostKeyAlias`）不照名字猜：只拿掉檔頭那一行，說清楚。/ Blocks that
        // don't tell their tunnel (a very old server has no `HostKeyAlias`) are never matched by name: only the header
        // line goes, and that is said.
        if aliases.is_empty() {
            ui::say(ui::Mark::Warn, &tr!("No host in {shown} says it is {name}'s (an older server's blocks don't), so only its line in the header goes. `telepy config update` rewrites the file."));
        }
        body = rest;
        header.tunnels.retain(|e| e.id != id);
        if header.all && !header.excluded.iter().any(|(x, _)| *x == id) {
            header.excluded.push((id, name.clone()));
        }
        taken_out.push(if aliases.is_empty() || aliases == [name.clone()] { name } else { tr!("{name} ({})", aliases.join(ts!(", "))) });
    }
    // 範圍空了、檔裡也沒有任何裝置區塊了才刪檔；還有證明不了的區塊就留著。/ The file goes only when the scope is
    // empty and no device block is left in it; unproven blocks keep it.
    // 裝置 = 會跳的區塊（伺服器那一跳自己不跳）。/ Devices = blocks that jump (the server hop itself doesn't).
    let left = sshcfg::parse_stanzas(&body);
    let devices_left = left.iter().filter(|s| !managed::jump_targets(std::slice::from_ref(*s)).is_empty()).count();
    if !header.all && header.tunnels.is_empty() && devices_left == 0 {
        delete_with_backup(&f.path, &text)?;
        ui::say(ui::Mark::Ok, &tr!("Removed {}; nothing was left, so {shown} is gone too.", taken_out.join(ts!(", "))));
        say_left(&managed::left_jumping(&had, &read_besides(&f, &ours)), true);
        return Ok(0);
    }
    let rendered = managed::render(&header, &body);
    replace(&f.path, &text, &rendered)?;
    ui::say(ui::Mark::Ok, &tr!("Removed {} from {shown}.", taken_out.join(ts!(", "))));
    let after: Vec<String> = std::iter::once(rendered).chain(read_besides(&f, &ours)).collect();
    say_left(&managed::left_jumping(&had, &after), true);
    if header.all {
        ui::hint(if taken_out.len() == 1 {
            ts!("`telepy config update` leaves it out from now on; `telepy config install <tunnel>` brings it back.")
        } else {
            ts!("`telepy config update` leaves them out from now on; `telepy config install <tunnel>` brings them back.")
        });
    }
    Ok(0)
}

/// 一個字指的是檔頭裡的哪一條。/ Which of the header's tunnels a word names.
enum Named<'a> {
    One(&'a Entry),
    Nobody,
    /// 是某條的名字、又是另一條（這一條）的 id：不猜。/ One tunnel's name and another's (this one's) id: no guessing.
    Two(&'a Entry),
}

/// 先比名字、再比 id（跟 install 的 `resolve` 一樣：叫「7」的通道不會被 id 7 搶走）。/ The name first, then the id (as
/// install's `resolve`: a tunnel called "7" is never taken for id 7).
fn named<'a>(tunnels: &'a [Entry], raw: &str) -> Named<'a> {
    let by_name = tunnels.iter().find(|e| e.name == managed::one_line(raw));
    let by_id = tunnels.iter().find(|e| e.id.to_string() == raw);
    match (by_name, by_id) {
        (Some(a), Some(b)) if a.id != b.id => Named::Two(b),
        (Some(e), _) | (None, Some(e)) => Named::One(e),
        (None, None) => Named::Nobody,
    }
}

/// 檔頭裡的這一條在指令列上怎麼寫，[`named`] 才讀得回它：名字，名字指到別條（重複、或是別條的 id）就用 id。兩種都不行
/// 就沒有。/ How this tunnel of the header is written on a command line so that [`named`] reads it back: its name, or its
/// id when the name reads as another (taken twice, or another's id). None when neither does.
fn written(tunnels: &[Entry], e: &Entry) -> Option<String> {
    [e.name.clone(), e.id.to_string()].into_iter().find(|w| matches!(named(tunnels, w), Named::One(found) if found.id == e.id))
}

/// `config remove` 的清單：檔頭裡的每一條通道，後面是它在檔裡的主機名（跟通道同名就不重複寫）。
/// The list of `config remove`: every tunnel of the header, followed by its host names in the file (not repeated when it is
/// just the tunnel's name).
fn remove_rows(header: &Header, body: &str) -> Vec<pick::Row> {
    let row = |e: &Entry| {
        let hosts = managed::without_tunnel(body, e.id, &header.alias).1;
        let text = if hosts.len() == 1 && hosts.first() == Some(&e.name) { String::new() } else { hosts.join(", ") };
        pick::Row { name: e.name.clone(), cells: vec![pick::Cell { text, style: color::DIM, right: false }], also: hosts, enabled: true, ..pick::Row::default() }
    };
    header.tunnels.iter().map(row).collect()
}

/// `config remove` 沒說哪幾條：列出來讓人勾。回傳指令列上的寫法，並印出完整的指令。
/// `config remove` without tunnels: they are ticked in a list. Returns them as written on a command line, and prints the
/// full command.
fn which_to_remove(header: &Header, body: &str, shown: &str) -> Result<Vec<String>> {
    if header.tunnels.is_empty() {
        bail!(tr!("{shown} lists no tunnel to take out. `telepy config remove --all` deletes the file."));
    }
    let words = pick::Words { title: ts!("Take tunnels out of your ssh config").to_string(), hint: ts!("type a name"), enter: ts!("remove"), noun: noun::TUNNEL, none_enabled: "" };
    let picked = pick::pick_several(words, remove_rows(header, body))?;
    let those = picked.iter().filter_map(|at| header.tunnels.get(*at));
    let words = those.map(|e| written(&header.tunnels, e).ok_or_else(|| anyhow!(tr!("{} (id {}) can't be written on a command line without reading as another tunnel in {shown}; nothing was changed.", e.name, e.id)))).collect::<Result<Vec<String>>>()?;
    choose::say(&["config", "remove"], None, &words);
    Ok(words)
}

/// `doctor` 的一行：這個人的檔跟 Telepy 現在的通道清單一不一致（一次 dashboard 請求）。沒有檔 = None。回 (記號, 結論,
/// 怎麼辦)。/ `doctor`'s line: whether this person's file matches Telepy's tunnel list now (one dashboard request). No
/// file = None. Returns (mark, finding, what to do).
pub fn doctor_line(api: &Api, user_id: i64, limited: bool) -> Option<(ui::Mark, String, Option<String>)> {
    let f = files(&api.server, user_id);
    let text = std::fs::read_to_string(&f.path).ok()?;
    let shown = crate::tilde(&f.path);
    let p = match managed::parse(&text) {
        Ok(p) => p,
        Err(_) => return Some((ui::Mark::Warn, tr!("{shown} can't be read by this telepy"), None)),
    };
    if !p.intact {
        return Some((ui::Mark::Warn, tr!("{shown} was edited by hand, so `telepy config update` leaves it alone"), None));
    }
    // 限定通道的登入看不到全部：比對只會誤報「不見了」。/ A sign-in limited to some tunnels can't see them all: a
    // comparison would only report false "gone"s.
    if limited {
        return Some((ui::Mark::Ok, tr!("{shown} (not compared: this sign-in is limited to some tunnels)"), None));
    }
    let d = api.get("/api/reverse/server/dashboard").ok()?;
    let visible: Vec<(i64, String)> = d.at("tunnels").as_array()?.iter().filter_map(|t| Some((t.at("id").as_i64()?, crate::name_of(t).to_string()))).collect();
    let drift = managed::drift(&p.header, &visible);
    if drift.is_empty() {
        return Some((ui::Mark::Ok, tr!("{shown} lists Telepy's tunnels as they are ({})", p.header.tunnels.len()), None));
    }
    let mut parts = Vec::new();
    if !drift.added.is_empty() {
        parts.push(tr!("new: {}", drift.added.join(ts!(", "))));
    }
    if !drift.renamed.is_empty() {
        parts.push(tr!("renamed: {}", drift.renamed.iter().map(|(a, b)| format!("{a} → {b}")).collect::<Vec<_>>().join(ts!(", "))));
    }
    if !drift.gone.is_empty() {
        parts.push(tr!("gone: {}", drift.gone.join(ts!(", "))));
    }
    Some((ui::Mark::Warn, tr!("{shown} is behind Telepy ({})", parts.join(ts!("; "))), Some(ts!("run `telepy config update`").to_string())))
}

/// `telepy.d` 裡的每個檔（`doctor`、`uninstall` 用）。/ Every file in `telepy.d` (for `doctor` and `uninstall`).
pub fn installed_files() -> Result<Vec<(PathBuf, String, bool)>> {
    let dir = creds::home_dir().join(".ssh").join(managed::DIR);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => bail!(tr!("can't list {}: {e}\n  Check that you may read that folder.", crate::tilde(&dir))),
    };
    let mut out: Vec<(PathBuf, String, bool)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "conf"))
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t)))
        .filter_map(|(p, t)| managed::parse(&t).ok().map(|m| (p, t.clone(), m.intact)))
        .collect();
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `config remove` 的清單勾出來的字，`remove` 自己讀回來要是同一條：名字，名字指到別條就用 id，兩種都不行就沒有。
    /// What the list of `config remove` writes for a ticked tunnel must read back as that tunnel: its name, its id when the
    /// name reads as another, nothing when neither does.
    #[test]
    fn a_ticked_tunnel_is_written_so_that_remove_reads_it_back() {
        let entry = |id: i64, name: &str| Entry { id, name: name.to_string(), accounts: Accounts::All };
        let tunnels = [entry(1, "box"), entry(2, "box"), entry(3, "nas"), entry(4, "3"), entry(7, "two  blanks"), entry(8, "9"), entry(9, "8")];
        for (at, want) in [(0, Some("box")), (1, Some("2")), (2, Some("nas")), (3, Some("4")), (4, Some("two  blanks")), (5, None), (6, None)] {
            let got = written(&tunnels, &tunnels[at]);
            assert_eq!(got.as_deref(), want, "{}", tunnels[at].name);
            if let Some(word) = got {
                assert!(matches!(named(&tunnels, &word), Named::One(e) if e.id == tunnels[at].id), "{word}");
            }
        }
        assert!(matches!(named(&tunnels, "3"), Named::Two(e) if e.id == 3), "one tunnel's name and another's id: no guessing");
        assert!(matches!(named(&tunnels, "nope"), Named::Nobody));
        assert!(matches!(named(&tunnels, " box\t"), Named::One(e) if e.id == 1), "as the header keeps names: one line, trimmed");
    }

    #[test]
    fn a_marked_name_is_said_only_when_it_is_written() {
        let pair = |alias: &str, kind: &str| (alias.to_string(), kind.to_string());
        let names = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let marked = [pair("github.com", "listed"), pair("10.0.0.5", "address"), pair("42", "address"), pair("localhost", "localhost"), pair("later", "homograph"), pair("left-out", "listed")];
        // (這次寫的, 每一句開頭的名稱) / (what is written, the names each sentence starts with)
        let cases: [(&[&str], &[&str]); 5] = [
            (&["box", "nas"], &[]),
            (&["box", "github.com"], &["github.com: this server's administrators"]),
            (&["github.com", "10.0.0.5", "42", "localhost", "later", "box"], &["10.0.0.5, 42: ssh reads this as an IP address", "localhost: everywhere else", "github.com: this server's administrators"]),
            // 新一點的伺服器說了這裡不認得的種類：不說。/ A kind a newer server says and this telepy doesn't know: unsaid.
            (&["later"], &[]),
            (&[], &[]),
        ];
        for (written, want) in cases {
            let said = also_said(&marked, &names(written));
            assert_eq!(said.len(), want.len(), "{written:?}: {said:?}");
            for (line, start) in said.iter().zip(want) {
                assert!(line.starts_with(start), "{written:?}: {line}");
            }
        }
        assert_eq!(also_json(&marked, &names(&["box", "github.com", "42"])), json!({ "github.com": "listed", "42": "address" }));
        // 兩條通道算出同一個別名、只寫了一個：說一次。/ Two tunnels came to one alias and one was written: said once.
        let twice = [pair("nas-root", "listed"), pair("nas-root", "listed")];
        assert_eq!(also_said(&twice, &names(&["nas-root"])).iter().filter(|l| l.starts_with("nas-root: ")).count(), 1);
        assert_eq!(also_json(&marked, &names(&["box"])), json!({}));
        // 回答裡的 `also` 跟著別名讀進來；沒有這個欄位（舊伺服器）就是沒有。/ An answer's `also` is read with its alias;
        // without the field (an older server) there is none.
        let block = |alias: &str| format!("Host {alias}\n    HostName {alias}\n    User root\n    HostKeyAlias telepy-t.example-24242-device-1\n    ProxyCommand ssh -W %h:%p telepy-t.example-24242\n");
        let cfg = |hosts: Value| json!({ "config": format!("Host telepy-t.example-24242\n    HostName t.example\n    Port 24242\n    User telepy\n{}{}", block("github.com"), block("box")), "server": { "alias": "telepy-t.example-24242" }, "usernames": [{ "id": 1, "username": "root" }], "hosts": hosts });
        let with = cfg(json!([{ "alias": "github.com", "username": "root", "username_id": 1, "also": "listed" }, { "alias": "box", "username": "root", "username_id": 1 }]));
        let without = cfg(json!([{ "alias": "github.com", "username": "root", "username_id": 1 }, { "alias": "box", "username": "root", "username_id": 1, "also": null }]));
        let read = |cfg: &Value| answer(cfg, "t", 1, true).map(|a| a.also);
        assert_eq!(read(&with).ok(), Some(vec![pair("github.com", "listed")]), "{:?}", read(&with).err());
        assert_eq!(read(&without).ok(), Some(Vec::new()), "{:?}", read(&without).err());
    }

    #[test]
    fn the_list_of_remove_shows_each_tunnel_with_its_hosts() {
        let dev = |alias: &str, id: i64| format!("# >>> telepy {alias} >>>\nHost {alias}\n    HostKeyAlias srv-device-{id}\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy {alias} <<<\n");
        let body = format!("{}{}{}", dev("box", 1), dev("nas", 2), dev("nas-root", 2));
        let mut header = Header::new("https://t", 7, "nat", "auto");
        header.alias = "srv".to_string();
        header.tunnels = [(1, "box"), (2, "nas"), (3, "gone")].map(|(id, name)| Entry { id, name: name.to_string(), accounts: Accounts::All }).to_vec();
        let rows = remove_rows(&header, &body);
        let seen: Vec<(&str, &str, bool)> = rows.iter().map(|r| (r.name.as_str(), r.cells[0].text.as_str(), r.enabled)).collect();
        // 跟通道同名的那一個主機不重複寫；檔裡沒有區塊的也列出來（拿得掉它在檔頭的那一行）。
        // A host named like its tunnel isn't repeated; one without a block is listed too (its header line can still go).
        assert_eq!(seen, [("box", "", true), ("nas", "nas, nas-root", true), ("gone", "", true)]);
        assert_eq!(rows[1].also, ["nas", "nas-root"], "a host name typed in full is its tunnel");
    }

    #[test]
    fn include_paths_expand_like_ssh() {
        let home = Path::new("/home/a");
        std::env::set_var("TELEPY_TEST_XDG", "/home/a/.config");
        assert_eq!(expand_tokens("%d/.ssh/conf.d/*.conf", home), "/home/a/.ssh/conf.d/*.conf");
        assert_eq!(expand_tokens("${TELEPY_TEST_XDG}/ssh/*.conf", home), "/home/a/.config/ssh/*.conf");
        assert_eq!(expand_tokens("100%%.conf", home), "100%.conf");
        assert_eq!(expand_tokens("${TELEPY_TEST_UNSET_VARIABLE}x", home), "x");
        assert_eq!(expand_tokens("plain$name%", home), "plain$name%");
        assert_eq!(expand_tokens("hosts/%n.conf", home), "hosts/*.conf", "a per-destination token scans every candidate");
    }

    #[test]
    fn a_pattern_reaches_a_file_that_doesnt_exist_yet() {
        let ssh = Path::new("/home/a/.ssh");
        let pats = include_patterns("Include conf.d/*.conf ~/vscode/[a-z]*\n", ssh);
        assert!(pattern_matches(&pats[0], Path::new("/home/a/.ssh/conf.d/telepy.conf")));
        assert!(!pattern_matches(&pats[0], Path::new("/home/a/.ssh/conf.d/deeper/telepy.conf")), "one part per part");
        assert!(pattern_matches(&pats[1], Path::new("/home/a/vscode/config")));
        let up = include_patterns("Include ../.config/ssh/*.conf\n", ssh);
        assert!(pattern_matches(&up[0], Path::new("/home/a/.config/ssh/telepy.conf")), "{up:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_new_file_through_a_linked_folder_is_still_reached() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles/ssh");
        std::fs::create_dir_all(&real).unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::os::unix::fs::symlink(&real, ssh.join("conf.d")).unwrap();
        let soft = canon_soft(&real.join("new.conf"));
        assert_eq!(soft, std::fs::canonicalize(&real).unwrap().join("new.conf"));
        let pat = include_patterns("Include conf.d/*.conf\n", &ssh).remove(0);
        let head = canon_soft(&ssh.join("conf.d"));
        assert!(pattern_matches(&head.join("*.conf"), &soft), "{pat:?} {head:?} {soft:?}");
    }

    #[test]
    fn the_include_graph_follows_every_part_of_a_glob_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d/team")).unwrap();
        std::fs::write(ssh.join("conf.d/team/work.conf"), "Host box\n    User me\nInclude deeper.conf\n").unwrap();
        std::fs::write(ssh.join("deeper.conf"), "Host deep\n").unwrap();
        std::fs::write(ssh.join("work7.conf"), "Host seven\n").unwrap();
        std::fs::write(ssh.join("quoted name.conf"), "Host quoted\n").unwrap();
        let graph = include_graph("Include conf.d/*/*.conf\nInclude work[0-9].conf \"quoted name.conf\"\n", &ssh, &ssh.join("none"), true, false).unwrap();
        let names: Vec<String> = graph.iter().flat_map(|(_, t)| managed::host_names(t, true)).collect();
        for want in ["box", "deep", "seven", "quoted"] {
            assert!(names.contains(&want.to_string()), "{want}: {names:?}");
        }
        // 經過連結讀到的同一個檔只算一次。/ The same file reached through a link counts once.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(ssh.join("work7.conf"), ssh.join("alias.conf")).unwrap();
            let graph = include_graph("Include work7.conf alias.conf\n", &ssh, &ssh.join("none"), true, false).unwrap();
            assert_eq!(graph.len(), 1);
        }
    }
}
