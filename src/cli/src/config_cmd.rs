//! `telepy config install / update / remove`：這台電腦的 ssh 主機放在 `~/.ssh/telepy.d/<主機>-<標記>.conf`
//! （每個伺服器 + 登入的人一個，整份由這裡產生；格式與純函式在 `managed.rs`）。`install` 加進範圍再整份重寫，
//! `update` 照檔頭記的範圍整份重寫，`remove` 從範圍拿掉。
//!
//! 會刪東西的規則：只在這三件事都成立時，通道的主機才會從檔案裡消失——這份檔是這個人在這台伺服器上裝的、
//! 沒被改過（摘要對得上）、而且登入的憑證沒有限定通道（限定時「看不到」分不出是刪了還是在限定之外）。
//! `telepy.conf` / `~/.ssh/config` 裡這台伺服器以前裝的區塊，在終端機裡問過才換掉或刪掉；沒有終端機就只提示
//! （`--take-over` 給腳本用）。
//!
//! `telepy config install / update / remove`: this computer's ssh hosts live in `~/.ssh/telepy.d/<host>-<tag>.conf`
//! (one per server + signed-in person, generated whole here; format and pure functions in `managed.rs`). `install`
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

use crate::api::Api;
use crate::json::JsonAt;
use crate::managed::{self, Accounts, Change, Entry, Header, OldHost};
use crate::{creds, sshcfg, ui};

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
    let id = p.at("id").as_i64().ok_or_else(|| anyhow!("Telepy's answer about your account has no id; try again, or update telepy (`telepy update`)."))?;
    if strict && p.at("credential").at("tunnel_ids").is_array() {
        bail!(
            "This sign-in is limited to some tunnels, so Telepy can't tell a deleted tunnel from one outside the limit, and telepy won't keep a file it might empty by mistake.\n\
             Sign in without a tunnel limit (`telepy login`), or write the blocks into a file of your own: telepy config install <tunnel> --file ~/.ssh/config"
        );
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
        Err(managed::Unreadable::NotManaged) => bail!("{shown} wasn't written by telepy; move it elsewhere and run this again."),
        Err(managed::Unreadable::Newer(v)) => bail!("{shown} was written by a newer telepy (format {v}); run `telepy update` first."),
        Err(managed::Unreadable::Broken(why)) => bail!("{shown} has a damaged header ({why}); move it elsewhere and run `telepy config install` again."),
    };
    if p.header.server != server || p.header.user_id != user_id {
        bail!("{shown} belongs to user {} on {}, not to this sign-in; move it elsewhere and run this again.", p.header.user_id, p.header.server);
    }
    Ok(Some(p))
}

/// 檔案被改過：`--check` 回報（結束碼 2），終端機裡問要不要換掉（舊的留 .bak），沒有終端機就停。回 `Some(結束碼)` = 不做了。
/// An edited file: `--check` reports it (exit 2), a terminal is asked whether to replace it (the old one kept as
/// .bak), no terminal stops. `Some(code)` = stop here.
fn edited(path: &Path, check: bool) -> Result<Option<i32>> {
    let shown = crate::tilde(path);
    if check {
        ui::say(ui::Mark::Warn, &format!("{shown} was edited by hand, so telepy leaves it as it is."));
        ui::hint("Run `telepy config update` in a terminal to replace it (your version is kept as .bak), and put your own settings in ~/.ssh/config.");
        return Ok(Some(2));
    }
    match crate::ask(&format!("\n{shown} was edited by hand. Replace it? Your version is kept as {}.bak [y/N] ", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).as_deref() {
        Some("y") | Some("yes") => Ok(None),
        Some(_) => {
            eoutln!("Nothing was changed.");
            Ok(Some(1))
        }
        None => bail!("{shown} was edited by hand, so it was left as it is. Run this in a terminal to replace it (your version is kept as .bak), or move your settings to ~/.ssh/config and delete the file."),
    }
}

/// `telepy.d` 裡別的檔（其他伺服器、其他人）。讀不到就停：不知道裡面有什麼名字。/ The other files in `telepy.d`;
/// one that can't be read stops this, as its names are unknown.
fn other_files(dir: &Path, mine: &Path) -> Result<Vec<String>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p == mine || p.extension().is_none_or(|x| x != "conf") {
            continue;
        }
        out.push(crate::read_or_empty(&p)?);
    }
    Ok(out)
}

/// 以前裝的區塊怎麼辦。/ What to do with the older blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Older {
    Replace,
    Delete,
    Keep,
}

/// 寫之前再讀一次：跟一開始讀到的不一樣 = 有別的程式在改，停。/ Read again before writing: different from what was
/// read at first = something else is changing it, so stop.
fn unchanged(path: &Path, was: &str) -> Result<()> {
    if crate::read_or_empty(path)? != was {
        bail!("{} changed while telepy was working; nothing more was written. Run this again.", crate::tilde(path));
    }
    Ok(())
}

/// 寫一個檔：有變才寫，舊的（不是空的）先留 `.bak`。/ Write a file when it changed, the old one (if any) kept as `.bak`.
fn replace(path: &Path, was: &str, now: &str) -> Result<bool> {
    if was == now {
        return Ok(false);
    }
    unchanged(path, was)?;
    if !was.is_empty() {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // 備份不能是 `.conf` 結尾：`Include telepy.d/*.conf` 會讀到它。/ A backup must not end in `.conf`: `Include telepy.d/*.conf` would read it.
        std::fs::write(path.with_file_name(format!("{name}.bak")), was)?;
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
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    std::fs::write(path.with_file_name(format!("{name}.bak")), was)?;
    std::fs::remove_file(path)?;
    Ok(())
}

/// 一個變化給人看的一句。/ One change as a phrase for people.
fn describe(c: &Change, visible: &HashMap<i64, String>, excluded: &[(i64, String)], skipped: &[String], older: &[String]) -> (String, String) {
    match c {
        Change::Added(a) => (a.clone(), "added".into()),
        Change::Changed(a) => (a.clone(), "changed".into()),
        Change::Renamed(from, to) => (to.clone(), format!("renamed from {from}")),
        Change::Server => ("Telepy".into(), "the way to Telepy changed".into()),
        Change::Removed(a, id) => {
            let why = if older.contains(a) {
                "left to the older host of the same name in ~/.ssh/telepy.conf or ~/.ssh/config".to_string()
            } else if skipped.contains(a) {
                "removed: the name is taken elsewhere".to_string()
            } else {
                match id {
                    Some(id) if excluded.iter().any(|(x, _)| x == id) => "removed with telepy config remove".into(),
                    Some(id) if visible.contains_key(id) => "removed: that account is no longer yours".into(),
                    _ => "removed: the tunnel is gone, or no longer shared with you".into(),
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
        if !p.intact && !print {
            if let Some(code) = edited(&f.path, check)? {
                return Ok(code);
            }
        }
    }
    let mut header = match (&what, &current) {
        (_, Some(p)) => p.header.clone(),
        (Run::Install { .. }, None) => Header::new(&api.server, me.id, &me.username, "auto"),
        (Run::Update { .. }, None) => {
            let old = sshcfg::marked(&crate::read_or_empty(&f.conf)?).len();
            ui::say(ui::Mark::Warn, &format!("Nothing to update: telepy hasn't put this server's hosts in {} yet.", crate::tilde(&f.path)));
            ui::hint(if old > 0 { "Run `telepy config install --all`: it takes over the blocks in ~/.ssh/telepy.conf after asking." } else { "Run `telepy config install --all` (or name the tunnels) first." });
            return Ok(if check { 2 } else { 1 });
        }
    };
    header.username = me.username.clone();
    let d = crate::dashboard(api)?;
    // 清單裡少了 id 的一筆不能當成「不在了」：它的主機會被拿掉。/ An entry without an id is not "gone": its hosts would leave.
    if let Some(t) = d.tunnels.iter().find(|t| t.at("id").as_i64().is_none()) {
        bail!("Telepy's tunnel list has an entry without an id ({}); nothing was changed. Try again, or update telepy (`telepy update`).", crate::name_of(t));
    }
    let visible: HashMap<i64, String> = d.tunnels.iter().filter_map(|t| Some((t.at("id").as_i64()?, crate::name_of(t).to_string()))).collect();

    // install：給的參數改範圍。/ install: the arguments change the scope.
    if let Run::Install { tunnels, all, via, .. } = &what {
        if tunnels.is_empty() && !all {
            bail!("Name the tunnels to install, or pass --all.");
        }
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
            let id = t.at("id").as_i64().ok_or_else(|| anyhow!("Telepy's tunnel list has an entry without an id ({name}); nothing was changed."))?;
            let accounts = match account {
                None => Accounts::All,
                Some(acc) => {
                    let cfg = api.get(&format!("/tunnels/server/config/{id}"))?;
                    let uid = cfg.at("usernames").as_array().and_then(|list| list.iter().find(|u| u.at("username").as_str() == Some(acc.as_str()))).and_then(|u| u.at("id").as_i64());
                    let uid = uid.ok_or_else(|| anyhow!("{name} has no account {acc} you can use."))?;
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

    let mut offers: Vec<(String, Vec<sshcfg::Stanza>)> = Vec::new();
    let mut known: Vec<String> = Vec::new();
    let mut server = sshcfg::LEGACY_SERVER_ALIAS.to_string();
    let mut legacy = sshcfg::LEGACY_SERVER_ALIAS.to_string();
    let mut carrier: Option<(String, Option<String>)> = None;
    let mut notes: Vec<String> = Vec::new();
    for e in &selected {
        let cfg = api.get(&format!("/tunnels/server/config/{}{}", e.id, e.accounts.query()))?;
        if !cfg.is_object() || !cfg.at("config").is_string() {
            bail!("Telepy's answer for {} is not an ssh config; nothing was changed. Try again, or update telepy (`telepy update`).", e.name);
        }
        if let Accounts::Ids(ids) = &e.accounts {
            let hosts = cfg.at("hosts").as_array().ok_or_else(|| anyhow!("This Telepy server is too old to keep the accounts chosen for {}; update the server, or install the tunnel without @account.", e.name))?;
            let got: Vec<i64> = hosts.iter().filter_map(|h| h.at("username_id").as_i64()).collect();
            let lost = ids.iter().filter(|i| !got.contains(i)).count();
            if lost > 0 {
                notes.push(format!("{}: {lost} of the accounts chosen for it are no longer yours", e.name));
            }
        }
        server = sshcfg::server_alias(&cfg).to_string();
        legacy = cfg.at("server").at("legacy_alias").as_str().unwrap_or(sshcfg::LEGACY_SERVER_ALIAS).to_string();
        carrier = crate::carrier_target(&cfg);
        offers.push((e.name.clone(), sshcfg::server_stanzas(&cfg)));
        for l in crate::s(&cfg, "known_hosts").lines().filter(|l| !l.trim().is_empty()) {
            if !known.iter().any(|k| k == l) {
                known.push(l.to_string());
            }
        }
    }
    header.tunnels = selected.clone();
    // 名字跟著原本的主人：檔案裡記著哪個別名是哪條通道的。/ Names stay with their owners, as the file records them.
    let previous: Vec<(String, i64)> = current
        .as_ref()
        .map(|p| sshcfg::parse_stanzas(&p.body).into_iter().filter_map(|s| managed::tunnel_of(&s.options).map(|id| (s.alias, id))).collect())
        .unwrap_or_default();
    let (mut stanzas, clashes) = managed::assign(&server, &offers, &previous);
    if installing && !selected.is_empty() && stanzas.iter().all(|s| s.alias == server) {
        bail!("None of these tunnels has an account you can use.");
    }
    let carried = match (header.via.as_str(), carrier) {
        // 一條都沒有：沒有伺服器區塊，連法無從談起。/ None at all: no server block, nothing to carry.
        _ if offers.is_empty() => false,
        ("ssh", _) => false,
        ("web", None) => bail!("This Telepy server is too old to be reached through its web port; leave out --via web."),
        (_, None) => false,
        (_, Some((url, tcp))) => {
            let cmd = crate::proxy_for(&crate::exe_for_config()?, &url, tcp.as_deref(), &header.via, &api.server);
            stanzas = sshcfg::with_server_proxy(&stanzas, &server, &cmd);
            true
        }
    };
    let device_aliases: Vec<String> = stanzas.iter().filter(|s| s.alias != server).map(|s| s.alias.clone()).collect();

    // 別的檔：這台伺服器以前裝的區塊、別人已經用掉的名字。/ The other files: this server's older blocks, names taken.
    let config_text = crate::read_or_empty(&f.config)?;
    let conf_text = crate::read_or_empty(&f.conf)?;
    let others = other_files(&f.ssh.join(managed::DIR), &f.path)?;
    let home = creds::home_dir().display().to_string();
    let (old_conf, _) = managed::old_hosts(&conf_text, &server, &legacy);
    let (old_cfg, _) = managed::old_hosts(&config_text, &server, &legacy);
    let mut older: Vec<OldHost> = old_conf.clone();
    for h in &old_cfg {
        if !older.iter().any(|o| o.alias == h.alias) {
            older.push(h.clone());
        }
    }
    // 別人用掉的名字（手寫的、別台伺服器的、telepy.d 裡別的檔）；這台伺服器的舊區塊不算，所以拿掉之前算也一樣。
    // Names taken elsewhere (hand-written, another server's, other files in telepy.d); this server's older blocks
    // don't count, so computing it before they go gives the same answer.
    let taken = managed::taken(&config_text, &conf_text, &others, &device_aliases, &server, &legacy);
    // 真的會寫進新檔的裝置區塊：「換掉」只拿掉有替代品的舊主機。/ The device blocks the new file will really hold:
    // "replace" only takes older hosts that have a replacement.
    let replacing: Vec<&sshcfg::Stanza> = stanzas.iter().filter(|s| s.alias != server && !taken.contains(&s.alias)).collect();
    let replaced = |h: &OldHost| {
        replacing.iter().any(|s| {
            s.alias == h.alias
                || (h.tunnel.is_some() && managed::tunnel_of(&s.options) == h.tunnel && h.user.is_some() && s.options.iter().find(|(k, _)| k.eq_ignore_ascii_case("User")).map(|(_, v)| v) == h.user.as_ref())
        })
    };
    let asked = !older.is_empty() && !take_over && !(check || print || as_json) && std::io::IsTerminal::is_terminal(&std::io::stdin());
    let action = if older.is_empty() {
        Older::Keep
    } else if take_over {
        Older::Replace
    } else if !asked {
        Older::Keep
    } else {
        let listed: Vec<String> = older.iter().map(|h| if h.tunnel.is_some_and(|id| !visible.contains_key(&id)) { format!("{} (gone from Telepy)", h.alias) } else { h.alias.clone() }).collect();
        let place = match (old_conf.is_empty(), old_cfg.is_empty()) {
            (false, true) => crate::tilde(&f.conf),
            (true, false) => crate::tilde(&f.config),
            _ => format!("{} and {}", crate::tilde(&f.conf), crate::tilde(&f.config)),
        };
        let question = format!(
            "\nOlder Telepy hosts for this server are in {place}: {}.\n  [r] replace them with the new file (hosts it doesn't have stay)\n  [d] delete them all\n  [k] keep them as they are (the same names are left out of the new file)\nChoose (r): ",
            listed.join(", ")
        );
        match crate::ask(&question).as_deref() {
            Some("") | Some("r") | Some("replace") => Older::Replace,
            Some("d") | Some("delete") => Older::Delete,
            Some("k") | Some("keep") => Older::Keep,
            // 看不懂的回答、或輸入結束（Ctrl-D）：什麼都不動。/ An answer not understood, or the end of input (Ctrl-D): nothing moves.
            Some(other) => {
                ui::say(ui::Mark::Warn, &format!("\"{other}\" isn't one of r, d or k, so the older hosts are kept."));
                Older::Keep
            }
            None => Older::Keep,
        }
    };
    let to_drop: Vec<String> = older
        .iter()
        .filter(|h| match action {
            Older::Delete => true,
            Older::Replace => replaced(h),
            Older::Keep => false,
        })
        .map(|h| h.alias.clone())
        .collect();
    // 每個檔只拿它自己裡面的（`drop_old` 也只拿這台伺服器的）。/ Each file loses only its own (and `drop_old` only this server's).
    let in_conf: Vec<String> = to_drop.iter().filter(|a| old_conf.iter().any(|h| &h.alias == *a)).cloned().collect();
    let in_cfg: Vec<String> = to_drop.iter().filter(|a| old_cfg.iter().any(|h| &h.alias == *a)).cloned().collect();
    let new_conf = if in_conf.is_empty() { conf_text.clone() } else { managed::drop_old(&conf_text, &in_conf, &server, &legacy) };
    let dropped_cfg = if in_cfg.is_empty() { config_text.clone() } else { managed::drop_old(&config_text, &in_cfg, &server, &legacy) };
    let new_config = managed::add_dir_include(&dropped_cfg, &home);
    // 留著的舊區塊與別人的名字：新檔不寫同名的（ssh 會把同名的合在一起）。/ Older blocks kept and names taken
    // elsewhere: the new file leaves those names out (ssh would merge same-name hosts).
    let mut skipped: Vec<String> = older.iter().filter(|h| !to_drop.contains(&h.alias) && device_aliases.contains(&h.alias)).map(|h| h.alias.clone()).collect();
    for a in &taken {
        if !skipped.contains(a) {
            skipped.push(a.clone());
        }
    }
    // 伺服器區塊的別名：平常就是伺服器的別名；別的檔已經有同名的 Host（留著的舊區塊、別人的檔、手寫的）時加上標記，
    // 免得 ssh 把兩個同名的一個選項一個選項合起來。/ The server block's alias: the server's own as a rule; with a
    // `Host` of that name in another file (older blocks kept, another person's file, a hand-written one) the tag is
    // added, so ssh never merges the two option by option.
    let named = |t: &str| managed::host_names(t, true).contains(&server);
    let own = if named(&new_config) || named(&new_conf) || others.iter().any(|t| named(t)) { managed::gateway_alias(&server, &api.server, me.id) } else { server.clone() };
    let stanzas = managed::rehome(&stanzas, &server, &own);
    let written: Vec<sshcfg::Stanza> = stanzas.into_iter().filter(|s| !skipped.contains(&s.alias)).collect();
    let older_kept_names: Vec<String> = older.iter().filter(|h| skipped.contains(&h.alias)).map(|h| h.alias.clone()).collect();
    let hosts: Vec<String> = written.iter().filter(|s| s.alias != own).map(|s| s.alias.clone()).collect();
    let body = if written.is_empty() { String::new() } else { sshcfg::marked_blocks(&written) };
    let text = managed::render(&header, &body);
    if print {
        out!("{text}");
        return Ok(0);
    }
    let old_body = current.as_ref().map(|p| p.body.clone()).unwrap_or_default();
    let changes = managed::changes(&old_body, &body);
    let kh = f.ssh.join("telepy_known_hosts");
    let kh_was = if known.is_empty() { String::new() } else { crate::read_or_empty(&kh)? };
    let kh_now = if known.is_empty() { String::new() } else { sshcfg::merge_known_hosts(&kh_was, &known) };
    let pending = text != current_text || new_conf != conf_text || new_config != config_text || kh_now != kh_was;
    let shown = crate::tilde(&f.path);

    if check || as_json && !pending {
        let skipped_older = older.iter().filter(|h| skipped.contains(&h.alias)).count();
        if as_json {
            crate::print_json(&json!({
                "file": f.path.display().to_string(),
                "up_to_date": !pending,
                "written": false,
                "hosts": hosts,
                "changes": changes.iter().map(change_json).collect::<Vec<_>>(),
                "skipped": skipped,
                "older": older.iter().map(|h| h.alias.clone()).collect::<Vec<_>>(),
                "gone": gone,
            }))?;
        } else if !pending {
            ui::say(ui::Mark::Ok, &format!("{shown} is up to date ({} host(s)).", hosts.len()));
        } else {
            ui::say(ui::Mark::Warn, &format!("{shown} is out of date:"));
            print_changes(&changes, &visible, &header.excluded, &skipped, &older_kept_names);
            if !managed::has_dir_include(&config_text, &home) {
                ui::hint(&format!("{} doesn't include {}/*.conf yet, so ssh doesn't read the file.", crate::tilde(&f.config), managed::DIR));
            }
            if skipped_older > 0 {
                ui::hint(&format!("{skipped_older} older Telepy host(s) for this server are in ~/.ssh/telepy.conf or ~/.ssh/config; `telepy config update` in a terminal asks what to do with them."));
            }
        }
        return Ok(if !check || !pending { 0 } else { 1 });
    }

    // 寫：known_hosts（只換這台的行）、這個檔、telepy.conf、最後 ~/.ssh/config（Include 加上去之前這個檔不會被讀）。
    // Write: known_hosts (this server's lines only), this file, telepy.conf, and ~/.ssh/config last (the file is not
    // read until the Include is there).
    if kh_now != kh_was {
        // ssh 可能剛記下別台裝置的金鑰：寫之前再讀一次、照最新的合併。/ ssh may have just learned another device's key:
        // read again right before writing and merge into the latest.
        let latest = crate::read_or_empty(&kh)?;
        std::fs::create_dir_all(&f.ssh)?;
        crate::write_owner_only(&kh, &sshcfg::merge_known_hosts(&latest, &known))?;
    }
    replace(&f.path, &current_text, &text)?;
    let conf_changed = replace(&f.conf, &conf_text, &new_conf)?;
    let config_changed = replace(&f.config, &config_text, &new_config)?;

    if as_json {
        crate::print_json(&json!({
            "file": f.path.display().to_string(),
            "up_to_date": false,
            "written": true,
            "hosts": hosts,
            "changes": changes.iter().map(change_json).collect::<Vec<_>>(),
            "skipped": skipped,
            "older": older.iter().map(|h| h.alias.clone()).collect::<Vec<_>>(),
            "removed_older": to_drop,
            "gone": gone,
        }))?;
        return Ok(0);
    }
    if config_changed && !managed::has_dir_include(&config_text, &home) {
        ui::say(ui::Mark::Ok, &format!("Added `Include {}/*.conf` at the top of {}, so ssh reads Telepy's hosts before your own `Host *` defaults.", managed::DIR, crate::tilde(&f.config)));
    }
    if !to_drop.is_empty() {
        let verb = if action == Older::Delete { "Deleted" } else { "Replaced" };
        let wheres: Vec<String> = [(conf_changed, &f.conf), (config_changed && dropped_cfg != config_text, &f.config)].iter().filter(|(c, _)| *c).map(|(_, p)| format!("{} (kept as {}.bak)", crate::tilde(p), p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).collect();
        ui::say(ui::Mark::Ok, &format!("{verb} {} older Telepy host(s) in {}: {}.", to_drop.len(), wheres.join(" and "), to_drop.join(", ")));
    }
    if installing {
        ui::say(ui::Mark::Ok, &format!("Wrote {} host(s) to {shown}: {}. Connect with: ssh {}", hosts.len(), hosts.join(", "), hosts.first().map(String::as_str).unwrap_or("")));
        ui::say(ui::Mark::Ok, &format!("They reach Telepy {}.", crate::way_in(if carried { &header.via } else { "ssh" })));
    } else if changes.is_empty() {
        ui::say(ui::Mark::Ok, &format!("{shown} is up to date ({} host(s)).", hosts.len()));
    } else {
        ui::say(ui::Mark::Ok, &format!("Updated {shown}:"));
        print_changes(&changes, &visible, &header.excluded, &skipped, &older_kept_names);
    }
    let older_kept: Vec<&str> = older_kept_names.iter().map(String::as_str).collect();
    if !older_kept.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Left out, older Telepy hosts of the same name are still in ~/.ssh/telepy.conf or ~/.ssh/config: {}.", older_kept.join(", ")));
        ui::hint(if asked { "You chose to keep them; run this again and choose r or d to move them, or add --take-over." } else { "Run this in a terminal to replace or delete them, or add --take-over." });
    }
    let taken: Vec<&str> = skipped.iter().filter(|a| !older_kept.contains(&a.as_str())).map(String::as_str).collect();
    if !taken.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Left out, the name is already used in your ssh config or by another Telepy server: {}. Set a name prefix for this server (web: SSH config dialog, or ssh_alias_prefix in your settings) and run this again.", taken.join(", ")));
    }
    if !clashes.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Not written, the name is taken by another tunnel: {}. Rename one of the tunnels to reach both with plain ssh (`telepy ssh <tunnel>` reaches either).", clashes.join(", ")));
    }
    for n in &notes {
        ui::say(ui::Mark::Warn, &format!("{n}."));
    }
    if installing && !gone.is_empty() {
        ui::say(ui::Mark::Warn, &format!("No longer in Telepy, so left out: {} (deleted, or no longer shared with you).", gone.join(", ")));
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

/// `telepy config remove <通道…> | --all`：只動這個檔，不用問伺服器裡面有什麼（通道刪掉了也拿得掉）。
/// `telepy config remove <tunnel…> | --all`: only this file changes, nothing is asked of the server about its content
/// (a deleted tunnel can be taken out too).
pub fn remove(api: &Api, tunnels: &[String], all: bool) -> Result<i32> {
    let me = me(api, false)?;
    let f = files(&api.server, me.id);
    let text = crate::read_or_empty(&f.path)?;
    let shown = crate::tilde(&f.path);
    let Some(p) = load(&text, &f.path, &api.server, me.id)? else {
        ui::say(ui::Mark::Warn, &format!("Nothing to remove: telepy hasn't put this server's hosts in {shown}."));
        return Ok(1);
    };
    if !p.intact {
        if let Some(code) = edited(&f.path, false)? {
            return Ok(code);
        }
    }
    if all {
        let n = sshcfg::parse_stanzas(&p.body).iter().filter(|s| s.options.iter().any(|(k, _)| k.eq_ignore_ascii_case("User"))).count();
        delete_with_backup(&f.path, &text)?;
        ui::say(ui::Mark::Ok, &format!("Removed {shown} ({n} host(s)). `telepy config install` puts it back."));
        return Ok(0);
    }
    if tunnels.is_empty() {
        bail!("Name the tunnels to remove, or pass --all.");
    }
    let mut header = p.header.clone();
    let mut body = p.body.clone();
    let mut taken_out: Vec<String> = Vec::new();
    for raw in tunnels {
        let by_entry = header.tunnels.iter().find(|e| e.name == managed::one_line(raw) || e.id.to_string() == *raw).map(|e| (e.id, e.name.clone()));
        let by_alias = || sshcfg::parse_stanzas(&body).into_iter().find(|s| s.alias == *raw).and_then(|s| managed::tunnel_of(&s.options)).map(|id| (id, header.tunnels.iter().find(|e| e.id == id).map(|e| e.name.clone()).unwrap_or_else(|| raw.clone())));
        let Some((id, name)) = by_entry.or_else(by_alias) else { bail!("{raw} isn't in {shown}; nothing was changed.") };
        let (rest, mut aliases) = managed::without_tunnel(&body, id);
        // 很舊的伺服器產生的區塊沒有 `HostKeyAlias`：照名字拿。/ Blocks from a very old server have no `HostKeyAlias`: by name.
        let rest = if aliases.is_empty() {
            let by_name: Vec<String> = sshcfg::parse_stanzas(&body).into_iter().map(|s| s.alias).filter(|a| *a == name || a == raw).collect();
            if by_name.is_empty() {
                ui::say(ui::Mark::Warn, &format!("{name} has no host in {shown}; only its line in the header goes."));
            }
            aliases = by_name.clone();
            sshcfg::strip_blocks(&body, &by_name)
        } else {
            rest
        };
        body = rest;
        header.tunnels.retain(|e| e.id != id);
        if header.all && !header.excluded.iter().any(|(x, _)| *x == id) {
            header.excluded.push((id, name.clone()));
        }
        taken_out.push(if aliases.is_empty() || aliases == [name.clone()] { name } else { format!("{name} ({})", aliases.join(", ")) });
    }
    if !header.all && header.tunnels.is_empty() {
        delete_with_backup(&f.path, &text)?;
        ui::say(ui::Mark::Ok, &format!("Removed {}; nothing was left, so {shown} is gone too.", taken_out.join(", ")));
        return Ok(0);
    }
    replace(&f.path, &text, &managed::render(&header, &body))?;
    ui::say(ui::Mark::Ok, &format!("Removed {} from {shown}.", taken_out.join(", ")));
    if header.all {
        let them = if taken_out.len() == 1 { "it" } else { "them" };
        ui::hint(&format!("`telepy config update` leaves {them} out from now on; `telepy config install <tunnel>` brings {them} back."));
    }
    Ok(0)
}

/// `doctor` 的一行：這個人的檔跟 Telepy 現在的通道清單一不一致（一次 dashboard 請求）。沒有檔 = None。
/// `doctor`'s line: whether this person's file matches Telepy's tunnel list now (one dashboard request). No file = None.
pub fn doctor_line(api: &Api, user_id: i64, limited: bool) -> Option<(ui::Mark, String)> {
    let f = files(&api.server, user_id);
    let text = std::fs::read_to_string(&f.path).ok()?;
    let shown = crate::tilde(&f.path);
    let p = match managed::parse(&text) {
        Ok(p) => p,
        Err(_) => return Some((ui::Mark::Warn, format!("{shown} can't be read by this telepy"))),
    };
    if !p.intact {
        return Some((ui::Mark::Warn, format!("{shown} was edited by hand, so `telepy config update` leaves it alone")));
    }
    // 限定通道的登入看不到全部：比對只會誤報「不見了」。/ A sign-in limited to some tunnels can't see them all: a
    // comparison would only report false "gone"s.
    if limited {
        return Some((ui::Mark::Ok, format!("{shown} (not compared: this sign-in is limited to some tunnels)")));
    }
    let d = api.get("/api/reverse/server/dashboard").ok()?;
    let visible: Vec<(i64, String)> = d.at("tunnels").as_array()?.iter().filter_map(|t| Some((t.at("id").as_i64()?, crate::name_of(t).to_string()))).collect();
    let drift = managed::drift(&p.header, &visible);
    if drift.is_empty() {
        return Some((ui::Mark::Ok, format!("{shown} lists Telepy's tunnels as they are ({})", p.header.tunnels.len())));
    }
    let mut parts = Vec::new();
    if !drift.added.is_empty() {
        parts.push(format!("new: {}", drift.added.join(", ")));
    }
    if !drift.renamed.is_empty() {
        parts.push(format!("renamed: {}", drift.renamed.iter().map(|(a, b)| format!("{a} → {b}")).collect::<Vec<_>>().join(", ")));
    }
    if !drift.gone.is_empty() {
        parts.push(format!("gone: {}", drift.gone.join(", ")));
    }
    Some((ui::Mark::Warn, format!("{shown} is behind Telepy ({}); run `telepy config update`", parts.join("; "))))
}

/// `telepy.d` 裡的每個檔（`doctor`、`uninstall` 用）。/ Every file in `telepy.d` (for `doctor` and `uninstall`).
pub fn installed_files() -> Vec<(PathBuf, String, bool)> {
    let dir = creds::home_dir().join(".ssh").join(managed::DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<(PathBuf, String, bool)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "conf"))
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t)))
        .filter_map(|(p, t)| managed::parse(&t).ok().map(|m| (p, t.clone(), m.intact)))
        .collect();
    out.sort();
    out
}
