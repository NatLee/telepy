//! 隧道（ReverseServerAuthorizedKeys）與目標主機使用者名稱（ReverseServerUsernames）。

use std::future::Future;

use sqlx::{FromRow, SqliteConnection};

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
    /// 裝置設定成怎麼連 Telepy：`ssh` / `websocket`；還不知道 = None（見 [`set_way_in`]、[`super::periods::open`]）。
    /// How the device is set up to reach Telepy: `ssh` / `websocket`; None = not known yet.
    pub way_in: Option<String>,
    /// 裝置說它那邊的通道服務被移除了：什麼時候（見 [`mark_left`]）。只是記號，轉發再登記上來就清掉。
    /// When the device said its tunnel service was removed there (see [`mark_left`]). A mark: gone once a forward registers again.
    pub left_at: Option<String>,
    /// 從哪個位址說的（給管理通道的人看）。/ The address it said so from (for those who manage the tunnel).
    pub left_from: Option<String>,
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

/// 一條通道給人看的樣子和它的設定。它改了什麼，日誌照改之前和改之後的這兩份說（`api::tunnel_log`）。
/// What people see of a tunnel, and its settings. What was changed of it is told in the log from this, before and after (`api::tunnel_log`).
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Seen {
    pub name: String,
    /// 裝置的公鑰。/ The device's public key.
    pub key: String,
    pub port: i64,
    pub description: Option<String>,
    /// 預設登入帳號的名稱。/ The name of its default login account.
    pub account: Option<String>,
    pub record_sessions: bool,
    pub require_step_up: bool,
    pub terminal_detach_policy: String,
    #[sqlx(skip)]
    pub labels: Vec<String>,
}

/// 不在了 = None。/ None when it is gone.
pub async fn seen(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Seen>> {
    let row: Option<Seen> = sqlx::query_as(&format!(
        "SELECT t.host_friendly_name AS name, t.key, t.reverse_port AS port, t.description, u.username AS account, t.record_sessions, t.require_step_up, t.terminal_detach_policy \
         FROM {T} t LEFT JOIN {U} u ON u.id = t.default_username_id WHERE t.id = ?"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(mut seen) = row else { return Ok(None) };
    seen.labels = super::tunnel_tags::labels_of(conn, id).await?;
    Ok(Some(seen))
}

const T_COLS: &str = "id, user_id, host_friendly_name, key, reverse_port, description, default_username_id, created_at, updated_at, require_step_up, record_sessions, terminal_detach_policy, way_in, left_at, left_from";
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

/// 記下「裝置說它那邊的服務被移除了」。已經記著的不再動（時間與位址是第一次說的那次），回傳這次有沒有記上。
/// Record that the device said its service was removed there. A mark already there is left as it is (the first
/// time's moment and address); the answer is whether this call set it.
pub async fn mark_left(db: &Db, id: i64, from: &str) -> sqlx::Result<bool> {
    let r = sqlx::query(&format!("UPDATE {T} SET left_at = ?, left_from = ? WHERE id = ? AND left_at IS NULL")).bind(now_db()).bind(from).bind(id).execute(&db.write).await?;
    Ok(r.rows_affected() == 1)
}

/// 拿掉那個記號（通道又連上了）。/ Take the mark off (the tunnel is connected again).
pub async fn clear_left(db: &Db, id: i64) -> sqlx::Result<bool> {
    let r = sqlx::query(&format!("UPDATE {T} SET left_at = NULL, left_from = NULL WHERE id = ? AND left_at IS NOT NULL")).bind(id).execute(&db.write).await?;
    Ok(r.rows_affected() == 1)
}

pub async fn by_id(db: &Db, id: i64) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

pub async fn all(db: &Db) -> sqlx::Result<Vec<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} ORDER BY id")).fetch_all(&db.read).await
}

pub async fn by_port(db: &Db, port: i64) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE reverse_port = ?"))
        .bind(port)
        .fetch_optional(&db.read)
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
}

/// 一條要建的通道。/ A tunnel to be made.
pub struct Creation {
    pub user_id: i64,
    pub name: String,
    pub key: String,
    pub port: i64,
    pub description: Option<String>,
    /// 擁有者現有的金鑰一起放進它的名單。/ The owner's keys go on its key list with it.
    pub own_keys: bool,
    /// 裝置自己加進來的：它的登入帳號（也是預設的）與連線方式。/ A device that joined by itself: its login account (the
    /// default too) and its way in.
    pub joined: Option<Joined>,
}

pub struct Joined {
    pub username: String,
    pub way_in: String,
}

/// 開 / 關錄影；本來就是那樣的不動它。/ Turn recording on or off; one that is so already is left as it is.
pub async fn set_record_sessions(conn: &mut SqliteConnection, id: i64, on: bool) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET record_sessions = ?1, updated_at = ?2 WHERE id = ?3 AND record_sessions <> ?1")).bind(on).bind(now_db()).bind(id).execute(conn).await?;
    Ok(())
}

/// 設定斷線保留政策（`user` / `never`）；同上。/ Set the detach policy (`user` / `never`); likewise.
pub async fn set_terminal_detach_policy(conn: &mut SqliteConnection, id: i64, policy: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET terminal_detach_policy = ?1, updated_at = ?2 WHERE id = ?3 AND terminal_detach_policy <> ?1")).bind(policy).bind(now_db()).bind(id).execute(conn).await?;
    Ok(())
}

/// 開 / 關 step-up；同上。/ Turn step-up on or off; likewise.
pub async fn set_step_up(conn: &mut SqliteConnection, id: i64, required: bool) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET require_step_up = ?1, updated_at = ?2 WHERE id = ?3 AND require_step_up <> ?1")).bind(required).bind(now_db()).bind(id).execute(conn).await?;
    Ok(())
}

/// [`set_step_up`]，自己拿寫入連線（測試用）。/ [`set_step_up`] with a writer of its own (for tests).
pub async fn set_require_step_up(db: &Db, id: i64, required: bool) -> sqlx::Result<()> {
    set_step_up(&mut *db.write.acquire().await?, id, required).await
}

/// 直接建一列（測試用；正式的都經過 `api::tunnels::make`）。/ A row made directly (for tests; the app goes through
/// `api::tunnels::make`).
pub async fn create(db: &Db, new: NewTunnel<'_>) -> sqlx::Result<Tunnel> {
    let c = Creation { user_id: new.user_id, name: new.host_friendly_name.into(), key: new.key.into(), port: new.reverse_port, description: new.description.map(Into::into), own_keys: false, joined: None };
    create_and(db, async { sqlx::Result::Ok(c) }, async |_, _| Ok(()), |_| ()).await.map(|(t, (), ())| t)
}

/// 建一條通道，連同它的金鑰清單與登入帳號，一筆交易。唯一的寫入連線從頭到尾在手上：`decide` 拿到它之後才跑，這時讀到的（名稱、port、金鑰
/// 有沒有人用，代碼還在不在）到提交為止都不會變；`tell` 在提交之前、同一個交易裡叫（把這件事寫進日誌），它不行就什麼都沒建；`published`
/// 在提交之後、放手之前叫（把這個 port 的新主人發布出去，`crate::ports`），所以發布的順序就是提交的順序。`decide` 只能讀（`db.read`），寫會等自己。
/// Make a tunnel together with its key list and login account, in one transaction. The one writer connection is held throughout: `decide`
/// runs once it is, so what it reads (whether the name, port and key are free, whether a token still stands) holds until
/// the commit; `tell` is called before the commit, in the same transaction (it writes this into the log), and when it can't nothing is made;
/// `published` is called once committed and before it is let go (it publishes the port's new owner,
/// `crate::ports`), so the order of publishing is the order of committing. `decide` may only read (`db.read`): a write
/// would wait for itself.
pub async fn create_and<L, P, E: From<sqlx::Error>>(
    db: &Db,
    decide: impl Future<Output = Result<Creation, E>>,
    tell: impl AsyncFnOnce(&mut SqliteConnection, &Tunnel) -> sqlx::Result<L>,
    published: impl FnOnce(&Tunnel) -> P,
) -> Result<(Tunnel, L, P), E> {
    let mut writer = db.write.acquire().await?;
    let mut tx = super::pool::begin_write_on(&mut writer).await?;
    let new = decide.await?;
    let now = now_db();
    let id = sqlx::query(&format!("INSERT INTO {T} (user_id, host_friendly_name, key, reverse_port, description, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)"))
        .bind(new.user_id)
        .bind(new.name)
        .bind(crate::device_keys::authorized_keys::stored_key(&new.key))
        .bind(new.port)
        .bind(new.description)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    if new.own_keys {
        super::device_keys::add_keys_of(&mut tx, id, new.user_id).await?;
    }
    if let Some(joined) = new.joined {
        let login = insert_username(&mut *tx, new.user_id, id, &joined.username).await?;
        sqlx::query(&format!("UPDATE {T} SET default_username_id = ?, way_in = ? WHERE id = ?")).bind(login).bind(joined.way_in).bind(id).execute(&mut *tx).await?;
    }
    let t = by_id_on(&mut tx, id).await?.ok_or(sqlx::Error::RowNotFound)?;
    let told = tell(&mut tx, &t).await?;
    tx.commit().await?;
    let p = published(&t);
    Ok((t, told, p))
}

pub struct TunnelPatch<'a> {
    pub host_friendly_name: Option<&'a str>,
    pub key: Option<&'a str>,
    pub reverse_port: Option<i64>,
    pub description: Option<Option<&'a str>>,
    pub default_username_id: Option<Option<i64>>,
}

/// 改名在寫入的那一刻被擋：名稱（不分大小寫）已經是別條通道的，或規則 / 管理員的名單不收。
/// A rename stopped at the moment of writing: the name is another tunnel's (ignoring case), or the rule or the
/// administrators' list refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameStopped {
    Taken,
    Refused(crate::tunnel_names_refused::Refusal),
}

/// [`update`] 的結果：更新前、更新後的那一列，和兩個 callback 各自回的。/ What [`update`] answers: the row before and after, and what its two callbacks answered.
pub struct Updated<L, P> {
    pub before: Tunnel,
    pub after: Tunnel,
    pub told: L,
    pub published: P,
}

/// 更新一條通道；回傳更新前後的那一列，不在了 = None。兩者都在同一個交易裡讀，「改了什麼」照它們算。`tell` 拿到的也是改之前和改之後，
/// 在提交之前、同一個交易裡叫（[`create_and`]）。
///
/// 改名在這裡、拿著寫入連線時再問一次（規則、名單、不分大小寫唯一）：API 那邊先問過才好回欄位錯誤，但從那時到這裡可能
/// 隔了好幾秒（同一個請求還換了金鑰或號碼時要先等這條通道的維護做完），名單或別條通道的名稱可能已經變了。DB 的 UNIQUE
/// 分大小寫，擋不住只差大小寫的。被擋 = `Err(NameStopped)`，什麼都沒寫。
///
/// Update a tunnel; answers the row before and after, None when it is gone. Both are read inside the one transaction, and
/// what changed is worked out from them. `tell` gets what it was and what it is as well, and is called before the commit, in
/// the same transaction ([`create_and`]).
///
/// A rename is asked about once more here, while the writer is held (the rule, the list, unique ignoring case): the
/// API asks first so that it can answer with a field error, but seconds may pass between that and this (a request that
/// also changes the key or the number first waits for the tunnel's upkeep), and the list or another tunnel's name may
/// have changed. The database's UNIQUE is case-sensitive and does not stop a name that differs in case only. Stopped
/// = `Err(NameStopped)`, with nothing written.
pub async fn update<L, P>(
    db: &Db,
    id: i64,
    p: TunnelPatch<'_>,
    tell: impl AsyncFnOnce(&mut SqliteConnection, &Seen, &Seen) -> sqlx::Result<L>,
    published: impl FnOnce(&Tunnel, &Tunnel) -> P,
) -> sqlx::Result<Result<Option<Updated<L, P>>, NameStopped>> {
    let mut writer = db.write.acquire().await?;
    let mut tx = super::pool::begin_write_on(&mut writer).await?;
    let Some(before) = by_id_on(&mut tx, id).await? else { return Ok(Ok(None)) };
    let Some(was) = seen(&mut tx, id).await? else { return Ok(Ok(None)) };
    if let Some(v) = p.host_friendly_name.filter(|v| *v != before.host_friendly_name) {
        let list: Option<String> = sqlx::query_scalar("SELECT tunnel_names_refused FROM site_settings_sitesettings WHERE id = 1").fetch_optional(&mut *tx).await?;
        if let Some(refusal) = crate::tunnel_names_refused::refusal(list.as_deref().unwrap_or(crate::tunnel_names_refused::DEFAULT), v) {
            return Ok(Err(NameStopped::Refused(refusal)));
        }
        let others: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {T} WHERE lower(host_friendly_name) = lower(?) AND id != ?")).bind(v).bind(id).fetch_one(&mut *tx).await?;
        if others > 0 {
            return Ok(Err(NameStopped::Taken));
        }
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
    let (Some(after), Some(is)) = (by_id_on(&mut tx, id).await?, seen(&mut tx, id).await?) else { return Err(sqlx::Error::RowNotFound) };
    let told = tell(&mut tx, &was, &is).await?;
    tx.commit().await?;
    let published = published(&before, &after);
    Ok(Ok(Some(Updated { before, after, told, published })))
}

/// 這條通道現在的號碼，在呼叫的人的連線上；不在了 = None。/ The tunnel's number as it is now, on the caller's connection; None when it is gone.
pub async fn number_of(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(&format!("SELECT reverse_port FROM {T} WHERE id = ?")).bind(id).fetch_optional(conn).await
}

async fn by_id_on(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Tunnel>> {
    sqlx::query_as(&format!("SELECT {T_COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(conn).await
}

pub async fn set_default_username(conn: &mut SqliteConnection, id: i64, username_id: Option<i64>) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET default_username_id = ? WHERE id = ?")).bind(username_id).bind(id).execute(conn).await?;
    Ok(())
}

/// 刪掉一條通道和屬於它的一切（SQLite 的表沒有 ON DELETE，這裡一張一張來），連別人的清單裡提到它的地方；已經不在了 = None。只從
/// `access_change::delete_tunnel` 呼叫：要排在正在做的存取改動後面。`tell`（拿到要刪的那一列，它自己這時還在）與 `published` 見 [`create_and`]。
/// 少了哪一張，`tests/tunnel_log.rs` 會說。
/// Deletes a tunnel and everything that belongs to it (the SQLite tables have no ON DELETE, so table by table), and takes it off the lists that name
/// it; None when it was gone already. Called by `access_change::delete_tunnel` only: it has to wait for the change of access being made. `tell` (it gets
/// the row that goes, which is still there by then) and `published` as in [`create_and`]. A table forgotten here turns `tests/tunnel_log.rs` red.
pub(crate) async fn delete_and<L, P>(db: &Db, id: i64, tell: impl AsyncFnOnce(&mut SqliteConnection, &Tunnel) -> sqlx::Result<L>, published: impl FnOnce() -> P) -> sqlx::Result<Option<(L, P)>> {
    let mut writer = db.write.acquire().await?;
    let mut tx = super::pool::begin_write_on(&mut writer).await?;
    let Some(t) = by_id_on(&mut tx, id).await? else { return Ok(None) };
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
    // 它的金鑰清單：直接加的、每個人的分組、金鑰群組對它的授予。/ Its key list: the direct entries, everyone's grouping of it and
    // the key groups given to it.
    sqlx::query("DELETE FROM telepy_device_key WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_group_member WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_key_group_grant WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_session WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_upload_part WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_tunnel_label WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    // 錄影的列；檔案由呼叫端之後刪（`recording::unlink_all`）。/ Recording rows; the caller removes the files afterwards (`recording::unlink_all`).
    sqlx::query("DELETE FROM telepy_terminal_recording WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_access_request WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    // 只套用它的指令規則刪掉，其他規則的清單拿掉它。/ Rules limited to it alone go; other lists drop it.
    super::command_rules::forget_tunnel(&mut tx, id).await?;
    sqlx::query("DELETE FROM telepy_command_event WHERE tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM telepy_snippet WHERE scope = 'tunnel' AND tunnel_id = ?").bind(id).execute(&mut *tx).await?;
    super::device_keys::forget_device(&mut tx, id).await?;
    super::tunnel_keys::delete(&mut tx, id).await?;
    // 安裝代號進帳本：之後在同一台機器上看到 `telepy-<代號>` 就知道是這條刪掉的通道留下的。
    // The install id goes to the ledger, so a leftover `telepy-<id>` on the machine is recognised later.
    super::device_install::retire(&mut tx, id, &t.host_friendly_name, t.user_id).await?;
    super::webhooks::forget_tunnel(&mut tx, id).await?;
    super::api_tokens::detach_tunnel(&mut tx, id).await?;
    let told = tell(&mut tx, &t).await?;
    sqlx::query(&format!("DELETE FROM {T} WHERE id = ?")).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some((told, published())))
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

/// 這幾條隧道上的帳號，一次查完（順序同 [`usernames_for_tunnel`]）。/ The accounts on these tunnels, in one query (ordered as [`usernames_for_tunnel`]).
pub async fn usernames_of(db: &Db, tunnel_ids: &[i64]) -> sqlx::Result<Vec<Username>> {
    let ids = serde_json::to_string(tunnel_ids).unwrap_or_else(|_| "[]".into());
    sqlx::query_as(&format!("SELECT {U_COLS} FROM {U} WHERE reverse_server_id IN (SELECT value FROM json_each(?)) ORDER BY id")).bind(ids).fetch_all(&db.read).await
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

/// 加一個登入帳號，在呼叫的人開的寫入交易裡。/ Adds a login account, in the write transaction of the caller.
pub async fn username_added(conn: &mut SqliteConnection, user_id: i64, tunnel_id: i64, username: &str) -> sqlx::Result<Username> {
    let id = insert_username(&mut *conn, user_id, tunnel_id, username).await?;
    sqlx::query_as(&format!("SELECT {U_COLS} FROM {U} WHERE id = ?")).bind(id).fetch_one(conn).await
}

/// 直接加一個（測試用）。/ One added directly (for tests).
pub async fn username_create(db: &Db, user_id: i64, tunnel_id: i64, username: &str) -> sqlx::Result<Username> {
    username_added(&mut *db.write.acquire().await?, user_id, tunnel_id, username).await
}

async fn insert_username(writer: impl sqlx::SqliteExecutor<'_>, user_id: i64, tunnel_id: i64, username: &str) -> sqlx::Result<i64> {
    let now = now_db();
    let r = sqlx::query(&format!("INSERT INTO {U} (username, created_at, updated_at, reverse_server_id, user_id) VALUES (?, ?, ?, ?, ?)"))
        .bind(username)
        .bind(&now)
        .bind(&now)
        .bind(tunnel_id)
        .bind(user_id)
        .execute(writer)
        .await?;
    Ok(r.last_insert_rowid())
}

/// 某隧道最近的 gateway 事件 (at, event, message)，新到舊，給 MCP 工具用。說到別人金鑰的不在裡面，不管是誰在問：token 讀不到面板上的
/// 清單，也就不從這裡讀到。
/// Latest gateway events of a tunnel, newest first, for the MCP tools. Without what is said about other people's keys, whoever asks: a
/// token can't read the list on the panel, so it doesn't read about it here either.
pub async fn recent_gateway_events(db: &Db, tunnel_id: i64, limit: i64) -> sqlx::Result<Vec<(String, String, String)>> {
    let not_these = crate::gateway::kinds::managers_only();
    sqlx::query_as(&format!("SELECT at, event, message FROM telepy_gateway_event WHERE tunnel_id = ? AND event NOT IN ({not_these}) ORDER BY id DESC LIMIT ?"))
        .bind(tunnel_id)
        .bind(limit)
        .fetch_all(&db.read)
        .await
}
