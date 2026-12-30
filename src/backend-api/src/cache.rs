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

impl<T> Cache<T> {
    pub fn new(lasts: Duration) -> Self {
        Self { lasts, kept: Mutex::new(Kept { changes: 0, read: None }) }
    }

    /// 放著的那一份；沒有、或放太久了就現在讀，讀好了放著。讀的時候改過的話，問的人還是拿到它，可是不放著：下一個自己再讀。
    /// The one that is kept; when there is none, or it was kept for too long, it is read now and kept. When it changed while it was read, whoever asked still gets it, but it
    /// isn't kept: the next one reads for itself.
    pub async fn read<E>(&self, read: impl AsyncFnOnce() -> Result<T, E>) -> Result<Arc<T>, E> {
        let changes = {
            let kept = self.kept.locked();
            if let Some((_, read)) = kept.read.as_ref().filter(|(at, _)| at.elapsed() < self.lasts) {
                return Ok(read.clone());
            }
            kept.changes
        };
        let read = Arc::new(read().await?);
        let mut kept = self.kept.locked();
        if kept.changes == changes {
            kept.read = Some((Instant::now(), read.clone()));
        }
        Ok(read)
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

    #[tokio::test]
    async fn what_was_read_before_a_change_is_not_kept_after_it() {
        let cache = Cache::new(Duration::from_secs(60));
        let read = async |now: &'static str| *cache.read(async || Ok::<_, &str>(now)).await.unwrap();
        assert_eq!((read("one").await, read("two").await), ("one", "one"), "it is kept, not read again");
        cache.clear();
        assert_eq!(cache.read(async || Err("no")).await, Err("no"));
        assert_eq!(read("three").await, "three", "it has changed, and a failure is nothing to keep");
        cache.clear();
        // 讀到一半有人改了。/ Somebody changes it while it is being read.
        let as_it_was = cache.read(async || {
            cache.clear();
            Ok::<_, &str>("as it was")
        });
        assert_eq!(*as_it_was.await.unwrap(), "as it was");
        assert_eq!((read("as it is").await, read("later").await), ("as it is", "as it is"), "that reading began before the change");
    }

    #[tokio::test]
    async fn what_was_kept_for_long_enough_is_read_again() {
        let cache = Cache::new(Duration::ZERO);
        let read = async |now: &'static str| *cache.read(async || Ok::<_, ()>(now)).await.unwrap();
        assert_eq!((read("one").await, read("two").await), ("one", "two"));
    }
}
