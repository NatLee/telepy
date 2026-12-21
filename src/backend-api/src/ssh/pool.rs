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
//! - 握手由連線池自己的 task 跑（[`DevicePool::connect`]）：帶頭的呼叫端被自己的期限取消，握手照樣做完、結果照樣放進池裡，
//!   排在後面的人拿得到；沒人等了，連線就沒人借地放著，閒置照常被收。這個 port 在握手期間換了主人（`crate::ports`），
//!   握手的結果作廢（成功的那條斷掉），排隊的人拿到錯誤，不會拿到別的主人的連線。
//! - 權限由呼叫端先檢查（`permissions::allowed_usernames`）。連線只是傳輸：不同 Telepy 使用者共用同一條時，
//!   各自是獨立的 channel（裝置端本來就只看得到同一把服務金鑰）。
//!
//! Device SSH connections shared per (tunnel port, OS account). Only session channels count against the
//! per-connection limit (that is all MaxSessions limits); direct-tcpip users hold a transport lease; SFTP shares
//! one channel per connection, while bulk transfers open their own ([`DevicePool::bulk_sftp`]) with a longer
//! per-request limit, so listings never queue behind megabytes of reads and slow uplinks don't time reads out.
//! A connection whose session open timed out is retired: no new leases of any kind, holders finish, and it is
//! disconnected (bounded) when the last one lets go. Handshakes run in the pool's own tasks: a caller cancelled by its
//! own deadline does not cancel the handshake, whose outcome queued callers still get; a port that changes hands
//! meanwhile voids it.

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
use tokio::sync::{oneshot, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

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
    /// 這條連線握手時登入的那條通道（`crate::ports::Device`）。/ The tunnel this connection logged in to.
    dev: Device,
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
        !self.closed() && !self.retired() && !self.ports.changed_since(self.dev.port, self.since)
    }

    fn has_session_room(&self, now: Instant) -> bool {
        self.lendable() && self.sessions.load(Ordering::SeqCst) < session_limit(*self.learned.locked(), now)
    }

    /// 退休（見模組說明）；已經沒人拿著就馬上斷線。/ Retire; disconnect at once when nobody holds it.
    fn retire(self: &Arc<Self>) {
        if !self.retired.swap(true, Ordering::SeqCst) {
            tracing::info!(reverse_port = self.dev.port, tunnel_id = self.dev.tunnel_id, username = %self.username, "device pool: the device did not answer a session open; retiring the connection");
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
                tracing::info!(reverse_port = self.dev.port, tunnel_id = self.dev.tunnel_id, username = %self.username, why, "device pool: disconnect did not go out in time");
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

    /// 這條連線屬於哪條通道（id 與 port）。/ The tunnel (id and port) of this connection.
    pub fn tunnel(&self) -> Device {
        self.conn.dev
    }

    /// 這條連線的 reverse port。/ This connection's reverse port.
    pub fn reverse_port(&self) -> i64 {
        self.conn.dev.port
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
    /// 跟原本那條同一個起點（[`Caller`]）：這期間 port 換了主人就是 [`Superseded`]。/ From the same point as the one it
    /// replaces: [`Superseded`] if the port changed hands meanwhile.
    pub async fn renew(&mut self, state: &AppState) -> anyhow::Result<()> {
        let caller = state.pool.enter_as(&self.lease);
        *self = state.pool.sftp_in(state, &caller).await?;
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
    /// 同一個 key 一次只握手一條：要新連線的人在這裡排隊，能重用現成連線的人不必等。輪到要握手的人把鎖（owned）交給
    /// 握手的 task，握手做完、結果放好才放開（[`DevicePool::connect`]）。
    /// One handshake at a time per key; callers that can reuse a connection never wait for it. The caller whose turn
    /// it is to handshake hands the (owned) guard to the handshake task, which lets go once the outcome is published.
    connecting: Arc<tokio::sync::Mutex<()>>,
    /// 最近一次握手失敗的時間與原因。排在那次握手後面的人直接拿這個結果，不必各自再等一次（裝置剛斷、通道還沒被發現
    /// 斷掉時，每次握手都要等到 30 秒期限）；握手成功就清掉。
    /// When the last handshake failed, and why. Callers queued behind that handshake take this result instead of each
    /// waiting out another one (a device that just dropped, before its tunnel is noticed, makes every handshake run
    /// to the 30 s limit); cleared by a handshake that works.
    last_failure: Mutex<Option<Failure>>,
    /// 同一個 key 一次只開一條共用 SFTP。/ One shared SFTP channel being opened at a time per key.
    opening_sftp: tokio::sync::Mutex<()>,
}

/// 一段工作進入連線池的那一點：哪條通道、那一刻的 epoch（[`DevicePool::entry`]）。/ The point a piece of work entered the
/// pool: the tunnel and the epoch at that moment ([`DevicePool::entry`]).
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    dev: Device,
    since: u64,
}

impl Entry {
    /// 這個 port 在進入之後沒換過主人。取用之後才發生的換手（例如指令跑到一半連線被切斷）靠這個在最後再看一次。/ The port
    /// has not changed hands since the entry. A change that came after the last acquisition (a command cut off half way)
    /// is caught by looking once more at the end.
    pub fn still_current(&self, state: &AppState) -> bool {
        !state.gateway.ports.changed_since(self.dev.port, self.since)
    }
}

/// 一個呼叫端：它的 key、slot，與它**進入連線池那一刻**的 epoch（`crate::ports`，port 換主人的唯一紀錄）。epoch 只在公開的
/// 入口拿一次（[`DevicePool::enter`]，或照手上的 lease，[`DevicePool::enter_as`]），之後排隊、重試、退回別的路都帶著它，
/// 不再重拿：等待期間 port 換了主人，這個呼叫端拿到 [`Superseded`]，不會拿到新主人的連線（權限是對舊的那條通道查的）。
/// A caller: its key, slot, and the epoch **when it entered the pool** (`crate::ports`, the one record of changes of
/// hands). The epoch is taken once at the public entry ([`DevicePool::enter`], or from a lease held,
/// [`DevicePool::enter_as`]) and carried through every queue, retry and fallback, never taken again: if the port
/// changes hands while it waits, the caller gets [`Superseded`], never the new owner's connection (its access was
/// checked against the old tunnel).
struct Caller<'a> {
    slot: Arc<Slot>,
    since: u64,
    ports: Arc<crate::ports::Ports>,
    dev: Device,
    username: &'a str,
}

impl Caller<'_> {
    /// 這個 port 上次換主人的 epoch。/ The epoch of this port's last change of hands.
    fn changed_at(&self) -> Option<u64> {
        self.ports.changed_at(self.dev.port)
    }
}

/// 進入之後 port 換了主人（`changed_at` 是 port 上次換主人的 epoch）。/ The port changed hands after `since`.
fn superseded_at(changed_at: Option<u64>, since: u64) -> bool {
    changed_at.is_some_and(|e| e > since)
}

/// 一條連線能不能借給一個呼叫端：連線握手開始之後、呼叫端進入之後，port 都沒換過主人。每一條借出的路（傳輸、session、共用
/// SFTP）都過這裡。/ Whether a connection may be lent to a caller: the port has not changed hands since the connection's
/// handshake began, nor since the caller entered. Every lending path (transport, session, shared SFTP) goes through it.
fn may_lend(changed_at: Option<u64>, conn_since: u64, caller_since: u64) -> bool {
    !superseded_at(changed_at, conn_since) && !superseded_at(changed_at, caller_since)
}

/// 輪到這個呼叫端握手：拿著 `connecting` 鎖（交給握手的 task，握完才放）。
/// A caller's turn to handshake: the `connecting` guard (handed to the handshake task, released when it is done).
struct Turn {
    connecting: OwnedMutexGuard<()>,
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

    /// 在 `conns` 的鎖裡，從這個呼叫端借得到的現成連線挑一條、借出去（`pick`）：呼叫端進入之後 port 換了主人就是
    /// [`Superseded`]。挑和借（`holders` 加一）都在同一把鎖裡：reaper 也拿這把鎖，所以不會在兩者之間把剛要借出的連線
    /// 收掉、斷線。/ Under the `conns` lock, pick a live connection lendable to this caller and lend from it (`pick`), or
    /// [`Superseded`] when the port changed hands after the caller entered. Picking and lending (`holders` + 1) happen
    /// under one lock, which the reaper takes too, so it can never remove and disconnect a connection in between.
    fn lend<T>(&self, caller: &Caller<'_>, mut pick: impl FnMut(&Arc<PooledConn>) -> Option<T>) -> anyhow::Result<Option<T>> {
        let conns = self.live();
        let changed_at = caller.changed_at();
        if superseded_at(changed_at, caller.since) {
            return Err(superseded_error());
        }
        Ok(conns.iter().filter(|c| c.lendable() && may_lend(changed_at, c.since, caller.since)).find_map(&mut pick))
    }

    /// 這個呼叫端借得到、還有 session 空位的連線有沒有。/ Whether a connection lendable to this caller has a free session slot.
    fn has_session_room(&self, caller: &Caller<'_>) -> anyhow::Result<bool> {
        let now = Instant::now();
        Ok(self.lend(caller, |c| c.has_session_room(now).then_some(()))?.is_some())
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Vec<Arc<PooledConn>>> {
        let mut conns = self.conns.locked();
        conns.retain(|c| !c.closed());
        conns
    }

    /// 一條現成連線（傳輸 lease 不占額度）。剛學到「一條 channel 都開不了」的連線多半已經半死，跳過它、寧可新連。
    /// A live connection (a transport lease takes no slot), skipping one that just could not open any channel.
    fn lease_transport(&self, caller: &Caller<'_>) -> anyhow::Result<Option<Lease>> {
        let now = Instant::now();
        self.lend(caller, |c| if session_limit(*c.learned.locked(), now) > 0 { Lease::transport(c.clone()).if_still_lendable() } else { None })
    }

    /// 還有 session 額度的現成連線。檢查與占用在同一把鎖裡，不會超借。
    /// A live connection with a free session slot; checked and taken under one lock, never over-lent.
    fn lease_session(&self, caller: &Caller<'_>) -> anyhow::Result<Option<Lease>> {
        let now = Instant::now();
        self.lend(caller, |c| if c.has_session_room(now) { Lease::session(c.clone()).if_still_lendable() } else { None })
    }

    /// 現成、還能用的共用 SFTP；順手拿掉壞掉的。/ A working shared SFTP channel; broken ones are dropped on the way.
    fn shared_sftp(&self, caller: &Caller<'_>) -> anyhow::Result<Option<PooledSftp>> {
        self.lend(caller, |c| {
            let mut slot = c.sftp.locked();
            match slot.as_ref() {
                Some(s) if s.watch.healthy() => Lease::transport(c.clone()).if_still_lendable().map(|lease| PooledSftp { shared: s.clone(), lease }),
                Some(_) => {
                    tracing::info!(reverse_port = c.dev.port, tunnel_id = c.dev.tunnel_id, username = %c.username, "device pool: shared SFTP channel closed or stuck; opening a new one");
                    c.forget_sftp(&mut slot);
                    None
                }
                None => None,
            }
        })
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
/// `slow`：握了至少 [`SLOW_CONNECT_FAILURE`] 才失敗（多半是裝置剛斷、逾時），不是馬上被拒（認證、host key）。
/// `slow`: it took at least [`SLOW_CONNECT_FAILURE`] to fail (most likely a device that just dropped, a timeout), not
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

/// 真的失敗了的握手，握了這麼久才失敗就算「很慢」（裝置多半斷了）；更快的是馬上被拒（認證、host key）。只用來分類
/// 實際的失敗：呼叫端被取消不是失敗，握手照樣做完（[`DevicePool::connect`]）。/ An actual handshake failure that took
/// this long is slow (the device most likely dropped); a quicker one is a refusal (authentication, host key). Only
/// actual failures are classified: a cancelled caller is not a failure, the handshake goes on.
const SLOW_CONNECT_FAILURE: Duration = Duration::from_secs(10);

pub use crate::ports::{superseded, Device, Superseded};

fn superseded_error() -> anyhow::Error {
    Superseded::error()
}

/// 關機時最多等背景握手收尾多久（跑著的會被取消，剩下的只是斷掉作廢的連線，`open::CLEANUP`）。
/// How long shutdown waits for handshake tasks (running ones are cancelled; what remains is a bounded disconnect).
pub const SHUTDOWN_DRAIN: Duration = Duration::from_secs(5);

/// 握手次數（握手的 task 也要記，所以共用一份）。/ Handshake counters, shared with the handshake tasks.
#[derive(Default)]
struct Counters {
    handshakes: AtomicU64,
    /// 試過幾次握手（含失敗的）。/ Handshakes attempted, failed ones included.
    connect_attempts: AtomicU64,
}

/// 一次握手，在連線池自己的 task 裡跑（[`DevicePool::connect`]）。/ One handshake, run in a pool task.
struct Handshake {
    state: AppState,
    slot: Arc<Slot>,
    counters: Arc<Counters>,
    dev: Device,
    username: String,
    lease: fn(Arc<PooledConn>) -> Lease,
    /// 帶頭的呼叫端進入時的 epoch（握手之前記下的，`crate::ports`）：之後 port 換了主人，結果作廢。用呼叫端的而不是
    /// task 開始時的：兩者之間換了主人的話，這個呼叫端也不該拿到結果。/ The leading caller's entry epoch, noted before
    /// the handshake: a change of hands after it voids the outcome. The caller's rather than the task's start, since a
    /// change in between must not hand that caller the result either.
    since: u64,
}

impl Handshake {
    /// 握手、發布結果（放進 slot / 記下失敗）、把第一個 lease 交給帶頭的人，最後才放開 `connecting`。帶頭的人已經走了
    /// （被自己的期限取消）：送不出去的 lease 直接 drop，連線沒人借地留在池裡（閒置從這一刻算）。關機時取消。
    /// Handshake, publish the outcome (into the slot, or as the slot's failure), hand the first lease to the caller
    /// that started it, and only then let `connecting` go. A caller that already left (cancelled by its own deadline)
    /// gets nothing: the undelivered lease drops and the connection stays pooled, unleased (idle from now). Shutdown
    /// cancels it.
    async fn run(self, connecting: OwnedMutexGuard<()>, stopping: CancellationToken, reply: oneshot::Sender<anyhow::Result<Lease>>) {
        self.counters.connect_attempts.fetch_add(1, Ordering::SeqCst);
        let started = Instant::now();
        let outcome = tokio::select! {
            outcome = device::connect(&self.state, &self.username, self.dev) => outcome,
            () = stopping.cancelled() => {
                // 關機：不記成失敗（裝置沒有錯）。/ Shutting down: not recorded as a failure (the device did nothing wrong).
                drop(reply.send(Err(anyhow::anyhow!("the server is shutting down"))));
                return;
            }
        };
        let (result, stale) = self.publish(outcome, started.elapsed());
        // 送不出去（帶頭的人走了）= 那個 lease 在這裡 drop。/ Not delivered (the caller left) = the lease drops here.
        drop(reply.send(result));
        drop(connecting);
        if let Some(conn) = stale {
            if open::cleanup(conn.device.disconnect(Disconnect::ByApplication, "superseded", "en")).await.is_none() {
                tracing::info!(reverse_port = self.dev.port, tunnel_id = self.dev.tunnel_id, username = %self.username, "device pool: disconnecting a superseded connection did not go out in time");
            }
        }
    }

    /// 在 `conns` 的鎖裡確認、發布結果：成功的放進 slot（先借出，別人不會搶在前面把它借滿），失敗的記在 slot 上給排在
    /// 後面的人。換主人時的退休（`retire_port`）也要拿這把鎖，所以不是在這裡被擋下，就是放進去之後被它退休。這之間 port
    /// 換了主人：結果作廢，成功的那條交回去斷線。/ Check and publish under the `conns` lock: a new connection goes into the
    /// slot (leased first, so nobody fills it before its caller), a failure is recorded for those queued behind.
    /// Retiring on a change of hands takes the same lock, so it is either stopped here or pooled and then retired. A
    /// change of hands since `since` voids the outcome; a new connection comes back to be disconnected.
    fn publish(&self, outcome: anyhow::Result<DeviceConn>, took: Duration) -> (anyhow::Result<Lease>, Option<DeviceConn>) {
        let (dev, username) = (self.dev, self.username.as_str());
        let port = dev.port;
        if outcome.is_ok() {
            self.counters.handshakes.fetch_add(1, Ordering::SeqCst);
        }
        let mut conns = self.slot.conns.locked();
        if self.state.gateway.ports.changed_since(port, self.since) {
            drop(conns);
            tracing::info!(reverse_port = port, %username, "device pool: the tunnel changed hands during a handshake; its outcome is void");
            return (Err(superseded_error()), outcome.ok());
        }
        match outcome {
            Ok(conn) => {
                *self.slot.last_failure.locked() = None;
                let pooled = Arc::new(PooledConn {
                    conn,
                    dev,
                    username: username.to_string(),
                    sessions: AtomicUsize::new(0),
                    holders: AtomicUsize::new(0),
                    learned: Mutex::new(None),
                    sftp: Mutex::new(None),
                    last_used: Mutex::new(Instant::now()),
                    retired: AtomicBool::new(false),
                    session_open: self.state.config.device_session_open,
                    direct_open: self.state.config.device_direct_open,
                    since: self.since,
                    ports: self.state.gateway.ports.clone(),
                });
                let leased = (self.lease)(pooled.clone());
                conns.push(pooled);
                let connections = conns.len();
                drop(conns);
                tracing::debug!(reverse_port = port, %username, connections, "device pool: new connection");
                (Ok(leased), None)
            }
            // 握手本身發現這條通道已經不擁有這個 port（`device::connect`）：原樣交給呼叫端（它是終點，不是連不上），也不記成
            // 這個 slot 的失敗。/ The handshake itself found the tunnel no longer owns the port (`device::connect`): handed
            // on as it is (terminal, not a failure to connect) and not recorded as the slot's failure.
            Err(e) if superseded(&e) => (Err(e), None),
            Err(e) => {
                let (why, slow) = (format!("{e:#}"), took >= SLOW_CONNECT_FAILURE);
                *self.slot.last_failure.locked() = Some(Failure { at: Instant::now(), why: why.clone(), slow });
                (Err(anyhow::Error::new(ConnectFailed { why, slow })), None)
            }
        }
    }
}

/// 登入 shell 的答案留多久（`crate::shell_history`）。/ How long a login shell answer is kept.
const LOGIN_SHELL_TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct DevicePool {
    /// 一條通道（`Device`）一個帳號一個 slot：舊通道的請求只會拿到舊通道握手的連線。/ One slot per tunnel (`Device`)
    /// and account: a request of the old tunnel only gets connections that logged in to the old tunnel.
    slots: DashMap<(Device, String), Arc<Slot>>,
    counters: Arc<Counters>,
    /// 跑著的握手（[`DevicePool::connect`]）：關機時不再收新的、取消跑著的、有上限地等它們收尾（[`DevicePool::shut_down`]）。
    /// Running handshakes: at shutdown no new ones start, running ones are cancelled and drained within a bound.
    handshake_tasks: TaskTracker,
    /// 不再收新的握手了（關機）。跟 `handshake_tasks` 的 spawn / close 在同一把鎖裡（不然 close 之後、`wait` 已經回來了，
    /// 還可能生出一個）。/ No new handshakes (shutting down). Spawn and close happen under this one lock (otherwise one
    /// could be spawned after `close` and an empty `wait` already returned).
    closed: Mutex<bool>,
    stopping: CancellationToken,
    /// (port, 帳號) 的登入 shell：開終端機前不必每次都 exec 問一次。/ Each account's login shell, cached.
    login_shells: DashMap<(Device, String), (crate::shell_history::LoginShell, Instant)>,
}

impl DevicePool {
    /// 這個 Arc 一直握到操作結束：reaper 看到 strong_count > 1 就不會把 slot 從 map 移掉（見 `reap`）。
    /// Held for the whole operation, so the reaper leaves the slot in the map meanwhile (see `reap`).
    fn slot(&self, dev: Device, username: &str) -> Arc<Slot> {
        self.slots.entry((dev, username.to_string())).or_default().clone()
    }

    /// 公開入口拿 epoch 的唯一地方（見 [`Caller`]）。/ The one place a public entry takes the epoch (see [`Caller`]).
    fn enter<'a>(&self, state: &AppState, dev: Device, username: &'a str) -> Caller<'a> {
        self.enter_at(state, self.entry(state, dev), username)
    }

    /// 一個由好幾次取用組成的工作（檔案管理的 exec 模式）從這裡進來：記下通道與這一刻的 epoch，之後每次取用都從這個點起算
    /// （[`Self::session_channel_from`]）。裝置只是重連了照常；port 在那之後換過主人就是 [`Superseded`]。
    /// Where a piece of work made of several acquisitions (the file manager's exec mode) comes in: the tunnel and the
    /// epoch at this moment; every later acquisition counts from this point ([`Self::session_channel_from`]). A device
    /// that merely reconnected is fine; a port that changed hands since is [`Superseded`].
    pub fn entry(&self, state: &AppState, dev: Device) -> Entry {
        Entry { dev, since: state.gateway.ports.epoch() }
    }

    fn enter_at<'a>(&self, state: &AppState, entry: Entry, username: &'a str) -> Caller<'a> {
        // epoch 已經在 `entry` 讀過，再找 slot（DashMap 的分片鎖可能要等）。/ The epoch was read by `entry`; then the slot
        // (its shard lock may wait).
        Caller { slot: self.slot(entry.dev, username), since: entry.since, ports: state.gateway.ports.clone(), dev: entry.dev, username }
    }

    /// 從一個 [`Entry`] 開 session channel。/ A session channel from an [`Entry`].
    pub async fn session_channel_from(&self, state: &AppState, entry: Entry, username: &str) -> anyhow::Result<(Lease, Channel<Msg>)> {
        self.session_channel_in(state, &self.enter_at(state, entry, username)).await
    }

    /// 手上已經有一個 lease 的人再要一樣東西（另一條 session、換新的共用 SFTP）：從那個 lease 的連線的 epoch 起算，不重拿。
    /// Someone holding a lease asks for more (another session, a renewed shared SFTP): from that lease's connection's
    /// epoch, not a fresh one.
    fn enter_as<'a>(&self, lease: &'a Lease) -> Caller<'a> {
        Caller { slot: self.slot(lease.tunnel(), lease.username()), since: lease.conn.since, ports: lease.conn.ports.clone(), dev: lease.tunnel(), username: lease.username() }
    }

    /// 握手一條新連線（輪到自己、`connecting` 的鎖在手上時才叫）。握手在連線池自己的 task 裡跑，鎖也交給它：這個呼叫端被
    /// 自己的期限取消，握手照樣做完（上限是 `device::connect` 的 30 秒），結果照樣發布，排在後面的人拿得到 —— 不會因為
    /// 帶頭的人先走就白做、或被當成失敗。一個 key 同時只有一個握手 task（鎖保證），不是每個等的人一個。握手帶著呼叫端的
    /// epoch：做完時 port 在那之後換過主人，結果作廢（`Handshake::publish`）。
    /// Handshake a new connection (called with the `connecting` guard, on the caller's turn). The handshake runs in a
    /// pool task that takes the guard: a caller cancelled by its own deadline does not cancel it (it is bounded by
    /// `device::connect`'s 30 s), its outcome is still published and queued callers get it, instead of the work being
    /// lost or counted as a failure. One task per key at a time (the guard sees to it), none per waiter. It carries
    /// the caller's epoch: if the port changed hands after it by the end, the outcome is void.
    async fn connect(&self, state: &AppState, caller: &Caller<'_>, turn: Turn, lease: fn(Arc<PooledConn>) -> Lease) -> anyhow::Result<Lease> {
        let (reply, delivered) = oneshot::channel();
        {
            let closed = self.closed.locked();
            if *closed {
                return Err(anyhow::anyhow!("the server is shutting down"));
            }
            let handshake = Handshake { state: state.clone(), slot: caller.slot.clone(), counters: self.counters.clone(), dev: caller.dev, username: caller.username.to_string(), lease, since: caller.since };
            self.handshake_tasks.spawn(handshake.run(turn.connecting, self.stopping.clone(), reply));
        }
        // 送出端只會在 task 沒跑完就被丟掉時消失（runtime 關了）。/ The sender only vanishes if the task was dropped unfinished.
        delivered.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the attempt to connect to the device stopped before it finished")))
    }

    /// 關機的第一步，收到關機訊號就叫（不等 HTTP 收尾）：不再開始新的握手、取消跑著的。被卡住的取用不會把 HTTP 的收尾
    /// 拖到 30 秒。/ The first step of shutdown, called when the signal arrives (not after HTTP drained): no new
    /// handshakes, running ones cancelled, so a stalled acquisition does not hold the HTTP drain for 30 s.
    pub fn stop(&self) {
        let mut closed = self.closed.locked();
        *closed = true;
        self.handshake_tasks.close();
        self.stopping.cancel();
    }

    /// 關機：[`DevicePool::stop`]，再最多等 `limit` 讓握手的 task 收尾。/ Shutdown: [`DevicePool::stop`], then wait at
    /// most `limit` for the handshake tasks to finish.
    pub async fn shut_down(&self, limit: Duration) {
        self.stop();
        if tokio::time::timeout(limit, self.handshake_tasks.wait()).await.is_err() {
            tracing::warn!(left = self.handshake_tasks.len(), "device pool: handshake tasks still running at shutdown");
        }
    }

    /// 借一條到 (port, username) 的連線來開 direct-tcpip（不占 session 額度）：有現成的就用，否則新連一條。
    /// 要開 session channel（shell / exec / subsystem）請用 [`DevicePool::session_channel`]。
    /// Borrow a connection for direct-tcpip channels (no session slot). For session channels use `session_channel`.
    pub async fn acquire(&self, state: &AppState, dev: Device, username: &str) -> anyhow::Result<Lease> {
        self.acquire_in(state, &self.enter(state, dev, username)).await
    }

    /// 同 [`Self::acquire`]，從一個 [`Entry`] 起算。/ As [`Self::acquire`], counting from an [`Entry`].
    pub async fn acquire_from(&self, state: &AppState, entry: Entry, username: &str) -> anyhow::Result<Lease> {
        self.acquire_in(state, &self.enter_at(state, entry, username)).await
    }

    async fn acquire_in(&self, state: &AppState, caller: &Caller<'_>) -> anyhow::Result<Lease> {
        if let Some(lease) = caller.slot.lease_transport(caller)? {
            return Ok(lease);
        }
        let queued_at = Instant::now();
        let connecting = caller.slot.connecting.clone().lock_owned().await;
        if let Some(lease) = caller.slot.lease_transport(caller)? {
            return Ok(lease);
        }
        if let Some(e) = caller.slot.failed_since(queued_at) {
            return Err(e);
        }
        self.connect(state, caller, Turn { connecting }, Lease::transport).await
    }

    /// 借一個 session 額度：有空位的現成連線優先，否則新連一條。/ A session slot: an existing connection first.
    async fn acquire_session(&self, state: &AppState, caller: &Caller<'_>) -> anyhow::Result<Lease> {
        if let Some(lease) = caller.slot.lease_session(caller)? {
            return Ok(lease);
        }
        // 沒空位：排隊握手。輪到時再看一次，前一個人剛連好的那條可能就有位子；前一個人剛失敗的話就拿他的結果；等的時候
        // port 換了主人就是 Superseded（借出的路自己會檢查）。/ No room: queue for a handshake, and re-check first since
        // the previous one may have just added a connection; if it just failed, take its result; a port that changed
        // hands meanwhile is Superseded (the lending paths check).
        let queued_at = Instant::now();
        let connecting = caller.slot.connecting.clone().lock_owned().await;
        if let Some(lease) = caller.slot.lease_session(caller)? {
            return Ok(lease);
        }
        if let Some(e) = caller.slot.failed_since(queued_at) {
            return Err(e);
        }
        self.connect(state, caller, Turn { connecting }, Lease::session).await
    }

    /// 借一條連線並在上面開一條 session channel（shell / exec / subsystem 用）。
    /// 裝置拒絕再開 channel（MaxSessions）時，記下那條撐得住的數量（[`RELEARN`] 內有效）並換一條連線重試一次。
    /// 裝置沒回答（`Config::device_session_open`）：那條連線退休，直接回 `open::Unanswered`（`open::unanswered` 認得）。
    /// Open a session channel; on a refusal, learn that connection's limit for a while and retry once elsewhere.
    /// Unanswered: the connection retires and the `open::Unanswered` error comes back at once.
    pub async fn session_channel(&self, state: &AppState, dev: Device, username: &str) -> anyhow::Result<(Lease, Channel<Msg>)> {
        self.session_channel_in(state, &self.enter(state, dev, username)).await
    }

    /// 拿著 `lease` 的人再開一條 session channel（同一個 key、同一個起點，見 [`Caller`]）：這期間 port 換了主人就是
    /// [`Superseded`]。/ Another session channel for whoever holds `lease` (same key, same epoch): [`Superseded`] if
    /// the port changed hands meanwhile.
    pub async fn session_channel_as(&self, state: &AppState, lease: &Lease) -> anyhow::Result<(Lease, Channel<Msg>)> {
        self.session_channel_in(state, &self.enter_as(lease)).await
    }

    async fn session_channel_in(&self, state: &AppState, caller: &Caller<'_>) -> anyhow::Result<(Lease, Channel<Msg>)> {
        let (reverse_port, username) = (caller.dev.port, caller.username);
        let mut retried = false;
        loop {
            let lease = self.acquire_session(state, caller).await?;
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
    /// 期限要等兩次）；明白的拒絕（MaxSessions）照舊退回共用那條，必要時開一條。[`Superseded`] 不退。
    /// When the own channel failed because the device did not answer (or SFTP startup timed out), only an existing shared
    /// channel is used — no second cold open that would wait out the same deadline again; a refusal falls back as before.
    /// [`Superseded`] never falls back.
    pub async fn bulk_sftp(&self, state: &AppState, dev: Device, username: &str) -> anyhow::Result<TransferSftp> {
        let caller = self.enter(state, dev, username);
        let reverse_port = dev.port;
        let own = async {
            let (lease, channel) = self.session_channel_in(state, &caller).await?;
            let sftp = device::start_sftp_slow_requests(channel, BULK_REQUEST_TIMEOUT).await?;
            anyhow::Ok(TransferSftp::Own { sftp, _lease: lease })
        };
        match own.await {
            Ok(t) => Ok(t),
            Err(e) if superseded(&e) => Err(e),
            // 沒回答、SFTP 開頭逾時、連不上（再開一條也是一樣）：只拿現成的共用那條。
            // No answer, SFTP startup timed out, or can't connect (a fresh open would fare the same): only an open shared one.
            Err(e) if open::unanswered(&e) || sftp_timed_out(&e) || connect_failed(&e) => match caller.slot.shared_sftp(&caller)? {
                Some(shared) => {
                    tracing::info!(reverse_port, %username, error = format!("{e:#}"), "device pool: no own SFTP channel for a transfer (no answer); using the open shared one");
                    Ok(TransferSftp::Shared(shared))
                }
                None => Err(e),
            },
            Err(e) => {
                tracing::info!(reverse_port, %username, error = format!("{e:#}"), "device pool: no own SFTP channel for a transfer; using the shared one");
                Ok(TransferSftp::Shared(self.sftp_in(state, &caller).await?))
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
    pub async fn sftp(&self, state: &AppState, dev: Device, username: &str) -> anyhow::Result<PooledSftp> {
        self.sftp_in(state, &self.enter(state, dev, username)).await
    }

    async fn sftp_in(&self, state: &AppState, caller: &Caller<'_>) -> anyhow::Result<PooledSftp> {
        if let Some(sftp) = caller.slot.shared_sftp(caller)? {
            return Ok(sftp);
        }
        let budget = sftp_open_budget(state.config.device_session_open);
        tokio::time::timeout(budget, self.open_shared_sftp(state, caller))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("opening SFTP on the device took longer than {} s", budget.as_secs())))
    }

    async fn open_shared_sftp(&self, state: &AppState, caller: &Caller<'_>) -> anyhow::Result<PooledSftp> {
        let slot = &caller.slot;
        let queued_at = Instant::now();
        let _opening = slot.opening_sftp.lock().await;
        if let Some(sftp) = slot.shared_sftp(caller)? {
            return Ok(sftp);
        }
        // 排隊時前一個人的握手失敗了、現成連線也沒空位：同一個結果，不再握一次。
        // The handshake failed while we queued and no live connection has room: same result, no second one.
        if !slot.has_session_room(caller)? {
            if let Some(e) = slot.failed_since(queued_at) {
                return Err(e);
            }
        }
        let (lease, channel) = self.session_channel_in(state, caller).await?;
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
    /// 舊機器的失敗紀錄也清掉。握到一半的握手由 `crate::ports` 作廢（`Handshake::publish`），不在這裡。
    /// The old machine's failure is forgotten too. A handshake under way is voided by `crate::ports`
    /// (`Handshake::publish`), not here.
    pub fn retire_port(&self, reverse_port: i64) {
        for slot in self.slots.iter().filter(|s| s.key().0.port == reverse_port) {
            let conns = slot.conns.locked();
            *slot.last_failure.locked() = None;
            for c in conns.iter() {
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
    ///
    /// 不只是退休：借著的人也不等，連線馬上斷（借用者手上的 channel 跟著結束）。gateway 開著時，換手本來就會斷掉裝置的轉發；
    /// 直連（gateway 關著）時沒有轉發可斷，只能在這裡斷（#764）。/ Not just retired: holders are not waited for, the
    /// connection goes now (the channels they hold end with it). With the gateway on, the change of hands cuts the
    /// device's forward anyway; with direct TCP (gateway off) there is no forward to cut, so it happens here (#764).
    pub fn port_changed_hands(&self, reverse_port: i64) {
        for slot in self.slots.iter().filter(|s| s.key().0.port == reverse_port) {
            let conns = slot.conns.locked();
            *slot.last_failure.locked() = None;
            for c in conns.iter() {
                c.retired.store(true, Ordering::SeqCst);
                c.clone().disconnect("the port changed hands");
            }
        }
        // 記著的登入 shell 也是舊機器的。/ The login shells remembered are the old machine's too.
        self.login_shells.retain(|(dev, _), _| dev.port != reverse_port);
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
        self.on_port(reverse_port, username, |conns| conns.iter().filter(|c| !c.closed()).count())
    }

    /// 這個 port、這個帳號的每個 slot（不管是哪條通道的）加總。/ Summed over every slot of this port and account,
    /// whichever tunnel it is for.
    fn on_port(&self, reverse_port: i64, username: &str, count: impl Fn(&[Arc<PooledConn>]) -> usize) -> usize {
        self.slots.iter().filter(|s| s.key().0.port == reverse_port && s.key().1 == username).map(|s| count(&s.conns.locked())).sum()
    }

    /// 目前 (port, username) 還沒斷的退休連線有幾條。/ Retired connections of a key that are not closed yet.
    pub fn retired(&self, reverse_port: i64, username: &str) -> usize {
        self.on_port(reverse_port, username, |conns| conns.iter().filter(|c| !c.closed() && c.retired()).count())
    }

    /// 目前 (port, username) 開著幾條 session channel（含共用 SFTP）。/ Open session channels for a key.
    pub fn sessions(&self, reverse_port: i64, username: &str) -> usize {
        self.on_port(reverse_port, username, |conns| conns.iter().filter(|c| !c.closed()).map(|c| c.sessions.load(Ordering::SeqCst)).sum())
    }

    /// 開機以來總共握手幾次。/ Handshakes since start.
    pub fn handshakes(&self) -> u64 {
        self.counters.handshakes.load(Ordering::SeqCst)
    }

    /// 試過幾次握手（含失敗的；測試用）。/ Handshakes attempted, failed ones included (for tests).
    pub fn connect_attempts(&self) -> u64 {
        self.counters.connect_attempts.load(Ordering::SeqCst)
    }

    /// 這個帳號的登入 shell（一個 exec 問 `echo $SHELL $PSHOME`，看得懂的答案快取 10 分鐘；問不到 = Unknown、下次再問）。
    /// The account's login shell: one exec, a recognised answer cached for 10 minutes; a failure is retried next time.
    pub async fn login_shell(&self, state: &AppState, dev: Device, username: &str) -> crate::shell_history::LoginShell {
        self.probe_login_shell(state, dev, username).await.unwrap_or(crate::shell_history::LoginShell::Unknown)
    }

    /// [`DevicePool::login_shell`]，但握手很慢才失敗（裝置多半斷了）或裝置沒回答開 session 時回那個錯誤：終端機據此直接
    /// 說離線（4005）或沒回答（4019），不必馬上再等一次。其他失敗照舊是 Unknown。/ [`DevicePool::login_shell`], but a slow
    /// connect failure (the device most likely dropped) or an unanswered session open comes back as that error, so the
    /// terminal reports offline (4005) or no answer (4019) instead of waiting again. Other failures are Unknown.
    pub async fn probe_login_shell(&self, state: &AppState, dev: Device, username: &str) -> anyhow::Result<crate::shell_history::LoginShell> {
        use crate::shell_history::{parse_probe, LoginShell, PROBE};
        let key = (dev, username.to_string());
        let reverse_port = dev.port;
        if let Some(hit) = self.login_shells.get(&key).filter(|e| e.1.elapsed() < LOGIN_SHELL_TTL) {
            return Ok(hit.0.clone());
        }
        let probe = async {
            let (_lease, channel) = self.session_channel(state, dev, username).await?;
            crate::ssh::exec::run_on(channel, PROBE, Duration::from_secs(8), 4096).await
        };
        let shell = match probe.await {
            Ok(r) => parse_probe(&r.stdout.text),
            // 連不上（很慢才失敗）或沒回答：交給終端機說清楚（4005 / 4019），不吞成 Unknown 再讓它等一次。
            // A slow connect failure or no answer: the terminal says so (4005 / 4019) instead of waiting again.
            // 這個 port 換了主人：同樣交給終端機（4005），它不能再開一次。/ The port changed hands: the terminal too (4005),
            // which must not open again.
            Err(e) if slow_connect_failure(&e) || open::unanswered(&e) || superseded(&e) => return Err(e),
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
    fn a_connection_is_lent_only_if_its_port_has_not_changed_hands_since_it_or_the_caller_began() {
        // (port's last change, connection's epoch, caller's epoch) → lent
        let cases = [
            ((None, 0, 0), true),
            ((Some(3), 3, 5), true), // the change was before both
            ((Some(4), 5, 3), false), // the port changed hands after the caller entered: nothing, even an older connection
            ((Some(6), 5, 7), false), // a connection from before the change, to a caller who came after it
            ((Some(6), 7, 5), false), // the new owner's connection, to a caller from before the change
            ((Some(6), 6, 6), true), // both began after the change (epochs count from it)
        ];
        for ((changed_at, conn, caller), want) in cases {
            assert_eq!(may_lend(changed_at, conn, caller), want, "{changed_at:?} {conn} {caller}");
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
