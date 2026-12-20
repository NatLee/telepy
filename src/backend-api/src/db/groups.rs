//! 群組（每個人自己的）：
//! - 通道群組：通道列表的資料夾。一條通道在一個人那裡最多屬於一組；只能放自己看得到的通道（失去存取時自動拿掉）。
//! - 金鑰群組：自己的金鑰分組，一把金鑰最多一組。
//! - 授予：金鑰群組 → 一條通道，或自己的一個通道群組。授予是「活的」：組裡加減金鑰、通道群組加減通道，
//!   裝置上的金鑰就跟著裝上 / 移除（`db::device_keys::group_entries` 在每次同步時現算，不複製到清單）。
//!
//! Personal groups:
//! - tunnel groups are folders for the tunnel list; a tunnel is in at most one of a person's groups, and only
//!   tunnels they can see (membership goes when access goes);
//! - key groups hold a person's own keys; a key may be in several groups (`telepy_key_group_membership`);
//! - a grant gives a key group to one tunnel or to one of the owner's tunnel groups. Grants are live: keys added
//!   to the group, or tunnels added to the tunnel group, are installed (and removed) on the next sync, because
//!   `db::device_keys::group_entries` derives them every time instead of copying them into the key lists.

use std::collections::{BTreeSet, HashMap};

use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

/// 一個人最多幾個通道群組 / 金鑰群組。/ Groups per person, per kind.
pub const MAX_GROUPS: usize = 100;
/// 群組名稱最長幾個字元。/ Longest group name, in characters.
pub const MAX_NAME_CHARS: usize = 48;
/// 一個金鑰群組最多授予幾處。/ Grants per key group.
pub const MAX_GRANTS: usize = 200;
/// 授予時最多指定幾個帳號名稱。/ Account names per grant.
pub const MAX_GRANT_ACCOUNTS: usize = 32;
/// 群組說明最長幾個字元。/ Longest group description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 500;

#[derive(Debug, Clone, FromRow)]
pub struct TunnelGroup {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub description: String,
    /// JSON 字串陣列。/ JSON array of labels.
    pub labels: String,
    pub position: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct KeyGroup {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub description: String,
    /// JSON 字串陣列。/ JSON array of labels.
    pub labels: String,
    pub created_at: String,
}

/// 群組的說明與標籤（建立與修改共用）。/ A group's description and labels (create and update).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub description: String,
    pub labels: Vec<String>,
}

/// PATCH 要寫的名稱 / 說明 / 標籤：每個欄位各自 None = 不動。只寫請求給的欄位，同時進行的另一個請求改的欄位才不會被蓋回去。
/// What a PATCH writes of name / description / labels: each field None = untouched. Only the fields the request gave are
/// written, so a field another request changes at the same time is not put back.
#[derive(Debug, Clone, Copy, Default)]
pub struct MetaPatch<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub labels: Option<&'a [String]>,
}

impl MetaPatch<'_> {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.description.is_none() && self.labels.is_none()
    }
}

/// `labels` 欄位 → 標籤；壞掉的 JSON 當成沒有。/ The `labels` column → labels (bad JSON = none).
pub fn parse_labels(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn labels_json(labels: &[String]) -> String {
    serde_json::to_string(labels).unwrap_or_else(|_| "[]".into())
}

/// 群組說明：去頭尾空白，最多 500 字；換行與 tab 可以，其他控制字元不行。/ A group description: trimmed, up to 500
/// characters; newlines and tabs are fine, other control characters are not.
pub fn normalize_description(raw: &str) -> Result<String, String> {
    let d = raw.trim().replace("\r\n", "\n");
    if d.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!("Use at most {MAX_DESCRIPTION_CHARS} characters."));
    }
    if d.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err("The description contains a control character.".into());
    }
    Ok(d)
}

/// 一筆授予，連同對象的名稱。/ One grant with the target's name.
#[derive(Debug, Clone, FromRow)]
pub struct Grant {
    pub id: i64,
    pub key_group_id: i64,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub tunnel_group_id: Option<i64>,
    pub tunnel_group_name: Option<String>,
    /// 只裝到這些帳號名稱（JSON）；None = 每個允許的帳號。/ Account names (JSON); None = every allowed account.
    pub accounts: Option<String>,
    pub created_at: String,
}

impl Grant {
    pub fn account_names(&self) -> Option<Vec<String>> {
        parse_names(self.accounts.as_deref())
    }
}

/// `accounts` 欄位（JSON 字串陣列）→ 名稱；壞掉的 JSON 當成「全部」。/ The `accounts` column → names (bad JSON = all).
pub fn parse_names(json: Option<&str>) -> Option<Vec<String>> {
    serde_json::from_str(json?).ok()
}

/// 授予的對象。/ What a grant points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Tunnel(i64),
    TunnelGroup(i64),
}

impl Target {
    /// `(tunnel_id, tunnel_group_id)` 欄位值。/ The `(tunnel_id, tunnel_group_id)` column values.
    pub fn columns(self) -> (Option<i64>, Option<i64>) {
        match self {
            Target::Tunnel(t) => (Some(t), None),
            Target::TunnelGroup(g) => (None, Some(g)),
        }
    }
}

/// 群組名稱：去頭尾空白、連續空白變一個；1–48 字、不能有控制字元。/ A group name: trimmed, inner whitespace
/// collapsed, 1–48 characters, no control characters.
pub fn normalize_name(raw: &str) -> Result<String, String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err("Give the group a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("Use at most {MAX_NAME_CHARS} characters."));
    }
    if name.chars().any(char::is_control) {
        return Err("The name contains a control character.".into());
    }
    Ok(name)
}

/// 授予的帳號名稱：None = 全部；否則非空、去空白、去重複、排序。名稱只拿來和通道上的帳號名稱比對（不會進 shell），
/// 所以規則和通道帳號一樣寬：1–150 字、沒有控制字元。
/// A grant's account names: None = all; else non-empty, trimmed, de-duplicated, sorted. They are only compared with
/// a tunnel's account names (never reach a shell), so the rule is as loose as for those: 1–150 characters, no
/// control characters.
pub fn normalize_accounts(input: Option<&[String]>) -> Result<Option<Vec<String>>, String> {
    let Some(input) = input else { return Ok(None) };
    let mut out = BTreeSet::new();
    for raw in input {
        let n = raw.trim();
        let ok = !n.is_empty() && n.chars().count() <= 150 && !n.chars().any(char::is_control);
        if !ok {
            return Err(format!("\"{n}\" is not a valid account name."));
        }
        out.insert(n.to_string());
    }
    if out.is_empty() {
        return Err("Pick at least one account, or none for every account.".into());
    }
    if out.len() > MAX_GRANT_ACCOUNTS {
        return Err(format!("Pick at most {MAX_GRANT_ACCOUNTS} accounts."));
    }
    Ok(Some(out.into_iter().collect()))
}

fn names_json(accounts: Option<&[String]>) -> Option<String> {
    accounts.map(|a| serde_json::to_string(a).unwrap_or_else(|_| "[]".into()))
}

// ---------------------------------------------------------------- tunnel groups

const TG_COLS: &str = "id, user_id, name, description, labels, position, created_at";

pub async fn tunnel_groups(db: &Db, user_id: i64) -> sqlx::Result<Vec<TunnelGroup>> {
    sqlx::query_as(&format!("SELECT {TG_COLS} FROM telepy_tunnel_group WHERE user_id = ? ORDER BY position, id")).bind(user_id).fetch_all(&db.read).await
}

pub async fn tunnel_group(db: &Db, user_id: i64, id: i64) -> sqlx::Result<Option<TunnelGroup>> {
    sqlx::query_as(&format!("SELECT {TG_COLS} FROM telepy_tunnel_group WHERE user_id = ? AND id = ?")).bind(user_id).bind(id).fetch_optional(&db.read).await
}

/// 同名（不分大小寫）的另一個群組。/ Another group with the same name, ignoring case.
async fn name_taken(db: &Db, table: &str, user_id: i64, name: &str, except: Option<i64>) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table} WHERE user_id = ? AND lower(name) = lower(?) AND id != ?"))
        .bind(user_id)
        .bind(name)
        .bind(except.unwrap_or(-1))
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

pub async fn tunnel_group_name_taken(db: &Db, user_id: i64, name: &str, except: Option<i64>) -> sqlx::Result<bool> {
    name_taken(db, "telepy_tunnel_group", user_id, name, except).await
}

pub async fn key_group_name_taken(db: &Db, user_id: i64, name: &str, except: Option<i64>) -> sqlx::Result<bool> {
    name_taken(db, "telepy_key_group", user_id, name, except).await
}

/// 一個人的通道分組整份（不含時間）：在寫入的 transaction 裡、寫入前後各讀一次，一樣就是這次沒改到任何東西。寫入只有一條連線，
/// 中間插不進別的寫入，所以比得出來的就是這次的效果。
/// A person's whole tunnel grouping (no timestamps): read before and after a write inside its transaction; the same
/// means the write changed nothing. There is one write connection, so nothing else lands in between and the
/// difference is this write's own.
async fn tunnel_grouping(conn: &mut sqlx::SqliteConnection, user_id: i64) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "SELECT json_array(\
           (SELECT json_group_array(json_array(id, name, description, labels, position)) FROM (SELECT * FROM telepy_tunnel_group WHERE user_id = ?1 ORDER BY id)), \
           (SELECT json_group_array(json_array(tunnel_id, group_id)) FROM (SELECT * FROM telepy_tunnel_group_member WHERE user_id = ?1 ORDER BY tunnel_id)))",
    )
    .bind(user_id)
    .fetch_one(conn)
    .await
}

/// 一個金鑰群組整份（名稱、說明、標籤、成員、授予；不含時間），用法同 [`tunnel_grouping`]。/ One key group as a whole
/// (name, description, labels, members, grants; no timestamps), used like [`tunnel_grouping`].
async fn key_group_state(conn: &mut sqlx::SqliteConnection, key_group_id: i64) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "SELECT json_array(\
           (SELECT json_array(name, description, labels) FROM telepy_key_group WHERE id = ?1), \
           (SELECT json_group_array(user_key_id) FROM (SELECT user_key_id FROM telepy_key_group_membership WHERE group_id = ?1 ORDER BY user_key_id)), \
           (SELECT json_group_array(json_array(id, tunnel_id, tunnel_group_id, accounts)) FROM (SELECT * FROM telepy_key_group_grant WHERE key_group_id = ?1 ORDER BY id)))",
    )
    .bind(key_group_id)
    .fetch_one(conn)
    .await
}

/// 新群組排在最後。/ A new group goes last.
pub async fn create_tunnel_group(db: &Db, user_id: i64, name: &str, meta: &Meta) -> sqlx::Result<TunnelGroup> {
    let r = sqlx::query(
        "INSERT INTO telepy_tunnel_group (user_id, name, description, labels, position, created_at) \
         VALUES (?, ?, ?, ?, (SELECT COALESCE(MAX(position), -1) + 1 FROM telepy_tunnel_group WHERE user_id = ?), ?)",
    )
    .bind(user_id)
    .bind(name)
    .bind(&meta.description)
    .bind(labels_json(&meta.labels))
    .bind(user_id)
    .bind(now_db())
    .execute(&db.write)
    .await?;
    let id = r.last_insert_rowid();
    sqlx::query_as(&format!("SELECT {TG_COLS} FROM telepy_tunnel_group WHERE id = ?")).bind(id).fetch_one(&db.write).await
}

/// 編輯通道群組的一次寫入：名稱 / 說明 / 標籤（`meta`，每個欄位各自 None = 不動，所以只帶標籤的請求不會把同時進行的改名寫回舊的）與
/// 成員（`tunnels`，整組換掉；None = 不動）在同一個 transaction 裡——寫到一半失敗，兩邊都不會留下。回傳成員變動涉及的
/// 通道（前 ∪ 後；成員沒動 = 空）。
/// One write for a tunnel group edit: name / description / labels (`meta`, each field None = untouched, so a request
/// with labels only never writes a concurrent rename back) and the members (`tunnels`, replacing the set; None =
/// untouched) in one transaction — a failure half way leaves neither. Returns the tunnels a member change involves
/// (before ∪ after; empty when the members are untouched) and whether anything changed ([`tunnel_grouping`]).
pub async fn save_tunnel_group(db: &Db, user_id: i64, id: i64, meta: MetaPatch<'_>, tunnels: Option<&[i64]>) -> sqlx::Result<(BTreeSet<i64>, bool)> {
    let mut tx = db.write.begin().await?;
    let was = tunnel_grouping(&mut tx, user_id).await?;
    // 「之前的成員」在同一個 transaction 裡讀：寫入只有一條連線，讀到的就是這次換掉的那些。
    // The former members are read inside the transaction: with one write connection they are exactly what this replaces.
    let before: Vec<i64> = match tunnels {
        Some(_) => sqlx::query_scalar("SELECT tunnel_id FROM telepy_tunnel_group_member WHERE group_id = ? ORDER BY tunnel_id").bind(id).fetch_all(&mut *tx).await?,
        None => Vec::new(),
    };
    if !meta.is_empty() {
        sqlx::query("UPDATE telepy_tunnel_group SET name = COALESCE(?, name), description = COALESCE(?, description), labels = COALESCE(?, labels) WHERE id = ?")
            .bind(meta.name)
            .bind(meta.description)
            .bind(meta.labels.map(labels_json))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(tunnels) = tunnels {
        write_tunnel_group_members(&mut tx, user_id, id, tunnels).await?;
    }
    let changed = tunnel_grouping(&mut tx, user_id).await? != was;
    tx.commit().await?;
    Ok((before.into_iter().chain(tunnels.unwrap_or_default().iter().copied()).collect(), changed))
}

/// 依給的順序重排（沒列到的接在後面，保持原順序）；回傳順序有沒有變。/ Reorder: listed ids first, the rest after in their
/// old order; whether the order changed.
pub async fn reorder_tunnel_groups(db: &Db, user_id: i64, ids: &[i64]) -> sqlx::Result<bool> {
    let current = tunnel_groups(db, user_id).await?;
    let mut order: Vec<i64> = ids.iter().copied().filter(|id| current.iter().any(|g| g.id == *id)).collect();
    let mut seen: BTreeSet<i64> = BTreeSet::new();
    order.retain(|id| seen.insert(*id));
    order.extend(current.iter().map(|g| g.id).filter(|id| !seen.contains(id)));
    let mut tx = db.write.begin().await?;
    let was = tunnel_grouping(&mut tx, user_id).await?;
    for (pos, id) in order.iter().enumerate() {
        sqlx::query("UPDATE telepy_tunnel_group SET position = ? WHERE id = ? AND user_id = ?").bind(pos as i64).bind(id).bind(user_id).execute(&mut *tx).await?;
    }
    let changed = tunnel_grouping(&mut tx, user_id).await? != was;
    tx.commit().await?;
    Ok(changed)
}

/// 刪掉通道群組：成員回到「未分組」，授予給它的也刪掉。回傳原本的成員（要重新同步金鑰）。
/// Delete a tunnel group: its tunnels become ungrouped and grants to it go. Returns the former members.
pub async fn delete_tunnel_group(db: &Db, user_id: i64, id: i64) -> sqlx::Result<Vec<i64>> {
    let members = tunnel_group_members(db, id).await?;
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE group_id = ? AND user_id = ?").bind(id).bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE tunnel_group_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_group WHERE id = ? AND user_id = ?").bind(id).bind(user_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(members)
}

/// 這個人的分組：tunnel id → group id。/ This person's grouping: tunnel id → group id.
pub async fn tunnel_group_of(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT tunnel_id, group_id FROM telepy_tunnel_group_member WHERE user_id = ?").bind(user_id).fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

pub async fn tunnel_group_members(db: &Db, group_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT tunnel_id FROM telepy_tunnel_group_member WHERE group_id = ? ORDER BY tunnel_id").bind(group_id).fetch_all(&db.read).await
}

/// 把一條通道放進某組（None = 拿出來）。回傳它原本在哪一組、有沒有變。/ Put a tunnel in a group (None = ungroup); returns
/// the old group and whether it changed.
pub async fn set_tunnel_group(db: &Db, user_id: i64, tunnel_id: i64, group_id: Option<i64>) -> sqlx::Result<(Option<i64>, bool)> {
    let mut tx = db.write.begin().await?;
    let old: Option<i64> = sqlx::query_scalar("SELECT group_id FROM telepy_tunnel_group_member WHERE user_id = ? AND tunnel_id = ?")
        .bind(user_id)
        .bind(tunnel_id)
        .fetch_optional(&mut *tx)
        .await?;
    if old != group_id {
        match group_id {
            Some(g) => {
                sqlx::query(
                    "INSERT INTO telepy_tunnel_group_member (user_id, tunnel_id, group_id, created_at) VALUES (?, ?, ?, ?) \
                     ON CONFLICT (user_id, tunnel_id) DO UPDATE SET group_id = excluded.group_id, created_at = excluded.created_at",
                )
                .bind(user_id)
                .bind(tunnel_id)
                .bind(g)
                .bind(now_db())
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE user_id = ? AND tunnel_id = ?").bind(user_id).bind(tunnel_id).execute(&mut *tx).await?;
            }
        }
    }
    tx.commit().await?;
    Ok((old, old != group_id))
}

/// 整組成員換掉：給的通道移進這組（從別組移過來），原本在這組、這次沒給的回到未分組。回傳前後所有涉及的通道。
/// Replace a group's members: the given tunnels move in (out of any other group), former members not given become
/// ungrouped. Returns every tunnel involved (before ∪ after).
pub async fn replace_tunnel_group_members(db: &Db, user_id: i64, group_id: i64, tunnel_ids: &[i64]) -> sqlx::Result<(BTreeSet<i64>, bool)> {
    save_tunnel_group(db, user_id, group_id, MetaPatch::default(), Some(tunnel_ids)).await
}

async fn write_tunnel_group_members(tx: &mut sqlx::SqliteConnection, user_id: i64, group_id: i64, tunnel_ids: &[i64]) -> sqlx::Result<()> {
    let now = now_db();
    sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE group_id = ? AND user_id = ?").bind(group_id).bind(user_id).execute(&mut *tx).await?;
    for t in tunnel_ids {
        sqlx::query(
            "INSERT INTO telepy_tunnel_group_member (user_id, tunnel_id, group_id, created_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT (user_id, tunnel_id) DO UPDATE SET group_id = excluded.group_id, created_at = excluded.created_at",
        )
        .bind(user_id)
        .bind(t)
        .bind(group_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- key groups

const KG_COLS: &str = "id, user_id, name, description, labels, created_at";

/// 依名稱排（不分大小寫）。/ Ordered by name, ignoring case.
pub async fn key_groups(db: &Db, user_id: i64) -> sqlx::Result<Vec<KeyGroup>> {
    sqlx::query_as(&format!("SELECT {KG_COLS} FROM telepy_key_group WHERE user_id = ? ORDER BY lower(name), id")).bind(user_id).fetch_all(&db.read).await
}

pub async fn key_group(db: &Db, user_id: i64, id: i64) -> sqlx::Result<Option<KeyGroup>> {
    sqlx::query_as(&format!("SELECT {KG_COLS} FROM telepy_key_group WHERE user_id = ? AND id = ?")).bind(user_id).bind(id).fetch_optional(&db.read).await
}

pub async fn create_key_group(db: &Db, user_id: i64, name: &str, meta: &Meta) -> sqlx::Result<KeyGroup> {
    let r = sqlx::query("INSERT INTO telepy_key_group (user_id, name, description, labels, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(user_id)
        .bind(name)
        .bind(&meta.description)
        .bind(labels_json(&meta.labels))
        .bind(now_db())
        .execute(&db.write)
        .await?;
    sqlx::query_as(&format!("SELECT {KG_COLS} FROM telepy_key_group WHERE id = ?")).bind(r.last_insert_rowid()).fetch_one(&db.write).await
}

/// 編輯金鑰群組的一次寫入（同 [`save_tunnel_group`]）：名稱 / 說明 / 標籤（None = 不動）與金鑰（整組換掉；None = 不動）
/// 在同一個 transaction 裡。金鑰不會因此離開別的群組（多對多）。
/// One write for a key group edit (as [`save_tunnel_group`]): name / description / labels (None = untouched) and the
/// keys (replacing the set; None = untouched) in one transaction. Keys do not leave their other groups (many-to-many).
pub async fn save_key_group(db: &Db, id: i64, meta: MetaPatch<'_>, keys: Option<&[i64]>) -> sqlx::Result<bool> {
    let mut tx = db.write.begin().await?;
    let was = key_group_state(&mut tx, id).await?;
    if !meta.is_empty() {
        sqlx::query("UPDATE telepy_key_group SET name = COALESCE(?, name), description = COALESCE(?, description), labels = COALESCE(?, labels) WHERE id = ?")
            .bind(meta.name)
            .bind(meta.description)
            .bind(meta.labels.map(labels_json))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(keys) = keys {
        let now = now_db();
        let mut touched: Vec<i64> = sqlx::query_scalar("SELECT user_key_id FROM telepy_key_group_membership WHERE group_id = ?").bind(id).fetch_all(&mut *tx).await?;
        touched.extend_from_slice(keys);
        sqlx::query("DELETE FROM telepy_key_group_membership WHERE group_id = ?").bind(id).execute(&mut *tx).await?;
        for k in keys {
            sqlx::query("INSERT INTO telepy_key_group_membership (user_key_id, group_id, created_at) VALUES (?, ?, ?) ON CONFLICT (user_key_id, group_id) DO NOTHING")
                .bind(k)
                .bind(id)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
        }
        mirror_old_members(&mut tx, &touched).await?;
    }
    let changed = key_group_state(&mut tx, id).await? != was;
    tx.commit().await?;
    Ok(changed)
}

/// 舊的一把一組表（`telepy_key_group_member`）跟著新表走：這些金鑰各記它的第一個群組（id 最小的），不在任何群組就沒有列。
/// 新版不讀它；保持同步是為了退回舊版時群組還在——舊版只認得一把一組，金鑰其餘的群組它看不到（它們留在新表裡）。
/// The older one-group-per-key table (`telepy_key_group_member`) follows the new one: each of these keys gets its first
/// group (the lowest id), and no row when it is in none. Nothing here reads it; it is kept in step so that going back to
/// an older build keeps the groups — that build knows one group per key and does not see a key's other groups (they stay
/// in the new table).
async fn mirror_old_members(tx: &mut sqlx::SqliteConnection, keys: &[i64]) -> sqlx::Result<()> {
    let mut seen = BTreeSet::new();
    for k in keys {
        if !seen.insert(*k) {
            continue;
        }
        sqlx::query("DELETE FROM telepy_key_group_member WHERE user_key_id = ?").bind(k).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO telepy_key_group_member (user_key_id, group_id, created_at) \
             SELECT user_key_id, group_id, created_at FROM telepy_key_group_membership WHERE user_key_id = ? ORDER BY group_id LIMIT 1",
        )
        .bind(k)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// 刪掉金鑰群組：金鑰留著（還在別的群組裡的照舊），授予全部刪掉。呼叫前先用 [`key_group_reach`] 記下要同步的通道。
/// Delete a key group: the keys stay (in their other groups, if any), its grants go. Take [`key_group_reach`] first to know what to sync.
pub async fn delete_key_group(db: &Db, user_id: i64, id: i64) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    let members: Vec<i64> = sqlx::query_scalar("SELECT user_key_id FROM telepy_key_group_membership WHERE group_id = ?").bind(id).fetch_all(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_membership WHERE group_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE key_group_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group WHERE id = ? AND user_id = ?").bind(id).bind(user_id).execute(&mut *tx).await?;
    mirror_old_members(&mut tx, &members).await?;
    tx.commit().await?;
    Ok(())
}

/// 這個人的金鑰各在哪些群組：key id → group ids（由小到大）。一把金鑰可以在好幾組。
/// Which key groups each of this person's keys is in: key id → group ids (ascending). A key may be in several.
pub async fn key_groups_of(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, Vec<i64>>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT m.user_key_id, m.group_id FROM telepy_key_group_membership m JOIN telepy_key_group g ON g.id = m.group_id \
         WHERE g.user_id = ? ORDER BY m.user_key_id, m.group_id",
    )
    .bind(user_id)
    .fetch_all(&db.read)
    .await?;
    let mut out: HashMap<i64, Vec<i64>> = HashMap::new();
    for (k, g) in rows {
        out.entry(k).or_default().push(g);
    }
    Ok(out)
}

/// 一把金鑰在哪些群組（由小到大）。/ The key groups one key is in (ascending).
pub async fn key_groups_of_key(db: &Db, user_key_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT group_id FROM telepy_key_group_membership WHERE user_key_id = ? ORDER BY group_id").bind(user_key_id).fetch_all(&db.read).await
}

pub async fn key_group_members(db: &Db, group_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_key_id FROM telepy_key_group_membership WHERE group_id = ? ORDER BY user_key_id").bind(group_id).fetch_all(&db.read).await
}

/// 一把金鑰的群組整組換掉（空 = 不在任何群組）。回傳原本的群組。/ Replace the groups one key is in (empty = none);
/// returns the old ones.
pub async fn set_key_groups(db: &Db, user_key_id: i64, groups: &[i64]) -> sqlx::Result<Vec<i64>> {
    let old = key_groups_of_key(db, user_key_id).await?;
    let now = now_db();
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM telepy_key_group_membership WHERE user_key_id = ?").bind(user_key_id).execute(&mut *tx).await?;
    for g in groups {
        // 只寫還存在的群組（剛被刪掉的不留孤兒列）。/ Only groups that still exist (one deleted meanwhile leaves no orphan row).
        sqlx::query("INSERT OR IGNORE INTO telepy_key_group_membership (user_key_id, group_id, created_at) SELECT ?, id, ? FROM telepy_key_group WHERE id = ?")
            .bind(user_key_id)
            .bind(&now)
            .bind(g)
            .execute(&mut *tx)
            .await?;
    }
    mirror_old_members(&mut tx, &[user_key_id]).await?;
    tx.commit().await?;
    Ok(old)
}

/// 整組成員換掉（同 [`replace_tunnel_group_members`]）。金鑰不會因此離開別的群組（多對多）。
/// Replace a key group's members. Keys do not leave their other groups (many-to-many).
pub async fn replace_key_group_members(db: &Db, group_id: i64, key_ids: &[i64]) -> sqlx::Result<bool> {
    save_key_group(db, group_id, MetaPatch::default(), Some(key_ids)).await
}

/// 金鑰被刪除：從每個群組拿掉。/ A deleted key leaves every group.
pub async fn forget_key(db: &Db, user_key_id: i64) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM telepy_key_group_membership WHERE user_key_id = ?").bind(user_key_id).execute(&mut *tx).await?;
    mirror_old_members(&mut tx, &[user_key_id]).await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------- grants

const GRANT_SELECT: &str = "SELECT gr.id, gr.key_group_id, gr.tunnel_id, t.host_friendly_name AS tunnel_name, gr.tunnel_group_id, tg.name AS tunnel_group_name, \
     gr.accounts, gr.created_at FROM telepy_key_group_grant gr \
     LEFT JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = gr.tunnel_id \
     LEFT JOIN telepy_tunnel_group tg ON tg.id = gr.tunnel_group_id";

/// 這個人所有金鑰群組的授予。/ Every grant of this person's key groups.
pub async fn grants_of_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<Grant>> {
    sqlx::query_as(&format!("{GRANT_SELECT} WHERE gr.key_group_id IN (SELECT id FROM telepy_key_group WHERE user_id = ?) ORDER BY gr.id"))
        .bind(user_id)
        .fetch_all(&db.read)
        .await
}

pub async fn grant(db: &Db, key_group_id: i64, id: i64) -> sqlx::Result<Option<Grant>> {
    sqlx::query_as(&format!("{GRANT_SELECT} WHERE gr.key_group_id = ? AND gr.id = ?")).bind(key_group_id).bind(id).fetch_optional(&db.read).await
}

/// 授予（已有同一個對象就改帳號）。回傳授予的 id。/ Grant (or update the accounts of the existing grant to the same target).
pub async fn upsert_grant(db: &Db, key_group_id: i64, target: Target, accounts: Option<&[String]>) -> sqlx::Result<i64> {
    upsert_grants(db, key_group_id, &[target], accounts).await?.0.into_iter().next().ok_or(sqlx::Error::RowNotFound)
}

/// 一次授予好幾個對象（同一組帳號選擇），全部在一個 transaction 裡：要嘛都寫進去，要嘛都沒有。已經授予過的對象改帳號。
/// 回傳每個對象的授予 id（照 `targets` 的順序）。
/// Grant several targets at once (one account choice) in one transaction — all of them or none. A target already
/// granted gets its accounts changed. Answers each target's grant id, in the order of `targets`.
pub async fn upsert_grants(db: &Db, key_group_id: i64, targets: &[Target], accounts: Option<&[String]>) -> sqlx::Result<(Vec<i64>, bool)> {
    let names = names_json(accounts);
    let now = now_db();
    let mut tx = db.write.begin().await?;
    let was = key_group_state(&mut tx, key_group_id).await?;
    let mut ids = Vec::with_capacity(targets.len());
    for target in targets {
        let (tunnel, tunnel_group) = target.columns();
        let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM telepy_key_group_grant WHERE key_group_id = ? AND tunnel_id IS ? AND tunnel_group_id IS ?")
            .bind(key_group_id)
            .bind(tunnel)
            .bind(tunnel_group)
            .fetch_optional(&mut *tx)
            .await?;
        let id = match existing {
            Some(id) => {
                sqlx::query("UPDATE telepy_key_group_grant SET accounts = ? WHERE id = ?").bind(&names).bind(id).execute(&mut *tx).await?;
                id
            }
            None => sqlx::query("INSERT INTO telepy_key_group_grant (key_group_id, tunnel_id, tunnel_group_id, accounts, created_at) VALUES (?, ?, ?, ?, ?)")
                .bind(key_group_id)
                .bind(tunnel)
                .bind(tunnel_group)
                .bind(&names)
                .bind(&now)
                .execute(&mut *tx)
                .await?
                .last_insert_rowid(),
        };
        ids.push(id);
    }
    let changed = key_group_state(&mut tx, key_group_id).await? != was;
    tx.commit().await?;
    Ok((ids, changed))
}

/// 這個金鑰群組現在授予給哪些對象。/ What this key group is granted to now.
pub async fn grant_targets(db: &Db, key_group_id: i64) -> sqlx::Result<Vec<Target>> {
    let rows: Vec<(Option<i64>, Option<i64>)> = sqlx::query_as("SELECT tunnel_id, tunnel_group_id FROM telepy_key_group_grant WHERE key_group_id = ?")
        .bind(key_group_id)
        .fetch_all(&db.read)
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| match r {
            (Some(t), _) => Some(Target::Tunnel(t)),
            (None, Some(g)) => Some(Target::TunnelGroup(g)),
            (None, None) => None,
        })
        .collect())
}

/// 這批對象裡有幾個是新的（不在 `existing` 裡、也不重複算）：授予數上限只算它們。
/// How many of these targets are new (not in `existing`, each counted once): only they count against the cap.
pub fn new_targets(existing: &[Target], targets: &[Target]) -> usize {
    let mut seen: Vec<Target> = existing.to_vec();
    let mut n: usize = 0;
    for t in targets {
        if !seen.contains(t) {
            seen.push(*t);
            n = n.saturating_add(1);
        }
    }
    n
}

/// 回傳真的改了沒。/ Whether anything changed.
pub async fn set_grant_accounts(db: &Db, id: i64, accounts: Option<&[String]>) -> sqlx::Result<bool> {
    let names = names_json(accounts);
    let r = sqlx::query("UPDATE telepy_key_group_grant SET accounts = ? WHERE id = ? AND accounts IS NOT ?").bind(&names).bind(id).bind(&names).execute(&db.write).await?;
    Ok(r.rows_affected() > 0)
}

pub async fn delete_grant(db: &Db, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE id = ?").bind(id).execute(&db.write).await?;
    Ok(())
}

/// 一筆授予碰到的通道。/ Tunnels a grant reaches.
pub async fn grant_reach(db: &Db, g: &Grant) -> sqlx::Result<Vec<i64>> {
    match (g.tunnel_id, g.tunnel_group_id) {
        (Some(t), _) => Ok(vec![t]),
        (None, Some(tg)) => tunnel_group_members(db, tg).await,
        (None, None) => Ok(vec![]),
    }
}

/// 一個金鑰群組（經授予）碰到的所有通道。/ Every tunnel a key group reaches through its grants.
pub async fn key_group_reach(db: &Db, key_group_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(
        "SELECT tunnel_id FROM telepy_key_group_grant WHERE key_group_id = ?1 AND tunnel_id IS NOT NULL \
         UNION SELECT m.tunnel_id FROM telepy_key_group_grant gr JOIN telepy_tunnel_group_member m ON m.group_id = gr.tunnel_group_id \
         WHERE gr.key_group_id = ?1",
    )
    .bind(key_group_id)
    .fetch_all(&db.read)
    .await
}

/// 失去一條通道的存取（取消分享 / 離開 / 到期）：他的分組與他的金鑰群組對這條通道的授予都拿掉。
/// Lost access to a tunnel: drop it from their tunnel group and drop their key groups' grants to it.
pub async fn forget_tunnel_for_user(db: &Db, user_id: i64, tunnel_id: i64) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE user_id = ? AND tunnel_id = ?").bind(user_id).bind(tunnel_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE tunnel_id = ? AND key_group_id IN (SELECT id FROM telepy_key_group WHERE user_id = ?)")
        .bind(tunnel_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_checked() {
        assert_eq!(normalize_name("  Prod   web ").unwrap(), "Prod web");
        assert_eq!(normalize_name("家裡的機器").unwrap(), "家裡的機器");
        assert!(normalize_name("   ").is_err());
        assert!(normalize_name(&"x".repeat(MAX_NAME_CHARS + 1)).is_err());
        assert!(normalize_name(&"字".repeat(MAX_NAME_CHARS)).is_ok());
        assert!(normalize_name("a\u{7}b").is_err());
    }

    #[test]
    fn only_new_targets_count_against_the_cap() {
        let have = [Target::Tunnel(1), Target::TunnelGroup(1)];
        // 同一個 id 的通道與通道群組是不同的對象；重複的只算一次。/ A tunnel and a tunnel group with one id differ; repeats count once.
        assert_eq!(new_targets(&have, &[Target::Tunnel(1), Target::TunnelGroup(1)]), 0);
        assert_eq!(new_targets(&have, &[Target::TunnelGroup(1), Target::Tunnel(2), Target::Tunnel(2), Target::TunnelGroup(2)]), 2);
        assert_eq!(new_targets(&[], &[]), 0);
    }

    #[test]
    fn grant_accounts_are_normalised() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(normalize_accounts(None).unwrap(), None);
        assert_eq!(normalize_accounts(Some(&s(&[" deploy", "ubuntu", "deploy"]))).unwrap(), Some(s(&["deploy", "ubuntu"])));
        assert!(normalize_accounts(Some(&[])).is_err());
        assert!(normalize_accounts(Some(&s(&["  "]))).is_err());
        assert!(normalize_accounts(Some(&s(&["a\nb"]))).is_err());
        let many: Vec<String> = (0..=MAX_GRANT_ACCOUNTS).map(|i| format!("u{i}")).collect();
        assert!(normalize_accounts(Some(&many)).is_err());
    }

    #[test]
    fn descriptions_are_trimmed_and_checked() {
        assert_eq!(normalize_description("  web servers\r\nin Tokyo  ").unwrap(), "web servers\nin Tokyo");
        assert_eq!(normalize_description("").unwrap(), "");
        assert!(normalize_description("tab\there").is_ok());
        assert!(normalize_description("bell\u{7}").is_err());
        assert!(normalize_description(&"字".repeat(MAX_DESCRIPTION_CHARS)).is_ok());
        assert!(normalize_description(&"x".repeat(MAX_DESCRIPTION_CHARS + 1)).is_err());
    }

    #[test]
    fn bad_label_json_counts_as_none() {
        assert_eq!(parse_labels("nope"), Vec::<String>::new());
        assert_eq!(parse_labels(r#"["env=prod","web"]"#), vec!["env=prod".to_string(), "web".to_string()]);
    }

    #[test]
    fn bad_account_json_counts_as_all() {
        assert_eq!(parse_names(Some("not json")), None);
        assert_eq!(parse_names(None), None);
        assert_eq!(parse_names(Some(r#"["a","b"]"#)), Some(vec!["a".to_string(), "b".to_string()]));
    }
}
