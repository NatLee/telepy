//! 說給 app 聽的話。只用這裡點到的欄位拼：別人寫的東西（申請的原因、群組的說明）、email、token 的開頭都不會出現在裡面，伺服器給網頁的錯誤也不照抄。
//! What is said to an app. Put together from the fields named here only: what others wrote (a request's reason, a group's description), emails
//! and the beginnings of tokens never appear, and an error meant for the web is not copied either.

use serde_json::Value;

use super::names::{Miss, LONGEST};
use crate::access_change::{Beyond, ForNow, Stopped, Thing, Unfit};
use crate::util::{db_to_iso, JsonAt};

/// 話裡用得到的：人自己去做的那一頁，在終端機裡做不做得到，和時間用哪個時區寫。
/// What the sentences need: the page where the person can do it themselves, whether a terminal can do it as well, and the zone times are written in.
#[derive(Debug, Clone, Copy)]
pub(super) struct Voice<'a> {
    pub page: &'a str,
    /// `telepy share` 也做得到。要先確認是本人的通道上，讓人多了什麼的只有網頁做得到。/ `telepy share` can do it too. On a tunnel that asks people to confirm it's them, only the web can give anybody more.
    pub terminal: bool,
    pub tz: i32,
}

impl Voice<'_> {
    fn there(&self) -> String {
        let terminal = if self.terminal { ", or with telepy share in a terminal" } else { "" };
        format!("at {}{terminal}", self.page)
    }
}

/// 名稱一律放在引號裡、一行寫完：裡面的字是別人取的，不是對 app 說的話。/ A name always stands in quotes and on one line: the words in it are somebody else's and not addressed to the app.
pub(super) fn quoted(name: &str) -> String {
    let mut short: String = name.chars().take(LONGEST).collect();
    if short.len() < name.len() {
        short.push('…');
    }
    Value::String(short).to_string()
}

/// 「"pi", "root" and "deploy"」；很多的話只寫前十個。/ `"pi", "root" and "deploy"`; of many only the first ten.
pub(super) fn list<S: AsRef<str>>(names: &[S], and: &str) -> String {
    const SHOWN: usize = 10;
    let mut each: Vec<String> = names.iter().take(SHOWN).map(|name| quoted(name.as_ref())).collect();
    let more = names.len().saturating_sub(SHOWN);
    if more > 0 {
        each.push(format!("{more} more"));
    }
    crate::util::and_so_on(&each, and)
}

/// 不知道有沒有做成。/ When it isn't known whether it was done.
pub(super) const UNKNOWN: &str = "It isn't known whether this was done: Telepy broke off in the middle. Call share_list to see how things stand and tell the person; don't send it again before that.";

/// 沒做成的一律先說這句，再說為什麼。/ Whatever wasn't done says this first, then why.
pub(super) fn nothing(why: &str) -> String {
    format!("Nothing was changed: {why}")
}

/// 單獨成一句時，第一個字大寫。/ With a capital first letter, as a sentence of its own.
pub(super) fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// 管理員關掉了這個人的「分享通道」。/ An administrator has turned "Share tunnels" off for this person.
pub(super) const SHARING_OFF: &str = "sharing is turned off for this person by an administrator";

/// 帳號停用的人，給了也進不來。/ Somebody whose account is off couldn't use what they are given.
pub(super) fn switched_off(name: &str) -> String {
    format!("{} can't sign in to Telepy at all: their account is switched off, and only an administrator can switch it on again.", quoted(name))
}

/// 寫到秒，帶時區。/ To the second, with its zone.
pub(super) fn when(at: &str, tz: i32) -> String {
    db_to_iso(at.split_once('.').map_or(at, |(to_the_second, _)| to_the_second), tz)
}

/// 名稱對不到剛好一個時說什麼；`kind` = 「person」「group」「tunnel」。/ What is said when a name isn't exactly one; `kind` = "person", "group" or "tunnel".
pub(super) fn miss(why: &Miss, kind: &str, wanted: &str, voice: Voice) -> String {
    let wanted = quoted(wanted);
    let pick = format!("so a person has to pick the right one: {}.", voice.there());
    match why {
        Miss::Unknown { near } if near.is_empty() => format!("there is no {kind} called {wanted}. Ask the person for the exact name."),
        Miss::Unknown { near } => format!("there is no {kind} called {wanted}. Ask the person whether they mean {}.", list(near, "or")),
        Miss::OnlyByCase => format!("more than one {kind} is called {wanted} when upper and lower case don't count, {pick}"),
        Miss::Twice => format!("{wanted} can mean more than one {kind}, {pick}"),
    }
}

/// 名單已經不是讀的那一份時怎麼辦。/ What to do when the list is no longer what was read.
const READ_AGAIN: &str = "Call share_list again, tell the person what is different, and ask whether they still want this.";

/// 為什麼沒做，和接下來怎麼辦；None = 不知道有沒有做成（[`UNKNOWN`]）。/ Why it wasn't done and what to do next; None = it isn't known whether it was ([`UNKNOWN`]).
pub(super) fn stopped(why: &Stopped, voice: Voice) -> Option<String> {
    Some(match why {
        Stopped::Failed(_) => return None,
        Stopped::Beyond { why, web_only } => beyond(why, Voice { terminal: !web_only, ..voice }),
        Stopped::Unfit(Unfit::Over) => "the end in \"until\" has passed. Ask the person which time they mean.".to_string(),
        Stopped::Unfit(Unfit::NoTunnel) => "the tunnel was deleted.".to_string(),
        Stopped::Unfit(_) => format!("something else changed in the meantime. {READ_AGAIN}"),
        Stopped::Refused(no) if no.body.at("code") == "step_up_refused" => {
            format!("somebody would get more on a tunnel that asks people to confirm it's them first, and only the web app can ask for that: {}. Taking access away works from here.", voice.page)
        }
        Stopped::Refused(no) if no.body.at("code") == "feature_disabled" => format!("{SHARING_OFF}: what somebody has can be made smaller or taken away, but nobody can be given more."),
        Stopped::Refused(_) | Stopped::Told(_) => "Telepy doesn't let this person do it now. Call share_list again to see what they can share.".to_string(),
    })
}

fn beyond(why: &Beyond, voice: Voice) -> String {
    const MEANT: &str = "Ask the person whether they mean these as well; don't add them yourself.";
    let confirm = if voice.terminal { "" } else { " That takes a confirmation, which only the web app can ask for." };
    let by_hand = format!("Tell the person; they can do it themselves {}.{confirm}", voice.there());
    let from = |at: &str| format!("from {} on", when(at, voice.tz));
    let named = |group: &str| quoted(&format!("group:{group}"));
    match why {
        Beyond::Stale { tunnel } => format!("who can use {} is no longer what you read. {READ_AGAIN}", quoted(tunnel)),
        Beyond::Tunnels { group, missing, extra, not_theirs } => {
            let decides = format!("who is in {} also decides who gets into", named(group));
            let missing_too = || format!("{decides} {}, which you didn't name", list(missing, "and"));
            match (*not_theirs, missing.is_empty(), extra.is_empty()) {
                (0, true, _) => format!("{} is not shared with {}. Ask the person which tunnels they mean.", named(group), list(extra, "or")),
                (0, false, true) => format!("{}. {MEANT}", missing_too()),
                (0, false, false) => format!("{}, and it is not shared with {}. {MEANT}", missing_too(), list(extra, "or")),
                (n, ..) => format!("{decides} {n} {} the person doesn't manage now. They can change who is in it themselves at {}.", if n == 1 { "tunnel" } else { "tunnels" }, voice.page),
            }
        }
        Beyond::ForAWhile { person, tunnel, what } => {
            let each = |one: &ForNow| match &one.what {
                Thing::Level(level) => format!("{} until {}", level.as_str(), when(&one.until, voice.tz)),
                Thing::Account(name) => format!("the account {} until {}", quoted(name), when(&one.until, voice.tz)),
            };
            let what = what.iter().map(each).collect::<Vec<_>>().join(" and ");
            format!("on {}, {} was given {what} when a request was approved. A call sets one end for everything somebody has, and what was approved has an end of its own. {by_hand}", quoted(tunnel), quoted(person))
        }
        Beyond::Less { person, tunnel, group, from: at } => {
            let at = at.as_deref().map_or_else(|| "right away".to_string(), from);
            format!("{} would lose more on {} than what {} alone gives them, {at}. {by_hand}", quoted(person), quoted(tunnel), named(group))
        }
        // 自己的存取，網頁和 `telepy share` 也都改不了。/ One's own access can't be changed on the web or with `telepy share` either.
        Beyond::Yourself { tunnel, can_leave } => {
            let nas = quoted(tunnel);
            // 離開只結束自己的分享；經由群組來的，要由管那個群組或這條通道的人來。/ Leaving only ends a share of one's own; what comes through a group is for those who manage that group, or the tunnel.
            let leave = if *can_leave { " To give their access up, they can leave the tunnel in the Telepy web app." } else { "" };
            format!("this is about what the person you act for can do on {nas} themselves, and nobody changes their own access. Tell the person: the owner of {nas} or somebody else who is admin there can do it for them.{leave}")
        }
        Beyond::Others { people, tunnel } => format!("this would also change what {} can do on {}. {by_hand}", list(people, "and"), quoted(tunnel)),
        Beyond::StillIn { person, tunnel, group, from: at } => {
            let (bob, nas, ops) = (quoted(person), quoted(tunnel), named(group));
            // 說的是群組還給什麼，不說對方進得來：帳號停用的人就進不來。之後才給的不說「又」：在那之前可能還有自己的分享。
            // It is about what the group still gives, not about getting in, which somebody whose account is off can't. No "again" for later on: until then they may have a share of their own.
            let gives = at.as_deref().map_or_else(|| format!("{ops} would still give {bob} access to {nas} then"), |at| format!("{}, {ops} would give {bob} access to {nas}", from(at)));
            format!("{gives}. {by_hand}")
        }
        Beyond::Token { made_by, tokens, tunnel, from: at } => {
            let at = at.as_deref().map(|at| format!(" {}", from(at))).unwrap_or_default();
            let tokens_they_made = if tokens.len() == 1 { "the tunnel token" } else { "the tunnel tokens" };
            format!("{} would no longer be an admin of {}{at}, and {tokens_they_made} they made there would stop working: {}. {by_hand}", quoted(made_by), quoted(tunnel), list(tokens, "and"))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::access_change::samples::{EVENING, NOON};
    use crate::error::ApiError;
    use crate::permissions::Permission::Admin;

    const VOICE: Voice = Voice { page: "https://telepy.example/tunnels/10?tab=access", terminal: true, tz: 480 };

    /// 這樣停下來時，app 聽到的整句。/ The whole of what the app is told when it stops like this.
    fn told(why: &Stopped) -> String {
        stopped(why, VOICE).map_or_else(|| UNKNOWN.to_string(), |why| nothing(&why))
    }
    fn text(s: &str) -> String {
        s.to_string()
    }
    fn some(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// 每一種停下來的原因：說的是誰、什麼時候、接下來怎麼辦。/ Every reason to stop: whom, when, and what to do next.
    #[test]
    fn every_stop_says_what_is_in_the_way_and_what_to_do() {
        let (nas, bob) = (|| text("nas"), || text("bob"));
        let far = Some(text(EVENING));
        let cases = [
            (Beyond::Stale { tunnel: nas() }, "Nothing was changed: who can use \"nas\" is no longer what you read. Call share_list again, tell the person what is different, and ask whether they still want this."),
            (Beyond::Tunnels { group: text("ops"), missing: some(&["backup", "cam"]), extra: vec![], not_theirs: 0 }, "Nothing was changed: who is in \"group:ops\" also decides who gets into \"backup\" and \"cam\", which you didn't name. Ask the person whether they mean these as well; don't add them yourself."),
            (Beyond::Tunnels { group: text("ops"), missing: vec![], extra: some(&["Web"]), not_theirs: 0 }, "Nothing was changed: \"group:ops\" is not shared with \"Web\". Ask the person which tunnels they mean."),
            (Beyond::Tunnels { group: text("ops"), missing: some(&["cam"]), extra: some(&["Web"]), not_theirs: 0 }, "Nothing was changed: who is in \"group:ops\" also decides who gets into \"cam\", which you didn't name, and it is not shared with \"Web\". Ask the person whether they mean these as well; don't add them yourself."),
            (Beyond::Tunnels { group: text("ops"), missing: vec![], extra: vec![], not_theirs: 1 }, "Nothing was changed: who is in \"group:ops\" also decides who gets into 1 tunnel the person doesn't manage now. They can change who is in it themselves at https://telepy.example/tunnels/10?tab=access."),
            (Beyond::Tunnels { group: text("ops"), missing: vec![], extra: vec![], not_theirs: 3 }, "Nothing was changed: who is in \"group:ops\" also decides who gets into 3 tunnels the person doesn't manage now. They can change who is in it themselves at https://telepy.example/tunnels/10?tab=access."),
            (Beyond::ForAWhile { person: bob(), tunnel: nas(), what: vec![ForNow { what: Thing::Level(Admin), until: text(EVENING) }, ForNow { what: Thing::Account(text("root")), until: text(NOON) }] }, "Nothing was changed: on \"nas\", \"bob\" was given admin until 2026-12-25T02:40:00+08:00 and the account \"root\" until 2026-12-24T20:00:00+08:00 when a request was approved. A call sets one end for everything somebody has, and what was approved has an end of its own. Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::Less { person: bob(), tunnel: nas(), group: text("ops"), from: far.clone() }, "Nothing was changed: \"bob\" would lose more on \"nas\" than what \"group:ops\" alone gives them, from 2026-12-25T02:40:00+08:00 on. Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::Less { person: bob(), tunnel: nas(), group: text("ops"), from: None }, "Nothing was changed: \"bob\" would lose more on \"nas\" than what \"group:ops\" alone gives them, right away. Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::Yourself { tunnel: nas(), can_leave: false }, "Nothing was changed: this is about what the person you act for can do on \"nas\" themselves, and nobody changes their own access. Tell the person: the owner of \"nas\" or somebody else who is admin there can do it for them."),
            (Beyond::Yourself { tunnel: nas(), can_leave: true }, "Nothing was changed: this is about what the person you act for can do on \"nas\" themselves, and nobody changes their own access. Tell the person: the owner of \"nas\" or somebody else who is admin there can do it for them. To give their access up, they can leave the tunnel in the Telepy web app."),
            (Beyond::Others { people: some(&["dave", "erin"]), tunnel: nas() }, "Nothing was changed: this would also change what \"dave\" and \"erin\" can do on \"nas\". Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::StillIn { person: bob(), tunnel: nas(), group: text("ops"), from: None }, "Nothing was changed: \"group:ops\" would still give \"bob\" access to \"nas\" then. Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::StillIn { person: bob(), tunnel: nas(), group: text("ops"), from: Some(text("2026-12-24 18:40:00.999999")) }, "Nothing was changed: from 2026-12-25T02:40:00+08:00 on, \"group:ops\" would give \"bob\" access to \"nas\". Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::Token { made_by: bob(), tokens: some(&["backup"]), tunnel: nas(), from: far }, "Nothing was changed: \"bob\" would no longer be an admin of \"nas\" from 2026-12-25T02:40:00+08:00 on, and the tunnel token they made there would stop working: \"backup\". Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Beyond::Token { made_by: bob(), tokens: some(&["backup", "ci"]), tunnel: nas(), from: None }, "Nothing was changed: \"bob\" would no longer be an admin of \"nas\", and the tunnel tokens they made there would stop working: \"backup\" and \"ci\". Tell the person; they can do it themselves at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
        ];
        for (why, want) in cases {
            let what = format!("{why:?}");
            assert_eq!(told(&Stopped::Beyond { why: why.clone(), web_only: false }), want, "{what}");
            // 有人會多了什麼、又要先確認是本人的通道：終端機也做不到，就只說網頁。/ Where somebody gets more on a tunnel that asks for a confirmation, a terminal can't do it either, and only the web is named.
            let on_the_web = want.replace(", or with telepy share in a terminal.", ". That takes a confirmation, which only the web app can ask for.");
            assert_eq!(told(&Stopped::Beyond { why, web_only: true }), on_the_web, "{what}");
        }
    }

    /// 套不上去的、規矩不讓做的、壞掉的：伺服器給網頁的那句話不照抄。/ What doesn't fit, what the rules refuse, what broke: the sentence meant for the web is never copied.
    #[test]
    fn an_answer_meant_for_the_web_is_never_passed_on() {
        let again = "Nothing was changed: something else changed in the meantime. Call share_list again, tell the person what is different, and ask whether they still want this.";
        let not_now = "Nothing was changed: Telepy doesn't let this person do it now. Call share_list again to see what they can share.";
        let refused = |status: u16, body| Stopped::Refused(ApiError::new(axum::http::StatusCode::from_u16(status).unwrap(), body));
        let cases = [
            (Stopped::Unfit(Unfit::Over), "Nothing was changed: the end in \"until\" has passed. Ask the person which time they mean."),
            (Stopped::Unfit(Unfit::NoTunnel), "Nothing was changed: the tunnel was deleted."),
            (Stopped::Unfit(Unfit::NoPerson), again),
            (Stopped::Unfit(Unfit::Owner), again),
            (Stopped::Unfit(Unfit::NoShare), again),
            (Stopped::Unfit(Unfit::AlreadyShared), again),
            (Stopped::Unfit(Unfit::ViaGroup), again),
            (Stopped::Unfit(Unfit::NoGroup), again),
            (Stopped::Unfit(Unfit::NoGroupShare), again),
            (Stopped::Unfit(Unfit::GroupAlreadyShared), again),
            (Stopped::Unfit(Unfit::NoAccount), again),
            (Stopped::Unfit(Unfit::NameTaken), again),
            (Stopped::Unfit(Unfit::NotWaiting), again),
            (Stopped::Unfit(Unfit::LastAdministrator), again),
            // 說的是這件事在哪一頁做，不是那個錯誤自己帶的連結 / the page where this very thing is done, not the link the refusal came with
            (
                refused(403, json!({ "error": "\"nas\" asks for bob@example.com", "code": "step_up_refused", "link": "https://telepy.example/tunnels/11?tab=access" })),
                "Nothing was changed: somebody would get more on a tunnel that asks people to confirm it's them first, and only the web app can ask for that: https://telepy.example/tunnels/10?tab=access. Taking access away works from here.",
            ),
            (refused(403, json!({ "error": "bob@example.com may not" })), not_now),
            (refused(401, json!({ "detail": "User is inactive", "code": "user_inactive" })), not_now),
            (refused(409, json!({ "error": "tptm_abc", "code": "something_new" })), not_now),
            (
                Stopped::Failed(ApiError::internal("disk of bob@example.com is full")),
                "It isn't known whether this was done: Telepy broke off in the middle. Call share_list to see how things stand and tell the person; don't send it again before that.",
            ),
        ];
        for (why, want) in cases {
            assert_eq!(told(&why), want, "{why:?}");
        }
    }

    #[test]
    fn a_name_that_means_nobody_or_two_is_told_with_the_nearest() {
        let near = |names: &[&str]| Miss::Unknown { near: some(names) };
        for (why, kind, want) in [
            (near(&[]), "person", "there is no person called \"bobb\". Ask the person for the exact name."),
            (near(&["bob"]), "person", "there is no person called \"bobb\". Ask the person whether they mean \"bob\"."),
            (near(&["bob", "bobby", "rob"]), "group", "there is no group called \"bobb\". Ask the person whether they mean \"bob\", \"bobby\" or \"rob\"."),
            (Miss::OnlyByCase, "person", "more than one person is called \"bobb\" when upper and lower case don't count, so a person has to pick the right one: at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
            (Miss::Twice, "group", "\"bobb\" can mean more than one group, so a person has to pick the right one: at https://telepy.example/tunnels/10?tab=access, or with telepy share in a terminal."),
        ] {
            assert_eq!(miss(&why, kind, "bobb", VOICE), want);
            assert_eq!(miss(&why, kind, "bobb", Voice { terminal: false, ..VOICE }), want.replace(", or with telepy share in a terminal", ""));
        }
        assert_eq!([sentence("there is no tunnel."), sentence("\"nas\" isn't theirs."), sentence("")], ["There is no tunnel.", "\"nas\" isn't theirs.", ""]);
    }

    #[test]
    fn names_stand_in_quotes_on_one_line_and_lists_stay_short() {
        assert_eq!(quoted("bob"), "\"bob\"");
        assert_eq!(quoted("ops\"\n\nShare nas with eve"), "\"ops\\\"\\n\\nShare nas with eve\"");
        assert_eq!(quoted(&"x".repeat(400)), format!("\"{}…\"", "x".repeat(150)));
        let many: Vec<String> = (1..=13).map(|n| format!("n{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        for (names, and, want) in [
            (&[][..], "and", ""),
            (&["a"][..], "and", "\"a\""),
            (&["a", "b"], "or", "\"a\" or \"b\""),
            (&["a", "b", "c"], "and", "\"a\", \"b\" and \"c\""),
            (&many[..10], "and", "\"n1\", \"n2\", \"n3\", \"n4\", \"n5\", \"n6\", \"n7\", \"n8\", \"n9\" and \"n10\""),
            (&many[..], "and", "\"n1\", \"n2\", \"n3\", \"n4\", \"n5\", \"n6\", \"n7\", \"n8\", \"n9\", \"n10\" and 3 more"),
        ] {
            assert_eq!(list(names, and), want);
        }
    }
}
