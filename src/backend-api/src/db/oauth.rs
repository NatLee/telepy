//! OAuth 2.1 的 client（RFC 7591 動態註冊）與 grant（一次使用者同意 = 一列；refresh token 只存雜湊、每次換發都輪替）。
//! OAuth clients (dynamic registration) and grants (one row per consent; the refresh token is stored hashed
//! and rotated on every use).

use crate::util::TimeMath;
use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::oauth::hash_token;
use crate::oauth::renewal::{self, Held, How};
use crate::util::{db_time, now_db};

#[derive(Debug, Clone, FromRow)]
pub struct Client {
    pub client_id: String,
    pub client_secret_hash: Option<String>,
    pub client_name: String,
    /// JSON 陣列。/ JSON array of strings.
    pub redirect_uris: String,
    pub token_endpoint_auth_method: String,
    pub client_uri: Option<String>,
    pub logo_uri: Option<String>,
    pub created_at: String,
    /// 只做 device flow（RFC 8628）的 client：`telepy login` 用代碼登入時註冊，沒有 redirect URI。
    /// A device-flow-only client (RFC 8628): registered by `telepy login` signing in with a code; no redirect URIs.
    pub device: bool,
}

impl Client {
    pub fn redirect_uri_list(&self) -> Vec<String> {
        serde_json::from_str(&self.redirect_uris).unwrap_or_default()
    }
    /// `telepy` CLI 的電腦名稱；不是 CLI = None。名稱要像 CLI，而且每個 redirect URI 都是 loopback（[`crate::oauth::client_name_problem`]）。
    /// The `telepy` CLI's computer, or None: the name must be the CLI's and every redirect URI loopback.
    pub fn cli_host(&self) -> Option<String> {
        let uris = self.redirect_uri_list();
        crate::oauth::cli_host(&self.client_name).filter(|_| crate::oauth::client_name_problem(&self.client_name, &uris, self.device).is_none())
    }
    pub fn is_public(&self) -> bool {
        self.token_endpoint_auth_method == "none"
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct Grant {
    pub id: i64,
    pub user_id: i64,
    pub client_id: String,
    pub scope: String,
    /// JSON 陣列；NULL = 使用者看得到的全部隧道。/ JSON array; NULL = every tunnel the user can see.
    pub tunnel_ids: Option<String>,
    pub resource: String,
    pub refresh_token_hash: Option<String>,
    /// 目前這一把換掉的那一把，還看不出目前這一把到了沒有的時候（[`renewal`]）。/ The one the current one replaced, while nothing shows that the current one arrived ([`renewal`]).
    pub refresh_prev_hash: Option<String>,
    pub refresh_expires_at: Option<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
}

impl Grant {
    pub fn tunnel_id_list(&self) -> Option<Vec<i64>> {
        self.tunnel_ids.as_deref().map(|s| serde_json::from_str(s).unwrap_or_default())
    }
    /// 未撤銷且 refresh token 未過期。/ Not revoked and the refresh token has not expired.
    pub fn is_active(&self, now: &str) -> bool {
        self.revoked_at.is_none() && self.refresh_expires_at.as_deref().map(|e| e > now).unwrap_or(false)
    }
}

/// Grant + client 的顯示欄位（Connected apps 列表）。/ Grant joined with its client's display fields.
#[derive(Debug, Clone, FromRow)]
pub struct GrantWithClient {
    pub id: i64,
    pub user_id: i64,
    pub client_id: String,
    pub scope: String,
    pub tunnel_ids: Option<String>,
    pub refresh_expires_at: Option<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub client_name: String,
    pub client_uri: Option<String>,
    /// 用代碼登入的（device flow）：電腦名稱沒驗證過，不跟「同一台電腦」比對。/ A code sign-in: its computer name is
    /// unverified, so it never matches "the same computer".
    pub device: bool,
}

impl GrantWithClient {
    pub fn tunnel_id_list(&self) -> Option<Vec<i64>> {
        self.tunnel_ids.as_deref().map(|s| serde_json::from_str(s).unwrap_or_default())
    }
}

const C: &str = "telepy_oauth_client";
const C_COLS: &str = "client_id, client_secret_hash, client_name, redirect_uris, token_endpoint_auth_method, client_uri, logo_uri, created_at, device";
const G: &str = "telepy_oauth_grant";
const G_COLS: &str = "id, user_id, client_id, scope, tunnel_ids, resource, refresh_token_hash, refresh_prev_hash, refresh_expires_at, created_at, last_used_at, revoked_at";

pub struct NewClient<'a> {
    pub client_id: &'a str,
    pub client_secret_hash: Option<&'a str>,
    pub client_name: &'a str,
    pub redirect_uris: &'a [String],
    pub token_endpoint_auth_method: &'a str,
    pub client_uri: Option<&'a str>,
    pub logo_uri: Option<&'a str>,
    pub device: bool,
}

pub async fn client_count(db: &Db) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {C}")).fetch_one(&db.read).await
}

/// 滿了的時候騰位置：刪掉最舊的、從沒換到 token 的 client（最多 `n` 個），回刪了幾個。有 grant 的不動。
/// Make room when the table is full: delete the oldest clients that never obtained a token (up to `n`); returns how
/// many went. Clients with a grant are left alone.
pub async fn evict_unused_clients(db: &Db, n: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM {C} WHERE client_id IN (SELECT client_id FROM {C} WHERE client_id NOT IN (SELECT client_id FROM {G}) ORDER BY created_at, client_id LIMIT ?)"
    ))
    .bind(n)
    .execute(&db.write)
    .await?
    .rows_affected())
}

pub async fn client_create(db: &Db, new: NewClient<'_>) -> sqlx::Result<Client> {
    let uris = serde_json::to_string(new.redirect_uris).unwrap_or_else(|_| "[]".to_string());
    sqlx::query(&format!(
        "INSERT INTO {C} (client_id, client_secret_hash, client_name, redirect_uris, token_endpoint_auth_method, client_uri, logo_uri, created_at, device) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"
    ))
    .bind(new.client_id)
    .bind(new.client_secret_hash)
    .bind(new.client_name)
    .bind(&uris)
    .bind(new.token_endpoint_auth_method)
    .bind(new.client_uri)
    .bind(new.logo_uri)
    .bind(now_db())
    .bind(new.device)
    .execute(&db.write)
    .await?;
    client_by_id(db, new.client_id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn client_by_id(db: &Db, client_id: &str) -> sqlx::Result<Option<Client>> {
    sqlx::query_as(&format!("SELECT {C_COLS} FROM {C} WHERE client_id = ?")).bind(client_id).fetch_optional(&db.read).await
}

pub struct NewGrant<'a> {
    pub user_id: i64,
    pub client_id: &'a str,
    pub scope: &'a str,
    pub tunnel_ids: Option<&'a [i64]>,
    pub resource: &'a str,
    pub refresh_token_hash: &'a str,
    pub refresh_expires_at: &'a str,
}

/// 在呼叫的人的連線上。/ On the caller's connection.
pub async fn grant_create(conn: &mut SqliteConnection, new: NewGrant<'_>) -> sqlx::Result<Grant> {
    let tunnels = new.tunnel_ids.map(|ids| serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_string()));
    let now = now_db();
    sqlx::query_as(&format!(
        "INSERT INTO {G} (user_id, client_id, scope, tunnel_ids, resource, refresh_token_hash, refresh_expires_at, created_at, last_used_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {G_COLS}"
    ))
    .bind(new.user_id)
    .bind(new.client_id)
    .bind(new.scope)
    .bind(tunnels)
    .bind(new.resource)
    .bind(new.refresh_token_hash)
    .bind(new.refresh_expires_at)
    .bind(&now)
    .bind(&now)
    .fetch_one(conn)
    .await
}

pub async fn grant_by_id(db: &Db, id: i64) -> sqlx::Result<Option<Grant>> {
    sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

/// 收這把 refresh token 的 grant：它是目前的那一把，或還沒用完的前一把（[`renewal`]）。/ The grant that takes this refresh token: its current one, or the one before that isn't used up yet ([`renewal`]).
pub async fn grant_by_refresh_hash(db: &Db, hash: &str) -> sqlx::Result<Option<Grant>> {
    sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE refresh_token_hash = ?1 OR refresh_prev_hash = ?1")).bind(hash).fetch_optional(&db.read).await
}

/// 拿 `presented` 換下一把（規則：[`renewal::answer`]）。讀和寫在同一個寫入交易裡：兩個同時來換的，後面那個看得到前面那個做了什麼。`None` = 不收它。
/// Exchanges `presented` for the next one (the rules: [`renewal::answer`]). Reading and writing are one write transaction: of two that renew at once, the second sees what
/// the first did. `None` = it isn't taken.
pub async fn grant_renew(db: &Db, secret_key: &str, id: i64, presented: &str, expires_at: &str) -> sqlx::Result<Option<(String, How)>> {
    let mut tx = db.begin_write().await?;
    let now = now_db();
    let held: Option<Held> = sqlx::query_as(&format!(
        r#"SELECT g.refresh_token_hash AS "current", g.refresh_prev_hash AS "before", u.rotated_at AS exchanged_at FROM {G} g LEFT JOIN telepy_oauth_refresh_used u ON u.token_hash = g.refresh_prev_hash WHERE g.id = ? AND g.revoked_at IS NULL"#
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(held) = held else { return Ok(None) };
    let Some((token, how)) = renewal::answer(secret_key, id, presented, &held, &now) else { return Ok(None) };
    if how == How::Again {
        return Ok(Some((token, how)));
    }
    // 換掉的那一把要認得出來（重複使用偵測），當作丟了的那一把也是。/ The one replaced has to be known again (reuse detection), and so does one that counts as lost.
    let replaced = hash_token(presented);
    let lost = held.current.filter(|_| how == How::AfterLoss);
    for (hash, void) in [(Some(&replaced), false), (lost.as_ref(), true)] {
        let Some(hash) = hash else { continue };
        sqlx::query("INSERT OR REPLACE INTO telepy_oauth_refresh_used (token_hash, grant_id, rotated_at, void) VALUES (?, ?, ?, ?)").bind(hash).bind(id).bind(&now).bind(void).execute(&mut *tx).await?;
    }
    sqlx::query(&format!("UPDATE {G} SET refresh_token_hash = ?, refresh_prev_hash = ?, refresh_expires_at = ?, last_used_at = ? WHERE id = ?"))
        .bind(hash_token(&token))
        .bind(&replaced)
        .bind(expires_at)
        .bind(&now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    // 早就過期的順手清掉。/ Long-dead ones go along the way.
    let cutoff = crate::util::db_time(chrono::Utc::now().minus(chrono::Duration::from_std(crate::oauth::REFRESH_TOKEN_TTL).unwrap_or_default()));
    sqlx::query("DELETE FROM telepy_oauth_refresh_used WHERE rotated_at < ?").bind(cutoff).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some((token, how)))
}

/// 一把不再是目前的 refresh token。/ A refresh token that is no longer the current one.
#[derive(Debug, Clone, FromRow)]
pub struct UsedRefresh {
    pub grant_id: i64,
    pub rotated_at: String,
    /// 在當作丟了的那個回應裡（[`renewal`]）。/ It was in an answer that counts as lost ([`renewal`]).
    pub void: bool,
}

/// 這把 refresh token 是不是換掉了，或作廢了。/ Whether this refresh token was replaced, or is void.
pub async fn refresh_used(db: &Db, hash: &str) -> sqlx::Result<Option<UsedRefresh>> {
    sqlx::query_as("SELECT grant_id, rotated_at, void FROM telepy_oauth_refresh_used WHERE token_hash = ?").bind(hash).fetch_optional(&db.read).await
}

/// 換到的那一把（`hash`）到了：它換掉的那一把到此為止。/ The token of a renewal (`hash`) arrived: that is the end of the one it replaced.
pub async fn renewal_arrived(db: &Db, id: i64, hash: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {G} SET refresh_prev_hash = NULL WHERE id = ? AND refresh_token_hash = ? AND refresh_prev_hash IS NOT NULL")).bind(id).bind(hash).execute(&db.write).await?;
    Ok(())
}

pub async fn grant_touch(db: &Db, id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {G} SET last_used_at = ? WHERE id = ?")).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

/// 撤銷，在呼叫的人的連線上：標記時間並丟掉 refresh token 的雜湊（之後的 refresh / access 都失效）。回傳結束掉的那一個；先前撤銷過的、早就過期的，
/// 沒有東西可以結束。
/// Revoke, on the caller's connection: note when, and drop the refresh tokens' hashes (every later refresh and access fails). Returns the grant that
/// ended by this; one revoked before, or long expired, had nothing left to end.
pub async fn grant_revoke(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Grant>> {
    let now = now_db();
    let revoked: Option<Grant> = sqlx::query_as(&format!("UPDATE {G} SET revoked_at = ?, refresh_token_hash = NULL, refresh_prev_hash = NULL WHERE id = ? AND revoked_at IS NULL RETURNING {G_COLS}"))
        .bind(&now)
        .bind(id)
        .fetch_optional(conn)
        .await?;
    Ok(revoked.filter(|g| g.refresh_expires_at.as_ref().is_some_and(|end| *end > now)))
}

/// 使用者目前有效的 grant（Connected apps）。/ The user's active grants, newest first.
pub async fn active_grants_for_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<GrantWithClient>> {
    sqlx::query_as(&format!(
        "SELECT g.id, g.user_id, g.client_id, g.scope, g.tunnel_ids, g.refresh_expires_at, g.created_at, g.last_used_at, \
                c.client_name, c.client_uri, c.device \
         FROM {G} g JOIN {C} c ON c.client_id = g.client_id \
         WHERE g.user_id = ? AND g.revoked_at IS NULL AND g.refresh_expires_at > ? ORDER BY g.id DESC"
    ))
    .bind(user_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await
}

/// 有效 grant 的摘要（刪隧道前的檢查：誰的哪個 app、限制在哪些隧道）。
/// Active grants with their app and user names (the tunnel delete check).
#[derive(Debug, Clone, FromRow)]
pub struct GrantOverview {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub client_name: String,
    /// 用代碼登入的（device flow）。/ A code sign-in.
    pub device: bool,
    pub tunnel_ids: Option<String>,
}

impl GrantOverview {
    pub fn tunnel_id_list(&self) -> Option<Vec<i64>> {
        self.tunnel_ids.as_deref().map(|s| serde_json::from_str(s).unwrap_or_default())
    }
}

pub async fn active_grant_overview(db: &Db) -> sqlx::Result<Vec<GrantOverview>> {
    sqlx::query_as(&format!(
        "SELECT g.id, g.user_id, u.username, c.client_name, c.device, g.tunnel_ids \
         FROM {G} g JOIN {C} c ON c.client_id = g.client_id JOIN auth_user u ON u.id = g.user_id \
         WHERE g.revoked_at IS NULL AND g.refresh_expires_at > ? ORDER BY g.id"
    ))
    .bind(now_db())
    .fetch_all(&db.read)
    .await
}

/// 限制清單裡有這條隧道的 grant（含已撤銷 / 過期的）。/ Grants whose restriction list names the tunnel.
pub async fn grants_naming_tunnel(conn: &mut SqliteConnection, tunnel_id: i64) -> sqlx::Result<Vec<Grant>> {
    let rows: Vec<Grant> = sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE tunnel_ids IS NOT NULL")).fetch_all(conn).await?;
    Ok(rows.into_iter().filter(|g| g.tunnel_id_list().is_some_and(|ids| ids.contains(&tunnel_id))).collect())
}

pub async fn grant_set_tunnels(conn: &mut SqliteConnection, id: i64, tunnel_ids: &[i64]) -> sqlx::Result<()> {
    let raw = serde_json::to_string(tunnel_ids).unwrap_or_else(|_| "[]".to_string());
    sqlx::query(&format!("UPDATE {G} SET tunnel_ids = ? WHERE id = ?")).bind(raw).bind(id).execute(conn).await?;
    Ok(())
}

/// 例行清理：從沒換到 token 的 client、撤銷/過期很久的 grant、使用者已刪除的 grant。回刪除列數。
/// Housekeeping: never-used clients, long-dead grants, grants of deleted users.
pub async fn cleanup(db: &Db) -> sqlx::Result<u64> {
    let now = chrono::Utc::now();
    let unused_before = db_time(now.minus(chrono::Duration::from_std(crate::oauth::UNUSED_CLIENT_TTL).unwrap_or_default()));
    let dead_before = db_time(now.minus(chrono::Duration::from_std(crate::oauth::DEAD_GRANT_TTL).unwrap_or_default()));
    let mut n: u64 = 0;
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {G} WHERE (revoked_at IS NOT NULL AND revoked_at < ?) OR (refresh_expires_at < ?)"))
        .bind(&dead_before)
        .bind(&dead_before)
        .execute(&db.write)
        .await?
        .rows_affected());
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {G} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected());
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {C} WHERE created_at < ? AND client_id NOT IN (SELECT client_id FROM {G})"))
        .bind(&unused_before)
        .execute(&db.write)
        .await?
        .rows_affected());
    Ok(n)
}
