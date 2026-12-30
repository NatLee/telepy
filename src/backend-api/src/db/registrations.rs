//! 自己註冊、等管理員核准的帳號（`telepy_registration`）。帳號本身是停用的 `auth_user`；核准 = 啟用並刪這一列，
//! 拒絕 = 標成 declined，7 天後連帳號一起刪（`purge_declined`）。
//! Self-registered accounts waiting for an administrator (`telepy_registration`). The account itself is a disabled
//! `auth_user`; approving enables it and drops the row, declining marks it declined, and 7 days later the account goes
//! with it (`purge_declined`).

use sqlx::{FromRow, SqliteConnection};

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

/// 一筆申請：停用的帳號、（Google 的話）它的 Google 連結、申請列，三樣在同一個交易裡——要嘛都有，要嘛都沒有。
/// 以前是先建一個啟用的帳號再另外停用它，中間出錯（或剛好有人在那一瞬間登入）就有一個沒經過核准的可用帳號。
/// 伺服器上還沒有任何帳號時，第一位照舊直接啟用、不留申請（回來的帳號 `is_active` 是 true，呼叫端照「開放」處理）。
/// A sign-up request: the disabled account, its Google link (for a Google sign-up) and the request row, in one
/// transaction — all of them or none. The account used to be created enabled and switched off in a second step, so
/// a failure in between (or a sign-in landing in that instant) left a usable account nobody had approved. On a server
/// without any account the first one is still active and files no request (the returned account's `is_active` is
/// true; the caller treats it as open registration).
pub async fn create_account(db: &Db, new: super::users::NewUser<'_>, method: &str, google_sub: Option<&str>, note: &str, ip: Option<&str>) -> sqlx::Result<super::users::User> {
    let mut tx = db.begin_write().await?;
    let (id, first) = super::users::insert(&mut tx, &new, false).await?;
    if let Some(sub) = google_sub {
        sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES ('google', ?, ?)").bind(sub).bind(id).execute(&mut *tx).await?;
    }
    if !first {
        sqlx::query(&format!("INSERT INTO {T} (user_id, method, email, note, ip, requested_at) VALUES (?, ?, ?, ?, ?, ?)"))
            .bind(id)
            .bind(method)
            .bind(new.email)
            .bind(note)
            .bind(ip)
            .bind(now_db())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    super::users::by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// 管理員直接啟用了這個帳號（使用者清單的開關，不是核准）：申請不論在等還是被拒絕都結束了，回傳它原本的狀態。
/// 留著的話，清單還說它在等；被拒絕的那種更糟——帳號用過之後再被停用，7 天清理會把它整個刪掉。
/// An administrator enabled the account directly (the user list's switch, not Approve): the request is over whether
/// it was waiting or declined; returns what it was. Left behind, the list kept saying it waits, and a declined one
/// was worse: once used and disabled again, the 7-day purge deleted the whole account.
pub async fn forget(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(&format!("DELETE FROM {T} WHERE user_id = ? RETURNING status")).bind(user_id).fetch_optional(conn).await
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
pub async fn approve(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query(&format!("DELETE FROM {T} WHERE user_id = ? AND status = 'pending'")).bind(user_id).execute(conn).await?.rows_affected() == 1)
}

/// 拒絕：還在等的才算。/ Decline a pending request.
pub async fn decline(conn: &mut SqliteConnection, user_id: i64, by: i64, reason: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query(&format!("UPDATE {T} SET status = 'declined', decided_by = ?, decided_at = ?, reason = ? WHERE user_id = ? AND status = 'pending'"))
        .bind(by)
        .bind(now_db())
        .bind(reason)
        .bind(user_id)
        .execute(conn)
        .await?
        .rows_affected()
        == 1)
}

/// 申請帶著申請人的來源位址（個資）。等超過保留期（90 天，`db::retention`）還沒人處理的申請留著，位址清掉——
/// 其他帶位址的紀錄都只留這麼久，一筆沒人理的申請不該是例外。回傳清了幾筆。
/// A request carries where it came from (personal data). One still undecided after the retention period (90 days,
/// `db::retention`) stays, without its address: every other record with an address is kept that long, and a request
/// nobody got to should not be the exception. Returns how many were cleared.
pub async fn forget_addresses(db: &Db, cutoff: &str) -> sqlx::Result<u64> {
    Ok(sqlx::query(&format!("UPDATE {T} SET ip = NULL WHERE ip IS NOT NULL AND requested_at < ?")).bind(cutoff).execute(&db.write).await?.rows_affected())
}

/// 刪掉拒絕超過 7 天的帳號（還停用著的才刪；被管理員另外啟用的只刪申請列）。回傳刪了哪幾個帳號。
/// Delete accounts declined more than 7 days ago (only while still disabled; an account an admin enabled anyway just
/// loses the request row). Returns the names of the accounts that went.
pub async fn purge_declined(db: &Db, cutoff: &str) -> sqlx::Result<Vec<String>> {
    let mut tx = db.begin_write().await?;
    // 在同一個交易裡挑、刪：只刪還停用著、而且從來沒登入過的帳號；帳號真的刪掉了才清它的其他列。
    // Picked and deleted in one transaction: only accounts still disabled that never signed in, and an account's other
    // rows go only once the account itself did.
    let declined: Vec<(i64, String)> = sqlx::query_as(&format!(
        "SELECT r.user_id, u.username FROM {T} r JOIN auth_user u ON u.id = r.user_id WHERE r.status = 'declined' AND r.decided_at < ? AND u.is_active = 0 AND u.last_login IS NULL"
    ))
    .bind(cutoff)
    .fetch_all(&mut *tx)
    .await?;
    let mut gone = Vec::new();
    for (id, name) in declined {
        if sqlx::query("DELETE FROM auth_user WHERE id = ? AND is_active = 0 AND last_login IS NULL").bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
            continue;
        }
        gone.push(name);
        for table in ["social_account", "user_management_usersettings", "telepy_google_invite", "telepy_password_link", "telepy_account_pending"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE user_id = ?")).bind(id).execute(&mut *tx).await?;
        }
    }
    sqlx::query(&format!("DELETE FROM {T} WHERE status = 'declined' AND decided_at < ?")).bind(cutoff).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(gone)
}
