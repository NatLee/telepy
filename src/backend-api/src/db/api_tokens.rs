//! 個人 API token（`tpt_…`）：一列一把；祕密只存 SHA-256，建立時給一次。scope、隧道限制、到期時間（必填，≤ 1 年）。
//! Personal API tokens (`tpt_…`): one row each; only the SHA-256 of the secret is stored and the secret is shown
//! once. Scopes, an optional tunnel restriction and a required expiry (at most a year).

use crate::util::TimeMath;
use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct ApiToken {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    /// 祕密的開頭（`tpt_` + 6 字元），列表上辨識用。/ The start of the secret, to recognise it in lists.
    pub prefix: String,
    pub token_hash: String,
    /// 空白分隔。/ Space-separated.
    pub scope: String,
    /// JSON 陣列；NULL = 使用者看得到的全部隧道。/ JSON array; NULL = every tunnel the user can see.
    pub tunnel_ids: Option<String>,
    pub expires_at: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub last_used_ip: Option<String>,
    pub revoked_at: Option<String>,
    /// 累計呼叫次數（呼叫紀錄只留 90 天）。/ Calls made with it so far (the call log itself keeps 90 days).
    pub call_count: i64,
    /// 通道 token：屬於這條隧道（`user_id` 是它的機器身分，不是人）；個人 token = None。
    /// A tunnel token belongs to this tunnel (`user_id` is its machine identity, not a person); None = a personal token.
    pub machine_tunnel_id: Option<i64>,
    /// 誰建立的（通道 token 才記；個人 token 的建立者就是 `user_id`）。/ Who made it (tunnel tokens only).
    pub created_by: Option<i64>,
    /// 裝置代理的目的地清單（JSON）；NULL = 不限。/ The device proxy's destination list (JSON); NULL = anywhere.
    pub proxy_destinations: Option<String>,
}

impl ApiToken {
    pub fn tunnel_id_list(&self) -> Option<Vec<i64>> {
        self.tunnel_ids.as_deref().map(|s| serde_json::from_str(s).unwrap_or_default())
    }
    /// None = 代理可以連到任何地方；Some = 只有清單上的（讀不懂的清單是空的，什麼都不准）。
    /// None = the proxy may go anywhere; Some = only the listed ones (an unreadable list is empty: nothing allowed).
    pub fn destination_list(&self) -> Option<Vec<crate::proxy::destinations::Dest>> {
        self.proxy_destinations.as_deref().map(crate::proxy::destinations::from_db)
    }
    /// 存的 scope；`tunnels:manage` 一定帶著它包含的 `tunnels:join`（之前存的 token 只有前者）。
    /// The stored scopes; `tunnels:manage` always comes with the `tunnels:join` it includes (older tokens stored only it).
    pub fn scopes(&self) -> Vec<String> {
        use crate::auth::api_tokens::{with_scope, JOIN, MANAGE};
        let held: Vec<String> = self.scope.split_whitespace().map(str::to_string).collect();
        if held.iter().any(|s| s == MANAGE) {
            return with_scope(held, JOIN);
        }
        held
    }
    /// 未撤銷且未過期。/ Not revoked and not expired.
    pub fn is_active(&self, now: &str) -> bool {
        self.revoked_at.is_none() && self.expires_at.as_str() > now
    }
    /// 建立時選了「不會到期」。/ Created without an expiry.
    pub fn never_expires(&self) -> bool {
        self.expires_at == crate::auth::api_tokens::NEVER
    }
    /// 到期時間（ISO，UTC）；不會到期 = None。/ The expiry as ISO UTC; None when it never expires.
    pub fn expires_iso(&self) -> Option<String> {
        (!self.never_expires()).then(|| crate::util::db_to_iso_utc_z(&self.expires_at))
    }
    /// 上次使用（沒用過 = 建立）到現在幾天。/ Whole days since it was last used (never used = since it was made).
    pub fn idle_days(&self, now: chrono::NaiveDateTime) -> Option<i64> {
        let last = crate::util::parse_db_datetime(self.last_used_at.as_deref().unwrap_or(&self.created_at))?;
        Some(now.signed_duration_since(last).num_days().max(0))
    }
    /// 不會到期、還有效、而且太久沒用：列表標出來，並提醒擁有者一次。
    /// Never expires, still live and unused for too long: flagged in lists, and its owner is told once.
    pub fn unused_too_long(&self, now: chrono::NaiveDateTime) -> bool {
        self.never_expires() && self.revoked_at.is_none() && self.idle_days(now).is_some_and(|d| d >= crate::auth::api_tokens::UNUSED_DAYS)
    }
}

const T: &str = "telepy_api_token";
const COLS: &str = "id, user_id, name, prefix, token_hash, scope, tunnel_ids, expires_at, created_at, last_used_at, last_used_ip, revoked_at, call_count, machine_tunnel_id, created_by, proxy_destinations";

pub struct NewToken<'a> {
    pub user_id: i64,
    pub name: &'a str,
    pub prefix: &'a str,
    pub token_hash: &'a str,
    pub scope: &'a str,
    pub tunnel_ids: Option<&'a [i64]>,
    pub expires_at: &'a str,
    /// 通道 token 的隧道與建立者。/ A tunnel token's tunnel and creator.
    pub machine: Option<(i64, i64)>,
    /// 裝置代理的目的地清單；None = 不限。/ The device proxy's destinations; None = anywhere.
    pub proxy_destinations: Option<&'a [crate::proxy::destinations::Dest]>,
}

/// 在呼叫的人的連線上新增一把。/ Adds one, on the caller's connection.
pub async fn create(conn: &mut SqliteConnection, new: NewToken<'_>) -> sqlx::Result<ApiToken> {
    let tunnels = new.tunnel_ids.map(|ids| serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_string()));
    let sql = format!("INSERT INTO {T} (user_id, name, prefix, token_hash, scope, tunnel_ids, expires_at, created_at, machine_tunnel_id, created_by, proxy_destinations) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {COLS}");
    sqlx::query_as(&sql)
        .bind(new.user_id)
        .bind(new.name)
        .bind(new.prefix)
        .bind(new.token_hash)
        .bind(new.scope)
        .bind(tunnels)
        .bind(new.expires_at)
        .bind(now_db())
        .bind(new.machine.map(|m| m.0))
        .bind(new.machine.map(|m| m.1))
        .bind(new.proxy_destinations.map(crate::proxy::destinations::to_db))
        .fetch_one(conn)
        .await
}

pub async fn by_id(db: &Db, id: i64) -> sqlx::Result<Option<ApiToken>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

pub async fn by_hash(db: &Db, hash: &str) -> sqlx::Result<Option<ApiToken>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE token_hash = ?")).bind(hash).fetch_optional(&db.read).await
}

/// 使用者的 token：還有效的 + 最近 30 天內撤銷 / 到期的（列表上看得到發生了什麼），新的在前。
/// A user's tokens: live ones plus those revoked / expired in the last 30 days, newest first.
pub async fn for_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<ApiToken>> {
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(30)));
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM {T} WHERE user_id = ? AND (revoked_at IS NULL OR revoked_at > ?) AND expires_at > ? ORDER BY id DESC"
    ))
    .bind(user_id)
    .bind(&since)
    .bind(&since)
    .fetch_all(&db.read)
    .await
}

/// 一條隧道的通道 token：還有效的 + 最近 30 天內撤銷 / 到期的，新的在前。
/// A tunnel's tunnel tokens: live ones plus those revoked / expired in the last 30 days, newest first.
pub async fn for_machine_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<ApiToken>> {
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(30)));
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM {T} WHERE machine_tunnel_id = ? AND (revoked_at IS NULL OR revoked_at > ?) AND expires_at > ? ORDER BY id DESC"
    ))
    .bind(tunnel_id)
    .bind(&since)
    .bind(&since)
    .fetch_all(&db.read)
    .await
}

/// 每一條隧道的通道 token（跟 `for_machine_tunnel` 同一個範圍：有效的 + 最近 30 天內撤銷 / 到期的），新的在前。
/// Every tunnel's tunnel tokens (the range of `for_machine_tunnel`: live plus revoked / expired in the last 30 days), newest first.
pub async fn all_machine(db: &Db) -> sqlx::Result<Vec<ApiToken>> {
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(30)));
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE machine_tunnel_id IS NOT NULL AND (revoked_at IS NULL OR revoked_at > ?) AND expires_at > ? ORDER BY id DESC"))
        .bind(&since)
        .bind(&since)
        .fetch_all(&db.read)
        .await
}

/// 一條隧道還有效的通道 token。/ A tunnel's live tunnel tokens.
pub async fn live_for_machine_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<ApiToken>> {
    let now = now_db();
    Ok(for_machine_tunnel(db, tunnel_id).await?.into_iter().filter(|t| t.is_active(&now)).collect())
}

pub async fn active_count(db: &Db, user_id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ?"))
        .bind(user_id)
        .bind(now_db())
        .fetch_one(&db.read)
        .await
}

pub async fn touch(db: &Db, id: i64, ip: Option<&str>) -> sqlx::Result<()> {
    // 又用了：之後再久沒用要重新提醒。/ Used again: a later long silence is a new notice.
    sqlx::query(&format!("UPDATE {T} SET last_used_at = ?, last_used_ip = COALESCE(?, last_used_ip), unused_notice_at = NULL WHERE id = ?"))
        .bind(now_db())
        .bind(ip)
        .bind(id)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// 有建立者的、還有效的通道 token（`tunnel` = 只看那一條）。/ Live tunnel tokens with a recorded creator.
pub async fn live_machine_with_creator(db: &Db, tunnel: Option<i64>) -> sqlx::Result<Vec<ApiToken>> {
    let now = now_db();
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM {T} WHERE machine_tunnel_id IS NOT NULL AND created_by IS NOT NULL AND revoked_at IS NULL AND expires_at > ? AND (? IS NULL OR machine_tunnel_id = ?) ORDER BY id"
    ))
    .bind(&now)
    .bind(tunnel)
    .bind(tunnel)
    .fetch_all(&db.read)
    .await
}

/// 換建立者（留下一個人建的通道 token＝接手），在呼叫的人的連線上；已經撤銷的、過期的留不住 = false。
/// Changes the creator (whoever keeps somebody's tunnel token takes it over), on the caller's connection; false for one that was revoked or has run out, which can't be kept.
pub async fn set_created_by(conn: &mut SqliteConnection, id: i64, user_id: i64) -> sqlx::Result<bool> {
    let sql = format!("UPDATE {T} SET created_by = ? WHERE id = ? AND revoked_at IS NULL AND expires_at > ?");
    Ok(sqlx::query(&sql).bind(user_id).bind(id).bind(now_db()).execute(conn).await?.rows_affected() == 1)
}

/// 撤銷，在呼叫的人的連線上；早就撤銷了的不動。`made_by` 有給的話，還要現在仍然算那個人建的：讀到之後被別人接過去的，就不是那個人的了，不動。回是否真的改了。
/// Revokes one, on the caller's connection; one that was revoked stays as it is. With `made_by`, only while it still counts as made by them: one that somebody took over
/// since it was read is no longer theirs and stays. Returns whether it changed anything.
pub async fn revoke(conn: &mut SqliteConnection, id: i64, made_by: Option<i64>) -> sqlx::Result<bool> {
    let sql = format!("UPDATE {T} SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL AND (?3 IS NULL OR created_by = ?3)");
    Ok(sqlx::query(&sql).bind(now_db()).bind(id).bind(made_by).execute(conn).await?.rows_affected() == 1)
}

/// 隧道刪除：從每把 token 的隧道清單拿掉（限制不會因此變成「全部」），在刪它的那個交易裡。/ A deleted tunnel leaves every token's list (which doesn't make it "every
/// tunnel"), in the transaction that deletes it.
pub async fn detach_tunnel(conn: &mut SqliteConnection, tunnel_id: i64) -> sqlx::Result<()> {
    let rows: Vec<ApiToken> = sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE tunnel_ids IS NOT NULL")).fetch_all(&mut *conn).await?;
    for t in rows {
        let ids = t.tunnel_id_list().unwrap_or_default();
        if ids.contains(&tunnel_id) {
            let rest: Vec<i64> = ids.into_iter().filter(|i| *i != tunnel_id).collect();
            sqlx::query(&format!("UPDATE {T} SET tunnel_ids = ? WHERE id = ?")).bind(serde_json::to_string(&rest).unwrap_or_else(|_| "[]".into())).bind(t.id).execute(&mut *conn).await?;
        }
    }
    Ok(())
}

/// 不會到期、還沒撤銷、擁有者仍啟用、還沒提醒過的 token（要不要提醒由 `ApiToken::unused_too_long` 決定）。
/// Never-expiring, unrevoked tokens of active users whose notice has not gone out (whether one is due is
/// `ApiToken::unused_too_long`).
pub async fn never_expiring_unnoticed(db: &Db) -> sqlx::Result<Vec<ApiToken>> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM {T} WHERE expires_at = ? AND revoked_at IS NULL AND unused_notice_at IS NULL \
         AND user_id IN (SELECT id FROM auth_user WHERE is_active = 1) ORDER BY id"
    ))
    .bind(crate::auth::api_tokens::NEVER)
    .fetch_all(&db.read)
    .await
}

pub async fn mark_unused_notice(db: &Db, id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET unused_notice_at = ? WHERE id = ?")).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

/// 例行清理：撤銷 / 過期超過 30 天的、使用者已刪除的。/ Housekeeping: long-dead tokens and tokens of deleted users.
pub async fn cleanup(db: &Db) -> sqlx::Result<u64> {
    let before = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(30)));
    let mut n = sqlx::query(&format!("DELETE FROM {T} WHERE (revoked_at IS NOT NULL AND revoked_at < ?) OR expires_at < ?"))
        .bind(&before)
        .bind(&before)
        .execute(&db.write)
        .await?
        .rows_affected();
    n = n.saturating_add(sqlx::query(&format!("DELETE FROM {T} WHERE user_id NOT IN (SELECT id FROM auth_user)")).execute(&db.write).await?.rows_affected());
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::api_tokens::NEVER;

    /// 留下一把通道 token 就是接手它；撤銷了的、剛好到期的，沒有東西可以接。/ To keep a tunnel token is to take it over; of one that was revoked, or has just run out, there is nothing to take.
    #[tokio::test]
    async fn only_a_token_that_still_works_is_taken_over() {
        let db = Db::open_memory().await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let mut conn = db.write.acquire().await.unwrap();
        let mut left = Vec::new();
        for (name, expires_at, revoked) in [("works", NEVER, false), ("revoked", NEVER, true), ("ran out", "2020-01-01 00:00:00.000000", false)] {
            let new = NewToken { user_id: 1, name, prefix: name, token_hash: name, scope: "tunnels:read", tunnel_ids: None, expires_at, machine: Some((7, 1)), proxy_destinations: None };
            let id = create(&mut conn, new).await.unwrap().id;
            assert_eq!(revoked && revoke(&mut conn, id, None).await.unwrap(), revoked);
            let taken = set_created_by(&mut conn, id, 2).await.unwrap();
            let made_by: Option<i64> = sqlx::query_scalar(&format!("SELECT created_by FROM {T} WHERE id = ?")).bind(id).fetch_one(&mut *conn).await.unwrap();
            left.push((name, taken, made_by));
        }
        assert_eq!(left, [("works", true, Some(2)), ("revoked", false, Some(1)), ("ran out", false, Some(1))]);
    }
}
