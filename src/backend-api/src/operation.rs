//! 一條通道同時只有一件工作擁有它（#773）：刪除、換裝置上的服務、換 port 或金鑰，三者互斥。把服務金鑰交給裝置只跟刪除互斥
//! ——換服務途中，裝置上的腳本正要來拿金鑰（`rejoin --now`）。
//! 拿到的同時讀出這條通道現在的樣子（[`Operation::tunnel`]）：之後照它做，不照拿到之前讀的那份。
//! 以（通道 id、建立時間）記：測試裡每個 app 各有自己的 DB，id 會重複，建立時間不會；換了 port 也還是同一條。
//!
//! One operation at a time owns a tunnel (#773): deleting it, changing its service on the device, and changing its port
//! or key exclude one another. Handing its service key to the device only excludes the delete — during a service change
//! the script on the device comes back for the key (`rejoin --now`).
//! Taking the tunnel reads it as it is now ([`Operation::tunnel`]): the work follows that, not what was read before.
//! Keyed by (tunnel id, created_at): in tests every app has its own DB, so ids repeat but creation times do not; a
//! change of port keeps the key.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;
use tokio::sync::{watch, Notify};

use crate::access_change::Actor;
use crate::db::{self, tunnels::Tunnel, Db};
use crate::error::ApiError;
use crate::util::{Locked, TimeMath};

/// 一件工作是什麼。/ What an operation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Delete,
    /// 換裝置上的服務：改名、換連線方式、拿掉多的、更新載體、代跑重新加入。/ A change of the device's service: rename,
    /// switch, tidy, carrier update, a rejoin Telepy runs.
    Service,
    /// 同上，但是自動的，沒有人在等。/ The same, automatic, with nobody waiting for it.
    Upkeep,
    /// 換 port 或裝置金鑰。/ A change of port or device key.
    Identity,
    /// 把服務金鑰交給裝置（加入、安裝腳本、詳細資訊裡給人貼的那行）。/ The service key handed to the device (a join, an
    /// install script, the line in the details to paste).
    HandKey,
}

impl Kind {
    /// 兩件工作能不能同時擁有一條通道。/ Whether two operations may own a tunnel together.
    fn beside(self, other: Kind) -> bool {
        (self == Kind::HandKey && other != Kind::Delete) || (other == Kind::HandKey && self != Kind::Delete)
    }

    /// 擋著的這件等一下就好，還是馬上拒絕：短的工作才等，自動的工作從不等別人。/ Whether the one in the way is worth waiting for:
    /// only a short operation is, and an automatic one never waits.
    fn waits_for(self, other: Kind) -> bool {
        self != Kind::Upkeep && matches!(other, Kind::Upkeep | Kind::HandKey)
    }
}

type Key = (i64, String);

struct Running {
    id: u64,
    kind: Kind,
    skip_device: watch::Sender<Option<Actor>>,
}

static RUNNING: LazyLock<Mutex<HashMap<Key, Vec<Running>>>> = LazyLock::new(Default::default);
static ENDED: LazyLock<Notify> = LazyLock::new(Notify::new);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// 人的工作最多等短的工作（自動的、交金鑰的）多久。/ How long a person's operation waits for a short one (an automatic one, a
/// key being handed out).
const TURN: Duration = Duration::from_secs(10);

fn key(t: &Tunnel) -> Key {
    (t.id, t.created_at.clone())
}

/// 擁有一條通道的工作；放掉就結束。/ An operation owning a tunnel; dropping it ends it.
pub struct Operation {
    id: u64,
    skip_device: watch::Receiver<Option<Actor>>,
    /// 拿到之後讀的通道。/ The tunnel as read once it was taken.
    pub tunnel: Tunnel,
}

impl Drop for Operation {
    fn drop(&mut self) {
        let k = key(&self.tunnel);
        let mut running = RUNNING.locked();
        if let Some(list) = running.get_mut(&k) {
            list.retain(|r| r.id != self.id);
            if list.is_empty() {
                running.remove(&k);
            }
        }
        drop(running);
        ENDED.notify_waiters();
    }
}

impl Operation {
    /// 刪除被叫去跳過裝置了嗎（[`skip_device`]）。/ Was the delete told to skip the device ([`skip_device`])?
    pub fn skipped(&self) -> bool {
        self.skip_device.borrow().is_some()
    }

    /// 誰叫的。/ Who told it.
    pub fn skipped_by(&self) -> Option<Actor> {
        self.skip_device.borrow().clone()
    }

    /// 等到被叫跳過裝置（沒被叫就一直等）。/ Resolves once it is told to skip the device (never otherwise).
    pub async fn skip_requested(&self) {
        let mut rx = self.skip_device.clone();
        if rx.wait_for(Option::is_some).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// 為什麼沒拿到。/ Why a tunnel was not taken.
#[derive(Debug)]
pub enum Refused {
    /// 這件工作正擁有它。/ This operation owns it.
    By(Kind),
    Gone,
    Db(sqlx::Error),
}

impl From<Refused> for ApiError {
    fn from(r: Refused) -> Self {
        let (code, error) = match r {
            Refused::Gone => return ApiError::drf_not_found(),
            Refused::Db(e) => return ApiError::from(e),
            Refused::By(Kind::Delete) => ("deleting", "This tunnel is being deleted."),
            Refused::By(Kind::Service | Kind::Upkeep) => ("busy", "The device's service is being changed right now; try again once that is done."),
            Refused::By(Kind::Identity) => ("busy", "This tunnel's port or device key is being changed right now; try again in a moment."),
            Refused::By(Kind::HandKey) => ("busy", "Telepy is handing this tunnel's key to its device right now (a join or an install script); try again in a moment."),
        };
        ApiError::new(StatusCode::CONFLICT, json!({ "error": error, "code": code }))
    }
}

/// 登記一件工作；擋著它的那件 = Err。/ Register an operation; Err = the one in its way.
fn enter(k: &Key, kind: Kind) -> Result<(u64, watch::Receiver<Option<Actor>>), Kind> {
    let mut running = RUNNING.locked();
    let list = running.entry(k.clone()).or_default();
    // 擋著的不只一件時，先說不能等的那件：等得到的那件結束了也沒用。/ With several in the way, the one that is not waited
    // for comes first: the end of the other would not help.
    if let Some(r) = list.iter().filter(|r| !kind.beside(r.kind)).max_by_key(|r| !kind.waits_for(r.kind)) {
        return Err(r.kind);
    }
    let (skip_device, rx) = watch::channel(None);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    list.push(Running { id, kind, skip_device });
    Ok((id, rx))
}

/// 拿下這條通道，讀出它現在的樣子。擋著的是短的工作就等它一下（[`TURN`]），別的馬上拒絕；自動的工作從不等。
/// Take the tunnel and read it as it is now. A short operation in the way is waited for ([`TURN`]), any other refuses at
/// once; an automatic operation never waits.
pub async fn take(db: &Db, t: &Tunnel, kind: Kind) -> Result<Operation, Refused> {
    let k = key(t);
    let deadline = tokio::time::Instant::now().plus(TURN);
    let (id, skip_device) = loop {
        let ended = ENDED.notified();
        tokio::pin!(ended);
        ended.as_mut().enable();
        match enter(&k, kind) {
            Ok(taken) => break taken,
            Err(by) if kind.waits_for(by) => {
                if tokio::time::timeout_at(deadline, ended).await.is_err() {
                    return Err(Refused::By(by));
                }
            }
            Err(by) => return Err(Refused::By(by)),
        }
    };
    let mut operation = Operation { id, skip_device, tunnel: t.clone() };
    // 讀不到就把 `operation` 放掉 = 沒拿。/ Not readable: `operation` drops, so it was never taken.
    match db::tunnels::by_id(db, t.id).await {
        Ok(Some(now)) if key(&now) == k => operation.tunnel = now,
        Ok(_) => return Err(Refused::Gone),
        Err(e) => return Err(Refused::Db(e)),
    }
    Ok(operation)
}

/// 正在改這條通道的那件工作（交金鑰不算）。只是看一眼：給頁面顯示、給只讀裝置的盤點避開用；要改東西就 [`take`]。/ The operation
/// changing the tunnel now (handing a key out does not). Only a look, for showing it and for a survey, which only reads
/// the device, to keep out of its way; to change anything, [`take`] the tunnel.
pub fn changing(t: &Tunnel) -> Option<Kind> {
    RUNNING.locked().get(&key(t)).and_then(|l| l.iter().map(|r| r.kind).find(|k| *k != Kind::HandKey))
}

/// 叫正在跑的刪除不再等裝置（還沒做完的裝置步驟立刻結束，Telepy 自己的部分照做）；叫了幾次都算第一個叫的人的。沒有在刪 → false。
/// Tell a running delete to stop waiting for the device (its device steps end at once, Telepy's own part still runs); told more
/// than once, it was the first one who did. False when none runs.
pub fn skip_device(t: &Tunnel, by: &Actor) -> bool {
    let running = RUNNING.locked();
    let delete = running.get(&key(t)).and_then(|l| l.iter().find(|r| r.kind == Kind::Delete));
    let first = |asked: &mut Option<Actor>| {
        let first = asked.is_none();
        asked.get_or_insert_with(|| by.clone());
        first
    };
    delete.map(|r| r.skip_device.send_if_modified(first)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_may_own_a_tunnel_together() {
        use Kind::*;
        for a in [Delete, Service, Upkeep, Identity, HandKey] {
            for b in [Delete, Service, Upkeep, Identity, HandKey] {
                let together = matches!((a, b), (HandKey, Service | Upkeep | Identity | HandKey) | (Service | Upkeep | Identity, HandKey));
                assert_eq!(a.beside(b), together, "{a:?} beside {b:?}");
                let k = (1, format!("{a:?}{b:?}"));
                assert!(enter(&k, a).is_ok());
                assert_eq!(enter(&k, b).err(), (!together).then_some(a), "{b:?} while {a:?} runs");
            }
        }
        // 兩件都擋著刪除：說的是不能等的那件，不管誰先來。/ Two in a delete's way: the one not waited for, whoever came first.
        for (n, order) in [[HandKey, Identity], [Identity, HandKey]].into_iter().enumerate() {
            let k = (2, format!("{n}"));
            assert!(order.into_iter().all(|kind| enter(&k, kind).is_ok()));
            assert_eq!(enter(&k, Delete).err(), Some(Identity));
        }
    }
}
