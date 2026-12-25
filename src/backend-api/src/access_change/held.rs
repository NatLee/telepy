//! 某一刻有什麼：回答裡提到它的地方都是同一種寫法。/ What is held at one moment, written the same way wherever an answer mentions it.

use serde::Serialize;

use super::words::giver;
use super::world::{Row, Tunnel, World};
use crate::permissions::Permission;
use crate::util::db_to_iso_utc_z;

/// 一個人在一條通道上有的，或一筆群組分享給裡面每個人的。
/// What one person holds on a tunnel, or what a group share gives everyone in the group.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Held {
    pub permission_type: &'static str,
    /// 每一個登入帳號（「管理」）；這時候 `accounts` 是空的。/ Every login account (ADMIN); `accounts` is empty then.
    pub every_account: bool,
    pub accounts: Vec<String>,
    /// 到什麼時候（UTC）。/ When it ends (UTC).
    pub expires_at: Option<String>,
    /// 經由哪個群組；自己的就沒有。/ The group it comes through; none for a share of one's own.
    pub group: Option<String>,
    pub group_id: Option<i64>,
    pub personal: bool,
    /// 個人群組是誰建的。/ Who made the personal group.
    pub owner: Option<String>,
}

impl Held {
    /// 這個人現在有的；什麼都沒有就是 None。/ What this person holds now; None = nothing.
    pub fn by(w: &World, tunnel: i64, person: i64) -> Option<Held> {
        let row = w.rows.get(&(tunnel, person))?;
        let own = Held::of(row, w.tunnels.get(&tunnel)?);
        let Some((id, group)) = giver(w, Some(row)) else { return Some(own) };
        Some(Held { group: Some(group.label.clone()), group_id: Some(id), personal: group.maker.is_some(), owner: group.maker.map(|by| w.name(by)), ..own })
    }

    /// 一筆群組分享現在給的。/ What a group share gives now.
    pub fn promised(w: &World, share: i64) -> Option<Held> {
        let share = w.shares.get(&share)?;
        Some(Held::of(&share.row(), w.tunnels.get(&share.tunnel)?))
    }

    fn of(row: &Row, tunnel: &Tunnel) -> Held {
        let level = row.level_now();
        let every_account = level == Permission::Admin;
        let named = row.accounts.keys().filter(|_| !every_account).filter_map(|a| Some(tunnel.accounts.get(a)?.name.clone()));
        let expires_at = row.expires_at.as_deref().map(db_to_iso_utc_z);
        Held { permission_type: level.as_str(), every_account, accounts: named.collect(), expires_at, group: None, group_id: None, personal: false, owner: None }
    }
}
