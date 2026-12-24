//! 資料夾下載做到哪：zip 邊打包邊送，沒有 Content-Length，壓縮後的大小事先也不知道，所以下載的那一邊（`telepy cp`）只看得到收了
//! 多少。它要的話（`?follow=1`），下載的回應標頭（[`HEADER`]）帶一把鑰匙，拿它在另一條請求上聽（`download-progress`，事件串流）：
//! 裝置上的資料已經處理了多少（`read`）、整個資料夾多大（`total`，還沒算完是 null）。整個資料夾多大是下載開始之後才邊算的，下載
//! 不等它。鑰匙只在下載進行中有效、只給開始下載的那個人，只在記憶體裡。
//!
//! How far a folder download is: the zip is written while it is sent, without a Content-Length, and its size is not
//! known beforehand, so the side that downloads (`telepy cp`) sees only how much it received. When it asks
//! (`?follow=1`) the download's response carries a key ([`HEADER`]) to listen with on another request
//! (`download-progress`, an event stream): how much of what is on the device was dealt with (`read`) and how large the
//! folder is (`total`, null while it is being added up). That is added up once the download is under way; the download
//! does not wait for it. A key is good while its download runs, for the person who began it, and lives in memory only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use crate::util::Locked;

/// 下載的回應裡放鑰匙的標頭。/ The header of a download's response that carries the key.
pub const HEADER: &str = "x-telepy-progress";

/// 做到哪，位元組。/ How far it is, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct How {
    pub read: u64,
    pub total: Option<u64>,
}

struct Followed {
    user_id: i64,
    tunnel_id: i64,
    how: watch::Receiver<How>,
}

/// 進行中、可以跟著看的下載。/ The downloads under way that can be followed.
#[derive(Default)]
pub struct Follows(Mutex<HashMap<String, Followed>>);

impl Follows {
    /// 開始一個：回 (鑰匙, 記做到哪的東西)；後者沒了 = 下載結束，鑰匙跟著失效。
    /// Begin one: (the key, what keeps count). Once the latter is gone the download is over and the key with it.
    pub fn begin(self: &Arc<Self>, user_id: i64, tunnel_id: i64) -> (String, Meter) {
        let key = crate::util::random_alnum(32);
        let (tell, how) = watch::channel(How::default());
        self.0.locked().insert(key.clone(), Followed { user_id, tunnel_id, how });
        (key.clone(), Meter { tell, key, of: self.clone() })
    }

    pub fn of(&self, key: &str, user_id: i64, tunnel_id: i64) -> Option<watch::Receiver<How>> {
        self.0.locked().get(key).filter(|f| f.user_id == user_id && f.tunnel_id == tunnel_id).map(|f| f.how.clone())
    }
}

/// 記一個下載做到哪。/ Keeps count of one download.
pub struct Meter {
    tell: watch::Sender<How>,
    key: String,
    of: Arc<Follows>,
}

impl Meter {
    pub fn read(&self, more: u64) {
        if more > 0 {
            self.tell.send_modify(|how| how.read = how.read.saturating_add(more));
        }
    }

    pub fn total(&self, bytes: u64) {
        self.tell.send_modify(|how| how.total = Some(bytes));
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.of.0.locked().remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_followed_by_its_own_person_while_it_runs() {
        let follows = Arc::new(Follows::default());
        let (key, meter) = follows.begin(1, 7);
        for (key, user, tunnel, there) in [(key.as_str(), 1, 7, true), (key.as_str(), 2, 7, false), (key.as_str(), 1, 8, false), ("other", 1, 7, false)] {
            assert_eq!(follows.of(key, user, tunnel).is_some(), there, "{key} {user} {tunnel}");
        }
        let mut how = follows.of(&key, 1, 7).unwrap();
        meter.read(3);
        meter.total(10);
        meter.read(4);
        assert_eq!(*how.borrow_and_update(), How { read: 7, total: Some(10) });
        drop(meter);
        assert!(follows.of(&key, 1, 7).is_none(), "over, so the key is as well");
        assert!(how.has_changed().is_err(), "and whoever listens is told");
    }
}
