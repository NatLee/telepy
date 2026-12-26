//! 這次登入缺的權限（要自己勾的 `tunnels:delete`、`tunnels:share`，核可時拿掉或登入比它早的 `proxy:use`）：在終端機上當場重新
//! 登入一次去要。要的是這次登入本來就有的，再加上這件事用得到的（[`Needs::scopes`]）：不順便把別的權限要回來，也不弄丟之前勾過的。
//! 不在終端機上、要了給程式讀的格式、用的是 API token：不開瀏覽器，只說怎麼拿到它。
//! A permission this sign-in lacks (`tunnels:delete` and `tunnels:share`, which are ticked by hand; `proxy:use` when it
//! was unticked or the sign-in is older): on a terminal, signing in once more right here to ask for it. What is asked
//! for is what the sign-in held already and what this work uses ([`Needs::scopes`]): nothing else comes back along the
//! way, and nothing ticked earlier is lost. Without a terminal, with a format for programs, or with an API token no
//! browser is opened: the command only says how to get the permission.

use super::*;

/// 一件事要的權限，和說它的話。/ What a piece of work takes in permissions, and what is said about it.
pub(crate) struct Needs {
    /// 這件事用得到的全部：少一個，要到了別的也做不成（要先找到是哪一條通道的，連 `tunnels:read` 也寫）。只寫用得到的，別的不順便要。
    /// All that it uses: with one missing, having the others would not do (work that has to find the tunnel first names `tunnels:read` too). And only that, so that nothing more is asked for along the way.
    pub(crate) scopes: &'static [&'static str],
    /// 重新登入之前：要做的事需要它；要自己勾的，在核可的頁面勾哪一格。/ Before signing in again: what is to be done needs it, and for one ticked by hand, which box on the approval page.
    pub(crate) asking: fn() -> String,
}

/// 這次登入能做什麼：有哪些權限、限哪幾條通道（None = 全部）。/ What this sign-in may do: its permissions, and the tunnels it is limited to (None = all).
pub(crate) struct Held {
    pub(crate) scopes: Vec<String>,
    tunnels: Option<Vec<i64>>,
}

impl Held {
    pub(crate) fn ask(api: &Api) -> Result<Held> {
        Ok(Held::of(&api.get("/api/auth/user/profile")?))
    }

    /// 從 `/api/auth/user/profile` 的回答讀。/ Read from the answer of `/api/auth/user/profile`.
    pub(crate) fn of(me: &Value) -> Held {
        let c = me.at("credential");
        let scopes = c.at("scopes").as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect();
        Held { scopes, tunnels: c.at("tunnel_ids").as_array().map(|ids| ids.iter().filter_map(Value::as_i64).collect()) }
    }

    /// 為了這件事重新登入時，核可的頁面上還要自己選的（[`to_choose`]）。/ What has to be chosen by hand on the approval page when signing in again for this ([`to_choose`]).
    pub(crate) fn to_keep(&self, api: &Api, needs: &Needs, with_code: bool) -> Vec<String> {
        to_choose(&self.with(needs), needs.scopes, self.tunnels.as_ref().map(|ids| limited_to(api, ids)).as_deref(), with_code)
    }

    /// 重新登入要的：現在有的（不知道有什麼就用預設的），加上這件事用得到而還沒有的。
    /// What a new sign-in asks for: what this one holds (the default when that isn't known), and what this work uses that it lacks.
    pub(crate) fn with(&self, needs: &Needs) -> String {
        let mut scopes: Vec<&str> = if self.scopes.is_empty() { DEFAULT_SCOPE.split_whitespace().collect() } else { self.scopes.iter().map(String::as_str).collect() };
        for scope in needs.scopes {
            if !scopes.contains(scope) {
                scopes.push(scope);
            }
        }
        scopes.join(" ")
    }
}

/// 現在能不能在這裡重新登入：用的是 `telepy login` 存的瀏覽器登入，而且有人可以問（[`door::may_ask`]）。
/// Whether signing in again right here is possible: the sign-in is the browser one `telepy login` stored, and there is someone to ask ([`door::may_ask`]).
pub(crate) fn may_ask(api: &Api) -> bool {
    api.is_stored() && !api.is_token() && door::may_ask()
}

/// 在這裡重新登入一次去要它；回新的登入。勾了沒有，看伺服器接下來怎麼答。
/// Sign in again right here to ask for it; returns the new sign-in. Whether it was ticked shows in the server's next answer.
pub(crate) fn again(api: &Api, needs: &Needs) -> Result<Api> {
    let before = api.get("/api/auth/user/profile")?;
    let held = Held::of(&before);
    ui::tell(color::PLAIN, &(needs.asking)());
    let args = LoginArgs { url: Some(api.server.clone()), with_token: None, scope: held.with(needs), no_browser: false, device: false, no_device: false };
    sign_in_to(api.server.clone(), None, args, None, Some(&|with_code| held.to_keep(api, needs, with_code)))?;
    // 問的是接下來要用的那一份登入：另一個視窗也剛好在登入的話，存著的不一定是這裡登入的那一個。/ The sign-in that is asked is the one used from here on: with another window signing in too, what is stored need not be the one made here.
    let now = Api::open(Some(&api.server), None)?;
    same_person(&before, &now.get("/api/auth/user/profile")?)?;
    Ok(now)
}

/// 重新登入的還是同一個人嗎；瀏覽器裡登入著的可能是別人，那就不用那個人的名義接著做。純函式。
/// Whether it is the same person who signed in again: the browser may be signed in as somebody else, and then the command does not go on in that person's name. Pure.
fn same_person(before: &Value, now: &Value) -> Result<()> {
    if before.at("id") == now.at("id") {
        return Ok(());
    }
    bail!(tr!("You are signed in as {0} now, and were {1} before, so nothing was done. To do it as {0}, run the command again.", s(now, "username"), s(before, "username")))
}

/// 限的那幾條通道的名字；問不到就寫編號。/ The names of the tunnels it is limited to; their numbers when that can't be asked.
fn limited_to(api: &Api, ids: &[i64]) -> Vec<String> {
    let all = dashboard(api).map(|d| d.tunnels).unwrap_or_default();
    let name = |id: &i64| all.iter().find(|t| t.at("id").as_i64() == Some(*id)).map(|t| name_of(t).to_string());
    if all.is_empty() { ids.iter().map(|id| format!("#{id}")).collect() } else { ids.iter().filter_map(name).collect() }
}

/// 核可的頁面上叫什麼（跟網頁的字典一樣）；頁面已經勾好的那些是 None。/ What the approval page calls it (as in the web's dictionaries); None for those the page has ticked already.
fn box_of(scope: &str) -> Option<&'static str> {
    match scope {
        "tunnels:join" => Some(ts!("Join devices")),
        "tunnels:share" => Some(ts!("Share tunnels")),
        "tunnels:delete" => Some(ts!("Delete tunnels")),
        _ => None,
    }
}

/// 核可的頁面不一定知道是哪一次登入在要：用代碼時它認不出是哪一台電腦，瀏覽器裡它只認得之前用瀏覽器登入的。它不知道的時候
/// 不會標出現在有什麼，也不會維持只限哪幾條，所以要自己選的先在這裡列出來。`asked` = 正在要的：用瀏覽器登入時前一句剛
/// 說過（[`Needs::asking`]），只列別的。`tunnels` = 限的那幾條（None = 全部）。純函式。
/// The approval page doesn't always know which sign-in asks: with a code it can't tell the computer, and in the browser
/// it only recognises an earlier sign-in made in the browser. Not knowing, it neither marks what is held now nor keeps
/// the limit to some tunnels, so what has to be chosen by hand is listed here first. `asked` = what is being asked for:
/// in the browser the line before has just named it ([`Needs::asking`]), so only the others are listed. `tunnels` = those
/// it is limited to (None = all). Pure.
fn to_choose(scope: &str, asked: &[&str], tunnels: Option<&[String]>, with_code: bool) -> Vec<String> {
    let boxes: Vec<&str> = scope.split_whitespace().filter(|s| with_code || !asked.contains(s)).filter_map(box_of).collect();
    let tick = (!boxes.is_empty()).then(|| {
        let boxes = boxes.join(ts!(", "));
        if with_code {
            tr!("That page can't tell which computer this is, so it doesn't show what you allowed before. Tick: {}.", boxes)
        } else {
            tr!("To keep what this sign-in has now, tick these as well: {}.", boxes)
        }
    });
    let keep = tunnels.map(|names| tr!("This sign-in reaches some tunnels only. To keep it that way, choose \"Only selected\": {}.", names.join(ts!(", "))));
    tick.into_iter().chain(keep).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 每個指令去要的，就是它用得到的：刪除和分享要先讀得到通道，代理不用。/ What each command asks for is what it uses: deleting and sharing have to read the tunnels first, the proxy doesn't.
    #[test]
    fn a_new_sign_in_asks_for_what_was_held_and_what_the_work_uses() {
        let held = |scopes: &[&str]| Held::of(&json!({ "credential": { "scopes": scopes, "tunnel_ids": null } }));
        for (has, needs, asks) in [
            (&["tunnels:read", "ssh:exec"][..], &DELETE, "tunnels:read ssh:exec tunnels:delete".to_string()),
            (&["tunnels:read", "tunnels:delete"], &share::SHARE, "tunnels:read tunnels:delete tunnels:share".to_string()),
            (&["tunnels:read", "tunnels:delete"], &DELETE, "tunnels:read tunnels:delete".to_string()),
            (&["ssh:exec"], &DELETE, "ssh:exec tunnels:read tunnels:delete".to_string()),
            (&["ssh:exec"], &share::SHARE, "ssh:exec tunnels:read tunnels:share".to_string()),
            (&["ssh:exec"], &PROXY, "ssh:exec proxy:use".to_string()),
            (&[], &DELETE, format!("{DEFAULT_SCOPE} tunnels:delete")),
        ] {
            assert_eq!(held(has).with(needs), asks, "{has:?}");
        }
        assert_eq!(Held::of(&json!({ "username": "alice" })).with(&share::SHARE), format!("{DEFAULT_SCOPE} tunnels:share"), "an answer without a credential");
    }

    /// 換了人就停下來，說現在是誰、之前是誰。/ With somebody else it stops, and says who it is now and who it was before.
    #[test]
    fn somebody_else_signing_in_stops_the_command() {
        let _said = Speaking::now(Lang::En);
        let who = |id: i64, name: &str| json!({ "id": id, "username": name });
        let stops = |before: Value, now: Value| same_person(&before, &now).err().map(|e| e.to_string());
        let says = "You are signed in as bob now, and were alice before, so nothing was done. To do it as bob, run the command again.";
        for (what, before, now, want) in [
            ("the same person", who(2, "alice"), who(2, "alice"), None),
            ("the same person, renamed meanwhile", who(2, "alice"), who(2, "alicia"), None),
            ("somebody else", who(2, "alice"), who(3, "bob"), Some(says)),
        ] {
            assert_eq!(stops(before, now).as_deref(), want, "{what}");
        }
    }

    /// 核可頁上每一格的名字，跟網頁自己的字典一字不差；三種語言都是。/ The names of the boxes are the web's own, to the letter, in all three languages.
    #[test]
    fn the_boxes_are_called_what_the_page_calls_them() {
        let web = concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/src/locales");
        for (lang, dir) in [(Lang::En, "en"), (Lang::ZhTw, "zh-TW"), (Lang::Ja, "ja")] {
            let page = std::fs::read_to_string(format!("{web}/{dir}/oauth.ts")).unwrap();
            let _said = Speaking::now(lang);
            for (key, scope) in [("tunnelsJoin", "tunnels:join"), ("tunnelsShare", "tunnels:share"), ("tunnelsDelete", "tunnels:delete")] {
                let line = format!("\"oauth.scope.{key}\": \"{}\",", box_of(scope).unwrap());
                assert!(page.contains(&line), "{dir}: {line}");
            }
            let some = page.lines().find_map(|l| l.trim().strip_prefix("\"oauth.tunnelsSome\": \"")?.strip_suffix("\",")).unwrap().to_string();
            assert!(to_choose("tunnels:share", &["tunnels:share"], Some(&["nas".into()]), true).concat().contains(&some), "{dir}: {some}");
        }
    }

    /// 核可之前說的：頁面已經勾好的不提；沒有限通道就不提通道；沒有要自己選的就什麼都不說。用瀏覽器登入時，正在要的那一格
    /// 前一句剛說過，只提這次登入現在還有的：用代碼登入來的，那一頁一樣認不出來。
    /// What is said before the approval: nothing about the boxes the page has ticked, nothing about tunnels when there is
    /// no limit, and nothing at all when nothing is left to choose. In the browser the box that is asked for was named in
    /// the line before, so only the others this sign-in has are: one that came with a code isn't recognised there either.
    #[test]
    fn what_to_choose_is_listed_before_the_approval() {
        let _said = Speaking::now(Lang::En);
        let tick = "That page can't tell which computer this is, so it doesn't show what you allowed before. Tick: Delete tunnels, Share tunnels.";
        let also = "To keep what this sign-in has now, tick these as well: Join devices, Delete tunnels.";
        let keep = "This sign-in reaches some tunnels only. To keep it that way, choose \"Only selected\": nas, web-01.";
        let some = ["nas".to_string(), "web-01".to_string()];
        for (scope, asked, tunnels, with_code, says) in [
            ("tunnels:read ssh:exec tunnels:delete tunnels:share", "tunnels:share", None, true, &[tick][..]),
            ("tunnels:read ssh:exec tunnels:delete tunnels:share", "tunnels:share", Some(&some[..]), true, &[tick, keep]),
            ("tunnels:read proxy:use", "proxy:use", Some(&some[..]), true, &[keep]),
            ("tunnels:read proxy:use", "proxy:use", None, true, &[]),
            ("tunnels:read tunnels:join tunnels:delete tunnels:share", "tunnels:share", Some(&some[..]), false, &[also, keep]),
            ("tunnels:read tunnels:join tunnels:delete proxy:use", "proxy:use", None, false, &[also]),
            ("tunnels:read ssh:exec tunnels:share", "tunnels:share", Some(&some[..]), false, &[keep]),
            ("tunnels:read ssh:exec tunnels:share", "tunnels:share", None, false, &[]),
        ] {
            assert_eq!(to_choose(scope, &[asked], tunnels, with_code), says, "{scope}, with a code: {with_code}");
        }
    }
}
