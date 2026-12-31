//! `/ws/filemanager/`：檔案管理（FileManagerConsumer）。
//! 優先走原生 SFTP（russh + russh-sftp，結構化 readdir）；SFTP subsystem 不可用時退回遠端 `ls -la` /
//! PowerShell JSON（同一條池子連線上的 exec channel）。
//! Actions: `shell_detect`、`list_files {path}`；回 `{action, data}`；錯誤 `{action:"error", data:{status:"error", message}}`。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use serde_json::{json, Value};
use tokio::sync::{mpsc, RwLock, Semaphore};

use super::{auth, close, close_with, device_offline, is_ping, send_json, Heartbeat, CLOSE_ENDED};
use crate::client_ip::ClientMeta;
use crate::db;
use crate::permissions::{self, Permission};
use crate::sftp;
use crate::sftp::target::{Shared, Target};
use crate::state::AppState;
use crate::util::{JsonAt, Locked};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// 一個檔案管理同時最多問裝置幾件事；再多的排隊。/ How many things one file manager asks its device at a time; more wait in line.
const AT_A_TIME: usize = 3;
/// 區網主機的檔案 session 已經關了（閒置、權限沒了、被新的取代）：重新從網路頁打開。
/// The LAN host's file session has ended (idle, access lost, replaced): open it again from the Network page.
pub const CLOSE_LAN_FILES_GONE: u16 = 4017;

/// Python `format_size`：`f"{size:.1f} {unit}"`，0 → "0 B"。
pub fn format_size(mut size: f64) -> String {
    if size == 0.0 {
        return "0 B".to_string();
    }
    let units = ["B", "KB", "MB", "GB"];
    let mut i = 0;
    while size >= 1024.0 && i < units.len().saturating_sub(1) {
        size /= 1024.0;
        i = i.saturating_add(1);
    }
    format!("{size:.1} {}", units.get(i).copied().unwrap_or_default())
}

/// `parse_unix_output`：跳過 `total` 行；`type`/`name`/`size`。
pub fn parse_unix_listing(stdout: &str) -> Vec<Value> {
    let mut files = Vec::new();
    for line in stdout.trim().lines().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        // 模式、連結數、擁有者、群組、大小、月、日、時間，其餘是名字。/ Mode, links, owner, group, size, month, day, time; the rest is the name.
        let [mode, _, _, _, size, _, _, _, name @ ..] = parts.as_slice() else { continue };
        if name.is_empty() {
            continue;
        }
        let name = name.join(" ");
        if name == "." || name == ".." {
            continue;
        }
        let size_val = match size.parse::<f64>() {
            Ok(n) => Value::String(format_size(n)),
            Err(_) => Value::String(size.to_string()),
        };
        files.push(json!({
            "name": name,
            "type": if mode.starts_with('d') { "directory" } else { "file" },
            "size": size_val,
        }));
    }
    files
}

/// `parse_powershell_output`
pub fn parse_powershell_listing(stdout: &str) -> Vec<Value> {
    let Ok(v) = serde_json::from_str::<Value>(stdout) else { return vec![] };
    let items = match v {
        Value::Array(a) => a,
        other => vec![other],
    };
    items
        .iter()
        .map(|item| {
            let name = item.get("Name").and_then(|n| n.as_str()).unwrap_or("");
            let mode = item.get("Mode").and_then(|m| m.as_str()).unwrap_or("").to_ascii_lowercase();
            let length = item.get("Length").and_then(|l| l.as_f64()).unwrap_or(0.0);
            let is_dir = mode.contains('d') || mode.contains("directory");
            json!({
                "name": name,
                "type": if is_dir { "directory" } else { "file" },
                "size": if length != 0.0 { Value::String(format_size(length)) } else { Value::String("N/A".into()) },
            })
        })
        .collect()
}

/// 沒有 SFTP 時列目錄的指令。`path` 是瀏覽器送來的：一定要當成**一個參數**交給 `ls` / `Get-ChildItem`，不能是 shell 語法
/// ——這條 socket 只需要檔案功能，不看終端機功能、指令規則，也不錄影，路徑裡的 `; 指令` 或 `$(指令)` 一旦被執行，
/// 就等於繞過那三樣開一個 shell。
/// - POSIX：`ls -la -- '<路徑>'`（`--` 之後不會被當成選項）；開頭的 `~` / `~/` 換成 `"$HOME"`（引號裡的 `~` 不會展開）。
/// - PowerShell：`-LiteralPath '<路徑>'`（單引號裡什麼都不展開，`'` 寫兩次；`-LiteralPath` 也不解讀萬用字元）；
///   開頭的 `~` 換成 `$HOME`。Windows 的檔名本來就不能有 `" < > | ? *` 與控制字元，含這些的路徑直接拒絕——sshd 把整條
///   指令包進 `powershell -c "…"`，裡面的 `"` 會讓外層提早結束。
///
/// 兩邊都不收 NUL。回 `Err` = 給使用者看的訊息。純函式。
///
/// The command that lists a directory when there is no SFTP. `path` comes from the browser, so it must reach `ls` /
/// `Get-ChildItem` as **one argument**, never as shell syntax: this socket needs only the files feature — not the
/// terminal feature, no command rules, no recording — so a `; command` or `$(command)` that ran would be a shell
/// around all three. POSIX: `ls -la -- '<path>'`, a leading `~` / `~/` becoming `"$HOME"`. PowerShell:
/// `-LiteralPath '<path>'` (nothing expands in single quotes; no wildcards), a leading `~` becoming `$HOME`; a path
/// with `" < > | ? *` or a control character is refused, since Windows names cannot hold them and sshd wraps the
/// whole command in `powershell -c "…"`. Neither takes a NUL. `Err` = the message for the person. Pure.
pub fn exec_list_command(powershell: bool, path: &str) -> Result<String, String> {
    use crate::tunnel_service::{ps_quote, sh_quote};
    if path.contains('\0') {
        return Err("Failed to list files: invalid path".into());
    }
    if powershell {
        if path.chars().any(|c| c.is_control() || "\"<>|?*".contains(c)) {
            return Err("Failed to list files: invalid path".into());
        }
        let target = match path.strip_prefix('~') {
            Some("") => "$HOME".to_string(),
            Some(rest) if rest.starts_with(['/', '\\']) => format!("(Join-Path $HOME {})", ps_quote(rest.trim_start_matches(['/', '\\']))),
            _ => ps_quote(path),
        };
        Ok(format!("Get-ChildItem -LiteralPath {target} | Select-Object Mode, LastWriteTime, Length, Name | ConvertTo-Json"))
    } else {
        let target = match path.strip_prefix('~') {
            Some("") => "\"$HOME\"".to_string(),
            Some(rest) if rest.starts_with('/') => format!("\"$HOME\"{}", sh_quote(rest)),
            _ => sh_quote(path),
        };
        Ok(format!("ls -la -- {target}"))
    }
}

/// 沒有 SFTP 子系統時的備援：在連線池那條裝置連線上，每個指令開一條 exec channel（不再 spawn ssh）。
/// Fallback without an SFTP subsystem: one exec channel per command on the shared device connection.
struct ExecSession {
    state: AppState,
    /// 這個檔案管理是為哪個目的地開的：通道換了號碼或金鑰之後就不再連。/ The destination this file manager was opened for:
    /// nothing connects once the tunnel has another number or key.
    dev: crate::ports::Device,
    username: String,
    /// 偵測到的 shell（PowerShell？）；偵測成功一次就記住，不必每次列目錄都多開一條 channel。
    /// The detected shell (PowerShell?), kept after one successful detection so a listing opens one channel, not two.
    powershell: std::sync::Mutex<Option<bool>>,
}

/// 一次列目錄最多收多少輸出。/ Output budget per listing.
const EXEC_MAX_OUTPUT: usize = 4 * 1024 * 1024;

impl ExecSession {
    /// `execute_ssh_command_persistent`：30s 逾時 → ("", "Command timed out", 124)。開不了 channel = `Err`（帶著
    /// 「裝置沒回答」的型別，呼叫端不再開下一條）。/ 30 s timeout → ("", "Command timed out", 124). No channel = `Err`,
    /// keeping the typed "did not answer", so the caller opens no other channel.
    async fn exec(&self, command: &str) -> anyhow::Result<(String, String, i32)> {
        let ran = async {
            let (_lease, channel) = self.state.pool.session_channel(&self.state, self.dev, &self.username).await?;
            crate::ssh::exec::run_on(channel, command, COMMAND_TIMEOUT, EXEC_MAX_OUTPUT).await
        };
        let r = ran.await?;
        if r.timed_out {
            tracing::error!("SSH command timed out after 30s");
            return Ok((String::new(), "Command timed out".to_string(), 124));
        }
        Ok((r.stdout.text, r.stderr.text, r.exit_code.map(|c| c as i32).unwrap_or(1)))
    }

    /// Windows 嗎：`uname -s` 答得出 POSIX 的名字就不是（Git / MSYS2 / Cygwin 的 uname 在 Windows 上也答，認得出來）；
    /// 沒答或答得怪（受限的 shell）時，編碼的 PowerShell 真的答了才算 Windows。以前問 `Get-Host`：cmd（Windows sshd 的
    /// 預設 shell）不認得它，Windows 被當成 Unix、拿去跑 `ls`。有答案才記住；開不了、逾時 = 錯誤，不當成 Unix。
    /// Windows or not: a POSIX name from `uname -s` says no (Git / MSYS2 / Cygwin's uname answers on Windows too, and
    /// is recognised); with no or an odd answer (a restricted shell) it is Windows only when encoded PowerShell really
    /// answers. It used to ask `Get-Host`, which cmd (Windows sshd's default shell) does not know, so Windows was taken
    /// for Unix and handed `ls`. Kept once answered; no channel or a timeout is an error, not Unix.
    async fn is_powershell(&self) -> Result<bool, Failure> {
        if let Some(known) = *self.powershell.locked() {
            return Ok(known);
        }
        let (out, err, code) = self.exec("uname -s").await.map_err(|e| Failure::of(&e, "Failed to detect the shell"))?;
        if code == 124 {
            return Err(format!("Failed to detect the shell: {err}").into());
        }
        let ps = if crate::tunnel_service::posix_from_uname(u32::try_from(code).ok(), &out).is_some() {
            false
        } else {
            let probe = crate::tunnel_service::powershell_command("Write-Output 'telepy-windows'");
            let (out, err, code) = self.exec(&probe).await.map_err(|e| Failure::of(&e, "Failed to detect the shell"))?;
            if code == 124 {
                return Err(format!("Failed to detect the shell: {err}").into());
            }
            out.contains("telepy-windows")
        };
        *self.powershell.locked() = Some(ps);
        Ok(ps)
    }
}

enum Backend {
    /// 列目錄的一起用（讀），channel 壞了才由一個人換掉（寫）。/ Listings use it side by side (read); a broken channel is replaced by one of them (write).
    Sftp { sftp: RwLock<Shared>, home: String, shell: &'static str },
    Exec(ExecSession),
}

impl Backend {
    async fn shell(&self) -> Result<&'static str, Failure> {
        match self {
            Backend::Sftp { shell, .. } => Ok(shell),
            Backend::Exec(s) => Ok(if s.is_powershell().await? { "powershell" } else { "unix" }),
        }
    }

    /// 回 (path, files) 或錯誤（訊息 + 前端認得的代碼）。/ (path, files), or the error (message + a code the UI maps).
    async fn list(&self, state: &AppState, requested: Option<String>) -> Result<(String, Vec<Value>), Failure> {
        match self {
            Backend::Sftp { sftp, home, shell, .. } => {
                let raw = requested.unwrap_or_else(|| if *shell == "powershell" { "C:\\".into() } else { "~/".into() });
                let path = sftp::resolve_path(&raw, home);
                let mut open = sftp.read().await;
                let entries = match sftp::list_dir(&open, &path).await {
                    Ok(entries) => entries,
                    // 共用的 sftp channel 關了或卡住：換連線池現在那條再試一次。/ The shared channel broke: renew, retry once.
                    Err(e) if !open.healthy() => {
                        tracing::info!(error = %e, "FileManager: shared SFTP channel broke; renewing");
                        drop(open);
                        let mut broken = sftp.write().await;
                        // 等的時候另一個列目錄的可能已經換好了。/ Another listing may have replaced it while this one waited.
                        if !broken.healthy() {
                            broken.renew(state).await.map_err(|e| Failure::of(&e, "Failed to list files"))?;
                        }
                        open = broken.downgrade();
                        sftp::list_dir(&open, &path).await.map_err(|e| format!("Failed to list files: {e}"))?
                    }
                    Err(e) => return Err(format!("Failed to list files: {e}").into()),
                };
                Ok((path.clone(), sftp::ws_listing(&open, &path, &entries).await))
            }
            Backend::Exec(s) => {
                let is_ps = s.is_powershell().await?;
                let path = requested.unwrap_or_else(|| if is_ps { "C:\\".into() } else { "~/".into() });
                let command = exec_list_command(is_ps, &path)?;
                // PowerShell 一律編碼送出（cmd 與 PowerShell 當預設 shell 都一樣）。/ PowerShell always goes encoded (cmd or
                // PowerShell as the default shell alike).
                let command = if is_ps { crate::tunnel_service::powershell_command(&command) } else { command };
                let (stdout, stderr, code) = s.exec(&command).await.map_err(|e| Failure::of(&e, "Failed to list files"))?;
                if code != 0 {
                    return Err(format!("Failed to list files: {stderr}").into());
                }
                let files = if is_ps { parse_powershell_listing(&stdout) } else { parse_unix_listing(&stdout) };
                Ok((path, files))
            }
        }
    }
}

/// 一個動作做完了：要回什麼。/ An action is done: what to answer.
struct Answer {
    action: &'static str,
    said: Result<Value, Failure>,
    /// 問的時候帶的，跟著回去（[`with_id`]）。/ What came with the question goes back with the answer ([`with_id`]).
    id: Option<Value>,
}

/// 問裝置的事都在各自的工作裡等，讀瀏覽器的那個迴圈不等它們：列一個大資料夾要好幾十秒，這期間心跳照樣要馬上回，不然
/// 瀏覽器當連線斷了，重連、再問同一個資料夾，永遠列不完。/ What the device is asked waits in tasks of its own, and the loop
/// that reads the browser does not wait with them: a big folder takes tens of seconds to list, and a ping has to be answered
/// meanwhile, or the browser takes the connection for dead, reconnects and asks for the same folder again, for ever.
struct Asking {
    state: AppState,
    backend: Arc<Backend>,
    /// 最後問的是第幾次列目錄：之前的列完了也不說，畫面留在最後點的那個。/ Which listing was asked for last: an earlier one is not told once it is done, so
    /// the view stays with the folder opened last.
    newest: Arc<AtomicU64>,
    turns: Arc<Semaphore>,
    answers: mpsc::Sender<Answer>,
}

impl Asking {
    fn new(state: &AppState, backend: Backend) -> (Self, mpsc::Receiver<Answer>) {
        let (answers, heard) = mpsc::channel(AT_A_TIME);
        (Self { state: state.clone(), backend: Arc::new(backend), newest: Arc::default(), turns: Arc::new(Semaphore::new(AT_A_TIME)), answers }, heard)
    }

    /// 開始讀了就讀完，沒人要聽了也一樣（後來又點了別的資料夾、分頁關了）：讀到一半丟下的話，那個資料夾在裝置上會一直開著，
    /// 直到共用的 channel 關掉。/ Once begun it reads to the end, also when nobody wants to hear of it any more (another folder was
    /// opened since, the tab is gone): dropped half-way, the folder would stay open on the device for as long as the shared
    /// channel does.
    fn list(&self, requested: Option<String>, id: Option<Value>) {
        let mine = self.newest.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let (state, backend, newest, turns, answers) = (self.state.clone(), self.backend.clone(), self.newest.clone(), self.turns.clone(), self.answers.clone());
        tokio::spawn(async move {
            let wanted = || newest.load(Ordering::Relaxed) == mine && !answers.is_closed();
            let Ok(_turn) = turns.acquire().await else { return };
            if !wanted() {
                return;
            }
            let said = backend.list(&state, requested).await.map(|(path, files)| json!({ "status": "success", "path": path, "files": files }));
            if wanted() {
                let _ = answers.send(Answer { action: "list_files", said, id }).await;
            }
        });
    }

    fn detect_shell(&self) {
        let (backend, turns, answers) = (self.backend.clone(), self.turns.clone(), self.answers.clone());
        tokio::spawn(async move {
            let Ok(_turn) = turns.acquire().await else { return };
            let said = backend.shell().await.map(|shell| json!({ "status": "success", "shell": shell }));
            let _ = answers.send(Answer { action: "shell_detect", said, id: None }).await;
        });
    }
}

/// 一個失敗：給人看的訊息，和前端翻譯用的代碼（`files.err.<code>`；沒有就顯示訊息）。
/// A failure: the message, and a code the frontend translates (`files.err.<code>`; without one it shows the message).
struct Failure {
    message: String,
    code: Option<&'static str>,
    /// 這個 port 換了主人（`pool::Superseded`）：socket 用 4005 關掉，跟一開始就遇到一樣（不留著讓每次重新整理再試）。
    /// The port changed hands (`pool::Superseded`): the socket closes with 4005, as when it happens at the start (not
    /// left open for every refresh to try again).
    superseded: bool,
}

impl Failure {
    /// 裝置沒回答：這個 socket 要用 4019 關掉（前端說明、退避重連，下一次換新連線）。
    /// The device did not answer: this socket closes with 4019 (the UI explains and reconnects with backoff).
    fn unanswered(&self) -> bool {
        self.code == Some(crate::ssh::open::ERROR_CODE)
    }

    /// 裝置沒回答開 channel 的請求 → `device_not_answering`。/ An unanswered open gets `device_not_answering`.
    fn of(e: &anyhow::Error, what: &str) -> Self {
        Self { message: format!("{what}: {e:#}"), code: crate::ssh::open::unanswered(e).then_some(crate::ssh::open::ERROR_CODE), superseded: crate::ssh::pool::superseded(e) }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { message, code: None, superseded: false }
    }
}

/// 問的時候帶了 `id` 就帶回去：列完的那一刻又點了別的資料夾時，瀏覽器才認得出這是哪一次的回答。/ An `id` that came with the question goes back
/// with its answer: when another folder is opened just as one is done, the browser can tell which of them an answer is for.
fn with_id(mut answer: Value, id: Option<Value>) -> Value {
    if let Some(id) = id {
        answer.put("id", id);
    }
    answer
}

async fn send_error(socket: &mut WebSocket, failure: Failure, id: Option<Value>) -> bool {
    let Failure { message, code, .. } = failure;
    let mut data = json!({ "status": "error", "message": message });
    if let Some(code) = code {
        data.put("code", Value::from(code));
    }
    send_json(socket, &with_id(json!({ "action": "error", "data": data }), id)).await
}

async fn send_response(socket: &mut WebSocket, action: &str, data: Value, id: Option<Value>) -> bool {
    send_json(socket, &with_id(json!({ "action": action, "data": data }), id)).await
}

/// 裝置的檔案管理：通道的裝置換掉時回來；區網主機的不看（它的 session 自己會結束）。/ For a device's files: returns when the
/// tunnel's device changes. A LAN host's never does (its own session ends).
async fn device_left(state: &AppState, target: &Target) {
    match target {
        Target::Device { dev, .. } => state.gateway.ports.left(*dev).await,
        Target::Lan(_) => std::future::pending().await,
    }
}

/// 開不了時回關閉碼：區網主機 4017、裝置沒回答 4019（`ssh::open::CLOSE_CODE`，不退回 exec —— 那樣只會在新連線上
/// 悄悄降級成 exec 模式；讓前端說清楚、再連一次）、其餘 4005。
/// The close code when it can't open: 4017 for a LAN host, 4019 when the device did not answer (no exec fallback: that
/// would quietly degrade to exec mode; the frontend says what happened and reconnects), else 4005.
async fn open_backend(state: &AppState, target: &Target) -> Result<Backend, u16> {
    // 區網主機：它那個 session 的 SFTP（沒有 exec 退路——開的時候就確認過有 SFTP）。
    // A LAN host: its session's SFTP (no exec fallback; opening it already checked for SFTP).
    if target.lan().is_some() {
        let sftp = target.sftp(state).await.map_err(|_| CLOSE_LAN_FILES_GONE)?;
        let home = sftp::home(&sftp).await;
        let shell = if sftp::is_windows_home(&home) { "powershell" } else { "unix" };
        return Ok(Backend::Sftp { sftp: RwLock::new(sftp), home, shell });
    }
    let Target::Device { dev, username } = target else { return Err(4005) };
    let (dev, username) = (*dev, username.as_str());
    let reverse_port = dev.port;
    // 共用連線池：同一台、同一個 OS 帳號的檔案管理 / SFTP REST 共用一條 SSH 連線，各自一條 channel。
    match target.sftp(state).await {
        Ok(sftp) => {
            let home = sftp::home(&sftp).await;
            let shell = if sftp::is_windows_home(&home) { "powershell" } else { "unix" };
            tracing::info!(%username, reverse_port, home, "FileManager: native SFTP session ready");
            return Ok(Backend::Sftp { sftp: RwLock::new(sftp), home, shell });
        }
        Err(e) if crate::ssh::open::unanswered(&e) => {
            tracing::warn!(error = format!("{e:#}"), "FileManager: the device did not answer the session open");
            return Err(crate::ssh::open::CLOSE_CODE);
        }
        // 握了很久才失敗（裝置多半斷了）：exec 後備只會再等一次，照離線處理。馬上被拒的（認證、host key）照舊走 exec
        // 後備，它的錯誤訊息會把原因顯示出來。/ A slow connect failure (the device most likely dropped): the exec fallback
        // would only wait again, so offline. A quick refusal (authentication, host key) still goes to the exec fallback,
        // whose error shows the reason.
        // 這個 port 換了主人（通道刪了、換了 port 或裝置金鑰）：後面的機器不是這條通道的了，不走 exec 後備（它會再連一次，
        // 連到新主人那裡）。/ The port changed hands (tunnel deleted, port or device key changed): the machine behind it is
        // not this tunnel's any more; no exec fallback (it would connect again, to the new owner).
        Err(e) if crate::ssh::pool::superseded(&e) => {
            tracing::warn!(error = format!("{e:#}"), "FileManager: the tunnel's device changed");
            return Err(4005);
        }
        Err(e) if crate::ssh::pool::slow_connect_failure(&e) => {
            tracing::warn!(error = format!("{e:#}"), "FileManager: cannot connect to the device");
            return Err(4005);
        }
        Err(e) => tracing::warn!(error = format!("{e:#}"), "FileManager: native SFTP unavailable, falling back to exec"),
    }
    tracing::info!(%username, reverse_port, "FileManager: using the exec fallback");
    Ok(Backend::Exec(ExecSession { state: state.clone(), dev, username: username.to_string(), powershell: std::sync::Mutex::new(None) }))
}

pub async fn handle(state: AppState, mut socket: WebSocket, meta: ClientMeta) {
    let (user, msg, mut signout) = match auth::first_message(&state, &mut socket).await {
        Ok(v) => v,
        Err(0) => return,
        Err(code) => {
            close(&mut socket, code).await;
            return;
        }
    };
    let (Some(server_id), Some(username)) = (auth::id_field(&msg, "server_id"), msg.get("username").and_then(|u| u.as_str()).map(str::to_string)) else {
        tracing::error!("FileManager auth message missing server_id/username");
        close(&mut socket, 4000).await;
        return;
    };
    tracing::info!(user = %user.username, "FileManager user authenticated");
    if let Err(code) = auth::require_feature(&state, &user, crate::features::Feature::Files).await {
        close_with(&mut socket, code, crate::features::Feature::Files.id()).await;
        return;
    }

    // 與 Django 版相同順序：權限(4004) → port(4002) → 有無 usernames(4006) → username 允許(4003)。
    let tunnel = match server_id.parse::<i64>() {
        Ok(id) => db::tunnels::by_id(&state.db, id).await.ok().flatten(),
        Err(_) => None,
    };
    let Some(tunnel) = tunnel else {
        close(&mut socket, 4004).await;
        return;
    };
    if !permissions::check_access(&state.db, user.id, &tunnel, Permission::View).await.unwrap_or(false) {
        close(&mut socket, 4004).await;
        return;
    }
    if !crate::step_up::allows(tunnel.require_step_up, &state.step_up, user.id, msg.get("step_up").and_then(|v| v.as_str())) {
        close(&mut socket, crate::step_up::CLOSE_CODE).await;
        return;
    }
    if tunnel.reverse_port <= 0 {
        close(&mut socket, 4002).await;
        return;
    }
    if !db::tunnels::usernames_exist_for_tunnel(&state.db, tunnel.id).await.unwrap_or(false) {
        close(&mut socket, 4006).await;
        return;
    }
    // `~<代號>` = 這個人開的區網檔案 session（`lan::files`）；不在了 = 4017。/ `~<id>` = a LAN file session; gone = 4017.
    let Some(target) = Target::of(&state, user.id, crate::ports::Device::of(&tunnel), &username).filter(|g| g.lan().is_none_or(|f| f.tunnel_id == tunnel.id)) else {
        close_with(&mut socket, CLOSE_LAN_FILES_GONE, "lan_files_gone").await;
        return;
    };
    if target.lan().is_some() {
        if let Err(code) = auth::require_feature(&state, &user, crate::features::Feature::Network).await {
            close_with(&mut socket, code, crate::features::Feature::Network.id()).await;
            return;
        }
    }
    let account = target.lan().map(|f| f.account.clone()).unwrap_or_else(|| username.clone());
    let allowed = permissions::allowed_usernames(&state.db, user.id, &tunnel).await.unwrap_or_default();
    if !allowed.iter().any(|u| u.username == account) {
        close(&mut socket, 4003).await;
        return;
    }

    // 裝置離線就拒絕（和終端機一樣 4005，前端會退避重連）：exec 後備走的也是這條隧道，接受了只會留下一條
    // 什麼都做不了、卻算「檔案使用中」的連線（例如裝置斷線後還開著的分頁）。
    // Refuse an offline device with 4005 like the terminal (the client retries with backoff): the exec fallback
    // rides the same tunnel, so accepting left a useless connection that still counted as "Files in use".
    if device_offline(&state, tunnel.reverse_port) {
        close(&mut socket, 4005).await;
        return;
    }
    let backend = match open_backend(&state, &target).await {
        Ok(b) => b,
        Err(code) => {
            tracing::error!(code, "Failed to initialize SSH session");
            match code {
                CLOSE_LAN_FILES_GONE => close_with(&mut socket, code, "lan_files_gone").await,
                crate::ssh::open::CLOSE_CODE => close_with(&mut socket, code, crate::ssh::open::ERROR_CODE).await,
                _ => close(&mut socket, code).await,
            }
            return;
        }
    };
    let mut entry = crate::presence::Entry::new(tunnel.id, user.id, &user.username, crate::presence::Kind::Files, meta.ip).as_account(&account);
    entry.lan_host = target.lan().map(|_| target.label());
    let lan_note = entry.lan_host.as_ref().map(|host| format!("on the LAN host {host}"));
    let mut presence = state.presence.join(entry);
    let audit = crate::session_audit::ConsoleSession::open_for_with(&state, crate::session_audit::ConsoleKind::Files, tunnel.id, (user.id, &user.username), Some(&account), lan_note.as_deref()).await;
    crate::session_audit::webhook_started(&state, tunnel.id, user.id, &user.username, "files", Some(&account)).await;
    let mut heartbeat = Heartbeat::new(&state.config);
    let (asking, mut answers) = Asking::new(&state, backend);
    // 被結束時寫進 `files_close` 的那句（誰、為什麼）。/ Who ended it and why, for `files_close`.
    let mut ended_note: Option<String> = None;

    loop {
        let frame = tokio::select! {
            incoming = heartbeat.recv(&mut socket) => match incoming {
                Some(Ok(frame)) => frame,
                _ => break,
            },
            // `asking` 也拿著一個發送端，所以不會收到 None。/ `asking` holds a sender as well, so this never ends.
            Some(Answer { action, said, id }) = answers.recv() => {
                let ok = match said {
                    Ok(data) => send_response(&mut socket, action, data, id).await,
                    // 裝置沒回答（換共用 SFTP、exec 後備都算）：說一聲，再用 4019 關掉，跟一開始就沒回答一樣。
                    // The device did not answer (a renewal or the exec fallback): say so, then close with 4019, as at the start.
                    Err(f) if f.unanswered() => {
                        send_error(&mut socket, f, id).await;
                        close_with(&mut socket, crate::ssh::open::CLOSE_CODE, crate::ssh::open::ERROR_CODE).await;
                        false
                    }
                    // 這個 port 換了主人（換共用 SFTP、exec 後備都算）：說一聲，再用 4005 關掉，跟一開始就遇到一樣。
                    // The port changed hands (a renewal or the exec fallback): say so, then close with 4005, as at the start.
                    Err(f) if f.superseded => {
                        send_error(&mut socket, f, id).await;
                        close(&mut socket, 4005).await;
                        false
                    }
                    Err(f) => send_error(&mut socket, f, id).await,
                };
                if !ok {
                    break;
                }
                continue;
            }
            // 有人從即時 session 頁結束了它。/ Someone ended it from the live sessions page.
            by = presence.ended() => {
                ended_note = Some(presence.ended_note(&by));
                close_with(&mut socket, CLOSE_ENDED, &by).await;
                break;
            }
            // 通道的裝置換了：畫面上列的是舊的那台，不能讓下一個動作落到新的那台。關掉，前端重連後列的是新的。/ The tunnel's
            // device changed: what is listed belongs to the old one, and the next action must not land on the new one.
            // Close; the browser reconnects and lists the new one.
            () = device_left(&state, &target) => {
                send_error(&mut socket, crate::ports::Superseded.to_string().into(), None).await;
                close(&mut socket, 4005).await;
                break;
            }
            // 這個瀏覽器的登入被撤銷了。/ This browser's sign-in was revoked.
            reason = signout.ended() => {
                close_with(&mut socket, auth::CLOSE_SIGNED_OUT, &reason).await;
                break;
            }
        };
        let text = match frame {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        if is_ping(&text) {
            if !send_json(&mut socket, &json!({"type": "pong"})).await {
                break;
            }
            continue;
        }
        let data: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                if !send_error(&mut socket, String::from("Invalid JSON data").into(), None).await {
                    break;
                }
                continue;
            }
        };
        let action = data.get("action").and_then(|a| a.as_str()).unwrap_or("").to_string();
        let payload = data.get("payload").cloned().unwrap_or_else(|| json!({}));
        // 區網主機的 session 關了（閒置、權限沒了、被取代）：告訴瀏覽器重新打開。/ The LAN session ended: say so.
        if target.lan().is_some_and(|f| state.lan_files.get(&f.id, user.id).is_none()) {
            close_with(&mut socket, CLOSE_LAN_FILES_GONE, "lan_files_gone").await;
            break;
        }
        match action.as_str() {
            "list_files" => asking.list(payload.get("path").and_then(|p| p.as_str()).map(str::to_string), data.get("id").filter(|id| id.is_number()).cloned()),
            "shell_detect" => asking.detect_shell(),
            other => {
                if !send_error(&mut socket, format!("Unknown action: {other}").into(), None).await {
                    break;
                }
            }
        }
    }
    audit.close_with(&state, ended_note.as_deref()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_formatting_matches_python() {
        assert_eq!(format_size(0.0), "0 B");
        assert_eq!(format_size(512.0), "512.0 B");
        assert_eq!(format_size(4096.0), "4.0 KB");
        assert_eq!(format_size(1536.0 * 1024.0), "1.5 MB");
    }

    #[test]
    fn the_fallback_listing_passes_the_path_as_one_argument() {
        let sh = |p: &str| exec_list_command(false, p).unwrap();
        assert_eq!(sh("~/"), "ls -la -- \"$HOME\"'/'");
        assert_eq!(sh("~"), "ls -la -- \"$HOME\"");
        assert_eq!(sh("~/my docs"), "ls -la -- \"$HOME\"'/my docs'");
        assert_eq!(sh("/var/log"), "ls -la -- '/var/log'");
        assert_eq!(sh("-rf"), "ls -la -- '-rf'", "after --, a leading dash is a name");
        assert_eq!(sh("~user/x"), "ls -la -- '~user/x'", "only the caller's own home is expanded");
        assert_eq!(sh("a; id"), "ls -la -- 'a; id'");
        assert_eq!(sh("$(id)"), "ls -la -- '$(id)'");
        assert_eq!(sh("it's"), "ls -la -- 'it'\\''s'");
        assert_eq!(sh("~/$(id)`id`"), "ls -la -- \"$HOME\"'/$(id)`id`'");
        assert_eq!(sh("a\nid"), "ls -la -- 'a\nid'", "a line break stays inside the quotes");
        assert!(exec_list_command(false, "a\0b").is_err());

        let ps = |p: &str| exec_list_command(true, p).unwrap();
        let tail = " | Select-Object Mode, LastWriteTime, Length, Name | ConvertTo-Json";
        assert_eq!(ps("C:\\"), format!("Get-ChildItem -LiteralPath 'C:\\'{tail}"));
        assert_eq!(ps("C:\\Users\\John Doe"), format!("Get-ChildItem -LiteralPath 'C:\\Users\\John Doe'{tail}"));
        assert_eq!(ps("~"), format!("Get-ChildItem -LiteralPath $HOME{tail}"));
        assert_eq!(ps("~\\Desktop"), format!("Get-ChildItem -LiteralPath (Join-Path $HOME 'Desktop'){tail}"));
        assert_eq!(ps("~/Desktop"), format!("Get-ChildItem -LiteralPath (Join-Path $HOME 'Desktop'){tail}"));
        // 單引號裡 `$( )`、`;`、反引號都只是字；`'` 寫兩次。/ In single quotes `$( )`, `;` and backticks are text; `'` doubles.
        assert_eq!(ps("C:\\a$(calc); b`n"), format!("Get-ChildItem -LiteralPath 'C:\\a$(calc); b`n'{tail}"));
        assert_eq!(ps("C:\\it's"), format!("Get-ChildItem -LiteralPath 'C:\\it''s'{tail}"));
        // Windows 檔名不能有的字（會影響外層的 `powershell -c "…"`）直接拒絕。/ Characters no Windows name can hold are refused.
        for bad in ["C:\\a\"; calc; \"", "C:\\a|b", "C:\\a>b", "C:\\a<b", "C:\\*", "C:\\a?", "C:\\a\nb", "C:\\a\0"] {
            assert!(exec_list_command(true, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn unix_listing() {
        let out = "total 12\ndrwxr-xr-x 2 u g 4096 Jan 1 00:00 .\ndrwxr-xr-x 2 u g 4096 Jan 1 00:00 ..\n-rw-r--r-- 1 u g 1536 Jan 1 00:00 my file.txt\ndrwxr-xr-x 2 u g 4096 Jan 1 00:00 dir\n";
        let files = parse_unix_listing(out);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0]["name"], "my file.txt");
        assert_eq!(files[0]["type"], "file");
        assert_eq!(files[0]["size"], "1.5 KB");
        assert_eq!(files[1]["type"], "directory");
    }

    #[test]
    fn powershell_listing() {
        let out = r#"[{"Mode":"d-----","LastWriteTime":"x","Length":null,"Name":"Users"},{"Mode":"-a----","Length":2048,"Name":"a.txt"}]"#;
        let files = parse_powershell_listing(out);
        assert_eq!(files[0]["type"], "directory");
        assert_eq!(files[0]["size"], "N/A");
        assert_eq!(files[1]["size"], "2.0 KB");
        let single = parse_powershell_listing(r#"{"Mode":"-a----","Length":1,"Name":"one"}"#);
        assert_eq!(single.len(), 1);
    }
}
