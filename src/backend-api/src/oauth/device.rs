//! 用代碼登入 CLI（OAuth 2.0 device authorization grant，RFC 8628）的進行中請求：純狀態機，時間由呼叫者傳入，所以能整個測。
//! HTTP 在 `api/oauth.rs`（`device_authorization`、token 端點的 device_code、網頁的 lookup / decide）。
//!
//! 一個請求：CLI 拿到 `device_code`（只有它知道，輪詢用）與 `user_code`（人在網頁上打的 8 個字母）。狀態只會往前走：
//! 等待 → 核可 / 拒絕 →（CLI 輪詢拿走）消失。核可與拿走都在同一把鎖裡做完，所以同一個核可不會換出兩個 grant，
//! 兩個分頁同時決定也只有一個算數。請求在記憶體裡、10 分鐘絕對期限：重啟就沒了，CLI 會說過期、再跑一次 `telepy login`。
//!
//! 網頁那一端先 lookup 拿到 `request_id`（綁在這個請求與查的那個帳號上，換人查就換一個），決定時要帶回來；打錯代碼
//! 按帳號與來源位址各自計數，超過就先擋一段時間。
//!
//! In-progress "sign in to the CLI with a code" requests (OAuth 2.0 device authorization grant, RFC 8628): a pure state
//! machine with the time passed in, so all of it is testable. HTTP lives in `api/oauth.rs`.
//!
//! The CLI gets a `device_code` (only it knows it; used to poll) and a `user_code` (8 letters the person types on the
//! web page). The state only moves forward: pending → approved / denied → gone (taken by the CLI's poll). Deciding and
//! taking happen under one lock, so one approval never yields two grants and of two tabs deciding at once only one
//! counts. Requests live in memory with an absolute 10-minute lifetime: a restart drops them, and the CLI says the
//! code expired and to run `telepy login` again.
//!
//! The web page looks a code up first and gets a `request_id` (bound to this request and the account that looked it
//! up; another account looking it up gets a new one), which the decision must carry back. Wrong codes are counted per
//! account and per source address, and too many block for a while.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rand::Rng;

use crate::util::TimeMath;

/// RFC 8628 的 grant type（token 端點與 metadata）。/ The RFC 8628 grant type.
pub const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// 人輸入代碼的網頁（前端）。/ The web page where the person types the code (frontend).
pub const PAGE: &str = "/oauth/device";
/// 用代碼登入拿不到的 scope（擁有者 2026-12-25）：代碼可能是別人傳來騙你核准的，核准頁也不知道那是哪一台電腦；分享出去的，
/// 撤銷這個登入之後還在別人手上。瀏覽器登入與 API token 照舊可以。
/// The scope a sign-in with a code can't get (owner, 2026-12-25): the code may be one somebody sent you to approve, the
/// page can't tell which computer it is for, and what was shared stays shared after the sign-in is revoked. The browser
/// sign-in and API tokens still can.
pub const WITHHELD_SCOPE: &str = crate::auth::api_tokens::SHARE;

/// 一個請求活多久（從開始算，絕對期限）。/ How long a request lives, from its start (absolute).
pub const LIFETIME: Duration = Duration::from_secs(600);
/// CLI 至少隔多久輪詢一次。/ The least time between two polls.
pub const INTERVAL: Duration = Duration::from_secs(5);
/// 輪詢太快（`slow_down`）時間隔加這麼多，之後一直算數（RFC 8628 §3.5）。/ Added to the interval on `slow_down`, for good.
pub const SLOW_DOWN_STEP: Duration = Duration::from_secs(5);
/// 網路延遲的寬容：早到這麼一點不算太快。/ Leeway for network jitter: arriving this little early is not too soon.
const POLL_LEEWAY: Duration = Duration::from_secs(1);
/// 代碼的字母：只有子音（拼不出字），沒有長得像數字的。/ Consonants only (no words), none that look like digits.
const ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";
pub const CODE_LEN: usize = 8;
/// 同時進行中的請求上限（全站）。/ Requests in progress at once, site-wide.
pub const MAX_PENDING: usize = 2000;
/// 一個來源位址在 [`START_WINDOW`] 內最多開始幾個請求。/ Requests one source address may start per [`START_WINDOW`].
pub const STARTS_PER_SOURCE: u32 = 30;
pub const START_WINDOW: Duration = Duration::from_secs(600);
/// 打錯代碼的上限（[`MISS_WINDOW`] 內）：每個帳號、每個來源位址。/ Wrong codes allowed per [`MISS_WINDOW`], per account / source.
pub const MISSES_PER_USER: u32 = 10;
pub const MISSES_PER_SOURCE: u32 = 30;
pub const MISS_WINDOW: Duration = Duration::from_secs(900);

/// 人打的代碼 → 標準形（8 個大寫字母）。大小寫、空白、連字號都不計較；字母表以外的字 = None。
/// A typed code → its canonical form (8 capital letters). Case, spaces and dashes don't matter; other characters = None.
pub fn normalize_user_code(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
    (s.len() == CODE_LEN && s.bytes().all(|b| ALPHABET.contains(&b))).then_some(s)
}

/// 給人看的樣子：`BCDF-GHJK`。/ How it is shown: `BCDF-GHJK`.
pub fn display_user_code(code: &str) -> String {
    match (code.get(..4), code.get(4..)) {
        (Some(a), Some(b)) if !b.is_empty() => format!("{a}-{b}"),
        _ => code.to_string(),
    }
}

fn new_user_code() -> String {
    let mut rng = rand::thread_rng();
    (0..CODE_LEN).filter_map(|_| ALPHABET.get(rng.gen_range(0..ALPHABET.len())).map(|b| char::from(*b))).collect()
}

/// 請求從哪裡來（CLI 那一端的位址與地點）。/ Where a request came from (the CLI's address and place).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    pub ip: Option<String>,
    pub place: Option<String>,
}

pub struct NewRequest {
    pub client_id: String,
    pub scopes: Vec<String>,
    pub resource: String,
    pub from: Origin,
    /// 限量用的來源鍵（`signin_limit::source_key`）。/ The rate-limit key of the source.
    pub source: String,
}

/// 人在網頁上核可的內容：等 CLI 輪詢時換成 grant。/ What the person approved; becomes a grant when the CLI polls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub user_id: i64,
    pub scope: String,
    pub tunnel_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Pending,
    Approved(Approval),
    Denied,
}

struct Request {
    client_id: String,
    scopes: Vec<String>,
    resource: String,
    from: Origin,
    user_code: String,
    created: Instant,
    created_at: DateTime<Utc>,
    next_poll: Instant,
    interval: Duration,
    /// 最後一個查過這個代碼的帳號與它拿到的 `request_id`。/ The last account that looked the code up, and its handle.
    handle: Option<(i64, String)>,
    state: State,
}

impl Request {
    fn expired(&self, now: Instant) -> bool {
        now >= self.created.plus(LIFETIME)
    }
}

/// 核可頁要顯示的。/ What the approval page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub request_id: String,
    pub user_code: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub resource: String,
    pub from: Origin,
    pub requested_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefused {
    /// 這個來源最近開始太多個。/ Too many from this source lately.
    TooMany,
    /// 全站進行中的滿了。/ Too many in progress site-wide.
    Full,
}

/// 網頁那一端的失敗。/ A failure on the web side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// 沒有這個代碼、過期、已決定、`request_id` 不對。/ Unknown, expired, decided, or the handle does not match.
    Invalid,
    /// 打錯太多次，先停一下。/ Too many wrong codes; wait.
    TooMany,
}

/// CLI 輪詢的結果（RFC 8628 §3.5）。/ What a poll gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    Pending,
    SlowDown,
    Denied,
    /// 過期、不存在（重啟後）或已經拿走。/ Expired, unknown (after a restart) or already taken.
    Expired,
    /// 發給別的 client 的。不消耗它。/ Issued to another client; nothing is consumed.
    WrongClient,
    Approved { approval: Approval, resource: String },
}

#[derive(Default)]
struct Inner {
    /// key = `device_code` 的 SHA-256（記憶體裡也不放原文）。/ Keyed by the device code's SHA-256.
    requests: HashMap<String, Request>,
    /// user_code → key。/ user_code → key.
    by_code: HashMap<String, String>,
    /// 來源 → (這一段的開始, 次數)。/ Source → (window start, count).
    starts: HashMap<String, (Instant, u32)>,
    /// `u:<id>` / `s:<source>` → (這一段的開始, 打錯次數)。/ Wrong codes per account / source.
    misses: HashMap<String, (Instant, u32)>,
}

fn count_in(map: &HashMap<String, (Instant, u32)>, key: &str, now: Instant, window: Duration) -> u32 {
    map.get(key).filter(|(start, _)| now < start.plus(window)).map_or(0, |(_, n)| *n)
}

fn bump(map: &mut HashMap<String, (Instant, u32)>, key: &str, now: Instant, window: Duration) {
    let entry = map.entry(key.to_string()).or_insert((now, 0));
    if now >= entry.0.plus(window) {
        *entry = (now, 0);
    }
    entry.1 = entry.1.saturating_add(1);
}

impl Inner {
    fn purge(&mut self, now: Instant) {
        self.requests.retain(|_, r| !r.expired(now));
        let live = &self.requests;
        self.by_code.retain(|_, key| live.contains_key(key));
        self.starts.retain(|_, (start, _)| now < start.plus(START_WINDOW));
        self.misses.retain(|_, (start, _)| now < start.plus(MISS_WINDOW));
    }

    fn blocked(&self, user_id: i64, source: &str, now: Instant) -> bool {
        count_in(&self.misses, &format!("u:{user_id}"), now, MISS_WINDOW) >= MISSES_PER_USER || count_in(&self.misses, &format!("s:{source}"), now, MISS_WINDOW) >= MISSES_PER_SOURCE
    }

    fn miss(&mut self, user_id: i64, source: &str, now: Instant) -> Miss {
        bump(&mut self.misses, &format!("u:{user_id}"), now, MISS_WINDOW);
        bump(&mut self.misses, &format!("s:{source}"), now, MISS_WINDOW);
        Miss::Invalid
    }

    /// 還在等待決定、代碼對得上的請求的 key。/ The key of a pending request with this code.
    fn pending_key(&self, code: Option<&str>) -> Option<String> {
        let key = self.by_code.get(code?)?;
        self.requests.get(key).filter(|r| r.state == State::Pending).map(|_| key.clone())
    }

    /// 決定前的檢查：等待中、`request_id` 是這個帳號拿到的那個。/ Before a decision: pending, and the handle is this account's.
    fn decidable(&mut self, now: Instant, user_id: i64, source: &str, raw_code: &str, request_id: &str) -> Result<String, Miss> {
        self.purge(now);
        if self.blocked(user_id, source, now) {
            return Err(Miss::TooMany);
        }
        let code = normalize_user_code(raw_code);
        let key = self.pending_key(code.as_deref()).filter(|k| {
            self.requests.get(k).and_then(|r| r.handle.as_ref()).is_some_and(|(uid, h)| *uid == user_id && crate::util::secrets_equal(h, request_id))
        });
        match key {
            Some(k) => Ok(k),
            None => Err(self.miss(user_id, source, now)),
        }
    }
}

/// 進行中的請求（`AppState` 裡一份）。/ The requests in progress (one in `AppState`).
#[derive(Default)]
pub struct DeviceRequests {
    inner: Mutex<Inner>,
    /// 這份的時鐘往前撥了多少毫秒（只有測試會撥：不必真的等輪詢間隔）。/ How far this store's clock was moved
    /// forward, in ms (tests only, so they need not wait out the poll interval).
    skew_ms: std::sync::atomic::AtomicU64,
}

impl DeviceRequests {
    pub fn new() -> Self {
        Self::default()
    }

    /// handler 用的「現在」。/ The "now" the handlers use.
    pub fn now(&self) -> Instant {
        Instant::now().plus(Duration::from_millis(self.skew_ms.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// 把時鐘往前撥（測試用）。/ Move the clock forward (for tests).
    pub fn skip(&self, by: Duration) {
        let ms = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
        // 只有測試在撥，不會同時撥：讀了再寫就好。/ Only tests move it, never two at once: read, then write.
        let now = self.skew_ms.load(std::sync::atomic::Ordering::Relaxed);
        self.skew_ms.store(now.saturating_add(ms), std::sync::atomic::Ordering::Relaxed);
    }

    /// 鎖住；別的執行緒拿著鎖 panic 過也照用（裡面只有計數與請求，沒有一半的寫入會壞掉的東西）。
    /// Lock; a panic elsewhere while holding it is ignored (counters and requests only, nothing half-written breaks).
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// CLI 開始一個請求 → (`device_code`, `user_code`)。/ The CLI starts a request → (device code, user code).
    pub fn start(&self, now: Instant, wall: DateTime<Utc>, new: NewRequest) -> Result<(String, String), StartRefused> {
        let mut inner = self.lock();
        inner.purge(now);
        if count_in(&inner.starts, &new.source, now, START_WINDOW) >= STARTS_PER_SOURCE {
            return Err(StartRefused::TooMany);
        }
        if inner.requests.len() >= MAX_PENDING {
            return Err(StartRefused::Full);
        }
        bump(&mut inner.starts, &new.source, now, START_WINDOW);
        // 撞到進行中的代碼就重抽（20^8 種，幾乎不會）。/ Draw again on a collision with one in progress (20^8 codes: rare).
        let user_code = std::iter::repeat_with(new_user_code).find(|c| !inner.by_code.contains_key(c)).unwrap_or_default();
        let device_code = super::random_token("tpdc_");
        let key = super::hash_token(&device_code);
        inner.by_code.insert(user_code.clone(), key.clone());
        inner.requests.insert(
            key,
            Request {
                client_id: new.client_id,
                scopes: new.scopes,
                resource: new.resource,
                from: new.from,
                user_code: user_code.clone(),
                created: now,
                created_at: wall,
                next_poll: now.plus(INTERVAL),
                interval: INTERVAL,
                handle: None,
                state: State::Pending,
            },
        );
        Ok((device_code, display_user_code(&user_code)))
    }

    /// 網頁：這個帳號打了一個代碼。對 → 給它一個新的 `request_id`（之前別人拿到的就不能用了）。
    /// The web page: this account typed a code. A match gets a fresh `request_id` (any earlier one stops working).
    pub fn lookup(&self, now: Instant, user_id: i64, source: &str, raw_code: &str) -> Result<View, Miss> {
        let mut inner = self.lock();
        inner.purge(now);
        if inner.blocked(user_id, source, now) {
            return Err(Miss::TooMany);
        }
        let code = normalize_user_code(raw_code);
        let Some(key) = inner.pending_key(code.as_deref()) else { return Err(inner.miss(user_id, source, now)) };
        let request_id = super::random_token("");
        let Some(r) = inner.requests.get_mut(&key) else { return Err(Miss::Invalid) };
        r.handle = Some((user_id, request_id.clone()));
        Ok(View {
            request_id,
            user_code: display_user_code(&r.user_code),
            client_id: r.client_id.clone(),
            scopes: r.scopes.clone(),
            resource: r.resource.clone(),
            from: r.from.clone(),
            requested_at: r.created_at,
            expires_at: r.created_at.plus(chrono::Duration::from_std(LIFETIME).unwrap_or_default()),
        })
    }

    /// 決定之前（驗證第二因素、查通道這些要花時間的事之前）先看一次還能不能決定 → 請求的 (client_id, 要的 scope)。
    /// Before deciding (and before the slow parts: step-up, tunnels) check it can still be decided → (client, scopes).
    pub fn check(&self, now: Instant, user_id: i64, source: &str, raw_code: &str, request_id: &str) -> Result<(String, Vec<String>), Miss> {
        let mut inner = self.lock();
        let key = inner.decidable(now, user_id, source, raw_code, request_id)?;
        inner.requests.get(&key).map(|r| (r.client_id.clone(), r.scopes.clone())).ok_or(Miss::Invalid)
    }

    /// 決定：`Some` = 核可，`None` = 拒絕。只有還在等待、`request_id` 對得上才算；兩個同時決定只有先到的算。
    /// Decide: `Some` approves, `None` denies. Only while pending and with the matching handle; of two at once, the first wins.
    pub fn decide(&self, now: Instant, user_id: i64, source: &str, raw_code: &str, request_id: &str, approval: Option<Approval>) -> Result<(), Miss> {
        let mut inner = self.lock();
        let key = inner.decidable(now, user_id, source, raw_code, request_id)?;
        let r = inner.requests.get_mut(&key).ok_or(Miss::Invalid)?;
        r.state = match approval {
            Some(a) => State::Approved(a),
            None => State::Denied,
        };
        Ok(())
    }

    /// CLI 輪詢（RFC 8628 §3.5）。核可的在這裡一次拿走（請求跟著消失），之後再問就是過期。
    /// The CLI polls. An approval is taken here once (the request goes with it); asking again afterwards = expired.
    pub fn poll(&self, now: Instant, device_code: &str, client_id: &str) -> Poll {
        let mut inner = self.lock();
        inner.purge(now);
        let key = super::hash_token(device_code);
        let Some(r) = inner.requests.get_mut(&key) else { return Poll::Expired };
        if r.client_id != client_id {
            return Poll::WrongClient;
        }
        if now.plus(POLL_LEEWAY) < r.next_poll {
            r.interval = r.interval.saturating_add(SLOW_DOWN_STEP);
            r.next_poll = now.plus(r.interval);
            return Poll::SlowDown;
        }
        r.next_poll = now.plus(r.interval);
        match r.state.clone() {
            State::Pending => Poll::Pending,
            State::Denied => {
                inner.remove(&key);
                Poll::Denied
            }
            State::Approved(approval) => {
                let resource = r.resource.clone();
                inner.remove(&key);
                Poll::Approved { approval, resource }
            }
        }
    }
}

impl Inner {
    fn remove(&mut self, key: &str) {
        if let Some(r) = self.requests.remove(key) {
            self.by_code.remove(&r.user_code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_request(source: &str) -> NewRequest {
        NewRequest { client_id: "cli".into(), scopes: vec!["tunnels:read".into()], resource: "https://t.example/mcp".into(), from: Origin::default(), source: source.into() }
    }

    fn approval() -> Approval {
        Approval { user_id: 7, scope: "tunnels:read".into(), tunnel_ids: None }
    }

    #[test]
    fn codes_are_typed_loosely_and_shown_with_a_dash() {
        for (typed, want) in [
            ("BCDF-GHJK", Some("BCDFGHJK")),
            ("bcdf ghjk", Some("BCDFGHJK")),
            (" b-c-d-f-g-h-j-k ", Some("BCDFGHJK")),
            ("BCDFGHJ", None),
            ("BCDFGHJKL", None),
            ("ABCDEFGH", None),
            ("BCDF-GHJ1", None),
            ("", None),
        ] {
            assert_eq!(normalize_user_code(typed).as_deref(), want, "{typed:?}");
        }
        assert_eq!(display_user_code("BCDFGHJK"), "BCDF-GHJK");
        let code = new_user_code();
        assert_eq!(normalize_user_code(&code).as_deref(), Some(code.as_str()), "a drawn code is always a valid one");
    }

    #[test]
    fn a_request_goes_pending_then_approved_and_is_taken_once() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        let (device, user) = store.start(t0, Utc::now(), new_request("1.2.3.4")).unwrap();
        assert!(device.starts_with("tpdc_") && user.len() == 9);
        // 等滿間隔才問：還在等。/ Polled after the interval: pending.
        assert_eq!(store.poll(t0.plus(INTERVAL), &device, "cli"), Poll::Pending);
        let view = store.lookup(t0.plus(INTERVAL), 7, "5.6.7.8", &user.to_lowercase()).unwrap();
        assert_eq!((view.user_code.as_str(), view.client_id.as_str()), (user.as_str(), "cli"));
        assert_eq!(store.check(t0.plus(INTERVAL), 7, "5.6.7.8", &user, &view.request_id).unwrap().0, "cli");
        store.decide(t0.plus(INTERVAL), 7, "5.6.7.8", &user, &view.request_id, Some(approval())).unwrap();
        // 已經決定：不能再決定、也查不到。/ Decided: no second decision, no lookup.
        assert_eq!(store.decide(t0.plus(INTERVAL), 7, "5.6.7.8", &user, &view.request_id, None), Err(Miss::Invalid));
        assert_eq!(store.lookup(t0.plus(INTERVAL), 7, "5.6.7.8", &user), Err(Miss::Invalid));
        // 發給別的 client：不消耗。/ Another client: nothing consumed.
        let t1 = t0.plus(INTERVAL.saturating_mul(2));
        assert_eq!(store.poll(t1, &device, "other"), Poll::WrongClient);
        assert_eq!(store.poll(t1, &device, "cli"), Poll::Approved { approval: approval(), resource: "https://t.example/mcp".into() });
        assert_eq!(store.poll(t1.plus(INTERVAL), &device, "cli"), Poll::Expired, "taken once");
    }

    #[test]
    fn a_denial_is_told_once_and_expiry_is_absolute() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        let (device, user) = store.start(t0, Utc::now(), new_request("s")).unwrap();
        let view = store.lookup(t0, 7, "s", &user).unwrap();
        store.decide(t0, 7, "s", &user, &view.request_id, None).unwrap();
        assert_eq!(store.poll(t0.plus(INTERVAL), &device, "cli"), Poll::Denied);
        assert_eq!(store.poll(t0.plus(INTERVAL.saturating_mul(2)), &device, "cli"), Poll::Expired);

        let (device, user) = store.start(t0, Utc::now(), new_request("s")).unwrap();
        // 一直在輪詢也不會延長。/ Polling never extends it.
        let mut t = t0;
        while t < t0.plus(LIFETIME) {
            t = t.plus(INTERVAL);
            let _ = store.poll(t, &device, "cli");
        }
        assert_eq!(store.poll(t0.plus(LIFETIME), &device, "cli"), Poll::Expired);
        assert_eq!(store.lookup(t0.plus(LIFETIME), 7, "s", &user), Err(Miss::Invalid));
    }

    #[test]
    fn polling_too_soon_slows_the_client_down_for_good() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        let (device, _) = store.start(t0, Utc::now(), new_request("s")).unwrap();
        assert_eq!(store.poll(t0.plus(Duration::from_secs(1)), &device, "cli"), Poll::SlowDown);
        // 間隔變 10 秒：5 秒後再問還是太快（再變 15 秒）；照新的間隔問就好，早到一點點不算。
        // The interval is now 10 s, so 5 s later is still too soon (now 15 s); keeping to it works, slightly early included.
        let t1 = t0.plus(Duration::from_secs(1));
        assert_eq!(store.poll(t1.plus(INTERVAL), &device, "cli"), Poll::SlowDown);
        let t2 = t1.plus(INTERVAL);
        assert_eq!(store.poll(t2.plus(Duration::from_secs(15)), &device, "cli"), Poll::Pending);
        let t3 = t2.plus(Duration::from_secs(15));
        assert_eq!(store.poll(t3.plus(Duration::from_millis(14_200)), &device, "cli"), Poll::Pending, "within the leeway");
    }

    #[test]
    fn the_handle_belongs_to_the_last_account_that_looked() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        let (_, user) = store.start(t0, Utc::now(), new_request("s")).unwrap();
        let mine = store.lookup(t0, 7, "s", &user).unwrap();
        let theirs = store.lookup(t0, 8, "s", &user).unwrap();
        assert_eq!(store.decide(t0, 7, "s", &user, &mine.request_id, Some(approval())), Err(Miss::Invalid), "superseded by another account's lookup");
        assert_eq!(store.decide(t0, 7, "s", &user, &theirs.request_id, Some(approval())), Err(Miss::Invalid), "someone else's handle");
        let other_code = if user == "BCDF-GHJK" { "BCDF-GHJL" } else { "BCDF-GHJK" };
        assert_eq!(store.check(t0, 8, "s", other_code, &theirs.request_id), Err(Miss::Invalid), "the code must match too");
        store.decide(t0, 8, "s", &user, &theirs.request_id, None).unwrap();
    }

    #[test]
    fn wrong_codes_block_per_account_and_per_source() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        let (_, user) = store.start(t0, Utc::now(), new_request("s")).unwrap();
        let wrong = if user == "BCDF-GHJK" { "BCDF-GHJL" } else { "BCDF-GHJK" };
        for _ in 0..MISSES_PER_USER {
            assert_eq!(store.lookup(t0, 7, "a", wrong), Err(Miss::Invalid));
        }
        assert_eq!(store.lookup(t0, 7, "b", &user), Err(Miss::TooMany), "the account is blocked, even with the right code");
        assert!(store.lookup(t0, 8, "a", &user).is_ok(), "another account on the same source is not, yet");
        // 擋的時間比請求活得久：之後開始的新請求就查得到。/ The block outlasts the request: a later one can be looked up.
        let t1 = t0.plus(MISS_WINDOW);
        let (_, later) = store.start(t1, Utc::now(), new_request("s")).unwrap();
        assert!(store.lookup(t1, 7, "b", &later).is_ok(), "the block ends with the window");
        // 同一個來源換很多帳號：來源也有上限。/ Many accounts from one source: the source has a cap too.
        let wrong = if later == "BCDF-GHJK" { "BCDF-GHJL" } else { "BCDF-GHJK" };
        for id in 0..MISSES_PER_SOURCE {
            let _ = store.lookup(t1, 100 + i64::from(id), "c", wrong);
        }
        assert_eq!(store.lookup(t1, 999, "c", &later), Err(Miss::TooMany));
    }

    #[test]
    fn starts_are_limited_per_source_and_in_total() {
        let store = DeviceRequests::new();
        let t0 = Instant::now();
        for _ in 0..STARTS_PER_SOURCE {
            store.start(t0, Utc::now(), new_request("busy")).unwrap();
        }
        assert_eq!(store.start(t0, Utc::now(), new_request("busy")).err(), Some(StartRefused::TooMany));
        assert!(store.start(t0, Utc::now(), new_request("other")).is_ok());
        assert!(store.start(t0.plus(START_WINDOW), Utc::now(), new_request("busy")).is_ok(), "a new window");
        let full = DeviceRequests::new();
        for i in 0..MAX_PENDING {
            full.start(t0, Utc::now(), new_request(&format!("s{i}"))).unwrap();
        }
        assert_eq!(full.start(t0, Utc::now(), new_request("late")).err(), Some(StartRefused::Full));
        assert!(full.start(t0.plus(LIFETIME), Utc::now(), new_request("late")).is_ok(), "expired ones make room");
    }
}
