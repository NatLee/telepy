//! 通道的連線紀錄（連線歷史、端點列、`way_in`）怎麼寫：帶著 port 的一段期間（[`Stint`]）是一筆紀錄的身分。
//!
//! 換一條轉發帶著 port（登記、接手、下一個補上、斷線、取消、port 換主人）時，舊的那一段關掉、新的一段打開；都在改名單的
//! 那把鎖裡（[`Gateway::change`]）排進同一條佇列（[`Record`]），由一個寫入者照順序寫進資料庫。所以紀錄的順序就是轉發
//! 換手的順序：晚到的寫入蓋不掉新的，請求中途被取消也不會掉一筆收尾，不必再用 port 查是哪條通道。
//!
//! How a tunnel's connection records (history rows, the endpoint row, `way_in`) are written: one period of carrying the
//! port ([`Stint`]) is a record's identity. When another forward carries the port (registered, promoted, next in line, a
//! disconnect, a cancel, the port changing hands) the old period closes and a new one opens. Both are queued under the
//! lock the line changes under ([`Gateway::change`], [`Record`]) and one writer applies them in order, so the records
//! follow the order of the forwards: a late write cannot overwrite a newer one, a cancelled request cannot lose a
//! release, and nothing looks a tunnel up by port.

use std::net::SocketAddr;
use std::sync::Weak;

use tokio::sync::mpsc::UnboundedReceiver;

use super::Gateway;
use crate::db;

/// 帶著 port 的一段期間：哪條通道（轉發登記在它名下）、何時開始（連線歷史那一列的 `connected_at`）。
/// One period of carrying a port: the tunnel it is registered under, and when it began (the history row's
/// `connected_at`).
#[derive(Debug, Clone)]
pub(super) struct Stint {
    pub tunnel_id: i64,
    pub started: String,
}

/// 排給寫入者的一筆。/ One entry for the writer.
#[derive(Debug)]
pub(super) enum Record {
    /// 一段開始：端點列、`way_in`、連線歷史開一列，公網來源時也記公網 IP。/ A period began: the endpoint row, `way_in`, a
    /// history row, and the public IP when the peer is public.
    Open { port: u16, stint: Stint, peer: SocketAddr, ip: String, transport: &'static str, tls: Option<bool> },
    /// 一段結束：只收這一段自己的那一列（`connected_at` = 它開始的時間）。/ A period ended: only its own row is closed
    /// (`connected_at` = when it began).
    Close { port: u16, stint: Stint, at: String },
    /// 屏障：寫入者寫到這裡，前面排的都已經寫進去了（[`Gateway::flush_records`]）。/ A barrier: once the writer reaches it,
    /// everything queued before is written ([`Gateway::flush_records`]).
    Barrier(tokio::sync::oneshot::Sender<()>),
}

/// 寫入者：照排進來的順序寫。gateway 不在了（佇列的另一端隨它關掉）就結束。/ The writer, in queue order; it ends when the
/// gateway is gone (the queue's other end goes with it).
pub(super) async fn write(gateway: Weak<Gateway>, mut queue: UnboundedReceiver<Record>) {
    while let Some(record) = queue.recv().await {
        if let Record::Barrier(done) = record {
            let _ = done.send(());
            continue;
        }
        let Some(gw) = gateway.upgrade() else { return };
        match record {
            Record::Open { port, stint, peer, ip, transport, tls } => opened(&gw, port, &stint, peer, &ip, transport, tls).await,
            Record::Close { port, stint, at } => closed(&gw, port, &stint, &at).await,
            Record::Barrier(_) => {}
        }
    }
}

async fn opened(gw: &Gateway, port: u16, stint: &Stint, peer: SocketAddr, ip: &str, transport: &'static str, tls: Option<bool>) {
    let (db, tunnel_id, at) = (&gw.db, stint.tunnel_id, stint.started.as_str());
    if let Err(e) = db::tunnel_endpoints::record_connected(db, tunnel_id, ip, at, transport, tls).await {
        tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot record tunnel endpoint");
    }
    // 還不知道這條隧道怎麼加進來的（手動貼的腳本）：第一次連上的方式就是。/ Unknown so far: the first connection's way is it.
    let way = if transport == "websocket" { "websocket" } else { "ssh" };
    if let Err(e) = db::tunnels::fill_way_in(db, tunnel_id, way).await {
        tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot record how the tunnel was added");
    }
    // 連線歷史每段都記（不管 IP 有沒有換）。/ The connection history records every period.
    if let Err(e) = db::tunnel_sessions::open(db, tunnel_id, ip, at).await {
        tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot record tunnel session");
    }
    // 只有公網來源才算裝置的公網 IP；代理 / Docker 的內部位址交給 `device_info` 向裝置問。
    // Only a public peer is the device's public IP; behind a proxy / Docker forward `device_info` asks the device.
    let Ok(addr) = ip.parse::<std::net::IpAddr>() else { return };
    if crate::geoip::scope(addr) != crate::geoip::Scope::Public {
        return;
    }
    match db::tunnel_endpoints::update_public_ip(db, tunnel_id, ip, "gateway", at, Some(at)).await {
        Ok(Some(ch)) => gw.announce_ip_change(port, &ch, ip, Some(peer)).await,
        Ok(None) => {}
        Err(e) => tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot record public ip"),
    }
}

async fn closed(gw: &Gateway, port: u16, stint: &Stint, at: &str) {
    let (db, tunnel_id) = (&gw.db, stint.tunnel_id);
    if let Err(e) = db::tunnel_endpoints::record_released(db, tunnel_id, &stint.started, at).await {
        tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot record tunnel release");
    }
    if let Err(e) = db::tunnel_sessions::close(db, tunnel_id, &stint.started, at).await {
        tracing::warn!(port, tunnel_id, error = %e, "gateway: cannot close tunnel session");
    }
}
