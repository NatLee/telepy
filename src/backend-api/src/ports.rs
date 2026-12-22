//! 工作的目的地是誰，以及每個 reverse port 現在是誰的（#773）。
//!
//! 規則只有一條：**為一條通道留著的東西（轉發、池裡的連線、開著的檔案管理、交接）記著它是為哪個 [`Device`] 做的，等於現在的
//! 那個就算數，不等於就作廢。** `Device` 從通道那一列讀出來；[`Ports`] 是「現在的那個」，由提交改動的同一步發布
//! （`db::tunnels` 的 `published`：唯一的寫入連線還沒放手），所以發布的順序就是提交的順序，晚到的收尾不會蓋掉下一個主人。
//! 純邏輯，測試在下面。
//! Who work is for, and whose each reverse port is now (#773). One rule: **whatever is kept for a tunnel (a forward, a
//! pooled connection, an open file manager, a handover) remembers the [`Device`] it was made for; it is good while that
//! equals the current one and void once it does not.** A `Device` is read from the tunnel's row; [`Ports`] is "the
//! current one", published by the step that commits the change (`published` in `db::tunnels`: the one writer connection
//! is still held), so the order of publishing is the order of committing and a late cleanup never overwrites the next
//! owner. Pure; tests below.
//!
//! 機器的 host key 不在裡面：那是「信不信這台機器」，不是「要去哪裡」（`ssh::host_keys`）。/ The machine's host key is not part
//! of it: that is whether a machine is trusted, not where the work goes (`ssh::host_keys`).

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::util::Locked;

/// 一個目的地：哪條通道、它的 reverse port、它的裝置金鑰（摘要；註解不算）。通道換了號碼或金鑰就是另一個目的地。
/// A destination: the tunnel, its reverse port and its device key (a digest; the comment does not count). A tunnel that
/// got another number or key is another destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Device {
    pub tunnel_id: i64,
    pub port: i64,
    key: [u8; 32],
}

impl Device {
    pub fn of(t: &crate::db::tunnels::Tunnel) -> Self {
        Self::new(t.id, t.reverse_port, &t.key)
    }

    pub fn new(tunnel_id: i64, port: i64, key: &str) -> Self {
        let bare = crate::device_keys::authorized_keys::parse_public_key(key).map(|p| p.bare);
        Self { tunnel_id, port, key: Sha256::digest(bare.as_deref().unwrap_or(key.trim())).into() }
    }
}

/// 這份工作的目的地已經不是現在的那個（通道刪了、換了 port 或裝置金鑰）。這是終點，不是一般的連不上：任何退路、重試
/// 都不能接著做（exec 退路、bulk 退回共用、遠端瀏覽器重試、換帳號再試）。/ The work's destination is not the current one any
/// more (the tunnel is gone, or has another port or device key). Terminal, not a connection failure: no fallback or
/// retry may go on (the exec fallback, bulk falling back to the shared channel, the remote browser's retry, trying the
/// next login).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superseded;

impl std::fmt::Display for Superseded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the tunnel's device changed; try again")
    }
}

impl std::error::Error for Superseded {}

impl Superseded {
    pub fn error() -> anyhow::Error {
        anyhow::Error::new(Superseded)
    }
}

/// 錯誤鏈裡有沒有 [`Superseded`]。/ Whether an error chain holds a [`Superseded`].
pub fn superseded(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Superseded>())
}

/// 一次提交之後，一個 port 是誰的（None = 沒人）。/ Whose a port is after a commit (None: nobody's).
pub type Owned = (i64, Option<Device>);

/// 一條通道從 `before` 變成 `after`（None = 沒有這條）改了哪些 port 的主人；目的地沒變就是空的。
/// Which ports' owners change when a tunnel goes from `before` to `after` (None: no such tunnel); empty when the
/// destination is the same.
pub fn changes(before: Option<Device>, after: Option<Device>) -> Vec<Owned> {
    if before == after {
        return Vec::new();
    }
    let left = before.filter(|b| after.is_none_or(|a| a.port != b.port)).map(|b| (b.port, None));
    left.into_iter().chain(after.map(|a| (a.port, Some(a)))).collect()
}

/// 這個程序開始以來換過主人的 port 現在是誰的。沒在裡面 = 沒換過，資料庫裡讀到的就是。/ Whose each port is, for the ports
/// that changed since the process started; one that is not here has not changed, and what the DB says holds.
#[derive(Default)]
pub struct Ports {
    owners: Mutex<HashMap<i64, Option<Device>>>,
    /// 每次發布動一下，等著的（[`Ports::left`]）再看一次。/ Touched by every publication, so those waiting
    /// ([`Ports::left`]) look again.
    published: watch::Sender<()>,
}

impl Ports {
    /// 只由 `Gateway::publish` 叫（同一步拿掉別人的轉發）。/ Called by `Gateway::publish` only (which takes the others'
    /// forwards in the same step).
    pub(crate) fn publish(&self, changes: &[Owned]) {
        self.owners.locked().extend(changes.iter().copied());
        self.published.send_replace(());
    }

    /// 這份工作的目的地還是現在的那個嗎。/ Whether this is still the current destination.
    pub fn current(&self, dev: Device) -> bool {
        self.owners.locked().get(&dev.port).is_none_or(|owner| *owner == Some(dev))
    }

    /// `dev` 不再是現在的目的地時回來。閒著的工作（開著的檔案管理）沒有在用連線，斷線不會叫醒它，等的是這個。/ Returns once
    /// `dev` is no longer the current destination. Idle work (an open file manager) uses no connection whose end would
    /// wake it; this is what it waits for.
    pub async fn left(&self, dev: Device) {
        let mut published = self.published.subscribe();
        while self.current(dev) {
            if published.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBFMTLnePuaGOxl3EJT8Df9aGCEHEd2IuBSV2JJk6b7y";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOKX9aBPl0tyLIgbvNLVy2ZHYTZbXIuYyTMWz4y3Jsns";

    #[test]
    fn a_destination_is_the_tunnel_its_port_and_its_bare_key() {
        let base = Device::new(1, 40001, A);
        let cases = [
            ((1, 40001, format!("{A} pi@box")), true), // a comment is not a new key
            ((1, 40001, format!("  {A}\n")), true),
            ((1, 40001, B.to_string()), false),
            ((1, 40002, A.to_string()), false),
            ((2, 40001, A.to_string()), false),
        ];
        for ((id, port, key), same) in cases {
            assert_eq!(Device::new(id, port, &key) == base, same, "{id} {port} {key:?}");
        }
    }

    #[test]
    fn work_stands_while_its_destination_is_the_current_one() {
        let (old, renumbered, rekeyed, next) = (Device::new(1, 40001, A), Device::new(1, 40002, A), Device::new(1, 40001, B), Device::new(2, 40001, B));
        // (what was committed, in order) → is `old` / `renumbered` / `rekeyed` / `next` still good
        let cases = [
            (vec![], [true, true, true, true]), // nothing changed since the start: the row is right
            (vec![(Some(old), Some(renumbered))], [false, true, false, false]),
            (vec![(Some(old), Some(rekeyed))], [false, true, true, false]),
            (vec![(Some(old), None)], [false, true, false, false]),
            (vec![(Some(old), None), (None, Some(next))], [false, true, false, true]), // the number went to another tunnel
            (vec![(Some(old), Some(rekeyed)), (Some(rekeyed), Some(old))], [true, true, false, false]), // back to the same: the same destination
            (vec![(Some(old), Some(old))], [true, true, true, true]), // a rename changes no destination
        ];
        for (commits, want) in cases {
            let p = Ports::default();
            for (before, after) in &commits {
                p.publish(&changes(*before, *after));
            }
            assert_eq!([old, renumbered, rekeyed, next].map(|d| p.current(d)), want, "{commits:?}");
        }
    }
}
