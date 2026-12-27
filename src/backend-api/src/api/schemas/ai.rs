//! MCP agent session 與活動，以及 REST 的 exec session。
//! MCP agent sessions and activity, plus REST exec sessions.

use super::*;

// ---------------------------------------------------------------- AI sessions (MCP)

#[derive(ToSchema)]
pub struct AiTunnelRef {
    pub id: i64,
    pub name: Option<String>,
}

#[derive(ToSchema)]
pub struct AiSession {
    #[schema(example = "ais_3f2a…")]
    pub id: String,
    pub user: AiUserRef,
    pub client_name: String,
    /// The OAuth grant (connected app) that opened it; null for an API token
    pub grant_id: Option<i64>,
    /// The personal API token that opened it; null for a connected app
    pub token_id: Option<i64>,
    pub tunnel: AiTunnelRef,
    /// Target username on the device
    pub username: String,
    pub created_at: String,
    pub last_used_at: String,
    /// End of the maximum lifetime (it may close earlier when idle)
    pub expires_at: String,
    pub idle_timeout_s: i64,
    pub commands: i64,
    /// Interactive shells open on this session
    pub shells: i64,
    /// A command or file transfer is running
    pub busy: bool,
}

#[derive(ToSchema)]
pub struct AiActivity {
    pub id: i64,
    pub at: String,
    pub user: AiUserRef,
    pub client_name: String,
    #[schema(example = "ssh_exec")]
    pub tool: String,
    pub tunnel: Option<AiTunnelRef>,
    pub session_id: Option<String>,
    pub target_username: Option<String>,
    /// Command, path or close reason
    pub detail: Option<String>,
    pub ok: bool,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<i64>,
    pub bytes_out: Option<i64>,
    pub error: Option<String>,
    /// MCP 請求的來源 IP（AI app 的出口）。/ The MCP client's address.
    #[schema(example = "203.0.113.40")]
    pub ip: Option<String>,
}

// ---------------------------------------------------------------- REST exec sessions (API tokens / connected apps)

#[derive(ToSchema)]
pub struct AiSessionOpen {
    pub tunnel_id: i64,
    /// Device account; omit for the tunnel's default
    pub username: Option<String>,
    pub idle_timeout_s: Option<i64>,
    pub max_lifetime_s: Option<i64>,
}

#[derive(ToSchema)]
pub struct AiExecRequest {
    #[schema(example = "uptime")]
    pub command: String,
    /// Seconds before the command is killed (default 60, max 600)
    pub timeout_s: Option<i64>,
    /// Bytes kept per stream (default 65536, max 1048576)
    pub max_output_bytes: Option<i64>,
}

#[derive(ToSchema)]
pub struct AiExecResult {
    pub exit_code: Option<i64>,
    pub signal: Option<String>,
    pub timed_out: bool,
    pub duration_ms: i64,
    pub stdout: String,
    pub stderr: String,
    pub stdout_bytes: i64,
    pub stderr_bytes: i64,
    pub truncated: bool,
    /// What a "remind" command rule says about this command (it ran); null = none matched. Pass it on to whoever asked for the command.
    pub reminder: Option<String>,
}
