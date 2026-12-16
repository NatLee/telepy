//! 刪隧道時把裝置上「跑這條隧道的服務」一起移除（使用者選了才做；裝置要在線）。
//!
//! 我們不知道當初用哪種方式裝的，所以每種都試：一行指令安裝（systemd system / --user、launchd、背景迴圈 +
//! crontab）、autossh systemd 範本、Docker（docker run / compose）、手動跑的 ssh / autossh 腳本、Windows 的
//! PowerShell 迴圈 / 排程工作 / 服務 / Run 機碼 / 啟動資料夾。只碰「這條隧道的」東西：比對它的 reverse port
//! （`-R <port>:localhost:…`、`SSH_TUNNEL_PORT=<port>`）、隧道 id / 名稱或它的金鑰，其他一概不動。
//!
//! 兩段式（停掉隧道也會切斷我們跑指令的 SSH session）：
//! 1. 對每個登入帳號（root 優先）跑 `templates/remove_tunnel.sh`（Windows：`remove_tunnel.ps1`）：找出並刪掉
//!    檔案（unit、plist、crontab 行、迴圈腳本、金鑰、解除安裝腳本、known_hosts…），把「停止」寫進一次性的停止腳本。
//! 2. 金鑰清理做完後才在背景啟動每個停止腳本（systemd-run / setsid / start-stop-daemon / nohup / 背景子 shell；Windows 用 WMI 建立行程，
//!    不受 session 結束影響），它停掉服務 / 容器 / 程序、最後刪 log 和自己。
//!
//! 驗證：等隧道的 forward **自己**消失（裝置真的停了），再觀察一下會不會又連回來（還有東西在重啟它）。
//!
//! Removing a deleted tunnel's service from the device: every install method is tried, only things that
//! belong to this tunnel are touched, files go in phase 1, stopping is a detached one-shot script started
//! last, and the gateway confirms it (the forward drops by itself and does not come back).

use crate::util::TimeMath;
use std::time::Duration;

use base64::Engine;
use serde::Serialize;

use crate::db::tunnels::Tunnel;
use crate::scripts::safe_substitute;
use crate::ssh::device::{self, DeviceConn};
use crate::ssh::exec;
use crate::state::AppState;

const POSIX: &str = include_str!("../templates/remove_tunnel.sh");
const WINDOWS: &str = include_str!("../templates/remove_tunnel.ps1");

const DETECT_TIMEOUT: Duration = Duration::from_secs(15);
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(90);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_OUTPUT: usize = 256 * 1024;
/// 停止腳本啟動後，等裝置自己斷線最多這麼久。/ How long to wait for the device to drop the tunnel.
const DROP_WAIT: Duration = Duration::from_secs(25);
/// 斷線後再看這麼久會不會又連回來（join 的 unit 10 秒、launchd 10 秒後重啟）。
/// After the drop, watch this long for a comeback (join units and launchd restart after 10 s).
const COMEBACK_WATCH: Duration = Duration::from_secs(13);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Posix,
    Windows,
}

/// 腳本做什麼：刪隧道（移除）、盤點（只回報，什麼都不改）、改名（移除舊名稱的，留下金鑰與用安裝代號取名的新服務）。
/// What the script does: delete (remove), survey (report only, nothing changes), relabel (remove the older names, keep
/// the key and the new service named after the install id).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Delete,
    Survey,
    Relabel,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Delete => "delete",
            Mode::Survey => "survey",
            Mode::Relabel => "relabel",
        }
    }
}

/// 腳本回報的一行：`TELEPY|<kind>|<what>|<detail>`。
/// kind：platform / found / removed / scheduled / needs_root / kept / note / failed / stopscript / launched / done。
/// `step` 行（腳本正在看哪一部分）不在這裡，逾時的時候用 [`last_step`] 說它停在哪。
/// `step` lines (which part the script is looking at) are left out; on a timeout [`last_step`] says where it stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Item {
    pub kind: String,
    pub what: String,
    pub detail: String,
}

pub fn parse_items(stdout: &str) -> Vec<Item> {
    stdout
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').strip_prefix("TELEPY|"))
        .map(|rest| {
            let mut it = rest.splitn(3, '|');
            let kind = it.next().unwrap_or("").to_string();
            let what = it.next().unwrap_or("").to_string();
            let detail = it.next().unwrap_or("").to_string();
            Item { kind, what, detail }
        })
        .filter(|i| !i.kind.is_empty() && i.kind != "step")
        .collect()
}

/// 腳本最後回報在看的部分（`TELEPY|step|<part>|`）。/ The part the script last said it was looking at.
pub fn last_step(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').strip_prefix("TELEPY|step|"))
        .next_back()
        .map(|rest| rest.split('|').next().unwrap_or("").to_string())
        .filter(|s| !s.is_empty())
}

/// 逾時的說明：多久、停在哪一部分（裝置上卡住的通常是那部分問的外部程式：docker、sudo、crontab…）。
/// The timeout message: how long, and the part it stopped in (what hangs is usually an outside program that part asks).
pub fn timeout_message(secs: u64, step: Option<&str>) -> String {
    match step {
        Some(step) => format!("timed out after {secs} s while looking at {step} on the device"),
        None => format!("timed out after {secs} s"),
    }
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct AccountResult {
    pub account: String,
    pub platform: Option<Platform>,
    /// `uname -s` / `Windows`。
    pub os: Option<String>,
    pub items: Vec<Item>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Removal {
    pub accounts: Vec<AccountResult>,
    /// 至少找到一種安裝方式或一個在跑的程序。/ At least one install method or running process was found.
    pub found: bool,
    /// 啟動了停止腳本。/ A stop script was started.
    pub launched: bool,
    /// 裝置自己斷線了（服務真的停了）。/ The device dropped the tunnel by itself.
    pub stopped: bool,
    /// 停了之後又連回來（還有東西在重啟它）。/ It came back afterwards (something restarts it).
    pub came_back: bool,
    /// 改名：舊的連線斷了，forward 留在新的服務上。/ Relabel: the old connection dropped and the forward stayed on the new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handed_over: Option<bool>,
    /// 拿掉多出來的那份：這條隧道自己的連線一直在，forward 也沒換人。/ Removing an extra copy: the tunnel's own
    /// connection stayed up and kept the forward.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept: Option<bool>,
}

/// 第一段做完、還沒停的狀態：留著每個帳號的連線（等一下金鑰可能被移掉，新連線就登不進去了）。
/// Phase 1 done; keeps each account's connection, since the key cleanup may remove the service key next.
pub struct Prepared {
    accounts: Vec<AccountResult>,
    pending: Vec<(usize, DeviceConn, Platform, String)>,
}

impl Prepared {
    /// 第一段的結果：找到幾樣（`found`）、幾個帳號失敗、總共幾個帳號。/ Phase 1 in numbers: items found, failed accounts, accounts.
    pub fn summary(&self) -> (usize, usize, usize) {
        let found = self.accounts.iter().map(|a| a.items.iter().filter(|i| i.kind == "found").count()).sum();
        let errors = self.accounts.iter().filter(|a| a.error.is_some()).count();
        (found, errors, self.accounts.len())
    }
}

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// 隧道金鑰的 base64 部分（比對裝置上的 `telepy_tunnel_*.pub`）。/ The base64 part of the tunnel key.
fn key_body(key: &str) -> String {
    key.split_whitespace().nth(1).unwrap_or("").to_string()
}

/// 這條隧道在腳本裡的身分：安裝代號（還沒有 = 空）、裝置連的 gateway port（空 = 不比對伺服器）。
/// The tunnel's install id (empty when none yet) and the gateway port devices dial (empty = no server check).
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub install_id: Option<String>,
    pub gateway_port: String,
    /// 這台 gateway 的主機金鑰（只有 base64 那段）：伺服器的身分，兩台 Telepy 用同一個 port 時靠它分。空 = 只比 port。
    /// This gateway's host keys (the base64 part only): the server's identity, which tells two Telepy servers on one
    /// port apart. Empty = the port alone decides.
    pub gateway_keys: Vec<String>,
    /// 換連線方式換掉的舊安裝代號：它留下的紀錄、uninstall 腳本、known_hosts、小程式一起拿掉（服務本身照金鑰認）。
    /// The install id a switch replaced: its record, uninstall script, known_hosts and carrier go too (the service itself is matched by key).
    pub old_install: Option<String>,
}

impl Context {
    pub async fn load(state: &AppState, tunnel: &Tunnel) -> Self {
        let install_id = crate::db::device_install::get(&state.db, tunnel.id).await.ok().flatten().map(|r| r.install_id);
        let gateway_port = state.config.reverse_server_ssh_port.trim().to_string();
        let gateway_keys = state.gateway.host_public_keys().iter().filter_map(|k| k.split_whitespace().nth(1)).filter(|b| is_key_blob(b)).map(str::to_string).collect();
        Self { install_id, gateway_port: if gateway_port.bytes().all(|b| b.is_ascii_digit()) { gateway_port } else { String::new() }, gateway_keys, old_install: None }
    }
}

/// 公鑰的 base64 那段（會放進腳本，只收這些字元）。/ The base64 part of a public key: it goes into a script.
fn is_key_blob(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
}

/// 把範本填好。/ Fill in the template for a platform.
pub fn render(platform: Platform, tunnel: &Tunnel, mode: Mode, ctx: &Context) -> String {
    let mut m = std::collections::HashMap::new();
    m.insert("t_id", tunnel.id.to_string());
    m.insert("t_port", tunnel.reverse_port.to_string());
    match platform {
        Platform::Posix => {
            m.insert("t_name", sh_quote(&tunnel.host_friendly_name));
            m.insert("t_key", sh_quote(&key_body(&tunnel.key)));
            m.insert("t_mode", mode.as_str().to_string());
            let id = ctx.install_id.as_deref().filter(|i| crate::device_install::names::is_id(i)).unwrap_or("");
            m.insert("t_install", id.to_string());
            m.insert("t_gw_port", ctx.gateway_port.clone());
            m.insert("t_gw_keys", sh_quote(&ctx.gateway_keys.iter().filter(|b| is_key_blob(b)).map(String::as_str).collect::<Vec<_>>().join(" ")));
            m.insert("t_old_install", ctx.old_install.clone().unwrap_or_default());
            safe_substitute(POSIX, &m)
        }
        Platform::Windows => {
            m.insert("t_key", ps_quote(&key_body(&tunnel.key)));
            safe_substitute(WINDOWS, &m)
        }
    }
}

/// `powershell -EncodedCommand`：UTF-16LE + base64，不必處理 cmd / PowerShell 的引號。
/// PowerShell's -EncodedCommand (UTF-16LE base64): no quoting through cmd.exe or PowerShell.
pub fn powershell_command(script: &str) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    format!(
        "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}",
        base64::engine::general_purpose::STANDARD.encode(utf16)
    )
}

/// 在背景啟動停止腳本，脫離這個 SSH session（session 會跟著隧道一起斷）。
/// Start the stop script detached from this SSH session (the session dies with the tunnel).
pub fn launch_command(platform: Platform, path: &str) -> String {
    match platform {
        Platform::Posix => {
            let p = sh_quote(path);
            format!(
                "P={p}; if [ \"$(id -u)\" = 0 ] && command -v systemd-run >/dev/null 2>&1 && systemd-run --quiet --collect --no-block sh \"$P\" >/dev/null 2>&1; then echo 'TELEPY|launched|systemd-run|'; \
                 elif command -v setsid >/dev/null 2>&1; then setsid sh \"$P\" </dev/null >/dev/null 2>&1 & echo 'TELEPY|launched|setsid|'; \
                 elif command -v start-stop-daemon >/dev/null 2>&1 && start-stop-daemon -b -S -x /bin/sh -- \"$P\" >/dev/null 2>&1; then echo 'TELEPY|launched|start-stop-daemon|'; \
                 elif command -v nohup >/dev/null 2>&1; then nohup sh \"$P\" </dev/null >/dev/null 2>&1 & echo 'TELEPY|launched|nohup|'; \
                 else ( sh \"$P\" </dev/null >/dev/null 2>&1 & ); echo 'TELEPY|launched|subshell|'; fi"
            )
        }
        Platform::Windows => {
            let inner = format!("powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{path}\"");
            powershell_command(&format!(
                "$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{ CommandLine = {} }}; \
                 if ($r.ReturnValue -eq 0) {{ 'TELEPY|launched|wmi|' + $r.ProcessId }} else {{ 'TELEPY|failed|launch|' + $r.ReturnValue }}",
                ps_quote(&inner)
            ))
        }
    }
}

/// root 帳號先跑（系統層的 unit / plist / 服務只有它清得掉）。/ Root first: only it can clean system-level parts.
pub fn order_accounts(accounts: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in accounts.iter().filter(|a| a.as_str() == "root").chain(accounts.iter().filter(|a| a.as_str() != "root")) {
        if !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

async fn detect(conn: &DeviceConn) -> Option<(Platform, String)> {
    if let Ok(r) = exec::run(&conn.device, "uname -s", DETECT_TIMEOUT, 4096).await {
        let os = r.stdout.text.trim().to_string();
        if r.exit_code == Some(0) && !os.is_empty() && !os.contains(' ') {
            return Some((Platform::Posix, os));
        }
    }
    let r = exec::run(&conn.device, &powershell_command("Write-Output 'telepy-windows'"), DETECT_TIMEOUT, 4096).await.ok()?;
    r.stdout.text.contains("telepy-windows").then(|| (Platform::Windows, "Windows".to_string()))
}

/// 第一段：每個帳號找出並刪掉檔案、寫好停止腳本。/ Phase 1 on every account.
pub async fn prepare(state: &AppState, tunnel: &Tunnel, accounts: &[String]) -> Prepared {
    let ctx = Context::load(state, tunnel).await;
    prepare_with(state, tunnel, accounts, Mode::Delete, &ctx).await
}

/// 盤點：每個帳號跑一次「只回報」的腳本（Windows 還沒有，只回平台）。/ Survey every account (report only; not on Windows yet).
pub async fn survey(state: &AppState, tunnel: &Tunnel, accounts: &[String]) -> Vec<AccountResult> {
    let ctx = Context::load(state, tunnel).await;
    prepare_with(state, tunnel, accounts, Mode::Survey, &ctx).await.accounts
}

pub async fn prepare_with(state: &AppState, tunnel: &Tunnel, accounts: &[String], mode: Mode, ctx: &Context) -> Prepared {
    let mut prepared = Prepared { accounts: Vec::new(), pending: Vec::new() };
    for account in order_accounts(accounts) {
        let mut result = AccountResult { account: account.clone(), platform: None, os: None, items: Vec::new(), error: None };
        let conn = match device::connect(state, &account, tunnel.reverse_port).await {
            Ok(c) => c,
            Err(e) => {
                result.error = Some(format!("cannot log in: {e:#}"));
                prepared.accounts.push(result);
                continue;
            }
        };
        let Some((platform, os)) = detect(&conn).await else {
            result.error = Some("unsupported shell (neither POSIX sh nor PowerShell answered)".to_string());
            prepared.accounts.push(result);
            continue;
        };
        result.platform = Some(platform);
        result.os = Some(os);
        if platform == Platform::Windows && mode != Mode::Delete {
            // Windows 的腳本只會移除：盤點 / 改名不跑它。/ The Windows script only removes: no survey or relabel there.
            result.items.push(Item { kind: "note".into(), what: "windows".into(), detail: "listing what runs the tunnel is not available on Windows yet".into() });
            prepared.accounts.push(result);
            continue;
        }
        let script = render(platform, tunnel, mode, ctx);
        // POSIX：長腳本分段送（dropbear 不收超過 9000 字的指令）。/ POSIX: long scripts go in pieces (dropbear's limit).
        let ran = match platform {
            Platform::Posix => exec::run_script(&conn.device, &script, SCRIPT_TIMEOUT, MAX_OUTPUT).await,
            Platform::Windows => exec::run(&conn.device, &powershell_command(&script), SCRIPT_TIMEOUT, MAX_OUTPUT).await,
        };
        match ran {
            Ok(r) => {
                result.items = parse_items(&r.stdout.text);
                if r.timed_out {
                    result.error = Some(timeout_message(SCRIPT_TIMEOUT.as_secs(), last_step(&r.stdout.text).as_deref()));
                } else if !result.items.iter().any(|i| i.kind == "done") {
                    let err = r.stderr.text.trim();
                    result.error = Some(if err.is_empty() { format!("the script stopped early (exit {:?})", r.exit_code) } else { err.chars().take(500).collect() });
                }
            }
            Err(e) => result.error = Some(format!("{e:#}")),
        }
        let stop = result.items.iter().find(|i| i.kind == "stopscript").map(|i| i.detail.clone());
        let idx = prepared.accounts.len();
        prepared.accounts.push(result);
        if let Some(path) = stop {
            prepared.pending.push((idx, conn, platform, path));
        }
    }
    prepared
}

fn listening(state: &AppState, port: i64) -> bool {
    crate::device_keys::online(state, port)
}

async fn wait_for(state: &AppState, port: i64, want_listening: bool, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now().plus(limit);
    loop {
        if listening(state, port) == want_listening {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// 第二段的兩個等待（刪除對話框即時顯示）。/ The two waits of phase 2, shown live by the delete dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishPhase {
    /// 停止腳本啟動了，等裝置自己斷線（最多這麼多秒）。/ Stop scripts started; waiting for the drop (at most `secs`).
    Stopping { secs: u64 },
    /// 等完了：斷了沒、有沒有啟動任何停止腳本。/ Done waiting: whether it dropped and whether anything was launched.
    Stopped { stopped: bool, launched: bool },
    /// 看它會不會又連回來（這麼多秒）。/ Watching for a comeback for `secs`.
    Watching { secs: u64 },
    Watched { came_back: bool },
}

/// 第二段：啟動停止腳本，確認裝置自己斷線、而且沒有再連回來。/ Phase 2: start the stop scripts and confirm.
pub async fn finish(state: &AppState, tunnel: &Tunnel, prepared: Prepared) -> Removal {
    finish_observed(state, tunnel, prepared, |_| {}).await
}

/// [`finish`]，每個等待開始 / 結束時呼叫 `on`。/ [`finish`], calling `on` as each wait starts and ends.
pub async fn finish_observed(state: &AppState, tunnel: &Tunnel, mut prepared: Prepared, mut on: impl FnMut(FinishPhase)) -> Removal {
    let mut launched = false;
    for (idx, conn, platform, path) in std::mem::take(&mut prepared.pending) {
        let items = match exec::run(&conn.device, &launch_command(platform, &path), LAUNCH_TIMEOUT, 4096).await {
            Ok(r) => parse_items(&r.stdout.text),
            Err(e) => vec![Item { kind: "failed".into(), what: "launch".into(), detail: format!("{e:#}") }],
        };
        launched |= items.iter().any(|i| i.kind == "launched");
        if let Some(account) = prepared.accounts.get_mut(idx) {
            account.items.extend(items);
        }
        // 停止腳本已脫離 session 在背景跑，這條連線可以先關。/ The stop script runs detached; close our session.
        drop(conn);
    }
    let found = prepared.accounts.iter().any(|a| a.items.iter().any(|i| i.kind == "found"));
    let (mut stopped, mut came_back) = (false, false);
    if launched {
        on(FinishPhase::Stopping { secs: DROP_WAIT.as_secs() });
        stopped = wait_for(state, tunnel.reverse_port, false, DROP_WAIT).await;
    }
    on(FinishPhase::Stopped { stopped, launched });
    if stopped {
        on(FinishPhase::Watching { secs: COMEBACK_WATCH.as_secs() });
        came_back = wait_for(state, tunnel.reverse_port, true, COMEBACK_WATCH).await;
        on(FinishPhase::Watched { came_back });
    }
    tracing::info!(tunnel = tunnel.id, found, launched, stopped, came_back, "device tunnel service removal");
    Removal { accounts: prepared.accounts, found, launched, stopped, came_back, handed_over: None, kept: None }
}

/// 改名的第二段：舊服務的停止腳本跑在**新**連線上（舊的會斷，我們不在它上面）。確認舊連線斷了、forward 還在
/// 新的那條上，而且沒有別的連線又冒出來（還有東西在重啟舊的）。
/// Relabel phase 2: the stop scripts run over the new connection. Confirm the old connection dropped, the forward
/// stayed on the new one, and nothing else came back (something still restarting the old service).
pub async fn finish_relabel(state: &AppState, tunnel: &Tunnel, mut prepared: Prepared, old_conn: u64, new_install: &str) -> Removal {
    // 停掉舊服務的前一刻才放掉退路，而且只在帶著通道的確實是新裝的服務時才停：不是的話舊服務還要（或可能要）帶著通道，
    // 什麼都不停（它的檔案已經拿掉了，但程序還在跑；新服務裝著，之後會自己接手）。
    // The way back is given up only at the moment the older service is stopped, and it is stopped only when the
    // connection carrying the tunnel really is the new service's. Otherwise the older service still carries (or may
    // have to carry) the tunnel and nothing is stopped: its files are gone but its process runs on, and the new
    // service is installed and takes over by itself later.
    let port_now = u16::try_from(tunnel.reverse_port).unwrap_or(0);
    // 沒有停止腳本可跑（清理的準備沒成）= 舊服務不會被停，退路當然不放。/ No stop script to run (the cleanup could not
    // be prepared) = the older service will not be stopped, so the way back is of course kept.
    if prepared.pending.is_empty() || state.gateway.confirm_handover(port_now, new_install, old_conn) != crate::gateway::Handover::Confirmed {
        let found = prepared.accounts.iter().any(|a| a.items.iter().any(|i| i.kind == "found"));
        tracing::warn!(tunnel = tunnel.id, "the new service no longer carries the tunnel: the older one is not stopped");
        return Removal { accounts: prepared.accounts, found, launched: false, stopped: false, came_back: false, handed_over: Some(false), kept: None };
    }
    let mut launched = false;
    for (idx, conn, platform, path) in std::mem::take(&mut prepared.pending) {
        let items = match exec::run(&conn.device, &launch_command(platform, &path), LAUNCH_TIMEOUT, 4096).await {
            Ok(r) => parse_items(&r.stdout.text),
            Err(e) => vec![Item { kind: "failed".into(), what: "launch".into(), detail: format!("{e:#}") }],
        };
        launched |= items.iter().any(|i| i.kind == "launched");
        if let Some(account) = prepared.accounts.get_mut(idx) {
            account.items.extend(items);
        }
        drop(conn);
    }
    let found = prepared.accounts.iter().any(|a| a.items.iter().any(|i| i.kind == "found"));
    let port = u16::try_from(tunnel.reverse_port).unwrap_or(0);
    let deadline = tokio::time::Instant::now().plus(DROP_WAIT);
    while state.gateway.conn_alive(old_conn) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let stopped = !state.gateway.conn_alive(old_conn);
    let new_conn = state.gateway.forward_conn(port);
    let mut came_back = false;
    if stopped {
        let watch = tokio::time::Instant::now().plus(COMEBACK_WATCH);
        while tokio::time::Instant::now() < watch {
            if state.gateway.tunnel_conns(tunnel.id).iter().any(|c| Some(*c) != new_conn) {
                came_back = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    let handed_over = stopped && new_conn.is_some() && new_conn != Some(old_conn) && state.gateway.forward_conn(port) == new_conn;
    tracing::info!(tunnel = tunnel.id, found, launched, stopped, came_back, handed_over, "device tunnel service relabel cleanup");
    Removal { accounts: prepared.accounts, found, launched, stopped, came_back, handed_over: Some(handed_over), kept: None }
}

/// 拿掉多出來那份的第二段：停止腳本跑在這條隧道**自己的**連線上（它不會被停）。看一陣子：連線還在、forward 沒換、
/// 也沒有別的連線冒出來（多出來的那份還在被重啟）。
/// Phase 2 of removing an extra copy: the stop scripts run over the tunnel's own connection, which they never stop.
/// Watch for a while that it stays up, keeps the forward, and that nothing else shows up (the extra still restarting).
pub async fn finish_tidy(state: &AppState, tunnel: &Tunnel, mut prepared: Prepared, keep_conn: u64) -> Removal {
    let mut launched = false;
    for (idx, conn, platform, path) in std::mem::take(&mut prepared.pending) {
        let items = match exec::run(&conn.device, &launch_command(platform, &path), LAUNCH_TIMEOUT, 4096).await {
            Ok(r) => parse_items(&r.stdout.text),
            Err(e) => vec![Item { kind: "failed".into(), what: "launch".into(), detail: format!("{e:#}") }],
        };
        launched |= items.iter().any(|i| i.kind == "launched");
        if let Some(account) = prepared.accounts.get_mut(idx) {
            account.items.extend(items);
        }
        drop(conn);
    }
    let found = prepared.accounts.iter().any(|a| a.items.iter().any(|i| i.kind == "found"));
    let port = u16::try_from(tunnel.reverse_port).unwrap_or(0);
    let (mut kept, mut came_back) = (true, false);
    let watch = tokio::time::Instant::now().plus(COMEBACK_WATCH);
    while tokio::time::Instant::now() < watch {
        if !state.gateway.conn_alive(keep_conn) || state.gateway.forward_conn(port) != Some(keep_conn) {
            kept = false;
            break;
        }
        if state.gateway.tunnel_conns(tunnel.id).iter().any(|c| *c != keep_conn) {
            came_back = true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    tracing::info!(tunnel = tunnel.id, found, launched, kept, came_back, "device tunnel extra copy removal");
    Removal { accounts: prepared.accounts, found, launched, stopped: launched, came_back, handed_over: None, kept: Some(kept) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel() -> Tunnel {
        Tunnel {
            id: 7,
            user_id: 1,
            host_friendly_name: "pi's lab".into(),
            key: "ssh-ed25519 AAAAC3Nza+/= telepy-tunnel@pi".into(),
            reverse_port: 40001,
            description: None,
            default_username_id: None,
            created_at: String::new(),
            updated_at: String::new(),
            require_step_up: false,
            record_sessions: false,
            terminal_detach_policy: "user".into(),
            way_in: None,
        }
    }

    #[test]
    fn step_lines_say_where_a_timed_out_script_stopped() {
        let out = "TELEPY|platform|Darwin|gil root=0\nTELEPY|step|launchd|\nTELEPY|found|launchd|/x.plist\nTELEPY|step|docker|\r\n";
        assert_eq!(last_step(out).as_deref(), Some("docker"));
        assert!(parse_items(out).iter().all(|i| i.kind != "step"));
        assert_eq!(parse_items(out).len(), 2);
        assert_eq!(last_step("TELEPY|platform|Linux|x\n"), None);
        assert_eq!(timeout_message(90, Some("docker")), "timed out after 90 s while looking at docker on the device");
        assert_eq!(timeout_message(90, None), "timed out after 90 s");
    }

    #[test]
    fn items_are_parsed_from_marked_lines_only() {
        let out = "noise\nTELEPY|found|systemd|telepy-tunnel-7.service\r\nTELEPY|needs_root|launchd|sudo launchctl bootout system/x; sudo rm -f a|b\nTELEPY|\n";
        assert_eq!(
            parse_items(out),
            vec![
                Item { kind: "found".into(), what: "systemd".into(), detail: "telepy-tunnel-7.service".into() },
                Item { kind: "needs_root".into(), what: "launchd".into(), detail: "sudo launchctl bootout system/x; sudo rm -f a|b".into() },
            ]
        );
    }

    #[test]
    fn templates_are_filled_without_touching_shell_syntax() {
        let ctx = Context { install_id: Some("k7m2q9xd".into()), gateway_port: "24242".into(), gateway_keys: vec!["AAAAC3here".into()], old_install: Some("xa6r6xpj".into()) };
        let sh = render(Platform::Posix, &tunnel(), Mode::Delete, &ctx);
        assert!(sh.contains("T_ID=7\nT_PORT=40001\nT_NAME='pi'\\''s lab'\nT_KEY='AAAAC3Nza+/='\nT_MODE=delete\nT_INSTALL=k7m2q9xd\nT_GW_PORT=24242\n"), "{sh}");
        let survey = render(Platform::Posix, &tunnel(), Mode::Survey, &Context { install_id: Some("bad id;".into()), gateway_port: String::new(), gateway_keys: Vec::new(), old_install: None });
        assert!(survey.contains("T_MODE=survey\nT_INSTALL=\nT_GW_PORT=\n"), "an odd id never reaches the shell: {survey}");
        assert!(!sh.contains("${t_"), "every key is filled");
        for kept in ["${TMPDIR:-/tmp}", "${r%.sh}", "\"$0\"", "$((STOPS + 1))", "${d#/proc/}"] {
            assert!(sh.contains(kept), "{kept} survives");
        }
        assert!(sh.starts_with("# telepy-remove-tunnel"), "the marker that keeps the script out of its own process match");
        let ps = render(Platform::Windows, &tunnel(), Mode::Delete, &ctx);
        assert!(ps.contains("$TunnelId = 7\n$TunnelPort = 40001\n$TunnelKey = 'AAAAC3Nza+/='"), "{ps}");
        assert!(!ps.contains("${t_"));
        assert!(ps.contains("$PSCommandPath") && ps.contains("$_.Execute"));
    }

    /// 刪除腳本的判斷函式（只取定義，跑在真的 `/bin/sh`）：內建 client 的 `telepy-carrier tunnel` 指令列跟 `ssh -R`
    /// 一樣認得——金鑰（`--identity`）、forward（`--forward`）、它連的 port（`--server`）、它的 known_hosts。
    /// The removal script's helpers (definitions only, in a real `/bin/sh`): the built-in client's
    /// `telepy-carrier tunnel` command line is recognised like `ssh -R` — its key, forward, port and known_hosts.
    #[test]
    fn the_built_in_clients_command_line_is_recognised() {
        if !std::path::Path::new("/bin/sh").exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("telepy_tunnel_ed25519");
        std::fs::write(&key, "private").unwrap();
        std::fs::write(dir.path().join("telepy_tunnel_ed25519.pub"), "ssh-ed25519 AAAAC3Nza+/= telepy-tunnel@pi\n").unwrap();
        let ctx = Context { install_id: Some("k7m2q9xd".into()), gateway_port: "24242".into(), gateway_keys: vec!["AAAAC3here".into()], old_install: None };
        let sh = render(Platform::Posix, &tunnel(), Mode::Survey, &ctx);
        let helpers = &sh[..sh.find("\nOS=$(uname").expect("helpers end before the first command")];
        let kh_at = sh.find("note_kh() {").expect("note_kh");
        let note_kh = &sh[kh_at..kh_at + sh[kh_at..].find("\n}\n").unwrap() + 3];
        let k = key.display();
        let mine = format!("4242 /root/.ssh/telepy-k7m2q9xd-ws.bin tunnel --identity {k} --known-hosts /root/.ssh/telepy-k7m2q9xd.known_hosts --user telepy --server t.example:24242 --no-proxy --forward 0:127.0.0.1:22 --keepalive 30");
        let web = format!("4243 /root/.ssh/telepy-k7m2q9xd-ws.bin tunnel --identity={k} --known-hosts /x --ws wss://t.example/ws/gateway/ --forward 0:192.168.1.1:22");
        let other = format!("4244 /root/.ssh/telepy-k7m2q9xd-ws.bin tunnel --identity {k} --known-hosts /x --server other.example:2222 --forward 0:127.0.0.1:22");
        // 一個 procd init 腳本 / 服務檔寫的形式：每個字都加了引號。/ How a procd init script or unit writes it: every word quoted.
        let quoted = format!("    procd_set_param command '/root/.ssh/telepy-k7m2q9xd-ws.bin' 'tunnel' '--identity' '{k}' '--known-hosts' '/kh' '--server' 't.example:24242' '--forward' '0:127.0.0.1:22'");
        let probe = format!("4245 /tmp/telepy-ws.bin tunnel --probe --server t.example:24242 --identity {k}");
        let test = format!(
            "{helpers}\n{note_kh}SUDO=\nHOME=/nonexistent\nfor l in {m} {w} {o} {p}; do if printf '%s' \"$l\" | grep -Eq -- \"$ANY_R_RE\" && line_is_mine \"$l\"; then echo mine; else echo no; fi; done\n\
             dial_ports {o}\nOLD_KH=\nKEEP_ID=\nnote_kh {m}\necho \"kh:$OLD_KH\"\n\
             if uses_key {q} && printf '%s' {q} | grep -Eq -- \"$ANY_R_RE\"; then echo quoted-mine; fi\ndial_ports {q}\nkey_paths {w}\n",
            q = sh_quote(&quoted),
            m = sh_quote(&mine),
            w = sh_quote(&web),
            o = sh_quote(&other),
            p = sh_quote(&probe),
        );
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&test).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(&lines[..4], ["mine", "mine", "no", "no"], "this gateway's tunnel (SSH port / web port) is ours, another server's and a probe are not:\n{text}{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(lines[4], "2222", "{text}");
        assert_eq!(lines[5], "kh: /root/.ssh/telepy-k7m2q9xd.known_hosts", "{text}");
        assert_eq!((lines[6], lines[7]), ("quoted-mine", "24242"), "{text}");
        assert!(lines[8..].contains(&key.display().to_string().as_str()), "{text}");
    }

    /// 連的是哪台伺服器：port 不同就是別台的（跟以前一樣）；同一個 port 時，釘的主機金鑰都讀得懂、而且沒有一把是這台的，
    /// 也是別台的（兩台 Telepy 都用預設 port、同一把裝置金鑰）。主機金鑰只會多擋，不會把 port 擋下的放行；讀不準的
    /// （CA、展不開的路徑）不算證據。
    /// Which server a text dials: another port is another server, as before; on the same port, pinned host keys that
    /// are all known and none this gateway's are another server too (two Telepy servers on the default port with one
    /// device key). Host keys only add protection, never undo the port's; what cannot be read for sure (a CA, a path
    /// that does not expand) is no evidence.
    #[test]
    fn the_pinned_host_key_tells_two_servers_on_one_port_apart() {
        if !std::path::Path::new("/bin/sh").exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display().to_string();
        let w = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        std::fs::create_dir_all(dir.path().join(".ssh")).unwrap();
        w("key", "private");
        w("key.pub", "ssh-ed25519 AAAAC3Nza+/= telepy-tunnel@pi\n");
        w("here.kh", "# comment\ntelepy-a.example-24242 ssh-rsa AAAAB3rsaHere\ntelepy-a.example-24242 ssh-ed25519 AAAAC3here\n");
        // 別台的：這台的金鑰只出現在註解與 @revoked 裡，不算數；它自己的是一行 hashed、一行明寫。
        // The other server's: this gateway's key only shows in a comment and a @revoked line, which do not count.
        w("there.kh", "# telepy-a ssh-ed25519 AAAAC3here\n@revoked * ssh-ed25519 AAAAC3here\n|1|c2FsdA==|aGFzaA== ssh-ed25519 AAAAC3there\ntelepy-b.example-24242 ssh-rsa AAAAB3rsaThere\r\n");
        w("shared.kh", "telepy-a.example-24242 ssh-ed25519 AAAAC3here\ntelepy-b.example-24242,b.example ssh-ed25519 AAAAC3there\n");
        w("ca.kh", "@cert-authority * ssh-ed25519 AAAAC3ca\ntelepy-b.example-24242 ssh-ed25519 AAAAC3there\n");
        w("dashed.kh", "ssh-a.example ssh-ed25519 AAAAC3here\n");
        w("empty.kh", "\n# nothing pinned\n");
        w("there2.kh", "telepy-c.example-24242 ecdsa-sha2-nistp256 AAAAE2ecdsaThere\n");
        // 內建 client 收只有金鑰、沒有主機名稱的一行。/ The built-in client takes a line with the key alone.
        w("bare.kh", "ssh-ed25519 AAAAC3there\n");
        w(".ssh/known_hosts", "a.example ssh-ed25519 AAAAC3here\nb.example ssh-ed25519 AAAAC3there\n[b2.example]:24242 ssh-ed25519 AAAAC3there\n");
        // 帳號的預設金鑰就是這條通道的金鑰（指令裡沒寫 -i 的那種安裝）。/ The account's default key is the tunnel's.
        w(".ssh/id_ed25519", "private");
        w(".ssh/id_ed25519.pub", "ssh-ed25519 AAAAC3Nza+/= pi@box\n");
        let ctx = Context { install_id: Some("k7m2q9xd".into()), gateway_port: "24242".into(), gateway_keys: vec!["AAAAB3other".into(), "AAAAC3here".into()], old_install: None };
        let sh = render(Platform::Posix, &tunnel(), Mode::Survey, &ctx);
        assert!(sh.contains("T_GW_KEYS='AAAAB3other AAAAC3here'\n"), "{sh}");
        let helpers = &sh[..sh.find("\nOS=$(uname").expect("helpers end before the first command")];
        let ssh = |opts: &str, port: &str, host: &str| format!("4242 ssh -i {d}/key {opts} -p {port} -NR 0:localhost:22 telepy@{host}");
        let kh = |file: &str| format!("-o UserKnownHostsFile={d}/{file}");
        let carrier = |pin: &str, host: &str| format!("4243 /x/telepy-ws.bin tunnel --identity {d}/key {pin} --user telepy --ws wss://{host}/ws/gateway/ --forward 0:localhost:22");
        // 連線頁下載的腳本的樣子：路徑在變數裡，known_hosts 的內容就寫在腳本裡。/ A downloaded connection script: the
        // path is in a variable and the known_hosts lines are in the script itself.
        let script = |alias: &str, key: &str| {
            format!("KNOWN_HOSTS=\"$HOME/.ssh/telepy-zz.known_hosts\"\ncat > \"$KNOWN_HOSTS\" <<'TELEPY_HOST_KEYS'\n{alias} ssh-ed25519 {key}\nTELEPY_HOST_KEYS\nssh -i {d}/key \\\n-o \"UserKnownHostsFile=$KNOWN_HOSTS\" \\\n-o \"HostKeyAlias={alias}\" \\\n-p 24242 -NR '*:0:localhost:22' telepy@x\n")
        };
        let cases: Vec<(String, &str, &str)> = vec![
            (ssh(&kh("here.kh"), "24242", "old-name.example"), "mine", "this gateway's key, whatever the name"),
            (ssh(&kh("there.kh"), "24242", "b.example"), "other", "the same port, another server's keys"),
            (ssh(&kh("here.kh"), "2222", "b.example"), "other", "another port stays another server even when the file also holds this gateway's key"),
            (ssh(&kh("shared.kh"), "2222", "b.example"), "other", "a shared known_hosts never undoes the port"),
            (ssh("-o UserKnownHostsFile=/dev/null", "24242", "a.example"), "mine", "nothing pinned: the port"),
            (ssh("-o UserKnownHostsFile=/dev/null", "2222", "b.example"), "other", "nothing pinned: the port"),
            (ssh(&kh("empty.kh"), "24242", "a.example"), "mine", "an empty file pins nothing"),
            (ssh(&kh("gone.kh"), "24242", "a.example"), "mine", "a missing file pins nothing"),
            (ssh(&format!("{} -o HostKeyAlias=telepy-b.example-24242", kh("shared.kh")), "24242", "b.example"), "other", "a shared file: the alias picks the other server's line"),
            (ssh(&format!("{} -o HostKeyAlias=telepy-a.example-24242", kh("shared.kh")), "24242", "a.example"), "mine", "a shared file: the alias picks this gateway's line"),
            (ssh(&kh("shared.kh"), "24242", "a.example"), "mine", "a shared file without an alias holds this gateway's key"),
            (ssh(&kh("ca.kh"), "24242", "b.example"), "mine", "a certificate authority cannot be judged: no evidence"),
            (ssh(&format!("{} -o HostKeyAlias=ssh-a.example", kh("dashed.kh")), "24242", "a.example"), "mine", "a host name that looks like a key type"),
            (ssh(&format!("-o \"UserKnownHostsFile={d}/there.kh {d}/here.kh\""), "24242", "a.example"), "mine", "several files in one option are all read"),
            (ssh("-o UserKnownHostsFile=%d/.ssh/%h.kh", "24242", "a.example"), "mine", "a token this script does not expand: no evidence"),
            (ssh("-o userknownhostsfile=~/there.kh", "24242", "b.example"), "other", "lower case, and ~ is the owner's home"),
            (carrier(&format!("--known-hosts {d}/there.kh"), "b.example"), "other", "the built-in client on the web port only"),
            (carrier(&format!("--known-hosts {d}/here.kh"), "a.example"), "mine", "the built-in client on the web port only"),
            (carrier("--host-key 'ssh-ed25519 AAAAC3there'", "b.example"), "other", "the built-in client's --host-key"),
            (carrier("--host-key 'ssh-ed25519 AAAAC3here'", "a.example"), "mine", "the built-in client's --host-key"),
            (format!("4244 /usr/bin/dbclient -i {d}/key -p 24242 -R 0:localhost:22 telepy@b.example"), "other", "dbclient pins by host name in the account's known_hosts"),
            (format!("4245 /usr/bin/dbclient -i {d}/key -p 24242 -R 0:localhost:22 telepy@a.example"), "mine", "dbclient pins by host name in the account's known_hosts"),
            (format!("4246 /usr/bin/dbclient -i {d}/key -p 24242 -R 0:localhost:22 telepy@unknown.example"), "mine", "a host dbclient has not pinned: no evidence"),
            (ssh(&format!("-o UserKnownHostsFile=\"$HOME/there.kh\""), "24242", "b.example"), "other", "only the value in quotes, as a loop script writes it"),
            (ssh(&format!("-oUserKnownHostsFile={d}/there.kh"), "24242", "b.example"), "other", "the option glued to -o"),
            (ssh(&format!("-o UserKnownHostsFile={d}/there.kh {d}/there2.kh"), "24242", "b.example"), "other", "a process line has lost its quotes: both files are read"),
            (ssh(&format!("-o UserKnownHostsFile={d}/there.kh {d}/here.kh"), "24242", "a.example"), "mine", "a process line has lost its quotes: the second file holds this gateway's key"),
            (carrier(&format!("--known-hosts {d}/bare.kh"), "b.example"), "other", "a known_hosts line with the key alone"),
            (carrier("--host-key 'b.example ssh-ed25519 AAAAC3there'", "b.example"), "other", "--host-key with a host name in front"),
            (carrier("--host-key b.example ssh-ed25519 AAAAC3there", "b.example"), "other", "--host-key as a process line shows it"),
            (format!("#!/bin/sh\nif ssh-add -l >/dev/null; then echo agent; fi\nwhile :; do\n ssh -i {d}/key -p 24242 -NR 0:localhost:22 telepy@a\n sleep 5\ndone\n"), "mine", "ordinary script text is not a pinned key"),
            (format!("[Unit]\nAfter=network.target ssh-agent.service network-online.target\n[Service]\nExecStart=/usr/bin/ssh -i {d}/key -p 24242 -NR 0:localhost:22 telepy@a\n"), "mine", "a unit's After= line is not a pinned key"),
            (ssh("-o UserKnownHostsFile=/dev/stdin", "24242", "a.example"), "mine", "not a plain file: never read, no evidence"),
            (ssh(&format!("-o UserKnownHostsFile='{d}/there.kh'"), "24242", "b.example"), "other", "only the value in single quotes"),
            (ssh(&format!("-o UserKnownHostsFile={d}/there.kh %d/here.kh"), "24242", "a.example"), "mine", "a second file that starts with a token is read too"),
            (ssh("", "24242", "b.example"), "mine", "OpenSSH with no file named: its own known_hosts is not read (the port may come from ssh's config), so the port decides as before"),
            (ssh("", "24242", "never-met.example"), "mine", "no file named and a host the account never met: no evidence"),
            (format!("#!/bin/sh\ncat >> \"$HOME/.ssh/authorized_keys\" <<'EOF'\nssh-ed25519 AAAAC3there telepy-service\nEOF\nssh -i {d}/key -p 24242 -NR 0:localhost:22 telepy@never-met.example\n"), "mine", "an authorized_keys line a script appends is not a pinned host key"),
            (script("telepy-b.example-24242", "AAAAC3there"), "other", "a downloaded script of another server on the same port"),
            (script("telepy-a.example-24242", "AAAAC3here"), "mine", "this server's own downloaded script"),
        ];
        let mut test = format!("{helpers}\nSUDO=\nHOME={}\nowner_home() {{ printf '%s' \"$HOME\"; }}\n", sh_quote(&d));
        for (text, _, _) in &cases {
            test.push_str(&format!("l={}\nif foreign \"$l\" \"$HOME\"; then echo \"other$(port_note \"$l\")\"; elif line_is_mine \"$(printf '%s' \"$l\" | tr '\\n' ' ')\"; then echo mine; else echo no; fi\n", sh_quote(text)));
        }
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&test).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got.len(), cases.len(), "{text}{err}");
        for ((line, want, why), got) in cases.iter().zip(&got) {
            assert_eq!(got.split(' ').next().unwrap_or_default(), *want, "{why}:\n{line}\n{err}");
        }
        assert_eq!((got[1], got[16]), ("other (port 24242)", "other"), "a report names the port when the command does: {text}");
        assert!(err.is_empty(), "{err}");

        // 判斷本身以外的幾件事，各印一行。/ What lies around the verdict itself, one line each.
        let b_cron = format!("1 3 * * * ssh -i {d}/key -o UserKnownHostsFile=~/there.kh -p 24242 -NR 0:localhost:22 telepy@b.example");
        let compose = format!("services:\n  tunnel:\n    environment:\n      - SSH_REMOTE_PORT=24242\n    volumes:\n      - {d}/key:/id_rsa:ro\n      - ./there.kh:/known_hosts:ro\n");
        let stdin_text = ssh("-o UserKnownHostsFile=/dev/stdin", "24242", "a.example");
        let ne_at = sh.find("note_elsewhere() {").expect("note_elsewhere");
        let note_elsewhere = &sh[ne_at..ne_at + sh[ne_at..].find("\n}\n").unwrap() + 3];
        let around = format!(
            "{helpers}\n{note_elsewhere}SUDO=\nHOME={home}\nowner_home() {{ echo /nonexistent-root; }}\n\
             if line_is_mine {cron} \"$HOME\"; then echo cron-mine; else echo cron-not-mine; fi\n\
             KEY_ELSEWHERE=\nnote_elsewhere {cron} 'a crontab line of pi' \"$HOME\" >/dev/null\necho \"elsewhere:$KEY_ELSEWHERE\"\n\
             if foreign {compose} \"$HOME\" {dir}; then echo compose-other; else echo compose-here; fi\n\
             if foreign {compose} \"$HOME\"; then echo nodir-other; else echo nodir-here; fi\n\
             printf 'first\\nsecond\\n' | while IFS= read -r l; do foreign {stdin} \"$HOME\"; echo \"read:$l\"; done\n\
             if foreign {unit} \"$HOME\" /etc/systemd/system; then echo unit-other; else echo unit-here; fi\n\
             if foreign {unit} \"$HOME\"; then echo line-other; else echo line-here; fi\n\
             if line_is_mine {plain_cron} \"$HOME\"; then echo keyless-cron-mine; else echo keyless-cron-kept; fi\n\
             if line_is_mine {reboot_cron} \"$HOME\"; then echo reboot-cron-mine; else echo reboot-cron-kept; fi\n\
             printf '%s\\n' {secret} | no_secrets\n\
             l={nokey}\nif foreign \"$l\" \"$HOME\" && {{ uses_key \"$l\" || default_key_of \"$l\" \"$HOME\"; }}; then echo default-key-elsewhere; else echo default-key-missed; fi\n",
            unit = sh_quote(&format!("[Service]\nExecStart=/usr/bin/ssh -N -p 24242 -o UserKnownHostsFile=%h/there.kh -R 0:localhost:22 telepy@never-met.example\n")),
            secret = sh_quote("77 /x/telepy-ws.bin tunnel --identity /k --user telepy-k7m2q9xd --ws wss://t.example/ws/gateway/ --proxy alice:s3cret@proxy:3128 --forward 0:localhost:22 via http://u:p@ss@px:1/ ssh://telepy@gw --proxy=http://alice@corp.example:SamplePW@px:3128 end"),
            plain_cron = sh_quote("0 * * * * ssh -p 24242 -NR 0:localhost:22 telepy@b.example"),
            reboot_cron = sh_quote("@reboot ssh -p 24242 -NR 0:localhost:22 telepy@a.example"),
            nokey = sh_quote(&format!("4250 /usr/bin/ssh -N -p 24242 -o UserKnownHostsFile={d}/there.kh -R 0:localhost:22 telepy@never-met.example")),
            home = sh_quote(&d),
            cron = sh_quote(&b_cron),
            compose = sh_quote(&compose),
            dir = sh_quote(&d),
            stdin = sh_quote(&stdin_text),
        );
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&around).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            vec![
                // crontab 行開頭的分鐘不是 pid：家目錄由呼叫的人給。/ A crontab line's minute is not a pid: its caller gives the home.
                "cron-not-mine",
                // 別台只剩一行 crontab：金鑰為它留著。/ All that is left of the other server is a crontab line: the key stays for it.
                "elsewhere: (a crontab line of pi)",
                // compose 檔掛載的相對路徑從它自己的資料夾算。/ A compose file's relative mount, from its own folder.
                "compose-other",
                "nodir-here",
                // 判斷不吃掉外面迴圈的輸入。/ The verdict does not eat the input of the loop around it.
                "read:first",
                "read:second",
                // systemd 的 unit 檔裡 %h 是家目錄；同一段文字不是 unit 檔時 %h 是 ssh 自己的符號，展不開 = 不算證據。
                // In a systemd unit %h is the home; the same text elsewhere holds ssh's own token: not expanded, no evidence.
                "unit-other",
                "line-here",
                // 沒寫金鑰、也沒寫 known_hosts 的 crontab 行：它用誰的預設金鑰，照舊從行首那個字判斷（數字開頭的當成 pid
                // 查，查不到那把金鑰就不算這條通道的）。帳號猜得再準，也不拿來刪一行什麼都沒說的排程。
                // A crontab line naming neither a key nor a known_hosts: whose default keys it uses is read off its
                // first word as always (a number is looked up as a pid, and without the key there it is not this
                // tunnel's). A better guess of the account is no reason to remove a line that says nothing.
                "keyless-cron-kept",
                "reboot-cron-mine",
                // 回報給 Telepy 的指令列：代理的帳密遮掉，其他的（登入名稱、網址）原樣。/ A command line reported to
                // Telepy: a proxy's login is masked, the rest (the login name, the URLs) stays.
                "77 /x/telepy-ws.bin tunnel --identity /k --user telepy-k7m2q9xd --ws wss://t.example/ws/gateway/ --proxy ***@proxy:3128 --forward 0:localhost:22 via http://***@px:1/ ssh://telepy@gw --proxy=***@px:3128 end",
                // 別台的程序用的是帳號的預設金鑰（沒寫 -i）：一樣算「別台也在用這把金鑰」。
                // Another server's process uses the account's default key (no -i): it still counts as using this key.
                "default-key-elsewhere",
            ],
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // 沒有主機金鑰可比（gateway 沒給）：只比 port，跟以前一樣。/ No host keys to compare: the port alone, as before.
        let bare = render(Platform::Posix, &tunnel(), Mode::Survey, &Context { gateway_keys: Vec::new(), ..ctx });
        let helpers = &bare[..bare.find("\nOS=$(uname").expect("helpers")];
        let test = format!("{helpers}\nSUDO=\nHOME=/nonexistent\nif foreign {} /nonexistent; then echo other; else echo here; fi\n", sh_quote(&cases[1].0));
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&test).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "here");
    }

    #[test]
    fn commands_quote_and_encode() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(ps_quote("a'b"), "'a''b'");
        let cmd = powershell_command("Write-Output 'é'");
        let b64 = cmd.rsplit(' ').next().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "Write-Output 'é'");
        let posix = launch_command(Platform::Posix, "/tmp/telepy-stop-7.ab'c");
        assert!(posix.starts_with("P='/tmp/telepy-stop-7.ab'\\''c';"), "{posix}");
        assert!(posix.contains("setsid") && posix.contains("nohup") && posix.contains("systemd-run"));
        // BusyBox（OpenWrt）沒有 setsid / nohup：start-stop-daemon，再不然背景子 shell。/ BusyBox: start-stop-daemon, else a background subshell.
        assert!(posix.contains("start-stop-daemon -b -S -x /bin/sh") && posix.contains("launched|subshell"), "{posix}");
        assert_eq!(order_accounts(&["pi".into(), "root".into(), "pi".into()]), vec!["root".to_string(), "pi".to_string()]);
    }
}
