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
//! 驗證：等隧道的 forward **自己**消失（裝置真的停了）；從 Telepy 刪掉之後，再看它的金鑰還會不會來敲門（還有東西在重啟它）。
//!
//! Removing a deleted tunnel's service from the device: every install method is tried, only things that
//! belong to this tunnel are touched, files go in phase 1, stopping is a detached one-shot script started
//! last, and the gateway confirms it: the forward drops by itself, and once the tunnel is deleted its key is not
//! offered again (`comes_back`).

use crate::util::{JsonAt, TimeMath};
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};

use crate::api::detached::Told;
use crate::db::{self, tunnels::Tunnel};
use crate::scripts::safe_substitute;
use crate::ssh::device::{self, DeviceConn};
use crate::ssh::exec;
use crate::state::AppState;

const POSIX: &str = include_str!("../templates/remove_tunnel.sh");
const WINDOWS: &str = include_str!("../templates/remove_tunnel.ps1");
const STDIN_BASE64: &str = include_str!("../templates/stdin_base64.ps1");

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

/// 這一行說腳本現在在看哪一部分的話，那一部分（`TELEPY|step|<part>|`；沒說完的一行是空的）。
/// The part the script is looking at now, when that is what this line says (`TELEPY|step|<part>|`; empty on a line that broke off).
fn step_of(line: &str) -> Option<&str> {
    line.trim_end_matches('\r').strip_prefix("TELEPY|step|")?.split('|').next()
}

/// 腳本最後回報在看的部分；那一行沒說完就不知道（不是上一部分：它已經看完了）。
/// The part the script last said it was looking at; not known when that line broke off (it isn't the part before: that one was done).
pub fn last_step(stdout: &str) -> Option<String> {
    stdout.lines().filter_map(step_of).next_back().filter(|part| !part.is_empty()).map(str::to_string)
}

/// 腳本看完最後一部分時說的，不是裝置上的什麼。/ What the script says once it is past the last part: nothing on the device.
const STEPS_END: &str = "end";

/// 腳本每一部分花了幾秒，久的在前：步驟那行的第三欄是裝置自己的時鐘（讀不到就沒有，例如 macOS）。
/// How many seconds each part of the script took, longest first: the third field of a step line is the device's own
/// clock (missing where there is none to read, as on macOS).
pub fn step_times(stdout: &str) -> Vec<(String, f64)> {
    let at: Vec<(&str, f64)> = stdout
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').strip_prefix("TELEPY|step|")?.split_once('|'))
        .filter_map(|(step, clock)| Some((step, clock.trim().parse().ok()?)))
        .collect();
    let mut took: Vec<(String, f64)> = at.iter().zip(at.iter().skip(1)).map(|((step, from), (_, to))| (step.to_string(), to - from)).filter(|(_, s)| *s >= 0.0).collect();
    took.sort_by(|a, b| b.1.total_cmp(&a.1));
    took
}

/// 逾時的說明：多久、停在哪一部分（裝置上卡住的通常是那部分問的外部程式：docker、sudo、crontab…）。
/// The timeout message: how long, and the part it stopped in (what hangs is usually an outside program that part asks).
pub fn timeout_message(secs: u64, step: Option<&str>) -> String {
    match step {
        Some(step) => format!("timed out after {secs} s while looking at {step} on the device"),
        None => format!("timed out after {secs} s"),
    }
}

/// 連線斷在腳本跑到一半時的說明。/ The message when the connection dropped with the script half way.
pub fn dropped_message(step: Option<&str>) -> String {
    match step {
        Some(step) => format!("the connection to the device dropped while Telepy was looking at {step}"),
        None => "the connection to the device dropped before Telepy had looked".to_string(),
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
    /// 看到一半斷了（連不上、連線掉了、沒回應、逾時）：這個帳號上沒看到的，不等於沒有。登入被拒、不支援的 shell、腳本自己
    /// 失敗不算（再看一次也一樣）。/ The look broke off (no connection, a dropped one, no answer, a timeout): what was not
    /// seen on this account is not known to be absent. A refused login, an unsupported shell or a script that failed by
    /// itself do not count (looking again changes nothing).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
}

/// 盤點有沒有看到一半就斷的帳號：是哪幾個、斷在哪（給人看的一句）；都看完了 = None。
/// Whether the look at some account broke off: which, and where (one line for a person); None when all were seen through.
pub fn broke_off(accounts: &[AccountResult]) -> Option<String> {
    let said: Vec<String> = accounts.iter().filter(|a| a.interrupted).map(|a| format!("{}: {}", a.account, a.error.as_deref().unwrap_or("the look broke off"))).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// 之前說過它上面有什麼、這次卻說不準的帳號，和為什麼（給人看的一句）；沒有 = None。之前就看不到、也沒看到過東西的不算：從來沒說過它什麼。
/// The accounts that were spoken for before and can't be this time, and why (one line for a person); None when there is none. One that could not be seen before either,
/// with nothing found on it, does not count: nothing was ever said about it.
pub fn lost_sight(before: &[AccountResult], after: &[AccountResult]) -> Option<String> {
    let seen = |a: &AccountResult| a.platform.is_some() && a.error.is_none() && !a.interrupted;
    let why = |was: &AccountResult| match after.iter().find(|a| a.account == was.account) {
        Some(now) if seen(now) => part_lost(&was.items, &now.items).map(str::to_string),
        Some(now) => Some(now.error.clone().unwrap_or_else(|| "the look broke off".to_string())),
        None => Some("it is not a login account any more".to_string()),
    };
    let spoken_for = before.iter().filter(|a| seen(a) || a.items.iter().any(|i| i.kind == "found"));
    let said: Vec<String> = spoken_for.filter_map(|was| Some(format!("{}: {}", was.account, why(was)?))).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// 看完了，只有一部分沒看成（Docker 不回答、腳本太多、程序讀不到），而之前在那一部分看到過東西：腳本說的那一句。Docker 和腳本，之前就有同一種說明的不算：那個帳號
/// 一直都是這樣，說不說得準沒有變。
/// Seen through but for one part (Docker gives no answer, there are too many scripts, the processes can't be read) in which something was found before: what the script
/// says about it. For Docker and scripts, not when it said the same kind of thing before: that account is always like this, and nothing is less certain than it was.
fn part_lost<'a>(was: &[Item], now: &'a [Item]) -> Option<&'a str> {
    let had = |kind: &str, whats: &[&str]| was.iter().any(|i| i.kind == kind && whats.contains(&i.what.as_str()));
    let lost = |note: &&Item| match note.what.as_str() {
        "docker" => had("found", &["docker"]) && !had("note", &["docker"]),
        "scripts" => had("found", &["script"]) && !had("note", &["scripts"]),
        "processes" => had("found", &["process", "loop"]) && note.detail.contains(BOTH_READERS_FAILED),
        _ => false,
    };
    now.iter().filter(|i| i.kind == "note").find(lost).map(|note| note.detail.as_str())
}

/// Windows 讀程序有兩條路，前一條不通才走後一條（`remove_tunnel.ps1` 的 `Get-TelepyProcesses`），不通的都寫進同一句說明：有這個，才是兩條都不通、什麼都沒看到。
/// Windows has two ways to read the processes, the second taken when the first fails (`Get-TelepyProcesses` in `remove_tunnel.ps1`), and one note tells of each that failed:
/// with this in it both did, and nothing was seen.
const BOTH_READERS_FAILED: &str = "; WMI: ";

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
    /// 盤點的登入（帳號、連線），給接著要在裝置上做事的人（[`survey_keeping`]）。/ A survey's logins (account, connection), for
    /// whoever goes on working on the device ([`survey_keeping`]).
    logins: Vec<(String, DeviceConn)>,
}

impl Prepared {
    /// 第一段的結果：找到幾樣（`found`）、幾個帳號失敗、總共幾個帳號。/ Phase 1 in numbers: items found, failed accounts, accounts.
    pub fn summary(&self) -> (usize, usize, usize) {
        let found = self.accounts.iter().map(|a| a.items.iter().filter(|i| i.kind == "found").count()).sum();
        let errors = self.accounts.iter().filter(|a| a.error.is_some()).count();
        (found, errors, self.accounts.len())
    }

    /// 沒看完、也沒有東西可以停：不能說「裝置上沒有這條通道的服務」。有停止腳本可跑時不算（服務找到了，會停掉它）。
    /// Not seen through, and nothing ready to stop: "no service on the device" cannot be said. Not so when a stop script is
    /// ready (the service was found and will be stopped).
    pub fn unseen(&self) -> Option<String> {
        if self.pending.is_empty() { broke_off(&self.accounts) } else { None }
    }

    /// 看到一半斷掉的帳號（回應用）。/ The accounts whose look broke off, for an answer.
    pub fn interrupted(&self) -> Vec<&AccountResult> {
        self.accounts.iter().filter(|a| a.interrupted).collect()
    }
}

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// PowerShell 的單引號字串：' 以及 PowerShell 也當成單引號的 ‘ ’ ‚ ‛ 都重複一次。/ A PowerShell single-quoted string: '
/// and the typographic quotes PowerShell takes as single quotes too (‘ ’ ‚ ‛) are each doubled.
pub fn ps_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(2));
    out.push('\'');
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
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
            // 填完變數才放進去（填變數的規則會動到 `$`）。/ In after the substitution (which would touch its `$`).
            safe_substitute(POSIX, &m)
                .replace(crate::device_install::conf::SSH_WORDS_MARK, crate::device_install::conf::SSH_WORDS)
                .replace(crate::device_install::conf::FORGET_PINS_MARK, crate::device_install::conf::forget_pins())
        }
        Platform::Windows => {
            m.insert("t_key", ps_quote(&key_body(&tunnel.key)));
            m.insert("t_gw_port", ctx.gateway_port.clone());
            m.insert("t_gw_keys", ctx.gateway_keys.iter().filter(|b| is_key_blob(b)).map(|b| ps_quote(b)).collect::<Vec<_>>().join(", "));
            m.insert("t_survey", if mode == Mode::Survey { "$true" } else { "$false" }.to_string());
            let id = ctx.install_id.as_deref().filter(|i| crate::device_install::names::is_id(i)).unwrap_or("");
            // 換連線方式（relabel）：留下新的安裝（`install_id`），拿掉被換掉的那個（`old_install`）。
            // A switch (relabel): the new install (`install_id`) stays, the replaced one (`old_install`) goes.
            let old = ctx.old_install.as_deref().filter(|i| crate::device_install::names::is_id(i)).unwrap_or("");
            let relabel = mode == Mode::Relabel;
            m.insert("t_install", if relabel { old } else { id }.to_string());
            m.insert("t_keep", if relabel { id } else { "" }.to_string());
            m.insert("t_relabel", if relabel { "$true" } else { "$false" }.to_string());
            safe_substitute(WINDOWS, &m).replace(crate::device_install::conf::SSH_WORDS_MARK, crate::device_install::conf::SSH_WORDS_PS)
        }
    }
}

/// 沒有 BOM 的 UTF-8（`[Text.Encoding]::UTF8` 會在最前面多送一個）。/ UTF-8 without the BOM `[Text.Encoding]::UTF8` would send first.
const UTF8_OUTPUT: &str = "try { [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false } catch { }; ";

/// `powershell -EncodedCommand`：UTF-16LE + base64，不必處理 cmd / PowerShell 的引號。
/// 輸出一律 UTF-8：不設的話是系統字碼頁（繁中 Windows 是 950），網卡名稱「乙太網路」讀回來就是亂碼。沒有主控台可設時照舊。
/// PowerShell's -EncodedCommand (UTF-16LE base64): no quoting through cmd.exe or PowerShell. It answers in UTF-8:
/// left alone it uses the system's code page (950 on a Traditional Chinese Windows), and an interface called 乙太網路
/// came back garbled. Without a console to set, it answers as before.
pub fn powershell_command(script: &str) -> String {
    let utf16: Vec<u8> = format!("{UTF8_OUTPUT}{script}").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    format!(
        "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}",
        base64::engine::general_purpose::STANDARD.encode(utf16)
    )
}

/// cmd.exe 一行最多 8191 字，而 Windows 的 OpenSSH Server 經 `cmd.exe /c` 跑每個指令（預設 shell）。
/// cmd.exe takes at most 8191 characters a line, and Windows' OpenSSH Server runs every command through `cmd.exe /c`.
pub const CMD_LINE_MAX: usize = 8191;

/// 裝置上的 PowerShell 讀 stdin 的唯一寫法（`templates/stdin_base64.ps1`，註解行不送）：一行長度，再讀剛好那麼多字的
/// base64，解開的位元組放在 `$bytes`。為什麼不能用 `[Console]::In` 寫在那個檔案裡。
/// The one way a PowerShell on a device reads stdin (`templates/stdin_base64.ps1`, its comment lines not sent): a length
/// line, then exactly that many characters of base64, the decoded bytes left in `$bytes`. Why never `[Console]::In` is
/// written in that file.
pub fn stdin_base64() -> String {
    STDIN_BASE64.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n")
}

/// 給 [`stdin_base64`] 讀的輸入。/ The input [`stdin_base64`] reads.
pub fn stdin_base64_input(content: &[u8]) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(content);
    format!("{}\n{b64}\n", b64.len()).into_bytes()
}

/// 長腳本的啟動指令：先說一聲（逾時時看得出它起來了沒），從 stdin 讀進整份腳本（UTF-8），組成 scriptblock 跑。長度那一行讓它
/// 不必等 EOF；base64 是為了不管主控台的字碼頁。
/// The starter for a long script: says it started (so a timeout tells whether it did), reads the whole script (UTF-8) from
/// stdin and runs it as a script block. The length line means it need not wait for EOF; base64 keeps it clear of the
/// console's code page.
pub fn powershell_stdin_command() -> String {
    powershell_command(&format!("'TELEPY|step|starter|'\n{}\n& ([scriptblock]::Create([Text.Encoding]::UTF8.GetString($bytes)))", stdin_base64()))
}

/// 在 Windows 裝置上跑一段 PowerShell：放得進 cmd.exe 一行的整段編進指令；放不下的（刪通道的 remove_tunnel.ps1 編碼後
/// 三萬多字）改從 stdin 送。Windows 實機測試抓到：整段塞進指令，裝置直接拒絕執行。
/// Runs PowerShell on a Windows device: a script that fits on one cmd.exe line is encoded into the command; a longer one
/// (remove_tunnel.ps1 is over 30,000 characters encoded) goes through stdin. The Windows lab caught the device refusing
/// the whole script as one command.
pub async fn run_powershell(device: &russh::client::Handle<device::ClientHandler>, script: &str, timeout: Duration, max_output: usize) -> anyhow::Result<exec::ExecResult> {
    run_powershell_heard(device, script, (timeout, max_output), None).await
}

/// [`run_powershell`]，一邊跑一邊聽它印的每一行。/ [`run_powershell`], hearing every line it prints while it runs.
async fn run_powershell_heard(device: &russh::client::Handle<device::ClientHandler>, script: &str, limits: (Duration, usize), heard: Option<exec::Heard<'_>>) -> anyhow::Result<exec::ExecResult> {
    let (cmd, input) = powershell_invocation(script);
    exec::run_heard(device, &cmd, input.as_deref(), limits, heard).await
}

/// [`run_powershell`] 送出的指令與 stdin（純函式，可測）。/ The command and stdin [`run_powershell`] sends (pure, tested).
pub fn powershell_invocation(script: &str) -> (String, Option<Vec<u8>>) {
    let cmd = powershell_command(script);
    if cmd.len() <= CMD_LINE_MAX {
        return (cmd, None);
    }
    (powershell_stdin_command(), Some(stdin_base64_input(script.as_bytes())))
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
            // WMI 的 Win32_Process.Create 讓它脫離這個 SSH session（管理員）。一般帳號經 SSH 登入時 WMI 拒絕（Windows 實機測試），
            // 就在這個 channel 裡同步跑：它最後停掉的正是承載這條連線的 ssh，連線跟著斷，"launched" 已經先送出了。
            // WMI's Win32_Process.Create detaches it from this SSH session (administrators). WMI refuses a plain account
            // logged in over SSH (the Windows lab), so then it runs right here: the ssh it stops last is the one carrying
            // this connection, which drops with it, after "launched" has gone out.
            let inner = format!("powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{path}\"");
            powershell_command(&format!(
                "$r = $null; try {{ $r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{ CommandLine = {q} }} -ErrorAction Stop }} catch {{ $r = $null }}; \
                 if ($r -and $r.ReturnValue -eq 0) {{ 'TELEPY|launched|wmi|' + $r.ProcessId }} \
                 elseif (-not (Test-Path -LiteralPath {p})) {{ 'TELEPY|failed|launch|the stop script is gone: ' + {p} }} \
                 else {{ 'TELEPY|launched|inline|'; [Console]::Out.Flush(); & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File {p} | Out-Null }}",
                q = ps_quote(&inner),
                p = ps_quote(path)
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

/// `uname -s` 跑完的結果 → POSIX 裝置與它的名字；Windows（含 Git / MSYS2 / Cygwin 的 uname）或沒答 = None，改問 PowerShell。
/// A finished `uname -s` → a POSIX device and its name; Windows (Git / MSYS2 / Cygwin's uname too) or no answer = None,
/// and PowerShell is asked next.
pub fn posix_from_uname(exit_code: Option<u32>, out: &str) -> Option<String> {
    let os = out.trim();
    (exit_code == Some(0) && !os.is_empty() && !os.contains(' ') && !crate::util::uname_says_windows(os)).then(|| os.to_string())
}

/// 裝置是哪種系統。`Ok(None)` = 有回答，但兩種 shell 都不是；Err = 還沒回答就斷了，或一直沒回應。
/// Which system the device runs. `Ok(None)`: it answered, as neither shell; Err: it dropped or never answered.
async fn detect(conn: &DeviceConn) -> Result<Option<(Platform, String)>, &'static str> {
    let uname = exec::run(&conn.device, "uname -s", DETECT_TIMEOUT, 4096).await;
    if let Some(os) = uname.as_ref().ok().and_then(|r| posix_from_uname(r.exit_code, &r.stdout.text)) {
        return Ok(Some((Platform::Posix, os)));
    }
    let asked = exec::run(&conn.device, &powershell_command("Write-Output 'telepy-windows'"), DETECT_TIMEOUT, 4096).await;
    if asked.as_ref().is_ok_and(|r| r.stdout.text.contains("telepy-windows")) {
        return Ok(Some((Platform::Windows, "Windows".to_string())));
    }
    if dropped(conn, asked.as_ref().map_or(true, |r| r.exit_code.is_none())).await {
        return Err("the connection to the device dropped before Telepy could tell which system it runs");
    }
    // 兩個問題有一個沒回答，就不能說兩種都不是（`uname` 卡住、接著「沒有 powershell」回得很快）。/ With either question
    // left unanswered it cannot be called neither (a stuck `uname`, then a quick "no powershell here").
    let unanswered = |r: anyhow::Result<exec::ExecResult>| r.map_or_else(|e| exec::no_response(&e), |r| r.timed_out);
    if unanswered(uname) || unanswered(asked) {
        return Err("the device did not answer when asked which system it runs");
    }
    Ok(None)
}

/// 這條連線斷了嗎。`unfinished` = 剛才的指令沒有結束狀態：channel 與連線幾乎同時收掉，先等一下再看，才不會早一步看到
/// 「還連著」。/ Has this connection dropped? `unfinished`: the last command had no exit status; the channel and the
/// connection go at nearly the same moment, so wait a little before looking, or it may still read as connected.
async fn dropped(conn: &DeviceConn, unfinished: bool) -> bool {
    if unfinished && !conn.device.is_closed() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    conn.device.is_closed()
}

/// 登入每個帳號（root 在前）的結果。/ The logins of every account (root first).
pub type Logins = Vec<(String, anyhow::Result<DeviceConn>)>;

/// 同時登入幾個帳號。sshd 對還沒認證完的連線有上限（OpenSSH 的 `MaxStartups` 從 10 條起隨機丟掉，裝置可能設得更低）。
/// How many accounts log in at once. An sshd limits connections still signing in (OpenSSH's `MaxStartups` drops some at
/// random from 10 on, and a device may set it lower).
const LOGINS_AT_ONCE: usize = 4;

/// 登入每個帳號，幾個一起，順序照 [`order_accounts`]。刪除要先全部登入好：清金鑰跟清服務同時做，服務金鑰一拿掉就再也登不進去。
/// `through` 見 [`prepare_with`]。/ Log in to every account, a few at a time, in the order of [`order_accounts`]. A delete
/// has them all before anything else: keys and service are cleaned side by side, and once the service key is gone
/// nobody gets in. `through`: see [`prepare_with`].
pub async fn log_in(state: &AppState, tunnel: &Tunnel, accounts: &[String], through: Option<u64>) -> Logins {
    let accounts = order_accounts(accounts);
    let mut conns = Vec::with_capacity(accounts.len());
    for some in accounts.chunks(LOGINS_AT_ONCE) {
        conns.extend(futures::future::join_all(some.iter().map(|a| device::connect_through(state, a, crate::ports::Device::of(tunnel), through))).await);
    }
    accounts.into_iter().zip(conns).collect()
}

/// 第一段：在登入好的每個帳號上找出並刪掉檔案、寫好停止腳本。/ Phase 1 on every account logged in to.
/// `found` 見 [`run_scripts`]。/ `found`: see [`run_scripts`].
pub async fn prepare(state: &AppState, tunnel: &Tunnel, logins: Logins, found: impl Fn()) -> Prepared {
    let ctx = Context::load(state, tunnel).await;
    run_scripts(state, tunnel, logins, (Mode::Delete, &ctx), found, |_, _, _| ()).await
}

/// 盤點：每個帳號跑一次「只回報」的腳本（Windows 還沒有，只回平台），連同它登入好的連線：接著要在同一台上做事的人不必再登入一次。
/// `told`：登入哪些帳號（`login`），接著正在看哪個帳號、裝置的哪一部分（`look`）。
/// Survey every account (report only; not on Windows yet), with the connections it made, so whoever goes on working on the same
/// device need not log in again. `told`: the accounts it signs in as (`login`), then the account and the part of the device it is
/// looking at (`look`).
pub async fn survey_keeping(state: &AppState, tunnel: &Tunnel, accounts: &[String], told: &Told) -> (Vec<AccountResult>, Vec<(String, DeviceConn)>) {
    let ctx = Context::load(state, tunnel).await;
    told.say(&json!({ "step": "login", "accounts": order_accounts(accounts) }));
    let logins = log_in(state, tunnel, accounts, None).await;
    let of = logins.len();
    let done = run_scripts(state, tunnel, logins, (Mode::Survey, &ctx), || (), |account, n, part| {
        let step = json!({ "step": "look", "account": account, "n": n, "of": of });
        match part {
            None => told.say(&step),
            Some(STEPS_END) => {}
            Some(part) => told.say(&with(step, "part", part)),
        }
    })
    .await;
    (done.accounts, done.logins)
}

fn with(mut step: Value, key: &str, value: &str) -> Value {
    step.put(key, json!(value));
    step
}

/// 一個帳號上跑完腳本的樣子。/ What running the script on one account came to.
struct Ran {
    items: Vec<Item>,
    error: Option<String>,
    /// 看到一半斷了（[`AccountResult::interrupted`]）。/ The look broke off ([`AccountResult::interrupted`]).
    interrupted: bool,
    /// 腳本有沒有回答過一行（沒有 = 那裡不是這種 shell）。/ Whether the script answered with a line at all (none: that is not its kind of shell).
    answered: bool,
}

impl Ran {
    /// 什麼都沒看到，只說得出為什麼。/ Nothing was seen; only why.
    fn nothing(why: String, interrupted: bool) -> Self {
        Self { items: Vec::new(), error: Some(why), interrupted, answered: false }
    }
}

/// Windows 只有換連線方式會 relabel（有新的安裝代號才行，改名不做）。沒有新代號就不動，免得變成刪除。
/// On Windows only a switch relabels (it needs the new install id; renaming is not done). Without one nothing is run, or
/// it would be a delete.
fn not_on_windows(mode: Mode, ctx: &Context) -> bool {
    mode == Mode::Relabel && (ctx.install_id.is_none() || ctx.old_install.is_none())
}

/// `part`：腳本開始看裝置的哪一部分，在它看的當下。/ `part`: which part of the device the script turns to, as it does.
async fn run_on(conn: &DeviceConn, tunnel: &Tunnel, account: &str, platform: Platform, (mode, ctx): (Mode, &Context), part: &(dyn Fn(&str) + Send + Sync)) -> Ran {
    if platform == Platform::Windows && not_on_windows(mode, ctx) {
        return Ran { items: vec![Item { kind: "note".into(), what: "windows".into(), detail: "renaming is not done on Windows".into() }], error: None, interrupted: false, answered: true };
    }
    let script = render(platform, tunnel, mode, ctx);
    let mut heard = |line: &str| step_of(line).filter(|part| !part.is_empty()).into_iter().for_each(part);
    let ran = match platform {
        Platform::Posix => exec::run_script_heard(&conn.device, &script, SCRIPT_TIMEOUT, MAX_OUTPUT, Some(&mut heard)).await,
        Platform::Windows => run_powershell_heard(&conn.device, &script, (SCRIPT_TIMEOUT, MAX_OUTPUT), Some(&mut heard)).await,
    };
    let r = match ran {
        Ok(r) => r,
        // 沒送成也算沒回答：另一種 shell 很快就結束，不會把腳本收完。連線斷了、裝置沒回應算沒看完，裝置明白拒絕不算；斷了就說
        // 斷了（錯誤本身會說成「寫不進裝置的暫存資料夾」）。/ Not sent counts as no answer too: another kind of shell ends at
        // once and does not take the script to its end. A drop or no response is a look that broke off, a plain refusal by
        // the device is not; and a drop is called a drop (the error itself would read as "could not write to the device's
        // temp folder").
        Err(e) => {
            let gone = dropped(conn, true).await;
            return Ran::nothing(if gone { dropped_message(None) } else { format!("{e:#}") }, gone || exec::no_response(&e));
        }
    };
    // 哪一部分慢，從外面看不出來：記下最久的幾個。/ Which part is slow cannot be told from outside: the longest few are logged.
    let slowest: Vec<String> = step_times(&r.stdout.text).iter().filter(|(_, s)| *s >= 0.1).take(4).map(|(step, s)| format!("{step} {s:.1} s")).collect();
    tracing::info!(tunnel = tunnel.id, account, mode = mode.as_str(), ?platform, took_ms = r.duration.as_millis() as u64, slowest = slowest.join(", "), "device script ran");
    let items = parse_items(&r.stdout.text);
    let step = last_step(&r.stdout.text);
    let (error, interrupted) = if r.timed_out {
        (Some(timeout_message(SCRIPT_TIMEOUT.as_secs(), step.as_deref())), true)
    } else if items.iter().any(|i| i.kind == "done") {
        (None, false)
    } else if r.exit_code.is_none() && (r.signal.is_none() || dropped(conn, true).await) {
        // 沒有結束狀態 = 腳本還在跑，連線就沒了。裝置說它是被訊號結束的、連線也還在，就是腳本自己的事。
        // No exit status: the connection went while the script still ran. When the device says a signal ended it and the
        // connection is still there, it is the script's own failure.
        (Some(dropped_message(step.as_deref())), true)
    } else {
        let said = r.stderr.text.trim();
        let how = r.signal.as_deref().map_or_else(|| format!("exit {:?}", r.exit_code), |s| format!("signal {s}"));
        (Some(if said.is_empty() { format!("the script stopped early ({how})") } else { said.chars().take(500).collect() }), false)
    };
    Ran { items, error, interrupted, answered: r.timed_out || r.stdout.text.contains("TELEPY|") }
}

/// 在一個帳號上跑腳本，連同那裡是哪種系統（None = 說不出來，為什麼寫在 `Ran` 裡）。
///
/// 上次探到是 Windows 的（`windows`）不先試 `uname`、再開一個 PowerShell 問一次（各是一個程式的啟動，PowerShell 要一秒上下）：直接
/// 跑它的腳本，一行都沒回答才當作不是、照舊問。
/// Run the script on one account, with the system found there (None: it could not be told, and `Ran` says why). A device
/// last found to be Windows (`windows`) is not asked with `uname` and then a PowerShell of its own first (a program start
/// each, about a second for PowerShell): its script runs at once, and only when not one line comes back is the device
/// asked what it is, as before.
async fn run_on_any(conn: &DeviceConn, tunnel: &Tunnel, account: &str, windows: bool, what: (Mode, &Context), part: &(dyn Fn(&str) + Send + Sync)) -> (Option<(Platform, String)>, Ran) {
    // 沒有東西要在 Windows 上跑的話，跑了也證明不了那裡是 Windows：照舊問。/ With nothing to run on Windows, running it would
    // not prove that this is one: ask, as before.
    let first = if windows && !not_on_windows(what.0, what.1) { Some(run_on(conn, tunnel, account, Platform::Windows, what, part).await) } else { None };
    let first = match first {
        Some(ran) if ran.answered => return (Some((Platform::Windows, "Windows".to_string())), ran),
        other => other,
    };
    match detect(conn).await {
        Ok(Some((platform, os))) => {
            let ran = run_on(conn, tunnel, account, platform, what, part).await;
            (Some((platform, os)), ran)
        }
        // 第一次有出錯的話，它說得更清楚（例如 PowerShell 被那台的規則擋下）；裝置剛剛回答了，就不是「斷了」，再試也一樣。
        // What went wrong the first time says more (say, PowerShell blocked by a rule of that machine); the device has just
        // answered, so the look did not break off and another try would end the same.
        Ok(None) => (None, first.map_or_else(|| Ran::nothing("unsupported shell (neither POSIX sh nor PowerShell answered)".to_string(), false), |ran| Ran { interrupted: false, ..ran })),
        Err(why) => (None, Ran::nothing(why.to_string(), true)),
    }
}

/// `through` = 只經名單上的這條連線登入（換服務時是檢查過的新服務：它斷了就登不進去、什麼都不會拆）；None = 帶著 port 的那條。
/// `through`: log in by this connection in the port's line only (replacing a service, the new one that was checked: should
/// it drop, there is no login and nothing is removed); None: whichever carries the port.
pub async fn prepare_with(state: &AppState, tunnel: &Tunnel, accounts: &[String], mode: Mode, ctx: &Context, through: Option<u64>) -> Prepared {
    run_scripts(state, tunnel, log_in(state, tunnel, accounts, through).await, (mode, ctx), || (), |_, _, _| ()).await
}

/// 帳號一個一個跑（root 先清掉系統層的，後面的帳號就不會再看到）。`found`：第一個停止腳本寫好了（一定有東西可以停）。
/// One account after the other (root takes the system-level parts first, and the next account no longer sees them).
/// `found`: the first stop script is ready (there is something to stop, whatever the other accounts say).
///
/// `at`：輪到哪個帳號、是第幾個，之後是正在它那裡看的部分。/ `at`: whose turn it is, and which one in the row; then the part being looked at there.
async fn run_scripts(state: &AppState, tunnel: &Tunnel, logins: Logins, what: (Mode, &Context), found: impl Fn(), at: impl Fn(&str, usize, Option<&str>) + Send + Sync) -> Prepared {
    let mode = what.0;
    let mut prepared = Prepared { accounts: Vec::new(), pending: Vec::new(), logins: Vec::new() };
    let windows = matches!(db::device_keys::platform_known(&state.db, tunnel.id).await, Ok(Some(true)));
    for (n, (account, conn)) in (1..).zip(logins) {
        let mut result = AccountResult { account: account.clone(), platform: None, os: None, items: Vec::new(), error: None, interrupted: false };
        let conn = match conn {
            Ok(c) => c,
            Err(e) => {
                result.error = Some(format!("cannot log in: {e:#}"));
                result.interrupted = !device::refused(&e);
                prepared.accounts.push(result);
                continue;
            }
        };
        at(&account, n, None);
        let (system, ran) = run_on_any(&conn, tunnel, &account, windows, what, &|part| at(&account, n, Some(part))).await;
        (result.items, result.error, result.interrupted) = (ran.items, ran.error, ran.interrupted);
        let Some((platform, os)) = system else {
            prepared.accounts.push(result);
            continue;
        };
        (result.platform, result.os) = (Some(platform), Some(os));
        let stop = result.items.iter().find(|i| i.kind == "stopscript").map(|i| i.detail.clone());
        let idx = prepared.accounts.len();
        prepared.accounts.push(result);
        if let Some(path) = stop {
            prepared.pending.push((idx, conn, platform, path));
            found();
        } else if mode == Mode::Survey {
            prepared.logins.push((account, conn));
        }
    }
    prepared
}

fn listening(state: &AppState, port: i64) -> bool {
    crate::device_keys::online(state, port)
}

/// 等這個 port 上沒有裝置連著，最多 `limit`。/ Wait until no device is on this port, `limit` at most.
async fn port_left(state: &AppState, port: i64, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now().plus(limit);
    while listening(state, port) {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    true
}

/// 第二段：啟動停止腳本，等裝置自己斷線。`waiting`：開始等了（最多這麼多秒）。之後還會不會再來，由 [`comes_back`] 看。
/// Phase 2: start the stop scripts and wait for the device to drop by itself. `waiting`: the wait began (at most this
/// many seconds). Whether it comes again afterwards is for [`comes_back`] to see.
pub async fn stop(state: &AppState, tunnel: &Tunnel, mut prepared: Prepared, waiting: impl FnOnce(u64)) -> Removal {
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
    let mut stopped = false;
    if launched {
        waiting(DROP_WAIT.as_secs());
        stopped = port_left(state, tunnel.reverse_port, DROP_WAIT).await;
    }
    tracing::info!(tunnel = tunnel.id, found, launched, stopped, "device tunnel service removal");
    Removal { accounts: prepared.accounts, found, launched, stopped, came_back: false, handed_over: None, kept: None }
}

/// 停掉之後要看多久（[`comes_back`]）。/ How long a stopped tunnel is watched ([`comes_back`]).
pub fn watch_until(stopped_at: tokio::time::Instant) -> tokio::time::Instant {
    stopped_at.plus(COMEBACK_WATCH)
}

/// 刪掉的通道，它的裝置在 `until` 之前又來了嗎：資料列已經不在，它的金鑰會被拒，`refused` 收得到（刪除之前就開始聽）。
/// Whether the device of a deleted tunnel tries again before `until`: its row is gone, so its key is refused and turns
/// up in `refused` (listened to from before the delete).
pub async fn comes_back(tunnel: &Tunnel, refused: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>, until: tokio::time::Instant) -> bool {
    use tokio::sync::broadcast::error::RecvError;
    let key = crate::ssh::tunnel_keys::bare(&tunnel.key);
    let tried = async {
        loop {
            match refused.recv().await {
                Ok(k) if *k == *key => return true,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return false,
            }
        }
    };
    tokio::time::timeout_at(until, tried).await.unwrap_or(false)
}

/// 改名的第二段：舊服務的停止腳本跑在**新**連線上（舊的會斷，我們不在它上面）。確認這條通道只剩新服務的連線、它帶著 port，
/// 而且之後沒有別的又冒出來（還有東西在重啟舊的）。
/// Relabel phase 2: the stop scripts run over the new connection. Confirm that only the new service's connections are left
/// on the tunnel, that it carries the port, and that nothing else comes back (something still restarting the old service).
pub async fn finish_relabel(tunnel: &Tunnel, mut prepared: Prepared, replacement: &crate::gateway::Replacement) -> Removal {
    // 停掉舊服務的前一刻才讓它不再有資格帶通道，而且只在帶著的確實是新裝的服務時才停：不是的話舊服務還要（或可能要）帶著
    // 通道，什麼都不停（它的檔案已經拿掉了，但程序還在跑；新服務裝著，之後會自己接手）。沒有停止腳本可跑（清理的準備沒成）=
    // 舊服務不會被停，當然也不動它的資格。
    // The older service stops being eligible only at the moment it is stopped, and it is stopped only when the connection
    // carrying the tunnel really is the new service's. Otherwise it still carries (or may have to carry) the tunnel and
    // nothing is stopped: its files are gone but its process runs on, and the new service is installed and takes over by
    // itself later. No stop script to run (the cleanup could not be prepared) = the older service will not be stopped, so
    // it stays eligible.
    if prepared.pending.is_empty() || !replacement.start_removal() {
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
    let until = async |others: bool, limit: Duration| {
        let deadline = tokio::time::Instant::now().plus(limit);
        while replacement.others() != others && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        replacement.others() == others
    };
    // 停止腳本一個都沒啟動 = 沒有東西要等；等著只會讓還好好的舊服務多沒資格一陣子。/ No stop script started: nothing to wait for,
    // and waiting would only keep a healthy older service ineligible.
    let stopped = until(false, if launched { DROP_WAIT } else { Duration::ZERO }).await;
    let came_back = stopped && until(true, COMEBACK_WATCH).await;
    let handed_over = stopped && replacement.carrier() == crate::gateway::Carrier::New;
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
            left_at: None,
            left_from: None,
        }
    }

    #[test]
    fn step_lines_say_where_a_timed_out_script_stopped() {
        let clocked = "TELEPY|step|sudo|100.50\nTELEPY|step|crontab|100.75\r\nTELEPY|found|cron|x\nTELEPY|step|Docker|103.75\nTELEPY|step|end|104.00\n";
        assert_eq!(step_times(clocked), vec![("crontab".to_string(), 3.0), ("sudo".to_string(), 0.25), ("Docker".to_string(), 0.25)]);
        assert_eq!((parse_items(clocked).len(), last_step(clocked).as_deref()), (1, Some("end")), "the clock is for the log only");
        let out = "TELEPY|platform|Darwin|gil root=0\nTELEPY|step|launchd|\nTELEPY|found|launchd|/x.plist\nTELEPY|step|docker|\r\n";
        assert_eq!(step_times(out), Vec::new());
        assert_eq!(last_step(out).as_deref(), Some("docker"));
        assert!(parse_items(out).iter().all(|i| i.kind != "step"));
        assert_eq!(parse_items(out).len(), 2);
        assert_eq!(last_step("TELEPY|platform|Linux|x\n"), None);
        assert_eq!(last_step("TELEPY|step|Docker|1\nTELEPY|step|"), None, "it was past Docker");
        assert_eq!(timeout_message(90, Some("docker")), "timed out after 90 s while looking at docker on the device");
        assert_eq!(timeout_message(90, None), "timed out after 90 s");
        assert_eq!(dropped_message(Some("docker")), "the connection to the device dropped while Telepy was looking at docker");
        assert_eq!(dropped_message(None), "the connection to the device dropped before Telepy had looked");
    }

    #[test]
    fn only_a_look_that_broke_off_is_worth_another_try() {
        let account = |name: &str, error: Option<&str>, interrupted: bool| AccountResult { account: name.into(), platform: None, os: None, items: Vec::new(), error: error.map(Into::into), interrupted };
        let seen = account("root", None, false);
        let refused = account("bob", Some("cannot log in: refused"), false);
        let cut = account("pi", Some("the connection dropped"), true);
        assert_eq!(broke_off(&[seen.clone(), refused.clone()]), None);
        assert_eq!(broke_off(&[seen.clone(), cut.clone(), refused, account("amy", None, true)]).as_deref(), Some("pi: the connection dropped; amy: the look broke off"));
        let p = Prepared { accounts: vec![seen, cut], pending: Vec::new(), logins: Vec::new() };
        assert_eq!(p.unseen().as_deref(), Some("pi: the connection dropped"));
        assert_eq!(p.interrupted().iter().map(|a| a.account.as_str()).collect::<Vec<_>>(), ["pi"]);
        // 舊的紀錄沒有這一欄；看完的不寫出來。/ An older record has no such field; one seen through does not write it.
        let old: AccountResult = serde_json::from_str(r#"{"account":"pi","platform":"posix","os":"Linux","items":[],"error":null}"#).unwrap();
        assert!(!old.interrupted && !serde_json::to_string(&old).unwrap().contains("interrupted"));
    }

    /// 拆之前看得到、之後看不到的帳號：它上面還有沒有東西，不知道，要說出來。一開始就看不到的，從來沒說過它什麼；看到一半斷了、可是已經看到東西的，說過。
    /// 只有一部分沒看成的（Docker 不回答），之前在那一部分看到過東西才算。
    /// An account that was seen before something was taken down and isn't afterwards: whether anything is left there isn't known, and that is said. One that couldn't be
    /// seen to begin with was never spoken for; one whose look broke off after it had found something was. When only one part couldn't be looked at (Docker gives no
    /// answer), it counts if something was found in that part before.
    #[test]
    fn an_account_seen_before_and_not_after_is_named() {
        let seen = |name: &str| AccountResult { account: name.into(), platform: Some(Platform::Posix), os: None, items: Vec::new(), error: None, interrupted: false };
        let not = |name: &str, why: &str| AccountResult { platform: None, error: Some(why.into()), ..seen(name) };
        let cut = AccountResult { platform: Some(Platform::Posix), interrupted: true, ..not("pi", "the connection dropped") };
        let before = [seen("root"), seen("pi"), not("bob", "cannot log in: refused")];
        for (what, after, want) in [
            ("all as before", vec![seen("root"), seen("pi"), not("bob", "cannot log in: refused")], None),
            ("one broke off", vec![seen("root"), cut.clone(), not("bob", "timed out")], Some("pi: the connection dropped")),
            ("one lets nobody in any more, one isn't a login account any more", vec![not("root", "cannot log in: refused")], Some("root: cannot log in: refused; pi: it is not a login account any more")),
            ("more than before", vec![seen("root"), seen("pi"), seen("bob"), seen("amy")], None),
        ] {
            assert_eq!(lost_sight(&before, &after).as_deref(), want, "{what}");
        }
        let with = |kind: &str, what: &str, it: AccountResult| AccountResult { items: vec![Item { kind: kind.into(), what: what.into(), detail: format!("{kind} in {what}") }], ..it };
        let found = |what: &str| with("found", what, seen("pi"));
        let note = |what: &str| with("note", what, seen("pi"));
        // Windows 的腳本這樣說讀程序的兩條路：前一條不通，才走後一條。/ How the Windows script tells of its two ways to read the processes: the second is taken when the first fails.
        const ONE: &str = "could not compile the process reader: x";
        const BOTH: &str = "could not compile the process reader: x; WMI: y";
        assert!(WINDOWS.contains("$ProcNotes.Add('could not compile the process reader: '") && WINDOWS.contains("$ProcNotes.Add('WMI: '") && WINDOWS.contains("$ProcNotes -join '; '"));
        let windows = |said: &str| AccountResult { items: vec![Item { kind: "note".into(), what: "processes".into(), detail: format!("as pi: {said}") }], ..seen("pi") };
        for (what, before, after, want) in [
            ("a container was there, and Docker gives no answer now", found("docker"), note("docker"), Some("pi: note in docker")),
            ("Docker gave no answer before either, and nothing was found in it", note("docker"), note("docker"), None),
            ("another part than the one it was in", found("systemd"), note("docker"), None),
            ("scripts", found("script"), note("scripts"), Some("pi: note in scripts")),
            ("Windows processes, and nothing can read them now", found("process"), windows(BOTH), Some("pi: as pi: could not compile the process reader: x; WMI: y")),
            ("Windows processes, one way to read them failing and the other seeing them", found("process"), windows(ONE), None),
            ("the same as always, and now the other fails too", AccountResult { items: [found("process").items, windows(ONE).items].concat(), ..seen("pi") }, windows(BOTH), Some("pi: as pi: could not compile the process reader: x; WMI: y")),
            ("a note about what was seen", found("systemd"), note("layout"), None),
            ("it broke off before, with something found already", with("found", "systemd", cut.clone()), not("pi", "timed out"), Some("pi: timed out")),
            ("it broke off before, and is seen now", with("found", "systemd", cut.clone()), seen("pi"), None),
        ] {
            assert_eq!(lost_sight(&[before], &[after]).as_deref(), want, "{what}");
        }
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
        // 刪除用的是啟動腳本裡的那一支，整支放進去了。/ The delete has the launcher's own function, all of it.
        let pins = crate::device_install::conf::forget_pins();
        assert!(pins.starts_with("\nforget_pins() {\n") && pins.ends_with("\n}\n") && pins.contains("PINS=gone"), "{pins}");
        assert!(sh.contains(pins) && !sh.contains("# @@telepy_"), "{sh}");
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
            "{helpers}\n{note_kh}SUDO=\nHOME=/nonexistent\nfor l in {m} {w} {o} {p}; do if fwd_any \"$l\" && line_is_mine \"$l\"; then echo mine; else echo no; fi; done\n\
             dial_ports {o}\nOLD_KH=$NL\nKEEP_ID=\nnote_kh {m}\nnote_kh '--known-hosts \"/srv/production telepy.kh\"'\nprintf '%s' \"$OLD_KH\" | grep . | sed 's/^/kh:/'\n\
             if uses_key {q} && fwd_any {q}; then echo quoted-mine; fi\ndial_ports {q}\nkey_paths {w}\n",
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
        // 一個路徑一行，空白是路徑的一部分：拆開會去刪 `/srv/production`。/ One path a line, a space is part of it: split, `/srv/production` would go.
        assert_eq!(lines[5..7], ["kh:/root/.ssh/telepy-k7m2q9xd.known_hosts", "kh:/srv/production telepy.kh"], "{text}");
        assert_eq!((lines[7], lines[8]), ("quoted-mine", "24242"), "{text}");
        assert!(lines[9..].contains(&key.display().to_string().as_str()), "{text}");
    }

    /// 不逐字讀就能說「不是這條的」的（crontab 行、一整個資料夾的檔案），跟逐字讀完的答案一樣：快篩只能少做事，不能改變結論。
    /// `plain_line` / `worth_reading` 換成「每一個都要讀」再跑一次來比；也確認它們真的有省到（平常的行與檔案不必讀）。
    /// What is told without reading it word by word (crontab lines, a folder of files) gets the answer a full reading
    /// gives: a quick look may only save work, never change the outcome. Compared with `plain_line` / `worth_reading`
    /// replaced by "read them all"; and they do save something (ordinary lines and files are not read).
    #[test]
    fn a_quick_look_never_changes_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display().to_string();
        let write = |name: &str, text: &str| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write("key", "private");
        write("key.pub", "ssh-ed25519 AAAAC3Nza+/= pi@box\n");
        let run_it = format!("ssh -N -p 24242 -i {d}/key -R 0:localhost:22 telepy@here");
        // (行, 留下來嗎, 要逐字讀嗎) / (the line, does it stay, does it have to be read word by word)
        let table = [
            ("# m h dom mon dow command".to_string(), true, false),
            ("# don't touch the \"nightly\" job".to_string(), true, false),
            ("*/5 * * * * /usr/bin/check-wan.sh >/dev/null 2>&1".to_string(), true, false),
            ("0 3 * * 1 echo 'a b' \\; reboot".to_string(), true, false),
            ("PATH=/usr/bin:/bin".to_string(), true, false),
            ("0 4 * * * /usr/bin/backup --recursive /srv".to_string(), true, false),
            ("0 4 * * * rsync -aR /srv nas:/srv".to_string(), true, true),
            ("0 4 * * * $HOME/bin/tidy".to_string(), true, true),
            (format!("@reboot {d}/run ours.sh"), true, true),
            (format!("@reboot \"{d}/run ours.sh\""), false, true),
            (format!("@reboot {d}/run\\ ours.sh &"), false, true),
            // 引號開在字中間、裡面又有空白：完整讀取也接不起來，所以留著。/ Quotes that open inside a word around a space: a
            // full reading does not put it together either, so the line stays.
            (format!("@reboot {d}/r'un ours'.sh"), true, true),
            (format!("@reboot sh -c 'sleep 5; exec {d}/loop.sh'"), false, true),
            (format!("@reboot {d}/lo\\op.sh"), false, true),
            (format!("@reboot {d}/loop.sh.bak"), true, true),
            ("@reboot ~/loop.sh".to_string(), false, true),
            ("@reboot ${HOME}/loop.sh".to_string(), false, true),
            (format!("@reboot {run_it}"), false, true),
            (format!("@reboot {}", run_it.replace("-R", "-\"R\"")), false, true),
            (format!("@reboot {}", run_it.replace("-R", "-'NR'")), false, true),
            (format!("@reboot {}", run_it.replace("24242", "2222")), true, true),
            (format!("@reboot telepy-carrier tunnel --server here:24242 --identity {d}/key --forward 0:localhost:22"), false, true),
        ];
        let files = [
            ("init/dnsmasq", "#!/bin/sh /etc/rc.common\nUSE_PROCD=1\nstart_service() { procd_set_param command /usr/sbin/dnsmasq -k; }\n".to_string(), false, false),
            ("init/ours here", format!("#!/bin/sh\n{run_it}\n"), true, true),
            ("init/through the launcher", format!("#!/bin/sh\nprocd_set_param command {d}/telepy-k7m2q9xd.sh\n"), true, true),
            ("init/backup", format!("#!/bin/sh\nscp -i {d}/key x nas:\n"), false, true),
        ];
        write("telepy-k7m2q9xd.sh", "#!/bin/sh\nexec telepy-launch\n");
        write("telepy-k7m2q9xd.install", &format!("FORMAT=2\nINSTALL_ID=k7m2q9xd\nKEY={d}/key\nGATEWAY_PORT=24242\nGATEWAY_HOST=here\nGATEWAY_USER=telepy\nFORWARD=localhost:22\n"));
        for (name, text, ..) in &files {
            write(name, text);
        }
        std::fs::create_dir_all(dir.path().join("init/a folder")).unwrap();
        write("table", &table.iter().map(|(line, ..)| format!("{line}\n")).collect::<String>());

        let ctx = Context { install_id: None, gateway_port: "24242".into(), gateway_keys: Vec::new(), old_install: None };
        let sh = render(Platform::Posix, &tunnel(), Mode::Survey, &ctx);
        let helpers = &sh[..sh.find("\nOS=$(uname").expect("helpers end before the first command")];
        let run = |shell: &str, change: &str| -> Vec<String> {
            let test = format!(
                "{helpers}\nSUDO=\nHOME={h}\nowner_home() {{ printf '%s' \"$HOME\"; }}\nRUNNERS=\"$NL{d}/run ours.sh$NL{d}/loop.sh$NL\"\n{change}\n\
                 keep_lines \"$(cat {h}/table)\" {h} | sed 's/^/kept:/'\n\
                 found=$(worth_reading {h}/init/* {h}/nothing-*)\nlines_on\nfor f in $found; do lines_off; echo \"read:${{f##*/}}\"; has_port \"$f\" && echo \"ours:${{f##*/}}\"; done\nlines_off\n\
                 while IFS= read -r l; do plain_line \"$l\" || printf 'full:%s\\n' \"$l\"; done < {h}/table\n",
                h = sh_quote(&d),
            );
            let out = std::process::Command::new(shell).arg("-c").arg(&test).output().unwrap();
            assert!(out.stderr.is_empty(), "{shell}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
        };
        let of = |lines: &[String], kind: &str| lines.iter().filter_map(|l| l.strip_prefix(kind)).map(str::to_string).collect::<Vec<_>>();
        for shell in ["/bin/sh", "/bin/bash", "/bin/dash"].into_iter().filter(|s| std::path::Path::new(s).exists()) {
            let quick = run(shell, "");
            let full = run(shell, "plain_line() { return 1; }\nworth_reading() { printf '%s\\n' \"$@\"; }");
            for kind in ["kept:", "ours:"] {
                assert_eq!(of(&quick, kind), of(&full, kind), "{shell}: {kind}");
            }
            assert_eq!(of(&quick, "kept:"), table.iter().filter(|(_, stays, _)| *stays).map(|(l, ..)| l.clone()).collect::<Vec<_>>(), "{shell}");
            assert_eq!(of(&quick, "full:"), table.iter().filter(|(.., read)| *read).map(|(l, ..)| l.clone()).collect::<Vec<_>>(), "{shell}: the lines read word by word");
            let named = |want: fn(&(&str, String, bool, bool)) -> bool| files.iter().filter(|f| want(f)).map(|f| f.0.trim_start_matches("init/").to_string()).collect::<std::collections::BTreeSet<_>>();
            let set = |kind: &str| of(&quick, kind).into_iter().collect::<std::collections::BTreeSet<_>>();
            assert_eq!((set("ours:"), set("read:")), (named(|f| f.2), named(|f| f.3)), "{shell}");
        }
    }

    /// 路徑裡的空白、glob、引號裡的指令、設定檔、crontab 行裡啟動的腳本：從讀出來到判斷完，都還是同一個路徑、同一台伺服器。
    /// A space in a path, a glob, a command in quotes, a settings file, the script a crontab line starts: from the
    /// reader to the verdict it stays one path and one server.
    #[test]
    fn a_path_stays_whole_from_the_text_to_the_verdict() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display().to_string();
        let w = |name: &str, text: &str| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let ours = "ssh-ed25519 AAAAC3Nza+/= pi@box\n";
        for (key, public) in [("deploy secondary", ours), ("deploy", "ssh-ed25519 AAAAC3another x\n"), ("telepy_tunnel_ed25519", ours), ("keys B/k", ours)] {
            w(key, "private");
            w(&format!("{key}.pub"), public);
        }
        w("sh-c.service", &format!("[Service]\nExecStart=/bin/sh -c \"exec ssh -p 2200 -R 4242:localhost:22 -i {d}/telepy_tunnel_ed25519 telepy@other\"\n"));
        w("own.service", &format!("[Service]\nExecStart=/bin/sh -c \"exec ssh -p 24242 -R 4242:localhost:22 -i {d}/telepy_tunnel_ed25519 telepy@here\"\n"));
        w("backup.sh", &format!("ssh -i {d}/telepy_tunnel_ed25519 backup@nas snapshot\nssh -qi {d}/telepy_tunnel_ed25519 backup@nas\n"));
        w("rsync.sh", &format!("rsync -aR -e 'ssh -i {d}/telepy_tunnel_ed25519' /srv backup@nas:/s/\nautossh -M 0 -NT -i {d}/telepy_tunnel_ed25519 -L 15432:localhost:5432 u@db\n"));
        w("ipv6.sh", &format!("ssh -i {d}/telepy_tunnel_ed25519 -p 24242 -NR [::1]:0:localhost:22 telepy@here\n"));
        w("jump.sh", &format!("ssh -i {d}/telepy_tunnel_ed25519 -o ProxyCommand='ssh -qp 24242 -W %h:%p jump' -p 2222 -NR 0:localhost:22 telepy@other\n"));
        w("rsync-variable.sh", &format!("src=$1\nrsync -aR -e 'ssh -i {d}/telepy_tunnel_ed25519' $src/ backup@nas:/s/\nrsync -R $1 $2\nrsync -e 'ssh -p 24242 -i {d}/telepy_tunnel_ed25519' -R \"$NAS:/srv/data\" /backup/\n"));
        w("positional.sh", &format!("exec ssh -p 24242 -i {d}/telepy_tunnel_ed25519 -NR \"$1\" telepy@here\n"));
        w("variables.sh", &format!("sshPort=2222\nKEY={d}/telepy_tunnel_ed25519\nexec ssh -p \"$sshPort\" -i \"$KEY\" -NR 0:localhost:22 telepy@other\n"));
        // 金鑰的每一種寫法都過得了 has_port 的快篩；沒有任何一種的檔案不逐字讀。
        // Every spelling of a key gets past has_port's quick look; a file with none of them is not read word by word.
        w(".ssh/id_ed25519", "private");
        w(".ssh/id_ed25519.pub", ours);
        let spelled = [
            ("glued", format!("ssh -p 24242 -NTi{d}/telepy_tunnel_ed25519 -R 0:localhost:22 telepy@here")),
            ("after a quote", format!("run ssh -p 24242 '-i' '{d}/telepy_tunnel_ed25519' '-R' '0:localhost:22' telepy@here")),
            ("ssh's option in any case", format!("ssh -p 24242 -o IDENTITYFILE={d}/telepy_tunnel_ed25519 -o 'RemoteForward 0 localhost:22' telepy@here")),
            ("the built-in client's", format!("telepy-carrier tunnel --identity={d}/telepy_tunnel_ed25519 --server here:24242 --forward 0:localhost:22")),
            ("a variable of a script", format!("SSH_KEY_FILE={d}/telepy_tunnel_ed25519\nexec tunnel --server here:24242 --forward 0:localhost:22")),
            ("a mount", format!("docker run -v {d}/telepy_tunnel_ed25519:/id_rsa:ro -e SSH_REMOTE_PORT=24242 -e SSH_TUNNEL_HOST=localhost img")),
            ("the account's default key", "ssh -p 24242 -NR 0:localhost:22 telepy@here".to_string()),
            ("only its number", "ssh -NR40001:localhost:22 telepy@here".to_string()),
        ];
        for (name, text) in &spelled {
            w(&format!("spelled/{name}"), &format!("#!/bin/sh\n{text}\n"));
        }
        w("unrelated.init", "#!/bin/sh /etc/rc.common\nSTART=60\nstart_service() {\n\tprocd_open_instance dnsmasq-init\n\tprocd_set_param command /usr/sbin/dnsmasq -C /var/etc/dnsmasq.conf -k -r --pidfile /run/d.pid --forward-max 10\n\tprocd_close_instance\n}\n");
        w("program", &"\n".repeat(2 << 20));
        w("keys B/there.kh", "gw ssh-ed25519 AAAAC3there\n");
        w("keys B/here.kh", "gw ssh-ed25519 AAAAC3here\n");
        for (id, kh) in [("a2b3c4d5", "there.kh"), ("a2b3c4d6", "here.kh")] {
            w(&format!("keys B/telepy-{id}.sh"), "#!/bin/sh\n");
            w(&format!("keys B/telepy-{id}.install"), &format!("FORMAT=1\nINSTALL_ID={id}\nCLIENT=builtin\nKEY={d}/keys B/k\nKNOWN_HOSTS={d}/keys B/{kh}\nGATEWAY_HOST=gw\nGATEWAY_PORT=24242\nGATEWAY_USER=telepy\nFORWARD=localhost:22\n"));
        }
        let ctx = Context { install_id: Some("k7m2q9xd".into()), gateway_port: "24242".into(), gateway_keys: vec!["AAAAC3here".into()], old_install: None };
        let sh = render(Platform::Posix, &tunnel(), Mode::Survey, &ctx);
        let helpers = &sh[..sh.find("\nOS=$(uname").expect("helpers end before the first command")];
        let key = |text: &str| format!("uses_key {} && echo yes || echo no", sh_quote(text));
        let file = |name: &str| format!("has_port {} >/dev/null && echo yes || echo no", sh_quote(&format!("{d}/{name}")));
        // 一行 crontab / rc.local 有沒有啟動這條通道的腳本（`RUNNERS` 裡的 `keys B/run me.sh`）。
        // Does a crontab / rc.local line start this tunnel's runner (`keys B/run me.sh` in `RUNNERS`)?
        let starts = |line: &str| format!("starts_runner {} {} && echo yes || echo no", sh_quote(&line.replace("{d}", &d)), sh_quote(&d));
        let program = |name: &str| format!("is_program {} && echo yes || echo no", sh_quote(&format!("{d}/{name}")));
        let read_word_by_word = |name: &str| format!("( ssh_facts() {{ : > \"$HOME/read\"; }}; rm -f \"$HOME/read\"; has_port {}; [ -e \"$HOME/read\" ] && echo yes || echo no )", sh_quote(&format!("{d}/{name}")));
        let mut cases = vec![
            (read_word_by_word("unrelated.init"), "no", "nothing in it could be a key, a forward or this port"),
            (read_word_by_word("backup.sh"), "yes", "(what the line above counts)"),
            (key(&format!("ssh -i '{d}/deploy secondary'")), "yes", "a key with a space in its name"),
            (key(&format!("ssh -i {d}/deploy")), "no", "another key, although the remembered one starts the same"),
            (key(&format!("ssh -i {d}/telepy_tunnel_*19")), "yes", "a glob a crontab's shell expands"),
            (key("ssh -i ~/telepy_tunnel_*19"), "yes", "the same from the home"),
            (file("sh-c.service"), "no", "sh -c to another server's port"),
            (file("own.service"), "yes", "sh -c to this one"),
            (program("program"), "yes", "too large to be the script a parent process runs"),
            (program("own.service"), "no", "small enough to be looked into"),
            (file("backup.sh"), "no", "the tunnel's key used for something else than a tunnel"),
            (file("rsync.sh"), "no", "rsync's -R and a -L are no reverse tunnel"),
            (format!("KEY_ELSEWHERE=; has_port {}; echo \"${{KEY_ELSEWHERE:+kept}}\"", sh_quote(&format!("{d}/backup.sh"))), "kept", "and the key such a script uses stays"),
            (file("ipv6.sh"), "yes", "an IPv6 address to bind"),
            (file("jump.sh"), "no", "another server, a jump host on this one's port"),
            (file("positional.sh"), "yes", "a forward given as the script's argument"),
            (file("rsync-variable.sh"), "no", "rsync -R of a variable is no forward"),
            (file("variables.sh"), "no", "another server's port in a variable"),
            (file("keys B/telepy-a2b3c4d5.sh"), "no", "a launcher whose settings pin another server"),
            (file("keys B/telepy-a2b3c4d6.sh"), "yes", "a launcher whose settings pin this one"),
            (starts(r"@reboot {d}/keys\ B/run\ me.sh"), "yes", "a runner's path with its spaces escaped"),
            (starts(r"@reboot sh ~/keys\ B/'run me.sh' >/dev/null 2>&1"), "yes", "~, and quotes around part of it"),
            (starts(r#"@reboot nohup "$HOME/keys B/run me.sh" &"#), "yes", "$HOME in quotes"),
            (starts(r#"*/5 * * * * "${HOME}"/keys\ B/run\ me.sh"#), "yes", "${HOME}"),
            (starts(r"/bin/sh -c '~/keys\ B/run\ me.sh' &"), "yes", "a command in quotes (rc.local)"),
            (starts(r#"@reboot r="{d}/keys B/run me.sh"; exec "$r""#), "yes", "a variable holding it"),
            (starts(r"su -l -c '$HOME/keys\ B/run\ me.sh' deploy &"), "no", "another account's $HOME"),
            (starts(r#"@reboot HOME=/srv; s="$HOME/keys B/run me.sh"; exec "$s""#), "no", "a HOME of its own"),
            (format!("[ \"$(keep_lines \"$(printf 'HOME=/srv\\n@reboot \"$HOME/keys B/run me.sh\"\\n')\" {q} | grep -c .)\" = 2 ] && echo yes || echo no", q = sh_quote(&d)), "yes", "a table with a HOME of its own keeps its lines"),
            (starts(r"su -c '{d}/keys\ B/run\ me.sh' pi &"), "yes", "in full, whoever runs it"),
            (starts(r"# @reboot ~/keys\ B/run\ me.sh"), "yes", "a comment is read like any text"),
            (starts(r"@reboot {d}/keys B/run me.sh"), "no", "unquoted, the line runs another file"),
            (starts(r"@reboot ~/keys\ B/run\ me.sh.bak"), "no", "a longer path"),
            (starts(r"@reboot /backup{d}/keys\ B/run\ me.sh"), "no", "the same name in another folder"),
            (starts(r#"@reboot true >> "{d}/keys B/run me.sh.log" 2>&1"#), "no", "a log named after it"),
        ];
        cases.extend(spelled.iter().map(|(name, _)| (file(&format!("spelled/{name}")), "yes", *name)));
        let test = format!("{helpers}\nSUDO=\nHOME={}\nRUNNERS=$NL{}$NL\n{}\n", sh_quote(&d), sh_quote(&format!("{d}/keys B/run me.sh")), cases.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join("\n"));
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&test).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got.len(), cases.len(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        for ((_, want, why), got) in cases.iter().zip(&got) {
            assert_eq!(got, want, "{why}\n{text}{}", String::from_utf8_lossy(&out.stderr));
        }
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
        // 容器掛的 known_hosts 在有空白的資料夾裡。/ A container's mounted known_hosts in a folder with a space.
        std::fs::create_dir_all(dir.path().join("My Tunnels")).unwrap();
        w("My Tunnels/there.kh", "[b.example]:24242 ssh-ed25519 AAAAC3there\n");
        w("My Tunnels/here.kh", "[a.example]:24242 ssh-ed25519 AAAAC3here\n");
        // iCloud Drive 的資料夾名字裡有 ~（不是家目錄）。/ An iCloud Drive folder has ~ in its name (not a home).
        std::fs::create_dir_all(dir.path().join("com~apple~CloudDocs")).unwrap();
        w("com~apple~CloudDocs/there.kh", "[b.example]:24242 ssh-ed25519 AAAAC3there\n");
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
            (format!("\"SSH_REMOTE_PORT=24242\"\n\"{d}/My Tunnels/there.kh\":/known_hosts"), "other", "a container's mount with a space in its path, another server's keys"),
            (format!("\"SSH_REMOTE_PORT=24242\"\n\"{d}/My Tunnels/here.kh\":/known_hosts"), "no", "a container's mount with a space in its path, this gateway's key"),
            (format!("\"SSH_REMOTE_PORT=24242\"\n\"{d}/com~apple~CloudDocs/there.kh\":/known_hosts"), "other", "a ~ inside a path is part of a name"),
            (ssh(&format!("-o \"UserKnownHostsFile={d}/there.kh\t{d}/there2.kh\""), "24242", "b.example"), "other", "files in one option apart by a tab"),
            (ssh(&format!("-o UserKnownHostsFile=\t{d}/there.kh"), "24242", "b.example"), "other", "a tab before the file"),
            (carrier(&format!("--known-hosts {d}/bare.k*"), "b.example"), "other", "a crontab's glob, as its shell expands it"),
            (ssh(&format!("-o UserKnownHostsFile=/dev/null \t{d}/there.kh"), "24242", "b.example"), "other", "a process line: files apart by a space and a tab"),
            (format!("1 3 * * * ssh -i {d}/key -o UserKnownHostsFile={d}/there.kh\t-o BatchMode=yes -p 24242 -NR 0:localhost:22 telepy@b.example"), "other", "the next option after a tab is not a file"),
            (ssh(&format!("-o 'UserKnownHostsFile=\t\"{d}/there.kh\"'"), "24242", "b.example"), "other", "a tab before the file in quotes"),
            (carrier(&format!("--known-hosts \t{d}/there.kh"), "b.example"), "other", "the built-in client: blanks before the file"),
            (ssh(&format!("{}\t-o HostKeyAlias=telepy-b.example-24242\t-o BatchMode=yes", kh("shared.kh")), "24242", "b.example"), "other", "a tab after the alias"),
            (ssh(&format!("{} -o \"HostKeyAlias=\ttelepy-b.example-24242\"", kh("shared.kh")), "24242", "b.example"), "other", "a tab before the alias"),
            (format!("KNOWN_HOSTS=\"{d}/there.kh\"\ndocker run -d -v \"$KEY_FILE\":/id_rsa:ro -v \"$KNOWN_HOSTS\":/known_hosts:ro -e SSH_REMOTE_PORT=24242 img\n"), "other", "a downloaded docker script's mount, named by a variable"),
            (format!("\"SSH_REMOTE_PORT=24242\"\n\"DESC=x\\n{d}/here.kh:/known_hosts\"\n\"{d}/My Tunnels/there.kh\":/known_hosts"), "other", "an environment entry is never a mount")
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
             if foreign {tabbed} \"$HOME\" {dir}; then echo tabbed-other; else echo tabbed-here; fi\n\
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
            tabbed = sh_quote(&format!("ssh -i {d}/key -o \"UserKnownHostsFile=/dev/null\t./there.kh\" -p 24242 -NR 0:localhost:22 telepy@b.example\n")),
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
                // 引號裡的選項：tab 後面的相對路徑也是一個檔。/ The option in quotes: a relative path after a tab is a file too.
                "tabbed-other",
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
        assert_eq!(String::from_utf16(&units).unwrap(), format!("{UTF8_OUTPUT}Write-Output 'é'"), "it answers in UTF-8");
        let posix = launch_command(Platform::Posix, "/tmp/telepy-stop-7.ab'c");
        assert!(posix.starts_with("P='/tmp/telepy-stop-7.ab'\\''c';"), "{posix}");
        assert!(posix.contains("setsid") && posix.contains("nohup") && posix.contains("systemd-run"));
        // BusyBox（OpenWrt）沒有 setsid / nohup：start-stop-daemon，再不然背景子 shell。/ BusyBox: start-stop-daemon, else a background subshell.
        assert!(posix.contains("start-stop-daemon -b -S -x /bin/sh") && posix.contains("launched|subshell"), "{posix}");
        assert_eq!(order_accounts(&["pi".into(), "root".into(), "pi".into()]), vec!["root".to_string(), "pi".to_string()]);
    }

    /// Windows 清除的比對（`remove_tunnel.ps1`）用真的 pwsh 跑（`PWSH=<pwsh 的路徑>` 才跑）：精靈自己的腳本和它的 ssh
    /// 是這條通道的；長得像的別的東西都不是（codex 審查的反例）。
    /// The Windows clean-up's matching (`remove_tunnel.ps1`) in a real pwsh (only with `PWSH=<path to pwsh>`): the
    /// wizard's own script and its ssh are this tunnel's; lookalikes are not (the counter-examples from a review).
    #[test]
    fn the_windows_cleanup_takes_only_this_tunnels_things() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        let home = std::env::temp_dir().join(format!("telepy-win-match-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let (blob, gw) = ("AAAAC3NzaC1lZDI1NTE5AAAAIDeviceKeyForTheLab", "AAAAC3NzaC1lZDI1NTE5AAAAIGatewayHostKeyLab");
        // 這個帳號的預設金鑰就是通道的金鑰（精靈的 ssh-keygen 做的）。/ The account's default key is the tunnel's.
        std::fs::write(home.join(".ssh/id_ed25519"), "private\n").unwrap();
        std::fs::write(home.join(".ssh/id_ed25519.pub"), format!("ssh-ed25519 {blob} me@box\n")).unwrap();
        std::fs::write(home.join(".ssh/telepy-i2345678.known_hosts"), format!("telepy-127.0.0.1-24981 ssh-ed25519 {gw}\n")).unwrap();
        std::fs::write(home.join(".ssh/other.known_hosts"), "telepy-127.0.0.1-24981 ssh-ed25519 AAAAOtherServer\n").unwrap();
        let keys = vec![format!("ssh-ed25519 {gw}")];
        let wizard = crate::scripts::render_script("powershell", &crate::scripts::ScriptContext {
            host_friendly_name: "win-lab", server_domain: "127.0.0.1", ssh_host: "127.0.0.1", reverse_port: 1024, ssh_port: 22,
            reverse_server_ssh_port: "24981", username: "tpdev", key_path: None, telepy_public_key: None,
            gateway_host_keys: &keys, ws: None, install_id: "i2345678",
        }).unwrap().0;
        std::fs::write(home.join("telepy-tunnel.ps1"), &wizard).unwrap();
        // 精靈指定了金鑰、路徑裡有空白和 '（codex 審查的例子）。/ The wizard naming a key whose path has a space and a '.
        let quoted_dir = home.join("Lab Keys/O'Brien");
        std::fs::create_dir_all(&quoted_dir).unwrap();
        std::fs::write(quoted_dir.join("id_ed25519"), "private\n").unwrap();
        std::fs::write(quoted_dir.join("id_ed25519.pub"), format!("ssh-ed25519 {blob} me@box\n")).unwrap();
        let quoted_key = quoted_dir.join("id_ed25519").display().to_string();
        let named = crate::scripts::render_script("powershell", &crate::scripts::ScriptContext {
            host_friendly_name: "win-lab", server_domain: "127.0.0.1", ssh_host: "127.0.0.1", reverse_port: 1024, ssh_port: 22,
            reverse_server_ssh_port: "24981", username: "tpdev", key_path: Some(&quoted_key), telepy_public_key: None,
            gateway_host_keys: &keys, ws: None, install_id: "i2345678",
        }).unwrap().0;
        std::fs::write(home.join("telepy-tunnel-7.ps1"), &named).unwrap();
        let from_env = crate::scripts::render_script("powershell", &crate::scripts::ScriptContext {
            host_friendly_name: "win-lab", server_domain: "127.0.0.1", ssh_host: "127.0.0.1", reverse_port: 1024, ssh_port: 22,
            reverse_server_ssh_port: "24981", username: "tpdev", key_path: Some("$env:USERPROFILE/Lab Keys/O'Brien/id_ed25519"), telepy_public_key: None,
            gateway_host_keys: &keys, ws: None, install_id: "i2345678",
        }).unwrap().0;
        std::fs::write(home.join("telepy-tunnel-8.ps1"), &from_env).unwrap();
        std::fs::write(home.join("backup.cmd"), "ssh -L 1024:localhost:5432 db\n").unwrap();
        let key = home.join(".ssh/id_ed25519");
        std::fs::write(home.join("scp-notes.ps1"), format!("scp -i {} notes.txt db:\n", key.display())).unwrap();
        std::fs::write(home.join("photos.cmd"), format!("scp -r -i {} photos db:\n", key.display())).unwrap();
        std::fs::create_dir_all(home.join("John Smith")).unwrap();
        std::fs::write(home.join("John Smith/telepy-x.known_hosts"), format!("telepy-127.0.0.1-24981 ssh-ed25519 {gw}\n")).unwrap();
        std::fs::write(home.join("old.ps1"), "ssh -NR 1024:localhost:22 telepy@127.0.0.1\n").unwrap();
        // 同一把金鑰的另一台伺服器：別的 port，或同一個 port 但釘的是別人的主機金鑰。/ The same key to another server:
        // another port, or this port with another server's host key pinned.
        let other_kh = home.join(".ssh/other.known_hosts");
        let gw_kh = home.join(".ssh/telepy-i2345678.known_hosts");
        let k = key.display();
        std::fs::write(home.join("other-port.ps1"), format!("ssh -i {k} -p 2222 -NR *:0:localhost:22 telepy-abc@other.example\n")).unwrap();
        std::fs::write(home.join("other-tab.ps1"), format!("$port = '2222'\nssh\t-i\t{k}\t-p\t$port\t-NR\t*:0:localhost:22 telepy-abc@other.example\n")).unwrap();
        for (name, port) in [("other.cmd", 2222), ("mine.cmd", 24981)] {
            std::fs::write(home.join(name), format!("@echo off\r\n:loop\r\nssh -i \"{k}\" ^\r\n  -p {port} ^\r\n  -NR 0:localhost:22 telepy-abc@h >>C:\\t.log 2>&1\r\ngoto loop\r\n")).unwrap();
        }
        std::fs::write(home.join("other-pin.ps1"), format!("ssh -i {k} -p 24981 -o UserKnownHostsFile={} -o HostKeyAlias=telepy-127.0.0.1-24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", other_kh.display())).unwrap();
        std::fs::write(home.join("this-pin.ps1"), format!("ssh -i {k} -p 24981 -o UserKnownHostsFile={} -o HostKeyAlias=telepy-127.0.0.1-24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", gw_kh.display())).unwrap();
        // 這台改過 SSH port：舊的 -p，但釘的是這台的主機金鑰 = 這台的。/ This server after an SSH port change: the old -p,
        // this gateway's host key pinned = this server's.
        std::fs::write(home.join("port-changed.ps1"), format!("ssh -i {k} -p 2222 -o UserKnownHostsFile={} -o HostKeyAlias=telepy-127.0.0.1-24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", gw_kh.display())).unwrap();
        // 加入寫的引號形式（Quote-Arg）：`"UserKnownHostsFile=\"…\""`。/ The join's quoted form.
        // alias 沒寫：共用的 known_hosts 裡有這台的金鑰不算數，port 決定。/ No alias: this gateway's key in a shared
        // known_hosts proves nothing, the port decides.
        let shared_kh = home.join(".ssh/shared.known_hosts");
        std::fs::write(&shared_kh, format!("telepy-127.0.0.1-24981 ssh-ed25519 {gw}\nother-alias ssh-ed25519 AAAAOtherServer\n")).unwrap();
        std::fs::write(home.join("shared-no-alias.ps1"), format!("ssh -i {k} -p 2222 -o UserKnownHostsFile={} -NR *:0:localhost:22 telepy-abc@other.example\n", shared_kh.display())).unwrap();
        // 值加引號的寫法。/ The value quoted.
        std::fs::write(home.join("value-quoted.ps1"), format!("ssh -i {k} -p 24981 -o UserKnownHostsFile=\"{}\" -o HostKeyAlias=telepy-127.0.0.1-24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", other_kh.display())).unwrap();
        // 精靈的腳本（不指定金鑰）在這台改過 SSH port 之後：舊的 port 與別名，釘的還是這台的金鑰。/ The wizard's script
        // (no key named) after this server's SSH port changed: the old port and alias, this gateway's key pinned.
        std::fs::write(home.join(".ssh/telepy-p2222xyz.known_hosts"), format!("telepy-127.0.0.1-2222 ssh-ed25519 {gw}\n")).unwrap();
        let old_port = crate::scripts::render_script("powershell", &crate::scripts::ScriptContext {
            host_friendly_name: "win-lab", server_domain: "127.0.0.1", ssh_host: "127.0.0.1", reverse_port: 1024, ssh_port: 22,
            reverse_server_ssh_port: "2222", username: "tpdev", key_path: None, telepy_public_key: None,
            gateway_host_keys: &keys, ws: None, install_id: "p2222xyz",
        }).unwrap().0;
        std::fs::write(home.join("wizard-old-port.ps1"), &old_port).unwrap();
        // 整個選項加引號、路徑有空白。/ The whole option quoted, a space in the path.
        std::fs::write(home.join("John Smith/other.known_hosts"), "telepy-127.0.0.1-24981 ssh-ed25519 AAAAOtherServer\n").unwrap();
        std::fs::write(home.join("spaced-other.ps1"), format!("ssh -i {k} \"UserKnownHostsFile={}\" -o HostKeyAlias=telepy-127.0.0.1-24981 -p 24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", home.join("John Smith/other.known_hosts").display())).unwrap();
        // 舊的 docker 寫法（號碼在環境變數裡）但撥的是另一台的 port。/ The old docker form (the number in the environment)
        // dialling another server's port.
        std::fs::write(home.join("compose-other.yml"), "services:\n  t:\n    environment:\n      SSH_TUNNEL_PORT: 1024\n      SSH_REMOTE_PORT: 2222\n      SSH_MODE: -R\n").unwrap();
        std::fs::write(home.join("join-other.ps1"), format!("ssh -i {k} \"UserKnownHostsFile=\\\"{}\\\"\" -o HostKeyAlias=telepy-127.0.0.1-24981 -p 24981 -NR *:0:localhost:22 telepy-abc@127.0.0.1\n", other_kh.display())).unwrap();
        let mut t = tunnel();
        t.key = format!("ssh-ed25519 {blob} telepy-tunnel");
        t.reverse_port = 1024;
        let ctx = Context { install_id: None, gateway_port: "24981".into(), gateway_keys: vec![gw.into()], old_install: None };
        let rendered = render(Platform::Windows, &t, Mode::Delete, &ctx);
        let (head, _) = rendered.split_once("function Quote([string]$Value)").expect("the matching part ends before Quote");
        let kh = home.join(".ssh/telepy-i2345678.known_hosts");
        let ssh = format!("\"C:\\Windows\\System32\\OpenSSH\\ssh.exe\" -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes -o UserKnownHostsFile={} -o HostKeyAlias=telepy-127.0.0.1-24981 -p 24981 -NR *:0:localhost:22 telepy@127.0.0.1", kh.display());
        let cases = format!(r#"
function T($name, $want, $got) {{ '{{0}} {{1}}' -f $(if ([bool]$got -eq $want) {{ 'ok' }} else {{ 'FAIL' }}), $name }}
$ssh = '{ssh}'
T 'the wizard ssh, mine' $true ((Test-AnyForward $ssh) -and (Test-UsesKeyOrDefault $ssh $true))
T 'the same ssh, another account' $false (Test-UsesKeyOrDefault $ssh $false)
T 'the gateway port only as the forward target' $false (Test-UsesKeyOrDefault 'powershell -Command "Start-Sleep 900; # ssh -o StrictHostKeyChecking=no -p 2222 -NR 0:localhost:24981 telepy@other.example"' $true)
T 'a home folder with a space (the whole argument quoted)' $true (Test-UsesKeyOrDefault ('ssh -o "UserKnownHostsFile={spaced}" -p 24981 -NR *:0:localhost:22 telepy@127.0.0.1') $true)
T 'nothing else uses the key yet' $false $KeyElsewhere.Yes
T 'scp -r with the key is no reverse tunnel' $false (Test-Port (Join-Path $HOME 'photos.cmd'))
T 'an attached -R operand' $true (Test-OwnForward 'ssh -R1024:localhost:22 x')
T 'an attached -R: operand' $true (Test-OwnForward 'ssh -R:1024:localhost:22 x')
T 'ls -R on the other side is no forward' $false (Test-AnyForward "ssh.exe -p 2222 -i C:\k alice@gw ls -R '`$HOME/logs'")
T 'a port set in the environment' $true (Test-AnyForward 'ssh -N -R "%REMOTE_PORT%:localhost:8080" x@h')
T 'a bind address in a variable' $true (Test-OwnForward "@('-R', '`${{B}}:1024:localhost:80')")
T 'PowerShell -Recurse is no -R' $false (Test-AnyForward 'Get-ChildItem -Recurse x')
T 'a quoted key path with a space' $true ((Get-KeyPaths 'ssh -i "C:\My Keys\telepy" -R 0:x') -eq 'C:\My Keys\telepy')
T 'an escaped quoted known_hosts' $true (Test-UsesKeyOrDefault ('ssh "-o" "UserKnownHostsFile=\"{spaced}\"" -p 24981 -NR *:0:localhost:22 telepy@127.0.0.1') $true)
T 'another account by ~ is never ours' $false (Test-UsesKeyFullPath 'ssh -i ~/.ssh/id_ed25519 -p 24981 -NR 0:localhost:22 telepy@127.0.0.1')
T 'another login' $false (Test-UsesKeyOrDefault ('-p 24981 -NR 0:localhost:22 bob@127.0.0.1 -o UserKnownHostsFile={kh}') $true)
T 'pinned to another server' $false (Test-UsesKeyOrDefault ('-o UserKnownHostsFile={other} -p 24981 -NR 0:localhost:22 telepy@127.0.0.1') $true)
T 'an older unpinned Telepy ssh' $true (Test-UsesKeyOrDefault '-o StrictHostKeyChecking=no -p 24981 -NR 0:localhost:22 telepy@127.0.0.1' $true)
T 'a file name with -i is no key option' $false (Get-KeyPaths '-o UserKnownHostsFile=C:\x\telepy-i2345678.known_hosts')
T 'the wizard script' $true (Test-Port (Join-Path $HOME 'telepy-tunnel.ps1'))
T 'the wizard script naming a key with a space and a quote' $true (Test-Port (Join-Path $HOME 'telepy-tunnel-7.ps1'))
T 'the wizard script naming a key from $env:USERPROFILE' $true (Test-Port (Join-Path $HOME 'telepy-tunnel-8.ps1'))
T 'the key in the wizard script''s list' $true ((Get-KeyPaths "`$sshArgs = @('-i', 'C:\O''Brien\id') + `$keepAlive") -eq "C:\O'Brien\id")
T 'a bare key path with a quote in it' $true ((Get-KeyPaths "ssh -i C:\O'Brien\id -R 0:x") -eq "C:\O'Brien\id")
T 'the quote closing an argument is not the path' $true ((Get-KeyPaths "Start-Process ssh '-R 0:x -i ~/.ssh/k'") -eq '~/.ssh/k')
T 'the ssh the wizard script starts, its key quoted' $true (Test-UsesKey ('"C:\Windows\System32\OpenSSH\ssh.exe" -i "{quoted_key}" -o ServerAliveInterval=15 -p 24981 -NR *:0:localhost:22 telepy@127.0.0.1'))
T 'an old script with the number on -R' $true (Test-Port (Join-Path $HOME 'old.ps1'))
T 'a -L script with the same number' $false (Test-Port (Join-Path $HOME 'backup.cmd'))
T 'a script using the key without -R' $false (Test-Port (Join-Path $HOME 'scp-notes.ps1'))
T 'a script that logs in with the key keeps it' $true $KeyElsewhere.Yes
$KeyElsewhere.Yes = $false
T 'another server''s port after a tab, in a variable' $false (Test-Port (Join-Path $HOME 'other-tab.ps1'))
T 'another server''s port in a batch file' $false (Test-Port (Join-Path $HOME 'other.cmd'))
T 'this server''s port in a batch file, the same way' $true (Test-Port (Join-Path $HOME 'mine.cmd'))
T 'the same key to another server: its port' $false (Test-Port (Join-Path $HOME 'other-port.ps1'))
T 'the same key to another server: its pinned host key' $false (Test-Port (Join-Path $HOME 'other-pin.ps1'))
T 'the same key pinned to this gateway' $true (Test-Port (Join-Path $HOME 'this-pin.ps1'))
T 'this server after an SSH port change (its host key pinned)' $true (Test-Port (Join-Path $HOME 'port-changed.ps1'))
T 'the join''s quoted known_hosts of another server' $false (Test-Port (Join-Path $HOME 'join-other.ps1'))
T 'no alias, a shared known_hosts: the port decides' $false (Test-Port (Join-Path $HOME 'shared-no-alias.ps1'))
T 'UserKnownHostsFile="…" of another server' $false (Test-Port (Join-Path $HOME 'value-quoted.ps1'))
T 'the wizard script after an SSH port change (its pin)' $true (Test-Port (Join-Path $HOME 'wizard-old-port.ps1'))
T 'a quoted option with a space, another server''s pin' $false (Test-Port (Join-Path $HOME 'spaced-other.ps1'))
T 'a quoted option with a Windows path' $true ((@(Get-KnownHostsFiles '"UserKnownHostsFile=C:\Users\John\.ssh\other.known_hosts"') -join '|') -eq 'C:\Users\John\.ssh\other.known_hosts')
T 'the join''s escaped quotes give the path alone' $true ((@(Get-KnownHostsFiles '"UserKnownHostsFile=\"C:/Users/John/.ssh/telepy_known_hosts\""') -join '|') -eq 'C:/Users/John/.ssh/telepy_known_hosts')
T 'the old docker form to another server''s port' $false (Test-Port (Join-Path $HOME 'compose-other.yml'))
T 'the other server is noted with its file' $true ($OtherSaid -contains (Join-Path $HOME 'other-port.ps1') + ' (port 2222)')
T 'the key is kept for the other server' $true $KeyElsewhere.Yes
"#, other = home.join(".ssh/other.known_hosts").display(), kh = kh.display(), spaced = home.join("John Smith/telepy-x.known_hosts").display(), quoted_key = quoted_key.replace('\'', "''"));
        let file = home.join("t.ps1");
        std::fs::write(&file, format!("{head}\n{cases}")).unwrap();
        // 跟 Telepy 一樣當 scriptblock 跑（`run_powershell`）：`$script:` 在那裡是另一個範圍。/ Run as a scriptblock, the way
        // Telepy runs it (`run_powershell`): `$script:` is another scope there.
        let run = home.join("run.ps1");
        std::fs::write(&run, format!("& ([scriptblock]::Create([IO.File]::ReadAllText('{}')))\n", file.display())).unwrap();
        let out = std::process::Command::new(&pwsh).args(["-NoProfile", "-File"]).arg(&run).env("HOME", &home).env("USERPROFILE", &home).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert_eq!(text.lines().filter(|l| l.starts_with("ok ")).count(), 47, "{text}{}", String::from_utf8_lossy(&out.stderr));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Windows 的盤點只列出來：`$Survey` 只在盤點時是真的。/ A Windows survey only lists: `$Survey` is true only then.
    #[test]
    fn the_windows_script_only_lists_in_a_survey() {
        let ctx = Context::default();
        assert!(render(Platform::Windows, &tunnel(), Mode::Survey, &ctx).contains("$Survey = $true"));
        assert!(render(Platform::Windows, &tunnel(), Mode::Delete, &ctx).contains("$Survey = $false"));
        // 換連線方式：留下新的，拿掉舊的；刪除時兩者都不設。/ A switch keeps the new install and removes the old one;
        // a delete sets neither.
        let sw = Context { install_id: Some("qwerty23".into()), old_install: Some("asdfgh23".into()), ..ctx.clone() };
        let relabel = render(Platform::Windows, &tunnel(), Mode::Relabel, &sw);
        assert!(relabel.contains("$Relabel = $true") && relabel.contains("$Keep = 'qwerty23'") && relabel.contains("$Install = 'asdfgh23'"), "{relabel}");
        let delete = render(Platform::Windows, &tunnel(), Mode::Delete, &sw);
        assert!(delete.contains("$Relabel = $false") && delete.contains("$Keep = ''") && delete.contains("$Install = 'qwerty23'"));
    }

    #[test]
    fn the_windows_stop_script_runs_in_the_session_when_wmi_refuses() {
        let cmd = launch_command(Platform::Windows, "C:\\Users\\o'b\\AppData\\Local\\Temp\\telepy-stop-7-ab.ps1");
        let b64 = cmd.rsplit(' ').next().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let script = String::from_utf16(&units).unwrap();
        assert!(script.contains("Win32_Process -MethodName Create") && script.contains("-ErrorAction Stop"), "{script}");
        assert!(script.contains("'TELEPY|launched|inline|'"), "{script}");
        assert!(script.contains("-File 'C:\\Users\\o''b\\AppData\\Local\\Temp\\telepy-stop-7-ab.ps1'"), "the path is quoted for PowerShell: {script}");
        assert!(cmd.len() < CMD_LINE_MAX);
    }

    #[test]
    fn long_powershell_goes_through_stdin() {
        let (cmd, input) = powershell_invocation("Write-Output 'short'");
        assert!(input.is_none() && cmd.len() <= CMD_LINE_MAX);
        // 刪通道的 Windows 腳本編碼後放不進 cmd.exe 的一行：走 stdin，指令本身很短。
        // The delete script for Windows does not fit on a cmd.exe line once encoded: stdin, and a short command.
        let ctx = Context { install_id: None, gateway_port: String::new(), gateway_keys: Vec::new(), old_install: None };
        let script = render(Platform::Windows, &tunnel(), Mode::Delete, &ctx);
        assert!(powershell_command(&script).len() > CMD_LINE_MAX, "the case this exists for");
        let (cmd, input) = powershell_invocation(&script);
        assert_eq!(cmd, powershell_stdin_command());
        assert!(cmd.len() < 4000, "{}", cmd.len());
        let input = String::from_utf8(input.expect("stdin")).expect("ascii");
        let (len, rest) = input.split_once('\n').expect("a length line");
        let b64 = rest.trim_end();
        assert_eq!(len.parse::<usize>().expect("a number"), b64.len(), "the starter reads exactly this many characters");
        let sent = base64::engine::general_purpose::STANDARD.decode(b64).expect("base64");
        assert_eq!(String::from_utf8(sent).expect("utf-8"), script);
    }

    /// 回答是 UTF-8，前面沒有 BOM（`PWSH` 才跑；字碼頁 950 的樣子是在一台繁中 Windows 11 上看到的）。
    /// It answers in UTF-8 with no BOM in front (`PWSH` only; what code page 950 does was seen on a Windows 11 in Traditional Chinese).
    #[test]
    fn powershell_answers_in_utf8() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        let cmd = powershell_command("'乙太網路'; [Console]::OutputEncoding.WebName; [Console]::OutputEncoding.GetPreamble().Length");
        let out = std::process::Command::new(pwsh).args(["-NoProfile", "-NonInteractive", "-EncodedCommand", cmd.rsplit(' ').next().unwrap()]).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap().lines().collect::<Vec<_>>(), ["乙太網路", "utf-8", "0"]);
    }

    /// 裝置上的 PowerShell 一律用同一種讀法，而且不是主控台的（晚到的輸入會讓它永遠卡住；真的重現在 Windows 實驗室）。
    /// Every PowerShell on a device reads stdin the one way, and not the console's (input that comes late hangs that for
    /// good; the real thing is in the Windows lab).
    #[test]
    fn device_powershell_never_reads_the_console_stream_first() {
        let piece = stdin_base64();
        // 主控台的串流只出現在 catch 裡；try 給的是原生 handle 的 FileStream。/ The console's stream appears in the catch
        // only; what the try gives is a FileStream on the native handle.
        let (tried, fallback) = piece.split_once("} catch {").expect("one try");
        assert!(tried.contains("$in = New-Object IO.FileStream((") && tried.contains("GetStdHandle(-10)") && !tried.contains("[Console]"), "{piece}");
        assert!(fallback.matches("[Console]").count() == 1 && fallback.contains("$in = [Console]::OpenStandardInput()") && !piece.contains('#'), "{piece}");
        let (upload, _) = crate::join::run_windows::upload(r"C:\t", "f", b"x");
        for cmd in [powershell_stdin_command(), upload] {
            let raw = base64::engine::general_purpose::STANDARD.decode(cmd.rsplit(' ').next().expect("encoded")).expect("base64");
            let text = String::from_utf16(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).expect("utf-16");
            assert_eq!(text.matches(&piece).count(), 1, "{text}");
            let rest = text.replace(&piece, "");
            assert!(!rest.contains("[Console]::In") && !rest.contains("OpenStandardInput"), "nothing beside the piece reads stdin: {rest}");
        }
    }

    /// 啟動指令在真的 pwsh 裡：長度那行之後的內容照跑，分兩次到也一樣，stdin 不關也不會卡住；少一截就什麼都不跑（`PWSH` 才跑）。
    /// The starter in a real pwsh: what follows the length line runs, also when it comes in two parts, and stdin left open
    /// does not stall it; with a piece missing nothing runs (`PWSH` only).
    #[test]
    fn the_powershell_starter_reads_exactly_its_length() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        use std::io::Write;
        let script = format!("{}\nWrite-Output ('TELEPY|done|ok|' + 'é')", "# padding\n".repeat(2000));
        let (cmd, input) = powershell_invocation(&script);
        let starter = cmd.split_once("-EncodedCommand ").expect("encoded").1.to_string();
        let mut child = std::process::Command::new(&pwsh)
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &starter])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("pwsh");
        // stdin 留著不關：啟動指令不能等 EOF。/ stdin stays open: the starter must not wait for EOF.
        let mut stdin = child.stdin.take().expect("stdin");
        let input = input.expect("stdin input");
        let (first, rest) = input.split_at(input.len() / 2);
        stdin.write_all(first).expect("write");
        stdin.flush().expect("flush");
        std::thread::sleep(Duration::from_millis(1500));
        stdin.write_all(rest).expect("write the rest");
        let out = child.wait_with_output().expect("output");
        drop(stdin);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("TELEPY|step|starter|") && text.contains("TELEPY|done|ok|é"), "{text}");

        let mut cut = std::process::Command::new(&pwsh)
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &starter])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("pwsh");
        // 切在 base64 的四字邊界：解得開，所以只有長度看得出少了。/ Cut on a base64 boundary: it decodes, so only the
        // length tells that some is missing.
        let head = input.iter().position(|b| *b == b'\n').expect("a length line") + 1;
        cut.stdin.take().expect("stdin").write_all(&input[..head + 4000]).expect("write");
        let out = cut.wait_with_output().expect("output");
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!text.contains("TELEPY|done|") && text.contains("cut off"), "{text}");
    }

    #[test]
    fn a_windows_uname_is_not_posix() {
        assert_eq!(posix_from_uname(Some(0), "Linux\n").as_deref(), Some("Linux"));
        assert_eq!(posix_from_uname(Some(0), "Darwin").as_deref(), Some("Darwin"));
        // Git for Windows 的 uname（cmd.exe 也找得到）：問 PowerShell。/ Git's uname, even from cmd.exe: ask PowerShell.
        assert_eq!(posix_from_uname(Some(0), "MSYS_NT-10.0-26100\r\n"), None);
        assert_eq!(posix_from_uname(Some(0), "CYGWIN_NT-10.0-22631"), None);
        assert_eq!(posix_from_uname(Some(9009), ""), None, "cmd.exe without uname");
        assert_eq!(posix_from_uname(Some(0), "'uname' is not recognized"), None);
    }
}
