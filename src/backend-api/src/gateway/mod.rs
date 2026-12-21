//! 內建 SSH gateway：後端自己終結裝置的反向隧道（取代 OpenSSH 容器 + AuthorizedKeysCommand + ss/探測腳本）。
//!
//! 只實作裝置端 `ssh -NR '*:<port>:localhost:22' telepy@server` 需要的最小子集：
//! - 公鑰認證（查自己的 DB：隧道金鑰 / 使用者金鑰）。後端自己在行程內開通道、不經 gateway 認證，所以**不接受服務金鑰**：
//!   那把金鑰在每台裝置的 authorized_keys 裡，若也能登入 gateway，外洩一把就能從外網進所有裝置。
//! - `tcpip-forward`：只**記住** port → 這條連線（不綁任何本機 port；`reverse_port` 只是識別號碼）。後端要連裝置時
//!   用 [`Gateway::open_stream`] 在行程內開 `forwarded-tcpip` channel（終端機、檔案、SFTP、SOCKS、AI 都是）。
//! - `direct-tcpip`（使用者金鑰的 `ProxyCommand ssh -W <隧道名稱>:22 telepy-<網域>-<port>`）：橋到同一條 forward。
//! - session channel：隧道金鑰一律拒絕；個人金鑰只拿到一段招呼（[`greeting`]：怎麼連到自己的裝置）就關掉，
//!   什麼都不執行（exec 的指令不看也不記）；subsystem/agent/x11/env 一律拒絕。
//!
//! 狀態：forward 註冊/消失即時寫入 `StatusState`（取代 `ss` 取樣）；延遲：每 15s 開一條 forwarded 通道讀
//! 裝置 sshd banner 的第一個 byte（與 probe_latency.sh 相同的量法，但零子程序）。
//! 日誌：sshd 風格的 `Accepted publickey … / Disconnected …` 行寫到 ssh-gateway.log，Logs 頁沿用。
//! In-process SSH gateway terminating the devices' reverse tunnels (pubkey + tcpip-forward only).

pub mod greeting;
pub mod logfile;
pub mod peers;
pub mod preauth;
pub mod proxy_protocol;
mod records;

use crate::util::Locked;
use crate::util::TimeMath;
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
    /// `since`：認出這條通道之前的 epoch（`crate::ports`）——之後 port 換了主人，這個身分就不能再登記轉發。/ `since`:
    /// the epoch before the tunnel was looked up (`crate::ports`) — once the port changes hands after it, this identity
    /// may register no forward.
    Tunnel { tunnel_id: i64, user_id: i64, reverse_port: i64, person: bool, since: u64 },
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
}

/// `register_forward` 的結果。/ What `register_forward` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Registered {
    Primary,
    Standby,
}

/// 拆舊服務前問 gateway 的最後一句：現在帶著通道的是誰。/ What the gateway answers right before the older service
/// is removed: who carries the tunnel now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handover {
    /// 新裝的服務；退路從這一刻起放掉了。/ The new service; the way back is given up from this moment.
    Confirmed,
    /// 退回舊連線了（新的斷了）。/ Back on the older connection (the new one dropped).
    Reverted,
    /// 沒有連線，或是別的連線。/ No connection, or some other one.
    Neither,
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
    pub handle: Handle,
    /// 登記時這個 port 屬於的通道（之後 port 換了主人，這個轉發就被 [`Gateway::change_hands`] 拿走，所以它在的時候一直對）。
    /// 連線紀錄寫在它名下，不用 port 再查一次。/ The tunnel that owned the port when the forward was registered (once the
    /// port changes hands [`Gateway::change_hands`] takes the forward away, so this holds while it is there). The
    /// connection records are written under it, never looked up again by port (`records`).
    pub tunnel_id: i64,
}

/// 一條連線斷了之後（[`Gateway::on_disconnect`]）：它放掉的主轉發（port、通道）、接手的（port、連線）、它的資訊。
/// After a connection dropped ([`Gateway::on_disconnect`]): the primary forwards it let go (port, tunnel), the ones taken
/// over (port, connection), and what was known about it.
struct Disconnected {
    released: Vec<(u16, i64)>,
    promoted: Vec<(u16, u64)>,
    info: Option<ConnInfo>,
}

/// 一次查詢的結果：轉發登記在哪條通道名下，以及查詢前記下的 epoch（`crate::ports`）。/ What a lookup found: the tunnel the
/// forward is registered under, and the epoch noted before the lookup (`crate::ports`).
#[derive(Debug, Clone, Copy)]
struct Owner {
    tunnel_id: i64,
    since: u64,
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
}

impl ConnInfo {
    fn endpoint(&self) -> Endpoint {
        // 雙堆疊 listener 上的 IPv4 會是 ::ffff:a.b.c.d，轉回一般寫法。/ Unmap IPv4-mapped addresses.
        Endpoint { ip: self.peer.ip().to_canonical().to_string(), since: self.since.clone(), transport: self.transport.as_str(), tls: self.transport.tls() }
    }
}

/// 一次改名交接是誰的：哪條通道、等哪個新裝的安裝（[`Gateway::arm_handover`] 開的）。交接的每一步都拿它，只動屬於它的
/// 那幾項（等待中的交接、備援、退路、鎖）：同一個 port 之後換了主人、另一條通道開了自己的交接，晚到的撤銷碰不到它（#764）。
/// Whose rename handover this is: the tunnel and the install it waits for (opened by [`Gateway::arm_handover`]). Every
/// step of the handover takes it and touches only what is its own (the open handover, the standby, the way back, the
/// lock): if the port changed hands and another tunnel opened its own handover there, a late undo cannot touch it
/// (#764).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoverKey {
    pub dev: crate::ports::Device,
    pub install: String,
}

impl HandoverKey {
    fn port(&self) -> Option<u16> {
        u16::try_from(self.dev.port).ok()
    }

    /// 這個轉發是這次交接那條通道的。/ Whether this forward is this handover's tunnel's.
    fn owns(&self, f: &Forward) -> bool {
        f.tunnel_id == self.dev.tunnel_id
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
    /// 主轉發，一個 port 一條。只經 [`Gateway::enter_primary`] / [`Gateway::leave_primary`] 改（拿著 `transitions`），連線
    /// 紀錄的每一段才跟著開、關。/ The primary forwards, one per port. Changed only through `enter_primary` /
    /// `leave_primary` (holding `transitions`), so each period of the connection records opens and closes with them.
    forwards: DashMap<u16, Arc<Forward>>,
    /// 每個主轉發現在這一段（`records::Stint`）。/ Each primary forward's current period (`records::Stint`).
    stints: DashMap<u16, records::Stint>,
    /// 關機中：之後不再開新的一段（[`Gateway::close_periods`]）。/ Shutting down: no new period opens from now on.
    closing: AtomicBool,
    /// 連線紀錄的佇列（`records`）：在 `transitions` 裡排、由一個寫入者照順序寫。/ The connection records' queue
    /// (`records`): queued under `transitions`, written in order by one writer.
    records: tokio::sync::mpsc::UnboundedSender<records::Record>,
    /// 寫入者還沒開始時，佇列的另一端（[`Gateway::start_records`] 拿走）。/ The queue's other end until the writer starts
    /// ([`Gateway::start_records`] takes it).
    records_queue: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<records::Record>>>,
    /// 每個 reverse port 換主人的紀錄（`crate::ports`）：認證後才登記的轉發、握手後才入池的連線，用它確認 port 在那之後沒換
    /// 主人。/ When each reverse port changed hands (`crate::ports`): a forward registered after authentication and a
    /// connection pooled after its handshake check with it that the port did not change hands meanwhile.
    pub ports: Arc<crate::ports::Ports>,
    /// 改名交接開著的 port（到期時間）：這段時間同一條隧道的第二條連線先當備援，不被拒絕。
    /// Ports with a handover open (until when): a second connection of the same tunnel waits as a standby meanwhile.
    handovers: DashMap<u16, (Instant, HandoverKey)>,
    /// 備援連線的 forward（還沒接手；確認能登入後 `promote`，或舊的斷線時自動接手）。
    /// Standby forwards: promoted once checked, or automatically when the old connection drops.
    standby: DashMap<u16, Arc<Forward>>,
    /// 交接後退下來的那條連線（還活著）：新的在確認前斷了，forward 回到它身上，通道不會沒人帶。
    /// The connection a handover took the forward from (still alive): if the new one drops before the handover is
    /// confirmed, the forward goes back to it, so the tunnel is never left with no connection.
    demoted: DashMap<u16, Arc<Forward>>,
    /// 交接接手後到整個更換結束：這個 port 只讓登入名稱帶著這個安裝代號的連線登記（裝置上別的東西不能趁新服務重連的
    /// 空檔插進來）。/ From the takeover until the replacement is over: only a connection whose login name carries this
    /// install id may register this port (nothing else on the device can slip in while the new service reconnects).
    locked: DashMap<u16, String>,
    /// 確認交接時放掉的那條退路（[`Self::confirm_handover`]）：之後發現舊服務其實沒被停掉，就還回去（[`Self::end_handover`]）。
    /// The way back given up when a handover was confirmed: put back when the older service turns out not to have been
    /// stopped after all ([`Self::end_handover`]).
    given_up: DashMap<u16, Arc<Forward>>,
    /// 誰帶著哪個 port（`forwards` / `standby` / `demoted` / `locked` / `handovers`）的每一次變動都在這把鎖裡做完：檢查與
    /// 改動之間不能被另一條連線的登記或斷線插進來（那會讓兩條連線都以為自己帶著通道，或留下一個沒人放的鎖）。
    /// Every change of who carries which port (`forwards` / `standby` / `demoted` / `locked` / `handovers`) happens
    /// under this lock: nothing may come between a check and the change it leads to (another connection's registration
    /// or disconnect would leave two connections both believing they carry the tunnel, or a lock nobody releases).
    transitions: std::sync::Mutex<()>,
    /// 已認證的連線。/ Authenticated connections.
    conns: DashMap<u64, ConnInfo>,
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
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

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
            forwards: DashMap::new(),
            stints: DashMap::new(),
            closing: AtomicBool::new(false),
            records,
            records_queue: std::sync::Mutex::new(Some(records_queue)),
            ports: Arc::new(crate::ports::Ports::default()),
            handovers: DashMap::new(),
            standby: DashMap::new(),
            demoted: DashMap::new(),
            locked: DashMap::new(),
            given_up: DashMap::new(),
            transitions: std::sync::Mutex::new(()),
            conns: DashMap::new(),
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
    /// ssh-gateway.log（運維用）。`kind` 是機器可讀的類別（accepted / forward / disconnect / refused …）。
    pub async fn event(&self, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) {
        use crate::db::audit_chain::{self, Field, Table};
        let row = [
            ("at", Field::text(crate::util::now_db())),
            ("event", Field::text(kind)),
            ("peer", Field::Text(peer.map(|p| p.to_string()))),
            ("port", Field::Int(port.map(i64::from))),
            ("tunnel_id", Field::Int(tunnel_id)),
            ("message", Field::text(message.as_str())),
        ];
        if let Err(e) = audit_chain::append(&self.db, Table::Gateway, &row).await {
            tracing::warn!(error = %e, "gateway: cannot record event");
        }
        self.log(&message).await;
        // 保留：最多 EVENT_RETENTION_ROWS 列（每 128 筆順手清一次；先寫 prune 錨點，雜湊鏈照樣驗得過）。
        // Retention: cap the table size (every 128 events, behind a prune anchor so the chain still verifies).
        if self.event_counter.fetch_add(1, Ordering::Relaxed).is_multiple_of(128) {
            let cut: Option<i64> = sqlx::query_scalar("SELECT id FROM telepy_gateway_event ORDER BY id DESC LIMIT 1 OFFSET ?")
                .bind(EVENT_RETENTION_ROWS)
                .fetch_optional(&self.db.read)
                .await
                .ok()
                .flatten();
            if let Some(cut) = cut {
                if let Err(e) = audit_chain::prune_through(&self.db, Table::Gateway, cut).await {
                    tracing::warn!(error = %e, "gateway: cannot prune events");
                }
            }
        }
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

    /// 筆電經 gateway 連敏感隧道：這個人最近沒在網頁確認過就回那條隧道（要擋）。
    /// Laptop SSH to a sensitive tunnel: the tunnel when the user hasn't confirmed in the web recently (block it).
    async fn step_up_blocks(&self, user_id: i64, port: u16) -> anyhow::Result<Option<db::tunnels::Tunnel>> {
        if self.step_ups.recent(user_id) {
            return Ok(None);
        }
        Ok(db::tunnels::by_port(&self.db, port as i64).await?.into_iter().find(|t| t.require_step_up))
    }

    pub fn active_ports(&self) -> Vec<u16> {
        let mut v: Vec<u16> = self.forwards.iter().map(|e| *e.key()).collect();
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
        (self.conns.len(), self.forwards.len())
    }

    pub fn has_forward(&self, port: u16) -> bool {
        self.forwards.contains_key(&port)
    }

    /// 連線數到上限了（listener 與 WebSocket 入口都看這個）。/ The connection limit is reached (both entrances check it).
    pub fn at_capacity(&self) -> bool {
        self.live.load(Ordering::SeqCst) >= self.config.gateway_max_connections
    }

    /// 改名交接：接下來 `for` 這段時間，這條隧道的第二條連線先當備援（`crate::device_install`）。
    /// Open a handover: for a while a second connection of this tunnel becomes a standby instead of being refused.
    /// 只有登入名稱帶著 `install` 這個代號的連線才算（那是這次新裝的服務）：裝置上別的東西（舊的重複安裝）剛好在這時
    /// 重連，照平常被拒，不會被當成接手的那個。/ Only a connection whose login name carried `install` qualifies (the
    /// service just installed): anything else on the device reconnecting meanwhile (an older duplicate) is refused as
    /// usual and never taken for the one taking over.
    ///
    /// 在鎖裡確認再開：這個 port 現在的主轉發是這條通道的、上面沒有別人的交接；回傳那條主轉發的連線（交接的「舊連線」）。
    /// 不是 = None，什麼都沒開（#764）。/ Checked under the lock before opening: the port's primary forward is this
    /// tunnel's and no other handover is open on it; returns that forward's connection (the handover's "old connection").
    /// Otherwise None and nothing is opened (#764).
    pub fn arm_handover(&self, key: &HandoverKey, for_: Duration) -> Option<u64> {
        let port = key.port()?;
        let _guard = self.transitions.locked();
        let old = self.forwards.get(&port).filter(|f| key.owns(f)).map(|f| f.conn_id)?;
        if self.another_handover(port, key) {
            return None;
        }
        self.handovers.insert(port, (Instant::now().plus(for_), key.clone()));
        Some(old)
    }

    /// 結束交接（沒接手的備援也丟掉；它的連線若還在，之後的要求照舊被拒）：退路與鎖也一起放掉 —— 都只放這次交接自己的
    /// （[`HandoverKey`]）。/ Close the handover and drop an unpromoted standby; the way back and the lock go too — only
    /// this handover's own ([`HandoverKey`]).
    pub fn disarm_handover(&self, key: &HandoverKey) {
        let Some(port) = key.port() else { return };
        let dropped = {
            let _guard = self.transitions.locked();
            if self.another_handover(port, key) {
                return;
            }
            self.handovers.remove_if(&port, |_, h| h.1 == *key);
            self.demoted.remove_if(&port, |_, f| key.owns(f));
            self.given_up.remove_if(&port, |_, f| key.owns(f));
            self.locked.remove_if(&port, |_, install| *install == key.install);
            self.standby.remove_if(&port, |_, f| self.standby_of(key, f)).map(|(_, s)| s).filter(|s| self.conns.contains_key(&s.conn_id))
        };
        self.hang_up(dropped);
    }

    /// 這個 port 上開著的（等待中，或接手後鎖著的）是另一次交接：那就什麼都不是我們的。呼叫的人拿著 `transitions`。
    /// The handover open on this port (waiting, or locked after its takeover) is another one: then nothing here is ours.
    /// The caller holds `transitions`.
    fn another_handover(&self, port: u16, key: &HandoverKey) -> bool {
        self.handovers.get(&port).is_some_and(|h| h.1 != *key && h.0 > Instant::now()) || self.locked.get(&port).is_some_and(|install| *install != key.install)
    }

    /// 這個備援是這次交接的新服務：這條通道、登入帶著這次的安裝代號。/ Whether this standby is this handover's new
    /// service: this tunnel, its login carrying this install id.
    fn standby_of(&self, key: &HandoverKey, f: &Forward) -> bool {
        key.owns(f) && self.conns.get(&f.conn_id).is_some_and(|c| c.install.as_deref() == Some(key.install.as_str()))
    }

    /// 更換結束。舊服務確實停了 = 跟 [`Self::disarm_handover`] 一樣全部放掉。沒停（清理沒成）= 鎖放掉，但退路留著
    /// （確認時放掉的也還回去）：舊服務的連線還在，新連線哪天斷了，通道還有人帶。它自己斷線時退路自然消失。只動這次交接
    /// 自己的。/ The end of a replacement. The older service really stopped = everything is released, as in
    /// [`Self::disarm_handover`]. It did not (the cleanup failed) = the lock goes but the way back stays, and the one
    /// given up at the confirmation is put back: the older service is still connected, so if the new connection drops
    /// some day the tunnel still has a carrier. The way back ends by itself when that connection drops. Only this
    /// handover's own are touched.
    pub fn end_handover(&self, key: &HandoverKey, old_stopped: bool) {
        if old_stopped {
            return self.disarm_handover(key);
        }
        let Some(port) = key.port() else { return };
        let dropped = {
            let _guard = self.transitions.locked();
            if self.another_handover(port, key) {
                return;
            }
            self.handovers.remove_if(&port, |_, h| h.1 == *key);
            self.locked.remove_if(&port, |_, install| *install == key.install);
            if let Some((_, previous)) = self.given_up.remove_if(&port, |_, f| key.owns(f)) {
                let carried_by_other = self.forwards.get(&port).is_some_and(|f| key.owns(&f) && f.conn_id != previous.conn_id);
                if carried_by_other && self.conns.contains_key(&previous.conn_id) && !self.demoted.contains_key(&port) {
                    self.demoted.insert(port, previous);
                }
            }
            self.standby.remove_if(&port, |_, f| self.standby_of(key, f)).map(|(_, s)| s).filter(|s| self.conns.contains_key(&s.conn_id))
        };
        self.hang_up(dropped);
    }

    /// 沒接手就被丟掉的備援：把它的連線掛斷。它的 client 收到過「forward 成功」，留著的話會一直以為自己帶著通道而不重連。
    /// A standby dropped without taking over: its connection is closed. Its client was told the forward succeeded, and
    /// left connected it would go on believing it carries the tunnel and never reconnect.
    fn hang_up(&self, standby: Option<Arc<Forward>>) {
        let Some(s) = standby else { return };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = s.handle.disconnect(Disconnect::ByApplication, "the handover was cancelled".into(), String::new()).await;
            });
        }
    }

    /// 拆舊服務的前一刻：現在帶著這個 port 的是不是 `install` 那個新服務？是 = 從這一刻起不留退路（forward 不能再回到
    /// 就要被拆掉的舊服務身上），鎖留到 [`Self::disarm_handover`]。檢查與放掉退路在同一把鎖裡，中間插不進斷線。
    /// The moment before the older service is removed: is the connection carrying this port the new service `install`?
    /// Yes = no way back from now on (the forward must not return to a service that is about to be removed); the lock
    /// stays until [`Self::disarm_handover`]. The check and the giving up happen under one lock: no disconnect can
    /// come between them.
    pub fn confirm_handover(&self, key: &HandoverKey, old_conn: u64) -> Handover {
        let Some(port) = key.port() else { return Handover::Neither };
        let _guard = self.transitions.locked();
        if self.another_handover(port, key) {
            return Handover::Neither;
        }
        match self.carrier(port, key, old_conn) {
            Handover::Confirmed => {
                if let Some((_, previous)) = self.demoted.remove_if(&port, |_, f| key.owns(f)) {
                    self.given_up.insert(port, previous);
                }
                Handover::Confirmed
            }
            other => other,
        }
    }

    /// 帶著 `port` 的是這次交接的新服務、舊連線，還是都不是（換了主人的 port 上別條通道的連線也算都不是）。呼叫的人拿著
    /// `transitions`。/ Whether `port` is carried by this handover's new service, the old connection, or neither (another
    /// tunnel's connection on a port that changed hands is neither). The caller holds `transitions`.
    fn carrier(&self, port: u16, key: &HandoverKey, old_conn: u64) -> Handover {
        match self.forwards.get(&port).filter(|f| key.owns(f)).map(|f| f.conn_id) {
            Some(c) if self.conns.get(&c).is_some_and(|i| i.install.as_deref() == Some(key.install.as_str())) => Handover::Confirmed,
            Some(c) if c == old_conn => Handover::Reverted,
            _ => Handover::Neither,
        }
    }

    /// 現在帶著這個 port 的是誰（只看，不改；[`Self::confirm_handover`] 才放掉退路）。
    /// Who carries this port now (a look only; [`Self::confirm_handover`] is what gives up the way back).
    pub fn handover_state(&self, key: &HandoverKey, old_conn: u64) -> Handover {
        let Some(port) = key.port() else { return Handover::Neither };
        let _guard = self.transitions.locked();
        self.carrier(port, key, old_conn)
    }

    /// 交接開著時，它等的安裝代號。/ The install id an open handover waits for.
    fn handover_expects(&self, port: u16) -> Option<String> {
        self.handovers.get(&port).filter(|h| h.0 > Instant::now()).map(|h| h.1.install.clone())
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
        self.conns.get(&conn_id).and_then(|c| match c.identity {
            Identity::Tunnel { tunnel_id, .. } => Some(tunnel_id),
            Identity::User { .. } => None,
        })
    }

    /// 現在持有這個 port 的連線。/ The connection holding this port's forward.
    pub fn forward_conn(&self, port: u16) -> Option<u64> {
        self.forwards.get(&port).map(|f| f.conn_id)
    }

    /// 現在持有這個 port 的連線是以哪條隧道的金鑰認出來的（沒有連線、或是個人登入 = None）。/ The tunnel whose key
    /// identified the connection holding this port now (None without one, or for a person's login).
    pub fn forward_tunnel(&self, port: u16) -> Option<i64> {
        self.forward_conn(port).and_then(|c| self.tunnel_of(c))
    }

    /// 備援連線（還活著的）。/ The live standby connection.
    pub fn standby_conn(&self, port: u16) -> Option<u64> {
        self.standby.get(&port).map(|f| f.conn_id).filter(|c| self.conns.contains_key(c))
    }

    pub fn conn_alive(&self, conn_id: u64) -> bool {
        self.conns.contains_key(&conn_id)
    }

    /// 這條隧道（以隧道金鑰認出的）所有活著的連線。/ Every live connection identified as this tunnel.
    pub fn tunnel_conns(&self, tunnel_id: i64) -> Vec<u64> {
        self.conns.iter().filter(|c| matches!(c.identity, Identity::Tunnel { tunnel_id: t, .. } if t == tunnel_id)).map(|c| *c.key()).collect()
    }

    /// 在備援連線上開 forwarded-tcpip（接手前先確認它真的到得了裝置的 sshd）。/ A channel through the standby, to check it first.
    /// 備援也要是 `dev` 這條通道的（見 [`Self::open_stream`]）。/ The standby must be `dev`'s tunnel's too (see [`Self::open_stream`]).
    pub async fn open_standby_stream(&self, dev: crate::ports::Device) -> anyhow::Result<ChannelStream<Msg>> {
        let port = u16::try_from(dev.port)?;
        let fwd = self.standby.get(&port).map(|f| f.clone()).ok_or_else(|| anyhow::anyhow!("no standby connection on port {port}"))?;
        if fwd.tunnel_id != dev.tunnel_id {
            return Err(crate::ports::Superseded::error());
        }
        let channel = fwd
            .handle
            .channel_open_forwarded_tcpip(fwd.address.clone(), fwd.client_port, "127.0.0.1", 0)
            .await
            .map_err(|e| anyhow::anyhow!("open forwarded-tcpip: {e}"))?;
        Ok(channel.into_stream())
    }

    /// 備援接手：forward 移到新的連線（舊連線還在，但之後的新通道都走新的）。/ Promote the standby to hold the forward.
    /// 只接這次交接那條通道的備援（[`HandoverKey`]）。/ Only this handover's tunnel's standby ([`HandoverKey`]).
    pub async fn promote(&self, key: &HandoverKey) -> bool {
        let Some(port) = key.port() else { return false };
        let (s, peer) = {
            let _guard = self.transitions.locked();
            if self.another_handover(port, key) {
                return false;
            }
            let Some((_, s)) = self.standby.remove_if(&port, |_, f| self.standby_of(key, f)) else { return false };
            let Some(peer) = self.conns.get(&s.conn_id).map(|c| c.peer) else { return false };
            self.take_over(port, s.clone());
            (s, peer)
        };
        let tunnel_id = self.tunnel_of(s.conn_id);
        self.publish_status();
        self.event("handover", Some(peer), Some(port), tunnel_id, format!("Remote forward on port {port} moved to the new connection from {} port {} (the device's service was renamed)", peer.ip(), peer.port())).await;
        true
    }

    /// 連線紀錄的寫入者開始寫（`records`）；只有第一次有作用。/ Start the connection records' writer (`records`); only the
    /// first call does anything.
    pub fn start_records(self: &Arc<Self>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        if let Some(queue) = self.records_queue.locked().take() {
            rt.spawn(records::write(Arc::downgrade(self), queue));
        }
    }

    /// `port` 的主轉發換成 `f`（呼叫的人拿著 `transitions`）：原本那一段收掉、這一段開始。回傳原本的主轉發。
    /// `f` becomes `port`'s primary forward (the caller holds `transitions`): the previous period closes and this one
    /// opens. Returns the previous primary forward.
    ///
    /// 換的那一下是一次 `insert`：不拿 `transitions` 的讀者（`open_stream` 等）不會看到中間沒有轉發的空檔。
    /// The swap is one `insert`: readers that do not take `transitions` (`open_stream` and others) never see a gap
    /// with no forward.
    fn enter_primary(&self, port: u16, f: Arc<Forward>) -> Option<Arc<Forward>> {
        let at = crate::util::now_db();
        self.close_stint(port, &at);
        // 關機中（[`Self::close_periods`] 收過了）不再開新的一段：不然它會在行程結束時開著沒人收。/ Shutting down (after
        // [`Self::close_periods`]): no new period opens, or it would be left open when the process ends.
        let connection = if self.closing.load(Ordering::SeqCst) { None } else { self.conns.get(&f.conn_id) };
        if let Some(c) = connection {
            let stint = records::Stint { tunnel_id: f.tunnel_id, started: at };
            let ep = c.endpoint();
            self.stints.insert(port, stint.clone());
            let _ = self.records.send(records::Record::Open { port, stint, peer: c.peer, ip: ep.ip, transport: ep.transport, tls: ep.tls });
        }
        self.forwards.insert(port, f)
    }

    /// `dev` 現在這一段期間是何時開始的（連線紀錄那一列的 `connected_at`）；這條通道現在沒帶著它的 port = None。裝置探測
    /// 開始時記下，結果只寫在這一段（`device_info`，#764）。/ When `dev`'s current period began (its history row's
    /// `connected_at`); None when the tunnel does not carry its port now. A device probe notes it when it starts, and its
    /// results land on this period only (`device_info`, #764).
    pub fn period(&self, dev: crate::ports::Device) -> Option<String> {
        let port = u16::try_from(dev.port).ok()?;
        let _guard = self.transitions.locked();
        self.forwards.get(&port).filter(|f| f.tunnel_id == dev.tunnel_id)?;
        self.stints.get(&port).map(|s| s.started.clone())
    }

    /// `dev` 現在還在 `period` 這一段嗎：是的話回現在的時間（在鎖裡取：之後才開始的一段，開始時間一定比它晚）。探測要寫
    /// 結果前用它再確認一次（`device_info`，#764）。/ Whether `dev` is still in period `period`: if so, the time now (taken
    /// under the lock, so a period that begins later always begins after it). A probe checks again with it before
    /// writing its result (`device_info`, #764).
    pub fn still_in(&self, dev: crate::ports::Device, period: &str) -> Option<String> {
        let port = u16::try_from(dev.port).ok()?;
        let _guard = self.transitions.locked();
        self.forwards.get(&port).filter(|f| f.tunnel_id == dev.tunnel_id)?;
        self.stints.get(&port).filter(|s| s.started == period)?;
        Some(crate::util::now_db())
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
            let _guard = self.transitions.locked();
            self.closing.store(true, Ordering::SeqCst);
            let at = crate::util::now_db();
            let open: Vec<u16> = self.stints.iter().map(|s| *s.key()).collect();
            for port in open {
                self.close_stint(port, &at);
            }
        }
        self.flush_records(limit).await
    }

    /// 這個 port 現在這一段收掉（呼叫的人拿著 `transitions`）。/ Close this port's current period (the caller holds
    /// `transitions`).
    fn close_stint(&self, port: u16, at: &str) {
        if let Some((_, stint)) = self.stints.remove(&port) {
            let _ = self.records.send(records::Record::Close { port, stint, at: at.to_string() });
        }
    }

    /// `port` 不再有主轉發（呼叫的人拿著 `transitions`）：這一段收掉。回傳拿掉的那條。/ `port` has no primary forward any
    /// more (the caller holds `transitions`): its period closes. Returns the forward taken.
    fn leave_primary(&self, port: u16) -> Option<Arc<Forward>> {
        let (_, f) = self.forwards.remove(&port)?;
        self.close_stint(port, &crate::util::now_db());
        Some(f)
    }

    /// 新服務的連線接下這個 port（呼叫的人拿著 `transitions`）：原本帶著的那條還活著就留作退路；從這裡起鎖住，只收帶著
    /// 這次交接那個代號的連線。/ The new service's connection takes the port (the caller holds `transitions`): the
    /// connection that carried it stays as the way back when it is alive, and from here on the port is locked to
    /// connections carrying this handover's id.
    fn take_over(&self, port: u16, new: Arc<Forward>) {
        let new_conn = new.conn_id;
        if let Some(previous) = self.enter_primary(port, new) {
            if previous.conn_id != new_conn && self.conns.contains_key(&previous.conn_id) {
                self.demoted.insert(port, previous);
            }
        }
        if let Some((_, (_, key))) = self.handovers.remove(&port) {
            self.locked.insert(port, key.install);
        }
    }

    /// 帶著這個 port 的連線放手了（斷線，或它自己取消 forward；呼叫的人拿著 `transitions`、而且已經把它從 `forwards` 拿掉）：
    /// 有活著的備援就由備援接手；不然退回退路上那條（鎖也放掉）。回傳接手的連線。
    /// The connection carrying this port let go (it dropped, or cancelled its forward; the caller holds `transitions`
    /// and has already taken it out of `forwards`): a live standby takes over, else the forward returns to the way
    /// back (and the lock goes). Returns the connection that has it now.
    fn pass_on(&self, port: u16) -> Option<u64> {
        if let Some((_, s)) = self.standby.remove(&port) {
            if self.conns.contains_key(&s.conn_id) {
                let conn = s.conn_id;
                self.take_over(port, s);
                return Some(conn);
            }
        }
        if let Some((_, previous)) = self.demoted.remove(&port) {
            if self.conns.contains_key(&previous.conn_id) {
                let conn = previous.conn_id;
                self.enter_primary(port, previous);
                self.locked.remove(&port);
                return Some(conn);
            }
        }
        None
    }

    /// 後端自己用：直接在裝置的隧道上開一條 forwarded-tcpip 通道（不經 loopback TCP、不占本機 port）。
    /// Open a forwarded-tcpip channel to the device in-process (no loopback TCP, no local port).
    ///
    /// 轉發要是 `dev` 這條通道的（[`Forward::tunnel_id`]）：port 已經給了別條通道，這是 `Superseded`，不會接到別人的機器。
    /// The forward must be `dev`'s tunnel's ([`Forward::tunnel_id`]): when the port belongs to another tunnel now, this is
    /// `Superseded`, never a channel to another machine.
    pub async fn open_stream(&self, dev: crate::ports::Device) -> anyhow::Result<ChannelStream<Msg>> {
        let port = u16::try_from(dev.port)?;
        let fwd = self.forwards.get(&port).map(|f| f.clone()).ok_or_else(|| anyhow::anyhow!("device offline (no tunnel on port {port})"))?;
        if fwd.tunnel_id != dev.tunnel_id {
            return Err(crate::ports::Superseded::error());
        }
        let channel = fwd
            .handle
            .channel_open_forwarded_tcpip(fwd.address.clone(), fwd.client_port, "127.0.0.1", 0)
            .await
            .map_err(|e| anyhow::anyhow!("open forwarded-tcpip: {e}"))?;
        Ok(channel.into_stream())
    }

    /// 隧道刪除：斷開這條隧道金鑰的連線（forward 跟著釋放；裝置重連會因金鑰已刪而被拒）。回傳斷開的連線數。
    /// 只看有 forward 的連線：沒 forward 的連線碰不到任何東西，下次重連一樣會被拒。
    /// Tunnel deleted: drop the device's connections (their forwards go with them; it cannot reconnect).
    pub async fn disconnect_tunnel(&self, tunnel_id: i64) -> usize {
        self.disconnect_tunnel_because(tunnel_id, "tunnel deleted").await
    }

    /// 同 [`Self::disconnect_tunnel`]，自己給斷線原因（例：裝置金鑰換了，舊金鑰的連線不留）。
    /// As [`Self::disconnect_tunnel`] with its own reason (e.g. the device key changed; the old key's connection goes).
    /// 這個 port 換了主人（#734）——一個步驟，拿著 `transitions`：記下換手（`crate::ports`），並把這個 port 上的一切拿掉：
    /// 主轉發、備援、交接的退路、交接鎖定，不管是用通道金鑰還是擁有者的個人金鑰開的。登記轉發與交接的復原也拿這把鎖，所以
    /// 不是在這之前登記、被這裡拿掉，就是在這之後、被 epoch 擋下；拿掉的不會再被復原。回傳那些連線，由呼叫的人斷開。
    /// This port changed hands (#734) — one step under `transitions`: the change is recorded (`crate::ports`) and
    /// everything on the port is taken away: the primary forward, the standby, a handover's way back and its lock,
    /// whether opened with the tunnel key or the owner's personal key. Registering a forward and restoring a handover
    /// take the same lock, so a forward is either registered before and taken here, or comes after and is stopped by
    /// the epoch; nothing taken can be restored. The primary forward's period of the connection records closes here
    /// (`records`). Returns those connections for the caller to disconnect, and the tunnel whose primary forward was
    /// taken (its disconnect will not log the release any more).
    pub fn change_hands(&self, port: u16) -> (Vec<Handle>, Option<i64>) {
        let guard = self.transitions.locked();
        self.ports.changed_hands(i64::from(port));
        let mut handles: HashMap<u64, Handle> = HashMap::new();
        let primary = self.leave_primary(port);
        for f in primary.iter().cloned().chain([&self.standby, &self.demoted, &self.given_up].into_iter().filter_map(|m| m.remove(&port).map(|(_, f)| f))) {
            handles.entry(f.conn_id).or_insert_with(|| f.handle.clone());
        }
        self.handovers.remove(&port);
        self.locked.remove(&port);
        drop(guard);
        if primary.is_some() {
            self.publish_status();
        }
        (handles.into_values().collect(), primary.map(|f| f.tunnel_id))
    }

    /// 斷開 [`Self::change_hands`] 交出來的連線；回傳斷了幾條。/ Disconnect the connections [`Self::change_hands`] gave;
    /// returns how many.
    pub async fn disconnect_all(&self, handles: Vec<Handle>, reason: &str) -> usize {
        for h in &handles {
            let _ = h.disconnect(Disconnect::ByApplication, reason.into(), String::new()).await;
        }
        handles.len()
    }

    pub async fn disconnect_tunnel_because(&self, tunnel_id: i64, reason: &str) -> usize {
        let mut handles: HashMap<u64, Handle> = HashMap::new();
        for f in self.forwards.iter().chain(self.standby.iter()) {
            let is_tunnel = self.conns.get(&f.conn_id).is_some_and(|c| matches!(c.identity, Identity::Tunnel { tunnel_id: t, .. } if t == tunnel_id));
            if is_tunnel {
                handles.entry(f.conn_id).or_insert_with(|| f.handle.clone());
            }
        }
        for h in handles.values() {
            let _ = h.disconnect(Disconnect::ByApplication, reason.into(), String::new()).await;
        }
        handles.len()
    }

    /// 即時的「連上時間」是這一段的開始（跟連線歷史那一列同一個值），不是 SSH 連線認證的時間 —— 交接退回的那條連線早就
    /// 認證了，但從退回才開始帶著這個 port。/ The live "connected since" is the period's start (the same value as its history
    /// row), not when the SSH connection authenticated: a connection a handover returns to authenticated long before,
    /// but carries the port only from the return.
    ///
    /// 拿著 `transitions` 讀：轉發和它這一段一起換，所以一筆端點不會一半是舊的、一半是新的。呼叫的人不能拿著它。
    /// Read under `transitions`: a forward and its period change together, so an endpoint is never half old, half new.
    /// Callers must not hold it.
    fn publish_status(&self) {
        let _guard = self.transitions.locked();
        self.status.set_listen_ports(self.forwards.iter().map(|e| *e.key()).collect());
        let endpoints = self
            .forwards
            .iter()
            .filter_map(|f| {
                let port = *f.key();
                let mut ep = self.conns.get(&f.conn_id)?.endpoint();
                if let Some(stint) = self.stints.get(&port) {
                    ep.since = stint.started.clone();
                }
                Some((port, ep))
            })
            .collect();
        self.status.set_endpoints(endpoints);
    }

    /// 裝置的公網 IP 換了。先用離線 GeoIP 看新舊位址差在哪（[`crate::geoip::compare`]）：
    /// - 同一個網路業者、國家沒變 = ISP 換發的浮動 IP：只記一筆 `ip_rotated`，不通知、不發 webhook；
    /// - 換了業者 / 國家，或沒有資料分不出來：記 `ip_changed`、通知擁有者與 ADMIN sharee、發 webhook（可能搬了地方，
    ///   也可能金鑰被複製），payload 帶 `change` 與新舊位址的 `geo`。
    ///
    /// gateway 與 `device_info` 共用。
    /// The device's public IP changed. Offline GeoIP grades it: the same network owner in the same country (an ISP
    /// handing out a new address) is only logged as `ip_rotated`; another network or country, or no data to tell, is
    /// logged as `ip_changed`, sent to the owner and ADMIN sharees and emitted as the webhook event, with `change`
    /// and both addresses' `geo`.
    pub async fn announce_ip_change(&self, port: u16, ch: &db::tunnel_endpoints::IpChange, ip: &str, peer: Option<SocketAddr>) {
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
    async fn ssh_presence(&self, user_id: i64, port: u16, peer: SocketAddr, transport: Transport) -> Option<PresenceGuard> {
        let tunnel = db::tunnels::by_port(&self.db, port as i64).await.ok()?.into_iter().next()?;
        let user = db::users::by_id(&self.db, user_id).await.ok().flatten()?;
        let ip = Some(peer.ip().to_canonical().to_string());
        Some(self.presence.join(presence::Entry::new(tunnel.id, user_id, &user.username, presence::Kind::Ssh, ip).via(transport.via())))
    }

    /// 金鑰 → 身分（InternalKeysView 的規則，但不含服務金鑰）。
    async fn identify(&self, bare: &str) -> anyhow::Result<Option<Identity>> {
        let since = self.ports.epoch();
        let like = key_pattern(bare);
        if let Some(t) = db::tunnels::by_key_prefix(&self.db, &like).await? {
            // 也是擁有者自己（沒到期）的個人金鑰？是的話這條連線也能當人用。只認同一個人的：別人的個人金鑰
            // 本來就登記不成裝置金鑰，舊資料也不給。
            // Also the owner's own (unexpired) personal key? Then the connection may act as that person too. Only the
            // same person's: another user's personal key cannot become a device key, and old rows don't count either.
            let person = db::keys::user_key_owner_by_prefix(&self.db, &like).await? == Some(t.user_id) && self.person_allowed(t.user_id).await?;
            return Ok(Some(Identity::Tunnel { tunnel_id: t.id, user_id: t.user_id, reverse_port: t.reverse_port, person, since }));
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

    /// 誰可以要求在 port 上做 reverse forward：隧道金鑰只能開自己的 port；使用者金鑰只能開自己擁有的隧道。
    /// 被分享的人不行，否則裝置離線時可以佔住該 port 冒充裝置（後端連裝置不驗 host key）。
    /// 可以的話回傳這個 port 屬於的通道（轉發記在它名下）。/ When allowed, the tunnel the port belongs to (the forward is
    /// recorded under it).
    async fn may_forward(&self, id: &Identity, port: u16) -> anyhow::Result<Option<i64>> {
        Ok(match id {
            Identity::Tunnel { tunnel_id, reverse_port, .. } => (*reverse_port == port as i64).then_some(*tunnel_id),
            Identity::User { user_id } => db::tunnels::by_port(&self.db, port as i64).await?.iter().find(|t| t.user_id == *user_id).map(|t| t.id),
        })
    }

    /// 使用者是否可以經 direct-tcpip 連到 port：擁有者、ADMIN sharee，或至少有一個允許帳號的 sharee。
    /// 只看狀態的 sharee（沒有允許帳號）連不到裝置的 sshd：允許清單是唯一邊界（裝置分不出 Telepy 使用者），
    /// 沒有金鑰他登不進去，但裝置若開了密碼登入就能一直試。
    /// Owner, ADMIN sharee, or a sharee with at least one allowed account; a status-only sharee never reaches the device's sshd.
    async fn user_can_reach(&self, user_id: i64, port: u16) -> anyhow::Result<bool> {
        for t in db::tunnels::by_port(&self.db, port as i64).await? {
            if self.reaches(user_id, &t).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `direct-tcpip` 的名稱 → 隧道號碼。OpenSSH 會把 `HostName` 轉成小寫再放進 ProxyCommand 的 `%h`（`MyBox` 到這裡是
    /// `mybox`），所以不分大小寫：完全相同的排前面，挑第一條這個身分有權連的；都沒有權限就回完全相同的那條（沒有完全相同、
    /// 又只有一條時就是那條），拒絕才記在對的隧道上。只差大小寫又都能連的兩條：完全相同的那條。
    /// A `direct-tcpip` name → the tunnel's number. OpenSSH lowercases `HostName` before ProxyCommand's `%h` (`MyBox`
    /// arrives as `mybox`), so case is ignored: exact first, then the first match this identity may reach; with none
    /// reachable, the exact match (else the only one), so a refusal is logged on the right tunnel.
    async fn port_by_name(&self, id: Option<&Identity>, name: &str) -> anyhow::Result<Option<u16>> {
        let matches = db::tunnels::by_name_ignoring_case(&self.db, name).await?;
        if let Some(user_id) = id.and_then(Identity::person) {
            for t in &matches {
                if self.reaches(user_id, t).await? {
                    return Ok(u16::try_from(t.reverse_port).ok());
                }
            }
        }
        let fallback = matches.iter().find(|t| t.host_friendly_name == name).or(if matches.len() == 1 { matches.first() } else { None });
        Ok(fallback.and_then(|t| u16::try_from(t.reverse_port).ok()))
    }

    /// 這個人能不能經 gateway 連到這條隧道的裝置（`user_can_reach` 與招呼的裝置清單共用）。
    /// Whether this person may reach the tunnel's device through the gateway (shared by `user_can_reach` and the greeting).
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

    async fn may_connect(&self, id: &Identity, port: u16) -> anyhow::Result<bool> {
        if !self.forwards.contains_key(&port) {
            return Ok(false);
        }
        Ok(match id.person() {
            Some(user_id) => self.user_can_reach(user_id, port).await?,
            None => false,
        })
    }

    /// 記住 port → 這條連線（不綁本機 port）。交接開著、而且是同一條隧道的第二條連線時，先當備援。
    /// Remember port → connection; nothing is bound locally. During a handover a second connection of the same tunnel
    /// becomes the standby instead of being refused.
    fn register_forward(&self, conn_id: u64, address: &str, port: u16, client_port: u32, handle: Handle, owner: Owner) -> anyhow::Result<Registered> {
        let Owner { tunnel_id, since } = owner;
        let guard = self.transitions.locked();
        // 認出身分之後 port 換了主人（[`Self::change_hands`] 也拿這把鎖）：這個轉發屬於舊主人（#734）。/ The port changed
        // hands after the identity was looked up ([`Self::change_hands`] takes this lock too): the forward is the old
        // owner's (#734).
        if self.ports.changed_since(i64::from(port), since) {
            bail!("the port changed hands after this connection logged in");
        }
        let fwd = || Arc::new(Forward { port, address: address.to_string(), client_port, conn_id, handle: handle.clone(), tunnel_id });
        let owner = self.forwards.get(&port).is_some_and(|f| f.conn_id == conn_id);
        if let Some(install) = self.locked.get(&port).map(|l| l.clone()) {
            if !owner && self.install_of(conn_id).as_deref() != Some(install.as_str()) {
                bail!("port {port} is being handed over to the tunnel's new service");
            }
        }
        // 交接開著、而且這條是新裝的那個。/ A handover is open and this is the service just installed.
        let expected = self.handover_expects(port);
        let is_new = expected.is_some() && self.install_of(conn_id) == expected;
        if let Some(existing) = self.forwards.get(&port).map(|f| f.clone()) {
            if existing.conn_id == conn_id {
                return Ok(Registered::Primary);
            }
            if self.conns.contains_key(&existing.conn_id) {
                let same_tunnel = self.tunnel_of(conn_id).is_some() && self.tunnel_of(conn_id) == self.tunnel_of(existing.conn_id);
                if same_tunnel && is_new {
                    if self.standby_conn(port).is_some_and(|c| c != conn_id) {
                        bail!("port {port} already has a standby connection");
                    }
                    self.standby.insert(port, fwd());
                    return Ok(Registered::Standby);
                }
                bail!("port {port} is already forwarded by another live connection");
            }
            // 擁有者已斷線但尚未清理：接手。/ Stale owner: take over.
            self.leave_primary(port);
        }
        if is_new {
            // 舊連線先斷了、新服務直接拿到空的 port：一樣算接手，從這裡起鎖住。/ The old connection dropped first and
            // the new service found the port free: a takeover all the same, locked from here on.
            self.take_over(port, fwd());
        } else {
            self.enter_primary(port, fwd());
        }
        drop(guard);
        self.publish_status();
        Ok(Registered::Primary)
    }

    /// 連線自己取消 forward（`cancel-tcpip-forward`）。帶著 port 的那條放手 = 跟斷線一樣交給備援或退路；退路上那條自己
    /// 取消的，它就不再是退路（它的 client 已經不收這個 forward 的通道了）。
    /// A connection cancels its forward. When it is the one carrying the port, the port is passed on as on a
    /// disconnect (standby, else the way back); a connection that is the way back and cancels is no way back any more
    /// (its client no longer takes channels for this forward).
    fn unregister_forward(&self, conn_id: u64, port: u16) -> bool {
        let owned = {
            let _guard = self.transitions.locked();
            self.standby.remove_if(&port, |_, f| f.conn_id == conn_id);
            self.demoted.remove_if(&port, |_, f| f.conn_id == conn_id);
            self.given_up.remove_if(&port, |_, f| f.conn_id == conn_id);
            let owned = self.forwards.get(&port).is_some_and(|f| f.conn_id == conn_id);
            if owned {
                self.leave_primary(port);
                self.pass_on(port);
            }
            owned
        };
        if owned {
            self.publish_status();
        }
        owned
    }

    /// 斷線：放掉它的 forward；有活著的備援就由備援接手，不然退回交接前那條還活著的連線（回傳接手的 port 與連線）。
    /// Disconnect: release its forwards; a live standby takes over, else the forward returns to the connection a
    /// handover took it from when that one is still alive (returned: the ports and who has them now).
    fn on_disconnect(&self, conn_id: u64) -> Disconnected {
        let guard = self.transitions.locked();
        let info = self.conns.remove(&conn_id).map(|(_, v)| v);
        self.standby.retain(|_, f| f.conn_id != conn_id);
        self.demoted.retain(|_, f| f.conn_id != conn_id);
        self.given_up.retain(|_, f| f.conn_id != conn_id);
        let carried: Vec<u16> = self.forwards.iter().filter(|f| f.conn_id == conn_id).map(|f| *f.key()).collect();
        let mut dropped = Vec::new();
        for port in carried {
            if let Some(f) = self.leave_primary(port) {
                dropped.push((port, f.tunnel_id));
            }
        }
        let mut promoted = Vec::new();
        dropped.retain(|(port, _)| match self.pass_on(*port) {
            Some(conn) => {
                promoted.push((*port, conn));
                false
            }
            None => true,
        });
        drop(guard);
        self.publish_status();
        Disconnected { released: dropped, promoted, info }
    }

    /// 每條 forward 開一條 forwarded-tcpip 通道、讀裝置 sshd banner 的第一個 byte，當作 RTT。
    pub async fn probe_latency(&self) -> HashMap<u16, f64> {
        let forwards: Vec<Arc<Forward>> = self.forwards.iter().map(|e| e.value().clone()).collect();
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
            let tunnel_id = db::tunnels::by_port(&self.db, *port as i64).await.ok().and_then(|t| t.into_iter().next()).map(|t| t.id);
            let n = self.status.probe_failures(*port);
            self.event("degraded", None, Some(*port), tunnel_id, format!("Tunnel on port {port} is up but the device's SSH server is not answering ({n} probes in a row failed)")).await;
        }
        for port in before.difference(after) {
            if !self.forwards.contains_key(port) {
                continue;
            }
            let tunnel_id = db::tunnels::by_port(&self.db, *port as i64).await.ok().and_then(|t| t.into_iter().next()).map(|t| t.id);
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
    /// 「還沒認證」的位置：認證成功時還回去，否則連線結束（handler 被 drop）時還。
    /// The unauthenticated slot: given back on authentication, else when the connection ends (the handler drops).
    preauth_slot: Option<preauth::Slot>,
}

/// 一條連線最多同時開幾個招呼 channel。/ Greeting channels open at once per connection.
const MAX_GREETINGS: usize = 2;

impl GatewayHandler {
    /// 招呼一個 shell / exec 要求：印出招呼、exit 1、關掉。什麼都不執行。
    /// Answer a shell / exec request: print the greeting, exit 1, close. Nothing is run.
    async fn greet(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), anyhow::Error> {
        let Some(tty) = self.greetings.remove(&channel) else {
            session.channel_failure(channel)?;
            return Ok(());
        };
        let Some(user_id) = self.identity.as_ref().and_then(Identity::person) else {
            session.channel_failure(channel)?;
            session.close(channel)?;
            return Ok(());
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
                // 到期的個人金鑰：講清楚是到期，不是不認得。/ An expired personal key says so, not just "failed".
                if let Ok(Some((name, at))) = db::keys::expired_user_key_by_prefix(&self.gw.db, &key_pattern(&bare)).await {
                    self.gw.event("expired_key", Some(self.peer), None, None, format!("Expired key \"{name}\" (expired {at} UTC) for {user} from {} port {} ssh2: {} {}", self.peer.ip(), self.peer.port(), alg_label(key), key.fingerprint(HashAlg::Sha256))).await;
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

    async fn auth_succeeded(&mut self, _session: &mut Session) -> Result<(), Self::Error> {
        self.authed.store(true, Ordering::SeqCst);
        // 認證過了：把「還沒認證」的位置還回去。/ Authenticated: give the unauthenticated slot back.
        self.preauth_slot.take();
        if let Some(id) = &self.identity {
            self.gw.conns.insert(self.conn_id, ConnInfo { peer: self.peer, identity: id.clone(), since: crate::util::now_db(), transport: self.transport, install: self.install.clone(), tag: self.tag.clone() });
        }
        let tunnel_id = match &self.identity {
            Some(Identity::Tunnel { tunnel_id, .. }) => Some(*tunnel_id),
            _ => None,
        };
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
        // 隧道金鑰已經認出是哪條隧道：裝置要求哪個號碼都無所謂（0 也行），forward 一律記在隧道自己的號碼下，
        // 回給裝置的也是那個號碼。使用者金鑰認不出隧道，照舊只能開自己擁有的隧道的號碼。
        // A tunnel key identifies the tunnel: whatever number the device asks for (0 included), the forward is
        // registered under the tunnel's own number, which is also what the device is told. A user key cannot
        // identify a tunnel, so it still has to ask for the number of a tunnel the user owns.
        let (p, owner) = match &id {
            Identity::Tunnel { tunnel_id, reverse_port, since, .. } => match u16::try_from(*reverse_port) {
                Ok(p) => (p, Owner { tunnel_id: *tunnel_id, since: *since }),
                Err(_) => return Ok(false),
            },
            Identity::User { .. } => {
                let Ok(p) = u16::try_from(requested) else { return Ok(false) };
                let since = self.gw.ports.epoch();
                let found = if p == 0 { None } else { self.gw.may_forward(&id, p).await? };
                let Some(tunnel_id) = found else {
                    self.gw.event("refused_forward", Some(self.peer), Some(p), None, format!("Refused remote forward for port {p} from {} port {} (not authorized)", self.peer.ip(), self.peer.port())).await;
                    return Ok(false);
                };
                (p, Owner { tunnel_id, since })
            }
        };
        let tunnel_id = Some(owner.tunnel_id);
        *port = u32::from(p);
        // 裝置要求了一個號碼（不是 0）時，它的 OpenSSH 只記得那個號碼：之後開 forwarded-tcpip 要用它。
        // A device that asked for a number (not 0) only remembers that one: forwarded-tcpip channels must use it.
        let client_port = if requested == 0 { u32::from(p) } else { requested };
        let asked = if requested != u32::from(p) { format!(" (the device asked for {requested})") } else { String::new() };
        match self.gw.register_forward(self.conn_id, address, p, client_port, session.handle(), owner) {
            Ok(Registered::Standby) => {
                self.gw.event("standby_forward", Some(self.peer), Some(p), tunnel_id, format!("Standby forward on port {p} from {} port {} (waiting to take over from the running connection)", self.peer.ip(), self.peer.port())).await;
                Ok(true)
            }
            Ok(Registered::Primary) => {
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
        let p = match &self.identity {
            Some(Identity::Tunnel { reverse_port, .. }) => match u16::try_from(*reverse_port) {
                Ok(p) => p,
                Err(_) => return Ok(false),
            },
            _ => match u16::try_from(port) {
                Ok(p) => p,
                Err(_) => return Ok(false),
            },
        };
        Ok(self.gw.unregister_forward(self.conn_id, p))
    }

    async fn channel_open_session(&mut self, channel: Channel<Msg>, reply: server::ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        // 隧道金鑰（裝置）不開 session；個人金鑰只開來印招呼（最多同時 2 個），不配 pty、不執行任何東西。
        // Tunnel keys get no session; a personal key gets one only for the greeting (≤ 2 at once): no pty, nothing run.
        if self.identity.as_ref().and_then(Identity::person).is_none() || self.greetings.len() >= MAX_GREETINGS {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        self.greetings.insert(channel.id(), false);
        reply.accept().await;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(&mut self, channel: ChannelId, _term: &str, _cols: u32, _rows: u32, _pw: u32, _ph: u32, _modes: &[(russh::Pty, u32)], session: &mut Session) -> Result<(), Self::Error> {
        // 只記下「要了 pty」（招呼可以畫圖、上色）；什麼都不配。/ Only remember a pty was asked for; nothing is allocated.
        match self.greetings.get_mut(&channel) {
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

    async fn exec_request(&mut self, channel: ChannelId, _data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        // 指令內容不看、不記、不執行。/ The command is neither read, logged nor run.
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
        // `localhost:<號碼>`（舊寫法）或 `<隧道名稱>:<任意 port>`：名稱全站唯一，直接換成那條隧道的號碼。
        // `localhost:<number>` (the old form) or `<tunnel name>:<any port>`: names are unique, so the name picks the tunnel.
        let loopback = matches!(host_to_connect, "localhost" | "127.0.0.1" | "::1");
        let port = if loopback { u16::try_from(port_to_connect).ok() } else { self.gw.port_by_name(self.identity.as_ref(), host_to_connect).await? };
        let allowed = match (port, &self.identity) {
            (Some(p), Some(id)) => self.gw.may_connect(id, p).await?,
            _ => false,
        };
        let Some(fwd) = port.and_then(|p| self.gw.forwards.get(&p).map(|f| f.clone())).filter(|_| allowed) else {
            // 記在那條隧道上（有的話）：擁有者在 Logs 看得到誰敲過門。/ On the tunnel when there is one, so its owner sees it in Logs.
            let tunnel_id = match port {
                Some(p) => db::tunnels::by_port(&self.gw.db, p as i64).await?.first().map(|t| t.id),
                None => None,
            };
            self.gw.event("refused_direct", Some(self.peer), port, tunnel_id, format!("Refused direct-tcpip to {host_to_connect}:{port_to_connect} from {} port {}", self.peer.ip(), self.peer.port())).await;
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        // 敏感隧道：這個人 15 分鐘內在網頁確認過才放行；沒有就拒絕，並請他到網頁確認。
        // Sensitive tunnel: only after a web confirmation within the window; otherwise refuse and ask in the web.
        if let (Some(user_id), Some(p)) = (self.identity.as_ref().and_then(Identity::person), port) {
            if let Some(t) = self.gw.step_up_blocks(user_id, p).await? {
                let msg = format!("Refused direct-tcpip to tunnel {} for user {user_id}: confirm it's you in Telepy first (step-up) from {} port {}", t.host_friendly_name, self.peer.ip(), self.peer.port());
                self.gw.event("step_up_required", Some(self.peer), port, Some(t.id), msg).await;
                self.gw.hub.notify_user(
                    user_id,
                    &serde_json::json!({ "action": "STEP-UP-REQUIRED", "tunnel_id": t.id, "tunnel_name": t.host_friendly_name,
                                         "details": format!("SSH to \"{}\" needs you to confirm it's you in Telepy first", t.host_friendly_name) }),
                );
                reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
                return Ok(());
            }
        }
        reply.accept().await;
        let originator = originator_address.to_string();
        let guard = match (self.identity.as_ref().and_then(Identity::person), port) {
            (Some(user_id), Some(p)) => self.gw.ssh_presence(user_id, p, self.peer, self.transport).await,
            _ => None,
        };
        let gw = self.gw.clone();
        let peer = self.peer;
        let fwd_port = fwd.port;
        let quiet = self.gw.config.relay_half_closed;
        let open_limit = self.gw.config.device_direct_open;
        tokio::spawn(async move {
            let bridge = bridge_channels(fwd, channel, originator, originator_port, quiet, open_limit);
            let result = match guard {
                // 有人從即時 session 頁結束它：丟掉兩端的 stream，筆電的 ssh 跟著斷。
                // Ended from the live sessions page: dropping both streams ends the laptop's ssh.
                Some(mut presence) => tokio::select! {
                    r = bridge => r,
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
                },
                None => bridge.await,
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
        let Disconnected { released: dropped, promoted, info } = self.gw.on_disconnect(self.conn_id);
        let gw = self.gw.clone();
        let peer = info.as_ref().map(|i| i.peer).unwrap_or(self.peer);
        let identity = info.map(|i| i.identity);
        let tunnel_id = match &identity {
            Some(Identity::Tunnel { tunnel_id, .. }) => Some(*tunnel_id),
            _ => None,
        };
        let who = match identity {
            Some(Identity::Tunnel { tunnel_id, user_id, person: true, .. }) => format!(" (tunnel {tunnel_id}, user {user_id})"),
            Some(Identity::Tunnel { tunnel_id, .. }) => format!(" (tunnel {tunnel_id})"),
            Some(Identity::User { user_id }) => format!(" (user {user_id})"),
            None => String::new(),
        };
        let authed = self.authed.load(Ordering::SeqCst);
        let user = gw.config.gateway_user.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                if authed {
                    gw.event("disconnect", Some(peer), None, tunnel_id, format!("Disconnected from user {user}{who} {} port {}", peer.ip(), peer.port())).await;
                    for (p, tunnel) in dropped {
                        gw.event("forward_released", Some(peer), Some(p), Some(tunnel), format!("Remote forward on port {p} released ({} port {})", peer.ip(), peer.port())).await;
                    }
                    for (p, _) in promoted {
                        gw.event("handover", Some(peer), Some(p), tunnel_id, format!("Remote forward on port {p} moved to the standby connection ({} port {} disconnected)", peer.ip(), peer.port())).await;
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
    let handler = GatewayHandler { gw: gw.clone(), conn_id, peer, transport, identity: None, offered: None, install: None, tag: None, key_desc: String::new(), authed: authed.clone(), greetings: HashMap::new(), preauth_slot: Some(preauth_slot) };
    let grace = gw.config.gateway_login_grace;
    // `run_stream` 等的是對方的 SSH 版本那一行：真的 ssh 一連上就送，所以這裡給的時間短（`GATEWAY_BANNER_SECS`），
    // 連上來不講話的連線很快就讓出位置；之後的金鑰交換與認證由下面的 LoginGraceTime 管。
    // `run_stream` waits for the peer's SSH version line, which a real ssh sends at once, so the wait is short
    // (`GATEWAY_BANNER_SECS`) and a silent connection gives its place up quickly; the key exchange and the
    // authentication after it are bounded by the login grace time below.
    let session = match tokio::time::timeout(gw.config.gateway_banner_timeout.min(grace), server::run_stream(gw.server_config.clone(), stream, handler)).await {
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
    let grace_handle = session.handle();
    let grace_flag = authed.clone();
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        if !grace_flag.load(Ordering::SeqCst) {
            let _ = grace_handle.disconnect(Disconnect::ByApplication, "login grace time exceeded".into(), String::new()).await;
        }
    });
    if let Err(e) = session.await {
        tracing::debug!(%peer, error = %e, "gateway: session ended with error");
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
