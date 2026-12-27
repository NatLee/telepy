//! tool 共用的小工具：principal、拒絕結果（缺 scope / 功能關閉）、稽核、查 session / shell / 瀏覽器、隧道狀態，
//! 以及 MCP 與 REST 共用的 `open_session` / `exec_in_session`。
//! Helpers the tools share: the principal, refusals, the audit row, session / shell / browser lookups, tunnel status,
//! and `open_session` / `exec_in_session`, which the REST routes use as well.

use super::*;

pub(super) fn principal(parts: &axum::http::request::Parts) -> Result<McpPrincipal, ErrorData> {
    parts.extensions.get::<McpPrincipal>().cloned().ok_or_else(|| ErrorData::internal_error("request was not authenticated", None))
}

pub(super) fn fail(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

/// 少了哪個權限，和怎麼拿到；`more` = 有這些的哪一個也行。每一個都一樣：從 app 再登入一次，人在核可頁上勾；頁面上沒有的，是 app 沒有要它。個人 API token 沒有核可頁，權限也改不了。
/// Which permission is missing, and how to get it; `more` = any of these would do as well. The same for every one: sign in from the app again and tick it on the approval page; what the page doesn't list, the app didn't ask for. A personal API token has no approval page, and its permissions can't be changed.
fn missing_scope(credential: crate::auth::mcp::Credential, scope: &str, more: &[&str]) -> String {
    let any: Vec<String> = std::iter::once(&scope).chain(more).map(|scope| format!("`{scope}`")).collect();
    let either = any.join(" or ");
    if credential.token_id().is_some() {
        let which = if more.is_empty() { "it" } else { "one of them" };
        return format!("This API token doesn't have the {either} permission, and a token's permissions can't be changed. Ask the user to make one that has {which}, on the API page in Telepy, and to give it to this app instead.");
    }
    format!("This app was not granted the {either} permission. Ask the user to sign in to Telepy from this app again and tick {either} on the approval page; if the page doesn't list it, the app has to ask for it among its OAuth scopes.")
}

/// 管理員替這個人關掉了某個功能時說的：跟 web 一樣拒絕（`crate::features`）。/ What is said when the feature is turned off for this person.
pub(super) fn turned_off(f: crate::features::Feature) -> String {
    format!("{} The tool needs it, so it can't run for this user.", crate::features::disabled_message(f))
}

pub(super) fn feature_off(f: crate::features::Feature) -> CallToolResult {
    fail(turned_off(f))
}

/// tool 需要 `scope`：沒給 → 缺 scope；給了但對應的功能被關掉 → 功能關閉。/ Why a tool needing `scope` is refused, if it is.
pub(super) fn refusal(p: &McpPrincipal, scope: &str) -> Option<String> {
    if !p.has_scope(scope) {
        return Some(missing_scope(p.credential, scope, &[]));
    }
    crate::features::Feature::for_scope(scope).filter(|f| p.feature_denied(*f)).map(turned_off)
}

pub(super) fn refused(p: &McpPrincipal, scope: &str) -> Option<CallToolResult> {
    refusal(p, scope).map(fail)
}

/// 一次 tool call 的稽核欄位。/ Audit fields of one tool call.
#[derive(Default)]
pub(crate) struct Audit<'a> {
    pub tunnel_id: Option<i64>,
    pub session: Option<&'a AiSession>,
    pub detail: Option<String>,
    pub exit_code: Option<i64>,
    pub bytes_out: Option<i64>,
    pub error: Option<String>,
}

/// 寫一筆 tool call 稽核（MCP 與 REST 版的 session 共用）。/ Audit one call (shared by MCP and the REST sessions).
pub(crate) async fn audit_call(state: &AppState, p: &McpPrincipal, tool: &str, started: Instant, a: Audit<'_>) {
    let tunnel_id = a.tunnel_id.or(a.session.map(|s| s.tunnel_id));
    ai::audit(
        state,
        db::ai_audit::NewEvent {
            user_id: p.user.id,
            grant_id: p.credential.grant_id(),
            client_name: &p.client_name,
            tool,
            tunnel_id,
            session_id: a.session.map(|s| s.id.as_str()),
            target_username: a.session.map(|s| s.target_username.as_str()),
            detail: a.detail.as_deref(),
            ok: a.error.is_none(),
            exit_code: a.exit_code,
            duration_ms: Some(started.elapsed().as_millis() as i64),
            bytes_out: a.bytes_out,
            error: a.error.as_deref(),
            ip: p.ip.as_deref(),
        },
    )
    .await;
}

/// 開 session（scope / 功能檢查 + `ai::open` + 稽核）；MCP 的 `ssh_session_open` 與 `POST /api/ai/sessions` 共用。
/// Open a session (scope and feature checks, `ai::open`, audit); shared by `ssh_session_open` and the REST route.
pub(crate) async fn open_session(state: &AppState, p: &McpPrincipal, args: OpenArgs) -> Result<Arc<AiSession>, String> {
    let started = Instant::now();
    if !p.has_scope("ssh:exec") && !p.has_scope("ssh:files") {
        return Err(missing_scope(p.credential, "ssh:exec", &["ssh:files"]));
    }
    if !p.may_use("ssh:exec") && !p.may_use("ssh:files") {
        let f = if p.has_scope("ssh:exec") { crate::features::Feature::Terminal } else { crate::features::Feature::Files };
        return Err(turned_off(f));
    }
    let tunnel_id = args.tunnel_id;
    let detail = Some(format!("username: {}", args.username.as_deref().unwrap_or("(default)")));
    let req = OpenRequest { tunnel_id, username: args.username, idle_timeout_s: args.idle_timeout_s, max_lifetime_s: args.max_lifetime_s };
    match ai::open(state, p, req).await {
        Ok(s) => {
            audit_call(state, p, "ssh_session_open", started, Audit { session: Some(&s), detail, ..Default::default() }).await;
            Ok(s)
        }
        Err(e) => {
            audit_call(state, p, "ssh_session_open", started, Audit { tunnel_id: Some(tunnel_id), detail, error: Some(e.clone()), ..Default::default() }).await;
            Err(e)
        }
    }
}

/// 在 session 上跑一個指令：指令規則（擋下 / 等核准）、執行、稽核。MCP 的 `ssh_exec` 與 `POST /api/ai/sessions/{id}/exec` 共用；
/// 錯誤字串直接給呼叫端看。/ Run one command in a session: command rules, exec, audit. Shared by `ssh_exec` and the REST
/// route; errors are shown to the caller as-is.
pub(crate) async fn exec_in_session(state: &AppState, p: &McpPrincipal, s: &Arc<AiSession>, command: &str, timeout_s: Option<u64>, max_output_bytes: Option<usize>) -> Result<Value, String> {
    let started = Instant::now();
    if command.trim().is_empty() {
        return Err("command is empty".into());
    }
    // 指令規則：擋下，或等 owner / ADMIN 核准。/ Command rules: refused, or held until the owner or an ADMIN approves.
    let requester = Requester {
        tunnel_id: s.tunnel_id,
        user_id: p.user.id,
        username: p.user.username.clone(),
        source: Source::Agent,
        account: s.target_username.clone(),
        lan_host: None,
        client: Some(p.client_name.clone()),
        grant_id: p.credential.grant_id(),
        token_id: p.credential.token_id(),
        session_ref: Some(s.id.clone()),
    };
    let mut reminder: Option<String> = None;
    if let Some(rule) = command_rules::check(state, &requester, &[command.to_string()]).await {
        let why = if rule.note.is_empty() { String::new() } else { format!(" The rule says: {}", rule.note) };
        let refused = |msg: String| Audit { session: Some(s), detail: Some(command.to_string()), error: Some(msg), ..Default::default() };
        match rule.action {
            // `check` 只回擋下 / 要核准 / 提醒（允許 = None）。/ `check` only returns block / approve / warn (allow = None).
            Action::Allow => {}
            // 提醒：照跑，結果附上提醒給 agent 轉告。/ A reminder: it runs, and the result carries the note for the agent.
            Action::Warn => reminder = Some(command_rules::reminder_text(&rule)),
            Action::Block => {
                command_rules::record_block(state, &requester, command, &rule).await;
                audit_call(state, p, "ssh_exec", started, refused(format!("blocked by the rule `{}`", rule.pattern))).await;
                return Err(format!("Telepy's command rules don't allow this command (rule `{}`).{why} Don't try to get around the rule; ask the user if it really has to run.", rule.pattern));
            }
            Action::Approve => match command_rules::agent_approval(state, &requester, command, &rule).await {
                Ok(AgentApproval::Approved { .. }) => {}
                Ok(AgentApproval::Denied { id, message }) => {
                    audit_call(state, p, "ssh_exec", started, refused(format!("approval request #{id}: {message}"))).await;
                    return Err(format!("{message} (rule `{}`, request #{id}). Don't run it another way.", rule.pattern));
                }
                Ok(AgentApproval::Waiting { id }) => {
                    audit_call(state, p, "ssh_exec", started, refused(format!("waiting for approval (request #{id})"))).await;
                    return Err(format!(
                        "This command needs approval, usually the tunnel owner's (rule `{}`).{why} Request #{id} is waiting in Telepy. Tell the user, and once it is approved run ssh_exec again with exactly the same command; an approval is good for one run within 10 minutes.",
                        rule.pattern
                    ));
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    audit_call(state, p, "ssh_exec", started, refused(msg.clone())).await;
                    return Err(format!("This command needs approval, but the request could not be filed: {msg}"));
                }
            },
        }
    }
    let timeout = Duration::from_secs(timeout_s.unwrap_or(ai::DEFAULT_COMMAND_TIMEOUT.as_secs()).max(1)).min(ai::MAX_COMMAND_TIMEOUT);
    let max_output = max_output_bytes.unwrap_or(ai::DEFAULT_MAX_OUTPUT).clamp(1024, ai::MAX_OUTPUT);
    match ai::exec(s, command, timeout, max_output).await {
        Ok(r) => {
            let bytes = r.stdout.bytes.saturating_add(r.stderr.bytes) as i64;
            let error = r.timed_out.then(|| format!("timed out after {} s", timeout.as_secs()));
            audit_call(state, p, "ssh_exec", started, Audit { session: Some(s), detail: Some(command.to_string()), exit_code: r.exit_code.map(i64::from), bytes_out: Some(bytes), error, ..Default::default() }).await;
            Ok(json!({
                "exit_code": r.exit_code,
                "signal": r.signal,
                "timed_out": r.timed_out,
                "duration_ms": r.duration.as_millis() as u64,
                "stdout": r.stdout.text,
                "stderr": r.stderr.text,
                "stdout_bytes": r.stdout.bytes,
                "stderr_bytes": r.stderr.bytes,
                "truncated": r.stdout.truncated || r.stderr.truncated,
                "reminder": reminder,
            }))
        }
        Err(e) => {
            let msg = format!("{e:#}");
            audit_call(state, p, "ssh_exec", started, Audit { session: Some(s), detail: Some(command.to_string()), error: Some(msg.clone()), ..Default::default() }).await;
            Err(format!("Command failed to run: {msg}"))
        }
    }
}

impl TelepyMcp {
    pub fn new(state: AppState) -> Self {
        let mut tool_router = Self::tool_router();
        tool_router.merge(Self::share_tools());
        Self { state, tool_router }
    }

    pub(super) async fn audit(&self, p: &McpPrincipal, tool: &str, started: Instant, a: Audit<'_>) {
        audit_call(&self.state, p, tool, started, a).await;
    }

    /// 只能用「同一個使用者、同一個 app」開的 session。/ Sessions are scoped to the user and the app (grant).
    pub(super) fn session(&self, p: &McpPrincipal, id: &str) -> Result<Arc<AiSession>, String> {
        match self.state.ai.get(id) {
            Some(s) if s.user_id == p.user.id && s.credential == p.credential => Ok(s),
            _ => Err(format!("Unknown or expired session_id '{id}'. Sessions close when idle, at their maximum lifetime, or when the device goes offline; open a new one with ssh_session_open.")),
        }
    }

    /// 這個 app 的 shell（找出它所在的 session）。/ A shell of this app, with its session.
    pub(super) fn shell(&self, p: &McpPrincipal, id: &str) -> Result<(Arc<AiSession>, Arc<AiShell>), String> {
        for s in self.state.ai.list() {
            if s.user_id == p.user.id && s.credential == p.credential {
                if let Some(sh) = s.shell(id) {
                    return Ok((s, sh));
                }
            }
        }
        Err(format!("Unknown or closed shell_id '{id}'. Shells close with their session, after a stretch without use, or when the program in them exits and you call shell_close; open a new one with shell_open."))
    }

    /// 這個 app 開的瀏覽器；被關掉的說明原因（例如「被誰結束」）。/ A browser of this app; a closed one says why.
    pub(super) fn browser(&self, p: &McpPrincipal, id: &str) -> Result<Arc<AiBrowser>, String> {
        ai::browser::lookup(&self.state, p, id).map_err(|closed| match closed {
            Some(why) => format!("The browser '{id}' was closed ({why}). Open a new one with browser_open if you still need it."),
            None => format!("Unknown or closed browser_id '{id}'. Browsers close when idle, at their maximum lifetime or when the device goes offline; open a new one with browser_open."),
        })
    }

    /// 一個瀏覽器動作：查 scope、找瀏覽器、跑、寫稽核。/ One browser action: scope, lookup, run, audit.
    pub(super) async fn browser_action(&self, parts: &axum::http::request::Parts, tool: &str, id: &str, action: Value, detail: String) -> Result<Result<(Arc<AiBrowser>, Value), CallToolResult>, ErrorData> {
        let p = principal(parts)?;
        if let Some(r) = refused(&p, "browser:use") {
            return Ok(Err(r));
        }
        let b = match self.browser(&p, id) {
            Ok(b) => b,
            Err(e) => return Ok(Err(fail(e))),
        };
        match ai::browser::run_action(&self.state, &p, tool, &b, action, detail).await {
            Ok(v) => Ok(Ok((b, v))),
            Err(e) => Ok(Err(fail(format!("The browser action failed: {e}")))),
        }
    }

    /// online / degraded（forward 在但 sshd 連續沒回應）/ offline。
    /// online, degraded (forward up, device sshd not answering) or offline.
    pub(super) fn health(&self, reverse_port: i64) -> &'static str {
        let failures = u16::try_from(reverse_port).map(|p| self.state.status.probe_failures(p)).unwrap_or(0);
        crate::monitor::health(self.state.status.online(reverse_port), failures, true).as_str()
    }

    /// 裝置說它那邊的通道服務被移除了的時間（連著的時候不算）。/ When the device said its tunnel service was removed
    /// there (not while it is connected).
    pub(super) fn left_at(&self, t: &crate::db::tunnels::Tunnel) -> Option<String> {
        if self.state.status.online(t.reverse_port) {
            return None;
        }
        t.left_at.as_deref().map(crate::util::db_to_iso_utc_z)
    }

    pub(super) fn rtt(&self, reverse_port: i64) -> Option<f64> {
        u16::try_from(reverse_port).ok().and_then(|p| self.state.status.latency().get(&p).copied())
    }

    pub(super) fn session_json(s: &AiSession, tz: i32) -> Value {
        json!({
            "session_id": s.id,
            "tunnel": { "id": s.tunnel_id, "name": s.tunnel_name },
            "username": s.target_username,
            "created_at": crate::util::db_to_iso(&s.created_at(), tz),
            "last_used_at": crate::util::db_to_iso(&s.last_used_at(), tz),
            "expires_at": crate::util::db_to_iso(&s.expires_at(), tz),
            "idle_timeout_s": s.idle_timeout.as_secs(),
            "max_lifetime_s": s.max_lifetime.as_secs(),
            "commands": s.commands(),
            "shells": s.shells().iter().map(|sh| sh.id.clone()).collect::<Vec<_>>(),
            "busy": s.busy(),
        })
    }
}

/// 規則擋下 / 等核准時 `shell_send` 的說明。/ What `shell_send` says when a command rule stepped in.
pub(super) fn hold_message(h: &shell::Hold, unsent: usize) -> Option<String> {
    let why = |r: &command_rules::Rule| if r.note.is_empty() { String::new() } else { format!(" The rule says: {}", r.note) };
    let rest = if unsent > 0 { format!(" {unsent} byte(s) of input after that Enter were not sent.") } else { String::new() };
    match h {
        shell::Hold::Sent => None,
        shell::Hold::Blocked { rule, .. } => Some(format!("Telepy's command rules don't allow that command (rule `{}`).{} Ctrl+C was sent instead of Enter, so it did not run.{rest} Don't try to get around the rule; ask the user if it really has to run.", rule.pattern, why(rule))),
        shell::Hold::Denied { rule, id, message, .. } => Some(format!("{message} (rule `{}`, request #{id}). Ctrl+C was sent instead of Enter.{rest} Don't run it another way.", rule.pattern)),
        shell::Hold::Waiting { rule, id, .. } => Some(format!("This command needs approval, usually the tunnel owner's (rule `{}`).{} Request #{id} is waiting in Telepy; the command is still typed at the prompt and has not run.{rest} Tell the user, and once it is approved call shell_send with input \"\" and press_enter: true; an approval is good for one run within 10 minutes.", rule.pattern, why(rule))),
        shell::Hold::Error { rule, message, .. } => Some(format!("This command needs approval (rule `{}`), but the request could not be filed: {message}. Ctrl+C was sent instead of Enter.{rest}", rule.pattern)),
    }
}

#[cfg(test)]
mod tests {
    use super::missing_scope;
    use crate::auth::mcp::Credential;

    /// 每一個權限都是同一個拿法：從 app 再登入一次，人在核可頁上勾。用戶端照規格會要伺服器公布的每一個；頁面上沒有的，是它沒有要。個人 API token 沒有核可頁，權限也改不了：要另外建一把。
    /// Every permission is got the same way: the person signs in from the app again and ticks it. A client that follows the specification asks for every one the server lists; what isn't on the page, it didn't ask for. A personal API token has no approval page and its permissions can't be changed: it takes another one.
    #[test]
    fn an_app_without_a_permission_hears_how_to_get_it() {
        let again = |which: &str| format!("This app was not granted the {which} permission. Ask the user to sign in to Telepy from this app again and tick {which} on the approval page; if the page doesn't list it, the app has to ask for it among its OAuth scopes.");
        let another = |which: &str, one: &str| format!("This API token doesn't have the {which} permission, and a token's permissions can't be changed. Ask the user to make one that has {one}, on the API page in Telepy, and to give it to this app instead.");
        for (scope, more, which, one) in [
            ("ssh:exec", &[][..], "`ssh:exec`", "it"),
            ("tunnels:share", &[], "`tunnels:share`", "it"),
            // 兩個有一個就行的 / where either of two would do
            ("ssh:exec", &["ssh:files"], "`ssh:exec` or `ssh:files`", "one of them"),
        ] {
            assert_eq!(missing_scope(Credential::Grant(7), scope, more), again(which));
            assert_eq!(missing_scope(Credential::Token(3), scope, more), another(which, one));
        }
    }
}
