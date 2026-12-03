//! 委派 token 的呼叫紀錄（`telepy_api_call`）：個人 API token / 機器 token / OAuth app 的 token 在 REST 上的每一個請求（讀取也算），
//! 以及 API token 的每一個 MCP tool call（OAuth app 的 MCP 已經在 AI 稽核裡，不重複記）。存路由樣板，不存 query string。
//! 不接雜湊鏈：寫入量大（每個讀取一列，批次寫）、而且使用者刪除時要刪掉他的列，鏈只能從頭剪。寫入動作另外有
//! `token_call` gateway 事件（在鏈上）。
//! **每一個請求一列、各有自己的時間，從不合併**（稽核要逐筆）。量大的時候靠三件事：
//! - 明細的上限**每個憑證各自算**（`ROWS_PER_CREDENTIAL`；`trim_credential`）：一把每秒輪詢的機器 token 只會擠掉自己的
//!   舊列，擠不掉別人的。超過時先丟最舊的「成功的讀取」（GET、狀態 < 400），失敗與變更留到最後。
//! - 全站總列數 `RETENTION_ROWS` 只是最後防線；另外保留 `db::retention` 的 90 天。
//! - 每小時彙總 `telepy_api_call_hourly`（跟明細同一個 transaction 寫；留 `HOURLY_DAYS` 天）：每個憑證每小時每個路由的
//!   次數、錯誤數、總耗時與最長耗時。摘要（24 小時 / 7 天）與圖表讀它，所以明細被修剪後數字仍然是對的。
//! The call log of delegated tokens: every REST request made with a personal API token, a machine token or an OAuth app
//! token (reads included) and every MCP tool call made with an API token. Route templates only, never query strings.
//! Not hash-chained: it is high-volume and a deleted user's rows must go; writes also get a chained `token_call`
//! gateway event. **One row per request with its own time, never merged** (the audit needs each one). Volume is handled
//! by: a row cap **per credential** (`ROWS_PER_CREDENTIAL`, `trim_credential`), so a machine token polling every second
//! pushes out only its own old rows, oldest successful reads (GET, status < 400) first and failures and changes last;
//! the site-wide `RETENTION_ROWS` as a backstop plus the 90 days of `db::retention`; and the hourly roll-up
//! `telepy_api_call_hourly` (written in the detail rows' transaction, kept `HOURLY_DAYS` days) with calls, errors,
//! total and longest duration per credential, hour and route. Summaries and charts read the roll-up, so their numbers
//! stay right after detail rows are trimmed.

use std::collections::HashMap;

use sqlx::{FromRow, QueryBuilder, Sqlite};

use super::Db;
use crate::util::db_time;

/// 全站明細的最後防線。/ The site-wide backstop for detail rows.
pub const RETENTION_ROWS: i64 = 500_000;
/// 每個憑證（一把 token / 一個 OAuth 授權）最多留幾列明細。/ Detail rows kept per credential (one token / one OAuth grant).
pub const ROWS_PER_CREDENTIAL: i64 = 20_000;
/// 每小時彙總留幾天。/ How long the hourly roll-up is kept.
pub const HOURLY_DAYS: i64 = 400;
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
    let mut hourly: HashMap<(String, i64, i64, i64, String, String), (i64, i64, i64, i64)> = HashMap::new();
    let mut per_token: HashMap<i64, i64> = HashMap::new();
    for c in calls {
        if let Some(t) = c.token_id {
            *per_token.entry(t).or_default() += 1;
        }
        let key = (hour_of(&c.at).to_string(), c.user_id, c.token_id.unwrap_or(0), c.grant_id.unwrap_or(0), clip(&c.method, 10), clip(&c.route, MAX_ROUTE_CHARS));
        let e = hourly.entry(key).or_default();
        e.0 += 1;
        e.1 += i64::from(c.status >= 400);
        e.2 += c.duration_ms;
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

/// 列數上限：留最新的 `RETENTION_ROWS` 列。/ Keep the newest `RETENTION_ROWS` rows.
pub async fn trim(db: &Db, max_id: i64) -> sqlx::Result<u64> {
    if max_id <= RETENTION_ROWS {
        return Ok(0);
    }
    Ok(sqlx::query(&format!("DELETE FROM {T} WHERE id <= ?")).bind(max_id - RETENTION_ROWS).execute(&db.write).await?.rows_affected())
}

/// 一個憑證的明細超過 `cap` 就修剪回 `cap`：先丟最舊的成功讀取（GET、狀態 < 400），不夠再丟最舊的任何一列——失敗與
/// 變更因此留得最久。多 5% 才動手，不會每一批都刪。回刪了幾列。
/// Trim one credential's detail rows back to `cap` once it is over: the oldest successful reads (GET, status < 400)
/// go first and only then the oldest of anything, so failures and changes stay longest. It waits for 5 % over the cap,
/// so not every batch deletes. Returns the rows deleted.
pub async fn trim_credential(db: &Db, cred: Cred, cap: i64) -> sqlx::Result<u64> {
    let col = cred.column();
    let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE {col} = ?")).bind(cred.id()).fetch_one(&db.read).await?;
    if count <= cap + cap / 20 {
        return Ok(0);
    }
    let excess = count - cap;
    let reads = sqlx::query(&format!("DELETE FROM {T} WHERE id IN (SELECT id FROM {T} WHERE {col} = ? AND method = 'GET' AND status < 400 ORDER BY at, id LIMIT ?)"))
        .bind(cred.id())
        .bind(excess)
        .execute(&db.write)
        .await?
        .rows_affected();
    let left = excess - reads as i64;
    if left <= 0 {
        return Ok(reads);
    }
    let rest = sqlx::query(&format!("DELETE FROM {T} WHERE id IN (SELECT id FROM {T} WHERE {col} = ? ORDER BY at, id LIMIT ?)")).bind(cred.id()).bind(left).execute(&db.write).await?.rows_affected();
    Ok(reads + rest)
}

/// 一個憑證現在留著幾列明細、最舊的是什麼時候（畫面說明「明細保留到哪裡」用）。
/// How many detail rows a credential has now and when the oldest is from (the page says how far the detail goes back).
pub async fn detail_span(db: &Db, cred: Cred) -> sqlx::Result<(i64, Option<String>)> {
    sqlx::query_as(&format!("SELECT COUNT(*), MIN(at) FROM {T} WHERE {col} = ?", col = cred.column())).bind(cred.id()).fetch_one(&db.read).await
}

/// 90 天保留 + 使用者已刪除的列；每小時彙總留 `HOURLY_DAYS` 天。/ 90-day retention, plus rows of deleted users; the hourly roll-up keeps `HOURLY_DAYS` days.
pub async fn purge(db: &Db, before: &str) -> sqlx::Result<u64> {
    let mut n = sqlx::query(&format!("DELETE FROM {T} WHERE at < ?")).bind(before).execute(&db.write).await?.rows_affected();
    n += sqlx::query(&format!("DELETE FROM {T} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected();
    let oldest_hour = db_time(chrono::Utc::now() - chrono::Duration::days(HOURLY_DAYS));
    n += sqlx::query(&format!("DELETE FROM {H} WHERE hour < ?")).bind(hour_of(&oldest_hour)).execute(&db.write).await?.rows_affected();
    n += sqlx::query(&format!("DELETE FROM {H} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected();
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
    /// 機器 token：它的隧道（個人 token = None）。/ A machine token's tunnel (None for a personal token).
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
    /// 除了 `user_id` 的呼叫，也要這幾把 token 的（這個人管理的隧道上的機器 token：它們記在機器身分名下）。
    /// Besides `user_id`'s calls, also those of these tokens (machine tokens on tunnels the person manages: their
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
    let day = hour_of(&db_time(now - chrono::Duration::days(1))).to_string();
    let week = hour_of(&db_time(now - chrono::Duration::days(7))).to_string();
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {column}, COALESCE(SUM(CASE WHEN hour >= "));
    q.push_bind(day).push(format!(" THEN calls ELSE 0 END), 0), COALESCE(SUM(calls), 0), COALESCE(SUM(errors), 0) FROM {H} WHERE hour >= ")).push_bind(week).push(format!(" AND {column} IN ("));
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    q.push(format!(") GROUP BY {column}"));
    let rows: Vec<(i64, i64, i64, i64)> = q.build_query_as().fetch_all(&db.read).await?;
    let mut out: HashMap<i64, Summary> = rows.into_iter().map(|(id, d, w, e)| (id, Summary { calls_24h: d, calls_7d: w, errors_7d: e, ..Default::default() })).collect();
    // 最後一次（不限 7 天）：每個的最大 id。/ The latest call of each (any age).
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT c.{column}, c.at, c.status FROM telepy_api_call c JOIN (SELECT {column}, MAX(id) AS id FROM telepy_api_call WHERE {column} IN ("));
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    q.push(format!(") GROUP BY {column}) m ON m.id = c.id"));
    let last: Vec<(i64, String, i64)> = q.build_query_as().fetch_all(&db.read).await?;
    for (id, at, status) in last {
        let s = out.entry(id).or_default();
        s.last_call_at = Some(at);
        s.last_status = Some(status);
    }
    Ok(out)
}

/// 圖表要哪些呼叫：跟 `Filter` 同一套範圍（某個人 + 他管理的機器 token，或全站），再加一個憑證與起始小時。
/// Which calls a chart covers: the scope of `Filter` (a person plus the machine tokens they manage, or the whole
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
        assert_eq!(s[&5].last_status, Some(200), "the latest row (id 4) is the 100-day-old one");
        assert!(!s.contains_key(&77));

        // 90 天 + 已刪除的使用者（user 2 不存在）。/ 90 days and deleted users.
        let cutoff = db_time(chrono::Utc::now() - chrono::Duration::days(90));
        // 明細兩列（100 天前的、user 2 的）+ user 2 的一列每小時彙總。/ Two detail rows (the 100-day-old one, user 2's) and user 2's hourly row.
        assert_eq!(purge(&db, &cutoff).await.unwrap(), 3);
        assert_eq!(list(&db, &Filter { limit: 100, ..Default::default() }).await.unwrap().len(), 3);
        assert_eq!(trim(&db, 10).await.unwrap(), 0);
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
        // 範圍：別人（user 2）什麼都沒有，除非那把 token 是他管理的機器 token。/ Scope: user 2 gets nothing unless the token is a machine token they manage.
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
}
