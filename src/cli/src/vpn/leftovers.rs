//! 一次執行被硬砍時留下的東西：記錄檔的內容、放哪裡、檔名裡的 pid。
//! What a killed run leaves behind: the record's contents, where the records go, the pid in a file name.

use super::*;

// ---------------------------------------------------------------- what a run leaves behind when it is killed

/// 一次執行在這台電腦上改了什麼（例外路由、名稱設定），記在只有管理員寫得了的檔案裡（`<引擎 pid>.state`）。
/// 正常收工時照樣自己收回並刪掉檔案；引擎被硬砍（`kill -9`、當掉、斷電）時，網卡和它的路由會跟著消失，這些卻不會：
/// 下一次啟動先看哪些檔案的程序已經不在，照著收回。
/// What one run changed on this computer (exception routes, name settings), written to a file only administrators can
/// write (`<engine pid>.state`). A normal stop undoes them and deletes the file; when the engine is killed (`kill -9`, a
/// crash, a power cut) the TUN device and its routes go away by themselves but these don't: the next start undoes the
/// ones whose process is gone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// 例外路由走的預設路由（刪路由時 Windows 要知道網卡）。/ The default route the exceptions use (Windows needs its interface to delete them).
    pub via: Option<DefaultRoute>,
    /// 例外路由（/32）。/ The exception routes (/32).
    pub ips: Vec<Ipv4Addr>,
    /// macOS：寫過的 `/etc/resolver/<網域>`。/ macOS: the `/etc/resolver/<domain>` files written.
    pub files: Vec<String>,
    /// Windows：加過名稱規則的網域。/ Windows: the domains given a name rule.
    pub nrpt: Vec<String>,
}

/// 名稱只能是字母、數字、`.`、`-`、`_`（檔案來自磁碟，拿來組指令前先擋掉其他字）。
/// Only letters, digits, `.`, `-`, `_` (the file comes from disk: anything else is refused before it reaches a command).
fn plain_word(w: &str) -> bool {
    !w.is_empty() && w.len() <= 253 && !w.contains("..") && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.ips.is_empty() && self.files.is_empty() && self.nrpt.is_empty()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(v) = &self.via {
            out.push_str(&format!("via {} {}\n", v.gateway.map(|g| g.to_string()).unwrap_or_else(|| "-".into()), v.dev));
        }
        for ip in &self.ips {
            out.push_str(&format!("ip {ip}\n"));
        }
        for f in &self.files {
            out.push_str(&format!("file {f}\n"));
        }
        for d in &self.nrpt {
            out.push_str(&format!("nrpt {d}\n"));
        }
        out
    }

    /// 讀回來；看不懂或不像我們寫的那一行就跳過（檔案只收 `/etc/resolver/` 底下的，名稱與網卡只收 [`plain_word`]）。
    /// Read it back; a line that doesn't parse or doesn't look like ours is skipped (files only under `/etc/resolver/`,
    /// names and interfaces only [`plain_word`]).
    pub fn parse(text: &str) -> Leftovers {
        let mut l = Leftovers::default();
        for line in text.lines() {
            let mut w = line.split_whitespace();
            match (w.next(), w.next(), w.next(), w.next()) {
                (Some("via"), Some(gw), Some(dev), None) if plain_word(dev) => {
                    let gateway = if gw == "-" { None } else { gw.parse().ok() };
                    if gw == "-" || gateway.is_some() {
                        l.via = Some(DefaultRoute { gateway, dev: dev.to_string() });
                    }
                }
                (Some("ip"), Some(ip), None, None) => l.ips.extend(ip.parse::<Ipv4Addr>().ok()),
                (Some("file"), Some(f), None, None) => {
                    if let Some(name) = f.strip_prefix("/etc/resolver/") {
                        if plain_word(name) {
                            l.files.push(f.to_string());
                        }
                    }
                }
                (Some("nrpt"), Some(d), None, None) if plain_word(d) => l.nrpt.push(d.to_string()),
                _ => {}
            }
        }
        l
    }
}

/// 記錄檔放哪裡（只有 root / 系統管理員寫得了；macOS 與 Linux 的 `/var/run`、`/run` 開機時清空，路由也是）。
/// Where the records go (writable by root / administrators only; macOS's `/var/run` and Linux's `/run` are emptied at
/// boot, as the routes are).
pub fn leftovers_dir(os: Os) -> std::path::PathBuf {
    match os {
        Os::Macos => "/var/run/telepy-vpn".into(),
        Os::Linux => "/run/telepy-vpn".into(),
        Os::Windows => {
            let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).unwrap_or_else(|| "C:\\Program Files".into());
            std::path::PathBuf::from(base).join("Telepy").join("vpn-state")
        }
    }
}

/// 記錄檔名裡的 pid。/ The pid in a record's file name.
pub fn leftovers_pid(file_name: &str) -> Option<u32> {
    file_name.strip_suffix(".state")?.parse().ok()
}
