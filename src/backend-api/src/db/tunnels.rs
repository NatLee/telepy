//! 隧道（ReverseServerAuthorizedKeys）與目標主機使用者名稱（ReverseServerUsernames）。

use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct Tunnel {
    pub id: i64,
    pub user_id: i64,
    pub host_friendly_name: String,
    pub key: String,
    pub reverse_port: i64,
    pub description: Option<String>,
    pub default_username_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    /// 開 session 前要 step-up（見 `crate::step_up`）。/ Sessions need a step-up first (see `crate::step_up`).
    pub require_step_up: bool,
    /// 網頁終端機要錄影（見 `crate::recording`）。/ Web terminal sessions are recorded (see `crate::recording`).
    pub record_sessions: bool,
    /// 網頁終端機斷線時：`user` = 照使用者的選擇保留 shell、`never` = 一律立刻結束（見 `crate::terminal_detach`）。
    /// When a web terminal's socket drops: `user` = keep the shell per the user's choice, `never` = always end it at once.
    pub terminal_detach_policy: String,
    /// 裝置設定成怎麼連 Telepy：`ssh` / `websocket`；還不知道 = None（見 [`set_way_in`]、[`fill_way_in`]）。
    /// How the device is set up to reach Telepy: `ssh` / `websocket`; None = not known yet.
    pub way_in: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct Username {
    pub id: i64,
    pub user_id: i64,
    pub reverse_server_id: i64,
    pub username: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Username + creator's auth_user.username (for the `created_by` field).
#[derive(Debug, Clone, FromRow)]
pub struct UsernameWithCreator {
    pub id: i64,
    pub user_id: i64,
    pub reverse_server_id: i64,
    pub username: String,
    pub created_at: String,
    pub updated_at: String,
    pub created_by: String,
}

const T_COLS: &str = "id, user_id, host_friendly_name, key, reverse_port, description, default_username_id, created_at, updated_at, require_step_up, record_sessions, terminal_detach_policy, way_in";
const T: &str = "authorized_keys_reverseserverauthorizedkeys";
const U_COLS: &str = "id, user_id, reverse_server_id, username, created_at, updated_at";
const U: &str = "authorized_keys_reverseserverusernames";

/// 加入時記下裝置設定成怎麼連（一鍵加入、裝置下載的一次性腳本；重新加入就覆蓋）。值是 `ssh` / `websocket`。
/// Record how the device is set up to reach Telepy (one-command join, the one-time script it downloaded; a rejoin
/// overwrites it). Values: `ssh` / `websocket`.
pub async fn set_way_in(db: &Db, id: i64, way: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET way_in = ? WHERE id = ?")).bind(way).bind(id).execute(&db.write).await?;
    Ok(())
}

/// 還不知道怎麼加進來的（手動貼腳本、舊的隧道）：第一次連上時用那次的方式補上。
/// Not known yet (a script pasted by hand, an older tunnel): the first connection fills it in.
pub async fn fill_way_in(db: &Db, tunnel_id: i64, way: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET way_in = ? WHERE id = ? AND way_in IS NULL")).bind(way).bind(tunnel_id).execute(&db.write).await?;
    Ok(())
}

pub async fn by_id(db: &Db, id: i64) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

pub async fn all(db: &Db) -> sqlx::Result<Vec<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} ORDER BY id")).fetch_all(&db.read).await
}

pub async fn by_port(db: &Db, port: i64) -> sqlx::Result<Vec<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE reverse_port = ? ORDER BY id"))
        .bind(port)
        .fetch_all(&db.read)
        .await
}

pub async fn all_ports(db: &Db) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(&format!("SELECT reverse_port FROM {T}")).fetch_all(&db.read).await
}

pub async fn keys_for_user(db: &Db, user_id: i64) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(&format!("SELECT key FROM {T} WHERE user_id = ?")).bind(user_id).fetch_all(&db.read).await
}

/// 自己擁有的隧道的 (id, 名稱, 裝置金鑰)：個人金鑰標出「也是哪條隧道的裝置金鑰」用。
/// (id, name, device key) of the tunnels a user owns, to mark personal keys that double as one of them.
/// 每條通道的裝置金鑰：(id, 名稱, 公鑰)。/ Every tunnel's device key: (id, name, public key).
pub async fn all_device_keys(db: &Db) -> sqlx::Result<Vec<(i64, String, String)>> {
    sqlx::query_as(&format!("SELECT id, host_friendly_name, key FROM {T} ORDER BY id")).fetch_all(&db.read).await
}

pub async fn owned_device_keys(db: &Db, user_id: i64) -> sqlx::Result<Vec<(i64, String, String)>> {
    sqlx::query_as(&format!("SELECT id, host_friendly_name, key FROM {T} WHERE user_id = ? ORDER BY id")).bind(user_id).fetch_all(&db.read).await
}

/// `user_tunnels_queryset(user)`：owned ∪ shared，依 id 排序。
pub async fn visible_to(db: &Db, user_id: i64) -> sqlx::Result<Vec<Tunnel>> {
    sqlx::query_as(&format!(
        "SELECT {T_COLS} FROM {T} WHERE (? NOT IN (SELECT user_id FROM telepy_machine_identity) \
           AND (user_id = ? OR id IN (SELECT tunnel_id FROM tunnels_tunnelsharing WHERE shared_with_id = ? AND {live}))) \
           OR id IN (SELECT tunnel_id FROM telepy_machine_identity WHERE user_id = ?) ORDER BY id",
        live = super::sharing::live("")
    ))
    .bind(user_id)
    .bind(user_id)
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await
}

/// 以 `type base64` 前綴找隧道（gateway 的公鑰認證）。/ Tunnel whose key starts with the offered key.
pub async fn by_key_prefix(db: &Db, like: &str) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE key GLOB ? ORDER BY id LIMIT 1"))
        .bind(like)
        .fetch_optional(&db.read)
        .await
}

/// 「這把金鑰」的比對樣式：`type base64` 開頭（後面可以有註解）。用 `GLOB`，不用 `LIKE`：SQLite 的 `LIKE` 對 ASCII
/// 不分大小寫，而 base64 分——只差大小寫的是另一把金鑰，不能被認成這一把。`*` `?` `[` 是 GLOB 的特殊字元，逐一包起來。
/// The pattern for "this key": starts with `type base64` (a comment may follow). `GLOB`, never `LIKE`: SQLite's `LIKE`
/// ignores ASCII case and base64 does not, so a key that differs only in letter case is another key and must not be
/// taken for this one. GLOB's special characters are bracketed.
pub fn key_pattern(bare: &str) -> String {
    let mut out = String::with_capacity(bare.len().saturating_add(1));
    for c in bare.chars() {
        match c {
            '*' | '?' | '[' => {
                out.push('[');
                out.push(c);
                out.push(']');
            }
            c => out.push(c),
        }
    }
    out.push('*');
    out
}

/// 依名稱找（名稱全站唯一）。/ By name (names are unique across all users).
pub async fn by_name(db: &Db, name: &str) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE host_friendly_name = ?")).bind(name).fetch_optional(&db.read).await
}

/// 不分大小寫找名稱，完全相同的排前面。OpenSSH 會把 `HostName` 轉成小寫再交給 ProxyCommand 的 `%h`，所以名稱有大寫的
/// 隧道（`MyBox`）到閘道時是 `mybox`；SQLite 的 `lower()` 跟 OpenSSH 一樣只轉 ASCII。UNIQUE 是分大小寫的，所以可能有好幾條。
/// Names ignoring case, the exact one first. OpenSSH lowercases `HostName` before ProxyCommand's `%h`, so a tunnel named
/// `MyBox` reaches the gateway as `mybox`; SQLite's `lower()` folds ASCII only, like OpenSSH. UNIQUE is case-sensitive,
/// so several rows may match.
pub async fn by_name_ignoring_case(db: &Db, name: &str) -> sqlx::Result<Vec<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE lower(host_friendly_name) = lower(?) ORDER BY host_friendly_name = ? DESC, id"))
        .bind(name)
        .bind(name)
        .fetch_all(&db.read)
        .await
}

/// 名稱有沒有被用掉，不分大小寫（ssh 連線時主機名稱一律轉小寫，見 [`crate::tunnel_name`]）；`except` = 改名時的自己。
/// UNIQUE 本身分大小寫，所以新名稱在這裡擋。
/// Whether a name is taken ignoring case (ssh lowercases host names, see [`crate::tunnel_name`]); `except` = the tunnel
/// being renamed. The UNIQUE constraint is case-sensitive, so new names are checked here.
pub async fn name_taken_ignoring_case(db: &Db, name: &str, except: Option<i64>) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE lower(host_friendly_name) = lower(?) AND id != ?"))
        .bind(name)
        .bind(except.unwrap_or(-1))
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

/// 名稱全站唯一（UNIQUE）。/ Names are unique across all users.
pub async fn name_taken(db: &Db, name: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE host_friendly_name = ?")).bind(name).fetch_one(&db.read).await?;
    Ok(n > 0)
}

pub async fn exists_name_for_user(db: &Db, user_id: i64, name: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE user_id = ? AND host_friendly_name = ?"))
        .bind(user_id)
        .bind(name)
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

pub struct NewTunnel<'a> {
    pub user_id: i64,
    pub host_friendly_name: &'a str,
    pub key: &'a str,
    pub reverse_port: i64,
    pub description: Option<&'a str>,
    pub default_username_id: Option<i64>,
}

/// 開 / 關錄影。/ Turn recording on or off.
pub async fn set_record_sessions(db: &Db, id: i64, on: bool) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET record_sessions = ?, updated_at = ? WHERE id = ?")).bind(on).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

/// 設定斷線保留政策（`user` / `never`）。/ Set the detach policy (`user` / `never`).
pub async fn set_terminal_detach_policy(db: &Db, id: i64, policy: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET terminal_detach_policy = ?, updated_at = ? WHERE id = ?")).bind(policy).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

/// 開 / 關 step-up。/ Turn step-up on or off.
pub async fn set_require_step_up(db: &Db, id: i64, required: bool) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET require_step_up = ?, updated_at = ? WHERE id = ?")).bind(required).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

pub async fn create(db: &Db, new: NewTunnel<'_>) -> sqlx::Result<Tunnel> {
    let now = now_db();
    // 寫進去的那一列直接拿回來（RETURNING），不再另外讀一次：提交了就有完整的一列可以交給換手。/ The inserted row comes
    // back at once (RETURNING), no separate read: once committed there is a whole row to hand the port over with.
    sqlx::query_as(&format!(
        "INSERT INTO {T} (user_id, host_friendly_name, key, reverse_port, description, default_username_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING {T_COLS}"
    ))
    .bind(new.user_id)
    .bind(new.host_friendly_name)
    .bind(new.key)
    .bind(new.reverse_port)
    .bind(new.description)
    .bind(new.default_username_id)
    .bind(&now)
    .bind(&now)
    .fetch_one(&db.write)
    .await
}

pub struct TunnelPatch<'a> {
    pub host_friendly_name: Option<&'a str>,
    pub key: Option<&'a str>,
    /// 寫 `key` 的前提：這一列現在的金鑰還是這個（請求讀到的那份）。不是 = [`Updated::Stale`]，什麼都不寫。
    /// The condition for writing `key`: the row's key is still this one (what the request read). Otherwise
    /// [`Updated::Stale`] and nothing is written.
    pub expect_key: Option<&'a str>,
    pub reverse_port: Option<i64>,
    /// 寫 `reverse_port` 的前提，同上。/ The condition for writing `reverse_port`, as above.
    pub expect_port: Option<i64>,
    pub description: Option<Option<&'a str>>,
    pub default_username_id: Option<Option<i64>>,
}

/// 更新一條通道；回傳（更新前、更新後）這一列，兩者都在同一個交易裡讀：跟它同時的另一個更新不是在這之前、就是在這之後，
/// 所以「改了什麼」照這兩列算，不照請求先前讀到的那份。/ Update a tunnel; returns the row (before, after), both read
/// inside the one transaction: an update at the same time is either before or after it, so what changed is worked out
/// from these two rows, not from what the request read earlier.
pub async fn update(db: &Db, id: i64, p: TunnelPatch<'_>) -> sqlx::Result<Updated> {
    let mut tx = db.write.begin().await?;
    let Some(before) = sqlx::query_as::<_, Tunnel>(&format!("SELECT {T_COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(&mut *tx).await? else { return Ok(Updated::Gone) };
    // 身分欄位是「比對再寫」：請求讀到之後別人改過，就不蓋過去（交易在這裡丟掉 = 什麼都沒寫）。/ Identity fields are
    // compare-and-set: changed by someone else since the request read them = not overwritten (the transaction is
    // dropped here, nothing written).
    let moved = |want: bool, ok: bool| want && !ok;
    if moved(p.key.is_some(), p.expect_key.is_none_or(|k| k == before.key)) || moved(p.reverse_port.is_some(), p.expect_port.is_none_or(|n| n == before.reverse_port)) {
        return Ok(Updated::Stale);
    }
    if let Some(v) = p.host_friendly_name {
        sqlx::query(&format!("UPDATE {T} SET host_friendly_name = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *tx).await?;
    }
    if let Some(v) = p.key {
        sqlx::query(&format!("UPDATE {T} SET key = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *tx).await?;
    }
    if let Some(v) = p.reverse_port {
        sqlx::query(&format!("UPDATE {T} SET reverse_port = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *tx).await?;
    }
    if let Some(v) = p.description {
        sqlx::query(&format!("UPDATE {T} SET description = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *tx).await?;
    }
    if let Some(v) = p.default_username_id {
        sqlx::query(&format!("UPDATE {T} SET default_username_id = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query(&format!("UPDATE {T} SET updated_at = ? WHERE id = ?")).bind(now_db()).bind(id).execute(&mut *tx).await?;
    let after: Tunnel = sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE id = ?")).bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Updated::Done { before: Box::new(before), after: Box::new(after) })
}

/// [`update`] 的結果。/ What [`update`] did.
pub enum Updated {
    /// 寫了；更新前、後的列（同一個交易裡讀的）。/ Written; the row before and after (read in the one transaction).
    Done { before: Box<Tunnel>, after: Box<Tunnel> },
    /// 金鑰或號碼在請求讀到之後被改過：沒寫。/ The key or number changed after the request read it: nothing written.
    Stale,
    /// 這條已經不在了。/ The tunnel is gone.
    Gone,
}

pub async fn set_default_username(db: &Db, id: i64, username_id: Option<i64>) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET default_username_id = ? WHERE id = ?"))
        .bind(username_id)
        .bind(id)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// Django `on_delete=CASCADE` 是在 Python 端做的（SQLite 表沒有 ON DELETE）；這裡手動串聯：
/// allowed usernames → sharing → usernames → tunnel。
pub async fn delete(db: &Db, id: i64) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM tunnels_tunnelsharingallowedusername WHERE tunnel_sharing_id IN (SELECT id FROM tunnels_tunnelsharing WHERE tunnel_id = ?)")
        .bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!("DELETE FROM tunnels_tunnelsharingallowedusername WHERE reverse_server_username_id IN (SELECT id FROM {U} WHERE reverse_server_id = ?)"))
        .bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM tunnels_tunnelsharing WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_group_share_username WHERE group_share_id IN (SELECT id FROM telepy_group_share WHERE tunnel_id = ?)").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_group_share WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!("DELETE FROM {U} WHERE reverse_server_id = ?")).bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_lan_watch WHERE host_id IN (SELECT id FROM telepy_lan_host WHERE tunnel_id = ?)").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_lan_host WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_lan_schedule WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_lan_meta WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_credential WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_device_host_key WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_device_platform WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_terminal_profile WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_shell_history_pref WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_pin WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_notify_tunnel_mute WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    // 每個人的分組與金鑰群組對它的授予。/ Everyone's grouping of it and key group grants to it.
    sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_session WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_upload_part WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_label WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    // 錄影的列；檔案由呼叫端（`recording::forget_tunnel`）刪。/ Recording rows; the caller removes the files.
    sqlx::query("DELETE FROM telepy_terminal_recording WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_access_request WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    // 只套用它的指令規則刪掉，其他規則的清單拿掉它。/ Rules limited to it alone go; other lists drop it.
    super::command_rules::forget_tunnel(&mut tx, id).await?;
    sqlx::query("DELETE FROM telepy_command_event WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_snippet WHERE scope = 'tunnel' AND tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!("DELETE FROM {T} WHERE id = ?")).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------- usernames

pub async fn username_by_id(db: &Db, id: i64) -> sqlx::Result<Option<Username>> {
    sqlx::query_as(&format!("SELECT {U_COLS} FROM {U} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

pub async fn usernames_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<UsernameWithCreator>> {
    sqlx::query_as(&format!(
        "SELECT u.id, u.user_id, u.reverse_server_id, u.username, u.created_at, u.updated_at, a.username AS created_by \
         FROM {U} u JOIN auth_user a ON a.id = u.user_id WHERE u.reverse_server_id = ? ORDER BY u.id"
    ))
    .bind(tunnel_id)
    .fetch_all(&db.read)
    .await
}

pub async fn usernames_exist_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {U} WHERE reverse_server_id = ?"))
        .bind(tunnel_id)
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

/// ViewSet queryset：自己建立的 ∪ 分享給我的隧道上的全部。
pub async fn usernames_visible_to(db: &Db, user_id: i64) -> sqlx::Result<Vec<Username>> {
    sqlx::query_as(&format!(
        "SELECT {U_COLS} FROM {U} WHERE user_id = ? OR reverse_server_id IN (SELECT tunnel_id FROM tunnels_tunnelsharing WHERE shared_with_id = ? AND {live}) ORDER BY id",
        live = super::sharing::live("")
    ))
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await
}

pub async fn username_exists(db: &Db, user_id: i64, tunnel_id: i64, username: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {U} WHERE user_id = ? AND reverse_server_id = ? AND username = ?"))
        .bind(user_id)
        .bind(tunnel_id)
        .bind(username)
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

/// 隧道上是否已有這個名字（不分建立者；`except` = 改名時排除自己）。
pub async fn username_taken(db: &Db, tunnel_id: i64, username: &str, except: Option<i64>) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {U} WHERE reverse_server_id = ? AND username = ? AND id <> ?"))
        .bind(tunnel_id)
        .bind(username)
        .bind(except.unwrap_or(-1))
        .fetch_one(&db.read)
        .await?;
    Ok(n > 0)
}

pub async fn username_create(db: &Db, user_id: i64, tunnel_id: i64, username: &str) -> sqlx::Result<Username> {
    let now = now_db();
    let id = sqlx::query(&format!("INSERT INTO {U} (username, created_at, updated_at, reverse_server_id, user_id) VALUES (?, ?, ?, ?, ?)"))
        .bind(username)
        .bind(&now)
        .bind(&now)
        .bind(tunnel_id)
        .bind(user_id)
        .execute(&db.write)
        .await?
        .last_insert_rowid();
    username_by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn username_update(db: &Db, id: i64, username: Option<&str>) -> sqlx::Result<Username> {
    if let Some(u) = username {
        sqlx::query(&format!("UPDATE {U} SET username = ?, updated_at = ? WHERE id = ?"))
            .bind(u)
            .bind(now_db())
            .bind(id)
            .execute(&db.write)
            .await?;
    }
    username_by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// 刪除 username：連帶清掉 allowed-username 列，並把指向它的 default_username 設 NULL（SET_NULL）。
pub async fn username_delete(db: &Db, id: i64) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    sqlx::query("DELETE FROM tunnels_tunnelsharingallowedusername WHERE reverse_server_username_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_group_share_username WHERE username_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!("UPDATE {T} SET default_username_id = NULL WHERE default_username_id = ?")).bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!("DELETE FROM {U} WHERE id = ?")).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// `_transfer_usernames_to_owner`：把 `user` 在該隧道建立的 usernames 轉給擁有者；擁有者已有同名者則刪除。
pub async fn transfer_usernames_to_owner(db: &Db, tunnel_id: i64, owner_id: i64, user_id: i64) -> sqlx::Result<()> {
    if owner_id == user_id {
        return Ok(());
    }
    let mine: Vec<Username> = sqlx::query_as(&format!("SELECT {U_COLS} FROM {U} WHERE reverse_server_id = ? AND user_id = ?"))
        .bind(tunnel_id)
        .bind(user_id)
        .fetch_all(&db.read)
        .await?;
    for u in mine {
        if username_exists(db, owner_id, tunnel_id, &u.username).await? {
            username_delete(db, u.id).await?;
        } else {
            sqlx::query(&format!("UPDATE {U} SET user_id = ? WHERE id = ?")).bind(owner_id).bind(u.id).execute(&db.write).await?;
        }
    }
    Ok(())
}

/// 某隧道最近的 gateway 事件 (at, event, message)，新到舊。/ Latest gateway events of a tunnel, newest first.
pub async fn recent_gateway_events(db: &Db, tunnel_id: i64, limit: i64) -> sqlx::Result<Vec<(String, String, String)>> {
    sqlx::query_as("SELECT at, event, message FROM telepy_gateway_event WHERE tunnel_id = ? ORDER BY id DESC LIMIT ?")
        .bind(tunnel_id)
        .bind(limit)
        .fetch_all(&db.read)
        .await
}
