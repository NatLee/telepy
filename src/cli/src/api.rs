//! 對 Telepy 的 HTTP 呼叫：帶 Bearer（API token 或 OAuth access token；OAuth 快到期時先用 refresh token 換新的並存回去），
//! 錯誤轉成看得懂的訊息（後端的 `{error}` / `{detail}` / `code`）。
//! HTTP calls to Telepy with the bearer (an API token, or an OAuth access token renewed with the refresh token
//! shortly before it expires and saved back); errors become readable messages from the backend's body.

use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::Method;
use serde_json::Value;

use crate::creds::{self, Kind, Profile, Secret};
use crate::time_math::TimeMath;
use telepy_carrier::Locked;

/// `telepy-cli/<version>`（版本見 `crate::VERSION`）。/ `telepy-cli/<version>` (see `crate::VERSION`).
pub fn user_agent() -> String {
    format!("telepy-cli/{}", crate::VERSION)
}

enum Auth {
    Token(String),
    Oauth { secret: Secret, client_id: String },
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
}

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

/// HTTP 錯誤（狀態碼 + 後端的 body）。/ An HTTP error with the backend's body.
#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub body: Value,
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = ["error", "detail", "error_description"].iter().find_map(|k| self.body.get(*k).and_then(Value::as_str)).map(str::to_string).unwrap_or_else(|| {
            // DRF 的欄位錯誤 `{field: [msg]}`。/ DRF field errors.
            self.body
                .as_object()
                .and_then(|o| o.iter().find_map(|(k, v)| v.as_array().and_then(|a| a.first()).and_then(Value::as_str).map(|m| format!("{k}: {m}"))))
                .unwrap_or_else(|| self.body.to_string())
        });
        write!(f, "{msg} (HTTP {})", self.status)?;
        match self.body.get("code").and_then(Value::as_str) {
            Some("token_scope") => write!(f, "\n  This sign-in lacks that permission. Run `telepy login <url>` again and leave it ticked on the approval page; an API token needs it ticked when it is created."),
            Some("token_route") => write!(f, "\n  Tokens can't do this; use the Telepy web app."),
            Some("token_tunnels") => write!(f, "\n  The token is limited to some tunnels; this needs a token without a tunnel limit."),
            Some("admin_only") => write!(f, "\n  Only admins can see everyone's; leave out --all / --user."),
            Some("step_up_required") => write!(f, "\n  This tunnel asks you to confirm it's you in the web app; tokens can't."),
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
            let server = server.map(creds::normalize_server).or_else(|| creds::load_profile().map(|p| p.server)).ok_or_else(|| anyhow!("Which server? Pass --server <url> or set TELEPY_URL."))?;
            return Ok(Api { server, http, auth: Mutex::new(Auth::Token(t.to_string())), persist: false });
        }
        let profile = creds::load_profile().ok_or_else(|| anyhow!("Not signed in. Run `telepy login <url>` first."))?;
        if let Some(s) = server.map(creds::normalize_server) {
            if s != profile.server {
                bail!("You are signed in to {}, not {s}. Run `telepy login {s}`.", profile.server);
            }
        }
        let secret = creds::load_secret(&profile.server).ok_or_else(|| anyhow!("The stored sign-in for {} is gone. Run `telepy login {}` again.", profile.server, profile.server))?;
        let auth = match profile.kind {
            Kind::Token => Auth::Token(secret.access),
            Kind::Oauth => Auth::Oauth { secret, client_id: profile.client_id.clone().unwrap_or_default() },
        };
        Ok(Api { server: profile.server, http, auth: Mutex::new(auth), persist: true })
    }

    pub fn with_token(server: &str, token: &str) -> Result<Api> {
        Ok(Api { server: creds::normalize_server(server), http: http_client()?, auth: Mutex::new(Auth::Token(token.to_string())), persist: false })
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
    /// 換到存好為止是一件事（[`RENEWING`]）。/ From asking to storing is one thing ([`RENEWING`]).
    fn bearer(&self, force_refresh: bool) -> Result<String> {
        let mut auth = self.auth.locked();
        match &mut *auth {
            Auth::Token(t) => Ok(t.clone()),
            Auth::Oauth { secret, client_id } => {
                let due = secret.expires_at.map(|e| e.saturating_sub(60) <= now()).unwrap_or(false);
                if (due || force_refresh) && secret.refresh.is_some() {
                    let _whole = RENEWING.locked();
                    let fresh = refresh(&self.http, &self.server, client_id, secret.refresh.as_deref().unwrap_or_default())?;
                    *secret = fresh;
                    if self.persist {
                        creds::save_secret(&self.server, secret)?;
                    }
                }
                Ok(secret.access.clone())
            }
        }
    }

    /// 現在能用的 token（OAuth 的快到期就先換新）：給不經 REST 的連線用（`/ws/proxy/`）。
    /// A token usable right now (an OAuth one is renewed when about to expire), for connections outside REST (`/ws/proxy/`).
    pub fn bearer_now(&self) -> Result<String> {
        self.bearer(false)
    }

    pub fn request(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        Ok(self.http.request(method, self.url(path)).bearer_auth(self.bearer(false)?).timeout(Duration::from_secs(120)))
    }

    /// 送出；OAuth 被 401 時換一次 token 再送。/ Send; on a 401 with OAuth, renew once and retry.
    pub fn send(&self, method: Method, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<Response> {
        let build = |bearer: String| {
            let mut rb = self.http.request(method.clone(), self.url(path)).bearer_auth(bearer).timeout(timeout.unwrap_or(Duration::from_secs(120)));
            if let Some(b) = body {
                rb = rb.json(b);
            }
            rb
        };
        let res = build(self.bearer(false)?).send().with_context(|| format!("cannot reach {}", self.server))?;
        if res.status() == 401 && !self.is_token() {
            return build(self.bearer(true)?).send().with_context(|| format!("cannot reach {}", self.server));
        }
        Ok(res)
    }

    pub fn json(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        self.json_timeout(method, path, body, None)
    }

    pub fn json_timeout(&self, method: Method, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<Value> {
        let res = self.send(method, path, body, timeout)?;
        read_as(res, crate::clean::raw_path(path))
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        self.json(Method::GET, path, None)
    }

    /// 給 Tab 補完的快速 GET：有時限、不重試，也從不換 OAuth token（補完的程序隨時會被 shell 丟掉，
    /// 換到一半的 refresh token 會讓登入失效）。token 該換了就直接失敗，交給下一個一般指令去換。
    /// A quick GET for Tab completion: time-limited, no retry, and never renews an OAuth token (the shell may drop the
    /// process at any moment, and a refresh cut short would lose the rotated token). A token due for renewal fails here;
    /// the next ordinary command renews it.
    pub fn get_quick(&self, path: &str, timeout: Duration) -> Result<Value> {
        let bearer = match &*self.auth.locked() {
            Auth::Token(t) => t.clone(),
            Auth::Oauth { secret, .. } if secret.expires_at.is_some_and(|e| e.saturating_sub(60) <= now()) => bail!("the sign-in needs renewing"),
            Auth::Oauth { secret, .. } => secret.access.clone(),
        };
        read(self.http.get(self.url(path)).bearer_auth(bearer).timeout(timeout).send()?)
    }
}

/// 正在換登入。refresh token 每次都換新的：伺服器換了、這裡還沒存好就結束，登入就沒了。
/// A sign-in being renewed. The refresh token changes every time: ending after the server changed it and before it is stored here loses the sign-in.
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

/// token 快到期（≤ 7 天）時要說的兩句：(什麼時候到期, 怎麼辦)；還早、已過、看不懂 = None。純函式。
/// The two sentences for a token that expires within 7 days: (when it ends, what to do); None when it is far off,
/// past or unreadable. Pure.
pub fn expiry_parts(expires: &str, now: i64) -> Option<(String, &'static str)> {
    let at = crate::table::parse_iso(expires)?;
    let left = at.saturating_sub(now);
    if left <= 0 || left > 7 * 86_400 {
        return None;
    }
    let days = left.saturating_add(86_399) / 86_400;
    let when = if days <= 1 { "within a day".to_string() } else { format!("in {days} days") };
    Some((format!("this API token expires {when} ({})", expires.get(..10).unwrap_or(expires)), "Make a new one before then: personal tokens on the API page, tunnel tokens on the tunnel's page (Access)."))
}

/// 給腳本、CI 紀錄的那一行（跟以前一字不差）。/ The one line scripts and CI logs get (to the letter what it always was).
pub fn expiry_notice(expires: &str, now: i64) -> Option<String> {
    expiry_parts(expires, now).map(|(what, todo)| format!("telepy: note: {what}. {todo}"))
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
    let Some((what, todo)) = expiry_parts(at, now) else { return };
    if EXPIRY_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if crate::ui::human_err() {
        crate::ui::over_spinner(|| {
            let mut sentence = what.clone();
            if let Some(first) = sentence.get(..1).map(str::to_uppercase) {
                sentence.replace_range(..1, &first);
            }
            crate::ui::say(crate::ui::Mark::Warn, &format!("{sentence}."));
            crate::ui::hint(todo);
        });
    } else {
        eoutln!("{}", crate::color::err(crate::color::WARN, &format!("telepy: note: {what}. {todo}")));
    }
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
    let (status, body, cut) = status_and_body(res, raw);
    if status >= 400 {
        return Err(HttpError { status, body }.into());
    }
    // 成功的回應沒讀完（連線中途斷了）：拿到的一半不能當成整份。/ A success whose body was cut off: half an answer is not the answer.
    if let Some(e) = cut {
        bail!("the answer from Telepy was cut off ({e}); try again");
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

/// OAuth refresh_token（每次都輪替）。/ The OAuth refresh grant (rotated on every use).
pub fn refresh(http: &Client, server: &str, client_id: &str, refresh_token: &str) -> Result<Secret> {
    let res = http
        .post(format!("{server}/api/oauth/token"))
        .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", client_id)])
        .send()
        .context("renew the sign-in")?;
    let v = read(res).map_err(|e| {
        let msg = format!("Your sign-in expired ({e}). Run `telepy login {server}` again.");
        // 4xx = 伺服器說這個登入不行了；其他（5xx、讀不懂的回應）可能只是一時的。/ A 4xx is the server's no; the rest may pass.
        match e.downcast_ref::<HttpError>() {
            Some(h) if (400..500).contains(&h.status) => anyhow::Error::new(SignInGone(msg)),
            _ => anyhow!(msg),
        }
    })?;
    secret_from_token_response(&v)
}

pub fn secret_from_token_response(v: &Value) -> Result<Secret> {
    let access = v.get("access_token").and_then(Value::as_str).ok_or_else(|| anyhow!("no access_token in the response"))?.to_string();
    Ok(Secret { access, refresh: v.get("refresh_token").and_then(Value::as_str).map(str::to_string), expires_at: v.get("expires_in").and_then(Value::as_i64).map(|s| now().saturating_add(s)) })
}

pub fn profile_of(kind: Kind, server: &str, client_id: Option<String>, username: Option<String>, store: &str) -> Profile {
    Profile { server: server.to_string(), kind, client_id, username, store: Some(store.to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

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
