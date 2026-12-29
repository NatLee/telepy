//! 一次改動之後，各台裝置的金鑰清單差在哪裡、日誌怎麼說。純函式；資料庫的事在 [`super::change`]。
//!
//! 一把金鑰在一台裝置的清單上，可以有好幾條路：直接加的、經由給了這條通道的金鑰群組、經由給了通道群組的金鑰群組。說的是哪條路來了、
//! 沒了、換了帳號，和同一個名字下已經是另一把金鑰。
//!
//! What a change did to the devices' key lists, and how the log says it. Pure; the database is [`super::change`]'s part.
//!
//! A key can be on a device's list in several ways: directly, through a key group given to the tunnel, through one given to a
//! tunnel group it is in. What is told is a way that came, went or got other accounts, and a key that is another one now under
//! the same name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::authorized_keys::{parse_authorized_keys, parse_public_key, ParsedKey};
use super::platform::is_admin_file;
use crate::access_change::Actor;
use crate::db::device_keys::Entry;
use crate::gateway::event_log::MESSAGE_MAX_CHARS;
use crate::util::{and_so_on, bare_or_quoted, from_to, listed_whole, listed_within, one_line, origins_only, plural, quoted};

/// 哪台裝置上哪把金鑰的哪條路。/ Which way of which key on which device.
type Way = (i64, i64, Option<i64>, Option<i64>);

fn way(e: &Entry) -> Way {
    (e.tunnel_id, e.user_key_id, e.via_group, e.via_tunnel_group)
}

/// 一條路上發生的事。/ What happened to a way.
#[derive(Debug)]
pub enum Move<'a> {
    Came(&'a Entry),
    /// 和這把金鑰還留著的路。/ And the ways this key still has.
    Went(&'a Entry, Vec<&'a Entry>),
    /// 之前、現在。/ Before, now.
    Accounts(&'a Entry, &'a Entry),
    /// 之前、現在。/ Before, now.
    Exchanged(&'a Entry, &'a Entry),
}

/// 前後兩份清單差在哪裡：來的、沒了的、換帳號的、換成另一把的，照這個順序。
/// Where the lists before and after differ: what came, what went, other accounts, another key; in this order.
pub fn moves<'a>(was: &'a [Entry], is: &'a [Entry]) -> Vec<Move<'a>> {
    let by_way = |entries: &'a [Entry]| -> HashMap<Way, &'a Entry> { entries.iter().map(|e| (way(e), e)).collect() };
    let (before, now) = (by_way(was), by_way(is));
    let mut left: HashMap<(i64, i64), Vec<&Entry>> = HashMap::new();
    for e in is {
        left.entry((e.tunnel_id, e.user_key_id)).or_default().push(e);
    }
    let stayed: Vec<(&Entry, &Entry)> = is.iter().filter_map(|e| Some((*before.get(&way(e))?, e))).collect();
    let came = is.iter().filter(|e| !before.contains_key(&way(e))).map(Move::Came);
    let went = was.iter().filter(|e| !now.contains_key(&way(e))).map(|e| Move::Went(e, left.get(&(e.tunnel_id, e.user_key_id)).cloned().unwrap_or_default()));
    let accounts = stayed.iter().filter(|(old, new)| chosen(old) != chosen(new)).map(|(old, new)| Move::Accounts(old, new));
    // 換了一把，它的每條路都換了：一台裝置說一次就好。/ With another key every way of it changed: once for each device is enough.
    let mut told = BTreeSet::new();
    let exchanged = stayed
        .iter()
        .filter(|(old, new)| old.key != new.key && fingerprint(old) != fingerprint(new))
        .filter(|(_, new)| told.insert((new.tunnel_id, new.user_key_id)))
        .map(|(old, new)| Move::Exchanged(old, new));
    came.chain(went).chain(accounts).chain(exchanged).collect()
}

/// 選了哪些帳號：直接加的記編號，群組給的記名稱；都沒有 = 每個允許的帳號。
/// The chosen accounts: a direct entry keeps their ids, a group's grant their names; neither = every allowed account.
type Chosen = (Option<BTreeSet<i64>>, Option<BTreeSet<String>>);

fn chosen(e: &Entry) -> Chosen {
    (e.account_ids().map(BTreeSet::from_iter), e.grant_accounts().map(BTreeSet::from_iter))
}

/// 說這些事要知道名稱的登入帳號。/ The login accounts whose names it takes to tell this.
pub fn logins(moves: &[Move]) -> BTreeSet<i64> {
    let named: Vec<&Entry> = moves
        .iter()
        .flat_map(|m| match m {
            Move::Came(e) => vec![*e],
            Move::Accounts(old, new) => vec![*old, *new],
            Move::Went(..) | Move::Exchanged(..) => vec![],
        })
        .collect();
    named.into_iter().filter_map(Entry::account_ids).flatten().collect()
}

/// 每條通道的日誌要說的話（接在「誰 changed the key list of 哪條通道: 」後面），通常一行，放不下就好幾行；沒有變的通道不在裡面。
/// What each tunnel's log is to say, after "who changed the key list of which tunnel: ": one line as a rule, more when it doesn't fit. A
/// tunnel where nothing changed isn't there.
pub fn lines(moves: &[Move], by: &Actor, logins: &HashMap<i64, String>) -> BTreeMap<i64, Vec<String>> {
    let mut told: BTreeMap<i64, Vec<Part>> = BTreeMap::new();
    for m in moves {
        let (e, what) = match m {
            Move::Came(e) => (e, What::Added { accounts: accounts(&chosen(e), logins), way: through(e) }),
            Move::Went(e, left) => (e, What::Removed { way: through(e), left: left.iter().map(|e| through(e)).collect() }),
            Move::Accounts(old, new) => (new, What::Accounts { way: through(new), change: from_to("", &chosen(old), &chosen(new), |c| accounts(c, logins)).unwrap_or_default() }),
            Move::Exchanged(old, new) => (new, What::Exchanged { change: from_to("", &fingerprint(old), &fingerprint(new), String::clone).unwrap_or_default() }),
        };
        let whose = if by.is(e.user_id) { "their".to_string() } else { format!("{}'s", e.owner_username) };
        let key = if matches!(what, What::Exchanged { .. }) { quoted(&e.name) } else { named(&e.name, &fingerprint(e)) };
        let parts = told.entry(e.tunnel_id).or_default();
        // 要說的一樣的，金鑰放在一起。/ Keys about which the same is said go together.
        match parts.iter_mut().find(|p| p.what == what && p.whose == whose) {
            Some(part) => part.keys.push(key),
            None => parts.push(Part { what, whose, keys: vec![key] }),
        }
    }
    told.into_iter().map(|(tunnel, parts)| (tunnel, packed(parts.iter().map(Part::said)))).collect()
}

/// 日誌的一行有長度上限，超過的部分誰也看不到：放得下的幾段接成一行，放不下的另起一行。留給「誰、哪條通道」600 個字。一段自己也放得下：金鑰最多
/// 1500 個字（[`listed_whole`]），之前和現在的帳號各 [`ACCOUNTS`]，還留著的路說前 [`WAYS`] 條。
/// A line of the log has a length limit, and nobody sees what is beyond it: parts that fit are joined into a line, one that doesn't begins
/// the next. 600 characters are left for who it was and which tunnel. One part alone fits as well: its keys take 1500 characters at most
/// ([`listed_whole`]), the accounts before and now [`ACCOUNTS`] each, and of the ways that are left the first [`WAYS`] are told.
const ROOM: usize = MESSAGE_MAX_CHARS - 600;
const ACCOUNTS: usize = 700;
const WAYS: usize = 5;

fn packed(parts: impl Iterator<Item = String>) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for part in parts {
        match lines.last_mut() {
            Some(line) if line.chars().count().saturating_add(part.chars().count()) < ROOM => {
                line.push_str("; ");
                line.push_str(&part);
            }
            _ => lines.push(part),
        }
    }
    lines
}

#[derive(PartialEq)]
enum What {
    Added { accounts: String, way: Option<Through> },
    /// 直接加的那條路 = `None`。/ The direct way = `None`.
    Removed { way: Option<Through>, left: Vec<Option<Through>> },
    /// `change`：` 之前 → 現在`，前面有一格。/ `change`: ` before → now`, with a space in front.
    Accounts { way: Option<Through>, change: String },
    Exchanged { change: String },
}

/// 經由哪個金鑰群組（給了哪個通道群組）來的，和它怎麼說。編號也要一樣才是同一條路：名稱只差在引號的兩個群組，說起來一模一樣。
/// Through which key group (given to which tunnel group) it came, and how that is told. The same way has the same ids: two groups whose
/// names differ only in their quotation marks are told alike.
#[derive(PartialEq)]
struct Through {
    group: i64,
    folder: Option<i64>,
    said: String,
}

/// 一行裡的一段。/ One part of a line.
struct Part {
    what: What,
    whose: String,
    keys: Vec<String>,
}

impl Part {
    fn said(&self) -> String {
        let one = self.keys.len() == 1;
        let keys = format!("{} {} {}", self.whose, if one { "key" } else { "keys" }, listed_whole(&self.keys));
        let after = |word: &str, way: &Option<Through>| way.as_ref().map(|way| format!("{word} {}", way.said)).unwrap_or_default();
        match &self.what {
            What::Added { accounts, way } => format!("added {keys} for {accounts}{}", after("", way)),
            What::Removed { way, left } => {
                let more = left.len().saturating_sub(WAYS);
                let more = (more > 0).then(|| format!("in {}", plural(more, "other way", "other ways")));
                let left: Vec<String> = left.iter().take(WAYS).map(|way| way.as_ref().map_or_else(|| "directly".to_string(), |way| way.said.clone())).chain(more).collect();
                let still = if left.is_empty() { String::new() } else { format!(", which {} still listed {}", if one { "is" } else { "are" }, and_so_on(&left, "and")) };
                format!("removed {keys}{}{still}", after(" that came", way))
            }
            What::Accounts { way, change } => format!("accounts of {keys}{}{change}", after("", way)),
            What::Exchanged { change } => format!("{keys} is another one now:{change}"),
        }
    }
}

/// 經由什麼來的；直接加的沒有。/ What it came through; nothing for a direct one.
fn through(e: &Entry) -> Option<Through> {
    let given_to = e.tunnel_group_name.as_ref().map(|folder| format!(" given to the tunnel group {}", quoted(folder))).unwrap_or_default();
    let said = format!("through the key group {}{given_to}", quoted(e.group_name.as_deref()?));
    Some(Through { group: e.via_group?, folder: e.via_tunnel_group, said })
}

fn accounts((ids, names): &Chosen, logins: &HashMap<i64, String>) -> String {
    if ids.is_none() && names.is_none() {
        return "every allowed account".into();
    }
    let (known, gone): (Vec<i64>, Vec<i64>) = ids.iter().flatten().partition(|id| logins.contains_key(id));
    let mut said: Vec<String> = known.iter().filter_map(|id| logins.get(id)).chain(names.iter().flatten()).map(|name| bare_or_quoted(name)).collect();
    if !gone.is_empty() {
        said.push(plural(gone.len(), "account that is gone", "accounts that are gone"));
    }
    listed_within(&said, ACCOUNTS)
}

fn fingerprint(e: &Entry) -> String {
    parse_public_key(&e.key).map(|k| k.fingerprint).unwrap_or_default()
}

/// 一把金鑰：名稱和指紋。/ A key: its name and its fingerprint.
fn named(name: &str, fingerprint: &str) -> String {
    if fingerprint.is_empty() { quoted(name) } else { format!("{} ({fingerprint})", quoted(name)) }
}

/// 裝置上的那個金鑰檔。Windows 上管理員的那一個是全部管理員的，不說成某個帳號的。
/// The key file on the device. On Windows the administrators' one is every administrator's, and isn't called one account's.
pub fn the_file(path: &str, account: &str, tunnel: &str) -> String {
    let account = bare_or_quoted(account);
    if is_admin_file(path) {
        format!("the administrators_authorized_keys of {tunnel} (every administrator's; opened as {account})")
    } else {
        format!("the authorized_keys of {account} on {tunnel}")
    }
}

/// 檔案裡這幾行上的金鑰：幾把、哪幾把，照行的順序，好幾行都是同一把的說一次。`known`：Telepy 認得的，bare → (編號, 名稱, 主人)。
/// The keys on these lines of a file: how many, and which, in the order of the lines, one on several of them told once. `known`:
/// those Telepy knows, bare → (id, name, owner).
pub fn on_lines(lines: &[String], known: &HashMap<String, (i64, String, String)>) -> (String, String) {
    let mut seen = BTreeSet::new();
    let keys = lines.iter().flat_map(|l| parse_authorized_keys(l)).filter_map(|l| l.key).filter(|k| seen.insert(k.bare.clone()));
    let said: Vec<String> = keys.map(|k| in_the_file(&k, known.get(&k.bare).map(|(_, name, owner)| (name.as_str(), owner.as_str())))).collect();
    (plural(said.len(), "key", "keys"), listed_whole(&said))
}

/// 檔案裡的一把金鑰。Telepy 認得的說是誰的哪一把，別的照檔案裡的註解（裡面的網址只寫到主機），沒有註解就只有指紋。
/// A key in the file. One Telepy knows is named with its owner, any other by its comment in the file (a web address in it goes no
/// further than its host), and one without a comment by its fingerprint.
fn in_the_file(key: &ParsedKey, known: Option<(&str, &str)>) -> String {
    match known {
        Some((name, owner)) => format!("{owner}'s {}", named(name, &key.fingerprint)),
        None if one_line(&key.comment).is_empty() => key.fingerprint.clone(),
        None => named(&origins_only(&key.comment), &key.fingerprint),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAS: i64 = 10;
    const CAM: i64 = 11;
    const PI: i64 = 21;
    const ROOT: i64 = 22;
    const OTHER_PI: i64 = 24;

    /// 第 `n` 把公鑰。/ The `n`th public key.
    fn public(n: u8) -> String {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        // 只換中間的字，頭尾（種類、長度）照舊。/ Only letters in the middle change; the head (type and length) stays.
        let c = char::from(DIGITS[usize::from(n)]);
        format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9G{c}Jl")
    }

    fn print(n: u8) -> String {
        parse_public_key(&public(n)).unwrap().fingerprint
    }

    /// bob 的第 `n` 把，直接在清單上，每個允許的帳號。/ bob's `n`th key, listed directly, for every allowed account.
    fn key(tunnel: i64, n: u8, name: &str) -> Entry {
        Entry {
            tunnel_id: tunnel,
            user_key_id: i64::from(n),
            user_id: 2,
            owner_username: "bob".into(),
            name: name.into(),
            key: public(n),
            added_by_id: 2,
            created_at: String::new(),
            expires_at: None,
            accounts: None,
            via_group: None,
            group_name: None,
            via_tunnel_group: None,
            tunnel_group_name: None,
            account_names: None,
            owner_active: true,
        }
    }

    fn only(e: Entry, accounts: &[i64]) -> Entry {
        Entry { accounts: Some(serde_json::to_string(accounts).unwrap()), ..e }
    }

    /// 同一把，經由金鑰群組（和通道的資料夾）來的。/ The same one, through a key group (and the tunnel's folder).
    fn via(e: Entry, group: (i64, &str), folder: Option<&str>, accounts: Option<&[&str]>) -> Entry {
        Entry {
            via_group: Some(group.0),
            group_name: Some(group.1.into()),
            via_tunnel_group: folder.map(|_| 6),
            tunnel_group_name: folder.map(Into::into),
            account_names: accounts.map(|names| serde_json::to_string(names).unwrap()),
            ..e
        }
    }

    fn told(was: &[Entry], is: &[Entry], by: &Actor) -> Vec<(i64, String)> {
        let moves = moves(was, is);
        let names: HashMap<i64, String> = [(PI, "pi"), (ROOT, "root"), (OTHER_PI, "pi")].map(|(id, name)| (id, name.to_string())).into();
        let known = logins(&moves).into_iter().filter_map(|id| Some((id, names.get(&id)?.clone()))).collect();
        lines(&moves, by, &known).into_iter().flat_map(|(tunnel, lines)| lines.into_iter().map(move |line| (tunnel, line))).collect()
    }

    #[test]
    fn each_way_that_came_went_or_changed_is_told_once() {
        let (bob, nat, telepy) = (Actor::web(2, "bob"), Actor::web(1, "nat"), Actor::time());
        let (work, spare) = ((5, "work"), (7, "spare"));
        let (l, p) = (format!("\"laptop\" ({})", print(1)), format!("\"phone\" ({})", print(2)));
        let (laptop, phone) = (|| key(NAS, 1, "laptop"), || key(NAS, 2, "phone"));
        let carols = || Entry { user_id: 3, owner_username: "carol".into(), ..phone() };
        let (all, group, folder) = ("for every allowed account", r#"through the key group "work""#, r#"through the key group "work" given to the tunnel group "home""#);
        let nas = |what: String| vec![(NAS, what)];
        let cases: Vec<(&str, Vec<Entry>, Vec<Entry>, &Actor, Vec<(i64, String)>)> = vec![
            ("nothing", vec![], vec![], &bob, vec![]),
            ("the same, in another order", vec![laptop(), phone()], vec![phone(), laptop()], &bob, vec![]),
            ("a new name, another end", vec![laptop()], vec![Entry { name: "mbp".into(), expires_at: Some("2099-01-01 00:00:00.000000".into()), ..laptop() }], &bob, vec![]),
            ("the accounts in another order", vec![only(laptop(), &[PI, ROOT])], vec![only(laptop(), &[ROOT, PI])], &bob, vec![]),
            ("another comment", vec![laptop()], vec![Entry { key: format!("{} me@home", public(1)), ..laptop() }], &bob, vec![]),
            ("two keys, one for some accounts", vec![], vec![laptop(), only(phone(), &[PI, ROOT])], &bob, nas(format!("added their key {l} {all}; added their key {p} for pi, root"))),
            ("keys of two people", vec![], vec![laptop(), carols()], &nat, nas(format!("added bob's key {l} {all}; added carol's key {p} {all}"))),
            ("one of them by its owner", vec![laptop(), carols()], vec![], &bob, nas(format!("removed their key {l}; removed carol's key {p}"))),
            ("by nobody in particular", vec![laptop()], vec![], &telepy, nas(format!("removed bob's key {l}"))),
            ("on two devices", vec![laptop()], vec![key(CAM, 1, "laptop")], &bob, vec![(NAS, format!("removed their key {l}")), (CAM, format!("added their key {l} {all}"))]),
            (
                "two ways at once",
                vec![],
                vec![laptop(), via(laptop(), work, None, Some(&["pi", "deploy user"])), via(laptop(), work, Some("home"), None)],
                &bob,
                nas(format!("added their key {l} {all}; added their key {l} for \"deploy user\", pi {group}; added their key {l} {all} {folder}")),
            ),
            (
                "gone one way, still there by two others",
                vec![laptop(), via(laptop(), work, None, None), via(laptop(), spare, None, None)],
                vec![laptop(), via(laptop(), spare, None, None)],
                &bob,
                nas(format!("removed their key {l} that came {group}, which is still listed directly and through the key group \"spare\"")),
            ),
            (
                "two gone, one of them still there",
                vec![laptop(), phone(), via(phone(), work, None, None)],
                vec![via(phone(), work, None, None)],
                &bob,
                nas(format!("removed their key {l}; removed their key {p}, which is still listed {group}")),
            ),
            ("accounts, by a group's way", vec![via(laptop(), work, Some("home"), Some(&["pi"]))], vec![via(laptop(), work, Some("home"), None)], &nat, nas(format!("accounts of bob's key {l} {folder} pi → every allowed account"))),
            // 兩個帳號可能同名：比的是編號。/ Two accounts may have one name: the ids are compared.
            ("another account of the same name", vec![only(laptop(), &[PI])], vec![only(laptop(), &[OTHER_PI])], &bob, nas(format!("accounts of their key {l} changed (pi)"))),
            ("accounts that are gone", vec![only(laptop(), &[98, PI, 99])], vec![only(laptop(), &[99])], &bob, nas(format!("accounts of their key {l} pi, 2 accounts that are gone → 1 account that is gone"))),
            (
                "another key, by two ways, and gone by a third",
                vec![laptop(), via(laptop(), work, None, None), via(laptop(), spare, None, None)],
                vec![laptop(), via(laptop(), work, None, None)].into_iter().map(|e| Entry { key: public(3), ..e }).collect(),
                &bob,
                nas(format!("removed their key {l} that came through the key group \"spare\", which is still listed directly and {group}; their key \"laptop\" is another one now: {} → {}", print(1), print(3))),
            ),
            // 名稱只差在引號的兩個群組寫出來一樣，還是兩條路。/ Two groups whose names differ in their quotation marks are written alike, and are two ways all the same.
            (
                "two ways that read alike",
                vec![],
                vec![via(laptop(), (5, "night \"shift\""), None, None), via(laptop(), (7, "night 'shift'"), None, None)],
                &bob,
                nas([1, 2].map(|_| format!("added their key {l} {all} through the key group \"night 'shift'\"")).join("; ")),
            ),
            ("a key that can't be read", vec![], vec![Entry { key: "nonsense".into(), ..laptop() }], &bob, nas(format!("added their key \"laptop\" {all}"))),
            ("names that would go on by themselves", vec![], vec![via(Entry { name: "a\"; removed\nall".into(), ..laptop() }, (5, "w\" x"), None, None)], &bob, nas(format!("added their key \"a'; removed all\" ({}) {all} through the key group \"w' x\"", print(1)))),
        ];
        for (what, was, is, by, want) in cases {
            assert_eq!(told(&was, &is, by), want, "{what}");
        }
    }

    /// 一次加很多把：說得完的都說，太多就說還有幾把，後面的話不會被擠掉。/ Many at once: as many as fit are named, then how many more, and what follows isn't pushed out.
    #[test]
    fn a_long_run_of_keys_leaves_room_for_the_rest() {
        let many: Vec<Entry> = (0..60).map(|n| via(key(NAS, n, &format!("key {n} {}", "x".repeat(40))), (5, "work"), None, None)).collect();
        let line = &told(&[], &many, &Actor::web(2, "bob"))[0].1;
        assert!(line.starts_with("added their keys \"key 0 x") && line.ends_with(" more for every allowed account through the key group \"work\""), "{line}");
        assert!(line.chars().count() < 1700, "{}", line.chars().count());
    }

    /// 一個群組直接給了這條通道、也給了它的資料夾，二十把金鑰換成另外二十把：一行說不完就說兩行，一把也不少。
    /// A group given to the tunnel and to its folder as well, and its twenty keys exchanged for twenty others: what one line can't hold takes
    /// two, and no key is missing.
    #[test]
    fn what_one_line_cannot_hold_goes_on_in_the_next() {
        let both_ways = |n: u8| [None, Some("home")].map(|folder| via(key(NAS, n, &format!("key {n}")), (5, "work"), folder, None));
        let (was, is): (Vec<Entry>, Vec<Entry>) = ((0..20).flat_map(both_ways).collect(), (20..40).flat_map(both_ways).collect());
        let told = told(&was, &is, &Actor::web(2, "bob"));
        assert_eq!(told.len(), 2);
        assert!(told.iter().all(|(tunnel, line)| *tunnel == NAS && line.chars().count() < ROOM && !line.contains(" more")), "{told:?}");
        for n in 0..40 {
            assert_eq!(told.iter().map(|(_, line)| line.matches(&print(n)).count()).sum::<usize>(), 2, "key {n}, by both ways");
        }
    }

    /// 一段自己也不會比一行長：二十把金鑰從一長串帳號換成另一長串；一把金鑰還有幾十條路。
    /// One part alone is never longer than a line: twenty keys go from one long run of accounts to another; a key still has dozens of ways.
    #[test]
    fn one_part_is_never_longer_than_a_line() {
        let long = |what: &str, n: i64| format!("{what} {n} {}", "x".repeat(60));
        let with = |accounts: &str| -> Vec<Entry> {
            let names: Vec<String> = (0..40).map(|n| long(accounts, n)).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            (0..20).map(|n| via(key(NAS, n, &long("key", n.into())), (5, &long("work", 5)), Some(&long("home", 6)), Some(&names))).collect()
        };
        let ways: Vec<Entry> = (0..40).map(|n| via(key(NAS, 1, "laptop"), (n, &long("group", n)), None, None)).collect();
        for (what, was, is, end) in [("accounts", with("old"), with("new"), " more"), ("ways", ways.clone(), ways[1..].to_vec(), " and in 34 other ways")] {
            let told = told(&was, &is, &Actor::web(2, "bob"));
            assert_eq!(told.len(), 1, "{what}");
            assert!(told[0].1.chars().count() < ROOM && told[0].1.ends_with(end), "{what}: {} characters, {}", told[0].1.chars().count(), told[0].1);
        }
    }

    #[test]
    fn a_key_in_a_file_is_named_by_what_is_known_of_it() {
        let named = |comment: &str| parse_public_key(&format!("{} {comment}", public(1))).unwrap();
        let print = print(1);
        let cases = [
            ("a key of somebody's", named("old@mac"), Some(("laptop", "bob")), format!("bob's \"laptop\" ({print})")),
            ("one nobody knows", named("old@mac"), None, format!("\"old@mac\" ({print})")),
            ("without a comment", named(""), None, print.clone()),
            ("a comment nobody can see", named("\u{200b}"), None, print.clone()),
            // 網址只寫到主機：路徑和參數裡可能有金鑰。/ An address goes no further than its host: there may be a key in its path or query.
            ("a web address for a comment", named("https://ci.example.org/job/7?token=abc"), None, format!("\"https://ci.example.org/…\" ({print})")),
        ];
        for (what, key, known, want) in cases {
            assert_eq!(in_the_file(&key, known), want, "{what}");
        }
        // 同一把在好幾行上說一次；`options` 不影響是哪一把。/ One key on several lines is told once, whatever options they have.
        let lines = [format!("{} old@mac", public(2)), format!("no-pty {} here", public(1)), format!("{} again", public(1))];
        let known = [(parse_public_key(&public(1)).unwrap().bare, (7, "laptop".to_string(), "bob".to_string()))].into();
        assert_eq!(on_lines(&lines, &known), ("2 keys".to_string(), format!("\"old@mac\" ({}), bob's \"laptop\" ({print})", self::print(2))));
        assert_eq!(on_lines(&lines[1..], &known).0, "1 key");
        assert_eq!(the_file("/home/pi/.ssh/authorized_keys", "pi", "nas"), "the authorized_keys of pi on nas");
        assert_eq!(the_file("C:/ProgramData/ssh/administrators_authorized_keys", "ops team", "winbox"), "the administrators_authorized_keys of winbox (every administrator's; opened as \"ops team\")");
    }
}
