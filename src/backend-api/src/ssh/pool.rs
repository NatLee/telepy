//! 依「隧道（reverse port）+ OS 帳號」共用的裝置 SSH 連線。
//!
//! - 第一次用到才連（`device::connect`：行程內經 gateway 開通道 + 一次 SSH 握手）；之後每個操作只在這條連線上開
//!   一條 channel，不再重新握手。
//! - **額度只算 session channel**（終端機分頁、exec、SFTP）：OpenSSH 的 MaxSessions（預設 10）只限這種。一條連線
//!   同時最多 [`MAX_SESSIONS`] 條；滿了，或裝置拒絕再開（MaxSessions 設得更小），就為同一個 key 再開一條連線。
//!   被拒時學到的上限 [`RELEARN`] 後失效 —— 被拒可能只是一時的（裝置要處理完我們的 close、shell 結束才放掉名額）。
//! - 只開 direct-tcpip 的用途（遠端瀏覽器的 SOCKS、遠端桌面 / RustDesk、區網主機那一跳）用 [`DevicePool::acquire`]
//!   借「傳輸」lease：不占額度，只讓連線不被收掉。
//! - SFTP：每條連線一條**共用**的 sftp channel（SFTP 請求有編號，多人同時用沒問題），檔案管理與 SFTP REST 都走它，
//!   不必每個請求重開 channel、重做 INIT。它占一個 session 額度；關了或卡住（`ssh::sftp_watch`）就換一條新的，
//!   沒人用超過 [`IDLE`] 就關掉。
//! - 大量傳輸（下載、資料夾打包、大的上傳段）用 [`DevicePool::bulk_sftp`] 開**自己的** sftp channel（裝置上另一個
//!   sftp-server 行程，用完就關，占一個 session 額度）：共用那條的列目錄不會排在幾 MB 的讀取後面，而且每個請求的
//!   時限放寬到 [`BULK_REQUEST_TIMEOUT`] —— russh-sftp 從**送出**就開始算，16 個 ~255 KiB 的讀取排在一起，裝置的
//!   上傳比 ~3 Mbit/s 慢時，排在後面的會超過預設的 10 秒。開不了（裝置不讓開更多 session）就退回共用那條。
//! - 沒有 lease 且閒置超過 [`IDLE`] 的連線由 reaper 關掉；裝置斷線時連線自己失效（`is_closed`），下次取用重連。
//! - 開 channel 有期限（`ssh::open`）。session 開到逾時（裝置的傳輸還活著卻不回答）的連線**退休**：再也不借出任何一種
//!   lease，手上已經有 lease 的人照用到放手；最後一個人放手時（沒人用就立刻）斷線（最多等 `open::CLEANUP`）。逾時不自動
//!   重試（使用者看到「裝置沒回答」，自己再試，下一次會換新連線）；明白的拒絕照舊學上限、換一條重試一次。
//! - 權限由呼叫端先檢查（`permissions::allowed_usernames`）。連線只是傳輸：不同 Telepy 使用者共用同一條時，
//!   各自是獨立的 channel（裝置端本來就只看得到同一把服務金鑰）。
//!
//! Device SSH connections shared per (tunnel port, OS account). Only session channels count against the
//! per-connection limit (that is all MaxSessions limits); direct-tcpip users hold a transport lease; SFTP shares
//! one channel per connection, while bulk transfers open their own ([`DevicePool::bulk_sftp`]) with a longer
//! per-request limit, so listings never queue behind megabytes of reads and slow uplinks don't time reads out.
//! A connection whose session open timed out is retired: no new leases of any kind, holders finish, and it is
//! disconnected (bounded) when the last one lets go.

use crate::util::Locked;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use dashmap::DashMap;
use russh::client::{Handle, Msg};
use russh::{Channel, Disconnect};
use russh_sftp::client::SftpSession;

use crate::ssh::device::{self, ClientHandler, DeviceConn};
use crate::ssh::open::{self, OpenError};
use crate::ssh::sftp_watch::Watch;
use crate::state::AppState;

/// 每條連線同時最多幾條 session channel。sshd 的 MaxSessions 預設 10；留 2 個，因為裝置要處理完我們的 close
/// （shell 還得先結束）才放掉名額，剛還回來的名額馬上再用可能被拒。
/// Session channels per connection: 2 below sshd's default MaxSessions of 10, because the device frees a slot
/// only after it has handled our close (and the shell has exited), so a slot reused at once may still be taken.
pub const MAX_SESSIONS: usize = 8;
/// 裝置拒絕開 channel 時學到的上限，過多久不再當真（再撞一次就再學一次）。
/// How long a limit learned from a refusal holds (a later refusal teaches it again).
pub const RELEARN: Duration = Duration::from_secs(120);
/// 沒人用的連線（和共用 SFTP channel）留多久。/ How long an unused connection (or shared SFTP channel) stays open.
pub const IDLE: Duration = Duration::from_secs(300);
pub const REAP_INTERVAL: Duration = Duration::from_secs(30);

/// 一條連線現在能開幾條 session channel：學到的上限還沒過期就用它，否則 [`MAX_SESSIONS`]。
/// The session limit in effect: a learned one while it is fresh, else [`MAX_SESSIONS`].
pub fn session_limit(learned: Option<(usize, Instant)>, now: Instant) -> usize {
    match learned {
        Some((n, at)) if now.saturating_duration_since(at) < RELEARN => n.min(MAX_SESSIONS),
        _ => MAX_SESSIONS,
    }
}

/// 開 session channel 失敗之後怎麼辦（純函式，見 [`after_failed_open`]）。/ What a failed session open leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterFailedOpen {
    /// 裝置沒回答：連線退休，直接回錯誤（不自動再試）。/ Unanswered: retire the connection, fail at once.
    Retire,
    /// 明白的拒絕（或連線斷了）：記下這條撐得住幾條，換一條再試。/ A refusal: learn this limit, retry elsewhere.
    Learn { limit: usize },
    /// 已經重試過一次：放棄。/ Already retried once: give up.
    Fail,
}

/// 開 session channel 失敗之後：沒回答 → 退休；拒絕且還沒重試 → 學上限（其他 session 還開著 = MaxSessions 到頂，
/// 上限就是目前用量；一條都開不了或連線斷了 → 0，暫時不再借出 session）；重試過 → 放棄。
/// After a failed session open: unanswered → retire; a first refusal → learn the limit (the other sessions in use,
/// or 0 when the connection is gone); a refusal after the retry → fail.
pub fn after_failed_open(unanswered: bool, retried: bool, sessions_incl_this: usize, closed: bool) -> AfterFailedOpen {
    if unanswered {
        return AfterFailedOpen::Retire;
    }
    if retried {
        return AfterFailedOpen::Fail;
    }
    AfterFailedOpen::Learn { limit: if closed { 0 } else { sessions_incl_this.saturating_sub(1) } }
}

/// 一條連線上共用的 sftp channel。/ The SFTP channel shared on one connection.
struct SharedSftp {
    sftp: SftpSession,
    watch: Arc<Watch>,
    last_used: Mutex<Instant>,
}

struct PooledConn {
    conn: DeviceConn,
    reverse_port: i64,
    username: String,
    /// 開著的 session channel 數（含共用 SFTP 那條）。/ Open session channels, the shared SFTP one included.
    sessions: AtomicUsize,
    /// 借出中的 lease（任何一種）：有人在用就不收這條連線。/ Leases of any kind: the connection stays while > 0.
    holders: AtomicUsize,
    /// 裝置拒絕開 channel 時學到的上限與時間。/ The limit learned from a refusal, and when.
    learned: Mutex<Option<(usize, Instant)>>,
    /// 共用的 sftp channel；有的時候算一個 session。/ The shared SFTP channel; counts as one session while set.
    sftp: Mutex<Option<Arc<SharedSftp>>>,
    last_used: Mutex<Instant>,
    /// 開 session 逾時過：永遠不再借出（見模組說明）。/ A session open timed out here: never leased again.
    retired: AtomicBool,
    /// 開 channel 的期限（`Config::device_session_open` / `device_direct_open`）。/ The open deadlines in force.
    session_open: Duration,
    direct_open: Duration,
    /// 握手前的 epoch 與 port 換手紀錄（`crate::ports`）：之後 port 換了主人，這條連線就不再借出，即使退休還沒輪到它（#734）。
    /// The epoch before the handshake and the record of changes of hands (`crate::ports`): once the port changes hands
    /// after it, the connection is not lent again, even before retiring reaches it (#734).
    since: u64,
    ports: Arc<crate::ports::Ports>,
}

impl PooledConn {
    fn closed(&self) -> bool {
        self.conn.device.is_closed()
    }

    fn retired(&self) -> bool {
        self.retired.load(Ordering::SeqCst)
    }

    /// 還能借出新的 lease：沒斷、沒退休、port 沒在握手之後換過主人。/ Can lend a new lease: not closed, not retired,
    /// and its port has not changed hands since the handshake began.
    fn lendable(&self) -> bool {
        !self.closed() && !self.retired() && !self.ports.changed_since(self.reverse_port, self.since)
    }

    fn has_session_room(&self, now: Instant) -> bool {
        self.lendable() && self.sessions.load(Ordering::SeqCst) < session_limit(*self.learned.locked(), now)
    }

    /// 退休（見模組說明）；已經沒人拿著就馬上斷線。/ Retire; disconnect at once when nobody holds it.
    fn retire(self: &Arc<Self>) {
        if !self.retired.swap(true, Ordering::SeqCst) {
            tracing::info!(reverse_port = self.reverse_port, username = %self.username, "device pool: the device did not answer a session open; retiring the connection");
        }
        if self.holders.load(Ordering::SeqCst) == 0 {
            self.clone().disconnect("retired");
        }
    }

    /// 背景斷線，最多等 `open::CLEANUP`（佇列卡住時 `disconnect` 只是排不進去）。/ Disconnect in the background, bounded.
    fn disconnect(self: Arc<Self>, why: &'static str) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        rt.spawn(async move {
            if open::cleanup(self.conn.device.disconnect(Disconnect::ByApplication, why, "en")).await.is_none() {
                tracing::info!(reverse_port = self.reverse_port, username = %self.username, why, "device pool: disconnect did not go out in time");
            }
        });
    }

    /// 拿掉共用 SFTP（關了、卡住、或閒置）並還它的 session 額度。還有人拿著的話，channel 等他們放手才真的關。
    /// Drop the shared SFTP channel and give back its session; holders keep it open until they let go.
    fn forget_sftp(&self, slot: &mut Option<Arc<SharedSftp>>) {
        if slot.take().is_some() {
            self.sessions.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// 沒人拿著、閒置超過 `idle`（或已經壞掉）的共用 SFTP 關掉。/ Close the shared SFTP when unused or broken.
    fn reap_sftp(&self, idle: Duration) {
        let mut slot = self.sftp.locked();
        let drop_it = slot.as_ref().is_some_and(|s| Arc::strong_count(s) == 1 && (!s.watch.healthy() || s.last_used.locked().elapsed() >= idle));
        if drop_it {
            self.forget_sftp(&mut slot);
        }
    }
}

/// 借用中的連線；drop 時歸還。session lease 占一個 session 額度，傳輸 lease 不占。
/// A borrowed connection, returned on drop. A session lease takes a session slot, a transport lease does not.
pub struct Lease {
    conn: Arc<PooledConn>,
    session: bool,
}

impl Lease {
    /// 在這條連線上開 direct-tcpip，期限 `Config::device_direct_open`（探測自己有更短的期限就直接用 `open::direct_tcpip`）。
    /// Open a direct-tcpip channel within `Config::device_direct_open` (probes with a shorter limit call `open::direct_tcpip`).
    pub async fn direct_tcpip(&self, host: impl Into<String>, port: u32, originator: impl Into<String>, originator_port: u32) -> Result<Channel<Msg>, OpenError> {
        open::direct_tcpip(self.device(), host, port, originator, originator_port, self.conn.direct_open).await
    }

    /// 借出之後再看一次：檢查與 `holders` 加一之間連線剛好退休了（或它的 port 換了主人），就把這個 lease 還回去（Drop 會在
    /// 它是最後一個時斷線），當作這條借不到。/ Look again once taken: a connection that retired (or whose port changed
    /// hands) between the check and the `holders` increment is given back (Drop disconnects it if this was the last
    /// holder) and counts as unavailable.
    fn if_still_lendable(self) -> Option<Self> {
        if !self.conn.lendable() {
            None
        } else {
            Some(self)
        }
    }

    fn transport(conn: Arc<PooledConn>) -> Self {
        conn.holders.fetch_add(1, Ordering::SeqCst);
        Self { conn, session: false }
    }

    fn session(conn: Arc<PooledConn>) -> Self {
        conn.holders.fetch_add(1, Ordering::SeqCst);
        conn.sessions.fetch_add(1, Ordering::SeqCst);
        Self { conn, session: true }
    }

    /// 把這個 session 的額度交給連線本身（共用 SFTP 用），自己變成傳輸 lease。
    /// Hand this session slot to the connection (the shared SFTP channel); the lease becomes a transport lease.
    fn into_transport(mut self) -> Self {
        self.session = false;
        self
    }

    pub fn device(&self) -> &Handle<ClientHandler> {
        &self.conn.conn.device
    }

    /// 這條連線屬於哪條隧道（reverse port）。/ The tunnel (reverse port) of this connection.
    pub fn reverse_port(&self) -> i64 {
        self.conn.reverse_port
    }

    /// 登入裝置的 OS 帳號。/ The OS account this connection is logged in as.
    pub fn username(&self) -> &str {
        &self.conn.username
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        *self.conn.last_used.locked() = Instant::now();
        if self.session {
            self.conn.sessions.fetch_sub(1, Ordering::SeqCst);
        }
        // 退休的連線：最後一個人放手就斷線。/ A retired connection goes when its last holder lets go.
        if self.conn.holders.fetch_sub(1, Ordering::SeqCst) == 1 && self.conn.retired() {
            self.conn.clone().disconnect("retired");
        }
    }
}

/// 開 session 的期間握著：沒有正常解除就被 drop（逾時，或外面的期限把整個 future 丟掉）= 連線退休。
/// Armed while a session open is pending: dropped without being disarmed (a timeout, or an outer deadline dropping
/// the whole future) retires the connection.
struct RetireUnlessDisarmed(Option<Arc<PooledConn>>);

impl RetireUnlessDisarmed {
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for RetireUnlessDisarmed {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            conn.retire();
        }
    }
}

/// 借來的共用 SFTP。drop 只是放手，channel 留給下一個人。/ A handle on the shared SFTP channel; drop lets go.
pub struct PooledSftp {
    shared: Arc<SharedSftp>,
    lease: Lease,
}

impl PooledSftp {
    /// channel 還能用（沒關、沒卡住）。不能用時 [`PooledSftp::renew`] 換一條。
    /// The channel still works (not closed, not stuck); otherwise [`PooledSftp::renew`].
    pub fn healthy(&self) -> bool {
        self.shared.watch.healthy()
    }

    /// 換成連線池現在那條（壞掉的會被換掉）。/ Switch to the pool's current channel (a broken one is replaced).
    pub async fn renew(&mut self, state: &AppState) -> anyhow::Result<()> {
        *self = state.pool.sftp(state, self.lease.reverse_port(), self.lease.username()).await?;
        Ok(())
    }
}

impl Deref for PooledSftp {
    type Target = SftpSession;
    fn deref(&self) -> &SftpSession {
        &self.shared.sftp
    }
}

impl Drop for PooledSftp {
    fn drop(&mut self) {
        *self.shared.last_used.locked() = Instant::now();
    }
}

/// 大量傳輸專屬 sftp channel 的每個請求時限（秒）。/ Per-request limit on a bulk transfer's own channel (seconds).
pub const BULK_REQUEST_TIMEOUT: u64 = 120;

/// 大量傳輸用的 SFTP：自己的 channel（[`DevicePool::bulk_sftp`]），開不了就是共用那條。drop 時自己的 channel 會關
/// （session 結束、`ChannelStream` 送 close），額度跟著 lease 還回去。
/// SFTP for a bulk transfer: its own channel, or the shared one when the device allows no more sessions. Dropping it
/// closes its own channel and returns the slot.
pub enum TransferSftp {
    Own { sftp: SftpSession, _lease: Lease },
    Shared(PooledSftp),
}

impl TransferSftp {
    /// 用的是自己的 channel 嗎。/ Whether it has its own channel.
    pub fn own(&self) -> bool {
        matches!(self, Self::Own { .. })
    }
}

impl Deref for TransferSftp {
    type Target = SftpSession;
    fn deref(&self) -> &SftpSession {
        match self {
            Self::Own { sftp, .. } => sftp,
            Self::Shared(s) => s,
        }
    }
}

#[derive(Default)]
struct Slot {
    /// 現有連線。同步鎖、短臨界區，從不跨 await。/ Live connections; a short critical section, never held across an await.
    conns: Mutex<Vec<Arc<PooledConn>>>,
    /// 同一個 key 一次只握手一條：要新連線的人在這裡排隊，能重用現成連線的人不必等。
    /// One handshake at a time per key; callers that can reuse a connection never wait for it.
    connecting: tokio::sync::Mutex<()>,
    /// 最近一次握手失敗的時間與原因。排在那次握手後面的人直接拿這個結果，不必各自再等一次（裝置剛斷、通道還沒被發現
    /// 斷掉時，每次握手都要等到 30 秒期限）；握手成功就清掉。
    /// When the last handshake failed, and why. Callers queued behind that handshake take this result instead of each
    /// waiting out another one (a device that just dropped, before its tunnel is noticed, makes every handshake run
    /// to the 30 s limit); cleared by a handshake that works.
    last_failure: Mutex<Option<Failure>>,
    /// 同一個 key 一次只開一條共用 SFTP。/ One shared SFTP channel being opened at a time per key.
    opening_sftp: tokio::sync::Mutex<()>,
}

impl Slot {
    /// 排隊時（`queued_at` 之後）前一個人的握手失敗了：回那個錯誤。/ A handshake that failed while we queued: its error.
    /// 只給排在那次握手後面的人：之後才來的人（使用者按重試、自動重試、背景工作）一律自己再握一次，裝置可能剛回來。
    /// Only for callers queued behind that handshake: anyone who comes later (a retry, an automatic one, background
    /// work) handshakes again, since the device may just have come back.
    fn failed_since(&self, queued_at: Instant) -> Option<anyhow::Error> {
        let failure = self.last_failure.locked();
        let f = failure.as_ref().filter(|f| f.at >= queued_at)?;
        Some(anyhow::Error::new(ConnectFailed { why: f.why.clone(), slow: f.slow }))
    }

    /// 有沒有現成、還有 session 空位的連線。/ Whether a live connection has a free session slot.
    fn has_session_room(&self) -> bool {
        let now = Instant::now();
        self.live().iter().any(|c| c.has_session_room(now))
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Vec<Arc<PooledConn>>> {
        let mut conns = self.conns.locked();
        conns.retain(|c| !c.closed());
        conns
    }

    /// 一條現成連線（傳輸 lease 不占額度）。剛學到「一條 channel 都開不了」的連線多半已經半死，跳過它、寧可新連。
    /// A live connection (a transport lease takes no slot), skipping one that just could not open any channel.
    fn lease_transport(&self) -> Option<Lease> {
        let now = Instant::now();
        self.live().iter().filter(|c| c.lendable() && session_limit(*c.learned.locked(), now) > 0).find_map(|c| Lease::transport(c.clone()).if_still_lendable())
    }

    /// 還有 session 額度的現成連線。檢查與占用都在鎖裡，不會超借。
    /// A live connection with a free session slot; checked and taken under the lock.
    fn lease_session(&self) -> Option<Lease> {
        let now = Instant::now();
        self.live().iter().filter(|c| c.has_session_room(now)).find_map(|c| Lease::session(c.clone()).if_still_lendable())
    }

    /// 現成、還能用的共用 SFTP；順手拿掉壞掉的。/ A working shared SFTP channel; broken ones are dropped on the way.
    fn shared_sftp(&self) -> Option<PooledSftp> {
        for c in self.live().iter().filter(|c| c.lendable()) {
            let mut slot = c.sftp.locked();
            match slot.as_ref() {
                Some(s) if s.watch.healthy() => {
                    if let Some(lease) = Lease::transport(c.clone()).if_still_lendable() {
                        return Some(PooledSftp { shared: s.clone(), lease });
                    }
                }
                Some(_) => {
                    tracing::info!(reverse_port = c.reverse_port, username = %c.username, "device pool: shared SFTP channel closed or stuck; opening a new one");
                    c.forget_sftp(&mut slot);
                }
                None => {}
            }
        }
        None
    }
}

/// 開共用 SFTP 整個的上限：握手（30 s）+ 開 channel + 子系統、INIT、`limits@openssh.com` 各一個請求（各 10 s），
/// 再留排隊的餘地。/ The whole shared-SFTP opening: handshake + open + three SFTP requests, plus room for the queue.
pub fn sftp_open_budget(session_open: Duration) -> Duration {
    device::CONNECT_TIMEOUT.saturating_add(session_open).saturating_add(Duration::from_secs(45))
}

/// SFTP 開頭（INIT 等）逾時。/ SFTP startup timed out.
fn sftp_timed_out(e: &anyhow::Error) -> bool {
    e.chain().any(|c| matches!(c.downcast_ref::<russh_sftp::client::error::Error>(), Some(russh_sftp::client::error::Error::Timeout)))
}

/// 連不上裝置（握手或登入失敗、逾時，或排在剛失敗的那次握手後面）。帶著原本的完整訊息；呼叫端據此不再走會再握手一次
/// 的退路（bulk SFTP 退回共用、檔案管理退回 exec），區網終端機也不把它當成「連不到區網主機」。
/// Could not connect to the device (handshake or login failed or timed out, or queued behind one that just failed).
/// Carries the full original message; callers skip fallbacks that would handshake again, and the LAN terminal does
/// not count it as "the LAN host is unreachable".
/// `slow`：握了至少 [`ABANDONED_IS_FAILED`] 才失敗（多半是裝置剛斷、逾時），不是馬上被拒（認證、host key）。
/// `slow`: it took at least [`ABANDONED_IS_FAILED`] to fail (most likely a device that just dropped, a timeout), not
/// an immediate refusal (authentication, host key).
#[derive(Debug)]
pub struct ConnectFailed {
    pub why: String,
    pub slow: bool,
}

impl std::fmt::Display for ConnectFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

/// 一次握手失敗的紀錄。/ A failed handshake, as recorded on its slot.
struct Failure {
    at: Instant,
    why: String,
    slow: bool,
}


impl std::error::Error for ConnectFailed {}

/// 錯誤鏈裡有沒有 [`ConnectFailed`]。/ Whether an error chain holds a [`ConnectFailed`].
pub fn connect_failed(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<ConnectFailed>())
}

/// 錯誤鏈裡有沒有**很慢**的 [`ConnectFailed`]（裝置多半斷了；馬上被拒的認證 / host key 不算）。
/// Whether an error chain holds a slow [`ConnectFailed`] (the device most likely dropped; a quick refusal doesn't count).
pub fn slow_connect_failure(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<ConnectFailed>().is_some_and(|f| f.slow))
}

/// 帶頭的握手被取消（外面的期限到了）時，已經握了這麼久就也算失敗，排在後面的人不必再等一次；更短的是呼叫端自己的
/// 短期限（探測），裝置可能只是慢。/ A handshake leader cancelled after this long counts as a failure for those queued
/// behind it; a shorter one is the caller's own short deadline (a probe), and the device may just be slow.
const ABANDONED_IS_FAILED: Duration = Duration::from_secs(10);

/// 握手期間握著：沒有正常結束就被 drop（被取消）時，照 [`ABANDONED_IS_FAILED`] 記成失敗。
/// Held during a handshake: dropped before it finished (cancelled), it records a failure per [`ABANDONED_IS_FAILED`].
struct RecordIfAbandoned<'a> {
    slot: &'a Slot,
    started: Instant,
    finished: bool,
}

impl Drop for RecordIfAbandoned<'_> {
    fn drop(&mut self) {
        let took = self.started.elapsed();
        if !self.finished && took >= ABANDONED_IS_FAILED {
            *self.slot.last_failure.locked() = Some(Failure { at: Instant::now(), why: format!("the previous attempt to connect to the device was given up after {} s", took.as_secs()), slow: true });
        }
    }
}

/// 登入 shell 的答案留多久（`crate::shell_history`）。/ How long a login shell answer is kept.
const LOGIN_SHELL_TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct DevicePool {
    slots: DashMap<(i64, String), Arc<Slot>>,
    handshakes: AtomicU64,
    /// 試過幾次握手（含失敗的）。/ Handshakes attempted, failed ones included.
    connect_attempts: AtomicU64,
    /// (port, 帳號) 的登入 shell：開終端機前不必每次都 exec 問一次。/ Each account's login shell, cached.
    login_shells: DashMap<(i64, String), (crate::shell_history::LoginShell, Instant)>,
}

impl DevicePool {
    /// 這個 Arc 一直握到操作結束：reaper 看到 strong_count > 1 就不會把 slot 從 map 移掉（見 `reap`）。
    /// Held for the whole operation, so the reaper leaves the slot in the map meanwhile (see `reap`).
    fn slot(&self, reverse_port: i64, username: &str) -> Arc<Slot> {
        self.slots.entry((reverse_port, username.to_string())).or_default().clone()
    }

    /// 握手一條新連線，先借出（`lease` 決定哪一種）再放進 slot，別人不會搶在前面把它借滿。
    /// Handshake a new connection and lease it before adding it to the slot, so nobody fills it first.
    async fn connect(&self, state: &AppState, slot: &Slot, reverse_port: i64, username: &str, lease: fn(Arc<PooledConn>) -> Lease) -> anyhow::Result<Lease> {
        self.connect_attempts.fetch_add(1, Ordering::SeqCst);
        let mut attempt = RecordIfAbandoned { slot, started: Instant::now(), finished: false };
        // 握手前記下 epoch：握手時才查這個 port 是誰的；入池前 port 換了主人，這條連線屬於舊主人（#734）。/ The epoch
        // before the handshake, which looks up who owns the port: if it changes hands before the connection is pooled,
        // the connection belongs to the old owner (#734).
        let since = state.gateway.ports.epoch();
        let outcome = device::connect(state, username, reverse_port).await;
        attempt.finished = true;
        let conn = match outcome {
            Ok(conn) => {
                *slot.last_failure.locked() = None;
                conn
            }
            Err(e) => {
                let (why, slow) = (format!("{e:#}"), attempt.started.elapsed() >= ABANDONED_IS_FAILED);
                *slot.last_failure.locked() = Some(Failure { at: Instant::now(), why: why.clone(), slow });
                return Err(anyhow::Error::new(ConnectFailed { why, slow }));
            }
        };
        self.handshakes.fetch_add(1, Ordering::SeqCst);
        let pooled = Arc::new(PooledConn {
            conn,
            reverse_port,
            username: username.to_string(),
            sessions: AtomicUsize::new(0),
            holders: AtomicUsize::new(0),
            learned: Mutex::new(None),
            sftp: Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            retired: AtomicBool::new(false),
            session_open: state.config.device_session_open,
            direct_open: state.config.device_direct_open,
            since,
            ports: state.gateway.ports.clone(),
        });
        let (leased, connections) = {
            let mut conns = slot.conns.locked();
            // 在 slot 的鎖裡確認：換主人時的退休（`retire_port`）也要拿這把鎖，所以不是在這之前被擋下，就是放進去之後被它
            // 退休。/ Checked under the slot's lock, which retiring on a change of hands (`retire_port`) takes too: either
            // stopped here, or pooled first and then retired by it.
            if state.gateway.ports.changed_since(reverse_port, since) {
                drop(conns);
                pooled.clone().disconnect("port changed hands");
                return Err(anyhow::Error::new(ConnectFailed { why: "the device's port changed hands during the handshake; try again".into(), slow: false }));
            }
            // 先借出再放進去（同一把鎖裡）：別人看到它時，這個 lease 已經算在裡面。/ Leased before it is added, under the
            // same lock: whoever sees it next already counts this lease.
            let leased = lease(pooled.clone());
            conns.push(pooled);
            (leased, conns.len())
        };
        tracing::debug!(reverse_port, %username, connections, "device pool: new connection");
        Ok(leased)
    }

    /// 借一條到 (port, username) 的連線來開 direct-tcpip（不占 session 額度）：有現成的就用，否則新連一條。
    /// 要開 session channel（shell / exec / subsystem）請用 [`DevicePool::session_channel`]。
    /// Borrow a connection for direct-tcpip channels (no session slot). For session channels use `session_channel`.
    pub async fn acquire(&self, state: &AppState, reverse_port: i64, username: &str) -> anyhow::Result<Lease> {
        let slot = self.slot(reverse_port, username);
        if let Some(lease) = slot.lease_transport() {
            return Ok(lease);
        }
        let queued_at = Instant::now();
        let _connecting = slot.connecting.lock().await;
        if let Some(lease) = slot.lease_transport() {
            return Ok(lease);
        }
        if let Some(e) = slot.failed_since(queued_at) {
            return Err(e);
        }
        self.connect(state, &slot, reverse_port, username, Lease::transport).await
    }

    /// 借一個 session 額度：有空位的現成連線優先，否則新連一條。/ A session slot: an existing connection first.
    async fn acquire_session(&self, state: &AppState, slot: &Slot, reverse_port: i64, username: &str) -> anyhow::Result<Lease> {
        if let Some(lease) = slot.lease_session() {
            return Ok(lease);
        }
        // 沒空位：排隊握手。輪到時再看一次，前一個人剛連好的那條可能就有位子；前一個人剛失敗的話就拿他的結果。
        // No room: queue for a handshake, and re-check first since the previous one may have just added a connection;
        // if it just failed, take its result.
        let queued_at = Instant::now();
        let _connecting = slot.connecting.lock().await;
        if let Some(lease) = slot.lease_session() {
            return Ok(lease);
        }
        if let Some(e) = slot.failed_since(queued_at) {
            return Err(e);
        }
        self.connect(state, slot, reverse_port, username, Lease::session).await
    }

    /// 借一條連線並在上面開一條 session channel（shell / exec / subsystem 用）。
    /// 裝置拒絕再開 channel（MaxSessions）時，記下那條撐得住的數量（[`RELEARN`] 內有效）並換一條連線重試一次。
    /// 裝置沒回答（`Config::device_session_open`）：那條連線退休，直接回 `open::Unanswered`（`open::unanswered` 認得）。
    /// Open a session channel; on a refusal, learn that connection's limit for a while and retry once elsewhere.
    /// Unanswered: the connection retires and the `open::Unanswered` error comes back at once.
    pub async fn session_channel(&self, state: &AppState, reverse_port: i64, username: &str) -> anyhow::Result<(Lease, Channel<Msg>)> {
        let slot = self.slot(reverse_port, username);
        self.session_channel_in(state, &slot, reverse_port, username).await
    }

    async fn session_channel_in(&self, state: &AppState, slot: &Slot, reverse_port: i64, username: &str) -> anyhow::Result<(Lease, Channel<Msg>)> {
        let mut retried = false;
        loop {
            let lease = self.acquire_session(state, slot, reverse_port, username).await?;
            // 宣告在 lease 之後：被丟掉時先退休、再還 lease（最後一個人放手就斷線）。
            // Declared after the lease, so a drop retires first and then returns the lease (the last one disconnects).
            let pending = RetireUnlessDisarmed(Some(lease.conn.clone()));
            let failed = match open::session(lease.device(), lease.conn.session_open).await {
                Ok(channel) => {
                    pending.disarm();
                    return Ok((lease, channel));
                }
                Err(e) => e,
            };
            let what = after_failed_open(matches!(failed, OpenError::Unanswered(_)), retried, lease.conn.sessions.load(Ordering::SeqCst), lease.conn.closed());
            match what {
                AfterFailedOpen::Retire => {
                    drop(pending);
                    return Err(failed).context("open a channel to the device");
                }
                AfterFailedOpen::Fail => {
                    pending.disarm();
                    return Err(failed).context("open a channel to the device");
                }
                AfterFailedOpen::Learn { limit } => {
                    pending.disarm();
                    retried = true;
                    *lease.conn.learned.locked() = Some((limit, Instant::now()));
                    tracing::info!(reverse_port, %username, limit, error = %failed, "device pool: channel refused; retrying on another connection");
                }
            }
        }
    }

    /// 大量傳輸用的 SFTP（見模組說明）：自己開一條，開不了就借共用那條。`shared` 已經借到的話直接拿來當退路。
    /// SFTP for a bulk transfer (see the module notes): its own channel, else the shared one.
    /// 自己那條開不了的原因是裝置沒回答（或 SFTP 開頭逾時）時，只拿**現成**的共用 channel，不再冷開一條（不然同一個
    /// 期限要等兩次）；明白的拒絕（MaxSessions）照舊退回共用那條，必要時開一條。
    /// When the own channel failed because the device did not answer (or SFTP startup timed out), only an existing shared
    /// channel is used — no second cold open that would wait out the same deadline again; a refusal falls back as before.
    pub async fn bulk_sftp(&self, state: &AppState, reverse_port: i64, username: &str) -> anyhow::Result<TransferSftp> {
        let own = async {
            let (lease, channel) = self.session_channel(state, reverse_port, username).await?;
            let sftp = device::start_sftp_slow_requests(channel, BULK_REQUEST_TIMEOUT).await?;
            anyhow::Ok(TransferSftp::Own { sftp, _lease: lease })
        };
        match own.await {
            Ok(t) => Ok(t),
            // 沒回答、SFTP 開頭逾時、連不上（再開一條也是一樣）：只拿現成的共用那條。
            // No answer, SFTP startup timed out, or can't connect (a fresh open would fare the same): only an open shared one.
            Err(e) if open::unanswered(&e) || sftp_timed_out(&e) || connect_failed(&e) => match self.slot(reverse_port, username).shared_sftp() {
                Some(shared) => {
                    tracing::info!(reverse_port, %username, error = format!("{e:#}"), "device pool: no own SFTP channel for a transfer (no answer); using the open shared one");
                    Ok(TransferSftp::Shared(shared))
                }
                None => Err(e),
            },
            Err(e) => {
                tracing::info!(reverse_port, %username, error = format!("{e:#}"), "device pool: no own SFTP channel for a transfer; using the shared one");
                Ok(TransferSftp::Shared(self.sftp(state, reverse_port, username).await?))
            }
        }
    }

    /// 借共用的 SFTP channel（沒有或壞掉就開一條新的，占一個 session 額度）。
    /// Borrow the shared SFTP channel, opening one (one session slot) when there is none or it broke.
    ///
    /// 開新的一條（含排隊等 `opening_sftp`、握手、開 channel、SFTP 開頭）整個有上限 [`sftp_open_budget`]：每一段各自都
    /// 有期限，這裡再把排隊算進去，`opening_sftp` 不會被一個沒有期限的等待握住。
    /// Opening a new one (queueing for `opening_sftp`, handshake, open, SFTP startup) is bounded as a whole by
    /// [`sftp_open_budget`]: each stage has its own deadline, and this counts the queue too.
    pub async fn sftp(&self, state: &AppState, reverse_port: i64, username: &str) -> anyhow::Result<PooledSftp> {
        let slot = self.slot(reverse_port, username);
        if let Some(sftp) = slot.shared_sftp() {
            return Ok(sftp);
        }
        let budget = sftp_open_budget(state.config.device_session_open);
        tokio::time::timeout(budget, self.open_shared_sftp(state, &slot, reverse_port, username))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("opening SFTP on the device took longer than {} s", budget.as_secs())))
    }

    async fn open_shared_sftp(&self, state: &AppState, slot: &Slot, reverse_port: i64, username: &str) -> anyhow::Result<PooledSftp> {
        let queued_at = Instant::now();
        let _opening = slot.opening_sftp.lock().await;
        if let Some(sftp) = slot.shared_sftp() {
            return Ok(sftp);
        }
        // 排隊時前一個人的握手失敗了、現成連線也沒空位：同一個結果，不再握一次。
        // The handshake failed while we queued and no live connection has room: same result, no second one.
        if !slot.has_session_room() {
            if let Some(e) = slot.failed_since(queued_at) {
                return Err(e);
            }
        }
        let (lease, channel) = self.session_channel_in(state, slot, reverse_port, username).await?;
        // 失敗時 lease 跟著 drop，額度還回去。/ On failure the lease drops and the slot goes back.
        let (sftp, watch) = device::start_sftp_watched(channel).await?;
        let shared = Arc::new(SharedSftp { sftp, watch, last_used: Mutex::new(Instant::now()) });
        {
            let mut current = lease.conn.sftp.locked();
            lease.conn.forget_sftp(&mut current);
            *current = Some(shared.clone());
        }
        // 這個 session 額度從此歸連線（拿掉共用 SFTP 時才還）。/ The connection owns the slot from now on.
        Ok(PooledSftp { shared, lease: lease.into_transport() })
    }

    /// 關掉沒有 lease 且閒置超過 `idle` 的連線（含已失效的）與沒人用的共用 SFTP；回傳關掉幾條連線。
    /// Close idle connections (and unused shared SFTP channels); returns how many connections were closed.
    pub fn reap(&self, idle: Duration) -> usize {
        let mut closed: usize = 0;
        for slot in self.slots.iter() {
            let mut conns = slot.conns.locked();
            conns.retain(|c| {
                let idle_for = c.last_used.locked().elapsed();
                // 退休的連線沒人拿著就收（平常 Lease 放手時已經斷了；這裡是斷不掉時的第二次機會）。
                // A retired connection nobody holds goes too (normally already disconnected by its last Lease).
                let unused = c.holders.load(Ordering::SeqCst) == 0 && (idle_for >= idle || c.retired());
                let keep = !c.closed() && !unused;
                if keep {
                    c.reap_sftp(idle);
                } else {
                    closed = closed.saturating_add(1);
                    c.clone().disconnect("idle");
                }
                keep
            });
        }
        // 空的 slot 移掉。有人剛從 map 拿到這個 Arc、正要用（strong_count > 1）就留著，否則他接著建的連線會掛在
        // 一個已經不在 map 裡的 slot 上：沒人重用得到、也沒人回收。/ Drop empty slots, except one somebody just
        // fetched and is about to use: a connection added to an orphaned slot would be neither reused nor reaped.
        self.slots.retain(|_, s| Arc::strong_count(s) > 1 || !s.conns.locked().is_empty());
        closed
    }

    /// 這個 port 的每條連線都退休（不再借出，沒人拿著就斷）：後面的機器可能換了，下次要重新握手、重新核對 host key。
    /// Retire every connection to this port (lent no more, closed once nobody holds it): the machine behind it may have
    /// changed, so the next use shakes hands and checks the host key afresh.
    pub fn retire_port(&self, reverse_port: i64) {
        for slot in self.slots.iter().filter(|s| s.key().0 == reverse_port) {
            for c in slot.conns.locked().iter() {
                c.retire();
            }
        }
    }

    /// 這個 port 換了主人（通道刪了、通道換了 port 或裝置金鑰、新通道拿到它）：池裡的連線屬於握手當時擁有這個 port 的通道，
    /// 主人一換就全部退休（#734）。不然一條已經認證過的連線，會被下一條通道拿去對另一台機器做事（讀寫金鑰檔、開終端機）。
    /// This port changed hands (its tunnel deleted, the tunnel's port or device key changed, a new tunnel took it): pooled
    /// connections belong to the tunnel that owned the port when they shook hands, so all of them retire once the owner
    /// changes (#734). Otherwise an authenticated connection would serve the next tunnel against another machine
    /// (reading and writing key files, opening terminals).
    pub fn port_changed_hands(&self, reverse_port: i64) {
        self.retire_port(reverse_port);
        // 記著的登入 shell 也是舊機器的。/ The login shells remembered are the old machine's too.
        self.login_shells.retain(|(port, _), _| *port != reverse_port);
    }

    pub async fn run_reaper(self: Arc<Self>) {
        loop {
            tokio::time::sleep(REAP_INTERVAL).await;
            let n = self.reap(IDLE);
            if n > 0 {
                tracing::debug!(closed = n, "device pool: reaped idle connections");
            }
        }
    }

    /// 目前 (port, username) 開著幾條連線（含退休、還沒斷的）。/ Live connections for a key (retired ones included).
    pub fn connections(&self, reverse_port: i64, username: &str) -> usize {
        self.slots
            .get(&(reverse_port, username.to_string()))
            .map(|s| s.conns.locked().iter().filter(|c| !c.closed()).count())
            .unwrap_or(0)
    }

    /// 目前 (port, username) 還沒斷的退休連線有幾條。/ Retired connections of a key that are not closed yet.
    pub fn retired(&self, reverse_port: i64, username: &str) -> usize {
        self.slots
            .get(&(reverse_port, username.to_string()))
            .map(|s| s.conns.locked().iter().filter(|c| !c.closed() && c.retired()).count())
            .unwrap_or(0)
    }

    /// 目前 (port, username) 開著幾條 session channel（含共用 SFTP）。/ Open session channels for a key.
    pub fn sessions(&self, reverse_port: i64, username: &str) -> usize {
        self.slots
            .get(&(reverse_port, username.to_string()))
            .map(|s| s.conns.locked().iter().filter(|c| !c.closed()).map(|c| c.sessions.load(Ordering::SeqCst)).sum())
            .unwrap_or(0)
    }

    /// 開機以來總共握手幾次。/ Handshakes since start.
    pub fn handshakes(&self) -> u64 {
        self.handshakes.load(Ordering::SeqCst)
    }

    /// 試過幾次握手（含失敗的；測試用）。/ Handshakes attempted, failed ones included (for tests).
    pub fn connect_attempts(&self) -> u64 {
        self.connect_attempts.load(Ordering::SeqCst)
    }

    /// 這個帳號的登入 shell（一個 exec 問 `echo $SHELL $PSHOME`，看得懂的答案快取 10 分鐘；問不到 = Unknown、下次再問）。
    /// The account's login shell: one exec, a recognised answer cached for 10 minutes; a failure is retried next time.
    pub async fn login_shell(&self, state: &AppState, reverse_port: i64, username: &str) -> crate::shell_history::LoginShell {
        self.probe_login_shell(state, reverse_port, username).await.unwrap_or(crate::shell_history::LoginShell::Unknown)
    }

    /// [`DevicePool::login_shell`]，但握手很慢才失敗（裝置多半斷了）或裝置沒回答開 session 時回那個錯誤：終端機據此直接
    /// 說離線（4005）或沒回答（4019），不必馬上再等一次。其他失敗照舊是 Unknown。/ [`DevicePool::login_shell`], but a slow
    /// connect failure (the device most likely dropped) or an unanswered session open comes back as that error, so the
    /// terminal reports offline (4005) or no answer (4019) instead of waiting again. Other failures are Unknown.
    pub async fn probe_login_shell(&self, state: &AppState, reverse_port: i64, username: &str) -> anyhow::Result<crate::shell_history::LoginShell> {
        use crate::shell_history::{parse_probe, LoginShell, PROBE};
        let key = (reverse_port, username.to_string());
        if let Some(hit) = self.login_shells.get(&key).filter(|e| e.1.elapsed() < LOGIN_SHELL_TTL) {
            return Ok(hit.0.clone());
        }
        let probe = async {
            let (_lease, channel) = self.session_channel(state, reverse_port, username).await?;
            crate::ssh::exec::run_on(channel, PROBE, Duration::from_secs(8), 4096).await
        };
        let shell = match probe.await {
            Ok(r) => parse_probe(&r.stdout.text),
            // 連不上（很慢才失敗）或沒回答：交給終端機說清楚（4005 / 4019），不吞成 Unknown 再讓它等一次。
            // A slow connect failure or no answer: the terminal says so (4005 / 4019) instead of waiting again.
            Err(e) if slow_connect_failure(&e) || open::unanswered(&e) => return Err(e),
            Err(e) => {
                tracing::debug!(reverse_port, %username, error = format!("{e:#}"), "login shell probe failed");
                LoginShell::Unknown
            }
        };
        if shell != LoginShell::Unknown {
            self.login_shells.insert(key, (shell.clone(), Instant::now()));
        }
        Ok(shell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_open_retires_learns_or_gives_up() {
        use AfterFailedOpen::*;
        // (unanswered, retried, sessions incl. this one, closed) → what
        let cases = [
            ((true, false, 3, false), Retire),
            ((true, true, 3, false), Retire),
            ((true, false, 1, true), Retire),
            ((false, false, 3, false), Learn { limit: 2 }),
            ((false, false, 1, false), Learn { limit: 0 }),
            ((false, false, 4, true), Learn { limit: 0 }),
            ((false, true, 3, false), Fail),
        ];
        for ((unanswered, retried, sessions, closed), want) in cases {
            assert_eq!(after_failed_open(unanswered, retried, sessions, closed), want, "{unanswered} {retried} {sessions} {closed}");
        }
    }

    #[test]
    fn a_learned_limit_holds_for_a_while_then_expires() {
        let now = Instant::now();
        assert_eq!(session_limit(None, now), MAX_SESSIONS);
        assert_eq!(session_limit(Some((2, now)), now + RELEARN - Duration::from_secs(1)), 2);
        assert_eq!(session_limit(Some((2, now)), now + RELEARN), MAX_SESSIONS, "a refusal is not forever");
        assert_eq!(session_limit(Some((0, now)), now), 0, "a connection that cannot open any channel");
        assert_eq!(session_limit(Some((50, now)), now), MAX_SESSIONS, "never above the default");
    }
}
