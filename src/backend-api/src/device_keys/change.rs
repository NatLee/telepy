//! 改裝置的金鑰清單。一個請求一次 [`KeyChange`]，也就是一個寫入交易：開始時拿到寫入的鎖、讀一次清單，提交時再讀一次，差在哪裡就在那條
//! 通道的日誌寫一行（[`super::told`]）。寫那些表的函式都要一個 [`KeyTx`]，只有這裡開得出來，所以沒有哪條路能改了清單卻不說。那幾行也在這個
//! 交易裡：先改的先說，伺服器停在哪裡都不會改了卻沒說。
//!
//! 先開再檢查：輪到它寫了才問這個人能不能改、群組還在不在，答案到提交為止都不會變。這段時間 `db.read` 讀到的是已經提交的；要看自己剛
//! 寫的用 [`KeyTx::conn`]。拿著它的時候不能用 `db.write`，也不能用 `Gateway::event`：都會等自己。這個請求自己的那一行交給 [`KeyChange::tell`]。
//!
//! Changing the devices' key lists. One [`KeyChange`] for one request, which is one write transaction: it takes the write lock and reads
//! the lists when it begins, reads them again to commit, and what differs becomes a line in that tunnel's log
//! ([`super::told`]). Every function that writes those tables asks for a [`KeyTx`], and only this file can open one, so there is no
//! way to change a list without telling. Those lines are in the same transaction: who changed first is told first, and wherever the
//! server stops, nothing is changed without a word.
//!
//! Opened first, checked after: whether this person may and whether the group is still there is asked once it is this change's turn
//! to write, and the answer holds until it commits. Meanwhile `db.read` reads what is committed; what this change wrote is read
//! through [`KeyTx::conn`]. Neither `db.write` nor `Gateway::event` may be used while it is held: both would wait for it. A line of
//! this request's own goes to [`KeyChange::tell`].

use std::collections::HashMap;

use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::told;
use crate::access_change::Actor;
pub use crate::db::device_keys::Of;
use crate::db::device_keys::{effective_entries, Entry};
use crate::db::{tunnels::Tunnel, Db};
use crate::gateway::event_log::Within;
use crate::state::AppState;

/// 還沒提交就丟掉的話，什麼都沒改。/ Dropped without a commit, nothing has changed.
pub struct KeyTx(Transaction<'static, Sqlite>);

impl KeyTx {
    pub fn conn(&mut self) -> &mut SqliteConnection {
        &mut self.0
    }
}

pub struct KeyChange {
    tx: KeyTx,
    of: Of,
    was: Vec<Entry>,
    own: Option<(&'static str, String)>,
}

const KIND: &str = "device_keys";

impl KeyChange {
    /// `of`：這個請求可能改到誰在哪裡的金鑰。/ `of`: whose keys, and where, this request may change.
    pub async fn begin(db: &Db, of: Of) -> sqlx::Result<KeyChange> {
        let mut tx = KeyTx(db.begin_write().await?);
        let was = effective_entries(tx.conn(), of).await?;
        Ok(KeyChange { tx, of, was, own: None })
    }

    pub fn tx(&mut self) -> &mut KeyTx {
        &mut self.tx
    }

    /// 這個請求自己的那一行（一把金鑰加了、改了、刪了）：和清單的那幾行一起寫，排在前面。
    /// This request's own line (a key was added, changed, removed): written together with those about the lists, and before them.
    pub fn tell(&mut self, kind: &'static str, line: String) {
        self.own = Some((kind, line));
    }

    pub async fn commit(mut self, state: &AppState, by: &Actor) -> sqlx::Result<()> {
        let conn = self.tx.conn();
        let is = effective_entries(&mut *conn, self.of).await?;
        let moves = told::moves(&self.was, &is);
        let logins = named(&mut *conn, "SELECT id, username FROM authorized_keys_reverseserverusernames", told::logins(&moves)).await?;
        let lists = told::lines(&moves, by, &logins);
        let tunnels = named(&mut *conn, "SELECT id, host_friendly_name FROM authorized_keys_reverseserverauthorizedkeys", lists.keys().copied()).await?;
        let mut lines: Vec<(&str, Option<i64>, String)> = self.own.into_iter().map(|(kind, line)| (kind, None, line)).collect();
        for (id, what) in &lists {
            if let Some(tunnel) = tunnels.get(id) {
                lines.extend(what.iter().map(|what| (KIND, Some(*id), line(by, tunnel, what))));
            }
        }
        let log = state.gateway.event_log();
        let mut written = Vec::with_capacity(lines.len());
        for (kind, tunnel_id, line) in lines {
            written.push(log.within(&mut *conn, kind, tunnel_id, &line).await?);
        }
        self.tx.0.commit().await?;
        log.committed(written).await;
        Ok(())
    }
}

/// 新的通道一建好，清單上就有主人的金鑰。寫在建它的那個交易裡（`conn`，[`crate::db::tunnels::create_and`]）；提交之後把回傳的交給
/// `EventLog::committed`。
/// A new tunnel has its owner's keys on its list from the start. Written in the transaction that makes it (`conn`,
/// [`crate::db::tunnels::create_and`]); after the commit, what this returns goes to `EventLog::committed`.
pub async fn came_with(state: &AppState, by: &Actor, conn: &mut SqliteConnection, tunnel: &Tunnel) -> sqlx::Result<Vec<Within>> {
    let list = effective_entries(&mut *conn, Of::Device(tunnel.id)).await?;
    let mut written = Vec::new();
    for what in told::lines(&told::moves(&[], &list), by, &HashMap::new()).values().flatten() {
        written.push(state.gateway.event_log().within(&mut *conn, KIND, Some(tunnel.id), &line(by, &tunnel.host_friendly_name, what)).await?);
    }
    Ok(written)
}

fn line(by: &Actor, tunnel: &str, what: &str) -> String {
    format!("{by} changed the key list of {tunnel}: {what}")
}

/// 這些編號各叫什麼；已經沒有的不在裡面。/ What these ids are called; one that is gone isn't there.
async fn named(conn: &mut SqliteConnection, select: &str, ids: impl IntoIterator<Item = i64>) -> sqlx::Result<HashMap<i64, String>> {
    let ids: Vec<i64> = ids.into_iter().collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("{select} WHERE id IN (SELECT value FROM json_each(?))")).bind(serde_json::json!(ids).to_string()).fetch_all(conn).await?;
    Ok(rows.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::db::sql_writes::every_write;

    /// 每一句會讓清單變的 SQL 都在拿著 [`super::KeyTx`] 的函式裡，剩下的正好是下面這些例外。多一個 = 有一條路改了清單而沒有人說；少一個 =
    /// 那個例外不需要了。
    /// Every SQL that can change a list is in a function that takes a [`super::KeyTx`], and what is left is exactly the exceptions
    /// below. One more = some path changes a list and nobody tells; one less = that exception is not needed any more.
    #[test]
    fn a_list_changes_only_in_a_key_change() {
        let exceptions = [
            // 分享結束或收小，那一行說了為什麼。/ A share that ends or gets smaller: its own line says why.
            ("db/access_world.rs", "forget"),
            ("db/access_world.rs", "drop_accounts"),
            // 整條通道一起刪掉。/ The whole tunnel goes.
            ("db/tunnels.rs", "delete_and"),
            // 通道已經不在了，收拾剩下的。/ The tunnel is gone already; this clears what is left.
            ("db/device_keys.rs", "delete_tunnel"),
            // 新的通道：`came_with` 說。/ A new tunnel: `came_with` tells.
            ("db/device_keys.rs", "add_keys_of"),
            // 被拒絕的註冊從來沒有登入過，沒有哪台裝置的清單上有它的金鑰。/ A declined sign-up never signed in: no device's list has a key of it.
            ("db/registrations.rs", "purge_declined"),
            // 上次用它的時間，跟清單無關。/ When it was last used, which is nothing about a list.
            ("db/keys.rs", "touch_last_used"),
        ];
        let left: BTreeSet<(String, String)> = every_write()
            .into_iter()
            .filter(|w| match w.table.as_str() {
                "telepy_device_key" | "telepy_key_group_membership" | "telepy_key_group_grant" | "telepy_tunnel_group_member" => true,
                // 群組不見了，經由它的路也不見了；剛建好的還沒有路。/ A group that goes takes its ways along; one just made has none yet.
                "telepy_key_group" | "telepy_tunnel_group" => w.deletes,
                // 剛加的金鑰還不在任何清單上。/ A key just added is on no list yet.
                "authorized_keys_userauthorizedkeys" => !w.inserts,
                other => other.starts_with('{'),
            })
            .filter(|w| !w.head.contains("KeyTx"))
            .map(|w| (w.file, w.function))
            // `{table}` 是要重新加密的那幾張。/ `{table}` stands for those that are encrypted again.
            .filter(|(file, _)| file != "secret_key.rs")
            .collect();
        assert_eq!(left, exceptions.map(|(file, name)| (file.to_string(), name.to_string())).into());
    }
}
