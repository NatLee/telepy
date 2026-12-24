//! `telepy ssh / scp / sftp / forward` 交給 OpenSSH 之前的金鑰檢查，與 `telepy keys add / check`。
//! 問 Telepy（`POST /api/reverse/server/{id}/ssh-check`）這台電腦送出的金鑰在每一關會怎樣，被擋就說是哪一關、為什麼、
//! 怎麼修；在終端機上順便問要不要現在修：
//! - Telepy 不認得這把金鑰 → 開瀏覽器到網頁的「新增金鑰」（公鑰已經填好，在網頁按下去；token 永遠不能登記金鑰），等它出現；
//!   這台電腦沒有金鑰就先用 `ssh-keygen` 做一把。這一題問的是整條路（加進 Telepy、放上這台裝置的這個帳號）：答一次好，
//!   網頁按完之後就自己放、自己連，不再問。
//! - 金鑰不在裝置的清單上 → 放上去（只到這個帳號，跟網頁「加我的金鑰」一樣），等 Telepy 裝好。
//! - 敏感通道（step-up）→ 開通道頁請你確認，等它確認。
//!
//! 沒有終端機時只說明；確定會失敗的就不交給 OpenSSH（免得多一句看不懂的錯誤），不確定的照樣連。伺服器太舊（沒有這個端點）
//! 就安靜跳過，跟以前一樣。
//!
//! The key check before `telepy ssh / scp / sftp / forward` hand over to OpenSSH, plus `telepy keys add / check`.
//! Telepy is asked what happens to the offered keys at each hop; a refusal is explained (which hop, why, the fix), and
//! in a terminal it offers to fix it now: register the key in the browser (the web's add dialog, prefilled; tokens can
//! never register keys), create one with `ssh-keygen` first when there is none, put the key on the device's list
//! (only this account) and wait for it to be installed, or confirm a step-up in the web. The question about a key
//! Telepy doesn't know covers the whole way in (add it, put it on this device for this account): after one yes and
//! the click in the web it goes on by itself and asks nothing more. Without a terminal it only
//! explains; certain failures stop before OpenSSH, uncertain ones connect anyway. An older server (no endpoint) is
//! skipped quietly, as before.

use crate::lang::noun;
use crate::json::JsonAt;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use reqwest::Method;
use serde_json::{json, Value};
use telepy_carrier::Locked;

use crate::api::{Api, HttpError, NotJustNow};
use crate::keys::{self, Ctx, Explained, Offered, Tone};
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

/// 問是 / 否（Enter = 是）。沒有終端機 = None。/ Ask yes / no (Enter = yes); None without a terminal.
pub fn ask(question: &str) -> Option<bool> {
    if !interactive() {
        return None;
    }
    eout!("{question} [Y/n] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    Some(matches!(line.trim().to_ascii_lowercase().as_str(), "" | "y" | "yes"))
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

fn check(api: &Api, t: &Target, offered: &Offered) -> Result<Value> {
    api.json_timeout(Method::POST, &check_of(t.tunnel_id), Some(&asks(t.account, offered)), Some(LONGEST))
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

/// 每 `every` 問一次，直到 `done` 或逾時；回最後的答案（逾時 = None）。/ Ask every `every` until `done` or the deadline.
fn wait_check(api: &Api, t: &Target, offered: &Offered, limit: Duration, done: impl Fn(&Value) -> bool) -> Result<Option<Value>> {
    wait_until(limit, Duration::from_millis(1500), || Ok(Some(check(api, t, offered)?).filter(&done)))
}

/// 每 `every` 看一次（`look`），看到了就回它，到 `limit` 還沒有 = None。一次沒問到答案（[`says_nothing`]）不是結果：說一聲
/// 還在等、再看；到時限都問不到才是那個錯誤。被拒絕是答案，馬上停。
/// Look every `every` until `look` has something, None once `limit` has passed. A look that got no answer
/// ([`says_nothing`]) is not the outcome: it is said once that the wait goes on, and looked at again; only when none
/// came until the limit is it that error. A refusal is an answer and stops at once.
fn wait_until<T>(limit: Duration, every: Duration, mut look: impl FnMut() -> Result<Option<T>>) -> Result<Option<T>> {
    let start = Instant::now();
    let (mut unanswered, mut told) = (None, false);
    while start.elapsed() < limit {
        std::thread::sleep(every);
        match look() {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => unanswered = None,
            Err(e) if says_nothing(&e) => {
                if !std::mem::replace(&mut told, true) {
                    waiting(ts!("Telepy isn't answering just now; still waiting…"));
                }
                unanswered = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    unanswered.map_or(Ok(None), Err)
}

/// 修好一樣之後再問一次。一次沒問到答案就再問（一共三次）：人剛從瀏覽器回來，為了一次沒答到而結束最冤。
/// The check after something was put right. Without an answer it is asked again (three times in all): the person has
/// just come back from the browser, and ending over one unanswered look would be the worst moment for it.
fn check_again(api: &Api, t: &Target, offered: &Offered) -> Result<Value> {
    let mut left = 2u8;
    loop {
        match check(api, t, offered) {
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

/// 這次執行裡，人答應過的事。/ What the person said yes to in this run.
#[derive(Default)]
struct Agreed {
    /// 加進 Telepy 的那一把（檔案）。/ The key added to Telepy (its file).
    added: Option<PathBuf>,
    /// 那一題問的是不是整條路（[`whole_way`]）：是的話，之後放上裝置不再問。
    /// Whether that question was about the whole way in ([`whole_way`]): then putting it on the device is not asked
    /// about again.
    whole_way: bool,
    /// 問的當下通道就要在網頁確認（說明就印在那一題上面）：之後開確認頁不再問。等的時候才冒出來的確認照樣問。
    /// The tunnel asked for the confirmation in the web when the question was put (its explanation stood right above
    /// it): opening that page is not asked about again. One that only turns up during the wait is asked about.
    confirm: bool,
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
pub fn before_ssh(api: &Api, t: &Target, config: &Path, alias: &str, extra: &[String]) -> Result<()> {
    if std::env::var_os("TELEPY_NO_KEY_CHECK").is_some() {
        return Ok(());
    }
    let home = creds::home_dir();
    let mut offered = offered_early(config).unwrap_or_else(|| keys::offered(config, alias, extra, &home));
    // 伺服器太舊、token 不能用這個端點、網路一時不通：照以前直接交給 OpenSSH。/ Older server etc.: hand over as before.
    let Ok(mut v) = check(api, t, &offered) else { return Ok(()) };
    let mut said: Vec<String> = Vec::new();
    let mut agreed = Agreed::default();
    for _round in 0..5 {
        if v.at("ready") == true {
            return Ok(());
        }
        ui::quiet();
        let probs = problems(&v);
        let ctx = Ctx { server: &api.server, tunnel: t.tunnel, tunnel_id: t.tunnel_id, account: t.account, home: &home };
        for p in &probs {
            if !said.contains(p) {
                // 剛加的金鑰還不在裝置上，而且接下來就是放它：那是說好的下一步，不是又被擋了一次。前面還有別的擋著
                // （裝置剛好離線）就照常說明，因為這一輪不會去放。/ A key just added is not on the device yet, and placing
                // it is what comes now: the next step agreed to, not another refusal. With something else in front (the
                // device just went offline) it is explained as ever, since this round will not place it.
                let next_step = agreed.whole_way && probs.first() == Some(p) && matches!(p.as_str(), "not_on_device" | "not_listed");
                if let Some(x) = keys::explain(p, &v, &offered, &ctx).filter(|_| !next_step) {
                    say(&x);
                }
                said.push(p.clone());
            }
        }
        let Some(first) = probs.first().cloned() else { return Ok(()) };
        let fixed = match first.as_str() {
            "no_key" => match &agreed.added {
                // 加過了 Telepy 還是說沒有：ssh 這次不送那一把。再問一次、再加一次都一樣，所以說出來就停。
                // Added, and Telepy still knows none: ssh doesn't offer that one this time. Asking and adding again
                // would change nothing, so it is said and that is all.
                Some(file) => {
                    say(&not_offered(file, &home));
                    false
                }
                None => {
                    let whole = whole_way(&probs);
                    match offer_register(api, t, &offered, whole)? {
                        Some(file) => {
                            // 會送哪些金鑰要重新算：可能就是剛做出來的那一把，開始時還沒有。/ Which keys are offered is
                            // worked out again: it may be the one just made, which was not there at the start.
                            offered = keys::offered(config, alias, extra, &home);
                            agreed = Agreed { added: Some(file), whole_way: whole, confirm: whole && probs.iter().any(|p| p == "step_up") };
                            true
                        }
                        None => false,
                    }
                }
            },
            "step_up" => offer_step_up(api, t, &offered, agreed.confirm)?,
            "not_on_device" | "not_listed" => match offer_place(api, t, &offered, &v, agreed.whole_way)? {
                Placed::Yes => true,
                // 不確定、使用者說不用：照樣連（下次不再問這台）。/ Uncertain and declined: connect anyway (not asked again).
                Placed::Declined if first == "not_listed" => return Ok(()),
                // 上面當成下一步而沒說明的，放不了就要補說：不能一句話都沒有就停。/ What was passed over above as the
                // next step is explained after all when it can't be placed: it must not stop without a word.
                Placed::Cannot => {
                    if let Some(x) = keys::explain(&first, &v, &offered, &ctx).filter(|_| agreed.whole_way) {
                        say(&x);
                    }
                    false
                }
                Placed::Declined | Placed::No => false,
                Placed::Skip => return Ok(()),
            },
            "pending" => {
                waiting(&tr!("Waiting for Telepy to install it on {} (up to 30 s)…", t.tunnel));
                match wait_check(api, t, &offered, Duration::from_secs(30), |v| problems(v).iter().all(|p| p != "pending"))? {
                    Some(next) => {
                        v = next;
                        continue;
                    }
                    None => {
                        ui::flag(ui::Mark::Warn, ts!("Still not installed; trying anyway."));
                        return Ok(());
                    }
                }
            }
            _ => false,
        };
        if !fixed {
            if probs.iter().any(|p| keys::certain(p, &offered)) {
                return Err(Stopped.into());
            }
            return Ok(());
        }
        v = match check_again(api, t, &offered) {
            Ok(v) => v,
            // 修好了卻問不到結果：跟一開始問不到一樣，交給 OpenSSH（多半進得去），不在這時候結束。
            // Put right, and no answer about it: as when the first check gets none, OpenSSH takes over (it will
            // most likely get in) instead of ending here.
            Err(e) if says_nothing(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        if v.at("ready") == true {
            good(ts!("Ready; connecting."));
            return Ok(());
        }
    }
    Ok(())
}

/// Telepy 不認得送出的金鑰：問要不要現在登記（沒有就先做一把），並放上這台裝置的這個帳號。一題問完整條路：網頁加完之後
/// 說的是「telepy 會自己接著做」，人多半還在瀏覽器那邊，回來時不該有第二題等著。回加進去的那個檔；說不用 = None。
/// Telepy knows none of the offered keys: offer to register one (creating it first when there is none) and to put it
/// on this device for this account. One question for the whole way in: once the key is added the web says "telepy
/// carries on by itself", and the person, likely still in the browser, should not come back to a second question.
/// Returns the file that was added; None when declined. `whole` = [`whole_way`]: without it only adding the key is
/// asked about (and done).
fn offer_register(api: &Api, t: &Target, offered: &Offered, whole: bool) -> Result<Option<PathBuf>> {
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
fn offer_step_up(api: &Api, t: &Target, offered: &Offered, yes: bool) -> Result<bool> {
    if !yes && ask(ts!("Open it in your browser and wait here for the confirmation?")) != Some(true) {
        return Ok(false);
    }
    open(&keys::step_up_url(&api.server, t.tunnel_id));
    waiting(ts!("Waiting for you to confirm in the browser (Ctrl+C to stop)…"));
    match wait_check(api, t, offered, Duration::from_secs(600), |v| v.at("step_up").at("confirmed") == true || v.at("step_up").at("required") == false)? {
        Some(_) => {
            good(ts!("Confirmed for 15 minutes."));
            Ok(true)
        }
        None => Ok(false),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Placed {
    Yes,
    No,
    /// 使用者說不用（記下來，不再問這台）。/ Declined (remembered; not asked again for this device).
    Declined,
    /// 之前說過不用：不問也不擋。/ Declined before: neither asked nor blocked.
    Skip,
    /// Telepy 的回答裡沒有可以放的金鑰或帳號；什麼都沒說。/ Telepy's answer names no key or account to place; nothing
    /// was said.
    Cannot,
}

/// 金鑰不在裝置的清單上：放上去（只到這個帳號），等 Telepy 裝好。`yes` = 不問（`keys check --yes`）。
/// The key isn't on the device's list: put it there (this account only) and wait for the install. `yes` = don't ask.
fn offer_place(api: &Api, t: &Target, offered: &Offered, v: &Value, yes: bool) -> Result<Placed> {
    let key = v.at("device").at("key");
    let (Some(key_id), Some(accounts)) = (key.at("id").as_i64(), v.at("device").at("place_accounts").as_array()) else { return Ok(Placed::Cannot) };
    let fp = key["fingerprint"].as_str().unwrap_or_default();
    let name = key["name"].as_str().unwrap_or("?");
    let uncertain = problems(v).iter().any(|p| p == "not_listed");
    if !yes {
        if uncertain && prefs::declined(&api.server, &declined_key(t, fp)) {
            return Ok(Placed::Skip);
        }
        let q = if uncertain {
            tr!("Put \"{name}\" on {}'s key list for {} now? (n = try anyway; won't ask again for this device)", t.tunnel, t.account)
        } else {
            tr!("Put \"{name}\" on {}'s key list for {} now? Telepy installs it within seconds.", t.tunnel, t.account)
        };
        match ask(&q) {
            Some(true) => {}
            Some(false) => {
                if uncertain {
                    let _ = prefs::decline(&api.server, &declined_key(t, fp));
                }
                return Ok(Placed::Declined);
            }
            None => return Ok(Placed::No),
        }
    }
    let body = json!({ "user_key_ids": [key_id], "accounts": accounts });
    match api.json(Method::POST, &format!("/api/reverse/server/{}/device-keys", t.tunnel_id), Some(&body)) {
        Ok(_) => {}
        // 這次的登入不能改金鑰清單（沒有 ssh:exec）：到網頁放。/ This sign-in can't change key lists: do it in the web.
        Err(e) if e.downcast_ref::<HttpError>().is_some_and(|h| h.status == 403) => {
            ui::tell(color::PLAIN, &tr!("  Your sign-in can't change key lists here ({}).", e.downcast_ref::<HttpError>().and_then(|h| h.body.at("code").as_str()).unwrap_or("forbidden")));
            ui::tell(color::PLAIN, &tr!("  Tick \"{name}\" for {} on {}'s key panel in the browser instead.", t.account, t.tunnel));
            open(&keys::device_url(&api.server, t.tunnel_id));
            waiting(ts!("Waiting for the key to reach the device (Ctrl+C to stop)…"));
            return Ok(match wait_check(api, t, offered, Duration::from_secs(600), installed)? {
                Some(_) => {
                    good(&tr!("\"{name}\" is installed on {} for {}.", t.tunnel, t.account));
                    Placed::Yes
                }
                None => Placed::No,
            });
        }
        Err(e) => return Err(e),
    }
    if v.at("tunnel").at("online") == false {
        ui::tell(color::PLAIN, &tr!("  On the list; {} is offline, so Telepy installs it once the device is back.", t.tunnel));
        return Ok(Placed::No);
    }
    waiting(&tr!("On the list; waiting for Telepy to install it on {} for {}…", t.tunnel, t.account));
    match wait_check(api, t, offered, Duration::from_secs(45), |v| installed(v) || problems(v).iter().any(|p| p == "sync_error"))? {
        Some(next) if installed(&next) => {
            good(&tr!("\"{name}\" is installed on {} for {}.", t.tunnel, t.account));
            Ok(Placed::Yes)
        }
        Some(next) => {
            let home = creds::home_dir();
            let ctx = Ctx { server: &api.server, tunnel: t.tunnel, tunnel_id: t.tunnel_id, account: t.account, home: &home };
            if let Some(x) = keys::explain("sync_error", &next, offered, &ctx) {
                say(&x);
            }
            Ok(Placed::No)
        }
        None => {
            ui::flag(ui::Mark::Warn, ts!("Not installed yet; Telepy keeps trying in the background."));
            Ok(Placed::No)
        }
    }
}

fn installed(v: &Value) -> bool {
    matches!(v.at("device").at("state").as_str(), Some("installed" | "added_by_hand"))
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
/// 回登記好的那一把在這台電腦上的檔案。`file` = 指定的檔案（否則 ssh 送出的第一把有檔案的、再不然做一把）。
/// Register a key: the web's add dialog is prefilled and the person confirms it there; then wait until it shows up in
/// `GET /api/reverse/user/keys`. Returns the registered key's file on this computer. `file` = a given file (else the
/// first offered key with a file, else a new one).
pub fn register(api: &Api, offered: &Offered, file: Option<&Path>, name: Option<&str>) -> Result<PathBuf> {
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
        return Ok(at);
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
    Ok(at)
}

/// `telepy keys check <target>`：每一關一行，能修的照 `yes` / 問了再修。回結束碼（0 = 進得去）。
/// `telepy keys check <target>`: one line per hop; fixes what it can (with `yes`, or after asking). Exit 0 = gets in.
pub fn report(api: &Api, t: &Target, config: &Path, alias: &str, yes: bool, as_json: bool) -> Result<i32> {
    let home = creds::home_dir();
    let mut offered = keys::offered(config, alias, &[], &home);
    let mut v = check(api, t, &offered)?;
    if as_json {
        let local: Vec<Value> = offered.keys.iter().map(|k| json!({ "fingerprint": k.fingerprint, "path": k.path, "agent": k.path.is_none() })).collect();
        outln!("{}", serde_json::to_string_pretty(&json!({ "offered": local, "unreadable": offered.unreadable, "check": v }))?);
        return Ok(if v.at("ready") == true { 0 } else { 1 });
    }
    print_hops(&v, &offered, t, &home);
    // 能修的：放上清單（`--yes` 或問了說好）、登記 / step-up（只在終端機上問）。/ What can be fixed.
    let probs = problems(&v);
    let mut added: Option<PathBuf> = None;
    let fixed = match probs.first().map(String::as_str) {
        Some("not_on_device" | "not_listed") if yes || interactive() => matches!(offer_place(api, t, &offered, &v, yes)?, Placed::Yes),
        Some("no_key") if interactive() => {
            let whole = whole_way(&probs);
            match offer_register(api, t, &offered, whole)? {
                Some(file) => {
                    offered = keys::offered(config, alias, &[], &home);
                    added = Some(file);
                    // 那一題答的是整條路：加好之後接著做完（網頁確認、放上裝置），不再問。/ That question was about the
                    // whole way in: once added it goes on to the end (the confirmation, the device) without asking.
                    for _ in 0..2 {
                        if !whole {
                            break;
                        }
                        let next = check_again(api, t, &offered)?;
                        let went_on = match problems(&next).first().map(String::as_str) {
                            Some("step_up") => offer_step_up(api, t, &offered, probs.iter().any(|p| p == "step_up"))?,
                            Some("not_on_device" | "not_listed") => matches!(offer_place(api, t, &offered, &next, true)?, Placed::Yes),
                            _ => false,
                        };
                        if !went_on {
                            break;
                        }
                    }
                    true
                }
                None => false,
            }
        }
        Some("step_up") if interactive() => offer_step_up(api, t, &offered, false)?,
        _ => false,
    };
    if fixed {
        offered = keys::offered(config, alias, &[], &home);
        v = check_again(api, t, &offered)?;
        outln!();
        print_hops(&v, &offered, t, &home);
        // 加了還是「沒有金鑰」：各關只說不認得，這裡說為什麼。/ Added and still "no key": the hops only say unknown, this says why.
        if let Some(file) = added.filter(|_| problems(&v).first().is_some_and(|p| p == "no_key")) {
            outln!();
            say(&not_offered(&file, &home));
        }
    } else if !probs.is_empty() {
        let ctx = Ctx { server: &api.server, tunnel: t.tunnel, tunnel_id: t.tunnel_id, account: t.account, home: &home };
        outln!();
        for p in &probs {
            if let Some(x) = keys::explain(p, &v, &offered, &ctx) {
                say(&x);
            }
        }
    }
    Ok(if v.at("ready") == true { 0 } else { 1 })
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

/// 照路徑一關一列：這台電腦 → Telepy → 裝置 → 帳號。回 (結果, 哪一關, 說明)。純函式。
/// One row per hop along the path: this computer → Telepy → the device → the account. Returns (outcome, hop, text). Pure.
fn hops(v: &Value, offered: &Offered, t: &Target, home: &Path) -> Vec<(Hop, String, String)> {
    let probs = problems(v);
    let has = |p: &str| probs.iter().any(|x| x == p);
    let yes = |ok: bool| if ok { Hop::Ok } else { Hop::Bad };
    let mut rows: Vec<(Hop, String, String)> = Vec::new();
    let offered_text = match offered.keys.len() {
        0 => ts!("no SSH key found").to_string(),
        n => tr!("offers {}: {}", if crate::ui::human() { crate::ui::count(n, noun::KEY) } else { format!("{n} key(s)") }, offered.keys.iter().map(|k| k.path.as_ref().map(|p| keys::display_path(p, home)).unwrap_or_else(|| ts!("ssh agent").into())).collect::<Vec<_>>().join(ts!(", "))),
    };
    rows.push((yes(!offered.keys.is_empty()), ts!("this computer").into(), offered_text));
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
            _ => (Hop::Unknown, ts!("can't tell until Telepy knows your key").to_string()),
        }
    };
    rows.push((last.0, label, last.1));
    rows
}

/// 印出那幾關。給人看：一組對齊的列（標籤再長也對得齊，說明太長就在自己那一欄折行）；給腳本：原本的格式。
/// Print the hops. For people: one group of aligned rows (they line up however long a label is, and long text wraps
/// inside its column); for scripts: the format as it was.
fn print_hops(v: &Value, offered: &Offered, t: &Target, home: &Path) {
    let rows = hops(v, offered, t, home);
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
