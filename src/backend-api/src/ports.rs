//! 每個 reverse port 換主人的紀錄（#734）。一個全域的 epoch 計數；port 換主人（通道刪了、通道換了號碼或裝置金鑰、新通道拿到
//! 它）時記下它在哪個 epoch 換的。任何「先查 DB 認出這個 port 屬於誰、之後才用」的事（gateway 認證後登記轉發、連線池握手後
//! 入池），查之前先記下 epoch，用之前問「這個 port 在那之後換過主人嗎」：換過就作廢。查完 DB、還沒用的那段空檔就這樣蓋住了。
//! 純邏輯，測試在下面。
//! Who owns each reverse port, as a record of changes (#734). One global epoch counter; when a port changes hands (its
//! tunnel deleted, the tunnel's number or device key changed, a new tunnel took it) the epoch of that change is kept
//! for the port. Anything that looks a port's owner up in the DB and uses it later (the gateway registering a forward
//! after authentication, the pool adding a connection after its handshake) notes the epoch before looking, and before
//! using asks "has this port changed hands since?": if so, it is void. That covers the gap between the lookup and the
//! use. Pure; tests below.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::util::Locked;

#[derive(Default)]
pub struct Ports {
    epoch: AtomicU64,
    changed: Mutex<HashMap<i64, u64>>,
}

impl Ports {
    /// 現在的 epoch：在查 DB「這個 port 是誰的」之前記下來。/ The current epoch: noted before looking up who owns a port.
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// 這個 port 換了主人。/ This port changed hands.
    pub fn changed_hands(&self, port: i64) {
        let mut changed = self.changed.locked();
        let e = self.epoch.fetch_add(1, Ordering::SeqCst).saturating_add(1);
        changed.insert(port, e);
    }

    /// 在 `since`（之前記下的 epoch）之後，這個 port 換過主人嗎。/ Has this port changed hands after `since` (an epoch
    /// noted earlier)?
    pub fn changed_since(&self, port: i64, since: u64) -> bool {
        self.changed_at(port).is_some_and(|e| e > since)
    }

    /// 這個 port 上次換主人的 epoch（沒換過 = None）。/ The epoch of this port's last change of hands (None: never).
    pub fn changed_at(&self, port: i64) -> Option<u64> {
        self.changed.locked().get(&port).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_is_void_once_its_port_changed_hands_after_it() {
        let p = Ports::default();
        let before = p.epoch();
        assert!(!p.changed_since(40001, before), "nothing changed yet");
        p.changed_hands(40001);
        assert!(p.changed_since(40001, before), "changed after the lookup: void");
        assert!(!p.changed_since(40002, before), "another port is not affected");
        let after = p.epoch();
        assert!(!p.changed_since(40001, after), "a lookup made after the change stands");
        p.changed_hands(40002);
        assert!(!p.changed_since(40001, after), "a change of another port does not void it");
        assert_eq!(p.changed_at(40001), Some(1));
        assert_eq!(p.changed_at(40003), None, "never changed hands");
    }
}
