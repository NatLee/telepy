//! Remote browser（KasmVNC）session 服務（authorized_keys/remote_browser_service.py）。
//! SOCKS 代理在行程內（`ssh::socks`：連線池那條裝置連線上的 direct-tcpip channel），不再 spawn `ssh -D`。
//! 單一 process → session 與代理同在記憶體；另存一張小表供重啟後回收 kasm 側孤兒。
//! Remote-browser session service: in-process SOCKS over the shared device connection, kasm session-manager.

pub mod kasm;

use crate::util::Locked;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::config::Config;
use crate::db::{self, Db};
use crate::ssh::socks::SocksProxy;
use crate::state::AppState;
use crate::util::now_db;
use kasm::KasmClient;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// 帶 code 的失敗（前端對應 i18n，例如 device_offline）。
    #[error("{message}")]
    Coded { message: String, code: &'static str },
    #[error("{0}")]
    Other(String),
}

pub struct Session {
    pub id: String,
    pub server_id: i64,
    /// 開這個 session 的人：只有他能接上畫面、開分頁、保活、停止（session id 不是通行證）。
    /// Who started it: only they may attach, open tabs, keep it alive or stop it (the session id is not a pass).
    pub user_id: i64,
    /// 這個 session 用的裝置帳號。/ The device account this session uses.
    pub username: String,
    pub proxy_port: u16,
    pub ws_port: Option<u16>,
    pub kasm_session_id: Option<String>,
    /// 開始時要打開的網址的 `主機:port`（稽核事件用；不記路徑與查詢字串）。/ The start URL's `host:port` (for the audit event; no path or query).
    pub start_target: Option<String>,
    proxy: Mutex<Option<SocksProxy>>,
    last_seen: std::sync::Mutex<Instant>,
}

pub struct RemoteBrowser {
    sessions: DashMap<String, Arc<Session>>,
    kasm: KasmClient,
}

/// 開始時導向網址的時限（Chromium 剛啟動，DevTools 可能還要幾秒）。/ How long the start page may take (Chromium is just starting).
const START_NAVIGATE_TIMEOUT: Duration = Duration::from_secs(30);
/// 開新分頁的時限。/ How long opening a new tab may take.
const OPEN_TAB_TIMEOUT: Duration = Duration::from_secs(15);

/// 網址的 `主機:port`（沒寫 port 就是那個 scheme 的預設）：稽核只記這段，路徑和查詢字串常帶 token。
/// The URL's `host:port` (the scheme's default port when none is given): audits keep only this, since paths and
/// queries often carry tokens.
pub fn url_target(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?;
    let port = u.port_or_known_default()?;
    // IPv6 的 host_str 已經帶中括號。/ An IPv6 host_str already has its brackets.
    Some(format!("{host}:{port}"))
}

/// 沒有明確設定時 KasmVNC 那組 Basic Auth 的預設密碼（映像檔 build 時寫進去的；公開的字串）。
/// The default KasmVNC basic-auth password when nothing is set (written into the image at build time; a public string).
pub const DEFAULT_KASM_PASSWORD: &str = "telepyvnc";

/// 從 `INTERNAL_API_TOKEN` 導出 KasmVNC 的密碼：`sha256("telepy-kasmvnc:" + token)` 的前 32 個十六進位字。後端與
/// kasm-browser 的 session manager 用同一條式子（`session_manager.py` `derive_vnc_password`），所以兩邊本來就共用的那個
/// token 是隨機的，這組密碼也就是秘密，不必再設一個變數。
/// The KasmVNC password derived from `INTERNAL_API_TOKEN`: the first 32 hex characters of
/// `sha256("telepy-kasmvnc:" + token)`. The backend and the session manager use the same formula, so when the token
/// they already share is random this password is a secret too, without another variable to set.
pub fn derive_kasm_password(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("telepy-kasmvnc:{token}").as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect::<String>().get(..32).unwrap_or_default().to_string()
}

/// 後端連每個 session 的 KasmVNC 用哪個密碼：明確設了 `KASM_WS_PASSWORD` 就用它；否則有 `INTERNAL_API_TOKEN` 就導出；
/// 兩個都沒有才是 build 時的預設值。純函式，跟 `session_manager.py` 的 `vnc_password` 同一個順序。
/// Which password the backend sends to a session's KasmVNC: an explicit `KASM_WS_PASSWORD`, else the one derived from
/// `INTERNAL_API_TOKEN`, else the build-time default. Pure; the same order as the session manager's `vnc_password`.
pub fn kasm_password(explicit: Option<&str>, token: &str) -> String {
    match explicit.filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if !token.is_empty() => derive_kasm_password(token),
        None => DEFAULT_KASM_PASSWORD.to_string(),
    }
}

/// 解析度 `寬x高`（各 3–5 位數、不以 0 開頭）。跟 kasm-browser 的 `session_manager.py` `GEOMETRY_RE` 同一個樣子：值會進
/// Xkasmvnc 的命令列。/ `WIDTHxHEIGHT` (3–5 digits each, no leading zero), the same shape as the session manager's
/// `GEOMETRY_RE`: the value reaches Xkasmvnc's command line.
pub fn valid_geometry(s: &str) -> bool {
    let side = |p: &str| (3..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) && !p.starts_with('0');
    s.split_once('x').is_some_and(|(w, h)| side(w) && side(h))
}

/// 遠端瀏覽器桌面大小上限（長邊）的預設值；網站設定 `remote_browser_max_resolution`。
/// The default limit for the remote browser's desktop (longer side); the site setting `remote_browser_max_resolution`.
pub const DEFAULT_MAX_RESOLUTION: u32 = 3840;

/// 網站設定存的上限，夾在合理範圍。/ The stored limit, kept within range.
pub fn max_resolution(settings: &crate::db::settings::SiteSettings) -> u32 {
    settings.remote_browser_max_resolution.clamp(640, 16384) as u32
}

/// 起始解析度（`寬x高`）也不超過上限。/ The starting geometry stays within the limit too.
pub fn geometry_within(geometry: &str, max: u32) -> String {
    let parsed = geometry.split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
    match parsed {
        Some((w, h)) if w.max(h) > max => {
            let (w, h) = crate::desktop::clamp_size(w, h, max);
            format!("{w}x{h}")
        }
        _ => geometry.to_string(),
    }
}

/// RFB 的 SetDesktopSize（瀏覽器 → 顯示伺服器，type 251）：`[251, pad, 寬 u16, 高 u16, 螢幕數 u8, pad]` 加上每個螢幕
/// 16 bytes `[id u32, x u16, y u16, 寬 u16, 高 u16, flags u32]`。
const SET_DESKTOP_SIZE: u8 = 251;

/// 瀏覽器要求改桌面大小時，把超過上限的要求**等比**縮回來（畫面是在 Telepy 伺服器上算的，4K 以上很吃 CPU）。
/// 回傳 `Some(改過的 frame)`；不是這種訊息、沒超過、或長度對不上，回 `None`（原樣轉送）。
/// KasmVNC 的網頁端每個訊息送一個 WebSocket frame，所以只看 frame 的第一個 byte；把這個訊息接在別的訊息後面、塞進
/// 同一個 frame 的自製 client 不會被縮（這是資源上的節制，不是存取控制：那個人本來就能開這個 session）。
/// When the browser asks for a new desktop size, scale a request above the limit back down keeping its shape (the
/// picture is rendered on the Telepy server, and 4K and up is heavy). `Some(rewritten frame)`, or `None` to forward
/// the frame untouched: another message, within the limit, or a length that does not add up. KasmVNC's web client
/// sends one message per WebSocket frame, so only the frame's first byte is looked at; a home-made client that
/// appends this message to another one in the same frame is not scaled (this is restraint on resources, not access
/// control: that person may open the session anyway).
pub fn clamp_set_desktop_size(frame: &[u8], max: u32) -> Option<Vec<u8>> {
    if frame.first() != Some(&SET_DESKTOP_SIZE) || frame.len() < 8 {
        return None;
    }
    let screens = usize::from(*frame.get(6)?);
    if frame.len() != screens.saturating_mul(16).saturating_add(8) {
        return None;
    }
    let u16_at = |i: usize| frame.get(i..i.saturating_add(2)).and_then(|b| b.try_into().ok()).map(u16::from_be_bytes).map_or(0, u32::from);
    let (w, h) = (u16_at(2), u16_at(4));
    if w.max(h) <= max {
        return None;
    }
    let (nw, nh) = crate::desktop::clamp_size(w, h, max);
    let (fx, fy) = (nw as f64 / w.max(1) as f64, nh as f64 / h.max(1) as f64);
    let mut out = frame.to_vec();
    let mut put = |i: usize, v: u32| {
        if let Some(slot) = out.get_mut(i..i.saturating_add(2)) {
            slot.copy_from_slice(&(v.min(u16::MAX as u32) as u16).to_be_bytes());
        }
    };
    put(2, nw);
    put(4, nh);
    for s in 0..screens {
        let at = s.saturating_mul(16).saturating_add(8);
        // 單一螢幕（一般情況）就是整個桌面；多螢幕的位置與大小一起縮。/ One screen is the whole desktop; several are scaled together.
        let (x, y, sw, sh) = (u16_at(at.saturating_add(4)), u16_at(at.saturating_add(6)), u16_at(at.saturating_add(8)), u16_at(at.saturating_add(10)));
        if screens == 1 && x == 0 && y == 0 {
            put(at.saturating_add(8), nw);
            put(at.saturating_add(10), nh);
        } else {
            put(at.saturating_add(4), (x as f64 * fx).round() as u32);
            put(at.saturating_add(6), (y as f64 * fy).round() as u32);
            put(at.saturating_add(8), ((sw as f64 * fx).round() as u32).max(1));
            put(at.saturating_add(10), ((sh as f64 * fy).round() as u32).max(1));
        }
    }
    Some(out)
}

/// 語言標籤（`zh-TW`、`en-US`、`zh-Hant-TW`…），跟 `session_manager.py` 的 `LANG_RE` 同一個樣子：值會進 chromium 的啟動指令。
/// A language tag, the same shape as the session manager's `LANG_RE`: the value reaches chromium's launch command.
pub fn valid_language(s: &str) -> bool {
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && rest.len() <= 3
        && rest.iter().all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// 首頁：http / https 網址，沒有空白與控制字元，最多 2048 字（跟 `session_manager.py` 的 `_safe_homepage` 同一個樣子）。
/// kasm-browser 那邊還會再包一次 shell 引號；這裡是讓管理員存檔時就知道填錯了。
/// A homepage: an http / https URL without whitespace or control characters, at most 2048 characters (the same
/// shape as the session manager's `_safe_homepage`). The session manager shell-quotes it as well; this check tells
/// the administrator at save time.
pub fn valid_homepage(s: &str) -> bool {
    s.len() <= 2048
        && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        && url::Url::parse(s).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
}

impl RemoteBrowser {
    pub fn new(config: &Config, http: reqwest::Client) -> Self {
        Self { sessions: DashMap::new(), kasm: KasmClient::new(http, &config.kasm_api, &config.internal_api_token) }
    }

    /// 這個人自己開的 session；別人的跟不存在的一樣（回 None）。/ A session this person started; someone else's is as good as missing.
    pub fn get_own(&self, id: &str, user_id: i64) -> Option<Arc<Session>> {
        self.get(id).filter(|s| s.user_id == user_id)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.get(id).map(|s| s.clone())
    }

    pub fn count(&self) -> usize {
        self.sessions.len()
    }

    /// `start_remote_browser`：借一條裝置連線、開行程內 SOCKS（含重試）→ kasm session → 記錄。
    /// 回 `{"session_id","ws_path"}`。
    pub async fn start(&self, state: &AppState, user_id: i64, username: &str, dev: crate::ports::Device, clipboard: crate::desktop::Clipboard) -> Result<Value, StartError> {
        self.start_observed(state, user_id, username, dev, None, clipboard, |_, _, _| {}).await
    }

    /// [`start`]，每一步開始 / 結束時呼叫 `on(step, state, extra)`：`proxy`（經裝置 SSH 開 SOCKS；`attempt` / `attempts` /
    /// `secs`）→ `browser`（kasm 開 Chromium；`secs`），state = active / done / failed。網頁的開始畫面靠它一步步顯示。
    /// [`start`], calling `on(step, state, extra)` as each step starts and ends: `proxy` (the SOCKS proxy through the
    /// device's SSH; `attempt` / `attempts` / `secs`) → `browser` (Chromium in kasm; `secs`); state = active / done / failed.
    ///
    /// `url`（已經過 [`crate::ai::browser::normalize_url`]）：Chromium 先開空白頁，再經 CDP 導向它——網址從不進
    /// session-manager 的 shell 指令列（首頁參數會經 `sh -c`）。導向在背景做，不拖慢開始。
    /// `url` (already through `normalize_url`): Chromium starts on a blank page and is then sent there over CDP — the URL
    /// never enters the session-manager's shell command line (the homepage goes through `sh -c`). Navigating happens in
    /// the background, so the start isn't slowed down.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_observed(&self, state: &AppState, user_id: i64, username: &str, dev: crate::ports::Device, url: Option<String>, clipboard: crate::desktop::Clipboard, on: impl Fn(&'static str, &'static str, Value)) -> Result<Value, StartError> {
        let (config, db) = (&state.config, &state.db);
        let (reverse_port, server_id) = (dev.port, dev.tunnel_id);
        let settings = db::settings::get_solo(db).await.map_err(|e| StartError::Other(e.to_string()))?;
        let max = settings.remote_browser_max_sessions;
        if max > 0 && self.count() as i64 >= max {
            return Err(StartError::Other(
                "The Proxy Browser has reached its maximum concurrent user limit. Please wait for someone to disconnect and try again.".into(),
            ));
        }
        let ssh_timeout = Duration::from_secs(settings.remote_browser_ssh_timeout.max(1) as u64);
        let attempts = settings.remote_browser_ssh_attempts.max(1);
        let offline = || crate::ws::device_offline(state, reverse_port);
        let say_offline = || {
            tracing::warn!(server_id, "SSH proxy: device offline (no tunnel)");
            on("proxy", "failed", json!({ "reason": "offline" }));
            StartError::Coded { message: "The device is offline.".into(), code: "device_offline" }
        };
        if offline() {
            return Err(say_offline());
        }
        // 代理只聽在通往瀏覽器容器的介面、只收它的位址（`ssh::socks::listen_for`）。找不到瀏覽器容器是伺服器這邊的問題，
        // 跟裝置無關：直接說清楚，不重試、也不退回「全部都收」。
        // The proxy listens only towards the browser container and takes only its address. Not finding that container is
        // a problem on the server, nothing to do with the device: say so at once, no retries, no fallback to "everyone".
        let listen = match tokio::time::timeout(Duration::from_secs(10), crate::ssh::socks::listen_for(&config.kasm_host)).await {
            Ok(Ok(l)) => l,
            Ok(Err(e)) => return Err(StartError::Other(format!("The remote browser service cannot be reached: {e:#}. Check that the kasm-browser container is running (KASM_BROWSER_HOST)."))),
            Err(_) => return Err(StartError::Other("The remote browser service cannot be reached: looking up the kasm-browser container timed out (KASM_BROWSER_HOST).".to_string())),
        };
        let mut proxy: Option<(SocksProxy, std::net::IpAddr)> = None;
        // 這條通道已經不擁有這個 port（換了號碼、被刪了）：說它換了，不說離線（#764）。/ The tunnel no longer owns the port
        // (renumbered, deleted): say it changed, not that it is offline (#764).
        let mut changed = false;
        for attempt in 1..=attempts {
            if offline() {
                return Err(say_offline());
            }
            on("proxy", "active", json!({ "attempt": attempt, "attempts": attempts, "secs": ssh_timeout.as_secs() }));
            tracing::info!(server_id, attempt, attempts, "Starting SSH proxy for target");
            let opened = tokio::time::timeout(ssh_timeout, async {
                let lease = state.pool.acquire(state, dev, username).await?;
                Ok::<_, anyhow::Error>((SocksProxy::start(state.clone(), lease, &listen).await?, listen.bind))
            })
            .await;
            match opened {
                Ok(Ok((p, at))) => {
                    proxy = Some((p, at));
                    break;
                }
                // 這個 port 換了主人：不重試（下一次會連到新主人的機器）。/ The port changed hands: no retry (the next
                // attempt would reach the new owner's machine).
                Ok(Err(e)) if crate::ssh::pool::superseded(&e) => {
                    tracing::warn!(server_id, attempt, attempts, error = format!("{e:#}"), "SSH proxy: the tunnel's device changed");
                    changed = true;
                    break;
                }
                Ok(Err(e)) => tracing::warn!(server_id, attempt, attempts, error = format!("{e:#}"), "SSH proxy attempt failed"),
                Err(_) => tracing::warn!(server_id, attempt, attempts, timeout = ?ssh_timeout, "SSH proxy attempt timed out"),
            }
        }
        let Some((proxy, proxy_at)) = proxy else {
            if changed {
                on("proxy", "failed", json!({ "reason": "changed" }));
                return Err(StartError::Coded { message: "The tunnel's port or device changed while the browser was starting; open it again.".into(), code: "device_changed" });
            }
            on("proxy", "failed", json!({ "reason": "timeout", "attempts": attempts }));
            return Err(StartError::Coded {
                message: format!("Failed to start SSH proxy for target {server_id} after {attempts} attempts (no SOCKS listener within {}s each — is the device online?).", ssh_timeout.as_secs()),
                code: "device_offline",
            });
        };
        let proxy_port = proxy.port;
        on("proxy", "done", json!({}));

        let session_id = uuid::Uuid::new_v4().to_string();
        let session = Arc::new(Session {
            id: session_id.clone(),
            server_id,
            user_id,
            username: username.to_string(),
            proxy_port,
            ws_port: None,
            kasm_session_id: None,
            start_target: url.as_deref().and_then(url_target),
            proxy: Mutex::new(Some(proxy)),
            last_seen: std::sync::Mutex::new(Instant::now()),
        });
        self.sessions.insert(session_id.clone(), session.clone());

        // 給瀏覽器的就是實際在聽的那個位址（不靠主機名稱解析到對的介面）。/ The browser gets the very address we listen on.
        let proxy_url = format!("socks5://{}", std::net::SocketAddr::new(proxy_at, proxy_port));
        let max_resolution = max_resolution(&settings);
        let geometry = geometry_within(if settings.remote_browser_geometry.is_empty() { "1280x720" } else { &settings.remote_browser_geometry }, max_resolution);
        let homepage = if url.is_some() { Some("about:blank") } else { (!settings.remote_browser_homepage.is_empty()).then_some(settings.remote_browser_homepage.as_str()) };
        let lang = (!settings.remote_browser_language.is_empty()).then_some(settings.remote_browser_language.as_str());
        let kasm_timeout = Duration::from_secs(settings.remote_browser_kasm_create_timeout.max(1) as u64);
        on("browser", "active", json!({ "secs": kasm_timeout.as_secs() }));
        let (kasm_id, ws_port) = match self.kasm.create_session(&proxy_url, &geometry, lang, homepage, clipboard.as_str(), kasm_timeout).await {
            Ok(v) => {
                on("browser", "done", json!({}));
                v
            }
            Err(e) => {
                on("browser", "failed", json!({}));
                self.stop(db, &session_id).await;
                return Err(StartError::Other(format!("Failed to create VNC browser session: {e}")));
            }
        };
        let session = Arc::new(Session {
            id: session_id.clone(),
            server_id,
            user_id,
            username: username.to_string(),
            proxy_port,
            ws_port: Some(ws_port),
            kasm_session_id: Some(kasm_id.clone()),
            start_target: session.start_target.clone(),
            proxy: Mutex::new(session.proxy.lock().await.take()),
            last_seen: std::sync::Mutex::new(Instant::now()),
        });
        self.sessions.insert(session_id.clone(), session);
        let _ = sqlx::query("INSERT OR REPLACE INTO telepy_remote_browser_session (session_id, server_id, kasm_session_id, ws_port, proxy_port, created_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&session_id)
            .bind(server_id)
            .bind(&kasm_id)
            .bind(ws_port as i64)
            .bind(proxy_port as i64)
            .bind(now_db())
            .execute(&db.write)
            .await;
        tracing::info!(session_id, ws_port, "Remote browser session ready");
        if let Some(u) = url {
            let (rb, sid) = (state.remote_browser.clone(), session_id.clone());
            tokio::spawn(async move {
                if let Err(e) = rb.cdp(&sid, json!({ "action": "navigate", "url": u }), START_NAVIGATE_TIMEOUT).await {
                    // Chromium 自己會顯示打不開的頁面；這裡只留紀錄。/ Chromium shows its own error page; just log it.
                    tracing::info!(session_id = sid, error = e, "remote browser: start page did not load");
                }
            });
        }
        // `clipboard`：這個 session 實際開放的方向（網站上限與個人選擇取窄的），前端照它開關剪貼簿。
        // `clipboard`: the direction this session really allows (the narrower of the site limit and the person's choice).
        // `max_resolution`：桌面大小的上限（長邊）。前端照它縮自己的要求，中繼也會縮（`clamp_set_desktop_size`）。
        // `max_resolution`: the desktop size limit (longer side). The page scales its own requests to it and the relay does too.
        Ok(json!({ "session_id": session_id, "ws_path": format!("/ws/remote-browser/{session_id}/"), "clipboard": clipboard.as_str(), "max_resolution": max_resolution }))
    }

    /// agent 的動作：經 session-manager 的 CDP 端點（見 `kasm::KasmClient::cdp`）；順便續命。
    /// An agent action through the session-manager's CDP endpoint; also keeps the session alive.
    pub async fn cdp(&self, id: &str, action: Value, timeout: Duration) -> Result<Value, String> {
        let Some(session) = self.get(id) else { return Err("the browser session is gone".into()) };
        let Some(kid) = session.kasm_session_id.as_deref() else { return Err("the browser session is not ready".into()) };
        *session.last_seen.locked() = Instant::now();
        self.kasm.cdp(kid, action, timeout).await.map_err(|e| e.0)
    }

    /// 在開著的 session 裡開一個新分頁到 `url`（已經過 `normalize_url`）。/ Open `url` in a new tab of an open session.
    pub async fn open_tab(&self, id: &str, url: &str) -> Result<Value, String> {
        self.cdp(id, json!({ "action": "new_tab", "url": url }), OPEN_TAB_TIMEOUT).await
    }

    /// `ping_remote_browser`：先做健康檢查（SOCKS 死 → 就地回收、回 false），再續命。
    pub async fn ping(&self, db: &Db, id: &str) -> bool {
        let Some(session) = self.get(id) else { return false };
        // 代理還在接連線、底下的裝置連線也還開著。/ The proxy still accepts and the device connection underneath is open.
        if !session.proxy.lock().await.as_ref().is_some_and(|p| p.alive()) {
            tracing::info!(id, port = session.proxy_port, "ping: session proxy is dead — reaping");
            self.stop(db, id).await;
            return false;
        }
        *session.last_seen.locked() = Instant::now();
        true
    }

    /// `stop_remote_browser`：收 kasm session、關代理（還 lease）、刪記錄。回「原本是否存在」。
    pub async fn stop(&self, db: &Db, id: &str) -> bool {
        let Some((_, session)) = self.sessions.remove(id) else {
            let _ = sqlx::query("DELETE FROM telepy_remote_browser_session WHERE session_id = ?").bind(id).execute(&db.write).await;
            return false;
        };
        if let Some(kid) = &session.kasm_session_id {
            self.kasm.stop_session(kid).await;
        }
        drop(session.proxy.lock().await.take());
        let _ = sqlx::query("DELETE FROM telepy_remote_browser_session WHERE session_id = ?").bind(id).execute(&db.write).await;
        true
    }

    /// 後端重啟：上一輪的 ssh 已隨 process 消失，kasm 側的 session 是孤兒 → 全部收掉。
    pub async fn cleanup_orphans(&self, db: &Db) {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as("SELECT session_id, kasm_session_id FROM telepy_remote_browser_session")
            .fetch_all(&db.read)
            .await
            .unwrap_or_default();
        for (sid, kid) in rows {
            tracing::info!(session_id = sid, "reaper: stopping orphaned remote-browser session from a previous run");
            if let Some(k) = kid {
                self.kasm.stop_session(&k).await;
            }
            let _ = sqlx::query("DELETE FROM telepy_remote_browser_session WHERE session_id = ?").bind(&sid).execute(&db.write).await;
        }
    }

    /// 每 10s：裝置連線已斷、或超過 idle_timeout+30s 沒有心跳 → 回收。
    pub async fn reap(&self, db: &Db) {
        let idle = (db::settings::get_solo(db).await.map(|s| s.remote_browser_session_idle_timeout).unwrap_or(60).max(0) as u64).saturating_add(30);
        let ids: Vec<String> = self.sessions.iter().map(|e| e.key().clone()).collect();
        for id in ids {
            let Some(session) = self.get(&id) else { continue };
            let dead = session.proxy.lock().await.as_ref().map(|p| !p.alive()).unwrap_or(true);
            let idle_for = session.last_seen.locked().elapsed();
            if dead || idle_for > Duration::from_secs(idle) {
                tracing::info!(id, dead, idle = ?idle_for, "reaper: stopping remote-browser session");
                self.stop(db, &id).await;
            }
        }
    }

    pub async fn run_reaper(self: Arc<Self>, db: Db) {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            self.reap(&db).await;
        }
    }
}

/// 這個人開遠端瀏覽器時剪貼簿能走哪個方向：網站的 `desktop_clipboard` 是上限、個人的是選擇，取窄的那個；讀不懂的值
/// 當作關閉。網頁面板與 MCP agent 開的瀏覽器都用這一個。
/// Which way the clipboard may go when this person opens a remote browser: the site's `desktop_clipboard` is the
/// ceiling, the person's the choice, the narrower wins; an unreadable value means off. The web panel and the browsers
/// MCP agents open both use this.
pub async fn clipboard_for(db: &crate::db::Db, user_id: i64) -> Result<crate::desktop::Clipboard, sqlx::Error> {
    let limit = crate::db::settings::get_solo(db).await?.desktop_clipboard;
    let saved = crate::db::users::settings_for(db, user_id).await?.map(|s| s.desktop_clipboard).unwrap_or_default();
    Ok(crate::desktop::Clipboard::effective(&limit, None, &saved).unwrap_or(crate::desktop::Clipboard::Off))
}

#[cfg(test)]
mod tests {
    /// SetDesktopSize 的 frame：一個螢幕 = 整個桌面（KasmVNC 的網頁端送的就是這樣）。
    fn set_desktop_size(w: u16, h: u16) -> Vec<u8> {
        let mut f = vec![251, 0];
        f.extend(w.to_be_bytes());
        f.extend(h.to_be_bytes());
        f.extend([1, 0]);
        f.extend(7u32.to_be_bytes());
        f.extend([0, 0, 0, 0]);
        f.extend(w.to_be_bytes());
        f.extend(h.to_be_bytes());
        f.extend(0u32.to_be_bytes());
        f
    }

    #[test]
    fn a_resize_above_the_limit_is_scaled_down_keeping_its_shape() {
        use super::clamp_set_desktop_size as clamp;
        assert_eq!(clamp(&set_desktop_size(1920, 1080), 3840), None, "within the limit: untouched");
        assert_eq!(clamp(&set_desktop_size(3840, 2160), 3840), None, "exactly the limit");
        assert_eq!(clamp(&set_desktop_size(5120, 2880), 3840), Some(set_desktop_size(3840, 2160)));
        assert_eq!(clamp(&set_desktop_size(3840, 2160), 2560), Some(set_desktop_size(2560, 1440)));
        assert_eq!(clamp(&set_desktop_size(1080, 3000), 2000), Some(set_desktop_size(720, 2000)), "a tall screen: the longer side is the height");
        // 別的訊息、長度對不上的 frame 原樣轉送。/ Other messages and frames whose length does not add up pass untouched.
        assert_eq!(clamp(&[4, 1, 0, 0, 0, 0, 0, 65], 640), None, "a key event");
        assert_eq!(clamp(&[251, 0, 0xff, 0xff], 640), None);
        let mut short = set_desktop_size(5120, 2880);
        short.pop();
        assert_eq!(clamp(&short, 3840), None);
        assert_eq!(clamp(&[], 3840), None);
        // 兩個並排的螢幕一起縮。/ Two screens side by side shrink together.
        let mut two = vec![251, 0];
        two.extend(7680u16.to_be_bytes());
        two.extend(2160u16.to_be_bytes());
        two.extend([2, 0]);
        for x in [0u16, 3840] {
            two.extend(1u32.to_be_bytes());
            two.extend(x.to_be_bytes());
            two.extend(0u16.to_be_bytes());
            two.extend(3840u16.to_be_bytes());
            two.extend(2160u16.to_be_bytes());
            two.extend(0u32.to_be_bytes());
        }
        let out = clamp(&two, 3840).expect("above the limit");
        let at = |i: usize| u16::from_be_bytes([out[i], out[i + 1]]);
        assert_eq!((at(2), at(4)), (3840, 1080));
        assert_eq!((at(8 + 4), at(8 + 8), at(8 + 10)), (0, 1920, 1080));
        assert_eq!((at(24 + 4), at(24 + 8), at(24 + 10)), (1920, 1920, 1080));
    }

    #[test]
    fn the_starting_geometry_stays_within_the_limit() {
        assert_eq!(super::geometry_within("1280x720", 3840), "1280x720");
        assert_eq!(super::geometry_within("5120x2880", 3840), "3840x2160");
        assert_eq!(super::geometry_within("not-a-size", 3840), "not-a-size", "left for the session manager's own check");
    }

    /// kasm-browser 那邊（Python）的同一組規則與範例 token：兩邊的字面值要一樣。
    /// The same rules and example token on the kasm-browser side (Python): the literals must match.
    #[test]
    fn the_session_manager_holds_the_same_shapes() {
        let py = include_str!("../../../../docker/kasm-browser/session_manager.py");
        assert!(py.contains(r#"GEOMETRY_RE = re.compile(r"^[1-9][0-9]{2,4}x[1-9][0-9]{2,4}$")"#));
        assert!(py.contains(r#"LANG_RE = re.compile(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8}){0,3}$")"#));
        assert!(py.contains(&format!("EXAMPLE_TOKEN = \"{}\"", crate::doctor::EXAMPLE_INTERNAL_API_TOKEN)));
        // 值進 `sh -c` 之前包引號。/ Values are shell-quoted before they reach `sh -c`.
        assert!(py.contains("homepage=shlex.quote(homepage)") && py.contains("lang=shlex.quote(lang)") && py.contains("proxy=shlex.quote(proxy)"));
    }

    #[test]
    fn the_kasmvnc_password_follows_the_internal_token_unless_one_is_set() {
        // 跟 kasm-browser 的單元測試同一個向量。/ The same vector as the kasm-browser unit test.
        assert_eq!(super::derive_kasm_password("probe"), "952b9557886ffbf24e0bd52dcf84595b");
        assert_ne!(super::derive_kasm_password("probe"), super::derive_kasm_password("probe2"));
        assert_eq!(super::kasm_password(Some("mine"), "probe"), "mine", "an explicit password wins");
        assert_eq!(super::kasm_password(None, "probe"), super::derive_kasm_password("probe"));
        assert_eq!(super::kasm_password(Some(""), "probe"), super::derive_kasm_password("probe"), "blank counts as unset");
        assert_eq!(super::kasm_password(None, ""), super::DEFAULT_KASM_PASSWORD, "no token: the build-time default");
        let py = include_str!("../../../../docker/kasm-browser/session_manager.py");
        assert!(py.contains(r#"hashlib.sha256(("telepy-kasmvnc:" + token).encode()).hexdigest()[:32]"#), "the same formula on the other side");
        assert!(py.contains(&format!("DEFAULT_VNC_PASSWORD = \"{}\"", super::DEFAULT_KASM_PASSWORD)));
    }

    #[test]
    fn settings_that_reach_a_command_line_have_a_fixed_shape() {
        for ok in ["1280x720", "1920x1080", "800x600", "3840x2160"] {
            assert!(super::valid_geometry(ok), "{ok}");
        }
        for bad in ["", "1280", "1280x", "x720", "0x0", "1280x720x24", "1280x720 -ac", "1280X720", "999999x1", "012x345", "1280x720;id"] {
            assert!(!super::valid_geometry(bad), "{bad}");
        }
        for ok in ["zh-TW", "en-US", "ja", "pt-BR", "zh-Hant-TW"] {
            assert!(super::valid_language(ok), "{ok}");
        }
        for bad in ["", "en US", "en;id", "$(id)", "-x", "en_US", "e", "english-US", "en-US-a-b-c"] {
            assert!(!super::valid_language(bad), "{bad}");
        }
        for ok in ["https://www.google.com", "http://intranet.local:8080/a?b=1&c=2", "https://例え.jp/"] {
            assert!(super::valid_homepage(ok), "{ok}");
        }
        for bad in ["", "google.com", "file:///etc/passwd", "chrome://inspect", "javascript:alert(1)", "https://a b", "https://a\nb", "about:blank", "https://"] {
            assert!(!super::valid_homepage(bad), "{bad}");
        }
    }

    use super::url_target;

    #[test]
    fn the_audit_keeps_only_host_and_port() {
        assert_eq!(url_target("http://192.168.1.10:8080/admin?token=secret").as_deref(), Some("192.168.1.10:8080"));
        assert_eq!(url_target("https://nas.local/").as_deref(), Some("nas.local:443"));
        assert_eq!(url_target("http://router/").as_deref(), Some("router:80"));
        assert_eq!(url_target("http://[fd00::1]:8006/").as_deref(), Some("[fd00::1]:8006"));
        assert_eq!(url_target("not a url"), None);
    }
}
