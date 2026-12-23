//! 純邏輯：讀懂盤點結果（裝置上跑這條隧道的是什麼、叫什麼名字）、讀懂正在跑的 ssh 指令，排出「換成新名稱」的計畫，
//! 再把新服務的檔案（systemd unit / launchd plist / 迴圈腳本 / OpenWrt 的 procd 腳本）與安裝、復原腳本產生出來。I/O 在 `super`。
//!
//! Pure: read the survey (what runs this tunnel on the device and what it is called), read the running ssh command,
//! plan the switch to private names, and render the new service (unit / plist / loop / OpenWrt's procd script) plus its install and undo
//! scripts. The I/O lives in `super`.
//!
//! 檔案分工：`mod.rs` = 共用的型別（`Method`、`Part`、`Blocker`、`Plan`、`Route`）與排出計畫的 `plan`；`survey.rs` = 盤點的
//! 每一樣東西（`parts`、多出來的一份、帳本、別台伺服器）；`parse.rs` = 讀正在跑的 ssh / `telepy-carrier tunnel` 指令；
//! `args.rs` = 新服務的參數；`render.rs` = 服務檔與安裝、復原腳本；`tests.rs`、`procd_tests.rs` = 測試。
//! Which file holds what: `mod.rs` = the shared types and `plan`; `survey.rs` = the survey's parts, extra copies, the
//! ledger and other servers; `parse.rs` = reading the running ssh / built-in client line; `args.rs` = the new
//! service's arguments; `render.rs` = the service file and the install / undo scripts; `tests.rs`, `procd_tests.rs` = tests.

mod args;
mod parse;
mod rejoin;
mod render;
mod survey;

pub use args::*;
pub use parse::*;
pub use rejoin::*;
pub use render::*;
pub use survey::*;

use serde::Serialize;

use super::names::{self, Names};
use crate::tunnel_service::{AccountResult, Item, Platform};

/// 跑隧道的方式。/ How the tunnel is kept running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// `/etc/systemd/system/*.service`
    Systemd,
    /// `~/.config/systemd/user/*.service`
    SystemdUser,
    /// `/Library/LaunchDaemons/*.plist`
    LaunchdDaemon,
    /// `~/Library/LaunchAgents/*.plist`
    LaunchdAgent,
    /// 重連迴圈 + `@reboot` crontab。/ A reconnect loop plus an @reboot crontab line.
    Loop,
    /// OpenWrt 的 procd：`/etc/init.d/telepy-<id>`（一鍵加入在路由器上裝的就是這種）。/ OpenWrt's procd init script.
    Procd,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Systemd => "systemd",
            Method::SystemdUser => "systemd --user",
            Method::LaunchdDaemon => "launchd daemon",
            Method::LaunchdAgent => "launchd agent",
            Method::Loop => "reconnect loop",
            Method::Procd => "procd",
        }
    }
    /// 要 root 才裝得了。/ Needs root to install.
    pub fn system(self) -> bool {
        matches!(self, Method::Systemd | Method::LaunchdDaemon | Method::Procd)
    }
    fn rank(self) -> u8 {
        match self {
            Method::Systemd | Method::LaunchdDaemon | Method::Procd => 3,
            Method::SystemdUser | Method::LaunchdAgent => 2,
            Method::Loop => 1,
        }
    }
}

/// 盤點看到的一樣東西。/ One thing the survey found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    /// `service` | `process` | `cron` | `container` | `script` | `file`
    pub kind: &'static str,
    /// systemd / systemd-user / launchd / loop / docker / task / key / known_hosts / log / uninstall …
    pub what: String,
    /// 顯示用的名稱：unit、label、容器名或路徑。/ What to show: unit, label, container or path.
    pub name: String,
    pub account: String,
    /// 用這條隧道的安裝代號取的名稱。/ Named after this tunnel's install id.
    pub private: bool,
    /// Telepy 以前的標準名稱（`telepy-tunnel-<n>`、`com.telepy.tunnel.<n>`、autossh 的 `telepy-tunnel.service`）：
    /// 不帶人名、刪除腳本也認得，可以不改。/ Telepy's earlier standard names: no person in them and the removal
    /// script knows them, so they may stay.
    pub earlier: bool,
    /// 多出來的一份：這條隧道已經由用自己代號取名的服務在跑（盤點看到的 ssh 都是它的），這個卻也用同一把金鑰連
    /// 這台伺服器——開機時兩個會搶同一條隧道。判斷靠證據（金鑰、伺服器、哪個在跑），不靠名字長什麼樣。
    /// An extra copy: the tunnel already runs from its own install-id service (every ssh the survey saw is that one's),
    /// yet this also dials this server with the same key, so on boot the two fight over the tunnel. Decided from
    /// evidence (key, server, what runs), not from what the name looks like.
    pub extra: bool,
    /// 名稱裡的代號是一條已經刪掉的隧道的（帳本對得上）。/ The id in the name belongs to a deleted tunnel (per the ledger).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retired: Option<RetiredRef>,
}

/// 帳本裡那條刪掉的隧道（名稱只給同一個擁有者看）。/ The deleted tunnel the ledger names (its name only for the same owner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetiredRef {
    pub install_id: String,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub retired_at: String,
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// 為什麼不能自動改名（前端用 `deviceInstall.block.<code>` 翻譯）。/ Why an automatic rename is not possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocker {
    /// 還沒盤點過。/ Not surveyed yet.
    NotSurveyed,
    /// Windows：只列出來，不自動改。/ Windows: listed only.
    Windows,
    /// 已經都是新名稱了。/ Already private.
    NothingToRename,
    /// 找不到跑這條隧道的 ssh。/ The tunnel's ssh was not found.
    NoProcess,
    /// ssh 指令讀不懂。/ The ssh command could not be read.
    Unparsed,
    /// 系統層的服務，但沒有能用 root 的登入帳號。/ A system service and no login account has root.
    NeedsRoot,
    /// 不知道是哪個帳號在跑它（或它不是登入帳號）。/ Unknown owner, or the owner is not a login account.
    UnknownOwner,
    /// 路徑或參數有空白 / 特殊字元。/ A path or argument with spaces or special characters.
    OddCommand,
    /// dbclient 跑的服務不能從這裡換連線方式（它把主機釘在帳號自己的 known_hosts 裡，換主機要在裝置上重新加入）；
    /// 更新檔案（路線不變）可以。/ A dbclient service cannot be switched from here (it pins the host in the account's
    /// own known_hosts, so a new host needs a re-join on the device); updating its files (the same route) can.
    Dbclient,
    /// 只有 Telepy 不會自動換的種類（OpenWrt 的 init.d 腳本）。/ Only kinds Telepy does not replace (OpenWrt init scripts).
    Unsupported,
    /// 已經由用代號取名的服務在跑，剩下的是多出來的一份：拿掉它，不必改名。/ Already running under its own name; what
    /// is left is an extra copy to remove, not to rename.
    Extra,
    /// 沒有多出來的。/ No extra copy.
    NothingExtra,
    /// Windows 上登入時才啟動的安裝（Run 值）：新的要在那個人自己的登入裡啟動，從這裡做不到；在電腦上重新執行一行
    /// 指令。/ A Windows install that starts at sign-in (a Run value): the new one would have to start in the person's
    /// own sign-in, which can't be done from here; run the one command again on the PC.
    WindowsSignIn,
    /// 通道在 Docker 容器裡跑：Telepy 不從這裡換它，在裝置上重新執行 Docker 的一行指令。/ The tunnel runs in a Docker
    /// container: not replaced from here; run the Docker command again on the device.
    Container,
    /// 有帳號看到一半斷了，而要找的東西沒看到：不能說「沒有」，再看一次。/ The look at an account broke off and what is
    /// needed was not seen: that is not "there is none"; look again.
    LookFailed,
}

/// 「沒看到」得出的原因（不是「看到了什麼」）一律經過這裡：有帳號看到一半斷了，就不能當成沒有。
/// Every reason that comes from something **not** being seen (rather than from what was seen) goes through here: with an
/// account whose look broke off, absent from the survey is not absent from the device.
pub fn not_seen(accounts: &[AccountResult], why: Blocker) -> Blocker {
    if accounts.iter().any(|a| a.interrupted) {
        Blocker::LookFailed
    } else {
        why
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub method: Method,
    /// 用哪個登入帳號跑安裝腳本。/ The login account that runs the install script.
    pub account: String,
    /// 那個帳號不是 root，要 `sudo -n`。/ That account is not root: use `sudo -n`.
    pub sudo: bool,
    /// 隧道跑在哪個帳號下、它的家目錄。/ The account the tunnel runs as, and its home.
    pub run_user: String,
    pub home: String,
    pub spec: SshSpec,
    /// 要換掉的舊服務。/ The older services to replace.
    pub old: Vec<String>,
    /// 換連線方式時新服務改連哪裡、怎麼連；None = 跟舊的一樣（單純改名）。
    /// When switching how it connects: where and how the new service dials; None = as before (a plain rename).
    #[serde(skip)]
    pub route: Option<Route>,
    /// gateway 的登入名稱（`GATEWAY_USER`）：新服務用 `<它>-<安裝代號>` 登入（[`tagged_user`]）。
    /// The gateway's login name: the new service logs in as `<it>-<install id>` ([`tagged_user`]).
    #[serde(skip)]
    pub gateway_user: String,
}

/// 新服務的連線：gateway 的 `user@host`、port，經小程式的話它的參數與程式本身。
/// The new service's connection: the gateway's `user@host` and port, and the carrier when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub dest: String,
    pub port: u16,
    pub carrier: Option<RouteCarrier>,
}

/// 載體的參數（`[--tcp host:port] <ws url>`）、預編 telepy-carrier 的下載位址（`…/api/join/carrier`，裝置自己接上
/// `/<target>`）與 python3 備胎的程式內容。/ The carrier's arguments, where the prebuilt binary is downloaded from
/// (`…/api/join/carrier`, the device appends `/<target>`) and the python3 fallback's program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCarrier {
    pub args: String,
    pub carrier_url: String,
    pub program: String,
    /// 網站設定的 User-Agent（`carriers::device_user_agent` 編過的）；包裝腳本 export 成 `TELEPY_USER_AGENT`（舊的載體
    /// 不認得就忽略，不會壞）。/ The site's User-Agent (encoded by `carriers::device_user_agent`); the wrapper exports it
    /// as `TELEPY_USER_AGENT` (an older carrier ignores it rather than failing).
    pub user_agent: Option<String>,
}

impl Plan {
    /// 新安裝的檔案放哪。舊的是一鍵加入裝的（金鑰叫 `telepy_tunnel_*`）就放它金鑰所在的目錄：加入時可以用 `--ssh-dir`
    /// 指到別處（家目錄在 tmpfs 上的機器靠這個，放回 `~/.ssh` 重開機就沒了）。其他的放跑通道那個帳號的 `~/.ssh`。
    /// Where the new install's files go. When the old one came from the join (its key is named `telepy_tunnel_*`),
    /// the folder its key is in: a join may have been pointed elsewhere with `--ssh-dir` (a machine whose home is on
    /// tmpfs depends on it; back in `~/.ssh` the files would be gone after a reboot). Otherwise `~/.ssh` of the
    /// account the tunnel runs as.
    pub fn dir(&self) -> String {
        install_dir(self.spec.key.as_deref(), &self.home)
    }

    fn route_carrier(&self) -> Option<&RouteCarrier> {
        self.route.as_ref().and_then(|r| r.carrier.as_ref())
    }
}

/// [`Plan::dir`] 的規則，給手上只有金鑰路徑與家目錄的人（重新加入）：一鍵加入的金鑰（`telepy_tunnel_*`）所在的目錄，
/// 否則 `<家目錄>/.ssh`。/ [`Plan::dir`]'s rule for a caller holding only the key path and the home (a rejoin): the
/// folder of a join's key (`telepy_tunnel_*`), else `<home>/.ssh`.
pub fn install_dir(key: Option<&str>, home: &str) -> String {
    let default = format!("{home}/.ssh");
    let Some(key) = key else { return default };
    let key = match key.strip_prefix("~/") {
        Some(rest) => format!("{home}/{rest}"),
        None => key.to_string(),
    };
    match key.rsplit_once('/') {
        Some((folder, file)) if file.starts_with("telepy_tunnel_") && folder.starts_with('/') && safe_word(folder) => folder.to_string(),
        _ => default,
    }
}

fn safe_word(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/~@:+-[]*=,".contains(&b))
}

fn platform_of(a: &AccountResult) -> (bool, bool) {
    let root = a.items.iter().any(|i| i.kind == "platform" && i.detail.ends_with("root=1"));
    let is_root_account = a.account == "root";
    (root, is_root_account)
}

/// Windows 不自動改名；但 Windows 的加入本來就用代號取名（排程工作、Run 值、啟動腳本），找到的全是這條通道自己的就是
/// 「沒有要改的」，不是「只列出來」。/ Windows is never renamed automatically; but a Windows join names everything
/// after the install id (task, Run value, launcher), so when everything found is this tunnel's own there is nothing to
/// rename rather than "listed only".
fn windows_rename(accounts: &[AccountResult], names: &Names) -> Blocker {
    let parts = parts(accounts, names);
    let services: Vec<&Part> = parts.iter().filter(|p| p.kind == "service").collect();
    // 一個都沒找到不算「都是自己的」（例如換連線方式用的探測代號）。/ Nothing found is not "all its own" (e.g. the
    // probe id switching plans with).
    if !services.is_empty() && services.iter().all(|p| p.private) {
        Blocker::NothingToRename
    } else {
        Blocker::Windows
    }
}

/// 這個安裝是不是在容器裡跑：設定檔說的（`note container`，不必問得到 Docker），或看到以安裝代號取名的容器。
/// Does this install run in a container: its settings say so (`note container`, whether or not Docker could be asked), or
/// one named after the install id was seen.
pub fn in_container(accounts: &[AccountResult], names: &Names) -> bool {
    accounts.iter().flat_map(|a| a.items.iter()).any(|i| match (i.kind.as_str(), i.what.as_str()) {
        ("note", "container") => names.base().strip_prefix("telepy-") == Some(i.detail.as_str()),
        ("found", "docker") => i.detail == names.base(),
        _ => false,
    })
}

/// 從盤點結果排出改名計畫。/ Plan the rename from a survey.
pub fn plan(accounts: &[AccountResult], names: &Names) -> Result<Plan, Blocker> {
    if accounts.is_empty() || accounts.iter().all(|a| a.platform.is_none()) {
        return Err(not_seen(accounts, Blocker::NotSurveyed));
    }
    if accounts.iter().any(|a| a.platform == Some(Platform::Windows)) {
        return Err(windows_rename(accounts, names));
    }
    if !extra_services(&parts(accounts, names)).is_empty() {
        return Err(Blocker::Extra);
    }
    // 舊的、有名字的服務（每個找到它的帳號都算一次）。/ Older named services, with the account that found them.
    let mut services: Vec<(Method, &AccountResult, &Item)> = Vec::new();
    for a in accounts {
        for i in a.items.iter().filter(|i| i.kind == "found" && !names.owns(&i.detail)) {
            let m = match i.what.as_str() {
                "systemd" => Method::Systemd,
                "systemd-user" => Method::SystemdUser,
                "launchd" if i.detail.starts_with("/Library/") => Method::LaunchdDaemon,
                "launchd" => Method::LaunchdAgent,
                "loop" => Method::Loop,
                // procd：`/etc/init.d/<name>`（rc.local 那種一行的不算服務，換不了）。/ procd: `/etc/init.d/<name>` only.
                "initd" if i.detail.starts_with("/etc/init.d/") => Method::Procd,
                _ => continue,
            };
            services.push((m, a, i));
        }
    }
    if services.is_empty() {
        // 有舊名稱、但只在 Telepy 不會自動換的地方（rc.local 裡的一行）。/ Older names only where Telepy does not replace them.
        let older = accounts.iter().flat_map(|a| a.items.iter()).any(|i| i.kind == "found" && i.what == "rc.local" && !names.owns(&i.detail));
        let own = accounts.iter().flat_map(|a| a.items.iter()).any(|i| i.kind == "found" && names.owns(&i.detail));
        return Err(match (older, own) {
            (true, _) => Blocker::Unsupported,
            (false, true) => Blocker::NothingToRename,
            (false, false) => not_seen(accounts, Blocker::NothingToRename),
        });
    }
    let mut old: Vec<String> = services
        .iter()
        .map(|(m, _, i)| match m {
            Method::LaunchdDaemon | Method::LaunchdAgent => base_name(&i.detail).trim_end_matches(".plist").to_string(),
            _ => base_name(&i.detail).to_string(),
        })
        .collect();
    old.sort();
    old.dedup();
    // 正在跑的 ssh（不是我們新名稱的）與它的擁有者。/ The running ssh (not ours) and who runs it.
    let mut procs: Vec<(&AccountResult, &Item)> = Vec::new();
    for a in accounts {
        for i in a.items.iter().filter(|i| i.kind == "found" && i.what == "process" && !names.owns(&i.detail)) {
            procs.push((a, i));
        }
    }
    if procs.is_empty() {
        return Err(not_seen(accounts, Blocker::NoProcess));
    }
    let Some((pa, pi, spec)) = procs.iter().find_map(|(a, i)| parse_ssh(&i.detail).map(|s| (*a, *i, s))) else {
        return Err(Blocker::Unparsed);
    };
    let pid = pi.detail.split_whitespace().next().unwrap_or("");
    let owner = pa
        .items
        .iter()
        .filter(|i| i.kind == "found" && i.what == "owner")
        .find_map(|i| {
            let mut w = i.detail.splitn(3, ' ');
            (w.next() == Some(pid)).then(|| (w.next().unwrap_or("").to_string(), w.next().unwrap_or("").to_string()))
        });
    let Some((run_user, home)) = owner.filter(|(u, h)| !u.is_empty() && h.starts_with('/')) else {
        return Err(not_seen(accounts, Blocker::UnknownOwner));
    };
    let words = [spec.key.as_deref().unwrap_or("x"), &spec.target, &spec.dest, &home, &run_user, &spec.program];
    if !words.iter().all(|w| safe_word(w)) || spec.key.as_deref().is_some_and(|k| !k.starts_with('/') && !k.starts_with("~/")) {
        return Err(Blocker::OddCommand);
    }
    // 帶過去的設定要能原樣寫進服務檔；寫不進去就不換（絕不默默丟掉一個設定）。/ Kept settings must go into the service
    // file as they are; if one cannot, nothing is replaced (a setting is never dropped silently).
    if !spec.keep.iter().chain(&spec.proxy_jump).all(|w| safe_word(w)) {
        return Err(Blocker::OddCommand);
    }
    // 新格式安裝自己的啟動腳本（`/bin/sh '<路徑>/telepy-<代號>.sh' carrier`）是 Telepy 寫的，帶引號是正常的。
    // A new-layout install's own launcher (`/bin/sh '<path>/telepy-<id>.sh' carrier`) is written by Telepy: its quotes are expected.
    if spec.proxy_command.as_deref().is_some_and(|p| launcher_carrier(p).is_none() && p.contains(['\'', '"', '\\', '`', '$', '\n', '<', '>', '&', ';', '|'])) {
        return Err(Blocker::OddCommand);
    }
    if let Some(b) = &spec.builtin {
        let words = [&b.server, &b.ws, &b.proxy, &b.known_hosts, &b.keepalive];
        if words.iter().any(|w| w.as_deref().is_some_and(|w| !safe_word(w))) || !spec.program.starts_with('/') {
            return Err(Blocker::OddCommand);
        }
    }
    let method = services.iter().map(|(m, _, _)| *m).max_by_key(|m| m.rank()).unwrap_or(Method::Loop);
    let (account, sudo) = if method.system() {
        let roots: Vec<&AccountResult> = accounts.iter().filter(|a| platform_of(a).0).collect();
        let Some(a) = roots.iter().find(|a| platform_of(a).1).or(roots.first()) else { return Err(not_seen(accounts, Blocker::NeedsRoot)) };
        (a.account.clone(), !platform_of(a).1)
    } else {
        // 使用者層級：只能用跑它的那個帳號裝（systemd --user / LaunchAgent / 迴圈都屬於它）。
        // User level: only the account that runs it can install (the user unit / agent / loop belong to it).
        let Some(a) = accounts.iter().find(|a| a.account == run_user) else { return Err(Blocker::UnknownOwner) };
        (a.account.clone(), false)
    };
    Ok(Plan { method, account, sudo, run_user, home, spec, old, route: None, gateway_user: "telepy".to_string() })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod procd_tests;
