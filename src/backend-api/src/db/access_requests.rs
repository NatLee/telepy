//! 存取申請（`telepy_access_request`）與核准後的暫時授權（分享列的 `base_permission` / `permission_until`、
//! 允許帳號列的 `expires_at`）。
//! Access requests and the temporary grants an approval creates (sharing `base_permission` / `permission_until`,
//! allow-list `expires_at`).

use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct AccessRequest {
    pub id: i64,
    pub tunnel_id: i64,
    pub requester_id: i64,
    /// JSON 陣列的 username id。/ Username ids as a JSON array.
    pub username_ids: String,
    pub permission: Option<String>,
    pub duration_secs: i64,
    pub reason: String,
    /// pending / approved / denied / cancelled
    pub status: String,
    pub created_at: String,
    pub decided_by_id: Option<i64>,
    pub decided_at: Option<String>,
    pub ends_at: Option<String>,
}

impl AccessRequest {
    pub fn usernames(&self) -> Vec<i64> {
        serde_json::from_str(&self.username_ids).unwrap_or_default()
    }
}

const R: &str = "telepy_access_request";
const COLS: &str = "id, tunnel_id, requester_id, username_ids, permission, duration_secs, reason, status, created_at, decided_by_id, decided_at, ends_at";
const S: &str = "tunnels_tunnelsharing";
const A: &str = "tunnels_tunnelsharingallowedusername";

pub async fn create(db: &Db, tunnel_id: i64, requester_id: i64, username_ids: &[i64], permission: Option<&str>, duration_secs: i64, reason: &str) -> sqlx::Result<AccessRequest> {
    let id = sqlx::query(&format!(
        "INSERT INTO {R} (tunnel_id, requester_id, username_ids, permission, duration_secs, reason, status, created_at) VALUES (?, ?, ?, ?, ?, ?, 'pending', ?)"
    ))
    .bind(tunnel_id)
    .bind(requester_id)
    .bind(serde_json::to_string(username_ids).unwrap_or_else(|_| "[]".into()))
    .bind(permission)
    .bind(duration_secs)
    .bind(reason)
    .bind(now_db())
    .execute(&db.write)
    .await?
    .last_insert_rowid();
    get(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn get(db: &Db, id: i64) -> sqlx::Result<Option<AccessRequest>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {R} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

/// 這個人在這條隧道上還在等的申請。/ This user's pending request on this tunnel.
pub async fn pending_of(db: &Db, tunnel_id: i64, requester_id: i64) -> sqlx::Result<Option<AccessRequest>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {R} WHERE tunnel_id = ? AND requester_id = ? AND status = 'pending' ORDER BY id DESC LIMIT 1"))
        .bind(tunnel_id)
        .bind(requester_id)
        .fetch_optional(&db.read)
        .await
}

/// 一條隧道的申請：還在等的全部，加上最近 `recent` 筆已決定的。/ Pending ones plus the latest `recent` decided ones.
pub async fn for_tunnel(db: &Db, tunnel_id: i64, recent: i64) -> sqlx::Result<Vec<AccessRequest>> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM {R} WHERE tunnel_id = ? AND (status = 'pending' OR id IN \
         (SELECT id FROM {R} WHERE tunnel_id = ? AND status != 'pending' ORDER BY id DESC LIMIT ?)) ORDER BY id DESC"
    ))
    .bind(tunnel_id)
    .bind(tunnel_id)
    .bind(recent)
    .fetch_all(&db.read)
    .await
}

/// 某人在某隧道上最近的申請（自己看狀態用）。/ A requester's latest requests on a tunnel.
pub async fn of_requester(db: &Db, tunnel_id: i64, requester_id: i64, limit: i64) -> sqlx::Result<Vec<AccessRequest>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {R} WHERE tunnel_id = ? AND requester_id = ? ORDER BY id DESC LIMIT ?"))
        .bind(tunnel_id)
        .bind(requester_id)
        .bind(limit)
        .fetch_all(&db.read)
        .await
}

/// {tunnel_id: 等待中的申請數}。/ Pending request counts per tunnel.
pub async fn pending_counts(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT tunnel_id, COUNT(*) FROM {R} WHERE status = 'pending' GROUP BY tunnel_id"))
        .fetch_all(&db.read)
        .await?;
    Ok(rows.into_iter().collect())
}

/// 只在還是 pending 時改狀態（兩個人同時按也只有一個成功）。/ Decide only while pending (compare-and-set).
pub async fn decide(db: &Db, id: i64, status: &str, by: Option<i64>, ends_at: Option<&str>) -> sqlx::Result<bool> {
    let n = sqlx::query(&format!("UPDATE {R} SET status = ?, decided_by_id = ?, decided_at = ?, ends_at = ? WHERE id = ? AND status = 'pending'"))
        .bind(status)
        .bind(by)
        .bind(now_db())
        .bind(ends_at)
        .bind(id)
        .execute(&db.write)
        .await?
        .rows_affected();
    Ok(n == 1)
}

/// 分享結束時，他在這條隧道上還在等的申請一併取消。/ Cancel pending requests when the share ends.
pub async fn cancel_pending_of(db: &Db, tunnel_id: i64, requester_id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {R} SET status = 'cancelled', decided_at = ? WHERE tunnel_id = ? AND requester_id = ? AND status = 'pending'"))
        .bind(now_db())
        .bind(tunnel_id)
        .bind(requester_id)
        .execute(&db.write)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- temporary grants

/// 分享列上的暫時權限：(base_permission, permission_until)。/ The temporary raise on a share, if any.
pub async fn raise_of(db: &Db, sharing_id: i64) -> sqlx::Result<Option<(String, String)>> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(&format!("SELECT base_permission, permission_until FROM {S} WHERE id = ?"))
        .bind(sharing_id)
        .fetch_optional(&db.read)
        .await?;
    Ok(row.and_then(|(b, u)| b.zip(u)))
}

/// 允許帳號各自的期限（只列暫時的）：{username_id: expires_at}。/ Ends of temporary accounts on a share.
pub async fn username_ends(db: &Db, sharing_id: i64) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("SELECT reverse_server_username_id, expires_at FROM {A} WHERE tunnel_sharing_id = ? AND expires_at IS NOT NULL"))
        .bind(sharing_id)
        .fetch_all(&db.read)
        .await?;
    Ok(rows.into_iter().collect())
}
