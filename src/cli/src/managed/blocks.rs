//! 動手改區塊：照規劃拿掉舊主機（`apply`）、換伺服器別名（`rehome`）、比對新舊兩份（`changes`）、拿掉一條通道。
//! Changing blocks: removing older hosts by the plan (`apply`), the server alias (`rehome`), comparing two sets
//! (`changes`), dropping one tunnel.

use super::*;
use crate::sshcfg::{self, Stanza};

/// 照規劃改 ssh 讀的那些檔（`texts[i]` = 檔 i），照身分動手：
/// 1. 拿掉要走的裝置的標記區塊，以及它所屬伺服器的 `shared` 區塊裡它的名字（同一個檔）；
/// 2. S 的伺服器區塊（同一個檔、同一個 SSH 端點才算）在其他讀得到的檔裡都沒有一行再提到時也走。新檔（`ours`）整份
///    重寫、有自己的伺服器區塊，它的行不算「提到」，也不在這裡改。
///
/// 回傳每個檔的新內容；呼叫的一方只寫它管的那幾個。
///
/// Apply the plan to the files ssh reads (`texts[i]` = file i), acting on identities:
/// 1. the marked blocks of the devices that go, and their names in their own server's `shared` block (same file);
/// 2. an S server block (same file, same SSH endpoint) goes too once no line in the other files read names it. The
///    new file (`ours`) is rewritten whole with a server block of its own: its lines don't count, and it isn't changed
///    here.
///
/// Returns every file's new text; the caller writes only the ones it manages.
pub fn apply(texts: &[String], ours: usize, hosts: &[Host], remove: &[usize], endpoint: Option<&(String, String)>) -> Vec<String> {
    let cut = |text: &str, ranges: &[(usize, usize)]| -> String {
        text.split_inclusive('\n').enumerate().filter(|(i, _)| !ranges.iter().any(|(a, z)| i >= a && i <= z)).map(|(_, l)| l).collect()
    };
    if remove.is_empty() {
        return texts.to_vec();
    }
    let gone: Vec<&Host> = remove.iter().filter_map(|i| hosts.get(*i)).collect();
    let mut out: Vec<String> = texts
        .iter()
        .enumerate()
        .map(|(f, t)| {
            let here: Vec<&&Host> = gone.iter().filter(|h| h.file == f).collect();
            let ranges: Vec<(usize, usize)> = here.iter().filter_map(|h| h.block).collect();
            let mut t = cut(t, &ranges);
            let mut vias: Vec<&str> = here.iter().filter_map(|h| h.via.as_deref()).collect();
            vias.dedup();
            for via in vias {
                let names: Vec<String> = here.iter().filter(|h| h.via.as_deref() == Some(via)).map(|h| h.alias.clone()).collect();
                t = sshcfg::release_shared(&t, &names, via);
            }
            t
        })
        .collect();
    let Some(ep) = endpoint else { return out };
    let gateways: Vec<(usize, String)> = hosts.iter().filter(|h| h.role == Role::Gateway && h.file != ours).map(|h| (h.file, h.alias.clone())).collect();
    for (f, g) in gateways {
        let Some(text) = out.get(f) else { continue };
        let v = view(text);
        let Some(b) = v.blocks.iter().find(|b| b.name == g && !b.stray && matches!(b.sections.as_slice(), [s] if s.names == [g.clone()] && telepy_form(s, Part::Gateway) && endpoint_of(&s.options) == *ep)) else { continue };
        let range = (b.start, b.end);
        let used = out.iter().enumerate().filter(|(i, _)| *i != ours).any(|(i, t)| named_in(t, if i == f { std::slice::from_ref(&range) } else { &[] }).contains(&g));
        if !used {
            if let Some(t) = out.get_mut(f) {
                *t = cut(t, &[range]);
            }
        }
    }
    out
}

/// 別的區塊跳過去的那些別名（`ProxyCommand ssh -W … <別名>`、`ProxyJump <別名>`）：它們是伺服器區塊。這比看
/// `HostKeyAlias` 可靠——伺服器的網域本身可能就含 `-device-`。/ The aliases other blocks jump through (`ProxyCommand
/// ssh -W … <alias>`, `ProxyJump <alias>`): those are server blocks. More reliable than the `HostKeyAlias`, as a
/// server's domain may itself hold `-device-`.
pub fn jump_targets(stanzas: &[Stanza]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in stanzas {
        for (k, v) in &s.options {
            let target = if k.eq_ignore_ascii_case("ProxyCommand") && v.starts_with("ssh ") {
                v.split_whitespace().last()
            } else if k.eq_ignore_ascii_case("ProxyJump") {
                v.split_whitespace().next()
            } else {
                None
            };
            if let Some(t) = target.filter(|t| !out.iter().any(|o| o == t)) {
                out.push(t.to_string());
            }
        }
    }
    out
}

/// 換成這個檔自己的伺服器別名：伺服器區塊改名，裝置區塊的 `ProxyCommand ssh -W %h:%p <伺服器>` / `ProxyJump` 跟著改。
/// Use this file's own server alias: the server block is renamed and the devices' `ProxyCommand ssh -W %h:%p
/// <server>` / `ProxyJump` follow.
pub fn rehome(stanzas: &[Stanza], server: &str, own: &str) -> Vec<Stanza> {
    stanzas
        .iter()
        .map(|s| {
            let alias = if s.alias == server { own.to_string() } else { s.alias.clone() };
            let options = s
                .options
                .iter()
                .map(|(k, v)| {
                    let points_at = |v: &str| v.split_whitespace().last() == Some(server);
                    if k.eq_ignore_ascii_case("ProxyCommand") && v.starts_with("ssh ") && points_at(v) {
                        let cut = v.len().saturating_sub(server.len());
                        (k.clone(), format!("{}{own}", v.get(..cut).unwrap_or(v)))
                    } else if k.eq_ignore_ascii_case("ProxyJump") && v == server {
                        (k.clone(), own.to_string())
                    } else {
                        (k.clone(), v.clone())
                    }
                })
                .collect();
            Stanza { alias, options }
        })
        .collect()
}

/// 新舊兩份區塊的差別（給人看）。/ What changed between two sets of blocks (for people).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Added(String),
    Changed(String),
    Renamed(String, String),
    Removed(String, Option<i64>),
    /// 伺服器區塊（連 Telepy 的方式、port、金鑰）變了。/ The server block (how Telepy is reached, port, keys) changed.
    Server,
}

/// 裝置的身分：(通道 id, 帳號)。/ A device's identity: (tunnel id, account).
type Identity = (i64, Option<String>);

/// 比對兩份區塊，用身分（通道、帳號）而不是名字：同一個身分換了名字 = 改名。
/// Compare two sets of blocks by identity (tunnel, account), not by name: the same identity under another name = a rename.
pub fn changes(old_body: &str, new_body: &str, server: &str) -> Vec<Change> {
    let split = |body: &str| -> (Vec<Stanza>, Vec<(Stanza, Identity)>) {
        let mut servers = Vec::new();
        let mut devices = Vec::new();
        for s in sshcfg::parse_stanzas(body) {
            match tunnel_in(&s.options, server) {
                Some(t) => {
                    let user = option(&s.options, "User").map(unquote);
                    devices.push((s, (t, user)));
                }
                None => servers.push(s),
            }
        }
        (servers, devices)
    };
    let (old_srv, old_dev) = split(old_body);
    let (new_srv, new_dev) = split(new_body);
    let mut out = Vec::new();
    if old_srv.first().map(|s| &s.options) != new_srv.first().map(|s| &s.options) {
        out.push(Change::Server);
    }
    // 用身分配對：同一個身分、同一個名字 = 可能改了內容；換了名字 = 改名。名字互換也一樣正確。/ Paired by identity:
    // the same identity under the same name = maybe changed; under another name = renamed. Swapped names come out right too.
    let mut matched: Vec<usize> = Vec::new();
    for (n, id) in &new_dev {
        match old_dev.iter().position(|(_, oid)| oid == id) {
            Some(i) => {
                matched.push(i);
                match old_dev.get(i) {
                    Some((o, _)) if o.alias != n.alias => out.push(Change::Renamed(o.alias.clone(), n.alias.clone())),
                    Some((o, _)) if o.options != n.options => out.push(Change::Changed(n.alias.clone())),
                    _ => {}
                }
            }
            None => out.push(Change::Added(n.alias.clone())),
        }
    }
    for (i, (o, (t, _))) in old_dev.iter().enumerate() {
        if !matched.contains(&i) {
            out.push(Change::Removed(o.alias.clone(), Some(*t)));
        }
    }
    out
}

/// 從檔案的內容推回 S（`# alias` 那一行之前寫的檔）：裝置的 `HostKeyAlias` 去掉 `-device-<id>`，全部一樣才算。
/// S from a file's blocks (files written before the `# alias` line): the devices' `HostKeyAlias` without
/// `-device-<id>`, only when all agree.
pub fn infer_alias(body: &str) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    // 只看會跳的（裝置）：伺服器區塊自己的 HostKeyAlias 可能也含 `-device-`。/ Only blocks that jump (devices): a server
    // block's own HostKeyAlias may hold `-device-` too.
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    for s in sections(&lines).iter().filter(|s| s.jump.is_some()) {
        if let Some((prefix, id)) = option(&s.options, "HostKeyAlias").and_then(|v| v.rsplit_once("-device-")) {
            if id.parse::<i64>().is_ok() && !found.iter().any(|f| f == prefix) {
                found.push(prefix.to_string());
            }
        }
    }
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// 拿掉一條通道的區塊（看 `HostKeyAlias S-device-<id>`）。伺服器區塊留著。/ Drop a tunnel's blocks (by
/// `HostKeyAlias S-device-<id>`); the server block stays.
pub fn without_tunnel(body: &str, id: i64, server: &str) -> (String, Vec<String>) {
    let aliases: Vec<String> = sshcfg::parse_stanzas(body).into_iter().filter(|s| tunnel_in(&s.options, server) == Some(id)).map(|s| s.alias).collect();
    (sshcfg::strip_blocks(body, &aliases), aliases)
}
