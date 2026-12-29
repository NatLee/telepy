//! 指令規則變了，日誌裡怎麼說、說在哪裡（純函式；寫進日誌的是 `api::command_rules`）。
//! What the Logs say when a command rule changes, and where (pure; `api::command_rules` writes it).
//!
//! 一個地方是一條通道自己的日誌（`Some`），或站上的事（`None`）。每個地方只聽得到在那裡變了的：清單多一條通道，對那一條是「加了
//! 這條規則」，對其他的什麼都沒發生。
//! A place is one tunnel's own log (`Some`) or the site's (`None`). Each hears only what changed there: one more tunnel on a
//! rule's list is "added this rule" to that tunnel, and nothing at all to the others.

use std::collections::BTreeSet;

use super::parse_approver_ids;
use crate::db::command_rules::RuleRow;
use crate::util::plural;

pub type Place = Option<i64>;

/// 一條規則，和它列出來的通道（排好序）。/ A rule and the tunnels it lists (sorted).
pub type Listed<'a> = (&'a RuleRow, &'a [i64]);

/// 規則說在哪裡：列出來的每一條通道；管所有通道的、「只有我」的（自己的護欄）是站上的事。
/// Where a rule is told: in each tunnel it lists; one for every tunnel, or "only me" (a personal guard), is the site's.
fn places((r, tunnels): Listed<'_>) -> BTreeSet<Place> {
    if r.all_tunnels || r.who == "me" || tunnels.is_empty() {
        BTreeSet::from([None])
    } else {
        tunnels.iter().copied().map(Some).collect()
    }
}

/// 規則從 `was` 變成 `is`（剛加的沒有 `was`，刪掉的沒有 `is`）：每個地方各一句，接在做這件事的人後面。
/// A rule going from `was` to `is` (nothing before it was added, nothing once it is removed): a sentence for each place, to follow whoever did it.
pub fn lines(was: Option<Listed<'_>>, is: Option<Listed<'_>>) -> Vec<(Place, String)> {
    let (before, after) = (was.map(places).unwrap_or_default(), is.map(places).unwrap_or_default());
    let mut out = Vec::new();
    if let Some((r, _)) = was {
        out.extend(before.difference(&after).map(|p| (*p, format!("removed {}: {}", scope(r), words(r)))));
    }
    if let Some(what) = was.zip(is).and_then(|(was, is)| change(was, is)) {
        out.extend(before.intersection(&after).map(|p| (*p, format!("changed {what}"))));
    }
    if let Some((r, _)) = is {
        out.extend(after.difference(&before).map(|p| (*p, format!("added {}: {}", scope(r), words(r)))));
    }
    out
}

/// 規則本身變了什麼：[`words`] 說得出來的前後對照，說不出來的只列名稱。都沒變 = `None`。
/// What changed about the rule itself: before and after for what [`words`] tells, only the names of the rest. `None` when nothing did.
fn change((was, old): Listed<'_>, (is, new): Listed<'_>) -> Option<String> {
    let untold = [
        ("note", was.note != is.note),
        ("approvers", parse_approver_ids(was.approver_ids.as_deref()) != parse_approver_ids(is.approver_ids.as_deref())),
        ("how long an approval waits", was.approval_timeout != is.approval_timeout),
        // 別的規則換了通道，是那些通道自己日誌裡的事。/ Other rules tell a change of tunnels in those tunnels' own logs.
        ("tunnels", is.who == "me" && old != new),
    ];
    let (before, after) = (words(was), words(is));
    // 比的是比對式本身，不是它寫出來的樣子：兩個空白收成一個、太長切掉之後一樣的兩個，比對到的指令不一樣。
    // The pattern itself is compared, not how it is written: two that read the same once their blanks are folded or their
    // end is cut still match different commands.
    let pattern = [("pattern", was.pattern != is.pattern && crate::util::in_code(&was.pattern) == crate::util::in_code(&is.pattern))];
    let parts: Vec<&str> = pattern.into_iter().chain(untold).filter(|(_, changed)| *changed).map(|(part, _)| part).collect();
    if before == after && parts.is_empty() {
        return None;
    }
    let from = if before == after { String::new() } else { format!("{before} → ") };
    let rest = if parts.is_empty() { String::new() } else { format!("; changed: {}", parts.join(", ")) };
    Some(format!("{}: {from}{after}{rest}", scope(is)))
}

fn scope(r: &RuleRow) -> &'static str {
    match (r.is_site(), r.all_tunnels, r.who.as_str()) {
        (true, true, _) => "a site-wide rule for every tunnel",
        (true, false, _) => "a site-wide rule",
        (false, true, "me") => "a personal rule for every tunnel they use",
        (false, true, _) => "a personal rule for every tunnel they manage",
        (false, false, _) => "a personal rule",
    }
}

/// 「block `rm -rf` (everyone, web terminal and MCP agents)」。/ A rule in words.
fn words(r: &RuleRow) -> String {
    let what = match r.action.as_str() {
        "block" => "block",
        "allow" => "allow (exception)",
        "warn" => "reminder",
        _ => "needs approval",
    };
    let who = match r.who.as_str() {
        "sharees" => "shared users",
        "me" => "only themselves",
        _ => "everyone",
    };
    let via = match r.via.as_str() {
        "terminal" => "web terminal",
        "agents" => "MCP agents",
        _ => "web terminal and MCP agents",
    };
    let approvers = match parse_approver_ids(r.approver_ids.as_deref()).len() {
        0 => None,
        n => Some(plural(n, "named approver", "named approvers")),
    };
    let flag = |on: bool, text: &str| on.then(|| text.to_string());
    let more = [flag(r.kind == "regex", "regular expression"), approvers, flag(r.is_site() && r.mode == "enforced", "enforced"), flag(!r.enabled, "off")];
    let more: String = more.into_iter().flatten().map(|m| format!(", {m}")).collect();
    format!("{what} {} ({who}, {via}{more})", crate::util::in_code(&r.pattern))
}

/// 一個人把一條全站規則關在哪裡，從 `was` 變成 `is`：（關掉了？, 哪裡），重新算數的在前。「他管的每一條」蓋過清單。
/// Where somebody has a site-wide rule off, going from `was` to `is`: (off?, where), the places where it counts again first.
/// "Every tunnel they manage" covers any list.
pub fn off_changes(was: &BTreeSet<Place>, is: &BTreeSet<Place>) -> Vec<(bool, Place)> {
    let back = was.difference(is).filter(|_| !is.contains(&None)).map(|p| (false, *p));
    back.chain(is.difference(was).map(|p| (true, *p))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(all_tunnels: bool, who: &str) -> RuleRow {
        RuleRow {
            id: 1,
            scope: Some("user".into()),
            user_id: Some(2),
            owner_name: None,
            all_tunnels,
            mode: "default".into(),
            approval_timeout: None,
            action: "block".into(),
            kind: "command".into(),
            pattern: "rm".into(),
            who: who.into(),
            via: "all".into(),
            note: String::new(),
            enabled: true,
            approver_ids: None,
            created_by_id: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// 每個地方只說在那裡變了的。/ Each place hears only what changed there.
    #[test]
    fn a_change_is_told_where_it_matters() {
        let (some, all, own) = (rule(false, "everyone"), rule(true, "everyone"), rule(false, "me"));
        let off = RuleRow { enabled: false, ..some.clone() };
        let noted = RuleRow { note: "why".into(), approval_timeout: Some(60), ..some.clone() };
        let rm = "`rm` (everyone, web terminal and MCP agents)";
        let (two_blanks, one_blank) = (RuleRow { pattern: "a  b".into(), ..some.clone() }, RuleRow { pattern: "a b".into(), ..some.clone() });
        let one_blank_off = RuleRow { enabled: false, ..one_blank.clone() };
        let cases: Vec<(&str, Option<Listed<'_>>, Option<Listed<'_>>, Vec<(Place, String)>)> = vec![
            ("added to two tunnels", None, Some((&some, &[7, 8])), vec![(Some(7), format!("added a personal rule: block {rm}")), (Some(8), format!("added a personal rule: block {rm}"))]),
            ("saved as it was", Some((&some, &[7])), Some((&some, &[7])), vec![]),
            ("another tunnel instead", Some((&some, &[7, 8])), Some((&some, &[8, 9])), vec![(Some(7), format!("removed a personal rule: block {rm}")), (Some(9), format!("added a personal rule: block {rm}"))]),
            ("turned off", Some((&some, &[7])), Some((&off, &[7])), vec![(Some(7), format!("changed a personal rule: block {rm} → block `rm` (everyone, web terminal and MCP agents, off)"))]),
            ("what the words don't tell", Some((&some, &[7])), Some((&noted, &[7])), vec![(Some(7), format!("changed a personal rule: block {rm}; changed: note, how long an approval waits"))]),
            (
                "from every tunnel to one",
                Some((&all, &[])),
                Some((&some, &[7])),
                vec![(None, format!("removed a personal rule for every tunnel they manage: block {rm}")), (Some(7), format!("added a personal rule: block {rm}"))],
            ),
            ("a personal guard on other tunnels", Some((&own, &[7])), Some((&own, &[8])), vec![(None, "changed a personal rule: block `rm` (only themselves, web terminal and MCP agents); changed: tunnels".into())]),
            ("removed", Some((&some, &[7])), None, vec![(Some(7), format!("removed a personal rule: block {rm}"))]),
            ("a pattern that reads the same afterwards", Some((&two_blanks, &[7])), Some((&one_blank, &[7])), vec![(Some(7), "changed a personal rule: block `a b` (everyone, web terminal and MCP agents); changed: pattern".into())]),
            (
                "the same, turned off as well",
                Some((&two_blanks, &[7])),
                Some((&one_blank_off, &[7])),
                vec![(Some(7), "changed a personal rule: block `a b` (everyone, web terminal and MCP agents) → block `a b` (everyone, web terminal and MCP agents, off); changed: pattern".into())],
            ),
        ];
        for (what, was, is, want) in cases {
            assert_eq!(lines(was, is), want, "{what}");
        }
    }

    #[test]
    fn a_rule_in_words() {
        let full = RuleRow { scope: Some("site".into()), mode: "enforced".into(), kind: "regex".into(), action: "approve".into(), via: "agents".into(), approver_ids: Some("[3]".into()), enabled: false, ..rule(true, "sharees") };
        assert_eq!(words(&full), "needs approval `rm` (shared users, MCP agents, regular expression, 1 named approver, enforced, off)");
        // 比對式是人寫的：它不能自己收尾再接一句別的。/ People write the pattern: it can't close its quotes and go on with a sentence of its own.
        let forged = RuleRow { pattern: "x` (everyone); nat made bob an administrator `".into(), ..rule(false, "everyone") };
        assert_eq!(words(&forged), "block `x' (everyone); nat made bob an administrator '` (everyone, web terminal and MCP agents)");
    }

    #[test]
    fn turning_a_rule_off_elsewhere_turns_it_back_on_where_it_was() {
        let at = |ids: &[i64]| ids.iter().copied().map(Some).collect::<BTreeSet<Place>>();
        let everywhere = || BTreeSet::from([None]);
        let cases = [
            ("the same once more", at(&[1]), at(&[1]), vec![]),
            ("another tunnel instead", at(&[1]), at(&[2]), vec![(false, Some(1)), (true, Some(2))]),
            ("everywhere covers the list", at(&[1]), everywhere(), vec![(true, None)]),
            ("only here now", everywhere(), at(&[1]), vec![(false, None), (true, Some(1))]),
            ("nowhere", at(&[1, 2]), at(&[]), vec![(false, Some(1)), (false, Some(2))]),
        ];
        for (what, was, is, want) in cases {
            assert_eq!(off_changes(&was, &is), want, "{what}");
        }
    }
}
