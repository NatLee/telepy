//! 裝置 SSH host key 的釘選紀錄（`telepy_device_host_key`）。每條隧道：`pinned` = 信任的金鑰（第一次連線時記下、
//! 加入腳本送來的，或擁有者確認過的），`rejected` = 之後出現、與釘選不符的金鑰（連線被拒，等擁有者確認）。
//! 釘選的金鑰同時是「這台機器」的身分：同一把被哪些隧道信任，就是同一台機器（`claimants` / `same_machine`）。
//! 邏輯在 `ssh::host_keys`。
//! Pinned and rejected SSH host keys of each tunnel's device; a pinned key doubles as the machine's identity.
//! The logic lives in `ssh::host_keys`.

use std::collections::HashSet;

use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::util::now_db;

pub const PINNED: &str = "pinned";
pub const REJECTED: &str = "rejected";
/// 一行加入的腳本送來、還沒被真的握手證實的金鑰：不算釘選、不算這台機器的主人，第一次連線證實（或換掉）它。
/// Sent by the join script, not yet proven by a real handshake: not a pin and not a claim on the machine; the first
/// connection confirms it (or replaces it).
pub const UNVERIFIED: &str = "unverified";

const TUNNELS: &str = "authorized_keys_reverseserverauthorizedkeys";

/// 另一條信任同一把 host key 的隧道（= 同一台機器）。/ Another tunnel that trusts the same host key (= the same machine).
#[derive(Debug, Clone, FromRow)]
pub struct Claimant {
    pub tunnel_id: i64,
    pub user_id: i64,
    pub host_friendly_name: String,
}

/// 除了 `except_tunnel` 之外，還有哪些隧道釘選了這把金鑰。/ Tunnels other than `except_tunnel` that pin this key.
pub async fn claimants(db: &Db, line: &str, except_tunnel: i64) -> sqlx::Result<Vec<Claimant>> {
    sqlx::query_as(&format!(
        "SELECT h.tunnel_id, t.user_id, t.host_friendly_name FROM telepy_device_host_key h JOIN {TUNNELS} t ON t.id = h.tunnel_id \
         WHERE h.status = 'pinned' AND h.public_key = ? AND h.tunnel_id <> ? ORDER BY h.tunnel_id"
    ))
    .bind(line)
    .bind(except_tunnel)
    .fetch_all(&db.read)
    .await
}

/// 跟這條隧道釘選了同一把金鑰的其他隧道（同一台機器上的其他隧道）。/ Other tunnels on the same machine as this one.
pub async fn same_machine(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<Claimant>> {
    sqlx::query_as(&format!(
        "SELECT DISTINCT o.tunnel_id, t.user_id, t.host_friendly_name FROM telepy_device_host_key h \
         JOIN telepy_device_host_key o ON o.public_key = h.public_key AND o.status = 'pinned' AND o.tunnel_id <> h.tunnel_id \
         JOIN {TUNNELS} t ON t.id = o.tunnel_id \
         WHERE h.tunnel_id = ? AND h.status = 'pinned' ORDER BY o.tunnel_id"
    ))
    .bind(tunnel_id)
    .fetch_all(&db.read)
    .await
}

#[derive(Debug, Clone, FromRow)]
pub struct HostKeyRow {
    pub id: i64,
    pub tunnel_id: i64,
    pub status: String,
    pub key_type: String,
    pub fingerprint: String,
    /// `type base64`（沒有註解）。/ `type base64`, no comment.
    pub public_key: String,
    /// `first_use` | `join` | `accepted`
    pub source: String,
    /// 被拒絕的次數（rejected 才有意義）。/ How many connections presented it (rejected keys).
    pub attempts: i64,
    pub first_seen: String,
    pub last_seen: String,
}

const COLS: &str = "id, tunnel_id, status, key_type, fingerprint, public_key, source, attempts, first_seen, last_seen";

pub async fn for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<HostKeyRow>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM telepy_device_host_key WHERE tunnel_id = ? ORDER BY id"))
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

/// 釘選的金鑰（`type base64`）。/ The pinned key lines.
pub async fn pinned_lines(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT public_key FROM telepy_device_host_key WHERE tunnel_id = ? AND status = 'pinned' ORDER BY id")
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

/// 每條隧道釘住的 host key 行（多台 ssh config 一次查完）。/ Every tunnel's pinned host-key lines (the bulk ssh config).
pub async fn pinned_lines_by_tunnel(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, Vec<String>>> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT tunnel_id, public_key FROM telepy_device_host_key WHERE status = 'pinned' ORDER BY id")
        .fetch_all(&db.read)
        .await?;
    let mut out: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
    for (t, line) in rows {
        out.entry(t).or_default().push(line);
    }
    Ok(out)
}

/// 記成釘選（已經釘選就不動；同一把是 unverified 就升成釘選）。`source` = `first_use` | `join` | `accepted`。回傳是否真的改了。
/// Pin it (no-op when already pinned; an unverified row of the same key is promoted). Returns whether anything changed.
pub async fn pin(db: &Db, tunnel_id: i64, key_type: &str, fingerprint: &str, line: &str, source: &str) -> sqlx::Result<bool> {
    let now = now_db();
    let done = sqlx::query(
        "INSERT INTO telepy_device_host_key (tunnel_id, status, key_type, fingerprint, public_key, source, attempts, first_seen, last_seen) \
         VALUES (?, 'pinned', ?, ?, ?, ?, 0, ?, ?) ON CONFLICT (tunnel_id, public_key) DO UPDATE SET status = 'pinned', source = excluded.source, \
         last_seen = excluded.last_seen WHERE telepy_device_host_key.status = 'unverified'",
    )
    .bind(tunnel_id)
    .bind(key_type)
    .bind(fingerprint)
    .bind(line)
    .bind(source)
    .bind(&now)
    .bind(&now)
    .execute(&db.write)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// 一行加入送來的金鑰先記成 unverified（已經有同一把就不動）。回傳是否新增。
/// Record a key the join script sent as unverified (no-op when the key is already there). Returns whether it was added.
pub async fn add_unverified(db: &Db, tunnel_id: i64, key_type: &str, fingerprint: &str, line: &str) -> sqlx::Result<bool> {
    let now = now_db();
    let done = sqlx::query(
        "INSERT INTO telepy_device_host_key (tunnel_id, status, key_type, fingerprint, public_key, source, attempts, first_seen, last_seen) \
         VALUES (?, 'unverified', ?, ?, ?, 'join', 0, ?, ?) ON CONFLICT (tunnel_id, public_key) DO NOTHING",
    )
    .bind(tunnel_id)
    .bind(key_type)
    .bind(fingerprint)
    .bind(line)
    .bind(&now)
    .bind(&now)
    .execute(&db.write)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// 還沒證實的金鑰行。/ The unverified key lines.
pub async fn unverified_lines(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT public_key FROM telepy_device_host_key WHERE tunnel_id = ? AND status = 'unverified' ORDER BY id")
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

/// 第一次握手之後：沒被證實的都清掉。/ After the first handshake: drop whatever wasn't proven.
pub async fn drop_unverified(db: &Db, tunnel_id: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM telepy_device_host_key WHERE tunnel_id = ? AND status = 'unverified'").bind(tunnel_id).execute(&db.write).await?.rows_affected())
}

/// 記下一把被拒絕的金鑰（同一把再出現就累加次數）。回傳累計次數（1 = 第一次見到）。
/// Record a rejected key (repeat sightings bump the counter). Returns the count, 1 = first sighting.
pub async fn reject(db: &Db, tunnel_id: i64, key_type: &str, fingerprint: &str, line: &str) -> sqlx::Result<i64> {
    let now = now_db();
    sqlx::query_scalar(
        "INSERT INTO telepy_device_host_key (tunnel_id, status, key_type, fingerprint, public_key, source, attempts, first_seen, last_seen) \
         VALUES (?, 'rejected', ?, ?, ?, 'first_use', 1, ?, ?) \
         ON CONFLICT (tunnel_id, public_key) DO UPDATE SET attempts = attempts + 1, last_seen = excluded.last_seen, \
         status = CASE WHEN telepy_device_host_key.status = 'unverified' THEN 'rejected' ELSE telepy_device_host_key.status END \
         RETURNING attempts",
    )
    .bind(tunnel_id)
    .bind(key_type)
    .bind(fingerprint)
    .bind(line)
    .bind(&now)
    .bind(&now)
    .fetch_one(&db.write)
    .await
}

/// 被拒絕、等確認的那把（依 fingerprint）。/ The rejected key with this fingerprint.
pub async fn rejected_by_fingerprint(db: &Db, tunnel_id: i64, fingerprint: &str) -> sqlx::Result<Option<HostKeyRow>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM telepy_device_host_key WHERE tunnel_id = ? AND status = 'rejected' AND fingerprint = ?"))
        .bind(tunnel_id)
        .bind(fingerprint)
        .fetch_optional(&db.read)
        .await
}

/// 擁有者確認：被拒絕的那把（依 fingerprint）變成唯一的釘選金鑰，其餘全部清掉；在呼叫的人開的寫入交易裡，沒有那一把 = None。
/// 提交之前用 [`claimants`] 確認它不屬於別人的機器（`ssh::host_keys` 的規則）。
/// Owner confirmation: the rejected key with this fingerprint becomes the only pinned key, in the write transaction of the caller; None when there is no
/// such key. Before the commit, [`claimants`] says whether it is somebody else's machine (the rule in `ssh::host_keys`).
pub async fn accept(conn: &mut SqliteConnection, tunnel_id: i64, fingerprint: &str) -> sqlx::Result<Option<HostKeyRow>> {
    let row: Option<HostKeyRow> = sqlx::query_as(&format!("SELECT {COLS} FROM telepy_device_host_key WHERE tunnel_id = ? AND status = 'rejected' AND fingerprint = ?"))
        .bind(tunnel_id)
        .bind(fingerprint)
        .fetch_optional(&mut *conn)
        .await?;
    let Some(row) = row else { return Ok(None) };
    sqlx::query("DELETE FROM telepy_device_host_key WHERE tunnel_id = ? AND id <> ?").bind(tunnel_id).bind(row.id).execute(&mut *conn).await?;
    sqlx::query("UPDATE telepy_device_host_key SET status = 'pinned', source = 'accepted', attempts = 0, first_seen = ?, last_seen = ? WHERE id = ?")
        .bind(now_db())
        .bind(now_db())
        .bind(row.id)
        .execute(conn)
        .await?;
    Ok(Some(row))
}

/// 全部忘掉（下一次連線重新第一次使用），同上。回有沒有東西可忘。/ Forget everything, likewise; the next connection pins again. Answers whether there was anything.
pub async fn forget(conn: &mut SqliteConnection, tunnel_id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM telepy_device_host_key WHERE tunnel_id = ?").bind(tunnel_id).execute(conn).await?.rows_affected() > 0)
}

/// 有待確認（被拒絕）金鑰的隧道（列表用，一次查完）。/ Tunnels with a rejected key waiting for review.
pub async fn tunnels_with_rejected(db: &Db) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT DISTINCT tunnel_id FROM telepy_device_host_key WHERE status = 'rejected'").fetch_all(&db.read).await?;
    Ok(ids.into_iter().collect())
}
