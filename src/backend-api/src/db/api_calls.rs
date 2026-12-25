//! 委派 token 的呼叫紀錄（`telepy_api_call`）：個人 API token / 通道 token / OAuth app 的 token 在 REST 上的每一個請求（讀取也算），
//! 以及 API token 的每一個 MCP tool call（OAuth app 的 MCP 已經在 AI 稽核裡，不重複記）。存路由樣板，不存 query string；只有
//! 「只是問問」的會在後面多寫 `?dry_run=true`，跟真的做了的分得開。
//! 不接雜湊鏈：寫入量大（每個讀取一列，批次寫）、而且使用者刪除時要刪掉他的列，鏈只能從頭剪。寫入動作另外有
//! `token_call` gateway 事件（在鏈上）。
//! **每一個請求一列、各有自己的時間，從不合併**（稽核要逐筆）。量大的時候靠三件事：
//! - 明細的上限**每個憑證各自算**（`Caps::per_credential`；`trim_credential`）：一把每秒輪詢的通道 token 只會擠掉自己的
//!   舊列，擠不掉別人的。超過時先丟最舊的「成功的讀取」（GET、狀態 < 400），失敗與變更留到最後。
//! - 全站總列數 `Caps::total` 只是最後防線（照實際列數修剪，`trim`）；另外保留 `db::retention` 的 90 天。三個上限都是
//!   站台設定（`Caps`）。
//! - 每小時彙總 `telepy_api_call_hourly`（跟明細同一個 transaction 寫；留 `Caps::hourly_days` 天）：每個憑證每小時每個路由的
//!   次數、錯誤數、總耗時與最長耗時。摘要（24 小時 / 7 天）與圖表讀它，所以明細被修剪後數字仍然是對的。
//!
//! The call log of delegated tokens: every REST request made with a personal API token, a tunnel token or an OAuth app
//! token (reads included) and every MCP tool call made with an API token. Route templates only, never query strings,
//! except that one that only asked gets `?dry_run=true` after it, to tell it from the real thing.
//! Not hash-chained: it is high-volume and a deleted user's rows must go; writes also get a chained `token_call`
//! gateway event. **One row per request with its own time, never merged** (the audit needs each one). Volume is handled
//! by: a row cap **per credential** (`Caps::per_credential`, `trim_credential`), so a tunnel token polling every second
//! pushes out only its own old rows, oldest successful reads (GET, status < 400) first and failures and changes last;
//! the site-wide `Caps::total` as a backstop (trimmed by real row count, `trim`) plus the 90 days of `db::retention`,
//! all three caps being site settings (`Caps`); and the hourly roll-up `telepy_api_call_hourly` (written in the detail
//! rows' transaction, kept `Caps::hourly_days` days) with calls, errors,
//! total and longest duration per credential, hour and route. Summaries and charts read the roll-up, so their numbers
//! stay right after detail rows are trimmed.

use crate::util::TimeMath;
use std::collections::HashMap;

use sqlx::{FromRow, QueryBuilder, Sqlite};

use super::Db;
use crate::util::db_time;

/// 留多少（站台設定 `api_call_rows_per_credential` / `api_call_rows_total` / `api_call_hourly_days`，
/// `SiteSettings::api_call_caps`）。/ How much is kept (the three site settings, through `SiteSettings::api_call_caps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// 每個憑證（一把 token / 一個 OAuth 授權）最多留幾列明細。/ Detail rows kept per credential (one token / one OAuth grant).
    pub per_credential: i64,
    /// 全站明細的最後防線。/ The site-wide backstop for detail rows.
    pub total: i64,
    /// 每小時彙總留幾天。/ Days the hourly roll-up is kept.
    pub hourly_days: i64,
}

impl Default for Caps {
    fn default() -> Self {
        Caps { per_credential: 20_000, total: 500_000, hourly_days: 400 }
    }
}
pub const MAX_ROUTE_CHARS: usize = 300;
pub const MAX_ERROR_CHARS: usize = 300;

const T: &str = "telepy_api_call";
const H: &str = "telepy_api_call_hourly";

/// 一個憑證：一把 API token 或一個 OAuth 授權。/ A credential: an API token or an OAuth grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cred {
    Token(i64),
    Grant(i64),
}

impl Cred {
    fn column(self) -> &'static str {
        match self {
            Cred::Token(_) => "token_id",
            Cred::Grant(_) => "grant_id",
        }
    }
    fn id(self) -> i64 {
        match self {
            Cred::Token(id) | Cred::Grant(id) => id,
        }
    }
}

/// DB 時間（`YYYY-MM-DD HH:MM:SS…`，UTC）所在的小時：`YYYY-MM-DD HH`。/ The hour of a DB time.
pub fn hour_of(at: &str) -> &str {
    at.get(..13).unwrap_or(at)
}

/// 一筆要寫的呼叫。/ A call to write.
#[derive(Debug, Clone, Default)]
pub struct NewCall {
    pub at: String,
    pub user_id: i64,
    pub token_id: Option<i64>,
    pub grant_id: Option<i64>,
    pub client_name: String,
    /// `rest` | `mcp`
    pub kind: &'static str,
    pub method: String,
    pub route: String,
    pub tunnel_id: Option<i64>,
    pub status: i64,
    pub duration_ms: i64,
    pub ip: Option<String>,
    pub error: Option<String>,
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        s.chars().take(n).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

/// 一次寫一批（一個 transaction），順便把每把 token 的 `call_count` 加上去。回傳最大的 id。
/// Write a batch in one transaction and add to each token's `call_count`. Returns the largest id.
pub async fn insert_batch(db: &Db, calls: &[NewCall]) -> sqlx::Result<i64> {
    if calls.is_empty() {
        return Ok(0);
    }
    let mut tx = db.write.begin().await?;
    // SQLite 一個語句最多 32766 個參數；一批 ≤ 500 列 × 14 欄沒問題。/ Well under SQLite's parameter limit.
    for chunk in calls.chunks(500) {
        let mut q: QueryBuilder<Sqlite> =
            QueryBuilder::new(format!("INSERT INTO {T} (at, user_id, token_id, grant_id, client_name, kind, method, route, tunnel_id, status, duration_ms, ip, error) "));
        q.push_values(chunk, |mut b, c| {
            b.push_bind(&c.at)
                .push_bind(c.user_id)
                .push_bind(c.token_id)
                .push_bind(c.grant_id)
                .push_bind(clip(&c.client_name, 200))
                .push_bind(c.kind)
                .push_bind(clip(&c.method, 10))
                .push_bind(clip(&c.route, MAX_ROUTE_CHARS))
                .push_bind(c.tunnel_id)
                .push_bind(c.status)
                .push_bind(c.duration_ms)
                .push_bind(&c.ip)
                .push_bind(c.error.as_deref().map(|e| clip(e, MAX_ERROR_CHARS)));
        });
        q.build().execute(&mut *tx).await?;
    }
    // 每小時彙總：這一批先在記憶體裡加總，再一列一個 upsert。/ The hourly roll-up: summed in memory, then one upsert per key.
    // 鍵 = (小時, 使用者, token, grant, method, route)；值 = (次數, 錯誤數, 總耗時 ms, 最長耗時 ms)。
    // Key = (hour, user, token, grant, method, route); value = (calls, errors, total ms, longest ms).
    type HourKey = (String, i64, i64, i64, String, String);
    type HourSum = (i64, i64, i64, i64);
    let mut hourly: HashMap<HourKey, HourSum> = HashMap::new();
    let mut per_token: HashMap<i64, i64> = HashMap::new();
    for c in calls {
        if let Some(t) = c.token_id {
            let tally = per_token.entry(t).or_default();
            *tally = tally.saturating_add(1);
        }
        let key = (hour_of(&c.at).to_string(), c.user_id, c.token_id.unwrap_or(0), c.grant_id.unwrap_or(0), clip(&c.method, 10), clip(&c.route, MAX_ROUTE_CHARS));
        let e = hourly.entry(key).or_default();
        e.0 = e.0.saturating_add(1);
        e.1 = e.1.saturating_add(i64::from(c.status >= 400));
        e.2 = e.2.saturating_add(c.duration_ms);
        e.3 = e.3.max(c.duration_ms);
    }
    for ((hour, user, token, grant, method, route), (n, errors, total, max)) in hourly {
        sqlx::query(&format!(
            "INSERT INTO {H} (hour, user_id, token_id, grant_id, method, route, calls, errors, duration_ms, max_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (hour, user_id, token_id, grant_id, method, route) DO UPDATE SET calls = calls + excluded.calls, errors = errors + excluded.errors, \
             duration_ms = duration_ms + excluded.duration_ms, max_ms = MAX(max_ms, excluded.max_ms)"
        ))
        .bind(hour)
        .bind(user)
        .bind(token)
        .bind(grant)
        .bind(method)
        .bind(route)
        .bind(n)
        .bind(errors)
        .bind(total)
        .bind(max)
        .execute(&mut *tx)
        .await?;
    }
    for (id, n) in per_token {
        sqlx::query("UPDATE telepy_api_token SET call_count = call_count + ? WHERE id = ?").bind(n).bind(id).execute(&mut *tx).await?;
    }
    let max: i64 = sqlx::query_scalar(&format!("SELECT COALESCE(MAX(id), 0) FROM {T}")).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(max)
}

/// 全站的最後防線：明細超過 `cap` 列就把最舊的清到剩 `cap`，不分是誰的。照**實際列數**算，不是照 id 的差——每個憑證
/// 各自修剪之後 id 中間是空的，照 id 算會把安靜的憑證還在期限內的列也清掉。多 5% 才動手。回刪了幾列。
/// The site-wide backstop: over `cap` detail rows, the oldest go until `cap` are left, whoever they belong to. It goes
/// by the **real row count**, not by id distance: per-credential trimming leaves gaps in the ids, and going by id
/// would delete a quiet credential's rows long before their time. It waits for 5 % over. Returns the rows deleted.
pub async fn trim(db: &Db, cap: i64) -> sqlx::Result<u64> {
    let count = total_rows(db).await?;
    if count <= cap.saturating_add(cap / 20) {
        return Ok(0);
    }
    Ok(sqlx::query(&format!("DELETE FROM {T} WHERE id IN (SELECT id FROM {T} ORDER BY id LIMIT ?)")).bind(count.saturating_sub(cap)).execute(&db.write).await?.rows_affected())
}

/// 全站現在有幾列明細。/ Detail rows on the whole site right now.
pub async fn total_rows(db: &Db) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T}")).fetch_one(&db.read).await
}

/// 明細超過 `cap` 的憑證（調低上限之後、或很久沒呼叫的那些，寫入時的修剪輪不到它們）。
/// Credentials holding more than `cap` detail rows (after the cap was lowered, or ones that stopped calling, which the
/// writer's trim never reaches).
pub async fn over_cap(db: &Db, cap: i64) -> sqlx::Result<Vec<Cred>> {
    let tokens: Vec<i64> = sqlx::query_scalar(&format!("SELECT token_id FROM {T} WHERE token_id IS NOT NULL GROUP BY token_id HAVING COUNT(*) > ?")).bind(cap).fetch_all(&db.read).await?;
    let grants: Vec<i64> = sqlx::query_scalar(&format!("SELECT grant_id FROM {T} WHERE grant_id IS NOT NULL GROUP BY grant_id HAVING COUNT(*) > ?")).bind(cap).fetch_all(&db.read).await?;
    Ok(tokens.into_iter().map(Cred::Token).chain(grants.into_iter().map(Cred::Grant)).collect())
}

/// 一個憑證的明細超過 `cap` 就修剪回 `cap`：先丟最舊的成功讀取（GET、狀態 < 400），不夠再丟最舊的任何一列——失敗與
/// 變更因此留得最久。多 5% 才動手，不會每一批都刪。回刪了幾列。
/// Trim one credential's detail rows back to `cap` once it is over: the oldest successful reads (GET, status < 400)
/// go first and only then the oldest of anything, so failures and changes stay longest. It waits for 5 % over the cap,
/// so not every batch deletes. Returns the rows deleted.
pub async fn trim_credential(db: &Db, cred: Cred, cap: i64) -> sqlx::Result<u64> {
    trim_credential_from(db, cred, cap, cap.saturating_add(cap / 20)).await
}

/// 同上，但超過 `over` 列才動手（`over = cap` = 一超過就修剪：每小時的整理用）。/ The same, acting only above `over` rows (`over = cap` trims at once: the hourly sweep).
pub async fn trim_credential_from(db: &Db, cred: Cred, cap: i64, over: i64) -> sqlx::Result<u64> {
    let col = cred.column();
    let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE {col} = ?")).bind(cred.id()).fetch_one(&db.read).await?;
    if count <= over {
        return Ok(0);
    }
    let excess = count.saturating_sub(cap);
    let reads = sqlx::query(&format!("DELETE FROM {T} WHERE id IN (SELECT id FROM {T} WHERE {col} = ? AND method = 'GET' AND status < 400 ORDER BY at, id LIMIT ?)"))
        .bind(cred.id())
        .bind(excess)
        .execute(&db.write)
        .await?
        .rows_affected();
    let left = excess.saturating_sub(reads as i64);
    if left <= 0 {
        return Ok(reads);
    }
    let rest = sqlx::query(&format!("DELETE FROM {T} WHERE id IN (SELECT id FROM {T} WHERE {col} = ? ORDER BY at, id LIMIT ?)")).bind(cred.id()).bind(left).execute(&db.write).await?.rows_affected();
    Ok(reads.saturating_add(rest))
}

/// 一個憑證現在留著幾列明細、最舊的是什麼時候（畫面說明「明細保留到哪裡」用）。
/// How many detail rows a credential has now and when the oldest is from (the page says how far the detail goes back).
pub async fn detail_span(db: &Db, cred: Cred) -> sqlx::Result<(i64, Option<String>)> {
    sqlx::query_as(&format!("SELECT COUNT(*), MIN(at) FROM {T} WHERE {col} = ?", col = cred.column())).bind(cred.id()).fetch_one(&db.read).await
}

/// 每小時的整理：90 天保留 + 使用者已刪除的列；每小時彙總留 `caps.hourly_days` 天；再把超過上限的憑證與全站修剪到
/// 上限（設定調低之後靠這裡生效，寫入時的修剪只碰到正在呼叫的憑證）。回刪了幾列。
/// The hourly sweep: 90-day retention plus deleted users' rows; the hourly roll-up keeps `caps.hourly_days` days; then
/// every credential over its cap, and the site as a whole, are trimmed to the caps (how a lowered setting takes
/// effect: the writer's trim only reaches credentials that are calling). Returns the rows deleted.
pub async fn purge(db: &Db, before: &str, caps: Caps) -> sqlx::Result<u64> {
    let mut n = sqlx::query(&format!("DELETE FROM {T} WHERE at < ?")).bind(before).execute(&db.write).await?.rows_affected();
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {T} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected());
    let oldest_hour = db_time(chrono::Utc::now().minus(crate::util::span::days(caps.hourly_days)));
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {H} WHERE hour < ?")).bind(hour_of(&oldest_hour)).execute(&db.write).await?.rows_affected());
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {H} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected());
    for cred in over_cap(db, caps.per_credential).await? {
        n = n.saturating_add(trim_credential_from(db, cred, caps.per_credential, caps.per_credential).await?);
    }
    n = n.saturating_add(trim(db, caps.total).await?);
    Ok(n)
}

/// 一列 + 使用者、token、隧道名稱。/ A row with the user, token and tunnel names.
#[derive(Debug, Clone, FromRow)]
pub struct Call {
    pub id: i64,
    pub at: String,
    pub user_id: i64,
    pub username: Option<String>,
    pub token_id: Option<i64>,
    pub token_name: Option<String>,
    pub token_prefix: Option<String>,
    /// 通道 token：它的隧道（個人 token = None）。/ A tunnel token's tunnel (None for a personal token).
    pub token_machine_tunnel_id: Option<i64>,
    pub grant_id: Option<i64>,
    pub client_name: String,
    pub kind: String,
    pub method: String,
    pub route: String,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub status: i64,
    pub duration_ms: i64,
    pub ip: Option<String>,
    pub error: Option<String>,
}

/// 狀態篩選。/ Status filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    /// < 400
    Ok,
    /// 400–499
    Client,
    /// ≥ 500
    Server,
    /// ≥ 400
    Error,
}

impl StatusFilter {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "ok" | "2xx" => Self::Ok,
            "4xx" => Self::Client,
            "5xx" => Self::Server,
            "error" => Self::Error,
            _ => return None,
        })
    }
    fn sql(self) -> &'static str {
        match self {
            Self::Ok => " AND c.status < 400",
            Self::Client => " AND c.status >= 400 AND c.status < 500",
            Self::Server => " AND c.status >= 500",
            Self::Error => " AND c.status >= 400",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub user_id: Option<i64>,
    pub token_id: Option<i64>,
    /// 除了 `user_id` 的呼叫，也要這幾把 token 的（這個人管理的隧道上的通道 token：它們記在機器身分名下）。
    /// Besides `user_id`'s calls, also those of these tokens (tunnel tokens on tunnels the person manages: their
    /// rows sit under the machine identity).
    pub also_token_ids: Vec<i64>,
    pub grant_id: Option<i64>,
    pub status: Option<StatusFilter>,
    pub method: Option<String>,
    /// 只要 id 比這個小的（往前翻頁）。/ Only rows older than this id (paging back).
    pub before: Option<i64>,
    pub limit: i64,
}

pub async fn list(db: &Db, f: &Filter) -> sqlx::Result<Vec<Call>> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
        "SELECT c.id, c.at, c.user_id, u.username, c.token_id, k.name AS token_name, k.prefix AS token_prefix, k.machine_tunnel_id AS token_machine_tunnel_id, c.grant_id, c.client_name, c.kind, \
                c.method, c.route, c.tunnel_id, t.host_friendly_name AS tunnel_name, c.status, c.duration_ms, c.ip, c.error \
         FROM {T} c LEFT JOIN auth_user u ON u.id = c.user_id LEFT JOIN telepy_api_token k ON k.id = c.token_id \
         LEFT JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = c.tunnel_id WHERE 1 = 1"
    ));
    match (f.user_id, f.also_token_ids.is_empty()) {
        (Some(u), true) => {
            q.push(" AND c.user_id = ").push_bind(u);
        }
        (Some(u), false) => {
            q.push(" AND (c.user_id = ").push_bind(u).push(" OR c.token_id IN (");
            let mut ids = q.separated(", ");
            for id in &f.also_token_ids {
                ids.push_bind(*id);
            }
            q.push("))");
        }
        (None, _) => {}
    }
    if let Some(t) = f.token_id {
        q.push(" AND c.token_id = ").push_bind(t);
    }
    if let Some(g) = f.grant_id {
        q.push(" AND c.grant_id = ").push_bind(g);
    }
    if let Some(s) = f.status {
        q.push(s.sql());
    }
    if let Some(m) = &f.method {
        q.push(" AND c.method = ").push_bind(m.to_ascii_uppercase());
    }
    if let Some(b) = f.before {
        q.push(" AND c.id < ").push_bind(b);
    }
    q.push(" ORDER BY c.id DESC LIMIT ").push_bind(f.limit);
    q.build_query_as::<Call>().fetch_all(&db.read).await
}

/// 一把 token 的呼叫摘要。/ A token's call summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub calls_24h: i64,
    pub calls_7d: i64,
    pub errors_7d: i64,
    pub last_call_at: Option<String>,
    pub last_status: Option<i64>,
}

/// 這些 token 的摘要（一個查詢）。/ Summaries for these tokens in one query.
pub async fn summaries(db: &Db, token_ids: &[i64]) -> sqlx::Result<HashMap<i64, Summary>> {
    summaries_by(db, "token_id", token_ids).await
}

/// 這些 OAuth grant（`telepy` CLI 的瀏覽器登入）的摘要，跟 token 的一樣。/ The same summaries for OAuth grants (CLI sign-ins).
pub async fn grant_summaries(db: &Db, grant_ids: &[i64]) -> sqlx::Result<HashMap<i64, Summary>> {
    summaries_by(db, "grant_id", grant_ids).await
}

/// `column` 只會是 `token_id` / `grant_id`（程式內的常數，不是使用者輸入）。/ `column` is a constant, never user input.
async fn summaries_by(db: &Db, column: &'static str, ids: &[i64]) -> sqlx::Result<HashMap<i64, Summary>> {
    debug_assert!(matches!(column, "token_id" | "grant_id"));
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    // 數量讀每小時彙總（明細有上限，數不準）；以小時為單位，所以「24 小時」是 24 到 25 小時。
    // Counts come from the hourly roll-up (detail rows are capped); by the hour, so "24 h" spans 24 to 25 hours.
    let now = chrono::Utc::now();
    let day = hour_of(&db_time(now.minus(crate::util::span::days(1)))).to_string();
    let week = hour_of(&db_time(now.minus(crate::util::span::days(7)))).to_string();
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {column}, COALESCE(SUM(CASE WHEN hour >= "));
    q.push_bind(day).push(format!(" THEN calls ELSE 0 END), 0), COALESCE(SUM(calls), 0), COALESCE(SUM(errors), 0) FROM {H} WHERE hour >= ")).push_bind(week).push(format!(" AND {column} IN ("));
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    q.push(format!(") GROUP BY {column}"));
    let rows: Vec<(i64, i64, i64, i64)> = q.build_query_as().fetch_all(&db.read).await?;
    let mut out: HashMap<i64, Summary> = rows.into_iter().map(|(id, d, w, e)| (id, Summary { calls_24h: d, calls_7d: w, errors_7d: e, ..Default::default() })).collect();
    // 最後一次（不限 7 天）：每個從索引的尾端拿一筆，不翻它全部的呼叫。/ The latest call of each (any age): one row
    // from the end of the index for each, not a walk through all its calls.
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("WITH want(id) AS (");
    q.push_values(ids, |mut row, id| {
        row.push_bind(*id);
    });
    q.push(format!(") SELECT want.id, c.at, c.status FROM want JOIN telepy_api_call c ON c.id = (SELECT id FROM telepy_api_call WHERE {column} = want.id ORDER BY at DESC, id DESC LIMIT 1)"));
    let last: Vec<(i64, String, i64)> = q.build_query_as().fetch_all(&db.read).await?;
    for (id, at, status) in last {
        let s = out.entry(id).or_default();
        s.last_call_at = Some(at);
        s.last_status = Some(status);
    }
    Ok(out)
}

/// 圖表要哪些呼叫：跟 `Filter` 同一套範圍（某個人 + 他管理的通道 token，或全站），再加一個憑證與起始小時。
/// Which calls a chart covers: the scope of `Filter` (a person plus the tunnel tokens they manage, or the whole
/// site), narrowed to one credential and a first hour.
#[derive(Debug, Clone, Default)]
pub struct StatsFilter {
    pub user_id: Option<i64>,
    pub also_token_ids: Vec<i64>,
    pub cred: Option<Cred>,
    /// `YYYY-MM-DD HH`
    pub since_hour: String,
}

fn stats_where(q: &mut QueryBuilder<Sqlite>, f: &StatsFilter) {
    q.push(" WHERE hour >= ").push_bind(f.since_hour.clone());
    match (f.user_id, f.also_token_ids.is_empty()) {
        (Some(u), true) => {
            q.push(" AND user_id = ").push_bind(u);
        }
        (Some(u), false) => {
            q.push(" AND (user_id = ").push_bind(u).push(" OR token_id IN (");
            let mut ids = q.separated(", ");
            for id in &f.also_token_ids {
                ids.push_bind(*id);
            }
            q.push("))");
        }
        (None, _) => {}
    }
    if let Some(c) = f.cred {
        q.push(format!(" AND {} = ", c.column())).push_bind(c.id());
    }
}

/// 每小時的次數與錯誤數（只有有呼叫的小時），舊的在前。/ Calls and errors per hour (hours with calls only), oldest first.
pub async fn hourly(db: &Db, f: &StatsFilter) -> sqlx::Result<Vec<(String, i64, i64)>> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT hour, SUM(calls), SUM(errors) FROM {H}"));
    stats_where(&mut q, f);
    q.push(" GROUP BY hour ORDER BY hour");
    q.build_query_as().fetch_all(&db.read).await
}

/// 一個路由在這段時間的數字。/ One route's numbers over the period.
#[derive(Debug, Clone, FromRow)]
pub struct RouteStat {
    pub method: String,
    pub route: String,
    pub calls: i64,
    pub errors: i64,
    pub duration_ms: i64,
    pub max_ms: i64,
}

/// 最常呼叫的路由（次數多的在前）。/ The most-called routes, busiest first.
pub async fn top_routes(db: &Db, f: &StatsFilter, limit: i64) -> sqlx::Result<Vec<RouteStat>> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT method, route, SUM(calls) AS calls, SUM(errors) AS errors, SUM(duration_ms) AS duration_ms, MAX(max_ms) AS max_ms FROM {H}"));
    stats_where(&mut q, f);
    q.push(" GROUP BY method, route ORDER BY calls DESC, route LIMIT ").push_bind(limit);
    q.build_query_as().fetch_all(&db.read).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        (dir, db)
    }

    fn call(user: i64, token: Option<i64>, status: i64, at: &str) -> NewCall {
        NewCall { at: at.into(), user_id: user, token_id: token, client_name: "API token \"ci\"".into(), kind: "rest", method: "GET".into(), route: "/api/reverse/server/dashboard".into(), status, duration_ms: 3, ..Default::default() }
    }

    #[tokio::test]
    async fn batches_filters_summaries_and_retention() {
        let (_d, db) = db().await;
        sqlx::query("INSERT INTO auth_user (id, password, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) VALUES (1, '', 0, 'a', '', '', 0, 1, '2026-01-01 00:00:00', '')").execute(&db.write).await.unwrap();
        let now = crate::util::now_db();
        let old = db_time(chrono::Utc::now() - chrono::Duration::days(3));
        let ancient = db_time(chrono::Utc::now() - chrono::Duration::days(100));
        let max = insert_batch(&db, &[call(1, Some(5), 200, &now), call(1, Some(5), 404, &old), call(1, None, 500, &now), call(1, Some(5), 200, &ancient), call(2, Some(9), 200, &now)]).await.unwrap();
        assert_eq!(max, 5);
        let all = list(&db, &Filter { limit: 100, ..Default::default() }).await.unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].id, 5, "newest first");
        let mine = list(&db, &Filter { user_id: Some(1), status: Some(StatusFilter::Error), limit: 100, ..Default::default() }).await.unwrap();
        assert_eq!(mine.iter().map(|c| c.status).collect::<Vec<_>>(), vec![500, 404]);
        let page = list(&db, &Filter { user_id: Some(1), before: Some(3), limit: 1, ..Default::default() }).await.unwrap();
        assert_eq!(page.iter().map(|c| c.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(list(&db, &Filter { status: Some(StatusFilter::Client), limit: 9, ..Default::default() }).await.unwrap().len(), 1);
        assert_eq!(list(&db, &Filter { method: Some("post".into()), limit: 9, ..Default::default() }).await.unwrap().len(), 0);

        let s = summaries(&db, &[5, 9, 77]).await.unwrap();
        assert_eq!((s[&5].calls_24h, s[&5].calls_7d, s[&5].errors_7d), (1, 2, 1));
        assert_eq!((s[&5].last_status, s[&5].last_call_at.as_deref()), (Some(200), Some(now.as_str())), "the latest by its time, although the 100-day-old one was written after it");
        assert!(!s.contains_key(&77));

        // 90 天 + 已刪除的使用者（user 2 不存在）。/ 90 days and deleted users.
        let cutoff = db_time(chrono::Utc::now() - chrono::Duration::days(90));
        // 明細兩列（100 天前的、user 2 的）+ user 2 的一列每小時彙總。/ Two detail rows (the 100-day-old one, user 2's) and user 2's hourly row.
        assert_eq!(purge(&db, &cutoff, Caps::default()).await.unwrap(), 3);
        assert_eq!(list(&db, &Filter { limit: 100, ..Default::default() }).await.unwrap().len(), 3);
        assert_eq!(trim(&db, 10).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn the_site_wide_cap_counts_rows_not_ids_and_the_hourly_sweep_applies_lowered_caps() {
        let (_d, db) = db().await;
        sqlx::query("INSERT INTO auth_user (id, password, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) VALUES (1, '', 0, 'a', '', '', 0, 1, '2026-01-01 00:00:00', '')").execute(&db.write).await.unwrap();
        let at = |mins: i64| db_time(chrono::Utc::now() - chrono::Duration::minutes(mins));
        // 安靜的 token 9 先寫兩筆，之後吵的 token 5 寫了 200 筆並被修剪到 10 筆：id 已經到 202，但全站只有 12 列。
        // The quiet token 9 writes two rows, then the noisy token 5 writes 200 and is trimmed to 10: ids reach 202, yet the site holds 12 rows.
        insert_batch(&db, &[call(1, Some(9), 200, &at(900)), call(1, Some(9), 200, &at(899))]).await.unwrap();
        let noisy: Vec<NewCall> = (0..200).map(|i| call(1, Some(5), 200, &at(800 - i))).collect();
        insert_batch(&db, &noisy).await.unwrap();
        assert_eq!(trim_credential(&db, Cred::Token(5), 10).await.unwrap(), 190);
        assert_eq!(total_rows(&db).await.unwrap(), 12);
        // 全站上限 50：12 列遠低於它，安靜的那兩筆不能因為 id 太舊被清掉。/ A site cap of 50: 12 rows are far below it, so the quiet token's old ids must survive.
        assert_eq!(trim(&db, 50).await.unwrap(), 0);
        assert_eq!(rows(&db, 9).await.len(), 2);
        // 真的超過時：最舊的先走，不分是誰的。/ Really over: the oldest go first, whoever they belong to.
        assert_eq!(trim(&db, 8).await.unwrap(), 4);
        assert_eq!((rows(&db, 9).await.len(), rows(&db, 5).await.len()), (0, 8));

        // 調低設定：沒在呼叫的憑證由每小時的整理修剪（寫入時的修剪碰不到它），全站上限同一輪套用。
        // A lowered setting: the hourly sweep trims a credential that stopped calling (the writer never reaches it), and the site cap in the same pass.
        assert_eq!(over_cap(&db, 5).await.unwrap(), vec![Cred::Token(5)]);
        let cutoff = db_time(chrono::Utc::now() - chrono::Duration::days(90));
        assert_eq!(purge(&db, &cutoff, Caps { per_credential: 5, total: 100, hourly_days: 400 }).await.unwrap(), 3);
        assert_eq!(rows(&db, 5).await.len(), 5);
        // 明細只剩 5 筆，統計仍然是 200 次。/ Five detail rows are left; the roll-up still says 200 calls.
        assert_eq!(summaries(&db, &[5]).await.unwrap()[&5].calls_7d, 200);
    }

    async fn rows(db: &Db, token: i64) -> Vec<Call> {
        list(db, &Filter { token_id: Some(token), limit: 1000, ..Default::default() }).await.unwrap()
    }

    #[tokio::test]
    async fn a_busy_credential_only_trims_itself_and_the_roll_up_keeps_counting() {
        let (_d, db) = db().await;
        sqlx::query("INSERT INTO auth_user (id, password, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) VALUES (1, '', 0, 'a', '', '', 0, 1, '2026-01-01 00:00:00', '')").execute(&db.write).await.unwrap();
        let at = |mins: i64| db_time(chrono::Utc::now() - chrono::Duration::minutes(mins));
        // token 5 很吵：30 個成功的讀取，中間夾一個 403 和一個 POST；token 9 只有兩筆。
        // Token 5 is noisy: 30 successful reads with a 403 and a POST among them; token 9 made two calls.
        let mut batch: Vec<NewCall> = (0..30).map(|i| call(1, Some(5), 200, &at(100 - i))).collect();
        batch.insert(3, call(1, Some(5), 403, &at(99)));
        batch.insert(4, NewCall { method: "POST".into(), route: "/api/ai/sessions".into(), duration_ms: 40, ..call(1, Some(5), 201, &at(98)) });
        batch.push(call(1, Some(9), 200, &at(500)));
        batch.push(call(1, Some(9), 200, &at(1)));
        insert_batch(&db, &batch).await.unwrap();

        // 還沒超過上限 5%：不動。/ Not 5 % over the cap yet: untouched.
        assert_eq!(trim_credential(&db, Cred::Token(5), 31).await.unwrap(), 0);
        // 超過：回到上限，丟掉的是最舊的成功讀取；403 與 POST 還在，另一把 token 一列都沒少。
        // Over: back to the cap by dropping the oldest successful reads; the 403 and the POST stay, the other token loses nothing.
        assert_eq!(trim_credential(&db, Cred::Token(5), 10).await.unwrap(), 22);
        let kept = rows(&db, 5).await;
        assert_eq!(kept.len(), 10);
        assert!(kept.iter().any(|c| c.status == 403) && kept.iter().any(|c| c.method == "POST"), "failures and changes outlive reads");
        assert_eq!(kept.iter().filter(|c| c.method == "GET" && c.status == 200).count(), 8);
        assert!(kept.iter().filter(|c| c.status == 200 && c.method == "GET").all(|c| c.at >= at(79)), "the newest reads are the ones kept");
        assert_eq!(rows(&db, 9).await.len(), 2);
        // 連失敗與變更都超過上限時才丟它們。/ Failures and changes go only when they alone exceed the cap.
        assert_eq!(trim_credential(&db, Cred::Token(5), 1).await.unwrap(), 9);
        assert_eq!(rows(&db, 5).await.iter().map(|c| c.method.as_str()).collect::<Vec<_>>(), ["POST"], "every read went first, then the older of the two others");

        // 彙總不受修剪影響：摘要仍是 32 次、1 個錯誤；最常呼叫的路由與耗時也在。
        // The roll-up is untouched by trimming: the summary still says 32 calls and 1 error, and the top routes are there.
        let s = summaries(&db, &[5, 9]).await.unwrap();
        assert_eq!((s[&5].calls_24h, s[&5].calls_7d, s[&5].errors_7d), (32, 32, 1));
        assert_eq!(s[&9].calls_7d, 2);
        let since = hour_of(&at(60 * 24 * 7)).to_string();
        let f = StatsFilter { user_id: Some(1), cred: Some(Cred::Token(5)), since_hour: since.clone(), ..Default::default() };
        let hours = hourly(&db, &f).await.unwrap();
        assert_eq!(hours.iter().map(|h| h.1).sum::<i64>(), 32);
        assert_eq!(hours.iter().map(|h| h.2).sum::<i64>(), 1);
        assert!(hours.windows(2).all(|w| w[0].0 < w[1].0), "oldest first, one row per hour");
        let top = top_routes(&db, &f, 5).await.unwrap();
        assert_eq!((top[0].route.as_str(), top[0].calls, top[0].errors), ("/api/reverse/server/dashboard", 31, 1));
        assert_eq!((top[1].method.as_str(), top[1].calls, top[1].max_ms), ("POST", 1, 40));
        // 範圍：別人（user 2）什麼都沒有，除非那把 token 是他管理的通道 token。/ Scope: user 2 gets nothing unless the token is a tunnel token they manage.
        let other = StatsFilter { user_id: Some(2), since_hour: since.clone(), ..Default::default() };
        assert!(hourly(&db, &other).await.unwrap().is_empty());
        let managing = StatsFilter { also_token_ids: vec![9], ..other };
        assert_eq!(hourly(&db, &managing).await.unwrap().iter().map(|h| h.1).sum::<i64>(), 2);
        assert_eq!(detail_span(&db, Cred::Token(9)).await.unwrap().0, 2);
    }

    #[tokio::test]
    async fn grants_get_the_same_summaries_as_tokens() {
        let (_d, db) = db().await;
        let now = crate::util::now_db();
        let old = db_time(chrono::Utc::now() - chrono::Duration::days(3));
        let cli = |grant: i64, status: i64, at: &str| NewCall { grant_id: Some(grant), client_name: "telepy CLI (mac)".into(), ..call(1, None, status, at) };
        insert_batch(&db, &[cli(7, 200, &old), cli(7, 403, &now), cli(8, 200, &old), call(1, Some(7), 200, &now)]).await.unwrap();
        let s = grant_summaries(&db, &[7, 8, 9]).await.unwrap();
        assert_eq!((s[&7].calls_24h, s[&7].calls_7d, s[&7].errors_7d, s[&7].last_status), (1, 2, 1, Some(403)), "token 7's call is not grant 7's");
        assert_eq!((s[&8].calls_24h, s[&8].calls_7d), (0, 1));
        assert!(!s.contains_key(&9));
    }

    /// 一把憑證用得再多，摘要都一樣快：最後一次呼叫只拿一筆。/ However much a credential was used, its summary takes as
    /// long: its last call is one row.
    #[tokio::test]
    async fn the_last_call_costs_the_same_however_many_there_were() {
        let db = Db::open_memory().await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        let steps = db.count_steps().await;
        let mut cost = Vec::new();
        for (calls, last) in [(50, "2026-01-01 00050"), (5_000, "2026-01-01 05000")] {
            sqlx::query(&format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {calls}) INSERT INTO telepy_api_call (at, user_id, grant_id, client_name, kind, method, route, status, duration_ms) SELECT printf('2026-01-01 %05d', i), 1, 7, '', 'rest', 'GET', '/', 200, 1 FROM n")).execute(&db.write).await.unwrap();
            steps.store(0, std::sync::atomic::Ordering::Relaxed);
            let s = grant_summaries(&db, &[7, 8]).await.unwrap();
            cost.push(steps.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!((s.len(), s[&7].last_call_at.as_deref()), (1, Some(last)));
        }
        assert!(cost[1] <= cost[0] + 2, "steps of a hundred, with 50 calls and with 5,000: {cost:?}");
    }
}
