//! 盤點結果的每一樣東西：服務、程序、檔案，哪些是多出來的一份、哪些名稱帶著刪掉的隧道的代號、哪些連別台伺服器。
//! The survey's parts: services, processes and files; which are extra copies, which names carry a deleted tunnel's id,
//! and what dials another server.

use std::collections::HashMap;

use super::*;

/// 名稱帶的安裝代號（`telepy-<id>…`、`com.telepy.tunnel.<id>`）：只是候選，要帳本對得上才算數。
/// The install id a name carries, if any: only a candidate until the ledger confirms it.
pub fn id_in_name(name: &str) -> Option<String> {
    let base = base_name(name);
    let rest = base.strip_prefix("com.telepy.tunnel.").or_else(|| base.strip_prefix("telepy-"))?;
    let id: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
    (names::is_id(&id) && id != "tunnel" && !id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Telepy 以前自己的標準名稱嗎（不是代號、也不是別人取的）。/ One of Telepy's earlier standard names?
pub fn earlier_name(name: &str) -> bool {
    let numbered = |s: &str, prefix: &str, suffix: &str| s.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix)).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    name == "telepy-tunnel.service"
        || name == "telepy-tunnel"
        || numbered(name, "telepy-tunnel-", ".service")
        || numbered(name, "telepy-tunnel-", ".sh")
        || numbered(name, "com.telepy.tunnel.", "")
}

/// 文字裡有 Windows 精靈一次性指令下載的腳本嗎：`telepy-tunnel-<安裝代號>.ps1`（以前是通道 id，更早是 `telepy-tunnel.ps1`）。
/// Does the text name the script the Windows wizard's one-time command downloads: `telepy-tunnel-<install id>.ps1`
/// (the tunnel id before, `telepy-tunnel.ps1` earlier).
pub fn names_wizard_script(text: &str) -> bool {
    text.to_ascii_lowercase().split("telepy-tunnel").skip(1).any(|rest| {
        let rest = match rest.strip_prefix('-') {
            Some(r) => {
                let after = r.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
                if after.len() == r.len() {
                    return false;
                }
                after
            }
            None => rest,
        };
        rest.starts_with(".ps1")
    })
}

/// 舊的 Windows 項目沒有路徑 / unit 的概念，名稱就是 detail。/ Windows items: the detail is the name.
pub fn parts(accounts: &[AccountResult], names: &Names) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for a in accounts {
        for i in a.items.iter().filter(|i| i.kind == "found") {
            let (kind, name) = match i.what.as_str() {
                // initd = `/etc/init.d/…`（OpenWrt 的 procd 服務也在那裡）。/ initd: `/etc/init.d/…` (OpenWrt's procd services too).
                "systemd" | "systemd-user" | "loop" | "initd" => ("service", base_name(&i.detail).to_string()),
                "launchd" => ("service", base_name(&i.detail).trim_end_matches(".plist").to_string()),
                "task" | "service" | "run-key" | "startup" => ("service", i.detail.clone()),
                "docker" => ("container", i.detail.clone()),
                "process" => ("process", i.detail.split_once(' ').map(|(_, a)| a.to_string()).unwrap_or_default()),
                "cron" | "rc.local" => ("cron", i.detail.clone()),
                "script" => ("script", i.detail.clone()),
                "owner" => continue,
                _ => ("file", i.detail.clone()),
            };
            let private = names.owns(&i.detail);
            // Windows 精靈的 `telepy-tunnel-<id>.ps1`（以前是 `telepy-tunnel.ps1`；迴圈、工作、Run 值裡）也是 Telepy 以前的
            // 標準名稱。/ The Windows wizard's `telepy-tunnel-<id>.ps1` (`telepy-tunnel.ps1` before; in a loop, task or Run
            // value) is one of Telepy's earlier standard names too.
            let wizard_ps1 = a.platform == Some(Platform::Windows) && names_wizard_script(&i.detail);
            let earlier = !private && (kind == "service" || kind == "container") && (earlier_name(&name) || wizard_ps1);
            let part = Part { kind, what: i.what.clone(), name, account: a.account.clone(), private, earlier, extra: false, retired: None };
            // 每個帳號都看得到系統層的 unit：同一個只列一次。/ System units show up in every account: list once.
            if !out.iter().any(|p| p.kind == part.kind && p.what == part.what && p.name == part.name && (part.kind != "file" || p.account == part.account)) {
                out.push(part);
            }
        }
    }
    // 裝置上還有連到別台伺服器的東西時，不判「多出來的一份」：別台的服務寫法若有這裡讀不準的地方，它的檔案可能被當成
    // 這條通道的，而它正在跑的程序卻（正確地）不算——那樣它會被當成多出來的而被清掉。寧可不提供清理。
    // With something that dials another server on the device, nothing is called an extra copy: where that server's
    // service is written in a way this cannot read for sure, its file may be taken for this tunnel's while its running
    // process (rightly) is not, and it would then be removed as an extra. Better not to offer the cleanup.
    // Windows 不整理，也就不判「多出來的一份」：精靈在前景跑的迴圈沒帶代號，它的 ssh 卻帶著，會被誤判。
    // Windows is never tidied, so nothing is called an extra there: the wizard's foreground loop carries no id while
    // its ssh does, which would read as a second copy.
    if others(accounts).is_empty() && !accounts.iter().any(|a| a.platform == Some(Platform::Windows)) {
        mark_extras(&mut out);
    }
    out
}

/// 在跑的 ssh 全是用代號取名的那個時，其他跑這條隧道的服務 / 容器就是多出來的。
/// When every running ssh is the install-id one, every other service / container of the tunnel is an extra copy.
fn mark_extras(parts: &mut [Part]) {
    let procs: Vec<bool> = parts.iter().filter(|p| p.kind == "process").map(|p| p.private).collect();
    if procs.is_empty() || procs.iter().any(|private| !private) {
        return;
    }
    for p in parts.iter_mut().filter(|p| (p.kind == "service" || p.kind == "container") && !p.private) {
        p.extra = true;
    }
}

/// 名稱裡的代號在帳本上的，標出是哪條刪掉的隧道。/ Mark names whose id the ledger knows.
pub fn mark_retired(parts: &mut [Part], ledger: &HashMap<String, RetiredRef>) {
    for p in parts.iter_mut().filter(|p| !p.private) {
        if let Some(r) = id_in_name(&p.name).and_then(|id| ledger.get(&id)) {
            p.retired = Some(r.clone());
        }
    }
}

/// 盤點裡出現、可能是代號的字（給帳本查）。/ Candidate ids in the survey, to look up in the ledger.
pub fn candidate_ids(parts: &[Part]) -> Vec<String> {
    let mut ids: Vec<String> = parts.iter().filter(|p| !p.private).filter_map(|p| id_in_name(&p.name)).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// 多出來的服務 / 容器。/ The extra services and containers.
pub fn extra_services(parts: &[Part]) -> Vec<String> {
    let mut out: Vec<String> = parts.iter().filter(|p| p.extra).map(|p| p.name.clone()).collect();
    out.dedup();
    out
}

/// 不是用安裝代號取名的服務 / 容器，不管這次盤點把它歸到哪一類：拆過東西之後再看，在跑的程序變了，同一個服務的歸類也會跟著變。
/// Every service / container not named after the install id, whatever this survey calls it: looked at again after something was taken down, other
/// processes run, and what the same service counts as changes with them.
pub fn other_services(parts: &[Part]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in parts.iter().filter(|p| (p.kind == "service" || p.kind == "container") && !p.private) {
        if !out.contains(&p.name) {
            out.push(p.name.clone());
        }
    }
    out
}

/// 能不能把多出來的那份拿掉（經現在這條連線，`relabel` 模式：留下金鑰與用代號取名的一切）。
/// Can the extra copies be removed (over the current connection, relabel mode: the key and everything named after
/// the install id stay)?
pub fn tidy_check(accounts: &[AccountResult], names: &Names) -> Result<Vec<String>, Blocker> {
    if accounts.is_empty() || accounts.iter().all(|a| a.platform.is_none()) {
        return Err(not_seen(accounts, Blocker::NotSurveyed));
    }
    let parts = parts(accounts, names);
    let extra = extra_services(&parts);
    // Windows：沒有多出來的就照實說；有的話只列出來，不自動拿掉。/ Windows: nothing extra is said as such; extra
    // copies are listed only, never removed automatically.
    if accounts.iter().any(|a| a.platform == Some(Platform::Windows)) {
        return Err(if extra.is_empty() { not_seen(accounts, Blocker::NothingExtra) } else { Blocker::Windows });
    }
    if extra.is_empty() {
        return Err(not_seen(accounts, Blocker::NothingExtra));
    }
    // 系統層的（/etc 底下的 unit、init.d、LaunchDaemon）要有能用 root 的登入帳號。/ System-level ones need a root login.
    let system = accounts.iter().flat_map(|a| a.items.iter()).filter(|i| i.kind == "found").any(|i| {
        let under_root = ["/etc/", "/lib/", "/usr/lib/", "/Library/LaunchDaemons/"].iter().any(|d| i.detail.starts_with(d));
        under_root && parts.iter().any(|p| p.extra && p.what == i.what && i.detail.contains(&p.name))
    });
    if system && !accounts.iter().any(|a| platform_of(a).0) {
        return Err(not_seen(accounts, Blocker::NeedsRoot));
    }
    Ok(extra)
}

/// 裝置上連到**別台**伺服器的東西（盤點時標成 `kept other-server`，什麼模式都不碰）。
/// Things on the device that dial another server (reported as `kept other-server`; never touched in any mode).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Other {
    /// unit / plist / 腳本的檔名，或正在跑的 ssh。/ The unit / plist / script's file name, or the running ssh.
    pub name: String,
    /// 它連的 port。/ The port it dials.
    pub port: Option<u16>,
    /// 是正在跑的程序（不是檔案）。/ A running process rather than a file.
    pub process: bool,
    pub account: String,
}

pub fn others(accounts: &[AccountResult]) -> Vec<Other> {
    let mut out: Vec<Other> = Vec::new();
    for a in accounts {
        for i in a.items.iter().filter(|i| i.kind == "kept" && i.what == "other-server") {
            let (what, port) = match i.detail.rsplit_once(" (port ") {
                Some((w, p)) => (w.to_string(), p.trim_end_matches(')').parse::<u16>().ok()),
                None => (i.detail.clone(), None),
            };
            let process = what.split_whitespace().next().is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit()));
            let name = if process { what.split_once(' ').map(|(_, rest)| rest.to_string()).unwrap_or_default() } else { base_name(&what).to_string() };
            let o = Other { name, port, process, account: a.account.clone() };
            // 系統層的 unit 每個帳號都看得到；同一個程序也是。/ System units and processes show up in every account.
            if !out.iter().any(|x| x.name == o.name && x.port == o.port) {
                out.push(o);
            }
        }
    }
    out
}

/// 這條隧道的金鑰檔也被別台伺服器的隧道用著（刪除時會留著）。/ The tunnel's key file another server's tunnel also uses.
pub fn shared_key(accounts: &[AccountResult]) -> Option<String> {
    accounts.iter().flat_map(|a| a.items.iter()).find(|i| i.kind == "note" && i.what == "key-shared").map(|i| i.detail.clone())
}

/// 要改名的服務：不是用安裝代號、也不是 Telepy 以前的標準名稱（例如 `telepy-natlee.service`，可能看得出是誰裝的）。
/// Services to rename: neither named after the install id nor one of Telepy's earlier standard names.
pub fn older_services(parts: &[Part]) -> Vec<String> {
    let mut out: Vec<String> = parts.iter().filter(|p| (p.kind == "service" || p.kind == "container") && !p.private && !p.earlier && !p.extra).map(|p| p.name.clone()).collect();
    out.dedup();
    out
}

/// Telepy 以前的標準名稱（可以留著；要改也行）。/ Earlier standard names (fine to keep, may be renamed).
pub fn earlier_services(parts: &[Part]) -> Vec<String> {
    let mut out: Vec<String> = parts.iter().filter(|p| (p.kind == "service" || p.kind == "container") && p.earlier && !p.extra).map(|p| p.name.clone()).collect();
    out.dedup();
    out
}
