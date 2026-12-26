//! 一條通道的分享現在是什麼樣子，縮成一個識別碼。名單（`shared-users`）、先問的回答（`dry_run`）和 `share_changed` 都帶著它：兩邊一樣，說的
//! 就是同一份狀況，名單上看到的和伺服器說會怎樣的才能合在一句話裡講。名單上看得到的都算進去；現在幾點、那一筆在資料庫的第幾列不算，
//! 不然什麼都沒變也會不一樣。
//!
//! How the sharing of a tunnel stands, as one mark. The list (`shared-users`), the answer to asking first (`dry_run`) and `share_changed` all
//! carry it: the same one on both sides means they speak of the same state, so what the list shows and what the server says would happen can go
//! into one sentence. Everything a list shows is in it. The time and which row of the database it is are not, or it would differ while nothing did.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::world::World;
use crate::db;
use crate::error::ApiResult;
use crate::state::AppState;

/// 大家在這條通道建的、還有效的通道 token：編號 → 名字、誰建的。/ The live tunnel tokens people made on this tunnel: id → its name and who made it.
type Tokens = BTreeMap<i64, (String, i64)>;

/// 這幾條通道各自的識別碼；讀不到的通道沒有。`w` 要是到期的都收掉之後的。
/// The mark of each of these tunnels; one that isn't in `w` has none. `w` has to be settled (nothing left in it that has ended).
pub async fn marks(state: &AppState, w: &World, tunnels: impl IntoIterator<Item = i64>) -> ApiResult<BTreeMap<i64, String>> {
    let mut found = BTreeMap::new();
    for tunnel in tunnels {
        let made = db::api_tokens::live_machine_with_creator(&state.db, Some(tunnel)).await?;
        let tokens = made.into_iter().filter_map(|k| Some((k.id, (k.name, k.created_by?)))).collect();
        found.extend(mark(w, tunnel, &tokens).map(|mark| (tunnel, mark)));
    }
    Ok(found)
}

fn mark(w: &World, tunnel: i64, tokens: &Tokens) -> Option<String> {
    let t = w.tunnels.get(&tunnel)?;
    let rows: Vec<(i64, &super::Row)> = w.rows.iter().filter(|((on, _), _)| *on == tunnel).map(|((_, person), row)| (*person, row)).collect();
    let shares: Vec<(&i64, &super::Share)> = w.shares.iter().filter(|(_, s)| s.tunnel == tunnel).collect();
    let groups: BTreeMap<i64, &super::Group> = shares.iter().filter_map(|(_, s)| Some((s.group, w.groups.get(&s.group)?))).collect();
    // 擁有者自己建的不在名單上。/ The owner's own are on no list.
    let tokens: Vec<(&i64, &(String, i64))> = tokens.iter().filter(|(_, (_, by))| *by != t.owner).collect();

    let mut people = BTreeSet::from([t.owner]);
    people.extend(rows.iter().flat_map(|(person, row)| [*person, row.shared_by]));
    people.extend(shares.iter().map(|(_, s)| s.shared_by));
    people.extend(groups.values().flat_map(|g| g.members.iter().copied().chain(g.maker)));
    people.extend(tokens.iter().map(|(_, (_, by))| *by));
    let person = |id: &i64| w.people.get(id).map(|p| json!([id, p.name, p.active]));

    let row = |(person, r): &(i64, &super::Row)| {
        let raise = r.raise.as_ref().map(|raise| json!([raise.level.as_str(), raise.until]));
        json!([person, r.shared_by, r.group_share, r.level.as_str(), raise, r.accounts, r.expires_at])
    };
    let share = |(id, s): &(&i64, &super::Share)| json!([id, s.group, s.shared_by, s.level.as_str(), s.accounts, s.expires_at]);
    let group = |(id, g): (&i64, &&super::Group)| json!([id, g.label, g.maker, g.members]);
    let accounts: Vec<Value> = t.accounts.iter().map(|(id, a)| json!([id, a.name])).collect();
    let all = json!([
        [tunnel, t.name, t.owner, t.step_up, accounts],
        rows.iter().map(row).collect::<Vec<_>>(),
        shares.iter().map(share).collect::<Vec<_>>(),
        groups.iter().map(group).collect::<Vec<_>>(),
        people.iter().filter_map(person).collect::<Vec<_>>(),
        tokens,
    ]);
    Some(short(&all))
}

/// 內容 → 識別碼。/ Contents → a mark.
pub(super) fn short(of: &Value) -> String {
    crate::carriers::sha256_hex(of.to_string().as_bytes()).chars().take(16).collect()
}

#[cfg(test)]
mod tests {
    use super::super::rules::tests::busy;
    use super::super::samples::*;
    use super::super::world::{Account, Person, Raise, Row, Tunnel, World};
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    /// `busy`，bob 另外暫時有 root、暫時升到「可編輯」。/ `busy`, with bob holding root and EDIT for a while as well.
    fn start() -> (World, Tokens) {
        let bob = raised(and_for_a_while(until(own(View, &[PI]), NEXT_WEEK), SU, EVENING), Edit, EVENING);
        (busy().with_row(BOB, bob), Tokens::from([(1, ("lamp".into(), CAROL))]))
    }

    #[test]
    fn whatever_a_list_shows_is_in_the_mark_and_nothing_else_is() {
        type Edits = fn(&mut World, &mut Tokens);
        fn nas(w: &mut World) -> &mut Tunnel {
            w.tunnels.get_mut(&NAS).unwrap()
        }
        fn row(w: &mut World, person: i64) -> &mut Row {
            w.rows.get_mut(&(NAS, person)).unwrap()
        }
        let another: &[(&str, Edits)] = &[
            ("the tunnel's name", |w, _| nas(w).name = "attic".into()),
            ("the owner", |w, _| nas(w).owner = ALICE),
            ("it asks for a confirmation or not", |w, _| nas(w).step_up = false),
            ("an account's name", |w, _| nas(w).accounts.get_mut(&PI).unwrap().name = "ubuntu".into()),
            ("one more account", |w, _| drop(nas(w).accounts.insert(24, Account { name: "backup".into(), owner: ROOT }))),
            ("somebody gets in", |w, _| drop(w.rows.insert((NAS, FRANK), own(View, &[])))),
            ("somebody is out", |w, _| drop(w.rows.remove(&(NAS, GRACE)))),
            ("a level", |w, _| row(w, GRACE).level = Edit),
            ("the level of a raise", |w, _| row(w, BOB).raise = Some(Raise { level: Admin, until: EVENING.into() })),
            ("the end of a raise", |w, _| row(w, BOB).raise = Some(Raise { level: Edit, until: NOON.into() })),
            ("a raise is over", |w, _| row(w, BOB).raise = None),
            ("which accounts", |w, _| drop(row(w, BOB).accounts.remove(&PI))),
            ("the end of an account", |w, _| drop(row(w, BOB).accounts.insert(SU, Some(NOON.into())))),
            ("the end of a share", |w, _| row(w, BOB).expires_at = None),
            ("who shared it", |w, _| row(w, BOB).shared_by = CAROL),
            ("through a group, or a share of their own", |w, _| row(w, DAVE).group_share = None),
            ("what a group gets", |w, _| w.shares.get_mut(&OPS_SHARE).unwrap().level = Edit),
            ("the accounts a group gets", |w, _| assert!(w.shares.get_mut(&OPS_SHARE).unwrap().accounts.insert(SU))),
            ("the end of what a group gets", |w, _| w.shares.get_mut(&OPS_SHARE).unwrap().expires_at = Some(NOON.into())),
            ("who shared it with a group", |w, _| w.shares.get_mut(&OPS_SHARE).unwrap().shared_by = ALICE),
            ("no longer shared with a paused group", |w, _| drop(w.shares.remove(&DAY_SHARE))),
            ("a group's name", |w, _| w.groups.get_mut(&OPS).unwrap().label = "crew".into()),
            ("whose group it is", |w, _| w.groups.get_mut(&OPS).unwrap().maker = Some(ALICE)),
            ("who is in a paused group", |w, _| assert!(w.groups.get_mut(&DAY).unwrap().members.insert(GRACE))),
            ("the name of somebody on it", |w, _| w.people.get_mut(&BOB).unwrap().name = "robert".into()),
            ("the name of the owner", |w, _| w.people.get_mut(&ROOT).unwrap().name = "toor".into()),
            ("the name of somebody in a paused group", |w, _| w.people.get_mut(&FRANK).unwrap().name = "francis".into()),
            ("the account of a group's maker is on again", |w, _| w.people.get_mut(&HEIDI).unwrap().active = true),
            ("one more tunnel token", |_, k| drop(k.insert(2, ("oven".into(), CAROL)))),
            ("a tunnel token's name", |_, k| drop(k.insert(1, ("lamp 2".into(), CAROL)))),
            ("who answers for a tunnel token", |_, k| drop(k.insert(1, ("lamp".into(), ALICE)))),
            ("a tunnel token is gone", |_, k| k.clear()),
        ];
        let the_same: &[(&str, Edits)] = &[
            ("the time", |w, _| w.now = NOON.into()),
            ("which row of the database it is", |w, _| row(w, BOB).id = Some(777)),
            ("another tunnel", |w, _| {
                let web = Tunnel { name: "web-01".into(), ..nas(w).clone() };
                w.tunnels.insert(11, web);
                w.rows.insert((11, FRANK), own(View, &[]));
            }),
            ("a group it isn't shared with", |w, _| assert!(w.groups.get_mut(&LEADS).unwrap().members.insert(GRACE))),
            ("somebody who isn't on it", |w, _| drop(w.people.insert(99, Person { name: "zoe".into(), active: true }))),
            ("a tunnel token of the owner's", |_, k| drop(k.insert(3, ("mine".into(), ROOT)))),
        ];
        let after = |edit: Edits| {
            let (mut w, mut tokens) = start();
            edit(&mut w, &mut tokens);
            mark(&w, NAS, &tokens).unwrap()
        };
        let as_it_was = after(|_, _| {});
        assert_eq!(as_it_was.len(), 16);
        for (what, edit) in another {
            assert_ne!(after(*edit), as_it_was, "{what}: another mark");
        }
        for (what, edit) in the_same {
            assert_eq!(after(*edit), as_it_was, "{what}: the same mark");
        }
        assert_eq!(mark(&start().0, 11, &Tokens::new()), None, "a tunnel that isn't there");
    }
}
