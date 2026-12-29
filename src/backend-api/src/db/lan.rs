//! 隧道背後的區網主機（跳板機表，#20）：掃描找到的與手動加的都在這裡。掃描以 upsert 合併，
//! 不覆蓋使用者給的標籤 / 帳號 / SSH port。
//! LAN hosts behind a tunnel (the jump-host table): scanned and manual entries; scans upsert without
//! overwriting the user's label, username or SSH port.

use std::collections::BTreeSet;

use sqlx::{FromRow, SqliteConnection, SqliteExecutor};

use super::Db;
use crate::lan::parse_cidr;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct LanHost {
    pub id: i64,
    pub tunnel_id: i64,
    /// IPv4 位址或主機名稱。/ IPv4 address or hostname.
    pub address: String,
    pub hostname: Option<String>,
    pub mac: Option<String>,
    /// JSON 陣列（最後一次掃描開著的 port）。/ JSON array of the ports open at the last scan.
    pub open_ports: String,
    pub ssh_banner: Option<String>,
    /// JSON 陣列（`lan::fingerprint::Service`，最後一次掃描認出來的）。/ JSON array of what the last scan recognised.
    pub services: String,
    pub label: Option<String>,
    /// 連這台機器時預設的帳號。/ Default login user on this machine.
    pub username: Option<String>,
    pub ssh_port: i64,
    /// `scan` | `manual`
    pub source: String,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    /// 最後一次有掃描探過它（整網段或「檢查這台」）。/ When a scan (full or a check) last covered it.
    pub checked_at: Option<String>,
    /// 使用者寫的備註（掃描不會動）。/ The person's notes (scans never touch them).
    pub notes: Option<String>,
    /// JSON 陣列：標籤（`tunnel_tags::normalize_labels` 的規則）。/ JSON array of labels (the tunnel label rules).
    pub labels: String,
    /// JSON `lan::os::OsCheck`：「這台跑什麼系統」最後一次的結果。/ The last OS check (JSON).
    pub os_check: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl LanHost {
    pub fn open_port_list(&self) -> Vec<u16> {
        serde_json::from_str(&self.open_ports).unwrap_or_default()
    }
    pub fn label_list(&self) -> Vec<String> {
        serde_json::from_str(&self.labels).unwrap_or_default()
    }
    pub fn service_list(&self) -> Vec<crate::lan::fingerprint::Service> {
        serde_json::from_str(&self.services).unwrap_or_default()
    }
}

/// 掃描找到的一台主機。/ One host found by a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: String,
    pub hostname: Option<String>,
    pub mac: Option<String>,
    pub open_ports: Vec<u16>,
    pub ssh_banner: Option<String>,
    pub services: Vec<crate::lan::fingerprint::Service>,
    /// 裝置自己（位址 `localhost`，source = `self`）。/ The device itself (address `localhost`, source `self`).
    pub own: bool,
}

/// 一條隧道最近一次掃描的整體結果。/ A tunnel's last scan as a whole.
#[derive(Debug, Clone, Default, FromRow)]
pub struct LanMeta {
    pub tunnel_id: i64,
    /// JSON 陣列（CIDR）。/ JSON array of CIDRs.
    pub networks: String,
    pub gateway: Option<String>,
    pub scanned_at: Option<String>,
    /// JSON（`lan::device_self::Changes`）。/ JSON of what changed.
    pub changes: Option<String>,
}

impl LanMeta {
    pub fn network_list(&self) -> Vec<String> {
        serde_json::from_str(&self.networks).unwrap_or_default()
    }
}

pub async fn meta(db: &Db, tunnel_id: i64) -> sqlx::Result<Option<LanMeta>> {
    sqlx::query_as("SELECT tunnel_id, networks, gateway, scanned_at, changes FROM telepy_lan_meta WHERE tunnel_id = ?").bind(tunnel_id).fetch_optional(&db.read).await
}

pub async fn save_meta(db: &Db, m: &LanMeta) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO telepy_lan_meta (tunnel_id, networks, gateway, scanned_at, changes) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(tunnel_id) DO UPDATE SET networks = excluded.networks, gateway = excluded.gateway, scanned_at = excluded.scanned_at, changes = excluded.changes",
    )
    .bind(m.tunnel_id)
    .bind(&m.networks)
    .bind(&m.gateway)
    .bind(&m.scanned_at)
    .bind(&m.changes)
    .execute(&db.write)
    .await?;
    Ok(())
}

const T: &str = "telepy_lan_host";
const COLS: &str = "id, tunnel_id, address, hostname, mac, open_ports, ssh_banner, services, label, username, ssh_port, source, first_seen, last_seen, checked_at, notes, labels, os_check, created_at, updated_at";

pub async fn hosts_for_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<LanHost>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE tunnel_id = ? ORDER BY id")).bind(tunnel_id).fetch_all(&db.read).await
}

pub async fn host_by_id(db: &Db, id: i64) -> sqlx::Result<Option<LanHost>> {
    host_on(&db.read, id).await
}

async fn host_on(reader: impl SqliteExecutor<'_>, id: i64) -> sqlx::Result<Option<LanHost>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(reader).await
}

pub async fn create_manual(conn: &mut SqliteConnection, tunnel_id: i64, address: &str, label: Option<&str>, username: Option<&str>, ssh_port: i64) -> sqlx::Result<LanHost> {
    let now = now_db();
    let id = sqlx::query(&format!(
        "INSERT INTO {T} (tunnel_id, address, open_ports, label, username, ssh_port, source, created_at, updated_at) VALUES (?, ?, '[]', ?, ?, ?, 'manual', ?, ?)"
    ))
    .bind(tunnel_id)
    .bind(address)
    .bind(label)
    .bind(username)
    .bind(ssh_port)
    .bind(&now)
    .bind(&now)
    .execute(&mut *conn)
    .await?
    .last_insert_rowid();
    host_on(conn, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub struct HostPatch<'a> {
    pub label: Option<Option<&'a str>>,
    pub username: Option<Option<&'a str>>,
    pub ssh_port: Option<i64>,
    pub notes: Option<Option<&'a str>>,
    /// 整組換掉（JSON 陣列）。/ Replaces the set (a JSON array).
    pub labels: Option<&'a str>,
}

/// 改完的樣子。寫在呼叫的人開的寫入交易裡，新增和刪除也是。/ What it is afterwards. Written in the write transaction of the caller, as adding and removing one are.
pub async fn update(conn: &mut SqliteConnection, id: i64, p: HostPatch<'_>) -> sqlx::Result<LanHost> {
    if let Some(v) = p.label {
        sqlx::query(&format!("UPDATE {T} SET label = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *conn).await?;
    }
    if let Some(v) = p.username {
        sqlx::query(&format!("UPDATE {T} SET username = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *conn).await?;
    }
    if let Some(v) = p.ssh_port {
        sqlx::query(&format!("UPDATE {T} SET ssh_port = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *conn).await?;
    }
    if let Some(v) = p.notes {
        sqlx::query(&format!("UPDATE {T} SET notes = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *conn).await?;
    }
    if let Some(v) = p.labels {
        sqlx::query(&format!("UPDATE {T} SET labels = ? WHERE id = ?")).bind(v).bind(id).execute(&mut *conn).await?;
    }
    sqlx::query(&format!("UPDATE {T} SET updated_at = ? WHERE id = ?")).bind(now_db()).bind(id).execute(&mut *conn).await?;
    host_on(conn, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn delete(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<()> {
    // 存給這台主機的登入一起刪。/ Saved logins for this host go too.
    sqlx::query("DELETE FROM telepy_credential WHERE lan_host_id = ?").bind(id).execute(&mut *conn).await?;
    sqlx::query("DELETE FROM telepy_lan_watch WHERE host_id = ?").bind(id).execute(&mut *conn).await?;
    sqlx::query(&format!("DELETE FROM {T} WHERE id = ?")).bind(id).execute(conn).await?;
    Ok(())
}

/// 合併一次掃描的結果：新的插入（source = scan），已知的更新「看到的」欄位（名稱 / MAC / port / banner / 服務 / last_seen），
/// 不動標籤、帳號、SSH port 與 source。回傳 (新增, 更新) 筆數。
/// Merge a scan: insert new hosts, refresh what was observed on known ones; returns (inserted, updated).
/// `now` = 這次掃描的時間，同一個值也寫進 `telepy_lan_meta.scanned_at`，所以「上次掃描沒看到」= `last_seen < scanned_at`。
/// `now` = this scan's time; the same value goes into `telepy_lan_meta.scanned_at`, so "not seen in the last scan" is
/// exactly `last_seen < scanned_at`.
pub async fn upsert_scanned(db: &Db, tunnel_id: i64, hosts: &[Found], now: &str) -> sqlx::Result<(usize, usize)> {
    let mut tx = db.begin_write().await?;
    let (mut inserted, mut updated) = (0usize, 0usize);
    for h in hosts {
        let ports = serde_json::to_string(&h.open_ports).unwrap_or_else(|_| "[]".into());
        let services = serde_json::to_string(&h.services).unwrap_or_else(|_| "[]".into());
        let existing: Option<i64> = sqlx::query_scalar(&format!("SELECT id FROM {T} WHERE tunnel_id = ? AND address = ?"))
            .bind(tunnel_id)
            .bind(&h.address)
            .fetch_optional(&mut *tx)
            .await?;
        match existing {
            Some(id) => {
                sqlx::query(&format!(
                    "UPDATE {T} SET hostname = COALESCE(?, hostname), mac = COALESCE(?, mac), open_ports = ?, ssh_banner = COALESCE(?, ssh_banner), services = ?, \
                     first_seen = COALESCE(first_seen, ?), last_seen = ?, updated_at = ? WHERE id = ?"
                ))
                .bind(&h.hostname)
                .bind(&h.mac)
                .bind(&ports)
                .bind(&h.ssh_banner)
                .bind(&services)
                .bind(now)
                .bind(now)
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                updated = updated.saturating_add(1);
            }
            None => {
                sqlx::query(&format!(
                    "INSERT INTO {T} (tunnel_id, address, hostname, mac, open_ports, ssh_banner, services, ssh_port, source, first_seen, last_seen, created_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, 22, ?, ?, ?, ?, ?)"
                ))
                .bind(tunnel_id)
                .bind(&h.address)
                .bind(&h.hostname)
                .bind(&h.mac)
                .bind(&ports)
                .bind(&h.ssh_banner)
                .bind(&services)
                .bind(if h.own { "self" } else { "scan" })
                .bind(now)
                .bind(now)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                // 裝置自己不算「新主機」。/ The device itself isn't a "new host".
                if !h.own {
                    inserted = inserted.saturating_add(1);
                }
            }
        }
    }
    tx.commit().await?;
    Ok((inserted, updated))
}

/// 這些主機被這次掃描探過了（找到或沒找到都算）。/ These hosts were covered by this scan, found or not.
/// 存「這台跑什麼系統」的結果。/ Store an OS check's result.
pub async fn save_os_check(db: &Db, id: i64, json: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET os_check = ?, updated_at = ? WHERE id = ?")).bind(json).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}

pub async fn mark_checked(db: &Db, ids: &[i64], at: &str) -> sqlx::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin_write().await?;
    for id in ids {
        sqlx::query(&format!("UPDATE {T} SET checked_at = ? WHERE id = ?")).bind(at).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

// ── 定時重掃 / Scheduled rescans ───────────────────────────────────────────

#[derive(Debug, Clone, FromRow)]
pub struct LanSchedule {
    pub tunnel_id: i64,
    /// 設定的人；掃描用他的身分與權限跑。/ Who set it; scans run as them.
    pub user_id: i64,
    pub every_secs: i64,
    pub username: Option<String>,
    /// JSON 陣列（CIDR）；null = 裝置自己的網段。/ JSON array of CIDRs; null = the device's own networks.
    pub subnets: Option<String>,
    /// JSON 陣列；null = 預設 port。/ JSON array; null = the default ports.
    pub ports: Option<String>,
    pub identify: bool,
    pub next_at: String,
    pub last_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl LanSchedule {
    pub fn subnet_list(&self) -> Option<Vec<String>> {
        self.subnets.as_deref().and_then(|s| serde_json::from_str(s).ok())
    }
    pub fn port_list(&self) -> Option<Vec<i64>> {
        self.ports.as_deref().and_then(|s| serde_json::from_str(s).ok())
    }

    /// 要看哪些 port，照掃描讀它的方式：順序、寫了兩次都不算。/ The ports to look at, the way a scan reads them: neither their order nor one written twice counts.
    pub fn ports_asked(&self) -> Option<BTreeSet<i64>> {
        self.port_list().map(|ports| ports.into_iter().collect())
    }

    /// 要看哪些網段，同上；寫成網段裡的哪個位址也不算。/ The subnets to look at, likewise; nor does which address of one was written.
    pub fn subnets_asked(&self) -> Option<BTreeSet<String>> {
        let network = |written: &String| parse_cidr(written).map_or_else(|_| written.clone(), |n| n.cidr());
        self.subnet_list().map(|list| list.iter().map(network).collect())
    }
}

const SCHED: &str = "tunnel_id, user_id, every_secs, username, subnets, ports, identify, next_at, last_at, last_error, created_at, updated_at";

pub async fn schedule(db: &Db, tunnel_id: i64) -> sqlx::Result<Option<LanSchedule>> {
    sqlx::query_as(&format!("SELECT {SCHED} FROM telepy_lan_schedule WHERE tunnel_id = ?")).bind(tunnel_id).fetch_optional(&db.read).await
}

/// 到期的（`next_at` ≤ now）。/ The ones that are due.
pub async fn due_schedules(db: &Db, now: &str) -> sqlx::Result<Vec<LanSchedule>> {
    sqlx::query_as(&format!("SELECT {SCHED} FROM telepy_lan_schedule WHERE next_at <= ? ORDER BY next_at")).bind(now).fetch_all(&db.read).await
}

/// 新增或整組換掉（`last_at` / `last_error` 留著），在呼叫的人開的寫入交易裡。/ Insert or replace the settings (last run kept), in the write transaction of the caller.
pub async fn save_schedule(conn: &mut SqliteConnection, s: &LanSchedule) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO telepy_lan_schedule (tunnel_id, user_id, every_secs, username, subnets, ports, identify, next_at, last_at, last_error, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?) \
         ON CONFLICT(tunnel_id) DO UPDATE SET user_id = excluded.user_id, every_secs = excluded.every_secs, username = excluded.username, subnets = excluded.subnets, \
         ports = excluded.ports, identify = excluded.identify, next_at = excluded.next_at, updated_at = excluded.updated_at",
    )
    .bind(s.tunnel_id)
    .bind(s.user_id)
    .bind(s.every_secs)
    .bind(&s.username)
    .bind(&s.subnets)
    .bind(&s.ports)
    .bind(s.identify)
    .bind(&s.next_at)
    .bind(&s.created_at)
    .bind(&s.updated_at)
    .execute(conn)
    .await?;
    Ok(())
}

/// 還是讀到的那一個（之後有人重新設定過的不是）。排程器動的只有它讀到的，人剛設好的那個不歸它。
/// Still the one that was read (not so once somebody set it anew). The scheduler touches only what it read: one a person has just set isn't its.
const THIS_ONE: &str = "tunnel_id = ? AND user_id = ? AND updated_at = ?";

/// 跑完一次：下次時間、結果。/ After a run: the next time and how it went.
pub async fn schedule_ran(db: &Db, s: &LanSchedule, at: &str, next_at: &str, error: Option<&str>) -> sqlx::Result<()> {
    let sql = format!("UPDATE telepy_lan_schedule SET last_at = ?, next_at = ?, last_error = ? WHERE {THIS_ONE}");
    sqlx::query(&sql).bind(at).bind(next_at).bind(error).bind(s.tunnel_id).bind(s.user_id).bind(&s.updated_at).execute(&db.write).await?;
    Ok(())
}

/// 只把下次往後挪（裝置離線、有別的掃描在跑）。/ Only move the next run (device offline, another scan running).
pub async fn postpone_schedule(db: &Db, s: &LanSchedule, next_at: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE telepy_lan_schedule SET next_at = ? WHERE {THIS_ONE}")).bind(next_at).bind(s.tunnel_id).bind(s.user_id).bind(&s.updated_at).execute(&db.write).await?;
    Ok(())
}

/// 刪掉讀到的那一個，在呼叫的人開的寫入交易裡；已經不是它了 = false。/ Deletes the one that was read, in the write transaction of the caller; false when it is another by now.
pub async fn drop_schedule(conn: &mut SqliteConnection, s: &LanSchedule) -> sqlx::Result<bool> {
    let r = sqlx::query(&format!("DELETE FROM telepy_lan_schedule WHERE {THIS_ONE}")).bind(s.tunnel_id).bind(s.user_id).bind(&s.updated_at).execute(conn).await?;
    Ok(r.rows_affected() > 0)
}

/// 刪掉通道的排程，不管是哪一個；同上。/ Deletes a tunnel's schedule, whichever it is; likewise.
pub async fn delete_schedule(conn: &mut SqliteConnection, tunnel_id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM telepy_lan_schedule WHERE tunnel_id = ?").bind(tunnel_id).execute(conn).await?.rows_affected() > 0)
}

// ── 注意的主機 / Watched hosts ─────────────────────────────────────────────

pub async fn set_watch(db: &Db, user_id: i64, host_id: i64, on: bool) -> sqlx::Result<()> {
    if on {
        sqlx::query("INSERT OR IGNORE INTO telepy_lan_watch (user_id, host_id, created_at) VALUES (?, ?, ?)").bind(user_id).bind(host_id).bind(now_db()).execute(&db.write).await?;
    } else {
        sqlx::query("DELETE FROM telepy_lan_watch WHERE user_id = ? AND host_id = ?").bind(user_id).bind(host_id).execute(&db.write).await?;
    }
    Ok(())
}

/// 這個人在注意的主機（某條隧道的）。/ The hosts of a tunnel this person watches.
pub async fn watched_by(db: &Db, user_id: i64, tunnel_id: i64) -> sqlx::Result<std::collections::HashSet<i64>> {
    let rows: Vec<(i64,)> = sqlx::query_as(&format!("SELECT w.host_id FROM telepy_lan_watch w JOIN {T} h ON h.id = w.host_id WHERE w.user_id = ? AND h.tunnel_id = ?"))
        .bind(user_id)
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// 一條隧道上每台被注意的主機 → 注意它的人。/ Each watched host of a tunnel → who watches it.
pub async fn watchers(db: &Db, tunnel_id: i64) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as(&format!("SELECT w.host_id, w.user_id FROM telepy_lan_watch w JOIN {T} h ON h.id = w.host_id WHERE h.tunnel_id = ? ORDER BY w.host_id, w.user_id"))
        .bind(tunnel_id)
        .fetch_all(&db.read)
        .await
}

