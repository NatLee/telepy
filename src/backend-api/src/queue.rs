//! 數著有幾個在等。輪到的人感覺不到它；要的是別人看得出「那一個已經在排了」：測試等到數字對了才放手，睡一下只是猜。
//! Counts how many are waiting. Whoever is in line notices nothing of it; it is there for somebody else to see that "that one is waiting by now": a test lets go once the
//! number is right, where a sleep would only guess.

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Default)]
pub struct Queue(AtomicUsize);

impl Queue {
    /// 等 `turn`，等到為止算一個；等到一半不等了（請求的人走了）也不再算。/ Waits for `turn` and counts as one until it has come, or until nobody waits for it any more (whoever asked has left).
    pub async fn wait_for<T>(&self, turn: impl Future<Output = T>) -> T {
        struct Waiting<'a>(&'a AtomicUsize);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.0.fetch_add(1, Ordering::SeqCst);
        let _waiting = Waiting(&self.0);
        turn.await
    }

    pub fn waiting(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn whoever_waits_is_counted_until_their_turn_or_until_they_leave() {
        let (queue, one) = (Queue::default(), tokio::sync::Mutex::new(()));
        let first = queue.wait_for(one.lock()).await;
        assert_eq!(queue.waiting(), 0, "it has its turn");
        let (mut second, mut third) = (Box::pin(queue.wait_for(one.lock())), Box::pin(queue.wait_for(one.lock())));
        tokio::select! {
            biased;
            _ = &mut second => panic!("the first one still has it"),
            _ = &mut third => panic!("the first one still has it"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(queue.waiting(), 2);
        drop(third);
        assert_eq!(queue.waiting(), 1, "the third has left");
        drop(first);
        let _second = second.await;
        assert_eq!(queue.waiting(), 0);
    }
}
