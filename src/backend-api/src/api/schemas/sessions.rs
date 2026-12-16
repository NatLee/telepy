//! 進行中與已結束的 session、終端機錄影（`api::recordings`）與終端機分離政策（`api::terminal_detach`）。
//! Live and ended sessions, terminal recordings (`api::recordings`) and the terminal detach policy (`api::terminal_detach`).

use super::*;

// ---------------------------------------------------------------- live sessions

#[derive(ToSchema)]
pub struct LiveSessionTunnel {
    pub id: i64,
    pub name: Option<String>,
}

#[derive(ToSchema)]
pub struct LiveSession {
    pub id: u64,
    pub tunnel: LiveSessionTunnel,
    pub user: UserRef,
    /// terminal / files / browser / desktop / rustdesk / ssh / ai / watch
    #[schema(example = "terminal")]
    pub kind: String,
    pub ip: Option<String>,
    pub geo: Option<IpGeo>,
    pub since: String,
    /// MCP app name
    /// kind = ssh: which of Telepy's ports the laptop came in on — `ssh` (the SSH port), `wss` or `ws` (the web port, with or without TLS)
    #[schema(example = "ssh")]
    pub via: Option<String>,
    pub client: Option<String>,
    /// kind = ai: interactive shells open on the agent's session
    pub shells: Option<i64>,
    /// kind = terminal: the shell is kept after its browser dropped, until `ends_at`
    pub detached: Option<DetachedShell>,
    pub mine: bool,
    /// kind = terminal on a tunnel you manage, not yours: the shell to watch at `/ws/terminal-watch/{shell_id}/`
    pub shell_id: Option<String>,
    /// kind = terminal: who is watching it right now
    pub watched_by: Vec<String>,
    /// kind = watch: whose shell this session watches
    pub watching: Option<WatchingShell>,
}

/// 看的是誰的哪個 shell。/ Whose shell a watch session watches.
#[derive(ToSchema)]
pub struct WatchingShell {
    pub user: UserRef,
    pub shell_id: String,
}

/// 自己的、自己擁有或 ADMIN 的隧道上的（管理員看全部）。/ Yours plus everyone's on tunnels you own or ADMIN (all for admins).
#[derive(ToSchema)]
pub struct LiveSessions {
    pub sessions: Vec<LiveSession>,
}

/// 一個被結束的 session。/ One ended session.
#[derive(ToSchema)]
pub struct EndedSession {
    /// 它還在時 `GET /api/sessions` 裡的 id。/ Its id in `GET /api/sessions` while it was live.
    pub id: u64,
    pub tunnel: LiveSessionTunnel,
    #[schema(example = "ssh")]
    pub kind: String,
    /// 誰結束的（使用者名稱）。/ Who ended it (a username).
    pub by: String,
    /// 自己結束的。/ Ended by yourself.
    pub by_me: bool,
    /// 不是人按的時候的原因（失去權限、功能被關掉…）。/ Why, when no person pressed End (access lost, a feature turned off…).
    pub reason: Option<String>,
    /// 多久以前（毫秒；用伺服器自己的時鐘算，不受用戶端時鐘影響）。/ How long ago in milliseconds (by the server's own clock, so the client's clock does not matter).
    pub ms_ago: u64,
    /// 從開始到被結束活了多久（毫秒）：同類的 session 有好幾個時，用它認是哪一個。/ How long it lived from its start to its end (ms): tells which one it was when there are several of a kind.
    pub lived_ms: u64,
}

/// 自己最近十分鐘內被結束的 session，新的在前。/ Your own sessions ended in the last ten minutes, newest first.
#[derive(ToSchema)]
pub struct EndedSessions {
    pub ended: Vec<EndedSession>,
}

// ---------------------------------------------------------------- terminal recordings

#[derive(ToSchema)]
pub struct RecordingItem {
    pub id: i64,
    pub tunnel: LiveSessionTunnel,
    pub user: UserRef,
    /// 裝置上的帳號（區網主機時是跳板帳號）。/ The device account (the jump account for a LAN host).
    pub os_user: String,
    /// 區網主機 `login@address`。/ A LAN host as `login@address`.
    pub lan_host: Option<String>,
    /// `terminal` = 網頁終端機；`agent` = MCP agent 的互動 shell（`user` 是授權那個 app 的人）。
    /// `terminal` = the web terminal; `agent` = an MCP agent's interactive shell (`user` is who authorized the app).
    #[schema(example = "terminal")]
    pub kind: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// 還在錄。/ Still recording.
    pub live: bool,
    pub duration_ms: i64,
    pub bytes: i64,
    /// 超過 64 MB，後面沒錄到。/ Hit the 64 MB cap; the rest was not recorded.
    pub truncated: bool,
    pub can_delete: bool,
}

#[derive(ToSchema)]
pub struct RecordingList {
    pub recordings: Vec<RecordingItem>,
}

/// 開關隧道的終端機錄影；關掉要 `reauth`（帳號有第二因素時）。/ Switch recording; turning it off needs `reauth`.
#[derive(ToSchema)]
pub struct RecordingSetting {
    pub enabled: bool,
    pub reauth: Option<MfaProof>,
}

/// 隧道的網頁終端機斷線政策：user = 照每個人的選擇（受站台上限）、never = 斷線就結束。
/// A tunnel's web terminal detach policy: user = each person's choice (within the site ceiling), never = end at once.
#[derive(ToSchema)]
pub struct TerminalDetachPolicy {
    #[schema(example = "never")]
    pub policy: String,
}
