//! 通道的連線紀錄（連線歷史、端點列、`way_in`）怎麼寫：帶著 port 的一段期間（[`Period`]）是一筆紀錄的身分。
//!
//! 換一條轉發帶著 port（登記、接手、下一個補上、斷線、取消、port 換主人）時，舊的那一段關掉、新的一段打開；都在改名單的
//! 那把鎖裡（[`Gateway::change`]）排進同一條佇列（[`Record`]），由一個寫入者照順序寫進資料庫。所以紀錄的順序就是轉發
//! 換手的順序：晚到的寫入蓋不掉新的，請求中途被取消也不會掉一筆收尾，不必再用 port 查是哪條通道。裝置探測的
//! 結果（`device_info`）也走這條佇列，只有它開始時的那一段在佇列的順序裡還開著才寫。
//!
//! How a tunnel's connection records (history rows, the endpoint row, `way_in`) are written: one period of carrying the
//! port ([`Period`]) is a record's identity. When another forward carries the port (registered, promoted, next in line, a
//! disconnect, a cancel, the port changing hands) the old period closes and a new one opens. Both are queued under the
//! lock the line changes under ([`Gateway::change`], [`Record`]) and one writer applies them in order, so the records
//! follow the order of the forwards: a late write cannot overwrite a newer one, a cancelled request cannot lose a
//! release, and nothing looks a tunnel up by port. What a device probe learned (`device_info`) goes through the same queue, and
//! is written only while the period it started in is still open in queue order.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Weak;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot;

use super::Gateway;
use crate::db::periods::{self, Opening, Probed};

/// 帶著 port 的一段期間：哪條通道（轉發登記在它名下）、何時開始（連線歷史那一列的 `connected_at`）、來源是不是公網位址。
/// One period of carrying a port: the tunnel it is registered under, when it began (the history row's `connected_at`),
/// and whether the peer is a public address.
#[derive(Debug, Clone)]
pub struct Period {
    pub port: u16,
    pub tunnel_id: i64,
    pub started: String,
    pub public_peer: bool,
}

/// 探測的結果存了沒有（[`Gateway::store_probe`]）。/ Whether what a probe learned was stored ([`Gateway::store_probe`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// 存了（問不到也存：存的是原因）。/ Stored (a failed probe too, as its reason).
    Yes,
    /// 探測開始時的那一段已經結束了：結果丟掉，下一段自己會再問。/ The period the probe started in is over: the result was
    /// dropped, and the next period asks for itself.
    PeriodEnded,
    /// 資料庫存不進去。/ The database could not store it.
    Failed,
}

/// 排給寫入者的一筆。/ One entry for the writer.
#[derive(Debug)]
pub(super) enum Record {
    /// 一段開始。/ A period began.
    Open { period: Period, peer: SocketAddr, ip: String, transport: &'static str, tls: Option<bool> },
    /// 這一段的裝置探測拿到的。/ What a device probe learned in this period.
    Probe { period: Period, at: String, probed: Probed, done: oneshot::Sender<Stored> },
    /// 一段結束。/ A period ended.
    Close { period: Period, at: String },
    /// 屏障：寫入者寫到這裡，前面排的都已經寫進去了（[`Gateway::flush_records`]）。/ A barrier: once the writer reaches it,
    /// everything queued before is written ([`Gateway::flush_records`]).
    Barrier(oneshot::Sender<()>),
}

/// 寫入者：照排進來的順序寫。gateway 不在了（佇列的另一端隨它關掉）就結束。/ The writer, in queue order; it ends when the
/// gateway is gone (the queue's other end goes with it).
pub(super) async fn write(gateway: Weak<Gateway>, mut queue: UnboundedReceiver<Record>) {
    // 佇列的順序裡，每條通道現在開著的那一段何時開始。/ In queue order: when each tunnel's open period began.
    let mut open: HashMap<i64, String> = HashMap::new();
    while let Some(record) = queue.recv().await {
        if let Record::Barrier(done) = record {
            let _ = done.send(());
            continue;
        }
        let Some(gw) = gateway.upgrade() else { return };
        match record {
            Record::Open { period, peer, ip, transport, tls } => {
                open.insert(period.tunnel_id, period.started.clone());
                let opening = Opening { tunnel_id: period.tunnel_id, at: &period.started, ip: &ip, public: period.public_peer, transport, tls };
                landed(&gw, &period, Some(peer), periods::open(&gw.db, &opening).await).await;
            }
            Record::Probe { period, at, probed, done } => {
                let stored = if open.get(&period.tunnel_id) != Some(&period.started) {
                    Stored::PeriodEnded
                } else if landed(&gw, &period, None, periods::probed(&gw.db, period.tunnel_id, &period.started, &probed, &at).await).await {
                    Stored::Yes
                } else {
                    Stored::Failed
                };
                let _ = done.send(stored);
            }
            Record::Close { period, at } => {
                if open.get(&period.tunnel_id) == Some(&period.started) {
                    open.remove(&period.tunnel_id);
                }
                landed(&gw, &period, None, periods::close(&gw.db, period.tunnel_id, &period.started, &at).await.map(|()| None)).await;
            }
            Record::Barrier(_) => {}
        }
    }
}

/// 寫進去了沒有；公網 IP 因此換了就發警示（只在這裡發，一次更換發一次）。/ Whether it was written; when that changed the
/// public IP the change is announced (only here, so once per change).
async fn landed(gw: &Gateway, period: &Period, peer: Option<SocketAddr>, written: sqlx::Result<Option<periods::IpChange>>) -> bool {
    match written {
        Ok(changed) => {
            if let Some(ch) = changed {
                gw.announce_ip_change(period.port, &ch, peer).await;
            }
            true
        }
        Err(e) => {
            tracing::warn!(port = period.port, tunnel_id = period.tunnel_id, error = %e, "gateway: cannot write a connection record");
            false
        }
    }
}
