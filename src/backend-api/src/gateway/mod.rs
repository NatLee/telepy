//! 內建 SSH gateway：後端自己終結裝置的反向隧道（取代 OpenSSH 容器 + AuthorizedKeysCommand + ss/探測腳本）。
//!
//! 只實作裝置端 `ssh -NR '*:<port>:localhost:22' telepy@server` 需要的最小子集：
//! - 公鑰認證（查自己的 DB：隧道金鑰 / 使用者金鑰）。後端自己在行程內開通道、不經 gateway 認證，所以**不接受服務金鑰**：
//!   那把金鑰在每台裝置的 authorized_keys 裡，若也能登入 gateway，外洩一把就能從外網進所有裝置。
//! - `tcpip-forward`：只**記住** port → 這條連線（不綁任何本機 port；`reverse_port` 只是識別號碼）。後端要連裝置時
//!   用 [`Gateway::open_stream`] 在行程內開 `forwarded-tcpip` channel（終端機、檔案、SFTP、SOCKS、AI 都是）。
//! - `direct-tcpip`（使用者金鑰的 `ProxyCommand ssh -W <隧道名稱>:22 telepy-<網域>-<port>`）：橋到同一條 forward。
//! - session channel：個人金鑰只拿到一段招呼（[`greeting`]：怎麼連到自己的裝置）就關掉，什麼都不執行（exec 的指令
//!   不看也不記）；隧道金鑰一次一個，只能說「這條通道在我這邊被移除了」（[`leave`]，一條連線一次），其他要求都失敗；
//!   subsystem/agent/x11/env 一律拒絕。
//!
//! 狀態：forward 註冊/消失即時寫入 `StatusState`（取代 `ss` 取樣）；延遲：每 15s 開一條 forwarded 通道讀
//! 裝置 sshd banner 的第一個 byte（與 probe_latency.sh 相同的量法，但零子程序）。
//! 日誌：sshd 風格的 `Accepted publickey … / Disconnected …` 行寫到 ssh-gateway.log，Logs 頁沿用。
//! In-process SSH gateway terminating the devices' reverse tunnels (pubkey + tcpip-forward only).

pub mod greeting;
pub mod kinds;
pub mod leave;
mod line;
pub mod logfile;
pub mod peers;
pub mod preauth;
pub mod proxy_protocol;
mod records;

use crate::util::Locked;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::bail;
use dashmap::DashMap;
use russh::keys::{load_secret_key, HashAlg, PrivateKey};
use russh::server::{self, Auth, Config as ServerConfig, Handle, Handler, Msg, Session};
use russh::{Channel, ChannelId, ChannelOpenFailure, ChannelStream, Disconnect, MethodKind, MethodSet};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

use crate::config::Config;
use crate::db::{self, tunnels::key_pattern, Db};
use crate::monitor::{Endpoint, StatusState};
use crate::ports::{Device, Superseded};
pub use line::Carrier;
pub use records::{Period, Stored};
use crate::hub::Hub;
use crate::presence::{self, Presence, PresenceGuard};

/// 誰在連線：隧道金鑰（裝置）、使用者金鑰（人）。一把金鑰可以同時是自己隧道的裝置金鑰與自己的個人金鑰
/// （那台電腦既是裝置、也拿來連別的裝置）：那就是 `Tunnel { person: true }`，forward 照隧道的規則，
/// 招呼與 direct-tcpip 照人的規則。
/// Who is connecting: a tunnel key (a device) or a user key (a person). A key may be both its owner's tunnel key
/// and their personal key (the computer they work from is also a device): `Tunnel { person: true }` forwards by the
/// tunnel's rule and gets the person's greeting and direct-tcpip.
#[derive(Debug, Clone)]
pub enum Identity {
    /// `dev`：認出來的那一刻，這條通道的目的地（`crate::ports`）——之後它換了號碼或金鑰，這個身分就不能再登記轉發。/ `dev`:
    /// the tunnel's destination when it was looked up (`crate::ports`) — once the tunnel has another number or key, this
    /// identity may register no forward.
    Tunnel { dev: Device, user_id: i64, person: bool },
    User { user_id: i64 },
}

impl Identity {
    /// 以人的身分做事時是誰（筆電：招呼、direct-tcpip、在場）。/ The person behind it, for what a laptop may do.
    pub fn person(&self) -> Option<i64> {
        match self {
            Self::User { user_id } | Self::Tunnel { user_id, person: true, .. } => Some(*user_id),
            Self::Tunnel { .. } => None,
        }
    }

    /// 以隧道金鑰認出的那條通道。/ The tunnel a tunnel key identified.
    pub fn tunnel_id(&self) -> Option<i64> {
        match self {
            Self::Tunnel { dev, .. } => Some(dev.tunnel_id),
            Self::User { .. } => None,
        }
    }
}

pub struct Forward {
    /// 隧道自己的號碼（內部 key）。/ The tunnel's own number (the internal key).
    pub port: u16,
    /// 客戶端在 tcpip-forward 要求的位址字串（開 forwarded-tcpip 時必須原樣回傳，OpenSSH 用它比對）。
    pub address: String,
    /// 客戶端以為它轉發的 port：要求 0 時是我們回的號碼，否則就是它要求的（OpenSSH 開 forwarded-tcpip 時用
    /// (address, port) 比對自己的轉發表，不符就 administratively prohibited）。
    /// The port the client believes it forwarded (our reply for 0, else what it asked for); OpenSSH matches
    /// forwarded-tcpip channels against it.
    pub client_port: u32,
    pub conn_id: u64,
    /// 登入名稱帶的安裝代號（用通道金鑰登入的才算）。/ The install id its login name carried (only for a login with the tunnel's key).
    pub install: Option<String>,
    pub handle: Handle,
    /// 這個轉發是為哪個目的地登記的；通道換了號碼或金鑰，[`Gateway::publish`] 就把它拿走。連線紀錄寫在它名下。/ The
    /// destination it was registered for; once the tunnel has another number or key, [`Gateway::publish`] takes it away.
    /// The connection records are written under it.
    pub dev: Device,
}

impl line::Member for Arc<Forward> {
    fn conn(&self) -> u64 {
        self.conn_id
    }
    fn install(&self) -> Option<&str> {
        self.install.as_deref()
    }
}

/// 一個 port：它的名單（`line`），和帶著它的那條這一段的紀錄（`records`）。只經 [`Gateway::change`] 改，紀錄才跟著換。/ A port: its
/// line (`line`) and the record period of the one that carries it (`records`). Changed only through [`Gateway::change`],
/// so the records follow.
#[derive(Default)]
struct Port {
    line: line::Line<Arc<Forward>>,
    /// 帶著的連線與它的這一段。/ The connection that carries the port, and its period.
    period: Option<(u64, Period)>,
}

/// 一條連線斷了之後（[`Gateway::on_disconnect`]）：它帶著、沒人接手的 port（和通道），有人接手的 port，它的資訊。/ After a
/// connection dropped ([`Gateway::on_disconnect`]): the ports it carried that nobody took over (with the tunnel), those
/// the next in line carries now, and what was known about it.
struct Disconnected {
    released: Vec<(u16, i64)>,
    passed_on: Vec<u16>,
    info: Option<ConnInfo>,
}

/// [`Gateway::publish`] 拿走的：為別的目的地登記的連線，和它們放掉的 port（和通道）。交給 [`Gateway::cut`]。/ What
/// [`Gateway::publish`] took: the connections registered for another destination, and the ports they let go
/// (port, tunnel). For [`Gateway::cut`].
#[derive(Default)]
#[must_use]
pub struct Withdrawn {
    handles: HashMap<u64, Handle>,
    released: Vec<(u16, i64)>,
}

/// 連線怎麼到 gateway 的：直接連 24242，或包在 `/ws/gateway/` 的 WebSocket 裡（只放行網頁 port 的網路）。
/// How a connection reached the gateway: plain TCP on 24242, or inside a WebSocket on `/ws/gateway/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Tcp,
    /// `tls` = 裝置那頭是 wss（代理轉來的 `X-Forwarded-Proto` 是 https / wss）。/ The device used wss (per the forwarded proto).
    WebSocket { tls: bool },
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Tcp => "tcp",
            Transport::WebSocket { .. } => "websocket",
        }
    }

    /// 給人看的一個字，跟通道列表上的標籤同一套：`ssh`（SSH 的 port）、`wss` / `ws`（網頁的 port，有沒有 TLS）。
    /// One word for people, the list badge's vocabulary: `ssh` (the SSH port), `wss` / `ws` (the web port, with or without TLS).
    pub fn via(self) -> &'static str {
        match self {
            Transport::Tcp => "ssh",
            Transport::WebSocket { tls: true } => "wss",
            Transport::WebSocket { tls: false } => "ws",
        }
    }

    /// websocket 有沒有 TLS；SSH port 沒有這個問題 = None。/ Whether the WebSocket had TLS; None for the SSH port.
    pub fn tls(self) -> Option<bool> {
        match self {
            Transport::Tcp => None,
            Transport::WebSocket { tls } => Some(tls),
        }
    }
}

struct ConnInfo {
    peer: SocketAddr,
    identity: Identity,
    /// 認證成功的時間（DB 格式）。/ When the connection authenticated (DB format).
    since: String,
    transport: Transport,
    /// 登入名稱帶的安裝代號（`telepy-<代號>`）：這條連線是裝置上哪一個安裝開的。沒帶 = 不知道（較早裝的服務、筆電）。
    /// The install id the login name carried (`telepy-<id>`): which install on the device opened this connection.
    /// None = it did not say (services installed earlier, laptops).
    install: Option<String>,
    /// 登入名稱在代號後帶的加入標記（`telepy-<代號>.<標記>`）：這次加入裝上的服務才有（[`parse_login`]）。
    /// The join tag after the id (`telepy-<id>.<tag>`): only the service a join just installed has it ([`parse_login`]).
    tag: Option<String>,
    /// 登入這條連線的金鑰（`類型 base64`）。以個人金鑰登入的連線，金鑰不在了就被關掉（[`Gateway::cut_persons_gone`]）。
    /// The key that signed this connection in (`type base64`). One signed in with a personal key is closed once that
    /// key is gone ([`Gateway::cut_persons_gone`]).
    key: Option<String>,
    /// 關掉這條連線用。/ What closes this connection.
    handle: Handle,
}

/// 一條以個人金鑰登入的連線，為什麼不能再以那個人的身分做事。/ Why a connection signed in with a personal key may no
/// longer act as that person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPerson {
    /// 登入時用的金鑰被刪掉 / 到期了。/ The key that signed it in was deleted / has expired.
    Key(crate::access_recheck::KeyGone),
    /// 帳號被停用，或「個人 SSH 金鑰」被關掉。/ The account was disabled, or "Personal SSH keys" was turned off for it.
    NotAllowed,
    /// 這一次查不到（資料庫讀不到）：這一件事不給做，連線留著，下一次再問。/ Could not be looked up this time (the
    /// database did not answer): this one thing is refused, the connection stays, and the next asks again.
    Unread,
    /// Telepy 已經把這條連線關掉了（[`Gateway::cut_persons_gone`]），只是對方還沒放手。關掉是永久的：金鑰後來加回來、
    /// 帳號後來重新啟用，這條連線也不會活回來（它已經不在名單上，之後沒有人會再檢查它）。
    /// Telepy has closed this connection already ([`Gateway::cut_persons_gone`]); the other end just has not let go
    /// yet. Closed stays closed: a key added back or an account enabled again does not bring this connection back
    /// (it is off the list, so nobody would ever look at it again).
    Closed,
}

impl NotPerson {
    /// 寫進事件的那句。/ The sentence for the log.
    pub fn why(self) -> &'static str {
        match self {
            Self::Key(gone) => gone.why(),
            Self::NotAllowed => "its account may no longer use personal SSH keys",
            Self::Unread => "its key could not be checked just now",
            Self::Closed => "Telepy closed this connection",
        }
    }
}

impl ConnInfo {
    fn endpoint(&self) -> Endpoint {
        // 雙堆疊 listener 上的 IPv4 會是 ::ffff:a.b.c.d，轉回一般寫法。/ Unmap IPv4-mapped addresses.
        Endpoint { ip: self.peer.ip().to_canonical().to_string(), since: self.since.clone(), transport: self.transport.as_str(), tls: self.transport.tls() }
    }
}

/// 更換一條通道在裝置上的服務（[`Gateway::replace`]）：開著的時候，新裝的那個服務可以在這個 port 的名單上等（`line`）；丟掉就
/// 結束。/ A replacement of a tunnel's service on its device ([`Gateway::replace`]): while it is open the service just
/// installed may wait in the port's line (`line`); dropping it ends it.
pub struct Replacement {
    gateway: Arc<Gateway>,
    tunnel_id: i64,
    port: u16,
    id: u64,
    install: String,
}

impl Replacement {
    /// 新服務連上來等著的那條連線。/ The new service's connection, once it is in line.
    pub fn candidate(&self) -> Option<u64> {
        self.gateway.ports_held.locked().get(&self.port)?.line.candidate(self.id)
    }

    /// 檢查過的那條接手（舊的還在它後面，之後的新通道都走新的）；它不在了 = false。/ The connection that was checked takes over
    /// (the older one stays behind it; new channels go through the new one); false when it is gone.
    pub async fn promote(&self, conn: u64) -> bool {
        let gw = &self.gateway;
        let (promoted, moved) = gw.change(self.port, |l| l.promote(self.id, conn));
        if let Some((peer, tunnel)) = moved.then(|| gw.conns.get(&conn).map(|c| (c.peer, c.identity.tunnel_id()))).flatten() {
            gw.event("handover", Some(peer), Some(self.port), tunnel, format!("Remote forward on port {} moved to the new connection from {} port {} (the device's service was renamed)", self.port, peer.ip(), peer.port())).await;
        }
        promoted
    }

    /// 現在帶著通道的是誰。/ Who carries the tunnel now.
    pub fn carrier(&self) -> Carrier {
        self.gateway.ports_held.locked().get(&self.port).map_or(Carrier::Nobody, |p| p.line.carried_by(self.id))
    }

    /// 這條通道還有別的連線活著：不是新裝的那個服務的，不管是哪一次連上來的。/ Another connection of this tunnel is alive: not of
    /// the service just installed, whenever it connected.
    pub fn others(&self) -> bool {
        self.gateway.ports_held.locked().get(&self.port).is_some_and(|p| p.line.others())
            || self.gateway.tunnel_conns(self.tunnel_id).into_iter().any(|c| self.gateway.install_of(c).as_deref() != Some(&self.install))
    }

    /// 要停掉舊服務了：帶著通道的確實是新服務才行（不是 = false，什麼都別停）。之後到更換結束，只有新服務能帶這個 port。/ The older
    /// service is about to be stopped: only when the new one carries the tunnel (false: stop nothing). From now until the
    /// replacement ends only the new service may carry the port.
    pub fn start_removal(&self) -> bool {
        self.gateway.change(self.port, |l| l.start_removal(self.id)).0
    }
}

impl Drop for Replacement {
    fn drop(&mut self) {
        let waiting = self.gateway.change(self.port, |l| l.end(self.id)).0;
        if let Some(f) = waiting {
            self.gateway.close(f.conn_id, f.handle.clone(), "the handover was cancelled");
        }
    }
}

pub struct Gateway {
    config: Config,
    db: Db,
    status: Arc<StatusState>,
    presence: Arc<Presence>,
    hub: Arc<Hub>,
    /// webhook（AppState 共用同一份；gateway 發 IP 變更）。/ Webhooks, shared with AppState (the gateway sends IP changes).
    webhooks: Arc<crate::webhooks::Webhooks>,
    geoip: Arc<crate::geoip::GeoIp>,
    /// 敏感隧道的 step-up（網頁與 gateway 共用）。/ Step-up confirmations, shared with the web side.
    step_ups: Arc<crate::step_up::StepUps>,
    /// 功能權限（網頁與 gateway 共用；筆電的 SSH 要有「個人 SSH 金鑰」）。/ Feature permissions, shared with the web side.
    features: Arc<crate::features::Features>,
    /// 每個 port 的名單與紀錄。誰帶著哪個 port 的每一次變動都在這把鎖裡做完（[`Gateway::change`]），port 的主人換了也是
    /// （[`Gateway::publish`]）：檢查與改動之間插不進另一條連線的登記或斷線。短臨界區，從不跨 await。
    /// Every port's line and records. Whatever changes who carries which port happens under this one lock
    /// ([`Gateway::change`]), a port changing owners included ([`Gateway::publish`]): no other connection's registration or
    /// disconnect comes between a check and its change. A short critical section, never held across an await.
    ports_held: std::sync::Mutex<HashMap<u16, Port>>,
    /// 關機中：之後不再開新的一段（[`Gateway::close_periods`]）。/ Shutting down: no new period opens from now on.
    closing: AtomicBool,
    /// 連線紀錄的佇列（`records`）：在 `ports_held` 的鎖裡排、由一個寫入者照順序寫。/ The connection records' queue
    /// (`records`): queued under the lock of `ports_held`, written in order by one writer.
    records: tokio::sync::mpsc::UnboundedSender<records::Record>,
    /// 寫入者還沒開始時，佇列的另一端（[`Gateway::start_records`] 拿走）。/ The queue's other end until the writer starts
    /// ([`Gateway::start_records`] takes it).
    records_queue: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<records::Record>>>,
    /// 每個 reverse port 換主人的紀錄（`crate::ports`）：認證後才登記的轉發、握手後才入池的連線，用它確認 port 在那之後沒換
    /// 主人。/ When each reverse port changed hands (`crate::ports`): a forward registered after authentication and a
    /// connection pooled after its handshake check with it that the port did not change hands meanwhile.
    pub ports: Arc<crate::ports::Ports>,
    /// 已認證的連線。/ Authenticated connections.
    conns: DashMap<u64, ConnInfo>,
    /// 每一條連線（還沒認證的也算）自己的關閉把手：取消它，[`serve`] 就丟掉那條連線的整個 session（[`Self::close`]）。
    /// 連線結束時拿掉。
    /// Every connection's own way to be shut (unauthenticated ones included): once it is cancelled, [`serve`] drops
    /// that connection's whole session ([`Self::close`]). Removed when the connection ends.
    closers: DashMap<u64, tokio_util::sync::CancellationToken>,
    /// 每條通道上次通知「在裝置上被移除了」是什麼時候（`leave`）。/ When each tunnel's "removed on its device" notice
    /// last went out (`leave`).
    left_notices: DashMap<i64, Instant>,
    /// 每一把被拒的公鑰（[`Gateway::refused_keys`]）；沒有人在聽時什麼都不留。/ Every public key turned away
    /// ([`Gateway::refused_keys`]); nothing is kept while nobody listens.
    refused: tokio::sync::broadcast::Sender<Arc<str>>,
    /// 每條通道上次記下「沒被採信的離開」是什麼時候。/ When each tunnel's last "leave not taken" was logged.
    leave_refusals: DashMap<i64, Instant>,
    /// 所有活著的連線（含握手中、未認證的）；連線上限看這個，不然沒認證的連線不受限。
    /// Every live connection, authenticated or not; the connection limit counts these.
    live: AtomicUsize,
    /// 還沒認證的連線的額度（每個來源與全部）。/ The allowance for unauthenticated connections (per source and overall).
    preauth: Arc<preauth::Preauth>,
    /// 認證前事件的節流：每個來源每分鐘只記前幾筆。/ The throttle on pre-authentication events.
    noise: preauth::NoiseGate,
    next_id: AtomicU64,
    log: Mutex<logfile::RotatingLog>,
    event_counter: AtomicU64,
    server_config: Arc<ServerConfig>,
    pub host_keys_loaded: usize,
    /// 連進來的位址與 PROXY header（啟動以來，記憶體）；「PROXY protocol 來源」的選項從這裡來。
    /// Connecting addresses and PROXY headers seen (since start, memory); the options for "PROXY protocol sources".
    peers: peers::PeerStats,
    started_at: chrono::DateTime<chrono::Utc>,
}

const HOST_KEY_FILES: [&str; 3] = ["ssh_host_ed25519_key", "ssh_host_rsa_key", "ssh_host_ecdsa_key"];
/// `telepy_gateway_event` 最多保留的列數。/ Row cap for the event table.
const EVENT_RETENTION_ROWS: i64 = 100_000;
/// 一筆紀錄的訊息最長幾個字（一長串名稱也有個限度）。/ The longest message of one event, in characters (even a long run of names ends).
const MESSAGE_MAX_CHARS: usize = 4000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// 告訴一條被關掉的連線為什麼，最多等這麼久（[`Gateway::close`]）。/ How long the word to a connection that is being
/// closed may take ([`Gateway::close`]).
const CUT_WORD: Duration = Duration::from_secs(5);

pub fn load_host_keys(dir: &Path) -> Vec<PrivateKey> {
    let mut keys = Vec::new();
    for name in HOST_KEY_FILES {
        let path = dir.join(name);
        if !path.exists() {
            continue;
        }
        match load_secret_key(&path, None) {
            Ok(k) => keys.push(k),
            Err(e) => tracing::warn!(?path, error = %e, "gateway: cannot load host key"),
        }
    }
    keys
}

fn server_config(keys: Vec<PrivateKey>) -> Arc<ServerConfig> {
    let mut methods = MethodSet::empty();
    methods.push(MethodKind::PublicKey);
    Arc::new(ServerConfig {
        keys,
        methods,
        auth_rejection_time: Duration::from_secs(3),
        auth_rejection_time_initial: Some(Duration::from_secs(0)),
        // 與 sshd_config 的 ClientAliveInterval 30 / ClientAliveCountMax 3 相同。
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        inactivity_timeout: None,
        max_auth_attempts: 6,
        ..Default::default()
    })
}

fn alg_label(key: &russh::keys::PublicKey) -> &'static str {
    let a = key.algorithm().to_string();
    if a.starts_with("ssh-ed25519") {
        "ED25519"
    } else if a.starts_with("ssh-rsa") || a.starts_with("rsa-sha2") {
        "RSA"
    } else if a.starts_with("ecdsa") {
        "ECDSA"
    } else {
        "KEY"
    }
}

/// `type base64`（去掉註解），用來對 DB 做前綴比對。
fn bare_key(key: &russh::keys::PublicKey) -> anyhow::Result<String> {
    let s = key.to_openssh()?;
    let mut it = s.split_whitespace();
    match (it.next(), it.next()) {
        (Some(a), Some(b)) => Ok(format!("{a} {b}")),
        _ => bail!("unexpected public key encoding"),
    }
}

impl Gateway {
    pub fn new(config: Config, db: Db, status: Arc<StatusState>, presence: Arc<Presence>, hub: Arc<Hub>) -> anyhow::Result<Self> {
        let keys = config.gateway_host_keys_dir.as_deref().map(load_host_keys).unwrap_or_default();
        let host_keys_loaded = keys.len();
        let webhooks = Arc::new(crate::webhooks::Webhooks::new(&config, db.clone(), hub.clone())?);
        let features = Arc::new(crate::features::Features::new(db.clone()));
        let (records, records_queue) = tokio::sync::mpsc::unbounded_channel();
        Ok(Self {
            server_config: server_config(keys),
            geoip: Arc::new(crate::geoip::GeoIp::load(&config.geoip_dir)),
            preauth: preauth::Preauth::new(config.gateway_preauth_per_source, config.gateway_preauth_max),
            noise: preauth::NoiseGate::default(),
            log: Mutex::new(logfile::RotatingLog::new(config.ssh_logs_path.clone())),
            config,
            db,
            status,
            presence,
            hub,
            webhooks,
            step_ups: Arc::new(crate::step_up::StepUps::default()),
            features,
            ports_held: std::sync::Mutex::default(),
            closing: AtomicBool::new(false),
            records,
            records_queue: std::sync::Mutex::new(Some(records_queue)),
            ports: Arc::new(crate::ports::Ports::default()),
            conns: DashMap::new(),
            closers: DashMap::new(),
            left_notices: DashMap::new(),
            leave_refusals: DashMap::new(),
            // 只有刪通道的那十幾秒有人聽；慢到漏掉的不補。/ Heard only during a delete's last seconds; what a slow listener misses is not repeated.
            refused: tokio::sync::broadcast::channel(256).0,
            live: AtomicUsize::new(0),
            next_id: AtomicU64::new(1),
            event_counter: AtomicU64::new(0),
            host_keys_loaded,
            peers: peers::PeerStats::default(),
            started_at: chrono::Utc::now(),
        })
    }

    /// gateway 看到的來源位址（送過 PROXY header 的在前）與從何時開始記。/ The addresses seen (header senders first) and since when.
    pub fn peer_stats(&self) -> (Vec<(std::net::IpAddr, peers::PeerSeen)>, chrono::DateTime<chrono::Utc>) {
        (self.peers.snapshot(), self.started_at)
    }

    /// 認證前的事件（沒認證就關掉、用錯使用者名稱、額度滿了被拒）：誰都能不登入就製造，所以每個來源每分鐘只記前幾筆、
    /// 全部來源加起來也有上限（[`preauth::NoiseGate`]）；略過的在下一分鐘用一筆摘要帶過。稽核表有保留量，不這樣的話
    /// 灌一陣子就把別的事件擠掉，也一直占著資料庫唯一的寫入連線。
    /// An event from before authentication (closed unauthenticated, a wrong user name, refused over the allowance).
    /// Anyone can cause these without signing in, so only the first few per source per minute are recorded, with a
    /// bound over all sources; the skipped ones are summed up in one line the next minute. The audit table has a
    /// retention cap: otherwise a flood pushes other events out and keeps the single database writer busy.
    pub async fn preauth_event(&self, kind: &str, peer: SocketAddr, message: String) {
        let noted = self.noise.note(peer.ip(), Instant::now());
        if let Some((skipped, sources)) = noted.summary {
            self.event("preauth_close", None, None, None, preauth::summary_line(skipped, sources)).await;
        }
        if noted.record {
            self.event(kind, Some(peer), None, None, message).await;
        }
    }

    /// （還沒認證的連線數, 來源數）。/ (unauthenticated connections, sources).
    pub fn preauth_counts(&self) -> (usize, usize) {
        self.preauth.counts()
    }

    /// 結構化事件：寫進 `telepy_gateway_event`（Logs 頁 / API 的來源），同時以 sshd 風格附加到
    /// ssh-gateway.log（運維用）。`kind` 是機器可讀的類別，全部列在 [`kinds::KINDS`]。訊息收成一行、有長度上限：裡面有人
    /// 自己取的名稱。寫不進去不會讓叫這裡的事失敗。
    /// A structured event: a row of `telepy_gateway_event` (what the Logs pages and the API read) and an sshd-style line in
    /// ssh-gateway.log (for operators). `kind` is for programs, and every one is listed in [`kinds::KINDS`]. The message is
    /// made one line and kept to a length: names people chose are in it. One that can't be written fails nothing.
    pub async fn event(&self, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) {
        use crate::db::audit_chain::{self, Field, Table};
        debug_assert!(kinds::KINDS.contains(&kind), "{kind} is not listed in gateway/kinds.rs");
        let message = crate::util::clip(&crate::util::one_line(&message), MESSAGE_MAX_CHARS);
        let row = [
            ("at", Field::text(crate::util::now_db())),
            ("event", Field::text(kind)),
            ("peer", Field::Text(peer.map(|p| p.to_string()))),
            ("port", Field::Int(port.map(i64::from))),
            ("tunnel_id", Field::Int(tunnel_id)),
            ("message", Field::text(message.as_str())),
        ];
        // 保留：最多 EVENT_RETENTION_ROWS 列（每 128 筆順手清一次；先寫 prune 錨點，雜湊鏈照樣驗得過）。
        // Retention: cap the table size (every 128 events, behind a prune anchor so the chain still verifies).
        let prune = self.event_counter.fetch_add(1, Ordering::Relaxed).is_multiple_of(128);
        let db = self.db.clone();
        // 寫進資料庫的這幾步自己跑到完：叫這裡的可能是一條正要被關掉的連線的 handler（[`Self::close`] 會把它整個丟掉），
        // 而一條被關掉的連線最後做了什麼，正是紀錄裡要有的那一筆。
        // The steps that write to the database run to their end by themselves: the caller may be the handler of a
        // connection that is being closed ([`Self::close`] drops it whole), and what a connection did last before it
        // was closed is the very line the log must hold.
        let written = tokio::spawn(async move {
            let written = audit_chain::append(&db, Table::Gateway, &row).await.inspect_err(|e| tracing::warn!(error = %e, "gateway: cannot record event"));
            if let (true, Ok(id)) = (prune, written) {
                if let Err(e) = audit_chain::keep_newest(&db, Table::Gateway, id, EVENT_RETENTION_ROWS).await {
                    tracing::warn!(error = %e, "gateway: cannot prune events");
                }
            }
        });
        if let Err(e) = written.await {
            tracing::warn!(error = %e, "gateway: the event's write stopped by itself");
        }
        self.log(&message).await;
    }

    /// sshd 風格日誌行：`YYYY-MM-DD HH:MM:SS.fffffffff  message`。
    pub async fn log(&self, message: &str) {
        let offset = crate::util::tz_offset(self.config.tz_offset_minutes);
        let ts = chrono::Utc::now().with_timezone(&offset).format("%Y-%m-%d %H:%M:%S%.9f");
        let line = format!("{ts}  {message}\n");
        tracing::info!(target: "gateway", "{message}");
        // 檔案有上限：寫滿就輪替成 `.1`（`gateway/logfile.rs`）。/ The file is capped and rotates to `.1` when full.
        if let Err(e) = self.log.lock().await.write(&line).await {
            tracing::warn!(path = ?self.config.ssh_logs_path, error = %e, "gateway: cannot write the log file");
        }
    }

    /// gateway 用的通知 hub（AppState 共用同一個）。/ The notification hub, shared with AppState.
    pub fn hub(&self) -> Arc<Hub> {
        self.hub.clone()
    }

    /// webhook（AppState 共用同一份）。/ Webhooks, shared with AppState.
    pub fn webhooks(&self) -> Arc<crate::webhooks::Webhooks> {
        self.webhooks.clone()
    }

    /// 離線 GeoIP（AppState 共用同一份；換 IP 時用來分辨是不是同一個網路）。/ Offline GeoIP, shared with AppState.
    pub fn geoip(&self) -> Arc<crate::geoip::GeoIp> {
        self.geoip.clone()
    }

    /// step-up 紀錄（AppState 共用同一份）。/ Step-up confirmations, shared with AppState.
    pub fn step_ups(&self) -> Arc<crate::step_up::StepUps> {
        self.step_ups.clone()
    }

    /// 功能權限快取（AppState 共用同一份）。/ The feature-permission cache, shared with AppState.
    pub fn features(&self) -> Arc<crate::features::Features> {
        self.features.clone()
    }

    /// 筆電經 gateway 連敏感隧道，而這個人最近沒在網頁確認過：要擋。/ Laptop SSH to a sensitive tunnel by someone who has not
    /// confirmed in the web recently: blocked.
    fn step_up_blocks(&self, user_id: i64, t: &db::tunnels::Tunnel) -> bool {
        t.require_step_up && !self.step_ups.recent(user_id)
    }

    pub fn active_ports(&self) -> Vec<u16> {
        let mut v: Vec<u16> = self.carriers().iter().map(|f| f.port).collect();
        v.sort_unstable();
        v
    }

    /// 這個 port 現在有裝置連著（有 forward）。
    /// gateway 的 host 公鑰（OpenSSH 格式，給裝置釘在 known_hosts）。/ Host public keys for known_hosts pinning.
    pub fn host_public_keys(&self) -> Vec<String> {
        self.server_config.keys.iter().filter_map(|k| k.public_key().to_openssh().ok()).map(|s| s.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).collect()
    }

    /// 現在通過認證的 SSH 連線數與登記的 forward 數（伺服器狀態頁）。/ Authenticated connections and registered forwards now.
    pub fn counts(&self) -> (usize, usize) {
        (self.conns.len(), self.carriers().len())
    }

    pub fn has_forward(&self, port: u16) -> bool {
        self.carrier(port).is_some()
    }

    /// 帶著這個 port 的轉發。/ The forward that carries this port.
    fn carrier(&self, port: u16) -> Option<Arc<Forward>> {
        self.ports_held.locked().get(&port)?.line.carrier().cloned()
    }

    /// 從現在起被拒的公鑰（`<演算法> <base64>`）：通道刪掉之後，它的裝置還會不會再來，只看得到這個。/ The public keys turned
    /// away from now on (`<algorithm> <base64>`): once a tunnel is deleted, this is all that shows its device trying again.
    pub fn refused_keys(&self) -> tokio::sync::broadcast::Receiver<Arc<str>> {
        self.refused.subscribe()
    }

    fn carriers(&self) -> Vec<Arc<Forward>> {
        self.ports_held.locked().values().filter_map(|p| p.line.carrier().cloned()).collect()
    }

    /// 現在有幾條連線（還沒認證的也算）；連線真的結束（handler 被 drop）才少一條。/ How many connections there are now
    /// (unauthenticated ones included); one fewer only when a connection has really ended (its handler dropped).
    pub fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// 連線數到上限了（listener 與 WebSocket 入口都看這個）。/ The connection limit is reached (both entrances check it).
    pub fn at_capacity(&self) -> bool {
        self.live.load(Ordering::SeqCst) >= self.config.gateway_max_connections
    }

    /// 開始更換這條通道在裝置上的服務，等 `install` 那個新裝的連上來（[`Replacement`]）。這條通道現在沒帶著它的 port、或上面已經
    /// 有一個更換 = None，什麼都沒開。/ Start replacing this tunnel's service on its device, waiting for the service just
    /// installed, `install` ([`Replacement`]). None, and nothing begun, when the tunnel does not carry its port now or a
    /// replacement is under way there.
    pub fn replace(self: &Arc<Self>, dev: Device, install: &str) -> Option<Replacement> {
        let port = u16::try_from(dev.port).ok()?;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let begun = self.change(port, |l| l.carrier().is_some_and(|f| f.dev == dev) && l.begin(id, install)).0;
        begun.then(|| Replacement { gateway: self.clone(), tunnel_id: dev.tunnel_id, port, id, install: install.to_string() })
    }

    /// 這條連線登入時帶的安裝代號。/ The install id this connection's login name carried.
    pub fn install_of(&self, conn_id: u64) -> Option<String> {
        self.conns.get(&conn_id).and_then(|c| c.install.clone())
    }

    /// 這條連線登入名稱帶的加入標記（[`parse_login`]）。/ The join tag this connection's login name carried.
    pub fn tag_of(&self, conn_id: u64) -> Option<String> {
        self.conns.get(&conn_id).and_then(|c| c.tag.clone())
    }

    fn login_install(&self, user: &str) -> Option<Login> {
        parse_login(&self.config.gateway_user, user)
    }

    fn tunnel_of(&self, conn_id: u64) -> Option<i64> {
        self.conns.get(&conn_id).and_then(|c| c.identity.tunnel_id())
    }

    /// 現在持有這個 port 的連線。/ The connection holding this port's forward.
    pub fn forward_conn(&self, port: u16) -> Option<u64> {
        self.carrier(port).map(|f| f.conn_id)
    }

    /// 現在持有這個 port 的連線是以哪條隧道的金鑰認出來的（沒有連線、或是個人登入 = None）。/ The tunnel whose key
    /// identified the connection holding this port now (None without one, or for a person's login).
    pub fn forward_tunnel(&self, port: u16) -> Option<i64> {
        self.forward_conn(port).and_then(|c| self.tunnel_of(c))
    }

    pub fn conn_alive(&self, conn_id: u64) -> bool {
        self.conns.contains_key(&conn_id)
    }

    /// 這條隧道（以隧道金鑰認出的）所有活著的連線。/ Every live connection identified as this tunnel.
    pub fn tunnel_conns(&self, tunnel_id: i64) -> Vec<u64> {
        self.conns.iter().filter(|c| c.identity.tunnel_id() == Some(tunnel_id)).map(|c| *c.key()).collect()
    }

    /// 連線紀錄的寫入者開始寫（`records`）；只有第一次有作用。/ Start the connection records' writer (`records`); only the
    /// first call does anything.
    pub fn start_records(self: &Arc<Self>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        if let Some(queue) = self.records_queue.locked().take() {
            rt.spawn(records::write(Arc::downgrade(self), queue));
        }
    }

    /// 改一個 port 的名單。做完還在鎖裡就讓紀錄跟上：帶著的人換了，原本那一段收掉、新的一段開始。回傳做的結果，和帶著的人
    /// 有沒有換。/ Change a port's line. Still under the lock the records follow: when another forward carries the port, the
    /// earlier period closes and a new one opens. Returns what the change returned, and whether the carrier changed.
    fn change<T>(&self, port: u16, f: impl FnOnce(&mut line::Line<Arc<Forward>>) -> T) -> (T, bool) {
        let (out, moved) = self.change_in(&mut self.ports_held.locked(), port, f);
        if moved {
            self.publish_status();
        }
        (out, moved)
    }

    fn change_in<T>(&self, held: &mut HashMap<u16, Port>, port: u16, f: impl FnOnce(&mut line::Line<Arc<Forward>>) -> T) -> (T, bool) {
        let p = held.entry(port).or_default();
        let before = p.line.carrier().map(|f| f.conn_id);
        let out = f(&mut p.line);
        let now = p.line.carrier().cloned();
        if p.period.as_ref().map(|(conn, _)| *conn) != now.as_ref().map(|f| f.conn_id) {
            let at = crate::util::now_db();
            self.close_period(p, &at);
            // 關機中（[`Self::close_periods`] 收過了）不再開新的一段：不然它會在行程結束時開著沒人收。/ Shutting down (after
            // [`Self::close_periods`]): no new period opens, or it would be left open when the process ends.
            if let Some((f, c)) = now.as_ref().filter(|_| !self.closing.load(Ordering::SeqCst)).and_then(|f| Some((f, self.conns.get(&f.conn_id)?))) {
                let ep = c.endpoint();
                let public_peer = crate::geoip::scope(c.peer.ip()) == crate::geoip::Scope::Public;
                let period = Period { port, tunnel_id: f.dev.tunnel_id, started: at, public_peer };
                p.period = Some((f.conn_id, period.clone()));
                let _ = self.records.send(records::Record::Open { period, peer: c.peer, ip: ep.ip, transport: ep.transport, tls: ep.tls });
            }
        }
        if p.line.is_idle() {
            held.remove(&port);
        }
        (out, before != now.map(|f| f.conn_id))
    }

    /// `dev` 現在這一段期間；這條通道現在沒帶著它的 port = None。裝置探測開始時記下，結果只寫在這一段（[`Self::store_probe`]）。
    /// `dev`'s current period; None when the tunnel does not carry its port now. A device probe notes it when it starts,
    /// and what it learned is written on this period only ([`Self::store_probe`]).
    pub fn period(&self, dev: Device) -> Option<Period> {
        let held = self.ports_held.locked();
        let p = held.get(&u16::try_from(dev.port).ok()?)?;
        p.line.carrier().filter(|f| f.dev == dev)?;
        p.period.as_ref().map(|(_, period)| period.clone())
    }

    /// 探測在 `period` 裡拿到的，排進連線紀錄；寫入者寫好（或因為那一段結束了而丟掉）才回來。時間在鎖裡取、也在鎖裡排：之後
    /// 才開始的一段，開始時間一定比它晚，不會被當成已經問過（`tunnel_endpoints::probe_due`）。/ What a probe learned in `period`,
    /// queued with the connection records; returns once the writer wrote it (or dropped it, the period being over). The
    /// time is taken and the entry queued under the lock, so a period that begins later always begins after it and is
    /// never taken as asked already (`tunnel_endpoints::probe_due`).
    pub async fn store_probe(&self, period: &Period, probed: db::periods::Probed) -> Stored {
        let (done, stored) = tokio::sync::oneshot::channel();
        {
            let _held = self.ports_held.locked();
            let _ = self.records.send(records::Record::Probe { period: period.clone(), at: crate::util::now_db(), probed, done });
        }
        stored.await.unwrap_or(Stored::Failed)
    }

    /// 排在這之前的連線紀錄都寫進去了才回來（最多等 `limit`；等到了 = true）。/ Returns once every connection record
    /// queued before it is written (waiting at most `limit`; true = it was).
    pub async fn flush_records(&self, limit: Duration) -> bool {
        let (done, written) = tokio::sync::oneshot::channel();
        if self.records.send(records::Record::Barrier(done)).is_err() {
            return false;
        }
        matches!(tokio::time::timeout(limit, written).await, Ok(Ok(())))
    }

    /// 關機：每一段開著的期間都收掉（照現在的時間），再等寫入者寫完，重啟後就不必猜它們什麼時候結束（#764）。轉發本身不動，
    /// 行程本來就要結束了。/ Shutting down: every open period is closed (at now), then the writer is waited for, so a
    /// restart need not guess when they ended (#764). The forwards themselves stay; the process is ending anyway.
    pub async fn close_periods(&self, limit: Duration) -> bool {
        {
            let mut held = self.ports_held.locked();
            self.closing.store(true, Ordering::SeqCst);
            let at = crate::util::now_db();
            for p in held.values_mut() {
                self.close_period(p, &at);
            }
        }
        self.flush_records(limit).await
    }

    /// 這個 port 現在這一段收掉。/ Close this port's current period.
    fn close_period(&self, p: &mut Port, at: &str) {
        if let Some((_, period)) = p.period.take() {
            let _ = self.records.send(records::Record::Close { period, at: at.to_string() });
        }
    }

    /// 帶著 `dev` 的轉發。/ The forward that carries `dev`.
    fn forward_of(&self, dev: Device) -> Option<Arc<Forward>> {
        self.carrier(u16::try_from(dev.port).ok()?).filter(|f| f.dev == dev)
    }

    /// 後端自己用：直接在裝置的隧道上開一條 forwarded-tcpip 通道（不經 loopback TCP、不占本機 port）。
    /// Open a forwarded-tcpip channel to the device in-process (no loopback TCP, no local port).
    ///
    /// 到得了的只有現在的目的地：`dev` 不是現在的那個（或轉發是為別的目的地登記的）就是 `Superseded`，不會接到別人的機器。
    /// Only the current destination is reached: when `dev` is not the current one (or the forward was registered for
    /// another) this is `Superseded`, never a channel to another machine.
    ///
    /// `through` = 經名單上的這條連線（更換服務時，接手前先確認新的到得了裝置的 sshd）；None = 現在帶著的那條。/ `through` = by
    /// this connection in the port's line (a replacement checks that the new one reaches the device's sshd before it takes
    /// over); None = the one that carries the port.
    pub async fn open_stream(&self, dev: Device, through: Option<u64>) -> anyhow::Result<ChannelStream<Msg>> {
        if !self.ports.current(dev) {
            return Err(Superseded::error());
        }
        let port = u16::try_from(dev.port)?;
        let fwd = match through {
            None => self.carrier(port),
            Some(conn) => self.ports_held.locked().get(&port).and_then(|p| p.line.of(conn).cloned()),
        };
        let fwd = fwd.ok_or_else(|| anyhow::anyhow!("device offline (no tunnel on port {port})"))?;
        if fwd.dev != dev {
            return Err(Superseded::error());
        }
        let channel = fwd
            .handle
            .channel_open_forwarded_tcpip(fwd.address.clone(), fwd.client_port, "127.0.0.1", 0)
            .await
            .map_err(|e| anyhow::anyhow!("open forwarded-tcpip: {e}"))?;
        Ok(channel.into_stream())
    }

    /// 一次提交改了這些 port 的主人（`crate::ports::changes`；在寫入連線還沒放手的時候叫，見 `crate::ports`）。一個步驟，拿著
    /// `ports_held`：發布現在的主人，並把這些 port 的名單上為別的目的地登記的一切拿掉（帶著的、等著的，不管是用通道金鑰還是
    /// 擁有者的個人金鑰開的；進行中的更換也是）；已經屬於新主人的留著。登記轉發也拿這把鎖，所以不是在這之前登記、被這裡
    /// 拿掉，就是在這之後、因為目的地不對被擋下。帶著 port 的那一段連線紀錄在這裡就收（`records`）。
    /// A commit changed these ports' owners (`crate::ports::changes`; called while the writer connection is still held, see
    /// `crate::ports`). One step under `ports_held`: the current owners are published, and everything in these ports' lines
    /// registered for another destination is taken away (carrying or waiting, whether opened with the tunnel key or the
    /// owner's personal key; a replacement under way too); what already belongs to the new owner stays. Registering a
    /// forward takes the same lock, so a forward is either registered
    /// before and taken here, or comes after and is refused for its destination. The carrier's period of the
    /// connection records closes here (`records`).
    pub fn publish(&self, changes: &[crate::ports::Owned]) -> Withdrawn {
        let mut held = self.ports_held.locked();
        self.ports.publish(changes);
        let mut out = Withdrawn::default();
        for &(port, owner) in changes {
            let Ok(port) = u16::try_from(port) else { continue };
            let carried = held.get(&port).and_then(|p| p.line.carrier().map(|f| (f.conn_id, f.dev.tunnel_id)));
            let (gone, _) = self.change_in(&mut held, port, |l| {
                l.abandon();
                l.keep(|f| Some(f.dev) == owner)
            });
            for f in gone {
                if carried == Some((f.conn_id, f.dev.tunnel_id)) {
                    out.released.push((port, f.dev.tunnel_id));
                }
                out.handles.entry(f.conn_id).or_insert_with(|| f.handle.clone());
            }
        }
        drop(held);
        if !out.released.is_empty() {
            self.publish_status();
        }
        out
    }

    /// Telepy 關掉一條連線，唯一的一條路：把「為什麼」排進去（最多等 [`CUT_WORD`]），給對方一點時間自己走
    /// （`Config::gateway_close_leave`，`GATEWAY_CLOSE_LEAVE_SECS`，預設 3 秒：它的人才看得到原因，而不是「連線被重設」），
    /// 還在就丟掉這條連線的整個 session（[`serve`] 等著 `closers` 裡它的那一個；丟掉 = socket 關了、handler 被 drop、
    /// 它佔的都放掉）。不等：叫的人馬上往下走。
    ///
    /// 為什麼不靠對方：russh 送出 DISCONNECT 之後會一直等對方先關（這裡沒有閒置時限：慢線路上的大檔會被誤切，sshd 預設
    /// 也沒有），`disconnect` 自己又排在一個有上限、那時可能沒人讀的佇列裡。等其中任何一個，一台睡著的筆電、一條斷了的
    /// 線路、或一條故意不理的連線，就能讓叫的人（一個 HTTP 請求、每 10 秒一輪的檢查）停在那裡，自己也一直佔著位置
    /// （還沒登入的佔的是「未登入」的名額）。丟掉 session 對任何狀態都有效：金鑰交換到一半、卡在寫、等對方關、
    /// 卡在把資料交給一條塞住的 channel。那句「為什麼」只是盡量送：對方聽不到的時候，它看到的就是連線斷了。
    ///
    /// The one way Telepy closes a connection: the reason is queued (at most [`CUT_WORD`]), the other end gets
    /// a moment to leave by itself (`Config::gateway_close_leave`, `GATEWAY_CLOSE_LEAVE_SECS`, 3 s unless set: so its
    /// person reads the reason, not "connection reset"), and if it is still there the connection's whole session is
    /// dropped ([`serve`] waits on its entry in `closers`; dropped = the socket is closed, the handler drops,
    /// everything it held is let go). Nothing waits: the caller goes on at once.
    ///
    /// Why not rely on the other end: after DISCONNECT russh waits for the other end to close first (no inactivity
    /// limit here: it would cut a large file on a slow line, and sshd has none by default either), and `disconnect`
    /// itself queues behind a bounded queue nobody may be reading by then. Waiting for either lets a laptop that is
    /// asleep, a line that is dead, or a connection that does not care hold up whoever called (an HTTP request, the
    /// 10 s pass) and keep its own place (an unauthenticated one keeps its slot). Dropping the session works in every
    /// state: mid key exchange, stuck in a write, waiting for the other end to close, stuck handing data to a channel
    /// that is full. The reason is best effort: an other end that cannot hear it just sees the connection go.
    fn close(&self, conn_id: u64, handle: Handle, reason: &str) {
        let closer = self.closers.get(&conn_id).map(|c| c.clone());
        let reason = reason.to_string();
        let leave = self.config.gateway_close_leave;
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            if let Some(closer) = closer {
                closer.cancel();
            }
            return;
        };
        rt.spawn(async move {
            let _ = tokio::time::timeout(CUT_WORD, handle.disconnect(Disconnect::ByApplication, reason, String::new())).await;
            if let Some(closer) = closer {
                tokio::time::sleep(leave).await;
                closer.cancel();
            }
        });
    }

    /// 斷開 [`Self::publish`] 拿走的連線，補記它們放掉的 port（它們斷線時已經找不到了）；回傳斷了幾條。/ Disconnect what
    /// [`Self::publish`] took and log the ports it released (their disconnect no longer finds them);
    /// returns how many connections were cut.
    pub async fn cut(&self, withdrawn: Withdrawn, reason: &str) -> usize {
        for (conn_id, handle) in &withdrawn.handles {
            self.close(*conn_id, handle.clone(), reason);
        }
        for (port, tunnel) in withdrawn.released {
            self.event("forward_released", None, Some(port), Some(tunnel), format!("Remote forward on port {port} released (the port changed hands)")).await;
        }
        withdrawn.handles.len()
    }

    /// 即時的「連上時間」是這一段的開始（跟連線歷史那一列同一個值），不是 SSH 連線認證的時間 —— 交接退回的那條連線早就
    /// 認證了，但從退回才開始帶著這個 port。/ The live "connected since" is the period's start (the same value as its history
    /// row), not when the SSH connection authenticated: a connection a handover returns to authenticated long before,
    /// but carries the port only from the return.
    ///
    /// 拿著 `ports_held` 讀：轉發和它這一段一起換，所以一筆端點不會一半是舊的、一半是新的。呼叫的人不能拿著它。
    /// Read under `ports_held`: a forward and its period change together, so an endpoint is never half old, half new.
    /// Callers must not hold it.
    fn publish_status(&self) {
        let held = self.ports_held.locked();
        self.status.set_listen_ports(held.iter().filter(|(_, p)| p.line.carrier().is_some()).map(|(port, _)| *port).collect());
        let endpoints = held
            .iter()
            .filter_map(|(port, p)| {
                let mut ep = self.conns.get(&p.line.carrier()?.conn_id)?.endpoint();
                if let Some((_, period)) = &p.period {
                    ep.since = period.started.clone();
                }
                Some((*port, ep))
            })
            .collect();
        self.status.set_endpoints(endpoints);
    }

    /// 裝置的公網 IP 換了。先用離線 GeoIP 看新舊位址差在哪（[`crate::geoip::compare`]）：
    /// - 同一個網路業者、國家沒變 = ISP 換發的浮動 IP：只記一筆 `ip_rotated`，不通知、不發 webhook；
    /// - 換了業者 / 國家，或沒有資料分不出來：記 `ip_changed`、通知擁有者與 ADMIN sharee、發 webhook（可能搬了地方，
    ///   也可能金鑰被複製），payload 帶 `change` 與新舊位址的 `geo`。
    ///
    /// 只由連線紀錄的寫入者叫（`records`）。/ Called only by the connection records' writer (`records`).
    /// The device's public IP changed. Offline GeoIP grades it: the same network owner in the same country (an ISP
    /// handing out a new address) is only logged as `ip_rotated`; another network or country, or no data to tell, is
    /// logged as `ip_changed`, sent to the owner and ADMIN sharees and emitted as the webhook event, with `change`
    /// and both addresses' `geo`.
    async fn announce_ip_change(&self, port: u16, ch: &db::periods::IpChange, peer: Option<SocketAddr>) {
        let ip = ch.ip.as_str();
        use crate::geoip::{brief, place, Move};
        let (change, before, after) = self.geoip.moved(&ch.previous, ip);
        let base = format!("Tunnel {} now connects from {} (was {})", ch.tunnel_name, ip, ch.previous);
        let (from, to) = (place(before.as_ref()).unwrap_or_default(), place(after.as_ref()).unwrap_or_default());
        let message = match change {
            Move::SameNetwork => format!("{base}; same network ({to})"),
            Move::Network => format!("{base}; another network ({from} -> {to})"),
            Move::Country => format!("{base}; another country ({from} -> {to})"),
            Move::Unknown => base,
        };
        if change.routine() {
            self.event("ip_rotated", peer, Some(port), Some(ch.tunnel_id), message).await;
            return;
        }
        self.event("ip_changed", peer, Some(port), Some(ch.tunnel_id), message.clone()).await;
        let mut users = vec![ch.owner_id];
        users.extend(db::sharing::admin_sharee_ids(&self.db, ch.tunnel_id).await.unwrap_or_default());
        let (geo, previous_geo) = (brief(after.as_ref()), brief(before.as_ref()));
        self.hub.notify_users(
            users.clone(),
            &serde_json::json!({
                "action": "TUNNEL-IP-CHANGED",
                "tunnel_id": ch.tunnel_id,
                "tunnel_name": ch.tunnel_name,
                "ip": ip,
                "previous_ip": ch.previous,
                "change": change.as_str(),
                "geo": geo,
                "previous_geo": previous_geo,
                "details": message,
            }),
        );
        let tunnel = crate::webhooks::TunnelRef { id: ch.tunnel_id, name: ch.tunnel_name.clone(), reverse_port: i64::from(port) };
        self.webhooks.emit(
            crate::webhooks::Event::new(crate::webhooks::Kind::TunnelIpChanged)
                .tunnel_ref(tunnel)
                .to(users, None)
                .data(serde_json::json!({ "ip": ip, "previous_ip": ch.previous, "change": change.as_str(), "geo": geo, "previous_geo": previous_geo })),
        );
    }

    /// 筆電經 gateway 連到裝置（使用者金鑰的 direct-tcpip）：算進「誰在用這條隧道」。
    /// A laptop reaching a device through the gateway counts as using that tunnel.
    /// 走哪個 port 進來的也記下（即時 session 清單上看得到）。/ Which port it came in on is kept too (shown in the live sessions).
    /// `key` = 登入這條連線的個人金鑰：金鑰不在了，這個 session 就結束（`crate::access_recheck`）。
    /// `key` = the personal key that signed this connection in: once it is gone the session ends (`crate::access_recheck`).
    async fn ssh_presence(&self, user_id: i64, tunnel_id: i64, peer: SocketAddr, transport: Transport, key: Option<&str>) -> Option<PresenceGuard> {
        let user = db::users::by_id(&self.db, user_id).await.ok().flatten()?;
        let ip = Some(peer.ip().to_canonical().to_string());
        Some(self.presence.join(presence::Entry::new(tunnel_id, user_id, &user.username, presence::Kind::Ssh, ip).via(transport.via()).signed_in_with(key)))
    }

    /// 金鑰 → 身分（InternalKeysView 的規則，但不含服務金鑰）。
    async fn identify(&self, bare: &str) -> anyhow::Result<Option<Identity>> {
        let like = key_pattern(bare);
        if let Some(t) = db::tunnels::by_key_prefix(&self.db, &like).await? {
            // 也是擁有者自己（沒到期）的個人金鑰？是的話這條連線也能當人用。只認同一個人的：別人的個人金鑰
            // 本來就登記不成裝置金鑰，舊資料也不給。
            // Also the owner's own (unexpired) personal key? Then the connection may act as that person too. Only the
            // same person's: another user's personal key cannot become a device key, and old rows don't count either.
            let person = db::keys::user_key_owner_by_prefix(&self.db, &like).await? == Some(t.user_id) && self.person_allowed(t.user_id).await?;
            return Ok(Some(Identity::Tunnel { dev: Device::of(&t), user_id: t.user_id, person }));
        }
        if let Some(uid) = db::keys::user_key_owner_by_prefix(&self.db, &like).await? {
            if !self.person_allowed(uid).await? {
                return Ok(None);
            }
            let has_tunnels = !db::tunnels::keys_for_user(&self.db, uid).await?.is_empty();
            let has_shares = db::sharing::user_has_any_share(&self.db, uid).await?;
            if has_tunnels || has_shares {
                return Ok(Some(Identity::User { user_id: uid }));
            }
            tracing::info!(user_id = uid, "gateway: user key owner has no tunnels and no shares; rejected");
            return Ok(None);
        }
        Ok(None)
    }

    /// 以個人金鑰登入的連線，現在為什麼不能再以這個人的身分做事（None = 可以）：那把金鑰要還是這個人沒到期的個人金鑰
    /// （[`crate::access_recheck::key_gone`]），這個人現在也要還能用個人金鑰（[`person_allowed`](Self::person_allowed)）。
    /// 登入時問一次不夠：連線可以留很久（OpenSSH 的 ControlMaster；`telepy ssh` 自己留 5 分鐘），而刪金鑰正是筆電不見時
    /// 做的事。以人的身分做的每一件事都問這一個：開到裝置的通道、登記轉發、招呼。
    /// Why a connection signed in with a personal key may no longer act as that person (None = it may): the key has to
    /// be an unexpired personal key of theirs still, and they must still be allowed to use personal keys. Asking once
    /// at sign-in is not enough: a connection can be kept for long (OpenSSH's ControlMaster; `telepy ssh` keeps one
    /// for 5 minutes), and deleting a key is what one does when a laptop is lost. Everything done as the person asks
    /// this one question: a channel to a device, a forward, the greeting.
    async fn not_person(&self, user_id: i64, key: &str) -> anyhow::Result<Option<NotPerson>> {
        if let Some(gone) = crate::access_recheck::key_gone(&self.db, user_id, key).await? {
            return Ok(Some(NotPerson::Key(gone)));
        }
        Ok((!self.person_allowed(user_id).await?).then_some(NotPerson::NotAllowed))
    }

    /// 只以人的身分登入的連線有幾條（沒有任何 session 也算）。/ How many connections are signed in as a person only
    /// (with or without a session on them).
    pub fn person_conns(&self) -> usize {
        self.conns.iter().filter(|c| matches!(c.identity, Identity::User { .. })).count()
    }

    /// 關掉不能再當那個人的連線（`user_id` = 只看這個人的）；回關了幾條。只以人的身分登入的才關：也是裝置的那種
    /// （裝置金鑰同時是擁有者的個人金鑰）留著當裝置，它以人的身分做的事由 [`not_person`](Self::not_person) 擋。
    /// 讀不到資料庫 = 先留著，下一輪再看。
    /// Close the connections that may no longer be that person (`user_id` = this person's only); returns how many.
    /// Only those signed in as a person alone: one that is a device too (a device key that is also its owner's personal
    /// key) stays as the device, and what it does as a person is stopped by [`not_person`](Self::not_person). An
    /// unreadable database = left for the next pass.
    pub async fn cut_persons_gone(&self, user_id: Option<i64>) -> usize {
        let conns: Vec<(u64, i64, String, SocketAddr, Handle)> = self
            .conns
            .iter()
            .filter_map(|c| match (&c.identity, &c.key) {
                (Identity::User { user_id: uid }, Some(key)) if user_id.is_none_or(|u| u == *uid) => Some((*c.key(), *uid, key.clone(), c.peer, c.handle.clone())),
                _ => None,
            })
            .collect();
        let mut cut: usize = 0;
        for (conn_id, uid, key, peer, handle) in conns {
            let Ok(Some(no)) = self.not_person(uid, &key).await else { continue };
            // 伺服器這一邊現在就收掉，不等對方：它登記的轉發放掉（真的裝置才接得回來）、從名單拿掉（下一輪不會再找到它）。
            // 對方不關連線也一樣：筆電睡著了、斷網了，或根本不理會。連線真的結束時 `Drop` 再收一次，那時已經沒有東西可收。
            // The server's own side is taken down now, without waiting for the other end: the forwards it registered are
            // let go (so the real device can take the port back) and it leaves the list (the next pass finds it no
            // more). The same when the other end never closes: a laptop asleep, off the network, or one that ignores
            // the word. `Drop` does this once more when the connection really ends, and finds nothing left.
            let Disconnected { released, passed_on, info } = self.on_disconnect(conn_id);
            if info.is_none() {
                continue;
            }
            let who = db::users::by_id(&self.db, uid).await.ok().flatten().map_or_else(|| format!("user {uid}"), |u| u.username);
            self.event("session_ended", Some(peer), None, None, format!("Gateway connection of {who} from {} port {} closed: {}", peer.ip(), peer.port(), no.why())).await;
            for (p, tunnel) in released {
                self.event("forward_released", Some(peer), Some(p), Some(tunnel), format!("Remote forward on port {p} released ({} port {}: {})", peer.ip(), peer.port(), no.why())).await;
            }
            for p in passed_on {
                self.event("handover", Some(peer), Some(p), None, format!("Remote forward on port {p} moved to the next connection in line ({} port {}: {})", peer.ip(), peer.port(), no.why())).await;
            }
            // 告訴對方為什麼、不等它，它不走就由這一邊關掉（[`Self::close`]）。/ The other end is told why, nobody waits
            // for it, and if it does not leave this side shuts it ([`Self::close`]).
            self.close(conn_id, handle, no.why());
            cut = cut.saturating_add(1);
        }
        cut
    }

    /// 這個人現在可以用個人金鑰經 gateway 連裝置嗎（帳號啟用、功能沒關）。
    /// Whether this person may use a personal key through the gateway now (account active, feature on).
    async fn person_allowed(&self, uid: i64) -> anyhow::Result<bool> {
        let Some(user) = db::users::by_id(&self.db, uid).await? else { return Ok(true) };
        // 停用的帳號：金鑰還在，但不能再經 gateway 連裝置。/ A disabled account's keys stay but are refused.
        if !user.is_active {
            tracing::info!(user_id = uid, "gateway: the key's account is disabled; rejected");
            return Ok(false);
        }
        // 功能權限：「個人 SSH 金鑰」被關掉的人不能用金鑰經 gateway 連裝置。/ Personal SSH keys turned off: refused.
        if !self.features.allowed(&user, crate::features::Feature::KeysPersonal).await? {
            tracing::info!(user_id = uid, "gateway: personal SSH keys are turned off for this user; rejected");
            return Ok(false);
        }
        Ok(true)
    }

    /// 這個身分在 `requested` 上要求 reverse forward，是為哪個目的地：隧道金鑰已經認出是哪條隧道，裝置要求哪個號碼都無所謂
    /// （0 也行），一律是隧道自己的；使用者金鑰認不出隧道，要求的得是自己擁有的隧道的號碼。被分享的人不行，否則裝置離線時可以
    /// 佔住該 port 冒充裝置。None = 不准。
    /// Which destination a reverse forward on `requested` is for: a tunnel key identifies the tunnel, so whatever number
    /// the device asks for (0 included) it is the tunnel's own; a user key cannot, so it has to ask for the number of a
    /// tunnel the user owns. A sharee may not, or they could hold the port and pose as the device while it is offline.
    /// None: refused.
    async fn forward_for(&self, id: &Identity, requested: u32) -> anyhow::Result<Option<Device>> {
        Ok(match id {
            Identity::Tunnel { dev, .. } => Some(*dev),
            Identity::User { user_id } => db::tunnels::by_port(&self.db, i64::from(requested)).await?.filter(|t| requested != 0 && t.user_id == *user_id).map(|t| Device::of(&t)),
        })
    }

    /// `direct-tcpip` 的名稱 → 隧道。OpenSSH 會把 `HostName` 轉成小寫再放進 ProxyCommand 的 `%h`（`MyBox` 到這裡是
    /// `mybox`），所以不分大小寫：完全相同的排前面，挑第一條這個身分有權連的；都沒有權限就回完全相同的那條（沒有完全相同、
    /// 又只有一條時就是那條），拒絕才記在對的隧道上。只差大小寫又都能連的兩條：完全相同的那條。
    /// A `direct-tcpip` name → the tunnel. OpenSSH lowercases `HostName` before ProxyCommand's `%h` (`MyBox`
    /// arrives as `mybox`), so case is ignored: exact first, then the first match this identity may reach; with none
    /// reachable, the exact match (else the only one), so a refusal is logged on the right tunnel.
    async fn by_name(&self, id: Option<&Identity>, name: &str) -> anyhow::Result<Option<db::tunnels::Tunnel>> {
        let mut matches = db::tunnels::by_name_ignoring_case(&self.db, name).await?;
        if let Some(user_id) = id.and_then(Identity::person) {
            for t in &matches {
                if self.reaches(user_id, t).await? {
                    return Ok(Some(t.clone()));
                }
            }
        }
        let exact = matches.iter().position(|t| t.host_friendly_name == name).or((matches.len() == 1).then_some(0));
        Ok(exact.map(|i| matches.swap_remove(i)))
    }

    /// 這個人能不能經 gateway 連到這條隧道的裝置（direct-tcpip 與招呼的裝置清單共用）：擁有者、ADMIN sharee，或至少有一個允許
    /// 帳號的 sharee。只看狀態的 sharee（沒有允許帳號）連不到裝置的 sshd：允許清單是唯一邊界（裝置分不出 Telepy 使用者），
    /// 沒有金鑰他登不進去，但裝置若開了密碼登入就能一直試。
    /// Whether this person may reach the tunnel's device through the gateway (direct-tcpip and the greeting's list):
    /// owner, ADMIN sharee, or a sharee with at least one allowed account; a status-only sharee never reaches the
    /// device's sshd.
    async fn reaches(&self, user_id: i64, t: &db::tunnels::Tunnel) -> anyhow::Result<bool> {
        if t.user_id == user_id {
            return Ok(true);
        }
        let Some(share) = db::sharing::get_live(&self.db, t.id, user_id).await? else { return Ok(false) };
        let eff = crate::permissions::effective(user_id, t.user_id, Some(share.permission()));
        Ok(crate::permissions::can_reach_device(eff, !db::sharing::allowed_usernames(&self.db, share.id).await?.is_empty()))
    }

    /// 招呼全文：使用者的語言、名稱、能連的裝置（照名稱排序）。/ The greeting in the user's language with their reachable devices.
    async fn greeting(&self, user_id: i64, tty: bool) -> anyhow::Result<String> {
        let username = db::users::by_id(&self.db, user_id).await?.map(|u| u.username).unwrap_or_default();
        let settings = db::users::settings_for(&self.db, user_id).await?;
        let language = settings.as_ref().and_then(|s| s.language.clone());
        let clip = settings.as_ref().and_then(|s| crate::mascot::clip_color(crate::mascot::clip_name(&s.tapi_color, crate::mascot::unix_day())));
        let mut names = Vec::new();
        for t in db::tunnels::visible_to(&self.db, user_id).await? {
            if self.reaches(user_id, &t).await? {
                names.push(t.host_friendly_name);
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        Ok(greeting::text(greeting::Lang::from_setting(language.as_deref()), &username, &names, tty, self.config.public_base().as_deref(), clip))
    }

    /// 把這條連線的轉發收進 port 的名單（不綁本機 port）；回傳它是不是帶著這個 port 的那條（不是 = 更換服務時排著等的新服務）。
    /// Take this connection's forward into the port's line (nothing is bound locally); returns whether it carries the port
    /// (if not, it is the new service waiting during a replacement).
    fn register_forward(&self, conn_id: u64, address: &str, port: u16, client_port: u32, handle: Handle, dev: Device) -> anyhow::Result<bool> {
        let install = self.conns.get(&conn_id).filter(|c| c.identity.tunnel_id().is_some()).and_then(|c| c.install.clone());
        let fwd = Arc::new(Forward { port, address: address.to_string(), client_port, conn_id, install, handle, dev });
        let mut held = self.ports_held.locked();
        // 這條連線已經不在名單上了（被關掉、或剛斷線）：[`Self::on_disconnect`] 在同一把鎖裡把它拿掉，所以這裡看到的是定案。
        // 收下的話，這個轉發不會有人放掉。/ The connection is off the list (closed, or just gone): [`Self::on_disconnect`]
        // removes it under this same lock, so what is seen here is final. Taken in, nobody would ever let this forward go.
        if !self.conns.contains_key(&conn_id) {
            bail!("this connection was closed");
        }
        // 認出身分之後通道換了號碼或金鑰（[`Self::publish`] 也拿這把鎖）：這個轉發是為舊的目的地要的。/ The tunnel got another
        // number or key after the identity was looked up ([`Self::publish`] takes this lock too): this is for the old
        // destination.
        if !self.ports.current(dev) {
            bail!("the port changed hands after this connection logged in");
        }
        let (admitted, moved) = self.change_in(&mut held, port, |l| l.admit(fwd).map(|()| l.carrier().is_some_and(|f| f.conn_id == conn_id)));
        drop(held);
        if moved {
            self.publish_status();
        }
        admitted.map_err(|why| match why {
            line::Refused::Taken => anyhow::anyhow!("port {port} is already forwarded by another live connection"),
            line::Refused::Reserved => anyhow::anyhow!("port {port} is being handed over to the tunnel's new service"),
        })
    }

    /// 連線自己取消 forward（`cancel-tcpip-forward`）：退出名單，連線還在。/ A connection cancels its forward: it leaves the
    /// line, the connection stays.
    fn unregister_forward(&self, conn_id: u64, port: u16) -> bool {
        !self.change(port, |l| l.keep(|f| f.conn_id != conn_id)).0.is_empty()
    }

    /// 斷線：退出它在的每一個名單；它帶著的 port 由名單上下一個有資格的接著帶。/ Disconnect: it leaves every line it is in; a
    /// port it carried goes on with the next eligible one in line.
    fn on_disconnect(&self, conn_id: u64) -> Disconnected {
        let (mut released, mut passed_on) = (Vec::new(), Vec::new());
        let info;
        {
            let mut held = self.ports_held.locked();
            // 在同一把鎖裡離開名單：[`Self::register_forward`] 看到「不在名單上」就不會再收它的轉發。
            // Off the list under the same lock: [`Self::register_forward`] takes no forward in for a connection it does not find there.
            info = self.conns.remove(&conn_id).map(|(_, v)| v);
            let its: Vec<u16> = held.iter().filter(|(_, p)| p.line.of(conn_id).is_some()).map(|(port, _)| *port).collect();
            for port in its {
                let (gone, moved) = self.change_in(&mut held, port, |l| l.keep(|f| f.conn_id != conn_id));
                if moved && held.get(&port).is_some_and(|p| p.line.carrier().is_some()) {
                    passed_on.push(port);
                } else if moved {
                    released.extend(gone.iter().map(|f| (port, f.dev.tunnel_id)));
                }
            }
        }
        self.publish_status();
        Disconnected { released, passed_on, info }
    }

    /// 每條 forward 開一條 forwarded-tcpip 通道、讀裝置 sshd banner 的第一個 byte，當作 RTT。
    pub async fn probe_latency(&self) -> HashMap<u16, f64> {
        let forwards = self.carriers();
        let probed: Vec<u16> = forwards.iter().map(|f| f.port).collect();
        let probes = forwards.into_iter().map(|f| async move {
            let started = Instant::now();
            let res = tokio::time::timeout(PROBE_TIMEOUT, async {
                let ch = f.handle.channel_open_forwarded_tcpip(f.address.clone(), f.client_port, "127.0.0.1", 0).await.map_err(|e| anyhow::anyhow!("{e}"))?;
                let mut s = ch.into_stream();
                let mut b = [0u8; 1];
                let n = s.read(&mut b).await?;
                if n == 0 {
                    bail!("eof before banner");
                }
                Ok::<_, anyhow::Error>(())
            })
            .await;
            match res {
                Ok(Ok(())) => Some((f.port, (started.elapsed().as_secs_f64() * 10000.0).round() / 10.0)),
                _ => None,
            }
        });
        let results = futures::future::join_all(probes).await;
        let map: HashMap<u16, f64> = results.into_iter().flatten().collect();
        let before = self.status.degraded_ports();
        self.status.record_probes(&probed, map.clone());
        self.log_health_changes(&before, &self.status.degraded_ports()).await;
        map
    }

    /// 降級 / 恢復寫進 gateway 事件（隧道的 Logs 頁看得到）。forward 已經不在的不記：斷線事件已經說明了。
    /// Degraded / recovered go to the gateway events (the tunnel's Logs); ports whose forward is gone are skipped.
    async fn log_health_changes(&self, before: &HashSet<u16>, after: &HashSet<u16>) {
        for port in after.difference(before) {
            let tunnel_id = db::tunnels::by_port(&self.db, i64::from(*port)).await.ok().flatten().map(|t| t.id);
            let n = self.status.probe_failures(*port);
            self.event("degraded", None, Some(*port), tunnel_id, format!("Tunnel on port {port} is up but the device's SSH server is not answering ({n} probes in a row failed)")).await;
        }
        for port in before.difference(after) {
            if !self.has_forward(*port) {
                continue;
            }
            let tunnel_id = db::tunnels::by_port(&self.db, i64::from(*port)).await.ok().flatten().map(|t| t.id);
            self.event("recovered", None, Some(*port), tunnel_id, format!("The device's SSH server answers again on port {port}")).await;
        }
    }

    pub async fn run_probes(self: Arc<Self>, interval: Duration) {
        loop {
            tokio::time::sleep(interval).await;
            self.probe_latency().await;
        }
    }
}

/// direct-tcpip channel ↔ forwarded-tcpip channel（使用者金鑰的 `ssh -W`）。向裝置開 forwarded-tcpip 有期限
/// （`Config::device_direct_open`，`ssh::open`）：裝置的傳輸活著卻不回答時，關掉筆電那條 channel（筆電的 ssh 說
/// 連線被關了），這個 task 與它的「使用中」跟著結束。/ The forwarded-tcpip open to the device has a deadline: when the
/// device never answers, the laptop's channel is closed and this task (with its presence) ends.
async fn bridge_channels(fwd: Arc<Forward>, client: Channel<Msg>, originator: String, originator_port: u32, quiet: Duration, open_limit: Duration) -> anyhow::Result<()> {
    use crate::ssh::open::{self, Kind, OpenError};
    let opened = open::within(Kind::DirectTcpip, open_limit, fwd.handle.channel_open_forwarded_tcpip(fwd.address.clone(), fwd.client_port, originator, originator_port)).await;
    let device = match opened {
        Ok(c) => c,
        Err(e) => {
            let _ = open::cleanup(client.close()).await;
            return Err(match e {
                OpenError::Unanswered(u) => anyhow::Error::new(u).context("open forwarded-tcpip"),
                OpenError::Ssh(e) => anyhow::anyhow!("open forwarded-tcpip: {e}"),
            });
        }
    };
    // 不是 `copy_bidirectional`：一頭不在了、另一個方向卡在寫入時它永遠不回傳（見 `crate::relay`）。
    // Not `copy_bidirectional`: with one side gone and the other direction stuck in a write it never returns (see `crate::relay`).
    crate::relay::both(client.into_stream(), device.into_stream(), quiet).await;
    Ok(())
}

pub struct GatewayHandler {
    gw: Arc<Gateway>,
    conn_id: u64,
    peer: SocketAddr,
    transport: Transport,
    identity: Option<Identity>,
    offered: Option<String>,
    /// 登入名稱帶的安裝代號。/ The install id the login name carried.
    install: Option<String>,
    /// 登入名稱帶的加入標記。/ The join tag the login name carried.
    tag: Option<String>,
    key_desc: String,
    authed: Arc<AtomicBool>,
    /// 開著的招呼 channel → 有沒有要過 pty。/ Open greeting channels → whether a pty was asked for.
    greetings: HashMap<ChannelId, bool>,
    /// 這條連線已經說過「這條通道在我這邊被移除了」（[`leave`]）：一條連線只能說一次，說過之後通道金鑰再也開不了 session。
    /// This connection has said its tunnel was removed there ([`leave`]): once a connection, after which a tunnel key
    /// gets no further session on it.
    left_said: bool,
    /// 「還沒認證」的位置：認證成功時還回去，否則連線結束（handler 被 drop）時還。
    /// The unauthenticated slot: given back on authentication, else when the connection ends (the handler drops).
    preauth_slot: Option<preauth::Slot>,
}

/// 一條連線最多同時開幾個招呼 channel。/ Greeting channels open at once per connection.
const MAX_GREETINGS: usize = 2;

impl GatewayHandler {
    /// 這條連線現在不能再當它登入時的那個人了嗎（None = 可以，或它本來就不是以人的身分登入）。
    /// Whether this connection may no longer be the person it signed in as (None = it may, or it never was one).
    /// 查不到（資料庫讀不到）= 這一件事不給做（[`NotPerson::Unread`]），而不是讓整條連線斷掉：同一條連線可能也是
    /// 一台裝置，它的轉發不該因為一次讀不到就沒了。
    /// A look that fails (the database did not answer) refuses this one thing ([`NotPerson::Unread`]) instead of ending
    /// the whole connection: the same connection may be a device as well, and its forward must not go for one failed read.
    async fn not_person(&self) -> Option<NotPerson> {
        let (Some(user_id), Some(key)) = (self.identity.as_ref().and_then(Identity::person), self.offered.as_deref()) else { return None };
        if self.authed.load(Ordering::SeqCst) && !self.gw.conn_alive(self.conn_id) {
            return Some(NotPerson::Closed);
        }
        match self.gw.not_person(user_id, key).await {
            Ok(no) => no,
            Err(e) => {
                tracing::warn!(user_id, error = %e, "gateway: cannot check a personal key's connection");
                Some(NotPerson::Unread)
            }
        }
    }

    /// 招呼一個 shell / exec 要求：印出招呼、exit 1、關掉。什麼都不執行。
    /// Answer a shell / exec request: print the greeting, exit 1, close. Nothing is run.
    async fn greet(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), anyhow::Error> {
        let Some(tty) = self.greetings.remove(&channel) else {
            session.channel_failure(channel)?;
            return Ok(());
        };
        // 招呼會列出這個人連得到的裝置：不能再當這個人的連線看不到。/ The greeting lists the devices this person
        // reaches: a connection that may no longer be them does not get it.
        let user_id = match self.identity.as_ref().and_then(Identity::person) {
            Some(user_id) if self.not_person().await.is_none() => user_id,
            _ => {
                session.channel_failure(channel)?;
                session.close(channel)?;
                return Ok(());
            }
        };
        session.channel_success(channel)?;
        let text = match self.gw.greeting(user_id, tty).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = %e, "gateway: cannot build the greeting");
                greeting::text(greeting::Lang::En, "", &[], tty, None, None)
            }
        };
        session.data(channel, text.into_bytes())?;
        session.exit_status_request(channel, 1)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }
}

/// 登入名稱裡的安裝代號與加入標記。/ The install id and join tag of a login name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Login {
    pub install: Option<String>,
    pub tag: Option<String>,
}

/// 登入名稱：`telepy`、`telepy-<安裝代號>`（`device_install::plan::tagged_user` 產生的），或 `telepy-<代號>.<標記>`：
/// 一行指令加入（重新加入）裝上的服務帶著那次加入的標記，驗證只認帶著它的連線，所以斷了又自己連回來的舊服務不會被
/// 當成換上的新服務。不是 gateway 的使用者 = None。純函式。
/// A login name: `telepy`, `telepy-<install id>` (made by `device_install::plan::tagged_user`), or
/// `telepy-<id>.<tag>`: the service a one-command join (or rejoin) installed carries that join's tag, and the check only
/// counts a connection with it, so an old service that dropped and reconnected on its own is never taken for its
/// replacement. None when it is not the gateway's user. Pure.
pub fn parse_login(gateway_user: &str, user: &str) -> Option<Login> {
    if user == gateway_user {
        return Some(Login::default());
    }
    let rest = user.strip_prefix(gateway_user).and_then(|rest| rest.strip_prefix('-'))?;
    let (id, tag) = match rest.split_once('.') {
        Some((id, tag)) => (id, Some(tag)),
        None => (rest, None),
    };
    if !crate::device_install::names::is_id(id) || tag.is_some_and(|t| !crate::join::is_login_tag(t)) {
        return None;
    }
    Some(Login { install: Some(id.to_string()), tag: tag.map(str::to_string) })
}

impl Handler for GatewayHandler {
    type Error = anyhow::Error;

    async fn auth_publickey_offered(&mut self, user: &str, offer: russh::server::PublicKeyOffer<'_>) -> Result<Auth, Self::Error> {
        let key = offer.public_key;
        let Some(login) = self.gw.login_install(user) else {
            self.gw.preauth_event("invalid_user", self.peer, format!("Invalid user {user} from {} port {}", self.peer.ip(), self.peer.port())).await;
            return Ok(Auth::reject());
        };
        let bare = bare_key(key)?;
        match self.gw.identify(&bare).await? {
            Some(id) => {
                self.identity = Some(id);
                self.install = login.install;
                self.tag = login.tag;
                self.offered = Some(bare);
                self.key_desc = format!("{} {}", alg_label(key), key.fingerprint(HashAlg::Sha256));
                Ok(Auth::Accept)
            }
            None => {
                let _ = self.gw.refused.send(bare.as_str().into());
                // 到期的個人金鑰：講清楚是到期，不是不認得。/ An expired personal key says so, not just "failed".
                if let Ok(Some((name, at))) = db::keys::expired_user_key_by_prefix(&self.gw.db, &key_pattern(&bare)).await {
                    self.gw.event("expired_key", Some(self.peer), None, None, format!("Expired key {} (expired {at} UTC) for {user} from {} port {} ssh2: {} {}", crate::util::quoted(&name), self.peer.ip(), self.peer.port(), alg_label(key), key.fingerprint(HashAlg::Sha256))).await;
                    return Ok(Auth::reject());
                }
                self.gw.event("failed_publickey", Some(self.peer), None, None, format!("Failed publickey for {user} from {} port {} ssh2: {} {}", self.peer.ip(), self.peer.port(), alg_label(key), key.fingerprint(HashAlg::Sha256))).await;
                Ok(Auth::reject())
            }
        }
    }

    async fn auth_publickey(&mut self, user: &str, verified: russh::server::VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        let key = verified.public_key;
        // 簽章階段的名稱要跟問金鑰時的一樣（代號不能中途換）。/ The name must be the one the key was offered under.
        if self.gw.login_install(user) != Some(Login { install: self.install.clone(), tag: self.tag.clone() }) || self.identity.is_none() {
            return Ok(Auth::reject());
        }
        let bare = bare_key(key)?;
        if self.offered.as_deref() == Some(bare.as_str()) {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_succeeded(&mut self, session: &mut Session) -> Result<(), Self::Error> {
        self.authed.store(true, Ordering::SeqCst);
        // 認證過了：把「還沒認證」的位置還回去。/ Authenticated: give the unauthenticated slot back.
        self.preauth_slot.take();
        if let Some(id) = &self.identity {
            self.gw.conns.insert(self.conn_id, ConnInfo { peer: self.peer, identity: id.clone(), since: crate::util::now_db(), transport: self.transport, install: self.install.clone(), tag: self.tag.clone(), key: self.offered.clone(), handle: session.handle() });
        }
        let tunnel_id = self.identity.as_ref().and_then(Identity::tunnel_id);
        // 使用者金鑰：記下最後使用時間與來源（金鑰頁顯示）。/ Record when and from where a user key was last used.
        if let (Some(_), Some(bare)) = (self.identity.as_ref().and_then(Identity::person), &self.offered) {
            if let Err(e) = db::keys::touch_last_used(&self.gw.db, &key_pattern(bare), &self.peer.ip().to_string()).await {
                tracing::debug!(error = %e, "gateway: cannot record user key use");
            }
        }
        self.gw
            .event(
                "accepted",
                Some(self.peer),
                None,
                tunnel_id,
                format!(
                    "Accepted publickey for {} from {} port {} ssh2: {}{}",
                    self.gw.config.gateway_user,
                    self.peer.ip(),
                    self.peer.port(),
                    self.key_desc,
                    if matches!(self.transport, Transport::WebSocket { .. }) { " (over websocket)" } else { "" }
                ),
            )
            .await;
        Ok(())
    }

    async fn tcpip_forward(&mut self, address: &str, port: &mut u32, session: &mut Session) -> Result<bool, Self::Error> {
        let Some(id) = self.identity.clone() else { return Ok(false) };
        let requested = *port;
        let found = self.gw.forward_for(&id, requested).await?;
        let Some((dev, p)) = found.and_then(|dev| Some((dev, u16::try_from(dev.port).ok()?))) else {
            if let Some(key) = &self.offered {
                let _ = self.gw.refused.send(key.as_str().into());
            }
            self.gw.event("refused_forward", Some(self.peer), u16::try_from(requested).ok(), None, format!("Refused remote forward for port {requested} from {} port {} (not authorized)", self.peer.ip(), self.peer.port())).await;
            return Ok(false);
        };
        let tunnel_id = Some(dev.tunnel_id);
        // 以個人金鑰（不是裝置金鑰）要求的轉發：不能再當這個人就不給。不然金鑰刪掉之後，留著的連線還能在裝置離線時佔住
        // 這個 port、冒充那台裝置。
        // A forward asked for with a personal key (not a device key): refused once the connection may no longer be that
        // person. Otherwise a kept connection could, after its key was deleted, hold this port while the device is
        // offline and pose as it.
        if matches!(id, Identity::User { .. }) {
            if let Some(no) = self.not_person().await {
                self.gw.event("refused_forward", Some(self.peer), Some(p), tunnel_id, format!("Refused remote forward for port {p} from {} port {}: {}", self.peer.ip(), self.peer.port(), no.why())).await;
                return Ok(false);
            }
        }
        *port = u32::from(p);
        // 裝置要求了一個號碼（不是 0）時，它的 OpenSSH 只記得那個號碼：之後開 forwarded-tcpip 要用它。
        // A device that asked for a number (not 0) only remembers that one: forwarded-tcpip channels must use it.
        let client_port = if requested == 0 { u32::from(p) } else { requested };
        let asked = if requested != u32::from(p) { format!(" (the device asked for {requested})") } else { String::new() };
        match self.gw.register_forward(self.conn_id, address, p, client_port, session.handle(), dev) {
            Ok(false) => {
                self.gw.event("standby_forward", Some(self.peer), Some(p), tunnel_id, format!("Standby forward on port {p} from {} port {} (waiting to take over from the running connection)", self.peer.ip(), self.peer.port())).await;
                Ok(true)
            }
            Ok(true) => {
                self.gw.event("forward", Some(self.peer), Some(p), tunnel_id, format!("Remote forward registered on port {p} for {} port {}{asked}", self.peer.ip(), self.peer.port())).await;
                Ok(true)
            }
            Err(e) => {
                self.gw.event("refused_forward", Some(self.peer), Some(p), tunnel_id, format!("Refused remote forward for port {p} from {} port {}: {e}", self.peer.ip(), self.peer.port())).await;
                Ok(false)
            }
        }
    }

    async fn cancel_tcpip_forward(&mut self, _address: &str, port: u32, _session: &mut Session) -> Result<bool, Self::Error> {
        // 隧道金鑰：取消的是它自己的號碼（不管當初要求的是什麼）。/ A tunnel key cancels its own number.
        let own = match &self.identity {
            Some(Identity::Tunnel { dev, .. }) => dev.port,
            _ => i64::from(port),
        };
        let Ok(p) = u16::try_from(own) else { return Ok(false) };
        Ok(self.gw.unregister_forward(self.conn_id, p))
    }

    async fn channel_open_session(&mut self, channel: Channel<Msg>, reply: server::ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        // 個人金鑰只開來印招呼（最多同時 2 個），不配 pty、不執行任何東西。隧道金鑰（裝置）一次只能開一個，而且只為了說
        // 「這條通道在我這邊被移除了」（`leave`，一條連線一次）：shell、別的指令、subsystem 都失敗並關掉 channel，pty /
        // env / x11 的要求失敗。
        // A personal key gets a session only for the greeting (≤ 2 at once): no pty, nothing run. A tunnel key (a
        // device) gets one at a time, only to say its tunnel was removed there (`leave`, once a connection): a
        // shell, another command or a subsystem fails and closes the channel, and a pty / env / x11 request fails.
        let person = self.identity.as_ref().and_then(Identity::person).is_some();
        let limit = if person { MAX_GREETINGS } else { 1 };
        // 通道金鑰說過那句話之後就沒有別的事可做了。/ A tunnel key that has said the word has nothing left to do here.
        if self.identity.is_none() || self.greetings.len() >= limit || (!person && self.left_said) {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        self.greetings.insert(channel.id(), false);
        reply.accept().await;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(&mut self, channel: ChannelId, _term: &str, _cols: u32, _rows: u32, _pw: u32, _ph: u32, _modes: &[(russh::Pty, u32)], session: &mut Session) -> Result<(), Self::Error> {
        // 只記下「要了 pty」（招呼可以畫圖、上色）；什麼都不配。通道金鑰沒有招呼，連這個也不給。
        // Only remember a pty was asked for; nothing is allocated. A tunnel key has no greeting, so not even that.
        let person = self.identity.as_ref().and_then(Identity::person).is_some();
        match self.greetings.get_mut(&channel).filter(|_| person) {
            Some(tty) => {
                *tty = true;
                session.channel_success(channel)?;
            }
            None => session.channel_failure(channel)?,
        }
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        self.greet(channel, session).await
    }

    async fn exec_request(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        // 通道金鑰說「這條通道在我這邊被移除了」：只認這一個字。其他指令不看、不記、不執行。
        // A tunnel key saying its tunnel was removed there: the one word that is read. Any other command is neither
        // read, logged nor run.
        if let (true, Some(Identity::Tunnel { dev, .. })) = (leave::is_leave(data), self.identity.clone()) {
            if self.greetings.remove(&channel).is_none() {
                session.channel_failure(channel)?;
                return Ok(());
            }
            // 一條連線只說一次：握著金鑰的人不能在一條連線上一直重複。/ Once a connection: a key holder cannot
            // say it over and over on one.
            if std::mem::replace(&mut self.left_said, true) {
                session.channel_failure(channel)?;
                session.close(channel)?;
                return Ok(());
            }
            session.channel_success(channel)?;
            let left = self.gw.leave(dev, self.install.as_deref(), self.peer).await;
            session.data(channel, left.line().into_bytes())?;
            session.exit_status_request(channel, left.status())?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }
        self.greet(channel, session).await
    }

    async fn subsystem_request(&mut self, channel: ChannelId, _name: &str, session: &mut Session) -> Result<(), Self::Error> {
        // sftp 等 subsystem：拒絕並關掉。/ sftp and other subsystems: refused, channel closed.
        session.channel_failure(channel)?;
        if self.greetings.remove(&channel).is_some() {
            session.close(channel)?;
        }
        Ok(())
    }

    async fn x11_request(&mut self, channel: ChannelId, _single: bool, _proto: &str, _cookie: &str, _screen: u32, session: &mut Session) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn env_request(&mut self, channel: ChannelId, _name: &str, _value: &str, session: &mut Session) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn channel_close(&mut self, channel: ChannelId, _session: &mut Session) -> Result<(), Self::Error> {
        self.greetings.remove(&channel);
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        originator_address: &str,
        originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        // `localhost:<號碼>`（舊寫法）或 `<隧道名稱>:<任意 port>`：名稱全站唯一。只查這一次，之後的權限、轉發、在場都照這條
        // 通道。/ `localhost:<number>` (the old form) or `<tunnel name>:<any port>`: names are unique. Looked up once; access,
        // the forward and presence all go by this tunnel.
        let loopback = crate::tunnel_name::is_loopback(host_to_connect);
        let tunnel = if loopback { db::tunnels::by_port(&self.gw.db, i64::from(port_to_connect)).await? } else { self.gw.by_name(self.identity.as_ref(), host_to_connect).await? };
        let person = self.identity.as_ref().and_then(Identity::person);
        let reached = match (tunnel.as_ref(), person) {
            // 轉發等權限查完才挑：查的時候裝置可能重連了。/ The forward is picked after the permission check: the device may
            // have reconnected during it.
            (Some(t), Some(user_id)) if self.gw.reaches(user_id, t).await? => self.gw.forward_of(Device::of(t)).map(|fwd| (t, user_id, fwd)),
            _ => None,
        };
        let Some((tunnel, user_id, fwd)) = reached else {
            // 記在那條隧道上（有的話）：擁有者在 Logs 看得到誰敲過門。/ On the tunnel when there is one, so its owner sees it in Logs.
            let port = tunnel.as_ref().map(|t| t.reverse_port).or(loopback.then_some(i64::from(port_to_connect)));
            self.gw.event("refused_direct", Some(self.peer), port.and_then(|p| u16::try_from(p).ok()), tunnel.map(|t| t.id), format!("Refused direct-tcpip to {host_to_connect}:{port_to_connect} from {} port {}", self.peer.ip(), self.peer.port())).await;
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        // 敏感隧道：這個人 15 分鐘內在網頁確認過才放行；沒有就拒絕，並請他到網頁確認。
        // Sensitive tunnel: only after a web confirmation within the window; otherwise refuse and ask in the web.
        if self.gw.step_up_blocks(user_id, tunnel) {
            let msg = format!("Refused direct-tcpip to tunnel {} for user {user_id}: confirm it's you in Telepy first (step-up) from {} port {}", tunnel.host_friendly_name, self.peer.ip(), self.peer.port());
            self.gw.event("step_up_required", Some(self.peer), Some(fwd.port), Some(tunnel.id), msg).await;
            self.gw.hub.notify_user(
                user_id,
                &serde_json::json!({ "action": "STEP-UP-REQUIRED", "tunnel_id": tunnel.id, "tunnel_name": tunnel.host_friendly_name,
                                     "details": format!("SSH to \"{}\" needs you to confirm it's you in Telepy first", tunnel.host_friendly_name) }),
            );
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        // 先算進「誰在用」，再問這條連線還能不能當這個人，最後才放行。順序反過來的話，金鑰剛好在問完之後、算進去之前被
        // 刪掉的那個 session，沒有人會去結束它（刪金鑰時的重新檢查看不到它）。算不進去（讀不到這個人）= 不放行：沒有紀錄的
        // session 沒有任何東西結束得了。
        // On the list of who is using the tunnel first, then the question whether this connection may still be that
        // person, and only then let in. The other way round, a session whose key is deleted right after the question
        // and before it is listed would be ended by nobody (the recheck a deletion starts cannot see it). Not listed
        // (the person could not be read) = not let in: nothing can end a session that is on no list.
        let Some(mut presence) = self.gw.ssh_presence(user_id, tunnel.id, self.peer, self.transport, self.offered.as_deref()).await else {
            self.gw.event("refused_direct", Some(self.peer), Some(fwd.port), Some(tunnel.id), format!("Refused direct-tcpip to {host_to_connect}:{port_to_connect} from {} port {}", self.peer.ip(), self.peer.port())).await;
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        if let Some(no) = self.not_person().await {
            drop(presence);
            let msg = format!("Refused direct-tcpip to {host_to_connect}:{port_to_connect} from {} port {}: {}", self.peer.ip(), self.peer.port(), no.why());
            self.gw.event("refused_direct", Some(self.peer), Some(fwd.port), Some(tunnel.id), msg).await;
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        reply.accept().await;
        let originator = originator_address.to_string();
        let gw = self.gw.clone();
        let peer = self.peer;
        let fwd_port = fwd.port;
        let quiet = self.gw.config.relay_half_closed;
        let open_limit = self.gw.config.device_direct_open;
        tokio::spawn(async move {
            let bridge = bridge_channels(fwd, channel, originator, originator_port, quiet, open_limit);
            // 有人從即時 session 頁結束它：丟掉兩端的 stream，筆電的 ssh 跟著斷。
            // Ended from the live sessions page: dropping both streams ends the laptop's ssh.
            let result = tokio::select! {
                // 先看「被結束了」：結束之後連線也馬上被關，兩個同時就緒時要留下說原因的那一筆。
                // "Ended" is looked at first: the connection is closed right after an end, and with both ready the line that says why must be the one written.
                biased;
                by = presence.ended() => {
                    tracing::info!(by = %by, "gateway: laptop ssh session ended from the web");
                    // 失去權限 / 功能被關掉（有原因）：記在隧道的 Logs，跟其他 session 的 `*_close` 一樣說為什麼。
                    // Access lost / feature off (a reason is given): log it on the tunnel, like the other `*_close` events.
                    if presence.why().is_some() {
                        if let Some(e) = gw.presence.get(presence.id()) {
                            let msg = format!("Laptop SSH by {} from {} {}", e.username, peer.ip(), presence.ended_note(&by));
                            gw.event("session_ended", Some(peer), Some(fwd_port), Some(e.tunnel_id), msg).await;
                        }
                    }
                    Ok(())
                }
                r = bridge => r,
            };
            match result {
                Err(e) if crate::ssh::open::unanswered(&e) => {
                    tracing::warn!(port = fwd_port, %peer, error = format!("{e:#}"), "gateway: the device did not answer a laptop ssh's forwarded-tcpip open; closed the laptop's channel");
                }
                Err(e) => tracing::debug!(error = %e, "gateway: direct-tcpip bridge ended with error"),
                Ok(()) => {}
            }
        });
        Ok(())
    }
}

impl Drop for GatewayHandler {
    fn drop(&mut self) {
        self.gw.live.fetch_sub(1, Ordering::SeqCst);
        self.gw.closers.remove(&self.conn_id);
        let Disconnected { released, passed_on, info } = self.gw.on_disconnect(self.conn_id);
        let gw = self.gw.clone();
        let peer = info.as_ref().map(|i| i.peer).unwrap_or(self.peer);
        // 被 Telepy 關掉的連線已經不在名單上：身分用它自己記得的。/ A connection Telepy closed is off the list already: it says who it was from what it remembers itself.
        let identity = info.map(|i| i.identity).or_else(|| self.identity.clone());
        let tunnel_id = identity.as_ref().and_then(Identity::tunnel_id);
        let who = match identity {
            Some(Identity::Tunnel { dev, user_id, person: true }) => format!(" (tunnel {}, user {user_id})", dev.tunnel_id),
            Some(Identity::Tunnel { dev, .. }) => format!(" (tunnel {})", dev.tunnel_id),
            Some(Identity::User { user_id }) => format!(" (user {user_id})"),
            None => String::new(),
        };
        let authed = self.authed.load(Ordering::SeqCst);
        let user = gw.config.gateway_user.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                if authed {
                    gw.event("disconnect", Some(peer), None, tunnel_id, format!("Disconnected from user {user}{who} {} port {}", peer.ip(), peer.port())).await;
                    for (p, tunnel) in released {
                        gw.event("forward_released", Some(peer), Some(p), Some(tunnel), format!("Remote forward on port {p} released ({} port {})", peer.ip(), peer.port())).await;
                    }
                    for p in passed_on {
                        gw.event("handover", Some(peer), Some(p), tunnel_id, format!("Remote forward on port {p} moved to the next connection in line ({} port {} disconnected)", peer.ip(), peer.port())).await;
                    }
                } else {
                    gw.preauth_event("preauth_close", peer, format!("Connection closed by authenticating user {user} {} port {} [preauth]", peer.ip(), peer.port())).await;
                }
            });
        }
    }
}

/// 等代理送 PROXY header 最多多久。/ How long a proxy gets to send its header.
const PROXY_HEADER_TIMEOUT: Duration = Duration::from_secs(5);

async fn handle_connection(gw: Arc<Gateway>, mut stream: TcpStream, peer: SocketAddr) {
    let _ = stream.set_nodelay(true);
    // 前面有 L4 代理時，真正的來源在它送的 PROXY header 裡；只有列出的代理要送、也才會被讀。
    // Behind an L4 proxy the real source is in its PROXY header; only listed proxies send one (and are read).
    // 列出的來源：先偷看第一個 byte（不消耗），是 header 才讀；沒有 header 就是直連。
    // Listed sources: peek at the first byte (not consumed); read a header only if one starts there.
    // 會先送 PROXY header 的 L4 代理（GATEWAY_PROXY_PROTOCOL_FROM / 網站設定），每條連線讀一次，存檔不必重啟。
    // The proxies that send a PROXY header (env / site setting), read per connection so a save needs no restart.
    if !gw.config.proxy_protocol_from().contains(peer.ip()) {
        // 沒列出的來源：header 從不讀、不採信（誰都能自稱別的 IP）；只看第一段資料認出它，提醒管理員。
        // russh 不接受 banner 前的東西，所以這條連線會在握手失敗。
        // Unlisted: a header is never read or trusted (anyone could claim any address); the first chunk is only
        // looked at to point the admin to it. russh accepts nothing before the banner, so the handshake fails.
        let watcher = gw.clone();
        let stream = peers::FirstRead::new(
            stream,
            Box::new(move |first: &[u8]| {
                let header = peers::looks_like_proxy_header(first);
                if watcher.peers.record(peer.ip(), header, false) {
                    let message = format!(
                        "Connection from {} port {} began with a PROXY protocol header, but {} is not a PROXY protocol source: the header was not read and the connection failed",
                        peer.ip(),
                        peer.port(),
                        peer.ip()
                    );
                    tokio::spawn(async move { watcher.event("proxy_unlisted", Some(peer), None, None, message).await });
                }
            }),
        );
        serve(gw, stream, peer, Transport::Tcp).await;
        return;
    }
    let mut first = [0u8; 1];
    let peer = match tokio::time::timeout(PROXY_HEADER_TIMEOUT, stream.peek(&mut first)).await {
        Ok(Ok(0)) | Ok(Err(_)) => {
            tracing::debug!(%peer, "gateway: connection closed before sending anything (health check)");
            return;
        }
        // 直連（SSH 以 `SSH-` 開頭），或 5 秒都沒送東西的客戶端（等我們先送 banner）。/ Direct, or a client waiting for our banner.
        Ok(Ok(_)) if !proxy_protocol::starts_header(first[0]) => {
            gw.peers.record(peer.ip(), false, true);
            peer
        }
        Err(_) => {
            gw.peers.record(peer.ip(), false, true);
            peer
        }
        Ok(Ok(_)) => match tokio::time::timeout(PROXY_HEADER_TIMEOUT, proxy_protocol::read_header(&mut stream)).await {
            Ok(Ok(header)) => {
                gw.peers.record(peer.ip(), true, true);
                match header {
                    proxy_protocol::Header::Proxied(source) => source,
                    proxy_protocol::Header::Local => peer,
                }
            }
            Ok(Err(e)) => {
                let message = format!("Refused connection from {} port {}: bad PROXY protocol header: {e}", peer.ip(), peer.port());
                gw.preauth_event("refused_proxy", peer, message).await;
                return;
            }
            Err(_) => {
                let message = format!("Refused connection from {} port {}: incomplete PROXY protocol header after {}s", peer.ip(), peer.port(), PROXY_HEADER_TIMEOUT.as_secs());
                gw.preauth_event("refused_proxy", peer, message).await;
                return;
            }
        },
    };
    serve(gw, stream, peer, Transport::Tcp).await;
}

/// 在任何雙向串流上跑一條 gateway 連線：24242 的 TCP、或 `/ws/gateway/` 轉成的串流（`ws::gateway::WsStream`）。
/// 握手、認證、forward、事件都一樣；`transport` 只記在連線資訊與 `accepted` 事件裡。
/// One gateway connection on any byte stream: the TCP listener or a WebSocket. Everything else is identical.
pub async fn serve<S>(gw: Arc<Gateway>, stream: S, peer: SocketAddr, transport: Transport)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // 還沒認證的連線有自己的額度（每個來源、全部），滿了就在這裡丟掉——在握手之前，也不佔已認證連線的上限。
    // Unauthenticated connections have an allowance of their own (per source and overall); over it the connection is
    // dropped here, before any handshake, and never against the limit authenticated connections live under.
    let preauth_slot = match gw.preauth.admit(peer.ip(), rand::random::<f64>()) {
        Ok(slot) => slot,
        Err(refusal) => {
            gw.preauth_event("preauth_close", peer, format!("Refused connection from {} port {}: {} [preauth]", peer.ip(), peer.port(), refusal.reason())).await;
            return;
        }
    };
    let conn_id = gw.next_id.fetch_add(1, Ordering::SeqCst);
    let authed = Arc::new(AtomicBool::new(false));
    // `live` 在 GatewayHandler::drop 歸還，握手失敗 / 逾時時 handler 也會被 drop。/ Released in GatewayHandler::drop.
    gw.live.fetch_add(1, Ordering::SeqCst);
    // 這條連線自己的關閉把手，從第一個位元組起就有：還沒認證就被請走的也要關得掉（[`Gateway::close`]）。
    // This connection's own way to be shut, from its first byte: one that is shown out before it authenticated has to
    // be closable too ([`Gateway::close`]).
    let closer = tokio_util::sync::CancellationToken::new();
    gw.closers.insert(conn_id, closer.clone());
    let handler = GatewayHandler { gw: gw.clone(), conn_id, peer, transport, identity: None, offered: None, install: None, tag: None, key_desc: String::new(), authed: authed.clone(), greetings: HashMap::new(), left_said: false, preauth_slot: Some(preauth_slot) };
    let grace = gw.config.gateway_login_grace;
    // `start_stream` 等的是對方的 SSH 版本那一行：真的 ssh 一連上就送，所以這裡給的時間短（`GATEWAY_BANNER_SECS`），
    // 連上來不講話的連線很快就讓出位置；之後的金鑰交換與認證由下面的 LoginGraceTime 管。
    // `start_stream` waits for the peer's SSH version line, which a real ssh sends at once, so the wait is short
    // (`GATEWAY_BANNER_SECS`) and a silent connection gives its place up quickly; the key exchange and the
    // authentication after it are bounded by the login grace time below.
    // `start_stream`，不是 `run_stream`：session 在這個 task 裡跑，不是 russh 自己另開的那一個。這樣 Telepy 要關這條
    // 連線時，丟掉這個 future 就好——不管它正停在哪裡。/ `start_stream`, not `run_stream`: the session runs in this task, not
    // in one russh spawns by itself. So when Telepy closes this connection, dropping this future is all it takes,
    // wherever the session is waiting.
    let (handle, session) = match tokio::time::timeout(gw.config.gateway_banner_timeout.min(grace), server::start_stream(gw.server_config.clone(), stream, handler)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            tracing::debug!(%peer, error = %e, "gateway: handshake failed");
            return;
        }
        Err(_) => {
            tracing::debug!(%peer, "gateway: handshake timed out");
            return;
        }
    };
    // LoginGraceTime：逾時未認證就斷線。
    let grace_handle = handle;
    let grace_flag = authed.clone();
    let grace_gw = gw.clone();
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        if !grace_flag.load(Ordering::SeqCst) {
            grace_gw.close(conn_id, grace_handle, "login grace time exceeded");
        }
    });
    tokio::select! {
        ended = session => {
            if let Err(e) = ended {
                tracing::debug!(%peer, error = %e, "gateway: session ended with error");
            }
        }
        // Telepy 關的，對方沒有自己走：離開這裡，`session` 被丟掉，socket 與 handler 跟著走。
        // Closed by Telepy, and the other end did not leave by itself: on the way out `session` is dropped, and the
        // socket and the handler go with it.
        () = closer.cancelled() => tracing::debug!(%peer, "gateway: connection closed from this side"),
    }
}

/// 接受連線直到 listener 關閉。回傳 accept loop 的 JoinHandle。
pub fn start(gw: Arc<Gateway>, listener: TcpListener) -> anyhow::Result<tokio::task::JoinHandle<()>> {
    if gw.host_keys_loaded == 0 {
        bail!("no host keys loaded; set GATEWAY_HOST_KEYS_DIR to a directory with ssh_host_*_key files");
    }
    gw.publish_status();
    let addr = listener.local_addr()?;
    tracing::info!(%addr, host_keys = gw.host_keys_loaded, "SSH gateway listening");
    let startup = gw.clone();
    Ok(tokio::spawn(async move {
        let gw = startup;
        // sshd 也會寫這行；確保 Logs 頁從第一天就有內容。/ sshd logs this too; the Logs page is never empty.
        gw.event("listening", None, Some(addr.port()), None, format!("Server listening on {} port {}.", addr.ip(), addr.port())).await;
        loop {
            let (stream, peer) = match listener.accept().await {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(error = %e, "gateway: accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            if gw.at_capacity() {
                tracing::warn!(%peer, "gateway: connection limit reached; dropping");
                continue;
            }
            tokio::spawn(handle_connection(gw.clone(), stream, peer));
        }
    }))
}

#[cfg(test)]
mod transport_tests {
    use super::Transport;

    /// 即時 session 清單上的字：跟通道列表的標籤同一套。/ The live-sessions word, the list badge's vocabulary.
    #[test]
    fn transports_name_the_port() {
        assert_eq!(Transport::Tcp.via(), "ssh");
        assert_eq!(Transport::WebSocket { tls: true }.via(), "wss");
        assert_eq!(Transport::WebSocket { tls: false }.via(), "ws");
    }
}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn a_login_name_carries_the_install_id_and_a_join_tag() {
        let ok = |u: &str| parse_login("telepy", u).unwrap_or_default();
        assert_eq!(ok("telepy"), Login::default());
        assert_eq!(ok("telepy-k7m2q9xd"), Login { install: Some("k7m2q9xd".into()), tag: None });
        assert_eq!(ok("telepy-k7m2q9xd.a1b2c3d4"), Login { install: Some("k7m2q9xd".into()), tag: Some("a1b2c3d4".into()) });
        for bad in ["root", "telepy-", "telepy-K7M2Q9XD", "telepy-k7m2q9xd.", "telepy-k7m2q9xd.short", "telepy-k7m2q9xd.A1B2C3D4", "telepy-k7m2q9xd.a1b2c3d4.x"] {
            assert!(parse_login("telepy", bad).is_none(), "{bad}");
        }
    }
}
