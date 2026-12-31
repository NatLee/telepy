//! 相關的通道上「誰能用」的全部：分享、群組分享、群組與成員、登入帳號。讀一次、放在記憶體裡算，不碰資料庫。
//!
//! 每個人在一條通道上最多一筆（`rows`）：自己的，或群組給的。自己的在期限內優先，群組不碰；到期就原地換成群組的，群組不給
//! 就拿掉。存取申請給的暫時帳號、暫時提高的權限記在那一筆上，跟著它一起結束。
//!
//! Who may use the tunnels in question, all of it: shares, group shares, groups and their members, login accounts.
//! Read once and worked on in memory; nothing here touches the database.
//!
//! A person holds at most one row per tunnel (`rows`): their own, or one a group gives. Their own wins until it ends and
//! groups leave it alone; then it turns into the group's in place, or goes when no group gives anything. The accounts and
//! the raised level an access request gave for a while sit on that row and end with it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::timeline::{Access, Accounts, Timeline};
use crate::group_shares::{counting, wants, Candidate, Held, Rule, Want};
use crate::permissions::Permission;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct World {
    /// 說的是哪一刻（資料庫的時間文字）。/ The moment this describes (the database's time text).
    pub now: String,
    pub tunnels: BTreeMap<i64, Tunnel>,
    /// (通道, 人) → 那一筆分享。/ (tunnel, person) → the share.
    pub rows: BTreeMap<(i64, i64), Row>,
    pub shares: BTreeMap<i64, Share>,
    pub groups: BTreeMap<i64, Group>,
    /// 只有真的人：通道 token 的身分不在裡面，群組裡有它也拿不到東西。
    /// People only: a tunnel token's identity is not among them, so a group with one in it gives it nothing.
    pub people: BTreeMap<i64, Person>,
    /// 核可掉的存取申請。/ The access requests approved.
    pub decided: BTreeMap<i64, Decision>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tunnel {
    pub name: String,
    pub owner: i64,
    /// 要先確認是你。/ Asks for a confirmation first.
    pub step_up: bool,
    pub accounts: BTreeMap<i64, Account>,
    pub default_account: Option<i64>,
}

/// 通道上登記的一個登入帳號，和登記它的人。/ A login account registered on a tunnel, and who registered it.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub name: String,
    pub owner: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub active: bool,
}

/// 一個人在一條通道上的那一筆。/ What one person holds on one tunnel.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// None = 還沒寫進資料庫。/ None = not in the database yet.
    pub id: Option<i64>,
    pub shared_by: i64,
    /// 哪一筆群組分享給的；None = 自己的。/ The group share that gives it; None = their own.
    pub group_share: Option<i64>,
    /// 暫時提高的話，這是結束後回去的那個。/ With a raise, the level it returns to.
    pub level: Permission,
    pub raise: Option<Raise>,
    /// 登入帳號 → 到什麼時候（None = 沒有期限）。/ Login account → until when (None = no end of its own).
    pub accounts: BTreeMap<i64, Option<String>>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Raise {
    pub level: Permission,
    pub until: String,
}

/// 分享給一個群組。/ A tunnel shared with a group.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub tunnel: i64,
    pub group: i64,
    pub shared_by: i64,
    pub level: Permission,
    pub accounts: BTreeSet<i64>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub label: String,
    /// 個人群組是誰建的；None = 管理員維護的。/ Who made a personal group; None = kept by the admins.
    pub maker: Option<i64>,
    pub members: BTreeSet<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub by: i64,
    pub ends_at: String,
}

impl Row {
    /// 現在的權限（暫時提高的算在內）。/ The level in force, a raise included.
    pub fn level_now(&self) -> Permission {
        self.raise.as_ref().map_or(self.level, |r| r.level.max(self.level))
    }

    /// 這一筆上寫著的每一個期限。/ Every end written down on this row.
    fn ends(&self) -> impl Iterator<Item = &String> {
        self.accounts.values().flatten().chain(&self.expires_at).chain(self.raise.as_ref().map(|r| &r.until))
    }

    /// 只有一陣子的那些，到 `moment` 為止結束的都拿掉。/ Without what was given for a while and is over by `moment`.
    fn end_by(&mut self, moment: &str) {
        self.accounts.retain(|_, until| until.as_deref().is_none_or(|end| end > moment));
        self.raise = self.raise.take().filter(|r| r.until.as_str() > moment && r.level > self.level);
    }

    /// 這一列自己走到那一刻的樣子，不管整份的期限和群組。/ What the row by itself comes to by then, whatever its own end and the groups.
    pub(super) fn alone(&self, moment: &str) -> Row {
        let mut row = self.clone();
        row.end_by(moment);
        row
    }

    /// 這一筆自己給的，從現在起的每一刻：到它的期限為止，不管群組給什麼。/ What this row gives by itself, from now on: until its own end, whatever the groups give.
    pub(super) fn by_itself(&self, now: &str, tunnel: &Tunnel) -> Timeline {
        let over = |at: &str| self.expires_at.as_deref().is_some_and(|end| end <= at);
        Timeline::build(now, &self.ends().cloned().collect(), |at| if over(at) { Access::none() } else { self.alone(at).access(tunnel) })
    }

    pub fn access(&self, tunnel: &Tunnel) -> Access {
        Access::new(self.level_now(), self.accounts.keys().filter_map(|a| tunnel.accounts.get(a)).map(|a| a.name.clone()))
    }

    fn given(id: Option<i64>, want: Want) -> Row {
        Row {
            id,
            shared_by: want.shared_by,
            group_share: Some(want.group_share_id),
            level: want.permission,
            raise: None,
            accounts: want.accounts.into_iter().map(|a| (a, None)).collect(),
            expires_at: want.expires_at,
        }
    }

    /// 群組給的那一筆照現在該有的改。存取申請給的留著，除非群組現在給得一樣多。
    /// Brings a row a group gives in line. What an access request gave stays, unless the group now gives as much.
    fn follow(&mut self, want: Want) {
        let mut next = Row::given(self.id, want);
        for (account, until) in self.accounts.iter().filter(|(_, until)| until.is_some()) {
            next.accounts.entry(*account).or_insert_with(|| until.clone());
        }
        next.raise = self.raise.take().filter(|r| r.level > next.level);
        *self = next;
    }
}

impl Share {
    /// 它給每個人的，寫成一個人那一筆的樣子。/ What it gives each person, in the form of one person's row.
    pub fn row(&self) -> Row {
        let accounts = self.accounts.iter().map(|a| (*a, None)).collect();
        Row { id: None, shared_by: self.shared_by, group_share: None, level: self.level, raise: None, accounts, expires_at: self.expires_at.clone() }
    }
}

impl World {
    /// 一個人在一條通道上，從現在起的每一刻。/ What one person holds on one tunnel, from now on.
    pub fn timeline(&self, tunnel: i64, person: i64) -> Timeline {
        self.timelines(tunnel).remove(&person).unwrap_or_else(Timeline::nothing)
    }

    /// 同上，一條通道上的每個人；一直都沒有的人不在裡面。/ The same for everyone on a tunnel; those who never hold anything are left out.
    pub fn timelines(&self, tunnel: i64) -> BTreeMap<i64, Timeline> {
        let seen = self.over_time(tunnel, |t| t.everyone());
        let (moments, people): (BTreeSet<String>, BTreeSet<i64>) = (seen.keys().cloned().collect(), seen.values().flat_map(|m| m.keys().copied()).collect());
        let held = |person: i64, at: &str| seen.get(at).and_then(|m| m.get(&person)).cloned().unwrap_or_else(Access::none);
        people.into_iter().map(|p| (p, Timeline::build(&self.now, &moments, |at| held(p, at)))).collect()
    }

    /// 每個人的那一筆，現在的，和之後每個期限到了的時候。/ Everybody's row, now and at every later end.
    pub(super) fn rows_from_now(&self, tunnel: i64) -> BTreeMap<String, BTreeMap<i64, Row>> {
        self.over_time(tunnel, |t| t.rows.clone())
    }

    /// 一條通道自己走下去：現在，和之後每個期限到了的時候，各看一次。/ A tunnel left to itself: one look now, and one at every later end.
    fn over_time<T>(&self, tunnel: i64, look: impl Fn(&OnTunnel) -> T) -> BTreeMap<String, T> {
        let Some(mut t) = self.on(tunnel) else { return BTreeMap::new() };
        let ends = t.ends();
        t.settle_until(&self.now);
        let mut seen = BTreeMap::from([(self.now.clone(), look(&t))]);
        for end in ends.into_iter().filter(|end| *end > self.now) {
            t.settle(&end);
            seen.insert(end, look(&t));
        }
        seen
    }

    /// 一筆群組分享答應給裡面的人什麼，從現在起的每一刻；不管現在裡面有沒有人、是不是暫停中，之後加入的人都會照這個拿到。
    /// What a group share promises whoever is in the group, from now on. Whether anyone is in it, or it is paused, does not
    /// matter: those who join later get it.
    pub fn promised(&self, share: i64) -> Timeline {
        let share = self.shares.get(&share).and_then(|s| Some((s, self.tunnels.get(&s.tunnel)?)));
        share.map_or_else(Timeline::nothing, |(s, tunnel)| s.row().by_itself(&self.now, tunnel))
    }

    /// 一筆群組分享真的給出去的，從現在起的每一刻：算數的時候就是它答應的（[`World::promised`]），暫停中或結束了就什麼都沒有。
    /// What a group share really gives, from now on: what it promises ([`World::promised`]) while it counts, and nothing while it is paused or once it is over.
    pub(super) fn gives(&self, share: i64) -> Timeline {
        let Some(s) = self.shares.get(&share) else { return Timeline::nothing() };
        let seen = self.over_time(s.tunnel, |t| if t.given_by_groups().0.iter().any(|r| r.id == share) { s.row().access(t.tunnel) } else { Access::none() });
        Timeline::build(&self.now, &seen.keys().cloned().collect(), |at| seen.get(at).cloned().unwrap_or_else(Access::none))
    }

    /// 核可給了這個人這些（權限和登入帳號）到 `until`：他真的全都還有到什麼時候。自己的分享先到期的話就是那時候；None = 已經少了一樣（被拿回去了），或
    /// 要的帳號全都刪掉了。說到一個核可「到什麼時候」的地方都問這裡，說的才會是同一個。
    /// An approval gave this person a level and login accounts until `until`: until when they really have all of it. Where their own share ends first, that moment; None = some
    /// of it is gone already (taken back), or every account it was about was deleted. Whatever tells until when an approval lasts asks here, so that all of it says the same.
    pub fn approval_holds(&self, tunnel: i64, person: i64, level: Option<Permission>, accounts: &BTreeSet<i64>, until: &str) -> Option<String> {
        let known = &self.tunnels.get(&tunnel)?.accounts;
        let given = Access { level, accounts: Accounts::Named(accounts.iter().filter_map(|a| Some(known.get(a)?.name.clone())).collect()) };
        let held = self.timeline(tunnel, person);
        let end = held.held_until(&given).unwrap_or(until).min(until);
        (given != Access::none() && !given.more_than(&held.now)).then(|| end.to_string())
    }

    /// 每個人經由哪些群組進得來，從現在起的任何一刻。給得比別的少的、給得一樣的、他有自己的分享所以現在用不到的，都在：要把他擋在外面，每一個都得處理。
    /// Through which groups each person gets onto a tunnel, at any moment from now on. One that gives less than another, or just the same, is among them, and so is one they
    /// don't go by because they have a share of their own: to keep them out, each has to be dealt with.
    pub fn groups_letting_in(&self, tunnel: i64) -> BTreeMap<i64, BTreeSet<i64>> {
        let given = |t: &OnTunnel| t.given_by_groups().0.iter().filter_map(|r| Some((t.shares.get(&r.id)?.group, r.reaches().collect::<Vec<_>>()))).collect::<Vec<_>>();
        let mut all: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        for (group, people) in self.over_time(tunnel, given).into_values().flatten() {
            for person in people {
                all.entry(person).or_default().insert(group);
            }
        }
        all
    }

    /// 這個人的名字；不認得的寫編號。/ This person's name; the id for someone unknown.
    pub fn name(&self, person: i64) -> String {
        self.people.get(&person).map_or_else(|| format!("#{person}"), |p| p.name.clone())
    }

    /// 能不能管這條通道的分享：擁有者，或現在是「管理」。/ Whether they manage a tunnel's sharing: its owner, or ADMIN now.
    pub fn manages(&self, tunnel: i64, person: i64) -> bool {
        self.tunnels.get(&tunnel).is_some_and(|t| t.owner == person) || self.timeline(tunnel, person).now.level == Some(Permission::Admin)
    }

    /// 現在算數的群組分享（暫停的不在裡面）。/ The group shares that count now (paused ones are not among them).
    pub fn active_shares(&self) -> BTreeSet<i64> {
        let mut active = BTreeSet::new();
        for mut t in self.tunnels.keys().filter_map(|id| self.on(*id)) {
            t.settle_until(&self.now);
            active.extend(t.given_by_groups().0.iter().map(|r| r.id));
        }
        active
    }

    /// 這個人把自己建的群組分享在這條通道上，會不會算數。放一個還不存在的群組進去問，所以規則只有 `counting` 那一份。
    /// Whether a share of this tunnel with a group this person made would count. A group that doesn't exist is put in and asked
    /// about, so `counting` stays the only place with the rule.
    pub fn own_group_counts(&self, tunnel: i64, maker: i64) -> bool {
        const NEW: i64 = i64::MIN;
        let mut with = self.clone();
        with.groups.insert(NEW, Group { label: String::new(), maker: Some(maker), members: BTreeSet::new() });
        with.shares.insert(NEW, Share { tunnel, group: NEW, shared_by: maker, level: Permission::View, accounts: BTreeSet::new(), expires_at: None });
        with.active_shares().contains(&NEW)
    }

    /// 沒有人再改的話，到了 `moment` 會是怎樣。/ How things stand at `moment` if nobody changes anything until then.
    pub fn at(&self, moment: &str) -> World {
        World { now: moment.to_string(), ..self.clone() }.settled()
    }

    /// 收掉到期的，把群組給的那幾筆對齊。做兩次跟做一次一樣。
    /// Ends what has run out and brings the rows the groups give in line. Doing it twice changes nothing more.
    pub fn settled(&self) -> World {
        let mut out = World { rows: BTreeMap::new(), shares: BTreeMap::new(), ..self.clone() };
        for mut t in self.tunnels.keys().filter_map(|id| self.on(*id)) {
            t.settle_until(&self.now);
            out.rows.extend(t.rows.into_iter().map(|(person, row)| ((t.id, person), row)));
            out.shares.extend(t.shares);
        }
        out
    }

    /// 這條通道上寫著的每一個期限。/ Every end written down on this tunnel.
    pub(super) fn ends(&self, tunnel: i64) -> BTreeSet<String> {
        self.on(tunnel).map(|t| t.ends()).unwrap_or_default()
    }

    fn on(&self, id: i64) -> Option<OnTunnel<'_>> {
        Some(OnTunnel {
            world: self,
            id,
            tunnel: self.tunnels.get(&id)?,
            rows: self.rows.range((id, i64::MIN)..=(id, i64::MAX)).map(|((_, person), row)| (*person, row.clone())).collect(),
            shares: self.shares.iter().filter(|(_, s)| s.tunnel == id).map(|(id, s)| (*id, s.clone())).collect(),
        })
    }
}

/// 一條通道上跟著時間變的部分。通道之間互不影響。/ The part of one tunnel that time changes. Tunnels do not affect each other.
struct OnTunnel<'a> {
    world: &'a World,
    id: i64,
    tunnel: &'a Tunnel,
    rows: BTreeMap<i64, Row>,
    shares: BTreeMap<i64, Share>,
}

impl OnTunnel<'_> {
    /// 寫著的每一個期限；別的時候什麼都不會自己變。/ Every end written down; nothing changes by itself at another time.
    fn ends(&self) -> BTreeSet<String> {
        self.rows.values().flat_map(Row::ends).chain(self.shares.values().filter_map(|s| s.expires_at.as_ref())).cloned().collect()
    }

    /// 照順序走過已經過去的每一個期限，所以伺服器停了一陣子再開，結果跟一直開著一樣。
    /// Walks through every end already past, in order, so a server that was off for a while ends up where one that ran would.
    fn settle_until(&mut self, now: &str) {
        for end in self.ends().iter().filter(|e| e.as_str() < now) {
            self.settle(end);
        }
        self.settle(now);
    }

    fn settle(&mut self, moment: &str) {
        let over = |end: &Option<String>| end.as_deref().is_some_and(|e| e <= moment);
        self.shares.retain(|_, s| !over(&s.expires_at));
        // 自己的分享到期了的人 → 那一筆的編號：群組還給的話，原地換成群組的，還能用的連線和金鑰才不會斷。
        // Whose own share ended → its row id: if a group still gives something it turns into the group's in place, so the
        // connections and keys that are still allowed stay.
        let mut ended: BTreeMap<i64, Option<i64>> = BTreeMap::new();
        self.rows.retain(|person, row| {
            row.end_by(moment);
            let stays = row.group_share.is_some() || !over(&row.expires_at);
            if !stays {
                ended.insert(*person, row.id);
            }
            stays
        });
        // 群組給得一樣高了，核可暫時提高的就不留；自己的群組靠的是那個提高的話，也就在這一刻停下來。所以對到沒有誰的提高再少掉為止：提高只會變少，一定停得下來。
        // Once a group gives as much, an approved raise isn't kept, and a group of theirs that hung on it pauses at this very moment. So the rows are brought in line until no raise goes any more; they only ever get fewer, so it ends.
        let mut raises = usize::MAX;
        while self.raises() < raises {
            raises = self.raises();
            self.follow_groups(&ended);
        }
    }

    /// 有幾個人核可了暫時提高的權限。/ How many people are raised for a while.
    fn raises(&self) -> usize {
        self.rows.values().filter(|r| r.raise.is_some()).count()
    }

    /// 群組給的那幾筆，照現在算數的群組對齊；`ended` = 自己的分享剛到期的人 → 那一筆的編號。
    /// Brings the rows the groups give in line with those that count now; `ended` = whose own share has just ended → its row id.
    fn follow_groups(&mut self, ended: &BTreeMap<i64, Option<i64>>) {
        let (_, mut wants) = self.given_by_groups();
        self.rows.retain(|person, row| {
            let want = wants.remove(person);
            match (row.group_share, want) {
                (None, _) => true,
                (Some(_), None) => false,
                (Some(_), Some(want)) => {
                    row.follow(want);
                    true
                }
            }
        });
        let new = wants.into_iter().filter(|(person, _)| self.world.people.contains_key(person));
        self.rows.extend(new.map(|(person, want)| (person, Row::given(ended.get(&person).copied().flatten(), want))));
    }

    /// 算數的群組分享，和每個人照它們該有什麼。個人群組只在建的人管得了這條通道時算；暫時提高的「管理」也可以讓他管得了，但要他
    /// 那一筆本身站得住。所以從「提高的都不算」開始，一輪一輪加到不再變：兩個人不能靠對方的群組互相保住。
    /// The group shares that count, and what everyone should hold through them. A personal group counts only while its
    /// maker manages the tunnel; a raise to ADMIN makes them manage it too, but only while the row it sits on stands.
    /// So it starts with no raise counting and adds them round by round until nothing changes: two people can't keep each
    /// other in through each other's groups.
    fn given_by_groups(&self) -> (Vec<Rule>, BTreeMap<i64, Want>) {
        let candidates: Vec<Candidate> = self.shares.iter().filter_map(|(id, s)| self.candidate(*id, s)).collect();
        let direct = self.rows.iter().filter(|(_, r)| r.group_share.is_none()).map(|(p, r)| ((self.id, *p), r.level_now())).collect();
        let mut held = Held { direct, raised: HashMap::new() };
        loop {
            let rules = counting(&candidates, &held);
            let wants: BTreeMap<i64, Want> = wants(&rules).into_iter().map(|((_, person), want)| (person, want)).collect();
            let standing = self.rows.iter().filter(|(p, r)| r.group_share.is_some() && wants.contains_key(p));
            let raised: HashMap<(i64, i64), Permission> = standing.filter_map(|(p, r)| Some(((self.id, *p), r.raise.as_ref()?.level))).collect();
            if raised == held.raised {
                return (rules, wants);
            }
            held.raised = raised;
        }
    }

    fn candidate(&self, id: i64, share: &Share) -> Option<Candidate> {
        let group = self.world.groups.get(&share.group)?;
        let rule = Rule {
            id,
            tunnel_id: self.id,
            owner_id: self.tunnel.owner,
            shared_by: share.shared_by,
            permission: share.level,
            expires_at: share.expires_at.clone(),
            accounts: share.accounts.clone(),
            members: group.members.iter().copied().collect(),
        };
        let maker_active = group.maker.is_none_or(|m| self.world.people.get(&m).is_some_and(|p| p.active));
        Some(Candidate { rule, maker: group.maker, maker_active })
    }

    fn everyone(&self) -> BTreeMap<i64, Access> {
        self.rows.iter().map(|(person, row)| (*person, row.access(self.tunnel))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::samples::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    #[test]
    fn an_approval_holds_until_any_of_it_goes() {
        // 都是核可到中午的 root。/ Each was approved for root until noon.
        let given = || and_for_a_while(own(View, &[PI]), SU, NOON);
        for (what, row, level, accounts, ends) in [
            ("as it was approved", given(), None, vec![SU], Some(NOON)),
            ("their own share ends first", until(given(), HALF_PAST_TEN), None, vec![SU], Some(HALF_PAST_TEN)),
            ("their own share ends later", until(given(), EVENING), None, vec![SU], Some(NOON)),
            ("given outright since", own(View, &[PI, SU]), None, vec![SU], Some(NOON)),
            ("a higher level for a shorter time took its place", raised(own(View, &[]), Admin, HALF_PAST_TEN), Some(Edit), vec![], Some(HALF_PAST_TEN)),
            ("an account deleted since does not count", given(), None, vec![SU, 99], Some(NOON)),
            ("the account was taken back", own(View, &[PI]), None, vec![SU], None),
            ("the level was taken back, the account was not", given(), Some(Edit), vec![SU], None),
            ("every account it was about was deleted since", own(View, &[PI]), None, vec![99], None),
        ] {
            let w = nas().with_row(BOB, row).stored();
            assert_eq!(w.approval_holds(NAS, BOB, level, &accounts.into_iter().collect(), NOON).as_deref(), ends, "{what}");
        }
        assert_eq!(nas().stored().approval_holds(NAS, BOB, None, &[SU].into(), NOON), None, "the whole share is gone");
    }
}
