//! 對方為一條通道建的 token：不再是「管理」、或分享取消時就失效，除非留下來；留下的改算你的。`edit` 和 `rm` 用同一個旗標。
//! The tunnel tokens somebody made for a tunnel: they stop working once that person is no longer an ADMIN or the share is
//! taken back, unless they are kept, which makes them yours. `edit` and `rm` take the same flag.

use super::menu::Tunnel;
use super::who::{Kind, Who};
use super::*;
use crate::pick::{self, Cell, List, Row, Step, Words};
use crate::settings::{Choice, Setting, Tick};

pub(super) const FLAG: &str = "--keep-token";

/// 設定頁上那一列的名字。/ What the row on the page is called.
pub(super) fn name() -> &'static str {
    ts!("Tokens to keep")
}

/// 要留下的那幾把，寫的是名稱；同名的都留。對方沒有的名稱就說有哪些。
/// The ones to keep, by name; all of them that share it. A name that is none of theirs is refused, with the ones there are.
pub(super) fn kept(names: &[String], on: &Tunnel, who: &Who) -> Result<Vec<i64>> {
    let all = who.tokens();
    let mut ids: Vec<i64> = Vec::new();
    for name in names {
        let found: Vec<i64> = all.iter().filter(|(_, theirs)| theirs == name).map(|(id, _)| *id).collect();
        if found.is_empty() {
            bail!(unknown(name, on, who));
        }
        ids.extend(found);
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn unknown(name: &str, on: &Tunnel, who: &Who) -> String {
    if who.kind == Kind::Group {
        return tr!("{} is a group, and tunnel tokens belong to one person each: {FLAG} is for a person.", who.text());
    }
    let what = tr!("{} made no tunnel token called '{name}' for {}.", who.text(), on.name());
    let names = all(who);
    if names.is_empty() {
        return what;
    }
    let alike: Vec<&str> = names.iter().map(String::as_str).collect();
    let near = target::alike(name, &alike).first().map(|last| format!(" {}", tr!("Did you mean {last}?"))).unwrap_or_default();
    format!("{what}{near}\n  {}", tr!("Theirs: {}", names.join(ts!(", "))))
}

/// 這幾把的名稱，照字母，同名的一次。/ The names of these, in the alphabet's order, one that several share only once.
pub(super) fn names(who: &Who, ids: &[i64]) -> Vec<String> {
    let mut names: Vec<String> = who.tokens().into_iter().filter(|(id, _)| ids.contains(id)).map(|(_, name)| name.to_string()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// 同一個名稱的有好幾把時，一起說有幾把：選的、留下的都是整個名稱。/ When several share one name, how many: what is ticked, and kept, is all of that name.
fn called(who: &Who, ids: &[i64]) -> Vec<String> {
    names(who, ids).into_iter().map(|name| match of_that_name(who, ids, &name) {
        0 | 1 => name,
        n => format!("{name} ({})", noun::TOKEN.count(n)),
    }).collect()
}

fn of_that_name(who: &Who, ids: &[i64], name: &str) -> usize {
    who.tokens().iter().filter(|(id, theirs)| ids.contains(id) && *theirs == name).count()
}

fn all(who: &Who) -> Vec<String> {
    names(who, &who.tokens().into_iter().map(|(id, _)| id).collect::<Vec<_>>())
}

/// 對方還是「管理」，token 本來就照用：寫了要留下也沒有作用。/ They are still an ADMIN and the tokens go on working anyway: naming one to keep did nothing.
pub(super) fn unused(who: &Who) -> String {
    tr!("{} is still an ADMIN, and their tokens work as long as that lasts: {FLAG} did nothing.", who.name)
}

/// 留下來的（`ids`）從此算你的。/ The ones that were kept (`ids`) are yours from now on.
pub(super) fn yours(who: &Who, ids: &[i64]) -> Option<String> {
    (!ids.is_empty()).then(|| tr!("Kept, and yours from now on: token {}", called(who, ids).join(ts!(", "))))
}

/// 取消分享時，在終端機上勾要留下哪幾把（`ends` = 會失效的）；None = 按了 Esc。/ Taking a share back on a terminal: tick the ones to keep (`ends` = those that would stop working); None = Esc.
pub(super) fn pick(on: &Tunnel, who: &Who, ends: &[i64], esc: &'static str) -> Result<Option<Vec<String>>> {
    let all = names(who, ends);
    let title = format!("telepy {} › {} › {} › {}", super::rm::PATH.join(" "), on.name(), who.text(), ts!("which of their tokens to keep?"));
    let words = Words { title, hint: ts!("type a name"), enter: ts!("go on"), noun: noun::TOKEN, none_enabled: "" };
    let rows = all.iter().map(|name| Row { name: name.clone(), cells: vec![Cell { text: unless_ticked(who, ends, name), style: color::DIM, right: false }], enabled: true, ..Row::default() }).collect();
    let mut list = List::new(words, rows).several().or_none().esc(esc);
    match pick::run(&mut list)? {
        Step::Chose => Ok(Some(list.chosen().into_iter().filter_map(|i| all.get(i).cloned()).collect())),
        Step::Back => Ok(None),
        _ => Err(pick::Cancelled.into()),
    }
}

/// 這一列不勾會怎樣；一個名稱一列，同名的有好幾把就說幾把。/ What becomes of this row unless it is ticked; a row for each name, which says how many when several share it.
fn unless_ticked(who: &Who, ends: &[i64], name: &str) -> String {
    match of_that_name(who, ends, name) {
        0 | 1 => ts!("stops working unless ticked").to_string(),
        n => tr!("{}, which stop working unless ticked", noun::TOKEN.count(n)),
    }
}

/// 設定頁上可以勾的：一個名稱一列，同名的有好幾把就說幾把。/ What the page has to tick: a row for each name, which says how many when several share it.
fn to_tick(who: &Who) -> Vec<Tick> {
    let ids: Vec<i64> = who.tokens().into_iter().map(|(id, _)| id).collect();
    let several = |name: &str| Some(of_that_name(who, &ids, name)).filter(|n| *n > 1).map(|n| noun::TOKEN.count(n));
    all(who).into_iter().map(|name| Tick { note: several(&name).unwrap_or_default(), name, ..Tick::default() }).collect()
}

/// 設定頁上勾要留下哪幾把；對方沒有 token 就沒有這一列。/ The row of the page where the ones to keep are ticked; none for somebody without tokens.
pub(super) fn setting(who: &Who) -> Option<Setting> {
    let ticks = to_tick(who);
    let note = tr!("What {} made for this tunnel. Without ADMIN they stop working; the ones that are ticked keep working and become yours.", who.text());
    let none = Choice { text: ts!("none").to_string(), note, ..Choice::default() };
    (!ticks.is_empty()).then(|| Setting::ticks(name(), noun::TOKEN, ticks, FLAG, none))
}

/// 還是「管理」的時候：全部照用，沒有得選。/ While they are an ADMIN: all go on working, there is nothing to choose.
pub(super) fn untouched() -> Choice {
    Choice { text: ts!("all of them").to_string(), note: ts!("An ADMIN's tokens keep working.").to_string(), ..Choice::default() }
}

#[cfg(test)]
mod tests {
    use super::super::who::People;
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 寫的是名稱：同名的都留；不是對方的就說有哪些；群組沒有 token。/ They are named: all of one name are kept; one that isn't theirs is refused with the ones there are; a group has none.
    #[test]
    fn tokens_are_kept_by_name() {
        let _said = Speaking::now(Lang::En);
        let token = |id: i64, name: &str| json!({ "id": id, "name": name, "prefix": "tlpm_" });
        let person = |id: i64, name: &str, tokens: Vec<Value>| json!({ "id": id, "username": name, "permission_type": "admin", "via_group": null, "machine_tokens": tokens });
        let shared = json!({ "users": [person(4, "carol", vec![token(2, "nightly"), token(1, "deploy-bot"), token(9, "deploy-bot")]), person(3, "bob", vec![])] });
        let groups = json!({ "shares": [{ "id": 1, "group_id": 12, "name": "ops", "permission_type": "admin" }], "groups": [{ "id": 12, "name": "ops", "members": 2 }] });
        let on = Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas" })), people: People::of(&shared, &json!({ "users": [] }), &groups, "me", "me"), accounts: Vec::new(), state: None };
        for (who, names, want) in [
            ("carol", &[][..], Ok(vec![])),
            ("carol", &["nightly"], Ok(vec![2])),
            ("carol", &["deploy-bot", "nightly", "deploy-bot"], Ok(vec![1, 2, 9])),
            ("carol", &["nightly", "deploy_bot"], Err("carol made no tunnel token called 'deploy_bot' for nas. Did you mean deploy-bot?\n  Theirs: deploy-bot, nightly")),
            ("bob", &["nightly"], Err("bob made no tunnel token called 'nightly' for nas.")),
            ("group:ops", &["nightly"], Err("group:ops is a group, and tunnel tokens belong to one person each: --keep-token is for a person.")),
        ] {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            let who = on.people.find(who).unwrap();
            assert_eq!(kept(&names, &on, who).map_err(|e| e.to_string()), want.map_err(str::to_string), "{} {names:?}", who.text());
        }
        let carol = on.people.find("carol").unwrap();
        assert!(setting(on.people.find("bob").unwrap()).is_none() && setting(carol).is_some());
        // 勾選的清單和做完說的那一句：照字母，同名的只有一次。/ The list to tick and the sentence afterwards: by the alphabet, one name once.
        assert_eq!((names(carol, &[1, 2, 9]), names(carol, &[2])), (vec!["deploy-bot".to_string(), "nightly".into()], vec!["nightly".to_string()]));
        // 同名的兩把一起留、一起說：勾一列就是兩把。/ Two of one name are kept together, and that is said: one row ticked means both.
        let says = |ids: &[i64]| yours(carol, ids).unwrap_or_default();
        assert_eq!([says(&[1, 2, 9]), says(&[2]), says(&[])], ["Kept, and yours from now on: token deploy-bot (2 tokens), nightly", "Kept, and yours from now on: token nightly", ""]);
        // 只數會失效的那幾把。/ Only the ones that would end are counted.
        let unless = |ends: &[i64]| ["deploy-bot", "nightly"].map(|name| unless_ticked(carol, ends, name));
        assert_eq!(unless(&[1, 2, 9]), ["2 tokens, which stop working unless ticked", "stops working unless ticked"]);
        assert_eq!(unless(&[2, 9])[0], "stops working unless ticked");
        assert_eq!(to_tick(carol).iter().map(|t| (t.name.as_str(), t.note.as_str())).collect::<Vec<_>>(), [("deploy-bot", "2 tokens"), ("nightly", "")]);
    }
}
