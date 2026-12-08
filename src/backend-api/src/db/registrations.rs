//! 自己註冊、等管理員核准的帳號（`telepy_registration`）。帳號本身是停用的 `auth_user`；核准 = 啟用並刪這一列，
//! 拒絕 = 標成 declined，7 天後連帳號一起刪（`purge_declined`）。
//! Self-registered accounts waiting for an administrator (`telepy_registration`). The account itself is a disabled
//! `auth_user`; approving enables it and drops the row, declining marks it declined, and 7 days later the account goes
//! with it (`purge_declined`).

use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

const T: &str = "telepy_registration";
/// 被拒絕的申請留幾天（這段時間同一個名稱不能再申請，本人登入看得到「已拒絕」）。/ Days a declined request is kept.
pub const DECLINED_KEEP_DAYS: i64 = 7;
/// 同時最多幾個等待核准的申請。/ The most requests waiting at once.
pub const MAX_PENDING: i64 = 100;

#[derive(Debug, Clone, FromRow)]
pub struct Registration {
    pub user_id: i64,
    /// password | google
    pub method: String,
    pub email: String,
    pub note: String,
    pub ip: Option<String>,
    pub requested_at: String,
    /// pending | declined
    pub status: String,
    pub decided_by: Option<i64>,
    pub decided_at: Option<String>,
    pub reason: String,
}

impl Registration {
    pub fn pending(&self) -> bool {
        self.status == "pending"
    }
}

pub async fn create(db: &Db, user_id: i64, method: &str, email: &str, note: &str, ip: Option<&str>) -> sqlx::Result<()> {
    sqlx::query(&format!("INSERT INTO {T} (user_id, method, email, note, ip, requested_at) VALUES (?, ?, ?, ?, ?, ?)"))
        .bind(user_id)
        .bind(method)
        .bind(email)
        .bind(note)
        .bind(ip)
        .bind(now_db())
        .execute(&db.write)
        .await?;
    Ok(())
}

pub async fn get(db: &Db, user_id: i64) -> sqlx::Result<Option<Registration>> {
    sqlx::query_as(&format!("SELECT * FROM {T} WHERE user_id = ?")).bind(user_id).fetch_optional(&db.read).await
}

pub async fn all(db: &Db) -> sqlx::Result<Vec<Registration>> {
    sqlx::query_as(&format!("SELECT * FROM {T} ORDER BY requested_at DESC")).fetch_all(&db.read).await
}

pub async fn pending_count(db: &Db) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE status = 'pending'")).fetch_one(&db.read).await
}

/// 每個帳號的申請狀態（使用者清單用）。/ Each account's request status, for the user list.
pub async fn statuses(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("SELECT user_id, status FROM {T}")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

/// 核准：刪掉申請列（帳號由呼叫端啟用）。只有還在等的才算，回傳是否真的核准了。/ Approve a pending request.
pub async fn approve(db: &Db, user_id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query(&format!("DELETE FROM {T} WHERE user_id = ? AND status = 'pending'")).bind(user_id).execute(&db.write).await?.rows_affected() == 1)
}

/// 拒絕：還在等的才算。/ Decline a pending request.
pub async fn decline(db: &Db, user_id: i64, by: i64, reason: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query(&format!("UPDATE {T} SET status = 'declined', decided_by = ?, decided_at = ?, reason = ? WHERE user_id = ? AND status = 'pending'"))
        .bind(by)
        .bind(now_db())
        .bind(reason)
        .bind(user_id)
        .execute(&db.write)
        .await?
        .rows_affected()
        == 1)
}

/// 刪掉拒絕超過 7 天的帳號（還停用著的才刪；被管理員另外啟用的只刪申請列）。回傳刪了幾個帳號。
/// Delete accounts declined more than 7 days ago (only while still disabled; an account an admin enabled anyway just
/// loses the request row). Returns how many accounts went.
pub async fn purge_declined(db: &Db, cutoff: &str) -> sqlx::Result<u64> {
    let ids: Vec<i64> = sqlx::query_scalar(&format!(
        "SELECT r.user_id FROM {T} r JOIN auth_user u ON u.id = r.user_id WHERE r.status = 'declined' AND r.decided_at < ? AND u.is_active = 0"
    ))
    .bind(cutoff)
    .fetch_all(&db.read)
    .await?;
    let mut tx = db.write.begin().await?;
    for id in &ids {
        for table in ["social_account", "user_management_usersettings", "telepy_google_invite", "telepy_password_link", "telepy_account_pending"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE user_id = ?")).bind(id).execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM auth_user WHERE id = ? AND is_active = 0").bind(id).execute(&mut *tx).await?;
    }
    sqlx::query(&format!("DELETE FROM {T} WHERE status = 'declined' AND decided_at < ?")).bind(cutoff).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(ids.len() as u64)
}
