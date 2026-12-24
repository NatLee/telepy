//! 改存取的許可：一個寫入交易，只有這個模組開得出來。`db::access_world::write` 要拿著它才寫，所以想改「誰能用哪條通道」的
//! 程式只能經過 `access_change`，不會漏掉檢查和紀錄。
//! Permission to change access: a write transaction only this module can open. `db::access_world::write` asks for one, so
//! code that wants to change who may use a tunnel has to come through `access_change`, with its checks and its log.

use sqlx::{Sqlite, SqliteConnection, Transaction};

use crate::db::Db;

/// 還沒提交就丟掉的話，什麼都沒改。寫入只有一條連線：拿著它的時候不能再用 `db.write`，會永遠等下去。
/// Dropped without a commit, nothing has changed. There is one connection for writing: `db.write` must not be used while
/// this is held, or both wait for ever.
pub struct AccessTx(Transaction<'static, Sqlite>);

impl AccessTx {
    pub(super) async fn begin(db: &Db) -> sqlx::Result<AccessTx> {
        Ok(AccessTx(db.write.begin().await?))
    }

    pub(super) async fn commit(self) -> sqlx::Result<()> {
        self.0.commit().await
    }

    pub fn conn(&mut self) -> &mut SqliteConnection {
        &mut self.0
    }

    /// 給寫入那一面的測試用。/ For the tests of the writing side.
    #[cfg(test)]
    pub(crate) async fn for_tests(db: &Db) -> AccessTx {
        Self::begin(db).await.unwrap()
    }

    #[cfg(test)]
    pub(crate) async fn done(self) {
        self.commit().await.unwrap();
    }
}
