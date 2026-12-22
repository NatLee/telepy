//! 沒填通道時讓人自己選（`ssh`、`sftp`、`status`、`vpn`），以及通道有好幾個帳號、又沒有預設時選帳號。
//! 規則：只缺「哪一台」才問；缺「做什麼」照舊報錯，從來不猜。打錯的名稱也是錯誤，不會跳出選單。什麼時候能問是
//! `pick::may_ask`；不能問的時候這裡的東西都不跑，輸出跟沒有選單時一字不差。選完在 stderr 印一行可以照打的完整指令。
//!
//! Letting people pick the tunnel they left out (`ssh`, `sftp`, `status`, `vpn`), and the account when a tunnel has several
//! and no default. The rule: ask only when "which device" is all that is missing; "what to do" missing stays an error, and
//! nothing is ever guessed. A mistyped name is an error too, never a menu. `pick::may_ask` says when asking is allowed;
//! when it isn't, nothing here runs and the output is what it was without a menu, to the letter. After picking, one line
//! on stderr is the full command, ready to be typed again.

use super::*;
use crate::pick::{self, Cell, Row, Words};

/// 選來做什麼。/ What the pick is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum For {
    /// 連進去：離線的選不了。/ Getting in: offline ones can't be picked.
    Connect,
    /// 看看它：離線的也行。/ Looking at it: offline ones too.
    Look,
}

/// 這條通道有好幾個帳號、沒有預設，也沒說要哪個。/ The tunnel has several accounts, no default, and none was named.
#[derive(Debug)]
pub(crate) struct SeveralAccounts {
    pub(super) tunnel: String,
    pub(super) accounts: Vec<String>,
}

impl std::fmt::Display for SeveralAccounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "'{}' has several accounts; pick one with {}@<account>: {}", self.tunnel, self.tunnel, self.accounts.join(", "))
    }
}

impl std::error::Error for SeveralAccounts {}

fn online(t: &Value) -> bool {
    !matches!(s(t, "health"), "offline" | "never")
}

/// 清單的列：連得上的在前（其餘照伺服器的順序），離線的寫多久以前看到。回傳每一列是 `tunnels` 的第幾條。
/// The menu's rows: the reachable ones first (otherwise the server's order), offline ones with when they were last seen.
/// Also returns which of `tunnels` each row is.
fn rows(d: &Dashboard, what: For, now: i64) -> (Vec<usize>, Vec<Row>) {
    let mut order: Vec<(usize, &Value)> = d.tunnels.iter().enumerate().collect();
    order.sort_by_key(|(_, t)| !online(t));
    order
        .into_iter()
        .map(|(i, t)| {
            let labels = label_list(t);
            let health = s(t, "health");
            let more = match (online(t), latency_of(d, t)) {
                (true, None) => String::new(),
                (true, ms) => table::ms(ms),
                (false, _) => t["last_seen_at"].as_str().map(|at| table::ago(Some(at), now)).unwrap_or_default(),
            };
            let dot = if online(t) { "●" } else { "○" };
            let cells = vec![
                Cell { text: format!("{dot} {health}"), style: color::health(health), right: false },
                Cell { text: more, style: color::DIM, right: true },
                Cell { text: labels.join(" "), style: color::DIM, right: false },
            ];
            (i, Row { name: name_of(t).to_string(), cells, words: labels, enabled: what == For::Look || online(t) })
        })
        .unzip()
}

/// 指名這條通道（與帳號）的字，`resolve` 讀得回同一條：依序試本來打的字（`typed`）、名稱、編號，用第一個讀得回來的。
/// 名稱重複（別人分享的）或有 `@` 而讀成別條時落到編號；連編號都是別條的名稱就說出來，不連到別台去。
/// The text naming this tunnel (and account) that `resolve` reads back as the same one: what was typed (`typed`), its
/// name, its id, the first of them that reads back. The id is for a name taken twice (one shared by someone else) or
/// with an `@` that reads as another; when the id is another tunnel's name too, that is said: never another device.
fn target_text(tunnels: &[Value], t: &Value, account: Option<&str>, typed: Option<&str>) -> Result<String> {
    let with = |who: &str| account.map_or_else(|| who.to_string(), |a| format!("{who}@{a}"));
    let same = |text: &String| resolve(tunnels, text).is_ok_and(|(found, acc)| found.at("id") == t.at("id") && acc.as_deref() == account);
    let id = id_text(t);
    let found = typed.into_iter().chain([name_of(t), id.as_str()]).map(with).find(same);
    found.ok_or_else(|| anyhow!("'{}' (id {id}) can't be written on a command line without reading as another tunnel: one of your tunnels is named like this one's id. Rename one of them.", name_of(t)))
}

fn pick_account(SeveralAccounts { tunnel, accounts }: &SeveralAccounts) -> Result<String> {
    let words = Words { title: format!("Choose an account on {tunnel}"), hint: "type a name", enter: "choose", one: "account", many: "accounts", none_enabled: "" };
    let at = pick::pick(words, accounts.iter().map(|a| Row { name: a.clone(), enabled: true, ..Row::default() }).collect())?;
    accounts.get(at).cloned().ok_or_else(|| pick::Cancelled.into())
}

/// 選一條通道；`accounts` 為真時連帳號一起定下來（預設的那個，沒有預設就再選）。回傳指令列上的寫法，並印出完整的指令。
/// Pick a tunnel; with `accounts` the account is settled too (the default one, else picked). Returns it as written on the
/// command line, and prints the full command.
pub(crate) fn device(api: &Api, d: &Dashboard, word: &str, what: For, accounts: bool) -> Result<String> {
    if d.tunnels.is_empty() {
        bail!("There are no tunnels you can use.");
    }
    if what == For::Connect && !d.tunnels.iter().any(online) {
        bail!("None of your devices is online right now. `telepy ls` shows when each was last seen.");
    }
    let title = match word {
        "ssh" => "Choose a device for ssh",
        "sftp" => "Choose a device for sftp",
        "vpn" => "Choose a device for the VPN",
        _ => "Choose a device",
    };
    let (order, rows) = rows(d, what, now());
    let at = pick::pick(Words { title: title.to_string(), hint: "type a name or a label", enter: if what == For::Connect { "connect" } else { "show" }, one: "device", many: "devices", none_enabled: "Only offline devices match" }, rows)?;
    let t = order.get(at).and_then(|i| d.tunnels.get(*i)).ok_or(pick::Cancelled)?;
    let account = if accounts {
        Some(match account(api, t, None) {
            Ok((_, name)) => name,
            Err(e) => match e.downcast_ref::<SeveralAccounts>() {
                Some(several) => pick_account(several)?,
                None => return Err(e),
            },
        })
    } else {
        None
    };
    let target = target_text(&d.tunnels, t, account.as_deref(), None)?;
    say_command(word, None, &target);
    Ok(target)
}

/// 同 [`prepare_ssh`]，但通道有好幾個帳號、沒說要哪個時，能問就問。第三個 = 定下來的目標。
/// Like [`prepare_ssh`], but when the tunnel has several accounts and none was named, ask if that is possible. The
/// third value is the settled target.
pub(super) fn prepare_or_ask(api: &Api, word: &str, tunnels: &[Value], raw: &str, opts: &SshOpts) -> Result<(PathBuf, String, String)> {
    // 先試再問：帳號定得下來的（平常都是）不必為了問而多問伺服器一次。/ Try first, ask after: an account that settles by
    // itself (the usual case) costs no extra request just to find out.
    let e = match prepare_ssh(api, tunnels, raw, opts) {
        Err(e) if pick::may_ask(false) => e,
        done => return done.map(|(file, alias)| (file, alias, raw.to_string())),
    };
    let Some(several) = e.downcast_ref::<SeveralAccounts>() else { return Err(e) };
    let target = ask_account(word, tunnels, raw, several)?;
    prepare_ssh(api, tunnels, &target, opts).map(|(file, alias)| (file, alias, target))
}

/// 從那幾個帳號裡選一個，回傳接上帳號的目標（[`target_text`] 寫的），並印出完整的指令。
/// Pick one of those accounts; returns the target with it (written by [`target_text`]) and prints the full command.
fn ask_account(word: &str, tunnels: &[Value], raw: &str, several: &SeveralAccounts) -> Result<String> {
    let (t, _) = resolve(tunnels, raw)?;
    let target = target_text(tunnels, &t, Some(&pick_account(several)?), Some(raw))?;
    say_command(word, Some(raw), &target);
    Ok(target)
}

/// 目標沒說帳號、通道又有好幾個而且沒有預設時，選一個接上去；其他都照原樣。
/// When the target names no account and the tunnel has several without a default, pick one and add it; anything else stays as it is.
pub(super) fn with_account(api: &Api, word: &str, tunnels: &[Value], raw: &str) -> Result<String> {
    let (t, named) = resolve(tunnels, raw)?;
    let Some(e) = named.is_none().then(|| account(api, &t, None).err()).flatten() else { return Ok(raw.to_string()) };
    // 別的錯誤留給後面說。/ Any other error is reported further on.
    e.downcast_ref::<SeveralAccounts>().map_or_else(|| Ok(raw.to_string()), |several| ask_account(word, tunnels, raw, several))
}

fn say_command(word: &str, typed: Option<&str>, target: &str) {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // 不折行：要能整條複製。/ Never wrapped: it has to copy whole.
    eoutln!("{} {}", color::err(color::DIM, "→"), color::err(color::CODE, &reusable(&args, &valued(word), word, typed, target)));
}

/// 這個子指令（與全域）會吃掉下一個字的選項，直接問 clap。/ The options of this subcommand (and the global ones) that take the next word, asked of clap itself.
fn valued(word: &str) -> Vec<String> {
    let root = Cli::command();
    let of = |c: &clap::Command| -> Vec<String> {
        c.get_arguments()
            .filter(|a| !a.is_positional() && a.get_action().takes_values())
            .flat_map(|a| a.get_long_and_visible_aliases().unwrap_or_default().into_iter().map(|l| format!("--{l}")).chain(a.get_short().map(|s| format!("-{s}"))))
            .collect()
    };
    of(&root).into_iter().chain(root.find_subcommand(word).map(of).unwrap_or_default()).collect()
}

/// 打的那一行加上選的通道（純函式）：換掉本來打的那個 `typed`，沒打就接在子指令後面。不印可能是秘密的東西：`--token`
/// 的值，與 `--` 後面給裝置的指令（shell 已經把 `"$TOKEN"` 展開了）。
/// The line that was typed with the picked tunnel in it (pure): in place of `typed`, or right after the subcommand when
/// none was typed. What may be a secret is not printed: the value of `--token`, and the device's command after `--` (the
/// shell has already expanded a `"$TOKEN"` in it).
fn reusable(args: &[String], valued: &[String], word: &str, typed: Option<&str>, target: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    // 子指令在 `out` 的第幾個、`typed` 在第幾個。/ Where in `out` the subcommand is, and `typed`.
    let (mut command, mut named) = (None, None);
    let mut value_of: Option<&str> = None;
    for a in args {
        if let Some(flag) = value_of.take() {
            out.push(if flag == "--token" { "…".to_string() } else { shell_word(a) });
        } else if a == "--" {
            out.extend(["--".to_string(), "…".to_string()]);
            break;
        } else if a.starts_with("--token=") {
            out.push("--token=…".to_string());
        } else {
            if valued.contains(a) {
                value_of = Some(a);
            } else if command.is_none() && a == word {
                command = Some(out.len());
            } else if named.is_none() && typed == Some(a.as_str()) {
                named = Some(out.len());
            }
            out.push(shell_word(a));
        }
    }
    let place = command.map_or(0, |c| c.saturating_add(1)).min(out.len());
    match named.and_then(|n| out.get_mut(n)) {
        Some(old) => *old = shell_word(target),
        None => out.insert(place, shell_word(target)),
    }
    format!("telepy {}", out.join(" "))
}

/// 一個字怎麼打進 shell：沒有特別的字就照原樣。/ How a word is typed into a shell: as it is when nothing in it is special.
fn shell_word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "@%+=:,./_-".contains(c) || (cfg!(windows) && c == '\\')) {
        return w.to_string();
    }
    if cfg!(windows) {
        return format!("\"{}\"", w.replace('"', "\\\""));
    }
    format!("'{}'", w.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel(id: i64, name: &str, health: &str) -> Value {
        json!({ "id": id, "host_friendly_name": name, "health": health, "reverse_port": id, "labels": ["env=prod"], "last_seen_at": "2026-12-20T00:00:00Z" })
    }

    #[test]
    fn a_picked_row_names_its_own_tunnel() {
        let tunnels = [tunnel(1, "box", "online"), tunnel(2, "box", "online"), tunnel(3, "me@home", "online"), tunnel(4, "nas", "online"), tunnel(5, "nas@pi", "online")];
        // (第幾條, 帳號, 本來打的字, 寫成) / (which tunnel, account, what was typed, written as)
        for (i, account, typed, want) in [
            (0, Some("pi"), None, "box@pi"),
            (0, None, None, "box"),
            (1, Some("pi"), None, "2@pi"),
            (1, None, None, "2"),
            (2, None, None, "me@home"),
            (2, Some("pi"), None, "3@pi"),
            (3, Some("pi"), None, "4@pi"),
            (3, Some("root"), None, "nas@root"),
            (4, None, None, "nas@pi"),
            // 打的字讀得回來就照打的；讀不回來（沒打名稱、名稱裡有 `@`）才換。/ What was typed stays when it reads back; else the name, else the id.
            (3, Some("root"), Some("4"), "4@root"),
            (3, Some("root"), Some("04"), "04@root"),
            (3, Some("root"), Some(""), "nas@root"),
            (2, Some("pi"), Some("me@home"), "3@pi"),
        ] {
            let text = target_text(&tunnels, &tunnels[i], account, typed).unwrap();
            assert_eq!(text, want);
            let (found, acc) = resolve(&tunnels, &text).unwrap();
            assert_eq!((found["id"].clone(), acc.as_deref()), (tunnels[i]["id"].clone(), account), "{want}");
        }
        // 名稱跟別條重複、編號又是另一條的名稱：沒有一種寫法只指它，就說出來，不連到別台。
        // A name shared with another tunnel and an id that is a third one's name: no spelling names only it, so that is said.
        let clash = [tunnel(1, "box", "online"), tunnel(2, "box", "online"), tunnel(3, "2", "online")];
        let said = target_text(&clash, &clash[1], Some("pi"), None).unwrap_err().to_string();
        assert!(said.contains("'box' (id 2)") && said.contains("Rename"), "{said}");
        assert_eq!(target_text(&clash, &clash[1], Some("pi"), Some("02")).unwrap(), "02@pi", "what was typed did name it");
        assert_eq!(target_text(&clash, &clash[2], None, None).unwrap(), "2", "the tunnel that is named 2");
    }

    #[test]
    fn offline_devices_come_last_and_can_only_be_looked_at() {
        let d = Dashboard { tunnels: vec![tunnel(1, "old", "offline"), tunnel(2, "box", "online"), tunnel(3, "new", "never"), tunnel(4, "slow", "degraded")], latency: json!({ "2": 8.2 }) };
        let now = table::parse_iso("2026-12-22T00:00:00Z").unwrap();
        let (order, list) = rows(&d, For::Connect, now);
        assert_eq!(order, [1, 3, 0, 2]);
        assert_eq!(list.iter().map(|r| r.enabled).collect::<Vec<_>>(), [true, true, false, false]);
        assert_eq!(list[0].cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["● online", "8 ms", "env=prod"]);
        assert_eq!(list[1].cells[1].text, "", "no latency yet");
        assert_eq!(list[2].cells[1].text, "2d ago");
        assert!(rows(&d, For::Look, now).1.iter().all(|r| r.enabled));
    }

    #[test]
    fn the_printed_command_is_what_was_typed_with_the_device_in_it() {
        for (args, word, typed, want) in [
            (&["ssh"][..], "ssh", None, "telepy ssh box@pi"),
            (&["--server", "https://t", "ssh", "-L", "8080:localhost:80"], "ssh", None, "telepy --server https://t ssh box@pi -L 8080:localhost:80"),
            (&["ssh", "--ssh-opt", "-o BatchMode=yes"], "ssh", None, "telepy ssh box@pi --ssh-opt '-o BatchMode=yes'"),
            (&["vpn", "192.168.1.0/24", "--check"], "vpn", None, "telepy vpn box@pi 192.168.1.0/24 --check"),
            (&["--server", "ssh", "ssh"], "ssh", None, "telepy --server ssh ssh box@pi"),
            (&["ssh", "-N", "box"], "ssh", Some("box"), "telepy ssh -N box@pi"),
            (&["ssh", "-i", "box", "box"], "ssh", Some("box"), "telepy ssh -i box box@pi"),
            (&["ssh", "box", "--identity", "box"], "ssh", Some("box"), "telepy ssh box@pi --identity box"),
            // 只有一條通道、沒打名稱，只選了帳號。/ One tunnel, no name typed, only the account picked.
            (&["vpn", "10.9.0.0/24"], "vpn", Some("box"), "telepy vpn box@pi 10.9.0.0/24"),
            (&["--token", "tpt_secret", "ssh"], "ssh", None, "telepy --token … ssh box@pi"),
            (&["ssh", "--token=tpt_secret"], "ssh", None, "telepy ssh box@pi --token=…"),
            (&["ssh", "--token", "tpt_secret"], "ssh", None, "telepy ssh box@pi --token …"),
            (&["ssh", "--", "deploy", "--key", "tpt_secret"], "ssh", None, "telepy ssh box@pi -- …"),
            (&["ssh", "--ssh-opt", "--", "--token", "tpt_secret"], "ssh", None, "telepy ssh box@pi --ssh-opt -- --token …"),
        ] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let got = reusable(&args, &valued(word), word, typed, "box@pi");
            assert_eq!(if cfg!(windows) { got.replace('"', "'") } else { got.clone() }, want);
            assert!(!got.contains("tpt_secret"));
        }
    }
}
