//! 通道 token 的身分（`telepy_machine_identity`）：每把通道 token 一個不能登入的 `auth_user` 列，綁一條隧道、
//! 一個 OS 帳號。權限不走分享表：`permissions::effective_for` 看到這種身分就直接回「自己那條隧道 = VIEW、其他 = 沒有」，
//! 所以就算有人硬塞一筆分享或把它加進群組，也拿不到別的隧道或更高的權限。
//! The identity behind a tunnel token: one non-login `auth_user` row per token, bound to one tunnel and one OS
//! account. Its access does not come from the sharing tables: `permissions::effective_for` answers VIEW on its own
//! tunnel and nothing anywhere else, so a share or a group membership forced onto it grants nothing.

use sqlx::{FromRow, SqliteConnection};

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

/// 機器身分的顯示名稱（= 它的帳號名稱）：`通道/token 名稱`，日誌、即時連線、AI 活動都看得懂；太長就截短。純函式。
/// A machine identity's shown name (its username): `tunnel/token name`, readable in logs, live sessions and the agent
/// activity; cut when too long. Pure.
pub fn base_name(tunnel: &str, token: &str) -> String {
    let t: String = tunnel.chars().take(60).collect();
    let k: String = token.chars().take(80).collect();
    format!("{t}/{k}")
}

/// 第 n 個候選名稱（撞名時加 ` #2`、` #3`…）。純函式。/ The n-th candidate (` #2`, ` #3`… on a clash). Pure.
pub fn candidate(base: &str, n: u32) -> String {
    if n <= 1 { base.to_string() } else { format!("{base} #{n}") }
}

/// 還沒被用掉的名稱（人或別的機器）。/ A name nobody (person or machine) has taken yet.
async fn free_name(conn: &mut SqliteConnection, base: &str, except: Option<i64>) -> sqlx::Result<String> {
    for n in 1..1000 {
        let name = candidate(base, n);
        let taken: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM auth_user WHERE username = ? AND id != ?").bind(&name).bind(except.unwrap_or(0)).fetch_one(&mut *conn).await?;
        if taken == 0 {
            return Ok(name);
        }
    }
    Ok(format!("{base} #{}", crate::util::random_alnum(6)))
}

/// 建立身分：一個不能登入的帳號（密碼不可用、沒有 email、永遠不是管理員）+ 這張表的一列；在呼叫的人開的寫入交易裡。
/// Creates an identity: an account nobody can sign in to (unusable password, no email, never an administrator) plus its row here, in the write transaction of the caller.
pub async fn create(conn: &mut SqliteConnection, tunnel_id: i64, account: &str, created_by: i64, label: &str) -> sqlx::Result<Machine> {
    let now = now_db();
    let username = free_name(conn, label, None).await?;
    let user_id = sqlx::query(
        "INSERT INTO auth_user (password, last_login, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) \
         VALUES (?, NULL, 0, ?, '', '', 0, 1, ?, '')",
    )
    .bind(crate::auth::password::unusable_password())
    .bind(&username)
    .bind(&now)
    .execute(&mut *conn)
    .await?
    .last_insert_rowid();
    sqlx::query_as(&format!("INSERT INTO {T} (user_id, tunnel_id, account, created_by, created_at) VALUES (?, ?, ?, ?, ?) RETURNING {COLS}"))
        .bind(user_id)
        .bind(tunnel_id)
        .bind(account)
        .bind(created_by)
        .bind(&now)
        .fetch_one(conn)
        .await
}

/// 停用身分（token 撤銷 / 隧道刪除），跟撤銷在同一個交易裡：帳號設成停用，所以它開的 session 會被重新檢查關掉。列留著，稽核紀錄還要用它的名字。
/// Retire an identity (its token was revoked or its tunnel deleted), in the transaction of the revoking: the account is
/// deactivated, so the recheck ends its sessions. The rows stay: audit records still show its name.
pub async fn retire(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE auth_user SET is_active = 0 WHERE id = ? AND id IN (SELECT user_id FROM {T})")).bind(user_id).execute(conn).await?;
    Ok(())
}

/// 例行清理：token 列已經不在（撤銷 / 到期 30 天後被清掉）的身分連同帳號一起刪。
/// Housekeeping: identities whose token row is gone (cleaned 30 days after it was revoked or expired) go, account included.
/// 舊版建立的身分叫 `machine:<通道>:<亂碼>`：改成看得懂的 `通道/token 名稱`（例行清理時順便做）。
/// Identities made by an earlier version are called `machine:<tunnel>:<random>`: give them the readable `tunnel/token
/// name` (done with the housekeeping).
pub async fn tidy_names(db: &Db) -> sqlx::Result<u64> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT u.id, COALESCE(t.host_friendly_name, '#' || m.tunnel_id), k.name FROM telepy_machine_identity m \
         JOIN auth_user u ON u.id = m.user_id JOIN telepy_api_token k ON k.user_id = m.user_id \
         LEFT JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = m.tunnel_id WHERE u.username LIKE 'machine:%'",
    )
    .fetch_all(&db.read)
    .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let mut n: u64 = 0;
    let mut tx = db.begin_write().await?;
    for (id, tunnel, token) in rows {
        let name = free_name(&mut tx, &base_name(&tunnel, &token), Some(id)).await?;
        n = n.saturating_add(sqlx::query("UPDATE auth_user SET username = ? WHERE id = ?").bind(&name).bind(id).execute(&mut *tx).await?.rows_affected());
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn cleanup(db: &Db) -> sqlx::Result<u64> {
    tidy_names(db).await?;
    let gone = "user_id NOT IN (SELECT user_id FROM telepy_api_token)";
    let mut tx = db.begin_write().await?;
    sqlx::query(&format!("DELETE FROM auth_user WHERE id IN (SELECT user_id FROM {T} WHERE {gone})")).execute(&mut *tx).await?;
    let n = sqlx::query(&format!("DELETE FROM {T} WHERE {gone}")).execute(&mut *tx).await?.rows_affected();
    tx.commit().await?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_as_tunnel_and_token() {
        assert_eq!(base_name("hd-dev", "nightly backup"), "hd-dev/nightly backup");
        assert_eq!(candidate("hd-dev/ci", 1), "hd-dev/ci");
        assert_eq!(candidate("hd-dev/ci", 3), "hd-dev/ci #3");
        assert_eq!(base_name(&"t".repeat(80), &"k".repeat(120)).chars().count(), 60 + 1 + 80, "fits auth_user.username (150)");
    }
}
