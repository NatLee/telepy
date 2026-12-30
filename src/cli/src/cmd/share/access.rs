//! 一個人或群組在一條通道上有什麼：權限、可登入的帳號、期限；以及說它的那一句話和給它的那些旗標。伺服器在三個地方回這件事
//! （分享給誰的名單、群組的分享、「會怎樣」的清單），在這裡讀成同一種東西。純函式。
//! What a person or a group has on a tunnel: permission, accounts, end; the sentence that says it and the flags that give
//! it. The server answers this in three places (the people it is shared with, the group shares, the list of what a change
//! would do); here they are read into one thing. Pure.

use std::collections::BTreeSet;

use super::until;
use super::*;
use crate::cli_def::Permission;

/// 能做什麼：權限，和可以用的帳號（「管理」是每一個，不列）；到什麼時候、經由誰，都不在裡面。
/// What can be done: the permission, and the accounts (ADMIN is every one, so none is listed). Neither until when nor through whom.
pub(super) type Rights = (Permission, BTreeSet<String>);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Access {
    pub permission: Permission,
    /// 可以登入的帳號；第二個值 = 暫時的，到什麼時候。「管理」本來就是每一個，那時候這裡是存在旁邊、沒有作用的名單。
    /// The accounts they can sign in to; the second value = a temporary one, until when. ADMIN is every account: then this
    /// is the list stored beside it, which has no effect.
    pub accounts: Vec<(String, Option<String>)>,
    /// 整份分享到什麼時候；None = 直到有人移除。/ When the whole share ends; None = when somebody removes it.
    pub until: Option<String>,
    /// 權限是暫時提高的：到什麼時候，之後是哪個。/ The permission is raised for a while: until when, and what it is after that.
    pub raised: Option<(String, Permission)>,
}

impl Access {
    /// 什麼都還沒給。/ Nothing given yet.
    pub const NOTHING: Access = Access { permission: Permission::View, accounts: Vec::new(), until: None, raised: None };

    /// 從伺服器的回答讀；沒有存取是 None。/ Read from the server's answer; None = no access.
    pub fn of(v: &Value) -> Option<Access> {
        let permission = permission(s(v, "permission_type"))?;
        let time = |v: &Value, key: &str| v.at(key).as_str().map(str::to_string);
        // 「會怎樣」的清單只有帳號的名字。/ The list of what a change would do has only the accounts' names.
        let account = |a: &Value| match a.as_str() {
            Some(name) => (name.to_string(), None),
            None => (s(a, "username").to_string(), time(a, "until")),
        };
        let accounts = v.at("allowed_target_usernames").as_array().or(v.at("accounts").as_array()).into_iter().flatten().map(account).collect();
        let raised = time(v, "permission_until").zip(self::permission(s(v, "base_permission")));
        Some(Access { permission, accounts, until: time(v, "expires_at"), raised })
    }

    /// 名單上的一列，到它不再是這樣為止：整份結束，或在那之前，好幾個群組裡先到期的那個（伺服器的 `after_end.from`）。
    /// A row of the list, until it is no longer so: its end, or before that the first of several groups to end (the server's `after_end.from`).
    pub fn while_so(self, row: &Value) -> Access {
        self.ends_by(row.at("after_end").at("from").as_str().map(str::to_string))
    }

    /// 最晚到那一刻為止（None = 沒有這樣的一刻）。/ Until that moment at the latest (None = there is no such moment).
    pub fn ends_by(self, end: Option<String>) -> Access {
        if later(&self.until, &end) { Access { until: end, ..self } } else { self }
    }

    /// 這一份結束之後照群組的，而那時候還沒開始：開始的那一刻（`from` = 群組給的從什麼時候起）。中間那一段什麼都沒有。
    /// Once this one ends, what a group gives counts, but it hasn't begun by then: the moment it does (`from` = since when the group gives it). There is nothing in between.
    pub fn gap<'v>(&self, from: Option<&'v str>) -> Option<&'v str> {
        from.filter(|from| table::parse_iso(from) > self.until.as_deref().and_then(table::parse_iso))
    }

    /// 給一樣的東西要打的旗標。暫時的不寫：寫了就變成一直給。/ The flags that give the same. What is temporary is left out: written, it would be for good.
    pub fn flags<Z: chrono::TimeZone>(&self, zone: &Z) -> Vec<String>
    where
        Z::Offset: std::fmt::Display,
    {
        let permission = self.raised.as_ref().map_or(self.permission, |(_, after)| *after);
        let mut out: Vec<String> = Vec::new();
        let mut say = |words: &[&str]| out.extend(words.iter().map(|w| w.to_string()));
        if permission != Permission::View {
            say(&["--permission", word(permission)]);
        }
        if permission != Permission::Admin {
            let kept: Vec<&str> = self.accounts.iter().filter(|(_, until)| until.is_none()).map(|(name, _)| name.as_str()).collect();
            kept.iter().for_each(|name| say(&["--account", name]));
            if kept.is_empty() {
                say(&["--no-accounts"]);
            }
        }
        if let Some(at) = self.until.as_deref().and_then(table::parse_iso) {
            say(&["--until", &until::written(at, zone)]);
        }
        out
    }
}

impl Access {
    /// 短的寫法：「檢視，pi」。期限不在裡面。/ In short: "view, pi". Without the end.
    pub fn in_short(&self) -> String {
        tr!("{}, {}", level(self.permission), self.sign_in(|at| short_moment(at, MINUTES)))
    }

    /// 現在有的，短的寫法：一陣子的權限說之後是哪個、能用哪些帳號（整份先結束的話沒有「之後」）。
    /// What there is now, in short: a permission that is only for a while says what comes after it, with the accounts (nothing does when the whole of it ends first).
    pub fn held(&self) -> String {
        let Some((until, after)) = self.goes_back() else { return self.in_short() };
        // 「管理」就是每一個帳號，不必再說。/ ADMIN is every account, which goes without saying.
        let now = if self.permission == Permission::Admin { level(self.permission).to_string() } else { self.in_short() };
        for_a_while(&now, until, &after.in_short())
    }

    /// 同上，再接上到什麼時候。/ The same with its end behind it.
    pub fn in_full(&self) -> String {
        self.until.as_deref().map_or_else(|| self.held(), |at| until_then(&self.held(), at))
    }

    /// 能用哪些帳號登入。/ Which accounts they can sign in to.
    pub fn sign_in(&self, when: impl Fn(&str) -> String) -> String {
        match (self.permission, self.accounts.is_empty()) {
            (Permission::Admin, _) => ts!("every account").to_string(),
            (_, true) => ts!("can't sign in").to_string(),
            (_, false) => names(&self.accounts, when),
        }
    }
}

impl Access {
    /// 暫時提高的權限，短的寫法：「管理（到 22:06），之後是檢視」；整份先結束的話沒有這回事。/ A permission raised for a while, in short: "admin until 22:06, then view"; None when the whole of it ends first.
    pub fn raise(&self) -> Option<String> {
        self.goes_back().map(|(until, after)| for_a_while(level(self.permission), until, level(after.permission)))
    }

    /// 暫時提高的權限什麼時候回到原本的，和那之後有什麼（那時候已經到期的帳號不在裡面）；整份在那之前就結束的話沒有這回事。
    /// When a permission raised for a while goes back, and what they have from then on (without the accounts that have ended by then); None when the whole of it ends before that.
    pub fn goes_back(&self) -> Option<(&str, Access)> {
        let (until, _) = self.raised.as_ref()?;
        Some((until.as_str(), self.left_at(table::parse_iso(until)?)?))
    }

    /// 當「管理」到哪一刻（None = 一直都是）；不是「管理」就沒有這回事。/ Until which moment they are an ADMIN (None = for good); nothing for somebody who isn't one.
    pub fn admin_until(&self) -> Option<Option<i64>> {
        let ends = self.until.iter().chain(self.raised.as_ref().map(|(until, _)| until));
        (self.permission == Permission::Admin).then(|| ends.filter_map(|at| table::parse_iso(at)).min())
    }

    /// 每一個會變的時刻。/ Every moment at which something of it changes.
    fn ends(&self) -> impl Iterator<Item = i64> + '_ {
        let accounts = self.accounts.iter().filter_map(|(_, until)| until.as_ref());
        self.until.iter().chain(self.raised.as_ref().map(|(until, _)| until)).chain(accounts).filter_map(|at| table::parse_iso(at))
    }

    /// 那一刻起還有什麼：到期的帳號不在裡面，提高的權限回到原本的；整份已經結束了就什麼都沒有。
    /// What is left from that moment on: without the accounts that have ended, and a raised permission back to what it was; nothing once all of it has ended.
    pub fn left_at(&self, moment: i64) -> Option<Access> {
        let over = |iso: &String| table::parse_iso(iso).is_some_and(|end| end <= moment);
        if self.until.as_ref().is_some_and(over) {
            return None;
        }
        let (permission, raised) = match &self.raised {
            Some((until, after)) if over(until) => (*after, None),
            raised => (self.permission, raised.clone()),
        };
        let accounts = self.accounts.iter().filter(|(_, until)| !until.as_ref().is_some_and(over)).cloned().collect();
        Some(Access { permission, accounts, until: self.until.clone(), raised })
    }

    pub fn rights(&self) -> Rights {
        let every = self.permission == Permission::Admin;
        (self.permission, self.accounts.iter().filter(|_| !every).map(|(name, _)| name.clone()).collect())
    }

    /// 那一刻起能做什麼。/ What can be done from that moment on.
    pub fn at(&self, moment: i64) -> Option<Rights> {
        self.left_at(moment).map(|left| left.rights())
    }

    /// 同樣的權限和帳號，不說哪一樣到什麼時候。/ The same permission and accounts, without saying until when any of it lasts.
    pub fn bare(self) -> Access {
        Access { accounts: self.accounts.into_iter().map(|(name, _)| (name, None)).collect(), until: None, raised: None, ..self }
    }

    /// 跟那一份一樣：一樣的權限（一陣子的也要一樣）、帳號（不管先後）和期限。/ The same as that one: the permission (one for a while included), the accounts in any order, and the ends.
    pub fn same(&self, than: &Access) -> bool {
        let at = |iso: &Option<String>| iso.as_deref().map(table::parse_iso);
        let raised = |a: &Access| a.raised.as_ref().map(|(until, after)| (table::parse_iso(until), *after));
        let accounts = |a: &Access| {
            let mut all: Vec<(String, Option<Option<i64>>)> = a.accounts.iter().map(|(name, until)| (name.clone(), at(until))).collect();
            all.sort();
            all
        };
        self.permission == than.permission && raised(self) == raised(than) && at(&self.until) == at(&than.until) && accounts(self) == accounts(than)
    }

    /// 這一份比那一份晚結束。/ Whether this one ends later than that one.
    pub fn lasts_longer(&self, than: &Access) -> bool {
        later(&self.until, &than.until)
    }

    /// 往後有哪一刻比現在這一份多：權限更高、多了帳號，或那一份已經結束了。跟伺服器一樣每一刻都看：暫時的「管理」換成一直是「管理」，
    /// 今天看不出來。`after` = 自己的這一份結束之後群組給的，和從什麼時候起（None = 馬上接著）：兩邊都算。擋不擋是伺服器決定的，這裡
    /// 只用來先說一聲。
    /// Whether there is any moment from now on with more than what there is now: a higher permission, another account, or that one
    /// over by then. Every moment is looked at, as the server does: ADMIN for good instead of for a while doesn't show today.
    /// `after` = what a group gives once their own is over, and from when on (None = right then): it counts on both sides.
    /// Whether that is stopped is the server's to say; here it only gives a word ahead.
    pub fn exceeds(&self, now: &Access, after: Option<&(Access, Option<i64>)>) -> bool {
        let group = |moment: i64| after.filter(|(_, from)| from.is_none_or(|from| from <= moment)).and_then(|(gives, _)| gives.at(moment));
        let at = |own: &Access, moment: i64| own.at(moment).or_else(|| group(moment));
        let more = |moment: i64| match (at(self, moment), at(now, moment)) {
            // 沒有比「管理」更多的。/ Nothing is more than ADMIN.
            (None, _) | (Some(_), Some((Permission::Admin, _))) => false,
            (Some(_), None) => true,
            (Some((will, names)), Some((was, had))) => will > was || !names.is_subset(&had),
        };
        let theirs = after.into_iter().flat_map(|(gives, from)| gives.ends().chain(*from));
        std::iter::once(i64::MIN).chain(self.ends()).chain(now.ends()).chain(theirs).any(more)
    }
}

fn for_a_while(now: &str, until: &str, after: &str) -> String {
    tr!("{} until {}, then {}", now, short_moment(until, MINUTES), after)
}

/// `a` 比 `b` 晚；None = 沒有結束的時候。/ Whether `a` is later than `b`; None = no end at all.
pub(super) fn later(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(a), Some(b)) => table::parse_iso(a) > table::parse_iso(b),
    }
}

/// 給人看的字：檢視、編輯、管理。/ The word people read: view, edit, admin.
pub(crate) fn level(p: Permission) -> &'static str {
    lang::value::level(word(p))
}

/// 伺服器與旗標用的字。/ The word the server and the flag use.
pub(crate) fn word(p: Permission) -> &'static str {
    match p {
        Permission::View => "view",
        Permission::Edit => "edit",
        Permission::Admin => "admin",
    }
}

pub(crate) fn permission(raw: &str) -> Option<Permission> {
    [Permission::View, Permission::Edit, Permission::Admin].into_iter().find(|p| word(*p) == raw)
}

/// 可以登入的那幾個帳號，暫時的寫出到什麼時候。/ The accounts they can sign in to, a temporary one with its end.
pub(crate) fn names(accounts: &[(String, Option<String>)], when: impl Fn(&str) -> String) -> String {
    let one = |(name, until): &(String, Option<String>)| match until {
        Some(at) => tr!("{name} (until {})", when(at)),
        None => name.clone(),
    };
    accounts.iter().map(one).collect::<Vec<_>>().join(ts!(", "))
}

/// 一句話：對方能做什麼（期限由 [`with_end`] 接在後面）。/ One sentence: what they can do (its end is added by [`with_end`]).
pub(crate) fn sentence(who: &str, tunnel: &str, a: &Access) -> String {
    let accounts = names(&a.accounts, |at| short_moment(at, MINUTES));
    match (a.permission, accounts.is_empty()) {
        (Permission::Admin, _) => tr!("{who} can sign in to {tunnel} with every account, share it with others and delete it"),
        (Permission::View, true) => tr!("{who} can see {tunnel}, but can't sign in to it"),
        (Permission::View, false) => tr!("{who} can sign in to {tunnel} as {accounts}"),
        (Permission::Edit, true) => tr!("{who} can see {tunnel} and change its settings, but can't sign in to it"),
        (Permission::Edit, false) => tr!("{who} can sign in to {tunnel} as {accounts} and change its settings"),
    }
}

/// 那一句話後面接上到什麼時候。/ That sentence with its end after it.
pub(crate) fn with_end(what: &str, a: &Access, now: i64) -> String {
    match &a.until {
        Some(at) => tr!("{what}, until {}", ui::moment(at, now)),
        None => tr!("{what}, until you remove it"),
    }
}

/// 短的寫法後面接上到什麼時候。/ The short form with its end after it.
pub(crate) fn until_then(what: &str, iso: &str) -> String {
    tr!("{what}, until {}", short_moment(iso, MINUTES))
}

/// 日期和幾點幾分。/ The day and the time.
pub(crate) const MINUTES: &str = "%Y-%m-%d %H:%M";

/// 時刻的短寫法：今天的只寫幾點，其他天照 `format`。/ A moment, written short: today's is only the time of day, any other goes by `format`.
pub(crate) fn short_moment(iso: &str, format: &str) -> String {
    let local = |at: i64| chrono::TimeZone::timestamp_opt(&chrono::Local, at, 0).single();
    let Some(at) = table::parse_iso(iso).and_then(local) else { return iso.to_string() };
    let today = at.date_naive() == chrono::Local::now().date_naive();
    at.format(if today { "%H:%M" } else { format }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    fn access(permission: Permission, accounts: &[&str]) -> Access {
        Access { permission, accounts: accounts.iter().map(|n| (n.to_string(), None)).collect(), until: None, raised: None }
    }

    #[test]
    fn what_someone_has_is_read_from_every_answer_that_says_it() {
        let soon = "2026-12-25T10:40:00Z".to_string();
        let person = json!({
            "id": 7, "username": "alice", "permission_type": "edit", "expires_at": "2026-12-31T15:59:59Z", "permission_until": null, "base_permission": null,
            "allowed_target_usernames": [{ "id": 1, "username": "pi", "until": null }, { "id": 2, "username": "root", "until": soon }],
        });
        let alice = Access { until: Some("2026-12-31T15:59:59Z".into()), accounts: vec![("pi".into(), None), ("root".into(), Some(soon.clone()))], ..access(Permission::Edit, &[]) };
        let raised = json!({ "permission_type": "admin", "expires_at": null, "permission_until": soon, "base_permission": "view", "allowed_target_usernames": [{ "id": 1, "username": "pi", "until": null }] });
        let group = json!({ "id": 3, "group_id": 12, "permission_type": "admin", "expires_at": null, "allowed_target_usernames": [] });
        let held = json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"], "expires_at": null, "group": "ops", "group_id": 12, "personal": false, "owner": null });
        for (v, want) in [
            (person, Some(alice)),
            (raised, Some(Access { raised: Some((soon, Permission::View)), ..access(Permission::Admin, &["pi"]) })),
            (group, Some(access(Permission::Admin, &[]))),
            (held, Some(access(Permission::View, &["pi"]))),
            (json!({ "permission_type": "owner" }), None),
            (Value::Null, None),
        ] {
            assert_eq!(Access::of(&v), want, "{v}");
        }
    }

    /// 設計那張表的每一列，三種語言。/ Every row of the design's table, in the three languages.
    #[test]
    fn one_sentence_says_what_they_can_do() {
        let rows = [
            (access(Permission::View, &[]), "alice can see nas, but can't sign in to it", "alice 看得到 nas，但不能登入", "alice は nas を見られますが、ログインはできません"),
            (access(Permission::View, &["pi"]), "alice can sign in to nas as pi", "alice 可以用 pi 登入 nas", "alice は pi で nas にログインできます"),
            (access(Permission::Edit, &[]), "alice can see nas and change its settings, but can't sign in to it", "alice 看得到 nas，也能改它的設定，但不能登入", "alice は nas を見て設定も変えられますが、ログインはできません"),
            (access(Permission::Edit, &["pi", "root"]), "alice can sign in to nas as pi, root and change its settings", "alice 可以用 pi、root 登入 nas，也能改它的設定", "alice は pi、root で nas にログインでき、設定も変えられます"),
            // 存在旁邊的名單沒有作用，不說。/ The list stored beside it has no effect and is not told.
            (access(Permission::Admin, &["pi"]), "alice can sign in to nas with every account, share it with others and delete it", "alice 可以用每個帳號登入 nas、分享給別人，也能刪除它", "alice はどのアカウントでも nas にログインでき、ほかの人への共有も削除もできます"),
        ];
        for (a, en, zh, ja) in &rows {
            for (lang, want) in [(Lang::En, en), (Lang::ZhTw, zh), (Lang::Ja, ja)] {
                let _said = Speaking::now(lang);
                assert_eq!(&sentence("alice", "nas", a), want);
            }
        }
        // 暫時的帳號說到什麼時候。/ A temporary account says until when.
        let a = Access { accounts: vec![("pi".into(), None), ("root".into(), Some("not a time".into()))], ..access(Permission::View, &[]) };
        assert_eq!(sentence("alice", "nas", &a), "alice can sign in to nas as pi, root (until not a time)");
    }

    /// 比現在多：權限、帳號、期限，有一樣多就是。「管理」旁邊的名單不算。/ More than now: in permission, accounts or end, any one of them. A list beside ADMIN doesn't count.
    #[test]
    fn what_gives_more_than_there_is() {
        let ends = |a: Access, at: &str| Access { until: Some(at.into()), ..a };
        let (view, pi, both, admin) = (access(Permission::View, &[]), access(Permission::View, &["pi"]), access(Permission::View, &["pi", "root"]), access(Permission::Admin, &[]));
        let (soon, late) = ("2026-12-25T10:00:00Z", "2026-12-25T18:00:01+08:00");
        let short = |a: &Access| Access { accounts: a.accounts.iter().map(|(n, _)| (n.clone(), Some(soon.to_string()))).collect(), ..a.clone() };
        let raised = |a: Access| Access { permission: Permission::Admin, raised: Some((soon.into(), a.permission)), ..a };
        for (what, new, now, more) in [
            ("the same", pi.clone(), pi.clone(), false),
            ("a higher permission", access(Permission::Edit, &["pi"]), pi.clone(), true),
            ("a lower one", pi.clone(), access(Permission::Edit, &["pi"]), false),
            ("another account", both.clone(), pi.clone(), true),
            ("one account less", pi.clone(), both.clone(), false),
            ("an account for good instead of for a while", pi.clone(), short(&pi), true),
            ("an account for a while instead of for good", short(&pi), pi.clone(), false),
            ("no end instead of one", pi.clone(), ends(pi.clone(), soon), true),
            ("an end instead of none", ends(pi.clone(), soon), pi.clone(), false),
            ("a later end, written in another zone", ends(pi.clone(), late), ends(pi.clone(), soon), true),
            ("ADMIN instead of accounts", admin.clone(), both.clone(), true),
            ("accounts instead of ADMIN", both, admin.clone(), false),
            ("ADMIN with a list beside it", access(Permission::Admin, &["root"]), access(Permission::Admin, &["pi"]), false),
            ("sees it, until sooner", ends(view.clone(), soon), ends(view.clone(), late), false),
            // 暫時的「管理」：過了之後的也要比。/ An ADMIN for a while: what comes after it is compared as well.
            ("ADMIN for good instead of for a while", admin.clone(), raised(pi.clone()), true),
            ("back to what it was before", pi.clone(), raised(pi.clone()), false),
            ("one more account than there was before", access(Permission::View, &["pi", "root"]), raised(pi.clone()), true),
            ("still for a while, and all of it over sooner", ends(raised(pi.clone()), "2026-12-25T09:00:00Z"), raised(pi.clone()), false),
            ("for a while instead of for good", raised(pi.clone()), admin, false),
            // 都還沒結束的時候一樣，之後才多。/ The same as long as neither is over, and more only then.
            ("less than an ADMIN, but for longer", view, ends(access(Permission::Admin, &[]), soon), true),
        ] {
            assert_eq!(new.exceeds(&now, None), more, "{what}");
        }
    }

    /// 自己的那一份結束之後照群組的，兩邊都是：早一點結束可能比現在多，一直照自己的可能反而沒有。群組的那一份還沒開始的時候不算。
    /// Once their own is over the group's counts, on both sides: an earlier end may give more than now, and none at all may not. What the group gives doesn't count before it has begun.
    #[test]
    fn what_a_group_gives_afterwards_counts() {
        let ends = |a: &Access, at: &str| Access { until: Some(at.into()), ..a.clone() };
        let (view, pi, admin) = (access(Permission::View, &[]), access(Permission::View, &["pi"]), access(Permission::Admin, &[]));
        let (soon, late) = ("2126-12-25T10:00:00Z", "2126-12-31T10:00:00Z");
        let from = |iso: &str| table::parse_iso(iso);
        for (what, new, now, gives, more) in [
            ("over sooner, and the group gives more", ends(&view, soon), view.clone(), (admin.clone(), None), true),
            ("over sooner, and the group gives no more", ends(&pi, soon), pi.clone(), (view.clone(), None), false),
            ("for good, where the group gave more afterwards", view.clone(), ends(&view, soon), (admin.clone(), None), false),
            ("for good, where the group gave less afterwards", pi.clone(), ends(&pi, soon), (view.clone(), None), true),
            ("the same end", ends(&view, soon), ends(&view, soon), (admin.clone(), None), false),
            ("over sooner, and the group begins only when it was over before", ends(&view, soon), ends(&view, late), (admin.clone(), from(late)), false),
            ("over sooner, and the group begins in between", ends(&view, soon), view.clone(), (admin.clone(), from(late)), true),
            // 群組的也有結束的時候。/ What the group gives has an end as well.
            ("for good, where the group's ended too", view.clone(), ends(&view, soon), (ends(&admin, late), None), true),
        ] {
            assert_eq!(new.exceeds(&now, Some(&gives)), more, "{what}");
        }
    }

    /// 當「管理」到什麼時候：暫時的和整份的，先到的那一個。/ Until when they are an ADMIN: the end of the raise or of the whole share, whichever comes first.
    #[test]
    fn how_long_somebody_is_an_admin() {
        let at = |iso: &str| table::parse_iso(iso);
        let (soon, late) = ("2126-12-25T10:00:00Z", "2126-12-31T10:00:00Z");
        let admin = access(Permission::Admin, &["pi"]);
        let ends = |a: &Access, iso: &str| Access { until: Some(iso.into()), ..a.clone() };
        let raised = |iso: &str| Access { raised: Some((iso.into(), Permission::View)), ..admin.clone() };
        for (what, a, until) in [
            ("for good", admin.clone(), Some(None)),
            ("until the share ends", ends(&admin, soon), Some(at(soon))),
            ("for a while", raised(soon), Some(at(soon))),
            ("for a while, on a share that ends later", ends(&raised(soon), late), Some(at(soon))),
            ("for a while, on a share that ends sooner", ends(&raised(late), soon), Some(at(soon))),
            ("not an ADMIN", ends(&access(Permission::Edit, &["pi"]), soon), None),
        ] {
            assert_eq!(a.admin_until(), until, "{what}");
        }
    }

    /// 整份的短寫法：一陣子的權限、帳號、到什麼時候都在裡面。/ All of it in short: a permission for a while, the accounts and the end are in it.
    #[test]
    fn all_of_it_in_short() {
        let _said = Speaking::now(Lang::En);
        let (soon, late) = ("2126-12-25T10:00:00Z", "2126-12-31T10:00:00Z");
        let when = |iso: &str| short_moment(iso, MINUTES);
        let view = access(Permission::View, &["pi"]);
        let raised = Access { permission: Permission::Admin, raised: Some((soon.into(), Permission::View)), ..view.clone() };
        for (a, says) in [
            (view.clone(), "view, pi".to_string()),
            (Access { until: Some(late.into()), ..view }, format!("view, pi, until {}", when(late))),
            (raised.clone(), format!("admin until {}, then view, pi", when(soon))),
            (Access { until: Some(late.into()), ..raised.clone() }, format!("admin until {}, then view, pi, until {}", when(soon), when(late))),
            (Access { accounts: Vec::new(), ..raised.clone() }, format!("admin until {}, then view, can't sign in", when(soon))),
            // 提高到「編輯」的：現在能用哪些帳號也要說。/ Raised to EDIT: which accounts they can use now is said as well.
            (Access { permission: Permission::Edit, ..raised.clone() }, format!("edit, pi until {}, then view, pi", when(soon))),
            // 整份先結束的話，沒有「之後」。/ With the whole of it over first there is no "then".
            (Access { until: Some(soon.into()), raised: Some((late.into(), Permission::View)), ..raised }, format!("admin, every account, until {}", when(soon))),
        ] {
            assert_eq!(a.in_full(), says);
        }
    }

    #[test]
    fn the_end_follows_the_sentence() {
        let now = table::parse_iso("2026-12-25T00:00:00Z").unwrap();
        let ends = |until: Option<&str>| with_end("alice can sign in to nas as pi", &Access { until: until.map(str::to_string), ..access(Permission::View, &["pi"]) }, now);
        assert_eq!(ends(None), "alice can sign in to nas as pi, until you remove it");
        let said = ends(Some("2026-12-31T15:59:59Z"));
        assert!(said.starts_with("alice can sign in to nas as pi, until 2026-12-31 ") || said.starts_with("alice can sign in to nas as pi, until 2027-01-01 "), "{said}");
        assert!(said.ends_with("(in 6 days)"), "{said}");
    }

    /// 給一樣的東西要打什麼：「檢視」是預設所以不寫，一個帳號都沒有要說出來，暫時的不寫。
    /// What to type to give the same: VIEW is the default and is not written, no account at all is said, temporary things are left out.
    #[test]
    fn the_flags_that_give_the_same() {
        let zone = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let soon = Some("2026-12-25T10:40:00Z".to_string());
        for (a, want) in [
            (access(Permission::View, &["pi"]), "--account pi"),
            (access(Permission::View, &[]), "--no-accounts"),
            (access(Permission::Edit, &["pi", "root"]), "--permission edit --account pi --account root"),
            (access(Permission::Admin, &["pi"]), "--permission admin"),
            (Access { until: Some("2026-12-31T15:59:59Z".into()), ..access(Permission::View, &["pi"]) }, "--account pi --until 2026-12-31"),
            (Access { accounts: vec![("pi".into(), None), ("root".into(), soon.clone())], ..access(Permission::View, &[]) }, "--account pi"),
            (Access { accounts: vec![("root".into(), soon.clone())], ..access(Permission::View, &[]) }, "--no-accounts"),
            // 暫時提高到「管理」的：原本的權限和帳號。/ Raised to ADMIN for a while: the permission and accounts from before.
            (Access { raised: soon.map(|until| (until, Permission::View)), ..access(Permission::Admin, &["pi"]) }, "--account pi"),
        ] {
            assert_eq!(a.flags(&zone).join(" "), want, "{a:?}");
        }
    }

    /// 暫時的權限結束之後回到原本的；整份更早結束的話就沒有「之後」。/ A raise goes back to what it was; with the whole of it ending sooner there is no "after".
    #[test]
    fn a_raise_goes_back_unless_everything_ends_first() {
        let raised = Some(("2126-12-25T12:00:00Z".to_string(), Permission::View));
        for (until, back) in [(None, true), (Some("2126-12-25T12:00:01Z"), true), (Some("2126-12-25T12:00:00Z"), false), (Some("2126-12-25T11:00:00Z"), false)] {
            let had = Access { permission: Permission::Admin, until: until.map(str::to_string), raised: raised.clone(), ..Access::NOTHING };
            assert_eq!(had.raise().is_some(), back, "{until:?}");
            assert_eq!(had.goes_back().map(|(at, a)| (at, a.permission, a.raised)), back.then_some(("2126-12-25T12:00:00Z", Permission::View, None)), "{until:?}");
        }
        assert_eq!(Access::NOTHING.goes_back(), None);
        // 那時候已經到期的帳號，不算在回到的裡面。/ An account that has ended by then is not among what it goes back to.
        let accounts = ["2126-12-25T11:59:59Z", "2126-12-25T12:00:00Z", "2126-12-25T12:00:01Z"].map(|at| (at.to_string(), Some(at.to_string())));
        let had = Access { permission: Permission::Admin, accounts: [("pi".to_string(), None)].into_iter().chain(accounts).collect(), raised, ..Access::NOTHING };
        assert_eq!(had.goes_back().map(|(_, a)| a.accounts.into_iter().map(|(name, _)| name).collect::<Vec<_>>()), Some(vec!["pi".to_string(), "2126-12-25T12:00:01Z".into()]));
    }

    /// 一樣就是一樣：帳號不管先後，時刻不管怎麼寫；多一個帳號、暫時的變一直的、暫時提高的變一直的，都不是。
    /// The same is the same: accounts in any order, moments however written; another account, a temporary one or a raise made permanent is not.
    #[test]
    fn nothing_changed_is_told_from_something() {
        let at = |iso: &str| Some(iso.to_string());
        let had = Access { permission: Permission::Admin, accounts: vec![("pi".into(), None), ("root".into(), at("2126-12-25T10:40:00Z"))], until: at("2127-01-01T00:00:00Z"), raised: Some(("2126-12-25T12:00:00Z".into(), Permission::View)) };
        for (what, than, same) in [
            ("itself", had.clone(), true),
            ("another order, another way to write the same moments", Access { accounts: vec![("root".into(), at("2126-12-25T18:40:00+08:00")), ("pi".into(), None)], until: at("2127-01-01T08:00:00+08:00"), ..had.clone() }, true),
            ("an account less", Access { accounts: vec![("pi".into(), None)], ..had.clone() }, false),
            ("a temporary account for good", Access { accounts: vec![("pi".into(), None), ("root".into(), None)], ..had.clone() }, false),
            ("another permission", Access { permission: Permission::Edit, ..had.clone() }, false),
            ("a raise for good", Access { raised: None, ..had.clone() }, false),
            ("another end", Access { until: at("2127-01-02T00:00:00Z"), ..had.clone() }, false),
            ("no end", Access { until: None, ..had.clone() }, false),
        ] {
            assert_eq!((had.same(&than), than.same(&had)), (same, same), "{what}");
        }
    }
}
