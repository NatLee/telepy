//! `telepy password` 與 `telepy mfa`：在終端機裡改自己的密碼、看兩步驟登入、設定或拿掉驗證器 App、換復原碼、
//! 加 passkey（交給瀏覽器）。伺服器那邊每個寫入都要在請求本身證明是本人（目前的密碼、驗證碼或復原碼；從 token
//! 設第一個因素要帳號密碼），所以這裡只負責「伺服器要什麼就在終端機問什麼」：密碼不回顯（`rpassword`），驗證碼
//! 照打照顯示（只能用一次），沒有任何祕密放在參數裡；標準輸入不是終端機就拒絕。設計與約定見
//! `.claude/rules/accounts.md`（伺服器）與 `.claude/rules/cli.md`。
//!
//! `telepy password` and `telepy mfa`: change your own password, see two-step sign-in, set up or remove an
//! authenticator app, replace recovery codes, and add a passkey (handed to the browser). The server makes every write
//! prove it's you in the request itself (the current password, a code or a recovery code; the account password for the
//! first factor from a token), so this module only asks in the terminal for whatever the server asks for: passwords
//! without echo (`rpassword`), codes typed visibly (they work once), never a secret in an argument; standard input that
//! is no terminal is refused.

use crate::json::JsonAt;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, Subcommand};
use reqwest::Method;
use serde_json::{json, Value};

use crate::api::{Api, HttpError};
use crate::color::{self, Stream};
use crate::password_rules;
use crate::ui::{self, Mark};

// ---------------------------------------------------------------- arguments

#[derive(Args, Debug)]
pub struct PasswordArgs {
    /// Keep the browsers signed in to your account signed in (by default changing the password signs them all out)
    #[arg(long)]
    pub keep_sign_ins: bool,
}

#[derive(Args, Debug)]
pub struct MfaArgs {
    #[command(subcommand)]
    pub action: Option<MfaAction>,
    /// Machine-readable output (the status)
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum MfaAction {
    /// Authenticator app, passkeys and recovery codes at a glance
    ///
    /// What `telepy mfa` does when no subcommand is given.
    Status {
        /// Machine-readable output (the server's answer as it is)
        #[arg(long)]
        json: bool,
    },
    /// The authenticator app (time-based codes): add or remove
    Totp(TotpArgs),
    /// A new set of recovery codes; the old ones stop working
    ///
    /// Asks for a code from your authenticator app or one of your recovery codes first. The new codes are shown once.
    RecoveryCodes {
        /// Also write the codes to this new file (an existing file is never overwritten; on macOS and Linux only you can read it)
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        save_codes: Option<PathBuf>,
    },
    /// Passkeys: added in your browser, which a terminal can't do
    Passkey(PasskeyArgs),
}

#[derive(Args, Debug)]
pub struct TotpArgs {
    #[command(subcommand)]
    pub action: TotpAction,
}

#[derive(Subcommand, Debug)]
pub enum TotpAction {
    /// Set up an authenticator app: scan a QR code, type a code
    ///
    /// The first second factor of an account asks for your Telepy password; when the account has one already, a code from it (or a recovery code) instead. The key and the otpauth:// link are printed too, for typing it in by hand.
    Add {
        /// Don't draw the QR code (the key and the link are printed anyway)
        #[arg(long)]
        no_qr: bool,
        /// Also write the recovery codes to this new file (an existing file is never overwritten; on macOS and Linux only you can read it)
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        save_codes: Option<PathBuf>,
    },
    /// Turn the authenticator app off; asks for a code first
    #[command(visible_alias = "rm")]
    Remove,
}

#[derive(Args, Debug)]
pub struct PasskeyArgs {
    #[command(subcommand)]
    pub action: PasskeyAction,
}

#[derive(Subcommand, Debug)]
pub enum PasskeyAction {
    /// Add a passkey in your browser; telepy waits until it's there
    ///
    /// Opens Preferences → Security in your browser and shows the same link as a QR code, so a phone can add its own passkey. Removing one stays in the web app.
    Add {
        /// Don't draw the QR code (the link is printed anyway)
        #[arg(long)]
        no_qr: bool,
    },
}

// ---------------------------------------------------------------- shared

/// 輸入不對時最多再問幾次（每次打錯，伺服器都算一次失敗）。/ How often a wrong answer is asked again (the server counts each one).
const TRIES: usize = 3;
/// `passkey add` 最多等多久、多久問一次。/ How long `passkey add` waits, and how often it asks.
const PASSKEY_WAIT: Duration = Duration::from_secs(600);
const PASSKEY_POLL: Duration = Duration::from_secs(2);

/// 偏好設定的「安全性」分頁（任何一頁加 `?prefs=security` 都會打開它）。/ The Security tab of Preferences (`?prefs=security` opens it on any page).
pub fn security_url(server: &str) -> String {
    format!("{}/tunnels?prefs=security", server.trim_end_matches('/'))
}

/// 要問密碼或驗證碼的指令都需要終端機：祕密不從參數或管線來。/ Commands that ask for a password or a code need a terminal.
pub(crate) fn need_terminal(command: &str) -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        return Ok(());
    }
    bail!(tr!("telepy {command} needs a terminal: it asks for passwords and codes as it goes, and never takes them from arguments or a pipe."))
}

/// 這次登入的帳號；通道 token 不是人，沒有密碼也沒有兩步驟。/ The account signed in; a tunnel token is no person.
fn person(api: &Api) -> Result<Value> {
    let me = ui::wait(ts!("Asking Telepy who you are"), || api.get("/api/auth/user/profile"))?;
    if let Some((tunnel, _)) = crate::machine_of(&me) {
        bail!(tr!("This is a tunnel token: it belongs to the tunnel \"{tunnel}\", not to a person, so it has no password or two-step sign-in of its own.\nSign in as yourself (telepy login <url>) to change yours."));
    }
    Ok(me)
}

fn mfa_status(api: &Api) -> Result<Value> {
    ui::wait(ts!("Reading your two-step sign-in"), || api.get("/api/auth/mfa"))
}

pub(crate) fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn http(e: &anyhow::Error) -> Option<&HttpError> {
    e.downcast_ref::<HttpError>()
}

/// 等 passkey 時這次沒問到：要不要停（純函式）。停 = 再問也一樣：401 / 403，或續期被拒（登入被撤銷、過期）。
/// 其他都當成一時的（連不上、502 / 503 / 504、讀不懂的回應），等下一輪。以前反過來：後端重啟的 502 會馬上放棄，
/// 被撤銷的登入卻每 2 秒重試到 10 分鐘結束。
/// While waiting for a passkey, a round that got no answer: stop or not (pure). Stop = asking again won't help: a 401 /
/// 403, or a refused renewal (the sign-in was revoked or expired). Everything else is a blip (unreachable, 502 / 503 /
/// 504, an unreadable answer) and waits for the next round. It used to be the other way round: a 502 during a backend
/// restart gave up at once, and a revoked sign-in retried every 2 seconds until the 10 minutes ran out.
pub(crate) fn poll_error_stops(e: &anyhow::Error) -> bool {
    match http(e) {
        Some(h) => matches!(h.status, 401 | 403),
        None => e.downcast_ref::<crate::api::SignInGone>().is_some(),
    }
}

pub(crate) fn code_of(e: &anyhow::Error) -> &str {
    http(e).and_then(|h| h.body.get("code")).and_then(Value::as_str).unwrap_or("")
}

/// `1 minute`、`15 minutes`（向上取整，至少一分鐘）。純函式。/ Whole minutes, rounded up, at least one. Pure.
pub fn minutes(secs: u64) -> String {
    ui::count(usize::try_from(secs.div_ceil(60).max(1)).unwrap_or(usize::MAX), crate::lang::noun::MINUTE)
}

/// 打錯太多次（密碼）的那句話。/ The sentence for too many wrong passwords.
fn too_many(h: &HttpError) -> anyhow::Error {
    let secs = h.body.get("retry_after").and_then(Value::as_u64).unwrap_or(900);
    anyhow!(tr!("Too many wrong passwords for this account from your address. Try again in {}.", minutes(secs)))
}

/// 沒說完就停了（Ctrl+D、空的輸入）。/ Stopped before the end (Ctrl+D).
fn stopped() -> anyhow::Error {
    anyhow!(ts!("Stopped; nothing was changed."))
}

/// 不回顯地問一個密碼。Ctrl+C 由 rpassword 先把終端機設定還原再送出 SIGINT。
/// Ask for a password without echo. On Ctrl+C rpassword restores the terminal first, then raises SIGINT.
fn hidden(prompt: &str) -> Result<String> {
    match rpassword::prompt_password(tr!("{prompt}: ")) {
        Ok(s) if s.is_empty() => Err(stopped()),
        Ok(s) => Ok(s),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::Interrupted) => Err(stopped()),
        Err(e) => Err(e).context(ts!("cannot read the password from the terminal")),
    }
}

/// 照打照顯示地問一行（驗證碼只能用一次，看得到比較不會打錯）。空的就再問。
/// Ask for one line, shown as typed (a code works once; seeing it avoids typos). An empty line asks again.
fn visible(prompt: &str) -> Result<String> {
    loop {
        eout!("{}", tr!("{prompt}: "));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line)? == 0 {
            eoutln!();
            return Err(stopped());
        }
        let t = line.trim();
        if !t.is_empty() {
            return Ok(t.to_string());
        }
    }
}

/// 這個帳號在終端機打得出哪一種碼。/ Which codes this account has to type in a terminal.
#[derive(Clone, Copy)]
pub(crate) enum Codes {
    /// 驗證器的或復原碼，看打進來的樣子。/ The authenticator app's or a recovery code: its shape tells which was typed.
    Either,
    App,
    Recovery,
}

/// 伺服器的 `methods`（`/api/auth/mfa`，和 403 `reauth_required`）說的；passkey 在終端機用不了。一種都沒有 = None：只有 passkey，復原碼用光了。
/// 沒有 `methods` 的舊伺服器：不知道，兩種都收。純函式。
/// What the server's `methods` say (`/api/auth/mfa`, and the 403 `reauth_required`); a terminal can't use a passkey. None = no code at all: a
/// passkey only, and the recovery codes used up. An older server without `methods`: unknown, so both are taken. Pure.
pub(crate) fn codes(answer: &Value) -> Option<Codes> {
    let Some(methods) = answer.get("methods").and_then(Value::as_array) else { return Some(Codes::Either) };
    let has = |method: &str| methods.iter().any(|m| m == method);
    match (has("totp"), has("recovery_code")) {
        (true, true) => Some(Codes::Either),
        (true, false) => Some(Codes::App),
        (false, true) => Some(Codes::Recovery),
        (false, false) => None,
    }
}

/// 一種碼都沒有時要說的。/ What to say when there is no code at all.
pub(crate) fn no_codes(server: &str) -> String {
    tr!("Your account confirms it's you with a passkey, which a terminal can't use, and your recovery codes are used up.\nDo this in the web app, or make new codes there first: Preferences → Security ({}).", security_url(server))
}

/// 打進來的碼當哪一種送：兩種都有時，6 位數字（中間有空白也行）= 驗證器 App 的，其他 = 復原碼。純函式。
/// As which kind a typed code is sent: where the account has both, six digits (blanks allowed) = the authenticator app's, anything
/// else = a recovery code. Pure.
pub(crate) fn proof(typed: &str, codes: Codes) -> Value {
    let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    let app = match codes {
        Codes::Either => digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()),
        Codes::App => true,
        Codes::Recovery => false,
    };
    if app {
        json!({ "method": "totp", "code": digits })
    } else {
        json!({ "method": "recovery_code", "code": typed.trim() })
    }
}

/// 問一個確認用的碼。/ Ask for a code to confirm it's you.
pub(crate) fn ask_code(codes: Codes) -> Result<Value> {
    let prompt = match codes {
        Codes::Either => ts!("Code from your authenticator app, or a recovery code"),
        Codes::App => ts!("Code from your authenticator app"),
        Codes::Recovery => {
            ui::say(Mark::Warn, ts!("Your account confirms it's you with a passkey, which a terminal can't use. Type one of your recovery codes instead, or do this in the web app."));
            ts!("Recovery code")
        }
    };
    Ok(proof(&visible(prompt)?, codes))
}

/// 送一個可能要先證明是本人的寫入：伺服器要什麼就問什麼，再送一次。`password` = 密碼放哪個欄位、怎麼問
/// （第一個因素是 `password`，改密碼是 `current_password`）。打錯的密碼與碼最多再問 [`TRIES`] 次。
/// Send a write that may need proof it's you: ask for whatever the server asks for, then send again. `password` = the
/// field a password goes in and how to ask for it (`password` for the first factor, `current_password` when changing
/// it). A wrong password or code is asked again at most [`TRIES`] times.
fn confirmed(api: &Api, method: Method, path: &str, mut body: Value, password: (&str, &str), server: &str) -> Result<Value> {
    let (mut wrong_password, mut wrong_code) = (0usize, 0usize);
    let mut asked = Codes::Either;
    loop {
        let e = match ui::wait(ts!("Asking Telepy"), || api.json(method.clone(), path, Some(&body))) {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let Some(h) = http(&e) else { return Err(e) };
        match code_of(&e) {
            "reauth_required" => {
                asked = codes(&h.body).ok_or_else(|| anyhow!(no_codes(server)))?;
                body.put("reauth", ask_code(asked)?);
            }
            "mfa_invalid" if body.get("reauth").is_some() => {
                wrong_code = wrong_code.saturating_add(1);
                if wrong_code >= TRIES {
                    bail!(ts!("That code didn't work either. Nothing was changed."));
                }
                ui::say(Mark::Bad, ts!("That code didn't work. An authenticator code is good for about 30 seconds; a recovery code works once."));
                body.put("reauth", ask_code(asked)?);
            }
            "password_required" => {
                body.put(password.0, Value::String(hidden(password.1)?));
            }
            "wrong_password" => {
                wrong_password = wrong_password.saturating_add(1);
                if wrong_password >= TRIES {
                    bail!(ts!("That isn't the right password either. Nothing was changed."));
                }
                ui::say(Mark::Bad, ts!("That isn't the right password."));
                body.put(password.0, Value::String(hidden(password.1)?));
            }
            "too_many_attempts" => return Err(too_many(h)),
            "mfa_locked" => bail!(ts!("Too many wrong codes. Try again in 15 minutes.")),
            "use_browser" => bail!(tr!("Your account has no Telepy password to confirm this with, so it can't be done from here.\nSet up two-step sign-in in the web app: Preferences → Security ({}).", security_url(server))),
            _ => return Err(e),
        }
    }
}

// ---------------------------------------------------------------- telepy password

/// 伺服器的 `password_rule` 的 `rule` 換成那條規則的句子（跟網頁、伺服器同一份規則）。純函式。
/// The sentence for the server's `password_rule` `rule` (the rules the web and the server share). Pure.
pub fn rule_message(rule: &str) -> Option<String> {
    use password_rules::Problem::*;
    [TooShort, TooLong, SameAsUsername, Unchanged].into_iter().find(|p| p.code() == rule).map(problem_said)
}

/// 一條密碼規則的句子，用這次的語言（`password_rules` 跟伺服器共用，它的 `message()` 只有英文、一字不差）。
/// The sentence for a password rule, in this run's language (`password_rules` is shared with the server, so its
/// `message()` is the English, word for word).
pub fn problem_said(p: password_rules::Problem) -> String {
    use password_rules::Problem::*;
    match p {
        TooShort => tr!("Use at least {} characters.", password_rules::MIN_CHARS),
        TooLong => tr!("Use at most {} characters.", password_rules::MAX_CHARS),
        SameAsUsername => ts!("The password can't be the account name.").to_string(),
        Unchanged => ts!("Choose a password different from the current one.").to_string(),
    }
}

/// 改完之後說什麼：(結果, 提示)。純函式。/ What to say once it is done: (the outcome, a hint). Pure.
pub fn password_outcome(first: bool, sign_out: bool, signed_out: u64) -> (String, String) {
    let outcome = match (first, sign_out, signed_out) {
        (true, false, _) => ts!("Password set. Browsers signed in to your account stay signed in.").to_string(),
        (true, true, 0) => ts!("Password set. No browser was signed in to your account.").to_string(),
        (true, true, 1) => ts!("Password set. The 1 browser signed in to your account was signed out.").to_string(),
        (true, true, n) => tr!("Password set. The {n} browsers signed in to your account were signed out."),
        (false, false, _) => ts!("Password changed. Browsers signed in to your account stay signed in.").to_string(),
        (false, true, 0) => ts!("Password changed. No browser was signed in to your account.").to_string(),
        (false, true, 1) => ts!("Password changed. The 1 browser signed in to your account was signed out.").to_string(),
        (false, true, n) => tr!("Password changed. The {n} browsers signed in to your account were signed out."),
    };
    (outcome, ts!("This telepy, your other CLI sign-ins and your API tokens stay signed in.").to_string())
}

/// 新密碼問兩次，先照同一套規則檢查；不合規則或兩次不一樣就再問（最多 [`TRIES`] 次）。
/// The new password, twice, checked against the shared rules first; asked again when it breaks one or the two differ.
fn new_password(username: &str, current: Option<&str>) -> Result<String> {
    for attempt in 1..=TRIES {
        let new = hidden(ts!("New password"))?;
        if let Some(p) = password_rules::problem(&new, username, current) {
            if attempt == TRIES {
                bail!(tr!("{} Nothing was changed.", problem_said(p)));
            }
            ui::say(Mark::Bad, &problem_said(p));
            continue;
        }
        if hidden(ts!("New password again"))? == new {
            return Ok(new);
        }
        if attempt == TRIES {
            bail!(ts!("The two passwords were different. Nothing was changed."));
        }
        ui::say(Mark::Bad, ts!("The two passwords were different. Once more:"));
    }
    Err(stopped())
}

/// 沒有密碼的帳號、在終端機也設不了：要說的話（純函式），什麼都還沒打就說。/ An account without a password that can't be given one from a terminal: what to say (pure), before anything is typed.
fn not_from_here(me: &Value, web: &str) -> Option<String> {
    let has = |key: &str, unknown: bool| me.get(key).and_then(Value::as_bool).unwrap_or(unknown);
    if has("has_password", true) {
        return None;
    }
    // 誰在管這個密碼；舊伺服器沒有這一欄。/ Who is in charge of the password; an older server has no such field.
    let manager = me.get("password_managed_by");
    if let Some(by) = manager.filter(|by| by.is_object()) {
        let provider = str_of(by, "provider");
        return Some(match str_of(by, "kind") {
            "scim" => tr!("{provider} manages your account, so its password is set there, not in Telepy."),
            _ => tr!("Your account signs in through {provider}, so its password is managed there, not in Telepy."),
        });
    }
    if has("mfa_enabled", false) {
        return None;
    }
    // 沒有舊密碼、也沒有第二因素可以證明是本人：要由登入的提供者確認，那是網頁的事。/ Nothing to type that proves it: a sign-in provider has to confirm it, which takes the web app.
    Some(match manager {
        Some(_) => tr!("Your account has no Telepy password yet, and a first one can only be set in the web app.\nSet it there: Preferences → Security ({web})."),
        None => tr!("Your account has no Telepy password: it signs in through Google or single sign-on.\nIf that's Google alone, set a first one in the web app: Preferences → Security ({web}). An account linked to single sign-on doesn't get one."),
    })
}

/// `telepy password`。
pub fn password(api: &Api, a: &PasswordArgs) -> Result<i32> {
    need_terminal("password")?;
    let me = person(api)?;
    let username = str_of(&me, "username").to_string();
    let has_password = me.get("has_password").and_then(Value::as_bool).unwrap_or(true);
    let web = security_url(&api.server);
    if let Some(why) = not_from_here(&me, &web) {
        bail!(why);
    }
    // 沒有舊密碼的，要打一個碼來確認；一種都沒有就先說，不必白打兩次新密碼。/ Without a password it takes a code to confirm it's them: with none to
    // type, that is said before the new password is typed twice for nothing.
    if !has_password && codes(&ui::wait(ts!("Reading your two-step sign-in"), || api.get("/api/auth/mfa"))?).is_none() {
        bail!(no_codes(&api.server));
    }
    if a.keep_sign_ins {
        ui::say(Mark::Ok, &tr!("Changing the password of {username}. Browsers signed in to your account stay signed in (--keep-sign-ins)."));
    } else {
        // CLI 不是瀏覽器：「登出其他瀏覽器」= 每一個，包括這台電腦上的。/ The CLI is no browser: "the others" means every one, this computer's too.
        ui::say(Mark::Warn, &tr!("Changing the password of {username} signs out every browser signed in to your account, this computer's too. --keep-sign-ins keeps them signed in."));
    }
    let current = if has_password { Some(hidden(ts!("Current password"))?) } else { None };
    let new = new_password(&username, current.as_deref())?;
    let mut body = json!({ "new_password": new, "sign_out_others": !a.keep_sign_ins });
    if let Some(c) = &current {
        body.put("current_password", Value::String(c.clone()));
    }
    let res = match confirmed(api, Method::POST, "/api/auth/password", body, ("current_password", ts!("Current password")), &api.server) {
        Ok(v) => v,
        Err(e) => {
            let h = http(&e);
            return Err(match code_of(&e) {
                "password_rule" => {
                    let rule = h.and_then(|h| h.body.get("rule")).and_then(Value::as_str).unwrap_or("");
                    anyhow!(tr!("{} Nothing was changed.", rule_message(rule).unwrap_or_else(|| ts!("The new password breaks one of Telepy's password rules.").into())))
                }
                "recent_sign_in_required" => anyhow!(tr!("Your account has no Telepy password yet, and a first one can only be set in the web app.\nSet it there: Preferences → Security ({web}).")),
                _ => e,
            });
        }
    };
    let signed_out = res.get("signed_out").and_then(Value::as_u64).unwrap_or(0);
    let (outcome, hint) = password_outcome(!has_password, !a.keep_sign_ins, signed_out);
    ui::say(Mark::Ok, &outcome);
    ui::hint(&hint);
    Ok(0)
}

// ---------------------------------------------------------------- telepy mfa

/// `telepy mfa …`。
pub fn mfa(api: &Api, a: MfaArgs) -> Result<i32> {
    match a.action.unwrap_or(MfaAction::Status { json: false }) {
        MfaAction::Status { json } => status(api, json || a.json),
        MfaAction::Totp(t) => match t.action {
            TotpAction::Add { no_qr, save_codes } => totp_add(api, no_qr, save_codes.as_deref()),
            TotpAction::Remove => totp_remove(api),
        },
        MfaAction::RecoveryCodes { save_codes } => recovery_codes(api, save_codes.as_deref()),
        MfaAction::Passkey(p) => match p.action {
            PasskeyAction::Add { no_qr } => passkey_add(api, no_qr),
        },
    }
}

fn status(api: &Api, as_json: bool) -> Result<i32> {
    if api.uses_token() {
        person(api)?;
    }
    let v = mfa_status(api)?;
    if as_json {
        outln!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if ui::human() {
        ui::print(&status_groups(&v, crate::now()));
    } else {
        for line in status_plain(&v) {
            outln!("{line}");
        }
    }
    Ok(0)
}

/// 一把 passkey：名稱與上次用的時間（`when` 把伺服器的時間寫成要給誰看的樣子）。/ One passkey: its name and when it was last used.
fn passkey_line(p: &Value, when: impl Fn(&str) -> String) -> String {
    let name = str_of(p, "name");
    match p.get("last_used_at").and_then(Value::as_str) {
        Some(at) => tr!("{name}, last used {}", when(at)),
        None => tr!("{name}, not used yet"),
    }
}

/// 復原碼剩幾個時要提醒。/ When to warn about the recovery codes left.
const CODES_LOW: u64 = 3;

/// `telepy mfa` 給人看的樣子（純函式；`now` = 現在的 Unix 秒）。/ `telepy mfa` for people (pure; `now` = Unix seconds).
pub fn status_groups(v: &Value, now: i64) -> Vec<ui::Group> {
    let on = v.get("mfa_enabled").and_then(Value::as_bool).unwrap_or(false);
    // 開了之後，每個指令都要先打一個碼；一個都沒有就不寫指令，寫該去哪裡。/ Once it is on, every command asks for a code first: without any no command is printed, but where to go.
    let works = !on || codes(v).is_some();
    let mut g = ui::Group::new("");
    if on {
        g.marked(Mark::Ok, ts!("two-step sign-in"), ts!("on"));
    } else {
        g.marked(Mark::Warn, ts!("two-step sign-in"), ts!("off")).hint(ts!("Add an authenticator app or a passkey to turn it on:"));
    }
    if v.get("totp_enabled").and_then(Value::as_bool).unwrap_or(false) {
        let since = v.get("totp_enabled_at").and_then(Value::as_str).map(|at| tr!("on since {}", ui::moment(at, now))).unwrap_or_else(|| ts!("on").into());
        g.marked(Mark::Ok, ts!("authenticator app"), since);
    } else {
        let none = g.marked(Mark::Off, ts!("authenticator app"), ts!("off"));
        if works {
            none.code("telepy mfa totp add");
        }
    }
    let passkeys = v.get("passkeys").and_then(Value::as_array).cloned().unwrap_or_default();
    if passkeys.is_empty() {
        g.marked(Mark::Off, ts!("passkeys"), ts!("none")).code("telepy mfa passkey add");
    } else {
        for p in &passkeys {
            g.marked(Mark::Ok, ts!("passkeys"), passkey_line(p, |at| ui::since(at, now)));
        }
    }
    let left = v.get("recovery_codes_remaining").and_then(Value::as_u64).unwrap_or(0);
    if !on {
        g.marked(Mark::Off, ts!("recovery codes"), ts!("none until two-step sign-in is on"));
    } else if left > CODES_LOW {
        g.marked(Mark::Ok, ts!("recovery codes"), tr!("{left} left"));
    } else {
        let few = g.marked(Mark::Warn, ts!("recovery codes"), tr!("{left} left"));
        if works {
            few.code("telepy mfa recovery-codes");
        } else {
            few.hint(ts!("Make new ones in the web app: Preferences → Security."));
        }
    }
    vec![g]
}

/// 給腳本的格式：一行一件事，`標籤: 值`。純函式。/ For scripts: one fact a line, `label: value`. Pure.
pub fn status_plain(v: &Value) -> Vec<String> {
    let flag = |k: &str| if v.get(k).and_then(Value::as_bool).unwrap_or(false) { "on" } else { "off" };
    let mut out = vec![format!("two-step sign-in: {}", flag("mfa_enabled"))];
    let totp = match v.get("totp_enabled_at").and_then(Value::as_str) {
        Some(at) if flag("totp_enabled") == "on" => format!("on since {at}"),
        _ => flag("totp_enabled").to_string(),
    };
    out.push(format!("authenticator app: {totp}"));
    let passkeys = v.get("passkeys").and_then(Value::as_array).cloned().unwrap_or_default();
    out.push(format!("passkeys: {}", passkeys.len()));
    for p in &passkeys {
        out.push(format!("passkey: {}", passkey_line(p, str::to_string)));
    }
    out.push(format!("recovery codes left: {}", v.get("recovery_codes_remaining").and_then(Value::as_u64).unwrap_or(0)));
    out
}

/// 金鑰四個字一組（照驗證器 App 手動輸入的樣子）；組與組之間是不折行的空白。純函式。
/// The key in groups of four (as authenticator apps show it for typing in); the blanks between groups don't break. Pure.
pub fn grouped(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().filter(|c| !c.is_whitespace()).collect();
    chars.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(&ui::GLUE.to_string())
}

/// otpauth 連結裡的帳號（`Telepy:alice@host` → `alice@host`）。/ The account in an otpauth link.
pub fn otpauth_account(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    let label = urlencoding::decode(url.path().trim_start_matches('/')).ok()?.into_owned();
    Some(label.split_once(':').map(|(_, a)| a.to_string()).unwrap_or(label))
}

/// `--save-codes` 先檢查：不覆寫已經有的檔、資料夾要在。/ `--save-codes`, checked first: never overwrite, the folder must exist.
fn check_save_path(path: Option<&Path>) -> Result<()> {
    let Some(p) = path else { return Ok(()) };
    if p.exists() {
        bail!(tr!("{} already exists, and telepy never overwrites it. Name a new file for --save-codes.", p.display()));
    }
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if !dir.is_dir() {
        bail!(tr!("The folder {} doesn't exist; --save-codes writes a new file into an existing folder.", dir.display()));
    }
    Ok(())
}

/// 存復原碼的檔案內容。純函式。/ What the recovery-code file holds. Pure.
pub fn codes_file(codes: &[String], username: &str, server: &str, today: &str) -> String {
    let mut s = format!("Telepy recovery codes for {username} on {server} ({today})\nEach code works once, when your authenticator app or passkey isn't at hand.\n\n");
    for c in codes {
        s.push_str(c);
        s.push('\n');
    }
    s
}

/// 寫一個新檔，只有自己讀得到（Unix 0600；已經有就失敗）。/ Write a new file only you can read (0600 on Unix; fails if it exists).
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(text.as_bytes())
}

/// 復原碼印一次（標準輸出：一行一個），要存就存。回結束碼：存不了 = 1（碼已經印出來了）。
/// Show the recovery codes once (stdout, one a line) and save them when asked. Exit code: 1 when saving failed
/// (the codes are on the screen anyway).
fn show_codes(codes: &[String], save: Option<&Path>, username: &str, server: &str) -> i32 {
    let human = ui::human();
    if human {
        outln!();
        outln!("{}", color::out(color::BOLD, ts!("Recovery codes")));
        for c in codes {
            outln!("  {c}");
        }
        outln!();
    } else {
        for c in codes {
            outln!("{c}");
        }
    }
    ui::say(Mark::Warn, ts!("Keep these somewhere safe, such as a password manager: each works once, for when your authenticator app or passkey isn't at hand, and Telepy doesn't show them again."));
    let Some(path) = save else { return 0 };
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    match write_private(path, &codes_file(codes, username, server, &today)) {
        Ok(()) => {
            // Unix：檔案是 0600。Windows 的檔案權限跟著資料夾，Telepy 沒辦法替人保證。
            // Unix: the file is 0600. On Windows a file takes its folder's permissions, which telepy can't vouch for.
            let saved = if cfg!(unix) {
                tr!("Saved them to {} (only you can read it).", path.display())
            } else {
                tr!("Saved them to {}; it can be read by whoever can read that folder, so keep it in one of your own.", path.display())
            };
            ui::say(Mark::Ok, &saved);
            0
        }
        Err(e) => {
            ui::say(Mark::Bad, &tr!("Couldn't save them to {} ({e}); copy them from above.", path.display()));
            1
        }
    }
}

fn recovery_list(v: &Value) -> Vec<String> {
    v.get("recovery_codes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn totp_add(api: &Api, no_qr: bool, save: Option<&Path>) -> Result<i32> {
    need_terminal("mfa totp add")?;
    check_save_path(save)?;
    let me = person(api)?;
    let st = mfa_status(api)?;
    if st.get("totp_enabled").and_then(Value::as_bool).unwrap_or(false) {
        bail!(ts!("The authenticator app is already on. To move it to another phone: telepy mfa totp remove, then telepy mfa totp add."));
    }
    let first = !st.get("mfa_enabled").and_then(Value::as_bool).unwrap_or(false);
    if first && me.get("has_password").and_then(Value::as_bool) == Some(false) {
        bail!(tr!("Your account has no Telepy password to confirm this with, so the first second factor can't be set up from here.\nSet it up in the web app: Preferences → Security ({}).", security_url(&api.server)));
    }
    if first {
        // 第一個因素：沒有因素可以確認是本人，改用帳號密碼（被偷的登入不能自己綁一個驗證器）。
        // The first factor: there is no factor to confirm with yet, so the account password is asked instead.
        ui::say(Mark::Warn, ts!("This is your account's first second factor, so Telepy asks for your password to make sure it's you."));
    }
    let mut body = json!({});
    if first {
        body.put("password", Value::String(hidden(ts!("Telepy password"))?));
    }
    let setup = confirmed(api, Method::POST, "/api/auth/mfa/totp/setup", body, ("password", ts!("Telepy password")), &api.server)?;
    let (secret, uri) = (str_of(&setup, "secret"), str_of(&setup, "otpauth_uri"));
    if secret.is_empty() || uri.is_empty() {
        bail!(ts!("Telepy's answer had no key in it; try the web app (Preferences → Security)."));
    }
    show_setup(secret, uri, no_qr);
    let mut wrong: usize = 0;
    let enabled = loop {
        let code: String = visible(ts!("6-digit code from the app"))?.chars().filter(|c| !c.is_whitespace()).collect();
        match ui::wait(ts!("Checking the code"), || api.json(Method::POST, "/api/auth/mfa/totp/enable", Some(&json!({ "code": code })))) {
            Ok(v) => break v,
            Err(e) if code_of(&e) == "mfa_invalid" => {
                wrong = wrong.saturating_add(1);
                if wrong >= TRIES {
                    bail!(ts!("That code didn't work either. The authenticator app is not on; run telepy mfa totp add again (and check the phone's clock)."));
                }
                ui::say(Mark::Bad, ts!("That code didn't work. Check that the phone's clock is right, then type the next code the app shows."));
            }
            Err(e) if code_of(&e) == "mfa_locked" => bail!(ts!("Too many wrong codes. Try again in 15 minutes.")),
            Err(e) => return Err(e),
        }
    };
    ui::say(Mark::Ok, ts!("The authenticator app is on: signing in to Telepy now asks for a code from it."));
    let codes = recovery_list(&enabled);
    if codes.is_empty() {
        // 帳號本來就有第二因素（passkey）：復原碼照舊，沒有新的可以存。/ The account had a factor already (a passkey):
        // its recovery codes stay, so there is nothing new to save.
        if let Some(path) = save {
            ui::say(Mark::Warn, &tr!("Your recovery codes are the ones you already have, so nothing was written to {path}. For a new set saved to a file: telepy mfa recovery-codes --save-codes {path}", path = path.display()));
        }
        return Ok(0);
    }
    Ok(show_codes(&codes, save, str_of(&me, "username"), &api.server))
}

/// 掃描用的 QR code、手動輸入用的金鑰與連結（stderr：這是對話的一部分）。/ The QR code to scan and the key and link to type in (stderr: part of the conversation).
fn show_setup(secret: &str, uri: &str, no_qr: bool) {
    let human = ui::human_err();
    let drawn = !no_qr && draw_qr(uri);
    let say_how = if drawn { ts!("Scan the QR code above with your authenticator app, or type the key into it by hand:") } else { ts!("Type the key into your authenticator app by hand (or open the link on the phone):") };
    if human {
        ui::tell(color::PLAIN, say_how);
        let mut g = ui::Group::new("");
        g.row(ts!("key"), grouped(secret));
        if let Some(account) = otpauth_account(uri) {
            g.row(ts!("account"), account);
        }
        g.row(ts!("type"), ts!("time-based, 6 digits"));
        g.row(ts!("link"), "").code(uri);
        ui::eprint(&[g]);
        eoutln!();
    } else {
        eoutln!("{say_how}");
        eoutln!("key: {}", grouped(secret).replace(ui::GLUE, " "));
        if let Some(account) = otpauth_account(uri) {
            // 解過 % 編碼的字（`%1B` 變回 ESC）要再清一次才印。/ Percent-decoded text (`%1B` is ESC again) is cleaned before printing.
            eoutln!("account: {}", crate::clean::line(&account));
        }
        eoutln!("link: {uri}");
    }
}

fn totp_remove(api: &Api) -> Result<i32> {
    need_terminal("mfa totp remove")?;
    person(api)?;
    let st = mfa_status(api)?;
    if !st.get("totp_enabled").and_then(Value::as_bool).unwrap_or(false) {
        ui::say(Mark::Off, ts!("The authenticator app isn't on; there is nothing to remove."));
        return Ok(0);
    }
    let passkeys = st.get("passkeys").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    if passkeys == 0 {
        ui::say(Mark::Warn, ts!("It is your only second factor: removing it turns two-step sign-in off, and your recovery codes stop working too."));
    }
    confirmed(api, Method::DELETE, "/api/auth/mfa/totp", json!({}), ("password", ts!("Telepy password")), &api.server)?;
    ui::say(Mark::Ok, ts!("The authenticator app is off."));
    ui::hint(ts!("telepy mfa totp add sets one up again, on a new phone too."));
    Ok(0)
}

fn recovery_codes(api: &Api, save: Option<&Path>) -> Result<i32> {
    need_terminal("mfa recovery-codes")?;
    check_save_path(save)?;
    let me = person(api)?;
    let st = mfa_status(api)?;
    if !st.get("mfa_enabled").and_then(Value::as_bool).unwrap_or(false) {
        bail!(ts!("Recovery codes come with two-step sign-in, which is off for your account. Turn it on first: telepy mfa totp add."));
    }
    ui::say(Mark::Warn, ts!("A new set replaces the old one: the codes you have now stop working."));
    let v = confirmed(api, Method::POST, "/api/auth/mfa/recovery-codes", json!({}), ("password", ts!("Telepy password")), &api.server)?;
    let codes = recovery_list(&v);
    if codes.is_empty() {
        bail!(ts!("Telepy's answer had no codes in it; make a new set in the web app (Preferences → Security)."));
    }
    Ok(show_codes(&codes, save, str_of(&me, "username"), &api.server))
}

/// 新出現的 passkey（`before` = 原本就有的 id）。純函式。/ A passkey that wasn't there before. Pure.
pub fn new_passkey<'a>(status: &'a Value, before: &[i64]) -> Option<&'a Value> {
    status.get("passkeys")?.as_array()?.iter().find(|p| p.get("id").and_then(Value::as_i64).is_some_and(|id| !before.contains(&id)))
}

fn passkey_add(api: &Api, no_qr: bool) -> Result<i32> {
    person(api)?;
    let st = mfa_status(api)?;
    let before: Vec<i64> = st.get("passkeys").and_then(Value::as_array).map(|a| a.iter().filter_map(|p| p.get("id").and_then(Value::as_i64)).collect()).unwrap_or_default();
    let first = !st.get("mfa_enabled").and_then(Value::as_bool).unwrap_or(false);
    let url = security_url(&api.server);
    // passkey 是瀏覽器（或手機）跟網站自己的頁面一起做出來的（WebAuthn），終端機做不到，所以交給網頁。
    // A passkey is made by the browser (or a phone) together with the site's own page (WebAuthn); a terminal can't, so the web app does it.
    ui::tell(color::PLAIN, ts!("A passkey is made by your browser or phone together with Telepy's own page, which a terminal can't do. So it continues in the web app: Preferences → Security → Add a passkey."));
    if !no_qr && draw_qr(&url) {
        ui::tell(color::PLAIN, ts!("To add a passkey on your phone instead, scan the QR code above with it."));
    }
    eoutln!("  {}", ui::linked_err(&url));
    if crate::open_in_browser(&url).is_err() {
        ui::say(Mark::Warn, ts!("Couldn't open a browser here; open the link above yourself."));
    }
    eoutln!("{} {}", color::err(color::DIM, "…"), ts!("Waiting for the new passkey (Ctrl+C to stop)…"));
    let start = Instant::now();
    while start.elapsed() < PASSKEY_WAIT {
        std::thread::sleep(PASSKEY_POLL);
        let now = match api.get("/api/auth/mfa") {
            Ok(v) => v,
            // 登入沒了或不准：停。一時不通（網路、後端重啟的 502）：下一輪再問。/ Sign-in gone or refused: stop. A blip
            // (the network, a 502 while the backend restarts): ask again next round.
            Err(e) if poll_error_stops(&e) => return Err(e),
            Err(_) => continue,
        };
        if let Some(p) = new_passkey(&now, &before) {
            ui::say(Mark::Ok, &tr!("Added the passkey \"{}\".", str_of(p, "name")));
            if first {
                ui::hint(ts!("It is your first second factor, so Telepy showed your recovery codes in the browser: keep them somewhere safe."));
            }
            return Ok(0);
        }
    }
    bail!(ts!("No new passkey showed up within 10 minutes. Run telepy mfa passkey add again when you're ready."))
}

// ---------------------------------------------------------------- QR codes in the terminal

/// QR code 四周的留白（模組數）：規格是 4，相機靠它找到碼的邊（`qrcode` 的 renderer 照這個留）。
/// The quiet zone round a QR code, in modules: 4, as the standard says (what `qrcode`'s renderer leaves).
pub const QUIET: usize = 4;

/// 有顏色時：黑字白底，不管終端機是深色還是淺色主題，畫出來都是白底黑碼。/ With colour: black on bright white, so the code is dark on light whatever the terminal's theme.
const QR_STYLE: anstyle::Style = anstyle::AnsiColor::Black.on_default().bg_color(Some(anstyle::Color::Ansi(anstyle::AnsiColor::BrightWhite)));

/// 一個 QR code 在終端機裡的樣子（純函式）：`qrcode` 的半格方塊 renderer，一格字畫上下兩個模組，四周留 [`QUIET`]
/// 個模組。`colour` = 每一行都明講黑字白底，方塊是深色模組——深色、淺色主題都掃得到；沒顏色時方塊是淺色模組（終端機
/// 自己的淺色字），在深色主題上就是正確的碼，在淺色主題上是反白的碼（手機相機也讀得到）。編不出來（太長）= None。
/// A QR code for the terminal (pure): `qrcode`'s half-block renderer, one cell for two modules, with a
/// [`QUIET`]-module margin. `colour` = every line says black on white outright and the blocks are the dark modules, so
/// it scans on dark and light themes alike; without colour the blocks are the light modules (the terminal's own light
/// text), which is the right code on a dark theme and an inverted one on a light theme (phone cameras read those too).
/// None = it can't be encoded (too long).
pub fn qr_lines(data: &str, colour: bool) -> Option<Vec<String>> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::L).ok()?;
    let mut r = code.render::<Dense1x2>();
    r.quiet_zone(true).module_dimensions(1, 1);
    if !colour {
        r.dark_color(Dense1x2::Light).light_color(Dense1x2::Dark);
    }
    let text = r.build();
    Some(text.lines().map(|l| if colour { color::paint(true, QR_STYLE, l) } else { l.to_string() }).collect())
}

/// 在 stderr 畫一個 QR code（縮兩格）；終端機太窄、編不出來就不畫。回有沒有畫。
/// Draw a QR code on stderr (indented two cells); not when the terminal is too narrow or it can't be encoded. Returns whether it was drawn.
pub(crate) fn draw_qr(data: &str) -> bool {
    let colour = color::enabled(Stream::Err);
    let Some(lines) = qr_lines(data, colour) else { return false };
    let width = lines.first().map(|l| crate::table::width(&crate::tapi::strip_ansi(l))).unwrap_or(0);
    // 留最後一格不寫（寫滿整列時有的終端機會先換行，碼就歪了）。/ The last column stays free (a full row makes some terminals wrap, which skews the code).
    if width.saturating_add(2) >= ui::columns(Stream::Err) {
        return false;
    }
    eoutln!();
    for l in &lines {
        eoutln!("  {l}");
    }
    eoutln!();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_passkey_wait_stops_for_a_dead_sign_in_and_rides_out_a_restart() {
        let http_err = |status: u16| anyhow::Error::new(HttpError { status, body: serde_json::json!({"error": "x"}) });
        assert!(poll_error_stops(&http_err(401)));
        assert!(poll_error_stops(&http_err(403)));
        for blip in [502, 503, 504, 500, 429] {
            assert!(!poll_error_stops(&http_err(blip)), "{blip} is a blip");
        }
        assert!(poll_error_stops(&anyhow::Error::new(crate::api::SignInGone("gone".into()))), "a refused renewal");
        assert!(!poll_error_stops(&anyhow::anyhow!("connection refused")), "unreachable for a moment");
    }

    #[test]
    fn a_qr_code_has_its_quiet_zone_and_finder_patterns_in_both_renderings() {
        let uri = "otpauth://totp/Telepy%3Aalice%40telepy.example.com?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=Telepy&algorithm=SHA1&digits=6&period=30";
        let code = qrcode::QrCode::with_error_correction_level(uri.as_bytes(), qrcode::EcLevel::L).unwrap();
        let size = code.width() + 2 * QUIET;
        for colour in [true, false] {
            let lines = qr_lines(uri, colour).unwrap();
            let plain: Vec<String> = lines.iter().map(|l| crate::tapi::strip_ansi(l)).collect();
            assert_eq!(plain.len(), size.div_ceil(2), "two modules a line");
            assert!(plain.iter().all(|l| l.chars().count() == size), "every line is the full width");
            assert!(size <= 60, "an otpauth link fits an 80-column terminal with room to spare: {size}");
            if colour {
                // 每一行都明講顏色、而且收回來。/ Every line states its colours and closes them.
                assert!(lines.iter().all(|l| l.starts_with('\u{1b}') && l.ends_with("\u{1b}[0m")), "{:?}", lines[0]);
                // 上方留白 = 兩行淺色（空白、白底）；第三行是左上角定位圖案的頂邊與第二列。
                // The top margin is two light lines (blanks on white); the third holds the top-left finder's first two rows.
                assert!(plain[0].chars().all(|c| c == ' ') && plain[1].chars().all(|c| c == ' '));
                assert_eq!(plain[2].chars().skip(QUIET).take(7).collect::<String>(), "█▀▀▀▀▀█");
                assert!(plain[2].starts_with("    "), "left margin");
            } else {
                // 沒顏色：方塊是淺色模組，留白整片都是方塊，定位圖案反過來。/ No colour: blocks are the light modules.
                assert!(plain[0].chars().all(|c| c == '█') && plain[1].chars().all(|c| c == '█'));
                assert_eq!(plain[2].chars().skip(QUIET).take(7).collect::<String>(), " ▄▄▄▄▄ ");
                assert!(plain[2].starts_with("████"), "left margin");
            }
        }
        // 奇數高：最後一行的下半格在碼外面，不畫。/ Odd height: the last line's lower half is outside the code.
        assert_eq!(size % 2, 1);
        let last = crate::tapi::strip_ansi(qr_lines(uri, false).unwrap().last().unwrap());
        assert!(last.chars().all(|c| c == '▀'), "{last}");
        assert!(qr_lines(&"x".repeat(5000), true).is_none(), "too long for any QR code");
    }

    #[test]
    fn a_short_link_makes_a_small_code() {
        let lines = qr_lines("https://telepy.example.com/tunnels?prefs=security", true).unwrap();
        let w = crate::table::width(&crate::tapi::strip_ansi(&lines[0]));
        assert!(w <= 45, "{w}");
    }

    /// 伺服器列了什麼就只收什麼：打進來的當那一種送；一種碼都沒有 = None，問都不問。
    /// Only what the server lists is taken: what is typed is sent as that kind. With no code at all it is None, and nothing is asked.
    #[test]
    fn typed_codes_become_the_right_proof() {
        let all = || json!({"methods": ["passkey", "totp", "recovery_code"]});
        let cases = [
            (all(), "123 456", Some(("totp", "123456"))),
            (all(), " abcd-efgh-jkmn ", Some(("recovery_code", "abcd-efgh-jkmn"))),
            // 五個數字不是驗證器的碼。/ Five digits are no authenticator code.
            (all(), "12345", Some(("recovery_code", "12345"))),
            // 沒有驗證器：打什麼都是復原碼。/ No authenticator app: whatever is typed is a recovery code.
            (json!({"methods": ["passkey", "recovery_code"]}), "123456", Some(("recovery_code", "123456"))),
            // 復原碼用光了：打什麼都是驗證器的碼。/ The recovery codes are used up: whatever is typed is the authenticator's.
            (json!({"methods": ["totp"]}), "123 45", Some(("totp", "12345"))),
            // 舊的伺服器沒有列：看樣子。/ An older server lists none: by its shape.
            (json!({}), "123456", Some(("totp", "123456"))),
            (json!({"methods": ["passkey"]}), "123456", None),
            (json!({"methods": []}), "123456", None),
        ];
        for (said, typed, sent) in cases {
            let sent = sent.map(|(method, code)| json!({"method": method, "code": code}));
            assert_eq!(codes(&said).map(|c| proof(typed, c)), sent, "{said} {typed}");
        }
    }

    #[test]
    fn the_key_is_grouped_and_the_account_read_from_the_link() {
        let g = grouped("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP");
        assert_eq!(g.replace(ui::GLUE, " "), "JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP");
        assert_eq!(g.split(ui::GLUE).count(), 8);
        assert_eq!(otpauth_account("otpauth://totp/Telepy%3Aalice%40telepy.example.com?secret=X&issuer=Telepy").as_deref(), Some("alice@telepy.example.com"));
        assert_eq!(otpauth_account("nonsense"), None);
    }

    #[test]
    fn rules_and_outcomes_are_said_plainly() {
        assert_eq!(rule_message("too_short").as_deref(), Some("Use at least 8 characters."));
        assert_eq!(rule_message("same_as_username").as_deref(), Some("The password can't be the account name."));
        assert_eq!(rule_message("new_rule"), None);
        assert_eq!(password_outcome(false, true, 2).0, "Password changed. The 2 browsers signed in to your account were signed out.");
        assert_eq!(password_outcome(false, true, 1).0, "Password changed. The 1 browser signed in to your account was signed out.");
        assert_eq!(password_outcome(true, true, 0).0, "Password set. No browser was signed in to your account.");
        assert_eq!(password_outcome(false, false, 0).0, "Password changed. Browsers signed in to your account stay signed in.");
        assert_eq!(minutes(1), "1 minute");
        assert_eq!(minutes(61), "2 minutes");
        assert_eq!(minutes(0), "1 minute");
        assert_eq!(security_url("https://t.example.com/"), "https://t.example.com/tunnels?prefs=security");
    }

    #[test]
    fn a_password_no_terminal_can_set_is_said_before_anything_is_typed() {
        let sso = json!({"kind": "sso", "provider": "Corp SSO"});
        let scim = json!({"kind": "scim", "provider": "Corp SSO"});
        let web = "https://t.example.com/tunnels?prefs=security";
        for (me, said) in [
            (json!({"has_password": true, "mfa_enabled": false, "password_managed_by": null}), None),
            // 沒有密碼，但打得出一個碼來證明是本人。/ No password, but a code can be typed that proves it.
            (json!({"has_password": false, "mfa_enabled": true, "password_managed_by": null}), None),
            (json!({"has_password": false, "mfa_enabled": false, "password_managed_by": null}), Some("Set it there: Preferences → Security (https://t.example.com/tunnels?prefs=security).")),
            (json!({"has_password": false, "mfa_enabled": false, "password_managed_by": sso}), Some("signs in through Corp SSO")),
            (json!({"has_password": false, "mfa_enabled": true, "password_managed_by": sso}), Some("signs in through Corp SSO")),
            (json!({"has_password": false, "mfa_enabled": true, "password_managed_by": scim}), Some("Corp SSO manages your account")),
            // 舊伺服器不說誰在管：照以前的說法。/ An older server doesn't say who manages it: as before.
            (json!({"has_password": false, "mfa_enabled": true}), None),
            (json!({"has_password": false, "mfa_enabled": false}), Some("it signs in through Google or single sign-on")),
            (json!({}), None),
        ] {
            let why = not_from_here(&me, web);
            assert_eq!(why.is_some(), said.is_some(), "{me}: {why:?}");
            assert!(said.is_none_or(|said| why.as_deref().is_some_and(|why| why.contains(said))), "{me}: {why:?}");
        }
    }

    fn sample() -> Value {
        json!({
            "mfa_enabled": true, "methods": ["passkey", "totp", "recovery_code"], "totp_enabled": true,
            "totp_enabled_at": "2026-12-01T09:30:00+08:00",
            "passkeys": [
                {"id": 3, "name": "MacBook Touch ID", "created_at": "2026-11-20T10:00:00+08:00", "last_used_at": "2026-12-08T08:00:00+08:00"},
                {"id": 7, "name": "YubiKey 5C", "created_at": "2026-11-21T10:00:00+08:00", "last_used_at": null}
            ],
            "recovery_codes_remaining": 2
        })
    }

    #[test]
    fn status_for_people_and_for_scripts() {
        let now = crate::table::parse_iso("2026-12-08T03:00:00Z").unwrap();
        let text = crate::tapi::strip_ansi(&ui::render_to(&status_groups(&sample(), now), false, 78));
        assert!(text.contains("✓ two-step sign-in   on"), "{text}");
        assert!(text.contains("authenticator app  on since 2026-1"), "{text}");
        assert!(text.contains("MacBook Touch ID, last used 3 hours ago") && text.contains("YubiKey 5C, not used yet"), "{text}");
        assert!(text.contains("! recovery codes     2 left") && text.contains("telepy mfa recovery-codes"), "few codes left: a warning and the command: {text}");
        assert_eq!(text.matches("passkeys").count(), 1, "the label once for every passkey");
        // 每個指令都要先打一個碼；一個都沒有的帳號，哪個指令都做不到，網頁才行。/ Every command asks for a code first: for an account without any, none of them can do it and the web app can.
        for (methods, totp, can) in [(json!(["passkey", "totp"]), true, true), (json!(["passkey"]), false, false)] {
            let mut none = sample();
            (none["methods"], none["totp_enabled"], none["recovery_codes_remaining"]) = (methods, json!(totp), json!(0));
            let text = crate::tapi::strip_ansi(&ui::render_to(&status_groups(&none, now), false, 78));
            assert!(text.contains("! recovery codes     0 left") && text.contains("telepy mfa ") == can && text.contains("Preferences → Security") != can, "{text}");
        }
        let off = json!({"mfa_enabled": false, "totp_enabled": false, "totp_enabled_at": null, "passkeys": [], "recovery_codes_remaining": 0});
        let text = crate::tapi::strip_ansi(&ui::render_to(&status_groups(&off, now), false, 78));
        assert!(text.contains("! two-step sign-in   off") && text.contains("telepy mfa totp add") && text.contains("telepy mfa passkey add"), "{text}");
        assert_eq!(
            status_plain(&sample()),
            vec![
                "two-step sign-in: on",
                "authenticator app: on since 2026-12-01T09:30:00+08:00",
                "passkeys: 2",
                "passkey: MacBook Touch ID, last used 2026-12-08T08:00:00+08:00",
                "passkey: YubiKey 5C, not used yet",
                "recovery codes left: 2",
            ]
        );
        assert_eq!(status_plain(&off)[1], "authenticator app: off");
    }

    #[test]
    fn a_new_passkey_is_the_one_not_seen_before() {
        assert_eq!(new_passkey(&sample(), &[3]).map(|p| p["name"].clone()), Some(json!("YubiKey 5C")));
        assert!(new_passkey(&sample(), &[3, 7]).is_none());
        assert!(new_passkey(&json!({}), &[]).is_none());
    }

    #[test]
    fn saved_codes_never_overwrite_and_stay_private() {
        let dir = tempfile_dir();
        let path = dir.join("codes.txt");
        assert!(check_save_path(Some(&path)).is_ok());
        let text = codes_file(&["abcd-efgh-jkmn".into(), "pqrs-tuvw-xyz2".into()], "alice", "https://t.example.com", "2026-12-08");
        assert!(text.starts_with("Telepy recovery codes for alice on https://t.example.com (2026-12-08)\n"));
        assert!(text.ends_with("\nabcd-efgh-jkmn\npqrs-tuvw-xyz2\n"));
        write_private(&path, &text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(check_save_path(Some(&path)).unwrap_err().to_string().contains("never overwrites"));
        assert!(write_private(&path, "again").is_err(), "create_new");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(check_save_path(Some(&dir.join("missing").join("codes.txt"))).is_err());
        assert!(check_save_path(None).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("telepy-account-test-{}-{}", std::process::id(), crate::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
