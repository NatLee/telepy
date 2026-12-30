//! 改存取的許可：只有這個模組發得出來。`db::access_world::write` 要拿著它才寫，所以想改「誰能用哪條通道」的程式只能經過 `access_change`，
//! 不會漏掉檢查和紀錄。
//! Permission to change access, which only this module can give. `db::access_world::write` asks for it, so code that wants to change who may use
//! a tunnel has to come through `access_change`, with its checks and its log.

use sqlx::SqliteConnection;

/// 裡面是那個改動的寫入交易（`gateway::event_log::LoggedChange`）。/ In it is that change's write transaction (`gateway::event_log::LoggedChange`).
pub struct AccessTx<'a>(&'a mut SqliteConnection);

impl<'a> AccessTx<'a> {
    pub(super) fn of(conn: &'a mut SqliteConnection) -> AccessTx<'a> {
        AccessTx(conn)
    }

    pub fn conn(&mut self) -> &mut SqliteConnection {
        self.0
    }

    /// 給寫入那一面的測試用。/ For the tests of the writing side.
    #[cfg(test)]
    pub(crate) fn for_tests(conn: &'a mut SqliteConnection) -> AccessTx<'a> {
        Self::of(conn)
    }
}
