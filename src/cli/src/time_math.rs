//! 時間加減一段長度，不會 panic。/ A time plus or minus a length, without the panic.

use std::time::{Duration, Instant};

/// `Instant` 的 `+` / `-` 在結果超出範圍時會 panic。這裡往後超出時停在約一百年後，往前超出時留在原地。
/// `+` / `-` on an `Instant` panic when the result is out of range. Here a sum that is out of range stops about a
/// hundred years ahead, and a difference that is out of range stays where it is.
pub trait TimeMath<D>: Sized {
    fn plus(self, length: D) -> Self;
    fn minus(self, length: D) -> Self;
}

const FAR_AHEAD: Duration = Duration::from_secs(100 * 365 * 86_400);

impl TimeMath<Duration> for Instant {
    fn plus(self, length: Duration) -> Self {
        self.checked_add(length).or_else(|| self.checked_add(FAR_AHEAD)).unwrap_or(self)
    }
    fn minus(self, length: Duration) -> Self {
        self.checked_sub(length).unwrap_or(self)
    }
}
