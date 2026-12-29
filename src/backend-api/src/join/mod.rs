//! 一行指令加入裝置（#14）：網頁發一張短效的 join 票，裝置上跑 `install.sh --token …` 自己產生金鑰、
//! 註冊隧道、授權 Telepy 的服務金鑰、裝好反向隧道服務，再請伺服器驗證一次真的登入。
//! 票在記憶體裡，也照順序寫進 `telepy_join_ticket`（[`JoinTickets::attach`]），重開機後還在；token 只存 SHA-256；
//! 同一張票只能註冊一次，之後在 [`STATUS_TTL`] 內可查進度。
//! One-command device join: a short-lived ticket minted on the web; the device registers itself with it and
//! the server verifies a real login through the new tunnel. Tickets live in memory and are written, in order, to
//! `telepy_join_ticket` ([`JoinTickets::attach`]), so a restart keeps them; tokens are kept hashed.

use crate::util::TimeMath;
use crate::util::Locked;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::{watch, Notify};

use crate::access_change::Actor;
use crate::oauth::{hash_token, random_token};
use crate::ports::Device;

pub mod run;
pub mod run_windows;

/// `expires_at` 對應的單調時鐘時間點（已過 = 現在）。/ The monotonic instant of `expires_at` (now, when past).
fn deadline_for(expires_at: DateTime<Utc>) -> Instant {
    Instant::now().plus(expires_at.signed_duration_since(Utc::now()).to_std().unwrap_or_default())
}

/// 加入標記：一次加入給新服務登入名稱的一段（`telepy-<代號>.<標記>`，`gateway::parse_login`）。小寫英數 8 個字。
/// A join tag: the part a join gives the new service's login name (`telepy-<id>.<tag>`, `gateway::parse_login`).
/// Eight lowercase letters and digits.
pub fn is_login_tag(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// 新的加入標記。/ A new join tag.
pub fn new_login_tag() -> String {
    crate::util::random_alnum(8).to_ascii_lowercase()
}

/// 等寫進資料庫最多多久。/ How long a request waits for the database write at most.
const FLUSH_WAIT: Duration = Duration::from_secs(5);
/// 認領之後至少還留多久（註冊要寫資料庫、建通道）：快到期才來的註冊不會做到一半被清掉。/ How long a claimed ticket
/// stays at least (a registration writes the database and creates a tunnel), so one that came near the expiry isn't
/// swept away midway.
const CLAIM_GRACE: Duration = Duration::from_secs(120);

/// 還沒用的票多久失效。/ How long an unused ticket stays valid.
pub const TICKET_TTL: Duration = Duration::from_secs(30 * 60);
/// 註冊後還能查進度多久。/ How long the progress stays readable after registration.
pub const STATUS_TTL: Duration = Duration::from_secs(30 * 60);
/// 每人同時有效的票上限。/ Open tickets per user.
pub const MAX_OPEN_PER_USER: usize = 10;
/// token 前綴（方便祕密掃描辨識）。/ Token prefix (helps secret scanners).
pub const TOKEN_PREFIX: &str = "tpj_";

/// waiting → registered → connected → verified | failed
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// 等裝置來註冊。/ Waiting for the device.
    Waiting,
    /// 隧道建好了，等裝置連上。/ Tunnel created; waiting for the device to connect.
    Registered,
    /// 連上了，正在驗證登入。/ Connected; verifying a login.
    Connected,
    Verified,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ticket {
    /// 公開 id（網頁查進度 / 撤銷用；不是 token）。/ Public id for the owner's UI (not the secret).
    pub id: String,
    #[serde(skip)]
    pub token_hash: String,
    #[serde(skip)]
    pub user_id: i64,
    /// 下這行指令的是誰、從哪裡來的：來兌現的是裝置，日誌說的是這個人。以前存的票沒有。
    /// Who made this command, and by what way in: the device redeems it, and the log names who made it. None for a ticket stored
    /// before this was kept.
    #[serde(skip)]
    pub by: Option<Actor>,
    /// 指定的隧道名稱（沒指定就用裝置的 hostname）。/ Requested tunnel name.
    pub name: Option<String>,
    /// 建立時把我的金鑰放進裝置的金鑰清單。/ Seed the device key list with my keys.
    pub key_list_mine: bool,
    /// 裝置怎麼連 gateway：`ssh`（24242）或 `websocket`（只開網頁 port 的網路）。/ How the device reaches the gateway.
    pub transport: String,
    /// 重新加入這條通道（通道頁發的）：只認這條通道的金鑰，對不上就拒絕，不另開通道、也不換金鑰。
    /// Rejoin this tunnel (minted on the tunnel's page): only this tunnel's key is accepted; anything else is refused,
    /// never a new tunnel and never a changed key.
    pub rejoin: Option<i64>,
    /// 只准加入新裝置：這台機器的金鑰已經是一條通道就拒絕，什麼都不動。`telepy join` 在本機跑時要的：再加一次會悄悄換掉那條
    /// 通道的服務，而那個 shell 可能正是經過它進來的；要做那件事得用重新加入明說。
    /// New devices only: refused, with nothing changed, when this machine's key already is a tunnel. Asked for by
    /// `telepy join` on the computer itself: joining again would quietly replace that tunnel's service, and the shell may
    /// have come in through it; that has to be asked for as a rejoin.
    pub new_only: bool,
    pub phase: Phase,
    /// 失敗原因或補充說明。/ Failure reason or a note.
    pub detail: Option<String>,
    /// 登記時的目的地（之前存的票沒有）。/ The destination it was registered with (tickets stored earlier have none).
    pub dev: Option<Device>,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub reverse_port: Option<i64>,
    /// Telepy 登入裝置用的帳號。/ The device account Telepy logs in to.
    pub username: Option<String>,
    /// 裝置自己的 SSH port（隧道另一端接到這裡）。/ The device's own SSH port.
    pub ssh_port: Option<i64>,
    pub hostname: Option<String>,
    pub os: Option<String>,
    /// 這台機器已經是擁有者的另一條隧道（同一組 SSH host key）。/ The owner's other tunnel on this very machine.
    pub same_machine_as: Option<SameMachine>,
    /// 腳本偵測到的環境（shell、SSH client / server、服務管理器、keepalive 模式…；[`parse_facts`]）。
    /// What the install script found on the device (shell, SSH client / server, init, keepalive mode…).
    pub facts: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[serde(skip)]
    pub deadline: Instant,
    /// 驗證中（避免同時跑兩次）。/ A login check is running.
    #[serde(skip)]
    pub verifying: bool,
    /// [`Registration::old_conn`]。
    #[serde(skip)]
    pub old_conn: Option<u64>,
    /// [`Registration::pending`]。
    #[serde(skip)]
    pub pending: Option<Pending>,
    /// [`Registration::login_tag`]。
    #[serde(skip)]
    pub login_tag: Option<String>,
    /// Telepy 在裝置上替擁有者跑這張票（`POST …/rejoin/run`）的進度；擁有者自己貼指令的票沒有。
    /// The progress of Telepy running this ticket on the device for its owner (`POST …/rejoin/run`); none when the
    /// owner pastes the command.
    pub run: Option<run::RunInfo>,
    /// 那次代跑在裝置上的暫存目錄（收結果、清掉用）：不進 API 的 JSON。/ That run's temporary folder on the device (to
    /// collect and remove): never in the API's JSON.
    #[serde(skip)]
    pub run_dir: Option<String>,
    /// 還有工作跟著那次代跑（拿著通道的鎖）：這段時間別的指令不能註冊這條通道。重開機後沒有。/ A task still follows that
    /// run (holding the tunnel's locks): meanwhile no other command may register this tunnel. None after a restart.
    #[serde(skip)]
    pub run_active: bool,
}

/// 加入一條**已經有的**通道時，要等驗證通過才改的設定：註冊只拿得出公鑰（誰都可能知道），真的用私鑰連上來、Telepy 也
/// 登入成功了，才算這台機器說話算數。新的通道沒有這一步（它就是這次註冊建的）。
/// For an **existing** tunnel, the settings changed only once the join is verified: a registration only shows a public
/// key (which others may know); a connection made with the private key, through which Telepy then logs in, is what
/// lets this machine change them. A new tunnel has no such step (this registration created it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// Telepy 登入用的帳號（沒有就加上；通道還沒有預設帳號就設成它）。/ The login account (added when missing; the
    /// default when the tunnel has none).
    pub username: String,
    /// 裝置實際裝的連線方式。/ The way in the device actually installed.
    pub way_in: String,
    /// 腳本偵測到的環境（記到裝置安裝的紀錄）。/ What the script found (recorded on the device install).
    pub facts: Option<Value>,
}

/// 寫進資料庫的票（記憶體那份去掉只在這次執行有意義的欄位：`deadline` 從 `expires_at` 算、`verifying` 重來、
/// `old_conn` 是這次執行的連線編號）。/ A ticket as stored: the in-memory one without what only means something in
/// this run (`deadline` comes from `expires_at`, `verifying` starts over, `old_conn` is this run's connection number).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    id: String,
    token_hash: String,
    user_id: i64,
    #[serde(default)]
    by: Option<Actor>,
    name: Option<String>,
    key_list_mine: bool,
    transport: String,
    rejoin: Option<i64>,
    #[serde(default)]
    new_only: bool,
    phase: Phase,
    detail: Option<String>,
    #[serde(default)]
    dev: Option<Device>,
    tunnel_id: Option<i64>,
    tunnel_name: Option<String>,
    reverse_port: Option<i64>,
    username: Option<String>,
    ssh_port: Option<i64>,
    hostname: Option<String>,
    os: Option<String>,
    same_machine_as: Option<SameMachine>,
    facts: Option<Value>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    pending: Option<Pending>,
    #[serde(default)]
    login_tag: Option<String>,
    /// 登記時舊服務還連著（重新加入一條在線的通道）。重開機後連線編號重來，只剩「有過」這件事。
    /// The old service was connected at registration (a rejoin of an online tunnel). After a restart connection
    /// numbers start over; only the fact that there was one is kept.
    #[serde(default)]
    had_old_conn: bool,
    #[serde(default)]
    run: Option<run::RunInfo>,
    #[serde(default)]
    run_dir: Option<String>,
}

impl Stored {
    fn of(t: &Ticket) -> Stored {
        Stored {
            id: t.id.clone(),
            token_hash: t.token_hash.clone(),
            user_id: t.user_id,
            by: t.by.clone(),
            name: t.name.clone(),
            key_list_mine: t.key_list_mine,
            transport: t.transport.clone(),
            rejoin: t.rejoin,
            new_only: t.new_only,
            phase: t.phase,
            detail: t.detail.clone(),
            dev: t.dev,
            tunnel_id: t.tunnel_id,
            tunnel_name: t.tunnel_name.clone(),
            reverse_port: t.reverse_port,
            username: t.username.clone(),
            ssh_port: t.ssh_port,
            hostname: t.hostname.clone(),
            os: t.os.clone(),
            same_machine_as: t.same_machine_as.clone(),
            facts: t.facts.clone(),
            created_at: t.created_at,
            expires_at: t.expires_at,
            pending: t.pending.clone(),
            login_tag: t.login_tag.clone(),
            had_old_conn: t.old_conn.is_some(),
            run: t.run.clone(),
            run_dir: t.run_dir.clone(),
        }
    }

    /// 載回來的票；過期的 None。驗證中途重開：從頭再驗。期限照存的 `expires_at`，載入花的時間不會多送。
    /// A loaded ticket; None when expired. A check cut by the restart starts over. The deadline is the stored
    /// `expires_at`: the time loading took is not given back.
    fn into_ticket(self) -> Option<Ticket> {
        let left = self.expires_at.signed_duration_since(Utc::now()).to_std().ok().filter(|d| !d.is_zero())?;
        // 有加入標記就分得出新舊服務，不用說明。/ With a join tag old and new services are told apart: no note needed.
        let resumed = (self.had_old_conn && self.login_tag.is_none() && matches!(self.phase, Phase::Registered | Phase::Connected)).then(|| RESUMED_NOTE.to_string());
        Some(Ticket {
            id: self.id,
            token_hash: self.token_hash,
            user_id: self.user_id,
            by: self.by,
            name: self.name,
            key_list_mine: self.key_list_mine,
            transport: self.transport,
            rejoin: self.rejoin,
            new_only: self.new_only,
            // 驗證到一半：回到「已連線」前一步，重新看一次連線。註冊到一半（認領了、還沒有通道）：回到等待，
            // 同一行指令可以再跑。/ Mid-check: back one step, to look at the connection again. Mid-registration
            // (claimed, no tunnel yet): waiting again, so the same command can run again.
            phase: match self.phase {
                Phase::Connected => Phase::Registered,
                Phase::Registered if self.tunnel_id.is_none() => Phase::Waiting,
                p => p,
            },
            detail: resumed.or(self.detail),
            dev: self.dev,
            tunnel_id: self.tunnel_id,
            tunnel_name: self.tunnel_name,
            reverse_port: self.reverse_port,
            username: self.username,
            ssh_port: self.ssh_port,
            hostname: self.hostname,
            os: self.os,
            same_machine_as: self.same_machine_as,
            facts: self.facts,
            created_at: self.created_at,
            expires_at: self.expires_at,
            deadline: Instant::now().plus(left),
            verifying: false,
            old_conn: None,
            pending: self.pending,
            login_tag: self.login_tag,
            // 跟著代跑的工作沒有跨過重開。/ The task following a run did not survive the restart.
            run: self.run.map(run::RunInfo::after_restart),
            run_dir: self.run_dir,
            run_active: false,
        })
    }
}

/// 重新加入等驗證時 Telepy 重開了：連線編號重來，分不出連上來的是換上的新服務還是重連的舊服務。照樣驗證（登入成功
/// 一樣證明是拿著金鑰的那台機器），但說清楚。/ Telepy restarted while a rejoin waited for its check: connection numbers
/// start over, so the connection that comes up may be the old service reconnecting rather than its replacement. The
/// check still runs (a login still proves the machine holding the key), and this is said.
/// 同一條通道後來又有新的加入註冊了：這張就不再驗證。/ A newer join registered for the same tunnel: this one is
/// not checked any more.
pub const SUPERSEDED: &str = "A newer join command registered this tunnel, so this one was not checked; follow the newer one.";

pub const RESUMED_NOTE: &str = "Telepy restarted while this command waited for the device; the check uses whichever connection the tunnel has now, which may still be the earlier service.";

/// 寫入任務的待辦：每張票只留最新的樣子（None = 刪掉），所以資料庫慢的時候也不會越積越多；`seq` 每次改動加一，
/// `done` 是寫完的那一個。/ The writer's to-do list: only the latest state of each ticket (None = delete), so a slow
/// database never lets it grow; `seq` counts changes, `done` is the last one written.
/// 每張票（token 的雜湊）最新的樣子（None = 刪掉），和改動的序號。/ Each ticket's latest state by token hash (None =
/// delete), and the change counter.
type Dirty = (HashMap<String, Option<Box<Stored>>>, u64);

struct Store {
    dirty: Mutex<Dirty>,
    wake: Notify,
    done: watch::Sender<u64>,
}

impl Ticket {
    pub fn open(&self) -> bool {
        self.phase == Phase::Waiting
    }
}

/// 註冊時裝置送來的資料（已驗證）。/ What the device sent, validated.
#[derive(Debug, Clone)]
pub struct Registration {
    /// 登記時的目的地：之後驗證的得是同一個。/ The destination it was registered with: what is verified later must be the same.
    pub dev: Device,
    pub tunnel_name: String,
    pub username: String,
    pub ssh_port: i64,
    pub hostname: String,
    pub os: String,
    pub same_machine_as: Option<SameMachine>,
    pub facts: Option<Value>,
    /// 重新加入一條在線的通道時，登記那一刻帶著它的連線：驗證要等**另一條**（換上的新服務）才算，不然舊服務會被當成
    /// 新的驗證過。/ Rejoining an online tunnel: the connection carrying it at registration. Verification waits for
    /// **another** one (the replacement), else the old service would be verified as the new.
    pub old_conn: Option<u64>,
    /// 已經有的通道：等驗證通過才改的設定（[`Pending`]）；新的通道 None。/ An existing tunnel: the settings changed
    /// once the join is verified; None for a new tunnel.
    pub pending: Option<Pending>,
    /// 已經有的通道：新服務登入名稱要帶的標記（[`is_login_tag`]），驗證只認帶著它的連線；新的通道 None。
    /// An existing tunnel: the tag the new service's login name carries; the check only counts a connection with it.
    /// None for a new tunnel.
    pub login_tag: Option<String>,
}

/// 同一台機器上、同一個擁有者的另一條隧道。/ The same owner's other tunnel on the same machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SameMachine {
    pub id: i64,
    pub name: String,
}

#[derive(Default)]
pub struct JoinTickets {
    inner: Mutex<HashMap<String, Ticket>>,
    /// 寫入任務（[`Self::attach`] 之後才有；沒有就只放記憶體）。/ The writer task (after [`Self::attach`]; without
    /// it tickets live in memory only).
    store: Mutex<Option<Arc<Store>>>,
}

/// 代跑的票發不出來的原因。/ Why a run's ticket can't be minted.
#[derive(Debug, PartialEq, Eq)]
pub enum RunMint {
    /// 這條通道有別的未完成的票或代跑。/ The tunnel has another unfinished ticket or run.
    Busy,
    /// 這個人開著的票太多。/ Too many open tickets for this person.
    TooMany,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TakeError {
    /// 不存在、過期或已撤銷。/ Unknown, expired or revoked.
    Invalid,
    /// 已經用過。/ Already used.
    Used,
}

/// 一張票收誰。/ Whom a ticket accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Accepts {
    /// 新裝置，或擁有者自己的一條通道再裝一次。/ A new device, or one of the owner's own tunnels again.
    Any,
    /// 只收新裝置（[`Ticket::new_only`]）。/ New devices only.
    New,
    /// 只收這條通道（[`Ticket::rejoin`]）。/ This tunnel only.
    Tunnel(i64),
}

/// 新的一張票。/ A new ticket.
struct New<'a> {
    user_id: i64,
    by: Option<Actor>,
    name: Option<String>,
    key_list_mine: bool,
    transport: &'a str,
    accepts: Accepts,
}

impl New<'_> {
    fn rejoin(user_id: i64, by: Actor, tunnel_id: i64, transport: &str) -> New<'_> {
        New { user_id, by: Some(by), name: None, key_list_mine: false, transport, accepts: Accepts::Tunnel(tunnel_id) }
    }
}

impl JoinTickets {
    fn sweep(&self, map: &mut HashMap<String, Ticket>) {
        let now = Instant::now();
        let gone: Vec<String> = map.iter().filter(|(_, t)| t.deadline <= now).map(|(k, _)| k.clone()).collect();
        for k in gone {
            map.remove(&k);
            self.send(k, None);
        }
    }

    fn send(&self, token_hash: String, state: Option<Box<Stored>>) {
        let store = self.store.locked().clone();
        if let Some(store) = store {
            {
                let mut d = store.dirty.locked();
                d.0.insert(token_hash, state);
                d.1 = d.1.wrapping_add(1);
            }
            store.wake.notify_one();
        }
    }

    /// 記下一張票現在的樣子（同一張票只寫最新的）。/ Record a ticket as it is now (only its latest state is written).
    fn save(&self, t: &Ticket) {
        self.send(t.token_hash.clone(), Some(Box::new(Stored::of(t))));
    }

    /// 接上資料庫：把還沒過期的票載回記憶體，之後每次改動照順序寫回去。啟動時呼叫一次。
    /// Attach the database: load the tickets that haven't expired, then write every change back in order. Called
    /// once at startup.
    pub async fn attach(&self, db: crate::db::Db) -> anyhow::Result<usize> {
        crate::db::join_tickets::delete_expired(&db, Utc::now()).await?;
        let rows = crate::db::join_tickets::all(&db).await?;
        let mut loaded: usize = 0;
        {
            let mut map = self.inner.locked();
            for data in rows {
                let Ok(stored) = serde_json::from_str::<Stored>(&data) else { continue };
                if let Some(t) = stored.into_ticket() {
                    map.insert(t.token_hash.clone(), t);
                    loaded = loaded.saturating_add(1);
                }
            }
        }
        let (done, _) = watch::channel(0u64);
        let store = Arc::new(Store { dirty: Mutex::new((HashMap::new(), 0)), wake: Notify::new(), done });
        *self.store.locked() = Some(store.clone());
        tokio::spawn(async move {
            loop {
                store.wake.notified().await;
                loop {
                    let (batch, seq) = {
                        let mut d = store.dirty.locked();
                        if d.0.is_empty() {
                            break;
                        }
                        (std::mem::take(&mut d.0), d.1)
                    };
                    for (hash, state) in batch {
                        let r = match state {
                            Some(s) => match serde_json::to_string(&s) {
                                Ok(data) => crate::db::join_tickets::upsert(&db, &hash, &s.id, s.user_id, s.expires_at, &data).await,
                                Err(e) => Err(anyhow::anyhow!(e)),
                            },
                            None => crate::db::join_tickets::delete(&db, &hash).await,
                        };
                        if let Err(e) = r {
                            tracing::warn!(error = %e, "join: cannot store a join command");
                        }
                    }
                    store.done.send_replace(seq);
                }
            }
        });
        Ok(loaded)
    }

    /// 等之前的改動都寫進資料庫：撤銷、註冊這種「之後不能再用」的改動，回答之前先等它（重開機不會讓用掉或撤銷的
    /// 指令復活）。/ Wait until every earlier change is in the database: changes that end a command's use (revoked,
    /// registered) wait for it before answering, so a restart can't bring a used or revoked command back.
    pub async fn flushed(&self) {
        let store = self.store.locked().clone();
        let Some(store) = store else { return };
        let want = store.dirty.locked().1;
        let mut rx = store.done.subscribe();
        // 寫入任務不會停，但萬一停了，請求也不能永遠等：最多等這麼久，之後照樣回答（只記在記憶體）。
        // The writer task doesn't stop, but should it, a request must not wait forever: this long at most, then it
        // answers anyway (the change is in memory).
        if tokio::time::timeout(FLUSH_WAIT, rx.wait_for(|done| *done >= want)).await.is_err() {
            tracing::warn!("join: the database write of a join command is late; answering without it");
        }
    }

    /// 發一張票；回傳 (token 原文, 票)。超過每人上限回 None。/ Mint a ticket; None when the user has too many open.
    pub fn mint(&self, user_id: i64, by: Actor, name: Option<String>, key_list_mine: bool, transport: &str) -> Option<(String, Ticket)> {
        self.mint_with(New { user_id, by: Some(by), name, key_list_mine, transport, accepts: Accepts::Any })
    }

    /// 只准加入新裝置的票（[`Ticket::new_only`]）。/ A ticket for new devices only.
    pub fn mint_new_only(&self, user_id: i64, by: Actor, name: Option<String>, key_list_mine: bool, transport: &str) -> Option<(String, Ticket)> {
        self.mint_with(New { user_id, by: Some(by), name, key_list_mine, transport, accepts: Accepts::New })
    }

    /// 重新加入這條通道的票（[`Ticket::rejoin`]）。/ A ticket that rejoins this tunnel only.
    pub fn mint_rejoin(&self, user_id: i64, by: Actor, tunnel_id: i64, transport: &str) -> Option<(String, Ticket)> {
        self.mint_with(New::rejoin(user_id, by, tunnel_id, transport))
    }

    fn mint_with(&self, new: New) -> Option<(String, Ticket)> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        self.mint_locked(&mut map, new)
    }

    /// 代跑的票：在同一把鎖裡確認這條通道沒有別的未完成的票、發票、標成代跑中，中間沒有空隙讓別的註冊插進來。
    /// A run's ticket: under one lock, check the tunnel has no other unfinished ticket, mint, and mark the run active,
    /// leaving no gap for another registration.
    pub fn mint_run(&self, user_id: i64, by: Actor, tunnel_id: i64, transport: &str, info: run::RunInfo, dir: &str) -> Result<(String, Ticket), RunMint> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        if Self::unfinished_in(&map, tunnel_id) {
            return Err(RunMint::Busy);
        }
        let (token, mut ticket) = self.mint_locked(&mut map, New::rejoin(user_id, by, tunnel_id, transport)).ok_or(RunMint::TooMany)?;
        if let Some(t) = map.get_mut(&ticket.token_hash) {
            t.run = Some(info);
            t.run_dir = Some(dir.to_string());
            t.run_active = true;
            ticket = t.clone();
            self.save(&ticket);
        }
        Ok((token, ticket))
    }

    fn mint_locked(&self, map: &mut HashMap<String, Ticket>, new: New) -> Option<(String, Ticket)> {
        let New { user_id, by, name, key_list_mine, transport, accepts } = new;
        if map.values().filter(|t| t.user_id == user_id && t.open()).count() >= MAX_OPEN_PER_USER {
            return None;
        }
        let token = random_token(TOKEN_PREFIX);
        let now = Utc::now();
        let ticket = Ticket {
            id: crate::util::random_alnum(12),
            token_hash: hash_token(&token),
            user_id,
            by,
            name,
            key_list_mine,
            transport: transport.to_string(),
            rejoin: if let Accepts::Tunnel(id) = accepts { Some(id) } else { None },
            new_only: accepts == Accepts::New,
            phase: Phase::Waiting,
            detail: None,
            dev: None,
            tunnel_id: None,
            tunnel_name: None,
            reverse_port: None,
            username: None,
            ssh_port: None,
            hostname: None,
            os: None,
            same_machine_as: None,
            facts: None,
            created_at: now,
            expires_at: now.plus(chrono::Duration::from_std(TICKET_TTL).unwrap_or_default()),
            deadline: Instant::now().plus(TICKET_TTL),
            verifying: false,
            old_conn: None,
            pending: None,
            login_tag: None,
            run: None,
            run_dir: None,
            run_active: false,
        };
        map.insert(ticket.token_hash.clone(), ticket.clone());
        self.save(&ticket);
        Some((token, ticket))
    }

    /// 裝置要註冊：把票標成使用中並交回（原子；同一張票只能拿一次）。失敗時呼叫 [`Self::release`] 放回去。
    /// Claim a waiting ticket for registration (atomic, once). Put it back with [`Self::release`] on failure.
    pub fn claim(&self, token: &str) -> Result<Ticket, TakeError> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        let t = map.get_mut(&hash_token(token)).ok_or(TakeError::Invalid)?;
        if !t.open() {
            return Err(TakeError::Used);
        }
        // 只在記憶體裡鎖住（還沒有通道，存了也沒用：重開機會讓它回到等待）。/ Locked in memory only (no tunnel yet;
        // a restart would put it back to waiting anyway).
        t.phase = Phase::Registered;
        t.deadline = t.deadline.max(Instant::now().plus(CLAIM_GRACE));
        Ok(t.clone())
    }

    /// 註冊失敗：票回到等待狀態，裝置可以修正後重試。/ Registration failed: the ticket waits again.
    pub fn release(&self, token_hash: &str) {
        if let Some(t) = self.inner.locked().get_mut(token_hash) {
            if t.phase == Phase::Registered && t.tunnel_id.is_none() {
                t.phase = Phase::Waiting;
                // 認領時多給的時間收回：失敗的註冊不能一直延長指令的期限。/ The claim's extra time is taken back, so
                // failed registrations can't keep extending the command.
                t.deadline = deadline_for(t.expires_at);
            }
        }
    }

    /// 登記被拒（金鑰不是綁定的那條通道、機器是別人的…）：票還能用，原因記在 `detail`，網頁看得到裝置那邊發生什麼。
    /// A refused registration (not the bound tunnel's key, another account's machine…): the ticket stays usable and
    /// the reason is kept in `detail`, so the page can show what happened on the device.
    pub fn refused(&self, token_hash: &str, reason: &str) -> Option<Ticket> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        if t.phase != Phase::Waiting {
            return None;
        }
        t.detail = Some(reason.to_string());
        let t = t.clone();
        self.save(&t);
        Some(t)
    }

    /// 註冊成功：記下隧道，期限改成 [`STATUS_TTL`]。/ Registered: remember the tunnel and extend the deadline.
    pub fn registered(&self, token_hash: &str, r: Registration) -> Option<Ticket> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        t.phase = Phase::Registered;
        // 先前被拒的原因不再算數。/ An earlier refusal no longer applies.
        t.detail = None;
        t.dev = Some(r.dev);
        t.tunnel_id = Some(r.dev.tunnel_id);
        t.tunnel_name = Some(r.tunnel_name);
        t.reverse_port = Some(r.dev.port);
        t.username = Some(r.username);
        t.ssh_port = Some(r.ssh_port);
        t.hostname = Some(r.hostname);
        t.os = Some(r.os);
        t.same_machine_as = r.same_machine_as;
        t.facts = r.facts;
        t.old_conn = r.old_conn;
        t.pending = r.pending;
        t.login_tag = r.login_tag;
        t.deadline = Instant::now().plus(STATUS_TTL);
        t.expires_at = Utc::now().plus(chrono::Duration::from_std(STATUS_TTL).unwrap_or_default());
        let t = t.clone();
        self.save(&t);
        // 同一條通道上還沒驗證完的舊票就此作廢：之後的連線是這次裝的，不能拿去驗證、套用舊票的設定。
        // Older unfinished tickets of the same tunnel end here: connections from now on are this install's, and must
        // not verify an older ticket or apply its settings.
        let older: Vec<String> = map
            .iter()
            .filter(|(k, o)| **k != t.token_hash && o.tunnel_id == t.tunnel_id && matches!(o.phase, Phase::Registered | Phase::Connected))
            .map(|(k, _)| k.clone())
            .collect();
        for k in older {
            if let Some(o) = map.get_mut(&k) {
                o.phase = Phase::Failed;
                o.detail = Some(SUPERSEDED.to_string());
                o.pending = None;
                let o = o.clone();
                self.save(&o);
            }
        }
        Some(t)
    }

    pub fn by_token(&self, token: &str) -> Option<Ticket> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        map.get(&hash_token(token)).cloned()
    }

    pub fn by_id(&self, user_id: i64, id: &str) -> Option<Ticket> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        map.values().find(|t| t.id == id && t.user_id == user_id).cloned()
    }

    /// 改階段；回傳更新後的票（階段沒變回 None，避免重複通知）。/ Move to a phase; None when unchanged.
    pub fn set_phase(&self, token_hash: &str, phase: Phase, detail: Option<String>) -> Option<Ticket> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        // 驗證過或失敗了就停在那裡：同時來的兩個查詢，慢的那個不能把結果改回去。/ Verified or failed is final: of
        // two lookups at once, the slower one can't turn the result back.
        if (t.phase == phase && t.detail == detail) || matches!(t.phase, Phase::Verified | Phase::Failed) {
            return None;
        }
        t.phase = phase;
        t.detail = detail;
        // 驗證失敗：等著套用的設定作廢（通過時由 [`Self::take_pending`] 先拿走）。/ A failed check drops the pending
        // settings (a passed one takes them first, [`Self::take_pending`]).
        if phase == Phase::Failed {
            t.pending = None;
        }
        let t = t.clone();
        self.save(&t);
        Some(t)
    }

    /// 拿走等著套用的設定（驗證通過時呼叫；只給一次）。/ Take the pending settings (on verification; once).
    pub fn take_pending(&self, token_hash: &str) -> Option<Pending> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        // 不在這裡寫：設定套用完、標成通過時才寫（中間重開機，資料庫裡還留著它，會再套一次）。/ Not written here:
        // the ticket is written when the settings are applied and it is marked verified (a restart in between still
        // finds them in the database and applies them again).
        t.pending.take()
    }

    /// 開始驗證（已在驗證中回 false）。/ Start verifying; false when one is already running.
    pub fn begin_verify(&self, token_hash: &str) -> bool {
        let mut map = self.inner.locked();
        match map.get_mut(token_hash) {
            Some(t) if !t.verifying && matches!(t.phase, Phase::Registered | Phase::Connected) => {
                t.verifying = true;
                true
            }
            _ => false,
        }
    }

    pub fn end_verify(&self, token_hash: &str) {
        if let Some(t) = self.inner.locked().get_mut(token_hash) {
            t.verifying = false;
        }
    }

    /// 用 token 的雜湊找票（Telepy 代跑時手上只有它）。/ A ticket by its token hash (all a run Telepy follows holds).
    pub fn by_hash(&self, token_hash: &str) -> Option<Ticket> {
        let mut map = self.inner.locked();
        self.sweep(&mut map);
        map.get(token_hash).cloned()
    }

    /// 記下 Telepy 代跑這張票的開始（與裝置上的暫存目錄）。/ Record that Telepy runs this ticket (and the folder on the device).
    pub fn start_run(&self, token_hash: &str, info: run::RunInfo, dir: &str) -> Option<Ticket> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        t.run = Some(info);
        t.run_dir = Some(dir.to_string());
        t.run_active = true;
        let t = t.clone();
        self.save(&t);
        Some(t)
    }

    /// 跟著代跑的工作結束了（鎖放掉了）。/ The task following the run ended (its locks are released).
    pub fn end_run(&self, token_hash: &str) {
        if let Some(t) = self.inner.locked().get_mut(token_hash) {
            t.run_active = false;
        }
    }

    /// 這條通道有沒有註冊了、還沒驗證完的票（手貼的或代跑的）。呼叫的人拿著鎖、也清過過期的。/ Whether a ticket
    /// registered this tunnel and is not verified yet (pasted or run by Telepy). The caller holds the lock and swept.
    fn unfinished_in(map: &HashMap<String, Ticket>, tunnel_id: i64) -> bool {
        // 代跑的那張已經確定失敗、也沒人在跟了：它的腳本結束了，不擋下一次（晚到的驗證照樣算，新的登記會取代它）。
        // A run that ended in failure and is no longer followed: its script is over, so it holds nothing back (a late
        // check still counts, and a new registration supersedes it).
        let over = |t: &Ticket| !t.run_active && t.run.as_ref().is_some_and(|r| r.state == run::RunState::Failed);
        map.values().any(|t| (t.tunnel_id == Some(tunnel_id) && matches!(t.phase, Phase::Registered | Phase::Connected) && !over(t)) || (t.run_active && t.rejoin == Some(tunnel_id)))
    }

    /// 這條通道有 Telepy 正在代跑、而且不是 `except` 這張的重新加入嗎。/ Is Telepy running a rejoin of this tunnel with
    /// a ticket other than `except`?
    pub fn run_active_on(&self, tunnel_id: i64, except: &str) -> bool {
        self.inner.locked().values().any(|t| t.run_active && t.rejoin == Some(tunnel_id) && t.token_hash != except)
    }

    /// 改代跑的進度；沒變就 None（不重複通知）。/ Change the run's progress; None when nothing changed (no repeated notice).
    pub fn update_run(&self, token_hash: &str, f: impl FnOnce(&mut run::RunInfo)) -> Option<Ticket> {
        let mut map = self.inner.locked();
        let t = map.get_mut(token_hash)?;
        let before = t.run.clone();
        if let Some(r) = t.run.as_mut() {
            f(r);
        }
        if t.run == before {
            return None;
        }
        let t = t.clone();
        self.save(&t);
        Some(t)
    }

    /// 撤銷還沒用的票。/ Revoke an unused ticket.
    pub fn revoke(&self, user_id: i64, id: &str) -> bool {
        let mut map = self.inner.locked();
        let gone: Vec<String> = map.iter().filter(|(_, t)| t.id == id && t.user_id == user_id && t.open()).map(|(k, _)| k.clone()).collect();
        for k in &gone {
            map.remove(k);
            self.send(k.clone(), None);
        }
        !gone.is_empty()
    }
}

/// 名稱撞到就加 `-2`、`-3`…（全站唯一）。/ `name`, then `name-2`, `name-3`… (names are globally unique).
pub fn name_candidates(base: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(base.to_string()).chain((2..=99).map(move |i| {
        let suffix = format!("-{i}");
        let keep = crate::tunnel_name::MAX_LEN.saturating_sub(suffix.len());
        format!("{}{suffix}", base.chars().take(keep).collect::<String>())
    }))
}

/// 主機名稱只留安全字元。/ Keep a hostname to safe characters.
pub fn clean_hostname(raw: &str) -> String {
    raw.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(64).collect()
}

/// 腳本送來的環境資料裡接受的欄位（其他一律丟掉）。/ The fields accepted from the script; anything else is dropped.
pub const FACT_KEYS: &[&str] = &["shell", "os", "arch", "http", "client", "server", "init", "keepalive", "key_format", "authorized_keys", "ssh_host", "transport", "carrier", "compat"];
const FACT_MAX_LEN: usize = 120;

/// 腳本偵測到的環境：只留白名單欄位、可印 ASCII、每值 ≤ 120 字；`compat` 是字串陣列（≤ 8）。空的回 None。
/// Validate what the script found: allow-listed keys, printable ASCII, ≤ 120 chars each; `compat` = up to 8 strings.
pub fn parse_facts(v: Option<&Value>) -> Option<Value> {
    let obj = v?.as_object()?;
    let clean = |s: &str| -> Option<String> {
        let s: String = s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(FACT_MAX_LEN).collect::<String>().trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    let mut out = serde_json::Map::new();
    for k in FACT_KEYS {
        let Some(val) = obj.get(*k) else { continue };
        if *k == "compat" {
            let list: Vec<Value> = val.as_array().map(|a| a.iter().filter_map(Value::as_str).filter_map(clean).take(8).map(Value::String).collect()).unwrap_or_default();
            if !list.is_empty() {
                out.insert(k.to_string(), Value::Array(list));
            }
        } else if let Some(s) = val.as_str().and_then(clean) {
            out.insert(k.to_string(), Value::String(s));
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// 事件與日誌用的一句話（例如 `ash, dbclient 2022.82 → Dropbear 2022.82, procd, keepalive tcp (compat: no_server_alive)`）。
/// One line for events and logs.
pub fn facts_summary(f: &Value) -> String {
    let s = |k: &str| f.get(k).and_then(Value::as_str);
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = s("shell") {
        parts.push(v.to_string());
    }
    match (s("client"), s("server")) {
        (Some(c), Some(sv)) => parts.push(format!("{c} → {sv}")),
        (Some(c), None) => parts.push(c.to_string()),
        (None, Some(sv)) => parts.push(format!("server {sv}")),
        (None, None) => {}
    }
    if let Some(v) = s("init") {
        parts.push(v.to_string());
    }
    if let Some(v) = s("keepalive") {
        parts.push(format!("keepalive {v}"));
    }
    if let Some(c) = f.get("compat").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        let names: Vec<&str> = c.iter().filter_map(Value::as_str).collect();
        parts.push(format!("compat: {}", names.join(", ")));
    }
    parts.join(", ")
}

/// 給裝置的回應：`soft` 時一律 200，第一行 `STATUS=<原本的狀態碼>`（uclient-fetch / BusyBox wget 看不到狀態碼，
/// 錯誤時連 body 都不存）。/ Device answers: with `soft` always 200 and a first line `STATUS=<code>`, because
/// uclient-fetch / BusyBox wget neither show the status code nor keep an error body.
pub fn soft_body(status: u16, body: &str) -> String {
    format!("STATUS={status}\n{body}")
}

/// `?soft=1`（或 `soft=yes` / `soft=true`）。
pub fn wants_soft(query: &std::collections::HashMap<String, String>) -> bool {
    matches!(query.get("soft").map(|s| s.trim()), Some("1" | "yes" | "true"))
}

/// 腳本最後一行的校驗碼：`# telepy-sha256: <hex>`，算的是它前面的全部內容。腳本從檔案執行時自己核對
/// （貼上或下載時少了幾個字元就會被抓到，而不是在 ash 裡報一個莫名的語法錯誤）。
/// Append the checksum trailer the script verifies when run from a file (a damaged paste / download is caught
/// as such, not as a baffling ash syntax error).
pub const CHECKSUM_PREFIX: &str = "# telepy-sha256: ";

pub fn with_checksum(script: &str) -> String {
    use sha2::{Digest, Sha256};
    let body = if script.ends_with('\n') { script.to_string() } else { format!("{script}\n") };
    let hex = Sha256::digest(body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("{body}{CHECKSUM_PREFIX}{hex}\n")
}

/// 給腳本讀的 `KEY=value` 行（值不能換行）。/ `KEY=value` lines for the script (values are single-line).
pub fn kv_lines(pairs: &[(&str, String)]) -> String {
    let mut out = String::new();
    for (k, v) in pairs {
        let v: String = v.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        out.push_str(k);
        out.push('=');
        out.push_str(&v);
        out.push('\n');
    }
    out
}

/// 「伺服器能不能登入裝置」失敗時給人看的說明。/ Explain a failed login check.
pub fn explain_login_error(err: &str, username: &str) -> String {
    let e = err.to_ascii_lowercase();
    if e.contains("device auth") {
        format!("The tunnel is up, but this machine's SSH server did not accept Telepy's key for {username}. Check that sshd reads ~/.ssh/authorized_keys (AuthorizedKeysFile) and allows public keys for {username}.")
    } else if e.contains("handshake") && e.contains("disconnected") {
        // 連得上、還沒登入就被關掉：不是「沒有人回」。/ It answered and closed before the login: not "nothing answered".
        format!("The tunnel is up, but this machine's SSH server closed the connection before the login. OpenSSH does that for a while after many connections in a row: wait a few minutes, then create a new command for this tunnel in Telepy. ({err})")
    } else if e.contains("connect") || e.contains("timed out") || e.contains("refused") {
        format!("The tunnel is up, but nothing answered on this machine's SSH port. Is the SSH server running? ({err})")
    } else {
        format!("The tunnel is up, but the test login as {username} failed: {err}")
    }
}

/// 路徑裡像加入 token 的段落遮成 `tpj_…`：寫進事件 / 日誌的路徑用它。有人把 token 當票的 id 打 REST 時（打錯，或
/// 故意），token 還有效，不能留在紀錄裡。純函式。/ Path segments that look like a join token become `tpj_…`, for paths
/// written to events or logs: someone who calls REST with the token as a ticket id (by mistake or not) leaves a token
/// that still works, which must not stay in a record. Pure.
pub fn redact_tokens(path: &str) -> String {
    path.split('/').map(|seg| if seg.starts_with(TOKEN_PREFIX) { "tpj_…" } else { seg }).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_from_hostnames() {
        assert_eq!(crate::tunnel_name::suggest("office-pi.local"), "office-pi.local");
        assert_eq!(crate::tunnel_name::suggest("123box"), "123box", "a digit may start a name");
        assert_eq!(crate::tunnel_name::suggest("  my host!  "), "my-host");
        assert_eq!(crate::tunnel_name::suggest("---"), "device");
        assert_eq!(crate::tunnel_name::suggest(&"a".repeat(80)).len(), 63);
        let c: Vec<String> = name_candidates("pi").take(3).collect();
        assert_eq!(c, vec!["pi", "pi-2", "pi-3"]);
        assert_eq!(name_candidates(&"b".repeat(63)).nth(1).unwrap().len(), 63);
        assert_eq!(clean_hostname("pi;rm -rf /\n"), "pirm-rf");
    }

    #[test]
    fn kv_output_is_line_safe() {
        assert_eq!(kv_lines(&[("A", "1".into()), ("B", "x\ny".into())]), "A=1\nB=xy\n");
        assert_eq!(soft_body(409, "ERROR=used\n"), "STATUS=409\nERROR=used\n");
        let q: std::collections::HashMap<String, String> = [("soft".to_string(), "1".to_string())].into_iter().collect();
        assert!(wants_soft(&q));
        assert!(!wants_soft(&std::collections::HashMap::new()));
    }

    #[test]
    fn checksum_trailer_matches_sha256sum_of_the_body() {
        // `printf 'hello\n' | sha256sum` — the script does the same with `sed '$d' "$0" | sha256sum`.
        let out = with_checksum("hello\n");
        assert_eq!(out, "hello\n# telepy-sha256: 5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03\n");
        assert_eq!(with_checksum("hello"), out, "a missing final newline is added before hashing");
    }

    #[test]
    fn facts_are_allow_listed_and_trimmed() {
        assert!(parse_facts(None).is_none());
        assert!(parse_facts(Some(&json!("x"))).is_none());
        assert!(parse_facts(Some(&json!({"bogus": "1"}))).is_none(), "unknown keys only = nothing");
        let f = parse_facts(Some(&json!({
            "shell": "ash (BusyBox 1.36.1)", "client": "dbclient 2022.82", "server": "Dropbear 2022.82", "init": "procd",
            "keepalive": "tcp", "compat": ["no_server_alive", 5, "x\ny"], "token": "tpj_secret", "os": "中文\u{7}OpenWrt 23.05"
        })))
        .unwrap();
        assert_eq!(f["client"], "dbclient 2022.82");
        assert!(f.get("token").is_none(), "unknown keys are dropped");
        assert_eq!(f["compat"], json!(["no_server_alive", "xy"]), "non-strings dropped, control chars stripped");
        assert_eq!(f["os"], "OpenWrt 23.05", "non-ASCII and control characters are stripped");
        assert_eq!(facts_summary(&f), "ash (BusyBox 1.36.1), dbclient 2022.82 → Dropbear 2022.82, procd, keepalive tcp, compat: no_server_alive, xy");
        let long = "a".repeat(500);
        assert_eq!(parse_facts(Some(&json!({"client": long}))).unwrap()["client"].as_str().unwrap().len(), FACT_MAX_LEN);
        assert_eq!(facts_summary(&json!({"server": "OpenSSH_9.6"})), "server OpenSSH_9.6");
    }

    fn nat() -> Actor {
        Actor::web(1, "nat")
    }

    #[test]
    fn tickets_are_single_use_and_scoped() {
        let s = JoinTickets::default();
        let (token, t) = s.mint(1, nat(), None, false, "ssh").unwrap();
        assert!(token.starts_with(TOKEN_PREFIX));
        assert_eq!(redact_tokens(&format!("/api/reverse/join/{token}")), "/api/reverse/join/tpj_…");
        assert_eq!(redact_tokens("/api/reverse/join/abc123"), "/api/reverse/join/abc123");
        assert_eq!(s.by_id(1, &t.id).unwrap().phase, Phase::Waiting);
        assert!(s.by_id(2, &t.id).is_none(), "another user cannot see it");
        assert_eq!(s.claim("tpj_nope").unwrap_err(), TakeError::Invalid);
        let claimed = s.claim(&token).unwrap();
        assert_eq!(s.claim(&token).unwrap_err(), TakeError::Used, "one registration per ticket");
        s.release(&claimed.token_hash);
        assert!(s.claim(&token).is_ok(), "a failed registration can be retried");
        s.registered(&claimed.token_hash, Registration { same_machine_as: None, facts: None, old_conn: None, pending: None, login_tag: None, dev: Device::new(7, 40001, "k"), tunnel_name: "pi".into(), username: "pi".into(), ssh_port: 22, hostname: "pi".into(), os: "Linux".into() });
        assert_eq!(s.by_token(&token).unwrap().tunnel_id, Some(7));
        assert!(s.begin_verify(&claimed.token_hash));
        assert!(!s.begin_verify(&claimed.token_hash), "one check at a time");
        s.end_verify(&claimed.token_hash);
        assert!(s.set_phase(&claimed.token_hash, Phase::Verified, None).is_some());
        assert!(s.set_phase(&claimed.token_hash, Phase::Verified, None).is_none(), "no duplicate updates");
        assert!(!s.revoke(1, &t.id), "a used ticket is not revoked");
        for _ in 0..MAX_OPEN_PER_USER {
            s.mint(3, nat(), None, false, "ssh").unwrap();
        }
        assert!(s.mint(3, nat(), None, false, "ssh").is_none(), "per-user cap");
        let (_, open) = s.mint(4, nat(), Some("x".into()), true, "websocket").unwrap();
        assert!(s.revoke(4, &open.id));
        assert!(s.by_id(4, &open.id).is_none());
    }

    fn reg(tunnel_id: i64) -> Registration {
        Registration { login_tag: None, same_machine_as: None, facts: None, old_conn: None, pending: Some(Pending { username: "pi".into(), way_in: "ssh".into(), facts: None }), dev: Device::new(tunnel_id, 40001, "k"), tunnel_name: "pi".into(), username: "pi".into(), ssh_port: 22, hostname: "pi".into(), os: "Linux".into() }
    }

    #[test]
    fn a_newer_registration_ends_the_older_tickets_of_its_tunnel_and_a_result_is_final() {
        let s = JoinTickets::default();
        let (a, _) = s.mint(1, nat(), None, false, "ssh").unwrap();
        let (b, _) = s.mint(1, nat(), None, false, "ssh").unwrap();
        let (c, _) = s.mint(1, nat(), None, false, "ssh").unwrap();
        let ha = s.claim(&a).unwrap().token_hash;
        s.registered(&ha, reg(7));
        let hc = s.claim(&c).unwrap().token_hash;
        s.registered(&hc, reg(8));
        let hb = s.claim(&b).unwrap().token_hash;
        s.registered(&hb, reg(7));
        let old = s.by_token(&a).unwrap();
        assert_eq!((old.phase, old.detail.as_deref(), old.pending.is_none()), (Phase::Failed, Some(SUPERSEDED), true), "the older ticket of tunnel 7 ends, its settings dropped");
        assert_eq!(s.by_token(&c).unwrap().phase, Phase::Registered, "another tunnel's ticket is untouched");
        assert!(s.take_pending(&hb).is_some() && s.take_pending(&hb).is_none(), "the settings are taken once");
        assert!(s.set_phase(&hb, Phase::Verified, None).is_some());
        assert!(s.set_phase(&hb, Phase::Connected, None).is_none(), "a slower lookup can't turn a result back");
        assert!(s.set_phase(&ha, Phase::Verified, None).is_none(), "nor can a failed one be verified later");
    }

    #[test]
    fn a_stored_ticket_comes_back_as_it_was_without_extra_time() {
        let s = JoinTickets::default();
        let (token, _) = s.mint(1, nat(), None, false, "ssh").unwrap();
        let claimed = s.claim(&token).unwrap();
        // 認領了、還沒有通道（註冊做到一半）：回到等待。/ Claimed with no tunnel yet (mid-registration): waiting again.
        // 失敗的註冊把認領時多給的時間收回。/ A failed registration takes the claim's extra time back.
        s.release(&claimed.token_hash);
        assert!(s.by_token(&token).unwrap().deadline <= Instant::now().plus(TICKET_TTL));
        let claimed = s.claim(&token).unwrap();
        let back = Stored::of(&claimed).into_ticket().unwrap();
        assert_eq!(back.phase, Phase::Waiting);
        // 期限是存的那個，不多給。/ The stored expiry, never more.
        assert!(back.deadline <= Instant::now().plus(TICKET_TTL) && back.expires_at == claimed.expires_at);
        let mut gone = Stored::of(&claimed);
        gone.expires_at = Utc::now();
        assert!(gone.into_ticket().is_none(), "an expired ticket is not loaded");
        // 重新加入等驗證時重開：從「已註冊」重新看連線，並說明。/ A rejoin waiting for its check across a restart.
        s.registered(&claimed.token_hash, Registration { old_conn: Some(3), ..reg(7) });
        s.set_phase(&claimed.token_hash, Phase::Connected, None);
        let resumed = Stored::of(&s.by_token(&token).unwrap()).into_ticket().unwrap();
        assert_eq!((resumed.phase, resumed.detail.as_deref(), resumed.old_conn, resumed.pending.is_some()), (Phase::Registered, Some(RESUMED_NOTE), None, true));
    }
}
