//! 密碼重設連結與臨時密碼的狀態。連結只存祕密的 SHA-256；一個帳號同時最多一條有效連結。
//! Password reset links and the temporary-password state. Links store only the secret's SHA-256; an account has at
//! most one live link at a time.

use std::collections::HashMap;

use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::util::now_db;

const LINK: &str = "telepy_password_link";
const PENDING: &str = "telepy_account_pending";

#[derive(Debug, Clone, FromRow)]
pub struct LinkRow {
    pub id: i64,
    pub user_id: i64,
    pub token_hash: String,
    /// 誰發的；NULL = 伺服器指令。/ Who issued it; NULL = the server command.
    pub created_by: Option<i64>,
    pub created_at: String,
    pub expires_at: String,
    pub used_at: Option<String>,
    pub revoked_at: Option<String>,
}

impl LinkRow {
    /// 還能用：沒用過、沒撤銷、沒過期。/ Still usable: unused, not revoked, not expired.
    pub fn live(&self, now: &str) -> bool {
        self.used_at.is_none() && self.revoked_at.is_none() && self.expires_at.as_str() > now
    }
}

/// 臨時密碼留下的待辦：先換密碼、再重新設定第二因素。/ What a temporary password leaves to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, FromRow)]
pub struct Pending {
    pub must_change_password: bool,
    pub reenroll_factor: bool,
}

/// 發一條新連結（同一個帳號之前的有效連結一併撤銷），回傳新列的 id。
/// Issue a new link (the account's earlier live links are revoked in the same transaction); returns its id.
pub async fn create_link(db: &Db, user_id: i64, token_hash: &str, created_by: Option<i64>, expires_at: &str) -> sqlx::Result<i64> {
    let now = now_db();
    let mut tx = db.write.begin().await?;
    sqlx::query(&format!("UPDATE {LINK} SET revoked_at = ? WHERE user_id = ? AND used_at IS NULL AND revoked_at IS NULL"))
        .bind(&now)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    let id = sqlx::query(&format!("INSERT INTO {LINK} (user_id, token_hash, created_by, created_at, expires_at) VALUES (?, ?, ?, ?, ?)"))
        .bind(user_id)
        .bind(token_hash)
        .bind(created_by)
        .bind(&now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    tx.commit().await?;
    Ok(id)
}

pub async fn link_by_hash(db: &Db, token_hash: &str) -> sqlx::Result<Option<LinkRow>> {
    sqlx::query_as(&format!("SELECT * FROM {LINK} WHERE token_hash = ?")).bind(token_hash).fetch_optional(&db.read).await
}

/// 這個帳號目前的有效連結（最新的一條）。/ The account's live link, if any.
pub async fn live_link(db: &Db, user_id: i64) -> sqlx::Result<Option<LinkRow>> {
    sqlx::query_as(&format!(
        "SELECT * FROM {LINK} WHERE user_id = ? AND used_at IS NULL AND revoked_at IS NULL AND expires_at > ? ORDER BY id DESC LIMIT 1"
    ))
    .bind(user_id)
    .bind(now_db())
    .fetch_optional(&db.read)
    .await
}

/// 撤銷這個帳號所有還沒用掉的連結，回傳撤了幾條（過期的也算進去，無妨）。/ Revoke the account's unused links.
pub async fn revoke_links(db: &Db, user_id: i64) -> sqlx::Result<u64> {
    let mut conn = db.write.acquire().await?;
    revoke_links_on(&mut conn, user_id).await
}

async fn revoke_links_on(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query(&format!("UPDATE {LINK} SET revoked_at = ? WHERE user_id = ? AND used_at IS NULL AND revoked_at IS NULL"))
        .bind(now_db())
        .bind(user_id)
        .execute(&mut *conn)
        .await?
        .rows_affected())
}

// ---------------------------------------------------------------- 換密碼：一次寫完 / password writes, all or nothing
//
// 換密碼從來不只是一個 UPDATE：連結要作廢、「先換密碼」的待辦要結束、臨時密碼還要清掉第二因素並記下待辦。這些分開寫的話，
// 中間斷掉（磁碟滿、程序被殺）會留下半套：連結用掉了密碼卻沒換；或是臨時密碼已經生效，卻沒有「一定要換」也沒有期限。
// 所以每一種換法都是一個交易。
// Changing a password is never one UPDATE: a link is used up, the "replace it first" to-do ends, a temporary password
// also clears the second factors and files that to-do. Written separately, a stop in between (a full disk, a killed
// process) left half of it: a spent link and the old password, or a temporary password in force with neither "must be
// replaced" nor an end date. So each way of changing it is one transaction.

/// 用連結換密碼：用掉連結（compare-and-set：同時兩個請求只有一個成功）、寫新密碼、結束「先換密碼」。連結已經不能用
/// （用過、撤銷、過期）= None，什麼都沒寫；否則回傳有沒有結束一項待辦。
/// Redeem a link: use it up (compare-and-set, so one of two racing requests wins), write the password, end "replace it
/// first". None when the link is no longer usable (nothing written); otherwise whether a to-do ended.
pub async fn redeem_link(db: &Db, link_id: i64, user_id: i64, password_hash: &str) -> sqlx::Result<Option<bool>> {
    let now = now_db();
    let mut tx = db.write.begin().await?;
    let used = sqlx::query(&format!("UPDATE {LINK} SET used_at = ? WHERE id = ? AND user_id = ? AND used_at IS NULL AND revoked_at IS NULL AND expires_at > ?"))
        .bind(&now)
        .bind(link_id)
        .bind(user_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if used != 1 {
        return Ok(None);
    }
    super::users::set_password_on(&mut tx, user_id, password_hash).await?;
    let cleared = clear_pending_on(&mut tx, user_id, true, false).await?;
    tx.commit().await?;
    Ok(Some(cleared))
}

/// 本人換密碼：寫新密碼、舊的重設連結作廢、結束「先換密碼」。回傳有沒有結束一項待辦。
/// The person changes their own password: write it, revoke older reset links, end "replace it first". Returns whether
/// a to-do ended.
pub async fn change_password(db: &Db, user_id: i64, password_hash: &str) -> sqlx::Result<bool> {
    let mut tx = db.write.begin().await?;
    super::users::set_password_on(&mut tx, user_id, password_hash).await?;
    revoke_links_on(&mut tx, user_id).await?;
    let cleared = clear_pending_on(&mut tx, user_id, true, false).await?;
    tx.commit().await?;
    Ok(cleared)
}

/// 臨時密碼：寫密碼、清掉所有第二因素、連結作廢、記下待辦（先換密碼；`reenroll_factor` = 原本有第二因素，換完要重設）。
/// 待辦列的 `set_at` 也是 7 天期限的起點，所以它跟密碼一定同時出現。
/// A temporary password: write it, clear every second factor, revoke links, file the to-do (replace it first;
/// `reenroll_factor` = the account had a second factor and sets one up again afterwards). The to-do's `set_at` is also
/// where the 7 days count from, so it never exists without the password or the other way round.
pub async fn set_temporary_password(db: &Db, user_id: i64, password_hash: &str, reenroll_factor: bool, set_by: Option<i64>) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    super::users::set_password_on(&mut tx, user_id, password_hash).await?;
    super::mfa::reset_on(&mut tx, user_id).await?;
    revoke_links_on(&mut tx, user_id).await?;
    set_pending_on(&mut tx, user_id, Pending { must_change_password: true, reenroll_factor }, set_by).await?;
    tx.commit().await
}

/// 管理員建立一個用臨時密碼登入的帳號：帳號與「先換密碼」的待辦一起出現。
/// An administrator creates an account that signs in with a temporary password: the account and its "replace it
/// first" to-do appear together.
pub async fn create_account_with_temporary(db: &Db, new: super::users::NewUser<'_>, set_by: Option<i64>) -> sqlx::Result<super::users::User> {
    let mut tx = db.write.begin().await?;
    let (id, _) = super::users::insert(&mut tx, &new, true).await?;
    set_pending_on(&mut tx, id, Pending { must_change_password: true, reenroll_factor: false }, set_by).await?;
    tx.commit().await?;
    super::users::by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// 結束超過 30 天的連結（用掉、撤銷或過期）。/ Links that ended more than 30 days ago.
pub async fn purge_links(db: &Db, cutoff: &str) -> sqlx::Result<u64> {
    Ok(sqlx::query(&format!("DELETE FROM {LINK} WHERE COALESCE(used_at, revoked_at, expires_at) < ? AND (used_at IS NOT NULL OR revoked_at IS NOT NULL OR expires_at < ?)"))
        .bind(cutoff)
        .bind(cutoff)
        .execute(&db.write)
        .await?
        .rows_affected())
}

/// 還沒換掉的臨時密碼是什麼時候設的（沒有臨時密碼 = None）。期限從這裡算（`api::passwords::temporary_until`）。
/// When the temporary password still waiting to be replaced was set (None without one). Its lifetime counts from
/// here (`api::passwords::temporary_until`).
pub async fn temporary_set_at(db: &Db, user_id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(&format!("SELECT set_at FROM {PENDING} WHERE user_id = ? AND must_change_password = 1")).bind(user_id).fetch_optional(&db.read).await
}

/// 所有待辦（整張表，很小；`api::passwords::pending_map` 快取它）。/ Every pending row (a small table, cached by the caller).
pub async fn pending_all(db: &Db) -> sqlx::Result<HashMap<i64, Pending>> {
    let rows: Vec<(i64, bool, bool)> = sqlx::query_as(&format!("SELECT user_id, must_change_password, reenroll_factor FROM {PENDING}")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().map(|(id, p, f)| (id, Pending { must_change_password: p, reenroll_factor: f })).collect())
}

async fn set_pending_on(conn: &mut SqliteConnection, user_id: i64, pending: Pending, set_by: Option<i64>) -> sqlx::Result<()> {
    if !pending.must_change_password && !pending.reenroll_factor {
        sqlx::query(&format!("DELETE FROM {PENDING} WHERE user_id = ?")).bind(user_id).execute(&mut *conn).await?;
        return Ok(());
    }
    // 還沒重新設定兩步驟，就一直欠著：再給一次臨時密碼時，第二因素早就被上一次拿掉了，看起來像本來就沒有。
    // Two-step sign-in not set up again yet stays owed: by the next temporary password the factors are long gone (the last
    // one removed them), so it looks as if there never were any.
    sqlx::query(&format!(
        "INSERT INTO {PENDING} (user_id, must_change_password, reenroll_factor, set_by, set_at) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(user_id) DO UPDATE SET must_change_password = excluded.must_change_password, \
         reenroll_factor = MAX(reenroll_factor, excluded.reenroll_factor), set_by = excluded.set_by, set_at = excluded.set_at"
    ))
    .bind(user_id)
    .bind(pending.must_change_password)
    .bind(pending.reenroll_factor)
    .bind(set_by)
    .bind(now_db())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 清掉一項待辦（另一項留著；兩項都沒了就刪列）。回傳是否真的改了。/ Clear one item; the row goes when both are clear.
pub async fn clear_pending(db: &Db, user_id: i64, password: bool, factor: bool) -> sqlx::Result<bool> {
    let mut tx = db.write.begin().await?;
    let changed = clear_pending_on(&mut tx, user_id, password, factor).await?;
    tx.commit().await?;
    Ok(changed)
}

async fn clear_pending_on(conn: &mut SqliteConnection, user_id: i64, password: bool, factor: bool) -> sqlx::Result<bool> {
    let mut changed: u64 = 0;
    if password {
        changed = changed.saturating_add(sqlx::query(&format!("UPDATE {PENDING} SET must_change_password = 0 WHERE user_id = ? AND must_change_password = 1")).bind(user_id).execute(&mut *conn).await?.rows_affected());
    }
    if factor {
        changed = changed.saturating_add(sqlx::query(&format!("UPDATE {PENDING} SET reenroll_factor = 0 WHERE user_id = ? AND reenroll_factor = 1")).bind(user_id).execute(&mut *conn).await?.rows_affected());
    }
    sqlx::query(&format!("DELETE FROM {PENDING} WHERE user_id = ? AND must_change_password = 0 AND reenroll_factor = 0")).bind(user_id).execute(&mut *conn).await?;
    Ok(changed > 0)
}

/// 帳號連到哪個單一登入提供者（第一個；沒有 = None）。/ The SSO provider the account is linked to, if any.
pub async fn sso_provider_of(db: &Db, user_id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT p.name FROM social_account s JOIN telepy_oidc_provider p ON s.provider = 'oidc:' || p.id WHERE s.user_id = ? ORDER BY s.id LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&db.read)
    .await
}

// ---------------------------------------------------------------- Google invites

/// 管理員建立、等第一次 Google 登入的帳號。/ An account an admin created for its first Google sign-in.
#[derive(Debug, Clone, FromRow)]
pub struct GoogleInvite {
    pub user_id: i64,
    pub email: String,
    pub created_by: Option<i64>,
    pub created_at: String,
}

pub async fn create_google_invite(db: &Db, user_id: i64, email: &str, created_by: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO telepy_google_invite (user_id, email, created_by, created_at) VALUES (?, ?, ?, ?)")
        .bind(user_id)
        .bind(email)
        .bind(created_by)
        .bind(now_db())
        .execute(&db.write)
        .await?;
    Ok(())
}

/// 用 email 找邀請（不分大小寫，完整比對）。/ The invite for this email (whole value, case-insensitive).
pub async fn google_invite_by_email(db: &Db, email: &str) -> sqlx::Result<Option<GoogleInvite>> {
    sqlx::query_as("SELECT * FROM telepy_google_invite WHERE lower(email) = lower(?)").bind(email).fetch_optional(&db.read).await
}

pub async fn google_invite_for(db: &Db, user_id: i64) -> sqlx::Result<Option<GoogleInvite>> {
    sqlx::query_as("SELECT * FROM telepy_google_invite WHERE user_id = ?").bind(user_id).fetch_optional(&db.read).await
}

pub async fn google_invites(db: &Db) -> sqlx::Result<HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT user_id, email FROM telepy_google_invite").fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

pub async fn delete_google_invite(db: &Db, user_id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM telepy_google_invite WHERE user_id = ?").bind(user_id).execute(&db.write).await?.rows_affected() > 0)
}

/// 每個帳號是否有還能用的設定連結（使用者清單用）。/ Which accounts have a live link (for the user list).
pub async fn live_link_users(db: &Db) -> sqlx::Result<std::collections::HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar(&format!("SELECT DISTINCT user_id FROM {LINK} WHERE used_at IS NULL AND revoked_at IS NULL AND expires_at > ?"))
        .bind(now_db())
        .fetch_all(&db.read)
        .await?;
    Ok(ids.into_iter().collect())
}
