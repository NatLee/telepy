//! 全域共享狀態（axum `State`）。單一 process，所以所有「跨 worker」的東西都只是 Arc 裡的欄位。
//! Shared application state; everything that used Redis for cross-worker sharing is a plain field here.

use std::ops::Deref;
use std::sync::Arc;

use crate::ai::AiSessions;
use crate::auth::google::GoogleVerifier;
use crate::auth::Jwt;
use crate::config::Config;
use crate::db::Db;
use crate::desktop::Desktop;
use crate::device_keys::DeviceKeys;
use crate::gateway::{Gateway, Withdrawn};
use crate::geoip::GeoIp;
use crate::oui::Oui;
use crate::vault::Vault;
use crate::hub::Hub;
use crate::join::JoinTickets;
use crate::lan::scan::LanScans;
use crate::mfa::MfaStores;
use crate::monitor::StatusState;
use crate::ports::Device;
use crate::presence::Presence;
use crate::remote_browser::RemoteBrowser;
use crate::ssh::host_keys::HostKeyPins;
use crate::ssh::pool::DevicePool;
use crate::tokens::TokenStores;

pub struct Inner {
    pub config: Config,
    pub db: Db,
    pub jwt: Jwt,
    pub hub: Arc<Hub>,
    pub tokens: TokenStores,
    pub google: GoogleVerifier,
    pub http: reqwest::Client,
    pub status: Arc<StatusState>,
    /// 誰正在用哪條隧道（記憶體）。/ Who is using which tunnel right now.
    pub presence: Arc<Presence>,
    /// 離線 GeoIP（沒有資料庫時只判斷位址範圍）。/ Offline GeoIP; scope only without databases.
    pub geoip: Arc<GeoIp>,
    /// 網卡廠商表（IEEE OUI）。/ NIC vendor table.
    pub oui: Arc<Oui>,
    /// 裝置端載體（`telepy-carrier`）的快取。/ The device carrier cache.
    pub carriers: Arc<crate::carriers::Carriers>,
    /// GeoIP 與廠商表的更新（每月自動、伺服器健康頁的面板）。/ Keeping the GeoIP and vendor data current.
    pub datasets: Arc<crate::datasets::Datasets>,
    /// 憑證庫的加解密（金鑰由 SECRET_KEY 衍生）。/ Credential vault cipher (key derived from SECRET_KEY).
    pub vault: Vault,
    pub gateway: Arc<Gateway>,
    pub remote_browser: Arc<RemoteBrowser>,
    /// 網頁內遠端桌面（RDP / VNC，經 guacd）的 session。/ In-browser remote desktop sessions (guacd).
    pub desktop: Arc<Desktop>,
    /// 網頁內 RustDesk（瀏覽器裡的 RustDesk 核心，後端只中繼）的 session。/ In-browser RustDesk sessions (relay only).
    pub rustdesk: Arc<crate::rustdesk::RustDesk>,
    /// 依「隧道 + OS 帳號」共用的裝置 SSH 連線（SFTP / 檔案管理）。
    pub pool: Arc<DevicePool>,
    /// 裝置 host key 釘選的快取。/ Cache of the devices' pinned host keys.
    pub host_keys: HostKeyPins,
    /// 每條隧道自己的服務金鑰（解開後的私鑰快取）。/ Per-tunnel service keys (decrypted private keys, cached).
    pub tunnel_keys: crate::ssh::tunnel_keys::TunnelKeys,
    /// AI（MCP）開的 SSH session。/ SSH sessions opened by AI agents over MCP.
    pub ai: AiSessions,
    /// 開著的裝置代理 session（`crate::proxy`）。/ The open device-proxy sessions.
    pub proxy: Arc<crate::proxy::ProxyHub>,
    /// 網頁登入 session 的撤銷快取與「最後使用」節流。/ Web session revocation cache and last-use throttle.
    pub sessions: crate::auth::sessions::SessionGuard,
    /// 兩步驟驗證的記憶體狀態。/ Two-factor in-memory state.
    pub mfa: MfaStores,
    /// 密碼登入失敗次數（帳號名稱 + IP，只在記憶體）。/ Failed password sign-ins per (account name, IP), memory only.
    pub signin_limits: Arc<crate::signin_limit::SignInLimits>,
    /// OIDC 單一登入：discovery / JWKS 快取，與進行中的登入、票券（只在記憶體）。
    /// OIDC sign-in: discovery / JWKS caches and pending sign-ins / tickets (memory only).
    pub oidc: crate::oidc::client::OidcClient,
    pub oidc_flows: crate::oidc::flow::Flows,
    /// 公司目錄一再要求、Telepy 一再拒絕的，哪些已經說過了。/ What the company directory keeps asking for in vain: which of it was told.
    pub refusals: crate::oidc::directory::Refusals,
    /// 公司目錄說的（推來的請求、經由它的登入）一次做一件，從看現在是什麼樣子到最後一個寫入（`scim::api::changing`、`api::oidc::sign_in`）。
    /// What a company directory says (a request it sends, a sign-in through it) is carried out one at a time, from the first look at how things
    /// are to the last write (`scim::api::changing`, `api::oidc::sign_in`).
    pub directory: tokio::sync::Mutex<()>,
    /// 區網掃描的進度 / 最近結果（每條隧道一筆）。/ LAN scan status per tunnel.
    pub lan_scans: LanScans,
    /// 區網主機的檔案 session（`lan::files`）。/ LAN host file sessions.
    pub lan_files: crate::lan::files::LanFileSessions,
    /// 裝置金鑰清單的同步狀態（kick / 鎖 / 重試）。/ Device key list sync state.
    pub device_keys: DeviceKeys,
    /// 一行指令加入裝置的票（記憶體）。/ One-command device join tickets (in memory).
    pub join: JoinTickets,
    /// 檔案管理的一次性下載連結（瀏覽器自己下載）。/ One-time download links for the file manager.
    pub downloads: crate::sftp::links::DownloadLinks,
    /// 進行中、有人跟著看做到哪的資料夾下載。/ Folder downloads under way whose progress is being followed.
    pub follows: Arc<crate::sftp::follow::Follows>,
    /// 剛取消的上傳。/ Uploads cancelled just now.
    pub cancelled_uploads: crate::uploads::Cancelled,
    /// 敏感隧道的 step-up（跟 gateway 共用）。/ Step-up confirmations (shared with the gateway).
    pub step_up: Arc<crate::step_up::StepUps>,
    /// 指令規則快取與等待中的核准。/ Command rule cache and pending approvals.
    pub commands: crate::command_rules::CommandRules,
    /// 改「誰能用哪條通道」一次只做一個。/ One change at a time to who may use which tunnel.
    pub access: crate::access_change::Gate,
    /// webhook 發送（跟 gateway 共用）。/ Webhook delivery (shared with the gateway).
    pub webhooks: Arc<crate::webhooks::Webhooks>,
    /// 推播通知（webhook 擁有，跟它共用事件）。/ Push notifications (owned by webhooks, sharing its events).
    pub push: Arc<crate::push::Push>,
    /// 開著的網頁終端機 shell（連著或斷線保留中）。/ Open web terminal shells, attached or detached.
    pub shells: crate::terminal_detach::Shells<crate::ws::terminal::Shell>,
    /// 裝置狀況：警示去重複與「立即重新整理」的頻率限制。/ Device facts: alert de-dup and the refresh rate limit.
    pub device_info: crate::device_info::DeviceInfoState,
    /// 功能權限（誰可以用哪些功能）的快取；gateway 擁有。/ Feature-permission cache, owned by the gateway.
    pub features: Arc<crate::features::Features>,
    /// 個人 API token 的查詢快取（撤銷時清掉）。/ Personal API token lookups (cleared on revoke).
    pub api_tokens: crate::auth::api_tokens::TokenCache,
    /// 委派 token 的呼叫紀錄（背景批次寫入）。/ The delegated-token call log (batch-written in the background).
    pub api_calls: crate::api_calls::ApiCalls,
    /// 狀態建立的時間（= 程序啟動），給伺服器狀態頁的 uptime。/ When the state was built (≈ process start), for uptime.
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub started: std::time::Instant,
}

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn new(config: Config, db: Db) -> anyhow::Result<Self> {
        // 狀態由內建 gateway 事件驅動餵入（永不過期）。/ Fed by the in-process gateway; never stale.
        let status = Arc::new(StatusState::default());
        let presence = Arc::new(Presence::default());
        let gateway = Arc::new(Gateway::new(config.clone(), db.clone(), status.clone(), presence.clone(), Arc::new(Hub::new()))?);
        gateway.start_records();
        Self::with_gateway(config, db, gateway, status, presence)
    }

    /// 沿用一個已經在跑的 gateway（測試改設定時用）。/ Reuse a running gateway (tests that reconfigure).
    pub fn with_gateway(config: Config, db: Db, gateway: Arc<Gateway>, status: Arc<StatusState>, presence: Arc<Presence>) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| anyhow::anyhow!("the HTTP client cannot start: {e}"))?;
        let jwt = Jwt::new(&config.secret_key);
        // 身分提供者不跟隨轉址（token 端點的轉址可能把 code 帶去別處）。/ No redirects towards identity providers.
        let oidc_http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| anyhow::anyhow!("the sign-in HTTP client cannot start: {e}"))?;
        let remote_browser = Arc::new(RemoteBrowser::new(&config, http.clone()));
        let desktop = Arc::new(Desktop::new(&config));
        let rustdesk = Arc::new(crate::rustdesk::RustDesk::new());
        // 通知 hub 跟 gateway 共用（gateway 會發 IP 變更警示）。/ The hub is shared with the gateway (IP-change alerts).
        let hub = gateway.hub();
        let step_up = gateway.step_ups();
        let webhooks = gateway.webhooks();
        let push = webhooks.push();
        let features = gateway.features();
        let carriers = Arc::new(crate::carriers::Carriers::new(&config, http.clone())?);
        db.audit.set_anchors_file(config.log_root.join(crate::db::audit_chain::ANCHORS_FILE));
        let datasets = Arc::new(crate::datasets::Datasets::new(config.geoip_dir.clone(), config.oui_dir.clone())?);
        Ok(Self(Arc::new(Inner {
            remote_browser,
            desktop,
            rustdesk,
            google: GoogleVerifier::new(http.clone()),
            jwt,
            hub,
            tokens: TokenStores::new(),
            http,
            status,
            // 跟 gateway 共用同一份（資料更新時兩邊一起換）。/ Shared with the gateway, so a data update reaches both.
            geoip: gateway.geoip(),
            oui: Arc::new(Oui::load(&config.oui_dir)),
            carriers,
            datasets,
            vault: Vault::new(&config.secret_key),
            presence,
            gateway,
            pool: Arc::new(DevicePool::default()),
            host_keys: HostKeyPins::default(),
            tunnel_keys: Default::default(),
            ai: AiSessions::default(),
            proxy: Default::default(),
            sessions: Default::default(),
            mfa: MfaStores::new(&config.secret_key),
            signin_limits: Default::default(),
            oidc: crate::oidc::client::OidcClient::new(oidc_http),
            oidc_flows: Default::default(),
            refusals: Default::default(),
            directory: Default::default(),
            lan_scans: LanScans::default(),
            lan_files: Default::default(),
            device_keys: DeviceKeys::default(),
            join: JoinTickets::default(),
            downloads: Default::default(),
            follows: Default::default(),
            cancelled_uploads: Default::default(),
            step_up,
            commands: Default::default(),
            access: Default::default(),
            webhooks,
            push,
            shells: Default::default(),
            device_info: Default::default(),
            features,
            api_tokens: Default::default(),
            api_calls: crate::api_calls::ApiCalls::new(db.clone()),
            started_at: chrono::Utc::now(),
            started: std::time::Instant::now(),
            config,
            db,
        })))
    }

    /// 一條通道的目的地從 `before` 變成 `after`（None = 沒有這條通道）：建立、換號碼或金鑰、刪除都是這一步，由寫入的那個函式在
    /// 提交之後、放掉寫入連線之前叫（`crate::ports`、`db::tunnels::create_and`）。gateway 發布現在的主人並拿掉別人的轉發，
    /// 連線池接著退休別人的連線，中間沒有 `await`；拿掉的連線由呼叫的人 `Gateway::cut`。
    /// A tunnel's destination goes from `before` to `after` (None: no such tunnel): creating, renumbering or rekeying and
    /// deleting are all this one step, called by the function that writes, once it committed and before the writer
    /// connection is let go (`crate::ports`, `db::tunnels::create_and`). The gateway publishes the current owner and
    /// takes the others' forwards, then the pool retires the others' connections, with no `await` between; the caller
    /// hands what was taken to `Gateway::cut`.
    pub fn publish_destination(&self, before: Option<Device>, after: Option<Device>) -> Withdrawn {
        let changes = crate::ports::changes(before, after);
        if changes.is_empty() {
            return Withdrawn::default();
        }
        let withdrawn = self.gateway.publish(&changes);
        for (port, _) in &changes {
            self.pool.port_changed_hands(&self.gateway.ports, *port);
        }
        withdrawn
    }
}
