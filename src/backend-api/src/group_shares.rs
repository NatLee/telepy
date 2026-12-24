//! 分享給群組（管理員維護的群組或個人群組；角色永遠不算）時，每位成員該有什麼。都是純函式：`access_change` 照它們算出每個人
//! 那一筆「經由群組」的分享列（`tunnels_tunnelsharing.group_share_id`），所以權限檢查、允許帳號、裝置金鑰、通知與失去存取時的收尾都
//! 走同一條路。直接分享給這個人的列優先，群組不碰。
//!
//! 哪些群組分享算數：管理員維護的群組一律算；角色一律不算（保險：指向角色的分享不該存在，讀的時候就跳過）；個人群組的
//! 成員由它的主人決定，所以只在主人還管得到那條通道時算（他是通道擁有者，或經由自己那筆或管理員維護的群組拿到 ADMIN
//! —— 經由別人的個人群組不算，不然兩個人可以互相保住對方）。
//!
//! What each member should hold when a tunnel is shared with a group (admin-kept or personal; a role never counts). Pure
//! functions: `access_change` works out from them the row each person gets through a group
//! (`tunnels_tunnelsharing.group_share_id`), so permission checks, allowed accounts, device keys, notifications and the
//! access-loss clean-up all go one way. A row shared with the person directly wins; groups never touch it.
//!
//! Which group shares count: an admin-kept group's always do; a role's never do (defence in depth: no share should point
//! at a role, and one that does is skipped when reading); a personal group's members are picked by its owner, so its shares
//! count only while that owner still manages the tunnel (owns it, or holds ADMIN through their own share or an admin-kept
//! group's — not through someone's personal group, or two people could keep each other in).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::access_change;
use crate::error::ApiResult;
use crate::permissions::Permission;
use crate::state::AppState;

/// 一筆群組分享與它的成員。/ One group share with its group's members.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: i64,
    pub tunnel_id: i64,
    pub owner_id: i64,
    pub shared_by: i64,
    pub permission: Permission,
    pub expires_at: Option<String>,
    pub accounts: BTreeSet<i64>,
    pub members: Vec<i64>,
}

/// 一位成員在一條通道上該有的分享（他的每個群組合起來）。/ What a member should hold on a tunnel (all their groups merged).
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// 給最高權限的那筆群組分享（同樣高時取最早的）。/ The group share giving the highest permission (earliest on a tie).
    pub group_share_id: i64,
    pub shared_by: i64,
    pub permission: Permission,
    /// 任一筆不到期就不到期，否則取最晚的。/ No end if any has none, else the latest.
    pub expires_at: Option<String>,
    pub accounts: BTreeSet<i64>,
}

/// （通道, 人）→ 該有什麼。/ (tunnel, person) → what they should hold.
pub fn wants(rules: &[Rule]) -> BTreeMap<(i64, i64), Want> {
    let mut out: BTreeMap<(i64, i64), Want> = BTreeMap::new();
    let mut sorted: Vec<&Rule> = rules.iter().collect();
    sorted.sort_by_key(|r| r.id);
    for r in sorted {
        for &u in &r.members {
            // 主人不需要；分享的人也不從自己的群組分享拿到（不然他被收回 ADMIN 後還留著）。
            // The owner needs none; the sharer gets nothing from their own group share (else they'd keep it after losing ADMIN).
            if u == r.owner_id || u == r.shared_by {
                continue;
            }
            match out.get_mut(&(r.tunnel_id, u)) {
                None => {
                    out.insert(
                        (r.tunnel_id, u),
                        Want {
                            group_share_id: r.id,
                            shared_by: r.shared_by,
                            permission: r.permission,
                            expires_at: r.expires_at.clone(),
                            accounts: r.accounts.clone(),
                        },
                    );
                }
                Some(w) => {
                    if r.permission > w.permission {
                        w.permission = r.permission;
                        w.group_share_id = r.id;
                        w.shared_by = r.shared_by;
                    }
                    w.expires_at = match (&w.expires_at, &r.expires_at) {
                        (Some(a), Some(b)) => Some(a.max(b).clone()),
                        _ => None,
                    };
                    w.accounts.extend(r.accounts.iter().copied());
                }
            }
        }
    }
    out
}

/// 一筆個人群組的分享算不算數：主人的帳號還在用，而且他擁有這條通道，或他不靠任何個人群組就有 ADMIN（`held`，見
/// `counting`）。/ Whether a personal group's share counts: its owner's account is active and they own the tunnel, or
/// they hold ADMIN there without any personal group (`held`, see `counting`).
pub fn personal_share_counts(tunnel_owner: i64, group_owner: i64, owner_active: bool, held: Option<Permission>) -> bool {
    owner_active && (group_owner == tunnel_owner || held == Some(Permission::Admin))
}

/// 一筆群組分享，加上它的群組是誰建的（None = 管理員維護的群組）。/ A group share plus who made its group (None = admin-kept).
#[derive(Debug, Clone)]
pub struct Candidate {
    pub rule: Rule,
    pub maker: Option<i64>,
    pub maker_active: bool,
}

/// 不靠個人群組時，一個人在一條通道上有什麼：直接分享那筆（現在的權限），或存取申請暫時提升、還在效期內的群組列。
/// What someone holds on a tunnel without personal groups: their direct row (permission in force), or a group-made row
/// raised by an access request and still in force.
#[derive(Debug, Clone, Default)]
pub struct Held {
    pub direct: HashMap<(i64, i64), Permission>,
    pub raised: HashMap<(i64, i64), Permission>,
}

/// 哪些群組分享算數。管理員維護的群組的都算；個人群組的看主人：直接分享優先，否則取管理員維護的群組給他的（照 `wants` 算）
/// 與暫時提升的較高者。不看資料庫裡現有的群組列 —— 所以主人剛被移出管理員維護的群組時，他的個人群組分享在同一次改動、同一次
/// 預告裡就停，不必等下一輪。
/// Which group shares count. Admin-kept groups' always do; a personal group's depends on its maker: their direct row
/// first, else the higher of what admin-kept groups give them (computed with `wants`) and a raise in force. It never reads
/// the existing group rows, so a maker just taken out of an admin-kept group stops counting in the same change and the same
/// preview, not a round later.
pub fn counting(candidates: &[Candidate], held: &Held) -> Vec<Rule> {
    let org: Vec<Rule> = candidates.iter().filter(|c| c.maker.is_none()).map(|c| c.rule.clone()).collect();
    let from_org = wants(&org);
    candidates
        .iter()
        .filter(|c| match c.maker {
            None => true,
            Some(maker) => {
                let key = (c.rule.tunnel_id, maker);
                let has = held.direct.get(&key).copied().or_else(|| from_org.get(&key).map(|w| w.permission).max(held.raised.get(&key).copied()));
                personal_share_counts(c.rule.owner_id, maker, c.maker_active, has)
            }
        })
        .map(|c| c.rule.clone())
        .collect()
}

/// 成員在別的地方改了：把每個人的那一列對齊。/ Members changed somewhere else: bring everyone's row in line.
pub async fn reconcile(state: &AppState) -> ApiResult<()> {
    access_change::settle_due(state).await.map(|_| ())
}

/// 同上，在背景做。/ The same, in the background.
pub fn kick(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = reconcile(&state).await {
            tracing::warn!(error = ?e, "group share reconcile failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, tunnel: i64, perm: Permission, accounts: &[i64], members: &[i64], expires: Option<&str>) -> Rule {
        Rule {
            id,
            tunnel_id: tunnel,
            owner_id: 1,
            shared_by: 1,
            permission: perm,
            expires_at: expires.map(str::to_string),
            accounts: accounts.iter().copied().collect(),
            members: members.to_vec(),
        }
    }

    #[test]
    fn everyone_in_the_group_but_the_owner_and_whoever_shared_it_gets_something() {
        let people = |r: Rule| wants(&[r]).into_keys().map(|(_, person)| person).collect::<Vec<_>>();
        assert_eq!(people(rule(7, 10, Permission::View, &[3], &[1, 2, 4], None)), [2, 4]);
        assert_eq!(people(Rule { shared_by: 5, ..rule(7, 10, Permission::Admin, &[], &[2, 5], None) }), [2]);
    }

    #[test]
    fn several_groups_merge_to_the_highest_permission_and_every_account() {
        let w = wants(&[rule(7, 10, Permission::View, &[3], &[2], Some("2030-01-01 00:00:00")), rule(8, 10, Permission::Edit, &[4], &[2], Some("2029-01-01 00:00:00"))]);
        let w = &w[&(10, 2)];
        assert_eq!(w.permission, Permission::Edit);
        assert_eq!(w.group_share_id, 8);
        assert_eq!(w.accounts, [3, 4].into_iter().collect());
        assert_eq!(w.expires_at.as_deref(), Some("2030-01-01 00:00:00"));
        let w = wants(&[rule(7, 10, Permission::View, &[], &[2], None), rule(8, 10, Permission::View, &[], &[2], Some("2029-01-01 00:00:00"))]);
        assert_eq!(w[&(10, 2)].expires_at, None, "one share without an end means no end");
        assert_eq!(w[&(10, 2)].group_share_id, 7, "the earliest on a tie");
    }

    #[test]
    fn a_personal_groups_share_counts_only_while_its_owner_manages_the_tunnel() {
        // 主人自己的通道。/ The owner's own tunnel.
        assert!(personal_share_counts(1, 1, true, None));
        assert!(personal_share_counts(1, 2, true, Some(Permission::Admin)));
        assert!(!personal_share_counts(1, 2, true, Some(Permission::Edit)));
        assert!(!personal_share_counts(1, 2, true, None));
        // 停用的帳號什麼都不算，連自己的通道。/ A disabled owner counts for nothing, own tunnel included.
        assert!(!personal_share_counts(1, 1, false, None));
    }

    fn cand(r: Rule, maker: Option<i64>) -> Candidate {
        Candidate { rule: r, maker, maker_active: true }
    }

    #[test]
    fn a_makers_admin_comes_from_their_own_row_or_admin_kept_groups_never_personal_ones() {
        // 通道 10（主人 1）：管理員維護的群組 7 給 2 ADMIN；2 的個人群組 8 = 5；3 的個人群組 9 = 6，3 只經由 2 的個人群組有 ADMIN。
        // Tunnel 10 (owner 1): org group 7 gives 2 ADMIN; 2's personal group 8 = 5; 3's personal group 9 = 6, and 3 holds
        // ADMIN only through 2's personal group.
        let org = cand(rule(7, 10, Permission::Admin, &[], &[2], None), None);
        let mut p2 = rule(8, 10, Permission::Admin, &[], &[3, 5], None);
        p2.shared_by = 2;
        let mut p3 = rule(9, 10, Permission::Admin, &[], &[6], None);
        p3.shared_by = 3;
        let all = vec![org, cand(p2, Some(2)), cand(p3, Some(3))];
        let ids = |rs: Vec<Rule>| rs.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(counting(&all, &Held::default())), vec![7, 8], "3's group doesn't count: ADMIN through a personal group");
        // 2 被移出管理員維護的群組：他的個人群組在同一次就不算。/ 2 leaves the org group: their personal group stops at once.
        let mut after = all.clone();
        after[0].rule.members.clear();
        assert_eq!(ids(counting(&after, &Held::default())), vec![7]);
        // 但 2 有直接的 ADMIN（或還在效期內的暫時提升）就照樣算。/ A direct ADMIN, or a raise in force, keeps it.
        let direct = Held { direct: [((10, 2), Permission::Admin)].into_iter().collect(), ..Held::default() };
        assert_eq!(ids(counting(&after, &direct)), vec![7, 8]);
        let raised = Held { raised: [((10, 2), Permission::Admin)].into_iter().collect(), ..Held::default() };
        assert_eq!(ids(counting(&after, &raised)), vec![7, 8]);
        // 直接分享優先：直接那筆只有 VIEW，管理員維護的群組給 ADMIN 也不算（群組不碰直接分享）。/ A direct VIEW wins over the org group.
        let view = Held { direct: [((10, 2), Permission::View)].into_iter().collect(), ..Held::default() };
        assert_eq!(ids(counting(&all, &view)), vec![7]);
    }
}
