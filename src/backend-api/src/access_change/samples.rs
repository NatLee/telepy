//! 測試共用：一條通道 `nas`（擁有者 root）的各種樣子。/ Shared by the tests: the tunnel `nas` (owner root) in many states.

use std::collections::BTreeMap;

use serde_json::Value;

use super::world::{Account, Group, Person, Raise, Row, Share, Tunnel, World};
use crate::permissions::Permission::{self, Admin, Edit, View};

pub(crate) const NAS: i64 = 10;
/// 擁有者，也是 `nas` 上三個帳號的主人。/ The owner; the three accounts on `nas` are theirs.
pub(crate) const ROOT: i64 = 1;
pub(crate) const ALICE: i64 = 2;
pub(crate) const BOB: i64 = 3;
pub(crate) const CAROL: i64 = 4;
pub(crate) const DAVE: i64 = 5;
pub(crate) const ERIN: i64 = 6;
pub(crate) const FRANK: i64 = 7;
pub(crate) const GRACE: i64 = 8;
pub(crate) const HEIDI: i64 = 9;
/// 登入帳號 pi、root、deploy。/ The login accounts pi, root, deploy.
pub(crate) const PI: i64 = 21;
pub(crate) const SU: i64 = 22;
pub(crate) const DEPLOY: i64 = 23;
/// 管理員維護的群組與它的分享；carol 的個人群組與它的分享。/ An admin-kept group and its share; carol's personal group and its share.
pub(crate) const OPS: i64 = 31;
pub(crate) const OPS_SHARE: i64 = 41;
pub(crate) const NIGHT: i64 = 32;
pub(crate) const NIGHT_SHARE: i64 = 42;
/// heidi 的個人群組與它的分享；還沒有任何分享的管理員群組。/ heidi's personal group and its share; an admin-kept group nothing is shared with.
pub(crate) const DAY: i64 = 33;
pub(crate) const DAY_SHARE: i64 = 43;
pub(crate) const LEADS: i64 = 34;

pub(crate) const NOW: &str = "2026-12-24 10:00:00.000000";
pub(crate) const HALF_PAST_TEN: &str = "2026-12-24 10:30:00.000000";
pub(crate) const NOON: &str = "2026-12-24 12:00:00.000000";
pub(crate) const EVENING: &str = "2026-12-24 18:40:00.000000";
pub(crate) const NEXT_WEEK: &str = "2026-12-31 15:59:00.000000";

/// 回答裡「有什麼」的那一格寫成一小段，好讀也好比。/ What an answer says is held, in a few words: to read and to compare.
pub(crate) fn held_in_short(v: &Value) -> String {
    let Some(level) = v["permission_type"].as_str() else { return "nothing".to_string() };
    let accounts = v["accounts"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
    let accounts = if v["every_account"] == true { "every account" } else if accounts.is_empty() { "no account" } else { &accounts };
    let end = v["expires_at"].as_str().map(|at| format!(" until {}", &at[..10])).unwrap_or_default();
    let through = v["group"].as_str().map(|g| format!(" ({g})")).unwrap_or_default();
    format!("{level}, {accounts}{end}{through}")
}

/// `nas`、所有的人和帳號，還沒分享給任何人。/ `nas` with everyone and every account, shared with nobody.
pub(crate) fn nas() -> World {
    let person = |name: &str| Person { name: name.into(), active: true };
    let account = |name: &str| Account { name: name.into(), owner: ROOT };
    World {
        now: NOW.into(),
        tunnels: [(NAS, Tunnel { name: "nas".into(), owner: ROOT, step_up: false, accounts: [(PI, account("pi")), (SU, account("root")), (DEPLOY, account("deploy"))].into(), default_account: Some(PI) })].into(),
        people: [(ROOT, "root"), (ALICE, "alice"), (BOB, "bob"), (CAROL, "carol"), (DAVE, "dave"), (ERIN, "erin"), (FRANK, "frank"), (GRACE, "grace"), (HEIDI, "heidi")].map(|(id, n)| (id, person(n))).into(),
        ..World::default()
    }
}

/// 自己的分享。/ A share of one's own.
pub(crate) fn own(level: Permission, accounts: &[i64]) -> Row {
    Row { id: Some(0), shared_by: ROOT, group_share: None, level, raise: None, accounts: accounts.iter().map(|a| (*a, None)).collect(), expires_at: None }
}

impl World {
    pub(crate) fn with_row(mut self, person: i64, mut row: Row) -> World {
        row.id = Some(50 + person);
        self.rows.insert((NAS, person), row);
        self
    }
    /// 管理員維護的群組 ops，分享到 `nas`。/ The admin-kept group ops, shared with `nas`.
    pub(crate) fn with_ops(self, level: Permission, accounts: &[i64], members: &[i64]) -> World {
        self.with_group(OPS, None, "ops", members).with_share(OPS_SHARE, OPS, ROOT, level, accounts, None)
    }
    /// carol 的個人群組 night-shift，由 carol 分享到 `nas`。/ carol's personal group night-shift, shared with `nas` by carol.
    pub(crate) fn with_night(self, level: Permission, accounts: &[i64], members: &[i64]) -> World {
        self.with_group(NIGHT, Some(CAROL), "night-shift", members).with_share(NIGHT_SHARE, NIGHT, CAROL, level, accounts, None)
    }
    pub(crate) fn with_group(mut self, id: i64, maker: Option<i64>, label: &str, members: &[i64]) -> World {
        self.groups.insert(id, Group { label: label.into(), maker, members: members.iter().copied().collect() });
        self
    }
    pub(crate) fn with_share(mut self, id: i64, group: i64, by: i64, level: Permission, accounts: &[i64], expires_at: Option<&str>) -> World {
        self.shares.insert(id, Share { tunnel: NAS, group, shared_by: by, level, accounts: accounts.iter().copied().collect(), expires_at: expires_at.map(Into::into) });
        self
    }
    /// 群組給的列也補上編號，像已經存在資料庫裡一樣。/ Settled, with ids on the rows the groups made, as if stored.
    pub(crate) fn stored(self) -> World {
        let mut w = self.settled();
        for ((_, person), row) in &mut w.rows {
            row.id = Some(50 + person);
        }
        w
    }
}

pub(crate) fn raised(mut row: Row, level: Permission, until: &str) -> Row {
    row.raise = Some(Raise { level, until: until.into() });
    row
}
pub(crate) fn until(mut row: Row, at: &str) -> Row {
    row.expires_at = Some(at.into());
    row
}
pub(crate) fn and_for_a_while(mut row: Row, account: i64, at: &str) -> Row {
    row.accounts.insert(account, Some(at.into()));
    row
}

/// 群組給的那一列上，另外核可了一個帳號到這一刻。/ On a row a group gives, one more account approved until this moment.
pub(crate) fn approved(w: World, person: i64, account: i64, at: &str) -> World {
    let mut w = w.stored();
    let row = w.rows.remove(&(NAS, person)).unwrap();
    w.rows.insert((NAS, person), and_for_a_while(row, account, at));
    w.stored()
}

/// bob 建的群組與它的分享。/ A group bob made, and its share.
pub(crate) const TEAM: i64 = 35;
pub(crate) const TEAM_SHARE: i64 = 45;

/// bob 經由 staff 有「檢視」，核可暫時提高到「管理」，他自己的群組 team 靠的就是那個提高。carol 中午起又管得了（leads），她的群組給 bob 一樣高的，那個提高就不留了；
/// 而她的群組是個人群組，不算數，所以 team 同一刻就停。
/// bob views through staff and is raised to ADMIN for a while, which is what his own group team hangs on. From noon on carol manages again (leads), and her group gives bob as much, so the raise isn't kept; hers being a personal group, that doesn't count for his, and team pauses at that very moment.
pub(crate) fn needless_at_noon(w: World, team: &[i64]) -> World {
    let mut w = w
        .with_group(LEADS, None, "leads", &[CAROL])
        .with_share(44, LEADS, ROOT, Admin, &[], None)
        .with_row(CAROL, until(own(View, &[]), NOON))
        .with_night(Admin, &[], &[BOB])
        .with_group(36, None, "staff", &[BOB])
        .with_share(46, 36, ROOT, View, &[], None)
        .with_group(TEAM, Some(BOB), "team", team)
        .with_share(TEAM_SHARE, TEAM, BOB, View, &[PI], None)
        .stored();
    let row = w.rows.remove(&(NAS, BOB)).unwrap();
    w.rows.insert((NAS, BOB), raised(row, Admin, EVENING));
    w.stored()
}

/// 每一種常見的樣子，都已經對齊、像存在資料庫裡一樣。/ Every ordinary state, settled as if stored.
pub(crate) fn samples() -> Vec<(&'static str, World)> {
    let group_row = |w: World, person: i64, change: fn(Row) -> Row| {
        let mut w = w.stored();
        let row = w.rows.remove(&(NAS, person)).map(change);
        w.rows.extend(row.map(|r| ((NAS, person), r)));
        w.stored()
    };
    let all = BTreeMap::from([
        ("shared with nobody", nas()),
        ("a share of their own", nas().with_row(BOB, own(View, &[PI]))),
        ("a share of their own that ends", nas().with_row(BOB, until(own(Edit, &[PI, SU]), NOON))),
        ("one account for a while", nas().with_row(BOB, and_for_a_while(own(View, &[PI]), SU, EVENING))),
        ("raised for a while", nas().with_row(BOB, raised(own(View, &[PI]), Admin, EVENING))),
        ("raised, and the share ends before that", nas().with_row(BOB, until(raised(own(View, &[PI]), Edit, EVENING), NOON))),
        ("through a group", nas().with_ops(View, &[PI], &[BOB, DAVE])),
        ("through a group whose share ends", nas().with_group(OPS, None, "ops", &[BOB, DAVE]).with_share(OPS_SHARE, OPS, ROOT, Edit, &[PI], Some(NOON))),
        ("their own share gives less than the group", nas().with_ops(Admin, &[], &[BOB, DAVE]).with_row(BOB, own(View, &[]))),
        ("their own share gives more and ends", nas().with_ops(View, &[PI], &[BOB, DAVE]).with_row(BOB, until(own(Edit, &[PI, SU]), NOON))),
        ("their own share ends, the group's share ends later", nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, View, &[SU], Some(EVENING)).with_row(BOB, until(own(Edit, &[PI]), NOON))),
        ("in two groups", nas().with_ops(View, &[PI], &[BOB, DAVE]).with_row(CAROL, own(Admin, &[])).with_night(Edit, &[SU], &[BOB, ERIN])),
        ("a group of someone who manages the tunnel", nas().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE, ERIN])),
        ("a group of someone who manages it for a while", nas().with_row(CAROL, raised(own(View, &[]), Admin, EVENING)).with_night(View, &[PI], &[DAVE, ERIN])),
        ("a paused group", nas().with_row(CAROL, own(Edit, &[PI])).with_night(View, &[PI], &[DAVE, ERIN])),
        ("a group whose maker manages it through ops", nas().with_ops(Admin, &[], &[CAROL]).with_night(View, &[PI], &[DAVE, ERIN])),
        ("their own share keeps a maker below what ops gives", nas().with_ops(Admin, &[], &[CAROL]).with_row(CAROL, until(own(View, &[]), NOON)).with_night(View, &[PI], &[DAVE, ERIN])),
        // 先後兩段中間斷過：ops 中午結束，carol 自己那筆傍晚結束之後 night-shift 才又算數。bob 暫時的帳號跟著第一段走，不會接到第二段。
        // Two spells with a gap: ops ends at noon, and night-shift counts again only once carol's own share ends in the
        // evening. The account bob has for a while goes with the first spell and does not carry over to the second.
        ("two groups, one after the other", group_row(
            nas()
                .with_group(OPS, None, "ops", &[BOB])
                .with_share(OPS_SHARE, OPS, ROOT, View, &[PI], Some(NOON))
                .with_group(34, None, "leads", &[CAROL])
                .with_share(44, 34, ROOT, Admin, &[], None)
                .with_row(CAROL, until(own(View, &[]), EVENING))
                .with_night(View, &[DEPLOY], &[BOB]),
            BOB,
            |r| and_for_a_while(r, SU, NEXT_WEEK),
        )),
        ("a group member with one more account for a while", group_row(nas().with_ops(View, &[PI], &[BOB, DAVE]), BOB, |r| and_for_a_while(r, SU, EVENING))),
        ("a group member raised for a while", group_row(nas().with_ops(View, &[PI], &[BOB, CAROL]).with_night(View, &[SU], &[ERIN]), CAROL, |r| raised(r, Admin, EVENING))),
        ("a raise that a group makes needless at noon, and a group that hung on it", needless_at_noon(nas(), &[DAVE])),
    ]);
    all.into_iter().map(|(name, w)| (name, w.stored())).collect()
}
