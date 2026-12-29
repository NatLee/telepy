//! 裝置金鑰清單（哪些使用者金鑰該裝到哪台裝置、只裝到哪些帳號）、Telepy 實際裝過的金鑰、各 OS 帳號的同步狀態，
//! 以及手動從 authorized_keys 移除的行（7 天內可還原）。
//! Device key lists (with an optional per-account restriction), the keys Telepy actually installed, per-account
//! sync status, and lines removed from authorized_keys by hand (restorable for 7 days).

use crate::util::TimeMath;
use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::device_keys::change::KeyTx;
use crate::util::now_db;

/// 清單的一列，連同金鑰本身與擁有者名稱。
#[derive(Debug, Clone, FromRow)]
pub struct Entry {
    pub tunnel_id: i64,
    pub user_key_id: i64,
    pub user_id: i64,
    pub owner_username: String,
    pub name: String,
    pub key: String,
    pub added_by_id: i64,
    pub created_at: String,
    /// 金鑰的到期時間：到期的不再裝到裝置上（已裝的會被移除）。/ Key expiry: expired keys leave the device.
    pub expires_at: Option<String>,
    /// 只裝到這些帳號（username id 的 JSON 陣列）；NULL = 擁有者能用的每個帳號。/ Chosen accounts (JSON ids); NULL = every allowed one.
    pub accounts: Option<String>,
    /// 經由金鑰群組授予（不是直接在清單上）：哪個金鑰群組、叫什麼。/ Granted through a key group (not listed directly).
    pub via_group: Option<i64>,
    pub group_name: Option<String>,
    /// 授予的對象是通道群組時：哪一組。/ When the grant targets a tunnel group: which one.
    pub via_tunnel_group: Option<i64>,
    pub tunnel_group_name: Option<String>,
    /// 授予只裝到這些帳號名稱（JSON）；NULL = 全部。/ The grant's account names (JSON); NULL = all.
    pub account_names: Option<String>,
    /// 金鑰擁有者的帳號還啟用著嗎：停用的不再裝到裝置上（Telepy 裝過的會被移除；清單留著，重新啟用就回來）。
    /// Whether the key owner's account is active: a disabled owner's keys leave the device (the list stays).
    pub owner_active: bool,
}

impl Entry {
    /// 選定的帳號 id；None = 全部。壞掉的 JSON 當成全部。/ The chosen username ids; None = all (bad JSON counts as all).
    pub fn account_ids(&self) -> Option<Vec<i64>> {
        parse_accounts(self.accounts.as_deref())
    }

    /// 授予選定的帳號名稱；None = 全部。/ The grant's chosen account names; None = all.
    pub fn grant_accounts(&self) -> Option<Vec<String>> {
        super::groups::parse_names(self.account_names.as_deref())
    }

    /// 直接在清單上（不是經由群組）。/ Listed directly, not through a group.
    pub fn is_direct(&self) -> bool {
        self.via_group.is_none()
    }

    /// 這一列允不允許某個帳號（id 與名稱）。/ Whether this entry covers an account (by id and name).
    pub fn covers(&self, id: i64, name: &str) -> bool {
        if self.account_ids().is_some_and(|c| !c.contains(&id)) {
            return false;
        }
        !self.grant_accounts().is_some_and(|c| !c.iter().any(|n| n == name))
    }
}

/// `accounts` 欄位的 JSON → id 清單。/ The `accounts` column → ids.
pub fn parse_accounts(json: Option<&str>) -> Option<Vec<i64>> {
    let v: Vec<i64> = serde_json::from_str(json?).ok()?;
    Some(v)
}

/// 手動從某帳號的 authorized_keys 移除的一批行。/ One batch of lines removed from an account's authorized_keys by hand.
#[derive(Debug, Clone, FromRow)]
pub struct Removal {
    pub id: i64,
    pub tunnel_id: i64,
    pub username: String,
    /// 移掉的原始行（JSON 陣列）。/ The raw lines removed (JSON array).
    pub lines: String,
    /// 移掉幾把金鑰。/ Keys removed.
    pub keys: i64,
    pub removed_by_id: i64,
    pub removed_by: String,
    pub removed_at: String,
    pub restored_at: Option<String>,
    /// 從哪個檔移除的（NULL = 記這一欄之前）。/ The file the lines were removed from (NULL = before this was recorded).
    pub file: Option<String>,
    /// 在哪台機器上移除的。/ The machine they were removed on.
    pub machine: Option<String>,
}

impl Removal {
    pub fn raw_lines(&self) -> Vec<String> {
        serde_json::from_str(&self.lines).unwrap_or_default()
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct Installed {
    pub tunnel_id: i64,
    pub username: String,
    pub key_bare: String,
    pub fingerprint: String,
    pub user_key_id: Option<i64>,
    pub user_id: Option<i64>,
    pub installed_at: String,
    /// 寫在哪個檔（NULL = 記這一欄之前寫的）。/ The file it was written to (NULL = before this was recorded).
    pub file: Option<String>,
}

/// 留在共用金鑰檔裡、名下帳號已經不讀那個檔的金鑰。/ A key left in a shared key file its account no longer reads.
#[derive(Debug, Clone, FromRow)]
pub struct Stranded {
    pub file: String,
    pub key_bare: String,
    pub username: String,
    pub fingerprint: String,
    /// 金鑰擁有者（刪除前的預覽要列名字）。/ The key's owner (the delete preview names it).
    pub user_id: Option<i64>,
}

#[derive(Debug, Clone, FromRow)]
pub struct SyncStatus {
    pub username: String,
    pub ok: bool,
    pub error: Option<String>,
    pub synced_at: String,
    /// 檔案與紀錄還沒對過（見 `schema/columns.rs` 的欄位說明）。/ The file and the records are not settled (see the column's note in `schema/columns.rs`).
    pub unsettled: bool,
}

const ENTRY_SELECT: &str = "SELECT e.tunnel_id, e.user_key_id, e.user_id, a.username AS owner_username, k.host_friendly_name AS name, k.key, \
     e.added_by_id, e.created_at, k.expires_at, e.accounts, NULL AS via_group, NULL AS group_name, NULL AS via_tunnel_group, \
     NULL AS tunnel_group_name, NULL AS account_names, a.is_active AS owner_active FROM telepy_device_key e \
     JOIN authorized_keys_userauthorizedkeys k ON k.id = e.user_key_id JOIN auth_user a ON a.id = e.user_id";

/// 經由金鑰群組授予的列（每次現算）：授予給通道的，加上授予給通道群組、而這條通道在**同一個人**的那組裡的。
/// 金鑰必須屬於群組的主人。`{where}` 用 `g.tunnel_id` / `kg.user_id` 篩。
/// Entries derived from key group grants (computed every time): grants to the tunnel itself, plus grants to a
/// tunnel group that holds the tunnel for the **same person**. Keys must belong to the group's owner.
const GROUP_ENTRY_SELECT: &str = "WITH g AS ( \
       SELECT gr.key_group_id, gr.tunnel_id, gr.accounts, gr.created_at, NULL AS tunnel_group_id, NULL AS tg_name, NULL AS tg_user \
         FROM telepy_key_group_grant gr WHERE gr.tunnel_id IS NOT NULL \
       UNION ALL \
       SELECT gr.key_group_id, m.tunnel_id, gr.accounts, gr.created_at, tg.id, tg.name, tg.user_id \
         FROM telepy_key_group_grant gr JOIN telepy_tunnel_group tg ON tg.id = gr.tunnel_group_id \
         JOIN telepy_tunnel_group_member m ON m.group_id = tg.id AND m.user_id = tg.user_id \
     ) \
     SELECT g.tunnel_id, m.user_key_id, kg.user_id, a.username AS owner_username, k.host_friendly_name AS name, k.key, \
     kg.user_id AS added_by_id, g.created_at, k.expires_at, NULL AS accounts, kg.id AS via_group, kg.name AS group_name, \
     g.tunnel_group_id AS via_tunnel_group, g.tg_name AS tunnel_group_name, g.accounts AS account_names, a.is_active AS owner_active \
     FROM g JOIN telepy_key_group kg ON kg.id = g.key_group_id \
     JOIN telepy_key_group_membership m ON m.group_id = kg.id \
     JOIN authorized_keys_userauthorizedkeys k ON k.id = m.user_key_id AND k.user_id = kg.user_id \
     JOIN auth_user a ON a.id = kg.user_id \
     WHERE (g.tg_user IS NULL OR g.tg_user = kg.user_id)";

/// 直接在清單上的（不含群組授予的）。/ Entries listed directly (not the ones from group grants).
pub async fn entries_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<Entry>> {
    sqlx::query_as(&format!("{ENTRY_SELECT} WHERE e.tunnel_id = ? ORDER BY e.id")).bind(tunnel_id).fetch_all(&db.read).await
}

/// 哪些清單。/ Which lists.
#[derive(Debug, Clone, Copy)]
pub enum Of {
    /// 這台裝置的，每個人的金鑰。/ This device's, with everybody's keys.
    Device(i64),
    /// 這個人的金鑰，在每台裝置上的。/ This person's keys, on every device.
    Person(i64),
    /// 這把金鑰，在每台裝置上的。/ This key, on every device.
    Key(i64),
}

/// 讓金鑰出現在裝置上的全部來源：直接在清單上的 + 群組授予的（同一把金鑰可能有好幾列）。
/// Everything that puts keys on devices: direct entries plus group grants (a key may appear more than once).
pub async fn effective_entries(conn: &mut SqliteConnection, of: Of) -> sqlx::Result<Vec<Entry>> {
    let (id, direct, through_groups) = match of {
        Of::Device(id) => (id, "WHERE e.tunnel_id = ? ORDER BY e.id", "AND g.tunnel_id = ? ORDER BY kg.id, m.user_key_id, g.tunnel_group_id"),
        Of::Person(id) => (id, "WHERE e.user_id = ? ORDER BY e.id", "AND kg.user_id = ? ORDER BY g.tunnel_id, kg.id, m.user_key_id, g.tunnel_group_id"),
        Of::Key(id) => (id, "WHERE e.user_key_id = ? ORDER BY e.id", "AND m.user_key_id = ? ORDER BY g.tunnel_id, kg.id, g.tunnel_group_id"),
    };
    let mut entries: Vec<Entry> = sqlx::query_as(&format!("{ENTRY_SELECT} {direct}")).bind(id).fetch_all(&mut *conn).await?;
    entries.extend(sqlx::query_as::<_, Entry>(&format!("{GROUP_ENTRY_SELECT} {through_groups}")).bind(id).fetch_all(conn).await?);
    Ok(entries)
}

/// 兩種來源從同一份快照讀：金鑰從群組改成直接加（或反過來）的那一刻，分兩次讀可能兩邊都讀不到。
/// Both sources from one snapshot: read apart, a key going from a group to a direct entry (or back) could be missed by both.
async fn effective_now(db: &Db, of: Of) -> sqlx::Result<Vec<Entry>> {
    let mut tx = db.read.begin().await?;
    let entries = effective_entries(&mut tx, of).await?;
    tx.commit().await?;
    Ok(entries)
}

pub async fn effective_entries_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<Entry>> {
    effective_now(db, Of::Device(tunnel_id)).await
}

pub async fn effective_entries_for_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<Entry>> {
    effective_now(db, Of::Person(user_id)).await
}

/// 加進清單；已存在回 false。`accounts` = 只裝到這些帳號（None = 全部）。/ Add to the list; false when it was already there.
pub async fn add_entry(tx: &mut KeyTx, tunnel_id: i64, user_key_id: i64, user_id: i64, added_by_id: i64, accounts: Option<&[i64]>) -> sqlx::Result<bool> {
    let r = sqlx::query("INSERT OR IGNORE INTO telepy_device_key (tunnel_id, user_key_id, user_id, added_by_id, created_at, accounts) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(tunnel_id)
        .bind(user_key_id)
        .bind(user_id)
        .bind(added_by_id)
        .bind(now_db())
        .bind(accounts.map(|a| serde_json::to_string(a).unwrap_or_default()))
        .execute(tx.conn())
        .await?;
    Ok(r.rows_affected() > 0)
}

/// 一個人現有的每一把金鑰都加進新通道的清單，跟通道同一筆交易（之後新增的金鑰要自己勾）。/ Every key a person has now
/// goes on a new tunnel's list, in the transaction that makes the tunnel (keys added later are theirs to tick).
pub async fn add_keys_of(tx: &mut SqliteConnection, tunnel_id: i64, user_id: i64) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO telepy_device_key (tunnel_id, user_key_id, user_id, added_by_id, created_at) SELECT ?, id, user_id, user_id, ? FROM authorized_keys_userauthorizedkeys WHERE user_id = ? ORDER BY id")
        .bind(tunnel_id)
        .bind(now_db())
        .bind(user_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// 改這把金鑰只裝到哪些帳號（None = 全部）。回傳真的改了沒（沒這一列、或本來就是這樣 = false）。
/// Change the chosen accounts (None = all); whether anything changed (not listed, or already so = false).
pub async fn set_entry_accounts(tx: &mut KeyTx, tunnel_id: i64, user_key_id: i64, accounts: Option<&[i64]>) -> sqlx::Result<bool> {
    let value = accounts.map(|a| serde_json::to_string(a).unwrap_or_default());
    let r = sqlx::query("UPDATE telepy_device_key SET accounts = ? WHERE tunnel_id = ? AND user_key_id = ? AND accounts IS NOT ?")
        .bind(&value)
        .bind(tunnel_id)
        .bind(user_key_id)
        .bind(&value)
        .execute(tx.conn())
        .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn delete_entry(tx: &mut KeyTx, tunnel_id: i64, user_key_id: i64) -> sqlx::Result<bool> {
    let r = sqlx::query("DELETE FROM telepy_device_key WHERE tunnel_id = ? AND user_key_id = ?").bind(tunnel_id).bind(user_key_id).execute(tx.conn()).await?;
    Ok(r.rows_affected() > 0)
}

/// 金鑰被刪除：從每台裝置的清單移除（已裝上的由同步移除）。
pub async fn delete_entries_for_key(tx: &mut KeyTx, user_key_id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM telepy_device_key WHERE user_key_id = ?").bind(user_key_id).execute(tx.conn()).await?;
    Ok(())
}

/// 金鑰群組授予碰到的通道（直接授予的 ∪ 授予的通道群組裡的）。/ Tunnels reached by key group grants.
const GRANTED_TUNNELS: &str = "SELECT tunnel_id FROM telepy_key_group_grant WHERE tunnel_id IS NOT NULL \
     UNION SELECT m.tunnel_id FROM telepy_key_group_grant gr JOIN telepy_tunnel_group_member m ON m.group_id = gr.tunnel_group_id";

/// 用到這把金鑰的隧道（在清單上、經它所在的任一群組授予、或已裝上）。
/// Tunnels that use this key: listed, granted through any of its groups, or installed.
pub async fn tunnels_with_key(db: &Db, user_key_id: i64) -> sqlx::Result<Vec<i64>> {
    let mut v: Vec<i64> = sqlx::query_scalar(
        "SELECT tunnel_id FROM telepy_device_key WHERE user_key_id = ? UNION SELECT tunnel_id FROM telepy_device_key_installed WHERE user_key_id = ?",
    )
    .bind(user_key_id)
    .bind(user_key_id)
    .fetch_all(&db.read)
    .await?;
    for g in super::groups::key_groups_of_key(db, user_key_id).await? {
        for t in super::groups::key_group_reach(db, g).await? {
            if !v.contains(&t) {
                v.push(t);
            }
        }
    }
    Ok(v)
}

/// 有清單、有群組授予或有已裝金鑰的隧道（同步迴圈要看的範圍）。/ Tunnels the sync loop looks at.
pub async fn tunnels_with_state(db: &Db) -> sqlx::Result<Vec<i64>> {
    // 也包含還有帳號「沒對過」的通道（清單、紀錄、授予都空了，但上次同步停在中途）。/ Also tunnels with an unsettled
    // account (no list, record or grant left, but the last sync stopped half way).
    sqlx::query_scalar(&format!(
        "SELECT tunnel_id FROM telepy_device_key UNION SELECT tunnel_id FROM telepy_device_key_installed \
         UNION SELECT tunnel_id FROM telepy_device_key_sync WHERE unsettled = 1 UNION SELECT tunnel_id FROM telepy_device_key_stranded \
         UNION {GRANTED_TUNNELS}"
    ))
        .fetch_all(&db.read)
        .await
}

pub async fn installed_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<Installed>> {
    sqlx::query_as(
        "SELECT tunnel_id, username, key_bare, fingerprint, user_key_id, user_id, installed_at, file FROM telepy_device_key_installed WHERE tunnel_id = ? ORDER BY id",
    )
    .bind(tunnel_id)
    .fetch_all(&db.read)
    .await
}

/// 某人的金鑰被 Telepy 裝在哪：(隧道, 帳號) 各一列。/ Where Telepy installed someone's keys: one row per (tunnel, account).
pub async fn installed_accounts_of_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as("SELECT DISTINCT tunnel_id, username FROM telepy_device_key_installed WHERE user_id = ? ORDER BY tunnel_id, username").bind(user_id).fetch_all(&db.read).await
}

/// 記下一筆「已裝」（已經有就略過）。同步用整批的 [`installed_insert_many`]；這個留給測試與單筆的補記。
/// Record one "installed" row (skipped when it exists). The sync uses [`installed_insert_many`]; this one is for tests
/// and single rows.
pub async fn installed_insert(db: &Db, tunnel_id: i64, username: &str, key_bare: &str, fingerprint: &str, user_key_id: Option<i64>, user_id: Option<i64>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO telepy_device_key_installed (tunnel_id, username, key_bare, fingerprint, user_key_id, user_id, installed_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(tunnel_id)
    .bind(username)
    .bind(key_bare)
    .bind(fingerprint)
    .bind(user_key_id)
    .bind(user_id)
    .bind(now_db())
    .execute(&db.write)
    .await?;
    Ok(())
}

/// 一筆要記下的「已裝」。/ One "installed" record to write.
pub struct NewInstalled<'a> {
    pub username: &'a str,
    pub key_bare: &'a str,
    pub fingerprint: &'a str,
    pub user_key_id: i64,
    pub user_id: i64,
}

/// 一次記下好幾筆「已裝」，全有或全無（已經有的略過）：只記了一半的話，沒寫進檔案的金鑰會被當成已裝上。
/// Record several "installed" rows, all or none (existing ones are skipped): half of them would let a key that never
/// reached the file read as installed.
/// `file` = 這次開到的檔（已有的紀錄也改記這個檔）。/ `file` = the file this sync opened (existing records now name it too).
pub async fn installed_insert_many(db: &Db, tunnel_id: i64, rows: &[NewInstalled<'_>], file: &str) -> sqlx::Result<()> {
    let now = now_db();
    let mut tx = db.begin_write().await?;
    for r in rows {
        sqlx::query(
            "INSERT INTO telepy_device_key_installed (tunnel_id, username, key_bare, fingerprint, user_key_id, user_id, installed_at, file) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (tunnel_id, username, key_bare) DO UPDATE SET file = excluded.file",
        )
        .bind(tunnel_id)
        .bind(r.username)
        .bind(r.key_bare)
        .bind(r.fingerprint)
        .bind(r.user_key_id)
        .bind(r.user_id)
        .bind(&now)
        .bind(file)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// 這些紀錄的帳號不再讀它們寫進去的檔：紀錄搬成「留在檔裡」（一個 transaction）。/ These records' account no longer
/// reads the file they were written to: they become stranded lines (one transaction).
pub async fn strand(db: &Db, tunnel_id: i64, records: &[&Installed]) -> sqlx::Result<()> {
    let mut tx = db.begin_write().await?;
    for r in records {
        let Some(file) = &r.file else { continue };
        sqlx::query("INSERT OR IGNORE INTO telepy_device_key_stranded (tunnel_id, file, key_bare, fingerprint, username, user_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
            .bind(tunnel_id)
            .bind(file)
            .bind(&r.key_bare)
            .bind(&r.fingerprint)
            .bind(&r.username)
            .bind(r.user_id)
            .bind(now_db())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM telepy_device_key_installed WHERE tunnel_id = ? AND username = ? AND key_bare = ?").bind(tunnel_id).bind(&r.username).bind(&r.key_bare).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// 裝過的與留在檔裡的，從同一個讀取交易（一份快照）：一把金鑰在兩張表之間搬（[`strand`]、[`stranded_settled`]）時，分兩次
/// 讀可能兩邊都讀不到它。/ Installed and stranded rows from one read transaction (one snapshot): read separately, a key
/// moving between the two tables ([`strand`], [`stranded_settled`]) could be missed by both reads.
pub async fn installed_and_stranded(db: &Db, tunnel_id: i64) -> sqlx::Result<(Vec<Installed>, Vec<Stranded>)> {
    let mut tx = db.read.begin().await?;
    let installed = sqlx::query_as("SELECT tunnel_id, username, key_bare, fingerprint, user_key_id, user_id, installed_at, file FROM telepy_device_key_installed WHERE tunnel_id = ? ORDER BY id").bind(tunnel_id).fetch_all(&mut *tx).await?;
    let stranded = sqlx::query_as("SELECT file, key_bare, username, fingerprint, user_id FROM telepy_device_key_stranded WHERE tunnel_id = ? ORDER BY file, key_bare").bind(tunnel_id).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok((installed, stranded))
}

pub async fn stranded_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<Stranded>> {
    sqlx::query_as("SELECT file, key_bare, username, fingerprint, user_id FROM telepy_device_key_stranded WHERE tunnel_id = ? ORDER BY file, key_bare").bind(tunnel_id).fetch_all(&db.read).await
}

/// 這個檔處理過了：留在裡面的這幾把，沒人要的已經拿掉、有人要的歸到那個人名下。/ This file was dealt with: of these keys,
/// the unwanted ones left it and the wanted ones are recorded for whoever wants them.
pub async fn stranded_settled(db: &Db, tunnel_id: i64, file: &str, keys: &[String]) -> sqlx::Result<()> {
    for k in keys {
        sqlx::query("DELETE FROM telepy_device_key_stranded WHERE tunnel_id = ? AND file = ? AND key_bare = ?").bind(tunnel_id).bind(file).bind(k).execute(&db.write).await?;
    }
    Ok(())
}

pub async fn installed_delete(db: &Db, tunnel_id: i64, username: &str, key_bare: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM telepy_device_key_installed WHERE tunnel_id = ? AND username = ? AND key_bare = ?")
        .bind(tunnel_id)
        .bind(username)
        .bind(key_bare)
        .execute(&db.write)
        .await?;
    Ok(())
}

pub async fn sync_set(db: &Db, tunnel_id: i64, username: &str, error: Option<&str>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO telepy_device_key_sync (tunnel_id, username, ok, error, synced_at) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT (tunnel_id, username) DO UPDATE SET ok = excluded.ok, error = excluded.error, synced_at = excluded.synced_at",
    )
    .bind(tunnel_id)
    .bind(username)
    .bind(error.is_none())
    .bind(error)
    .bind(now_db())
    .execute(&db.write)
    .await?;
    Ok(())
}

/// 標上 / 清掉「還沒對過」（一個檔案單位的每個帳號一起，同一個 transaction）。還沒有狀態列的帳號先建一列。
/// Set or clear "unsettled" for every account of a file unit, in one transaction. An account without a status row yet
/// gets one.
pub async fn sync_unsettled(db: &Db, tunnel_id: i64, usernames: &[&str], unsettled: bool) -> sqlx::Result<()> {
    let now = now_db();
    let mut tx = db.begin_write().await?;
    for u in usernames {
        sqlx::query(
            "INSERT INTO telepy_device_key_sync (tunnel_id, username, ok, error, synced_at, unsettled) VALUES (?, ?, 1, NULL, ?, ?) \
             ON CONFLICT (tunnel_id, username) DO UPDATE SET unsettled = excluded.unsettled",
        )
        .bind(tunnel_id)
        .bind(u)
        .bind(&now)
        .bind(unsettled)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

pub async fn sync_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<SyncStatus>> {
    sqlx::query_as("SELECT username, ok, error, synced_at, unsettled FROM telepy_device_key_sync WHERE tunnel_id = ? ORDER BY username")
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

pub async fn sync_delete(db: &Db, tunnel_id: i64, username: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM telepy_device_key_sync WHERE tunnel_id = ? AND username = ?").bind(tunnel_id).bind(username).execute(&db.write).await?;
    Ok(())
}

/// 記下一次手動移除（還原用）。回傳紀錄 id。/ Record a manual removal so it can be undone; returns the record id.
/// 一次手動移除。/ One manual removal.
pub struct NewRemoval<'a> {
    pub username: &'a str,
    /// 從哪個檔移除（還原只寫回這裡）。/ The file removed from (a restore writes back only there).
    pub file: &'a str,
    /// 哪台機器（還原只在同一台）。/ Which machine (a restore only on the same one).
    pub machine: &'a str,
    pub lines: &'a [String],
    pub keys: usize,
    pub removed_by_id: i64,
    pub removed_by: &'a str,
}

pub async fn removal_insert(db: &Db, tunnel_id: i64, r: NewRemoval<'_>) -> sqlx::Result<i64> {
    let r = sqlx::query("INSERT INTO telepy_device_key_removal (tunnel_id, username, lines, keys, removed_by_id, removed_by, removed_at, file, machine) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(tunnel_id)
        .bind(r.username)
        .bind(serde_json::to_string(r.lines).unwrap_or_else(|_| "[]".into()))
        .bind(r.keys as i64)
        .bind(r.removed_by_id)
        .bind(r.removed_by)
        .bind(now_db())
        .bind(r.file)
        .bind(r.machine)
        .execute(&db.write)
        .await?;
    Ok(r.last_insert_rowid())
}

const REMOVAL_SELECT: &str = "SELECT id, tunnel_id, username, lines, keys, removed_by_id, removed_by, removed_at, restored_at, file, machine FROM telepy_device_key_removal";

pub async fn removal_by_id(db: &Db, tunnel_id: i64, id: i64) -> sqlx::Result<Option<Removal>> {
    sqlx::query_as(&format!("{REMOVAL_SELECT} WHERE tunnel_id = ? AND id = ?")).bind(tunnel_id).bind(id).fetch_optional(&db.read).await
}

/// 這台裝置最近的移除（新的在前）。/ Recent removals on this device, newest first.
pub async fn removals_for_tunnel(db: &Db, tunnel_id: i64, limit: i64) -> sqlx::Result<Vec<Removal>> {
    sqlx::query_as(&format!("{REMOVAL_SELECT} WHERE tunnel_id = ? ORDER BY id DESC LIMIT ?")).bind(tunnel_id).bind(limit).fetch_all(&db.read).await
}

/// 標記為已還原（compare-and-set：已還原的不再改）。回傳是否由這次標記。/ Mark restored (compare-and-set).
pub async fn removal_mark_restored(db: &Db, id: i64) -> sqlx::Result<bool> {
    let r = sqlx::query("UPDATE telepy_device_key_removal SET restored_at = ? WHERE id = ? AND restored_at IS NULL").bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(r.rows_affected() > 0)
}

/// 移除紀錄只留這麼久（之後就不能還原了）。/ Removal records (and the undo) are kept this long.
pub const REMOVAL_RETENTION_DAYS: i64 = 7;

/// 清掉過期的移除紀錄。/ Purge expired removal records.
pub async fn removals_purge(db: &Db) -> sqlx::Result<u64> {
    let cutoff = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(REMOVAL_RETENTION_DAYS)));
    Ok(sqlx::query("DELETE FROM telepy_device_key_removal WHERE removed_at < ?").bind(cutoff).execute(&db.write).await?.rows_affected())
}

/// 這條通道的裝置上，Telepy 做過什麼、對過了沒，都忘掉。跟通道同一筆交易（[`super::tunnels::delete_and`]）：沒刪成的通道還知道它的裝置上有什麼。
/// What Telepy did on this tunnel's device, and whether it was checked, is forgotten. In the transaction that deletes the tunnel
/// ([`super::tunnels::delete_and`]): one that isn't deleted after all still knows what is on its device.
pub async fn forget_device(conn: &mut SqliteConnection, tunnel_id: i64) -> sqlx::Result<()> {
    for rows in [
        "DELETE FROM telepy_device_key_installed WHERE tunnel_id = ?",
        "DELETE FROM telepy_device_key_sync WHERE tunnel_id = ?",
        "DELETE FROM telepy_device_key_removal WHERE tunnel_id = ?",
        "DELETE FROM telepy_device_key_stranded WHERE tunnel_id = ?",
    ] {
        sqlx::query(rows).bind(tunnel_id).execute(&mut *conn).await?;
    }
    Ok(())
}

/// 通道已經不在了，收拾還寫著它的。/ The tunnel is gone already: what still names it is cleared.
pub async fn delete_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<()> {
    let mut tx = db.begin_write().await?;
    forget_device(&mut tx, tunnel_id).await?;
    sqlx::query("DELETE FROM telepy_device_key WHERE tunnel_id = ?").bind(tunnel_id).execute(&mut *tx).await?;
    tx.commit().await
}

/// 記下這條通道的裝置最後一次成功的探測。/ Remember the last successful probe of this tunnel's device.
pub async fn platform_remember(db: &Db, tunnel_id: i64, windows: bool) -> sqlx::Result<()> {
    // 只寫還在的通道：刪掉之後才完成的探測不能留下孤兒列。/ Only for a tunnel that still exists: a probe finishing after
    // the delete must not leave an orphan row.
    sqlx::query(
        "INSERT INTO telepy_device_platform (tunnel_id, windows, probed_at) SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM authorized_keys_reverseserverauthorizedkeys WHERE id = ?) \
         ON CONFLICT(tunnel_id) DO UPDATE SET windows = excluded.windows, probed_at = excluded.probed_at",
    )
    .bind(tunnel_id)
    .bind(windows)
    .bind(now_db())
    .bind(tunnel_id)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// 這條通道的裝置最後一次成功的探測：是不是 Windows；None = 還沒有成功過。/ The last successful probe of this tunnel's
/// device: Windows or not; None = none has succeeded yet.
pub async fn platform_known(db: &Db, tunnel_id: i64) -> sqlx::Result<Option<bool>> {
    sqlx::query_scalar("SELECT windows FROM telepy_device_platform WHERE tunnel_id = ?").bind(tunnel_id).fetch_optional(&db.read).await
}

/// 這條通道後面可能換了一台機器：探到的平台不算了（重新探測就有）。安裝紀錄留著——可能還是同一台（只是 host key 換了），
/// 撤銷的金鑰要靠它們才移得掉。/ The tunnel may now lead to another machine: the probed platform no longer holds (a new
/// probe brings it back). The install records stay — it may still be the same machine (only its host key changed), and
/// revoked keys can only be removed through them.
pub async fn platform_forget(db: &Db, tunnel_id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM telepy_device_platform WHERE tunnel_id = ?").bind(tunnel_id).execute(&db.write).await?;
    Ok(())
}
