//! 個人 API token（`Authorization: Bearer tpt_…`）：給 `telepy` CLI、腳本、CI 用，不必走瀏覽器的 OAuth 同意。
//! 一把 token = 一個使用者 + 一組 scope（MCP 的 scope 加上 `tunnels:manage`）+ 可選的隧道限制 + 到期時間（日期，或站台允許時明說「不會到期」）。
//! REST extractor 與 `/mcp` 都收；REST 只開放 [`rest_route`] 列出的路由（其他一律 403 `token_route`，帳號設定、
//! 密碼、兩步驟、建立 token 本身都不在裡面），每條路由要一個 scope。撤銷立即生效：查詢結果快取 ≤ 5 秒，撤銷時清掉。
//! Personal API tokens for the `telepy` CLI, scripts and CI — no browser consent flow. A token is one user, a set of
//! scopes (the MCP scopes plus `tunnels:manage`), an optional tunnel restriction and an expiry (a date, or an explicit
//! "never" where the site allows it). Both the REST
//! extractor and `/mcp` accept it; on REST only the routes in [`rest_route`] are open (everything else, account
//! settings and token creation included, is a 403 `token_route`), each needing one scope. Revocation is immediate:
//! lookups are cached ≤ 5 s and the cache is cleared on revoke.

use std::sync::Arc;
use std::time::Duration;

use super::mcp::{Credential, McpPrincipal};
use crate::db::{self, api_tokens::ApiToken, Db};

/// 祕密的前綴（祕密掃描工具用它辨識）。/ Secret prefix (lets secret scanners recognise it).
pub const PREFIX: &str = "tpt_";
/// 列表上顯示的開頭長度（含前綴）。/ Characters of the secret shown in lists (prefix included).
pub const SHOWN_PREFIX_LEN: usize = 10;
/// 「不會到期」在 `expires_at`（NOT NULL，字串比較）裡的寫法：一個到不了的時間，所以「還沒過期」的比較照舊成立。
/// How "never expires" is stored in `expires_at` (NOT NULL, compared as text): a time that never comes, so every
/// "not expired yet" comparison keeps working.
pub const NEVER: &str = "9999-12-31 23:59:59.999999";
/// 建立時用來說「不會到期」的值。/ The value that asks for a token without an expiry.
pub const NEVER_WORD: &str = "never";
/// 站台設定 `api_token_max_days` 的上限。/ Upper bound of the site setting.
pub const MAX_DAYS_SETTING: i64 = 3650;
/// 不會到期的 token 這麼多天沒用，就標出來並提醒一次。/ A never-expiring token unused this long is flagged and its owner told once.
pub const UNUSED_DAYS: i64 = 90;
/// 每人最多幾把有效的 token。/ Live tokens per person at most.
pub const MAX_PER_USER: i64 = 50;
/// 每條隧道最多幾把有效的通道 token。/ Live tunnel tokens per tunnel at most.
pub const MAX_PER_TUNNEL: i64 = 20;

/// 通道 token 能拿的 scope：沒有 `tunnels:manage`（它不能管理隧道本身：改金鑰、分享、刪除、再發 token），也沒有
/// `network:scan`（掃描要隧道的 owner / ADMIN，通道 token 只有 VIEW，勾了也永遠被拒；要掃就用 `ssh:exec` 在裝置上跑）。
/// Scopes a tunnel token may carry: everything but `tunnels:manage` (it never manages the tunnel itself) and
/// `network:scan` (scans need owner or ADMIN and a tunnel token only has VIEW, so it could never be used; with
/// `ssh:exec` it can run a scanner on the device itself).
pub fn machine_scopes() -> Vec<&'static str> {
    all_scopes().into_iter().filter(|s| machine_scope_refusal(s).is_none()).collect()
}

/// 通道 token 不能拿的 scope 為什麼不行（建立時的欄位錯誤）。/ Why a tunnel token may not carry a scope (the create field error).
pub fn machine_scope_refusal(scope: &str) -> Option<&'static str> {
    match scope {
        MANAGE => Some("A tunnel token can't manage the tunnel (tunnels:manage)."),
        JOIN => Some("A tunnel token can't make join commands (tunnels:join): a join puts a machine on a person's account."),
        SHARE => Some("A tunnel token can't share its tunnel (tunnels:share): that is for the tunnel's owner or an ADMIN."),
        DELETE => Some("A tunnel token can't delete its tunnel (tunnels:delete): that is for the tunnel's owner or an ADMIN."),
        SCAN => Some("A tunnel token can't scan networks (network:scan): scans need the tunnel's owner or an ADMIN. With ssh:exec it can run a scanner on the device."),
        _ => None,
    }
}
pub const MAX_NAME_CHARS: usize = 100;
/// 查詢結果快取多久（撤銷時直接清掉，所以這只影響其他 process）。/ How long a lookup is cached.
pub const CACHE_TTL: Duration = Duration::from_secs(5);
/// 「最後使用」最多多久寫一次。/ How often last-use may be written.
pub const TOUCH_EVERY: Duration = Duration::from_secs(60);

/// token 能拿的 scope：MCP 的全部 + `tunnels:manage`（REST 的寫入：建立 / 修改 / 標籤 / 結束 session；分享是 [`SHARE`]，刪除是 [`DELETE`]）。
/// Scopes a token may carry: every MCP scope plus `tunnels:manage` (REST writes; not sharing, [`SHARE`], nor deleting, [`DELETE`]).
pub const MANAGE: &str = "tunnels:manage";
/// 發 / 查 / 取消加入指令（新加入與重新加入）。`tunnels:manage` 包含它，所以舊的 token 照樣能用；OAuth 登入也能拿，
/// 但要明說（`oauth::OPT_IN_SCOPES`）。
/// Make, check and cancel join commands (new joins and rejoins). `tunnels:manage` includes it, so older tokens keep
/// working; an OAuth sign-in may hold it too, when asked for by name (`oauth::OPT_IN_SCOPES`).
pub const JOIN: &str = "tunnels:join";

/// 決定誰能用通道：分享、改權限、停止，自己的群組，和回覆存取申請。[`DELETE`] 是刪除通道（以及刪除前的檢查、刪到一半跳過裝置）。
/// **兩個都不包含在 `tunnels:manage` 裡**：做了之後撤銷 token 也收不回來，所以要另外給、給的時候要再確認一次
/// （`oauth::DANGER_SCOPES`）。分出來之前就有 `tunnels:manage` 的 token，升級時補上（`db::schema::migrations` 的
/// `manage_tokens_keep`），原本能做的事不會少。
/// Deciding who may use a tunnel: sharing, changing a level, stopping, one's own groups, and answering access requests. [`DELETE`]
/// is deleting a tunnel (with the check before it and skipping the device half way). **Neither is part of
/// `tunnels:manage`**: revoking the token takes back nothing it did, so each is given apart and confirmed once more
/// (`oauth::DANGER_SCOPES`). Tokens that held `tunnels:manage` before the split got them at the upgrade
/// (`manage_tokens_keep` in `db::schema::migrations`), so nothing they could do is lost.
pub const SHARE: &str = "tunnels:share";
pub const DELETE: &str = "tunnels:delete";

/// 一組 scope 有沒有給 `needed`：`tunnels:manage` 也算有 `tunnels:join`。/ Whether scopes grant `needed`:
/// `tunnels:manage` counts as `tunnels:join` too.
pub fn grants(scopes: &[String], needed: &str) -> bool {
    scopes.iter().any(|s| s == needed || (needed == JOIN && s == MANAGE))
}

/// 這個 scope 的路由只給人自己用的憑證（`telepy login`、個人 API token）；別的 app 有這個 scope 也不行，它們用 MCP 的工具。
/// Whether a scope's routes are only for what people use themselves (`telepy login`, personal API tokens): another app is
/// refused even when it holds the scope, and uses its MCP tools.
pub fn for_people_only(scope: &str) -> bool {
    scope == SHARE
}

pub fn all_scopes() -> Vec<&'static str> {
    crate::oauth::SCOPES.iter().map(|(n, _)| *n).chain(std::iter::once(MANAGE)).collect()
}

/// 把 `scope` 補進照標準順序排好的一組裡（已經有就不動）。/ Puts `scope` where it belongs in a list in canonical order (left alone when it is there).
pub fn with_scope(mut held: Vec<String>, scope: &str) -> Vec<String> {
    if !held.iter().any(|s| s == scope) {
        let after: Vec<&str> = all_scopes().into_iter().skip_while(|s| *s != scope).collect();
        let at = held.iter().position(|s| after.contains(&s.as_str())).unwrap_or(held.len());
        held.insert(at, scope.to_string());
    }
    held
}

/// 檢查並依標準順序排好；至少一個。/ Validate and put in canonical order; at least one.
pub fn parse_scopes(requested: &[String]) -> Result<Vec<String>, String> {
    if requested.is_empty() {
        return Err("Pick at least one scope.".into());
    }
    let all = all_scopes();
    if let Some(bad) = requested.iter().find(|s| !all.contains(&s.as_str())) {
        return Err(format!("Unknown scope: {bad}"));
    }
    // `tunnels:manage` 包含 `tunnels:join`：一起記下，清單才照實說它能做什麼。/ `tunnels:manage` includes `tunnels:join`:
    // stored together, so the list says what the token can really do.
    let manage = requested.iter().any(|r| r == MANAGE);
    Ok(all.into_iter().filter(|s| requested.iter().any(|r| r == s) || (manage && *s == JOIN)).map(str::to_string).collect())
}

pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the token a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("Keep the name under {MAX_NAME_CHARS} characters."));
    }
    if name.chars().any(char::is_control) {
        return Err("The name can't contain control characters.".into());
    }
    Ok(name.to_string())
}

pub fn looks_like_token(raw: &str) -> bool {
    raw.starts_with(PREFIX)
}

/// 新祕密：`tpt_` + 43 字元 base64url（256 位元）。/ A new secret: `tpt_` + 256 random bits.
pub fn new_secret() -> String {
    crate::oauth::random_token(PREFIX)
}

pub fn shown_prefix(secret: &str) -> String {
    secret.chars().take(SHOWN_PREFIX_LEN).collect()
}

// ---------------------------------------------------------------- REST routes

/// 一條路由的隧道從哪裡來（token 有隧道限制時要檢查）。/ Where a route's tunnel comes from (for restricted tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelRef {
    /// 跟隧道無關（個人資料、清單——清單由 handler 照限制過濾）。/ Not about one tunnel (lists are filtered by the handler).
    None,
    /// 路徑上的隧道 id，extractor 檢查。/ The tunnel id in the path, checked by the extractor.
    Path(i64),
    /// handler 自己檢查（id 在 body，或要先查一列才知道）。/ The handler checks it (id in the body or behind a lookup).
    Handler,
    /// 只給沒有隧道限制的 token（建立隧道、帳號清單、加入裝置…）。/ Unrestricted tokens only.
    Unrestricted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRoute {
    /// 需要的 scope；`None` = 任何 token 都行。/ The scope needed; `None` = any token.
    pub scope: Option<&'static str>,
    pub tunnel: TunnelRef,
}

/// 白名單的一列：方法（`GET|POST`，`*` = 任何）、路徑樣式（每段：字面、`a|b` 擇一、`{t}` = 隧道 id（整數）、`*` = 任一段）、
/// 需要的 scope（`None` = 任何 token）、隧道從哪裡來。表格化讓 [`routes_catalogue`] 與「每列都對得到 OpenAPI 路徑」的測試
/// 能逐列檢查。/ One allow-list row: methods (`*` = any), a path pattern (per segment: a literal, `a|b`, `{t}` = the
/// tunnel id (an integer) or `*` = any segment), the scope (`None` = any token) and where the tunnel comes from. Kept as a
/// table so the catalogue and the "every row matches an OpenAPI path" test can walk it.
#[derive(Debug, Clone, Copy)]
pub struct RouteRule {
    pub methods: &'static str,
    pub pattern: &'static str,
    pub scope: Option<&'static str>,
    pub tunnel: TunnelFrom,
}

/// [`TunnelRef`] 的「種類」（表格用，沒有 id）。/ The kind of [`TunnelRef`], without the id (for the table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelFrom {
    None,
    Path,
    Handler,
    Unrestricted,
}

impl TunnelFrom {
    pub fn as_str(self) -> &'static str {
        match self {
            TunnelFrom::None => "none",
            TunnelFrom::Path => "path",
            TunnelFrom::Handler => "handler",
            TunnelFrom::Unrestricted => "unrestricted",
        }
    }
}

/// 看得到隧道（清單、狀態）；通道 token 一定有。/ Seeing tunnels (list, status); a tunnel token always has it.
pub const READ: &str = "tunnels:read";
const EXEC: &str = "ssh:exec";
const FILES: &str = "ssh:files";
const SCAN: &str = "network:scan";
const BROWSER: &str = "browser:use";
const PROXY: &str = "proxy:use";

const fn rule(methods: &'static str, pattern: &'static str, scope: &'static str, tunnel: TunnelFrom) -> RouteRule {
    RouteRule { methods, pattern, scope: Some(scope), tunnel }
}

/// token 能打的 REST 路由（白名單，第一個符合的算數）。沒列到 = 不開放給 token。
/// The REST routes a token may call (an allow-list; the first matching row wins). Anything else is closed to tokens.
pub const ROUTES: &[RouteRule] = {
    use TunnelFrom::*;
    &[
        RouteRule { methods: "GET", pattern: "/api/auth/user/profile", scope: Option::None, tunnel: None },
        // 自己的 token 清單與呼叫紀錄（唯讀；`telepy api tokens` / `api activity`）。建立 / 撤銷仍只限網頁登入。
        // Your own tokens and call log, read-only (`telepy api tokens` / `api activity`); create / revoke stay web-only.
        RouteRule { methods: "GET", pattern: "/api/auth/tokens", scope: Option::None, tunnel: None },
        RouteRule { methods: "GET", pattern: "/api/auth/tokens/calls", scope: Option::None, tunnel: None },
        RouteRule { methods: "GET", pattern: "/api/auth/tokens/calls/stats", scope: Option::None, tunnel: None },
        // 自己的 SSH 公鑰（唯讀；`telepy keys`、在網頁加完金鑰後等它出現）。新增 / 改 / 刪仍只限網頁登入：一把金鑰是一個身分，
        // 被偷的 token 不能藉此留下一把永遠進得去的金鑰。
        // Your own SSH public keys, read-only (`telepy keys`, waiting for a key added in the web). Adding / changing /
        // deleting stays web-only: a key is an identity, and a stolen token must not leave a key behind that keeps working.
        RouteRule { methods: "GET", pattern: "/api/reverse/user/keys", scope: Option::None, tunnel: None },
        // 自己的密碼與兩步驟（`telepy password`、`telepy mfa`）。每個寫入在請求本身就要證明是本人：目前的密碼、驗證碼或復原碼；
        // 從 token 設第一個因素要帳號密碼（`api::mfa::totp_setup`）。passkey 只能在網頁（終端機做不了 WebAuthn）。
        // Your own password and two-step sign-in (`telepy password`, `telepy mfa`). Every write proves it's you in the
        // request itself: the current password, a code or a recovery code; the first factor from a token needs the
        // account password (`api::mfa::totp_setup`). Passkeys stay in the web app (a terminal can't do WebAuthn).
        RouteRule { methods: "POST", pattern: "/api/auth/password", scope: Option::None, tunnel: None },
        RouteRule { methods: "GET", pattern: "/api/auth/mfa", scope: Option::None, tunnel: None },
        RouteRule { methods: "POST", pattern: "/api/auth/mfa/totp/setup|enable", scope: Option::None, tunnel: None },
        RouteRule { methods: "DELETE", pattern: "/api/auth/mfa/totp", scope: Option::None, tunnel: None },
        RouteRule { methods: "POST", pattern: "/api/auth/mfa/recovery-codes", scope: Option::None, tunnel: None },
        // 讀：隧道、狀態、連線紀錄、帳號、ssh config、群組、區網主機、裝置身分。/ Reads.
        rule("GET", "/api/reverse/server/dashboard", READ, None),
        rule("GET", "/api/reverse/server/keys", READ, None),
        rule("GET", "/api/reverse/server/status/ports|latency", READ, None),
        rule("GET", "/api/reverse/server/keys/{t}", READ, Path),
        rule("GET", "/api/reverse/server/{t}/connections|usernames|host-key|device-install", READ, Path),
        rule("GET", "/api/reverse/server/{t}/lan/hosts", READ, Path),
        rule("GET", "/api/reverse/server/{t}/lan/schedule", READ, Path),
        // 「這台電腦的 ssh 進得去嗎」（只讀；POST 是因為要送指紋清單）。/ "Will this computer's ssh get in?" (a read; POST carries the fingerprints).
        rule("POST", "/api/reverse/server/{t}/ssh-check", READ, Path),
        rule("GET", "/api/reverse/lan/topology", READ, None),
        rule("GET", "/tunnels/server/config/{t}", READ, Path),
        rule("GET", "/api/reverse/tunnel-groups", READ, None),
        rule("GET", "/api/sessions", READ, None),
        // 自己最近被結束的 session（`telepy vpn` 斷線時問：被結束的就不重連）。/ One's own recently ended sessions (`telepy vpn` asks when its connection drops).
        rule("GET", "/api/sessions/ended", READ, None),
        // 在裝置上跑指令：REST 版的 MCP session；錄影 = 終端機輸出，所以也算這個。/ Exec sessions; recordings are terminal output.
        rule("GET|POST", "/api/ai/sessions", EXEC, Handler),
        rule("DELETE", "/api/ai/sessions/*", EXEC, Handler),
        rule("POST", "/api/ai/sessions/*/exec", EXEC, Handler),
        // 把自己「已登記」的金鑰放上這台裝置的清單（只能是自己的、只到自己能用的帳號）：能在那個帳號跑指令的人本來就能把
        // 金鑰加進 authorized_keys，所以跟 exec 同一個 scope；登記新金鑰仍只限網頁。
        // Put your own, already registered key on the device's list (yours only, only into accounts you may use): whoever
        // can run commands as that account could append a key anyway, hence exec's scope. Registering a key stays web-only.
        rule("POST", "/api/reverse/server/{t}/device-keys", EXEC, Path),
        // 喚醒一台區網主機 = 在裝置上跑一段指令。/ Waking a LAN host = running a command on the device.
        rule("POST", "/api/reverse/server/{t}/lan/hosts/*/wake", EXEC, Path),
        // `?tunnel_id=` 由 handler 對照 token 的隧道限制。/ The handler checks `?tunnel_id=` against the token's tunnel limit.
        rule("GET", "/api/snippets", EXEC, Handler),
        rule("GET", "/api/recordings", EXEC, Handler),
        rule("GET", "/api/recordings/*/cast", EXEC, Handler),
        // 檔案：SFTP 的每個操作。/ Files: every SFTP operation.
        rule("*", "/api/sftp/*/{t}/*", FILES, Path),
        // 區網主機的檔案 session（之後的操作照樣走 /api/sftp，帳號位置放 `~<代號>`）。/ LAN host file sessions.
        rule("POST", "/api/reverse/server/{t}/lan/hosts/*/files", FILES, Path),
        rule("GET", "/api/reverse/server/{t}/lan/files", FILES, Path),
        rule("DELETE", "/api/reverse/server/{t}/lan/files/*", FILES, Path),
        rule("GET|POST", "/api/reverse/server/{t}/lan/scan", SCAN, Path),
        // 定時重掃與「檢查這台」都是掃描。/ Scheduled rescans and single-host checks are scans.
        rule("PUT|DELETE", "/api/reverse/server/{t}/lan/schedule", SCAN, Path),
        rule("POST", "/api/reverse/server/{t}/lan/hosts/*/check", SCAN, Path),
        rule("POST", "/api/reverse/server/{t}/lan/hosts/*/os", SCAN, Path),
        // 瀏覽器：REST 版的 MCP browser_*（session 只屬於開它的那把，隧道在開的時候檢查）。/ Scripted browsers.
        rule("GET", "/api/reverse/server/{t}/remote-browser/ports", BROWSER, Path),
        // 確認裝置自己某個 port 是 http 還是 https（面板的「猜測」）。/ Check whether one of the device's ports is http or https.
        rule("GET", "/api/reverse/server/{t}/remote-browser/ports/*/check", BROWSER, Path),
        rule("GET|POST", "/api/browser/sessions", BROWSER, Handler),
        // 裝置代理：能代理的通道、開著的代理 session（連線本身走 /ws/proxy/ 或代理入口，不在 REST）。
        // The device proxy: the tunnels it may use and its open sessions (connections themselves ride /ws/proxy/ or the proxy endpoint, not REST).
        rule("GET", "/api/proxy/tunnels", PROXY, Handler),
        rule("GET", "/api/proxy/sessions", PROXY, Handler),
        rule("DELETE", "/api/proxy/sessions/*", PROXY, Handler),
        rule("DELETE", "/api/browser/sessions/*", BROWSER, Handler),
        rule("POST", "/api/browser/sessions/*/navigate|click|type", BROWSER, Handler),
        rule("GET", "/api/browser/sessions/*/text|screenshot", BROWSER, Handler),
        // 管理：建立 / 改隧道、標籤、帳號、區網主機、加入裝置、結束 session。/ Management writes.
        rule("POST", "/api/reverse/server/keys", MANAGE, Unrestricted),
        rule("PATCH|PUT", "/api/reverse/server/keys/{t}", MANAGE, Path),
        // 刪除通道是它自己的 scope：刪除前的檢查、刪除、刪到一半跳過裝置。/ Deleting a tunnel is a scope of its own:
        // the check before it, the delete, skipping the device half way.
        rule("DELETE", "/api/reverse/server/keys/{t}", DELETE, Path),
        rule("GET", "/api/reverse/server/{t}/delete-check", DELETE, Path),
        rule("POST", "/api/reverse/server/{t}/delete/skip-device", DELETE, Path),
        // 裝置上的服務：盤點、改名。/ The device's service: survey, rename.
        rule("POST", "/api/reverse/server/{t}/device-install/survey|rename|tidy|switch|update", MANAGE, Path),
        // 重新加入這條通道：發一張只認它的加入指令。/ Rejoin this tunnel: a join command bound to it.
        rule("POST", "/api/reverse/server/{t}/rejoin", JOIN, Path),
        // Telepy 在裝置上代跑：handler 另外要 `ssh:exec`（`api::rejoin_run::EXEC_SCOPE`）。/ Telepy runs it on the device: the
        // handler also asks for `ssh:exec` (`api::rejoin_run::EXEC_SCOPE`).
        rule("POST", "/api/reverse/server/{t}/rejoin/run", JOIN, Path),
        rule("PUT", "/api/reverse/server/{t}/labels", MANAGE, Path),
        rule("PUT|DELETE", "/api/reverse/server/{t}/pin", MANAGE, Path),
        rule("PATCH", "/api/reverse/server/{t}/default-username", MANAGE, Path),
        rule("POST", "/api/reverse/server/{t}/lan/hosts", MANAGE, Path),
        rule("PATCH|DELETE", "/api/reverse/server/{t}/lan/hosts/*", MANAGE, Path),
        // 注意一台主機（自己的偏好，跟釘選一樣）。/ Watching a host (a personal choice, like a pin).
        rule("PUT|DELETE", "/api/reverse/server/{t}/lan/hosts/*/watch", MANAGE, Path),
        // 分享：誰能用這條通道，和回覆存取申請（申請是哪條通道的由 handler 看）。/ Sharing: who may use a tunnel, and answering access
        // requests (the handler checks whose tunnel a request is about).
        rule("POST", "/tunnels/share/{t}", SHARE, Path),
        rule("PATCH", "/tunnels/share/{t}/*", SHARE, Path),
        rule("PATCH", "/tunnels/share/{t}/*/expiry|allowed-usernames", SHARE, Path),
        rule("PATCH", "/tunnels/update-permission/{t}/*", SHARE, Path),
        rule("DELETE", "/tunnels/unshare/{t}/*", SHARE, Path),
        rule("GET", "/tunnels/shared-users|available-users/{t}", SHARE, Path),
        rule("GET|POST", "/api/reverse/server/{t}/group-shares", SHARE, Path),
        rule("PATCH|DELETE", "/api/reverse/server/{t}/group-shares/*", SHARE, Path),
        rule("GET", "/api/reverse/server/{t}/access-requests", SHARE, Path),
        rule("POST", "/api/reverse/access-requests/*/approve|deny", SHARE, Handler),
        // 自己的群組不屬於哪一條通道，所以只給不限通道的 token。/ One's own groups belong to no tunnel: only for a token without a limit.
        rule("GET|POST", "/api/user/groups", SHARE, Unrestricted),
        rule("PATCH|DELETE", "/api/user/groups/*", SHARE, Unrestricted),
        rule("POST", "/api/user/groups/*/preview|members", SHARE, Unrestricted),
        rule("GET|POST", "/api/reverse/server/usernames", MANAGE, Unrestricted),
        rule("PATCH|PUT|DELETE", "/api/reverse/server/usernames/*", MANAGE, Unrestricted),
        rule("POST", "/api/reverse/join", JOIN, Unrestricted),
        // 隧道限制由 handler 看：限制內通道的重新加入票可以跟（`api::join::token_may_follow`）。/ The handler checks
        // the tunnel limit: rejoin tickets of the token's own tunnels may be followed.
        rule("GET|DELETE", "/api/reverse/join/*", JOIN, Handler),
        rule("DELETE", "/api/sessions/*", MANAGE, Unrestricted),
    ]
};

/// 只給 `telepy login` 瀏覽器登入的列（`telepy admin users`：列出 / 建立帳號、重設密碼、核准註冊）。白名單只讓請求走到
/// handler；真正的門是 handler 的 `api::admin_cli::guard`：個人 / 通道 token、其他 app 一律 `cli_sign_in_required`，每個
/// 寫入都要一個新的驗證碼或復原碼。分一張表，目錄才能說「API token 不行、`telepy login` 可以」。啟用 / 停用、管理員旗標、
/// 重設兩步驟、角色與權限都不在這裡。
/// Rows for `telepy login` browser sign-ins only (`telepy admin users`: list / create accounts, reset passwords,
/// approve sign-ups). The allow-list only lets the request reach its handler; the real door is
/// `api::admin_cli::guard` there: personal / tunnel tokens and other apps get `cli_sign_in_required`, and every write
/// carries a fresh authenticator or recovery code. A table of its own so the catalogue can say "not API tokens,
/// `telepy login` yes". Enabling / disabling, the admin flag, the two-step reset, roles and access are not here.
///
/// `static`，不是 `const`：[`cli_only`] 用位址認出一列是不是這張表的，`const` 每次用到都可能是另一份，位址就對不上。
/// `static`, not `const`: [`cli_only`] tells a row of this table by its address, and every use of a `const` may be
/// another copy, whose address would not match.
pub static CLI_ROUTES: &[RouteRule] = {
    use TunnelFrom::*;
    &[
        RouteRule { methods: "GET|POST", pattern: "/api/user/users", scope: Option::None, tunnel: None },
        RouteRule { methods: "GET", pattern: "/api/user/users/*/password", scope: Option::None, tunnel: None },
        RouteRule { methods: "POST|DELETE", pattern: "/api/user/users/*/password-link", scope: Option::None, tunnel: None },
        RouteRule { methods: "POST", pattern: "/api/user/users/*/temporary-password", scope: Option::None, tunnel: None },
        RouteRule { methods: "GET", pattern: "/api/user/registrations", scope: Option::None, tunnel: None },
        RouteRule { methods: "POST", pattern: "/api/user/registrations/*/approve|decline", scope: Option::None, tunnel: None },
    ]
};

impl RouteRule {
    fn allows_method(&self, method: &str) -> bool {
        self.methods == "*" || self.methods.split('|').any(|m| m == method)
    }

    /// 路徑符合嗎；符合時回 `{t}` 那段的隧道 id（沒有就 None）。/ Whether the path matches; with the `{t}` tunnel id.
    fn match_path(&self, path: &str) -> Option<Option<i64>> {
        let want: Vec<&str> = self.pattern.trim_matches('/').split('/').collect();
        let got: Vec<&str> = path.trim_matches('/').split('/').collect();
        if want.len() != got.len() {
            return Option::None;
        }
        let mut tunnel = Option::None;
        for (w, g) in want.iter().zip(&got) {
            match *w {
                "*" => {}
                "{t}" => tunnel = Some(g.parse::<i64>().ok()?),
                alts => {
                    if !alts.split('|').any(|a| a == *g) {
                        return Option::None;
                    }
                }
            }
        }
        Some(tunnel)
    }
}

/// 這個請求符合哪一列（第一個；[`ROUTES`] 再 [`CLI_ROUTES`]）。/ The first allow-list row matching a request ([`ROUTES`], then [`CLI_ROUTES`]).
pub fn matching_rule(method: &str, path: &str) -> Option<(&'static RouteRule, Option<i64>)> {
    ROUTES.iter().chain(CLI_ROUTES).find_map(|r| if r.allows_method(method) { r.match_path(path).map(|t| (r, t)) } else { Option::None })
}

/// 這條路由只給 `telepy login` 的瀏覽器登入（[`CLI_ROUTES`]）。/ Whether a route is for `telepy login` sign-ins only.
pub fn cli_only(method: &str, path: &str) -> bool {
    matching_rule(method, path).is_some_and(|(r, _)| CLI_ROUTES.iter().any(|c| std::ptr::eq(c, r)))
}

/// token 能打的 REST 路由（白名單）。沒列到 = 不開放給 token。/ The REST routes a token may call (an allow-list).
pub fn rest_route(method: &str, path: &str) -> Option<TokenRoute> {
    let (r, id) = matching_rule(method, path)?;
    let tunnel = match r.tunnel {
        TunnelFrom::None => TunnelRef::None,
        TunnelFrom::Path => TunnelRef::Path(id?),
        TunnelFrom::Handler => TunnelRef::Handler,
        TunnelFrom::Unrestricted => TunnelRef::Unrestricted,
    };
    Some(TokenRoute { scope: r.scope, tunnel })
}

/// OpenAPI 路徑樣板 → 一個符合它的具體路徑（每個 `{參數}` 換成 `1`），拿來問 [`rest_route`] / `features::for_route`。
/// An OpenAPI path template → a concrete path for it (every `{param}` becomes `1`), to ask the matchers.
pub fn sample_path(template: &str) -> String {
    template.split('/').map(|seg| if seg.starts_with('{') && seg.ends_with('}') { "1" } else { seg }).collect::<Vec<_>>().join("/")
}

// ---------------------------------------------------------------- lookup

/// token 查詢快取 + token 和登入「最後使用」的節流（`AppState.api_tokens`）。/ Lookup cache for tokens, and the last-use throttle of tokens and sign-ins.
pub struct TokenCache {
    /// SHA-256 → 那一列（None = 查無）。/ Hash → row (None = no such token).
    by_hash: moka::sync::Cache<String, Option<Arc<ApiToken>>>,
    touched: moka::sync::Cache<Credential, ()>,
}

impl Default for TokenCache {
    fn default() -> Self {
        Self {
            by_hash: moka::sync::Cache::builder().time_to_live(CACHE_TTL).max_capacity(10_000).build(),
            touched: moka::sync::Cache::builder().time_to_live(TOUCH_EVERY).max_capacity(10_000).build(),
        }
    }
}

impl TokenCache {
    /// 祕密 → 有效的 token（未撤銷、未過期）。/ Secret → a live token.
    pub async fn lookup(&self, db: &Db, secret: &str) -> sqlx::Result<Option<Arc<ApiToken>>> {
        let hash = crate::oauth::hash_token(secret);
        let row = match self.by_hash.get(&hash) {
            Some(hit) => hit,
            None => {
                let row = db::api_tokens::by_hash(db, &hash).await?.map(Arc::new);
                self.by_hash.insert(hash, row.clone());
                row
            }
        };
        Ok(row.filter(|t| t.is_active(&crate::util::now_db())))
    }

    /// 撤銷後清快取（同一個 process 立刻生效）。/ Clear after a revocation (immediate in this process).
    pub fn invalidate(&self) {
        self.by_hash.invalidate_all();
    }

    /// 記「最後使用」（每把 token、每個登入最多每分鐘一次）；換登入換到的第一次用，也在這裡記下它到了。要排隊等寫入，所以等這次呼叫一定留得下紀錄了才叫它：排隊時
    /// 走掉的也要有紀錄。
    /// Record the last use, at most once a minute per token or sign-in; and that what a renewal gave has arrived, the first time it is used. It waits for its turn to
    /// write, so it is called once the call itself is sure to be on record: one dropped while it waits is to be there too.
    pub async fn note_use(&self, db: &Db, caller: &McpPrincipal) {
        let credential = caller.credential;
        if let (Credential::Grant(id), Some(refresh)) = (credential, &caller.renewed) {
            // 記不下來就等下一次用。/ When it can't be noted, the next use does.
            if let Err(e) = db::oauth::renewal_arrived(db, id, refresh).await {
                tracing::warn!(error = %e, grant_id = id, "cannot note that a renewed sign-in reached its app");
            }
        }
        if self.touched.contains_key(&credential) {
            return;
        }
        self.touched.insert(credential, ());
        let noted = match credential {
            Credential::Token(id) => db::api_tokens::touch(db, id, caller.ip.as_deref()).await,
            Credential::Grant(id) => db::oauth::grant_touch(db, id).await,
            Credential::Web(_) => Ok(()),
        };
        if let Err(e) = noted {
            tracing::warn!(error = %e, ?credential, "cannot note when a token or a sign-in was last used");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 角色與管理員維護的群組只給網頁登入的管理員：token 一律走不到，功能權限表也不擋它們（處理函式自己檢查 admin）。
    /// Roles and admin-kept groups are for web-signed-in admins only: no token reaches them, and the feature table leaves
    /// them alone (the handlers check admin themselves).
    #[test]
    fn roles_and_admin_kept_groups_are_never_open_to_tokens() {
        for (m, p) in [
            ("GET", "/api/access"),
            ("POST", "/api/access/groups"),
            ("PATCH", "/api/access/groups/3"),
            ("DELETE", "/api/access/groups/3"),
            ("PUT", "/api/access/grants"),
            ("POST", "/api/access/share-groups"),
            ("PATCH", "/api/access/share-groups/3"),
            ("DELETE", "/api/access/share-groups/3"),
            ("POST", "/api/access/share-groups/3/preview"),
            ("POST", "/api/access/groups/3/preview"),
            ("POST", "/api/access/groups/3/members"),
            ("POST", "/api/access/share-groups/3/members"),
        ] {
            assert!(rest_route(m, p).is_none(), "{m} {p} must not be on the token allow-list");
            assert_eq!(crate::features::for_route(m, p), None, "{m} {p}");
        }
    }

    #[test]
    fn scopes_are_checked_and_ordered() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_scopes(&s(&["tunnels:manage", "tunnels:read"])).unwrap(), s(&["tunnels:read", "tunnels:join", "tunnels:manage"]), "manage brings the join it includes");
        // 分享和刪除都不在「管理」裡：要自己點名、再確認一次，通道 token 永遠拿不到。/ Neither sharing nor deleting is part of
        // "manage": each is named by itself and confirmed once more, and a tunnel token never holds it.
        assert_eq!(parse_scopes(&s(&["tunnels:manage", "tunnels:delete", "tunnels:share"])).unwrap(), s(&["tunnels:join", "tunnels:share", "tunnels:delete", "tunnels:manage"]));
        for apart in ["tunnels:share", "tunnels:delete"] {
            assert!(!grants(&s(&["tunnels:read", "tunnels:join", "tunnels:manage"]), apart) && grants(&s(&[apart]), apart), "{apart}");
            assert!(!machine_scopes().contains(&apart) && machine_scope_refusal(apart).is_some(), "{apart}");
            assert!(crate::oauth::is_danger_scope(apart) && crate::oauth::is_opt_in_scope(apart), "{apart}");
        }
        assert!(crate::oauth::DANGER_SCOPES.iter().all(|(d, _)| crate::oauth::is_opt_in_scope(d)), "what needs a second confirmation is never given unasked");
        assert_eq!(parse_scopes(&s(&["ssh:exec", "ssh:exec"])).unwrap(), s(&["ssh:exec"]));
        assert!(parse_scopes(&[]).is_err());
        assert!(parse_scopes(&s(&["admin"])).is_err());
        assert!(all_scopes().contains(&"browser:use"));
    }

    #[test]
    fn names_and_secrets() {
        assert_eq!(validate_name("  ci deploy ").unwrap(), "ci deploy");
        assert!(validate_name(" ").is_err());
        assert!(validate_name(&"x".repeat(101)).is_err());
        assert!(validate_name("a\nb").is_err());
        let s = new_secret();
        assert!(looks_like_token(&s) && s.len() > 40);
        assert_eq!(shown_prefix(&s).len(), SHOWN_PREFIX_LEN);
        assert!(!looks_like_token("eyJhbGciOi"));
    }

    #[test]
    fn rest_routes_are_an_allow_list() {
        use TunnelRef::*;
        let rule = |scope: &'static str, tunnel| Some(TokenRoute { scope: Some(scope), tunnel });
        let cases: &[(&str, &str, Option<TokenRoute>)] = &[
            ("GET", "/api/auth/user/profile", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/reverse/server/dashboard", rule("tunnels:read", None)),
            ("GET", "/api/reverse/server/keys/4", rule("tunnels:read", Path(4))),
            ("GET", "/tunnels/server/config/7", rule("tunnels:read", Path(7))),
            ("GET", "/api/reverse/server/7/connections", rule("tunnels:read", Path(7))),
            ("GET", "/api/reverse/server/7/device-install", rule("tunnels:read", Path(7))),
            ("POST", "/api/reverse/server/7/device-install/survey", rule("tunnels:manage", Path(7))),
            ("POST", "/api/reverse/server/7/device-install/rename", rule("tunnels:manage", Path(7))),
            ("POST", "/api/reverse/server/7/device-install/tidy", rule("tunnels:manage", Path(7))),
            ("POST", "/api/reverse/server/7/device-install/switch", rule("tunnels:manage", Path(7))),
            ("POST", "/api/reverse/server/7/device-install/update", rule("tunnels:manage", Path(7))),
            ("POST", "/api/reverse/server/7/rejoin", rule("tunnels:join", Path(7))),
            ("POST", "/api/reverse/server/7/rejoin/run", rule("tunnels:join", Path(7))),
            ("POST", "/api/ai/sessions", rule("ssh:exec", Handler)),
            ("POST", "/api/ai/sessions/ais_x/exec", rule("ssh:exec", Handler)),
            ("GET", "/api/recordings/3/cast", rule("ssh:exec", Handler)),
            ("GET", "/api/sftp/download/4/root", rule("ssh:files", Path(4))),
            ("GET", "/api/sftp/download-progress/4/k3y", rule("ssh:files", Path(4))),
            ("POST", "/api/reverse/server/4/lan/hosts/9/files", rule("ssh:files", Path(4))),
            ("DELETE", "/api/reverse/server/4/lan/files/~abc", rule("ssh:files", Path(4))),
            ("GET", "/api/sftp/list/4/~abc", rule("ssh:files", Path(4))),
            ("POST", "/api/sftp/upload/4/root", rule("ssh:files", Path(4))),
            ("POST", "/api/reverse/server/4/lan/scan", rule("network:scan", Path(4))),
            ("GET", "/api/reverse/lan/topology", rule("tunnels:read", None)),
            ("POST", "/api/reverse/server/4/lan/hosts", rule("tunnels:manage", Path(4))),
            ("PATCH", "/api/reverse/server/4/lan/hosts/9", rule("tunnels:manage", Path(4))),
            ("DELETE", "/api/reverse/server/4/lan/hosts/9", rule("tunnels:manage", Path(4))),
            ("GET", "/api/reverse/server/4/lan/hosts", rule("tunnels:read", Path(4))),
            ("POST", "/api/browser/sessions", rule("browser:use", Handler)),
            ("GET", "/api/browser/sessions", rule("browser:use", Handler)),
            ("POST", "/api/browser/sessions/aib_x/navigate", rule("browser:use", Handler)),
            ("GET", "/api/browser/sessions/aib_x/screenshot", rule("browser:use", Handler)),
            ("DELETE", "/api/browser/sessions/aib_x", rule("browser:use", Handler)),
            ("GET", "/api/browser/sessions/aib_x/navigate", Option::None),
            ("POST", "/api/reverse/server/keys", rule("tunnels:manage", Unrestricted)),
            ("PATCH", "/api/reverse/server/keys/4", rule("tunnels:manage", Path(4))),
            ("DELETE", "/api/reverse/server/keys/4", rule("tunnels:delete", Path(4))),
            ("GET", "/api/reverse/server/4/delete-check", rule("tunnels:delete", Path(4))),
            ("POST", "/api/reverse/server/4/delete/skip-device", rule("tunnels:delete", Path(4))),
            // 分享、自己的群組、回覆申請：同一個 scope。要求更多、收回申請、離開群組只在網頁。
            // Sharing, one's own groups and answering requests: one scope. Asking for more, withdrawing that and leaving a group stay in the web.
            ("POST", "/tunnels/share/4", rule("tunnels:share", Path(4))),
            ("PATCH", "/tunnels/share/4/9", rule("tunnels:share", Path(4))),
            ("PATCH", "/tunnels/share/4/9/expiry", rule("tunnels:share", Path(4))),
            ("PATCH", "/tunnels/share/4/9/allowed-usernames", rule("tunnels:share", Path(4))),
            ("PATCH", "/tunnels/update-permission/4/9", rule("tunnels:share", Path(4))),
            ("DELETE", "/tunnels/unshare/4/9", rule("tunnels:share", Path(4))),
            ("GET", "/tunnels/shared-users/4", rule("tunnels:share", Path(4))),
            ("GET", "/tunnels/available-users/4", rule("tunnels:share", Path(4))),
            ("GET", "/api/reverse/server/4/group-shares", rule("tunnels:share", Path(4))),
            ("POST", "/api/reverse/server/4/group-shares", rule("tunnels:share", Path(4))),
            ("PATCH", "/api/reverse/server/4/group-shares/2", rule("tunnels:share", Path(4))),
            ("DELETE", "/api/reverse/server/4/group-shares/2", rule("tunnels:share", Path(4))),
            ("GET", "/api/reverse/server/4/access-requests", rule("tunnels:share", Path(4))),
            ("POST", "/api/reverse/access-requests/7/approve", rule("tunnels:share", Handler)),
            ("POST", "/api/reverse/access-requests/7/deny", rule("tunnels:share", Handler)),
            ("GET", "/api/user/groups", rule("tunnels:share", Unrestricted)),
            ("POST", "/api/user/groups", rule("tunnels:share", Unrestricted)),
            ("PATCH", "/api/user/groups/3", rule("tunnels:share", Unrestricted)),
            ("DELETE", "/api/user/groups/3", rule("tunnels:share", Unrestricted)),
            ("POST", "/api/user/groups/3/preview", rule("tunnels:share", Unrestricted)),
            ("POST", "/api/user/groups/3/members", rule("tunnels:share", Unrestricted)),
            ("POST", "/api/reverse/server/4/access-requests", Option::None),
            ("DELETE", "/api/reverse/access-requests/7", Option::None),
            ("DELETE", "/api/user/groups/3/membership", Option::None),
            ("DELETE", "/api/sessions/12", rule("tunnels:manage", Unrestricted)),
            // 帳號、兩步驟、token 本身、管理員設定、網頁登入：token 不能碰。/ Never reachable with a token.
            ("GET", "/api/auth/tokens", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/auth/tokens/calls", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/auth/tokens/calls/stats", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/auth/tokens", Option::None),
            ("DELETE", "/api/auth/tokens/3", Option::None),
            ("GET", "/api/auth/tokens/routes", Option::None),
            // 自己的密碼與驗證器（請求本身要帶證明）；passkey、管理員重設仍然不行。/ Own password and authenticator (proofs in
            // the request); passkeys and the admin reset stay closed.
            ("POST", "/api/auth/mfa/totp/setup", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/auth/mfa/totp/enable", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("DELETE", "/api/auth/mfa/totp", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/auth/mfa/recovery-codes", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/auth/password", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/auth/mfa", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/auth/passkeys/register/options", Option::None),
            ("DELETE", "/api/auth/passkeys/3", Option::None),
            ("DELETE", "/api/user/users/3/mfa", Option::None),
            // 管理員的帳號路由：只到 handler，`api::admin_cli::guard` 只放 `telepy login` 的登入；其餘的管理員路由仍然關著。
            // An administrator's account routes reach the handler, whose guard admits only `telepy login`; the rest stay closed.
            ("GET", "/api/user/users", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/users", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/user/users/3/password", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/users/3/password-link", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("DELETE", "/api/user/users/3/password-link", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/users/3/temporary-password", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/user/registrations", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/registrations/3/approve", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/registrations/3/decline", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("POST", "/api/user/users/3", Option::None),
            ("DELETE", "/api/user/users", Option::None),
            ("PUT", "/api/user/users/3/password", Option::None),
            ("GET", "/api/user/users/3/disable-preview", Option::None),
            ("GET", "/api/user/users/3/tokens", Option::None),
            ("GET", "/api/user/users/3/grants", Option::None),
            ("GET", "/api/user/registrations/3/approve", Option::None),
            ("POST", "/api/user/settings", Option::None),
            ("GET", "/api/site/settings", Option::None),
            ("DELETE", "/api/auth/sessions", Option::None),
            ("POST", "/api/oauth/authorize", Option::None),
            ("POST", "/api/reverse/user/keys", Option::None),
            ("GET", "/api/reverse/user/keys", Some(TokenRoute { scope: Option::None, tunnel: None })),
            ("GET", "/api/reverse/user/keys/4", Option::None),
            ("DELETE", "/api/reverse/user/keys/4", Option::None),
            ("GET", "/api/reverse/user/keys/devices", Option::None),
            ("POST", "/api/reverse/server/4/ssh-check", rule("tunnels:read", Path(4))),
            ("GET", "/api/reverse/server/4/remote-browser/ports/8006/check", rule("browser:use", Path(4))),
            ("POST", "/api/reverse/server/4/device-keys", rule("ssh:exec", Path(4))),
            ("DELETE", "/api/reverse/server/4/device-keys/2", Option::None),
            ("POST", "/api/reverse/server/4/device-keys/sync", Option::None),
            ("GET", "/api/reverse/server/abc/connections", Option::None),
            ("GET", "/api/credentials", Option::None),
        ];
        for (m, p, want) in cases {
            assert_eq!(rest_route(m, p), *want, "{m} {p}");
            let accounts = p.starts_with("/api/user/users") || p.starts_with("/api/user/registrations");
            assert_eq!(cli_only(m, p), accounts && want.is_some(), "{m} {p}");
        }
    }

    /// 白名單的每一列（每個方法 × 每個擇一的字面）都要對得到一個真的 OpenAPI 操作：路由改名或刪掉時，白名單不能留著死列。
    /// Every allow-list row (each method × each literal alternative) must match a real OpenAPI operation, so a renamed
    /// or removed route can't leave a dead row behind.
    #[test]
    fn every_allow_list_row_matches_an_openapi_operation() {
        let ops = crate::api::api_tokens::operations();
        let mut missing = Vec::new();
        for r in ROUTES.iter().chain(CLI_ROUTES) {
            // 把 `a|b` 展開成每一種組合。/ Expand `a|b` into every combination.
            let mut paths = vec![String::new()];
            for seg in r.pattern.trim_matches('/').split('/') {
                let alts: Vec<&str> = if seg == "{t}" || seg == "*" { vec![seg] } else { seg.split('|').collect() };
                paths = paths.iter().flat_map(|p| alts.iter().map(move |a| format!("{p}/{a}"))).collect();
            }
            let methods: Vec<&str> = if r.methods == "*" { vec!["*"] } else { r.methods.split('|').collect() };
            for m in &methods {
                for concrete in &paths {
                    let one = RouteRule { methods: m, pattern: Box::leak(concrete.clone().into_boxed_str()), ..*r };
                    let hit = ops.iter().any(|(om, tpl)| (m == &"*" || om == m) && one.match_path(&sample_path(tpl)).is_some());
                    if !hit {
                        missing.push(format!("{m} {concrete}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "allow-list rows without an OpenAPI operation: {missing:#?}");
    }
}
