//! 名稱說的是誰。app 只會打名稱，不會看著清單挑，所以一字不差才算；有第二個人叫得一樣、或只差大小寫，就請人來挑。
//! Whom a name means. An app types names and doesn't pick from a list, so only one to the letter counts; where a second one is called the
//! same, or differs by case only, a person has to pick.

use std::collections::{BTreeMap, BTreeSet};

/// `who` 說的是一個人還是一個群組；找不到的時候不會改當成另一種。/ Whether `who` means a person or a group; one that isn't found is never taken for the other kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Whom<'a> {
    Person(&'a str),
    Group(&'a str),
}

/// 前面有這個，說的就是群組。/ With this in front, a group is meant.
const GROUP: &str = "group:";

impl<'a> Whom<'a> {
    pub fn read(who: &'a str) -> Whom<'a> {
        who.strip_prefix(GROUP).map_or(Whom::Person(who), Whom::Group)
    }
}

/// 為什麼不是剛好一個。/ Why it isn't exactly one.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Miss {
    /// 沒有叫這個的；`near` = 像的，最多三個。/ Nobody is called that; `near` = those like it, three at most.
    Unknown { near: Vec<String> },
    /// 不看大小寫的話不只一個。/ More than one, when case doesn't count.
    OnlyByCase,
    /// 一字不差地說，也不只一個。/ To the letter, and still more than one.
    Twice,
}

/// 最長的名稱（帳號 150 字）；更長的不可能是誰，也不拿去比像不像。/ The longest name there is (an account's 150 characters); anything longer is nobody, and isn't compared either.
pub(super) const LONGEST: usize = 150;

/// 叫這個名字的那一個；同一個編號列兩次算一個。/ The one with this name; the same id listed twice is one.
pub(super) fn one<'a, T>(wanted: &str, all: &'a [T], name: impl Fn(&T) -> &str, id: impl Fn(&T) -> i64) -> Result<&'a T, Miss> {
    let lower = wanted.to_lowercase();
    let mut seen = BTreeSet::new();
    let but_for_case: Vec<&T> = all.iter().filter(|one| name(one).to_lowercase() == lower && seen.insert(id(one))).collect();
    let exactly: Vec<&T> = but_for_case.iter().copied().filter(|one| name(one) == wanted).collect();
    match (exactly.as_slice(), but_for_case.len()) {
        ([one], 1) => Ok(one),
        ([_, _, ..], _) => Err(Miss::Twice),
        (_, 2..) => Err(Miss::OnlyByCase),
        _ => Err(Miss::Unknown { near: near(&lower, all.iter().map(name)) }),
    }
}

/// `text` 說的是哪一個群組：`group:ops`，或就寫 `ops`。前面的 `group:` 一律只是「這是群組」，拿掉才是名稱。也有自己就叫「group:ops」的（不看大小寫）：只有那一個、沒有 `ops`
/// 的話不會改當成它，只當成像的名稱；兩種讀法合起來不只一個，就由人來挑。
/// Which group `text` means: `group:ops`, or just `ops`. A `group:` in front only says that it is a group; the name is what follows. One may itself be called "group:ops" (whatever its case): when it is the only one and there is no `ops`, it isn't taken for it, only told as a name like it; when both readings together leave more than one, a person picks.
pub(super) fn group<'a, T>(text: &str, all: &'a [T], name: impl Fn(&T) -> &str, id: impl Fn(&T) -> i64) -> Result<&'a T, Miss> {
    let Some(short) = text.strip_prefix(GROUP) else { return one(text, all, &name, &id) };
    let lower = text.to_lowercase();
    let itself: BTreeMap<i64, &str> = all.iter().filter(|one| name(one).to_lowercase() == lower).map(|one| (id(one), name(one))).collect();
    match (one(short, all, &name, &id), itself.into_values().collect::<Vec<_>>().as_slice()) {
        (found, []) => found,
        (Err(Miss::Unknown { near }), [only]) => Err(Miss::Unknown { near: near.into_iter().filter(|name| name != only).take(2).chain([only.to_string()]).collect() }),
        _ => Err(Miss::Twice),
    }
}

/// 像的名稱，最像的在前，最多三個；挑法跟 `telepy` 一樣（`src/cli/src/target.rs` 的 `alike`）。
/// The names like it, the closest first, three at most; picked as `telepy` does (`alike` in `src/cli/src/target.rs`).
fn near<'a>(wanted: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let letters = wanted.chars().count();
    if letters > LONGEST {
        return Vec::new();
    }
    let score = |name: &str| {
        let name = name.to_lowercase();
        // 一部分（至少三個字）也算。/ A part of the name counts too (three letters at least).
        let part = if letters >= 3 && name.contains(wanted) { 0.8 } else { 0.0 };
        strsim::normalized_damerau_levenshtein(wanted, &name).max(part)
    };
    let mut scored: Vec<(f64, &str)> = names.map(|name| (score(name), name)).filter(|(score, _)| *score >= 0.6).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    scored.dedup_by(|a, b| a.1 == b.1);
    scored.into_iter().take(3).map(|(_, name)| name.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(wanted: &str, all: &[(i64, &str)]) -> Result<i64, Miss> {
        one(wanted, all, |p| p.1, |p| p.0).map(|p| p.0)
    }
    fn unknown(near: &[&str]) -> Result<i64, Miss> {
        Err(Miss::Unknown { near: near.iter().map(|n| n.to_string()).collect() })
    }

    #[test]
    fn a_name_means_somebody_only_to_the_letter() {
        let people = [(1, "alice"), (2, "bob"), (3, "bobby"), (4, "Carol"), (5, "carol"), (6, "dave"), (7, "林小明"), (8, "deploy-bot")];
        let nodes = [(1, "node-1"), (2, "node-2"), (3, "node-3"), (4, "node-4")];
        let groups = [(31, "ops"), (31, "ops"), (32, "leads"), (33, "leads"), (34, "night"), (35, "night")];
        let long = "a".repeat(100_000);
        for (what, all, wanted, want) in [
            ("to the letter", &people[..], "bob", Ok(2)),
            ("in another case", &people, "Bob", unknown(&["bob", "bobby"])),
            ("two that differ by case, and one of them is right", &people, "carol", Err(Miss::OnlyByCase)),
            ("two that differ by case, and neither is right", &people, "CAROL", Err(Miss::OnlyByCase)),
            ("nearly, the closest first", &people, "boby", unknown(&["bobby", "bob"])),
            ("half like it", &people, "dan", unknown(&[])),
            ("three letters of it", &people, "dep", unknown(&["deploy-bot"])),
            ("two letters of it", &people, "de", unknown(&[])),
            ("a blank in front", &people, " bob", unknown(&["bob"])),
            ("not in latin letters", &people, "林小明", Ok(7)),
            ("a part of such a name", &people, "小明", unknown(&["林小明"])),
            ("nobody like it", &people, "zoe", unknown(&[])),
            ("no name", &people, "", unknown(&[])),
            ("longer than any name", &people, long.as_str(), unknown(&[])),
            ("three at most", &nodes, "node-", unknown(&["node-1", "node-2", "node-3"])),
            ("the same one listed twice", &groups, "ops", Ok(31)),
            ("two of one name", &groups, "leads", Err(Miss::Twice)),
            ("two of one name, nearly", &groups, "nigh", unknown(&["night"])),
            ("there is nobody", &[], "bob", unknown(&[])),
        ] {
            assert_eq!(found(wanted, all), want, "{what}");
        }
    }

    /// 群組自己的名稱也可以是 `group:` 開頭，但前面寫的 `group:` 一律不算名稱：只有那一個的時候也不會改當成它（這裡看的可能只是一條通道的群組，真正的 `ops` 在別條），只說是不是要它；兩個都在，就不替人決定。
    /// A group's own name may begin with `group:` too, but a `group:` in front is never read as part of a name: with only that one there it isn't taken for it either (these may be one tunnel's groups only, with the real `ops` on another), it is only asked whether they mean it; with both there, that isn't decided for the person.
    #[test]
    fn a_group_can_itself_be_called_group_something() {
        let (plain, both) = ([(31, "ops"), (32, "Night")], [(31, "ops"), (33, "group:ops")]);
        let by_case = [(31, "ops"), (34, "Ops"), (33, "group:ops")];
        let twins = [(31, "ops"), (33, "group:ops"), (37, "group:ops")];
        let near = |names: &[&str]| Err(Miss::Unknown { near: names.iter().map(|n| n.to_string()).collect() });
        for (text, all, want) in [
            ("ops", &plain[..], Ok(31)),
            ("group:ops", &plain, Ok(31)),
            ("group:group:ops", &plain, near(&[])),
            ("group:opps", &plain, near(&["ops"])),
            ("group:night", &plain, near(&["Night"])),
            ("ops", &both, Ok(31)),
            ("group:ops", &both, Err(Miss::Twice)),
            ("group:group:ops", &both, Ok(33)),
            ("group:ops", &both[1..], near(&["group:ops"])),
            ("group:db", &[(36, "group:db")], near(&["group:db"])),
            ("group:ops", &by_case, Err(Miss::Twice)),
            ("group:Ops", &by_case[..2], Err(Miss::OnlyByCase)),
            ("group:", &both, near(&[])),
            // 自己就叫這個的不只一個（一個是自己建的，一個是管理員維護的），或只差大小寫：都由人來挑。/ More than one is itself called that (one somebody made, one kept by the admins), or one that differs by case only: a person picks.
            ("group:ops", &twins, Err(Miss::Twice)),
            ("group:ops", &twins[1..], Err(Miss::Twice)),
            ("group:ops", &[(31, "ops"), (38, "group:Ops")], Err(Miss::Twice)),
            ("group:ops", &[(38, "group:Ops")], near(&["group:Ops"])),
            // 兩種讀法都只差大小寫：兩個都問。/ Both readings differ by case only: both are asked about.
            ("group:ops", &[(31, "Ops"), (38, "group:Ops")], near(&["Ops", "group:Ops"])),
            ("group:db", &[(31, "db1"), (32, "db2"), (33, "db3"), (36, "group:db")], near(&["db1", "db2", "group:db"])),
            ("group:Ops", &[(31, "Ops"), (33, "group:ops")], Err(Miss::Twice)),
            ("group:ops", &[(33, "group:ops"), (33, "group:ops")], near(&["group:ops"])),
        ] {
            assert_eq!(group(text, all, |g| g.1, |g| g.0).map(|g| g.0), want, "{text} among {all:?}");
        }
    }

    #[test]
    fn a_group_is_said_to_be_one() {
        for (who, want) in [("bob", Whom::Person("bob")), ("group:ops", Whom::Group("ops")), ("group:", Whom::Group("")), ("group:group:x", Whom::Group("group:x")), ("Group:ops", Whom::Person("Group:ops")), ("ops", Whom::Person("ops"))] {
            assert_eq!(Whom::read(who), want, "{who}");
        }
    }
}
