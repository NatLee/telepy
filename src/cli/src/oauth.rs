//! `telepy login <url>`（沒有 `--token` 時）：OAuth 2.1 + PKCE，CLI 是動態註冊的公開 client，redirect 是 loopback
//! （`http://127.0.0.1:<隨機 port>/callback`，RFC 8252；Telepy 比對 loopback 時不看 port）。瀏覽器打開 Telepy 的同意頁，
//! 你在那裡選 scope 與通道，回來的 code 換成 access + refresh token。
//! `telepy login <url>` without `--token`: OAuth 2.1 with PKCE as a dynamically registered public client and a
//! loopback redirect (RFC 8252; Telepy ignores the port for loopback). The browser opens Telepy's consent page,
//! where you pick scopes and tunnels; the code comes back and is exchanged for access + refresh tokens.
//! 瀏覽器等到換完 token 才拿到回應：伺服器有完成頁就導過去，否則是 CLI 自己的一頁（`signed_in`）。
//! The browser gets its answer only after the exchange: the server's done page when it has one, else the CLI's own
//! page (`signed_in`).
//!
//! 用代碼登入（RFC 8628 device authorization grant，`--device`；SSH 連線裡、伺服器有開時自動選）：CLI 註冊成只能用代碼的
//! client，印出網址與一組代碼，人在任何裝置打開網址、輸入代碼、核可，CLI 輪詢 token 端點直到有結果。哪一種由純函式
//! `remote_session` + `choose` 決定。
//! Signing in with a code (RFC 8628 device authorization grant, `--device`; picked by itself in an SSH session when
//! the server offers it): the CLI registers as a code-only client, prints an address and a code, the person opens the
//! address on any device, types the code and approves, and the CLI polls the token endpoint until there is an answer.
//! Which way is used is decided by the pure `remote_session` + `choose`.

use crate::unreached::unreached;
use crate::time_math::TimeMath;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::api::{self, read};
use crate::creds::Secret;
use crate::signed_in::{self, Failure, Outcome};
use crate::{color, ui};

fn random(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// 回呼沒帶授權碼：OAuth 的錯誤碼（`access_denied`…，沒有就是 `invalid_request`）與說明。
/// A callback without a code: the OAuth error code (`access_denied`…, else `invalid_request`) and its description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackError {
    pub code: String,
    pub message: String,
}

/// 回呼請求的第一行 → (code, state) 或錯誤。純函式。/ Parse the callback request line. Pure.
pub fn parse_callback(request_line: &str) -> Result<(String, String), CallbackError> {
    let bad = |m: &str| CallbackError { code: "invalid_request".into(), message: m.into() };
    let target = request_line.split_whitespace().nth(1).ok_or_else(|| bad(ts!("bad request")))?;
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| bad(ts!("bad request")))?;
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    if let Some(e) = q.get("error") {
        return Err(CallbackError { code: e.clone(), message: q.get("error_description").cloned().unwrap_or_else(|| e.clone()) });
    }
    match (q.get("code"), q.get("state")) {
        (Some(c), Some(s)) => Ok((c.clone(), s.clone())),
        _ => Err(bad(ts!("the callback had no code"))),
    }
}

/// 回給瀏覽器：伺服器有完成頁 → 303 導過去；沒有 → CLI 自己的一頁。
/// Answer the browser: 303 to the server's done page when it has one, else the CLI's own page.
fn answer(stream: &mut std::net::TcpStream, done_page: Option<&str>, client_id: &str, accept_language: &str, outcome: Outcome) {
    let _ = match done_page.and_then(|p| signed_in::done_location(p, client_id, outcome)) {
        Some(location) => write!(stream, "HTTP/1.1 303 See Other\r\nlocation: {location}\r\ncache-control: no-store\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
        None => {
            let body = signed_in::fallback_page(signed_in::page_lang(accept_language), outcome);
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncache-control: no-store\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
        }
    };
    let _ = stream.flush();
}

/// `BROWSER` 指定的瀏覽器（純函式）：冒號分隔的清單取第一個，空白分開程式與參數；參數裡的 `%s` 換成網址，沒有 `%s`
/// 就把網址接在最後。沒設或是空的 = None。
/// The browser `BROWSER` names (pure): the first entry of its colon-separated list, split at blanks into the program
/// and its arguments; a `%s` among them becomes the URL, else the URL goes last. Unset or empty = None.
pub fn browser_command(browser: Option<&str>, url: &str) -> Option<(String, Vec<String>)> {
    let first = browser?.split(':').map(str::trim).find(|e| !e.is_empty())?;
    let mut words = first.split_whitespace();
    let program = words.next()?.to_string();
    let mut args: Vec<String> = words.map(|w| w.replace("%s", url)).collect();
    if !first.contains("%s") {
        args.push(url.to_string());
    }
    Some((program, args))
}

/// 用系統的預設瀏覽器打開網址（`telepy forward --open` 也用）。Windows 以外先照 `BROWSER`（VS Code Remote 把它設成
/// 送回你電腦的小程式；精簡的遠端主機可能根本沒有 xdg-open），不成再用系統的。
/// Open a URL in the default browser (also `telepy forward --open`). Outside Windows `BROWSER` comes first (VS Code
/// Remote sets it to a helper that sends the address home; a minimal remote host may have no xdg-open at all), then
/// the system's opener.
pub fn open_browser(url: &str) -> bool {
    let quiet = |c: &mut std::process::Command| c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok();
    if !cfg!(windows) {
        if let Some((program, args)) = browser_command(std::env::var("BROWSER").ok().as_deref(), url) {
            if quiet(std::process::Command::new(program).args(args)) {
                return true;
            }
        }
    }
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    quiet(cmd.arg(url))
}

/// 註冊時的名字：`telepy CLI (<host>)`，網頁靠它認出 CLI（`src/frontend/src/lib/cliClient.ts`）；主機名是 CLI 自己說的，沒人驗證。
/// The registered name: `telepy CLI (<host>)`, which the web uses to recognise the CLI
/// (`src/frontend/src/lib/cliClient.ts`); the host is the CLI's own word, checked by no one.
fn client_name() -> String {
    format!("telepy CLI ({})", hostname())
}

/// 用代碼登入時註冊的名字：主機名太長就縮短（[`client_name_for`]）。瀏覽器登入不縮：「同一台電腦」靠完整的名字認，
/// 兩個前 63 個字相同的長主機名縮短後會互相取代對方的登入。
/// The name registered for a code sign-in: a long host is shortened ([`client_name_for`]). The browser sign-in keeps
/// the full name: "the same computer" is told by it, and two long hosts sharing their first 63 characters would
/// replace each other's sign-in once shortened.
fn device_client_name() -> String {
    client_name_for(&hostname())
}

/// 名字裡的主機名最多幾個字：伺服器把 client 名稱截在 200 字，太長的主機名會切掉右括號，代碼登入的 client 名字
/// 認不出是 CLI 就被拒絕。
/// The most characters of the host in the name: the server cuts client names at 200 characters, and a host long
/// enough would lose the closing bracket; a code client whose name doesn't read as the CLI's is refused.
const HOST_MAX: usize = 64;

/// `telepy CLI (<host>)`，主機名超過 [`HOST_MAX`] 個字就留前 63 個加「…」（純函式）。
/// `telepy CLI (<host>)`, a host longer than [`HOST_MAX`] characters kept to its first 63 and "…" (pure).
pub fn client_name_for(host: &str) -> String {
    if host.chars().count() <= HOST_MAX {
        return format!("telepy CLI ({host})");
    }
    let kept: String = host.chars().take(HOST_MAX.saturating_sub(1)).collect();
    format!("telepy CLI ({kept}…)")
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

pub struct Login {
    pub secret: Secret,
    pub client_id: String,
}

/// 把 `optional` 裡伺服器沒公告（`scopes_supported`）的 scope 拿掉；伺服器沒公告清單時原樣不動。
/// Drops the `optional` scopes the server doesn't advertise (`scopes_supported`); unchanged when it advertises no list.
pub fn fit_scope(scope: &str, optional: &[&str], supported: Option<&[String]>) -> String {
    let Some(supported) = supported else { return scope.trim().to_string() };
    scope.split_whitespace().filter(|s| !optional.contains(s) || supported.iter().any(|x| x == s)).collect::<Vec<_>>().join(" ")
}

/// 伺服器的 OAuth 公告（RFC 8414）裡 CLI 用得到的部分。/ What the CLI uses of the server's OAuth metadata (RFC 8414).
pub struct Meta {
    authorize: String,
    token: String,
    register: String,
    /// 用代碼登入的端點；沒有 = 伺服器沒開（或是還不會的舊伺服器）。/ The device authorization endpoint; none = turned off (or an older server).
    device: Option<String>,
    /// 換完 token 後瀏覽器去哪（Telepy 的擴充欄位；舊伺服器沒有）。/ Where the browser goes afterwards (a Telepy extension).
    done_page: Option<String>,
    supported: Option<Vec<String>>,
}

impl Meta {
    /// 這台伺服器有沒有這個權限可以給；它沒說有哪些就當作有。/ Whether the server has this permission to give; taken as yes when it doesn't say which there are.
    pub fn knows(&self, scope: &str) -> bool {
        self.supported.as_ref().is_none_or(|all| all.iter().any(|s| s == scope))
    }
}

fn discover_with(http: &reqwest::blocking::Client, server: &str) -> Result<Meta> {
    let meta = read(http.get(format!("{server}/.well-known/oauth-authorization-server")).send().map_err(unreached(server))?)
        .context(ts!("this server has no OAuth sign-in (is it a Telepy server?)"))?;
    let text = |k: &str| meta.get(k).and_then(Value::as_str).map(str::to_string);
    let endpoint = |k: &str| text(k).ok_or_else(|| anyhow!(tr!("the server's OAuth metadata has no {k}")));
    Ok(Meta {
        authorize: endpoint("authorization_endpoint")?,
        token: endpoint("token_endpoint")?,
        register: endpoint("registration_endpoint")?,
        device: text("device_authorization_endpoint"),
        done_page: text("telepy_cli_done_page"),
        supported: meta.get("scopes_supported").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
    })
}

/// 這次登入怎麼核可：`--device` = `Some(true)`、`--no-device` = `Some(false)`、都沒給 = `None`（自己判斷）；`--no-browser`；
/// `before` = 印網址或代碼之前說什麼：`before(true)` = 用代碼登入，`before(false)` = 用瀏覽器（要用到才算）。
/// How this sign-in is approved: `--device` = `Some(true)`, `--no-device` = `Some(false)`, neither = `None` (decided
/// here); `--no-browser`; and `before` = what to say before the address or the code: `before(true)` = signing in with a
/// code, `before(false)` = in the browser (worked out only then).
#[derive(Clone, Copy, Default)]
pub struct Ask<'a> {
    pub device: Option<bool>,
    pub no_browser: bool,
    pub before: Option<&'a dyn Fn(bool) -> Vec<String>>,
}

/// 為什麼這台電腦打不開能核可的瀏覽器。/ Why this computer has no browser that could approve the sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remote {
    /// `SSH_CONNECTION` / `SSH_TTY`：人坐在另一台電腦前。/ Someone sitting at another computer.
    Ssh,
    /// Linux / BSD 上沒有 `DISPLAY` 也沒有 `WAYLAND_DISPLAY`：沒有桌面。/ No desktop on Linux / BSD.
    NoDesktop,
}

impl Remote {
    /// 自動改用代碼登入時說的那一行。/ The line said when the code sign-in is picked by itself.
    pub fn reason(self) -> &'static str {
        match self {
            Remote::Ssh => ts!("Signing in with a code, because this looks like an SSH session."),
            Remote::NoDesktop => ts!("Signing in with a code, because there is no desktop here to open a browser in."),
        }
    }
}

/// 有桌面才有瀏覽器的系統（macOS、Windows 一定有桌面）。/ Systems where a desktop, and so a browser, may be missing (macOS and Windows always have one).
const DESKTOP_MAY_BE_MISSING: bool = cfg!(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"));

/// 這個環境是不是遠端／沒有桌面（純函式；`set(name)` = 環境變數有值）。設了 `BROWSER` 就當作有瀏覽器：VS Code
/// Remote 之類的就是用它把網址送回你面前那台。
/// Whether this looks like a remote or desktop-less session (pure; `set(name)` = the variable has a value). `BROWSER`
/// set counts as a browser being there: VS Code Remote and its kin use it to send the address back to the computer
/// in front of you.
pub fn remote_session(set: impl Fn(&str) -> bool, desktop_may_be_missing: bool) -> Option<Remote> {
    if set("BROWSER") {
        return None;
    }
    if set("SSH_CONNECTION") || set("SSH_TTY") {
        return Some(Remote::Ssh);
    }
    if desktop_may_be_missing && !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        return Some(Remote::NoDesktop);
    }
    None
}

/// 伺服器沒開代碼登入（`--device` 時）。/ The server offers no code sign-in (with `--device`).
pub fn unoffered() -> &'static str {
    ts!("This server does not offer signing in with a code (an admin can turn it on in Site settings → Sign-in). Run telepy login on a computer with a browser, or use --with-token.")
}

/// 瀏覽器登入時網址下面多的一行。/ The extra line under the address of a browser sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// 自動會選代碼登入、但伺服器沒開。/ The code sign-in would have been picked but the server doesn't offer it.
    TurnOn,
    /// 遠端、伺服器有代碼登入，人卻說了 `--no-browser`。/ Remote, the server offers the code sign-in, and `--no-browser` was given.
    Device,
}

impl Hint {
    pub fn text(self) -> &'static str {
        match self {
            Hint::TurnOn => ts!("An admin can turn on signing in with a code (Site settings → Sign-in); then telepy login can be approved from any device."),
            Hint::Device => ts!("telepy login <url> --device lets you approve from any device instead."),
        }
    }
}

/// 用哪一種登入。/ Which sign-in to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// 用代碼；`because` = 自己選的，以及為什麼。/ With a code; `because` = picked by itself, and why.
    Device { because: Option<Remote> },
    /// 這台電腦上的瀏覽器（loopback）；`open` = 打開瀏覽器，`hint` = 網址下面多一行。
    /// The browser on this computer (loopback); `open` = start a browser, `hint` = one more line under the address.
    Loopback { open: bool, hint: Option<Hint> },
    /// `--device`，伺服器卻沒開。/ `--device`, and the server offers none.
    Unoffered,
}

/// 決定用哪一種登入（純函式）：旗標優先；都沒給時，遠端又有代碼登入就用它，遠端卻沒有就照舊、但不開瀏覽器並說管理員能打開。
/// `--no-browser` 是明說要 loopback（以前的意思不變）。
/// Decide the sign-in (pure): the flags first; with neither, a remote session uses the code when the server offers
/// it, and otherwise keeps the loopback without starting a browser and says an admin can turn the code on.
/// `--no-browser` asks for the loopback outright (its meaning is unchanged).
pub fn choose(device: Option<bool>, no_browser: bool, offered: bool, remote: Option<Remote>) -> Flow {
    let open = !no_browser && remote.is_none();
    match device {
        Some(true) if offered => Flow::Device { because: None },
        Some(true) => Flow::Unoffered,
        Some(false) => Flow::Loopback { open, hint: None },
        None => match remote {
            None => Flow::Loopback { open, hint: None },
            Some(_) if no_browser => Flow::Loopback { open, hint: offered.then_some(Hint::Device) },
            Some(r) if offered => Flow::Device { because: Some(r) },
            Some(_) => Flow::Loopback { open, hint: Some(Hint::TurnOn) },
        },
    }
}

pub fn login(server: &str, scope: &str, optional: &[&str], ask: Ask) -> Result<Login> {
    login_with(server, discover(server)?, scope, optional, ask)
}

/// 伺服器的登入設定：它有的話，這個網址就是一台 Telepy。問網址的地方先拿它來確認，再交給 [`login_with`]，不問兩次。
/// The server's sign-in settings: a server that has them is a Telepy. Whoever asks for the address checks it with
/// this first and hands it on to [`login_with`], so it is not asked for twice.
pub fn discover(server: &str) -> Result<Meta> {
    discover_with(&api::http_client()?, server)
}

/// 用已經拿到的登入設定登入。/ Sign in with the sign-in settings already at hand.
pub fn login_with(server: &str, meta: Meta, scope: &str, optional: &[&str], ask: Ask) -> Result<Login> {
    let http = api::http_client()?;
    let scope = fit_scope(scope, optional, meta.supported.as_deref());
    let remote = remote_session(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()), DESKTOP_MAY_BE_MISSING);
    match (choose(ask.device, ask.no_browser, meta.device.is_some(), remote), meta.device.as_deref()) {
        (Flow::Device { because }, Some(endpoint)) => {
            if let Some(r) = because {
                ui::tell(color::PLAIN, r.reason());
            }
            device(&http, server, &meta, endpoint, &scope, ask.before)
        }
        (Flow::Device { .. } | Flow::Unoffered, _) => bail!(unoffered()),
        (Flow::Loopback { open, hint }, _) => loopback(&http, server, &meta, &scope, (open, hint), ask.before),
    }
}

/// 瀏覽器登入：同意頁在這台電腦上打開，授權碼回到 loopback。/ The browser sign-in: the consent page opens on this computer, the code comes back to a loopback port.
fn loopback(http: &reqwest::blocking::Client, server: &str, meta: &Meta, scope: &str, (open, hint): (bool, Option<Hint>), before: Option<&dyn Fn(bool) -> Vec<String>>) -> Result<Login> {
    let Meta { authorize, token, register, done_page, .. } = meta;
    let listener = TcpListener::bind("127.0.0.1:0").context(ts!("open a local port for the sign-in callback"))?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let reg = read(
        http.post(register)
            .json(&json!({
                "client_name": client_name(),
                "redirect_uris": ["http://127.0.0.1/callback"],
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
            }))
            .send()
            .map_err(unreached(server))?,
    )
    .context(ts!("register the CLI with the server"))?;
    let client_id = reg.get("client_id").and_then(Value::as_str).ok_or_else(|| anyhow!(ts!("registration returned no client_id")))?.to_string();

    let verifier = random(48);
    let state = random(16);
    let mut url = url::Url::parse(authorize)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("code_challenge", &challenge(&verifier))
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("resource", &format!("{server}/mcp"));
    if !scope.trim().is_empty() {
        url.query_pairs_mut().append_pair("scope", scope.trim());
    }
    for line in before.map(|say| say(false)).unwrap_or_default() {
        ui::tell(color::PLAIN, &line);
    }
    // 不開瀏覽器（`--no-browser`、SSH 連線裡）就別說要開。/ When no browser is started (`--no-browser`, an SSH session), it doesn't say one is.
    let lead = if open { ts!("Opening Telepy in your browser to approve the CLI. If nothing opens, visit:") } else { ts!("Open this address on this computer to approve the CLI:") };
    eoutln!("{lead}\n\n  {}\n", crate::ui::linked_err(url.as_str()));
    if let Some(hint) = hint {
        ui::hint(hint.text());
    }
    // `TELEPY_NO_BROWSER`：測試裡不真的開（跟 `telepy forward --open` 一樣）。/ `TELEPY_NO_BROWSER`: tests start none (as with `telepy forward --open`).
    if open && std::env::var_os("TELEPY_NO_BROWSER").is_none() && !open_browser(url.as_str()) {
        eoutln!("{}", ts!("(Could not start a browser.)"));
    }

    // 等瀏覽器回呼（最多 10 分鐘，同意頁的授權碼也只活 10 分鐘）。/ Wait for the callback (10 minutes, like the code).
    listener.set_nonblocking(true)?;
    let deadline = Instant::now().plus(Duration::from_secs(600));
    let (mut stream, line, accept_language) = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(10)))?;
                let mut reader = BufReader::new(stream.try_clone()?);
                let mut line = String::new();
                reader.read_line(&mut line)?;
                // 標頭讀到空行為止（要 Accept-Language）。/ Headers up to the blank line (for Accept-Language).
                let mut headers = Vec::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() || headers.len() > 100 {
                        break;
                    }
                    headers.push(h);
                }
                if !line.contains("/callback") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                    continue;
                }
                break (stream, line, signed_in::accept_language(headers.iter().map(String::as_str)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    bail!(tr!("Timed out waiting for the browser.\n  Run `telepy login {server}` again and approve the sign-in within 10 minutes."));
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => return Err(e.into()),
        }
    };
    // 瀏覽器等著：先確認、換到 token，再告訴它結果（頁面說的才是真的）。
    // The browser waits while we check and exchange, so the page it gets tells the truth.
    let done = done_page.as_deref();
    let fail = |stream: &mut std::net::TcpStream, outcome: Outcome| answer(stream, done, &client_id, &accept_language, outcome);
    let (code, got_state) = match parse_callback(&line) {
        Ok(v) => v,
        Err(e) => {
            fail(&mut stream, if e.code == "access_denied" { Outcome::Denied } else { Outcome::Failed(Failure::Error) });
            bail!(tr!("The sign-in was not approved: {}", e.message));
        }
    };
    if got_state != state {
        fail(&mut stream, Outcome::Failed(Failure::State));
        bail!(ts!("The callback did not match this sign-in (state mismatch). Try again."));
    }
    let secret = http
        .post(token)
        .form(&[("grant_type", "authorization_code"), ("code", code.as_str()), ("client_id", client_id.as_str()), ("code_verifier", verifier.as_str()), ("redirect_uri", redirect.as_str())])
        .send()
        .map_err(unreached(server))
        .and_then(read)
        .context(ts!("exchange the code for a token"))
        .and_then(|v| api::secret_from_token_response(&v));
    let secret = match secret {
        Ok(s) => s,
        Err(e) => {
            fail(&mut stream, Outcome::Failed(Failure::Exchange));
            return Err(e);
        }
    };
    answer(&mut stream, done, &client_id, &accept_language, Outcome::Ok);
    Ok(Login { secret, client_id })
}

// ---------------------------------------------------------------- 用代碼登入 / signing in with a code (RFC 8628)

/// RFC 8628 的 grant type。/ The RFC 8628 grant type.
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// 裝置授權的回應（RFC 8628 §3.2）。/ The device authorization response (RFC 8628 §3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceGrant {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    /// 代碼能用多久。/ How long the code lasts.
    pub expires_in: Duration,
    /// 兩次輪詢至少隔多久。/ The least time between two polls.
    pub interval: Duration,
}

/// 讀裝置授權的回應（純函式）：`interval` 沒給是 5 秒（RFC 8628 §3.2），至少 1 秒，離譜的（超過一小時）當一小時；
/// `expires_in` 最多一小時。
/// Read the device authorization response (pure): `interval` defaults to 5 s (RFC 8628 §3.2), at least 1 s, and an
/// absurd one (over an hour) counts as an hour; `expires_in` is at most an hour.
pub fn device_grant(v: &Value) -> Result<DeviceGrant> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string).ok_or_else(|| anyhow!(tr!("the server's answer had no {k}")));
    let secs = |k: &str| v.get(k).and_then(Value::as_u64);
    Ok(DeviceGrant {
        device_code: text("device_code")?,
        user_code: text("user_code")?,
        verification_uri: text("verification_uri")?,
        expires_in: Duration::from_secs(secs("expires_in").ok_or_else(|| anyhow!(ts!("the server's answer had no expires_in")))?.min(3600)),
        interval: Duration::from_secs(secs("interval").unwrap_or(5).clamp(1, 3600)),
    })
}

/// 一次輪詢 token 端點的結果（RFC 8628 §3.5）。/ What one poll of the token endpoint said (RFC 8628 §3.5).
#[derive(Debug)]
pub enum Poll {
    Token(Value),
    /// 還沒決定。/ Not decided yet.
    Pending,
    /// 問得太勤：之後每次多等 5 秒。/ Polled too often: 5 s more between polls from now on.
    SlowDown,
    /// 連不上或伺服器暫時出錯：等久一點再問。/ Unreachable or a passing server error: ask again after a longer wait.
    Retry(String),
    /// 結束：給人看的一句與 HTTP 狀態（決定結束碼）。/ Over: a sentence for the person and the HTTP status (which sets the exit code).
    Stop(api::Explained),
}

/// token 端點的錯誤回應 → 下一步（純函式）。帶著 OAuth 錯誤碼的回應照錯誤碼走，不管狀態碼：只有
/// `authorization_pending`、`slow_down`、`temporarily_unavailable` 會繼續等。沒有錯誤碼的 5xx / 429（中間的 proxy）
/// 再試；其他沒有錯誤碼的就停，狀態碼留著（401 / 403 的結束碼是 3 / 4）。
/// An error answer of the token endpoint → what comes next (pure). An answer carrying an OAuth error code goes by
/// the code, whatever the status: only `authorization_pending`, `slow_down` and `temporarily_unavailable` keep
/// waiting. A 5xx / 429 without one (a proxy in between) is tried again; anything else without one stops, keeping its
/// status (401 / 403 exit with 3 / 4).
pub fn poll_error(status: u16, body: &Value) -> Poll {
    let code = body.get("error").and_then(Value::as_str).unwrap_or("");
    let said = body.get("error_description").and_then(Value::as_str).filter(|d| !d.is_empty());
    let stop = |message: String| Poll::Stop(api::Explained { status, message });
    match code {
        "authorization_pending" => Poll::Pending,
        "slow_down" => Poll::SlowDown,
        "temporarily_unavailable" => Poll::Retry(said.unwrap_or(code).to_string()),
        "access_denied" => stop(ts!("The sign-in was denied on the approval page. Nothing was signed in.").into()),
        "expired_token" => stop(ts!("The code is no longer valid: it expired, was already used, or Telepy restarted. Run telepy login again for a new code.").into()),
        "invalid_grant" => stop(match said {
            Some(d) => tr!("Telepy refused the code: {d}. Run telepy login again."),
            None => ts!("Telepy says this code belongs to another sign-in. Run telepy login again.").into(),
        }),
        "unauthorized_client" => stop(ts!("Signing in with a code was turned off on this server. Run telepy login on a computer with a browser, or use --with-token.").into()),
        // 5xx / 429 帶的不是 OAuth 的錯誤碼（代理的「Bad Gateway」、伺服器內部錯誤的文字）：暫時的，再問。
        // A 5xx / 429 without an OAuth error code (a proxy's "Bad Gateway", a server error's text): passing; ask again.
        c if (status >= 500 || status == 429) && !OAUTH_STOPS.contains(&c) => Poll::Retry(format!("HTTP {status}")),
        "" => stop(tr!("The sign-in failed (HTTP {status}).")),
        _ => stop(tr!("The sign-in failed: {} (HTTP {status}).", said.unwrap_or(code))),
    }
}

/// RFC 6749 / 8628 的錯誤碼裡，伺服器明說「別再問了」的那些（不論 HTTP 狀態）。/ The OAuth error codes that mean
/// "stop asking", whatever the HTTP status.
const OAUTH_STOPS: &[&str] = &["access_denied", "expired_token", "invalid_grant", "invalid_client", "unauthorized_client", "invalid_request", "unsupported_grant_type", "invalid_scope", "invalid_target"];

/// 連不上時最多等多久再問（伺服器要的間隔更長時照它的）。/ The longest wait after an unreachable server (unless the server's interval is longer).
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// 等核可（I/O 由呼叫端給：`ask` 問一次、`sleep` 等、`elapsed` 從拿到代碼起過了多久）。每次都等滿目前的間隔
/// （RFC 8628 §3.5）：先等 `interval` 才問第一次；`slow_down` 之後每次多等 5 秒；連不上就每次加倍等（最多一分鐘，
/// 但不短於間隔），回應一來就回到間隔。下一次會落在代碼到期之後，就不問了，直接說到期。
/// Wait for the approval (the I/O is passed in: `ask` polls once, `sleep` waits, `elapsed` = time since the code was
/// issued). Every wait is the full current interval (RFC 8628 §3.5): the first poll comes after `interval`;
/// `slow_down` adds 5 s for good; an unreachable server doubles the wait each time (up to a minute, never below the
/// interval) and an answer goes back to the interval. When the next poll would land after the code expires, it
/// doesn't poll and says the code expired.
pub fn wait_for_approval(grant_interval: Duration, life: Duration, mut ask: impl FnMut() -> Poll, mut sleep: impl FnMut(Duration), elapsed: impl Fn() -> Duration) -> Result<Value> {
    let mut interval = grant_interval;
    let mut backoff: Option<Duration> = None;
    let mut unreachable: Option<String> = None;
    loop {
        let wait = backoff.unwrap_or(interval);
        // 到期那一刻伺服器已經不認得它：落在那一刻或之後的輪詢都不送；睡過頭也再看一次。
        // At the expiry the server no longer knows the code: no poll at or after it, checked again after a late wake.
        let expired = |unreachable: &Option<String>| match unreachable {
            Some(why) => anyhow!(tr!("Could not reach Telepy while waiting for the approval ({why}), and the code has expired. Run telepy login again.")),
            None => anyhow!(ts!("No approval came before the code expired. Run telepy login again for a new code.")),
        };
        if elapsed().saturating_add(wait) >= life {
            return Err(expired(&unreachable));
        }
        sleep(wait);
        if elapsed() >= life {
            return Err(expired(&unreachable));
        }
        match ask() {
            Poll::Token(v) => return Ok(v),
            Poll::Pending => (backoff, unreachable) = (None, None),
            Poll::SlowDown => {
                interval = interval.saturating_add(Duration::from_secs(5));
                (backoff, unreachable) = (None, None);
            }
            Poll::Retry(why) => {
                backoff = Some(backoff.unwrap_or(interval).saturating_mul(2).min(MAX_BACKOFF).max(interval));
                unreachable = Some(why);
            }
            Poll::Stop(why) => return Err(why.into()),
        }
    }
}

/// 裝置授權端點的拒絕 → 給人看的話和結束碼的依據（純函式）；`None` = 照伺服器的錯誤原樣說。`slow_down` 優先用伺服器的
/// 說明（它分得出是這個位址還是整個站的上限）。伺服器指名哪個權限不給代碼登入的（`scope`），是這次登入沒有那個權限，說別的路；
/// 哪些不給由伺服器決定，這裡不記。
/// A refusal of the device authorization endpoint → what the person is told, and what the exit code goes by (pure);
/// `None` = the server's error as is. `slow_down` prefers the server's description (it tells a per-address limit from a
/// site-wide one). When the server names the permission it won't give with a code (`scope`), this sign-in lacks that
/// permission, and the other ways are said; which ones those are is the server's to decide and isn't kept here.
pub fn device_refusal(server: &str, status: u16, body: &Value) -> Option<api::Explained> {
    let said = body.get("error_description").and_then(Value::as_str).filter(|d| !d.is_empty());
    let mut status = status;
    let message = match body.get("error").and_then(Value::as_str)? {
        "invalid_scope" => {
            let scope = body.get("scope").and_then(Value::as_str).filter(|named| !named.is_empty())?;
            status = 403;
            tr!("Signing in with a code can't bring {scope}.\nRun this on a computer with a browser, or make a token with the permissions you need on the API page and sign in here with it: telepy login {server} --with-token -")
        }
        "unauthorized_client" => unoffered().to_string(),
        "slow_down" => match said {
            // 伺服器的說明已經說了要等多久。/ The server's text already says how long to wait.
            Some(d) => d.to_string(),
            None => ts!("Too many sign-ins with a code just now. Wait a minute and try again.").into(),
        },
        _ => return None,
    };
    Some(api::Explained { status, message })
}

/// 用代碼登入：註冊成只用代碼的 client、要一組代碼、印出來、等人核可。
/// Sign in with a code: register as a code-only client, ask for a code, print it, wait for the approval.
fn device(http: &reqwest::blocking::Client, server: &str, meta: &Meta, endpoint: &str, scope: &str, before: Option<&dyn Fn(bool) -> Vec<String>>) -> Result<Login> {
    let reg = read(
        http.post(&meta.register)
            .json(&json!({
                "client_name": device_client_name(),
                "grant_types": [DEVICE_GRANT, "refresh_token"],
                "token_endpoint_auth_method": "none",
                "response_types": [],
            }))
            .send()
            .map_err(unreached(server))?,
    )
    .context(ts!("register the CLI with the server"))?;
    let client_id = reg.get("client_id").and_then(Value::as_str).ok_or_else(|| anyhow!(ts!("registration returned no client_id")))?.to_string();

    let resource = format!("{server}/mcp");
    let mut form = vec![("client_id", client_id.as_str()), ("resource", resource.as_str())];
    if !scope.trim().is_empty() {
        form.push(("scope", scope.trim()));
    }
    let answer = read(http.post(endpoint).form(&form).send().map_err(unreached(server))?).map_err(|e| {
        match e.downcast_ref::<api::HttpError>().and_then(|h| device_refusal(server, h.status, &h.body)) {
            Some(said) => said.into(),
            None => e.context(ts!("ask the server for a sign-in code")),
        }
    })?;
    let grant = device_grant(&answer)?;
    let issued = Instant::now();
    // 真的有代碼了才說要勾什麼：伺服器可能不肯用代碼給。/ What to tick is said once there is a code: the server may refuse to give this with one.
    for line in before.map(|say| say(true)).unwrap_or_default() {
        ui::tell(color::PLAIN, &line);
    }
    eoutln!(
        "{}",
        tr!("To approve the CLI, open this address on any device and enter the code:\n\n  {}\n\n  Code: {}\n\nWaiting for approval… (Ctrl+C to stop)", crate::ui::linked_err(&grant.verification_uri), grant.user_code)
    );

    // 連不上時說一次（不是每次都說）。/ Say it once when Telepy can't be reached (not on every try).
    let mut said_unreachable = false;
    let ask = || {
        // 一次輪詢最多等到代碼到期（再多也只等 30 秒）。/ One poll waits at most until the code expires (and never over 30 s).
        let timeout = grant.expires_in.saturating_sub(issued.elapsed()).min(Duration::from_secs(30)).max(Duration::from_millis(100));
        let poll = match http.post(&meta.token).timeout(timeout).form(&[("grant_type", DEVICE_GRANT), ("device_code", grant.device_code.as_str()), ("client_id", client_id.as_str())]).send() {
            Err(e) => Poll::Retry(crate::unreached::Unreached::new(server, &e).reason()),
            Ok(res) => match read(res) {
                Ok(v) => Poll::Token(v),
                Err(e) => match e.downcast_ref::<api::HttpError>() {
                    Some(h) => poll_error(h.status, &h.body),
                    None => Poll::Retry(e.to_string()),
                },
            },
        };
        match &poll {
            Poll::Retry(why) if !said_unreachable => {
                said_unreachable = true;
                ui::hint(&tr!("Could not reach Telepy ({why}); still waiting and trying again."));
            }
            Poll::Retry(_) => {}
            _ => said_unreachable = false,
        }
        poll
    };
    let answer = wait_for_approval(grant.interval, grant.expires_in, ask, std::thread::sleep, || issued.elapsed())?;
    let secret = api::secret_from_token_response(&answer)?;
    Ok(Login { secret, client_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scopes_fit_what_the_server_knows() {
        let new: Vec<String> = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use"].iter().map(|s| s.to_string()).collect();
        let old: Vec<String> = new[..5].to_vec();
        let d = "tunnels:read ssh:exec ssh:files proxy:use";
        assert_eq!(fit_scope(d, &["proxy:use"], Some(&new)), d);
        assert_eq!(fit_scope(d, &["proxy:use"], Some(&old)), "tunnels:read ssh:exec ssh:files", "an older server never sees a scope it would refuse");
        assert_eq!(fit_scope(d, &["proxy:use"], None), d, "no list advertised: unchanged");
        // 自己指定的 scope 不動（伺服器不認得就讓它說）。/ An explicit list is left alone.
        assert_eq!(fit_scope("tunnels:read proxy:use", &[], Some(&old)), "tunnels:read proxy:use");
    }

    #[test]
    fn a_remote_session_is_recognised() {
        // (設了的變數, 可能沒有桌面的系統, 結果, 哪一列) / (variables set, desktop may be missing, result, which row)
        let cases: &[(&[&str], bool, Option<Remote>, &str)] = &[
            (&["SSH_CONNECTION"], false, Some(Remote::Ssh), "ssh into a Mac"),
            (&["SSH_TTY"], true, Some(Remote::Ssh), "ssh -t into Linux"),
            (&["SSH_CONNECTION", "DISPLAY"], true, Some(Remote::Ssh), "ssh -X still means someone elsewhere"),
            (&["SSH_CONNECTION", "BROWSER"], true, None, "VS Code Remote sends the address home through BROWSER"),
            (&["BROWSER"], true, None, "a browser named by hand"),
            (&[], true, Some(Remote::NoDesktop), "a Linux box without a desktop"),
            (&["DISPLAY"], true, None, "Linux with X"),
            (&["WAYLAND_DISPLAY"], true, None, "Linux with Wayland"),
            (&[], false, None, "a Mac or a Windows PC at its own screen"),
        ];
        for (set, may_miss, want, what) in cases {
            assert_eq!(remote_session(|k| set.contains(&k), *may_miss), *want, "{what}");
        }
    }

    #[test]
    fn the_sign_in_is_chosen_by_flags_then_by_the_session() {
        let ssh = Some(Remote::Ssh);
        let code = |because| Flow::Device { because };
        let browser = |open, hint| Flow::Loopback { open, hint };
        // (--device / --no-device, --no-browser, the server offers it, remote, result, which row)
        type Case = (Option<bool>, bool, bool, Option<Remote>, Flow, &'static str);
        let cases: &[Case] = &[
            (Some(true), false, true, None, code(None), "--device at a desktop"),
            (Some(true), true, true, ssh, code(None), "--device wins over --no-browser"),
            (Some(true), false, false, ssh, Flow::Unoffered, "--device on a server without it"),
            (Some(false), false, true, None, browser(true, None), "--no-device at a desktop"),
            (Some(false), false, true, ssh, browser(false, None), "--no-device over SSH: no browser to start there"),
            (None, false, true, None, browser(true, None), "a desktop: the browser as before"),
            (None, true, true, None, browser(false, None), "--no-browser at a desktop: as before"),
            (None, false, true, ssh, code(ssh), "SSH and the server offers it: a code, saying why"),
            (None, false, true, Some(Remote::NoDesktop), code(Some(Remote::NoDesktop)), "no desktop: a code"),
            (None, false, false, ssh, browser(false, Some(Hint::TurnOn)), "SSH, not offered: this computer, and who can turn it on"),
            (None, true, true, ssh, browser(false, Some(Hint::Device)), "--no-browser over SSH keeps its meaning, with a pointer"),
            (None, true, false, ssh, browser(false, None), "--no-browser over SSH, nothing to point at"),
        ];
        for (device, no_browser, offered, remote, want, what) in cases {
            assert_eq!(choose(*device, *no_browser, *offered, *remote), *want, "{what}");
        }
    }

    #[test]
    fn device_grants_are_read_with_rfc_defaults() {
        let full = json!({"device_code": "tpdc_x", "user_code": "BCDF-GHJK", "verification_uri": "https://t/oauth/device", "expires_in": 600, "interval": 5});
        let g = device_grant(&full).unwrap();
        assert_eq!((g.device_code.as_str(), g.user_code.as_str(), g.verification_uri.as_str()), ("tpdc_x", "BCDF-GHJK", "https://t/oauth/device"));
        // (改的欄位, 值, 間隔, 期限) / (field changed, value, interval, lifetime); None = an error
        type Case = (&'static str, Value, Option<(u64, u64)>);
        let cases: &[Case] = &[
            ("interval", Value::Null, Some((5, 600))),
            ("interval", json!(0), Some((1, 600))),
            ("interval", json!(600), Some((600, 600))),
            ("interval", json!(86_400), Some((3600, 600))),
            ("expires_in", json!(86_400), Some((5, 3600))),
            ("expires_in", Value::Null, None),
            ("user_code", json!(""), None),
            ("device_code", Value::Null, None),
        ];
        for (field, value, want) in cases {
            let mut v = full.clone();
            if let Some(o) = v.as_object_mut() {
                if value.is_null() {
                    o.remove(*field);
                } else {
                    o.insert(field.to_string(), value.clone());
                }
            }
            let got = device_grant(&v).ok().map(|g| (g.interval.as_secs(), g.expires_in.as_secs()));
            assert_eq!(got, *want, "{field} = {value}");
        }
    }

    #[test]
    fn token_endpoint_errors_say_what_comes_next() {
        let e = |code: &str| json!({"error": code, "error_description": "said by the server"});
        let stop = |p: &Poll, part: &str| matches!(p, Poll::Stop(m) if m.message.contains(part));
        // (狀態, 內容, 檢查, 哪一列) / (status, body, check, which row)
        type Case<'a> = (u16, Value, &'a dyn Fn(&Poll) -> bool, &'static str);
        let cases: &[Case] = &[
            (400, e("authorization_pending"), &|p| matches!(p, Poll::Pending), "not decided yet"),
            (400, e("slow_down"), &|p| matches!(p, Poll::SlowDown), "too fast"),
            (503, e("temporarily_unavailable"), &|p| matches!(p, Poll::Retry(_)), "the server can't read its settings"),
            (400, e("access_denied"), &|p| stop(p, "denied"), "denied"),
            (400, e("expired_token"), &|p| stop(p, "expired, was already used, or Telepy restarted"), "expired, used or forgotten"),
            (400, e("invalid_grant"), &|p| stop(p, "said by the server"), "another client's code: the server's words"),
            (400, json!({"error": "invalid_grant"}), &|p| stop(p, "another sign-in"), "another client's code, unexplained"),
            (429, e("invalid_client"), &|p| stop(p, "said by the server"), "an OAuth error stops even on a 429"),
            (401, e("invalid_client"), &|p| matches!(p, Poll::Stop(m) if m.status == 401), "the status is kept for the exit code"),
            (400, e("unauthorized_client"), &|p| stop(p, "turned off"), "turned off meanwhile"),
            (502, json!(null), &|p| matches!(p, Poll::Retry(_)), "a proxy between deploys"),
            (429, json!({"detail": "busy"}), &|p| matches!(p, Poll::Retry(_)), "throttled without slow_down"),
            (502, json!({"error": "Bad Gateway"}), &|p| matches!(p, Poll::Retry(_)), "a proxy's free text is not an OAuth code"),
            (500, json!({"error": "database is locked"}), &|p| matches!(p, Poll::Retry(_)), "a server error's text: ask again"),
            (400, e("invalid_request"), &|p| stop(p, "said by the server"), "anything else: the server's words"),
            (404, json!(null), &|p| stop(p, "HTTP 404"), "no OAuth error at all"),
        ];
        for (status, body, check, what) in cases {
            let got = poll_error(*status, body);
            assert!(check(&got), "{what}: {got:?}");
        }
    }

    /// 要代碼時被拒絕：各說各的，權限不能用代碼拿的另外說還有哪兩條路（結束碼照「沒有權限」）。
    /// Refused when asking for a code: each in its own words; for a permission a code can't bring, the two other ways are said (it exits like any missing permission).
    #[test]
    fn a_refused_code_says_what_to_do() {
        let server = "https://telepy.example.com";
        let said = |body: Value| device_refusal(server, 400, &body).map(|x| (x.status, x.message));
        let e = |code: &str| json!({"error": code, "error_description": "said by the server"});
        assert_eq!(said(e("unauthorized_client")), Some((400, unoffered().to_string())));
        assert!(said(e("slow_down")).is_some_and(|(_, m)| m.starts_with("said by the server") && !m.contains("Wait a minute")), "the server tells which limit and how long");
        assert!(said(json!({"error": "slow_down"})).is_some_and(|(_, m)| m.contains("Wait a minute")));
        assert_eq!(said(e("invalid_scope")), None, "the server's own words");
        assert_eq!(
            said(json!({"error": "invalid_scope", "scope": "tunnels:share", "error_description": "said by the server"})),
            Some((403, "Signing in with a code can't bring tunnels:share.\nRun this on a computer with a browser, or make a token with the permissions you need on the API page and sign in here with it: telepy login https://telepy.example.com --with-token -".to_string())),
        );
    }

    #[test]
    fn browser_names_the_program_to_run() {
        let url = "https://t/x";
        type Case = (Option<&'static str>, Option<(&'static str, &'static [&'static str])>, &'static str);
        let cases: &[Case] = &[
            (None, None, "unset"),
            (Some(""), None, "empty"),
            (Some(" : "), None, "only separators"),
            (Some("/home/me/.vscode-server/bin/x/helpers/browser.sh"), Some(("/home/me/.vscode-server/bin/x/helpers/browser.sh", &["https://t/x"])), "VS Code Remote's helper"),
            (Some("firefox -new-tab %s:chromium"), Some(("firefox", &["-new-tab", "https://t/x"])), "the first of a list, %s replaced"),
            (Some(":w3m"), Some(("w3m", &["https://t/x"])), "an empty entry is skipped"),
        ];
        for (browser, want, what) in cases {
            let got = browser_command(*browser, url);
            let want = want.map(|(p, a)| (p.to_string(), a.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
            assert_eq!(got, want, "{what}");
        }
    }

    #[test]
    fn the_registered_name_always_parses() {
        let long = "h".repeat(300);
        let wide = "東".repeat(65);
        let cut = format!("telepy CLI ({}…)", "h".repeat(63));
        let wide_cut = format!("telepy CLI ({}…)", "東".repeat(63));
        let exact = "h".repeat(64);
        let whole = format!("telepy CLI ({exact})");
        // (主機名, 名字, 哪一列) / (host, name, which row)
        let cases: &[(&str, &str, &str)] = &[
            ("build-box", "telepy CLI (build-box)", "an ordinary host"),
            (&exact, &whole, "64 characters: kept whole"),
            (&long, &cut, "longer: 63 and an ellipsis"),
            (&wide, &wide_cut, "counted in characters, not bytes"),
        ];
        for (host, want, what) in cases {
            let got = client_name_for(host);
            assert_eq!(got, *want, "{what}");
            assert!(got.ends_with(')') && got.chars().count() <= 200, "{what}: still a CLI name");
        }
    }

    #[test]
    fn waiting_for_the_approval_follows_rfc_8628() {
        use std::cell::{Cell, RefCell};
        let token = || Poll::Token(json!({"access_token": "a"}));
        let retry = || Poll::Retry("connection refused".into());
        // (代碼活幾秒, 輪詢的答案, 每次等幾秒, 結果：Ok = 拿到 token / Err 的字, 哪一列)
        // (the code's life in seconds, the answers, the waits in seconds, Ok = a token / Err text, which row)
        type Case = (u64, Vec<Poll>, Vec<u64>, Result<(), &'static str>, &'static str);
        let cases: Vec<Case> = vec![
            (600, vec![Poll::Pending, token()], vec![5, 5], Ok(()), "the first poll only after the interval"),
            (600, vec![Poll::SlowDown, Poll::Pending, token()], vec![5, 10, 10], Ok(()), "slow_down adds 5 s for good"),
            (600, (0..12).map(|_| Poll::SlowDown).chain([token()]).collect(), (1..=13).map(|n| n * 5).collect(), Ok(()), "slow_down is never capped at a minute"),
            (600, vec![retry(), retry(), retry(), Poll::Pending, token()], vec![5, 10, 20, 40, 5], Ok(()), "unreachable: doubling, then back to the interval"),
            (376, (0..9).map(|_| retry()).collect(), vec![5, 10, 20, 40, 60, 60, 60, 60, 60], Err("Could not reach Telepy"), "the backoff stops at a minute"),
            (375, (0..9).map(|_| retry()).collect(), vec![5, 10, 20, 40, 60, 60, 60, 60], Err("Could not reach Telepy"), "no poll at the very moment of expiry"),
            (600, vec![Poll::Pending, Poll::Stop(api::Explained { status: 400, message: "The sign-in was denied".into() })], vec![5, 5], Err("denied"), "denied: stop at once"),
            (12, (0..3).map(|_| Poll::Pending).collect(), vec![5, 5], Err("No approval came before the code expired"), "no poll that would land after the expiry"),
        ];
        for (life, answers, waits, want, what) in cases {
            // 一次輪詢的時間算進下一次：假時鐘只在等的時候走。/ The fake clock moves only while waiting.
            let clock = Cell::new(Duration::ZERO);
            let slept = RefCell::new(Vec::new());
            let mut answers = answers.into_iter();
            let got = wait_for_approval(
                Duration::from_secs(5),
                Duration::from_secs(life),
                || answers.next().unwrap_or(Poll::Pending),
                |d| {
                    slept.borrow_mut().push(d.as_secs());
                    clock.set(clock.get() + d);
                },
                || clock.get(),
            );
            assert_eq!(*slept.borrow(), waits, "{what}");
            match (got, want) {
                (Ok(v), Ok(())) => assert_eq!(v["access_token"], "a", "{what}"),
                (Err(e), Err(part)) => assert!(e.to_string().contains(part), "{what}: {e}"),
                (got, want) => panic!("{what}: got {got:?}, want {want:?}"),
            }
        }
    }

    #[test]
    fn callbacks_and_pkce() {
        assert_eq!(parse_callback("GET /callback?code=abc&state=xyz&iss=https%3A%2F%2Ft HTTP/1.1"), Ok(("abc".into(), "xyz".into())));
        let denied = parse_callback("GET /callback?error=access_denied HTTP/1.1").unwrap_err();
        assert_eq!((denied.code.as_str(), denied.message.as_str()), ("access_denied", "access_denied"));
        let described = parse_callback("GET /callback?error=invalid_scope&error_description=no+such+scope HTTP/1.1").unwrap_err();
        assert_eq!((described.code.as_str(), described.message.as_str()), ("invalid_scope", "no such scope"));
        assert!(parse_callback("GET /callback HTTP/1.1").is_err());
        // RFC 7636 附錄 B 的範例。/ The RFC 7636 appendix B example.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
