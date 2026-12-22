//! 一段連線期間（一條轉發帶著 port 的期間，`gateway::records`）寫進資料庫的三件事：開始、裝置探測的結果、結束。每件一個
//! 交易：端點列（`telepy_tunnel_endpoint`，每條通道一列）與連線歷史那一列（`telepy_tunnel_session`）一起寫，不會只寫到一半。
//! 一段的身分是通道 + 開始時間（兩張表的 `connected_at`），所以晚到的寫入落不到別的一段。只有連線紀錄的寫入者叫它們；讀在
//! `tunnel_endpoints` 與 `tunnel_sessions`。
//!
//! The three things a connection period (the time a forward carries its port, `gateway::records`) writes: its start, what
//! a device probe learned, and its end. One transaction each: the endpoint row (`telepy_tunnel_endpoint`, one per tunnel)
//! and the period's history row (`telepy_tunnel_session`) are written together, never half of it. A period is the tunnel
//! plus when it began (`connected_at` in both tables), so a late write cannot land on another period. Only the connection
//! records' writer calls these; reading is in `tunnel_endpoints` and `tunnel_sessions`.

use sqlx::SqliteConnection;

use super::Db;

const E: &str = "telepy_tunnel_endpoint";
const S: &str = "telepy_tunnel_session";
const T: &str = "authorized_keys_reverseserverauthorizedkeys";

/// 一段的開始。/ How a period starts.
#[derive(Debug, Clone, Copy)]
pub struct Opening<'a> {
    pub tunnel_id: i64,
    pub at: &'a str,
    /// gateway 看到的來源。/ The peer the gateway sees.
    pub ip: &'a str,
    /// 來源是公網位址：那就是裝置的公網 IP。代理 / Docker 的內部位址不算，由 `device_info` 向裝置問。/ The peer is a public
    /// address, so it is the device's public IP. Behind a proxy / Docker forward it is not, and `device_info` asks the device.
    pub public: bool,
    pub transport: &'a str,
    pub tls: Option<bool>,
}

/// 一次探測拿到的（沒拿到的欄位保留舊值），或為什麼問不到（`error`）。/ What one probe learned (what it did not learn keeps
/// its old value), or why asking failed (`error`).
#[derive(Debug, Clone, Default)]
pub struct Probed {
    pub hostname: Option<String>,
    /// 內網網卡（JSON）。/ LAN interfaces (JSON).
    pub lan: Option<String>,
    /// 基本狀況（JSON）。/ Device facts (JSON).
    pub facts: Option<String>,
    /// 公網 IP 與它的來源（device / lookup）。/ The public IP and where it came from (device / lookup).
    pub public_ip: Option<(String, &'static str)>,
    pub error: Option<String>,
}

/// 裝置的公網 IP 跟上次不同。/ The device's public address differs from last time.
#[derive(Debug, Clone, PartialEq)]
pub struct IpChange {
    pub tunnel_id: i64,
    pub tunnel_name: String,
    pub owner_id: i64,
    pub ip: String,
    pub previous: String,
}

/// 一段開始：端點列換成這一段的，連線歷史開一列（這條通道還開著的先關掉，只留最近
/// [`super::tunnel_sessions::KEEP_PER_TUNNEL`] 列），還不知道怎麼加進來的通道就記這次的方式。/ A period starts: the endpoint
/// row becomes this period's, a history row opens (whatever is still open for the tunnel closes first; the newest
/// [`super::tunnel_sessions::KEEP_PER_TUNNEL`] are kept), and a tunnel that does not know how it was added takes this way.
pub async fn open(db: &Db, o: &Opening<'_>) -> sqlx::Result<Option<IpChange>> {
    let mut tx = db.write.begin().await?;
    sqlx::query(&format!(
        "INSERT INTO {E} (tunnel_id, ip, connected_at, last_seen_at, transport, transport_tls) SELECT id, ?, ?, ?, ?, ? FROM {T} WHERE id = ? \
         ON CONFLICT(tunnel_id) DO UPDATE SET ip = excluded.ip, connected_at = excluded.connected_at, last_seen_at = excluded.last_seen_at, \
         transport = excluded.transport, transport_tls = excluded.transport_tls"
    ))
    .bind(o.ip)
    .bind(o.at)
    .bind(o.at)
    .bind(o.transport)
    .bind(o.tls)
    .bind(o.tunnel_id)
    .execute(&mut *tx)
    .await?;
    let way = if o.transport == "websocket" { "websocket" } else { "ssh" };
    sqlx::query(&format!("UPDATE {T} SET way_in = ? WHERE id = ? AND way_in IS NULL")).bind(way).bind(o.tunnel_id).execute(&mut *tx).await?;
    // 連上了，就不是「在裝置上被移除了」。/ Connected, so no longer "removed on the device".
    sqlx::query(&format!("UPDATE {T} SET left_at = NULL, left_from = NULL WHERE id = ? AND left_at IS NOT NULL")).bind(o.tunnel_id).execute(&mut *tx).await?;
    sqlx::query(&format!("UPDATE {S} SET disconnected_at = ? WHERE disconnected_at IS NULL AND tunnel_id = ?")).bind(o.at).bind(o.tunnel_id).execute(&mut *tx).await?;
    sqlx::query(&format!("INSERT INTO {S} (tunnel_id, ip, connected_at) SELECT id, ?, ? FROM {T} WHERE id = ?")).bind(o.ip).bind(o.at).bind(o.tunnel_id).execute(&mut *tx).await?;
    sqlx::query(&format!("DELETE FROM {S} WHERE tunnel_id = ? AND id NOT IN (SELECT id FROM {S} WHERE tunnel_id = ? ORDER BY id DESC LIMIT {})", super::tunnel_sessions::KEEP_PER_TUNNEL))
        .bind(o.tunnel_id)
        .bind(o.tunnel_id)
        .execute(&mut *tx)
        .await?;
    let changed = if o.public { set_public_ip(&mut tx, o.tunnel_id, o.ip, "gateway", o.at).await? } else { None };
    tx.commit().await?;
    Ok(changed)
}

/// 探測的結果，寫在 `started` 開始的那一段上；那一段的列不在（它開始時沒寫進去）= `RowNotFound`，什麼都不寫。公網 IP 也記在
/// 連線歷史那一列：gateway 只看到內部位址時，那才是這次連線真正的來源。有回答也算「看到它」：行程被砍掉後，還開著的那一段就收在
/// 這個時間。/ What a probe learned, on the period that began at
/// `started`; when that period has no row (its start was not written) this is `RowNotFound` and nothing is written. The
/// public IP goes on the history row too: behind an internal peer that is where the connection really came from. An answer
/// also counts as having seen the device: after a killed process, the period left open is closed at that time.
pub async fn probed(db: &Db, tunnel_id: i64, started: &str, probed: &Probed, at: &str) -> sqlx::Result<Option<IpChange>> {
    let mut tx = db.write.begin().await?;
    let written = sqlx::query(&format!(
        "UPDATE {E} SET last_seen_at = CASE WHEN ? IS NULL THEN ? ELSE last_seen_at END, hostname = COALESCE(?, hostname), lan = COALESCE(?, lan), \
         facts_at = CASE WHEN ? IS NOT NULL THEN ? ELSE facts_at END, facts = COALESCE(?, facts), \
         probe_error = ?, probed_at = ? WHERE tunnel_id = ? AND connected_at = ?"
    ))
    .bind(&probed.error)
    .bind(at)
    .bind(&probed.hostname)
    .bind(&probed.lan)
    .bind(&probed.facts)
    .bind(at)
    .bind(&probed.facts)
    .bind(&probed.error)
    .bind(at)
    .bind(tunnel_id)
    .bind(started)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if written == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    let mut changed = None;
    if let Some((ip, source)) = &probed.public_ip {
        sqlx::query(&format!("UPDATE {S} SET public_ip = ?, public_source = ? WHERE tunnel_id = ? AND connected_at = ?")).bind(ip).bind(source).bind(tunnel_id).bind(started).execute(&mut *tx).await?;
        changed = set_public_ip(&mut tx, tunnel_id, ip, source, at).await?;
    }
    tx.commit().await?;
    Ok(changed)
}

/// 一段結束：只收它自己的那一列，之後的一段不動，不管這裡晚了多少才跑。/ A period ends: only its own row closes; a later
/// period stays as it is, however late this runs.
pub async fn close(db: &Db, tunnel_id: i64, started: &str, at: &str) -> sqlx::Result<()> {
    let mut tx = db.write.begin().await?;
    sqlx::query(&format!("UPDATE {E} SET last_seen_at = ? WHERE tunnel_id = ? AND connected_at = ?")).bind(at).bind(tunnel_id).bind(started).execute(&mut *tx).await?;
    sqlx::query(&format!("UPDATE {S} SET disconnected_at = ? WHERE disconnected_at IS NULL AND tunnel_id = ? AND connected_at = ?")).bind(at).bind(tunnel_id).bind(started).execute(&mut *tx).await?;
    tx.commit().await
}

/// 記下公網 IP；跟上次不同時舊的留在 `previous_ip`、回傳這次的更換（第一次不算換）。/ Store the public IP; when it differs from
/// the last one the old one is kept in `previous_ip` and the change is returned (the first one is no change).
async fn set_public_ip(tx: &mut SqliteConnection, tunnel_id: i64, ip: &str, source: &str, at: &str) -> sqlx::Result<Option<IpChange>> {
    let before: Option<(Option<String>, String, i64)> =
        sqlx::query_as(&format!("SELECT e.public_ip, t.host_friendly_name, t.user_id FROM {E} e JOIN {T} t ON t.id = e.tunnel_id WHERE e.tunnel_id = ?")).bind(tunnel_id).fetch_optional(&mut *tx).await?;
    let changed = before.and_then(|(previous, tunnel_name, owner_id)| {
        let previous = previous.filter(|p| p != ip)?;
        Some(IpChange { tunnel_id, tunnel_name, owner_id, ip: ip.to_string(), previous })
    });
    if let Some(ch) = &changed {
        sqlx::query(&format!("UPDATE {E} SET previous_ip = ?, changed_at = ? WHERE tunnel_id = ?")).bind(&ch.previous).bind(at).bind(tunnel_id).execute(&mut *tx).await?;
    }
    sqlx::query(&format!("UPDATE {E} SET public_ip = ?, public_source = ? WHERE tunnel_id = ?")).bind(ip).bind(source).bind(tunnel_id).execute(&mut *tx).await?;
    Ok(changed)
}
