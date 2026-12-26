//! 分享給群組（管理員維護的群組或個人群組，永遠不是角色；`telepy_group_share` + 允許的帳號），以及成員各自那筆「經由群組」的分享列
//! （`tunnels_tunnelsharing.group_share_id`）。哪些列該有由 `crate::group_shares` 決定。
//! Tunnels shared with groups (admin-kept or personal, never a role) and the share row each member gets from one;
//! `crate::group_shares` decides which rows should exist.

use std::collections::HashMap;

use sqlx::FromRow;

use super::features::LABEL;
use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct GroupShare {
    pub id: i64,
    pub tunnel_id: i64,
    pub group_id: i64,
    pub shared_by_id: Option<i64>,
    pub permission_type: String,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

const G: &str = "telepy_group_share";
const GU: &str = "telepy_group_share_username";
const G_COLS: &str = "id, tunnel_id, group_id, shared_by_id, permission_type, expires_at, created_at, updated_at";
const S: &str = "tunnels_tunnelsharing";
const U: &str = "authorized_keys_reverseserverusernames";

pub async fn for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<GroupShare>> {
    sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE tunnel_id = ? ORDER BY id")).bind(tunnel_id).fetch_all(&db.read).await
}

/// {通道: 分享給幾個群組}，暫停中的也算。/ How many groups each tunnel is shared with, paused shares included.
pub async fn counts(db: &Db) -> sqlx::Result<HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT tunnel_id, COUNT(*) FROM {G} GROUP BY tunnel_id")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

pub async fn get(db: &Db, id: i64) -> sqlx::Result<Option<GroupShare>> {
    sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

pub async fn by_tunnel_group(db: &Db, tunnel_id: i64, group_id: i64) -> sqlx::Result<Option<GroupShare>> {
    sqlx::query_as(&format!("SELECT {G_COLS} FROM {G} WHERE tunnel_id = ? AND group_id = ?"))
        .bind(tunnel_id)
        .bind(group_id)
        .fetch_optional(&db.read)
        .await
}

/// 這個人能拿來分享的群組：他自己的個人群組在前，再來是每個管理員維護的群組（各自依名稱）→ (id, 名稱, 人數, 種類, 裡面幾個人
/// 在這條通道上有自己的分享)。
/// 角色永遠不在裡面。種類 `org` = 管理員維護的群組（沿用舊的值）。
/// The groups this person may share with: their own personal groups first, then every admin-kept group (each by name)
/// → (id, name, members, kind, how many of them hold a share of their own on this tunnel). Roles are never in it. Kind
/// `org` = an admin-kept group (the wire value is kept).
pub async fn share_choices(db: &Db, user_id: i64, tunnel_id: i64) -> sqlx::Result<Vec<(i64, String, i64, String, i64)>> {
    sqlx::query_as(&format!(
        "SELECT g.id, {LABEL}, (SELECT COUNT(*) FROM telepy_user_group_member m WHERE m.group_id = g.id), \
            CASE WHEN g.owner_id IS NULL THEN 'org' ELSE 'personal' END, \
            (SELECT COUNT(*) FROM telepy_user_group_member m JOIN {S} s ON s.shared_with_id = m.user_id AND s.tunnel_id = ? AND s.group_share_id IS NULL WHERE m.group_id = g.id) \
         FROM telepy_user_group g WHERE g.purpose = 'group' AND (g.owner_id = ? OR g.owner_id IS NULL) \
         ORDER BY g.owner_id IS NULL, {LABEL} COLLATE NOCASE, g.id"
    ))
    .bind(tunnel_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await
}

/// 成員由身分提供者同步的管理員維護群組：SCIM 推送的，或單一登入規則會把人放進去的。給使用者看「誰維護成員」。
/// 角色不算（它們從不出現在分享裡）。/ Admin-kept groups whose members an identity provider keeps: pushed by SCIM, or
/// targeted by a single sign-on rule. Shown to people as who keeps the members. Roles never count (they never appear in sharing).
pub async fn synced_groups(db: &Db) -> sqlx::Result<std::collections::HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT g.id FROM telepy_user_group g WHERE g.owner_id IS NULL AND g.purpose = 'group' AND ( \
            g.id IN (SELECT group_id FROM telepy_scim_group) \
            OR g.id IN (SELECT group_id FROM telepy_oidc_group_rule WHERE target = 'group' AND group_id IS NOT NULL))",
    )
    .fetch_all(&db.read)
    .await?;
    Ok(ids.into_iter().collect())
}

/// 分享給這些群組的通道 → (群組分享 id, 群組 id, 通道 id, 通道名稱, 通道擁有者, 權限, 到期, 經由它的人數)。
/// The tunnels shared with these groups → (share id, group id, tunnel id, tunnel name, owner, permission, end, holders).
pub async fn shares_of_groups(db: &Db, group_ids: &[i64]) -> sqlx::Result<Vec<(i64, i64, i64, String, String, String, Option<String>, i64)>> {
    if group_ids.is_empty() {
        return Ok(vec![]);
    }
    let marks = vec!["?"; group_ids.len()].join(",");
    let sql = format!(
        "SELECT gs.id, gs.group_id, t.id, t.host_friendly_name, COALESCE(u.username, ''), gs.permission_type, gs.expires_at, \
            (SELECT COUNT(*) FROM {S} s WHERE s.group_share_id = gs.id) \
         FROM {G} gs JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = gs.tunnel_id LEFT JOIN auth_user u ON u.id = t.user_id \
         WHERE gs.group_id IN ({marks}) ORDER BY t.host_friendly_name COLLATE NOCASE, gs.id"
    );
    let mut q = sqlx::query_as(&sql);
    for id in group_ids {
        q = q.bind(id);
    }
    q.fetch_all(&db.read).await
}

/// 群組成員的使用者名稱。/ A group's members by name.
pub async fn member_names(db: &Db, group_id: i64) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as(
        "SELECT u.id, u.username FROM telepy_user_group_member m JOIN auth_user u ON u.id = m.user_id WHERE m.group_id = ? ORDER BY u.username COLLATE NOCASE",
    )
    .bind(group_id)
    .fetch_all(&db.read)
    .await
}

/// 我經由群組拿到的通道 → (群組名稱, 群組 id, 個人群組的主人；管理員維護的群組 = None)。
/// Tunnels I hold through a group → (the group's name, its id, a personal group's owner; None for admin-kept groups).
pub async fn my_groups(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, (String, i64, Option<String>)>> {
    let rows: Vec<(i64, String, i64, Option<String>)> = sqlx::query_as(&format!(
        "SELECT s.tunnel_id, {LABEL}, g.id, o.username FROM {S} s JOIN {G} gs ON gs.id = s.group_share_id JOIN telepy_user_group g ON g.id = gs.group_id \
         LEFT JOIN auth_user o ON o.id = g.owner_id WHERE s.shared_with_id = ? AND g.purpose = 'group'"
    ))
    .bind(user_id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().map(|(t, name, id, owner)| (t, (name, id, owner))).collect())
}

/// 這個人所在、他看得到的群組：別人的個人群組，以及管理員維護的群組。角色永遠不列（那是管理員的功能權限分類）。
/// The groups this person is in that they may see: other people's personal groups and admin-kept groups. Roles are never
/// listed (they are the admins' feature-permission filing).
pub async fn member_of(db: &Db, user_id: i64) -> sqlx::Result<Vec<super::features::Group>> {
    sqlx::query_as(
        "SELECT g.id, g.name, g.description, g.created_at, g.owner_id, g.display_name, g.purpose FROM telepy_user_group g \
         JOIN telepy_user_group_member m ON m.group_id = g.id \
         WHERE m.user_id = ? AND g.purpose = 'group' AND (g.owner_id IS NULL OR g.owner_id != ?) \
         ORDER BY g.owner_id IS NULL, COALESCE(g.display_name, g.name) COLLATE NOCASE, g.id",
    )
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await
}

/// 這個人能不能管至少一條通道的分享（擁有者或 ADMIN）——跟「可分享的人」名單同一道門檻。
/// Whether this person manages sharing on at least one tunnel (owner or ADMIN) — the bar the available-users list uses.
pub async fn manages_any(db: &Db, user_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM authorized_keys_reverseserverauthorizedkeys WHERE user_id = ?) \
            OR EXISTS(SELECT 1 FROM {S} WHERE shared_with_id = ? AND permission_type = 'admin')"
    ))
    .bind(user_id)
    .bind(user_id)
    .fetch_one(&db.read)
    .await
}

/// 這條通道上每筆經由群組的分享列 → (群組分享 id, 群組 id, 群組名稱)。/ Each group-made row on a tunnel → its group.
pub async fn row_groups(db: &Db, tunnel_id: i64) -> sqlx::Result<HashMap<i64, (i64, i64, String)>> {
    let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!(
        "SELECT s.id, gs.id, g.id, {LABEL} FROM {S} s JOIN {G} gs ON gs.id = s.group_share_id JOIN telepy_user_group g ON g.id = gs.group_id WHERE s.tunnel_id = ? AND g.purpose = 'group'"
    ))
    .bind(tunnel_id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().map(|(s, gs, g, n)| (s, (gs, g, n))).collect())
}

/// 這條通道上、這個人所屬群組的群組分享（還沒到期的）→ 群組名稱。/ Live group shares on a tunnel covering this person.
pub async fn covering(db: &Db, tunnel_id: i64, user_id: i64) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(&format!(
        "SELECT {LABEL} FROM {G} gs JOIN telepy_user_group g ON g.id = gs.group_id JOIN telepy_user_group_member m ON m.group_id = gs.group_id \
         WHERE gs.tunnel_id = ? AND m.user_id = ? AND g.purpose = 'group' AND (gs.expires_at IS NULL OR gs.expires_at > ?) ORDER BY {LABEL} COLLATE NOCASE"
    ))
    .bind(tunnel_id)
    .bind(user_id)
    .bind(now_db())
    .fetch_all(&db.read)
    .await
}

/// 群組分享允許的帳號（id, 名稱）。/ A group share's accounts (id, name).
pub async fn usernames(db: &Db, id: i64) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as(&format!(
        "SELECT u.id, u.username FROM {GU} gu JOIN {G} g ON g.id = gu.group_share_id JOIN {U} u ON u.id = gu.username_id AND u.reverse_server_id = g.tunnel_id \
         WHERE gu.group_share_id = ? ORDER BY u.username"
    ))
    .bind(id)
    .fetch_all(&db.read)
    .await
}
