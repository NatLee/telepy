//! Webhook：每個人自己設的（收他在網頁上本來就會收到的那些通知），加上管理員共管的全站 webhook（精選的重要事件）。
//! 發事件的地方呼叫 [`Webhooks::emit`]，帶上「這件事的站內通知會給誰」；這裡挑出要收的 webhook、依各自的語言與格式
//! 組訊息、簽章（Standard Webhooks）、送出（失敗重試兩次）、記紀錄。連續失敗 [`PAUSE_AFTER`] 次就暫停並通知擁有者。
//! 隧道狀態（離線 / 恢復 / 降級）不走 emit：監控迴圈依每個 webhook 自己的延遲計時，再用 [`Webhooks::send_to`] 直接送。
//! Webhooks: personal ones (each person gets the notifications the web already gives them) and the admins'
//! site-wide ones (a curated set of important events). Event sources call [`Webhooks::emit`] with the audience
//! of the matching in-app notification; this module picks the webhooks that want it, renders the message in each
//! webhook's language and format, signs it (Standard Webhooks), sends it (two retries) and records the delivery.
//! After [`PAUSE_AFTER`] failures in a row a webhook is paused and its owner told. Tunnel status does not go
//! through `emit`: the monitor times it per webhook and calls [`Webhooks::send_to`].

pub mod catalog;
pub mod format;
pub mod keys;
pub mod tokens;
pub mod sign;
pub mod target;
pub mod text;

use crate::util::Locked;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sqlx::SqliteConnection;

pub use catalog::Kind;
use format::Format;
use text::Lang;

use crate::access_change::Actor;
use crate::cache::Cache;
use crate::config::Config;
use crate::db::{self, webhooks::WebhookRow, Db};
use crate::gateway::event_log::EventLog;
use crate::hub::Hub;
use crate::util::quoted;
use crate::vault::Vault;
use tokio_util::task::TaskTracker;

/// 連續失敗幾次就暫停。/ Consecutive failed deliveries before a webhook is paused.
pub const PAUSE_AFTER: i64 = 20;
/// 每個 webhook 一分鐘最多送幾則（超過的跳過，免得洗版或被對方限流）。/ Deliveries per webhook per minute.
pub const PER_MINUTE: usize = 30;
const TIMEOUT: Duration = Duration::from_secs(10);
/// 讀過的 webhook 放多久。/ How long the webhooks are kept once read.
const CACHE_TTL: Duration = Duration::from_secs(30);
/// 記錄裡留多少內容。/ How much of the body a delivery record keeps.
const BODY_KEPT: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct TunnelRef {
    pub id: i64,
    pub name: String,
    pub reverse_port: i64,
}

impl TunnelRef {
    pub fn of(t: &db::tunnels::Tunnel) -> Self {
        Self { id: t.id, name: t.host_friendly_name.clone(), reverse_port: t.reverse_port }
    }
}

/// 一件要通知的事。`audience` = 個人 webhook 能收的人（就是同一件事站內通知的對象）。
/// One event. `audience` = whose personal webhooks may get it (the in-app notification's audience).
#[derive(Debug, Clone)]
pub struct Event {
    pub kind: Kind,
    pub tunnel: Option<TunnelRef>,
    pub audience: Vec<i64>,
    pub data: Value,
    /// 網頁裡的路徑（`/tunnels/...`），有公開網址時變成訊息裡的連結。/ A web path, linked when the public URL is known.
    pub link: Option<String>,
}

impl Event {
    pub fn new(kind: Kind) -> Self {
        Self { kind, tunnel: None, audience: Vec::new(), data: json!({}), link: None }
    }
    /// 這件事的隧道；連結預設是那條隧道的 Logs（記著剛剛發生的事）。/ The tunnel; links default to its Logs.
    pub fn tunnel(self, t: &db::tunnels::Tunnel) -> Self {
        self.tunnel_ref(TunnelRef::of(t))
    }
    pub fn tunnel_ref(mut self, t: TunnelRef) -> Self {
        self.link.get_or_insert_with(|| format!("/tunnels/logs?tunnel={}", t.id));
        self.tunnel = Some(t);
        self
    }
    /// 收件人；`except` 拿掉（通常是做這件事的人）。/ Recipients, minus `except` (usually whoever did it).
    pub fn to(mut self, users: impl IntoIterator<Item = i64>, except: Option<i64>) -> Self {
        let mut v: Vec<i64> = users.into_iter().filter(|u| Some(*u) != except).collect();
        v.sort_unstable();
        v.dedup();
        self.audience = v;
        self
    }
    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
    pub fn link(mut self, path: impl Into<String>) -> Self {
        self.link = Some(path.into());
        self
    }

    /// 存進送出紀錄（重送用）。/ Stored with the delivery, for re-sending.
    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind.name(),
            "tunnel": self.tunnel.as_ref().map(|t| json!({ "id": t.id, "name": t.name, "reverse_port": t.reverse_port })),
            "data": self.data,
            "link": self.link,
        })
    }

    /// 從送出紀錄還原；`webhook.test` 與不認得的事件回 None。/ Back from a delivery record; None for tests and unknown events.
    pub fn from_json(v: &Value) -> Option<Self> {
        let kind = Kind::parse(v.get("kind")?.as_str()?)?;
        let tunnel = v.get("tunnel").filter(|t| t.is_object()).map(|t| TunnelRef {
            id: t["id"].as_i64().unwrap_or(0),
            name: t["name"].as_str().unwrap_or("").to_string(),
            reverse_port: t["reverse_port"].as_i64().unwrap_or(0),
        });
        Some(Self { kind, tunnel, audience: Vec::new(), data: v.get("data").cloned().unwrap_or(json!({})), link: v.get("link").and_then(Value::as_str).map(str::to_string) })
    }
}

/// 一個自訂 header。/ One custom header.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

pub const MAX_HEADERS: usize = 10;
const HEADER_VALUE_MAX: usize = 2048;
/// Telepy 自己設的、或會壞掉 HTTP 的 header 不能自訂。/ Headers Telepy sets itself, or that would break HTTP.
const RESERVED_HEADERS: &[&str] = &[
    "host",
    "content-type",
    "content-length",
    "content-encoding",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    "proxy-authorization",
    "proxy-connection",
    "user-agent",
    "webhook-id",
    "webhook-timestamp",
    "webhook-signature",
    "x-telepy-event",
];

/// 檢查自訂 header（純函式）：名稱是 HTTP token、不重複、不是保留的；值是可見的 ASCII。錯誤回一句說明。
/// Check custom headers (pure): names are HTTP tokens, unique and not reserved; values are visible ASCII.
pub fn validate_headers(list: &[Header]) -> Result<(), String> {
    if list.len() > MAX_HEADERS {
        return Err(format!("At most {MAX_HEADERS} custom headers."));
    }
    let mut seen: Vec<String> = Vec::new();
    for h in list {
        let name = h.name.trim();
        let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
        if name.is_empty() || name.len() > 64 || !name.chars().all(token) {
            return Err(format!("\"{name}\" is not a valid header name."));
        }
        let lower = name.to_ascii_lowercase();
        if RESERVED_HEADERS.contains(&lower.as_str()) {
            return Err(format!("{name} is set by Telepy and can't be changed."));
        }
        if seen.contains(&lower) {
            return Err(format!("{name} is listed twice."));
        }
        seen.push(lower);
        if h.value.is_empty() || h.value.len() > HEADER_VALUE_MAX || !h.value.chars().all(|c| c == '\t' || (' '..='~').contains(&c)) {
            return Err(format!("The value of {name} must be 1 to {HEADER_VALUE_MAX} printable ASCII characters."));
        }
    }
    Ok(())
}

/// 怎麼送：一般事件（有流量限制、重試、算連續失敗）、測試、或重送某一筆（都不重試、不算失敗）。
/// How to send: a normal event (rate limit, retries, failure count), a test, or a re-send (neither retries nor counts).
#[derive(Debug, Clone)]
pub enum How {
    Event,
    Test,
    Again { from: i64, message_id: String },
}

/// 發送端看到的 webhook。/ A webhook as the dispatcher sees it.
#[derive(Debug, Clone)]
pub struct Hook {
    pub row: WebhookRow,
    pub events: Vec<Kind>,
    pub tunnels: Vec<i64>,
    pub format: Format,
    pub lang: Lang,
    /// 退出這個 webhook 的隧道：(隧道, 誰退的)。只有「預設」的全站 webhook 會看。
    /// Tunnels opted out of this webhook: (tunnel, who). Only default site webhooks look at them.
    pub optouts: Vec<(i64, i64)>,
}

impl Hook {
    pub fn new(row: WebhookRow, tunnels: Vec<i64>) -> Self {
        let events = catalog::parse_list(&row.events);
        let format = Format::parse(&row.format).unwrap_or(Format::Auto);
        let lang = Lang::parse(&row.language).unwrap_or(Lang::En);
        Self { row, events, tunnels, format, lang, optouts: Vec::new() }
    }

    pub fn with_optouts(mut self, optouts: Vec<(i64, i64)>) -> Self {
        self.optouts = optouts;
        self
    }

    /// 這條隧道的事件要不要先查退出（預設的全站 webhook、而且有人退過這條）。
    /// Whether a tunnel's events need the opt-out check (a default site webhook somebody opted this tunnel out of).
    pub fn may_be_opted_out(&self, tunnel_id: i64) -> bool {
        self.row.is_site() && !self.row.is_enforced() && self.optouts.iter().any(|(t, _)| *t == tunnel_id)
    }

    pub fn wants(&self, kind: Kind) -> bool {
        self.events.contains(&kind) && if self.row.is_site() { kind.site() } else { kind.personal() }
    }

    pub fn covers_tunnel(&self, tunnel_id: i64) -> bool {
        self.row.all_tunnels || self.tunnels.contains(&tunnel_id)
    }

    /// 這件事是不是它要送的：這種事、這條通道的。/ Whether it sends this: this kind of event, about this tunnel.
    pub fn sends(&self, event: &Event) -> bool {
        self.wants(event.kind) && event.tunnel.as_ref().is_none_or(|t| !event.kind.about_tunnel() || self.covers_tunnel(t.id))
    }

    /// 狀態事件：這個 webhook 能收這條隧道的嗎（全站 = 每條；個人 = 擁有者看得到的）。
    /// Status events: whether this webhook may hear about a tunnel (site = any; personal = its owner can see it).
    pub fn receives_status_of(&self, tunnel_id: i64, viewers: &[i64]) -> bool {
        self.covers_tunnel(tunnel_id) && (self.row.is_site() || self.row.user_id.is_some_and(|u| viewers.contains(&u)))
    }
}

/// 一個 webhook 要不要收這件事（純函式）。/ Whether a webhook gets an event (pure).
pub fn matches(hook: &Hook, event: &Event, personal_on: bool) -> bool {
    let to_hear = || personal_on && hook.row.user_id.is_some_and(|owner| event.audience.contains(&owner));
    hook.row.enabled && hook.sends(event) && (hook.row.is_site() || to_hear())
}

/// 這條隧道是不是退出了這個 webhook（純函式）：預設的全站 webhook，而且退出的人裡有人**現在**還是這條隧道的
/// owner / ADMIN（`managers`）。強制的、個人的一律不算。回傳是誰退的。
/// Whether a tunnel is opted out of this webhook (pure): a default site webhook, and someone who opted it out is
/// **currently** one of the tunnel's managers (owner / ADMIN). Enforced and personal webhooks never are. Returns who.
pub fn opted_out(hook: &Hook, tunnel_id: i64, managers: &[i64]) -> Option<i64> {
    if !hook.row.is_site() || hook.row.is_enforced() {
        return None;
    }
    hook.optouts.iter().find(|(t, u)| *t == tunnel_id && managers.contains(u)).map(|(_, u)| *u)
}

/// 一次送出的結果。/ The outcome of one delivery.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub ok: bool,
    pub skipped: bool,
    pub status: Option<u16>,
    pub error: String,
    pub attempts: u32,
    pub duration_ms: u64,
}

impl Outcome {
    /// 沒送成，而且（還）沒有對方的回答。/ Not delivered, with no answer from the other side (yet).
    fn failed(error: impl Into<String>) -> Self {
        Self { ok: false, skipped: false, status: None, error: error.into(), attempts: 0, duration_ms: 0 }
    }
}

/// 送了一次的結果。/ What one try came to.
struct Tried {
    outcome: Outcome,
    body: String,
    /// 晚一點再試可能會成（連不上、逾時、408、429、5xx）。/ Trying again later may work (no connection, a timeout, 408, 429, 5xx).
    again: bool,
}

/// 輪到要送的時候卻不送。/ When its turn comes it is not sent.
#[derive(Debug, Clone, Copy)]
enum NotNow {
    /// webhook 關掉或刪掉了。/ The webhook was turned off or deleted.
    Off,
    /// 這件事不再是它要送的：不收這種事、不收這條通道的、這條通道退出了。/ This is no longer for it: not this kind of event, not this tunnel, or the tunnel was opted out.
    NotThis,
    /// 讀不到它現在的樣子。/ What it is now can't be read.
    Unread,
}

impl NotNow {
    fn why(self) -> &'static str {
        match self {
            Self::Off => "the webhook was turned off",
            Self::NotThis => "the webhook no longer sends this",
            Self::Unread => "the webhook could not be read",
        }
    }
}

enum Admit {
    Yes,
    /// 太多了：跳過，這一波第一次跳過要記一筆。/ Too many: skip, recording the first skip of the burst.
    SkipNote,
    Skip,
}

#[derive(Default)]
struct Flood {
    sent: VecDeque<Instant>,
    noted: bool,
}

pub struct Webhooks {
    db: Db,
    hub: Arc<Hub>,
    /// 稽核日誌（跟 gateway 共用同一份）。/ The audit log, shared with the gateway.
    events: Arc<EventLog>,
    vault: Vault,
    /// 用的當下算 base URL（PUBLIC_URL / 網站設定可能改過）。/ Read at use time: PUBLIC_URL or the site setting may change.
    config: Config,
    /// 只連公網位址（個人 webhook）。/ Public addresses only (personal webhooks).
    strict: reqwest::Client,
    /// 什麼都能連（全站 webhook、或管理員放行內網時）。/ Anything (site webhooks, or when private targets are allowed).
    open: reqwest::Client,
    cache: Cache<Vec<Hook>>,
    gate: tokio::sync::Semaphore,
    flood: Mutex<HashMap<i64, Flood>>,
    retries: Mutex<Vec<Duration>>,
    /// 推播通知：每件 `emit` 的事也推給收件人的裝置。/ Push notifications: every emitted event also goes to recipients' devices.
    push: Arc<crate::push::Push>,
    /// 背景派送（webhook 與推播共用）。/ Background dispatch, shared with push.
    tasks: TaskTracker,
}

fn client(strict: bool) -> anyhow::Result<reqwest::Client> {
    let b = reqwest::Client::builder().timeout(TIMEOUT).connect_timeout(Duration::from_secs(5)).redirect(reqwest::redirect::Policy::none()).user_agent("Telepy-Webhooks/1");
    let b = if strict { b.no_proxy().dns_resolver(Arc::new(target::PublicResolver)) } else { b };
    b.build().map_err(|e| anyhow::anyhow!("the webhook HTTP client cannot start: {e}"))
}

/// reqwest 的錯誤 → 一行說明（拿掉網址：網址裡常有 token），附上底層原因。
/// A reqwest error as one line, without the URL (URLs often carry tokens), with the underlying cause.
fn error_line(e: reqwest::Error) -> String {
    let timeout = e.is_timeout();
    let e = e.without_url();
    let mut parts = vec![e.to_string()];
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        let line = s.to_string();
        if !parts.contains(&line) {
            parts.push(line);
        }
        src = s.source();
    }
    if timeout {
        parts.push(format!("no answer within {} s", TIMEOUT.as_secs()));
    }
    parts.join(": ")
}

/// 稽核日誌怎麼稱呼一個全站的 webhook（網址裡常有 token，只說主機）。/ What the audit log calls a site-wide webhook (URLs often carry tokens, so only the host).
pub fn site_wide(row: &WebhookRow) -> String {
    format!("the site-wide webhook {} ({})", quoted(&row.name), target::host_of(&row.url))
}

fn clip_body(body: &[u8]) -> String {
    let s = String::from_utf8_lossy(body);
    match s.char_indices().nth(BODY_KEPT) {
        Some((i, _)) => format!("{}…", s.get(..i).unwrap_or_default()),
        None => s.into_owned(),
    }
}

impl Webhooks {
    pub fn new(config: &Config, db: Db, hub: Arc<Hub>, events: Arc<EventLog>) -> anyhow::Result<Self> {
        // 一開始就 close：關著的 tracker 照樣收新工作，`wait()` 在每次清空時結束（不必 reopen）。
        // Closed from the start: a closed tracker still takes tasks, and `wait()` ends whenever it is empty.
        let tasks = TaskTracker::new();
        tasks.close();
        let push = Arc::new(crate::push::Push::new(config, db.clone(), tasks.clone())?);
        Ok(Self {
            db,
            hub,
            events,
            vault: Vault::new(&config.secret_key),
            config: config.clone(),
            strict: client(true)?,
            open: client(false)?,
            cache: Cache::new(CACHE_TTL),
            gate: tokio::sync::Semaphore::new(16),
            flood: Mutex::new(HashMap::new()),
            retries: Mutex::new(vec![Duration::from_secs(10), Duration::from_secs(60)]),
            push,
            tasks,
        })
    }

    /// 等到背景派送全部跑完（webhook、推播，含重試）。測試用來證明「決定不送」：先讓事件發生，等這裡，再看收件端。
    /// 派送的子工作在父工作結束前就登記了，所以不會在「讀完 webhook、還沒送」之間誤判為閒置。
    /// Wait until every background dispatch (webhooks and push, retries included) has finished. Tests use it to prove
    /// a "not sent": make the event happen, wait here, then look at the receiver. Child tasks are registered before
    /// their parent ends, so there is no false idle between loading the hooks and sending.
    pub async fn idle(&self) {
        self.tasks.wait().await;
    }

    /// 推播通知（跟 webhook 共用同一份事件與收件人）。/ Push notifications (the same events and recipients as webhooks).
    pub fn push(&self) -> Arc<crate::push::Push> {
        self.push.clone()
    }

    /// 測試用：重試間隔。/ For tests: the retry delays.
    pub fn set_retry_delays(&self, delays: Vec<Duration>) {
        *self.retries.locked() = delays;
    }

    /// webhook 改了（提交之後叫）：下次重讀。/ Webhooks changed (called after the commit): read again next time.
    pub fn invalidate(&self) {
        self.cache.clear();
    }

    /// 現在會送的 webhook，讀過的放著一陣子（[`Cache`]）。/ The webhooks that deliver now; once read they are kept for a while ([`Cache`]).
    pub async fn hooks(&self) -> Arc<Vec<Hook>> {
        self.cache.read(async || self.read_hooks().await).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "webhooks: cannot load");
            Arc::default()
        })
    }

    /// 三張表在一個讀取交易裡讀：一個 webhook 的地址、它限定的通道和退出的人，說的是同一刻。/ The three tables are read in one read transaction: a webhook's address, the tunnels it is limited to and the opt-outs are of one moment.
    async fn read_hooks(&self) -> sqlx::Result<Vec<Hook>> {
        let mut tx = self.db.read.begin().await?;
        let rows = db::webhooks::active(&mut *tx).await?;
        let mut tunnels = db::webhooks::tunnel_map(&mut *tx).await?;
        let mut optouts = db::webhooks::optout_map(&mut *tx).await?;
        let hook = |row: WebhookRow| {
            let only = tunnels.remove(&row.id).unwrap_or_default();
            let out = optouts.remove(&row.id).unwrap_or_default().into_iter().map(|o| (o.tunnel_id, o.user_id)).collect();
            Hook::new(row, only).with_optouts(out)
        };
        Ok(rows.into_iter().map(hook).collect())
    }

    /// 訊息裡的連結。/ A link for messages.
    pub fn link(&self, path: &str) -> Option<String> {
        self.base_url().map(|b| format!("{b}{path}"))
    }

    /// PUBLIC_URL（環境變數或網站設定），否則 `https://SERVER_DOMAIN`。/ The public URL, else https://SERVER_DOMAIN.
    pub fn base_url(&self) -> Option<String> {
        let config = &self.config;
        config
            .public_base()
            .or_else(|| config.server_domain.as_ref().filter(|d| !d.is_empty() && *d != "localhost").map(|d| format!("https://{d}")))
            .map(|u| u.trim_end_matches('/').to_string())
    }

    /// 發一件事：背景挑出要收的 webhook 送出。/ Emit an event; matching webhooks get it in the background.
    pub fn emit(self: &Arc<Self>, event: Event) {
        // 推播：同一件事、同一份收件人。/ Push: the same event and recipients.
        self.push.event(&event);
        let me = self.clone();
        self.tasks.spawn(async move {
            let settings = match db::settings::get_solo(&me.db).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "webhooks: cannot read settings");
                    return;
                }
            };
            let hooks = me.hooks().await;
            for hook in hooks.iter().filter(|h| matches(h, &event, settings.notify_user_webhooks)) {
                me.send_to(hook.clone(), event.clone());
            }
        });
    }

    /// 直接送給一個 webhook（背景）；emit 與狀態告警都走這裡。/ Send to one webhook in the background; both emit and status alerts come through here.
    pub fn send_to(self: &Arc<Self>, hook: Hook, event: Event) {
        let me = self.clone();
        self.tasks.spawn(async move {
            me.deliver(&hook, &event, &How::Event).await;
        });
    }

    /// 這件事的通道是不是退出了這個 webhook：預設的全站 webhook，而且退出的人現在還是那條通道的 owner / ADMIN。
    /// Whether the event's tunnel is opted out of this webhook: a default site webhook, and who opted it out is an owner / ADMIN of the tunnel now.
    async fn left_out(&self, hook: &Hook, event: &Event) -> sqlx::Result<bool> {
        let Some(t) = event.tunnel.as_ref().filter(|t| event.kind.about_tunnel() && hook.may_be_opted_out(t.id)) else { return Ok(false) };
        let by = opted_out(hook, t.id, &db::webhooks::tunnel_managers(&self.db, t.id).await?);
        tracing::debug!(webhook = hook.row.id, tunnel = t.id, by, event = event.kind.name(), "webhook: looked at who opted the tunnel out");
        Ok(by.is_some())
    }

    async fn allow_private(&self, hook: &Hook) -> bool {
        hook.row.is_site() || db::settings::get_solo(&self.db).await.map(|s| s.notify_private_targets).unwrap_or(false)
    }

    /// 這個 webhook 現在的樣子。排過隊、等過下一次重試才送的，照送出那一刻的網址、標頭、格式與密鑰，不照等之前讀到的。一件事還要看現在是不是它要送的：網址可能跟它收哪些通道、哪些事一起換了，
    /// 新的那一頭不該收到不是要給它的。測試與重送是有人指名要送的，關著也送。
    /// The webhook as it is now. What waited for its turn, or for the next try, goes out by the URL, headers, format and secret of that moment, not by what was read before the wait. For an event
    /// it also has to be the webhook's to send now: the URL may have changed together with the tunnels and events it covers, and the new other end is not to get what isn't meant for it. Tests and
    /// re-sends were asked for by somebody and go out from a webhook that is off, too.
    async fn as_it_is_now(&self, hook: &Hook, event: &Event, how: &How) -> Result<Hook, NotNow> {
        let id = hook.row.id;
        let unread = |e: sqlx::Error| {
            tracing::warn!(webhook = id, error = %e, "webhooks: cannot read it again");
            NotNow::Unread
        };
        if !matches!(how, How::Event) {
            let row = db::webhooks::by_id(&self.db, id).await.map_err(unread)?.ok_or(NotNow::Off)?;
            return Ok(Hook::new(row, hook.tunnels.clone()));
        }
        let hooks = self.cache.read(async || self.read_hooks().await).await.map_err(unread)?;
        let now = hooks.iter().find(|h| h.row.id == id).ok_or(NotNow::Off)?;
        if !now.sends(event) || self.left_out(now, event).await.map_err(unread)? {
            return Err(NotNow::NotThis);
        }
        Ok(now.clone())
    }

    fn admit(&self, id: i64) -> Admit {
        let mut map = self.flood.locked();
        let f = map.entry(id).or_default();
        let now = Instant::now();
        while f.sent.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            f.sent.pop_front();
        }
        if f.sent.len() >= PER_MINUTE {
            if f.noted {
                Admit::Skip
            } else {
                f.noted = true;
                Admit::SkipNote
            }
        } else {
            f.noted = false;
            f.sent.push_back(now);
            Admit::Yes
        }
    }

    fn aad(id: i64) -> String {
        format!("telepy-webhook:{id}")
    }

    fn headers_aad(id: i64) -> String {
        format!("telepy-webhook-headers:{id}")
    }

    /// 自訂 header 密封後存起來（空的就清掉）。/ Seal and store the custom headers (empty clears them).
    pub async fn set_headers(&self, conn: &mut SqliteConnection, id: i64, headers: &[Header]) -> sqlx::Result<()> {
        let sealed = if headers.is_empty() { String::new() } else { self.vault.seal(&Self::headers_aad(id), &serde_json::to_vec(headers).unwrap_or_default()) };
        db::webhooks::set_headers(conn, id, &sealed).await
    }

    /// 解開自訂 header；解不開（換了 SECRET_KEY）回 None。/ Open the custom headers; None when SECRET_KEY changed.
    pub fn headers(&self, row: &WebhookRow) -> Option<Vec<Header>> {
        if row.headers.is_empty() {
            return Some(Vec::new());
        }
        let raw = self.vault.open(&Self::headers_aad(row.id), &row.headers)?;
        serde_json::from_slice(&raw).ok()
    }

    /// 簽章密鑰；還沒有就產生一把存起來。解不開（換了 SECRET_KEY）回 None。
    /// The signing secret, created on first use; None when it cannot be opened (SECRET_KEY changed).
    pub async fn secret(&self, row: &WebhookRow) -> Option<String> {
        let sealed = if row.secret.is_empty() {
            // `row` 可能是一陣子以前讀的：這中間有了一把的話用那一把，所以只有第一次會產生。/ `row` may have been read a while ago: one it got since is used, so only the first time makes one.
            let new = self.vault.seal(&Self::aad(row.id), sign::new_secret().as_bytes());
            let has = db::webhooks::first_secret(&self.db, row.id, &new).await.ok().flatten()?;
            self.invalidate();
            has
        } else {
            row.secret.clone()
        };
        self.vault.open(&Self::aad(row.id), &sealed).and_then(|b| String::from_utf8(b).ok())
    }

    /// 換一把新的簽章密鑰。/ Replace the signing secret.
    pub async fn rotate_secret(&self, conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<String>> {
        let secret = sign::new_secret();
        let kept = db::webhooks::set_secret(conn, id, &self.vault.seal(&Self::aad(id), secret.as_bytes())).await?;
        Ok(kept.then_some(secret))
    }

    /// 送一則並記錄。一般事件受流量限制、會重試、算進連續失敗；測試與重送都不會。
    /// Deliver one message and record it. Normal events are rate limited, retried and counted; tests and re-sends aren't.
    pub async fn deliver(&self, hook: &Hook, event: &Event, how: &How) -> Outcome {
        let _permit = self.gate.acquire().await;
        let hook = match self.as_it_is_now(hook, event, how).await {
            Ok(now) => now,
            Err(not) => return Outcome { skipped: true, ..Outcome::failed(format!("Not sent: {}.", not.why())) },
        };
        let row = &hook.row;
        let (test, from) = match how {
            How::Event => (false, None),
            How::Test => (true, None),
            How::Again { from, .. } => (false, Some(*from)),
        };
        let msg_id = match how {
            How::Again { message_id, .. } => message_id.clone(),
            _ => format!("msg_{}", crate::util::random_alnum(24)),
        };
        let event_json = if test { String::new() } else { event.to_json().to_string() };
        let skipped_msg = format!("More than {PER_MINUTE} events in a minute: skipped until it calms down.");
        let new_record = |status: &'static str| db::webhooks::NewDelivery {
            webhook_id: row.id,
            event: event.kind.name(),
            message_id: &msg_id,
            status,
            http_status: None,
            error: if status == "skipped" { &skipped_msg } else { "" },
            attempts: 0,
            duration_ms: 0,
            test,
            body: "",
            event_json: &event_json,
            redelivered_from: from,
        };
        if matches!(how, How::Event) {
            match self.admit(row.id) {
                Admit::Yes => {}
                admit => {
                    if matches!(admit, Admit::SkipNote) {
                        if let Err(e) = db::webhooks::insert_delivery(&self.db, &new_record("skipped")).await {
                            tracing::warn!(webhook = row.id, error = %e, "webhooks: cannot record a delivery");
                        }
                    }
                    return Outcome { skipped: true, ..Outcome::failed(skipped_msg) };
                }
            }
        }
        // 先記成「送出中」：重試還在等時重啟，至少留得下紀錄（啟動時改成失敗，可以重送）。
        // Recorded as sending first, so a restart during retries still leaves a record (failed at startup, re-sendable).
        let record_id = match db::webhooks::insert_delivery(&self.db, &new_record("sending")).await {
            Ok(id) => Some(id),
            Err(e) => {
                tracing::warn!(webhook = row.id, error = %e, "webhooks: cannot record a delivery");
                None
            }
        };
        let started = Instant::now();
        let Tried { outcome, body, .. } = self.attempt_all(&hook, event, how, &msg_id).await;
        let outcome = Outcome { duration_ms: started.elapsed().as_millis() as u64, ..outcome };
        if let Some(id) = record_id {
            let status = if outcome.ok { "ok" } else { "failed" };
            if let Err(e) = db::webhooks::finish_delivery(&self.db, id, status, outcome.status.map(i64::from), &outcome.error, i64::from(outcome.attempts), outcome.duration_ms as i64, &body).await {
                tracing::warn!(webhook = row.id, error = %e, "webhooks: cannot record a delivery");
            }
        }
        let counts = matches!(how, How::Event);
        let failures = db::webhooks::record_result(&self.db, row.id, outcome.ok, outcome.status.map(i64::from), &outcome.error, counts).await.unwrap_or(0);
        if outcome.ok {
            tracing::info!(webhook = row.id, event = event.kind.name(), "webhook delivered");
        } else {
            tracing::warn!(webhook = row.id, event = event.kind.name(), error = %outcome.error, "webhook delivery failed");
            if counts && failures >= PAUSE_AFTER {
                self.pause(row.id).await;
            }
        }
        outcome
    }

    /// 送出；事件失敗了就照間隔重試，每一次都照 webhook 那時候的樣子（[`Self::as_it_is_now`]）。回傳最後一次的結果與送出的內容（記錄用）。
    /// Send; an event that fails is tried again after each delay, every time by the webhook as it is then ([`Self::as_it_is_now`]). Returns what the last try came to and the body sent (for the
    /// record).
    async fn attempt_all(&self, hook: &Hook, event: &Event, how: &How, msg_id: &str) -> Tried {
        let at = crate::util::db_to_iso_utc_z(&crate::util::now_db());
        let delays: Vec<Duration> = if matches!(how, How::Event) { self.retries.locked().clone() } else { Vec::new() };
        let mut tried = self.attempt(hook, event, msg_id, &at).await;
        for wait in delays {
            if !tried.again {
                break;
            }
            let wait = if tried.outcome.status == Some(429) { wait.max(Duration::from_secs(1)) } else { wait };
            tokio::time::sleep(wait).await;
            let hook = match self.as_it_is_now(hook, event, how).await {
                Ok(now) => now,
                // 下一次再讀。/ The next one reads it again.
                Err(NotNow::Unread) => continue,
                Err(not) => {
                    tried.outcome.error.push_str(&format!("; not tried again: {}", not.why()));
                    break;
                }
            };
            let before = tried.outcome.attempts;
            tried = self.attempt(&hook, event, msg_id, &at).await;
            tried.outcome.attempts = tried.outcome.attempts.saturating_add(before);
        }
        tried
    }

    /// 送一次：照 `hook` 組出訊息就送。/ One try: the message is put together by `hook` and sent.
    async fn attempt(&self, hook: &Hook, event: &Event, msg_id: &str, at: &str) -> Tried {
        let unsent = |error: &str, body: String| Tried { outcome: Outcome::failed(error), body, again: false };
        let mut url = match target::parse(&hook.row.url) {
            Ok(u) => u,
            Err(p) => return unsent(p.message(), String::new()),
        };
        let format = hook.format.resolve(&url);
        let title = text::title(event.kind, hook.lang);
        let sentence = text::sentence(event.kind, hook.lang, event.tunnel.as_ref(), &event.data);
        let link = event.link.as_deref().and_then(|p| self.link(p));
        let server = self.base_url();
        let msg = format::Message {
            id: msg_id,
            kind: event.kind,
            at,
            title: &title,
            text: &sentence,
            server: server.as_deref(),
            link: link.as_deref(),
            link_label: hook.lang.open_label(),
            tunnel: event.tunnel.as_ref(),
            data: &event.data,
        };
        let rendered = format::render(format, &msg);
        let body = clip_body(&rendered.body);
        if !rendered.query.is_empty() {
            let mut q = url.query_pairs_mut();
            for (k, v) in &rendered.query {
                q.append_pair(k, v);
            }
        }
        let allow_private = self.allow_private(hook).await;
        if !allow_private && !target::literal_allowed(&url) {
            return unsent(target::Problem::Private.message(), body);
        }
        let client = if allow_private { &self.open } else { &self.strict };
        let Some(custom) = self.headers(&hook.row) else {
            return unsent("The custom headers can't be read any more (the server's SECRET_KEY changed). Enter them again.", body);
        };
        let secret = self.secret(&hook.row).await;
        let ts = chrono::Utc::now().timestamp();
        let mut req = client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, rendered.content_type)
            .header("webhook-id", msg_id)
            .header("webhook-timestamp", ts.to_string())
            .header("x-telepy-event", event.kind.name())
            .body(rendered.body.clone());
        for h in &custom {
            req = req.header(h.name.trim(), &h.value);
        }
        if let Some(sig) = secret.as_deref().and_then(|s| sign::signature(s, msg_id, ts, &rendered.body)) {
            req = req.header("webhook-signature", sig);
        }
        let (outcome, again) = match req.send().await {
            Ok(res) => {
                let (status, code) = (res.status(), res.status().as_u16());
                let error = match status {
                    s if s.is_success() => String::new(),
                    s if s.is_redirection() => format!("HTTP {code}: redirects are not followed; use the final URL"),
                    _ => format!("HTTP {code}"),
                };
                (Outcome { ok: status.is_success(), status: Some(code), ..Outcome::failed(error) }, code == 408 || code == 429 || code >= 500)
            }
            Err(e) => {
                let line = error_line(e);
                let private = line.contains("public address");
                (Outcome::failed(if private { target::Problem::Private.message().to_string() } else { line }), !private)
            }
        };
        Tried { outcome: Outcome { attempts: 1, ..outcome }, body, again }
    }

    /// 暫停並通知擁有者（全站的通知每個管理員）。/ Pause, and tell the owner (every admin for a site webhook).
    async fn pause(&self, id: i64) {
        // 日誌寫不進去也照樣暫停：這是 Telepy 自己做的，沒有人在那裡看到錯誤。/ Paused even when the log can't take its line: Telepy does it by itself, and nobody is there to see the error.
        let paused = self.events.take_back(async |change| {
            let paused = db::webhooks::pause(change.conn(), id, PAUSE_AFTER, "failing").await?;
            if let Some(row) = paused.as_ref().filter(|row| row.is_site()) {
                change.tell("webhook", None, &format!("{} paused {}: {PAUSE_AFTER} deliveries in a row failed", Actor::time(), site_wide(row))).await?;
            }
            Ok::<_, sqlx::Error>(paused)
        });
        let row = match paused.await {
            Ok(Some(row)) => row,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(webhook = id, error = %e, "webhooks: cannot pause");
                return;
            }
        };
        self.invalidate();
        tracing::warn!(webhook = row.id, failures = PAUSE_AFTER, "webhook paused after repeated failures");
        let users: Vec<i64> = if row.is_site() {
            sqlx::query_scalar("SELECT id FROM auth_user WHERE is_superuser = 1 AND is_active = 1").fetch_all(&self.db.read).await.unwrap_or_default()
        } else {
            row.user_id.into_iter().collect()
        };
        self.hub.notify_users(
            users,
            &json!({
                "action": "WEBHOOK-PAUSED",
                "webhook_id": row.id,
                "name": row.name,
                "scope": row.scope,
                "details": format!("Webhook \"{}\" was paused after {PAUSE_AFTER} failed deliveries in a row", row.name),
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(scope: &str, user_id: Option<i64>, events: &str, all_tunnels: bool) -> WebhookRow {
        WebhookRow {
            id: 1,
            user_id,
            scope: scope.into(),
            name: "x".into(),
            url: "https://example.com/h".into(),
            format: "auto".into(),
            language: "en".into(),
            events: events.into(),
            all_tunnels,
            delay: 60,
            secret: String::new(),
            enabled: true,
            paused_reason: String::new(),
            failures: 0,
            last_status: String::new(),
            last_at: None,
            last_code: None,
            last_error: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            headers: String::new(),
            mode: "default".into(),
        }
    }

    fn tunnel(id: i64) -> TunnelRef {
        TunnelRef { id, name: format!("t{id}"), reverse_port: 1000 + id }
    }

    fn ev(kind: Kind, tunnel_id: Option<i64>, audience: &[i64]) -> Event {
        let mut e = Event::new(kind).to(audience.iter().copied(), None);
        e.tunnel = tunnel_id.map(tunnel);
        e
    }

    #[test]
    fn personal_hooks_follow_the_audience() {
        let mine = Hook::new(row("user", Some(7), "share.received,tunnel.ip_changed", true), vec![]);
        assert!(matches(&mine, &ev(Kind::ShareReceived, Some(1), &[7]), true));
        assert!(!matches(&mine, &ev(Kind::ShareReceived, Some(1), &[8]), true), "not in the audience");
        assert!(!matches(&mine, &ev(Kind::ShareEnded, Some(1), &[7]), true), "not subscribed");
        assert!(!matches(&mine, &ev(Kind::ShareReceived, Some(1), &[7]), false), "personal webhooks switched off by the admin");
    }

    #[test]
    fn site_hooks_ignore_the_audience_but_only_take_site_events() {
        let site = Hook::new(row("site", None, "tunnel.ip_changed,share.received,user.created", true), vec![]);
        assert!(matches(&site, &ev(Kind::TunnelIpChanged, Some(3), &[]), false), "site webhooks don't depend on the personal switch");
        assert!(matches(&site, &ev(Kind::UserCreated, None, &[]), true));
        assert!(!matches(&site, &ev(Kind::ShareReceived, Some(3), &[1]), true), "not a site event even if stored");
    }

    #[test]
    fn tunnel_filter_applies_to_tunnel_events_only() {
        let limited = Hook::new(row("user", Some(7), "tunnel.ip_changed,account.sign_in", false), vec![2]);
        assert!(matches(&limited, &ev(Kind::TunnelIpChanged, Some(2), &[7]), true));
        assert!(!matches(&limited, &ev(Kind::TunnelIpChanged, Some(3), &[7]), true));
        assert!(matches(&limited, &ev(Kind::AccountSignIn, None, &[7]), true), "account events have no tunnel");
    }

    #[test]
    fn disabled_hooks_get_nothing() {
        let mut r = row("user", Some(7), "share.received", true);
        r.enabled = false;
        assert!(!matches(&Hook::new(r, vec![]), &ev(Kind::ShareReceived, Some(1), &[7]), true));
    }

    #[test]
    fn status_receivers() {
        let personal = Hook::new(row("user", Some(7), "tunnel.offline", true), vec![]);
        assert!(personal.receives_status_of(1, &[3, 7]));
        assert!(!personal.receives_status_of(1, &[3]), "owner can no longer see it");
        let site = Hook::new(row("site", None, "tunnel.offline", false), vec![5]);
        assert!(site.receives_status_of(5, &[]));
        assert!(!site.receives_status_of(6, &[]));
    }

    #[test]
    fn opt_outs_count_only_for_default_site_hooks_and_current_managers() {
        let site = Hook::new(row("site", None, "tunnel.offline", true), vec![]).with_optouts(vec![(5, 7), (6, 8)]);
        assert!(site.may_be_opted_out(5));
        assert!(!site.may_be_opted_out(9), "nobody opted tunnel 9 out");
        assert_eq!(opted_out(&site, 5, &[7, 3]), Some(7), "alice still manages tunnel 5");
        assert_eq!(opted_out(&site, 5, &[3]), None, "alice lost ADMIN: her opt-out stops counting");
        assert_eq!(opted_out(&site, 6, &[8]), Some(8));
        let mut enforced = row("site", None, "tunnel.offline", true);
        enforced.mode = "enforced".into();
        let enforced = Hook::new(enforced, vec![]).with_optouts(vec![(5, 7)]);
        assert!(!enforced.may_be_opted_out(5));
        assert_eq!(opted_out(&enforced, 5, &[7]), None, "enforced webhooks ignore opt-outs");
        let personal = Hook::new(row("user", Some(7), "tunnel.offline", true), vec![]).with_optouts(vec![(5, 7)]);
        assert_eq!(opted_out(&personal, 5, &[7]), None, "personal webhooks have no opt-outs");
    }

    #[test]
    fn custom_headers_are_checked() {
        let h = |n: &str, v: &str| Header { name: n.into(), value: v.into() };
        assert!(validate_headers(&[h("Authorization", "Bearer abc"), h("X-Team", "ops")]).is_ok());
        assert!(validate_headers(&[h("bad name", "x")]).is_err(), "space in the name");
        assert!(validate_headers(&[h("Content-Type", "text/plain")]).is_err(), "set by Telepy");
        assert!(validate_headers(&[h("webhook-signature", "v1,x")]).is_err(), "would forge the signature");
        assert!(validate_headers(&[h("X-A", "1"), h("x-a", "2")]).is_err(), "listed twice");
        assert!(validate_headers(&[h("X-A", "line\r\nInjected: yes")]).is_err(), "no CR / LF");
        assert!(validate_headers(&[h("X-A", "")]).is_err(), "empty value");
        assert!(validate_headers(&[h("X-A", "中文")]).is_err(), "ASCII only");
        assert!(validate_headers(&(0..11).map(|i| h(&format!("X-{i}"), "1")).collect::<Vec<_>>()).is_err(), "too many");
    }

    #[test]
    fn events_round_trip_through_delivery_records() {
        let e = Event::new(Kind::TunnelIpChanged).tunnel_ref(tunnel(4)).data(json!({"ip": "203.0.113.9"}));
        let back = Event::from_json(&e.to_json()).unwrap();
        assert_eq!((back.kind, back.tunnel, back.data, back.link), (e.kind, e.tunnel.clone(), e.data.clone(), e.link.clone()));
        assert!(Event::from_json(&Event::new(Kind::Test).to_json()).is_none(), "tests are not re-sent");
        assert!(Event::from_json(&json!({"kind": "nope"})).is_none());
        let no_tunnel = Event::from_json(&Event::new(Kind::AccountSignIn).to_json()).unwrap();
        assert!(no_tunnel.tunnel.is_none());
    }

    #[test]
    fn event_builder_drops_the_actor() {
        let e = Event::new(Kind::SessionStarted).to([3, 1, 3, 2], Some(2));
        assert_eq!(e.audience, vec![1, 3]);
    }
}
