//! 分享（TunnelSharing）與允許的目標使用者名稱（TunnelSharingAllowedUsername）。

use std::collections::{HashMap, HashSet};

use sqlx::FromRow;

use super::features::LABEL;
use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct Sharing {
    pub id: i64,
    pub tunnel_id: i64,
    pub shared_by_id: i64,
    pub shared_with_id: i64,
    pub permission_type: String,
    pub shared_at: String,
    pub updated_at: String,
    /// 分享到什麼時候（None = 一直有效）。/ When the share ends (None = never).
    pub expires_at: Option<String>,
    /// 核准的存取申請暫時提升了權限：原本的權限與到期時間。/ A temporary raise from an access request.
    pub base_permission: Option<String>,
    pub permission_until: Option<String>,
    /// 群組分享替這位成員建的（None = 直接分享給他）。/ Made by a group share for this member (None = shared with them directly).
    pub group_share_id: Option<i64>,
}

impl Sharing {
    /// 還算數：沒有期限，或還沒到。/ Still counts: no end, or not there yet.
    pub fn counts(&self) -> bool {
        self.expires_at.as_deref().is_none_or(|end| end > now_db().as_str())
    }

    /// 現在有效的權限：暫時提升一過期就算回原本的，不管收掉了沒有。
    /// The permission in force now: a temporary raise counts as reverted the moment it runs out, settled or not.
    pub fn permission(&self) -> &str {
        match (&self.base_permission, &self.permission_until) {
            (Some(base), Some(until)) if until.as_str() <= now_db().as_str() => base,
            _ => &self.permission_type,
        }
    }
}

/// Sharing joined with the sharee's user row (for the shared-users list).
#[derive(Debug, Clone, FromRow)]
pub struct SharingWithUser {
    pub id: i64,
    pub tunnel_id: i64,
    pub shared_with_id: i64,
    pub permission_type: String,
    pub shared_at: String,
    pub username: String,
    pub email: String,
    pub expires_at: Option<String>,
    pub base_permission: Option<String>,
    pub permission_until: Option<String>,
    pub group_share_id: Option<i64>,
    /// 分享對象的帳號還能用嗎（被停用的帳號分享仍在，但登不進來）。/ Whether the sharee's account still works (a disabled
    /// account keeps its shares but cannot sign in).
    pub is_active: bool,
    /// 誰分享的。/ Who shared it.
    pub shared_by: Option<String>,
}

impl SharingWithUser {
    /// 現在有效的權限（同 [`Sharing::permission`]）。/ The permission in force now (as [`Sharing::permission`]).
    pub fn permission(&self) -> &str {
        match (&self.base_permission, &self.permission_until) {
            (Some(base), Some(until)) if until.as_str() <= now_db().as_str() => base,
            _ => &self.permission_type,
        }
    }
}

const S: &str = "tunnels_tunnelsharing";
const S_COLS: &str = "id, tunnel_id, shared_by_id, shared_with_id, permission_type, shared_at, updated_at, expires_at, base_permission, permission_until, group_share_id";
const A: &str = "tunnels_tunnelsharingallowedusername";

/// 通道 token 的身分永遠不是分享的對象：以「我」為鍵的查詢都帶這個條件，所以就算資料表裡有一筆指著它的分享
/// （正常的 API 建不出來），它也讀不到——權限、允許帳號、列表上的標籤全都不會因此改變。
/// A machine identity never holds a share: every query keyed on "me" carries this condition, so a row pointing at one
/// (which the API cannot create) is never read — permission, allowed accounts and list labels stay as they were.
const A_PERSON: &str = "shared_with_id NOT IN (SELECT user_id FROM telepy_machine_identity)";

/// 「這筆分享還沒到期」的 SQL 條件（`alias` = 分享表的別名加點，或空字串）。權限在 `expires_at` 一過就不算，收掉它
/// （`api::sharing::run_expiry`）是接著的事，最多晚 30 秒：決定「能不能」的查詢都帶這個條件；管理用的（分享名單、改期限、收掉
/// 到期的）照樣看得到那一列。時間格式同 `util::db_time`（字串可直接比）。只看這一列，看不到接下來群組給的：要問一個人在一條通道上
/// 現在有什麼，用 `permissions::effective_for` 和 `allowed_usernames`。
/// The SQL condition "this share has not run out". A share stops counting the moment `expires_at` passes; settling it
/// (`api::sharing::run_expiry`) follows, 30 s later at most: every query that decides access carries this; the managing
/// ones (the share list, changing the end, settling) still see the row. It looks at this row only, not at what a group
/// gives next: for what one person holds on one tunnel now, ask `permissions::effective_for` and `allowed_usernames`.
pub fn live(alias: &str) -> String {
    format!("({alias}expires_at IS NULL OR {alias}expires_at > strftime('%Y-%m-%d %H:%M:%f', 'now'))")
}

/// 還沒到期的那一列。清單和開新連線的那道門讀它；要問一個人在一條通道上現在有什麼，用 `permissions`（見 [`live`]）。
/// The row while it has not run out: what lists and the door of a new connection read. For what one person holds on one
/// tunnel now, ask `permissions` (see [`live`]).
pub async fn get_live(db: &Db, tunnel_id: i64, user_id: i64) -> sqlx::Result<Option<Sharing>> {
    sqlx::query_as(&format!("SELECT {S_COLS} FROM {S} WHERE tunnel_id = ? AND shared_with_id = ? AND {A_PERSON} AND {}", live("")))
        .bind(tunnel_id)
        .bind(user_id)
        .fetch_optional(&db.read)
        .await
}

/// 分享那一列，到期了但還沒收掉的也算：管理它的地方用，還有 `permissions`（到期了就改問模型）。
/// The share row, including one that has run out and is not settled yet: for managing it, and for `permissions`, which asks
/// the model once it has run out.
pub async fn get(db: &Db, tunnel_id: i64, user_id: i64) -> sqlx::Result<Option<Sharing>> {
    sqlx::query_as(&format!("SELECT {S_COLS} FROM {S} WHERE tunnel_id = ? AND shared_with_id = ? AND {A_PERSON}"))
        .bind(tunnel_id)
        .bind(user_id)
        .fetch_optional(&db.read)
        .await
}

pub async fn for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<SharingWithUser>> {
    sqlx::query_as(&format!(
        "SELECT s.id, s.tunnel_id, s.shared_with_id, s.permission_type, s.shared_at, a.username, a.email, s.expires_at, s.base_permission, s.permission_until, s.group_share_id, a.is_active, b.username AS shared_by \
         FROM {S} s JOIN auth_user a ON a.id = s.shared_with_id LEFT JOIN auth_user b ON b.id = s.shared_by_id WHERE s.tunnel_id = ? ORDER BY s.id"
    ))
    .bind(tunnel_id)
    .fetch_all(&db.read)
    .await
}

pub async fn sharee_ids(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(&format!("SELECT shared_with_id FROM {S} WHERE tunnel_id = ? ORDER BY id")).bind(tunnel_id).fetch_all(&db.read).await
}

pub async fn user_has_any_share(db: &Db, user_id: i64) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {S} WHERE shared_with_id = ? AND {A_PERSON} AND {}", live(""))).bind(user_id).fetch_one(&db.read).await?;
    Ok(n > 0)
}

/// `tunnel_permission_context`：一次載入 {tunnel_id: my permission} 與 {tunnel_id: share count}。
pub async fn permission_context(db: &Db, user_id: i64) -> sqlx::Result<(HashMap<i64, String>, HashMap<i64, i64>)> {
    let mine: Vec<(i64, String)> = sqlx::query_as(&format!(
        "SELECT tunnel_id, CASE WHEN base_permission IS NOT NULL AND permission_until <= ? THEN base_permission ELSE permission_type END \
         FROM {S} WHERE shared_with_id = ? AND {A_PERSON} AND {}",
        live("")
    ))
        .bind(now_db())
        .bind(user_id)
        .fetch_all(&db.read)
        .await?;
    // 機器身分：自己那條隧道是 VIEW（同 `permissions::machine_effective`）。/ A machine identity: VIEW on its own tunnel.
    let mine: Vec<(i64, String)> = match super::machines::by_user(db, user_id).await? {
        Some(m) => vec![(m.tunnel_id, "view".to_string())],
        None => mine,
    };
    let counts: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT tunnel_id, COUNT(*) FROM {S} GROUP BY tunnel_id")).fetch_all(&db.read).await?;
    Ok((mine.into_iter().collect(), counts.into_iter().collect()))
}

/// 一位分享對象：列表上「已分享給 N 人」hover 時列出來。/ One sharee, listed when hovering "Shared with N" on the tunnels list.
#[derive(Debug, Clone, FromRow)]
pub struct Sharee {
    pub tunnel_id: i64,
    pub id: i64,
    pub username: String,
    /// 現在有效的權限（同 [`Sharing::permission`]）。/ The permission in force now (as [`Sharing::permission`]).
    pub permission: String,
    /// 帳號還能用嗎。/ Whether the account still works.
    pub is_active: bool,
    /// 經由哪個群組拿到的；自己的分享就沒有。/ The group it comes through; none for a share of their own.
    pub via_group: Option<String>,
}

/// 我看得到的隧道（owned ∪ shared）各自分享給誰，一次查完；順序同分享視窗（分享的先後）。
/// 誰能看由呼叫端決定（owner / ADMIN，同分享管理）。
/// Sharees of every tunnel the user can see, in one query, ordered like the share dialog; the caller decides who may see them.
pub async fn sharees_of_visible(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, Vec<Sharee>>> {
    let rows: Vec<Sharee> = sqlx::query_as(&format!(
        "SELECT s.tunnel_id, s.shared_with_id AS id, a.username, \
         CASE WHEN s.base_permission IS NOT NULL AND s.permission_until <= ? THEN s.base_permission ELSE s.permission_type END AS permission, a.is_active, {LABEL} AS via_group \
         FROM {S} s JOIN auth_user a ON a.id = s.shared_with_id \
         LEFT JOIN telepy_group_share gs ON gs.id = s.group_share_id LEFT JOIN telepy_user_group g ON g.id = gs.group_id \
         WHERE s.tunnel_id IN (SELECT id FROM authorized_keys_reverseserverauthorizedkeys WHERE user_id = ? UNION SELECT tunnel_id FROM {S} WHERE shared_with_id = ?) \
         ORDER BY s.tunnel_id, s.id"
    ))
    .bind(now_db())
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await?;
    let mut map: HashMap<i64, Vec<Sharee>> = HashMap::new();
    for r in rows {
        map.entry(r.tunnel_id).or_default().push(r);
    }
    Ok(map)
}

/// 所有分享關係 (tunnel_id, shared_with_id)，給廣播計算「誰看得到哪個 port」用。
pub async fn all_pairs(db: &Db) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as(&format!("SELECT tunnel_id, shared_with_id FROM {S}")).fetch_all(&db.read).await
}

/// 我被分享的隧道各自到什麼時候（只列有期限的）。/ When each share I hold ends (timed ones only).
pub async fn my_expiries(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("SELECT tunnel_id, expires_at FROM {S} WHERE shared_with_id = ? AND expires_at IS NOT NULL AND {A_PERSON}"))
        .bind(user_id)
        .fetch_all(&db.read)
        .await?;
    Ok(rows.into_iter().collect())
}

// ---------------------------------------------------------------- allowed usernames

pub async fn allowed_username_ids(db: &Db, sharing_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(&format!("SELECT reverse_server_username_id FROM {A} a WHERE tunnel_sharing_id = ? AND (a.expires_at IS NULL OR a.expires_at > ?) ORDER BY id"))
        .bind(sharing_id)
        .bind(now_db())
        .fetch_all(&db.read)
        .await
}

/// 這個人在各條隧道的允許清單上的帳號（編號），一次查完：同一條、還算數的分享，沒過期的列（同 [`get_live`] + [`allowed_username_ids`]）。
/// The accounts (ids) this person is allowed on every tunnel, in one query: rows not run out, of shares that count, on
/// the share's own tunnel (as [`get_live`] + [`allowed_username_ids`]).
pub async fn usernames_allowed_to(db: &Db, user_id: i64) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar(&format!(
        "SELECT a.reverse_server_username_id FROM {S} s JOIN {A} a ON a.tunnel_sharing_id = s.id \
         JOIN authorized_keys_reverseserverusernames u ON u.id = a.reverse_server_username_id AND u.reverse_server_id = s.tunnel_id \
         WHERE s.shared_with_id = ? AND s.{A_PERSON} AND (a.expires_at IS NULL OR a.expires_at > ?) AND {}",
        live("s.")
    ))
    .bind(user_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await?;
    Ok(ids.into_iter().collect())
}

/// 每個帳號在幾位 sharee 的允許清單上（沒過期的；ADMIN 不用清單、不算在內）。/ How many sharees' allow-lists hold each
/// account (unexpired rows; ADMIN sharees need no list and are not counted).
pub async fn allowed_counts(db: &Db, tunnel_id: i64) -> sqlx::Result<std::collections::HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(&format!(
        "SELECT a.reverse_server_username_id, COUNT(DISTINCT s.shared_with_id) FROM {A} a JOIN {S} s ON s.id = a.tunnel_sharing_id \
         WHERE s.tunnel_id = ? AND s.permission_type != 'admin' AND (a.expires_at IS NULL OR a.expires_at > ?) GROUP BY a.reverse_server_username_id"
    ))
    .bind(tunnel_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().collect())
}

/// 這條隧道的 ADMIN sharee（管理它的人；收安全通知用）。/ ADMIN sharees of a tunnel (they manage it).
pub async fn admin_sharee_ids(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(&format!("SELECT shared_with_id FROM {S} WHERE tunnel_id = ? AND permission_type = 'admin' ORDER BY id"))
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

/// 這位 sharee 至少有一個「允許的目標帳號」的隧道（與 `permissions::allowed_usernames` 同語意：
/// 只算仍屬於該隧道的帳號）。一次查完，給列表用。/ Tunnels where this sharee may log in as at least one account.
pub async fn tunnels_with_allowed_usernames(db: &Db, user_id: i64) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT s.tunnel_id FROM {S} s JOIN {A} a ON a.tunnel_sharing_id = s.id \
         JOIN authorized_keys_reverseserverusernames u ON u.id = a.reverse_server_username_id AND u.reverse_server_id = s.tunnel_id \
         WHERE s.shared_with_id = ? AND s.{A_PERSON} AND (a.expires_at IS NULL OR a.expires_at > ?) AND {}",
        live("s.")
    ))
    .bind(user_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await?;
    // 機器身分：釘住的帳號還在的話，就是它自己那條隧道。/ A machine identity: its own tunnel, while its pinned account exists.
    if let Some(m) = super::machines::by_user(db, user_id).await? {
        let has: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM authorized_keys_reverseserverusernames WHERE reverse_server_id = ? AND username = ?").bind(m.tunnel_id).bind(&m.account).fetch_one(&db.read).await?;
        return Ok(if has > 0 { [m.tunnel_id].into_iter().collect() } else { HashSet::new() });
    }
    Ok(ids.into_iter().collect())
}

/// (username_id, username) for the shared-users listing.
pub async fn allowed_usernames(db: &Db, sharing_id: i64) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as(&format!(
        "SELECT u.id, u.username FROM {A} a JOIN authorized_keys_reverseserverusernames u ON u.id = a.reverse_server_username_id \
         WHERE a.tunnel_sharing_id = ? AND (a.expires_at IS NULL OR a.expires_at > ?) ORDER BY a.id"
    ))
    .bind(sharing_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await
}
