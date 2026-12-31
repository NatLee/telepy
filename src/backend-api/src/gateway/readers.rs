//! 一條通道的日誌，一個人讀得到哪幾行，跟網頁給他看的一樣：某個人做了什麼、或對他的東西做了什麼，只有他本人和管理那條通道的人；裝置自己的事，看得到通道的人都讀得到，
//! 說到它的位址或狀況的，要看得到那些才行；區網的，還要有「區網探索」。哪一種是哪一樣，寫在 [`kinds`]。
//! 讀日誌給人看的地方都用它，條件寫進 SQL、在 `LIMIT` 之前：一頁就是讀得到的那麼多行。
//! Which lines of a tunnel's log somebody may read, the same as what the pages show them: what a person did, or what was done to what is theirs, is for that person and
//! for who manages the tunnel; what the device does by itself is for everybody who sees the tunnel, but about its address or the state it is in only for who may see
//! those; and about its LAN only with LAN discovery on top. Which kind is which is in [`kinds`]. Every place that shows people the log goes by this, as a condition in
//! the SQL and before its `LIMIT`: a page is as many lines as they may read.

use super::kinds;
use crate::db::users::User;
use crate::permissions::{can_see_endpoint, Effective, Permission};

/// 一個人，和他看得到的通道。/ A person, and the tunnels they see.
pub struct Reader {
    user_id: i64,
    is_superuser: bool,
    /// 有「區網探索」。/ Has LAN discovery.
    lan: bool,
    seen: Vec<i64>,
    /// 其中他管理的。/ Those of them this person manages.
    managed: Vec<i64>,
    /// 其中他看得到裝置位址的。/ Those of them whose device's address this person may see.
    endpoints: Vec<i64>,
}

impl Reader {
    /// `lan`：這個人有沒有「區網探索」。看得到哪些通道再一條一條加（[`Self::sees`]）。/ `lan`: whether they have LAN discovery. The tunnels they see are added one by one ([`Self::sees`]).
    pub fn new(user: &User, lan: bool) -> Reader {
        Reader { user_id: user.id, is_superuser: user.is_superuser, lan, seen: Vec::new(), managed: Vec::new(), endpoints: Vec::new() }
    }

    /// 他看得到的一條通道，和他在上面有什麼：權限、有沒有能用的登入帳號。/ A tunnel they see, and what they have there: the permission, and whether there is a login account they may use.
    pub fn sees(&mut self, tunnel_id: i64, eff: Effective, has_account: bool) {
        self.seen.push(tunnel_id);
        if self.is_superuser || eff.satisfies(Permission::Admin) {
            self.managed.push(tunnel_id);
        }
        if can_see_endpoint(Some(eff), has_account, self.is_superuser) {
            self.endpoints.push(tunnel_id);
        }
    }

    pub fn sees_any(&self) -> bool {
        !self.seen.is_empty()
    }

    pub fn sees_this(&self, tunnel_id: i64) -> bool {
        self.seen.contains(&tunnel_id)
    }

    /// 讀得到的那幾行，寫成 SQL 的條件，`e` 是 `telepy_gateway_event`。進去的只有整數和寫死的種類。
    /// The lines they may read, as an SQL condition where `e` is `telepy_gateway_event`. Only integers and the fixed kinds go into it.
    pub fn may_read(&self) -> String {
        let (seen, managed, endpoints) = (ids(&self.seen), ids(&self.managed), ids(&self.endpoints));
        let (device, details) = (kinds::sql(kinds::DEVICE), kinds::sql(kinds::DEVICE_DETAILS));
        let lan = if self.lan { String::new() } else { format!(" AND e.event NOT IN ({})", kinds::sql(kinds::LAN)) };
        format!(
            "e.tunnel_id IN ({seen}){lan} AND (e.tunnel_id IN ({managed}) OR e.about_user_id = {} OR (e.about_user_id IS NULL AND (\
             (e.event IN ({device}) AND (e.peer IS NULL OR e.tunnel_id IN ({endpoints}))) OR (e.event IN ({details}) AND e.tunnel_id IN ({endpoints})))))",
            self.user_id
        )
    }
}

/// 這幾個編號，寫成 SQL 的 `IN (…)` 裡面那樣（空的也可以）。/ These ids, as written inside an SQL `IN (…)` (none is fine too).
fn ids(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")
}
