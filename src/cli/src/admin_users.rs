//! `telepy admin users`：管理員在終端機裡管帳號——列出帳號與等核准的註冊、建立帳號（設定連結 / Google / 臨時密碼）、
//! 重設別人的密碼（連結或臨時密碼）、核准或拒絕註冊。伺服器只讓 `telepy login` 的瀏覽器登入打這些路由（API token、
//! 其他 app 一律拒絕），而且每個寫入都要一個新的驗證碼或復原碼（`api::admin_cli`）：偷到這台電腦上的登入，單靠它加不了
//! 帳號。碼照打照顯示（只能用一次），從不放在參數或環境變數裡；沒有終端機就拒絕。角色與群組用名稱，伺服器對照。
//! 共用 `account.rs` 的問碼、QR code 與錯誤讀法。設計與約定見 `.claude/rules/accounts.md` 與 `.claude/rules/cli.md`。
//!
//! `telepy admin users`: administrators manage accounts from the terminal — list accounts and sign-ups waiting for
//! approval, create accounts (setup link / Google / temporary password), reset someone's password (a link or a
//! temporary password), approve or decline sign-ups. The server takes these routes from `telepy login` browser
//! sign-ins only (API tokens and other apps are refused) and wants a fresh authenticator or recovery code with every
//! write (`api::admin_cli`): a sign-in copied off this computer can't add accounts on its own. Codes are typed
//! visibly (each works once), never taken from arguments or the environment; without a terminal it refuses. Roles and
//! groups are named; the server looks them up. The code prompt, QR codes and error reading come from `account.rs`.

use crate::json::JsonAt;
use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use reqwest::Method;
use serde_json::{json, Value};

use crate::account::{self, code_of, http, str_of};
use crate::api::Api;
use crate::color;
use crate::lang::{self, noun};
use crate::password_rules;
use crate::ui::{self, Mark};

// ---------------------------------------------------------------- arguments

#[derive(Args, Debug)]
pub struct AdminArgs {
    #[command(subcommand)]
    pub area: AdminArea,
}

#[derive(Subcommand, Debug)]
pub enum AdminArea {
    /// Accounts: list, create, reset passwords, approve sign-ups
    ///
    /// Administrators only, signed in with telepy login (not an API token). Every change asks for a code from your authenticator app or a recovery code.
    Users(UsersArgs),
}

#[derive(Args, Debug)]
pub struct UsersArgs {
    #[command(subcommand)]
    pub action: Option<UsersAction>,
}

#[derive(Subcommand, Debug)]
pub enum UsersAction {
    /// The accounts, or the sign-ups waiting for approval
    ///
    /// What `telepy admin users` does when no subcommand is given.
    Ls {
        /// The sign-ups waiting for approval instead: method, email, note, when and from where
        #[arg(long)]
        pending: bool,
        /// Machine-readable output (the server's rows as they are)
        #[arg(long)]
        json: bool,
    },
    /// Create an account; a one-time setup link by default
    ///
    /// The link is printed and drawn as a QR code; Telepy doesn't email it. --google links the account at their first Google sign-in with --email; --temporary-password makes a password here that they replace at the first sign-in.
    Create(CreateArgs),
    /// A password reset link for someone, or a temporary password
    ///
    /// A one-time link by default: they choose the new password, their two-step sign-in stays. --temporary sets a generated password instead, which removes their two-step sign-in and signs them out everywhere.
    ResetPassword(ResetArgs),
    /// Let a waiting sign-up in, optionally into roles and groups
    Approve(ApproveArgs),
    /// Turn a waiting sign-up down
    ///
    /// The account stays disabled and is deleted 7 days later; until then nobody can sign up with that name.
    Decline(DeclineArgs),
}

/// 連結能用多久。/ How long a link works.
pub const EXPIRES: [&str; 4] = ["1h", "24h", "3d", "7d"];

#[derive(Args, Debug)]
pub struct CreateArgs {
    /// The new account's name: letters, digits and . @ + - _
    pub name: String,
    /// Their email address (needed with --google)
    #[arg(long, value_name = "ADDRESS")]
    pub email: Option<String>,
    /// Make it an administrator
    #[arg(long)]
    pub admin: bool,
    /// A role to start in, by name (feature permissions; repeat for more)
    #[arg(long = "role", value_name = "NAME")]
    pub roles: Vec<String>,
    /// A group to start in, by name (tunnels shared with it; repeat for more)
    #[arg(long = "group", value_name = "NAME")]
    pub groups: Vec<String>,
    /// They sign in with Google: the account is linked at their first Google sign-in with --email
    #[arg(long, requires = "email", conflicts_with = "temporary_password")]
    pub google: bool,
    /// A temporary password made here and shown once; they choose their own at the first sign-in
    #[arg(long)]
    pub temporary_password: bool,
    /// How long the setup link works: 1h, 24h, 3d or 7d (default 3d)
    #[arg(long, value_parser = EXPIRES, value_name = "TIME", conflicts_with_all = ["google", "temporary_password"])]
    pub expires: Option<String>,
    /// Don't draw the setup link as a QR code
    #[arg(long)]
    pub no_qr: bool,
}

#[derive(Args, Debug)]
pub struct ResetArgs {
    /// The account's name
    pub name: String,
    /// A generated temporary password instead of a link: removes their two-step sign-in, signs them out everywhere
    #[arg(long)]
    pub temporary: bool,
    /// How long the link works: 1h, 24h, 3d or 7d (default 3d)
    #[arg(long, value_parser = EXPIRES, value_name = "TIME", conflicts_with = "temporary")]
    pub expires: Option<String>,
    /// Leave the browsers signed in as them signed in (a link signs them out by default)
    #[arg(long, conflicts_with = "temporary")]
    pub keep_sign_ins: bool,
    /// Don't draw the link as a QR code
    #[arg(long)]
    pub no_qr: bool,
}

#[derive(Args, Debug)]
pub struct ApproveArgs {
    /// The name they signed up with; leave it out in a terminal to pick one of the sign-ups waiting
    #[arg(index = 1, required = true)]
    pub name: Option<String>,
    /// A role to put them in, by name (repeat for more)
    #[arg(long = "role", value_name = "NAME")]
    pub roles: Vec<String>,
    /// A group to put them in, by name (repeat for more)
    #[arg(long = "group", value_name = "NAME")]
    pub groups: Vec<String>,
    /// Make them an administrator
    #[arg(long)]
    pub admin: bool,
}

#[derive(Args, Debug)]
pub struct DeclineArgs {
    /// The name they signed up with; leave it out in a terminal to pick one of the sign-ups waiting
    #[arg(index = 1, required = true)]
    pub name: Option<String>,
    /// Why, shown to them when they sign in with the right password (300 characters at most)
    #[arg(long, value_name = "TEXT")]
    pub reason: Option<String>,
}

// ---------------------------------------------------------------- pure parts

/// `--expires` → 秒（預設 3 天，跟網頁、伺服器一樣）。純函式。/ `--expires` → seconds (3 days by default). Pure.
pub fn expiry_secs(v: Option<&str>) -> i64 {
    match v {
        Some("1h") => 3600,
        Some("24h") => 86_400,
        Some("7d") => 604_800,
        _ => 259_200,
    }
}

/// 連結的效期寫成字（`1 hour`、`24 hours`、`3 days`）；不是整點 / 整天的照秒數換算。純函式。
/// A link's lifetime in words (`1 hour`, `24 hours`, `3 days`). Pure.
pub fn lifetime_words(secs: i64) -> String {
    let (n, unit) = if secs >= 86_400 && secs % 86_400 == 0 && secs != 86_400 { (secs / 86_400, noun::DAY) } else { (secs.saturating_add(3599) / 3600, noun::HOUR) };
    ui::count(usize::try_from(n).unwrap_or(0), unit)
}

/// 伺服器的時間 → 這台電腦時區的 `2026-12-11 19:49`；讀不懂就原樣。/ A server time in this computer's zone; unreadable = as it is.
fn local_time(iso: &str) -> String {
    crate::table::parse_iso(iso)
        .and_then(|t| chrono::TimeZone::timestamp_opt(&chrono::Local, t, 0).single())
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| iso.to_string())
}

/// 臨時密碼的字母：沒有 0 O o 1 l I（跟網頁的 `GENERATED_ALPHABET` 一樣）。/ The temporary-password alphabet: no 0 O o 1 l I (the web's `GENERATED_ALPHABET`).
pub const ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/// 臨時密碼：16 個隨機字元、四個一組用 `-` 隔開（跟網頁的 `generatePassword` 一樣），一定符合共用的密碼規則。`pick(n)` = 0..n 的
/// 均勻亂數（正式用作業系統的亂數）。/ A temporary password: 16 random characters in groups of four joined by `-` (the web's
/// `generatePassword`), always passing the shared rules. `pick(n)` = a uniform number below n (the OS's randomness in use).
pub fn generate_password(username: &str, mut pick: impl FnMut(usize) -> usize) -> String {
    let chars: Vec<char> = ALPHABET.chars().collect();
    loop {
        let drawn: Vec<char> = (0..16).filter_map(|_| chars.get(pick(chars.len()).checked_rem(chars.len())?).copied()).collect();
        let password = drawn.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-");
        if password_rules::problem(&password, username, None).is_none() {
            return password;
        }
    }
}

fn os_pick(n: usize) -> usize {
    use rand::Rng;
    rand::rngs::OsRng.gen_range(0..n)
}

/// 一個帳號在等什麼。/ What an account waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    Approval,
    Declined,
    GoogleSignIn,
    SetupLink,
    Nothing,
}

/// 「等著什麼」：等核准、已拒絕、等設定連結、等第一次 Google 登入。純函式。
/// What an account waits for: approval, declined, its setup link, its first Google sign-in. Pure.
pub fn waiting(u: &Value) -> Waiting {
    match u.get("registration").and_then(Value::as_str) {
        Some("pending") => return Waiting::Approval,
        Some("declined") => return Waiting::Declined,
        _ => {}
    }
    match u.get("sign_in_pending").and_then(|p| p.get("kind")).and_then(Value::as_str) {
        Some("google") => Waiting::GoogleSignIn,
        Some("link") => Waiting::SetupLink,
        _ => Waiting::Nothing,
    }
}

/// 表格裡的寫法；沒有 = `-`。/ How the table says it; `-` = nothing.
pub fn waiting_for(u: &Value) -> &'static str {
    match waiting(u) {
        Waiting::Approval => ts!("approval"),
        Waiting::Declined => ts!("declined"),
        Waiting::GoogleSignIn => ts!("Google sign-in"),
        Waiting::SetupLink => ts!("setup link"),
        Waiting::Nothing => "-",
    }
}

/// 帳號表格的欄位（腳本拿到的是英文）。/ The account table's columns (scripts get the English).
pub fn user_headers() -> [&'static str; 7] {
    [ts!("NAME"), ts!("EMAIL"), ts!("ADMIN"), ts!("ACTIVE"), ts!("TWO-STEP"), ts!("LAST SIGN-IN"), ts!("WAITING FOR")]
}
/// 視窗太窄時先不印的欄位（最不重要的在前）。/ Columns a narrow window may go without, least important first.
pub fn user_spare() -> [&'static str; 2] {
    [ts!("LAST SIGN-IN"), ts!("EMAIL")]
}

/// 是 / 不是、開 / 關、從沒有：表格裡的字，上色也照它們（同一個函式寫出來的）。
/// Yes / no, on / off, never: the table's words, also what its colours go by (written by these same functions).
fn yes() -> &'static str {
    ts!("yes")
}
fn no() -> &'static str {
    ts!("no")
}
fn on() -> &'static str {
    ts!("on")
}
fn off() -> &'static str {
    ts!("off")
}

/// 一個帳號一列。`when` 把伺服器的時間寫成要給誰看的樣子（人：多久以前；腳本：原樣）。純函式。
/// One account a row. `when` writes a server time for its reader (people: how long ago; scripts: as it is). Pure.
pub fn user_row(u: &Value, when: impl Fn(&str) -> String) -> Vec<String> {
    let set = |k: &str| u.get(k).and_then(Value::as_bool).unwrap_or(false);
    let email = str_of(u, "email");
    vec![
        str_of(u, "username").to_string(),
        if email.is_empty() { "-".into() } else { email.to_string() },
        if set("is_superuser") { yes() } else { "-" }.into(),
        if set("is_active") { yes() } else { no() }.into(),
        if set("mfa_enabled") { on() } else { off() }.into(),
        u.get("last_login").and_then(Value::as_str).map(&when).unwrap_or_else(|| lang::means("never", ts!("never signed in")).into()),
        waiting_for(u).into(),
    ]
}

/// 表格底下那一行：幾個帳號、幾個管理員、幾個在等核准。純函式。/ The line under the table. Pure.
pub fn users_footer(users: &[Value]) -> String {
    let n = users.len();
    let admins = users.iter().filter(|u| u["is_superuser"] == true).count();
    let waiting = users.iter().filter(|u| u["registration"] == "pending").count();
    let mut parts = vec![ui::count(n, noun::ACCOUNT), ui::count(admins, noun::ADMINISTRATOR)];
    if waiting > 0 {
        parts.push(tr!("{waiting} waiting for approval (telepy admin users ls --pending)"));
    }
    parts.join(ts!(", "))
}

/// 等著核准的註冊表格的欄位。/ The columns of the sign-ups table.
pub fn pending_headers() -> [&'static str; 6] {
    [ts!("NAME"), lang::means("METHOD", ts!("SIGNS IN WITH")), ts!("EMAIL"), ts!("NOTE"), ts!("ASKED"), ts!("FROM")]
}
pub fn pending_spare() -> [&'static str; 2] {
    [ts!("FROM"), ts!("EMAIL")]
}

/// 一筆等著核准的註冊一列。純函式。/ One waiting sign-up a row. Pure.
pub fn pending_row(r: &Value, when: impl Fn(&str) -> String) -> Vec<String> {
    let dash = |k: &str| match str_of(r, k) {
        "" => "-".to_string(),
        v => v.to_string(),
    };
    vec![dash("username"), dash("method"), dash("email"), dash("note"), r.get("requested_at").and_then(Value::as_str).map(&when).unwrap_or_else(|| "-".into()), dash("ip")]
}

/// 新帳號 / 核准時的角色、群組、管理員，寫成一句話的尾巴：`as an administrator; roles "ops"; groups "sre"`。純函式。
/// Roles, groups and the admin flag as a sentence's tail. Pure.
pub fn joins(admin: bool, roles: &[String], groups: &[String]) -> String {
    let quoted = |v: &[String]| v.iter().map(|n| tr!("\"{n}\"")).collect::<Vec<_>>().join(ts!(", "));
    let mut parts = Vec::new();
    if admin {
        parts.push(ts!("as an administrator").to_string());
    }
    match roles {
        [] => {}
        [_] => parts.push(tr!("role {}", quoted(roles))),
        _ => parts.push(tr!("roles {}", quoted(roles))),
    }
    match groups {
        [] => {}
        [_] => parts.push(tr!("group {}", quoted(groups))),
        _ => parts.push(tr!("groups {}", quoted(groups))),
    }
    parts.join(ts!("; "))
}

/// 伺服器的欄位名稱 → 指令上的寫法。/ A server field → how the command spells it.
fn field_label(field: &str) -> &str {
    match field {
        "username" => ts!("The name"),
        "email" => "--email",
        "roles" => "--role",
        "groups" => "--group",
        "is_superuser" => "--admin",
        "reason" => "--reason",
        other => other,
    }
}

pub fn cli_sign_in() -> &'static str {
    ts!("telepy admin users needs the browser sign-in of telepy login on your own computer, not a sign-in with a code, an API token or another app: a token copied out of a script, or a code someone was tricked into approving, must not be able to manage accounts. Run telepy login <url> --no-device on your own computer, or use the web app.")
}
pub fn second_factor() -> &'static str {
    ts!("Changes to accounts from the CLI ask for a code from your authenticator app every time, and your account has no second factor. Turn one on first: telepy mfa totp add (or use the web app).")
}

/// 伺服器拒絕時說什麼（一行；`name` = 指令裡的帳號）。不認得 = None（照伺服器的原話）。純函式。
/// What to say when the server refuses (one line; `name` = the account in the command). None = unknown (the server's
/// own words then). Pure.
pub fn refusal(status: u16, body: &Value, name: &str) -> Option<String> {
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    Some(match code {
        "cli_sign_in_required" => cli_sign_in().into(),
        "second_factor_required" => second_factor().into(),
        "reauth_required" => ts!("Telepy wants a code from your authenticator app or a recovery code for this; run the command again in a terminal.").into(),
        "mfa_locked" => ts!("Too many wrong codes. Try again in 15 minutes.").into(),
        "password_managed_elsewhere" => match str_of(body, "provider") {
            "" => tr!("{name}'s sign-in is managed by the identity provider, so Telepy doesn't set a password for it: reset it there."),
            provider => tr!("{name}'s sign-in is managed by {provider}, so Telepy doesn't set a password for it: reset it there."),
        },
        "not_pending" => tr!("{name}'s sign-up isn't waiting any more: another administrator already approved or declined it."),
        "google_not_configured" => ts!("Google sign-in isn't set up on this server, so --google can't work. Send a setup link (the default) or use --temporary-password.").into(),
        "self" => ts!("That's your own account: change your password with telepy password.").into(),
        "password_rule" => {
            let rule = str_of(body, "rule");
            account::rule_message(rule).unwrap_or_else(|| ts!("The password breaks one of Telepy's password rules.").into())
        }
        "bad_expiry" => tr!("A link works for {} only.", EXPIRES.join(ts!(", "))),
        "" if status == 403 => ts!("Only administrators can manage accounts, and the account you are signed in as isn't one.").into(),
        "" if status == 400 => {
            let (field, msg) = body.as_object()?.iter().find_map(|(k, v)| v.as_array().and_then(|a| a.first()).and_then(Value::as_str).map(|m| (k.clone(), m.to_string())))?;
            tr!("{}: {msg}", field_label(&field))
        }
        _ => return None,
    })
}

fn explain(e: anyhow::Error, name: &str) -> anyhow::Error {
    match http(&e).and_then(|h| refusal(h.status, &h.body, name).map(|message| crate::api::Explained { status: h.status, message })) {
        Some(explained) => anyhow::Error::new(explained),
        None => e,
    }
}

/// 臨時密碼的期限那半句（純函式）：伺服器回了期限就說到哪一天（UTC），舊伺服器沒回就不說。
/// The half sentence about a temporary password's end (pure): the day (UTC) when the server sent one, nothing for an
/// older server that doesn't.
pub fn works_until(res: &Value, key: &str) -> String {
    match res.get(key).and_then(Value::as_str).and_then(|at| at.get(..10)).filter(|d| d.len() == 10 && d.as_bytes().get(4) == Some(&b'-')) {
        Some(day) => tr!(" It works until {day} (UTC); after that they need another one, or a reset link."),
        None => String::new(),
    }
}

/// 這個帳號現在還登入不了的原因（純函式）：停用、等核准、被拒絕。重設連結與臨時密碼照樣發得出去，但要等帳號啟用才有用，
/// 所以發完說一聲。可以登入 = None。
/// Why this account can't sign in yet (pure): disabled, waiting for approval, declined. A reset link or a temporary
/// password is still issued, but is no use until the account is enabled, so say so afterwards. None when it can.
pub fn not_usable_yet(u: &Value, name: &str) -> Option<String> {
    if u.get("is_active").and_then(Value::as_bool).unwrap_or(true) {
        return None;
    }
    Some(match u.get("registration").and_then(Value::as_str) {
        Some("pending") => tr!("{name}'s sign-up is still waiting for approval, so this is no use to them yet: telepy admin users approve {name}"),
        Some("declined") => tr!("{name}'s sign-up was declined and the account goes in a few days, so this is no use to them."),
        _ => tr!("{name}'s account is disabled, so this is no use to them until an administrator enables it in the web app."),
    })
}

// ---------------------------------------------------------------- the commands

/// `telepy admin …`。
pub fn run(api: &Api, a: AdminArgs) -> Result<i32> {
    match a.area {
        AdminArea::Users(u) => match u.action.unwrap_or(UsersAction::Ls { pending: false, json: false }) {
            UsersAction::Ls { pending: false, json } => ls(api, json),
            UsersAction::Ls { pending: true, json } => ls_pending(api, json),
            UsersAction::Create(c) => create(api, &c),
            UsersAction::ResetPassword(r) => reset_password(api, &r),
            UsersAction::Approve(a) => approve(api, &a),
            UsersAction::Decline(d) => decline(api, &d),
        },
    }
}

/// 用 API token 的登入不行（伺服器也會拒絕，這裡先說清楚）。/ A token sign-in can't (the server refuses too; say it first).
fn no_token(api: &Api) -> Result<()> {
    if api.uses_token() {
        bail!(cli_sign_in());
    }
    Ok(())
}

/// 執行寫入的管理員：先確認是管理員、有第二因素；回 (名稱, 能用的證明方法)。
/// The administrator making a change: an administrator with a second factor; returns (name, the proofs it can give).
fn administrator(api: &Api) -> Result<(String, Vec<String>)> {
    let me = ui::wait(ts!("Asking Telepy who you are"), || api.get("/api/auth/user/profile"))?;
    let username = str_of(&me, "username").to_string();
    if !me.get("is_superuser").and_then(Value::as_bool).unwrap_or(false) {
        bail!(tr!("Only administrators can manage accounts, and {username} isn't one."));
    }
    let st = ui::wait(ts!("Reading your two-step sign-in"), || api.get("/api/auth/mfa"))?;
    if !st.get("mfa_enabled").and_then(Value::as_bool).unwrap_or(false) {
        bail!(second_factor());
    }
    let methods: Vec<String> = if st.get("totp_enabled").and_then(Value::as_bool).unwrap_or(false) { vec!["totp".into(), "recovery_code".into()] } else { vec!["recovery_code".into()] };
    Ok((username, methods))
}

fn users(api: &Api) -> Result<Vec<Value>> {
    let v = ui::wait(ts!("Reading the accounts"), || api.get("/api/user/users")).map_err(|e| explain(e, ""))?;
    Ok(v.get("users").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// 名稱 → 那個帳號（完全相同的名稱）。/ A name → its account (the exact name).
fn find(list: &[Value], name: &str) -> Result<Value> {
    list.iter().find(|u| str_of(u, "username") == name).cloned().ok_or_else(|| anyhow!(tr!("There is no account called {name}. telepy admin users ls lists them.")))
}

/// 送一個寫入：先問碼（每次都要），打錯再問一次。/ Send a write: ask for a code first (every time), once more after a wrong one.
fn with_code(api: &Api, method: Method, path: &str, mut body: Value, methods: &[String], name: &str) -> Result<Value> {
    let send = |body: &Value| ui::wait(ts!("Asking Telepy"), || api.json(method.clone(), path, Some(body)));
    body.put("reauth", account::ask_code(methods)?);
    match send(&body) {
        Ok(v) => return Ok(v),
        Err(e) if code_of(&e) == "mfa_invalid" => {
            ui::say(Mark::Bad, ts!("That code didn't work. An authenticator code works once, so after another telepy admin command wait for the next one; a recovery code works once too."));
        }
        Err(e) => return Err(explain(e, name)),
    }
    body.put("reauth", account::ask_code(methods)?);
    match send(&body) {
        Ok(v) => Ok(v),
        Err(e) if code_of(&e) == "mfa_invalid" => bail!(ts!("That code didn't work either. Nothing was changed.")),
        Err(e) => Err(explain(e, name)),
    }
}

fn now() -> i64 {
    crate::now()
}

fn ls(api: &Api, as_json: bool) -> Result<i32> {
    no_token(api)?;
    let list = users(api)?;
    if as_json {
        outln!("{}", serde_json::to_string_pretty(&Value::Array(list))?);
        return Ok(0);
    }
    let human = ui::human();
    let n = now();
    let rows: Vec<Vec<String>> = list.iter().map(|u| user_row(u, |at| if human { ui::since(at, n) } else { at.to_string() })).collect();
    // 上色看欄位的位置，字是 `user_row` 用同樣的函式寫的（翻譯過的表頭不拿來比）。/ Colours go by the column's place;
    // the words are the ones `user_row` wrote with the same functions (translated headers are never compared).
    crate::print_table_sparing(&user_headers(), &rows, &user_spare(), |col, text| match col {
        2 if text == yes() => color::BOLD,
        3 if text == no() => color::DIM,
        4 if text == off() => color::DIM,
        4 if text == on() => color::GOOD,
        6 if text != "-" => color::WARN,
        _ => color::PLAIN,
    });
    ui::footer(&users_footer(&list));
    Ok(0)
}

fn ls_pending(api: &Api, as_json: bool) -> Result<i32> {
    no_token(api)?;
    let v = ui::wait(ts!("Reading the sign-ups"), || api.get("/api/user/registrations")).map_err(|e| explain(e, ""))?;
    let waiting: Vec<Value> = v.get("registrations").and_then(Value::as_array).map(|a| a.iter().filter(|r| r["status"] == "pending").cloned().collect()).unwrap_or_default();
    if as_json {
        outln!("{}", serde_json::to_string_pretty(&Value::Array(waiting))?);
        return Ok(0);
    }
    if waiting.is_empty() {
        ui::say_out(Mark::Off, ts!("No sign-ups are waiting for approval."));
        return Ok(0);
    }
    let human = ui::human();
    let n = now();
    let rows: Vec<Vec<String>> = waiting.iter().map(|r| pending_row(r, |at| if human { ui::since(at, n) } else { at.to_string() })).collect();
    crate::print_table_sparing(&pending_headers(), &rows, &pending_spare(), |_, _| color::PLAIN);
    ui::footer(&tr!("{} waiting. telepy admin users approve <name> lets one in; decline <name> turns it down.", ui::count(waiting.len(), noun::SIGN_UP)));
    Ok(0)
}

/// 一條設定 / 重設連結：說它到什麼時候、Telepy 不寄信，畫 QR code，連結本身印在標準輸出（腳本可以接）。
/// A setup / reset link: until when, that Telepy doesn't email it, the QR code, and the link itself on stdout.
fn show_link(api: &Api, link: &Value, whose: &str, reset: bool, secs: i64, no_qr: bool) {
    let url = match link.get("url").and_then(Value::as_str) {
        Some(u) if !u.is_empty() => u.to_string(),
        _ => format!("{}{}", api.server, str_of(link, "path")),
    };
    // 「還有多久」用選的效期說（相對時間往下取整，3 天的連結會變成「2 天後」）。/ Said with the chosen lifetime (relative time rounds down: a 3-day link would read "in 2 days").
    let life = lifetime_words(secs);
    let said = match (reset, link.get("expires_at").and_then(Value::as_str).map(local_time)) {
        (false, Some(until)) => tr!("The setup link works once, for {life} (until {until}). Telepy doesn't email it: send it to {whose} yourself, privately, since whoever opens it chooses the password."),
        (false, None) => tr!("The setup link works once, for {life}. Telepy doesn't email it: send it to {whose} yourself, privately, since whoever opens it chooses the password."),
        (true, Some(until)) => tr!("The reset link works once, for {life} (until {until}). Telepy doesn't email it: send it to {whose} yourself, privately, since whoever opens it chooses the password."),
        (true, None) => tr!("The reset link works once, for {life}. Telepy doesn't email it: send it to {whose} yourself, privately, since whoever opens it chooses the password."),
    };
    ui::tell(color::PLAIN, &said);
    if !no_qr && account::draw_qr(&url) {
        ui::hint(ts!("Or let them scan the QR code above with their phone."));
    }
    outln!("{}", ui::linked_out(&url));
}

fn create(api: &Api, a: &CreateArgs) -> Result<i32> {
    no_token(api)?;
    account::need_terminal("admin users create")?;
    let (_, methods) = administrator(api)?;
    let list = users(api)?;
    if let Some(u) = list.iter().find(|u| str_of(u, "username") == a.name) {
        let name = &a.name;
        bail!(match waiting(u) {
            Waiting::Approval => tr!("{name} is waiting for approval under that name: telepy admin users approve {name}."),
            Waiting::Declined => tr!("The name {name} belongs to a declined sign-up for a few more days."),
            _ => tr!("There is already an account called {name}."),
        });
    }
    let mut body = json!({ "username": a.name, "is_superuser": a.admin, "roles": a.roles, "groups": a.groups });
    if let Some(e) = &a.email {
        body.put("email", json!(e));
    }
    let temporary = a.temporary_password.then(|| generate_password(&a.name, os_pick));
    if a.google {
        body.put("sign_in", json!("google"));
    } else if let Some(pw) = &temporary {
        body.put("sign_in", json!("temporary"));
        body.put("password", json!(pw));
    } else {
        body.put("sign_in", json!("link"));
        body.put("expires_in", json!(expiry_secs(a.expires.as_deref())));
    }
    let res = with_code(api, Method::POST, "/api/user/users", body, &methods, &a.name)?;
    let tail = joins(a.admin, &a.roles, &a.groups);
    let name = &a.name;
    if a.google {
        let email = a.email.as_deref().unwrap_or("");
        ui::say(Mark::Ok, &if tail.is_empty() {
            tr!("Created the account {name}. It is linked to the Google account {email} at their first Google sign-in.")
        } else {
            tr!("Created the account {name} ({tail}). It is linked to the Google account {email} at their first Google sign-in.")
        });
        ui::hint(&tr!("Telepy doesn't email them: tell them to sign in with Google at {}.", api.server));
    } else if let Some(pw) = temporary {
        ui::say(Mark::Ok, &if tail.is_empty() { tr!("Created the account {name} with a temporary password, shown once below.") } else { tr!("Created the account {name} ({tail}) with a temporary password, shown once below.") });
        outln!("{pw}");
        ui::hint(&tr!("Give it to {name} privately. They choose their own password at their first sign-in.{}", works_until(&res, "temporary_expires_at")));
    } else {
        ui::say(Mark::Ok, &if tail.is_empty() { tr!("Created the account {name}.") } else { tr!("Created the account {name} ({tail}).") });
        show_link(api, res.get("link").unwrap_or(&Value::Null), &a.name, false, expiry_secs(a.expires.as_deref()), a.no_qr);
    }
    Ok(0)
}

fn reset_password(api: &Api, a: &ResetArgs) -> Result<i32> {
    no_token(api)?;
    account::need_terminal("admin users reset-password")?;
    let (me, methods) = administrator(api)?;
    if me == a.name {
        bail!(ts!("That's your own account: change your password with telepy password."));
    }
    let target = find(&users(api)?, &a.name)?;
    let id = target.get("id").and_then(Value::as_i64).ok_or_else(|| anyhow!(tr!("Telepy's answer had no id for {}.", a.name)))?;
    // 由身分提供者管的帳號：Telepy 不給它密碼（不必白問一個碼）。/ Managed elsewhere: no password from Telepy (no code wasted).
    let state = ui::wait(ts!("Reading the account"), || api.get(&format!("/api/user/users/{id}/password"))).map_err(|e| explain(e, &a.name))?;
    if let Some(m) = state.get("managed_by").filter(|m| m.is_object()) {
        return Err(anyhow!(refusal(400, &json!({"code": "password_managed_elsewhere", "provider": m["provider"]}), &a.name).unwrap_or_default()));
    }
    if a.temporary {
        ui::say(Mark::Warn, &tr!("A temporary password removes {0}'s two-step sign-in (authenticator app, passkeys, recovery codes), signs out every browser signed in as {0} and cancels a reset link. At the next sign-in they choose their own password, and set two-step sign-in up again if they had it.", a.name));
        let pw = generate_password(&a.name, os_pick);
        let res = with_code(api, Method::POST, &format!("/api/user/users/{id}/temporary-password"), json!({ "password": pw }), &methods, &a.name)?;
        ui::say(Mark::Ok, &tr!("{} has a temporary password now, shown once below.", a.name));
        outln!("{pw}");
        let mut facts = Vec::new();
        if res.get("factors_removed").and_then(Value::as_bool).unwrap_or(false) {
            facts.push(ts!("their two-step sign-in was removed").to_string());
        }
        match res.get("signed_out").and_then(Value::as_u64).unwrap_or(0) {
            0 => {}
            1 => facts.push(ts!("1 browser was signed out").into()),
            n => facts.push(tr!("{n} browsers were signed out")),
        }
        let (name, until) = (&a.name, works_until(&res, "expires_at"));
        ui::hint(&if facts.is_empty() {
            tr!("Give it to {name} privately.{until}")
        } else {
            tr!("Give it to {name} privately ({}).{until}", facts.join(ts!("; ")))
        });
        if let Some(note) = not_usable_yet(&target, &a.name) {
            ui::say(Mark::Warn, &note);
        }
        return Ok(0);
    }
    if a.keep_sign_ins {
        ui::say(Mark::Ok, &tr!("A reset link for {0}: they choose the new password; their two-step sign-in stays, and so do the browsers signed in as {0} (--keep-sign-ins).", a.name));
    } else {
        ui::say(Mark::Warn, &tr!("A reset link for {0}: they choose the new password and their two-step sign-in stays. Every browser signed in as {0} is signed out now; --keep-sign-ins keeps them.", a.name));
    }
    let body = json!({ "expires_in": expiry_secs(a.expires.as_deref()), "sign_out": !a.keep_sign_ins });
    let res = with_code(api, Method::POST, &format!("/api/user/users/{id}/password-link"), body, &methods, &a.name)?;
    let name = &a.name;
    let made = match res.get("signed_out").and_then(Value::as_u64).unwrap_or(0) {
        0 => tr!("Made a reset link for {name}."),
        1 => tr!("Made a reset link for {name}. 1 browser was signed out."),
        n => tr!("Made a reset link for {name}. {n} browsers were signed out."),
    };
    ui::say(Mark::Ok, &made);
    show_link(api, &res, &a.name, true, expiry_secs(a.expires.as_deref()), a.no_qr);
    if let Some(note) = not_usable_yet(&target, &a.name) {
        ui::say(Mark::Warn, &note);
    }
    Ok(0)
}

/// 等著核准的那一筆（名稱完全相同）。/ The waiting sign-up of that exact name.
fn waiting_sign_up(api: &Api, name: &str) -> Result<i64> {
    let list = users(api)?;
    let u = list.iter().find(|u| str_of(u, "username") == name).ok_or_else(|| anyhow!(tr!("Nobody signed up as {name}. telepy admin users ls --pending lists the sign-ups waiting.")))?;
    match waiting(u) {
        Waiting::Approval => u.get("id").and_then(Value::as_i64).ok_or_else(|| anyhow!(tr!("Telepy's answer had no id for {name}."))),
        Waiting::Declined => bail!(tr!("{name}'s sign-up was already declined; the account goes in a few days.")),
        _ => bail!(tr!("{name} isn't waiting for approval: it is an account already.")),
    }
}

/// 選單的列：註冊的名稱，後面是怎麼註冊的、信箱、留的話、什麼時候、從哪裡。
/// The rows of the menu: the name signed up with, then how, the email, the note, when and from where.
fn waiting_rows(waiting: &[Value], now: i64) -> Vec<crate::pick::Row> {
    let when = |at: &str| ui::since(at, now);
    let row = |r: &Value| {
        let mut cells = pending_row(r, when).into_iter();
        let name = cells.next().unwrap_or_default();
        let rest: Vec<String> = cells.map(|c| if c == "-" { String::new() } else { c }).collect();
        crate::pick::Row { name, cells: rest.iter().map(|text| crate::pick::Cell { text: text.clone(), style: crate::color::DIM, right: false }).collect(), also: vec![str_of(r, "email").to_string()], words: rest, enabled: true, ..crate::pick::Row::default() }
    };
    waiting.iter().map(row).collect()
}

/// 沒說是誰：從等著核准的註冊裡選；一個都沒有就說出來、算沒做成。回傳名稱，並印出完整的指令。
/// Nobody named: one of the sign-ups waiting is picked; with none waiting that is said, and nothing was done. Returns the
/// name and prints the full command.
fn pick_sign_up(api: &Api, word: &'static str) -> Result<String> {
    let v = ui::wait(ts!("Reading the sign-ups"), || api.get("/api/user/registrations")).map_err(|e| explain(e, ""))?;
    let waiting: Vec<Value> = v.get("registrations").and_then(Value::as_array).map(|a| a.iter().filter(|r| r["status"] == "pending").cloned().collect()).unwrap_or_default();
    if waiting.is_empty() {
        bail!(ts!("No sign-ups are waiting for approval."));
    }
    let (title, enter) = if word == "approve" { (ts!("Choose a sign-up to approve"), ts!("approve")) } else { (ts!("Choose a sign-up to decline"), ts!("decline")) };
    let at = crate::cmd::choose::one_of(title, enter, noun::SIGN_UP, &[ts!("NAME"), lang::means("METHOD", ts!("SIGNS IN WITH")), ts!("EMAIL"), ts!("NOTE"), ts!("WHEN"), ts!("FROM")], waiting_rows(&waiting, now()))?;
    let name = waiting.get(at).map(|r| str_of(r, "username").to_string()).ok_or(crate::pick::Cancelled)?;
    crate::cmd::choose::say(&["admin", "users", word], None, std::slice::from_ref(&name));
    Ok(name)
}

fn approve(api: &Api, a: &ApproveArgs) -> Result<i32> {
    no_token(api)?;
    account::need_terminal("admin users approve")?;
    let (_, methods) = administrator(api)?;
    // 沒說是誰：`parse` 只在能問的時候才讓它空著。/ Nobody named: `parse` lets that be only where asking is possible.
    let name = match &a.name {
        Some(named) => named.clone(),
        None => pick_sign_up(api, "approve")?,
    };
    let id = waiting_sign_up(api, &name)?;
    let body = json!({ "roles": a.roles, "groups": a.groups, "is_superuser": a.admin });
    with_code(api, Method::POST, &format!("/api/user/registrations/{id}/approve"), body, &methods, &name)?;
    let tail = joins(a.admin, &a.roles, &a.groups);
    ui::say(Mark::Ok, &if tail.is_empty() { tr!("Approved {name}: they can sign in now.") } else { tr!("Approved {name} ({tail}): they can sign in now.") });
    Ok(0)
}

/// 拒絕理由最長幾個字（跟伺服器一樣）。/ The longest reason (as the server keeps).
pub const REASON_MAX: usize = 300;

fn decline(api: &Api, a: &DeclineArgs) -> Result<i32> {
    no_token(api)?;
    let reason = a.reason.as_deref().unwrap_or("").trim().to_string();
    if reason.chars().count() > REASON_MAX {
        bail!(tr!("Keep --reason under {REASON_MAX} characters."));
    }
    account::need_terminal("admin users decline")?;
    let (_, methods) = administrator(api)?;
    let name = match &a.name {
        Some(named) => named.clone(),
        None => pick_sign_up(api, "decline")?,
    };
    let id = waiting_sign_up(api, &name)?;
    with_code(api, Method::POST, &format!("/api/user/registrations/{id}/decline"), json!({ "reason": reason }), &methods, &name)?;
    ui::say(Mark::Ok, &tr!("Declined {name}'s sign-up."));
    ui::hint(ts!("The account is deleted in 7 days; until then nobody can sign up with that name."));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temporary_password_says_until_when_it_works() {
        let until = works_until(&json!({"expires_at": "2026-12-15T10:00:00Z"}), "expires_at");
        assert_eq!(until, " It works until 2026-12-15 (UTC); after that they need another one, or a reset link.");
        assert_eq!(works_until(&json!({"temporary_expires_at": "2026-12-15T10:00:00.123456Z"}), "temporary_expires_at"), until);
        // 舊伺服器沒有這個欄位、或回了看不懂的東西：不說。/ An older server, or an odd value: say nothing.
        assert_eq!(works_until(&json!({}), "expires_at"), "");
        assert_eq!(works_until(&json!({"expires_at": null}), "expires_at"), "");
        assert_eq!(works_until(&json!({"expires_at": "soon"}), "expires_at"), "");
    }

    #[test]
    fn a_refusal_in_plain_words_keeps_its_exit_code() {
        let e = anyhow::Error::new(crate::api::HttpError { status: 403, body: json!({"error": "x", "code": "cli_sign_in_required"}) });
        let explained = explain(e, "alice");
        assert_eq!(crate::exit_code(&explained), 4, "a 403 still exits 4 once it is explained");
        assert!(!explained.to_string().contains("HTTP 403"), "the CLI's own sentence: {explained}");
        // 沒有對應說法的錯誤照原樣。/ An error without a sentence of its own is passed through.
        let other = explain(anyhow::Error::new(crate::api::HttpError { status: 500, body: json!({"error": "boom"}) }), "alice");
        assert_eq!(crate::exit_code(&other), 1);
    }

    #[test]
    fn a_link_for_an_account_that_cannot_sign_in_says_so() {
        assert_eq!(not_usable_yet(&json!({"is_active": true}), "bob"), None);
        assert_eq!(not_usable_yet(&json!({}), "bob"), None, "an older server without the field");
        assert!(not_usable_yet(&json!({"is_active": false}), "bob").unwrap().contains("disabled"));
        assert!(not_usable_yet(&json!({"is_active": false, "registration": "pending"}), "bob").unwrap().contains("telepy admin users approve bob"));
        assert!(not_usable_yet(&json!({"is_active": false, "registration": "declined"}), "bob").unwrap().contains("declined"));
    }

    #[test]
    fn temporary_passwords_look_like_the_webs_and_pass_the_rules() {
        let mut n = 0usize;
        let pw = generate_password("alice", |len| {
            n += 7;
            n % len
        });
        assert_eq!(pw.len(), 19);
        let groups: Vec<&str> = pw.split('-').collect();
        assert_eq!(groups.len(), 4);
        assert!(groups.iter().all(|g| g.chars().count() == 4 && g.chars().all(|c| ALPHABET.contains(c))), "{pw}");
        assert!(!ALPHABET.contains(['0', 'O', 'o', '1', 'l', 'I']));
        assert!(password_rules::problem(&pw, "alice", None).is_none());
        // 剛好跟帳號名稱一樣就重抽。/ Drawn again when it equals the account name.
        let name = "AAAA-AAAA-AAAA-AAAA";
        let mut calls = 0;
        let pw = generate_password(name, |_| {
            calls += 1;
            usize::from(calls > 16)
        });
        assert_eq!((pw.as_str(), calls), ("BBBB-BBBB-BBBB-BBBB", 32));
        assert_ne!(generate_password("bob", os_pick), generate_password("bob", os_pick), "the OS's randomness");
    }

    #[test]
    fn link_lifetimes() {
        assert_eq!(expiry_secs(None), 259_200);
        assert_eq!(expiry_secs(Some("1h")), 3600);
        assert_eq!(expiry_secs(Some("24h")), 86_400);
        assert_eq!(expiry_secs(Some("3d")), 259_200);
        assert_eq!(expiry_secs(Some("7d")), 604_800);
        let words: Vec<String> = EXPIRES.iter().map(|e| lifetime_words(expiry_secs(Some(e)))).collect();
        assert_eq!(words, ["1 hour", "24 hours", "3 days", "7 days"]);
        assert_eq!(lifetime_words(5400), "2 hours");
    }

    fn sample() -> Vec<Value> {
        vec![
            json!({"id": 1, "username": "root", "email": "root@example.com", "is_superuser": true, "is_active": true, "mfa_enabled": true, "last_login": "2026-12-08T09:00:00+08:00", "sign_in_pending": null, "registration": null}),
            json!({"id": 2, "username": "alice", "email": "", "is_superuser": false, "is_active": true, "mfa_enabled": false, "last_login": null, "sign_in_pending": {"kind": "link"}, "registration": null}),
            json!({"id": 3, "username": "bob", "email": "bob@corp.example", "is_superuser": false, "is_active": true, "mfa_enabled": false, "last_login": null, "sign_in_pending": {"kind": "google", "email": "bob@corp.example"}, "registration": null}),
            json!({"id": 4, "username": "carol", "email": "", "is_superuser": false, "is_active": false, "mfa_enabled": false, "last_login": null, "sign_in_pending": null, "registration": "pending"}),
            json!({"id": 5, "username": "dave", "email": "", "is_superuser": false, "is_active": false, "mfa_enabled": false, "last_login": null, "sign_in_pending": null, "registration": "declined"}),
        ]
    }

    #[test]
    fn accounts_become_rows_and_say_what_they_wait_for() {
        let rows: Vec<Vec<String>> = sample().iter().map(|u| user_row(u, |at| format!("<{at}>"))).collect();
        assert_eq!(rows[0], vec!["root", "root@example.com", "yes", "yes", "on", "<2026-12-08T09:00:00+08:00>", "-"]);
        assert_eq!(rows[1], vec!["alice", "-", "-", "yes", "off", "never", "setup link"]);
        assert_eq!(rows[2][6], "Google sign-in");
        assert_eq!((rows[3][3].as_str(), rows[3][6].as_str()), ("no", "approval"));
        assert_eq!(rows[4][6], "declined");
        assert!(rows.iter().all(|r| r.len() == user_headers().len()));
        assert!(user_spare().iter().all(|s| user_headers().contains(s)));
        assert_eq!(users_footer(&sample()), "5 accounts, 1 administrator, 1 waiting for approval (telepy admin users ls --pending)");
        assert_eq!(users_footer(&sample()[..1]), "1 account, 1 administrator");
    }

    #[test]
    fn sign_ups_become_rows() {
        let r = json!({"user_id": 4, "username": "carol", "email": null, "method": "password", "note": "from ops", "ip": "203.0.113.7", "requested_at": "2026-12-08T01:00:00Z", "status": "pending"});
        assert_eq!(pending_row(&r, |at| at.to_string()), vec!["carol", "password", "-", "from ops", "2026-12-08T01:00:00Z", "203.0.113.7"]);
        // 選單的列：名稱在前，空的格子不寫 `-`；打留的話或位址也找得到。/ The menu's row: the name first, an empty cell without its `-`; the note or the address finds it too.
        let now = crate::table::parse_iso("2026-12-08T03:00:00Z").unwrap();
        let rows = waiting_rows(std::slice::from_ref(&r), now);
        assert_eq!((rows[0].name.as_str(), rows[0].cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>()), ("carol", vec!["password", "", "from ops", "2 hours ago", "203.0.113.7"]));
        assert_eq!((&rows[0].also[..], &rows[0].words[..]), (&[String::new()][..], &["password", "", "from ops", "2 hours ago", "203.0.113.7"].map(String::from)[..]));
        // 整個 email 打出來就是那一位，不是信箱裡剛好含有它的另一位。/ An email typed in full is that person, not another whose address merely holds it.
        assert_eq!(waiting_rows(&[json!({ "username": "dave", "email": "dave@example.com" })], now)[0].also, ["dave@example.com"]);
        assert!(pending_spare().iter().all(|s| pending_headers().contains(s)));
    }

    #[test]
    fn roles_groups_and_admin_read_as_a_sentence() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(joins(false, &[], &[]), "");
        assert_eq!(joins(true, &s(&["ops"]), &s(&["sre", "lab"])), "as an administrator; role \"ops\"; groups \"sre\", \"lab\"");
        assert_eq!(joins(false, &s(&["ops", "dev"]), &[]), "roles \"ops\", \"dev\"");
    }

    #[test]
    fn refusals_are_one_clear_line() {
        let say = |status, body: Value| refusal(status, &body, "bob").unwrap();
        assert!(say(403, json!({"code": "cli_sign_in_required"})).contains("telepy login"));
        assert!(say(403, json!({"code": "second_factor_required"})).contains("telepy mfa totp add"));
        assert_eq!(say(400, json!({"code": "password_managed_elsewhere", "kind": "sso", "provider": "Okta"})), "bob's sign-in is managed by Okta, so Telepy doesn't set a password for it: reset it there.");
        assert!(say(409, json!({"code": "not_pending"})).starts_with("bob's sign-up isn't waiting any more"));
        assert!(say(400, json!({"code": "google_not_configured"})).contains("--temporary-password"));
        assert!(say(400, json!({"code": "self"})).contains("telepy password"));
        assert_eq!(say(400, json!({"code": "password_rule", "rule": "too_short"})), "Use at least 8 characters.");
        assert_eq!(say(400, json!({"roles": ["No role is called \"opz\"."]})), "--role: No role is called \"opz\".");
        assert_eq!(say(400, json!({"username": ["An account with this name already exists."]})), "The name: An account with this name already exists.");
        assert!(say(403, json!({"detail": "Permission denied."})).starts_with("Only administrators"));
        assert!(refusal(500, &json!({"error": "boom"}), "bob").is_none());
        assert!(refusal(400, &json!({"error": "something else"}), "bob").is_none());
    }
}
