//! 機器 token 的身分（`telepy_machine_identity`）：每把機器 token 一個不能登入的 `auth_user` 列，綁一條隧道、
//! 一個 OS 帳號。權限不走分享表：`permissions::effective_for` 看到這種身分就直接回「自己那條隧道 = VIEW、其他 = 沒有」，
//! 所以就算有人硬塞一筆分享或把它加進群組，也拿不到別的隧道或更高的權限。
//! The identity behind a machine token: one non-login `auth_user` row per token, bound to one tunnel and one OS
//! account. Its access does not come from the sharing tables: `permissions::effective_for` answers VIEW on its own
//! tunnel and nothing anywhere else, so a share or a group membership forced onto it grants nothing.

use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct Machine {
    pub user_id: i64,
    pub tunnel_id: i64,
    /// 只能用這個 OS 帳號登入裝置。/ The one OS account it may log in to the device as.
    pub account: String,
    pub created_by: Option<i64>,
    pub created_at: String,
}

const T: &str = "telepy_machine_identity";
const COLS: &str = "user_id, tunnel_id, account, created_by, created_at";

/// 不是人的 user id（清單 / 計數排除用的子查詢）。/ The subquery that leaves machine identities out of lists and counts.
pub const NOT_A_PERSON: &str = "SELECT user_id FROM telepy_machine_identity";

pub async fn by_user(db: &Db, user_id: i64) -> sqlx::Result<Option<Machine>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE user_id = ?")).bind(user_id).fetch_optional(&db.read).await
}

pub async fn is_machine(db: &Db, user_id: i64) -> sqlx::Result<bool> {
    Ok(by_user(db, user_id).await?.is_some())
}

/// 這些 id 裡哪些是機器身分。/ Which of these ids are machine identities.
pub async fn among(db: &Db, ids: &[i64]) -> sqlx::Result<Vec<i64>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    sqlx::query_scalar(&format!("SELECT user_id FROM {T} WHERE user_id IN ({list})")).fetch_all(&db.read).await
}

/// 建立身分：一個不能登入的帳號（密碼不可用、沒有 email、永遠不是管理員）+ 這張表的一列。
/// Create an identity: an account nobody can sign in to (unusable password, no email, never an administrator) plus its row here.
pub async fn create(db: &Db, tunnel_id: i64, account: &str, created_by: i64) -> sqlx::Result<Machine> {
    let now = now_db();
    let username = format!("machine:{tunnel_id}:{}", crate::util::random_alnum(8));
    let mut tx = db.write.begin().await?;
    let user_id = sqlx::query(
        "INSERT INTO auth_user (password, last_login, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) \
         VALUES (?, NULL, 0, ?, '', '', 0, 1, ?, '')",
    )
    .bind(crate::auth::password::unusable_password())
    .bind(&username)
    .bind(&now)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    sqlx::query(&format!("INSERT INTO {T} (user_id, tunnel_id, account, created_by, created_at) VALUES (?, ?, ?, ?, ?)"))
        .bind(user_id)
        .bind(tunnel_id)
        .bind(account)
        .bind(created_by)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(by_user(db, user_id).await?.expect("machine identity just inserted"))
}

/// 停用身分（token 撤銷 / 隧道刪除）：帳號設成停用，所以它開的 session 會被重新檢查關掉。列留著，稽核紀錄還要用它的名字。
/// Retire an identity (its token was revoked or its tunnel deleted): the account is deactivated, so the recheck ends
/// its sessions. The rows stay: audit records still show its name.
pub async fn retire(db: &Db, user_id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE auth_user SET is_active = 0 WHERE id = ? AND id IN (SELECT user_id FROM {T})")).bind(user_id).execute(&db.write).await?;
    Ok(())
}

/// 例行清理：token 列已經不在（撤銷 / 到期 30 天後被清掉）的身分連同帳號一起刪。
/// Housekeeping: identities whose token row is gone (cleaned 30 days after it was revoked or expired) go, account included.
pub async fn cleanup(db: &Db) -> sqlx::Result<u64> {
    let gone = "user_id NOT IN (SELECT user_id FROM telepy_api_token)";
    let mut tx = db.write.begin().await?;
    sqlx::query(&format!("DELETE FROM auth_user WHERE id IN (SELECT user_id FROM {T} WHERE {gone})")).execute(&mut *tx).await?;
    let n = sqlx::query(&format!("DELETE FROM {T} WHERE {gone}")).execute(&mut *tx).await?.rows_affected();
    tx.commit().await?;
    Ok(n)
}
