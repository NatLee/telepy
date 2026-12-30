//! `/api/user/settings`、`/api/user/users[/{id}]`（user_management app）。

use std::collections::BTreeSet;

use crate::util::JsonAt;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::AppJson;
use crate::access_change::{self, Acting, Ask, Change, MemberEdit, Stopped};
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, passwords::Pending, users::{RoleWrite, SettingsPatch, User, UserSettings}};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::{db_to_iso, listed_whole, opt_db_to_iso, quoted};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_settings, update_settings))
        .routes(routes!(list_users, create_user))
        .routes(routes!(update_user))
        .routes(routes!(disable_preview))
}

const LANGUAGES: [&str; 4] = ["auto", "en", "zh-TW", "ja"];
const THEMES: [&str; 3] = ["system", "light", "dark"];

/// `desktop_clipboard_limit` 是站台設定（唯讀）：桌面頁和偏好設定拿它把超過上限的選項關掉。
/// `desktop_clipboard_limit` is the site setting (read-only), so the UI can disable choices above it.
/// `terminal_detach_max_secs` 同理：網頁終端機斷線保留的站台上限（唯讀，0 = 功能關閉）。
/// Likewise `terminal_detach_max_secs`: the site's ceiling for keeping a detached web terminal (read-only, 0 = off).
async fn settings_json(state: &AppState, s: &UserSettings) -> ApiResult<Value> {
    let site = db::settings::get_solo(&state.db).await?;
    let limit = site.desktop_clipboard;
    Ok(json!({
        "language": s.language,
        "theme": s.theme,
        "terminal_font_size": s.terminal_font_size,
        "ui_scale": s.ui_scale,
        "terminal_font": s.terminal_font,
        "terminal_scheme": s.terminal_scheme,
        "terminal_bold": s.terminal_bold,
        "terminal_ligatures": s.terminal_ligatures,
        "desktop_clipboard": s.desktop_clipboard,
        "desktop_clipboard_limit": limit,
        "terminal_detach_secs": s.terminal_detach_secs,
        "terminal_detach_max_secs": site.terminal_detach_max_secs,
        "view_modes": view_modes_json(&s.view_modes),
        "desktop_display": crate::desktop::display::json(&s.desktop_display),
        "ssh_alias_prefix": s.ssh_alias_prefix,
        "tapi_color": s.tapi_color,
        "tapi_daily": s.tapi_daily,
        "tapi_visits": s.tapi_visits,
        "shell_history": crate::shell_history::Mode::parse(&s.shell_history).unwrap_or(crate::shell_history::Mode::Keep).as_str(),
        // 離線多久才推播（秒）與站台上限。/ The offline wait before a push, and the site's longest.
        "push_status_delay": s.push_status_delay,
        "push_status_delay_max": site.notify_push_max_delay,
    }))
}

/// 各頁的卡片 / 清單顯示最多記幾頁。/ How many pages' card / list choices are kept.
pub const MAX_VIEW_MODES: usize = 20;
pub const VIEW_MODES_RULE: &str = "Must be an object of page ids (lowercase letters, digits or '_', up to 32) to \"card\" or \"list\", at most 20.";

/// 檢查並正規化 `view_modes`：物件、頁面 id 形狀、值只能 card / list；回傳排序過的 JSON。頁面清單在前端。
/// Validates and normalises `view_modes`: an object of page ids to card / list, returned as sorted JSON. The list
/// of pages lives in the frontend, so only the shape is checked here.
pub fn parse_view_modes(v: &Value) -> Result<String, &'static str> {
    let obj = v.as_object().ok_or(VIEW_MODES_RULE)?;
    if obj.len() > MAX_VIEW_MODES {
        return Err(VIEW_MODES_RULE);
    }
    let mut out = std::collections::BTreeMap::new();
    for (page, mode) in obj {
        let ok_page = (1..=32).contains(&page.len()) && page.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        match mode.as_str() {
            Some(m @ ("card" | "list")) if ok_page => {
                out.insert(page.clone(), m.to_string());
            }
            _ => return Err(VIEW_MODES_RULE),
        }
    }
    serde_json::to_string(&out).map_err(|_| VIEW_MODES_RULE)
}

/// 存的 JSON → 物件（壞掉的就當空的）。/ Stored JSON → object (anything broken reads as empty).
pub fn view_modes_json(stored: &str) -> Value {
    match serde_json::from_str::<Value>(stored) {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({}),
    }
}

pub const CHOICE_ID_RULE: &str = "Use 1-32 lowercase letters, digits or '-'.";

/// 字型 / 配色 id 的形狀：清單在前端（lib/terminalAppearance.ts），後端不認得的 id 前端會回到預設，
/// 所以這裡只擋垃圾。/ Shape of a font / colour-scheme id. The list lives in the frontend, which falls
/// back to its default for an unknown id, so the backend only rejects garbage.
pub fn is_choice_id(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub const BOLD_STYLES: [&str; 3] = ["face", "bright", "both"];
pub const BOLD_RULE: &str = "Must be one of: face, bright, both.";

/// 粗體的畫法：face = 真正的粗體字、bright = 只換亮色（經典終端機）、both。/ Bold style: real face, bright colour only, or both.
pub fn is_bold_style(s: &str) -> bool {
    BOLD_STYLES.contains(&s)
}

fn parse_choice(body: &Value, key: &str) -> Result<Option<String>, ApiError> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::String(s)) if is_choice_id(s) => Ok(Some(s.clone())),
        Some(_) => Err(ApiError::field(key, CHOICE_ID_RULE)),
    }
}

/// `validate_language`：空字串 → None；不在清單 → 錯誤（選項依 Python sorted 順序）。
fn parse_language(v: &Value) -> Result<Option<String>, ApiError> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s.is_empty() => Ok(None),
        Value::String(s) if LANGUAGES.contains(&s.as_str()) => Ok(Some(s.clone())),
        Value::String(s) => {
            let mut valid: Vec<&str> = LANGUAGES.to_vec();
            valid.sort();
            Err(ApiError::field("language", format!("Invalid language '{}'. Valid options: {}.", s, valid.join(", "))))
        }
        other => Err(ApiError::field("language", format!("\"{other}\" is not a valid choice."))),
    }
}

#[utoipa::path(get, path = "/api/user/settings", tag = "User Management", security(("bearer" = [])), responses((status = 200, body = super::schemas::UserSettings)))]
async fn get_settings(State(state): State<AppState>, AuthUser(user): AuthUser) -> ApiResult<Json<Value>> {
    let s = db::users::settings_get_or_create(&state.db, user.id).await?;
    Ok(Json(settings_json(&state, &s).await?))
}

#[utoipa::path(post, path = "/api/user/settings", tag = "User Management", security(("bearer" = [])), request_body = super::schemas::UserSettingsPatch, responses((status = 200, body = super::schemas::UserSettings), (status = 400, description = "{field: [message]}", body = Object)))]
async fn update_settings(State(state): State<AppState>, AuthUser(user): AuthUser, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let language = match body.get("language") {
        Some(v) => Some(parse_language(v)?),
        None => None,
    };
    let theme = match body.get("theme") {
        Some(Value::String(t)) if THEMES.contains(&t.as_str()) => Some(t.clone()),
        Some(v) => return Err(ApiError::field("theme", format!("\"{}\" is not a valid choice.", v.as_str().unwrap_or(&v.to_string())))),
        None => None,
    };
    let font = match body.get("terminal_font_size") {
        Some(v) => {
            let n = v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).ok_or_else(|| ApiError::field("terminal_font_size", "A valid integer is required."))?;
            if !(10..=24).contains(&n) {
                return Err(ApiError::field("terminal_font_size", "terminal_font_size must be between 10 and 24."));
            }
            Some(n)
        }
        None => None,
    };
    // 介面顯示大小：85–130%（前端的滑桿範圍；預設 100）。/ UI display scale: 85–130 percent.
    let scale = match body.get("ui_scale") {
        Some(v) => {
            let n = v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).ok_or_else(|| ApiError::field("ui_scale", "A valid integer is required."))?;
            if !(85..=130).contains(&n) {
                return Err(ApiError::field("ui_scale", "ui_scale must be between 85 and 130."));
            }
            Some(n)
        }
        None => None,
    };
    let patch = SettingsPatch {
        language,
        theme,
        terminal_font_size: font,
        ui_scale: scale,
        terminal_font: parse_choice(&body, "terminal_font")?,
        terminal_scheme: parse_choice(&body, "terminal_scheme")?,
        terminal_bold: match body.get("terminal_bold") {
            None => None,
            Some(Value::String(b)) if is_bold_style(b) => Some(b.clone()),
            Some(_) => return Err(ApiError::field("terminal_bold", BOLD_RULE)),
        },
        terminal_ligatures: match body.get("terminal_ligatures") {
            None => None,
            Some(Value::Bool(l)) => Some(*l),
            Some(_) => return Err(ApiError::field("terminal_ligatures", "Must be a valid boolean.")),
        },
        desktop_clipboard: match body.get("desktop_clipboard") {
            None => None,
            Some(Value::String(c)) if crate::desktop::Clipboard::parse(c).is_some() => Some(c.trim().to_string()),
            Some(_) => return Err(ApiError::field("desktop_clipboard", format!("Must be one of: {}.", crate::desktop::Clipboard::VALUES.join(", ")))),
        },
        // 各頁的卡片 / 清單顯示（整份取代）。/ Card / list view per page (replaces the whole map).
        view_modes: match body.get("view_modes") {
            None => None,
            Some(v) => Some(parse_view_modes(v).map_err(|e| ApiError::field("view_modes", e))?),
        },
        // 遠端桌面的顯示偏好（整份取代；null = 清掉，回到「還沒選過」）。/ Desktop display preferences (whole object; null clears).
        desktop_display: match body.get("desktop_display") {
            None => None,
            Some(Value::Null) => Some(String::new()),
            Some(v) => Some(crate::desktop::display::parse(v).map_err(|e| ApiError::field("desktop_display", e))?),
        },
        // ~/.ssh/config 的裝置別名前綴（空 = 不加）。/ The device alias prefix in ~/.ssh/config (empty = none).
        ssh_alias_prefix: match body.get("ssh_alias_prefix") {
            None => None,
            Some(Value::String(p)) => {
                let p = p.trim();
                if let Some(problem) = crate::scripts::alias_prefix_problem(p) {
                    return Err(ApiError::field("ssh_alias_prefix", problem));
                }
                Some(p.to_string())
            }
            Some(Value::Null) => Some(String::new()),
            Some(_) => return Err(ApiError::field("ssh_alias_prefix", "Must be a string.")),
        },
        // Tapi 的十字髮夾顏色（找到 Tapi 才會設；null / "" = 回到沒解鎖）。/ Tapi's clip colour (null / "" = locked again).
        tapi_color: match body.get("tapi_color") {
            None => None,
            Some(Value::Null) => Some(String::new()),
            Some(Value::String(c)) if c.is_empty() || crate::mascot::clip_color(c).is_some() || c == crate::mascot::DAILY => Some(c.clone()),
            Some(_) => {
                let names = crate::mascot::CLIP_COLORS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
                return Err(ApiError::field("tapi_color", format!("Must be one of: {names}, {}.", crate::mascot::DAILY)));
            }
        },
        // 只能打開（看完片尾名單）；關回去沒有意義。/ Can only be turned on (credits watched).
        tapi_daily: match body.get("tapi_daily") {
            None => None,
            Some(Value::Bool(true)) => Some(true),
            Some(_) => return Err(ApiError::field("tapi_daily", "Can only be true.")),
        },
        // Tapi 偶爾自己來串門子（網頁）。/ Whether Tapi drops by now and then (the web).
        tapi_visits: match body.get("tapi_visits") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(ApiError::field("tapi_visits", "Must be a boolean.")),
        },
        // 網頁終端機 / agent shell 的指令寫不寫進裝置的歷史檔。/ Whether Telepy's shells write the device's shell history.
        shell_history: match body.get("shell_history") {
            None => None,
            Some(Value::String(m)) if crate::shell_history::Mode::parse(m).is_some() => Some(m.trim().to_string()),
            Some(_) => return Err(ApiError::field("shell_history", format!("Must be one of: {}.", crate::shell_history::Mode::VALUES.join(", ")))),
        },
        // 離線多久才推播：只收固定的幾個選項（站台上限在送的時候才收窄）。/ The offline wait: one of the fixed choices.
        push_status_delay: match body.get("push_status_delay") {
            None => None,
            Some(v) => match v.as_i64() {
                Some(n) if crate::push::STATUS_DELAYS.contains(&n) => Some(n),
                _ => {
                    let list = crate::push::STATUS_DELAYS.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
                    return Err(ApiError::field("push_status_delay", format!("Must be one of: {list}.")));
                }
            },
        },
        // 網頁終端機斷線保留秒數：只收固定的幾個選項。/ Web terminal detach grace: one of the fixed choices.
        terminal_detach_secs: match body.get("terminal_detach_secs") {
            None => None,
            Some(v) => match v.as_i64() {
                Some(n) if crate::terminal_detach::CHOICES.contains(&n) => Some(n),
                _ => {
                    let list = crate::terminal_detach::CHOICES.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
                    return Err(ApiError::field("terminal_detach_secs", format!("Must be one of: {list}.")));
                }
            },
        },
    };
    if patch.tapi_color.as_deref() == Some(crate::mascot::DAILY) && patch.tapi_daily != Some(true) {
        let unlocked = db::users::settings_for(&state.db, user.id).await?.is_some_and(|s| s.tapi_daily);
        if !unlocked {
            return Err(ApiError::field("tapi_color", "Watch the credits to the end to unlock it."));
        }
    }
    let s = db::users::settings_update(&state.db, user.id, patch).await?;
    Ok(Json(settings_json(&state, &s).await?))
}

pub(crate) fn managed_user_json(u: &User, language: Option<&str>, mfa_enabled: bool, tz: i32) -> Value {
    json!({
        "id": u.id,
        "username": u.username,
        "email": u.email,
        "is_active": u.is_active,
        "is_superuser": u.is_superuser,
        "date_joined": db_to_iso(&u.date_joined, tz),
        "last_login": opt_db_to_iso(&u.last_login, tz),
        "language": language,
        "mfa_enabled": mfa_enabled,
    })
}

#[utoipa::path(get, path = "/api/user/users", tag = "User Management", security(("bearer" = [])), responses((status = 200, description = "All users (admins only)", body = super::schemas::ManagedUsers), (status = 403, description = "Not an administrator; code = cli_sign_in_required for a token other than a `telepy login` sign-in", body = super::schemas::ErrorBody)))]
async fn list_users(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated) -> ApiResult<Json<Value>> {
    super::admin_cli::guard(&delegated)?;
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can list users."));
    }
    let users = db::users::all_ordered(&state.db).await?;
    let langs = db::users::settings_language_map(&state.db).await?;
    let mfa = db::mfa::users_with_mfa(&state.db).await?;
    let scim = db::scim::managers(&state.db).await?;
    let invites = db::passwords::google_invites(&state.db).await?;
    let requests = db::registrations::statuses(&state.db).await?;
    let links = db::passwords::live_link_users(&state.db).await?;
    let tz = state.config.tz_offset_minutes;
    Ok(Json(json!({
        // 由哪個身分提供者用 SCIM 管理（停用 / 啟用可能被它改回去）。/ Which provider manages it over SCIM.
        "users": users.iter().map(|u| {
            let mut v = managed_user_json(u, langs.get(&u.id).and_then(|l| l.as_deref()), mfa.contains(&u.id), tz);
            v.put("provisioned_by", json!(scim.get(&u.id)));
            v.put("sign_in_pending", sign_in_pending(u, invites.get(&u.id), links.contains(&u.id)));
            // 自己註冊的申請：pending（等核准）/ declined（7 天後刪）。/ A sign-up request: pending or declined.
            v.put("registration", json!(requests.get(&u.id)));
            v
        }).collect::<Vec<_>>()
    })))
}

/// 還沒登入過、等著用哪個方式第一次登入：`{kind: "google", email}` / `{kind: "link"}`；登入過或沒有就是 null。
/// An account that hasn't signed in yet and is waiting for its first one: `{kind: "google", email}` / `{kind: "link"}`.
fn sign_in_pending(u: &User, invite: Option<&String>, live_link: bool) -> Value {
    if let Some(email) = invite {
        return json!({ "kind": "google", "email": email });
    }
    if u.last_login.is_none() && live_link {
        return json!({ "kind": "link" });
    }
    Value::Null
}

/// 新帳號怎麼第一次登入。/ How a new account signs in the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstSignIn {
    /// 一次性設定連結（本人設密碼）。/ A one-time setup link (they choose a password).
    Link,
    /// 用這個 email 的 Google 帳號第一次登入時連上。/ Linked on the first Google sign-in with this email.
    Google,
    /// 管理員給的臨時密碼，第一次登入後要換掉。/ A temporary password they replace at the first sign-in.
    Temporary,
}

/// 角色或群組的清單 → id（純函式）：每一項是 id（數字，網頁送的）或名稱（字串，`telepy admin users` 送的：整個名稱、
/// 不分大小寫、前後空白不算）。找不到、或同名的不只一個 = 欄位錯誤的那句話。重複的只留第一個。最多 100 項。
/// `known` = (id, 名稱)，`noun` = (單數, 複數)。
/// A list of roles or groups → ids (pure): each item is an id (a number, as the web sends) or a name (a string, as
/// `telepy admin users` sends: the whole name, any case, blanks around it ignored). A name that matches nothing or more
/// than one, or an unknown id, is the field error's sentence. Repeats are kept once. At most 100 items. `known` =
/// (id, name), `noun` = (singular, plural).
pub fn resolve_members(list: Option<&Value>, known: &[(i64, &str)], noun: (&str, &str)) -> Result<Vec<i64>, String> {
    let items = match list {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= 100 => a,
        Some(_) => return Err("Must be a list of at most 100 ids or names.".into()),
    };
    let mut out = Vec::with_capacity(items.len());
    for v in items {
        let id = match v {
            Value::Number(_) => {
                let id = v.as_i64().ok_or("Must be a list of ids or names.")?;
                if !known.iter().any(|(k, _)| *k == id) {
                    // 整句寫出來：網頁照這兩句對應到字典（`lib/createUser.ts`，它的測試會來這裡找）。
                    // Whole sentences: the web maps these two to its dictionary (`lib/createUser.ts`, whose test looks here).
                    return Err(if noun.1 == "roles" { "One of these roles doesn't exist.".into() } else { "One of these groups doesn't exist.".into() });
                }
                id
            }
            Value::String(s) => {
                let want = s.trim().to_lowercase();
                let hits: Vec<i64> = known.iter().filter(|(_, n)| n.trim().to_lowercase() == want).map(|(k, _)| *k).collect();
                match hits.as_slice() {
                    [id] => *id,
                    [] => return Err(format!("No {} is called \"{}\".", noun.0, s.trim())),
                    _ => return Err(format!("More than one {} is called \"{}\"; rename one in the web app, or choose it there.", noun.0, s.trim())),
                }
            }
            _ => return Err("Must be a list of ids or names.".into()),
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// 新帳號一開始就加入的角色（功能權限）與管理員維護的群組（通道分享）：建立帳號與核准註冊共用。
/// The roles (feature permissions) and admin-kept groups (tunnel sharing) a new account starts in: shared by creating
/// an account and approving a sign-up.
pub(crate) struct Memberships {
    roles: Vec<i64>,
    groups: Vec<i64>,
    role_names: std::collections::HashMap<i64, String>,
    group_names: std::collections::HashMap<i64, String>,
}

impl Memberships {
    /// `roles` / `groups`：id（網頁）或名稱（CLI），見 [`resolve_members`]。/ Ids (the web) or names (the CLI).
    pub(crate) async fn parse(state: &AppState, body: &Value) -> ApiResult<Self> {
        let role_names: std::collections::HashMap<i64, String> = db::features::groups(&state.db).await?.into_iter().map(|g| (g.id, g.name.clone())).collect();
        let group_names: std::collections::HashMap<i64, String> = db::features::share_groups(&state.db).await?.into_iter().map(|g| (g.id, g.label().to_string())).collect();
        let pick = |key: &str, names: &std::collections::HashMap<i64, String>, noun| {
            let known: Vec<(i64, &str)> = names.iter().map(|(id, n)| (*id, n.as_str())).collect();
            resolve_members(body.get(key), &known, noun).map_err(|m| ApiError::field(key, m))
        };
        let roles = pick("roles", &role_names, ("role", "roles"))?;
        let groups = pick("groups", &group_names, ("group", "groups"))?;
        Ok(Self { roles, groups, role_names, group_names })
    }

    /// 日誌那一行的尾巴，說的是加入了哪些角色（`roles`）和群組：`; roles "ops"; groups "sre"`。/ The tail of the log's line: which roles (`roles`) and groups were joined.
    pub(crate) fn describe(&self, roles: &[i64]) -> String {
        let names = |ids: &[i64], m: &std::collections::HashMap<i64, String>| listed_whole(&ids.iter().filter_map(|id| m.get(id).map(|n| quoted(n))).collect::<Vec<_>>());
        let mut out = String::new();
        if !roles.is_empty() {
            out += &format!("; roles {}", names(roles, &self.role_names));
        }
        if !self.groups.is_empty() {
            out += &format!("; groups {}", names(&self.groups, &self.group_names));
        }
        out
    }

    /// 加入這些群組對誰能用哪些通道的改動（角色不碰通道）。/ What joining the groups changes about who may use what (roles never touch tunnels).
    pub(crate) fn changes(&self, person: i64) -> Vec<Change> {
        self.groups.iter().map(|group| Change::Members { group: *group, edit: MemberEdit::Delta { add: [person].into(), remove: BTreeSet::new() } }).collect()
    }

    /// 放進角色，在呼叫端的寫入裡；回傳真的加入了哪些，角色可能剛好被別人刪掉了。/ Puts them in the roles, inside the caller's write; returns those they really joined, since somebody may just have deleted one.
    pub(crate) async fn join_roles(&self, conn: &mut SqliteConnection, person: i64) -> sqlx::Result<Vec<i64>> {
        let mut joined = Vec::new();
        for role in &self.roles {
            if db::features::role_delta_on(&mut *conn, *role, &[person], &[]).await?.is_some() {
                joined.push(*role);
            }
        }
        Ok(joined)
    }

    /// 提交之後：角色變了，功能權限要重算。/ After the commit: with roles joined, feature permissions are worked out again.
    pub(crate) async fn follow_up(&self, state: &AppState, me: &User) {
        if !self.roles.is_empty() {
            crate::features::written(state, &me.username, None).await;
        }
    }
}

/// 名字或地址已經有人用了，就是那個欄位的錯；別的是真的壞了。/ A name or an address somebody has is that field's error; anything else really went wrong.
fn taken(e: sqlx::Error, field: &str, message: &str) -> Stopped {
    if crate::error::is_unique_violation(&e) { Stopped::Refused(ApiError::field(field, message)) } else { e.into() }
}

const NAME_TAKEN: &str = "An account with this name already exists.";
const GOOGLE_TAKEN: &str = "Another account is already waiting for this Google address.";

/// 收得下的 email：去掉前後空白、一個 `@`、兩邊都有東西、沒有空白，最長 254。/ A plausible email, trimmed.
pub fn clean_email(raw: &str) -> Option<String> {
    let e = raw.trim();
    let (local, domain) = e.split_once('@')?;
    let ok = e.len() <= 254 && !local.is_empty() && domain.contains('.') && !domain.contains('@') && !e.chars().any(char::is_whitespace) && !domain.starts_with('.') && !domain.ends_with('.');
    ok.then(|| e.to_string())
}

/**
 * 管理員建立帳號：名稱、email、是否為管理員、角色與群組，以及第一次怎麼登入（設定連結 / Google / 臨時密碼）。
 * 不管註冊有沒有開放都可以。每個新帳號一定有一個登入方式。
 * An administrator creates an account: name, email, administrator or not, roles and groups, and how it signs in the
 * first time (a setup link, Google, or a temporary password). Works whether registration is open or not; every new
 * account starts with a way in.
 */
#[utoipa::path(post, path = "/api/user/users", tag = "User Management", security(("bearer" = [])), request_body = super::schemas::CreateUserRequest, responses(
    (status = 201, body = super::schemas::CreatedUser),
    (status = 400, description = "Field errors ({username|email|roles|groups|sign_in: [message]}; roles and groups are ids, or names matched whole and in any case); code = password_rule (temporary password), bad_expiry, google_not_configured", body = Object),
    (status = 403, description = "Not an administrator, or code = reauth_required; from the CLI also cli_sign_in_required (not a `telepy login` sign-in) or second_factor_required", body = super::schemas::MfaError),
))]
async fn create_user(State(state): State<AppState>, Acting(me, actor, asked): Acting, delegated: Delegated, headers: axum::http::HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let caller = super::admin_cli::guard(&delegated)?;
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can create users."));
    }
    asked.not_here()?;
    let body = super::body_object(&body);
    let raw = crate::util::json_str(&body, "username").unwrap_or_default();
    let username = raw.trim().to_string();
    if username.is_empty() {
        return Err(ApiError::field("username", "This field is required."));
    }
    if crate::oidc::clean_username(&username).as_deref() != Some(username.as_str()) {
        return Err(ApiError::field("username", "Use letters, digits and . @ + - _ only, at most 150."));
    }
    if db::users::by_username(&state.db, &username).await?.is_some() {
        return Err(ApiError::field("username", NAME_TAKEN));
    }
    let email = match crate::util::json_str(&body, "email").map(|e| e.trim().to_string()).filter(|e| !e.is_empty()) {
        None => None,
        Some(e) => Some(clean_email(&e).ok_or_else(|| ApiError::field("email", "Enter a valid email address."))?),
    };
    let first = match body.get("sign_in").and_then(Value::as_str).unwrap_or("link") {
        "link" => FirstSignIn::Link,
        "google" => FirstSignIn::Google,
        "temporary" => FirstSignIn::Temporary,
        _ => return Err(ApiError::field("sign_in", "Must be link, google or temporary.")),
    };
    let is_superuser = match body.get("is_superuser") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::field("is_superuser", "Must be true or false.")),
    };
    let joins = Memberships::parse(&state, &body).await?;
    // 第一次登入的方式要真的能用：這就是「每個帳號都有登入方式」。/ The first way in must work: every account has one.
    let link_secs = match first {
        FirstSignIn::Link => match body.get("expires_in") {
            None | Some(Value::Null) => super::passwords::LINK_DEFAULT_SECS,
            Some(v) => match v.as_i64() {
                Some(n) if super::passwords::LINK_SECS_RANGE.contains(&n) => n,
                _ => return Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": "expires_in must be between 3600 (1 hour) and 604800 (7 days) seconds.", "code": "bad_expiry" }))),
            },
        },
        _ => 0,
    };
    let temporary = match first {
        FirstSignIn::Temporary => {
            let pw = crate::util::json_str(&body, "password").unwrap_or_default();
            if let Some(p) = crate::password_rules::problem(&pw, &username, None) {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": p.message(), "code": "password_rule", "rule": p.code(), "min": crate::password_rules::MIN_CHARS, "max": crate::password_rules::MAX_CHARS }),
                ));
            }
            Some(pw)
        }
        _ => None,
    };
    if first == FirstSignIn::Google {
        let Some(email) = &email else {
            return Err(ApiError::field("email", "Google sign-in needs the person's Google email address."));
        };
        if state.config.google_client().is_none() {
            return Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": "Google sign-in is not set up on this server.", "code": "google_not_configured" })));
        }
        let domain = email.split_once('@').map(|(_, d)| d.to_ascii_lowercase()).unwrap_or_default();
        let allowed = db::settings::get_solo(&state.db).await?.register_domains(&state.config.default_register_domains);
        if !allowed.contains(&domain) {
            return Err(ApiError::field("email", format!("Google accounts from {domain} can't sign in here. Add the domain under Site settings → Registration & keys first.")));
        }
        if db::passwords::google_invite_by_email(&state.db, email).await?.is_some() {
            return Err(ApiError::field("email", GOOGLE_TAKEN));
        }
    }
    let actor = if caller.confirm(&state, &headers, &me, &body, true).await? { actor.confirmed() } else { actor };
    let hash = match temporary.clone() {
        Some(pw) => tokio::task::spawn_blocking(move || crate::auth::password::make_password(&pw)).await.map_err(|e| ApiError::internal(e.to_string()))?,
        None => crate::auth::password::unusable_password(),
    };
    let first_name = crate::util::json_str(&body, "first_name").map(|s| s.trim().chars().take(150).collect::<String>()).unwrap_or_default();
    let last_name = crate::util::json_str(&body, "last_name").map(|s| s.trim().chars().take(150).collect::<String>()).unwrap_or_default();
    let new = db::users::NewUser { username: &username, password_hash: &hash, email: email.as_deref().unwrap_or(""), first_name: &first_name, last_name: &last_name };
    // 帳號、管理員身分、第一次怎麼登入、角色（功能權限）、群組（通道分享）和日誌的每一行是一個寫入：群組給不出去（要先確認是本人的通道會擋下來）的話，
    // 不會留下一個做到一半的帳號。「先換密碼」的待辦也是臨時密碼 7 天期限的起點。
    // The account, the administrator role, the first way in, the roles (feature permissions), the groups (tunnel sharing) and every line of the log are one write: when a
    // group may not give what it gives (a tunnel that asks for a confirmation stops it), no half-made account is left behind. The "replace it first" to-do is also where a
    // temporary password's 7 days count from.
    let ((id, link), _) = access_change::run_with(&state, Ask::new(actor.clone(), Vec::new()), async |change, changes| {
        let (id, _) = db::users::insert(change.conn(), &new, true).await.map_err(|e| taken(e, "username", NAME_TAKEN))?;
        if is_superuser {
            db::users::set_superuser_on(change.conn(), id, true).await?;
        }
        let (how, link) = match first {
            FirstSignIn::Link => {
                let issued = super::passwords::new_link(change.conn(), id, &actor, link_secs).await?;
                (format!("a setup link, valid for {}", issued.valid_for), Some(issued))
            }
            FirstSignIn::Google => {
                db::passwords::create_google_invite(change.conn(), id, email.as_deref().unwrap_or_default(), Some(me.id)).await.map_err(|e| taken(e, "email", GOOGLE_TAKEN))?;
                ("Google".to_string(), None)
            }
            FirstSignIn::Temporary => {
                db::passwords::set_pending_on(change.conn(), id, Pending { must_change_password: true, reenroll_factor: false }, Some(me.id)).await?;
                (format!("a temporary password, valid for {} days", super::passwords::TEMPORARY_PASSWORD_DAYS), None)
            }
        };
        let joined = joins.join_roles(change.conn(), id).await?;
        let who = if is_superuser { "the administrator " } else { "" };
        change.tell("user_created", None, &format!("{actor} created {who}{username} (signs in with {how}{})", joins.describe(&joined))).await?;
        changes.extend(joins.changes(id));
        Ok((id, link))
    })
    .await?;
    joins.follow_up(&state, &me).await;
    let mut out = json!({});
    if let Some(link) = link {
        let base = crate::oauth::issuer(state.config.public_base().as_deref(), &headers);
        out.put("link", link.json(Some(&base)));
    }
    if first == FirstSignIn::Google {
        out.put("google", json!({ "email": email.as_deref().unwrap_or_default() }));
    }
    if first == FirstSignIn::Temporary {
        state.mfa.pending.invalidate_all();
        out.put("temporary", json!(true));
        // 臨時密碼的期限（跟重設時一樣，`api::passwords::TEMPORARY_PASSWORD_DAYS`）。/ When the temporary password ends.
        out.put("temporary_expires_at", json!(super::passwords::temporary_until(&state, id).await?.as_deref().map(crate::util::db_to_iso_utc_z)));
    }
    state.webhooks.emit(
        crate::webhooks::Event::new(crate::webhooks::Kind::UserCreated).data(json!({ "user": username, "via": "admin", "by": me.username })).link("/tunnels/admin/users"),
    );
    let user = db::users::by_id(&state.db, id).await?.ok_or_else(|| ApiError::internal("user vanished"))?;
    let tz = state.config.tz_offset_minutes;
    let mut u = managed_user_json(&user, None, false, tz);
    u.put("sign_in_pending", match first {
        FirstSignIn::Google => json!({ "kind": "google", "email": email }),
        FirstSignIn::Link => json!({ "kind": "link" }),
        FirstSignIn::Temporary => Value::Null,
    });
    out.put("user", u);
    Ok((StatusCode::CREATED, Json(out)))
}

#[utoipa::path(post, path = "/api/user/users/{id}", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), request_body = super::schemas::ManagedUserUpdate, responses((status = 200, body = super::schemas::ManagedUser), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, body = super::schemas::ErrorBody, description = "last_admin: this is the only administrator left")))]
async fn update_user(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can manage users."));
    }
    asked.not_here()?;
    let target = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    if target.id == me.id {
        if body.get("is_active") == Some(&Value::Bool(false)) {
            return Err(ApiError::bad_request("You cannot deactivate your own account."));
        }
        if body.get("is_superuser") == Some(&Value::Bool(false)) {
            return Err(ApiError::bad_request("You cannot remove your own administrator role."));
        }
    }
    let is_active = match body.get("is_active") {
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(ApiError::bad_request("is_active must be a boolean.")),
        None => None,
    };
    let is_superuser = match body.get("is_superuser") {
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(ApiError::bad_request("is_superuser must be a boolean.")),
        None => None,
    };
    // 內容都看過了才動手：不會做了一半才說有一樣不對。/ All of it is read before anything is done, so it never stops halfway over one wrong value.
    let language = body.get("language").map(parse_language).transpose()?;
    // 會被擋下來的先做：網站要留得住一位管理員，所以停用和拿掉身分都可能被擋。先停用（之後拿掉身分就擋不到他了），再動身分，最後才啟用：
    // 被擋下來的一定是第一步，請求裡的別樣都還沒動。
    // What may be refused comes first. The site keeps an administrator, so switching the account off and taking the role can both be
    // refused. Off first (after that taking the role never is), then the role, and on last: whatever is refused is the first step, with
    // nothing else of the request done yet.
    //
    // 停用帳號：登出所有瀏覽器、結束所有進行中的 session（含斷線保留中的終端機）與 MCP agent，token / app 暫停。
    // Disabling: sign out every browser, end every live session (detached terminals too) and agent; tokens / apps pause.
    let disabled = if is_active == Some(false) { crate::access_recheck::disable(&state, actor.clone(), id).await? } else { None };
    if let Some(on) = is_superuser {
        let bob = &target.username;
        let mut change = state.gateway.event_log().change().await?;
        match db::users::set_superuser_on(change.conn(), id, on).await? {
            RoleWrite::Changed if on => change.tell("admin_role", None, &format!("{actor} made {bob} an administrator")).await?,
            RoleWrite::Changed => change.tell("admin_role", None, &format!("{actor} took the administrator role from {bob}")).await?,
            RoleWrite::AsItWas => {}
            // 兩位管理員同時拿掉對方的。/ Two administrators took it from each other at the same moment.
            RoleWrite::LastAdministrator => return Err(access_change::last_admin()),
        }
        change.commit().await?;
        // 管理員什麼功能都能用，不是了就照角色的來。/ An administrator may use every feature; one no longer goes by their roles.
        crate::features::written(&state, &me.username, None).await;
    }
    if is_active == Some(true) {
        crate::access_recheck::enable(&state, actor, id).await?;
    }
    if let Some(language) = language {
        db::users::settings_update(&state.db, id, SettingsPatch { language: Some(language), ..SettingsPatch::default() }).await?;
    }
    let target = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    let lang = db::users::settings_for(&state.db, id).await?.and_then(|s| s.language);
    let mfa_enabled = super::mfa::factors(&state, id).await?.any();
    let mut out = managed_user_json(&target, lang.as_deref(), mfa_enabled, state.config.tz_offset_minutes);
    // 跟清單同一個欄位：啟用一個還在等的帳號之後是 null，那一列才不會還寫著「等待核准」。
    // The list's own field: null once a waiting account was enabled, so its row stops saying "waiting for approval".
    out.put("registration", json!(db::registrations::get(&state.db, id).await?.map(|r| r.status)));
    if let Some(d) = disabled {
        out.put("disabled", d.json());
    }
    Ok(Json(out))
}

/// 停用前的預估：停用這個帳號會登出幾個瀏覽器、結束幾個 session、暫停幾把 token / 幾個 app（管理員）。
/// Before disabling: how many browsers are signed out, sessions ended, tokens and apps suspended (admins only).
#[utoipa::path(get, path = "/api/user/users/{id}/disable-preview", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), responses((status = 200, body = super::schemas::DisableImpact), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn disable_preview(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can manage users."));
    }
    db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    Ok(Json(crate::access_recheck::disable_preview(&state, id).await?.json()))
}

#[allow(dead_code)]
fn _status_unused() -> StatusCode {
    StatusCode::OK
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一個新帳號一開始就在很多角色、很多群組裡：兩邊都說得到。/ A new account that starts in very many roles and groups: both are told.
    #[test]
    fn what_an_account_starts_in_fits_into_a_line() {
        let ids: Vec<i64> = (1..=60).collect();
        let names = |what: &str| ids.iter().map(|id| (*id, format!("{what}-{id:02}-{}", "x".repeat(60)))).collect::<std::collections::HashMap<_, _>>();
        let all = Memberships { roles: ids.clone(), groups: ids.clone(), role_names: names("role"), group_names: names("group") };
        let said = all.describe(&ids);
        assert!(said.starts_with("; roles \"role-01-") && said.contains(" more; groups \"group-01-") && said.ends_with(" more"), "{said}");
        assert!(said.chars().count() < 3500, "{}", said.chars().count());
        let few = Memberships { groups: vec![], ..all };
        assert_eq!(few.describe(&[1]), format!("; roles \"role-01-{}\"", "x".repeat(60)));
    }

    #[test]
    fn view_modes_are_normalised_and_checked() {
        assert_eq!(parse_view_modes(&json!({"tunnels": "list", "key_groups": "card"})).unwrap(), r#"{"key_groups":"card","tunnels":"list"}"#);
        assert_eq!(parse_view_modes(&json!({})).unwrap(), "{}");
        assert!(parse_view_modes(&json!({"tunnels": "grid"})).is_err());
        assert!(parse_view_modes(&json!({"Tunnels": "list"})).is_err());
        assert!(parse_view_modes(&json!({"a-b": "list"})).is_err());
        assert!(parse_view_modes(&json!(["tunnels"])).is_err());
        let many: serde_json::Map<String, Value> = (0..21).map(|i| (format!("p{i}"), json!("card"))).collect();
        assert!(parse_view_modes(&Value::Object(many)).is_err());
    }

    #[test]
    fn roles_and_groups_are_named_or_numbered() {
        let known = [(3, "ops"), (5, "Ops Team"), (7, "Équipe"), (8, "dup"), (9, "DUP")];
        let r = |v: Value| resolve_members(Some(&v), &known, ("role", "roles"));
        // 網頁送 id；CLI 送名稱（整個名稱、不分大小寫、前後空白不算），重複的只留一個。/ Ids from the web, names from the CLI.
        assert_eq!(r(json!([5, 3])).unwrap(), vec![5, 3]);
        assert_eq!(r(json!(["OPS", " ops team ", "équipe", 3])).unwrap(), vec![3, 5, 7]);
        assert_eq!(resolve_members(None, &known, ("role", "roles")).unwrap(), Vec::<i64>::new());
        assert_eq!(resolve_members(Some(&Value::Null), &known, ("role", "roles")).unwrap(), Vec::<i64>::new());
        assert_eq!(r(json!([99])).unwrap_err(), "One of these roles doesn't exist.");
        assert_eq!(r(json!(["op"])).unwrap_err(), "No role is called \"op\".", "the whole name, not a prefix");
        assert!(r(json!(["dup"])).unwrap_err().starts_with("More than one role is called \"dup\""));
        assert!(r(json!([true])).is_err());
        assert!(r(json!("ops")).is_err(), "a list");
        assert!(r(Value::Array(vec![json!(3); 101])).is_err(), "at most 100");
    }

    #[test]
    fn stored_view_modes_read_back_safely() {
        assert_eq!(view_modes_json(r#"{"tunnels":"list"}"#), json!({"tunnels": "list"}));
        assert_eq!(view_modes_json("not json"), json!({}));
        assert_eq!(view_modes_json("[]"), json!({}));
    }
}
