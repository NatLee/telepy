//! 對 Telepy 的 HTTP 呼叫：帶 Bearer（API token 或 OAuth access token；OAuth 快到期時先用 refresh token 換新的並存回去），
//! 錯誤轉成看得懂的訊息（後端的 `{error}` / `{detail}` / `code`）。
//! HTTP calls to Telepy with the bearer (an API token, or an OAuth access token renewed with the refresh token
//! shortly before it expires and saved back); errors become readable messages from the backend's body.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::Method;
use serde_json::Value;

use crate::creds::{self, Kind, Secret};
use crate::json::JsonAt;
use crate::time_math::TimeMath;
use crate::unreached::unreached;
use telepy_carrier::Locked;

/// `telepy-cli/<version>`（版本見 `crate::VERSION`）。/ `telepy-cli/<version>` (see `crate::VERSION`).
pub fn user_agent() -> String {
    format!("telepy-cli/{}", crate::VERSION)
}

enum Auth {
    Token(String),
    Oauth(Held),
}

/// 瀏覽器登入的那一份，在這個程式手上的影本：存著的那一份才算數，別的 telepy 也在用、也會換（[`Api::renew`]）。
/// The browser sign-in as this program holds it, a copy: the one that is stored is what counts, which other telepys use and renew as well ([`Api::renew`]).
struct Held {
    secret: Secret,
    /// 每次 `telepy login` 都是新的，所以認得出是同一個登入換了新的，還是重新登入過。/ A new one with every `telepy login`, so it tells the same sign-in renewed from another one.
    client_id: String,
    /// 上次看到存著的是哪一把（存取權杖）。/ Which one was stored when last looked at (its access token).
    seen: String,
}

impl Held {
    /// 剩不到一分鐘。/ Under a minute left.
    fn due(&self) -> bool {
        self.secret.expires_at.is_some_and(|e| e.saturating_sub(60) <= now())
    }
}

impl Api {
    /// 這次是用 API token（`--token` / `TELEPY_TOKEN` / `login --with-token`）而不是瀏覽器登入。
    /// Whether this run uses an API token rather than the browser sign-in.
    pub fn uses_token(&self) -> bool {
        matches!(*self.auth.lock().unwrap_or_else(|e| e.into_inner()), Auth::Token(_))
    }
}

pub struct Api {
    pub server: String,
    http: Client,
    auth: Mutex<Auth>,
    /// 從環境變數來的就不寫回（CI）。/ From the environment: never written back (CI).
    persist: bool,
    early: Mutex<Vec<Early>>,
}

/// 先問起來、還沒用到的一件事（[`Api::ask_early`]）。/ Something asked early and not used yet ([`Api::ask_early`]).
struct Early {
    method: Method,
    path: String,
    since: Instant,
    /// 送出去的內容，與得到的。/ The body that was sent, and what came of it.
    asking: std::thread::JoinHandle<(Option<Value>, reqwest::Result<Response>)>,
}

/// 先問了這麼久才要用（人在選單前想了一會兒）的就不用了，重新問。比每一件事自己的時限都短（最短的是金鑰檢查的 15 秒）：讀回答的時候時限還在走。
/// One asked this long before it is needed (somebody thought for a while at a menu) is not used but asked again. Shorter
/// than any question's own time limit (the key check's 15 s is the shortest), which still runs while the answer is read.
const EARLY: Duration = Duration::from_secs(10);

/// 已經換成一句人話的 HTTP 錯誤（`telepy admin users` 的拒絕）：訊息是 CLI 自己寫的，狀態碼留著，結束碼才跟文件說的
/// 一樣（401 → 3、403 → 4）。以前換成一般錯誤之後狀態碼就不見了，403 變成結束碼 1。
/// An HTTP error already put in plain words (the refusals of `telepy admin users`): the message is the CLI's own and
/// the status is kept, so the exit code stays what the docs say (401 → 3, 403 → 4). Turned into a plain error, the
/// status was lost and a 403 exited 1.
#[derive(Debug)]
pub struct Explained {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for Explained {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Explained {}

/// 續期被伺服器拒絕：這個登入沒了（被撤銷或過期），再問幾次都一樣。跟一時連不上不同，等待中的指令靠它知道該停。
/// The server refused to renew the sign-in: it is gone (revoked or expired) and asking again won't help. Unlike a
/// network blip, a command that is waiting uses this to know it should stop.
#[derive(Debug)]
pub struct SignInGone(pub String);

impl std::fmt::Display for SignInGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SignInGone {}

/// 這台電腦上沒有能用的登入（[`Api::open`]）：從來沒登入過，或存著的那一份讀不到了。訊息就是一直以來的那一句；多帶著是
/// 哪一種、哪一台，讓終端機上的指令可以當場問要不要登入（`cmd/door.rs`）。
/// There is no sign-in to use on this computer ([`Api::open`]): never signed in, or the stored one can't be read any
/// more. The message is the sentence it always was; which of the two and which server come along, so a command on a
/// terminal can offer to sign in right there (`cmd/door.rs`).
#[derive(Debug)]
pub struct NotSignedIn {
    /// 哪一台：`--server` / `TELEPY_URL` 給的，或存著的登入的那一台；都沒有就是不知道。/ Which server: the one given with `--server` / `TELEPY_URL`, or the stored sign-in's; neither = not known.
    pub server: Option<String>,
    /// 登入過，但存著的那一份不見了。/ Signed in once, and what was stored is gone.
    pub gone: bool,
    message: String,
}

impl std::fmt::Display for NotSignedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NotSignedIn {}

/// HTTP 錯誤（狀態碼 + 後端的 body）。/ An HTTP error with the backend's body.
#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub body: Value,
}

/// 這次是拿什麼登入的；401 時說得出該換哪一個。/ What this run signs in with, so a 401 can say which one to replace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SignIn {
    /// `--token`、`TELEPY_TOKEN`……：哪裡來的，用在哪一台。/ A token given for this run: where it came from, and the server it is used on.
    Given { from: &'static str, server: String },
    StoredToken { server: String },
    Browser { server: String },
}

static TOKEN_FROM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
static SIGN_IN: std::sync::OnceLock<SignIn> = std::sync::OnceLock::new();

/// 記下這次的 token 是哪來的（開 [`Api`] 之前）。/ Note where this run's token came from (before opening [`Api`]).
pub fn token_from(source: Option<&'static str>) {
    if let Some(source) = source {
        let _ = TOKEN_FROM.set(source);
    }
}

/// Telepy 不收這個登入時怎麼辦。/ What to do when Telepy refuses this sign-in.
fn sign_in_advice(how: &SignIn) -> String {
    match how {
        SignIn::Given { from: source, .. } => tr!("The token from {source} has expired, was revoked or is wrong. Make a new one: personal tokens on the API page, tunnel tokens on the tunnel's page (Access)."),
        SignIn::StoredToken { server } => tr!("The stored token has expired, was revoked or is wrong. Make a new one: personal tokens on the API page, tunnel tokens on the tunnel's page (Access), then run `telepy login {server} --with-token <token>`."),
        SignIn::Browser { server } => tr!("Sign in again: telepy login {server}"),
    }
}

/// 這次用的是給的 token：哪裡來的、用在哪一台；用 `telepy login` 存的登入就是 None。
/// This run uses a token given to it: where it came from, and the server; None with the sign-in `telepy login` stored.
pub fn given() -> Option<(&'static str, &'static str)> {
    match SIGN_IN.get()? {
        SignIn::Given { from, server } => Some((from, server)),
        _ => None,
    }
}

/// 這次連的是哪一台，不管用什麼登入。/ The server this run talks to, whatever it signs in with.
pub fn here() -> Option<&'static str> {
    match SIGN_IN.get()? {
        SignIn::Given { server, .. } | SignIn::StoredToken { server } | SignIn::Browser { server } => Some(server),
    }
}

/// 用代號找不到（404）時，說哪個指令列得出來；其他錯誤原樣。/ When an id isn't there (404), say which command lists them; any other error as it is.
pub fn listed_by(e: anyhow::Error, command: &str) -> anyhow::Error {
    match e.downcast_ref::<HttpError>() {
        Some(h) if h.status == 404 => Explained { status: 404, message: tr!("{h}\n  {command} lists them.") }.into(),
        _ => e,
    }
}

/// 知道是哪台伺服器時的 `telepy login` 指令。/ The `telepy login` command, with the server when it is known.
fn login_command() -> String {
    match SIGN_IN.get() {
        Some(SignIn::StoredToken { server } | SignIn::Browser { server }) => format!("telepy login {server}"),
        _ => "telepy login <url>".into(),
    }
}

/// 是網頁的話：Some(它的標題)，沒有標題是 Some(None)。/ When the body is a web page: Some(its title), Some(None) without one.
fn web_page(body: &str) -> Option<Option<String>> {
    let body = body.trim();
    let lower = body.to_ascii_lowercase();
    body.starts_with('<').then(|| {
        let title = lower.find("<title").and_then(|at| at.checked_add(body.get(at..)?.find('>')?.saturating_add(1)));
        let title = title.and_then(|from| body.get(from..from.checked_add(lower.get(from..)?.find("</title")?)?)).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "));
        title.filter(|t| !t.is_empty()).map(|t| crate::ui::clip(&t, 80))
    })
}

/// 不是 Telepy 寫的回答（前面的代理的錯誤頁、純文字）裡看得懂的部分。
/// What can be said of an answer Telepy didn't write (a proxy's error page, plain text).
fn not_ours(body: &str) -> String {
    let line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match web_page(body) {
        Some(Some(title)) => tr!("something in front of Telepy answered with a web page (\"{title}\")"),
        Some(None) => ts!("something in front of Telepy answered with a web page").to_string(),
        None if line.is_empty() => ts!("the server gave no reason").into(),
        None => crate::ui::clip(&line, 200),
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = ["error", "detail", "error_description"].iter().find_map(|k| self.body.get(*k).and_then(Value::as_str)).map(str::to_string).unwrap_or_else(|| {
            match &self.body {
                Value::String(text) => not_ours(text),
                Value::Null => not_ours(""),
                // DRF 的欄位錯誤 `{field: [msg]}`。/ DRF field errors.
                body => body
                    .as_object()
                    .and_then(|o| o.iter().find_map(|(k, v)| v.as_array().and_then(|a| a.first()).and_then(Value::as_str).map(|m| format!("{k}: {m}"))))
                    .unwrap_or_else(|| body.to_string()),
            }
        });
        write!(f, "{msg} (HTTP {})", self.status)?;
        match (self.status, self.body.get("code").and_then(Value::as_str)) {
            (_, Some("token_scope")) => write!(f, "\n  {}", tr!("This sign-in lacks that permission. Run `{}` again and leave it ticked on the approval page; an API token needs it ticked when it is created.", login_command())),
            (_, Some("token_route")) => write!(f, "\n  {}", ts!("Tokens can't do this; use the Telepy web app.")),
            (_, Some("token_tunnels")) => write!(f, "\n  {}", ts!("The token is limited to some tunnels; this needs a token without a tunnel limit.")),
            (_, Some("admin_only")) => write!(f, "\n  {}", ts!("Only admins can see everyone's; leave out --all / --user.")),
            (_, Some("step_up_required")) => write!(f, "\n  {}", ts!("This tunnel asks you to confirm it's you in the web app; tokens can't.")),
            (401, _) => SIGN_IN.get().map_or(Ok(()), |how| write!(f, "\n  {}", sign_in_advice(how))),
            // 沒有說明的 502–504：代理找不到後面的 Telepy。/ A 502-504 without a reason of Telepy's own: the proxy can't get to it.
            (502..=504, None) if !self.body.is_object() => write!(f, "\n  {}", ts!("Telepy may be restarting; try again in a moment.")),
            _ => Ok(()),
        }
    }
}

impl std::error::Error for HttpError {}

pub fn http_client() -> Result<Client> {
    Ok(Client::builder().user_agent(user_agent()).connect_timeout(Duration::from_secs(15)).build()?)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Api {
    /// `--server` / `TELEPY_URL` 與 `--token` / `TELEPY_TOKEN` 優先，否則用 `telepy login` 存的。
    /// Flags / environment first, else what `telepy login` stored.
    pub fn open(server: Option<&str>, token: Option<&str>) -> Result<Api> {
        let http = http_client()?;
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            let server = server.map(creds::normalize_server).or_else(|| creds::load_profile().map(|p| p.server)).ok_or_else(|| anyhow!(ts!("Which server? Pass --server <url> or set TELEPY_URL.")))?;
            let _ = SIGN_IN.set(SignIn::Given { from: TOKEN_FROM.get().copied().unwrap_or("--token"), server: server.clone() });
            return Ok(Api { server, http, auth: Mutex::new(Auth::Token(t.to_string())), persist: false, early: Mutex::default() });
        }
        let profile = creds::load_profile().ok_or_else(|| match server.map(creds::normalize_server) {
            Some(server) => NotSignedIn { message: tr!("Not signed in. Run `telepy login {server}` first."), server: Some(server), gone: false },
            None => NotSignedIn { message: ts!("Not signed in. Run `telepy login <url>` first.").to_string(), server: None, gone: false },
        })?;
        if let Some(s) = server.map(creds::normalize_server) {
            if s != profile.server {
                bail!(tr!("You are signed in to {}, not {s}. Run `telepy login {s}`.", profile.server));
            }
        }
        let secret = creds::load_secret(&profile).ok_or_else(|| NotSignedIn { message: tr!("The stored sign-in for {server} is gone. Run `telepy login {server}` again.", server = profile.server), server: Some(profile.server.clone()), gone: true })?;
        let auth = match profile.kind {
            Kind::Token => Auth::Token(secret.access),
            Kind::Oauth => Auth::Oauth(Held { seen: secret.access.clone(), secret, client_id: profile.client_id.clone().unwrap_or_default() }),
        };
        let _ = SIGN_IN.set(match profile.kind {
            Kind::Token => SignIn::StoredToken { server: profile.server.clone() },
            Kind::Oauth => SignIn::Browser { server: profile.server.clone() },
        });
        Ok(Api { server: profile.server, http, auth: Mutex::new(auth), persist: true, early: Mutex::default() })
    }

    pub fn with_token(server: &str, token: &str) -> Result<Api> {
        Ok(Api { server: creds::normalize_server(server), http: http_client()?, auth: Mutex::new(Auth::Token(token.to_string())), persist: false, early: Mutex::default() })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server)
    }

    /// 用的是 `telepy login` 存的登入（不是 `--token` / `TELEPY_TOKEN`）。/ Using the sign-in `telepy login` stored (not `--token` / `TELEPY_TOKEN`).
    pub fn is_stored(&self) -> bool {
        self.persist
    }

    pub fn is_token(&self) -> bool {
        matches!(*self.auth.locked(), Auth::Token(_))
    }

    /// 現在的 Bearer；OAuth 剩不到一分鐘就先換。/ The bearer now; OAuth renews when under a minute is left.
    /// `within`：最多肯等多久；只管等別的 telepy，換到一半不會因此停下來。/ `within`: how long it may wait, for other telepys that is; a renewal under way isn't cut short by it.
    fn bearer(&self, force_refresh: bool, within: Option<Duration>) -> Result<String> {
        let mut auth = self.auth.locked();
        match &mut *auth {
            Auth::Token(t) => Ok(t.clone()),
            Auth::Oauth(held) => {
                if (held.due() || force_refresh) && held.secret.refresh.is_some() {
                    self.renew(held, within)?;
                }
                Ok(held.secret.access.clone())
            }
        }
    }

    /// 換新的登入。每一把 refresh token 只能用一次（新的那一把用過之後），隔一陣子又拿來用，伺服器就當作外流、整個登入作廢；這台電腦上的 telepy
    /// 用的都是同一份，所以一次只有一個在換，換之前先看存著的：別人換過了就用那一把，還能用就不必再換；別人換過了、這裡卻讀不到
    /// （金鑰圈鎖著），就不換。中途重新登入或登出過，存著的就是另一個登入（或沒有了）：各用各的，不去動它。
    /// Renew the sign-in. A refresh token is good for one use, once the new one has been used; used again some time later, the server takes it for leaked
    /// and ends the whole sign-in. Every telepy on this computer uses the same one, so only one at a time renews it, and
    /// looks at what is stored first: renewed by another, that one is taken, and is enough unless it is due as well;
    /// renewed by another and not to be read here (a locked keyring), nothing is done. After signing in again or out,
    /// what is stored is another sign-in (or none): each goes by its own and leaves that alone.
    fn renew(&self, held: &mut Held, within: Option<Duration>) -> Result<()> {
        let alone = creds::alone(within).map_err(|e| not_just_now(&e.to_string()))?;
        let same = || creds::load_profile().filter(|p| p.server == self.server && p.client_id.as_ref() == Some(&held.client_id));
        if let Some(p) = same() {
            match creds::load_secret(&p) {
                Some(stored) if stored.access != held.seen => {
                    held.seen = stored.access.clone();
                    held.secret = stored;
                    if !held.due() {
                        return Ok(());
                    }
                }
                None if alone.stored_another_than(&held.seen) => return Err(not_just_now(ts!("another telepy renewed it, and what it stored can't be read here (a locked keychain?)"))),
                _ => {}
            }
        }
        // 換到存好為止是一件事。/ From asking to storing is one thing.
        let _whole = RENEWING.locked();
        held.secret = refresh(&self.http, &self.server, &held.client_id, held.secret.refresh.as_deref().unwrap_or_default())?;
        if let Some(p) = same() {
            alone.save(&p, &held.secret)?;
            held.seen = held.secret.access.clone();
        }
        Ok(())
    }

    /// 瀏覽器登入的存取權杖是不是到了該換的時候（下一個請求會先去換）。/ Whether the browser sign-in's access token is due for renewal (the next request renews it first).
    pub fn renewal_due(&self) -> bool {
        match &*self.auth.locked() {
            Auth::Token(_) => false,
            Auth::Oauth(held) => held.due() && held.secret.refresh.is_some(),
        }
    }

    /// 現在能用的 token（OAuth 的快到期就先換新）：給不經 REST 的連線用（`/ws/proxy/`）。
    /// A token usable right now (an OAuth one is renewed when about to expire), for connections outside REST (`/ws/proxy/`).
    pub fn bearer_now(&self) -> Result<String> {
        self.bearer(false, None)
    }

    pub fn request(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        Ok(self.http.request(method, self.url(path)).bearer_auth(self.bearer(false, None)?).timeout(Duration::from_secs(120)))
    }

    /// 送出；OAuth 被 401 時換一次 token 再送。/ Send; on a 401 with OAuth, renew once and retry.
    pub fn send(&self, method: Method, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<Response> {
        self.send_accepting(None, method, path, body, timeout)
    }

    fn send_accepting(&self, accept: Option<&str>, method: Method, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<Response> {
        let build = |bearer: String| {
            let mut rb = self.http.request(method.clone(), self.url(path)).bearer_auth(bearer).timeout(timeout.unwrap_or(Duration::from_secs(120)));
            if let Some(accept) = accept {
                rb = rb.header(reqwest::header::ACCEPT, accept);
            }
            if let Some(b) = body {
                rb = rb.json(b);
            }
            rb
        };
        let res = build(self.bearer(false, timeout)?).send().map_err(unreached(&self.server))?;
        if res.status() == 401 && !self.is_token() {
            return build(self.bearer(true, timeout)?).send().map_err(unreached(&self.server));
        }
        Ok(res)
    }

    pub fn json(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        self.json_timeout(method, path, body, None)
    }

    pub fn json_timeout(&self, method: Method, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<Value> {
        let res = match self.told_early(&method, path, body) {
            Some(res) => res.map_err(unreached(&self.server))?,
            None => self.send(method, path, body, timeout)?,
        };
        read_as(res, crate::clean::raw_path(path))
    }

    /// 現在就去問，不等回答；之後真的問到同一件事（[`Self::json_timeout`]、[`Self::get`]）就用這一次的。給知道待會要問好幾件事的
    /// 指令：一件一件等，每件都是一趟來回。`body` 到那條執行緒裡才算；`timeout` 要跟真的問的時候一樣。登入要換新的話在這裡先換好
    /// （換不成就是錯誤，跟真的問的時候一樣）：那些執行緒會跟著程式一起消失，換到一半的話，3.3 以前的伺服器上登入就沒了。
    /// Ask now without waiting; when the very same is really asked later ([`Self::json_timeout`], [`Self::get`]), this
    /// one is used. For a command that knows it will ask several things: one after another, each costs a round trip.
    /// `body` is only worked out on that thread; `timeout` is to be the one used when really asking. A sign-in due for
    /// renewal is renewed here first (failing is an error, as it is when really asking): those threads vanish with the
    /// program, and on a server up to 3.3 a renewal cut half-way loses the sign-in.
    pub fn ask_early(&self, method: Method, path: &str, timeout: Option<Duration>, body: impl FnOnce() -> Option<Value> + Send + 'static) -> Result<()> {
        let mut request = self.request(method.clone(), path)?;
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let asking = std::thread::spawn(move || {
            let body = body();
            if let Some(b) = &body {
                request = request.json(b);
            }
            (body, request.send())
        });
        self.early.locked().push(Early { method, path: path.to_string(), since: Instant::now(), asking });
        Ok(())
    }

    /// 先問過同一件事的話，那一次得到的（只用一次）。沒問成的當作沒問過，搶快不該害人連不上；等了很久才知道沒成的除外：再問一次，
    /// 只會再等一樣久（401 還是再問：換了登入就會成）。
    /// What came of the very same question when it was asked early (used once). One that failed counts as never asked:
    /// being early must not cost anybody the connection. Not so when that took long to learn: asked again, it would only
    /// take as long once more (a 401 is asked again all the same: a renewed sign-in gets in).
    fn told_early(&self, method: &Method, path: &str, body: Option<&Value>) -> Option<reqwest::Result<Response>> {
        let asked = {
            let mut early = self.early.locked();
            let at = early.iter().position(|e| e.method == *method && e.path == path)?;
            early.swap_remove(at)
        };
        if asked.since.elapsed() >= EARLY {
            return None;
        }
        let (sent, res) = asked.asking.join().ok()?;
        let long = asked.since.elapsed() >= EARLY;
        let counts = match &res {
            Ok(res) => res.status().as_u16() < 400 || (long && res.status() != 401),
            Err(_) => long,
        };
        (counts && sent.as_ref() == body).then_some(res)
    }

    /// 要做一陣子的請求：伺服器每做一步就告訴 `step`，最後回傳原本的回答。舊的伺服器不認得這種問法，照樣只在做完時回答
    /// （一步都不會說）。`timeout` = 從頭到尾最多多久。/ A request that takes a while: `step` is told each step as the
    /// server takes it, and the usual answer is returned at the end. An older server does not know the question and only
    /// answers once it is done (no step is told). `timeout`: the longest it may take from beginning to end.
    pub fn json_told(&self, method: Method, path: &str, timeout: Duration, step: impl FnMut(&Value)) -> Result<Value> {
        told(self.send_accepting(Some(TAKES_STEPS), method, path, None, Some(timeout))?, step)
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        self.json(Method::GET, path, None)
    }

    /// 給 Tab 補完的快速 GET：有時限、不重試，也從不換 OAuth token（補完的程序隨時會被 shell 丟掉，
    /// 在 3.3 以前的伺服器上，換到一半登入就沒了）。token 該換了就直接失敗，交給下一個一般指令去換。
    /// A quick GET for Tab completion: time-limited, no retry, and never renews an OAuth token (the shell may drop the
    /// process at any moment, and on a server up to 3.3 a renewal cut half-way loses the sign-in). A token due for renewal
    /// fails here; the next ordinary command renews it.
    pub fn get_quick(&self, path: &str, timeout: Duration) -> Result<Value> {
        let bearer = match &*self.auth.locked() {
            Auth::Token(t) => t.clone(),
            Auth::Oauth(held) if held.due() => bail!("the sign-in needs renewing"),
            Auth::Oauth(held) => held.secret.access.clone(),
        };
        read(self.http.get(self.url(path)).bearer_auth(bearer).timeout(timeout).send().map_err(unreached(&self.server))?)
    }
}

/// 聽得懂事件串流的請求這樣說。/ How a request says that it takes an event stream.
pub const TAKES_STEPS: &str = "text/event-stream, application/json";

/// 事件串流：每一步告訴 `step`，回傳最後的回答；一般的回答：就是它。/ An event stream: `step` is told each step and the final answer is returned; an ordinary answer is just that.
pub fn told(res: Response, step: impl FnMut(&Value)) -> Result<Value> {
    if !res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("text/event-stream")) {
        return read(res);
    }
    note_expiry(&res);
    told_result(std::io::BufReader::new(res), step)
}

/// 正在換登入。refresh token 每次都換新的：伺服器換了、這裡還沒存好就結束，在 3.3 以前的伺服器上登入就沒了。
/// A sign-in being renewed. The refresh token changes every time: on a server up to 3.3, ending after the server changed it and before it is stored here loses the sign-in.
static RENEWING: Mutex<()> = Mutex::new(());

/// 被停掉、要結束之前：換到一半的登入先讓它存好（最多等五秒），之後也不再開始新的。
/// Before ending on a signal: let a renewal under way be stored (five seconds at most), and let no other begin after it.
pub fn let_renewal_finish() {
    let end = std::time::Instant::now().plus(Duration::from_secs(5));
    while std::time::Instant::now() < end {
        match RENEWING.try_lock() {
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
            // 鎖一直留著：程式馬上就結束了。/ Kept for good: the process is about to end.
            held => return std::mem::forget(held),
        }
    }
}

/// token 快到期（≤ 7 天）時：(還剩幾天，不到一天算 1, 到期的日子)；還早、已過、看不懂 = None。純函式。
/// For a token that expires within 7 days: (the days left, under one counting as 1, the date it ends); None when it is
/// far off, past or unreadable. Pure.
pub fn expiry_parts(expires: &str, now: i64) -> Option<(i64, String)> {
    let at = crate::table::parse_iso(expires)?;
    let left = at.saturating_sub(now);
    if left <= 0 || left > 7 * 86_400 {
        return None;
    }
    Some((left.saturating_add(86_399) / 86_400, expires.get(..10).unwrap_or(expires).to_string()))
}

/// 怎麼辦。/ What to do.
const EXPIRY_TODO: &str = "Make a new one before then: personal tokens on the API page, tunnel tokens on the tunnel's page (Access).";

/// 給腳本、CI 紀錄的那一行（跟以前一字不差；腳本拿到的一定是英文）。/ The one line scripts and CI logs get (to the letter what it always was; a script always gets English).
pub fn expiry_notice(expires: &str, now: i64) -> Option<String> {
    expiry_parts(expires, now).map(|(days, date)| {
        let when = if days <= 1 { "within a day".to_string() } else { format!("in {days} days") };
        format!("telepy: note: this API token expires {when} ({date}). {EXPIRY_TODO}")
    })
}

static EXPIRY_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Telepy 在 token 的回應帶 `Telepy-Token-Expires`：快到期就提醒一次（CI 的紀錄裡看得到）。給人看時是一句 `!` 開頭的話，
/// 怎麼辦另起一行、淡色，照終端機的寬度折行；正在轉圈的話先把那一行擦掉。
/// Telepy sends `Telepy-Token-Expires` with a token's answers: close to it, say so once (it shows in CI logs). For
/// people it is a sentence after a `!`, with what to do dim on its own line, wrapped to the terminal's width; a
/// spinner that is turning has its line wiped first.
fn note_expiry(res: &Response) {
    let Some(at) = res.headers().get("telepy-token-expires").and_then(|v| v.to_str().ok()) else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let Some((days, date)) = expiry_parts(at, now) else { return };
    if EXPIRY_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if crate::ui::human_err() {
        crate::ui::over_spinner(|| {
            let sentence = if days <= 1 { tr!("This API token expires within a day ({date}).") } else { tr!("This API token expires in {days} days ({date}).") };
            crate::ui::say(crate::ui::Mark::Warn, &sentence);
            crate::ui::hint(ts!("Make a new one before then: personal tokens on the API page, tunnel tokens on the tunnel's page (Access)."));
        });
    } else if let Some(line) = expiry_notice(at, now) {
        eoutln!("{}", crate::color::err(crate::color::WARN, &line));
    }
}

/// 讀事件串流（[`Api::json_told`]）：`event: step` 交給 `step`，`event: result` 的 `{status, body}` 就是回答。沒等到結果就
/// 斷了 = 錯誤（伺服器上的工作不一定停了）。/ Read the event stream ([`Api::json_told`]): each `event: step` goes to `step`,
/// and `{status, body}` of `event: result` is the answer. Cut off before that is an error (which does not say the work
/// on the server stopped).
fn told_result(stream: impl std::io::BufRead, mut step: impl FnMut(&Value)) -> Result<Value> {
    let (mut event, mut data) = (String::new(), String::new());
    for line in stream.lines() {
        let line = line.map_err(|_| anyhow!(ts!("the connection broke off")))?;
        if let Some(name) = line.strip_prefix("event:") {
            event = name.trim().to_string();
        } else if let Some(text) = line.strip_prefix("data:") {
            data.push_str(text.trim_start());
        } else if line.is_empty() {
            // 別人的字：控制字元先拿掉（同 `read_as`）。/ Other people's text: its control characters go first (as in `read_as`).
            let mut said: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            crate::clean::value(&mut said);
            match event.as_str() {
                "step" => step(&said),
                "result" => {
                    let status = said.at("status").as_u64().and_then(|s| u16::try_from(s).ok()).unwrap_or(500);
                    let body = said.at("body").clone();
                    return if status >= 400 { Err(HttpError { status, body }.into()) } else { Ok(body) };
                }
                _ => {}
            }
            event.clear();
            data.clear();
        }
    }
    Err(anyhow!(ts!("the connection broke off")))
}

pub fn read(res: Response) -> Result<Value> {
    read_as(res, false)
}

/// 讀一個回應。回應裡的字是別人的字：除非 `raw`（見 `clean::raw_path`），每個字串都先拿掉會讓終端機做事的控制
/// 字元（`clean::value`）；錯誤的回應不管 `raw` 一律拿掉，因為錯誤訊息一定會印出來。
/// Reads an answer. Its text is other people's text: unless `raw` (see `clean::raw_path`) every string first loses
/// the control characters a terminal would act on (`clean::value`); an error answer loses them whatever `raw` says,
/// because an error message is always printed.
pub fn read_as(res: Response, raw: bool) -> Result<Value> {
    let at = res.url().origin().ascii_serialization();
    let (status, body, cut) = status_and_body(res, raw);
    if status >= 400 {
        return Err(HttpError { status, body }.into());
    }
    // 成功的回應沒讀完（連線中途斷了）：拿到的一半不能當成整份。/ A success whose body was cut off: half an answer is not the answer.
    if let Some(e) = cut {
        bail!(tr!("the answer from Telepy was cut off ({e}); try again"));
    }
    // 200 的網頁：網址不是 Telepy 的（登入頁、別的網站）。/ A web page with a 200: the address isn't Telepy's (a captive portal, another site).
    if let Value::String(page) = &body {
        match web_page(page) {
            Some(Some(title)) => bail!(tr!("{at} answered with a web page (\"{}\"), not with Telepy's API.\n  Check the address of the server.", crate::clean::line(&title))),
            Some(None) => bail!(tr!("{at} answered with a web page, not with Telepy's API.\n  Check the address of the server.")),
            None => {}
        }
    }
    Ok(body)
}

/// 已經知道是錯誤的回應（狀態 ≥ 400）→ 它的錯誤。/ An answer already known to be an error (status ≥ 400), as that error.
pub fn failure(res: Response) -> anyhow::Error {
    let (status, body, _) = status_and_body(res, false);
    HttpError { status, body }.into()
}

/// 狀態、內容，以及內容沒讀完時的原因。/ The status, the body, and why the body was cut off when it was.
fn status_and_body(res: Response, raw: bool) -> (u16, Value, Option<String>) {
    note_expiry(&res);
    let status = res.status().as_u16();
    let (text, cut) = match res.text() {
        Ok(t) => (t, None),
        Err(e) => (String::new(), Some(e.to_string())),
    };
    let mut body: Value = if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::String(text)) };
    if status >= 400 || !raw {
        crate::clean::value(&mut body);
    }
    (status, body, cut)
}

/// 只有發生了什麼那一句，不帶下一步。/ Only what happened, without its advice.
fn said_plainly(e: &HttpError) -> String {
    e.to_string().lines().next().unwrap_or_default().to_string()
}

/// 這次沒換成，登入還在：一時的事。等著的指令靠它知道可以再看一次（跟 [`SignInGone`] 相反）。
/// Not renewed this time, and the sign-in is still there: it passes. A command that is waiting uses this to know it
/// may look again (the opposite of [`SignInGone`]).
#[derive(Debug)]
pub struct NotJustNow(pub String);

impl std::fmt::Display for NotJustNow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotJustNow {}

/// 這次沒換成，登入還在。/ Not renewed this time; the sign-in is still there.
fn not_just_now(why: &str) -> anyhow::Error {
    NotJustNow(tr!("Your sign-in could not be renewed just now: {why}\n  You are still signed in; try again in a moment.")).into()
}

/// OAuth refresh_token（每次都輪替）。/ The OAuth refresh grant (rotated on every use).
pub fn refresh(http: &Client, server: &str, client_id: &str, refresh_token: &str) -> Result<Secret> {
    let res = http
        .post(format!("{server}/api/oauth/token"))
        .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", client_id)])
        .send()
        .map_err(unreached(server))?;
    let v = read(res).map_err(|e| {
        // 4xx = 伺服器說這個登入不行了；其他（5xx、讀不懂的回應）可能只是一時的，登入還在。/ A 4xx is the server's no; the rest may pass, and the sign-in is still there.
        match e.downcast_ref::<HttpError>() {
            Some(h) if (400..500).contains(&h.status) => anyhow::Error::new(SignInGone(tr!("Your sign-in expired ({}). Run `telepy login {server}` again.", said_plainly(h)))),
            Some(h) => not_just_now(&said_plainly(h)),
            None => not_just_now(&e.to_string()),
        }
    })?;
    secret_from_token_response(&v)
}

pub fn secret_from_token_response(v: &Value) -> Result<Secret> {
    let access = v.get("access_token").and_then(Value::as_str).ok_or_else(|| anyhow!("no access_token in the response"))?.to_string();
    Ok(Secret { access, refresh: v.get("refresh_token").and_then(Value::as_str).map(str::to_string), expires_at: v.get("expires_in").and_then(Value::as_i64).map(|s| now().saturating_add(s)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_is_not_telepys_is_not_printed_whole() {
        let page = "<html>\r\n<head><title>502 Bad\n Gateway</title></head><body>long</body></html>";
        let e = |status, body: Value| HttpError { status, body }.to_string();
        let said = e(502, Value::String(page.into()));
        assert_eq!(said, "something in front of Telepy answered with a web page (\"502 Bad Gateway\") (HTTP 502)\n  Telepy may be restarting; try again in a moment.");
        for (status, body, want) in [
            (500, Value::String("<p>oops".into()), "something in front of Telepy answered with a web page (HTTP 500)"),
            (500, Value::String("x ".repeat(500)), "… (HTTP 500)"),
            (404, Value::Null, "the server gave no reason (HTTP 404)"),
            (502, serde_json::json!({"error": "the device is offline"}), "the device is offline (HTTP 502)"),
            (400, serde_json::json!({"name": ["too long"]}), "name: too long (HTTP 400)"),
        ] {
            let said = e(status, body);
            assert!(said.ends_with(want) && said.len() < 260, "{said}");
        }
    }

    /// 先問的就是同一個問題，只是早一點送出：用一次；放太久的不用。沒問成就再問一次，除非等了很久才知道：再問只會再等一樣久（401 還是再問，換了登入就會成）。
    /// A question asked early is the same one, only sent sooner: used once, and not when it is old. One that failed is asked again, unless that took long to learn: asking again would only take as long once more (a 401 is asked again all the same, a renewed sign-in gets in).
    #[test]
    fn a_question_asked_early_is_the_same_one_sent_sooner() {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            // `/<狀態碼>/<第一次問的什麼時候回答>`；回答的內容是這一條第幾次被問。/ `/<status>/<when the first time is answered>`; the answer is how many times this path has been asked.
            for mut stream in listener.incoming().flatten() {
                let log = log.clone();
                std::thread::spawn(move || {
                    let mut line = String::new();
                    std::io::BufReader::new(&stream).read_line(&mut line).unwrap();
                    let path = line.split(' ').nth(1).unwrap().to_string();
                    let nth = {
                        let mut log = log.lock().unwrap();
                        log.push(path.clone());
                        log.iter().filter(|p| **p == path).count()
                    };
                    let (status, when) = path[1..].split_once('/').unwrap();
                    std::thread::sleep(Duration::from_secs(match when {
                        "late" if nth == 1 => 2,
                        "never" if nth == 1 => 60,
                        _ => 0,
                    }));
                    let _ = write!(stream, "HTTP/1.1 {status} x\r\nContent-Type: application/json\r\nContent-Length: 1\r\nConnection: close\r\n\r\n{nth}");
                });
            }
        });
        // 要用的時候已經問了多久；`nearly` = 再一秒就太久，所以 `late` 的和 `never` 的逾時都來得太晚。
        // How long ago it was asked when it is needed; `nearly` = one second short of too long, so the `late` ones and the time-out of `never` come too late.
        let (now, nearly) = (Duration::ZERO, EARLY - Duration::from_secs(1));
        std::thread::scope(|cases| {
            for (path, ago, limit, times, said) in [
                ("/200/now", now, None, 1, "1"),
                ("/200/old", EARLY, None, 2, "2"),
                ("/502/now", now, None, 2, "2 (HTTP 502)"),
                ("/502/late", nearly, None, 1, "1 (HTTP 502)"),
                ("/401/late", nearly, None, 2, "2 (HTTP 401)"),
                ("/200/never", nearly, Some(Duration::from_secs(3)), 1, "no answer in time"),
            ] {
                let (server, asked) = (&server, &asked);
                cases.spawn(move || {
                    let count = || asked.lock().unwrap().iter().filter(|p| *p == path).count();
                    let api = Api::with_token(server, "t").unwrap();
                    api.ask_early(Method::GET, path, limit, || None).unwrap();
                    while count() == 0 {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    api.early.locked()[0].since = Instant::now() - ago;
                    let answer = api.get(path).map_or_else(|e| e.to_string(), |v| v.to_string());
                    assert!(answer.contains(said) && count() == times, "{path}: asked {} times, {answer:?}", count());
                    assert!(api.early.locked().is_empty(), "{path}: used once");
                });
            }
        });
    }

    #[test]
    fn a_refused_sign_in_says_which_one_to_replace() {
        let server = || "https://t.example.com".to_string();
        for (how, want) in [
            (SignIn::Given { from: "TELEPY_TOKEN", server: server() }, "The token from TELEPY_TOKEN has expired"),
            (SignIn::StoredToken { server: server() }, "then run `telepy login https://t.example.com --with-token <token>`."),
            (SignIn::Browser { server: server() }, "Sign in again: telepy login https://t.example.com"),
        ] {
            assert!(sign_in_advice(&how).contains(want), "{how:?}");
        }
        // 建議的指令照打就能用。/ The command it names is one that works as written.
        let said = sign_in_advice(&SignIn::StoredToken { server: server() });
        let words = said.split('`').nth(1).unwrap().split(' ').collect::<Vec<_>>();
        assert!(<crate::cli_def::Cli as clap::Parser>::try_parse_from(&words).is_ok(), "{words:?}");
    }

    #[test]
    fn a_token_close_to_its_end_is_mentioned() {
        let now = crate::table::parse_iso("2026-12-01T12:00:00Z").unwrap();
        assert_eq!(expiry_notice("2027-01-01T00:00:00Z", now), None, "a month away");
        assert_eq!(expiry_notice("2026-11-30T00:00:00Z", now), None, "already past: the 401 says so");
        assert_eq!(expiry_notice("soon", now), None);
        let n = expiry_notice("2026-12-04T12:00:00Z", now).unwrap();
        assert!(n.contains("expires in 3 days (2026-12-04)") && n.contains("tunnel's page"), "{n}");
        assert!(expiry_notice("2026-12-01T20:00:00Z", now).unwrap().contains("expires within a day"));
        assert!(expiry_notice("2026-12-08T12:00:00Z", now).unwrap().contains("in 7 days"));
    }
}
