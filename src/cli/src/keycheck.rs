//! `telepy ssh / scp / sftp / forward` 交給 OpenSSH 之前的金鑰檢查，與 `telepy keys add / check`。
//! 問 Telepy（`POST /api/reverse/server/{id}/ssh-check`）這台電腦送出的金鑰在每一關會怎樣，被擋就說是哪一關、為什麼、
//! 怎麼修；在終端機上順便問要不要現在修：
//! - Telepy 不認得這把金鑰 → 開瀏覽器到網頁的「新增金鑰」（公鑰已經填好，在網頁按下去；token 永遠不能登記金鑰），等它出現；
//!   這台電腦沒有金鑰就先用 `ssh-keygen` 做一把。這一題問的是整條路（加進 Telepy、放上這台裝置的這個帳號）：答一次好，
//!   網頁按完之後就自己放、自己連，不再問。
//! - 金鑰不在裝置的清單上 → 放上去（只到這個帳號，跟網頁「加我的金鑰」一樣），等 Telepy 裝好；裝置離線就先記著，它回來 Telepy 就裝。
//! - 敏感通道（step-up）→ 開通道頁請你確認，等它確認。
//!
//! 沒有終端機時只說明；確定會失敗的就不交給 OpenSSH（免得多一句看不懂的錯誤），不確定的照樣連。伺服器太舊（沒有這個端點）
//! 就安靜跳過，跟以前一樣。
//!
//! The key check before `telepy ssh / scp / sftp / forward` hand over to OpenSSH, plus `telepy keys add / check`.
//! Telepy is asked what happens to the offered keys at each hop; a refusal is explained (which hop, why, the fix), and
//! in a terminal it offers to fix it now: register the key in the browser (the web's add dialog, prefilled; tokens can
//! never register keys), create one with `ssh-keygen` first when there is none, put the key on the device's list
//! (only this account) and wait for it to be installed (with the device offline it stays on the list, and Telepy installs it
//! once the device is back), or confirm a step-up in the web. The question about a key
//! Telepy doesn't know covers the whole way in (add it, put it on this device for this account): after one yes and
//! the click in the web it goes on by itself and asks nothing more. Without a terminal it only
//! explains; certain failures stop before OpenSSH, uncertain ones connect anyway. An older server (no endpoint) is
//! skipped quietly, as before.

use crate::lang::noun;
use crate::json::JsonAt;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use reqwest::Method;
use serde_json::{json, Value};
use telepy_carrier::Locked;

use crate::api::{Api, HttpError, NotJustNow};
use crate::keys::{self, Ctx, Explained, LocalKey, Offered, Ran, Tone};
use crate::{color, creds, prefs, ui};

/// 被擋下、說明已經印過：不再印 `telepy: …`，結束碼 1。/ Stopped with the explanation already printed: exit 1, no extra line.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for Stopped {}

/// 要檢查的那一條：隧道與帳號。/ What is checked: the tunnel and the account.
pub struct Target<'a> {
    pub tunnel_id: i64,
    pub tunnel: &'a str,
    pub account: &'a str,
}

/// 能不能在終端機上問（標準輸入與標準錯誤都是終端機）。/ Whether we may ask (stdin and stderr are terminals).
pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// 問是 / 否（Enter = 是）。沒有終端機，或沒有回答（Ctrl+D）= None。/ Ask yes / no (Enter = yes); None without a terminal, or without an answer (Ctrl+D).
fn ask(question: &str) -> Option<bool> {
    crate::ask(&format!("{question} [Y/n] ")).map(|answer| matches!(answer.as_str(), "" | "y" | "yes"))
}

/// 一個問題的說明：第一行帶記號，其餘是建議；給人看時照終端機的寬度折行（記號在給腳本的格式裡也有）。
/// A problem explained: the first line carries the mark, the rest is advice; for people it wraps to the terminal's
/// width (the mark is part of the script format too).
fn say(x: &Explained) {
    let mark = match x.tone {
        Tone::Bad => ui::Mark::Bad,
        Tone::Warn => ui::Mark::Warn,
    };
    for (i, line) in x.lines.iter().enumerate() {
        if i == 0 {
            ui::flag(mark, line);
        } else {
            ui::tell(color::PLAIN, line);
        }
    }
}

fn good(line: &str) {
    ui::flag(ui::Mark::Ok, line);
}

fn waiting(line: &str) {
    eoutln!("{} {line}", color::err(color::DIM, "…"));
}

/// 問一次最多等多久。/ The longest one question may take.
const LONGEST: Duration = Duration::from_secs(15);

/// 送出的金鑰在每一關會怎樣。`look` = 要不要 Telepy 現在登入裝置，看那個帳號的金鑰檔：`None` 照它自己的規則（說金鑰「不在」之前才看），
/// `Some(true)` 要知道裝置現在的樣子，`Some(false)` 不用（等的時候一直重問，不為這個一直登入裝置）。
/// What happens to the offered keys at each hop. `look` = whether Telepy signs in to the device now to look at that account's key
/// file: `None` by its own rule (only before it says a key "isn't there"), `Some(true)` to know how the device is now, `Some(false)`
/// not at all (asked again and again while waiting, which should not sign in to the device over and over).
fn check(api: &Api, t: &Target, offered: &Offered, look: Option<bool>) -> Result<Value> {
    let mut body = asks(t.account, offered);
    if let (Some(fields), Some(now)) = (body.as_object_mut(), look) {
        fields.insert("read_now".into(), json!(now));
    }
    api.json_timeout(Method::POST, &check_of(t.tunnel_id), Some(&body), Some(LONGEST))
}

fn check_of(tunnel: i64) -> String {
    format!("/api/reverse/server/{tunnel}/ssh-check")
}

fn asks(account: &str, offered: &Offered) -> Value {
    json!({ "account": account, "fingerprints": offered.fingerprints() })
}

/// 搶先在算的金鑰（[`ask_early`]）：照哪一份設定，與算好的結果。/ The keys being worked out early ([`ask_early`]): by which config, and what comes of it.
static AHEAD: Mutex<Option<(String, Receiver<Offered>)>> = Mutex::new(None);

/// 上次連過的：照那次留下的設定檔先算會送哪些金鑰，先問起來（[`Api::ask_early`]）。這次的設定還是那一份的話，[`before_ssh`] 用的就是它們。
/// Connected to before: which keys are offered is worked out by the config that was left then, and asked about early
/// ([`Api::ask_early`]). When this time's config is still that one, both are what [`before_ssh`] uses.
pub fn ask_early(api: &Api, tunnel: i64, account: &str, config: &Path, alias: &str, extra: &[String]) -> Result<()> {
    if std::env::var_os("TELEPY_NO_KEY_CHECK").is_some() {
        return Ok(());
    }
    let Ok(text) = std::fs::read_to_string(config) else { return Ok(()) };
    let (tell, told) = std::sync::mpsc::channel();
    *AHEAD.locked() = Some((text, told));
    let (account, config, alias, extra) = (account.to_string(), config.to_path_buf(), alias.to_string(), extra.to_vec());
    api.ask_early(Method::POST, &check_of(tunnel), Some(LONGEST), move || {
        let offered = keys::offered(&config, &alias, &extra, &creds::home_dir());
        let body = asks(&account, &offered);
        let _ = tell.send(offered);
        Some(body)
    })
}

/// 搶先算好的，如果設定還是那一份。/ What was worked out early, if the config is still the one it went by.
fn offered_early(config: &Path) -> Option<Offered> {
    let (text, told) = AHEAD.locked().take()?;
    if std::fs::read_to_string(config).is_ok_and(|now| now == text) { told.recv().ok() } else { None }
}

fn problems(v: &Value) -> Vec<String> {
    v["problems"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// 每 1.5 秒問一次，直到不用再等了（`done`）：回那個答案；時限到了 = None。
/// Ask every 1.5 s until there is nothing more to wait for (`done`): that answer; None once the time is up.
fn wait_check(api: &Api, t: &Target, offered: &Offered, limit: Duration, done: impl Fn(&Value) -> bool) -> Result<Option<Value>> {
    wait_until(limit, Duration::from_millis(1500), || Ok(Some(check(api, t, offered, Some(false))?).filter(|answer| done(answer))))
}

/// 每 `every` 看一次（`look`），看到了就回它，到 `limit` 還沒有 = None。一次沒問到答案（[`says_nothing`]）不是結果：說一聲
/// 還在等、再看；從頭到尾都沒問到才是那個錯誤。被拒絕是答案，馬上停。
/// Look every `every` until `look` has something, None once `limit` has passed. A look that got no answer
/// ([`says_nothing`]) is not the outcome: it is said once that the wait goes on, and looked at again; only when none
/// ever came is it that error. A refusal is an answer and stops at once.
fn wait_until<T>(limit: Duration, every: Duration, mut look: impl FnMut() -> Result<Option<T>>) -> Result<Option<T>> {
    let start = Instant::now();
    let (mut answered, mut unanswered) = (false, None);
    while start.elapsed() < limit {
        std::thread::sleep(every);
        match look() {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => answered = true,
            Err(e) if says_nothing(&e) => {
                if unanswered.replace(e).is_none() {
                    waiting(ts!("Telepy isn't answering just now; still waiting…"));
                }
            }
            Err(e) => return Err(e),
        }
    }
    unanswered.filter(|_| !answered).map_or(Ok(None), Err)
}

/// 做過、等過之後再問一次（`look` 見 [`check`]）。一次沒問到答案就再問（一共三次）：人剛從瀏覽器回來，為了一次沒答到而結束最冤。
/// The check after something was done or waited for (`look` as in [`check`]). Without an answer it is asked again (three times in all):
/// the person has just come back from the browser, and ending over one unanswered look would be the worst moment for it.
fn check_again(api: &Api, t: &Target, offered: &Offered, look: Option<bool>) -> Result<Value> {
    let mut left = 2u8;
    loop {
        match check(api, t, offered, look) {
            Err(e) if left > 0 && says_nothing(&e) => {
                left = left.saturating_sub(1);
                std::thread::sleep(Duration::from_millis(1500));
            }
            answer => return answer,
        }
    }
}

/// 這個錯誤是不是「沒問到答案」：連不上、逾時、代理或伺服器一時出錯、登入這次沒換成（還在）。被拒絕（401、403……）
/// 是答案。等的時候靠它分辨：人可能正在瀏覽器那邊按，回來時這裡不該為了一次沒答到就已經結束了。純函式。
/// Whether an error means no answer came: unreachable, timed out, a proxy's or the server's passing error, a sign-in
/// not renewed this time (still there). A refusal (401, 403, …) is an answer. The waits go by it: the person may be
/// clicking in the browser meanwhile, and should not come back to a telepy that ended over one unanswered look. Pure.
fn says_nothing(e: &anyhow::Error) -> bool {
    match e.downcast_ref::<HttpError>() {
        Some(h) => matches!(h.status, 408 | 429 | 500..=599),
        None => e.downcast_ref::<crate::unreached::Unreached>().is_some() || e.downcast_ref::<NotJustNow>().is_some(),
    }
}

/// 加進 Telepy 的一把：它在這台電腦上的檔案、公鑰那一行，和指紋。/ A key added to Telepy: its file on this computer, its public line, and its fingerprint.
pub struct Added {
    file: PathBuf,
    line: String,
    fingerprint: String,
}

/// [`report`] 問的是哪些金鑰進不進得去。/ Which keys [`report`] asks about.
pub enum Keys<'a> {
    /// ssh 連這台裝置時會送的：照 telepy 寫的設定，每看一次就重新算（中間可能剛做好一把，或人在網頁那邊的時候換過）。
    /// What ssh offers for this device: by the config telepy wrote, worked out anew for each look (one may just have been
    /// made, or replaced while the person was in the web).
    Offered { config: &'a Path, alias: &'a str },
    /// 剛加的那一把，只有它。它的私鑰不一定在這台電腦上（手機的金鑰），而 ssh 會送的別的一把進得去，不表示這一把放好了。
    /// The one just added and no other. Its private half need not be on this computer (a phone's key), and another key
    /// that ssh offers getting in says nothing about this one having been put there.
    Added(&'a Added),
}

impl Keys<'_> {
    /// 問的是這些的，是哪個指令。/ The command that asks about these.
    fn ran(&self) -> Ran<'_> {
        match self {
            Keys::Offered { .. } => Ran::Check,
            Keys::Added(k) => Ran::Add(&k.file),
        }
    }

    fn now(&self, home: &Path) -> Offered {
        match self {
            Keys::Offered { config, alias } => keys::offered(config, alias, &[], home),
            Keys::Added(k) => {
                // `LocalKey::path` 是私鑰那個檔：說明會自己接上 `.pub`。/ `LocalKey::path` is the private key's file: the explanations put `.pub` after it.
                let private = if k.file.extension().is_some_and(|e| e == "pub") { k.file.with_extension("") } else { k.file.clone() };
                Offered { keys: vec![LocalKey { fingerprint: k.fingerprint.clone(), line: k.line.clone(), path: Some(private) }], unreadable: Vec::new() }
            }
        }
    }

    /// 路上的第一關：這台電腦送得出哪些；剛加的那一把只說是哪個檔，不說這台電腦會送它。
    /// The first hop of the way: which keys this computer offers; of the one just added only its file is said, not that
    /// this computer offers it.
    fn hop(&self, offered: &Offered, home: &Path) -> Row {
        let path = |k: &LocalKey| k.path.as_ref().map(|p| keys::display_path(p, home)).unwrap_or_else(|| ts!("ssh agent").into());
        if let Keys::Added(k) = self {
            return (Hop::Ok, ts!("the key added").into(), keys::display_path(&k.file, home));
        }
        let text = match offered.keys.len() {
            0 => ts!("no SSH key found").to_string(),
            n => tr!("offers {}: {}", if crate::ui::human() { crate::ui::count(n, noun::KEY) } else { format!("{n} key(s)") }, offered.keys.iter().map(path).collect::<Vec<_>>().join(ts!(", "))),
        };
        (if offered.keys.is_empty() { Hop::Bad } else { Hop::Ok }, ts!("this computer").into(), text)
    }
}

/// 這次執行裡，人答應過的事。/ What the person said yes to in this run.
#[derive(Default)]
struct Agreed {
    /// `--yes`：放上裝置都不問。/ `--yes`: putting a key on the device is never asked about.
    yes: bool,
    /// 那一題說的、加進 Telepy 的那一把。/ The key the question named, added to Telepy.
    added: Option<Added>,
    /// 那一題問的是不是整條路（[`whole_way`]）：是的話，之後把那一把放上裝置不再問（[`Self::covers`]）。
    /// Whether that question was about the whole way in ([`whole_way`]): then putting that key on the device is not asked
    /// about again ([`Self::covers`]).
    whole_way: bool,
    /// 問的當下通道就要在網頁確認（說明就印在那一題上面）：之後開確認頁不再問。等的時候才冒出來的確認照樣問。
    /// The tunnel asked for the confirmation in the web when the question was put (its explanation stood right above
    /// it): opening that page is not asked about again. One that only turns up during the wait is asked about.
    confirm: bool,
}

impl Agreed {
    /// 答應的那一把加好了；`problems` = 問的當下擋著的。/ The key agreed to is added; `problems` = what was in the way when the
    /// question was put.
    fn adds(&mut self, added: Added, problems: &[String]) {
        self.added = Some(added);
        self.whole_way = whole_way(problems);
        self.confirm = self.whole_way && problems.iter().any(|p| p == "step_up");
    }

    /// 包不包括把這個答案說的金鑰放上裝置：答應的是整條路，而且就是那一把。Telepy 說的是另一把（這台電腦送的不只一把）就要再問。
    /// Whether it covers putting the key this answer speaks of on the device: the yes was for the whole way in, and for that very key.
    /// When Telepy speaks of another one (this computer offers more than one) that is asked about.
    fn covers(&self, answer: &Value) -> bool {
        self.yes || (self.whole_way && self.added.as_ref().is_some_and(|k| speaks_of(answer, &k.fingerprint)))
    }

    /// 擋著的是不是都是說好接著要做的：在網頁確認、把剛加的金鑰放上裝置。那不是又被擋了一次。還有別的擋著（裝置剛好離線）就不是，因為
    /// 做不到那裡。
    /// Whether all that is in the way is what was agreed to come next: confirming in the web, putting the key just added on the device.
    /// That is not another refusal. Not with something else in the way (the device just went offline), since telepy won't get that far.
    fn to_all_of(&self, answer: &Value) -> bool {
        problems(answer).iter().all(|p| match p.as_str() {
            "step_up" => self.confirm,
            "not_on_device" | "not_listed" => self.covers(answer),
            _ => false,
        })
    }
}

/// 為了什麼檢查。/ What a check is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// 要連線：金鑰不在裝置上、又說不用放，就直接連連看。/ To connect: with a no to putting the key on the device, it connects and sees.
    Connecting,
    /// 看哪裡擋著；`waits` = 清單上的還沒裝好時，等它一下。/ To see what is in the way; `waits`: a key that is on the list and not installed yet is waited for a little.
    Looking { waits: bool },
}

/// 擋在最前面的那一樣，修過之後（[`put_right`]）。/ What is first in the way, once a hand was laid on it ([`put_right`]).
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// 好了，或者不用再等了：再問一次，接著修下一樣。/ Done, or nothing left to wait for: ask again, and on to the next thing.
    GoOn,
    /// 沒有成：再問一次，照那時的樣子說，不再試。/ It came to nothing: ask again and say how it stands by then; nothing more is tried.
    Settle,
    /// 什麼都沒做（修不了、說不用、沒有人可以問）：剛才的答案就是最後的樣子。/ Nothing was done (it can't be put right, the answer was
    /// no, there is nobody to ask): the last answer is how it stands.
    Stop,
}

/// 擋在最前面的那一樣，能修就修：把金鑰加進 Telepy、請人在網頁確認、放上裝置、等它裝好。`telepy ssh` 與 `telepy keys check` 都走這裡，
/// 做過之後照 [`Next`] 再問一次：成不成、等的時候又變了什麼，都由那個答案說。
/// Put right what is first in the way, where that is possible: add the key to Telepy, have the person confirm in the web, put it on the
/// device, wait until it is installed. `telepy ssh` and `telepy keys check` both go this way, and ask again after it as [`Next`] says:
/// whether it worked, and what else changed during a wait, is for that answer to say.
fn put_right(api: &Api, t: &Target, offered: &Offered, answer: &Value, agreed: &mut Agreed, check_for: For) -> Result<Next> {
    let probs = problems(answer);
    // 裝置離線：放上它的清單用不到它，裝上去的事等它回來 Telepy 自己會做。要連線的就到這裡為止，除非說好了要放。
    // The device is offline: putting a key on its list takes no device, and installing it Telepy does by itself once the device is back. What connects ends
    // here, unless putting it there was agreed to.
    let writes_it_down = check_for != For::Connecting || agreed.covers(answer);
    let first = match probs.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["offline", place @ ("not_on_device" | "not_listed"), ..] if writes_it_down => Some(place),
        [first, ..] => Some(first),
        [] => None,
    };
    match first {
        // 加過了 Telepy 還是說沒有：ssh 這次不送那一把，再加一次也一樣（怎麼說見 [`in_words`]）。/ Added, and Telepy still knows none: ssh
        // doesn't offer that one this time, and adding again would change nothing (what is said: [`in_words`]).
        Some("no_key") if agreed.added.is_none() => Ok(match offer_register(api, t, offered, whole_way(&probs))? {
            Some(added) => {
                agreed.adds(added, &probs);
                Next::GoOn
            }
            None => Next::Stop,
        }),
        Some("step_up") => offer_step_up(api, t, offered, agreed.confirm),
        Some("not_on_device" | "not_listed") => offer_place(api, t, offered, answer, agreed.covers(answer), check_for),
        Some("pending") if check_for != (For::Looking { waits: false }) => wait_installed(api, t, offered),
        _ => Ok(Next::Stop),
    }
}

/// 擋著的每一樣（不認得的除外）和怎麼說它。/ Everything in the way (but for what it doesn't know), and how it is said.
fn in_words(api: &Api, t: &Target, answer: &Value, offered: &Offered, agreed: &Agreed, ran: Ran) -> Vec<(String, Explained)> {
    let home = creds::home_dir();
    let telepy = crate::cmd::choose::telepy();
    let ctx = Ctx { ran, telepy: &telepy, server: &api.server, tunnel: t.tunnel, tunnel_id: t.tunnel_id, account: t.account, home: &home };
    let words = |p: &str| match &agreed.added {
        Some(added) if p == "no_key" && !offered.keys.iter().any(|k| k.fingerprint == added.fingerprint) => Some(not_offered(&added.file, &home)),
        _ => keys::explain(p, answer, offered, &ctx),
    };
    problems(answer).into_iter().filter_map(|p| words(&p).map(|x| (p, x))).collect()
}

/// 加了金鑰之後，剩下的 telepy 是不是都能自己接著做完（放上裝置、開網頁請人確認）。有它做不了的（沒有權限、不能用這個
/// 帳號、裝置離線、不認得的問題）就不是：那一題只問加金鑰，不答應做不到的事。純函式。
/// Whether, once a key is added, telepy can go on to the end by itself (put it on the device, open the page to
/// confirm). Not when something is in the way that it can't put right (no access, an account that isn't allowed, a
/// device that is offline, a problem it doesn't know): the question then asks about adding the key only, and promises
/// nothing it can't do. Pure.
fn whole_way(problems: &[String]) -> bool {
    problems.iter().all(|p| matches!(p.as_str(), "no_key" | "step_up"))
}

fn open(url: &str) {
    if std::env::var_os("TELEPY_NO_BROWSER").is_some() || !crate::oauth::open_browser(url) {
        ui::tell(color::PLAIN, &tr!("  Open this in your browser: {url}"));
    }
}

fn declined_key(t: &Target, fp: &str) -> String {
    format!("{}:{}:{fp}", t.tunnel_id, t.account)
}

/// `telepy ssh` 之前：Telepy 知道的部分都沒問題 = Ok；確定會失敗又沒修好 = [`Stopped`]（說明已印）。
/// Before `telepy ssh`: Ok when nothing Telepy knows of is in the way; [`Stopped`] (explained) on a certain failure.
/// `own_key` = 這次自己指定了金鑰。/ `own_key` = this connection named its key.
pub fn before_ssh(api: &Api, t: &Target, config: &Path, alias: &str, extra: &[String], own_key: bool) -> Result<()> {
    if std::env::var_os("TELEPY_NO_KEY_CHECK").is_some() {
        return Ok(());
    }
    let home = creds::home_dir();
    let mut offered = offered_early(config).unwrap_or_else(|| keys::offered(config, alias, extra, &home));
    // 伺服器太舊、token 不能用這個端點、網路一時不通：照以前直接交給 OpenSSH。/ Older server etc.: hand over as before.
    let Ok(mut v) = check(api, t, &offered, None) else { return Ok(()) };
    if v.at("ready") == true {
        return Ok(());
    }
    ui::quiet();
    // 擋著的說明過了沒：做過一樣就重新說，之前說的已經在上面很遠的地方，也可能不是那樣了。/ Whether what is in the way was explained: anew
    // after each thing done, since what was said before is far up by then and may no longer hold.
    let (mut agreed, mut said) = (Agreed::default(), false);
    for _round in 0..5 {
        if !agreed.to_all_of(&v) {
            in_words(api, t, &v, &offered, &agreed, Ran::Connect { own_key }).iter().for_each(|(_, x)| say(x));
            said = true;
        }
        let next = put_right(api, t, &offered, &v, &mut agreed, For::Connecting)?;
        if next == Next::Stop {
            break;
        }
        said = false;
        // 會送哪些金鑰也重新看：可能就是剛做出來的那一把，開始時還沒有。/ Which keys are offered is looked at again too: it may be
        // the one just made, which was not there at the start.
        offered = keys::offered(config, alias, extra, &home);
        v = match check_again(api, t, &offered, None) {
            Ok(v) => v,
            // 問不到結果：跟一開始問不到一樣，交給 OpenSSH（多半進得去），不在這時候結束。
            // No answer: as when the first check gets none, OpenSSH takes over (it will most likely get in) instead of ending here.
            Err(e) if says_nothing(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        if v.at("ready") == true {
            good(ts!("Ready; connecting."));
            return Ok(());
        }
        if next == Next::Settle {
            break;
        }
    }
    // 不再試了，照最後的樣子：確定進不去就說清楚、停在這裡（不能一句話都沒有就停），不然就連連看。
    // Nothing more is tried, and it goes by how it stands in the end: certain to be refused, that is explained and it stops here
    // (never without a word), else it connects and sees.
    let left = problems(&v);
    let refused = left.iter().any(|p| keys::certain(p, &offered));
    let still_pending = !refused && left.iter().any(|p| p == "pending");
    if !said {
        in_words(api, t, &v, &offered, &agreed, Ran::Connect { own_key }).iter().filter(|(p, _)| !(still_pending && p == "pending")).for_each(|(_, x)| say(x));
    }
    if refused {
        return Err(Stopped.into());
    }
    if still_pending {
        ui::flag(ui::Mark::Warn, ts!("Still not installed; trying anyway."));
    }
    Ok(())
}

/// Telepy 不認得送出的金鑰：問要不要現在登記（沒有就先做一把），並放上這台裝置的這個帳號。一題問完整條路：網頁加完之後
/// 說的是「telepy 會自己接著做」，人多半還在瀏覽器那邊，回來時不該有第二題等著。回加進去的那一把；說不用 = None。
/// Telepy knows none of the offered keys: offer to register one (creating it first when there is none) and to put it
/// on this device for this account. One question for the whole way in: once the key is added the web says "telepy
/// carries on by itself", and the person, likely still in the browser, should not come back to a second question.
/// Returns the key that was added; None when declined. `whole` = [`whole_way`]: without it only adding the key is
/// asked about (and done).
fn offer_register(api: &Api, t: &Target, offered: &Offered, whole: bool) -> Result<Option<Added>> {
    let home = creds::home_dir();
    let question = match (offered.first_file().and_then(|k| k.path.as_ref()), whole) {
        (Some(p), true) => tr!("Add {}.pub to Telepy and put it on {} for {} now? It opens {} in your browser.", keys::display_path(p, &home), t.tunnel, t.account, api.server),
        (Some(p), false) => tr!("Add {}.pub to Telepy now? It opens {} in your browser.", keys::display_path(p, &home), api.server),
        (None, true) if offered.keys.is_empty() => tr!("Create a key with ssh-keygen, add it to Telepy and put it on {} for {} now?", t.tunnel, t.account),
        (None, false) if offered.keys.is_empty() => ts!("Create a key with ssh-keygen and add it to Telepy now?").to_string(),
        (None, _) => return Ok(None),
    };
    if ask(&question) != Some(true) {
        return Ok(None);
    }
    register(api, offered, None, None).map(Some)
}

/// 加進 Telepy 了，可是 ssh 這次不送它：說明與下一步。ssh 讀的是 telepy 寫的設定（`-F`），不是 `~/.ssh/config`，所以會這樣
/// 幾乎都是這次指令自己指定了金鑰（`-i`、`--identity`、`--ssh-opt`）。建議不寫死 `-i`：`telepy rsync` 的 `-i` 是 rsync 的
/// 選項，照著打會把私鑰當成要傳的檔。純函式。
/// Added to Telepy, yet ssh doesn't offer it this time: the explanation and what to do. ssh reads the config telepy
/// wrote (`-F`), not `~/.ssh/config`, so this is nearly always a key named by the command itself (`-i`, `--identity`,
/// `--ssh-opt`). The advice names no flag to type: `-i` belongs to rsync in `telepy rsync`, where it would make the
/// private key a file to send. Pure.
fn not_offered(file: &Path, home: &Path) -> Explained {
    let key = keys::display_path(file, home);
    Explained {
        tone: Tone::Bad,
        lines: vec![
            tr!("ssh still doesn't offer {key} for this connection, so Telepy's gateway would refuse it: the keys it sends were probably named on the command line (-i, --identity or --ssh-opt)."),
            tr!("  Run it again without that option, or name {key} with it."),
        ],
    }
}

/// 敏感隧道：開隧道頁請網頁確認，等確認。`yes` = 不問（這次已經答應走完整條路）。
/// Step-up: open the tunnel page and wait for the confirmation. `yes` = don't ask (the whole way in was agreed to).
fn offer_step_up(api: &Api, t: &Target, offered: &Offered, yes: bool) -> Result<Next> {
    if !yes && ask(ts!("Open it in your browser and wait here for the confirmation?")) != Some(true) {
        return Ok(Next::Stop);
    }
    open(&keys::step_up_url(&api.server, t.tunnel_id));
    waiting(ts!("Waiting for you to confirm in the browser (Ctrl+C to stop)…"));
    let confirmed = |v: &Value| v.at("step_up").at("confirmed") == true || v.at("step_up").at("required") == false;
    if wait_check(api, t, offered, Duration::from_secs(600), confirmed)?.is_none() {
        return Ok(Next::Settle);
    }
    good(ts!("Confirmed for 15 minutes."));
    Ok(Next::GoOn)
}

/// 金鑰不在裝置的清單上：放上去（只到這個帳號），等 Telepy 裝好。`yes` = 不問（[`Agreed::covers`]）。要連線的說不用，就讓 ssh 試，而且記著：同一把金鑰、同一個帳號、同一台裝置不再問。
/// The key isn't on the device's list: put it there (this account only) and wait for the install. `yes` = don't ask
/// ([`Agreed::covers`]). A no when it is about to connect lets ssh try, and is remembered: the same key, account and device aren't asked about again.
fn offer_place(api: &Api, t: &Target, offered: &Offered, v: &Value, yes: bool, check_for: For) -> Result<Next> {
    let key = v.at("device").at("key");
    // Telepy 的回答裡沒有可以放的金鑰或帳號。/ Telepy's answer names no key or account to place.
    let (Some(key_id), Some(accounts)) = (key.at("id").as_i64(), v.at("device").at("place_accounts").as_array()) else { return Ok(Next::Stop) };
    let fp = key["fingerprint"].as_str().unwrap_or_default();
    let name = key["name"].as_str().unwrap_or("?");
    let (connecting, away) = (check_for == For::Connecting, v.at("tunnel").at("online") == false);
    if !yes {
        if connecting && prefs::declined(&api.server, &declined_key(t, fp)) {
            return Ok(Next::Stop);
        }
        let q = if connecting {
            tr!("Put \"{name}\" on {}'s key list for {} now? (n = try anyway; won't ask this again)", t.tunnel, t.account)
        } else if away {
            tr!("Put \"{name}\" on {}'s key list for {} now? It is offline, so Telepy installs it once it is back.", t.tunnel, t.account)
        } else {
            tr!("Put \"{name}\" on {}'s key list for {} now? Telepy installs it within seconds.", t.tunnel, t.account)
        };
        let answer = ask(&q);
        if answer == Some(false) && connecting {
            let _ = prefs::decline(&api.server, &declined_key(t, fp));
        }
        if answer != Some(true) {
            return Ok(Next::Stop);
        }
    }
    let body = json!({ "user_key_ids": [key_id], "accounts": accounts });
    let ticked_in_web = match api.json(Method::POST, &format!("/api/reverse/server/{}/device-keys", t.tunnel_id), Some(&body)) {
        Ok(_) if away => {
            ui::tell(color::PLAIN, &tr!("  On the list; {} is offline, so Telepy installs it once the device is back.", t.tunnel));
            return Ok(Next::Settle);
        }
        Ok(_) => {
            waiting(&tr!("On the list; waiting for Telepy to install it on {} for {}…", t.tunnel, t.account));
            false
        }
        // 這次的登入不能改金鑰清單（沒有 ssh:exec）：到網頁放。沒有終端機就沒有人會去放，照伺服器說的馬上結束，不打開網頁空等。
        // This sign-in can't change key lists: do it in the web. Without a terminal there is nobody to do that, so it ends at once with what the server said, instead of opening a page and waiting.
        Err(e) if interactive() && e.downcast_ref::<HttpError>().is_some_and(|h| h.status == 403) => {
            ui::tell(color::PLAIN, &tr!("  Your sign-in can't change key lists here ({}).", e.downcast_ref::<HttpError>().and_then(|h| h.body.at("code").as_str()).unwrap_or("forbidden")));
            ui::tell(color::PLAIN, &tr!("  Tick \"{name}\" for {} on {}'s key panel in the browser instead.", t.account, t.tunnel));
            open(&keys::device_url(&api.server, t.tunnel_id));
            waiting(ts!("Waiting for the key to reach the device (Ctrl+C to stop)…"));
            true
        }
        Err(e) => return Err(e),
    };
    let limit = Duration::from_secs(if ticked_in_web { 600 } else { 45 });
    let there = wait_check(api, t, offered, limit, |v| !on_its_way(v, ticked_in_web))?.filter(|last| in_its_way(last).is_empty());
    // 進得去的也許是別的一把（這一把 Telepy 會自己接著裝）：是這一把才說它裝好了。/ It may be another key that gets in by now (Telepy goes
    // on installing this one by itself): only this one is said to be installed.
    if there.as_ref().is_some_and(|last| speaks_of(last, fp)) {
        good(&tr!("\"{name}\" is installed on {} for {}.", t.tunnel, t.account));
    }
    Ok(if there.is_some() { Next::GoOn } else { Next::Settle })
}

/// 在清單上、還不在裝置上：等 Telepy 裝，最多 30 秒。/ On the list, not on the device yet: wait for Telepy to install it, 30 s at most.
fn wait_installed(api: &Api, t: &Target, offered: &Offered) -> Result<Next> {
    waiting(&tr!("Waiting for Telepy to install it on {} (up to 30 s)…", t.tunnel));
    let over = wait_check(api, t, offered, Duration::from_secs(30), |v| !on_its_way(v, false))?;
    Ok(if over.is_some() { Next::GoOn } else { Next::Settle })
}

/// 金鑰要到裝置上，擋著它的。要在網頁確認身分的不算：那是它到了之後的事。/ What is in the way of a key getting to the device. A
/// confirmation in the web isn't: that comes once the key is there.
fn in_its_way(v: &Value) -> Vec<String> {
    problems(v).into_iter().filter(|p| p != "step_up").collect()
}

/// 還值得等：在清單上，等著裝；`ticked_in_web` = 要人到網頁勾的，勾之前就是不在清單上（裝置離線也勾得了）。其他的（裝好了、在清單上而裝置
/// 離線、裝不上去……）再等也一樣。
/// Still worth waiting for: on the list, about to be installed; `ticked_in_web`: somebody is to tick it in the web, which takes no device, and until they do
/// it isn't on the list. With anything else (it is there, it is on the list of a device that is offline, it can't be installed …) waiting changes nothing.
fn on_its_way(v: &Value, ticked_in_web: bool) -> bool {
    match in_its_way(v).iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pending", ..] => true,
        ["not_listed" | "not_on_device", ..] | ["offline", "not_listed" | "not_on_device", ..] => ticked_in_web,
        _ => false,
    }
}

/// 這個答案說的是不是這一把。照指紋：同一列的公鑰可以換掉。/ Whether this answer speaks of that key. By its fingerprint: the public key
/// behind an id can be replaced.
fn speaks_of(answer: &Value, fingerprint: &str) -> bool {
    answer.at("device").at("key").at("fingerprint").as_str() == Some(fingerprint)
}

/// 你在 Telepy 的金鑰（`GET /api/reverse/user/keys`）。/ Your keys in Telepy.
pub fn my_keys(api: &Api) -> Result<Vec<Value>> {
    Ok(api.get("/api/reverse/user/keys")?.as_array().cloned().unwrap_or_default())
}

/// 用 `ssh-keygen` 做一把 `~/.ssh/id_ed25519`（ssh-keygen 自己問密碼）。/ Create `~/.ssh/id_ed25519` (ssh-keygen asks for the passphrase).
fn create_key() -> Result<std::path::PathBuf> {
    let home = creds::home_dir();
    let dir = home.join(".ssh");
    let path = dir.join("id_ed25519");
    if path.exists() {
        bail!(tr!("{path} already exists but its public half couldn't be read; add it with `telepy keys add {path}.pub`.", path = path.display()));
    }
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let comment = format!("{}@{}", std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default(), keys::name_base(&keys::hostname()));
    let status = std::process::Command::new("ssh-keygen").args(["-t", "ed25519", "-C", &comment, "-f"]).arg(&path).status().map_err(|e| anyhow!(tr!("cannot run ssh-keygen ({e}); is OpenSSH installed?")))?;
    if !status.success() || !path.exists() {
        bail!(tr!("ssh-keygen didn't create {}", path.display()));
    }
    good(&tr!("Created {} (keep the private half on this computer).", keys::display_path(&path, &home)));
    Ok(path)
}

/// 登記一把金鑰：網頁的「新增金鑰」視窗先填好，使用者在網頁按下去；然後等它出現在 `GET /api/reverse/user/keys`。
/// 回登記好的那一把。`file` = 指定的檔案（否則 ssh 送出的第一把有檔案的、再不然做一把）。
/// Register a key: the web's add dialog is prefilled and the person confirms it there; then wait until it shows up in
/// `GET /api/reverse/user/keys`. Returns the registered key. `file` = a given file (else the first offered key with a file,
/// else a new one).
pub fn register(api: &Api, offered: &Offered, file: Option<&Path>, name: Option<&str>) -> Result<Added> {
    let home = creds::home_dir();
    let (line, shown, at) = match file {
        Some(f) => (keys::public_of(f).ok_or_else(|| anyhow!(tr!("{} is not an SSH public key (or a private key whose public half can be read)", f.display())))?, f.display().to_string(), f.to_path_buf()),
        None => match offered.first_file() {
            Some(k) => {
                let at = k.path.clone().unwrap_or_else(|| PathBuf::from("?"));
                (k.line.clone(), format!("{}.pub", keys::display_path(&at, &home)), at)
            }
            None => {
                let p = create_key()?;
                (keys::public_of(&p).ok_or_else(|| anyhow!(tr!("can't read {}.pub", p.display())))?, format!("{}.pub", keys::display_path(&p, &home)), p)
            }
        },
    };
    let fp = keys::fingerprint(&line).ok_or_else(|| anyhow!(ts!("not an SSH public key")))?;
    let mine = my_keys(api)?;
    if let Some(k) = mine.iter().find(|k| k["fingerprint"].as_str() == Some(fp.as_str())) {
        good(&tr!("{shown} is already in Telepy as \"{}\".", k["host_friendly_name"].as_str().unwrap_or("?")));
        return Ok(Added { file: at, line, fingerprint: fp });
    }
    let taken: Vec<String> = mine.iter().filter_map(|k| k["host_friendly_name"].as_str().map(str::to_string)).collect();
    let name = name.map(str::to_string).unwrap_or_else(|| keys::unique_name(&keys::name_base(&keys::hostname()), &taken));
    let url = keys::add_url(&api.server, &line, &name);
    eoutln!("{}", tr!("Adding {shown} to Telepy as \"{name}\". Confirm it in the browser;"));
    eoutln!("{}", tr!("the fingerprint there should read {}.", color::err(color::BOLD, &fp)));
    open(&url);
    waiting(ts!("Waiting for you to add it (Ctrl+C to stop)…"));
    let shown_up = wait_until(Duration::from_secs(900), Duration::from_secs(2), || Ok(my_keys(api)?.into_iter().find(|k| k["fingerprint"].as_str() == Some(fp.as_str()))))?;
    let Some(k) = shown_up else { bail!(ts!("the key didn't show up in Telepy within 15 minutes; run `telepy keys add` again when you're ready")) };
    good(&tr!("Added \"{}\" to Telepy.", k.at("host_friendly_name").as_str().unwrap_or(&name)));
    Ok(Added { file: at, line, fingerprint: fp })
}

/// 結束碼：`keys check` 問的是 ssh 現在進不進得去。`keys add --device` 要的是把那一把放上裝置：裝置離線時，在清單上（[`keys::on_the_list`]）就算
/// 做到了，剩下的 Telepy 自己會做。純函式。
/// The exit code: `keys check` asks whether ssh gets in now. `keys add --device` is to put that key on the device: with the device offline, having it on the
/// list ([`keys::on_the_list`]) is that, since Telepy does the rest by itself. Pure.
fn exit_code(v: &Value, asked: &Keys) -> i32 {
    let only_away = matches!(problems(v).iter().map(String::as_str).collect::<Vec<_>>()[..], ["offline"] | ["offline", "pending"]);
    let left_to_telepy = matches!(asked, Keys::Added(_)) && only_away && keys::on_the_list(v);
    i32::from(v.at("ready") != true && !left_to_telepy)
}

/// `telepy keys check <target>`：每一關一行，能修的照 `yes` / 問了再修。回結束碼（[`exit_code`]）。這是 ssh 說 `Permission denied`
/// 之後會打的指令：問的是裝置現在的樣子，不是上次看到的。
/// `telepy keys check <target>`: one line per hop; fixes what it can (with `yes`, or after asking). Returns the exit code ([`exit_code`]). It is
/// what people run after ssh said `Permission denied`: about the device as it is now, not as it was last seen.
pub fn report(api: &Api, t: &Target, asked: &Keys, yes: bool, as_json: bool) -> Result<i32> {
    let home = creds::home_dir();
    let mut offered = asked.now(&home);
    let mut v = check(api, t, &offered, Some(true))?;
    if as_json {
        let local: Vec<Value> = offered.keys.iter().map(|k| json!({ "fingerprint": k.fingerprint, "path": k.path, "agent": k.path.is_none() })).collect();
        outln!("{}", serde_json::to_string_pretty(&json!({ "offered": local, "unreadable": offered.unreadable, "check": v }))?);
        return Ok(exit_code(&v, asked));
    }
    print_hops(&v, asked.hop(&offered, &home), t);
    // 能修的一樣一樣修：放上清單、等它裝好（`--yes`，或在終端機上問了說好），登記、在網頁確認（只在終端機上問）。每做一樣就再看一次：
    // 擋在前面的沒了，才看得到後面的（要先確認的裝置，確認過了才會去看）。
    // What can be put right is, one thing after another: onto the list, the wait for it to be installed (with `--yes`, or asked in a
    // terminal), registering, confirming in the web (only asked in a terminal). It looks again after each: what comes next only
    // shows once the thing in front is gone (a device that wants a confirmation is only looked at after it).
    let (mut agreed, mut went_on) = (Agreed { yes, ..Agreed::default() }, false);
    for _round in 0..5 {
        let next = put_right(api, t, &offered, &v, &mut agreed, For::Looking { waits: yes || interactive() })?;
        if next == Next::Stop {
            break;
        }
        went_on = true;
        offered = asked.now(&home);
        v = check_again(api, t, &offered, Some(true))?;
        if next == Next::Settle {
            break;
        }
    }
    if went_on {
        outln!();
        print_hops(&v, asked.hop(&offered, &home), t);
    }
    let left = in_words(api, t, &v, &offered, &agreed, asked.ran());
    if !left.is_empty() {
        outln!();
        left.iter().for_each(|(_, x)| say(x));
    }
    Ok(exit_code(&v, asked))
}

/// 一關的結果。/ How one hop came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hop {
    Ok,
    Bad,
    Warn,
    /// 還看不出來。/ Can't tell yet.
    Unknown,
}

/// 一關一列：(結果, 哪一關, 說明)。/ One row for a hop: (outcome, hop, text).
type Row = (Hop, String, String);

/// 照路徑一關一列：`first`（這台電腦，或剛加的那一把：[`Keys::hop`]）→ Telepy → 裝置 → 帳號。純函式。
/// One row per hop along the path: `first` (this computer, or the key just added: [`Keys::hop`]) → Telepy → the device →
/// the account. Pure.
fn hops(v: &Value, first: Row, t: &Target) -> Vec<Row> {
    let probs = problems(v);
    let has = |p: &str| probs.iter().any(|x| x == p);
    let yes = |ok: bool| if ok { Hop::Ok } else { Hop::Bad };
    let mut rows = vec![first];
    match v["gateway"].as_str() {
        Some("ok") => {
            let k = v["matched"].as_array().and_then(|m| m.iter().find(|k| k["expired"] != true)).cloned().unwrap_or(Value::Null);
            rows.push((Hop::Ok, "Telepy".into(), tr!("knows your key \"{}\"", k.at("name").as_str().unwrap_or("?"))));
        }
        Some("expired") => rows.push((Hop::Bad, "Telepy".into(), ts!("your key has expired").into())),
        Some("keys_off") => rows.push((Hop::Bad, "Telepy".into(), ts!("personal SSH keys are turned off for you").into())),
        _ => rows.push((Hop::Bad, "Telepy".into(), ts!("doesn't know any key this computer offers").into())),
    }
    if has("step_up") {
        rows.push((Hop::Bad, "Telepy".into(), ts!("wants you to confirm it's you in the web first (step-up)").into()));
    }
    rows.push((yes(!has("offline")), t.tunnel.to_string(), (if has("offline") { ts!("offline") } else { ts!("online") }).into()));
    let label = format!("{}@{}", t.account, t.tunnel);
    let last = if has("no_access") {
        (Hop::Bad, ts!("you may use no account on this device").to_string())
    } else if has("account_not_allowed") {
        (Hop::Bad, ts!("not an account you may use").to_string())
    } else {
        match v.at("device").at("state").as_str() {
            Some("installed") => (Hop::Ok, ts!("your key is installed").to_string()),
            Some("added_by_hand") => (Hop::Ok, ts!("your key is in authorized_keys (added another way)").to_string()),
            Some("pending") => (Hop::Warn, ts!("on the key list, not installed yet").to_string()),
            Some("error") => (Hop::Bad, tr!("installing it failed: {}", v.at("device").at("error").as_str().unwrap_or("?"))),
            Some("not_on_device") => (Hop::Bad, ts!("your key isn't in authorized_keys").to_string()),
            Some("not_listed") => (Hop::Warn, ts!("not on the key list (refused unless added another way)").to_string()),
            Some("unverified") => (Hop::Warn, ts!("installed by Telepy's records; authorized_keys couldn't be checked just now").to_string()),
            _ => (Hop::Unknown, ts!("can't tell until Telepy knows your key").to_string()),
        }
    };
    rows.push((last.0, label, last.1));
    rows
}

/// 印出那幾關。給人看：一組對齊的列（標籤再長也對得齊，說明太長就在自己那一欄折行）；給腳本：原本的格式。
/// Print the hops. For people: one group of aligned rows (they line up however long a label is, and long text wraps
/// inside its column); for scripts: the format as it was.
fn print_hops(v: &Value, first: Row, t: &Target) {
    let rows = hops(v, first, t);
    if ui::human() {
        let mut g = ui::Group::new("");
        for (hop, label, text) in &rows {
            let mark = match hop {
                Hop::Ok => ui::Mark::Ok,
                Hop::Bad => ui::Mark::Bad,
                Hop::Warn => ui::Mark::Warn,
                Hop::Unknown => ui::Mark::Off,
            };
            g.marked(mark, label, text.clone());
        }
        ui::print(&[g]);
        return;
    }
    for (hop, label, text) in &rows {
        let m = match hop {
            Hop::Ok => color::out(color::GOOD, "✓"),
            Hop::Bad => color::out(color::BAD, "✗"),
            Hop::Warn => color::out(color::WARN, "!"),
            Hop::Unknown => color::out(color::DIM, "·"),
        };
        outln!("{m} {label:<16} {text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_without_an_answer_is_told_from_a_refusal() {
        let http = |status| anyhow::Error::new(HttpError { status, body: Value::Null });
        // 剛放掉的埠：沒有東西在聽；不經過環境變數裡的代理。/ A port just let go of: nothing listens; no proxy from the environment.
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        let unreached = client.get(format!("http://{gone}/")).send().map_err(crate::unreached::unreached("http://telepy.example")).unwrap_err();
        let cases: Vec<(&str, anyhow::Error, bool)> = vec![
            ("a proxy that gave up", http(502), true),
            ("the server's own error", http(500), true),
            ("told to slow down", http(429), true),
            ("a request that timed out on the way", http(408), true),
            ("nothing listening", unreached, true),
            ("a sign-in not renewed this time", NotJustNow("later".into()).into(), true),
            ("signed out", http(401), false),
            ("not allowed", http(403), false),
            ("no such thing (an older server)", http(404), false),
            ("a sign-in that is gone", crate::api::SignInGone("gone".into()).into(), false),
            ("anything else", anyhow!("an answer that can't be read"), false),
        ];
        for (what, e, nothing) in cases {
            assert_eq!(says_nothing(&e), nothing, "{what}");
        }
    }

    /// 一次沒問到答案不算數，時限到之前的最後那一次也一樣：問到過就是「還沒有」，從頭到尾都沒問到才是那個錯誤。被拒絕是答案，馬上停。
    /// A look without an answer counts for nothing, the very last one before the time is up as well: with any answer at all it is "not
    /// yet", and only when none ever came is it that error. A refusal is an answer and stops at once.
    #[test]
    fn a_wait_ends_on_what_was_answered() {
        // 每次看到的（一個 HTTP 狀態碼：200 有了、204 還沒有、其他的是錯誤），最後怎麼樣。最後一次看完，時限也到了。
        // What each look sees (an HTTP status: 200 it is there, 204 not yet, anything else an error), and what comes of it. The time
        // is up with the last look.
        let cases: [(&str, &[u16], std::result::Result<bool, u16>); 6] = [
            ("never there", &[204, 204], Ok(false)),
            ("there after a look without an answer", &[502, 200], Ok(true)),
            ("no answer in between", &[502, 204], Ok(false)),
            ("no answer the last time", &[204, 502], Ok(false)),
            ("never an answer", &[502, 502], Err(502)),
            ("refused", &[204, 403], Err(403)),
        ];
        let limit = Duration::from_secs(2);
        std::thread::scope(|all| {
            for (what, looks, comes_of_it) in cases {
                all.spawn(move || {
                    let mut looks = looks.iter().copied();
                    let waited = wait_until(limit, Duration::ZERO, || {
                        let status = looks.next().expect("it went on after the end");
                        if looks.len() == 0 {
                            std::thread::sleep(limit);
                        }
                        match status {
                            200 => Ok(Some(())),
                            204 => Ok(None),
                            status => Err(HttpError { status, body: Value::Null }.into()),
                        }
                    });
                    let waited = waited.map(|there| there.is_some()).map_err(|e| e.downcast_ref::<HttpError>().unwrap().status);
                    assert_eq!((waited, looks.len()), (comes_of_it, 0), "{what}");
                });
            }
        });
    }

    #[test]
    fn the_whole_way_is_promised_only_when_telepy_can_go_it() {
        let cases: [(&[&str], bool); 7] = [
            (&["no_key"], true),
            (&["no_key", "step_up"], true),
            (&["no_key", "offline"], false),
            (&["no_key", "no_access"], false),
            (&["no_key", "account_not_allowed", "step_up"], false),
            (&["keys_off", "no_key"], false),
            (&["no_key", "something a newer server says"], false),
        ];
        for (problems, whole) in cases {
            assert_eq!(whole_way(&problems.iter().map(|p| p.to_string()).collect::<Vec<_>>()), whole, "{problems:?}");
        }
    }

    #[test]
    fn only_a_key_on_its_way_is_waited_for() {
        // (擋著的, telepy 放上清單的還等不等, 請人到網頁勾的還等不等)。/ (what is in the way, whether to go on waiting for one telepy put on
        // the list, and for one somebody was asked to tick in the web).
        let cases: [(&[&str], bool, bool); 10] = [
            (&["pending"], true, true),
            (&["step_up", "pending"], true, true),
            (&["not_on_device"], false, true),
            (&["step_up", "not_listed"], false, true),
            // 裝置離線：放上清單用不到它，裝上去才要。/ Offline: putting it on the list takes no device, installing it does.
            (&["offline", "not_listed"], false, true),
            (&["step_up", "offline", "not_on_device"], false, true),
            (&["offline", "pending"], false, false),
            (&["sync_error"], false, false),
            (&["step_up"], false, false),
            (&[], false, false),
        ];
        for (problems, placed, ticked) in cases {
            let answer = json!({ "problems": problems });
            assert_eq!([on_its_way(&answer, false), on_its_way(&answer, true)], [placed, ticked], "{problems:?}");
        }
    }

    /// `keys check` 問的是 ssh 現在進不進得去。`keys add --device` 要的是把那一把放上裝置：裝置離線時，在清單上就算做到了，剩下的 Telepy 自己會做。
    /// `keys check` asks whether ssh gets in now. `keys add --device` is to put that key on the device: with the device offline, having it on the list is
    /// that, since Telepy does the rest by itself.
    #[test]
    fn adding_a_key_for_an_offline_device_is_done_once_it_is_on_the_list() {
        let added = Added { file: "phone.pub".into(), line: "ssh-ed25519 AAAA nat".into(), fingerprint: "SHA256:x".into() };
        let (config, alias) = (Path::new("/nowhere"), "box");
        // (擋著的, 金鑰在裝置那裡的狀況, `keys check`, `keys add --device`) / (what is in the way, how the key stands on the device, `keys check`, `keys add --device`)
        for (problems, state, checked, put_there) in [
            (vec![], "installed", 0, 0),
            (vec!["offline"], "installed", 1, 0),
            (vec!["offline", "pending"], "pending", 1, 0),
            // 上次看到時在檔案裡，可是不在清單上：可能是正要拿掉的那一把，裝置回來就不在了。
            // In the file when it was last looked at, and not on the list: it may be one about to be taken off, gone as soon as the device is back.
            (vec!["offline"], "added_by_hand", 1, 1),
            (vec!["offline", "not_listed"], "not_listed", 1, 1),
            (vec!["offline", "sync_error"], "error", 1, 1),
            (vec!["step_up", "offline", "pending"], "pending", 1, 1),
            (vec!["pending"], "pending", 1, 1),
            (vec!["not_on_device"], "not_on_device", 1, 1),
        ] {
            let answer = json!({ "ready": problems.is_empty(), "problems": problems, "device": { "state": state } });
            assert_eq!([exit_code(&answer, &Keys::Offered { config, alias }), exit_code(&answer, &Keys::Added(&added))], [checked, put_there], "{problems:?} {state}");
        }
    }

    /// 剛加的那一把：只問它一把；路上的第一關說的是人給的那個檔，`path` 是私鑰那個檔（說明會自己接上 `.pub`）。
    /// The key just added: asked about alone; the first hop names the file as it was given, and `path` is the private
    /// key's file (the explanations put `.pub` after it themselves).
    #[test]
    fn the_key_added_is_asked_about_alone_and_named_as_it_was_given() {
        let home = Path::new("/home/nat");
        for (file, private, shown) in [("/home/nat/phone.pub", "/home/nat/phone", "~/phone.pub"), ("/home/nat/.ssh/id_work", "/home/nat/.ssh/id_work", "~/.ssh/id_work")] {
            let added = Added { file: file.into(), line: "ssh-ed25519 AAAA nat".into(), fingerprint: "SHA256:x".into() };
            let asked = Keys::Added(&added);
            let offered = asked.now(home);
            let keys: Vec<_> = offered.keys.iter().map(|k| (k.fingerprint.as_str(), k.line.as_str(), k.path.as_deref())).collect();
            assert_eq!(keys, [("SHA256:x", "ssh-ed25519 AAAA nat", Some(Path::new(private)))], "{file}");
            assert_eq!(asked.hop(&offered, home), (Hop::Ok, "the key added".into(), shown.into()), "{file}");
        }
    }

    #[test]
    fn an_installed_key_that_could_not_be_checked_is_neither_a_yes_nor_a_no() {
        let v = json!({ "ready": false, "problems": ["unverified"], "gateway": "ok", "device": { "state": "unverified", "error": "no route" } });
        let t = Target { tunnel_id: 1, tunnel: "box", account: "pi" };
        let rows = hops(&v, (Hop::Ok, "this computer".into(), String::new()), &t);
        let (hop, label, text) = rows.last().unwrap();
        assert_eq!((*hop, label.as_str()), (Hop::Warn, "pi@box"), "{text}");
        assert_eq!(text, "installed by Telepy's records; authorized_keys couldn't be checked just now");
    }

    /// `telepy rsync` 的 `-i` 是 rsync 的：建議裡要是寫了「加上 -i <私鑰>」，照著打就把私鑰當成要傳的檔了。
    /// In `telepy rsync`, `-i` is rsync's: advice to "add -i <private key>" would, followed to the letter, make the
    /// private key a file to send.
    #[test]
    fn a_key_ssh_does_not_offer_is_explained_without_a_flag_to_type() {
        let x = not_offered(Path::new("/home/nat/.ssh/id_ed25519"), Path::new("/home/nat"));
        let [why, todo] = &x.lines[..] else { panic!("{:?}", x.lines) };
        assert!(why.starts_with("ssh still doesn't offer ~/.ssh/id_ed25519 for this connection"), "{why}");
        assert_eq!(todo, "  Run it again without that option, or name ~/.ssh/id_ed25519 with it.");
    }
}
