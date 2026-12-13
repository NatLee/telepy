//! 純邏輯：讀懂盤點結果（裝置上跑這條隧道的是什麼、叫什麼名字）、讀懂正在跑的 ssh 指令，排出「換成新名稱」的計畫，
//! 再把新服務的檔案（systemd unit / launchd plist / 迴圈腳本）與安裝、復原腳本產生出來。I/O 在 `super`。
//!
//! Pure: read the survey (what runs this tunnel on the device and what it is called), read the running ssh command,
//! plan the switch to private names, and render the new service (unit / plist / loop) plus its install and undo
//! scripts. The I/O lives in `super`.

use std::collections::HashMap;

use serde::Serialize;

use super::names::{self, Names};
use crate::tunnel_service::{sh_quote, AccountResult, Item, Platform};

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

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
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
            let earlier = !private && (kind == "service" || kind == "container") && earlier_name(&name);
            let part = Part { kind, what: i.what.clone(), name, account: a.account.clone(), private, earlier, extra: false, retired: None };
            // 每個帳號都看得到系統層的 unit：同一個只列一次。/ System units show up in every account: list once.
            if !out.iter().any(|p| p.kind == part.kind && p.what == part.what && p.name == part.name && (part.kind != "file" || p.account == part.account)) {
                out.push(part);
            }
        }
    }
    mark_extras(&mut out);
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

/// 能不能把多出來的那份拿掉（經現在這條連線，`relabel` 模式：留下金鑰與用代號取名的一切）。
/// Can the extra copies be removed (over the current connection, relabel mode: the key and everything named after
/// the install id stay)?
pub fn tidy_check(accounts: &[AccountResult], names: &Names) -> Result<Vec<String>, Blocker> {
    if accounts.is_empty() || accounts.iter().all(|a| a.platform.is_none()) {
        return Err(Blocker::NotSurveyed);
    }
    if accounts.iter().any(|a| a.platform == Some(Platform::Windows)) {
        return Err(Blocker::Windows);
    }
    let parts = parts(accounts, names);
    let extra = extra_services(&parts);
    if extra.is_empty() {
        return Err(Blocker::NothingExtra);
    }
    // 系統層的（/etc 底下的 unit、init.d、LaunchDaemon）要有能用 root 的登入帳號。/ System-level ones need a root login.
    let system = accounts.iter().flat_map(|a| a.items.iter()).filter(|i| i.kind == "found").any(|i| {
        let under_root = ["/etc/", "/lib/", "/usr/lib/", "/Library/LaunchDaemons/"].iter().any(|d| i.detail.starts_with(d));
        under_root && parts.iter().any(|p| p.extra && p.what == i.what && i.detail.contains(&p.name))
    });
    if system && !accounts.iter().any(|a| platform_of(a).0) {
        return Err(Blocker::NeedsRoot);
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

/// 正在跑的 ssh 指令裡需要的部分。/ What we need from the running ssh command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshSpec {
    pub program: String,
    /// `-i`；沒有 = 帳號自己的預設金鑰。/ `-i`; none = the account's default keys.
    pub key: Option<String>,
    pub port: Option<u16>,
    /// `-R` 轉到哪裡（`localhost:22`）。/ Where the `-R` forward leads.
    pub target: String,
    /// `user@host`
    pub dest: String,
    pub proxy_command: Option<String>,
    /// `-J` / `ProxyJump`：經跳板機連到 Telepy。改名時照舊（路線不變），換連線方式時換成新的路線。
    /// `-J` / `ProxyJump`: a jump host on the way to Telepy. Kept by a rename (same route); a switch sets a new route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    /// 舊指令裡不歸 Telepy 管的設定，原樣帶進新服務（參數一個一個：`-o` `Key=Value`、`-4`、`-c` `aes128-ctr`…）。
    /// 現在跑得動的指令就是這台機器要什麼的證據：keepalive（一鍵加入在 ppoll 壞掉的機器上裝的 `ServerAliveInterval=0`）、
    /// 舊機器要的演算法、位址家族、設定檔都在這裡；Telepy 自己管的（路線、金鑰、主機金鑰鎖定、轉發）見 [`OWNED_OPTIONS`]。
    /// The old command's settings that Telepy does not own, carried into the new service as they are (argument by
    /// argument). The command that runs now is the evidence of what this machine needs: keepalive (the join's
    /// `ServerAliveInterval=0` on machines with a broken ppoll), algorithms an old peer needs, address family, a config
    /// file. What Telepy owns (route, key, host-key pinning, forwarding) is in [`OWNED_OPTIONS`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// 不是 ssh，是 `telepy-carrier tunnel`（內建的 SSH client）：它自己的連線設定。/ Not ssh but the built-in client
    /// (`telepy-carrier tunnel`): its own connection settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<Builtin>,
}

/// `telepy-carrier tunnel` 指令列裡的連線設定（`program` 是那個 binary；金鑰、目標、gateway 在 [`SshSpec`] 共用的欄位）。
/// The connection settings of a `telepy-carrier tunnel` command line (`program` is the binary; key, target and gateway
/// sit in the shared [`SshSpec`] fields).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Builtin {
    /// `--server host:port`：gateway 的 SSH port。/ The gateway's SSH port.
    pub server: Option<String>,
    /// `--ws <url>`：網頁 port 的 WebSocket。/ The web port's WebSocket.
    pub ws: Option<String>,
    pub proxy: Option<String>,
    pub known_hosts: Option<String>,
    pub keepalive: Option<String>,
    /// `--user-agent`（編過的）：改名 / 換連線方式時照舊帶著——跑著的那個 binary 認得它。新加的不會塞給舊 binary。
    /// `--user-agent` (encoded): kept on a rename / switch, since the running binary understood it. A new one is never
    /// given to a binary that may not know the option.
    pub user_agent: Option<String>,
}

/// 帶值的短選項（`man ssh`）。/ Short options that take a value.
const VALUE_FLAGS: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// 不帶值、照舊保留的短選項（位址家族、壓縮）。/ Value-less short options that are kept (address family, compression).
const KEPT_FLAGS: &str = "46C";

/// 帶值、照舊保留的短選項：加密、MAC、綁定的位址 / 介面、設定檔。/ Short options with a value that are kept: cipher,
/// MAC, bind address / interface, config file.
const KEPT_VALUE_FLAGS: &str = "cmbBF";

/// Telepy 自己決定的 `-o` 選項（小寫）：路線、金鑰、主機金鑰鎖定、轉發、服務該有的行為。其他的都是這台機器自己的設定，
/// 換服務時照舊（[`SshSpec::keep`]）。/ The `-o` options Telepy decides (lower case): route, key, host-key pinning,
/// forwarding, how a service must behave. Everything else is the machine's own and survives a replacement.
pub const OWNED_OPTIONS: &[&str] = &[
    "hostname", "port", "user", "proxycommand", "proxyjump", "identityfile", "identitiesonly", "certificatefile", "identityagent", "addkeystoagent",
    "hostkeyalias", "userknownhostsfile", "globalknownhostsfile", "stricthostkeychecking", "updatehostkeys", "batchmode", "exitonforwardfailure",
    "remoteforward", "localforward", "dynamicforward", "clearallforwardings", "gatewayports", "forwardagent", "forwardx11", "forwardx11trusted",
    "tunnel", "tunneldevice", "controlmaster", "controlpath", "controlpersist", "forkafterauthentication", "sessiontype", "stdinnull",
    "requesttty", "remotecommand", "localcommand", "permitlocalcommand",
];

/// `-R` 的值 → 目標 `host:port`（`*:0:localhost:22`、`0:[::1]:22`、`40001:127.0.0.1:2222`）。
fn forward_target(spec: &str) -> Option<String> {
    let (rest, port) = spec.rsplit_once(':')?;
    port.parse::<u16>().ok()?;
    let host = if let Some(stripped) = rest.strip_suffix(']') {
        let open = stripped.rfind('[')?;
        rest.get(open..).unwrap_or_default()
    } else {
        rest.rsplit(':').next()?
    };
    // 只有 port（`-R 2222`，動態 SOCKS）不是我們要的。/ A bare port (dynamic SOCKS) is not ours.
    if host.is_empty() || host.parse::<u16>().is_ok() || !rest.contains(':') {
        return None;
    }
    Some(format!("{host}:{port}"))
}

/// `ws://host[:port]/…` / `wss://…` 的主機。/ The host of a ws:// or wss:// URL.
fn ws_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("wss://").or_else(|| url.strip_prefix("ws://"))?;
    let authority = rest.split('/').next()?;
    let authority = authority.rsplit('@').next()?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?.to_string(),
        None => authority.split(':').next()?.to_string(),
    };
    (!host.is_empty()).then_some(host)
}

/// `telepy-carrier tunnel …`（內建的 SSH client）：跟 ssh 一樣讀出金鑰、gateway、轉到哪裡。`--probe` 不是隧道。
/// `telepy-carrier tunnel …` (the built-in client): key, gateway and target like an ssh line. A `--probe` is no tunnel.
fn parse_builtin(program: &str, args: &[&str]) -> Option<SshSpec> {
    let mut b = Builtin::default();
    let (mut key, mut target, mut user) = (None, None, "telepy".to_string());
    let mut i = 0;
    while let Some(&arg) = args.get(i) {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg, None),
        };
        let mut value = || -> Option<String> {
            match &inline {
                Some(v) => Some(v.clone()),
                None => {
                    i = i.saturating_add(1);
                    args.get(i).map(|s| s.to_string())
                }
            }
        };
        match name {
            "--identity" | "-i" => key = Some(value()?),
            "--server" | "--tcp" => b.server = Some(value()?),
            "--ws" => b.ws = Some(value()?),
            "--proxy" => b.proxy = Some(value()?),
            "--known-hosts" => b.known_hosts = Some(value()?),
            "--keepalive" => b.keepalive = Some(value()?),
            "--user-agent" => b.user_agent = Some(value()?),
            "--user" => user = value()?,
            "--forward" => {
                let v = value()?;
                // `0:host:port`，或省略遠端號碼的 `host:port`。/ `0:host:port`, or `host:port` without the remote number.
                target = Some(forward_target(&v).or_else(|| forward_target(&format!("0:{v}")))?);
            }
            // `--host-key` 的值在 /proc 裡是兩個字（`type base64`）。/ In /proc a host key is two words.
            "--host-key" => {
                let _ = value()?;
                if inline.is_none() && args.get(i.saturating_add(1)).is_some_and(|w| !w.starts_with('-')) {
                    i = i.saturating_add(1);
                }
            }
            "--probe" | "--help" | "-h" => return None,
            _ => {}
        }
        i = i.saturating_add(1);
    }
    let host = match &b.server {
        Some(s) => s.rsplit_once(':').map(|(h, _)| h.trim_start_matches('[').trim_end_matches(']').to_string())?,
        None => ws_host(b.ws.as_deref()?)?,
    };
    let port = match &b.server {
        Some(s) => Some(s.rsplit_once(':')?.1.parse::<u16>().ok()?),
        None => None,
    };
    Some(SshSpec {
        program: program.to_string(),
        key: Some(key?),
        port,
        target: target.unwrap_or_else(|| "127.0.0.1:22".into()),
        dest: format!("{user}@{host}"),
        proxy_command: None,
        proxy_jump: None,
        keep: vec![],
        builtin: Some(b),
    })
}

/// 讀 `<pid> <args>`（/proc 或 ps 的形式，引號已經沒了）：ssh，或內建 client 的 `telepy-carrier tunnel`。
/// Read a `<pid> <args>` line (quotes already gone): ssh, or the built-in client's `telepy-carrier tunnel`.
pub fn parse_ssh(line: &str) -> Option<SshSpec> {
    let mut words: Vec<&str> = line.split_whitespace().collect();
    if words.first().is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit())) {
        words.remove(0);
    }
    let program = (*words.first()?).to_string();
    if words.get(1) == Some(&"tunnel") {
        return parse_builtin(&program, words.get(2..).unwrap_or_default());
    }
    if base_name(&program) != "ssh" {
        return None;
    }
    let (mut key, mut port, mut target, mut dest, mut proxy, mut login) = (None, None, None, None, None, None);
    let (mut jump, mut keep): (Option<String>, Vec<String>) = (None, vec![]);
    let mut i = 1;
    while let Some(&w) = words.get(i) {
        if dest.is_none() && !w.starts_with('-') {
            dest = Some(w.to_string());
            i = i.saturating_add(1);
            continue;
        }
        if !w.starts_with('-') || w == "-" {
            i = i.saturating_add(1);
            continue;
        }
        let flags = w.get(1..).unwrap_or_default();
        let mut handled = false;
        for (pos, c) in flags.char_indices() {
            if !VALUE_FLAGS.contains(c) {
                if KEPT_FLAGS.contains(c) {
                    keep.push(format!("-{c}"));
                }
                continue;
            }
            let inline = flags.get(pos.saturating_add(c.len_utf8())..).unwrap_or_default();
            let value = if inline.is_empty() {
                i = i.saturating_add(1);
                words.get(i).map(|s| s.to_string())?
            } else {
                inline.to_string()
            };
            match c {
                'i' => key = Some(value),
                'p' => port = Some(value.parse::<u16>().ok()?),
                'R' => target = forward_target(&value).or(target),
                'l' => login = Some(value),
                'J' => jump = Some(value),
                c if KEPT_VALUE_FLAGS.contains(c) => keep.extend([format!("-{c}"), value]),
                'o' => {
                    let (k, v) = match value.split_once(['=', ' ']) {
                        Some((k, v)) => (k.to_string(), v.to_string()),
                        // `-o "Key value"`：引號在 /proc 裡沒了，值是下一個字（最後一個字是目的地，不拿）。
                        // `-o "Key value"`: the quotes are gone in /proc, the value is the next word (never the last
                        // word, the destination).
                        None if i.saturating_add(2) < words.len() && words.get(i.saturating_add(1)).is_some_and(|w| !w.starts_with('-')) => {
                            i = i.saturating_add(1);
                            (value.clone(), words.get(i).map(|w| w.to_string()).unwrap_or_default())
                        }
                        None => (value.clone(), String::new()),
                    };
                    let (k, v) = (k.as_str(), v.as_str());
                    match k.to_ascii_lowercase().as_str() {
                        "port" => port = Some(v.parse::<u16>().ok()?),
                        "identityfile" => key = Some(v.to_string()),
                        "user" => login = Some(v.to_string()),
                        "proxycommand" => {
                            // 指令裡的空白在 /proc 裡分不出來：接著讀到下一個選項為止（最後一個字是目的地）。
                            // Spaces inside it are lost in /proc: read on until the next option (the last word is the destination).
                            let mut pc = v.to_string();
                            while i.saturating_add(2) < words.len() {
                                let Some(next) = words.get(i.saturating_add(1)).filter(|w| !w.starts_with('-')) else { break };
                                i = i.saturating_add(1);
                                pc.push(' ');
                                pc.push_str(next);
                            }
                            proxy = Some(pc);
                        }
                        "proxyjump" => jump = Some(v.to_string()),
                        owned if OWNED_OPTIONS.contains(&owned) => {}
                        // 沒有值的選項 ssh 本來就不接受。/ ssh refuses an option without a value anyway.
                        _ if v.is_empty() => {}
                        _ => keep.extend(["-o".to_string(), format!("{k}={v}")]),
                    }
                }
                _ => {}
            }
            handled = true;
            break;
        }
        let _ = handled;
        i = i.saturating_add(1);
    }
    let mut dest = dest?;
    if !dest.contains('@') {
        dest = format!("{}@{dest}", login?);
    }
    Some(SshSpec { program, key, port, target: target?, dest, proxy_command: proxy, proxy_jump: jump, keep, builtin: None })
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
    /// 只有 Telepy 不會自動換的種類（OpenWrt 的 init.d 腳本）。/ Only kinds Telepy does not replace (OpenWrt init scripts).
    Unsupported,
    /// 已經由用代號取名的服務在跑，剩下的是多出來的一份：拿掉它，不必改名。/ Already running under its own name; what
    /// is left is an extra copy to remove, not to rename.
    Extra,
    /// 沒有多出來的。/ No extra copy.
    NothingExtra,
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
    fn route_carrier(&self) -> Option<&RouteCarrier> {
        self.route.as_ref().and_then(|r| r.carrier.as_ref())
    }
    /// 會裝小程式：換成經小程式的連線，或沿用舊的一鍵加入載具。/ Whether carrier files get installed.
    fn has_carrier(&self) -> bool {
        self.spec.builtin.is_some() || self.route_carrier().is_some() || (self.route.is_none() && carrier(self).is_some())
    }
}

/// `keep` 裡有沒有設這個 `-o` 選項（不分大小寫）。/ Whether `keep` sets this `-o` option (case-insensitive).
fn sets_option(keep: &[String], option: &str) -> bool {
    keep.windows(2).any(|w| matches!(w, [flag, value] if flag == "-o" && value.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case(option))))
}

fn safe_word(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/~@:+-[]*=,".contains(&b))
}

fn platform_of(a: &AccountResult) -> (bool, bool) {
    let root = a.items.iter().any(|i| i.kind == "platform" && i.detail.ends_with("root=1"));
    let is_root_account = a.account == "root";
    (root, is_root_account)
}

/// 從盤點結果排出改名計畫。/ Plan the rename from a survey.
pub fn plan(accounts: &[AccountResult], names: &Names) -> Result<Plan, Blocker> {
    if accounts.is_empty() || accounts.iter().all(|a| a.platform.is_none()) {
        return Err(Blocker::NotSurveyed);
    }
    if accounts.iter().any(|a| a.platform == Some(Platform::Windows)) {
        return Err(Blocker::Windows);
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
        return Err(if older { Blocker::Unsupported } else { Blocker::NothingToRename });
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
        return Err(Blocker::NoProcess);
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
        return Err(Blocker::UnknownOwner);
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
    if spec.proxy_command.as_deref().is_some_and(|p| p.contains(['\'', '"', '\\', '`', '$', '\n', '<', '>', '&', ';', '|'])) {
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
        let Some(a) = roots.iter().find(|a| platform_of(a).1).or(roots.first()) else { return Err(Blocker::NeedsRoot) };
        (a.account.clone(), !platform_of(a).1)
    } else {
        // 使用者層級：只能用跑它的那個帳號裝（systemd --user / LaunchAgent / 迴圈都屬於它）。
        // User level: only the account that runs it can install (the user unit / agent / loop belong to it).
        let Some(a) = accounts.iter().find(|a| a.account == run_user) else { return Err(Blocker::UnknownOwner) };
        (a.account.clone(), false)
    };
    Ok(Plan { method, account, sudo, run_user, home, spec, old, route: None })
}

/// 新服務的 ssh 參數（不含程式本身）。/ The new service's ssh arguments (without the program).
pub fn ssh_args(plan: &Plan, names: &Names, alias: &str, pinned: bool) -> Vec<String> {
    if let Some(b) = &plan.spec.builtin {
        return builtin_args(plan, b, names, pinned);
    }
    let ssh_dir = format!("{}/.ssh", plan.home);
    // 這台機器自己的設定照舊（[`SshSpec::keep`]）；keepalive 只有舊指令沒寫時才用預設。/ The machine's own settings
    // stay ([`SshSpec::keep`]); keepalive defaults only apply when the old command did not set them.
    let mut a: Vec<String> = vec!["-NT".into(), "-o".into(), "ExitOnForwardFailure=yes".into()];
    for (option, default) in [("ServerAliveInterval", "30"), ("ServerAliveCountMax", "3")] {
        if !sets_option(&plan.spec.keep, option) {
            a.extend(["-o".into(), format!("{option}={default}")]);
        }
    }
    a.extend(plan.spec.keep.iter().cloned());
    a.extend(["-o".into(), "BatchMode=yes".into()]);
    if pinned {
        a.extend(["-o".into(), "StrictHostKeyChecking=yes".into(), "-o".into(), format!("UserKnownHostsFile={ssh_dir}/{}", names.known_hosts()), "-o".into(), format!("HostKeyAlias={alias}")]);
    } else {
        a.extend(["-o".into(), "StrictHostKeyChecking=no".into(), "-o".into(), "UserKnownHostsFile=/dev/null".into()]);
    }
    match &plan.route {
        // 換連線方式：只用新的小程式（舊的 ProxyCommand 屬於舊的安裝代號，會被拆掉）。
        // Switching: only the new carrier (the old ProxyCommand belongs to the old install id and goes away).
        Some(r) => {
            if r.carrier.is_some() {
                a.extend(["-o".into(), format!("ProxyCommand={ssh_dir}/{}", names.ws_sh())]);
            }
        }
        None => {
            if let Some(pc) = proxy_for(plan, names) {
                a.extend(["-o".into(), format!("ProxyCommand={pc}")]);
            } else if let Some(j) = &plan.spec.proxy_jump {
                a.extend(["-J".into(), j.clone()]);
            }
        }
    }
    if let Some(k) = &plan.spec.key {
        let k = match k.strip_prefix("~/") {
            Some(rest) => format!("{}/{rest}", plan.home),
            None => k.clone(),
        };
        a.extend(["-o".into(), "IdentitiesOnly=yes".into(), "-i".into(), k]);
    }
    if let Some(p) = plan.route.as_ref().map(|r| r.port).or(plan.spec.port) {
        a.extend(["-p".into(), p.to_string()]);
    }
    let dest = plan.route.as_ref().map_or_else(|| plan.spec.dest.clone(), |r| r.dest.clone());
    a.extend(["-R".into(), format!("0:{}", plan.spec.target), dest]);
    a
}

/// 內建 client 的新參數（`tunnel …`，程式本身是新名稱的那個 binary）：同一把金鑰、同一個目標；換連線方式時照新的
/// 路線（只有 SSH 的 port / 只有網頁 port / 兩者都給 = 自動），否則照舊。
/// The built-in client's new arguments (`tunnel …`; the program is the binary under the new name): the same key and
/// target; when switching, the new route (the SSH port / the web port / both = automatic), else as before.
fn builtin_args(plan: &Plan, b: &Builtin, names: &Names, pinned: bool) -> Vec<String> {
    let ssh_dir = format!("{}/.ssh", plan.home);
    let key = plan.spec.key.as_deref().unwrap_or_default();
    let key = match key.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", plan.home),
        None => key.to_string(),
    };
    let known = if pinned || b.known_hosts.is_none() { format!("{ssh_dir}/{}", names.known_hosts()) } else { b.known_hosts.clone().unwrap_or_default() };
    let dest = plan.route.as_ref().map_or(plan.spec.dest.as_str(), |r| r.dest.as_str());
    let (user, host) = dest.split_once('@').unwrap_or(("telepy", dest));
    let mut a: Vec<String> = ["tunnel", "--identity", &key, "--known-hosts", &known, "--user", user].map(String::from).to_vec();
    match &plan.route {
        Some(r) => {
            let server = format!("{host}:{}", r.port);
            match &r.carrier {
                None => a.extend(["--server".into(), server]),
                Some(c) => {
                    if c.args.contains("--tcp") {
                        a.extend(["--server".into(), server]);
                    }
                    a.extend(["--ws".into(), c.args.split_whitespace().last().unwrap_or_default().to_string()]);
                }
            }
        }
        None => {
            if let Some(s) = &b.server {
                a.extend(["--server".into(), s.clone()]);
            }
            if let Some(w) = &b.ws {
                a.extend(["--ws".into(), w.clone()]);
            }
        }
    }
    match &b.proxy {
        Some(p) => a.extend(["--proxy".into(), p.clone()]),
        None => a.push("--no-proxy".into()),
    }
    if let Some(ua) = &b.user_agent {
        a.extend(["--user-agent".into(), ua.clone()]);
    }
    a.extend(["--forward".into(), format!("0:{}", plan.spec.target), "--keepalive".into(), b.keepalive.clone().unwrap_or_else(|| "30".into())]);
    a
}

/// 新服務跑的程式：ssh（絕對路徑；`ps` 只顯示 `ssh` 時用系統的），或內建 client 新名稱的 binary。
/// The program the new service runs: ssh (absolute; the system's when `ps` only showed `ssh`), or the built-in
/// client's binary under the new name.
fn service_program(plan: &Plan, names: &Names) -> String {
    if plan.spec.builtin.is_some() {
        return format!("{}/.ssh/{}", plan.home, names.ws_bin());
    }
    if plan.spec.program.starts_with('/') {
        plan.spec.program.clone()
    } else {
        "/usr/bin/ssh".to_string()
    }
}

/// 一鍵加入的 WebSocket 載具（`telepy-ws-<id>.sh`）換成新名稱；其他 ProxyCommand 原樣保留。
/// The join's WebSocket carrier gets the new name; any other ProxyCommand stays as it is.
fn carrier(plan: &Plan) -> Option<(String, String)> {
    let pc = plan.spec.proxy_command.as_deref()?;
    let file = base_name(pc);
    let n = file.strip_prefix("telepy-ws-")?.strip_suffix(".sh")?;
    (!pc.contains(' ') && n.bytes().all(|b| b.is_ascii_digit())).then(|| (pc.to_string(), pc.replace(&format!("telepy-ws-{n}.sh"), &format!("telepy-ws-{n}.py"))))
}

fn proxy_for(plan: &Plan, names: &Names) -> Option<String> {
    match carrier(plan) {
        Some(_) => Some(format!("{}/.ssh/{}", plan.home, names.ws_sh())),
        None => plan.spec.proxy_command.clone(),
    }
}

/// 包裝腳本裡設定 User-Agent 的那一行（含換行）；沒設 = 空字串。/ The wrapper's User-Agent line (with its newline), or "".
pub fn ua_export(user_agent: Option<&str>) -> String {
    user_agent.map(|ua| format!("export TELEPY_USER_AGENT={ua}\n")).unwrap_or_default()
}

fn systemd_quote(arg: &str) -> String {
    let a = arg.replace('%', "%%");
    if a.contains(' ') {
        format!("\"{a}\"")
    } else {
        a
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 新服務的檔案路徑與內容。/ The new service file's path and content.
pub fn service_file(plan: &Plan, names: &Names, args: &[String]) -> (String, String) {
    // systemd / launchd 要絕對路徑。/ Units and plists need an absolute path.
    let program = service_program(plan, names);
    let exec = std::iter::once(program.clone()).chain(args.iter().cloned()).map(|a| systemd_quote(&a)).collect::<Vec<_>>().join(" ");
    match plan.method {
        Method::Systemd => (
            format!("/etc/systemd/system/{}", names.unit()),
            format!(
                "[Unit]\nDescription={}\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n\n[Service]\nUser={}\nExecStart={exec}\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=multi-user.target\n",
                names.description(),
                plan.run_user
            ),
        ),
        Method::SystemdUser => (
            format!("{}/.config/systemd/user/{}", plan.home, names.unit()),
            format!("[Unit]\nDescription={}\nStartLimitIntervalSec=0\n\n[Service]\nExecStart={exec}\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n", names.description()),
        ),
        Method::LaunchdDaemon | Method::LaunchdAgent => {
            let daemon = plan.method == Method::LaunchdDaemon;
            let path = if daemon { format!("/Library/LaunchDaemons/{}.plist", names.launchd_label()) } else { format!("{}/Library/LaunchAgents/{}.plist", plan.home, names.launchd_label()) };
            let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n");
            s.push_str(&format!("    <key>Label</key><string>{}</string>\n", names.launchd_label()));
            if daemon {
                s.push_str(&format!("    <key>UserName</key><string>{}</string>\n", xml(&plan.run_user)));
            }
            s.push_str("    <key>ProgramArguments</key>\n    <array>\n");
            for a in std::iter::once(&program).chain(args.iter()) {
                s.push_str(&format!("        <string>{}</string>\n", xml(a)));
            }
            s.push_str("    </array>\n    <key>RunAtLoad</key><true/>\n    <key>KeepAlive</key><true/>\n    <key>ThrottleInterval</key><integer>10</integer>\n");
            s.push_str(&format!("    <key>StandardErrorPath</key><string>{}/Library/Logs/{}</string>\n</dict>\n</plist>\n", xml(&plan.home), names.log()));
            (path, s)
        }
        // 跟一鍵加入裝的一樣：procd 管重啟（每次結束 10 秒後再起，永不放棄），stdout / stderr 進 logread。
        // The same shape the join installs: procd respawns 10 s after every exit, forever; output goes to logread.
        Method::Procd => {
            let cmd = std::iter::once(program.clone()).chain(args.iter().cloned()).map(|a| sh_quote(&a)).collect::<Vec<_>>().join(" ");
            let user = if plan.run_user == "root" { String::new() } else { format!("    procd_set_param user {}\n", sh_quote(&plan.run_user)) };
            (
                format!("/etc/init.d/{}", names.base()),
                format!(
                    "#!/bin/sh /etc/rc.common\n# {}\nUSE_PROCD=1\nSTART=99\nSTOP=10\n\nstart_service() {{\n    procd_open_instance\n    procd_set_param command {cmd}\n    procd_set_param respawn 3600 10 0\n    procd_set_param stdout 1\n    procd_set_param stderr 1\n    procd_set_param env HOME={}\n{user}    procd_close_instance\n}}\n",
                    names.description(),
                    sh_quote(&plan.home)
                ),
            )
        }
        Method::Loop => {
            let line = std::iter::once(if plan.spec.builtin.is_some() { program.clone() } else { plan.spec.program.clone() }).chain(args.iter().cloned()).map(|a| sh_quote(&a)).collect::<Vec<_>>().join(" ");
            (
                format!("{}/.ssh/{}", plan.home, names.runner()),
                format!("#!/bin/sh\n# {}: reconnects forever.\nwhile :; do\n    {line} >> {} 2>&1\n    sleep 10\ndone\n", names.description(), sh_quote(&format!("{}/.ssh/{}", plan.home, names.log()))),
            )
        }
    }
}

/// 安裝腳本：寫 known_hosts（與 WebSocket 載具）、寫服務檔、啟動。每個結果一行 `TELEPY|…`。
/// The install script: known_hosts (and the WebSocket carrier), the service file, start it.
/// `plain` = 沒有載體的參數（換成自動、裝置卻沒有任何載體時裝這個，只走 SSH 的 port，回報 `note no_carrier`）；None = 沒有
/// 載體就停下來。/ `plain` = the arguments without the carrier: installed instead when the device has no carrier at all
/// (the SSH port only, reported as `note no_carrier`); None = stop without one.
pub fn install_script(plan: &Plan, names: &Names, args: &[String], known_hosts: &str, plain: Option<&[String]>) -> String {
    let (path, content) = service_file(plan, names, args);
    let ssh_dir = format!("{}/.ssh", plan.home);
    let kh = format!("{ssh_dir}/{}", names.known_hosts());
    let sudo = if plan.sudo { "sudo -n " } else { "" };
    let owner = format!("{}:$(id -gn {} 2>/dev/null || echo {})", plan.run_user, sh_quote(&plan.run_user), sh_quote(&plan.run_user));
    let mut s = String::from("# telepy-install-tunnel: run by Telepy over SSH to give this tunnel's service private names.\nout() { printf 'TELEPY|%s|%s|%s\\n' \"$1\" \"$2\" \"$3\"; }\n");
    s.push_str(&format!("S='{sudo}'\nexport XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n"));
    // 檔案：先寫到旁邊的暫存檔再改名，寫一半的不會被服務讀到。/ Files: written beside, then renamed.
    s.push_str("put() { $S mkdir -p \"$(dirname \"$1\")\" && printf '%s' \"$2\" | $S tee \"$1.telepy-new\" >/dev/null && $S chmod \"$3\" \"$1.telepy-new\" && $S mv -f \"$1.telepy-new\" \"$1\" && out wrote file \"$1\" || { out failed file \"$1\"; exit 0; }; }\n");
    if !known_hosts.is_empty() {
        s.push_str(&format!("put {} {} 644\n", sh_quote(&kh), sh_quote(known_hosts)));
    }
    if plan.spec.builtin.is_some() {
        // 內建的 client 就是它自己的載體：把現在跑的那個 binary 複製到新名稱（不必再下載，舊的也還在跑）。
        // The built-in client is its own carrier: copy the running binary to the new name (no download; the old one
        // keeps running).
        let from = &plan.spec.program;
        let to = format!("{ssh_dir}/{}", names.ws_bin());
        if *from != to {
            s.push_str(&format!(
                "[ -f {f} ] || {{ out failed carrier {f}; exit 0; }}\n$S cp -f {f} {t}.telepy-new && $S chmod 700 {t}.telepy-new && $S mv -f {t}.telepy-new {t} && out wrote file {t} || {{ out failed file {t}; exit 0; }}\n",
                f = sh_quote(from),
                t = sh_quote(&to),
            ));
        }
    } else if let Some(c) = plan.route_carrier() {
        // 新的載體：先在裝置上下載這台機器的預編 telepy-carrier（curl / wget / uclient-fetch，核對 Telepy 給的 sha256，
        // 跑一次 --version），沒有再用 python3（程式內容由這裡帶過去）；兩者都沒有就看 `plain`：裝沒有載體的版本（只走
        // SSH 的 port，回報 note no_carrier）或停下來（舊服務完全沒動）。包裝腳本寫死路徑（服務的 PATH 可能很短）。
        // The new carrier: the device downloads the prebuilt telepy-carrier for its platform (curl / wget / uclient-fetch,
        // checked against the sha256 Telepy publishes, run once with --version), else python3 (the program travels in
        // this script); with neither, `plain` decides: the carrier-less service (the SSH port only, `note no_carrier`)
        // or stop (the old service untouched). The wrapper pins paths (a service's PATH may be short).
        let to_sh = format!("{ssh_dir}/{}", names.ws_sh());
        let to_py = format!("{ssh_dir}/{}", names.ws_py());
        let to_bin = format!("{ssh_dir}/{}", names.ws_bin());
        s.push_str("fetch() { if command -v curl >/dev/null 2>&1; then curl -fsSL \"$1\" -o \"$2\"; elif command -v wget >/dev/null 2>&1; then wget -q -O \"$2\" \"$1\"; elif command -v uclient-fetch >/dev/null 2>&1; then uclient-fetch -q -O \"$2\" \"$1\"; else return 1; fi; }\n");
        s.push_str("carrier_ok() { chmod 755 \"$1\" 2>/dev/null || return 1; if [ -n \"$2\" ]; then if command -v sha256sum >/dev/null 2>&1; then g=$(sha256sum \"$1\" | cut -d' ' -f1); elif command -v shasum >/dev/null 2>&1; then g=$(shasum -a 256 \"$1\" | cut -d' ' -f1); elif command -v openssl >/dev/null 2>&1; then g=$(openssl dgst -sha256 \"$1\" | sed 's/^.*= *//'); else g=$2; fi; [ \"$g\" = \"$2\" ] || return 1; fi; \"$1\" --version >/dev/null 2>&1; }\n");
        s.push_str(&crate::scripts::carrier_case_sh());
        s.push_str(&format!(
            "WS_URL={url}\nWS_TMP=$(mktemp -d 2>/dev/null || echo \"$HOME/.telepy-carrier-tmp\"); mkdir -p \"$WS_TMP\"\nWS_CMD=\"\"\n\
             if [ -n \"$WS_TARGET\" ] && fetch \"$WS_URL/$WS_TARGET/sha256?soft=1\" \"$WS_TMP/sha\" && grep -q '^STATUS=200' \"$WS_TMP/sha\" && fetch \"$WS_URL/$WS_TARGET\" \"$WS_TMP/bin\" && carrier_ok \"$WS_TMP/bin\" \"$(sed -n 's/^SHA256=//p' \"$WS_TMP/sha\")\"; then\n\
             \x20   $S mv -f \"$WS_TMP/bin\" {bin} && $S chmod 700 {bin} && out wrote file {bin} && WS_CMD={bin} || {{ out failed file {bin}; exit 0; }}\n\
             elif PY=$(command -v python3 2>/dev/null); then\n\
             \x20   put {py} {program} 700\n\
             \x20   WS_CMD=\"$PY {py}\"\n\
             fi\nrm -rf \"$WS_TMP\"\n",
            url = sh_quote(&c.carrier_url),
            bin = sh_quote(&to_bin),
            py = sh_quote(&to_py),
            program = sh_quote(&c.program),
        ));
        let wrapper = format!(
            "put {ts} \"$(printf '#!/bin/sh\\n# %s: the way to Telepy (the SSH port first when --tcp is given).\\n%sexec %s %s\\n' {desc} {env} \"$WS_CMD\" {args})\" 700\n",
            ts = sh_quote(&to_sh),
            desc = sh_quote(&names.description()),
            env = sh_quote(&ua_export(c.user_agent.as_deref())),
            args = sh_quote(&c.args),
        );
        match plain {
            // 沒有載體：裝沒有小程式的版本，只走 SSH 的 port。/ No carrier: the carrier-less service, the SSH port only.
            Some(plain_args) => {
                let (_, plain_content) = service_file(plan, names, plain_args);
                let mode = if matches!(plan.method, Method::Loop | Method::Procd) { "755" } else { "644" };
                s.push_str(&format!(
                    "if [ -n \"$WS_CMD\" ]; then\n{wrapper}put {p} {c} {mode}\nelse\nout note no_carrier 'no prebuilt telepy-carrier for this machine and no python3: the SSH port only'\nput {p} {pc} {mode}\nfi\n",
                    p = sh_quote(&path),
                    c = sh_quote(&content),
                    pc = sh_quote(&plain_content),
                ));
                return finish_install(plan, names, s, &path, &kh, &owner);
            }
            None => {
                s.push_str("[ -n \"$WS_CMD\" ] || { out failed carrier 'no prebuilt telepy-carrier for this machine and no python3 on the device'; exit 0; }\n");
                s.push_str(&wrapper);
            }
        }
    } else if let Some((from_sh, from_py)) = carrier(plan).filter(|_| plan.route.is_none()) {
        let to_sh = format!("{ssh_dir}/{}", names.ws_sh());
        let to_py = format!("{ssh_dir}/{}", names.ws_py());
        s.push_str(&format!(
            "[ -f {fp} ] && [ -f {fs} ] || {{ out failed carrier {fs}; exit 0; }}\nput {tp} \"$(cat {fp})\" 700\nput {ts} \"$(sed 's#{fpe}#{tpe}#g' {fs})\" 700\n",
            fp = sh_quote(&from_py),
            fs = sh_quote(&from_sh),
            tp = sh_quote(&to_py),
            ts = sh_quote(&to_sh),
            fpe = from_py.replace('#', ""),
            tpe = to_py.replace('#', ""),
        ));
    }
    let mode = match plan.method {
        Method::Loop => "700",
        Method::Procd => "755",
        _ => "644",
    };
    s.push_str(&format!("put {} {} {mode}\n", sh_quote(&path), sh_quote(&content)));
    finish_install(plan, names, s, &path, &kh, &owner)
}

/// 安裝腳本的後半：檔案歸屬、啟動服務。/ The install script's second half: ownership, then start the service.
fn finish_install(plan: &Plan, names: &Names, mut s: String, path: &str, kh: &str, owner: &str) -> String {
    let ssh_dir = format!("{}/.ssh", plan.home);
    let path = path.to_string();
    // 家目錄裡的檔案歸隧道的帳號。/ Files in the home belong to the tunnel's account.
    if plan.sudo || plan.account == "root" {
        let mut owned = vec![kh.to_string()];
        if plan.has_carrier() {
            owned.push(format!("{ssh_dir}/{}", names.ws_sh()));
            owned.push(format!("{ssh_dir}/{}", names.ws_py()));
            owned.push(format!("{ssh_dir}/{}", names.ws_bin()));
        }
        if !plan.method.system() {
            owned.push(path.clone());
        }
        let list = owned.iter().map(|p| sh_quote(p)).collect::<Vec<_>>().join(" ");
        s.push_str(&format!("for f in {list}; do [ -e \"$f\" ] && $S chown {owner} \"$f\" 2>/dev/null; done\n"));
    }
    let unit = names.unit();
    let label = names.launchd_label();
    s.push_str(&match plan.method {
        Method::Systemd => format!("$S systemctl daemon-reload && $S systemctl enable {unit} >/dev/null 2>&1 && $S systemctl restart {unit} && out started systemd {unit} || out failed start {unit}\n"),
        Method::SystemdUser => format!("systemctl --user daemon-reload && systemctl --user enable {unit} >/dev/null 2>&1 && systemctl --user restart {unit} && out started systemd-user {unit} || out failed start {unit}\n"),
        Method::LaunchdDaemon => format!("$S launchctl bootout system/{label} >/dev/null 2>&1; $S chown root:wheel {p}; $S launchctl bootstrap system {p} && out started launchd {label} || out failed start {label}\n", p = sh_quote(&path)),
        Method::LaunchdAgent => format!(
            "D=gui/$(id -u); launchctl print \"$D\" >/dev/null 2>&1 || D=user/$(id -u); launchctl bootout \"$D/{label}\" >/dev/null 2>&1; launchctl bootstrap \"$D\" {p} && out started launchd {label} || out failed start {label}\n",
            p = sh_quote(&path)
        ),
        // 新服務用 start（procd 對還沒跑過的服務下 restart 會印誤導的 Not found）。/ `start` for a fresh service.
        Method::Procd => format!("$S chmod 755 {p} && $S {p} enable >/dev/null 2>&1; if $S {p} running >/dev/null 2>&1; then $S {p} restart; else $S {p} start; fi && out started procd {b} || out failed start {b}\n", p = sh_quote(&path), b = names.base()),
        Method::Loop => format!(
            "R={r}\nif command -v crontab >/dev/null 2>&1; then {{ crontab -l 2>/dev/null | grep -vF \"$R\"; printf '@reboot sh %s >/dev/null 2>&1\\n' \"$R\"; }} | crontab - && out wrote cron \"@reboot sh $R\"; fi\n\
             if command -v setsid >/dev/null 2>&1; then setsid sh \"$R\" </dev/null >/dev/null 2>&1 & else nohup sh \"$R\" </dev/null >/dev/null 2>&1 & fi\nout started loop \"$R\"\n",
            r = sh_quote(&path)
        ),
    });
    s.push_str("out done install ok\n");
    s
}

/// 復原：新服務沒連上來時，把剛裝的停掉、刪掉（舊的完全沒動）。/ Undo: stop and delete what was just installed.
pub fn undo_script(plan: &Plan, names: &Names) -> String {
    let (path, _) = service_file(plan, names, &[]);
    let ssh_dir = format!("{}/.ssh", plan.home);
    let sudo = if plan.sudo { "sudo -n " } else { "" };
    let unit = names.unit();
    let label = names.launchd_label();
    let mut s = format!("S='{sudo}'\nexport XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n");
    s.push_str(&match plan.method {
        Method::Systemd => format!("$S systemctl disable --now {unit} >/dev/null 2>&1\n"),
        Method::SystemdUser => format!("systemctl --user disable --now {unit} >/dev/null 2>&1\n"),
        Method::LaunchdDaemon => format!("$S launchctl bootout system/{label} >/dev/null 2>&1\n"),
        Method::LaunchdAgent => format!("launchctl bootout gui/$(id -u)/{label} >/dev/null 2>&1 || launchctl bootout user/$(id -u)/{label} >/dev/null 2>&1\n"),
        Method::Procd => format!("$S {p} stop >/dev/null 2>&1; $S {p} disable >/dev/null 2>&1\n", p = sh_quote(&path)),
        Method::Loop => format!(
            "R={r}\npkill -f \"[s]h $R\" 2>/dev/null; pkill -f '[t]elepy-{id}.known_hosts' 2>/dev/null\nif command -v crontab >/dev/null 2>&1 && crontab -l 2>/dev/null | grep -qF \"$R\"; then crontab -l 2>/dev/null | grep -vF \"$R\" | crontab -; fi\n",
            r = sh_quote(&path),
            id = names.id
        ),
    });
    let mut files = vec![path, format!("{ssh_dir}/{}", names.known_hosts()), format!("{ssh_dir}/{}", names.log())];
    if plan.has_carrier() {
        files.push(format!("{ssh_dir}/{}", names.ws_sh()));
        files.push(format!("{ssh_dir}/{}", names.ws_py()));
        files.push(format!("{ssh_dir}/{}", names.ws_bin()));
    }
    s.push_str(&format!("$S rm -f {}\n", files.iter().map(|f| sh_quote(f)).collect::<Vec<_>>().join(" ")));
    if plan.method == Method::Systemd {
        s.push_str("$S systemctl daemon-reload >/dev/null 2>&1\n");
    }
    if plan.method == Method::SystemdUser {
        s.push_str("systemctl --user daemon-reload >/dev/null 2>&1\n");
    }
    s.push_str("printf 'TELEPY|done|undo|ok\\n'\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: &str, what: &str, detail: &str) -> Item {
        Item { kind: kind.into(), what: what.into(), detail: detail.into() }
    }

    fn account(name: &str, root: bool, items: Vec<Item>) -> AccountResult {
        let mut all = vec![item("platform", "Linux", &format!("{name} root={}", root as u8))];
        all.extend(items);
        AccountResult { account: name.into(), platform: Some(Platform::Posix), os: Some("Linux".into()), items: all, error: None }
    }

    const HDRE: &str = "4242 /usr/bin/ssh -N -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -o ExitOnForwardFailure=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/etc/ssh/telepy_natlee_known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -o IdentitiesOnly=yes -i /home/pi/.ssh/id_ed25519 -p 56767 -R *:0:localhost:22 telepy@telepy.natlee.info";

    #[test]
    fn ssh_commands_are_read_like_ssh_reads_them() {
        let s = parse_ssh(HDRE).unwrap();
        assert_eq!(s.program, "/usr/bin/ssh");
        assert_eq!(s.key.as_deref(), Some("/home/pi/.ssh/id_ed25519"));
        assert_eq!((s.port, s.target.as_str(), s.dest.as_str()), (Some(56767), "localhost:22", "telepy@telepy.natlee.info"));
        // 合在一起的旗標、黏著的值、-l、-oPort、IPv6 目標。/ Bundled flags, glued values, -l, -oPort, an IPv6 target.
        let s = parse_ssh("ssh -NTR 0:[::1]:2222 -p24242 -i~/.ssh/k -l telepy gw.example").unwrap();
        assert_eq!((s.key.as_deref(), s.port, s.target.as_str(), s.dest.as_str()), (Some("~/.ssh/k"), Some(24242), "[::1]:2222", "telepy@gw.example"));
        let s = parse_ssh("ssh -oPort=7 -oIdentityFile=/k -R 40001:127.0.0.1:22 telepy@h").unwrap();
        assert_eq!((s.key.as_deref(), s.port, s.target.as_str()), (Some("/k"), Some(7), "127.0.0.1:22"));
        // 一鍵加入走 WebSocket 時的 ProxyCommand。/ The join's WebSocket ProxyCommand.
        let s = parse_ssh("ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-ws-12.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h").unwrap();
        assert_eq!(s.proxy_command.as_deref(), Some("/home/pi/.ssh/telepy-ws-12.sh"));
        // 不歸 Telepy 管的設定照舊（一個一個參數）；Telepy 自己的（路線、金鑰、鎖定、轉發、-E 記錄檔）不在裡面。
        // Settings Telepy does not own are kept (argument by argument); its own (route, key, pinning, forwarding, the -E
        // log) are not.
        let s = parse_ssh("1 /usr/bin/ssh -NT4C -c aes128-ctr -m hmac-sha2-256 -F /dev/null -E /tmp/old.log -o HostKeyAlgorithms=+ssh-rsa -o KexAlgorithms=+diffie-hellman-group14-sha1 -o ControlMaster=no -o UserKnownHostsFile=/k/kh -o ExitOnForwardFailure=yes -o BatchMode=yes -i /k/id -p 22 -R 0:localhost:22 telepy@h").unwrap();
        assert_eq!(s.keep, ["-4", "-C", "-c", "aes128-ctr", "-m", "hmac-sha2-256", "-F", "/dev/null", "-o", "HostKeyAlgorithms=+ssh-rsa", "-o", "KexAlgorithms=+diffie-hellman-group14-sha1"]);
        assert_eq!((s.key.as_deref(), s.port, s.dest.as_str()), (Some("/k/id"), Some(22), "telepy@h"));
        // `-o "Key value"`（autossh 範本的寫法）：/proc 裡沒有引號，值是下一個字，目的地還是最後一個字。
        // `-o "Key value"` (the autossh template's form): no quotes in /proc, the value is the next word, the
        // destination is still the last word.
        let s = parse_ssh("7 /usr/bin/ssh -N -o ServerAliveInterval 30 -o ServerAliveCountMax 3 -i /k/id -p 24242 -R 0:localhost:22 telepy@h").unwrap();
        assert_eq!((s.dest.as_str(), s.keep.as_slice()), ("telepy@h", ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=3"].map(String::from).as_slice()));
        assert_eq!(parse_ssh(HDRE).unwrap().keep, ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=3"]);
        // 不是 ssh、沒有 -R 目標、只有 SOCKS 的 -R。/ Not ssh, no -R target, a dynamic -R.
        assert!(parse_ssh("1 autossh -M 0 -NR 0:localhost:22 telepy@h").is_none());
        assert!(parse_ssh("1 ssh -N telepy@h").is_none());
        assert!(parse_ssh("1 ssh -R 1080 telepy@h").is_none());
    }

    fn survey_hdre() -> Vec<AccountResult> {
        vec![
            account(
                "root",
                true,
                vec![
                    item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"),
                    item("found", "process", HDRE),
                    item("found", "owner", "4242 pi /home/pi"),
                ],
            ),
            account("pi", false, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")]),
        ]
    }

    #[test]
    fn parts_are_listed_once_and_marked_private_or_not() {
        let names = Names::new("k7m2q9xd");
        let mut s = survey_hdre();
        s[1].items.push(item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service"));
        let p = parts(&s, &names);
        let services: Vec<(&str, bool)> = p.iter().filter(|p| p.kind == "service").map(|p| (p.name.as_str(), p.private)).collect();
        assert_eq!(services, vec![("telepy-natlee.service", false), ("telepy-k7m2q9xd.service", true)]);
        assert_eq!(older_services(&p), vec!["telepy-natlee.service".to_string()]);
        assert_eq!(p.iter().filter(|p| p.kind == "process").count(), 1, "the same process seen by two accounts is one");
        // Telepy 以前的標準名稱：可以留著，不算「要改名」。/ Earlier standard names may stay and are not "to rename".
        let s = vec![account(
            "natlee",
            false,
            vec![
                item("found", "launchd", "/Library/LaunchDaemons/com.telepy.tunnel.62.plist"),
                item("found", "systemd", "/etc/systemd/system/telepy-tunnel.service"),
                item("found", "loop", "/home/pi/.ssh/telepy-tunnel-7.sh"),
                item("found", "docker", "telepy-tunnel"),
                item("found", "launchd", "/Users/gil/Library/LaunchAgents/info.natlee.telepy.plist"),
            ],
        )];
        let p = parts(&s, &names);
        assert_eq!(earlier_services(&p), vec!["com.telepy.tunnel.62", "telepy-tunnel.service", "telepy-tunnel-7.sh", "telepy-tunnel"]);
        assert_eq!(older_services(&p), vec!["info.natlee.telepy".to_string()]);
        for name in ["telepy-tunnel-.service", "com.telepy.tunnel.", "com.telepy.tunnel.abc", "telepy-tunnel-7x.sh", "telepy-natlee.service"] {
            assert!(!earlier_name(name), "{name}");
        }
    }

    /// 真實的 GL-AR750S 路由器：重新加入後跑的是 `telepy-47xzwr2e`，刪掉的隧道留下的 `telepy-6m35fshq` 用同一把金鑰。
    /// A real GL-AR750S router: after a rejoin `telepy-47xzwr2e` runs, and a deleted tunnel's `telepy-6m35fshq` uses the same key.
    fn survey_router() -> Vec<AccountResult> {
        vec![account(
            "root",
            true,
            vec![
                item("found", "process", "15185 /usr/bin/ssh -NT -o ExitOnForwardFailure=yes -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info"),
                item("found", "owner", "15185 root /root"),
                item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
                item("found", "initd", "/etc/init.d/telepy-6m35fshq"),
                item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
                item("found", "known_hosts", "/root/.ssh/telepy-6m35fshq.known_hosts"),
            ],
        )]
    }

    #[test]
    fn a_leftover_copy_is_extra_not_a_name_to_change() {
        let names = Names::new("47xzwr2e");
        let s = survey_router();
        let mut p = parts(&s, &names);
        assert_eq!(extra_services(&p), vec!["telepy-6m35fshq".to_string()]);
        assert!(older_services(&p).is_empty(), "not 'to change': it is an extra copy");
        assert_eq!(plan(&s, &names).unwrap_err(), Blocker::Extra);
        assert_eq!(tidy_check(&s, &names).unwrap(), vec!["telepy-6m35fshq".to_string()]);
        // 帳本對得上就標出是哪條刪掉的隧道。/ The ledger names the deleted tunnel.
        assert_eq!(candidate_ids(&p), vec!["6m35fshq".to_string()]);
        let r = RetiredRef { install_id: "6m35fshq".into(), tunnel_id: Some(33), tunnel_name: Some("router-gl-ar750s".into()), retired_at: "2026-10-29T18:50:00Z".into() };
        mark_retired(&mut p, &HashMap::from([("6m35fshq".to_string(), r.clone())]));
        assert_eq!(p.iter().find(|x| x.name == "telepy-6m35fshq" && x.kind == "service").unwrap().retired, Some(r));
        // 沒有 root 的登入帳號就拿不掉 init.d。/ An init script needs a root login.
        let mut no_root = survey_router();
        no_root[0].items[0] = item("platform", "Linux", "pi root=0");
        no_root[0].items.insert(1, item("found", "process", "15185 /usr/bin/ssh -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -R 0:127.0.0.1:22 telepy@h"));
        assert_eq!(tidy_check(&no_root, &names).unwrap_err(), Blocker::NeedsRoot);
    }

    #[test]
    fn nothing_is_extra_while_another_ssh_runs() {
        // 舊名稱的 ssh 還在跑（例如改名前）：那是改名，不是多一份。/ An older-named ssh still runs: a rename, not an extra.
        let names = Names::new("k7m2q9xd");
        let mut s = survey_hdre();
        s[0].items.push(item("found", "systemd", "/etc/systemd/system/telepy-k7m2q9xd.service"));
        let p = parts(&s, &names);
        assert!(extra_services(&p).is_empty());
        assert_eq!(older_services(&p), vec!["telepy-natlee.service".to_string()]);
        assert_eq!(tidy_check(&s, &names).unwrap_err(), Blocker::NothingExtra);
        // 只有代號那個在跑：舊名稱的就是多出來的。/ Only the id one runs: the older-named one is extra.
        let mut s = survey_hdre();
        for a in &mut s {
            a.items.retain(|i| i.what != "process" && i.what != "owner");
            a.items.push(item("found", "process", "99 /usr/bin/ssh -o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -R 0:localhost:22 telepy@h"));
            a.items.push(item("found", "systemd", "/etc/systemd/system/telepy-k7m2q9xd.service"));
        }
        assert_eq!(extra_services(&parts(&s, &names)), vec!["telepy-natlee.service".to_string()]);
    }

    #[test]
    fn ids_in_names_are_only_candidates() {
        assert_eq!(id_in_name("/etc/init.d/telepy-6m35fshq").as_deref(), Some("6m35fshq"));
        assert_eq!(id_in_name("com.telepy.tunnel.k7m2q9xd").as_deref(), Some("k7m2q9xd"));
        assert_eq!(id_in_name("/root/.ssh/telepy-k7m2q9xd.known_hosts").as_deref(), Some("k7m2q9xd"));
        for none in ["telepy-tunnel-7.service", "telepy-tunnel.service", "com.telepy.tunnel.62", "info.natlee.telepy", "telepy_known_hosts", "telepy-ab"] {
            assert_eq!(id_in_name(none), None, "{none}");
        }
        // 人名也可能長得像代號：要帳本對得上才算數。/ A person's name may look like one: only the ledger confirms it.
        assert_eq!(id_in_name("telepy-natlee.service").as_deref(), Some("natlee"));
    }

    #[test]
    fn a_system_unit_is_replaced_by_root_with_the_same_key_target_and_server() {
        let names = Names::new("k7m2q9xd");
        let p = plan(&survey_hdre(), &names).unwrap();
        assert_eq!((p.method, p.account.as_str(), p.sudo, p.run_user.as_str(), p.home.as_str()), (Method::Systemd, "root", false, "pi", "/home/pi"));
        assert_eq!(p.old, vec!["telepy-natlee.service".to_string()]);
        let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
        let line = args.join(" ");
        assert!(line.contains("-o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767"), "{line}");
        assert!(line.ends_with("-o IdentitiesOnly=yes -i /home/pi/.ssh/id_ed25519 -p 56767 -R 0:localhost:22 telepy@telepy.natlee.info"), "{line}");
        assert!(!line.contains("natlee_known_hosts"), "the old known_hosts is not reused");
        let (path, unit) = service_file(&p, &names, &args);
        assert_eq!(path, "/etc/systemd/system/telepy-k7m2q9xd.service");
        assert!(unit.contains("Description=Telepy reverse tunnel k7m2q9xd\n") && unit.contains("User=pi\nExecStart=/usr/bin/ssh -NT "), "{unit}");
        let script = install_script(&p, &names, &args, "telepy-x ssh-ed25519 AAAA\n", None);
        assert!(script.contains("put '/home/pi/.ssh/telepy-k7m2q9xd.known_hosts' 'telepy-x ssh-ed25519 AAAA\n' 644"), "{script}");
        assert!(script.contains("systemctl restart telepy-k7m2q9xd.service"), "{script}");
        assert!(script.contains("chown pi:$(id -gn 'pi'"), "root writes into pi's home and hands the files over: {script}");
        assert!(!script.contains("natlee.service"), "the old unit is not touched by the install script");
        let undo = undo_script(&p, &names);
        assert!(undo.contains("systemctl disable --now telepy-k7m2q9xd.service") && undo.contains("'/etc/systemd/system/telepy-k7m2q9xd.service'"), "{undo}");
    }

    #[test]
    fn user_level_services_are_installed_by_their_own_account() {
        let names = Names::new("k7m2q9xd");
        let proc_line = "77 /usr/bin/ssh -NT -i /Users/gil/.ssh/k -p 56767 -R 0:localhost:22 telepy@telepy.natlee.info";
        let s = vec![account(
            "gil",
            false,
            vec![item("found", "launchd", "/Users/gil/Library/LaunchAgents/info.natlee.telepy.plist"), item("found", "process", proc_line), item("found", "owner", "77 gil /Users/gil")],
        )];
        let p = plan(&s, &names).unwrap();
        assert_eq!((p.method, p.account.as_str(), p.sudo), (Method::LaunchdAgent, "gil", false));
        assert_eq!(p.old, vec!["info.natlee.telepy".to_string()]);
        let (path, plist) = service_file(&p, &names, &ssh_args(&p, &names, "a", true));
        assert_eq!(path, "/Users/gil/Library/LaunchAgents/com.telepy.tunnel.k7m2q9xd.plist");
        assert!(plist.contains("<key>Label</key><string>com.telepy.tunnel.k7m2q9xd</string>") && !plist.contains("UserName"), "{plist}");
        assert!(plist.contains("<string>/Users/gil/Library/Logs/telepy-k7m2q9xd.log</string>"), "{plist}");
        // 迴圈：自己的帳號、crontab。/ A loop: its own account and crontab.
        let s = vec![account("pi", false, vec![item("found", "loop", "/home/pi/.ssh/telepy-natlee-loop.sh"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
        let p = plan(&s, &names).unwrap();
        assert_eq!((p.method, p.account.as_str()), (Method::Loop, "pi"));
        let args = ssh_args(&p, &names, "a", true);
        let (path, runner) = service_file(&p, &names, &args);
        assert_eq!(path, "/home/pi/.ssh/telepy-k7m2q9xd.sh");
        assert!(runner.contains("'/usr/bin/ssh' '-NT'") && runner.contains(">> '/home/pi/.ssh/telepy-k7m2q9xd.log' 2>&1"), "{runner}");
        let script = install_script(&p, &names, &args, "", None);
        assert!(script.contains("@reboot sh %s") && !script.contains("chown"), "{script}");
    }

    #[test]
    fn the_join_websocket_carrier_moves_to_the_new_name() {
        let names = Names::new("k7m2q9xd");
        let line = "9 ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-ws-12.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h";
        let s = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-tunnel-12.service"), item("found", "process", line), item("found", "owner", "9 pi /home/pi")])];
        let p = plan(&s, &names).unwrap();
        let args = ssh_args(&p, &names, "a", true);
        assert!(args.contains(&"ProxyCommand=/home/pi/.ssh/telepy-k7m2q9xd-ws.sh".to_string()), "{args:?}");
        let script = install_script(&p, &names, &args, "", None);
        assert!(script.contains("sed 's#/home/pi/.ssh/telepy-ws-12.py#/home/pi/.ssh/telepy-k7m2q9xd-ws.py#g'"), "{script}");
        assert!(undo_script(&p, &names).contains("telepy-k7m2q9xd-ws.py"));
    }

    #[test]
    fn other_servers_and_a_shared_key_are_read_from_the_survey() {
        let s = vec![
            account(
                "root",
                true,
                vec![
                    item("kept", "other-server", "/etc/systemd/system/telepy-tunnel.service (port 57575)"),
                    item("kept", "other-server", "812 /usr/bin/ssh -N -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 57575 -R *:0:localhost:22 telepy@hdre (port 57575)"),
                    item("note", "key-shared", "/home/pi/.ssh/telepy_tunnel_ed25519"),
                ],
            ),
            account("pi", false, vec![item("kept", "other-server", "/etc/systemd/system/telepy-tunnel.service (port 57575)"), item("kept", "other-server", "/home/pi/old.sh")]),
        ];
        let o = others(&s);
        assert_eq!(o.len(), 3, "the unit both accounts saw is listed once: {o:?}");
        assert_eq!((o[0].name.as_str(), o[0].port, o[0].process), ("telepy-tunnel.service", Some(57575), false));
        assert!(o[1].process && o[1].name.starts_with("/usr/bin/ssh -N") && o[1].port == Some(57575), "{o:?}");
        assert_eq!((o[2].name.as_str(), o[2].port), ("old.sh", None));
        assert_eq!(shared_key(&s).as_deref(), Some("/home/pi/.ssh/telepy_tunnel_ed25519"));
    }

    #[test]
    fn launchd_plists_and_openwrt_init_scripts_are_read() {
        let names = Names::new("k7m2q9xd");
        let s = vec![account(
            "root",
            true,
            vec![item("found", "initd", "/etc/init.d/telepy-natlee"), item("found", "rc.local", "ssh -N -p 56767 -R *:0:localhost:22 telepy@h &")],
        )];
        let p = parts(&s, &names);
        assert_eq!(p.iter().map(|p| (p.kind, p.name.as_str())).collect::<Vec<_>>(), vec![("service", "telepy-natlee"), ("cron", "ssh -N -p 56767 -R *:0:localhost:22 telepy@h &")]);
        assert_eq!(older_services(&p), vec!["telepy-natlee".to_string()]);
        // 沒有正在跑的 ssh 可以照抄：init 腳本本身現在換得了，但要有程序。/ The init script is replaceable now, but it needs the running ssh.
        assert_eq!(plan(&s, &names), Err(Blocker::NoProcess), "{:?}", plan(&s, &names));
        let ours = vec![account("root", true, vec![item("found", "initd", "/etc/init.d/telepy-k7m2q9xd")])];
        assert_eq!(plan(&ours, &names), Err(Blocker::NothingToRename));
    }

    #[test]
    fn blockers_say_why() {
        let names = Names::new("k7m2q9xd");
        assert_eq!(plan(&[], &names), Err(Blocker::NotSurveyed));
        let mut win = account("u", false, vec![]);
        win.platform = Some(Platform::Windows);
        assert_eq!(plan(&[win], &names), Err(Blocker::Windows));
        // 已經是新名稱。/ Already private.
        let ours = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service")])];
        assert_eq!(plan(&ours, &names), Err(Blocker::NothingToRename));
        // 系統 unit，沒有 root。/ A system unit without root.
        let s = vec![account("pi", false, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
        assert_eq!(plan(&s, &names), Err(Blocker::NeedsRoot));
        // sudo -n 可以：用那個帳號加 sudo。/ sudo -n works: that account with sudo.
        let s = vec![account("pi", true, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
        let p = plan(&s, &names).unwrap();
        assert_eq!((p.account.as_str(), p.sudo), ("pi", true));
        assert!(install_script(&p, &names, &[], "", None).starts_with("# telepy-install-tunnel") && install_script(&p, &names, &[], "", None).contains("S='sudo -n '"));
        // 沒找到程序 / 讀不懂 / 不知道擁有者 / 怪路徑。/ No process, unreadable, unknown owner, odd path.
        let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/telepy-tunnel.service")])];
        assert_eq!(plan(&s, &names), Err(Blocker::NoProcess));
        let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", "5 autossh -M 0 telepy@h")])];
        assert_eq!(plan(&s, &names), Err(Blocker::Unparsed));
        let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", HDRE)])];
        assert_eq!(plan(&s, &names), Err(Blocker::UnknownOwner));
        let odd = HDRE.replace("/home/pi/.ssh/id_ed25519", "id_ed25519");
        let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", &odd), item("found", "owner", "4242 pi /home/pi")])];
        assert_eq!(plan(&s, &names), Err(Blocker::OddCommand), "a relative key path cannot be resolved");
        // 帶不過去的設定（寫不進服務檔的字元）：不換，也不默默丟掉。/ A setting that cannot be written into the service
        // file: no replacement, and never silently dropped.
        let odd = HDRE.replace("-o ServerAliveInterval=30", "-o SetEnv=A=$(id)");
        let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", &odd), item("found", "owner", "4242 pi /home/pi")])];
        assert_eq!(plan(&s, &names), Err(Blocker::OddCommand));
    }
}

#[cfg(test)]
mod procd_tests {
    use super::*;

    fn item(kind: &str, what: &str, detail: &str) -> Item {
        Item { kind: kind.into(), what: what.into(), detail: detail.into() }
    }

    /// GL-AR750S 在正式環境的盤點（一鍵加入裝的 procd 服務、OpenSSH client、root）。/ The GL-AR750S's real survey.
    fn router() -> Vec<AccountResult> {
        vec![AccountResult {
            account: "root".into(),
            platform: Some(Platform::Posix),
            os: Some("Linux".into()),
            error: None,
            items: vec![
                item("platform", "Linux", "root root=1"),
                item("found", "process", "12574 /usr/bin/ssh -NT -o ExitOnForwardFailure=yes -o ServerAliveInterval=0 -o ServerAliveCountMax=3 -o TCPKeepAlive=yes -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info"),
                item("found", "owner", "12574 root /root"),
                item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
                item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
                item("found", "known_hosts", "/root/.ssh/telepy-47xzwr2e.known_hosts"),
            ],
        }]
    }

    /// 新的 ssh = 舊指令裡這台機器自己的設定 + Telepy 自己管的部分（路線、金鑰、鎖定、轉發）；預設只補沒寫的。
    /// The new ssh = the machine's own settings from the old command + what Telepy owns; defaults only fill gaps.
    #[test]
    fn the_new_ssh_keeps_the_machines_own_settings() {
        let names = Names::new("q7h3m2ka");
        let with = |cmd: &str| {
            let mut r = router();
            r[0].items[1] = item("found", "process", cmd);
            ssh_args(&plan(&r, &names).unwrap(), &names, "telepy-telepy.natlee.info-56767", true)
        };
        let has = |a: &[String], w: &str| a.iter().any(|x| x == w);
        let count = |a: &[String], p: &str| a.iter().filter(|x| x.starts_with(p)).count();
        // 什麼都沒寫：Telepy 的預設，各一次。/ Nothing set: Telepy's defaults, once each.
        let a = with("12574 /usr/bin/ssh -NT -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
        assert!(has(&a, "ServerAliveInterval=30") && has(&a, "ServerAliveCountMax=3") && count(&a, "ServerAlive") == 2, "{a:?}");
        // 舊機器要的演算法、位址家族、自己的 keepalive：照舊；不安全的鎖定方式：換成 Telepy 的。
        // An old peer's algorithms, the address family, its own keepalive: kept; loose pinning: replaced by Telepy's.
        let a = with("12574 /usr/bin/ssh -NT -4 -o ServerAliveInterval=15 -o HostKeyAlgorithms=+ssh-rsa -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
        assert!(has(&a, "ServerAliveInterval=15") && !has(&a, "ServerAliveInterval=30") && has(&a, "ServerAliveCountMax=3"), "{a:?}");
        assert!(has(&a, "-4") && has(&a, "HostKeyAlgorithms=+ssh-rsa"), "{a:?}");
        assert!(has(&a, "StrictHostKeyChecking=yes") && !has(&a, "StrictHostKeyChecking=no") && has(&a, "UserKnownHostsFile=/root/.ssh/telepy-q7h3m2ka.known_hosts") && !a.iter().any(|x| x.contains("/dev/null")), "{a:?}");
        // 跳板機：改名照舊（路線不變），換連線方式換成新路線。/ A jump host: kept by a rename, replaced by a switch.
        let mut r = router();
        r[0].items[1] = item("found", "process", "12574 /usr/bin/ssh -NT -J admin@bastion.lan:2222 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
        let mut p = plan(&r, &names).unwrap();
        let a = ssh_args(&p, &names, "x", true);
        assert!(a.windows(2).any(|w| w[0] == "-J" && w[1] == "admin@bastion.lan:2222"), "{a:?}");
        p.route = Some(Route { dest: "telepy@telepy-ssh.natlee.info".into(), port: 56767, carrier: None });
        assert!(!ssh_args(&p, &names, "x", true).contains(&"-J".to_string()));
        assert_eq!(parse_ssh("1 ssh -o ProxyJump=j@b -o Compression -R 0:localhost:22 telepy@h").map(|s| (s.proxy_jump, s.keep)), Some((Some("j@b".into()), vec![])));
    }

    /// 換連線方式：新代號看現在的 procd 服務是「舊的」，計畫出 procd 方法；init 腳本、安裝與復原腳本都照 OpenWrt 的做法。
    /// A switch plans a procd service from the router's current one; the init script and the install / undo scripts follow OpenWrt.
    #[test]
    fn an_openwrt_router_gets_a_procd_service() {
        let names = Names::new("q7h3m2ka");
        let mut p = plan(&router(), &names).unwrap();
        assert_eq!((p.method, p.account.as_str(), p.sudo, p.run_user.as_str()), (Method::Procd, "root", false, "root"));
        assert_eq!(p.old, vec!["telepy-47xzwr2e".to_string()]);
        p.route = Some(Route { dest: "telepy@telepy-ssh.natlee.info".into(), port: 56767, carrier: Some(RouteCarrier { args: "--tcp telepy-ssh.natlee.info:56767 wss://telepy.natlee.info/ws/gateway/".into(), carrier_url: "https://telepy.natlee.info/api/join/carrier".into(), program: "#!/usr/bin/env python3\n".into(), user_agent: Some("Acme%2F1%20%28x%29".into()) }) });
        let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
        assert!(args.contains(&"telepy@telepy-ssh.natlee.info".to_string()) && args.contains(&"ProxyCommand=/root/.ssh/telepy-q7h3m2ka-ws.sh".to_string()), "{args:?}");
        // 這台在相容模式（ppoll 壞掉，30 秒會讓 ssh 在交換金鑰時逾時）：新服務照舊，不能換回 30。
        // This router runs in compat mode (broken ppoll: 30 s times ssh out during the key exchange); the new service keeps it.
        let compat = |a: &[String]| a.contains(&"ServerAliveInterval=0".to_string()) && a.contains(&"TCPKeepAlive=yes".to_string()) && a.iter().filter(|x| x.starts_with("ServerAlive")).count() == 2;
        assert!(compat(&args), "{args:?}");
        let (path, init) = service_file(&p, &names, &args);
        assert_eq!(path, "/etc/init.d/telepy-q7h3m2ka");
        assert!(init.starts_with("#!/bin/sh /etc/rc.common\n") && init.contains("USE_PROCD=1\nSTART=99") && init.contains("procd_set_param respawn 3600 10 0") && init.contains("procd_set_param env HOME='/root'") && !init.contains("procd_set_param user"), "{init}");
        assert!(init.contains("procd_set_param command '/usr/bin/ssh' '-NT'") && init.contains("'-R' '0:127.0.0.1:22' 'telepy@telepy-ssh.natlee.info'"), "{init}");
        // 載體：先下載這台機器的預編 telepy-carrier（核對 sha256），沒有再 python3；兩者都沒有（路由器常見）就裝沒有載體的
        // 版本、回報 no_carrier。/ The prebuilt carrier first (sha256 checked), python3 second; neither = the carrier-less
        // service, reported as no_carrier.
        let mut q = p.clone();
        q.route.as_mut().unwrap().carrier = None;
        let plain = ssh_args(&q, &names, "telepy-telepy.natlee.info-56767", true);
        assert!(!plain.iter().any(|a| a.contains("ProxyCommand")), "{plain:?}");
        assert!(compat(&plain), "{plain:?}");
        // 改名也一樣。/ A rename too.
        let mut r = plan(&router(), &names).unwrap();
        r.route = None;
        assert!(compat(&ssh_args(&r, &names, "telepy-telepy.natlee.info-56767", true)));
        let script = install_script(&p, &names, &args, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", Some(&plain));
        assert!(script.contains("WS_URL='https://telepy.natlee.info/api/join/carrier'") && script.contains("fetch \"$WS_URL/$WS_TARGET/sha256?soft=1\"") && script.contains("Linux/armv7l|Linux/armv7|Linux/armv8l) WS_TARGET=armv7-unknown-linux-musleabihf ;;"), "{script}");
        assert!(script.contains("$S mv -f \"$WS_TMP/bin\" '/root/.ssh/telepy-q7h3m2ka-ws.bin'") && script.contains("elif PY=$(command -v python3 2>/dev/null); then") && script.contains("put '/root/.ssh/telepy-q7h3m2ka-ws.py'"), "{script}");
        assert!(script.contains("if [ -n \"$WS_CMD\" ]; then") && script.contains("out note no_carrier") && script.contains("put '/etc/init.d/telepy-q7h3m2ka'"), "{script}");
        assert!(!script.contains("out failed carrier"), "with a plain version there is nothing to fail: {script}");
        // 網站設定的 User-Agent 進包裝腳本（環境變數：舊的載體忽略它，不會壞）。/ The site's User-Agent goes into the
        // wrapper as a variable (an older carrier ignores it rather than failing).
        assert!(script.contains("%sexec %s %s\\n' 'Telepy reverse tunnel q7h3m2ka' 'export TELEPY_USER_AGENT=Acme%2F1%20%28x%29\n' \"$WS_CMD\""), "{script}");
        assert!(script.contains("'/etc/init.d/telepy-q7h3m2ka' enable") && script.contains("running >/dev/null 2>&1; then $S '/etc/init.d/telepy-q7h3m2ka' restart; else $S '/etc/init.d/telepy-q7h3m2ka' start; fi"), "{script}");
        assert!(script.contains("put '/root/.ssh/telepy-q7h3m2ka.known_hosts'"), "{script}");
        let undo = undo_script(&p, &names);
        assert!(undo.contains("'/etc/init.d/telepy-q7h3m2ka' stop") && undo.contains("disable") && undo.contains("rm -f '/etc/init.d/telepy-q7h3m2ka'"), "{undo}");
        // 沒給純版本：沒有載體就停。/ Without a plain version it stops.
        let strict = install_script(&p, &names, &args, "", None);
        assert!(strict.contains("out failed carrier"), "{strict}");
        assert!(undo.contains("telepy-q7h3m2ka-ws.bin"), "the undo removes the binary too: {undo}");
        // 盤點的呈現：init 腳本是一個服務。/ In the view the init script is a service.
        assert!(parts(&router(), &names).iter().any(|x| x.kind == "service" && x.name == "telepy-47xzwr2e" && !x.private));
    }

    fn builtin_router() -> Vec<AccountResult> {
        vec![AccountResult {
            account: "root".into(),
            platform: Some(Platform::Posix),
            os: Some("Linux".into()),
            error: None,
            items: vec![
                item("platform", "Linux", "root root=1"),
                item("found", "process", "2210 /root/.ssh/telepy-47xzwr2e-ws.bin tunnel --identity /root/.ssh/telepy_tunnel_ed25519 --known-hosts /root/.ssh/telepy-47xzwr2e.known_hosts --user telepy --server telepy-ssh.natlee.info:56767 --no-proxy --forward 0:192.168.1.1:22 --keepalive 30"),
                item("found", "owner", "2210 root /root"),
                item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
                item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
            ],
        }]
    }

    /// 內建 client 的指令列：跟 ssh 一樣讀出金鑰、gateway、目標；`--probe` 與沒有金鑰的不算。
    /// The built-in client's command line is read like ssh's; a probe or a line without a key is not a tunnel.
    #[test]
    fn built_in_client_lines_are_read_like_ssh() {
        let s = parse_ssh("2210 /root/.ssh/telepy-ab-ws.bin tunnel --identity /root/.ssh/k --known-hosts=/root/.ssh/kh --server h.example:56767 --ws wss://w.example/ws/gateway/ --forward 0:192.168.1.1:2222").unwrap();
        assert_eq!((s.program.as_str(), s.key.as_deref(), s.port, s.target.as_str(), s.dest.as_str()), ("/root/.ssh/telepy-ab-ws.bin", Some("/root/.ssh/k"), Some(56767), "192.168.1.1:2222", "telepy@h.example"));
        let b = s.builtin.unwrap();
        assert_eq!((b.server.as_deref(), b.ws.as_deref(), b.known_hosts.as_deref()), (Some("h.example:56767"), Some("wss://w.example/ws/gateway/"), Some("/root/.ssh/kh")));
        // 只走網頁 port：主機從網址來、沒有 port；目標省略時是 127.0.0.1:22；`--host-key` 的兩個字不會被當成別的。
        let w = parse_ssh("7 /x/telepy-carrier tunnel --host-key ssh-ed25519 AAAA --identity /k --ws wss://w.example:8443/ws/gateway/ --user tp").unwrap();
        assert_eq!((w.dest.as_str(), w.port, w.target.as_str(), w.key.as_deref()), ("tp@w.example", None, "127.0.0.1:22", Some("/k")));
        assert_eq!(parse_ssh("7 /x/telepy-carrier tunnel --probe --server h:1"), None);
        let u = parse_ssh("7 /x/telepy-carrier tunnel --identity /k --server h:1 --user-agent Acme%2F1 --forward 0:127.0.0.1:22").unwrap();
        assert_eq!(u.builtin.unwrap().user_agent.as_deref(), Some("Acme%2F1"));
        assert_eq!(parse_ssh("7 /x/telepy-carrier tunnel --server h:1 --forward 0:127.0.0.1:22"), None, "no key");
        assert_eq!(parse_ssh("7 /x/telepy-carrier --tcp h:1 wss://h/ws/gateway/"), None, "the ProxyCommand mode is no tunnel");
    }

    /// 內建 client 的服務可以改名 / 換連線方式：新服務跑新名稱的 binary（從現在跑的那個複製過去），同一把金鑰與目標，
    /// 換成自動時 `--server` 與 `--ws` 都給。/ A built-in client's service can be renamed / switched: the new service runs
    /// the binary under the new name (copied from the running one), same key and target; automatic gives both ways.
    #[test]
    fn a_built_in_client_service_is_renamed_and_switched() {
        let names = Names::new("q7h3m2ka");
        let p = plan(&builtin_router(), &names).unwrap();
        assert_eq!((p.method, p.account.as_str(), p.old.clone()), (Method::Procd, "root", vec!["telepy-47xzwr2e".to_string()]));
        let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
        assert_eq!(
            args.join(" "),
            "tunnel --identity /root/.ssh/telepy_tunnel_ed25519 --known-hosts /root/.ssh/telepy-q7h3m2ka.known_hosts --user telepy --server telepy-ssh.natlee.info:56767 --no-proxy --forward 0:192.168.1.1:22 --keepalive 30"
        );
        let (path, init) = service_file(&p, &names, &args);
        assert_eq!(path, "/etc/init.d/telepy-q7h3m2ka");
        assert!(init.contains("procd_set_param command '/root/.ssh/telepy-q7h3m2ka-ws.bin' 'tunnel' '--identity'"), "{init}");
        let script = install_script(&p, &names, &args, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", None);
        assert!(script.contains("$S cp -f '/root/.ssh/telepy-47xzwr2e-ws.bin' '/root/.ssh/telepy-q7h3m2ka-ws.bin'.telepy-new"), "{script}");
        assert!(!script.contains("WS_URL=") && !script.contains("out failed carrier 'no prebuilt"), "nothing to download: {script}");
        assert!(undo_script(&p, &names).contains("telepy-q7h3m2ka-ws.bin"), "the undo removes the copy");
        // 換成自動 / 只走網頁 port / 只走 SSH 的 port。/ Switching to automatic, the web port only, the SSH port only.
        let carrier = |args: &str| Some(RouteCarrier { args: args.into(), carrier_url: "https://t/api/join/carrier".into(), program: String::new(), user_agent: None });
        let mut q = p.clone();
        q.route = Some(Route { dest: "telepy@ssh.example".into(), port: 2222, carrier: carrier("--tcp ssh.example:2222 wss://t.example/ws/gateway/") });
        let a = ssh_args(&q, &names, "x", true).join(" ");
        assert!(a.contains("--ws wss://t.example/ws/gateway/") && a.contains("--server ssh.example:2222"), "{a}");
        q.route.as_mut().unwrap().carrier = carrier("wss://t.example/ws/gateway/");
        let a = ssh_args(&q, &names, "x", true).join(" ");
        assert!(a.contains("--ws wss://t.example/ws/gateway/") && !a.contains("--server"), "{a}");
        q.route.as_mut().unwrap().carrier = None;
        let a = ssh_args(&q, &names, "x", true).join(" ");
        assert!(a.contains("--server ssh.example:2222") && !a.contains("--ws"), "{a}");
        // 舊指令帶的 --user-agent 照舊（跑著的 binary 認得它）。/ A --user-agent on the old line is kept.
        q.spec.builtin.as_mut().unwrap().user_agent = Some("Acme%2F1".into());
        let a = ssh_args(&q, &names, "x", true).join(" ");
        assert!(a.contains("--no-proxy --user-agent Acme%2F1 --forward"), "{a}");
        q.spec.builtin.as_mut().unwrap().user_agent = None;
        let auto_script = install_script(&q, &names, &args, "", Some(&args));
        assert!(!auto_script.contains("no_carrier"), "the built-in client always has its carrier: {auto_script}");
        // 盤點：它是這條隧道正在跑的程序，init 腳本是服務。/ In the view: the running process and the init script.
        let parts = parts(&builtin_router(), &Names::new("47xzwr2e"));
        assert!(parts.iter().any(|x| x.kind == "process" && x.private) && parts.iter().any(|x| x.kind == "service" && x.private));
        assert_eq!(plan(&builtin_router(), &Names::new("47xzwr2e")).unwrap_err(), Blocker::NothingToRename);
    }
}
