//! `telepy share`：誰能用我的通道，怎麼給、怎麼改、怎麼收回。
//!
//! - `add.rs`：`add`，分享給一個人或一個群組 / sharing with a person or a group
//! - `edit.rs`：`edit`，改對方現在有的 / changing what somebody has
//! - `rm.rs`：`rm`，取消分享；還進得來的先說 / stop sharing, and say first who would still get in
//! - `list.rs`：`ls`，誰能用一條通道、我管的每一條、一個人能用哪幾條 / who can use a tunnel, every tunnel I manage, which ones a person can use
//! - `who.rs`：指名一個人或群組，從不猜 / naming a person or a group, never a guess
//! - `access.rs`：一個人有什麼，說它的那一句話，和給它的旗標 / what somebody has, the sentence that says it, the flags that give it
//! - `until.rs`：期限怎麼讀、怎麼寫 / reading and writing an end
//! - `terms.rs`：指令說了要給什麼，接在原本有的上面會變成怎樣 / what the command says is given, and how things are with it
//! - `menu.rs`：沒寫哪條通道、沒寫誰，就從選單選 / the tunnel or the person left out is picked from a menu
//! - `page.rs`：設定頁，和它說的結果 / the settings page and the result it tells
//! - `tokens.rs`：對方建的通道 token，要留下哪些 / the tunnel tokens they made, and which of them are kept
//! - `change.rs`：先問會改到誰、要問人的問一次、照看過的做 / asking whom a change reaches, asking the person once, doing what was seen
//! - `moments.rs`：伺服器說的每一個之後的時刻，讀成同一種東西 / every later moment the server tells of, read into one thing
//! - `requests.rs`：`requests`，誰申請了什麼、為什麼 / what is asked for, by whom and why
//! - `answer.rs`：`approve`、`decline`，核准或婉拒一個申請 / approving or declining a request
//! - `group.rs`：`group`，我建立的群組：讀、指名、列出、建一個 / the groups I made: reading, naming, listing them, making one
//! - `members.rs`：`group edit`、`group rm`，加人、拿掉人、改名、刪除 / adding people, taking them out, renaming, deleting
//!
//! `telepy share`: who can use my tunnels, and giving, changing and taking back.

pub(crate) mod access;
mod add;
mod answer;
mod change;
mod edit;
mod group;
mod list;
mod members;
mod menu;
mod moments;
mod page;
mod requests;
mod rm;
mod terms;
mod tokens;
pub(crate) mod until;
pub(crate) mod who;

use super::*;

/// 要自己勾的權限：看帳號和期限、改分享都要它。/ The permission ticked by hand: seeing accounts and ends, and changing any share, needs it.
const SHARE_SCOPE: &str = "tunnels:share";

/// 分享這個功能的名字，伺服器說一個帳號能用哪些功能時用它。/ What the server calls sharing when it says which features an account may use.
const SHARE_FEATURE: &str = "tunnels.share";

pub(crate) fn run(api: Api, a: ShareArgs) -> Result<i32> {
    let done = match a.action {
        None => list::ls(&api, &ShareLs { json: a.json, ..Default::default() }),
        Some(ShareAction::Ls(ls)) => list::ls(&api, &ShareLs { json: ls.json || a.json, ..ls }),
        Some(ShareAction::Add(add)) => add::run(api, ShareAdd { json: add.json || a.json, ..add }),
        Some(ShareAction::Edit(edit)) => edit::run(api, ShareEdit { json: edit.json || a.json, ..edit }),
        Some(ShareAction::Rm(rm)) => rm::run(api, ShareRm { json: rm.json || a.json, ..rm }),
        Some(ShareAction::Requests(r)) => requests::run(&api, &ShareRequests { json: r.json || a.json, ..r }),
        Some(ShareAction::Approve(r)) => answer::approve(api, ShareApprove { json: r.json || a.json, ..r }),
        Some(ShareAction::Decline(r)) => answer::decline(api, ShareDecline { json: r.json || a.json, ..r }),
        Some(ShareAction::Group(g)) => group::run(api, ShareGroup { json: g.json || a.json, ..g }),
    };
    match done {
        Err(e) if e.is::<Unsaid>() => {
            print_error(&e);
            Ok(2)
        }
        done => done,
    }
}

/// 指令沒說清楚，所以什麼都沒做：結束碼 2。/ The command left something unsaid, so nothing was done: exit code 2.
#[derive(Debug)]
struct Unsaid(String);

impl std::fmt::Display for Unsaid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsaid {}

/// 這個指令怎麼跑：有沒有人可以問、說了照做（`--yes`）沒有、要不要給程式讀的。
/// How this command runs: whether there is somebody to ask, whether it was told to go ahead (`--yes`), whether a program reads it.
struct How {
    someone: bool,
    yes: bool,
    json: bool,
}

impl How {
    /// 用 `TELEPY_TOKEN` / `--token` 的一律當成腳本：不問，也不出選單。/ Whatever runs by `TELEPY_TOKEN` / `--token` is taken for a script: no question and no menu.
    fn of(api: &Api, yes: bool, json: bool) -> How {
        How { someone: pick::may_ask(json) && api.is_stored() && !yes, yes, json }
    }

    /// 指令上打的通道和對象。在終端機上用 token 跑而少了哪一個：不問，說要寫（沒有終端機的，命令列自己就要求寫了）。
    /// The tunnel and the person as typed. One that is missing on a terminal where a token is used is not asked for but has to be written (off a terminal the command line itself demands it).
    fn typed<'a>(&self, path: &[&str], tunnel: Option<&'a str>, who: Option<&'a str>) -> Result<(Option<&'a str>, Option<&'a str>)> {
        if self.someone || who.is_some() {
            return Ok((tunnel, who));
        }
        let (telepy, command) = (choose::telepy(), path.join(" "));
        let what = match tunnel {
            Some(typed) => tr!("Say who: {telepy} {command} {} <who>, a username or group:<name>.", choose::shell_word(typed)),
            None => tr!("Say which tunnel, and who: {telepy} {command} <tunnel> <who>, a username or group:<name>."),
        };
        Err(Unsaid(format!("{what}\n{}", ts!("With --token or TELEPY_TOKEN nothing is asked."))).into())
    }
}

pub(super) const SHARE: allowed::Needs = allowed::Needs {
    scopes: &["tunnels:read", SHARE_SCOPE],
    asking: || tr!("Sharing a tunnel needs the {SHARE_SCOPE} permission, which this sign-in does not have. Signing in again to ask for it: tick \"Share tunnels\" on the approval page (it warns you first)…"),
};

/// 我是誰，和能不能讓誰得到更多：「分享通道」被關掉的人，給出去的只能改少、收回。
/// Who I am, and whether I can give anybody more: with "Share tunnels" turned off, what was given can only be made less or taken back.
#[derive(Clone)]
struct Me {
    name: String,
    may_give: bool,
}

impl Me {
    /// 照伺服器說的。還不說一個帳號有哪些功能的伺服器：當作可以，做的時候不行它會說。通道的 token 不是誰的帳號，它的功能說不了什麼，不能分享是 [`Lack`] 的事。
    /// As the server says. One that doesn't say yet which features an account has is taken to allow it, and says so itself when it doesn't. A tunnel's token is nobody's account, so its features tell nothing here: that it can't share is for [`Lack`] to say.
    fn of(profile: &Value) -> Me {
        let features = profile.at("features").as_array().filter(|_| machine_of(profile).is_none());
        Me { name: s(profile, "username").to_string(), may_give: features.is_none_or(|all| all.iter().any(|f| f == SHARE_FEATURE)) }
    }

    /// 只會讓人得到更多的指令（[`ready_to_give`]）：不行就是這一句。/ For a command that can only give more ([`ready_to_give`]): this is what is said when that won't do.
    fn gives(&self) -> Result<()> {
        group::no((!self.may_give).then(only_less))
    }
}

/// 分享被關掉了：還能做什麼，和找誰。/ Sharing is turned off: what still works, and whom to ask.
fn only_less() -> &'static str {
    ts!("Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.")
}

/// 還沒選任何東西之前，先確認這次登入可以改分享；不行的話，在終端機上重新登入去要一次（`someone` = 有人可以問，見 [`How`]：
/// 說了 `--yes` 的是不要人插手，不開瀏覽器）。回傳這次登入、我是誰、我的通道。
/// Before anything is picked, make sure this sign-in may change sharing; when it may not, sign in again on a terminal to
/// ask for it, once (`someone` = there is somebody to ask, see [`How`]: `--yes` means nobody has to step in, so no
/// browser is opened). Returns the sign-in, who I am and my tunnels.
fn ready(api: Api, someone: bool) -> Result<(Api, Me, Dashboard)> {
    once_it_may(api, someone, |_| Ok(()))
}

/// 同上，給只會讓人得到更多的指令：分享被關掉的話先說這個，不去要一個要到了也用不上的權限。
/// The same for a command that can only give more: that sharing is turned off comes first, and no permission is asked for that would be of no use.
fn ready_to_give(api: Api, someone: bool) -> Result<(Api, Me, Dashboard)> {
    once_it_may(api, someone, Me::gives)
}

fn once_it_may(api: Api, someone: bool, can: fn(&Me) -> Result<()>) -> Result<(Api, Me, Dashboard)> {
    let (profile, d) = who_and_what(&api)?;
    let me = Me::of(&profile);
    can(&me)?;
    if holds(&profile) {
        return Ok((api, me, d?));
    }
    let known = oauth::discover(&api.server).map(|meta| meta.knows(SHARE_SCOPE));
    // 說缺這個權限的那一句，把讀通道要的也寫在一起：連通道都讀不到的先說這一句，免得補好一個、下次再說另一個。
    // What is said about lacking this permission names the one for reading tunnels as well: one that can't read them either is told this first, not one now and the other the next time.
    if let Some(lack) = lacking(known, someone && allowed::may_ask(&api))? {
        return Err(lack.error(&api, &profile));
    }
    // 讀不到通道的話，多要到這個權限也做不了：先說，不開瀏覽器。/ Without the tunnels, having this permission as well would not do: said before a browser is opened.
    d?;
    let api = allowed::again(&api, &SHARE)?;
    let (profile, d) = who_and_what(&api)?;
    let me = Me::of(&profile);
    can(&me)?;
    // 核可時沒勾：說要勾哪一個就結束，不再打開一次。/ Not ticked on the approval page: say which one and leave it at that.
    if holds(&profile) { Ok((api, me, d?)) } else { Err(Lack::Permission.error(&api, &profile)) }
}

/// 這次登入沒有這個權限時：為什麼不行，或（None）可以重新登入去要。`known` = 伺服器認不認得它。
/// When this sign-in lacks the permission: why that is the end of it, or (None) that signing in again can bring it. `known` = whether the server knows it.
fn lacking(known: Result<bool>, may_ask: bool) -> Result<Option<Lack>> {
    match (known, may_ask) {
        // 不認得這個權限的伺服器，登入幾次都拿不到。/ A server that doesn't know the permission won't give it, however often one signs in.
        (Ok(false), _) => Ok(Some(Lack::Server)),
        // 沒有人可以問：伺服器認不認得都一樣。/ Nobody to ask: whether the server knows it makes no difference.
        (_, false) => Ok(Some(Lack::Permission)),
        (known, true) => known.map(|_| None),
    }
}

fn holds(me: &Value) -> bool {
    allowed::Held::of(me).scopes.iter().any(|scope| scope == SHARE_SCOPE)
}

/// 我是誰、我的通道，同時問。通道讀不到的原因留給呼叫的人說。/ Who I am and my tunnels, asked at the same time. Why the tunnels couldn't be read is left to the caller to say.
fn who_and_what(api: &Api) -> Result<(Value, Result<Dashboard>)> {
    std::thread::scope(|scope| {
        let me = scope.spawn(|| api.get("/api/auth/user/profile"));
        let d = dashboard(api);
        let me = me.join().unwrap_or_else(|_| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment."))))?;
        Ok((me, d))
    })
}

/// 分享是我管的：擁有者，或有「管理」。/ Its sharing is mine to manage: its owner, or an ADMIN on it.
fn manages(t: &Value) -> bool {
    t.at("can_share").as_bool() == Some(true)
}

/// 指令上寫的那條通道。`nas@pi` 不收：這裡的帳號是給別人用的，寫在 `--account`。
/// The tunnel a command names. `nas@pi` is not taken: accounts here are what others get, and go into `--account`.
fn tunnel<'a>(tunnels: &'a [Value], raw: &str) -> Result<&'a Value> {
    let typed = raw.trim();
    // 名稱剛好是另一條的編號：分享錯了收不回看過的東西，不猜。/ A name that is another one's id: what is shared by mistake has been seen, so nothing is guessed.
    if let Some((by_name, by_id)) = reads_two_ways(tunnels, typed) {
        return Err(Unsaid(tr!("'{raw}' is the name of tunnel #{} and the id of '{}': name the tunnel the other way to be sure which one is meant.", by_name.at("id"), name_of(by_id))).into());
    }
    if let Some(t) = find_tunnel(tunnels, typed) {
        return Ok(t);
    }
    match target::candidates(typed).into_iter().find_map(|c| Some((find_tunnel(tunnels, &c.tunnel)?, c.account?))) {
        Some((t, account)) => Err(Unsaid(tr!("Write the tunnel by itself here: {}. The accounts others may sign in to go into a flag of their own: --account {account}", name_of(t))).into()),
        None => bail!("{}", target::unknown(&tr!("No tunnel called '{raw}'"), typed, &tunnels.iter().map(name_of).collect::<Vec<_>>())),
    }
}

/// 給人照打的指令裡怎麼寫這條通道：[`tunnel`] 會收、而且讀到的是同一條（打過的照打的寫）。寫不出來的就是為什麼。
/// How a command for the person to type names this tunnel: text that [`tunnel`] takes and reads as the same one (what was typed stays as typed). When there is none, why.
fn as_taken(tunnels: &[Value], device: &Device, typed: Option<&str>) -> Result<String> {
    choose::text_for(tunnels, &device.tunnel, None, typed, &|text| text == text.trim() && reads_two_ways(tunnels, text).is_none())
}

/// 同上，寫在一句話裡的：加好引號。寫不出來的留空格給人填：名稱照打會做到另一條上去。
/// The same inside a sentence, quoted for a shell. One that can't be written is left as a gap to fill: typed by its name, the command would act on another tunnel.
fn in_a_command(tunnels: &[Value], device: &Device, typed: Option<&str>) -> String {
    as_taken(tunnels, device, typed).map_or_else(|_| ts!("<tunnel>").to_string(), |text| choose::shell_word(&text))
}

fn myself(api: &Api) -> Result<Me> {
    Ok(Me::of(&api.get("/api/auth/user/profile")?))
}

/// 回答裡的那份名單。沒有它的回答（中間的代理回的、或伺服器出錯）是沒讀到，不是一份空的名單。
/// The list in an answer. An answer without it (from a proxy on the way, or a server gone wrong) was not read; it is no empty list.
fn listed<'a>(answer: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    answer.at(key).as_array().ok_or_else(|| anyhow!(tr!("Telepy's answer made no sense (there is no \"{key}\" in it); try again in a moment.")))
}

/// 為什麼看不到、改不了分享。/ Why sharing can't be seen or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lack {
    /// 這次登入沒有 `tunnels:share`。/ This sign-in has no `tunnels:share`.
    Permission,
    /// 伺服器還沒有它。/ The server doesn't know it yet.
    Server,
}

impl Lack {
    /// 伺服器這樣拒絕是因為哪一種；別的錯誤是 None。/ Which of the two the server's refusal means; None for any other error.
    fn of(e: &anyhow::Error) -> Option<Lack> {
        let refused = e.downcast_ref::<api::HttpError>().filter(|h| h.status == 403)?;
        match (s(&refused.body, "code"), s(&refused.body, "scope")) {
            ("token_scope", SHARE_SCOPE) => Some(Lack::Permission),
            ("token_scope" | "token_route", _) => Some(Lack::Server),
            _ => None,
        }
    }

    /// 為什麼，和怎麼辦。`me` = 伺服器說這次登入是誰、有什麼；`by` = 用什麼登入的；`keep` = 重新登入時要自己選的（`allowed::Held::to_keep`）。純函式。
    /// Why, and what to do about it. `me` = who the server says this sign-in is and what it has; `by` = what it signs in with; `keep` = what to choose by hand when signing in again (`allowed::Held::to_keep`). Pure.
    fn said(self, server: &str, by: By, me: &Value, keep: &[String]) -> String {
        if machine_of(me).is_some() {
            return match by {
                // 每次都給它的：不拿掉，登入了也還是用它。/ Given with every run: as long as it is, signing in changes nothing.
                By::Token(Some(source)) => tr!("This is a tunnel token (from {source}), and those can't manage sharing. Do it as yourself: leave {source} out, and sign in first if you haven't: telepy login {server}"),
                _ => tr!("This is a tunnel token, and those can't manage sharing. Sign in as yourself instead: telepy login {server}"),
            };
        }
        match (self, by) {
            (Lack::Server, _) => ts!("This Telepy can't manage sharing from the command line yet: update the server, or use the web app.").to_string(),
            // 存著的登入比不過給的 token：叫人去存一個新的，下次用的還是舊的。/ A stored sign-in gives way to a token that is given: told to store a new one, the next run would still use the old.
            (Lack::Permission, By::Token(Some(source))) => tr!(
                "The API token from {source} was not given {SHARE_SCOPE}.\nMake one with tunnels:read and {SHARE_SCOPE} on the API page (it asks you to confirm, since whoever holds it can share your tunnels with anybody on this Telepy), and give that one there instead."
            ),
            (Lack::Permission, By::Token(None)) => tr!(
                "This API token was not given {SHARE_SCOPE}.\nMake one with tunnels:read and {SHARE_SCOPE} on the API page (it asks you to confirm, since whoever holds it can share your tunnels with anybody on this Telepy) and store it: telepy login {server} --with-token -"
            ),
            (Lack::Permission, By::Browser) => {
                let scopes = allowed::Held::of(me).with(&SHARE);
                let how = tr!("This sign-in may not manage sharing: that needs {SHARE_SCOPE}, which the approval page leaves unticked and warns about.\nSign in again and tick \"Share tunnels\": telepy login {server} --scope \"{scopes}\"");
                std::iter::once(how).chain(keep.iter().cloned()).collect::<Vec<_>>().join("\n")
            }
        }
    }

    /// 什麼都做不了的時候：錯誤，結束碼 4（伺服器太舊是 1）。/ When nothing can be done without it: an error, exit code 4 (1 for a server that is too old).
    fn error(self, api: &Api, me: &Value) -> anyhow::Error {
        let by = if api.is_token() { By::Token(api::given().map(|(source, _)| source)) } else { By::Browser };
        let keep = if matches!((self, by), (Lack::Permission, By::Browser)) { allowed::Held::of(me).to_keep(api, &SHARE, false) } else { Vec::new() };
        let message = self.said(&api.server, by, me, &keep);
        match self {
            Lack::Permission => api::Explained { status: 403, message }.into(),
            Lack::Server => anyhow!(message),
        }
    }

    /// 同 [`Lack::error`]，還不知道這次登入有什麼的地方用：問不到就說問不到，不猜它有哪些權限。
    /// As [`Lack::error`], where it isn't known yet what this sign-in has: when that can't be asked, that is the error, and nothing is guessed.
    fn asked(self, api: &Api) -> anyhow::Error {
        api.get("/api/auth/user/profile").map_or_else(|e| e, |me| self.error(api, &me))
    }
}

/// 這次用什麼登入。/ What this run signs in with.
#[derive(Clone, Copy, Debug)]
enum By {
    /// `telepy login`（瀏覽器或代碼）。/ `telepy login`, by browser or code.
    Browser,
    /// API token；給的話是哪裡來的（`TELEPY_TOKEN`……），存著的是 None。/ An API token; where it came from when it was given (`TELEPY_TOKEN`, …), None for a stored one.
    Token(Option<&'static str>),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 能不能給更多，照伺服器說這個帳號有哪些功能；還不說的伺服器當作可以。通道的 token 不是誰的帳號，不能分享是別的原因，要說那一個。
    /// Whether more can be given goes by the features the server says this account has; from one that doesn't say yet, it can. A tunnel's token is nobody's account: that it can't share has another reason, and that one is to be told.
    #[test]
    fn whether_more_can_be_given_is_the_servers_to_say() {
        let _said = crate::lang::Speaking::now(crate::lang::Lang::En);
        let (own, tunnels) = (json!({ "kind": "api_token", "machine": null }), json!({ "kind": "machine_token", "machine": { "tunnel_id": 7, "tunnel_name": "nas", "account": "pi" } }));
        for (features, credential, may) in [
            (json!(["tunnels.share", "terminal"]), &own, true),
            (json!(["terminal"]), &own, false),
            (json!([]), &own, false),
            (Value::Null, &own, true),
            (json!(["terminal"]), &tunnels, true),
        ] {
            let me = Me::of(&json!({ "username": "alice", "features": features, "credential": credential }));
            assert_eq!((me.name.as_str(), me.may_give), ("alice", may), "{features} {credential}");
            let says = me.gives().map_err(|e| (crate::exit_code(&e), e.to_string()));
            let off = "Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.";
            assert_eq!(says, if may { Ok(()) } else { Err((4, off.to_string())) });
        }
    }
    use crate::lang::{Lang, Speaking};

    /// 缺權限時說的，照做就能用：token 兩個權限都要，換在原來給它的地方；重新登入要的是現在有的再加這一個。
    /// What is said about a missing permission works when followed: a token needs both permissions and goes where the old one was given; signing in again asks for what there is and this one.
    #[test]
    fn what_to_do_about_a_missing_permission_works() {
        let _said = Speaking::now(Lang::En);
        let me = json!({ "username": "alice", "credential": { "scopes": ["tunnels:read", "tunnels:delete"] } });
        let confirm = "(it asks you to confirm, since whoever holds it can share your tunnels with anybody on this Telepy)";
        let keep = ["Tick these too.".to_string(), "Only these tunnels.".to_string()];
        for (lack, by, says) in [
            (Lack::Permission, By::Token(Some("TELEPY_TOKEN")), format!("The API token from TELEPY_TOKEN was not given tunnels:share.\nMake one with tunnels:read and tunnels:share on the API page {confirm}, and give that one there instead.")),
            (Lack::Permission, By::Token(None), format!("This API token was not given tunnels:share.\nMake one with tunnels:read and tunnels:share on the API page {confirm} and store it: telepy login https://t.example --with-token -")),
            (Lack::Permission, By::Browser, "This sign-in may not manage sharing: that needs tunnels:share, which the approval page leaves unticked and warns about.\nSign in again and tick \"Share tunnels\": telepy login https://t.example --scope \"tunnels:read tunnels:delete tunnels:share\"\nTick these too.\nOnly these tunnels.".to_string()),
            (Lack::Server, By::Browser, "This Telepy can't manage sharing from the command line yet: update the server, or use the web app.".to_string()),
        ] {
            assert_eq!(lack.said("https://t.example", by, &me, &keep), says, "{lack:?} {by:?}");
        }
        // 通道自己的 token：每次都給它的，留著它就算登入了也還是用它。/ A tunnel's own token: where it is given with every run, signing in changes nothing as long as it is there.
        let machine = json!({ "username": "machine:7:ab", "credential": { "kind": "machine_token", "machine": { "tunnel_id": 7, "tunnel_name": "nas", "account": "pi" } } });
        for (by, says) in [
            (By::Token(Some("TELEPY_TOKEN")), "This is a tunnel token (from TELEPY_TOKEN), and those can't manage sharing. Do it as yourself: leave TELEPY_TOKEN out, and sign in first if you haven't: telepy login https://t.example"),
            (By::Token(None), "This is a tunnel token, and those can't manage sharing. Sign in as yourself instead: telepy login https://t.example"),
        ] {
            assert_eq!(Lack::Permission.said("https://t.example", by, &machine, &keep), says, "{by:?}");
        }
    }

    /// 只有知道伺服器認得它、又有人可以問的時候才重新登入：讀不到就說讀不到，不開瀏覽器去要一個可能沒有的東西。
    /// Signing in again only when the server is known to know it and there is somebody to ask: when that can't be read it says
    /// so, instead of opening a browser for something that may not exist.
    #[test]
    fn signing_in_again_is_only_for_what_the_server_can_give() {
        let unread = || Err(anyhow!("no answer"));
        for (what, known, may_ask, want) in [
            ("it can be asked for", Ok(true), true, Ok(None)),
            ("nobody to ask", Ok(true), false, Ok(Some(Lack::Permission))),
            ("too old a server", Ok(false), true, Ok(Some(Lack::Server))),
            ("too old, and nobody to ask", Ok(false), false, Ok(Some(Lack::Server))),
            ("not known whether it is", unread(), true, Err("no answer")),
            ("not known, and nobody to ask", unread(), false, Ok(Some(Lack::Permission))),
        ] {
            assert_eq!(lacking(known, may_ask).map_err(|e| e.to_string()), want.map_err(str::to_string), "{what}");
        }
    }
}
