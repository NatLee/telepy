//! Telepy 在裝置上替擁有者跑一次重新加入（`POST /api/reverse/server/{id}/rejoin/run`，`telepy rejoin <通道> --now`）：
//! 這裡是純的部分——票上記的進度（[`RunInfo`]）、送到裝置的那幾段 shell（建私有目錄、`runner.sh`、脫離連線啟動、收結果）
//! 與收回來的記錄怎麼遮。I/O 在 `api::rejoin_run`。
//!
//! token 只在裝置上一個 0600 的檔案裡（經 stdin 送過去，不在任何指令裡），腳本讀完就刪；這裡產生的每段 shell 都不含它。
//!
//! Telepy runs one rejoin on the device for its owner (`POST /api/reverse/server/{id}/rejoin/run`, `telepy rejoin
//! <tunnel> --now`). This is the pure part: the progress kept on the ticket ([`RunInfo`]), the shell sent to the device
//! (a private folder, `runner.sh`, a detached start, collecting the result) and how the collected log is masked. The I/O
//! is in `api::rejoin_run`. The token only ever sits in a 0600 file on the device (sent on stdin, never in a command),
//! removed by the script once read; none of the shell made here contains it.

use serde::{Deserialize, Serialize};

use crate::tunnel_service::sh_quote;

/// 代跑的進度。/ How the run is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// 正在送檔案、啟動。/ Sending the files, starting it.
    Starting,
    /// 在裝置上跑了（看到它的 `started` 標記）。/ Running on the device (its `started` marker was seen).
    Running,
    /// 腳本成功結束、加入也驗證過了。/ The script ended well and the join verified.
    Finished,
    Failed,
    /// 不知道（沒看到它開始、Telepy 重開了、等太久）：不會再試一次。/ Unknown (never seen starting, Telepy restarted,
    /// waited too long): never tried again.
    Unknown,
}

impl RunState {
    /// 已經有結果了（CLI 不用再等它）。/ Settled: the CLI need not wait for it.
    pub fn settled(self) -> bool {
        matches!(self, RunState::Finished | RunState::Failed | RunState::Unknown)
    }
}

/// 裝置上的暫存目錄收掉了沒。/ Whether the temporary folder on the device was removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cleanup {
    Pending,
    Done,
    /// 留在裝置上（連不上、腳本還沒結束）；token 與腳本已經由 runner 自己刪了。/ Left on the device (unreachable, the
    /// script not finished); the runner already removed the token and the script itself.
    Left,
}

/// 票上的 `run`（API 的 JSON 也是這個）：沒有 token、沒有裝置上的路徑。/ The ticket's `run` (also the API's JSON): no
/// token and no path on the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInfo {
    pub state: RunState,
    /// Telepy 登入裝置跑它的帳號。/ The account Telepy logged in as to run it.
    pub account: String,
    /// `system` | `user`
    pub level: String,
    /// 沒成功時為什麼（`launch_unknown`、`launch_failed`、`device_changed`、`install_failed`、`secure_http_unavailable`、
    /// `not_verified`、`timeout`、`restarted`）。
    /// Why it did not succeed.
    pub code: Option<String>,
    /// 腳本輸出的最後一段（遮過，[`redact_log`]）。/ The end of the script's output (masked, [`redact_log`]).
    pub log_tail: Option<String>,
    pub cleanup: Cleanup,
}

impl RunInfo {
    pub fn new(account: &str, level: &str) -> Self {
        RunInfo { state: RunState::Starting, account: account.to_string(), level: level.to_string(), code: None, log_tail: None, cleanup: Cleanup::Pending }
    }

    /// Telepy 重開了：跟著它的那個工作沒了，結果不知道（runner 自己已經刪了 token 與腳本）。
    /// Telepy restarted: the task following it is gone and the outcome is unknown (the runner removed the token and
    /// the script itself).
    pub fn after_restart(mut self) -> Self {
        // 還沒收尾的，和「啟動有沒有成功看不出來」（等的人以為還有人在跟）都改成重開過。/ Unsettled runs, and a launch
        // whose start was never seen (someone waiting believes it is still followed), become "restarted".
        if !self.state.settled() || self.code.as_deref() == Some("launch_unknown") {
            self.state = RunState::Unknown;
            self.code = Some("restarted".into());
        }
        if self.cleanup == Cleanup::Pending {
            self.cleanup = Cleanup::Left;
        }
        self
    }
}

/// 裝置上收回來的記錄最多留多少（遮過之後）。/ How much of the collected log is kept (after masking).
pub const LOG_TAIL: usize = 4096;
/// 從裝置讀多少記錄來遮。/ How much of the log is read from the device.
pub const LOG_READ: usize = 16 * 1024;

/// 在裝置上建只有自己能讀的暫存目錄並印出路徑。/ Make a private temporary folder on the device and print its path.
pub const MKDIR: &str = "umask 077; d=$(mktemp -d 2>/dev/null || mktemp -d -t telepy-rejoin) && chmod 700 \"$d\" && printf '%s' \"$d\"";

/// `mktemp -d` 回來的路徑能不能放進指令：絕對路徑，只有安全字元，不是 `/`。/ Whether the path `mktemp -d` printed can
/// go into a command: absolute, safe characters only, not `/`.
pub fn valid_dir(d: &str) -> bool {
    d.len() > 1 && d.starts_with('/') && !d.contains("..") && d.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

/// 登入後先看：uid、是不是 systemd 的機器、有沒有 systemd-run、這個帳號有沒有 linger。/ Asked first after the login:
/// the uid, whether systemd runs the machine, whether systemd-run is there, whether this account lingers.
pub const PROBE: &str = "printf 'UID=%s\\n' \"$(id -u)\"; [ -d /run/systemd/system ] && echo SYSTEMD=1; command -v systemd-run >/dev/null 2>&1 && echo SYSTEMD_RUN=1; command -v loginctl >/dev/null 2>&1 && loginctl show-user \"$(id -un)\" -p Linger 2>/dev/null; true";

/// [`PROBE`] 的回答。/ [`PROBE`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Probe {
    pub root: bool,
    /// `/run/systemd/system` 在：systemd 管這台機器（logind 可能在 SSH 連線結束時收掉這個帳號的程序）。/ systemd runs the
    /// machine (logind may end this account's processes when the SSH session ends).
    pub systemd: bool,
    pub systemd_run: bool,
    /// `loginctl show-user … -p Linger` 說 `Linger=yes`：這個帳號的 user manager 不跟著登入結束。/ The account's user
    /// manager outlives its logins.
    pub linger: bool,
}

pub fn parse_probe(out: &str) -> Probe {
    let has = |want: &str| out.lines().any(|l| l.trim() == want);
    Probe { root: has("UID=0"), systemd: has("SYSTEMD=1"), systemd_run: has("SYSTEMD_RUN=1"), linger: has("Linger=yes") }
}

/// 怎麼讓 `runner.sh` 脫離這個 SSH session。/ How `runner.sh` is detached from this SSH session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detach {
    /// root 在 systemd 上：系統的暫時 unit。/ Root on systemd: a transient system unit.
    SystemdRun,
    /// 一般帳號在 systemd 上、有 linger：使用者的暫時 unit。/ A normal account on systemd with lingering: a transient
    /// user unit.
    SystemdRunUser,
    /// 沒有 systemd：忽略 HUP 在背景跑。/ No systemd: in the background, ignoring HUP.
    Background,
}

/// 這台機器、這個帳號、這種服務能怎麼脫離；不能 = Err（API 的 `detach_unsupported`，說明為什麼）。純函式。
/// - systemd 上一律交給 systemd-run：logind 設了 `KillUserProcesses=yes` 時，SSH 連線一結束，背景的 runner（還有腳本
///   剛啟動的新迴圈）都會被收掉，而舊的迴圈腳本已經停了。一般帳號要有 linger 才有 user manager 可交。
/// - 迴圈服務不能交給 systemd-run：暫時 unit 結束時會帶走它整個 cgroup，包括新的迴圈。
///
/// How this machine, account and kind of service can be detached; Err = cannot (the API's `detach_unsupported`, with
/// why). Pure. On systemd it is always systemd-run: with logind's `KillUserProcesses=yes` the end of the SSH session
/// ends a background runner (and the loop the script just started) after the script already stopped the old loop; a
/// normal account needs lingering for a user manager to hand it to. A loop service cannot go to systemd-run: the
/// transient unit takes its whole cgroup down when it ends, the new loop included.
pub fn detach_for(p: &Probe, service: &str) -> Result<Detach, &'static str> {
    if !p.systemd {
        return Ok(Detach::Background);
    }
    if service == "loop" {
        return Err("the tunnel runs as a reconnect loop on a systemd machine, which Telepy cannot restart from a detached run without taking the new loop down with it");
    }
    match (p.root, p.systemd_run, p.linger) {
        (true, true, _) => Ok(Detach::SystemdRun),
        (false, true, true) => Ok(Detach::SystemdRunUser),
        (true, false, _) | (false, false, _) => Err("this systemd machine has no systemd-run, so Telepy cannot start the rejoin apart from its own SSH session"),
        (false, true, false) => Err("the account does not linger on this systemd machine, so the rejoin Telepy starts could end with its SSH session; turn lingering on (`sudo loginctl enable-linger <account>`)"),
    }
}

/// runner 發現裝置上沒有能把 token 放在 POST 內容裡送的 HTTP 工具時的結束碼（加入腳本沒跑）。/ The runner's exit code when
/// no HTTP tool on the device can send the token in a POST body (the join script did not run).
pub const NO_SECURE_HTTP: i32 = 97;

/// 沒啟動成時收拾的結果。/ How removing an unstarted run went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    Gone,
    /// 收過了，但還有東西在。/ Removed, but something is still there.
    Left,
    /// 它剛剛開始了：什麼都沒動。/ It has just begun: nothing was touched.
    Begun,
}

/// 加入腳本的參數，由伺服器決定的那些。/ The join script's arguments the server decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerArgs {
    /// `systemd` | `procd` | `loop`
    pub service: String,
    /// 通道的連線方式：`ssh` | `websocket` | `auto`。/ The tunnel's way in.
    pub transport: String,
    /// 不是預設的 `~/.ssh` 時。/ When not the default `~/.ssh`.
    pub ssh_dir: Option<String>,
    /// root 替別的帳號裝系統服務時。/ When root installs a system service for another account.
    pub user: Option<String>,
    /// 這個安裝現在的設定檔（在的話從它讀 client、authorized_keys、SSH 位址，照原本的裝）。/ The install's current
    /// settings file (when there, the client, authorized_keys and SSH address are read from it, to install as before).
    pub settings: String,
}

/// `runner.sh`：標記開始 → 跑一次加入腳本（沒有終端機、輸出進 `log`）→ 刪 token 與腳本 → 寫結果。不重試。`d` = 暫存目錄。
/// 設定檔的值只讀、不執行，每個都先比對字元才當參數。
/// `runner.sh`: mark the start → run the join script once (no terminal, output to `log`) → remove the token and the
/// script → write the result. Never retried. `d` = the temporary folder. The settings' values are read, never run, and
/// each is checked character by character before it becomes an argument.
pub fn runner_script(d: &str, a: &RunnerArgs) -> String {
    let flag = match a.transport.as_str() {
        "ssh" => "--via-ssh",
        "websocket" => "--via-web",
        _ => "--auto",
    };
    let mut args = format!("--token-file \"$d/token\" --service {} {flag}", sh_quote(&a.service));
    if let Some(dir) = &a.ssh_dir {
        args.push_str(&format!(" --ssh-dir {}", sh_quote(dir)));
    }
    if let Some(u) = &a.user {
        args.push_str(&format!(" --user {}", sh_quote(u)));
    }
    format!(
        r#"#!/bin/sh
# Telepy: the rejoin of one tunnel, run once on this device by Telepy (it removes this folder afterwards).
d={d}
conf={conf}
umask 077
: > "$d/started.new" && mv -f "$d/started.new" "$d/started"
set -- {args}
if [ -f "$conf" ] && [ ! -L "$conf" ]; then
    v=$(sed -n 's/^CLIENT=//p' "$conf" | tail -n 1)
    case "$v" in
        # On OpenWrt (/rom is its firmware) the join script decides about an OpenSSH: one that is only a package gives way
        # to the built-in client with the same key, which naming it here would forbid. (ROM_DIR is only ever set by tests.)
        openssh) [ -d "${{ROM_DIR:-/rom}}/bin" ] || set -- "$@" --client openssh ;;
        builtin|dbclient) set -- "$@" --client "$v" ;;
    esac
    v=$(sed -n 's/^AUTHORIZED_KEYS=//p' "$conf" | tail -n 1)
    case "$v" in /*) case "$v" in *[!A-Za-z0-9._/-]*) ;; *) [ -f "$v" ] && set -- "$@" --authorized-keys "$v" ;; esac ;; esac
    v=$(sed -n 's/^FORWARD=//p' "$conf" | tail -n 1)
    [ -n "$v" ] || v=$(sed -n 's/^SSH_ENDPOINT=//p' "$conf" | tail -n 1)
    case "$v" in
        *:*) p=${{v##*:}}; h=${{v%:*}}
             # An IPv6 host may be written in brackets ([::1]:2222); the join script takes it without them.
             case "$h" in \[*\]) h=${{h#\[}}; h=${{h%\]}} ;; esac
             case "$p" in ""|*[!0-9]*) ;; *) case "$h" in ""|*[!A-Za-z0-9.:_-]*) ;; *) set -- "$@" --ssh-host "$h" --ssh-port "$p" ;; esac ;; esac ;;
    esac
fi
# The HTTP tool the join script will pick (the same order as its own): one that would have to put the token on a
# command line (a wget / uclient-fetch without --post-file) is not used; nothing is installed then.
http=""
if command -v curl >/dev/null 2>&1; then http=curl
elif command -v wget >/dev/null 2>&1 && wget --help 2>&1 | grep -q -- '--post-data'; then http=wget
elif command -v uclient-fetch >/dev/null 2>&1; then http=uclient-fetch
elif command -v wget >/dev/null 2>&1; then http=wget
fi
case "$http" in
    ""|curl) ;;
    *) if ! "$http" --help 2>&1 | grep -q -- '--post-file'; then
           rm -f "$d/token" "$d/install.sh"
           printf '%s has no --post-file, so the join token would be on its command line; nothing was installed. Install curl, or run the command yourself.\n' "$http" > "$d/log"
           printf 'EXIT={nohttp}\n' > "$d/result.new" && mv -f "$d/result.new" "$d/result"
           exit 0
       fi ;;
esac
/bin/sh "$d/install.sh" "$@" </dev/null >"$d/log" 2>&1
rc=$?
rm -f "$d/token" "$d/install.sh"
printf 'EXIT=%s\n' "$rc" > "$d/result.new" && mv -f "$d/result.new" "$d/result"
"#,
        d = sh_quote(d),
        conf = sh_quote(&a.settings),
        nohttp = NO_SECURE_HTTP,
    )
}

/// 寫一個檔案到暫存目錄（內容從 stdin 來，0600）。/ Write one file into the folder (content on stdin, 0600).
pub fn upload_command(d: &str, name: &str) -> String {
    let path = sh_quote(&format!("{d}/{name}"));
    format!("umask 077; cat > {path} && chmod 600 {path}")
}

/// 啟動 `runner.sh`，脫離這個 SSH session（它會跟著舊的通道一起斷）：root 又有 systemd 時交給 `systemd-run`（`unit` =
/// 暫時 unit 的名稱），否則忽略 HUP 在背景跑（有 setsid 就用）。
/// Start `runner.sh` detached from this SSH session (which drops with the old tunnel): `systemd-run` for root on
/// systemd (`unit` = the transient unit's name), else in the background ignoring HUP (through setsid when there is one).
pub fn launch_command(d: &str, how: Detach, unit: &str) -> String {
    let runner = sh_quote(&format!("{d}/runner.sh"));
    let unit = sh_quote(unit);
    match how {
        Detach::SystemdRun => format!("systemd-run --unit {unit} --collect --quiet --property=Type=exec /bin/sh {runner}"),
        // 經 SSH 登入時 XDG_RUNTIME_DIR 通常有；沒有就是 user manager 的標準位置。/ An SSH login usually has
        // XDG_RUNTIME_DIR; else the user manager's standard place.
        Detach::SystemdRunUser => format!("XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\" systemd-run --user --unit {unit} --collect --quiet --property=Type=exec /bin/sh {runner}"),
        Detach::Background => format!("( trap '' HUP; if command -v setsid >/dev/null 2>&1; then exec setsid /bin/sh {runner}; else exec /bin/sh {runner}; fi ) </dev/null >/dev/null 2>&1 &"),
    }
}

/// 代跑在裝置上的那一套指令：POSIX（`sh`）或 Windows（PowerShell，[`super::run_windows`]）。流程與回答的格式是同一套。
/// The commands of a run on the device: POSIX (`sh`) or Windows (PowerShell, [`super::run_windows`]). The flow and the
/// answers' format are the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kit {
    Posix { how: Detach, unit: String },
    /// 啟動 runner 的那個跑一次的工作排程。/ The one-shot task that starts the runner.
    Windows { task: String },
}

impl Kit {
    /// 寫一個檔案：(指令, stdin)。/ Write one file: (command, stdin).
    pub fn upload(&self, d: &str, name: &str, content: &[u8]) -> (String, Vec<u8>) {
        match self {
            Kit::Posix { .. } => (upload_command(d, name), content.to_vec()),
            Kit::Windows { .. } => super::run_windows::upload(d, name, content),
        }
    }
    pub fn launch(&self, d: &str) -> String {
        match self {
            Kit::Posix { how, unit } => launch_command(d, *how, unit),
            Kit::Windows { task } => super::run_windows::launch(d, task),
        }
    }
    pub fn started(&self, d: &str) -> String {
        match self {
            Kit::Posix { .. } => started_command(d),
            Kit::Windows { .. } => super::run_windows::started(d),
        }
    }
    pub fn result(&self, d: &str) -> String {
        match self {
            Kit::Posix { .. } => result_command(d),
            Kit::Windows { .. } => super::run_windows::result(d),
        }
    }
    pub fn collect(&self, d: &str) -> String {
        match self {
            Kit::Posix { .. } => collect_command(d),
            Kit::Windows { task } => super::run_windows::collect(d, task),
        }
    }
    /// 什麼都沒啟動時收掉資料夾；回答用 [`Kit::removed`] 讀。/ Remove the folder when nothing was started; read the answer
    /// with [`Kit::removed`].
    pub fn remove(&self, d: &str) -> String {
        match self {
            Kit::Posix { .. } => format!("rm -rf -- {}", sh_quote(d)),
            Kit::Windows { task } => super::run_windows::remove(d, task),
        }
    }
    /// [`Kit::remove`] 的結果；None = 不知道（斷線、逾時）。/ [`Kit::remove`]'s outcome; None = unknown (a dropped
    /// connection, a timeout).
    pub fn removed(&self, exit: Option<u32>, out: &str) -> Option<Removed> {
        match self {
            Kit::Posix { .. } => exit.map(|c| if c == 0 { Removed::Gone } else { Removed::Left }),
            Kit::Windows { .. } => super::run_windows::parse_removed(out),
        }
    }
}

/// 開始了嗎。/ Has it started.
pub fn started_command(d: &str) -> String {
    format!("test -f {}", sh_quote(&format!("{d}/started")))
}

/// 開始了沒、結束了沒（開始了印 `STARTED`，結束了印 `EXIT=<n>`）。/ Has it started, has it ended (`STARTED` once
/// started, `EXIT=<n>` once ended).
pub fn result_command(d: &str) -> String {
    let q = sh_quote(d);
    format!("[ -f {q}/started ] && echo STARTED; cat {q}/result 2>/dev/null; true")
}

/// [`result_command`] 的回答：(開始了, 結束碼)。/ [`result_command`]'s answer: (started, exit code).
pub fn parse_progress(out: &str) -> (bool, Option<i32>) {
    (out.lines().any(|l| l.trim() == "STARTED"), parse_result(out))
}

/// 分隔結果與記錄的那一行。/ The line between the result and the log.
pub const LOG_MARK: &str = "TELEPY-REJOIN-LOG";

/// 收結果：`EXIT=` 那行、分隔行、記錄的最後 [`LOG_READ`] bytes；結束了才刪目錄（還在跑就留著）。
/// Collect: the `EXIT=` line, the mark, the last [`LOG_READ`] bytes of the log; the folder is removed only once it
/// ended (left while it runs).
pub fn collect_command(d: &str) -> String {
    let q = sh_quote(d);
    format!("cat {q}/result 2>/dev/null; echo {LOG_MARK}; tail -c {LOG_READ} {q}/log 2>/dev/null; if [ -f {q}/result ]; then rm -rf -- {q} && {{ echo; echo {LOG_MARK}-REMOVED; }}; fi")
}

/// 收回來的東西：(結束碼, 記錄, 目錄刪掉了)。/ What was collected: (exit code, log, folder removed).
pub fn parse_collected(out: &str) -> (Option<i32>, String, bool) {
    // Windows 的換行。/ Windows' line ends.
    let out = &out.replace("\r\n", "\n");
    let (head, rest) = out.split_once(&format!("{LOG_MARK}\n")).unwrap_or((out, ""));
    let exit = parse_result(head);
    let removed_mark = format!("\n{LOG_MARK}-REMOVED");
    let (log, removed) = match rest.trim_end().strip_suffix(&removed_mark) {
        Some(log) => (log.to_string(), true),
        None => (rest.to_string(), false),
    };
    (exit, log, removed)
}

/// `EXIT=<n>`。
pub fn parse_result(out: &str) -> Option<i32> {
    out.lines().find_map(|l| l.trim().strip_prefix("EXIT=")).and_then(|n| n.trim().parse().ok())
}

/// 記錄裡要遮掉值的設定（整行剩下的都遮）。/ Settings whose value is masked (the rest of the line).
const MASKED_KEYS: &[&str] = &["ARG=", "PROXY_COMMAND=", "PROXY_JUMP=", "HTTP_PROXY="];

/// 收回來的記錄給人看之前：控制字元拿掉（留換行、tab）、`tpj_…` token 遮掉、`ARG=` / `PROXY_COMMAND=` / `PROXY_JUMP=` /
/// `HTTP_PROXY=` 的值遮掉，最後留 [`LOG_TAIL`] bytes 以內（從行首開始）。純函式。
/// Before a collected log is shown: control characters dropped (newlines and tabs stay), `tpj_…` tokens masked, the
/// values of `ARG=` / `PROXY_COMMAND=` / `PROXY_JUMP=` / `HTTP_PROXY=` masked, then at most [`LOG_TAIL`] bytes kept
/// (starting at a line). Pure.
pub fn redact_log(raw: &str) -> String {
    let clean: String = raw.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    let lines: Vec<String> = clean.lines().map(redact_line).collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut size: usize = 0;
    for l in lines.iter().rev() {
        let n = l.len().saturating_add(1);
        if size.saturating_add(n) > LOG_TAIL {
            break;
        }
        size = size.saturating_add(n);
        kept.push(l);
    }
    kept.reverse();
    kept.join("\n")
}

fn redact_line(line: &str) -> String {
    let line = mask_tokens(line);
    let cut = MASKED_KEYS.iter().filter_map(|k| line.find(k).map(|at| at.saturating_add(k.len()))).min();
    match cut.and_then(|at| line.get(..at)) {
        Some(head) => format!("{head}…"),
        None => line,
    }
}

/// `tpj_` 後面接著的 token 字元整段換成 `tpj_…`。/ `tpj_` and the token characters after it become `tpj_…`.
fn mask_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(super::TOKEN_PREFIX) {
        let (before, from) = rest.split_at_checked(at).unwrap_or((rest, ""));
        out.push_str(before);
        out.push_str("tpj_…");
        let after = from.get(super::TOKEN_PREFIX.len()..).unwrap_or_default();
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(after.len());
        rest = after.get(end..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = "/tmp/tmp.Ab12Cd";

    fn args() -> RunnerArgs {
        RunnerArgs { service: "loop".into(), transport: "ssh".into(), ssh_dir: Some("/tmp/tp".into()), user: Some("pi".into()), settings: "/tmp/tp/telepy-k7m2q9xd.install".into() }
    }

    /// 送到裝置的每段 shell：該有的參數都在，token 不在（它只在 stdin 送過去的檔案裡）。
    /// Every piece of shell sent to the device: the arguments it needs, and never the token (that goes on stdin only).
    #[test]
    fn the_shell_sent_to_the_device_never_holds_the_token() {
        let runner = runner_script(D, &args());
        for needle in ["d='/tmp/tmp.Ab12Cd'", "--token-file \"$d/token\" --service 'loop' --via-ssh --ssh-dir '/tmp/tp' --user 'pi'", "</dev/null >\"$d/log\" 2>&1", "rm -f \"$d/token\" \"$d/install.sh\"", "mv -f \"$d/result.new\" \"$d/result\"", "conf='/tmp/tp/telepy-k7m2q9xd.install'"] {
            assert!(runner.contains(needle), "missing {needle:?} in\n{runner}");
        }
        assert!(!runner.contains("--yes") && !runner.contains("$$"), "{runner}");
        let auto = runner_script(D, &RunnerArgs { transport: "auto".into(), ssh_dir: None, user: None, ..args() });
        assert!(auto.contains("--service 'loop' --auto\n") && !auto.contains("--ssh-dir") && !auto.contains("--user"), "{auto}");
        assert!(runner_script(D, &RunnerArgs { transport: "websocket".into(), ..args() }).contains("--via-web"));
        let unit = "telepy-rejoin-ab12cd34";
        let sent = [runner, MKDIR.to_string(), PROBE.to_string(), upload_command(D, "token"), launch_command(D, Detach::Background, unit), launch_command(D, Detach::SystemdRun, unit), launch_command(D, Detach::SystemdRunUser, unit), started_command(D), result_command(D), collect_command(D)];
        for s in &sent {
            assert!(!s.contains("tpj_"), "{s}");
        }
        assert_eq!(upload_command(D, "token"), "umask 077; cat > '/tmp/tmp.Ab12Cd/token' && chmod 600 '/tmp/tmp.Ab12Cd/token'");
        assert!(launch_command(D, Detach::SystemdRun, "telepy-rejoin-x").starts_with("systemd-run --unit 'telepy-rejoin-x' --collect --quiet --property=Type=exec /bin/sh '/tmp/tmp.Ab12Cd/runner.sh'"));
        assert!(launch_command(D, Detach::SystemdRunUser, "telepy-rejoin-x").contains(" systemd-run --user --unit 'telepy-rejoin-x' --collect --quiet --property=Type=exec /bin/sh '/tmp/tmp.Ab12Cd/runner.sh'"));
        let bg = launch_command(D, Detach::Background, unit);
        assert!(bg.starts_with("( trap '' HUP;") && bg.ends_with("</dev/null >/dev/null 2>&1 &"), "{bg}");
        for (path, ok) in [(D, true), ("/", false), ("tmp/x", false), ("/tmp/a b", false), ("/tmp/../etc", false), ("/tmp/x;rm", false), ("", false)] {
            assert_eq!(valid_dir(path), ok, "{path}");
        }
        assert_eq!(parse_progress("STARTED\nEXIT=3\n"), (true, Some(3)));
        assert_eq!(parse_progress(""), (false, None));
    }

    /// 怎麼脫離：systemd 上一律交給 systemd-run（一般帳號要有 linger），迴圈服務在 systemd 上不行，沒有 systemd 就背景跑。
    /// How it is detached: on systemd always systemd-run (a normal account needs lingering), never a loop service there;
    /// without systemd in the background.
    #[test]
    fn the_run_is_detached_the_way_the_machine_allows() {
        let probe = |out: &str| parse_probe(out);
        let cases: [(&str, &str, Option<Detach>); 9] = [
            ("UID=0\nSYSTEMD=1\nSYSTEMD_RUN=1\n", "systemd", Some(Detach::SystemdRun)),
            ("UID=0\nSYSTEMD=1\nSYSTEMD_RUN=1\n", "loop", None),
            ("UID=0\n", "procd", Some(Detach::Background)),
            ("UID=0\nSYSTEMD_RUN=1\n", "loop", Some(Detach::Background)),
            ("UID=1000\nSYSTEMD=1\nSYSTEMD_RUN=1\nLinger=yes\n", "systemd", Some(Detach::SystemdRunUser)),
            ("UID=1000\nSYSTEMD=1\nSYSTEMD_RUN=1\nLinger=no\n", "systemd", None),
            ("UID=1000\nSYSTEMD=1\nSYSTEMD_RUN=1\nLinger=yes\n", "loop", None),
            ("UID=1000\nSYSTEMD=1\nLinger=yes\n", "systemd", None),
            ("UID=1000\n", "loop", Some(Detach::Background)),
        ];
        for (out, service, want) in cases {
            assert_eq!(detach_for(&probe(out), service).ok(), want, "{out:?} {service}");
        }
        assert_eq!(probe("UID=0\nSYSTEMD=1\nSYSTEMD_RUN=1\nLinger=yes\n"), Probe { root: true, systemd: true, systemd_run: true, linger: true });
    }

    /// runner 真的在 sh 裡跑：設定檔的值照服務現在的樣子當參數（只收安全的字元；FORWARD 先於記錄用的 SSH_ENDPOINT），加入
    /// 腳本的結束碼寫進 result，token 與腳本刪掉；只有沒有 --post-file 的 wget 時根本不跑。
    /// The runner really runs in sh: the settings' values become arguments as the service has them now (safe characters
    /// only; FORWARD before the recorded SSH_ENDPOINT), the join script's exit code goes into result, the token and the
    /// script are removed; with only a wget lacking --post-file it does not run at all.
    #[test]
    fn the_runner_reads_the_settings_and_records_the_result() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap().to_string();
        let ak = dir.path().join("ak");
        std::fs::write(&ak, "").unwrap();
        let conf = dir.path().join("telepy-x.install");
        // 只有 sh 的工具與一個沒有 --post-file 的 wget 的 PATH。/ A PATH with sh's tools and a wget without --post-file.
        let poor = dir.path().join("poor-bin");
        std::fs::create_dir_all(&poor).unwrap();
        for tool in ["sed", "tail", "mv", "rm", "grep", "cat"] {
            let real = String::from_utf8_lossy(&std::process::Command::new("sh").args(["-c", &format!("command -v {tool}")]).output().unwrap().stdout).trim().to_string();
            std::os::unix::fs::symlink(real, poor.join(tool)).unwrap();
        }
        std::fs::write(poor.join("wget"), "#!/bin/sh\necho 'Usage: wget [--post-data STR] URL'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(poor.join("wget"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let host_path = std::env::var("PATH").unwrap_or_default();
        // 假的 OpenWrt：`/rom/bin` 在。/ A stand-in OpenWrt: its `/rom/bin` is there.
        let (rom, no_rom) = (dir.path().join("rom"), dir.path().join("no-rom"));
        std::fs::create_dir_all(rom.join("bin")).unwrap();
        for (client, rom, want) in [("openssh", &no_rom, " --client openssh"), ("openssh", &rom, ""), ("builtin", &rom, " --client builtin"), ("dbclient", &rom, " --client dbclient")] {
            std::fs::write(&conf, format!("CLIENT={client}\n")).unwrap();
            std::fs::write(dir.path().join("install.sh"), "printf '%s\\n' \"$*\"\n").unwrap();
            let a = RunnerArgs { service: "procd".into(), transport: "auto".into(), ssh_dir: None, user: None, settings: conf.display().to_string() };
            std::fs::write(dir.path().join("runner.sh"), runner_script(&d, &a)).unwrap();
            assert!(std::process::Command::new("/bin/sh").arg(dir.path().join("runner.sh")).env("PATH", &host_path).env("ROM_DIR", rom).status().unwrap().success());
            let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
            assert_eq!(log.trim_end(), format!("--token-file {d}/token --service procd --auto{want}"), "{client} {}", rom.display());
        }
        let cases = [
            (format!("CLIENT=dbclient\nAUTHORIZED_KEYS={}\nSSH_ENDPOINT=192.168.1.1:22\n", ak.display()), 3, host_path.clone(), Some(format!("--client dbclient --authorized-keys {} --ssh-host 192.168.1.1 --ssh-port 22", ak.display()))),
            ("SSH_ENDPOINT=127.0.0.1:22\nFORWARD=192.168.8.1:2222\n".to_string(), 0, host_path.clone(), Some("--ssh-host 192.168.8.1 --ssh-port 2222".to_string())),
            ("CLIENT=evil;rm\nAUTHORIZED_KEYS=/no/such\nFORWARD=127.0.0.1:2222\n".to_string(), 0, host_path.clone(), Some("--ssh-host 127.0.0.1 --ssh-port 2222".to_string())),
            ("FORWARD=$(reboot):22\n".to_string(), 0, host_path.clone(), Some(String::new())),
            ("FORWARD=[::1]:2222\n".to_string(), 0, host_path.clone(), Some("--ssh-host ::1 --ssh-port 2222".to_string())),
            (String::new(), NO_SECURE_HTTP, poor.display().to_string(), None),
        ];
        for (settings, rc, path, want) in cases {
            std::fs::write(&conf, &settings).unwrap();
            std::fs::write(dir.path().join("install.sh"), format!("printf '%s\\n' \"$*\"; exit {rc}\n")).unwrap();
            std::fs::write(dir.path().join("token"), "tpj_x\n").unwrap();
            let _ = std::fs::remove_file(dir.path().join("result"));
            let a = RunnerArgs { service: "loop".into(), transport: "ssh".into(), ssh_dir: None, user: None, settings: conf.display().to_string() };
            std::fs::write(dir.path().join("runner.sh"), runner_script(&d, &a)).unwrap();
            let o = std::process::Command::new("/bin/sh").arg(dir.path().join("runner.sh")).env("PATH", &path).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
            match want {
                Some(want) => assert_eq!(log.trim_end(), format!("--token-file {d}/token --service loop --via-ssh {want}").trim_end(), "{settings}"),
                None => assert!(log.contains("wget has no --post-file") && log.contains("nothing was installed"), "{log}"),
            }
            assert_eq!(parse_result(&std::fs::read_to_string(dir.path().join("result")).unwrap()), Some(rc));
            assert!(dir.path().join("started").exists() && !dir.path().join("token").exists() && !dir.path().join("install.sh").exists());
        }
    }

    #[test]
    fn collected_logs_are_masked_and_cut_at_a_line() {
        let raw = "step 1\x1b[1m bold\x1b[0m\r\nregistered with tpj_AbC-12_x9 done\nkept from the earlier settings of this install: ARG=-o ARG=LogLevel=ERROR\nPROXY_COMMAND=nc proxy 3128 secret\nHTTP_PROXY=http://u:pw@p:3128\n\ttab kept\n";
        let out = redact_log(raw);
        assert_eq!(out, "step 1[1m bold[0m\nregistered with tpj_… done\nkept from the earlier settings of this install: ARG=…\nPROXY_COMMAND=…\nHTTP_PROXY=…\n\ttab kept");
        let long: String = (0..2000).map(|i| format!("line {i}\n")).collect();
        let tail = redact_log(&long);
        assert!(tail.len() <= LOG_TAIL && tail.ends_with("line 1999") && tail.starts_with("line "), "{}", tail.len());
        let (exit, log, removed) = parse_collected(&format!("EXIT=3\n{LOG_MARK}\nsome\nlog\n\n{LOG_MARK}-REMOVED\n"));
        assert_eq!((exit, log.as_str(), removed), (Some(3), "some\nlog\n", true));
        let (exit, log, removed) = parse_collected(&format!("{LOG_MARK}\nstill running\n"));
        assert_eq!((exit, log.as_str(), removed), (None, "still running\n", false));
        let info = RunInfo::new("root", "system").after_restart();
        assert_eq!((info.state, info.code.as_deref(), info.cleanup), (RunState::Unknown, Some("restarted"), Cleanup::Left));
    }
}
