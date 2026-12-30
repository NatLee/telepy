//! 讀過的先放著，過一陣子或改過之後再讀。讀到一半有人改了，讀到的就不放進來：不然改完之後，還會照改之前的樣子用上一陣子。
//! What was read is kept, and read again after a while or once it has changed. What was being read while somebody changed it is not kept, or it would be used as it was
//! before for a while after the change.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::util::Locked;

struct Kept<T> {
    /// 改過幾次。/ How many times it has changed.
    changes: u64,
    read: Option<(Instant, Arc<T>)>,
}

pub struct Cache<T> {
    /// 放多久：有些改變不會來說（別的程序寫的、帳號被停用）。/ How long it is kept, for there are changes nobody tells of (written by another process, an account disabled).
    lasts: Duration,
    kept: Mutex<Kept<T>>,
}

/// 開始讀的時候已經改過幾次；放進來時要拿著它（[`Cache::keep`]）。/ How many changes there had been when the reading began; needed to keep what was read ([`Cache::keep`]).
pub struct Reading(u64);

impl<T> Cache<T> {
    pub fn new(lasts: Duration) -> Self {
        Self { lasts, kept: Mutex::new(Kept { changes: 0, read: None }) }
    }

    /// 放著的那一份；沒有、或放太久了就是 None。/ The one that is kept; None when there is none, or it has been kept for too long.
    pub fn get(&self) -> Option<Arc<T>> {
        let kept = self.kept.locked();
        kept.read.as_ref().filter(|(at, _)| at.elapsed() < self.lasts).map(|(_, read)| read.clone())
    }

    /// 要開始讀了。/ The reading begins.
    pub fn begin(&self) -> Reading {
        Reading(self.kept.locked().changes)
    }

    /// 讀好了放著；讀的時候改過就不放，下一個自己再讀。/ Keeps what was read, unless it changed meanwhile: then the next one reads for itself.
    pub fn keep(&self, reading: Reading, read: &Arc<T>) {
        let mut kept = self.kept.locked();
        if kept.changes == reading.0 {
            kept.read = Some((Instant::now(), read.clone()));
        }
    }

    /// 改過了。/ It has changed.
    pub fn clear(&self) {
        let mut kept = self.kept.locked();
        *kept = Kept { changes: kept.changes.wrapping_add(1), read: None };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_read_before_a_change_is_not_kept_after_it() {
        let cache = Cache::new(Duration::from_secs(60));
        let (was, is) = (Arc::new("as it was"), Arc::new("as it is"));
        assert_eq!(cache.get(), None);
        let (one, other) = (cache.begin(), cache.begin());
        cache.keep(one, &was);
        assert_eq!(cache.get(), Some(was.clone()));
        cache.clear();
        assert_eq!(cache.get(), None, "it has changed");
        cache.keep(other, &was);
        assert_eq!(cache.get(), None, "this reading began before the change");
        cache.keep(cache.begin(), &is);
        assert_eq!(cache.get(), Some(is));
    }

    #[test]
    fn what_was_kept_for_long_enough_is_read_again() {
        let cache = Cache::new(Duration::ZERO);
        cache.keep(cache.begin(), &Arc::new("as it was"));
        assert_eq!(cache.get(), None);
    }
}
