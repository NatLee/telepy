//! 裝置金鑰清單：Telepy 用 russh（服務金鑰）把使用者的公鑰裝進裝置各 OS 帳號的 `~/.ssh/authorized_keys`。
//!
//! 模型 / Model:
//! - 每台裝置（隧道）有一份清單：哪些使用者金鑰要裝上去。擁有者與被分享者都只能放「自己的」金鑰。
//! - 一把金鑰裝進哪些 OS 帳號 = 金鑰擁有者在這台裝置上「允許使用的帳號」（`permissions::allowed_usernames`，
//!   與網頁終端機同一道關卡）∩ 清單上這把金鑰「選定的帳號」（`telepy_device_key.accounts`；NULL = 全部）。
//!   所以撤銷分享、縮小允許清單、取消勾選帳號、刪帳號或刪金鑰，裝置上的金鑰就跟著被移除。
//! - Windows 裝置：本機 Administrators 的金鑰寫到共用的 `%ProgramData%\ssh\administrators_authorized_keys`（`platform`）。
//! - 「應該在」與「Telepy 裝過」（`telepy_device_key_installed`）相減就是待辦；裝置上線時同步。
//!   Telepy 只移除自己裝過的金鑰，也絕不移除服務金鑰。
//!
//! Each device has a key list; a key is installed into exactly the accounts its owner may use there (narrowed
//! further by the entry's chosen accounts), so revoking access removes it. Desired − installed is reconciled
//! whenever the device is online.

pub mod authorized_keys;
pub mod change;
pub mod locate;
pub mod platform;
pub mod remote;
pub mod ssh_check;
pub mod told;
pub mod view;

use crate::util::TimeMath;
use crate::util::Locked;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use serde_json::json;
use tokio::sync::Notify;

use crate::api::detached::Told;
use crate::db::{self, device_keys::Installed, tunnels::Tunnel};
use crate::operation::{self, Kind};
use crate::permissions;
use crate::ssh::tunnel_keys;
use crate::state::AppState;
use authorized_keys::{managed_comment, parse_public_key, WantedKey};

/// 背景迴圈的間隔：沒事時只讀 DB，不連裝置。/ Loop period; idle ticks only read the DB.
pub const TICK: Duration = Duration::from_secs(15);
/// 某帳號同步失敗後多久再自動重試（手動同步或清單變動會立刻重試）。
const RETRY_AFTER: Duration = Duration::from_secs(120);
/// 「立即同步」每台裝置最多這麼頻繁地重讀全部帳號（任何有存取權的人都能按）。
/// A forced re-read of every account runs at most this often per device (any viewer can trigger it).
const FORCE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct DeviceKeys {
    notify: Notify,
    dirty: Mutex<HashSet<i64>>,
    /// 每台機器一把（[`Self::lock_device`]）。/ One per machine ([`Self::lock_device`]).
    locks: DashMap<String, Arc<tokio::sync::Mutex<()>>>,
    /// 每條通道一把（[`Self::lock_tunnel`]）。/ One per tunnel ([`Self::lock_tunnel`]).
    tunnel_locks: DashMap<i64, Arc<tokio::sync::Mutex<()>>>,
    /// 背景迴圈正在同步的通道（每條最多一個工作）。/ Tunnels the background loop is syncing (one task each at most).
    running: Mutex<HashSet<i64>>,
    retry_at: Mutex<HashMap<(i64, String), Instant>>,
    forced_at: Mutex<HashMap<i64, Instant>>,
    // 下面的狀態都記在通道（id）底下，不記 reverse port：port 會給下一條通道重用，記在 port 底下的東西就會被另一台裝置
    // 撿到（#734）。/ Everything below is kept per tunnel (id), never per reverse port: a port goes to the next tunnel,
    // and what was kept under it would be picked up by another device (#734).
    /// 每條通道每個帳號最近一次讀到 / 寫入的 authorized_keys，面板不必每次都連裝置。
    /// The authorized_keys last read or written per (tunnel, account), so the panel needn't dial the device.
    snapshots: Mutex<HashMap<(i64, String), FileSnapshot>>,
    /// 每條通道的平台（Windows？哪些帳號是管理員？），探測一次快取 `platform::TTL`；最後一次成功的結果另外存在 DB
    /// （`telepy_device_platform`）。/ Per-tunnel platform, cached; the last successful answer is also kept in the DB.
    platforms: Mutex<HashMap<i64, platform::Cached>>,
    platform_locks: DashMap<i64, Arc<tokio::sync::Mutex<()>>>,
    /// 每條通道每個帳號的 authorized_keys 是哪個檔（[`locate`] 的決定，只記有證據的）：寫的人記下，照它 `platform::TTL` 這麼久。
    /// Which file each account's authorized keys live in ([`locate`]'s decision, only where there is evidence): kept by whoever writes, who goes by it for `platform::TTL`.
    files: Mutex<HashMap<(i64, String), (locate::Located, Instant)>>,
}

pub use crate::ports::Device;

/// 拿著一台機器與一條通道的鎖（[`DeviceKeys::lock_device`]）。/ Holding a machine's and a tunnel's lock.
pub struct DeviceLock {
    _machine: tokio::sync::OwnedMutexGuard<()>,
    _tunnel: tokio::sync::OwnedMutexGuard<()>,
    /// 拿鎖時認定的機器。/ The machine the lock was taken for.
    pub machine: String,
}

impl DeviceLock {
    /// 開檔之後再確認一次：第一次登入會釘選 host key，機器可能就在這時候認出來了（跟拿鎖時不同）。不同就先不寫，下次照新的
    /// 機器排隊——不然會跟同一台機器上的另一條通道同時寫。
    /// Checked again once a file is open: a first login pins the host key, and the machine may be recognised just then
    /// (not the one the lock was taken for). If so nothing is written now and the next attempt queues on the right
    /// machine — otherwise it could write alongside another tunnel to that machine.
    pub async fn still_holds(&self, state: &AppState, tunnel_id: i64) -> anyhow::Result<()> {
        anyhow::ensure!(machine_key(state, tunnel_id).await? == self.machine, "the device was just recognised as a machine another tunnel also leads to; trying again under its lock");
        Ok(())
    }
}

/// 一次看到的檔案：讀的，或剛寫好的。/ The file as Telepy saw it once: read, or just written.
#[derive(Debug, Clone)]
pub struct FileSnapshot {
    /// 這次看是什麼時候開始的（寫的：什麼時候寫好的）。哪一次比較新照它，不照什麼時候看完：慢的裝置看一次可能很久，那中間檔案又變了。
    /// When this look began (for a write: when it was done). Which of two is the newer goes by it, not by when they ended: a look at
    /// a slow device may take long, and the file change meanwhile.
    pub since: Instant,
    /// None = 檔案不存在（或讀取失敗）。/ None = no such file (or the read failed).
    pub content: Option<String>,
    pub at: chrono::DateTime<chrono::Utc>,
    /// 讀取失敗的原因。/ Why the read failed.
    pub error: Option<String>,
    /// 實際讀 / 寫的檔案路徑（[`locate`] 決定；例如有些 Dropbear 的 root 是 `/etc/dropbear/authorized_keys`）。
    /// The file actually read / written ([`locate`]'s decision; e.g. `/etc/dropbear/authorized_keys` for root on some Dropbear builds).
    pub path: Option<String>,
    /// 裝置只讀這個檔：什麼時候看到的（[`locate::Located::no_other`]；Windows 照平台的規則）。None = 不知道（平台問不出來，或打開時沒有這個檔），
    /// 這裡沒有的金鑰，裝置上不一定沒有。讀的人每次都看，寫的人照他記得的，所以可以比內容舊得多：要問現在在不在，兩樣都得是現在的。
    /// The device reads no other file: when that was seen ([`locate::Located::no_other`]; on Windows by the platform's rule). None: not
    /// known (the platform can't be told, or there was no such file when it was opened), and a key missing here may still be on the device.
    /// A read looks each time, a writer goes by what it remembers, so this can be much older than the content: whether a key is there now
    /// takes both as of now.
    pub no_other: Option<Instant>,
}

impl FileSnapshot {
    /// 看不到（例如服務金鑰不在這個帳號）。/ Nothing was seen (e.g. the service key is not in that account).
    pub fn failed(why: String, since: Instant) -> Self {
        Self { since, content: None, at: chrono::Utc::now(), error: Some(why), path: None, no_other: None }
    }
}

impl DeviceKeys {
    /// 清單或權限變了：盡快同步這台裝置（略過失敗重試的等待）。
    pub fn kick(&self, tunnel_id: i64) {
        self.dirty.locked().insert(tunnel_id);
        self.retry_at.locked().retain(|(t, _), _| *t != tunnel_id);
        self.notify.notify_one();
    }

    pub fn kick_many(&self, tunnel_ids: impl IntoIterator<Item = i64>) {
        for t in tunnel_ids {
            self.kick(t);
        }
    }

    /// 這個帳號上次同步失敗，在等下一次。[`Self::kick`] 過的（馬上會再試）、正在試的（[`sync_tunnel`]）都不算：上次為什麼失敗，說的不是那
    /// 一次。
    /// This account's last sync failed and it waits for the next. Not after a [`Self::kick`] (it is about to be tried again), nor while
    /// it is being tried ([`sync_tunnel`]): why it failed the last time says nothing about that one.
    pub fn waits_to_retry(&self, dev: Device, account: &str) -> bool {
        self.retry_at.locked().contains_key(&(dev.tunnel_id, account.to_string()))
    }

    /// 同一台機器的 authorized_keys 一次只有一個人在改（#734）。機器＝釘選的 host key：指到同一台機器的幾條通道共用這把鎖——
    /// 一條通道的同步不能拿著刪除清理之前讀到的內容，把另一條通道剛清掉的金鑰整份寫回去。還沒釘選的通道各自一把。
    /// One writer per machine at a time (#734). The machine is the pinned host key: tunnels leading to the same machine
    /// share this lock, so one tunnel's sync cannot write back, from content read before another tunnel's cleanup, the
    /// keys that cleanup just removed. A tunnel with nothing pinned has a lock of its own.
    ///
    /// 拿到鎖之後再確認一次機器（等鎖的時候 pin 可能換了：接受了新的 host key、第一次登入釘選了）：不同就換那台的鎖重來。
    /// 讀不出是哪台機器就不給鎖（呼叫的人不寫）——猜成通道自己，會跟同一台機器的另一條通道同時寫。
    /// Once the lock is held the machine is checked again (the pin may have changed while waiting: a new host key
    /// accepted, a first login pinning one): if it differs, that machine's lock is taken instead. When the machine cannot
    /// be read, no lock is given (the caller writes nothing) — guessing "the tunnel itself" would let it write alongside
    /// another tunnel to the same machine.
    ///
    /// 先拿機器的、再拿這條通道自己的（順序固定，不會互等）。只清 Telepy 紀錄的刪除只拿通道的（[`Self::lock_tunnel`]）：
    /// 跟這條通道自己的同步互斥，卻不必等同一台機器上另一條通道的遠端操作。
    /// The machine's lock first, then the tunnel's own (a fixed order, so nothing waits on each other). A delete that only
    /// clears Telepy's rows takes just the tunnel's ([`Self::lock_tunnel`]): exclusive with this tunnel's own sync, yet
    /// not waiting for another tunnel's remote work on the machine.
    pub async fn lock_device(&self, state: &AppState, tunnel_id: i64) -> anyhow::Result<DeviceLock> {
        self.lock_device_telling(state, tunnel_id, &Told::default()).await
    }

    /// [`Self::lock_device`]，要等別人先做完的話就說一聲（`turn`）。/ [`Self::lock_device`], saying so (`turn`) when somebody else has to finish first.
    async fn lock_device_telling(&self, state: &AppState, tunnel_id: i64, told: &Told) -> anyhow::Result<DeviceLock> {
        identify(state, tunnel_id, told).await;
        self.lock(state, tunnel_id, told).await
    }

    /// 同 [`Self::lock_device`]，但不為了看是哪台機器而登入裝置：只看已經記著的 host key。改 host key 的人用這個——先登入一次，就會先記下一把，再說忘掉了它。
    /// As [`Self::lock_device`], without logging in to the device to see which machine it is: only the host keys known already count. For whoever changes
    /// those: a login first would note a key, only for it to be told as forgotten.
    pub async fn lock_known(&self, state: &AppState, tunnel_id: i64) -> anyhow::Result<DeviceLock> {
        self.lock(state, tunnel_id, &Told::default()).await
    }

    async fn lock(&self, state: &AppState, tunnel_id: i64, told: &Told) -> anyhow::Result<DeviceLock> {
        let mut key = machine_key(state, tunnel_id).await?;
        let mut tries = 0u8;
        let machine = loop {
            // `Arc` 先拿出來：DashMap 的分片鎖不能帶過 `.await`。/ The `Arc` first: DashMap's shard lock must not be held
            // across an `.await`.
            let lock = self.locks.entry(key.clone()).or_default().clone();
            let guard = take(lock, told).await;
            let now = machine_key(state, tunnel_id).await?;
            // 有限次：pin 不會一直換；最後一次照拿。/ Bounded: a pin does not keep changing; the last try keeps it.
            tries = tries.saturating_add(1);
            if now == key || tries >= 4 {
                break guard;
            }
            key = now;
        };
        let tunnel = self.lock_tunnel_telling(tunnel_id, told).await;
        Ok(DeviceLock { _machine: machine, _tunnel: tunnel, machine: key })
    }

    /// 這條通道自己的鎖（不管機器）。/ This tunnel's own lock (whatever the machine).
    pub async fn lock_tunnel(&self, tunnel_id: i64) -> tokio::sync::OwnedMutexGuard<()> {
        self.lock_tunnel_telling(tunnel_id, &Told::default()).await
    }

    async fn lock_tunnel_telling(&self, tunnel_id: i64, told: &Told) -> tokio::sync::OwnedMutexGuard<()> {
        // `Arc` 一樣先拿出來。/ The `Arc` first, here too.
        let lock = self.tunnel_locks.entry(tunnel_id).or_default().clone();
        take(lock, told).await
    }

    /// 記下看到的（`remote` 每次讀 / 寫成功，還有看不到的），回留著的那份。已經有比較新的就不蓋掉它，回的也是它：晚到的這次看到的是之前
    /// 的樣子。
    /// Keep what was seen (`remote` after every read or write that worked, and the ones that saw nothing) and give back the one that
    /// stands. A newer one stays, and is what comes back: what comes late saw the file as it was before.
    pub fn record(&self, dev: Device, account: &str, seen: FileSnapshot) -> FileSnapshot {
        let mut all = self.snapshots.locked();
        let newest = all.entry((dev.tunnel_id, account.to_string())).or_insert_with(|| seen.clone());
        if newest.since <= seen.since {
            *newest = seen;
        }
        newest.clone()
    }

    pub fn snapshot(&self, dev: Device, account: &str) -> Option<FileSnapshot> {
        self.snapshots.locked().get(&(dev.tunnel_id, account.to_string())).cloned()
    }

    /// `account` 看到的，也是同一個檔的其他帳號看到的。它看不到的不算：登不進去的是它，別的帳號也許看得到。
    /// What `account` saw is what the other accounts of the same file see too. Not when it saw nothing: it is the one that can't get in,
    /// and another may.
    fn shared(&self, dev: Device, account: &str, others: impl Iterator<Item = String>) {
        let Some(seen) = self.snapshot(dev, account).filter(|s| s.error.is_none()) else { return };
        for other in others {
            self.record(dev, &other, seen.clone());
        }
    }

    /// 這台裝置的平台：快取還新就直接回，否則登入 `username` 探測一次（同一台同時只探測一次）。成功的答案也存進 DB（最後
    /// 一次成功的探測，`known_windows`）；失敗的不動它。
    /// The device's platform: from the cache while fresh, else probed once (concurrent callers share the probe). A
    /// successful answer is also stored in the DB (the last successful probe, `known_windows`); a failure leaves it.
    pub async fn platform(&self, state: &AppState, dev: Device, username: &str) -> platform::Platform {
        if let Some(p) = self.cached_platform(dev) {
            return p;
        }
        let lock = self.platform_locks.entry(dev.tunnel_id).or_default().clone();
        let _guard = lock.lock().await;
        if let Some(p) = self.cached_platform(dev) {
            return p;
        }
        let p = platform::probe(state, dev, username).await;
        if let Some(e) = &p.error {
            tracing::info!(tunnel_id = dev.tunnel_id, error = %e, "device keys: platform probe failed; assuming ~/.ssh/authorized_keys");
        } else {
            if p.windows {
                tracing::info!(tunnel_id = dev.tunnel_id, admins = ?p.admins, "device keys: Windows device; administrators use the shared admin key file");
            }
            if let Err(e) = db::device_keys::platform_remember(&state.db, dev.tunnel_id, p.windows).await {
                tracing::warn!(tunnel_id = dev.tunnel_id, error = %e, "device keys: could not store the platform");
            }
        }
        self.platforms.locked().insert(dev.tunnel_id, platform::Cached { platform: p.clone(), at: Instant::now() });
        p
    }

    /// 同 [`Self::platform`]，但探測失敗（那個帳號登不進去）就換下一個帳號再試：平台決定「哪些帳號共用一個檔」，一個帳號
    /// 登不進去不該讓整台被當成「不是 Windows」。全部失敗才回最後那次失敗的結果。
    /// As [`Self::platform`], but a failed probe (that account cannot log in) is tried again through the next account:
    /// the platform decides which accounts share a file, and one account that cannot log in must not make the whole
    /// device count as "not Windows". Only when all fail is the last failed answer returned.
    pub async fn platform_via(&self, state: &AppState, dev: Device, usernames: &[String]) -> platform::Platform {
        // 快取裡是「探測失敗」的答案時不拿來用：那是別的帳號、別的時候失敗的，現在給的第一個帳號也許登得進去。
        // A cached "probe failed" answer is not used: it failed through some other account at some other time, and the
        // first account given now may well get in.
        let mut last = match self.cached_platform(dev) {
            Some(p) if p.error.is_none() => return p,
            Some(p) => p,
            None => platform::Platform::not_windows(),
        };
        for username in usernames {
            // 只忘掉失敗的平台答案（每個帳號的檔案位置留著）。/ Forget only the failed platform answer (each account's
            // file location stays).
            self.platforms.locked().remove(&dev.tunnel_id);
            last = self.platform(state, dev, username).await;
            if last.error.is_none() {
                break;
            }
        }
        last
    }

    /// 這條通道的裝置最後一次成功的探測說它是 Windows（存在 DB，重開也記得；探測失敗不改它）。
    /// The last successful probe of this tunnel's device said Windows (kept in the DB across restarts; a failed probe
    /// never changes it).
    pub async fn known_windows(&self, state: &AppState, dev: Device) -> bool {
        // 讀不到就當成是：它只用來在探測失敗時擋住寫入，擋錯了只是晚一點寫，放錯了會寫進 sshd 不讀的檔。/ A failed read
        // counts as yes: it only holds writes back while the probe fails, and holding back wrongly only delays a write,
        // while letting through wrongly writes where sshd never reads.
        db::device_keys::platform_known(&state.db, dev.tunnel_id).await.map(|k| k.unwrap_or(false)).unwrap_or(true)
    }

    /// 這條通道的裝置從來沒有成功探測過（例如升級前就在的裝置）。/ This tunnel's device was never probed successfully
    /// (say a device from before the upgrade).
    pub async fn never_probed(&self, state: &AppState, dev: Device) -> bool {
        matches!(db::device_keys::platform_known(&state.db, dev.tunnel_id).await, Ok(None))
    }

    /// 這條通道後面可能換了一台機器（接受了新的 host key、忘掉了釘選）。呼叫的人要拿著這台的鎖（[`Self::lock_known`]），而且
    /// 在改釘選之前就拿：跑到一半的同步不能跨過這一刻。探到的平台、檔案位置、快照都不算了；安裝紀錄留著（可能還是同一台，
    /// 撤銷的金鑰要靠它們移除），但每個帳號都標成「還沒對過」，下一次同步逐一核對：新機器缺的裝上、舊的撤銷的照樣拿掉。
    /// The tunnel may now lead to another machine (a new host key accepted, the pin forgotten). The caller holds the
    /// device's lock ([`Self::lock_known`]), taken before the pin changes, so no sync straddles this moment. The probed
    /// platform, file locations and snapshots no longer hold; the install records stay (it may be the same machine, and
    /// revoked keys are removed through them), but every account is marked unsettled so the next sync checks each file
    /// against them: what a new machine lacks is installed, what was revoked is still removed.
    pub async fn machine_changed(&self, state: &AppState, dev: Device) {
        self.forget_tunnel(dev);
        // 池裡現成的連線是跟舊的 host key 握手的：退休，下次重新握手、重新釘選（不然機器的身分會一直停在舊的）。
        // Pooled connections shook hands with the old host key: retired, so the next use shakes hands and pins afresh
        // (otherwise the machine's identity would stay the old one).
        state.pool.machine_changed(dev.tunnel_id);
        let settle = async {
            db::device_keys::platform_forget(&state.db, dev.tunnel_id).await?;
            let (installed, stranded) = db::device_keys::installed_and_stranded(&state.db, dev.tunnel_id).await?;
            let logins = db::tunnels::usernames_for_tunnel(&state.db, dev.tunnel_id).await?;
            let accounts: BTreeSet<String> = installed.into_iter().map(|i| i.username).chain(stranded.into_iter().map(|s| s.username)).chain(logins.into_iter().map(|u| u.username)).collect();
            let names: Vec<&str> = accounts.iter().map(String::as_str).collect();
            db::device_keys::sync_unsettled(&state.db, dev.tunnel_id, &names, true).await
        };
        if let Err(e) = settle.await {
            tracing::warn!(tunnel_id = dev.tunnel_id, error = %e, "device keys: could not mark a possibly replaced machine for a full check");
        }
        self.kick(dev.tunnel_id);
    }

    /// 這個程序看過這台的平台嗎（成功或失敗、新或舊）。/ Has this process looked at this device's platform at all
    /// (success or failure, fresh or not)?
    pub fn looked_at(&self, dev: Device) -> bool {
        self.platforms.locked().contains_key(&dev.tunnel_id)
    }

    /// 不連裝置：快取裡（還新的）平台。/ The cached platform, if still fresh; never dials the device.
    pub fn cached_platform(&self, dev: Device) -> Option<platform::Platform> {
        self.platforms.locked().get(&dev.tunnel_id).filter(|c| c.fresh(Instant::now())).map(|c| c.platform.clone())
    }

    /// 「立即同步」、通道刪掉：下次重新探測（平台與每個帳號的檔案）。/ "Sync now", or the tunnel is gone: forget the
    /// platform and the files so the next open re-probes.
    pub fn forget_platform(&self, dev: Device) {
        self.platforms.locked().remove(&dev.tunnel_id);
        self.files.locked().retain(|(t, _), _| *t != dev.tunnel_id);
    }

    /// 通道刪掉了：它在記憶體裡的一切都不要了（快照、平台、檔案位置、重試）。/ The tunnel is gone: drop everything kept in
    /// memory for it (snapshots, platform, file locations, retries).
    pub fn forget_tunnel(&self, dev: Device) {
        self.forget_platform(dev);
        self.snapshots.locked().retain(|(t, _), _| *t != dev.tunnel_id);
        self.retry_at.locked().retain(|(t, _), _| *t != dev.tunnel_id);
        self.forced_at.locked().remove(&dev.tunnel_id);
    }

    /// 這個帳號的 authorized_keys 是哪個檔（見 [`locate`]）。`may_probe` = 呼叫者拿著這台裝置的鎖（寫入路徑），好幾個
    /// 候選都有 Telepy 的金鑰時可以登入試；否則憑之前知道的挑一個、不記住。找不出來（不能跑 shell、斷線……）就用之前找到的，沒有 = None，
    /// 呼叫者用預設。
    /// Which file holds this account's authorized keys (see [`locate`]). `may_probe` = the caller holds the device's
    /// lock (the write path), so an ambiguous case may be settled by a login; otherwise one is picked by what was known
    /// before, and not remembered. When it cannot be found out (no shell, the connection went …) it is the one found before, None
    /// without one: the caller uses the default.
    pub async fn keys_file(&self, state: &AppState, dev: Device, username: &str, may_probe: bool) -> Option<locate::Located> {
        let (tunnel_id, reverse_port) = (dev.tunnel_id, dev.port);
        let key = (tunnel_id, username.to_string());
        let remembered = self.files.locked().get(&key).cloned();
        // 只有寫的人照記得的答案。讀的每次都看有哪些檔：多了一個，就不能再說這個檔裡沒有的裝置上也沒有。
        // Only writers go by the remembered answer. A read looks at which files there are each time: with one more there, what isn't
        // in this file can no longer be said not to be on the device.
        if let Some((found, _)) = remembered.as_ref().filter(|(_, at)| may_probe && at.elapsed() < platform::TTL) {
            return Some(found.clone());
        }
        let looked = Instant::now();
        let cands = match locate::candidates(state, dev, username).await {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(reverse_port, account = username, error = %e, "device keys: could not locate authorized_keys; using the one found before, else the default");
                return remembered.map(|(found, _)| locate::Located { no_other: None, ..found });
            }
        };
        // (哪個檔, 有沒有證據)。/ (Which file, whether there is evidence for it).
        let likeliest = |holders: &[String]| (holders.first().cloned().unwrap_or_default(), false);
        let (path, shown) = match locate::choose(&cands.files)? {
            locate::Choice::Held(path) => (path, true),
            locate::Choice::Fallback(path) => (path, false),
            locate::Choice::Ambiguous(holders) if may_probe => match locate::probe(state, dev, username, &holders).await {
                Ok(Some(p)) => {
                    tracing::info!(reverse_port, account = username, file = %p, candidates = ?holders, "device keys: several files hold Telepy's key; a login showed which one the server reads");
                    (p, true)
                }
                Ok(None) => likeliest(&holders),
                Err(e) => {
                    tracing::warn!(reverse_port, account = username, error = %e, "device keys: could not test which authorized_keys the server reads");
                    likeliest(&holders)
                }
            },
            // 沒拿鎖：之前的答案（就算快取過期），再不然最近一次裝金鑰的那個檔（紀錄裡有，重開也還在），還在候選裡就沿用，但不重新
            // 記住，寫入的時候再試一次登入；都沒有就先用第一個。
            // Not locked: the earlier answer (even if expired), else the file a key was last installed in (the records have it, after
            // a restart too), while it is still a holder, but not remembered anew, so the next write tests a login again; else the
            // first holder.
            locate::Choice::Ambiguous(holders) => {
                let records = db::device_keys::installed_for_tunnel(&state.db, tunnel_id).await.unwrap_or_default();
                let last = records.into_iter().filter(|i| i.username == username).filter_map(|i| i.file).next_back();
                let before = remembered.map(|(found, _)| found.path);
                before.into_iter().chain(last).find(|path| holders.contains(path)).map_or_else(|| likeliest(&holders), |path| (path, false))
            }
        };
        let found = locate::Located { path, no_other: (shown && cands.only_one()).then_some(looked) };
        // 看的人不記：接下來寫哪個檔，不因為有人看過而改變。/ A read doesn't keep it: that somebody looked changes nothing about
        // which file is written next.
        if shown && may_probe {
            self.files.locked().insert(key, (found.clone(), Instant::now()));
        }
        Some(found)
    }
}

/// 應該裝在某帳號上的一把金鑰。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredKey {
    pub bare: String,
    pub fingerprint: String,
    pub comment: String,
    pub user_key_id: i64,
    pub user_id: i64,
}

/// OS 帳號 → (bare → 金鑰)。
pub type Desired = BTreeMap<String, BTreeMap<String, DesiredKey>>;

/// 由清單（含金鑰群組授予來的列）+ 每位擁有者允許的帳號（∩ 這一列選定的帳號）算出「應該在」的狀態。
/// 選定的帳號只是縮小範圍：`allowed_usernames` 仍是上限，選到不被允許的帳號就當沒選（之後權限放寬才生效）。
/// 同一把金鑰有好幾列（直接 + 群組）時取聯集。
/// Desired state from the list (including entries from key group grants) × each owner's allowed accounts ∩ the
/// entry's chosen accounts. The choice only narrows: `allowed_usernames` stays the ceiling, and a chosen account
/// outside it is simply not used (until access widens). Several entries for one key add up.
pub async fn desired(db: &db::Db, tunnel: &Tunnel) -> sqlx::Result<Desired> {
    let entries = db::device_keys::effective_entries_for_tunnel(db, tunnel.id).await?;
    let mut allowed: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let mut out = Desired::new();
    for e in entries {
        // 到期的金鑰不該在裝置上：從期望狀態拿掉，同步就會把它移除。/ Expired keys drop out, so sync removes them.
        if db::keys::is_expired(e.expires_at.as_deref()) {
            continue;
        }
        // 擁有者的帳號停用了：同樣拿掉（清單留著，重新啟用就裝回去）；手動加的行 Telepy 不管。
        // The owner's account is disabled: drop it too (the list stays, so re-enabling puts it back).
        if !e.owner_active {
            continue;
        }
        let Some(parsed) = parse_public_key(&e.key) else { continue };
        if let std::collections::hash_map::Entry::Vacant(slot) = allowed.entry(e.user_id) {
            let names = permissions::allowed_usernames(db, e.user_id, tunnel).await?.into_iter().map(|u| (u.id, u.username)).collect();
            slot.insert(names);
        }
        for (id, os_user) in allowed.get(&e.user_id).into_iter().flatten() {
            if !e.covers(*id, os_user) {
                continue;
            }
            out.entry(os_user.clone()).or_default().insert(
                parsed.bare.clone(),
                DesiredKey {
                    bare: parsed.bare.clone(),
                    fingerprint: parsed.fingerprint.clone(),
                    comment: managed_comment(&e.owner_username, &e.name),
                    user_key_id: e.user_key_id,
                    user_id: e.user_id,
                },
            );
        }
    }
    Ok(out)
}

/// 某帳號要做的事。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AccountDiff {
    pub to_add: Vec<String>,
    pub to_remove: Vec<String>,
}

impl AccountDiff {
    pub fn is_empty(&self) -> bool {
        self.to_add.is_empty() && self.to_remove.is_empty()
    }
}

/// 每個 OS 帳號：應該在但還沒裝的、裝過但不該在的。
pub fn diff(desired: &Desired, installed: &[Installed]) -> BTreeMap<String, AccountDiff> {
    let mut have: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for i in installed {
        have.entry(i.username.as_str()).or_default().insert(i.key_bare.as_str());
    }
    let accounts: BTreeSet<&str> = desired.keys().map(String::as_str).chain(have.keys().copied()).collect();
    accounts
        .into_iter()
        .map(|acct| {
            let want = desired.get(acct);
            let got = have.get(acct);
            let to_add = want.map(|w| w.keys().filter(|b| !got.is_some_and(|g| g.contains(b.as_str()))).cloned().collect()).unwrap_or_default();
            let to_remove = got.map(|g| g.iter().filter(|b| !want.is_some_and(|w| w.contains_key(**b))).map(|b| b.to_string()).collect()).unwrap_or_default();
            (acct.to_string(), AccountDiff { to_add, to_remove })
        })
        .collect()
}

/// 這一輪該同步的帳號：有差異，或檔案與紀錄還沒對過（`unsettled`）；失敗過的要等過了重試時間（`ready`）。`force` = 全部。
/// The accounts due this round: a difference, or a file and records that are not settled (`unsettled`); one that
/// failed waits until its retry time has passed (`ready`). `force` = all of them.
pub fn due_accounts(diffs: &BTreeMap<String, AccountDiff>, unsettled: &BTreeSet<String>, force: bool, ready: impl Fn(&str) -> bool) -> Vec<String> {
    diffs.iter().filter(|(acct, d)| force || ((!d.is_empty() || unsettled.contains(*acct)) && ready(acct))).map(|(acct, _)| acct.clone()).collect()
}

/// 把該同步的帳號分成檔案單位：每個帳號帶上跟它共用同一個檔的帳號（從 `names` 裡找，它們自己不一定到期），每個帳號只出現
/// 在一個單位裡。不是 Windows 管理員的帳號自己一個單位。
/// Group the due accounts into file units: each account with the accounts that share its file (found among `names`;
/// they need not be due themselves), every account in one unit only. An account that is not a Windows administrator
/// is a unit of its own.
pub fn file_units<'a>(platform: &platform::Platform, due: &[String], names: impl IntoIterator<Item = &'a String> + Clone) -> Vec<Vec<String>> {
    let mut units: Vec<Vec<String>> = Vec::new();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    for acct in due {
        if !placed.insert(acct.clone()) {
            continue;
        }
        let mut unit = vec![acct.clone()];
        for mate in platform.file_mates(acct, names.clone()) {
            if placed.insert(mate.clone()) {
                unit.push(mate);
            }
        }
        units.push(unit);
    }
    units
}

/// Telepy 登入這台裝置會用的金鑰：這條隧道自己的那把。/ The key Telepy logs in with: the tunnel's own.
pub async fn service_bares(state: &AppState, tunnel_id: i64) -> anyhow::Result<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    if let Some(line) = tunnel_keys::public_line(state, tunnel_id).await? {
        set.insert(tunnel_keys::bare(&line));
    }
    Ok(set)
}

/// 每一條通道的服務金鑰（bare）：手動移除一律不動它們（#734）——同一台機器上另一條通道的服務金鑰被移掉、之後又被「還原」，
/// 會在那條通道刪除後把它裝回去。/ Every tunnel's service key (bare): a manual removal never touches them (#734) — another
/// tunnel's service key on the same machine, removed and later "restored", would come back after that tunnel's delete.
pub async fn all_service_bares(state: &AppState) -> anyhow::Result<BTreeSet<String>> {
    Ok(db::tunnel_keys::all_public_keys(&state.db).await?.into_iter().map(|(_, line)| tunnel_keys::bare(&line)).collect())
}

/// 這條隧道自己的金鑰，當成要裝到每個登入帳號的 wanted。/ The tunnel's own key as a wanted entry for every login account.
async fn own_wanted(state: &AppState, tunnel_id: i64) -> anyhow::Result<WantedKey> {
    let line = tunnel_keys::ensure(state, tunnel_id).await?;
    Ok(WantedKey { bare: tunnel_keys::bare(&line), comment: tunnel_keys::comment(tunnel_id) })
}

pub fn online(state: &AppState, reverse_port: i64) -> bool {
    state.status.online(reverse_port)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    Offline,
    /// 這條通道正在刪除：什麼都不寫（見 [`sync_tunnel`]）。/ The tunnel is being deleted: nothing is written.
    Deleting,
    Done { changed: bool, errors: usize },
}

/// 還沒釘選任何 host key 的通道，拿鎖之前先登入一次（不碰任何檔）：第一次登入就會釘選，機器在拿鎖之前就認出來了——不然
/// 要到開檔時才認出，那時拿的已經是錯的鎖（[`DeviceLock::still_holds`] 會擋下，但每條新通道的第一次同步都會白跑）。盡力而為。
/// A tunnel with no pinned host key logs in once before the lock is taken (touching no file): the first login pins, so
/// the machine is known before locking — otherwise it would only be known once a file is open, under the wrong lock
/// ([`DeviceLock::still_holds`] stops that, but every new tunnel's first sync would be wasted). Best effort.
async fn identify(state: &AppState, tunnel_id: i64, told: &Told) {
    if !db::host_keys::pinned_lines(&state.db, tunnel_id).await.unwrap_or_default().is_empty() {
        return;
    }
    let Ok(Some(t)) = db::tunnels::by_id(&state.db, tunnel_id).await else { return };
    if !online(state, t.reverse_port) {
        return;
    }
    // 一個帳號登不進去就換下一個：哪一個登得進去都會釘選。/ One account that cannot log in → the next: whichever gets in
    // pins.
    for account in db::tunnels::usernames_for_tunnel(&state.db, tunnel_id).await.unwrap_or_default() {
        told.say(&json!({ "step": "login", "account": account.username }));
        match tokio::time::timeout(CLEANUP_STEP, state.pool.session_channel(state, crate::ports::Device::of(&t), &account.username)).await {
            Ok(Ok(_)) => return,
            // 這個 port 換了主人：別的帳號也一樣，不再試。/ The port changed hands: no other account either.
            Ok(Err(e)) if crate::ssh::pool::superseded(&e) => return,
            Ok(Err(e)) => tracing::debug!(tunnel_id, account = %account.username, error = %format!("{e:#}"), "device keys: could not log in to recognise the machine before locking"),
            Err(_) => tracing::debug!(tunnel_id, account = %account.username, "device keys: no answer while logging in to recognise the machine"),
        }
    }
}

/// 這條通道後面是哪台機器（鎖的名字）：它的 host key（釘選的，加上加入時送來、還沒證實的）裡排最前面的那把；都沒有就是
/// 通道自己。沒證實的也算：只拿來排隊，算錯了只是多等一下，而同一台機器的新通道從第一次同步就排在同一把鎖後面。純函式在
/// [`machine_key_of`]。/ Which machine this tunnel leads to (the lock's name): the first of its host keys (pinned, plus the
/// unverified ones a join sent); with none, the tunnel itself. Unverified keys count too: they only order writers, a
/// wrong one only makes something wait, and a new tunnel to a known machine queues on its lock from its first sync.
/// Pure part: [`machine_key_of`].
pub async fn machine_key(state: &AppState, tunnel_id: i64) -> anyhow::Result<String> {
    let mut lines = db::host_keys::pinned_lines(&state.db, tunnel_id).await?;
    lines.extend(db::host_keys::unverified_lines(&state.db, tunnel_id).await?);
    Ok(machine_key_of(tunnel_id, &lines))
}

pub fn machine_key_of(tunnel_id: i64, pinned: &[String]) -> String {
    match pinned.iter().map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).min() {
        Some(k) if !k.is_empty() => format!("host {k}"),
        _ => format!("tunnel {tunnel_id}"),
    }
}

/// 拿一把鎖；在別人手上就先說一聲在等（`turn`）。/ Takes a lock; when somebody else has it, says first that it waits (`turn`).
async fn take(lock: Arc<tokio::sync::Mutex<()>>, told: &Told) -> tokio::sync::OwnedMutexGuard<()> {
    if let Ok(guard) = lock.clone().try_lock_owned() {
        return guard;
    }
    told.say(&json!({ "step": "turn" }));
    lock.lock_owned().await
}

/// 同步一台裝置。`force` = 每個相關帳號都重讀檔案（手動「立即同步」）；否則只處理有待辦的帳號。
pub async fn sync_tunnel(state: &AppState, tunnel_id: i64, force: bool) -> anyhow::Result<SyncOutcome> {
    sync_telling(state, tunnel_id, force, &Told::default()).await
}

/// [`sync_tunnel`]，邊做邊說：用哪個帳號登入來認出是哪台機器（`login`，第一次才要）、在等別人（`turn`）、看這台是什麼系統（`system`）、輪到哪幾個
/// 帳號的檔、是第幾個（`write`；一樣的檔不會真的寫）。誰聽得到帳號的名字，由呼叫的人決定。
/// [`sync_tunnel`], saying what it does meanwhile: the account it signs in as to recognise the machine (`login`, only the first time), waiting for
/// somebody else (`turn`), seeing what system this is (`system`), whose file it is at and which one that is (`write`; one that is right already is
/// not written). Who may hear the accounts' names is for the caller to say.
pub async fn sync_telling(state: &AppState, tunnel_id: i64, force: bool, told: &Told) -> anyhow::Result<SyncOutcome> {
    let held = state.device_keys.lock_device_telling(state, tunnel_id, told).await?;
    let tunnel = db::tunnels::by_id(&state.db, tunnel_id).await?;
    // 正在刪除的通道不再寫金鑰（拿到鎖之後才看：排在鎖後面的同步也要擋到）。刪除的清理（`forget_tunnel`）放掉鎖之後，通道
    // 那一列還要等服務停下來才刪；這段時間裡一次同步會照金鑰群組的授權（不在被清掉的表裡）把金鑰和服務金鑰裝回去，刪除卻
    // 報「清好了」，裝回去的再也沒人管（#661 後續）。刪除沒做完就結束時同步照常恢復。被擋下的
    // 強制同步不算用掉節流。
    // A tunnel being deleted gets no key writes (checked once the lock is held, so a sync queued behind the lock is
    // stopped too). After the delete's cleanup (`forget_tunnel`) lets go of the lock, the tunnel's row stays until the
    // service has stopped; a sync in that window put keys and the service key back from key group grants (which are
    // not in the cleared tables), while the delete reported them cleaned and nothing managed them afterwards. A delete
    // that ends without finishing lets syncs resume. A forced sync turned away here does not
    // use up the throttle.
    if tunnel.as_ref().and_then(operation::changing) == Some(Kind::Delete) {
        return Ok(SyncOutcome::Deleting);
    }
    let force = force && {
        let mut forced = state.device_keys.forced_at.locked();
        let now = Instant::now();
        let due = forced.get(&tunnel_id).is_none_or(|t| now.duration_since(*t) >= FORCE_INTERVAL);
        if due {
            forced.insert(tunnel_id, now);
        }
        due
    };
    let Some(tunnel) = tunnel else {
        db::device_keys::delete_tunnel(&state.db, tunnel_id).await?;
        return Ok(SyncOutcome::Done { changed: false, errors: 0 });
    };
    if force {
        // 重新探測平台（管理員群組可能變了）。/ Re-probe the platform (the admin group may have changed).
        state.device_keys.forget_platform(Device::of(&tunnel));
    }
    let desired = desired(&state.db, &tunnel).await?;
    let mut installed = db::device_keys::installed_for_tunnel(&state.db, tunnel.id).await?;
    let mut diffs = diff(&desired, &installed);
    // 隧道自己的服務金鑰要在每個登入帳號裡；還沒裝的帳號也是待辦。
    // The tunnel's own key belongs in every login account; accounts without it are to-do.
    let own = own_wanted(state, tunnel.id).await?;
    let key_accounts: HashMap<String, db::tunnel_keys::KeyAccount> = db::tunnel_keys::accounts(&state.db, tunnel.id).await?.into_iter().map(|a| (a.username.clone(), a)).collect();
    let mut logins: BTreeSet<String> = BTreeSet::new();
    for u in db::tunnels::usernames_for_tunnel(&state.db, tunnel.id).await? {
        logins.insert(u.username.clone());
        let d = diffs.entry(u.username.clone()).or_default();
        match key_accounts.get(&u.username) {
            None => d.to_add.push(own.bare.clone()),
            Some(a) if a.installed_at.is_none() => d.to_add.push(own.bare.clone()),
            Some(_) => {}
        }
    }
    // 自己檔裡還留著金鑰要清的帳號，就算已經不是登入帳號、清單上也沒有它，也還是這台的帳號：不然清理失敗一次就再也不會
    // 重試，之後降級時那份又生效（#661 後續）。/ An account with keys still to clean from its own file stays one of this
    // device's accounts, even when it is no longer a login account and nothing lists it: otherwise one failed cleanup
    // is never retried and the copy counts again after a later demotion (#661 follow-up).
    let stranded = db::device_keys::stranded_for_tunnel(&state.db, tunnel.id).await?;
    for s in stranded.iter().filter(|s| !platform::is_admin_file(&s.file)) {
        diffs.entry(s.username.clone()).or_default();
    }
    // 不再有任何金鑰的帳號：清掉它的同步狀態（還沒對過的留著）。還沒對過的帳號記下來（見下面「該做的」）。等平台判斷而延後的
    // 帳號也記下來：探測恢復後要再同步一次，錯誤訊息才會消失。
    // Forget the status of accounts with nothing to manage (an unsettled one stays); remember the unsettled ones, and
    // the ones held back for the platform: once the probe works they are synced again, which clears their message.
    let mut unsettled: BTreeSet<String> = BTreeSet::new();
    let mut held_before: BTreeSet<String> = BTreeSet::new();
    for s in db::device_keys::sync_for_tunnel(&state.db, tunnel.id).await? {
        if s.error.as_deref().is_some_and(|e| e.starts_with(HELD_FOR_PLATFORM)) {
            held_before.insert(s.username.clone());
        }
        // 還在這台的帳號（有要裝的、有紀錄，或是登入帳號）才留著「還沒對過」。帳號已經不是這條通道的、名下也沒有任何紀錄：
        // Telepy 在那裡沒有東西可管了，連標記一起清掉，不會對一個不存在的帳號一直試。
        // "Unsettled" is kept only for an account still on this device (something wanted, something recorded, or a
        // login account). One that is no longer the tunnel's and has no record at all leaves Telepy nothing to manage
        // there, so its status goes with the marker instead of being tried for ever.
        if !diffs.contains_key(&s.username) {
            db::device_keys::sync_delete(&state.db, tunnel.id, &s.username).await?;
        } else if s.unsettled {
            unsettled.insert(s.username);
        }
    }
    // 該做的帳號：有差異，或檔案與紀錄還沒對過——上次同步動了紀錄之後沒有做完（寫檔回報錯誤、中途被打斷）。之後清單又被
    // 改回原樣時差異會變成空的，但裝置上的檔案與紀錄不一定對得上（檔案可能其實寫進去了），只看差異就永遠不會再去核對。
    // 單純登不進去、讀不到（什麼都還沒動）不算：那種失敗照舊只在有差異時重試，不會對一個登不進去的帳號沒完沒了地試。
    // The accounts that are due: a difference, or a file and records that are not settled — the last sync touched the
    // records and did not finish (the write reported an error, or it was cut half way). The list may be changed back
    // afterwards so that the difference is empty again while the file on the device and the records need not agree
    // (the write may have gone through), and judging by the difference alone would never look again. A plain failure
    // to log in or read (nothing touched yet) does not count: that is retried only while there is a difference, as
    // before, so an account that cannot be logged in to is not tried for ever.
    let now = Instant::now();
    let mut due = due_accounts(&diffs, &unsettled, force, |acct| state.device_keys.retry_at.locked().get(&(tunnel.id, acct.to_string())).is_none_or(|t| *t <= now));
    // 寫在 Windows 共用管理員檔的紀錄：帳號可能已經不是管理員（清單沒變，差異看不出來），所以有這種紀錄時照樣看一下平台
    // （有快取，一小時探一次）。留在檔裡的金鑰也是待辦。
    // Records in a Windows shared administrators file: the account may have stopped being an administrator (the list
    // did not change, so no difference shows it), so with such records the platform is looked at anyway (cached,
    // probed hourly). Stranded keys are work to do too.
    let ready = |acct: &str| state.device_keys.retry_at.locked().get(&(tunnel.id, acct.to_string())).is_none_or(|t| *t <= now);
    // 已知是 Windows 的裝置上、寫在帳號自己檔裡的紀錄也一樣：帳號可能升成了管理員（之後 sshd 只讀共用檔，自己檔裡那份
    // 降級時又會生效）。/ So are records in an account's own file on a device known to be Windows: the account may have
    // become an administrator (sshd then reads only the shared file, and the own file's copy would count again after a
    // later demotion).
    // 從來沒有成功探測過的（升級前就在的裝置）也一樣看一下：不然沒有差異時永遠不會有第一筆，之後的升級也看不出來。
    // So is a device never probed successfully (one from before the upgrade): otherwise, with no difference, it never
    // gets a first answer and a later promotion could not be told.
    // 一個程序只試一次（探測一直失敗的只能用 SFTP 的裝置不會每幾分鐘就被登入一次）。/ Once per process (an SFTP-only
    // device whose probe always fails is not logged into every few minutes).
    let first_look = !state.device_keys.looked_at(Device::of(&tunnel)) && state.device_keys.never_probed(state, Device::of(&tunnel)).await;
    // 「這台是 Windows」只看最後一次成功的探測；「從沒探測成功過」只是要去看一下，不是跡象。/ "This device is Windows"
    // comes from the last successful probe only; "never probed" is a reason to look, not a sign.
    let windows_seen = state.device_keys.known_windows(state, Device::of(&tunnel)).await;
    let in_admin_file = installed.iter().any(|i| i.file.as_deref().is_some_and(platform::is_admin_file) || ((windows_seen || first_look) && i.file.is_some())) && state.device_keys.cached_platform(Device::of(&tunnel)).is_none();
    // 記這一欄之前寫的紀錄（file 是 NULL）：照樣同步一次，把檔案記下來（之後降級才認得出來）。/ Records written before the
    // file was recorded: synced once anyway so the file gets recorded (a later demotion can then be told).
    for i in installed.iter().filter(|i| i.file.is_none()) {
        if !due.contains(&i.username) && ready(&i.username) {
            due.push(i.username.clone());
        }
    }
    let probe_failed = state.device_keys.cached_platform(Device::of(&tunnel)).is_some_and(|p| p.error.is_some());
    if due.is_empty() && ((!in_admin_file && stranded.is_empty() && held_before.is_empty()) || probe_failed) {
        return Ok(SyncOutcome::Done { changed: false, errors: 0 });
    }
    if !online(state, tunnel.reverse_port) {
        return Ok(SyncOutcome::Offline);
    }
    // 現在就試：上次的失敗從這裡起不算數（[`DeviceKeys::waits_to_retry`]），又失敗了下面會再記。/ They are tried now: the last failure
    // counts no more from here on ([`DeviceKeys::waits_to_retry`]); one that fails again is noted again below.
    state.device_keys.retry_at.locked().retain(|(t, account), _| *t != tunnel.id || !due.contains(account));
    // 同步的單位是「檔案」，不是帳號：Windows 上本機 Administrators 的成員共用同一個 `administrators_authorized_keys`，
    // 它們一次讀、一次寫、一起更新紀錄（[`sync_unit`]）。各自同步的話，一個帳號不再需要某把金鑰會把另一個帳號還要的那行刪掉，
    // 而且兩個帳號之間只要有一個失敗，就會留下「檔案裡有、沒有任何紀錄」（Telepy 再也移不掉）或「有紀錄、檔案裡沒有」的金鑰。
    // 平台只問一次，分組和開檔用同一份答案。
    // The unit of a sync is the file, not the account: on Windows the members of the local Administrators group share
    // one `administrators_authorized_keys`, so they are read once, written once and recorded together ([`sync_unit`]).
    // Synced one by one, an account no longer needing a key removed the line another still wanted, and a failure
    // between two of them left keys in the file with no record at all (which Telepy can never remove) or recorded but
    // absent. The platform is asked once; grouping and opening the file use that one answer.
    // 探測先用到期的帳號，都不行再用這台其他已知的帳號：到期的那個剛好登不進去時，另一個管理員帳號仍然能回答「誰共用這個檔」，
    // 也能代它把檔案改好。
    // The probe goes through the due accounts first and then the device's other known accounts: when the due one happens
    // to be the one that cannot log in, another administrator account can still answer "who shares this file" — and fix
    // the file in its place.
    let candidates: Vec<String> = due.iter().chain(diffs.keys().filter(|a| !due.contains(a))).cloned().collect();
    told.say(&json!({ "step": "system" }));
    let platform = state.device_keys.platform_via(state, Device::of(&tunnel), &candidates).await;
    // 紀錄寫的檔，不是帳號現在讀的那種（管理員卻記在自己的檔、一般帳號卻記在共用管理員檔＝升級或降級了）：這個帳號要同步。
    // 搬家本身在 [`sync_unit`] 做——開到的檔跟紀錄的不同，紀錄就留在原路徑（#734）。只在確定是 Windows（探測成功）時判斷。
    // A record in a kind of file the account no longer reads (an administrator recorded in its own file, a plain account
    // in the shared administrators file = a promotion or demotion): the account is due. The move itself happens in
    // [`sync_unit`] — a record whose file differs from the one opened stays at its own path (#734). Judged only when the
    // probe succeeded.
    let mut stranded = stranded;
    if platform.windows && platform.error.is_none() {
        // 升降級是探測就看得出來的（不必開檔）：紀錄先留在原路徑，帳號開不了檔（例如降級後登不進去）也照樣交給開得了那個
        // 檔的帳號清——不然共用檔裡那行要等那個帳號登得進去才清得到。/ A promotion or demotion shows in the probe (no file
        // needs opening): the records stay at their own path first, so even when the account cannot open a file (say it
        // cannot log in after a demotion) an account that can open that file cleans it — otherwise the shared file's line
        // would wait until that very account could log in.
        let moved: Vec<&Installed> = installed.iter().filter(|i| i.file.as_deref().is_some_and(|f| platform::is_admin_file(f) != platform.is_admin(&i.username))).collect();
        if !moved.is_empty() {
            let accounts: BTreeSet<String> = moved.iter().map(|i| i.username.clone()).collect();
            db::device_keys::strand(&state.db, tunnel.id, &moved).await?;
            tracing::info!(tunnel_id = tunnel.id, accounts = ?accounts, "device keys: accounts promoted or demoted; their records stay at their own path");
            installed = db::device_keys::installed_for_tunnel(&state.db, tunnel.id).await?;
            stranded = db::device_keys::stranded_for_tunnel(&state.db, tunnel.id).await?;
            for a in accounts.into_iter().filter(|a| ready(a)) {
                if !due.contains(&a) {
                    due.push(a);
                }
            }
        }
        // 留在管理員檔的金鑰要有一個管理員帳號去清（還在等重試的不算）；留在管理員自己檔裡的，由那個管理員清
        // （[`own_file_tidy`]）。一般帳號留在別的路徑的（例如家目錄搬了）不強制同步：開到的檔就是那條路徑時才清得到。
        // Keys stranded in the administrators file need an administrator account to clean them (not one still waiting to
        // retry); those stranded in an administrator's own file are cleaned by that administrator ([`own_file_tidy`]). A
        // plain account's lines left at another path (say a moved home) do not force a sync: they are cleaned only when
        // the file opened is that path.
        // 只看現在這個共用檔的路徑：搬走的舊路徑沒有單位開得到，只留給刪除時報告（不然每一輪都白跑一次）。/ Only this
        // shared file's current path: an old path no unit can open is only reported on a delete (otherwise every round
        // would run for nothing).
        // 現在的共用檔：還是管理員的帳號的紀錄記的路徑（上次實際開到的、照裝置的寫法），沒有就用平台給的；比對照
        // [`platform::same_file`]。/ The shared file now: the path recorded for an account still an administrator (what was
        // actually opened last, as the device writes it), else the one the platform gives; compared by
        // [`platform::same_file`].
        let shared_now: Option<String> = installed.iter().filter(|i| platform.is_admin(&i.username)).find_map(|i| i.file.clone().filter(|f| platform::is_admin_file(f))).or_else(|| platform.program_data.as_deref().map(|pd| format!("{pd}/{}", platform::ADMIN_FILE)));
        if stranded.iter().any(|s| platform::is_admin_file(&s.file) && shared_now.as_deref().is_some_and(|n| platform::same_file(n, &s.file))) {
            if let Some(admin) = diffs.keys().find(|a| platform.is_admin(a) && ready(a)) {
                if !due.contains(admin) {
                    due.push(admin.clone());
                }
            }
        }
        for s in stranded.iter().filter(|s| !platform::is_admin_file(&s.file) && platform.is_admin(&s.username)) {
            if diffs.contains_key(&s.username) && ready(&s.username) && !due.contains(&s.username) {
                due.push(s.username.clone());
            }
        }
    }
    let mut held_now = 0usize;
    if platform.error.is_none() {
        // 探測恢復了：之前延後的帳號再同步一次（成功就清掉它的訊息）。/ The probe works again: accounts held back before
        // are synced once more (success clears their message).
        for a in held_before.iter().filter(|a| diffs.contains_key(*a)) {
            if !due.contains(a) {
                due.push(a.clone());
            }
        }
    } else {
        // 探測失敗（當成不是 Windows）：照「不是 Windows」去寫會寫錯檔，還會把紀錄的檔案改掉，之後升降級就認不出來了。這台有
        // Windows 的跡象時（探測說過是 Windows、有紀錄在共用管理員檔、有留在檔裡的金鑰），每個帳號這輪都不動——分不出誰是
        // 管理員，第一次裝的、檔案還沒記下的也一樣會裝錯地方（#661 後續）；面板上看得到原因。沒有任何跡象的（只能用 SFTP 的
        // 裝置探測一直失敗）照舊同步：延後就永遠不同步了。
        // The probe failed (counted as not Windows): writing as "not Windows" would hit the wrong file and re-point the
        // records, so a later promotion or demotion could no longer be told. When the device shows signs of Windows (a
        // probe once said so, records sit in the shared administrators file, keys are stranded), no account is synced this
        // round — who is an administrator cannot be told, and a first install or a record whose file is not known yet
        // would land in the wrong place just the same (#661 follow-up); the panel shows why. With no sign at all (an
        // SFTP-only device whose probe always fails) the sync goes on as before: putting it off would mean never.
        let signs = windows_seen || shared_file_signs(&installed, &stranded);
        let held: BTreeSet<String> = if signs {
            due.iter().cloned().collect()
        } else {
            installed.iter().filter(|i| i.file.as_deref().is_some_and(platform::is_admin_file)).map(|i| i.username.clone()).collect()
        };
        let why = format!("{HELD_FOR_PLATFORM}: {}", platform.error.as_deref().unwrap_or("the platform probe failed"));
        for a in due.iter().filter(|a| held.contains(*a)) {
            state.device_keys.retry_at.locked().insert((tunnel.id, a.clone()), now.plus(RETRY_AFTER));
            db::device_keys::sync_set(&state.db, tunnel.id, a, Some(&why)).await?;
            held_now = held_now.saturating_add(1);
        }
        due.retain(|a| !held.contains(a));
    }
    if due.is_empty() {
        // 延後的帳號算錯誤：面板要知道（通知照常發）。/ Held-back accounts count as errors: the panel must hear of it.
        if held_now > 0 {
            notify_sync(state, &tunnel).await;
        }
        return Ok(SyncOutcome::Done { changed: false, errors: held_now });
    }
    let units = file_units(&platform, &due, diffs.keys());
    let (mut changed, mut errors) = (false, 0usize);
    // 停用帳號的金鑰被移掉了：每條隧道記一筆（哪些帳號、誰的）。/ Keys of disabled accounts removed: one event per tunnel.
    let disabled = db::users::inactive_ids(&state.db).await?;
    let mut owner_removed: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    // 寫同步狀態失敗：先把已經發生的事記完（事件、通知），最後才回報。/ Writing a sync status failed: what already
    // happened is logged first (events, notifications), the error after.
    let mut status_error: Option<sqlx::Error> = None;
    let empty = BTreeMap::new();
    let protected: BTreeSet<String> = BTreeSet::from([own.bare.clone()]);
    for (n, unit) in (1usize..).zip(&units) {
        told.say(&json!({ "step": "write", "accounts": unit, "n": n, "of": units.len() }));
        let members: Vec<Member<'_>> = unit.iter().map(|acct| Member { account: acct, want: desired.get(acct).unwrap_or(&empty), installed: installed.iter().filter(|i| &i.username == acct).collect() }).collect();
        // 已經離開檔案的金鑰：就算後面整理紀錄失敗，也照樣算（事件要記，檔案也真的變了）。/ Keys that left the file:
        // they count even when tidying the records afterwards fails (the event is due, the file did change).
        let mut left: Vec<String> = Vec::new();
        let mut own_failed: Vec<String> = Vec::new();
        let mut own_broken: Vec<String> = Vec::new();
        let result = sync_unit(state, &tunnel, &platform, &members, &UnitKeys { own: &own, protected: &protected, stranded: &stranded, logins: &logins, held: &held }, (&mut left, &mut own_failed, &mut own_broken)).await;
        changed |= !left.is_empty();
        for m in &members {
            for i in m.installed.iter().filter(|i| left.contains(&i.key_bare)) {
                if let Some(uid) = i.user_id.filter(|u| disabled.contains(u)) {
                    owner_removed.entry(uid).or_default().insert(m.account.to_string());
                }
            }
        }
        match result {
            Ok(c) => {
                changed |= c;
                for m in &members {
                    state.device_keys.retry_at.locked().remove(&(tunnel.id, m.account.to_string()));
                    if let Err(e) = db::device_keys::sync_set(&state.db, tunnel.id, m.account, None).await {
                        status_error.get_or_insert(e);
                    }
                }
                // 自己的檔那一步失敗的帳號照一般的失敗等重試，不會每輪都重跑整個單位。/ An account whose own-file step
                // failed waits like any failure, so the whole unit is not run again every round.
                // 這段期間又被 kick（清單變了，例如撤銷）就不等：那次變更要馬上做。/ Not when the tunnel was kicked meanwhile
                // (the list changed, say a revocation): that change is due now.
                if !state.device_keys.dirty.locked().contains(&tunnel.id) {
                    for a in own_failed {
                        state.device_keys.retry_at.locked().insert((tunnel.id, a), now.plus(RETRY_AFTER));
                    }
                }
                // 自己的檔寫不進去（服務金鑰沒放上、舊的沒清掉）：帳號還沒對過，之後照樣再做（#734）。/ The own file could
                // not be written (the service key not placed, old lines not cleaned): the account stays unsettled and is
                // done again later (#734).
                let broken: Vec<&str> = own_broken.iter().map(String::as_str).collect();
                if !broken.is_empty() {
                    if let Err(e) = db::device_keys::sync_unsettled(&state.db, tunnel.id, &broken, true).await {
                        status_error.get_or_insert(e);
                    }
                }
            }
            Err(e) => {
                let msg = format!("{e:#}");
                for m in &members {
                    errors = errors.saturating_add(1);
                    tracing::warn!(tunnel_id = tunnel.id, account = %m.account, error = %msg, "device keys: sync failed");
                    state.device_keys.retry_at.locked().insert((tunnel.id, m.account.to_string()), now.plus(RETRY_AFTER));
                    if let Err(e) = db::device_keys::sync_set(&state.db, tunnel.id, m.account, Some(&msg)).await {
                        status_error.get_or_insert(e);
                    }
                }
            }
        }
    }
    for (uid, accounts) in owner_removed {
        let who = db::users::by_id(&state.db, uid).await?.map(|u| u.username).unwrap_or_else(|| format!("user #{uid}"));
        let list = accounts.iter().map(|a| crate::util::bare_or_quoted(a)).collect::<Vec<_>>().join(", ");
        state
            .gateway
            .event_about(
                Some(uid),
                "device_key_owner_disabled",
                None,
                u16::try_from(tunnel.reverse_port).ok(),
                Some(tunnel.id),
                format!("{who}'s account is disabled: removed the keys Telepy installed for them from {list} on {} (keys added by hand stay)", tunnel.host_friendly_name),
            )
            .await;
    }
    let audience = crate::api::notify::tunnel_audience(state, &tunnel).await?;
    state.hub.notify_users(audience, &json!({ "action": "DEVICE-KEYS-UPDATED", "tunnel_id": tunnel.id }));
    if let Some(e) = status_error {
        return Err(e.into());
    }
    Ok(SyncOutcome::Done { changed, errors: errors.saturating_add(held_now) })
}

/// 告訴看得到這條通道的人：它的金鑰狀態變了（盡力而為）。/ Tell whoever sees this tunnel that its key state changed
/// (best effort).
async fn notify_sync(state: &AppState, tunnel: &Tunnel) {
    if let Ok(audience) = crate::api::notify::tunnel_audience(state, tunnel).await {
        state.hub.notify_users(audience, &json!({ "action": "DEVICE-KEYS-UPDATED", "tunnel_id": tunnel.id }));
    }
}

/// 一個單位共用的金鑰：這條隧道自己的服務金鑰、絕不能拿掉的、留在檔裡等人清的。/ The keys every unit shares: the
/// tunnel's own service key, those never to be removed, and the stranded ones waiting to be cleaned.
struct UnitKeys<'a> {
    own: &'a WantedKey,
    protected: &'a BTreeSet<String>,
    stranded: &'a [db::device_keys::Stranded],
    /// 這條通道的登入帳號：服務金鑰只裝給它們（只剩東西要清的帳號不裝）。/ The tunnel's login accounts: only they get the
    /// service key (an account left with only something to clean does not).
    logins: &'a BTreeSet<String>,
    /// 拿著的鎖：開檔之後確認機器沒變（[`DeviceLock::still_holds`]）。/ The lock held: once a file is open, the machine is
    /// checked to be the same ([`DeviceLock::still_holds`]).
    held: &'a DeviceLock,
}

/// 一個成員記在這個檔（或沒記檔案）的紀錄：只有這些算它的。/ A member's records of this file (or with no file): only these
/// count for it.
fn records_here<'a>(m: &Member<'a>, file: &remote::AuthorizedKeysFile) -> Vec<&'a Installed> {
    m.installed.iter().copied().filter(|i| i.file.as_deref().is_none_or(|f| file.is_at(f))).collect()
}

/// 一個檔案單位裡的一個帳號。/ One account of a file unit.
struct Member<'a> {
    account: &'a str,
    /// 這個帳號應該有的金鑰。/ The keys this account should have.
    want: &'a BTreeMap<String, DesiredKey>,
    /// Telepy 記錄裝在這個帳號的。/ What Telepy recorded as installed for this account.
    installed: Vec<&'a Installed>,
}

/// 跟 `account` 共用同一個金鑰檔的別的帳號還要的金鑰（照給的平台判斷）。手動移除（`api::device_keys::audit_remove`）用：
/// 從一個管理員帳號的卡片移掉一行，不能把另一個管理員帳號還要的拿掉。
/// The keys still wanted by the other accounts sharing `account`'s key file (judged by the platform given). For the
/// manual removal (`api::device_keys::audit_remove`): removing a line from one administrator's card must not take what
/// another administrator still wants.
pub fn mates_keys(platform: &platform::Platform, account: &str, desired: &Desired) -> BTreeSet<String> {
    platform.file_mates(account, desired.keys()).iter().filter_map(|m| desired.get(m)).flat_map(|keys| keys.keys().cloned()).collect()
}

/// 同步一個檔案單位（共用同一個檔的帳號；通常只有一個）：讀檔 → 規劃 → 記下「已裝」→（需要時）寫回 → 清掉不再需要的紀錄。
/// 回傳檔案是否有變；離開檔案的金鑰寫進 `left`（檔案寫好那一刻就寫，之後整理紀錄失敗也看得到）。
/// - 要留在檔案裡的 = 每個成員要的聯集 + 這條隧道自己的服務金鑰（`own`）；Telepy 管的 = 每個成員名下紀錄的聯集。所以一把金鑰
///   只要還有一個成員要就留著，都不要了才移除，而且紀錄在同一次裡一起換手。
/// - 紀錄先寫、檔案後寫：檔案裡有、紀錄卻沒有的金鑰，Telepy 會當成別人手動加的而永遠不移除，所以寧可先記。寫檔回報失敗時
///   重讀一次：確定不在檔案裡的才把這次新記的拿掉（有些寫入其實成功了才回報錯誤）；讀不到就留著紀錄。不論哪一種，這個單位
///   都算失敗，[`sync_tunnel`] 會再試，不看差異是不是空的。
/// - 用哪個成員登入：照順序試到一個能開檔、讀檔的（其中一個帳號登不進去，不該卡住其他帳號的金鑰）。
///
/// Sync one file unit (the accounts sharing one file; usually a single account): read → plan → record "installed" →
/// write back when needed → drop the records no longer wanted. Returns whether the file changed; the keys that left
/// it go into `left` as soon as the file is written, so a failure tidying the records afterwards still shows them.
/// - What stays in the file = the union of what every member wants + the tunnel's own service key (`own`); what Telepy
///   manages = the union of every member's records. So a key stays while any member wants it and leaves when none does,
///   and the records change hands in that same pass.
/// - Records go first and the file second: a key in the file without a record would count as added by hand and never
///   be removed. When the write reports a failure the file is read once more: only the records added in this pass for
///   keys that are certainly not in the file are taken back (some writes go through before they report an error); if
///   it cannot be read the records stay. Either way the unit counts as failed and [`sync_tunnel`] tries again whatever
///   the difference says.
/// - Which member logs in: each in turn until one can open and read the file (one account that cannot log in must not
///   hold up the other accounts' keys).
async fn sync_unit(state: &AppState, tunnel: &Tunnel, platform: &platform::Platform, members: &[Member<'_>], keys: &UnitKeys<'_>, (left, own_failed, own_broken): (&mut Vec<String>, &mut Vec<String>, &mut Vec<String>)) -> anyhow::Result<bool> {
    let (own, protected) = (keys.own, keys.protected);
    let mut opened = None;
    let mut last_error = None;
    for m in members {
        let attempt = async {
            let file = remote::AuthorizedKeysFile::open_on(state, m.account, Device::of(tunnel), true, true, platform).await?;
            let content = file.read().await?;
            anyhow::Ok((file, content))
        };
        match attempt.await {
            Ok((file, content)) => {
                opened = Some((m.account, file, content));
                break;
            }
            Err(e) => last_error = Some(e),
        }
    }
    let Some((login, file, content)) = opened else {
        return Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no account to sync")));
    };
    keys.held.still_holds(state, tunnel.id).await?;
    let path = file.path().to_string();
    // 一筆紀錄只代表它記下的那個檔（#734）：記的檔不是這次開到的（升級、降級、家目錄搬了），它就留在原路徑（stranded），
    // 不當成這個檔的——不然撤銷時會從這個檔拿掉手動加的同一把、原路徑那份卻沒人管了。金鑰照樣裝進這個檔、記下新的紀錄。
    // A record speaks for the one file it names (#734): one naming a file other than the one opened (a promotion, a
    // demotion, a moved home) stays at its own path (stranded) instead of counting for this file — otherwise a
    // revocation would take a hand-added copy out of this file and leave the other path's copy unmanaged. The key is
    // still written to this file and recorded anew.
    let moved: Vec<&Installed> = members.iter().flat_map(|m| m.installed.iter().copied()).filter(|i| i.file.as_deref().is_some_and(|f| !file.is_at(f))).collect();
    if !moved.is_empty() {
        db::device_keys::strand(&state.db, tunnel.id, &moved).await?;
        tracing::info!(tunnel_id = tunnel.id, file = %path, records = moved.len(), "device keys: records of another file stay at their own path");
    }
    let mut wanted: BTreeMap<&str, WantedKey> = BTreeMap::new();
    let mut managed: BTreeSet<String> = BTreeSet::new();
    for m in members {
        for d in m.want.values() {
            wanted.entry(d.bare.as_str()).or_insert_with(|| WantedKey { bare: d.bare.clone(), comment: d.comment.clone() });
        }
        managed.extend(records_here(m, &file).iter().map(|i| i.key_bare.clone()));
    }
    // 留在這個檔裡、名下帳號已經不讀它的金鑰：也是 Telepy 管的，沒人要就拿掉。/ Keys stranded in this very file by an
    // account that no longer reads it: Telepy's to manage too, removed unless someone wants them.
    let stranded_rows: Vec<&db::device_keys::Stranded> = keys.stranded.iter().filter(|s| file.is_at(&s.file)).collect();
    let stranded_here: Vec<String> = stranded_rows.iter().map(|s| s.key_bare.clone()).collect();
    managed.extend(stranded_here.iter().cloned());
    let mut wanted: Vec<WantedKey> = wanted.into_values().collect();
    if members.iter().any(|m| keys.logins.contains(m.account)) {
        wanted.push(own.clone());
    }
    let plan = authorized_keys::plan(&content, &wanted, &managed, protected);
    // 從這裡開始會動紀錄與檔案：先標上「還沒對過」，整段成功才清掉。
    // From here on records and the file are touched: mark "unsettled" first, cleared only when all of it succeeded.
    let accounts: Vec<&str> = members.iter().map(|m| m.account).collect();
    db::device_keys::sync_unsettled(&state.db, tunnel.id, &accounts, true).await?;
    let mut records: Vec<db::device_keys::NewInstalled<'_>> = Vec::new();
    let mut fresh: Vec<(&str, &DesiredKey)> = Vec::new();
    for m in members {
        for d in m.want.values() {
            if !records_here(m, &file).iter().any(|i| i.key_bare == d.bare) {
                fresh.push((m.account, d));
            }
            records.push(db::device_keys::NewInstalled { username: m.account, key_bare: &d.bare, fingerprint: &d.fingerprint, user_key_id: d.user_key_id, user_id: d.user_id });
        }
    }
    db::device_keys::installed_insert_many(&state.db, tunnel.id, &records, &path).await?;
    // 金鑰沒變但檔案是 UTF-16 或帶 BOM：照樣寫回成不帶 BOM 的 UTF-8，sshd 才讀得懂。/ The keys are right but the file is
    // UTF-16 or has a BOM: written back as UTF-8 without a BOM all the same, so sshd can read it.
    let new = plan.content.clone().or_else(|| file.needs_tidy().then(|| content.clone()));
    if let Some(new) = &new {
        if let Err(e) = file.write(&content, new).await {
            // 寫檔回報失敗，但不一定真的沒寫進去：重新開檔讀一次（同一個物件記著開檔時的狀態，不能用它）。確定不在檔案裡的，
            // 才把這次新記的拿掉；開不了、讀不到就留著紀錄——留著的金鑰之後還移得掉，沒紀錄的就永遠移不掉了。
            // The write reported a failure, which need not mean nothing was written: the file is opened and read afresh
            // (the same object remembers how the file was when it was opened and cannot be asked). Only records added in
            // this pass for keys certainly not in the file are taken back; when it cannot be opened or read the records
            // stay — a recorded key can still be removed later, an unrecorded one never could.
            drop(file);
            let reread = async {
                let again = remote::AuthorizedKeysFile::open_on(state, login, Device::of(tunnel), false, true, platform).await?;
                // 重新開到的不是同一個檔（找檔的結果變了）：它說不了剛才那個檔的事。/ Not the same file this time (locating
                // it gave another answer): it cannot speak for the file just written.
                anyhow::ensure!(again.path() == path, "the key file is now {} (was {path})", again.path());
                again.read().await
            };
            if let Ok(now) = reread.await {
                let present: BTreeSet<String> = authorized_keys::parse_authorized_keys(&now).into_iter().filter_map(|l| l.key.map(|k| k.bare)).collect();
                for (account, d) in fresh.iter().filter(|(_, d)| !present.contains(&d.bare)) {
                    if let Err(undo) = db::device_keys::installed_delete(&state.db, tunnel.id, account, &d.bare).await {
                        tracing::warn!(tunnel_id = tunnel.id, account, error = %undo, "device keys: could not take back the record of a key whose write failed");
                    }
                }
            }
            return Err(e);
        }
    }
    // The file is written: what left it is reported now, so a failure below cannot hide it.
    left.clone_from(&plan.removed);
    for m in members {
        if keys.logins.contains(m.account) {
            db::tunnel_keys::mark_installed(&state.db, tunnel.id, m.account).await?;
        }
        for i in records_here(m, &file) {
            if !m.want.contains_key(&i.key_bare) {
                db::device_keys::installed_delete(&state.db, tunnel.id, m.account, &i.key_bare).await?;
            }
        }
    }
    db::device_keys::sync_unsettled(&state.db, tunnel.id, &accounts, false).await?;
    if !stranded_here.is_empty() {
        // 照每筆自己記的路徑結清（寫法可能跟這次開到的差在大小寫）。/ Settled under the path each row recorded (its
        // spelling may differ in case from the one opened now).
        let by_file: BTreeMap<&str, Vec<String>> = stranded_rows.iter().fold(BTreeMap::new(), |mut m, s| {
            m.entry(s.file.as_str()).or_insert_with(Vec::new).push(s.key_bare.clone());
            m
        });
        for (file, keys) in by_file {
            db::device_keys::stranded_settled(&state.db, tunnel.id, file, &keys).await?;
        }
    }
    for m in members.iter().filter(|m| platform.is_admin(m.account)) {
        // 管理員自己的檔：放服務金鑰，清掉升級前留在那裡的金鑰（清好了才算交代完）。/ An administrator's own file: the
        // service key goes in, keys left there from before the promotion go out (settled only once that worked).
        // 之前留下的，加上這一輪才留下的（升級時記在自己檔裡的紀錄）。/ Those left before, plus those left in this very
        // pass (a promoted account's own-file records).
        let mine: Vec<(String, String)> = keys
            .stranded
            .iter()
            .filter(|s| s.username == m.account && !platform::is_admin_file(&s.file))
            .map(|s| (s.file.clone(), s.key_bare.clone()))
            .chain(moved.iter().filter(|i| i.username == m.account).filter_map(|i| i.file.clone().filter(|f| !platform::is_admin_file(f)).map(|f| (f, i.key_bare.clone()))))
            .collect();
        let service = keys.logins.contains(m.account).then_some(own);
        if service.is_none() && mine.is_empty() {
            continue;
        }
        match own_file_tidy(state, Device::of(tunnel), platform, m.account, service, true, &mine).await {
            Some((file, _)) => {
                // 照每筆自己記的路徑結清：同一個檔可能記成兩種（[`remote::AuthorizedKeysFile::is_at`]）。/ Settled under the path each one recorded: the same file may stand under two ([`remote::AuthorizedKeysFile::is_at`]).
                for path in file.paths() {
                    let settled: Vec<String> = mine.iter().filter(|(f, _)| f == path).map(|(_, k)| k.clone()).collect();
                    if !settled.is_empty() {
                        db::device_keys::stranded_settled(&state.db, tunnel.id, path, &settled).await?;
                    }
                }
                // 路徑對不上（家目錄搬了）而沒交代完的，也等一下再試。/ Left unsettled because the path no longer matches
                // (a moved home): wait before trying again too.
                if mine.iter().any(|(f, _)| !file.is_at(f)) {
                    own_failed.push(m.account.to_string());
                }
            }
            None => {
                own_failed.push(m.account.to_string());
                own_broken.push(m.account.to_string());
            }
        }
    }
    // 同一個檔的其他成員看到的也是這份內容：面板不該還拿它們上次自己讀到的舊內容去對。
    // The other members of the file see this same content: the panel must not go on comparing with what each of them
    // last read by itself.
    state.device_keys.shared(Device::of(tunnel), login, members.iter().map(|m| m.account.to_string()).filter(|a| a != login));
    Ok(new.is_some())
}

/// Windows 管理員帳號自己的 `~/.ssh/authorized_keys`：放（`add`）或拿掉這條隧道的服務金鑰，並拿掉 `remove`（Telepy 記著寫在
/// 這個檔、帳號升成管理員之後 sshd 就不讀的金鑰）。帳號還是管理員時 sshd 不讀這個檔，但降級之後 Telepy 只能靠它登入（共用檔
/// 裡那行跟著降級清掉），留在裡面的舊金鑰也會跟著重新生效。成功時回這個檔和實際移掉的金鑰；失敗只記一筆、回 None。
/// A Windows administrator's own `~/.ssh/authorized_keys`: the tunnel's service key goes in (`add`) or out, and the keys
/// in `remove` go out (keys Telepy recorded in this file that sshd stopped reading when the account became an
/// administrator). sshd ignores the file while the account is an administrator, but after a demotion it is the only
/// place Telepy's login can be found (the shared file's line leaves with the demotion), and old keys left in it would
/// count again. Returns the file and the keys actually removed when it worked; a failure is only logged (None).
async fn own_file_tidy(state: &AppState, dev: Device, platform: &platform::Platform, account: &str, own: Option<&WantedKey>, add: bool, remove: &[(String, String)]) -> Option<(remote::AuthorizedKeysFile, Vec<String>)> {
    let mut mine = platform.clone();
    mine.admins.remove(&platform::short_name(account));
    let work = async {
        let file = remote::AuthorizedKeysFile::open_on(state, account, dev, true, true, &mine).await?.quiet();
        if !add && !file.exists() {
            return anyhow::Ok((file, Vec::new()));
        }
        let content = file.read().await?;
        // 只拿記在這個檔的：路徑對不上（家目錄搬了）的不是這個檔的事。/ Only keys recorded in this very file: one whose
        // path no longer matches (a moved home) is not this file's business.
        let mut managed: BTreeSet<String> = remove.iter().filter(|(f, _)| file.is_at(f)).map(|(_, k)| k.clone()).collect();
        let wanted: Vec<WantedKey> = match (add, own) {
            (true, Some(o)) => vec![o.clone()],
            (false, Some(o)) => {
                managed.insert(o.bare.clone());
                Vec::new()
            }
            (_, None) => Vec::new(),
        };
        let plan = authorized_keys::plan(&content, &wanted, &managed, &BTreeSet::new());
        // UTF-16 或帶 BOM：金鑰沒變也整理（降級之後 sshd 要讀它）。/ UTF-16 or a BOM: tidied even with the keys unchanged
        // (sshd reads it after a demotion).
        if let Some(new) = plan.content.clone().or_else(|| file.needs_tidy().then(|| content.clone())) {
            file.write(&content, &new).await?;
        }
        anyhow::Ok((file, plan.removed))
    };
    match tokio::time::timeout(CLEANUP_STEP, work).await {
        Ok(Ok(done)) => Some(done),
        Ok(Err(e)) => {
            tracing::info!(tunnel_id = dev.tunnel_id, account, error = %format!("{e:#}"), "device keys: an administrator's own key file");
            None
        }
        Err(_) => {
            tracing::info!(tunnel_id = dev.tunnel_id, account, "device keys: an administrator's own key file timed out");
            None
        }
    }
}

/// 刪隧道時要不要動裝置上的金鑰。/ What to remove from the device when its tunnel is deleted.
#[derive(Debug, Clone, Copy)]
pub struct CleanupOptions {
    /// Telepy 依清單裝過的金鑰。/ Keys Telepy installed from the key list.
    pub device_keys: bool,
    /// false = 只清 Telepy 的紀錄、不連裝置（刪除時選了跳過裝置）。/ false = only Telepy's rows, the device is not touched.
    pub device: bool,
}

/// 一個帳號的清理結果。/ Cleanup result of one account.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountCleanup {
    pub account: String,
    /// 移掉的 Telepy 管理金鑰數。/ Managed keys removed.
    pub removed: usize,
    pub service_key_removed: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Cleanup {
    pub online: bool,
    pub accounts: Vec<AccountCleanup>,
    /// Telepy 裝過、還留在裝置上的金鑰數（不重複；離線、失敗或選擇保留）。/ Distinct installed keys still on the device.
    pub keys_left: usize,
    /// 實際移掉的 Telepy 金鑰行數（每個檔、每把一次，不含服務金鑰；共用檔裡的一行只算一次，留在檔裡的也算）。/ Telepy key
    /// lines actually removed (once per file and key, not the service key; a line in a shared file counts once,
    /// stranded ones count too).
    pub keys_removed: usize,
}

/// 清理的每一步最多等這麼久：每個成員的登入開檔各一次、開到之後的讀寫一次。裝置很慢或卡住時，刪除不能跟著卡住；而且一個
/// 很慢才拒絕的成員用掉的只有它自己那一步，下一個成員照樣有完整的時間（以前整個單位共用一個 20 秒）。
/// Each step of a cleanup waits at most this long: each member's login and open, then the read and write once a file is
/// open. A slow or stuck device must not hang the delete, and a member slow to refuse uses up only its own step — the
/// next member still gets the full time (the whole unit used to share one 20 s).
const CLEANUP_STEP: Duration = Duration::from_secs(20);

/// 紀錄裡有 Windows 的跡象：有東西記在（或留在）共用管理員檔。只是路徑換了（例如 POSIX 的家目錄搬了）留下的不算。
/// The records show signs of Windows: something is recorded (or left) in the shared administrators file. Lines left at
/// a changed path (say a POSIX home that moved) do not count.
fn shared_file_signs(installed: &[Installed], stranded: &[db::device_keys::Stranded]) -> bool {
    installed.iter().any(|i| i.file.as_deref().is_some_and(platform::is_admin_file)) || stranded.iter().any(|s| platform::is_admin_file(&s.file))
}

/// 等平台判斷而延後的同步訊息開頭（面板顯示；探測恢復後靠它找出要再同步的帳號）。/ The start of the sync message for an
/// account held back until the platform can be told (shown on the panel; finds the accounts to sync again later).
const HELD_FOR_PLATFORM: &str = "waiting to tell whether this account is a Windows administrator";

/// 這台裝置有 Windows 的跡象嗎（探測說過是 Windows、有紀錄在共用管理員檔、有留在檔裡的金鑰）：有的話，探測失敗時同步什麼
/// 都不寫（見 [`sync_tunnel`]），面板照這個說明。/ Does the device show signs of Windows (a probe once said so, records
/// sit in the shared administrators file, keys are stranded)? If so a failed probe holds every write back (see
/// [`sync_tunnel`]), and the panel says so.
pub async fn windows_signs(state: &AppState, tunnel: &Tunnel) -> sqlx::Result<bool> {
    if state.device_keys.known_windows(state, Device::of(tunnel)).await {
        return Ok(true);
    }
    let (installed, stranded) = db::device_keys::installed_and_stranded(&state.db, tunnel.id).await?;
    Ok(shared_file_signs(&installed, &stranded))
}

/// 刪除前的檢查用：Telepy 裝在這台裝置上的金鑰，依金鑰分組（擁有者、名稱、帳號）。留在共用檔裡、名下帳號已經不讀那個檔的
/// 金鑰（`stranded`）也算：它們還在裝置上，刪除時也要清（#661 後續）。同一把金鑰只列一次；`accounts` 只列現在讀著它的帳號，
/// 留下的位置列在 `stranded_files`（原本的帳號已經不讀那個檔，列成它的會誤導）。
/// Keys Telepy installed on the device, grouped per key (for the delete check). Stranded keys — left in a shared file
/// their account no longer reads — count too: they are still on the device and the delete cleans them. One entry per
/// key; `accounts` lists only accounts that read it now, the files it was left in are `stranded_files`.
pub async fn installed_summary(db: &db::Db, tunnel_id: i64) -> sqlx::Result<Vec<serde_json::Value>> {
    // 兩張表一份快照：金鑰在兩張表之間搬的時候，分開讀可能兩邊都讀不到。/ Both tables from one snapshot: read separately,
    // a key moving between them could be missed by both reads.
    let (installed, stranded) = db::device_keys::installed_and_stranded(db, tunnel_id).await?;
    let entries = db::device_keys::effective_entries_for_tunnel(db, tunnel_id).await?;
    let by_id: HashMap<i64, &db::device_keys::Entry> = entries.iter().map(|e| (e.user_key_id, e)).collect();
    // 留在檔裡的紀錄沒有個人金鑰 id：用公鑰本身對回清單。/ Stranded rows carry no key id: matched by the key itself.
    let by_bare: HashMap<String, &db::device_keys::Entry> = entries.iter().filter_map(|e| authorized_keys::parse_public_key(&e.key).map(|p| (p.bare, e))).collect();
    struct Holders {
        key_id: Option<i64>,
        user_id: Option<i64>,
        fingerprint: String,
        accounts: Vec<String>,
        files: BTreeSet<String>,
    }
    let mut keys: BTreeMap<String, Holders> = BTreeMap::new();
    for i in installed {
        let k = keys.entry(i.key_bare.clone()).or_insert_with(|| Holders { key_id: i.user_key_id, user_id: i.user_id, fingerprint: i.fingerprint.clone(), accounts: Vec::new(), files: BTreeSet::new() });
        k.accounts.push(i.username);
    }
    for s in stranded {
        let k = keys.entry(s.key_bare.clone()).or_insert_with(|| Holders { key_id: None, user_id: s.user_id, fingerprint: s.fingerprint.clone(), accounts: Vec::new(), files: BTreeSet::new() });
        k.files.insert(s.file);
    }
    let mut out = Vec::with_capacity(keys.len());
    for (bare, h) in keys {
        let entry = h.key_id.and_then(|id| by_id.get(&id)).or_else(|| by_bare.get(&bare)).copied();
        let owner = match (entry, h.user_id) {
            (Some(e), _) => Some(e.owner_username.clone()),
            (None, Some(uid)) => db::users::by_id(db, uid).await?.map(|u| u.username),
            (None, None) => None,
        };
        out.push(json!({
            "fingerprint": h.fingerprint,
            "owner": owner,
            "name": entry.map(|e| e.name.clone()),
            "in_list": entry.is_some(),
            "accounts": h.accounts,
            "stranded_files": h.files,
        }));
    }
    Ok(out)
}

/// 通道刪除前：裝置在線時依選項把 Telepy 裝過的金鑰（與服務金鑰）從各帳號移掉。清單和安裝紀錄留著，跟通道同一筆交易刪
/// （[`crate::db::tunnels::delete_and`]）；動過的帳號標成「還沒對過」，所以最後沒刪成的通道，之後的同步會重讀它們的檔案。
/// 這要在通道還連著時做（之後裝置就被踢掉、也連不回來了），所以是同步的，結果回報給刪除對話框。
/// 每個帳號的金鑰放在哪個檔照樣記著（[`DeviceKeys::forget_tunnel`] 等通道真的刪掉）：清過以後看不出來了，那時服務金鑰可能只剩在伺服器不讀的檔裡。
/// Before a tunnel is deleted, while the device is still connected: remove what the options ask for from every account. The key
/// list and the install records stay and go in the transaction that deletes the tunnel ([`crate::db::tunnels::delete_and`]); the
/// accounts touched are marked unsettled, so when the tunnel isn't deleted after all a later sync reads their files again.
/// Synchronous so the result can be shown.
/// Which file each account's keys go to stays remembered ([`DeviceKeys::forget_tunnel`] waits until the tunnel is really deleted): once cleaned nothing shows it any
/// more, for the service key may then be left only in a file the server doesn't read.
///
/// `seen` 進來時是呼叫者拿鎖之前讀到的金鑰數，拿到鎖之後讀到比較多就換成那個（不重複，同 [`installed_summary`]）：鎖之前還在跑的同步可能又裝了
/// 幾把，刪除流程在這裡被叫「跳過裝置」時，報「可能還留著」要用這個數。
/// `seen` comes in as the number of keys the caller read before the lock, and becomes the one read once it is held when that is larger (distinct keys, as
/// [`installed_summary`] counts them): a sync still running before the lock may have installed more, and a delete told to skip the device here must report that number
/// as possibly left.
///
/// Telepy 自己這邊出了錯（分不出是哪台機器、讀不到裝過什麼、記不下「正在清」）：裝置一個檔都沒碰，每個帳號都說沒清成和為什麼，不能說成清好了。
/// When something is wrong on Telepy's side (which machine it is can't be told, what was installed can't be read, "being cleaned" can't be noted), no file on the device is
/// touched, and every account is reported as not cleaned, with the reason: never as cleaned.
pub async fn forget_tunnel(state: &AppState, tunnel: &Tunnel, opts: CleanupOptions, accounts: &[String], seen: &AtomicUsize) -> Cleanup {
    // 要動裝置時才排機器的鎖；跳過裝置的不必等同一台機器上另一條通道的遠端操作。
    // The machine's lock is taken only to touch the device; with the device skipped there is no need to wait for another
    // tunnel's remote work on that machine.
    let mut held: Option<DeviceLock> = None;
    let mut _tunnel_only = None;
    // 為什麼不能碰裝置（第一個遇到的）。/ Why the device can't be touched (the first reason met).
    let mut fault: Option<String> = None;
    let mut at_fault = |what: &str, e: &dyn std::fmt::Display| {
        tracing::warn!(tunnel_id = tunnel.id, error = %e, "device keys: {what}; leaving the device alone");
        fault.get_or_insert_with(|| format!("nothing was cleaned here, because {what} ({e})"));
    };
    if opts.device {
        match state.device_keys.lock_device(state, tunnel.id).await {
            Ok(g) => held = Some(g),
            Err(e) => at_fault("Telepy cannot tell which machine this is", &format!("{e:#}")),
        }
    }
    if held.is_none() {
        // 不動裝置：仍等這條通道自己已經開始的同步做完（不然它會在報告說完、通道刪掉之後，才把金鑰裝上、記下來）。/ The device is
        // left alone: a sync of this tunnel already under way is still waited for (else it could install and record keys
        // after the report was made and the tunnel deleted).
        _tunnel_only = Some(state.device_keys.lock_tunnel(tunnel.id).await);
    }
    let (installed, mut stranded) = db::device_keys::installed_and_stranded(&state.db, tunnel.id).await.unwrap_or_else(|e| {
        at_fault("Telepy cannot read which keys it installed", &e);
        Default::default()
    });
    let distinct = |stranded: &[db::device_keys::Stranded]| installed.iter().map(|i| i.key_bare.as_str()).chain(stranded.iter().map(|s| s.key_bare.as_str())).collect::<BTreeSet<_>>().len();
    seen.fetch_max(distinct(&stranded), Ordering::Relaxed);
    // Windows 的跡象要在紀錄刪掉之前看。/ Signs of Windows are read before the records go.
    let signs = state.device_keys.known_windows(state, Device::of(tunnel)).await || shared_file_signs(&installed, &stranded);
    // 紀錄寫在共用管理員檔的金鑰：不管帳號現在還是不是管理員（降級可能還沒被同步看到），都由開到那個檔的單位清。
    // Keys recorded in the shared administrators file go with that file, whether or not the account is still an
    // administrator (a sync may not have seen a demotion yet).
    for i in installed.iter().filter(|i| i.file.as_deref().is_some_and(platform::is_admin_file)) {
        stranded.push(db::device_keys::Stranded { file: i.file.clone().unwrap_or_default(), key_bare: i.key_bare.clone(), username: i.username.clone(), fingerprint: i.fingerprint.clone(), user_id: i.user_id });
    }
    let online = online(state, tunnel.reverse_port);
    // 每把金鑰從 Telepy 記著寫進去的那個檔清（#661 後續）：寫在共用管理員檔的跟著那個檔（上面）；寫在帳號自己檔裡的（還有留在
    // 那裡的），只從那個路徑清——帳號現在是管理員時，那不是它的單位開的檔（升級還沒被同步看到），由它自己的檔那一步清
    // （[`own_file_tidy`]）；路徑對不上（家目錄搬了）就不碰、算留著。沒記檔案的舊紀錄照帳號現在讀的檔。不照檔案清的話，降級
    // 還沒被看到時會把帳號自己檔裡手動加的同一把金鑰也拿掉，升級還沒被看到時又會漏掉它自己檔裡那份。
    // Each key is cleaned from the file Telepy recorded writing it to (#661 follow-up): keys in the shared administrators
    // file go with that file (above); keys recorded (or stranded) in an account's own file are cleaned from that path
    // only — when the account is an administrator now (a promotion no sync has seen yet) that is not the file its unit
    // opens, so the own-file step does it ([`own_file_tidy`]); a path that no longer matches (a moved home) is left
    // alone and counted as left. Older records with no file follow the file the account reads now. Not cleaning by file
    // removed a hand-added copy from the account's own file when a demotion had not been seen yet, and missed the own
    // file's copy when a promotion had not.
    let mut work: KeysByAccount = BTreeMap::new();
    let mut own_file: KeyFiles = BTreeMap::new();
    if opts.device_keys {
        for i in &installed {
            match i.file.as_deref() {
                Some(f) if platform::is_admin_file(f) => {}
                Some(f) => own_file.entry(i.username.clone()).or_default().push((f.to_string(), i.key_bare.clone())),
                None => {
                    work.entry(i.username.clone()).or_default().insert(i.key_bare.clone());
                }
            }
        }
        for s in stranded.iter().filter(|s| !platform::is_admin_file(&s.file)) {
            own_file.entry(s.username.clone()).or_default().push((s.file.clone(), s.key_bare.clone()));
        }
        // 單位要涵蓋這些帳號（一般帳號的單位就是它自己的檔）。/ Units must cover these accounts (a plain account's unit is
        // its own file).
        for account in own_file.keys() {
            work.entry(account.clone()).or_default();
        }
    }
    // 這條隧道自己的服務金鑰：刪了隧道就沒用了，每個裝過它的帳號都移掉（不管選項）。
    // The tunnel's own service key is worthless after the delete: it leaves every account it was installed in.
    let own = tunnel_keys::public_line(state, tunnel.id).await.unwrap_or_else(|e| {
        at_fault("Telepy cannot read the tunnel's own key", &format!("{e:#}"));
        None
    });
    let own = own.map(|l| tunnel_keys::bare(&l));
    if let Some(own) = &own {
        let has_it = db::tunnel_keys::accounts(&state.db, tunnel.id).await.unwrap_or_else(|e| {
            at_fault("Telepy cannot read which accounts have the tunnel's own key", &e);
            Vec::new()
        });
        for a in has_it {
            work.entry(a.username).or_default().insert(own.clone());
        }
        for a in accounts {
            work.entry(a.clone()).or_default().insert(own.clone());
        }
    }
    // 動之前先標：標不上（資料庫寫不進去）就不動裝置，不然沒刪成的通道會以為金鑰都還在。/ Marked before anything is touched: when that fails (the database can't be
    // written) the device is left alone, or a tunnel that isn't deleted after all would believe its keys are still there.
    let touched: Vec<&str> = work.keys().map(String::as_str).collect();
    let going_in = online && opts.device && !touched.is_empty();
    if going_in && held.is_some() {
        if let Err(e) = db::device_keys::sync_unsettled(&state.db, tunnel.id, &touched, true).await {
            at_fault("Telepy cannot note that this device is being cleaned", &e);
        }
    }
    // 讀不到裝過幾把的話，用先前讀到的數。/ When how many were installed can't be read, the number read before stands.
    let keys_left = if fault.is_some() { seen.load(Ordering::Relaxed) } else { distinct(&stranded) };
    if let Some(why) = fault.filter(|_| online && opts.device) {
        let names: BTreeSet<&str> = touched.into_iter().chain(accounts.iter().map(String::as_str)).collect();
        let accounts = names.into_iter().map(|name| AccountCleanup { account: name.to_string(), removed: 0, service_key_removed: false, error: Some(why.clone()) }).collect();
        return Cleanup { online, accounts, keys_left, keys_removed: 0 };
    }
    if !going_in {
        // 沒有任何單位要開檔：裝置上 Telepy 的金鑰一把也沒清到。`work` 是空的又要清金鑰時，裝過的紀錄必然是空的，剩下的只會是
        // 留在共用檔裡、沒有帳號開得了的那些——以前這裡報 0。
        // No unit opens a file, so none of Telepy's keys on the device were cleaned. With keys to clean and `work` empty
        // the install records are necessarily empty; what is left are stranded keys no account could reach (this used
        // to report 0).
        return Cleanup { online, accounts: Vec::new(), keys_left, keys_removed: 0 };
    }
    let dev = Device::of(tunnel);
    // 清理也以檔案為單位（同 [`sync_unit`]）：共用同一個檔的帳號各自同時改寫的話，後寫的那個會把前一個剛移掉的行寫回去。
    // 不同檔案之間照舊同時進行。平台用快取（刪除不多等一輪探測；快取若在升降級之前，清不到的會照實算成留著）。
    // Cleanup works by file too (as [`sync_unit`]): accounts sharing one file, each rewriting it at the same time, let
    // the later write put back the lines the earlier one had just removed. Different files still run side by side. The
    // cached platform is used (a delete does not wait for another probe; a cache from before a promotion or demotion
    // leaves what it cannot reach counted as left).
    let names: Vec<String> = work.keys().cloned().collect();
    let platform = state.device_keys.platform_via(state, dev, &names).await;
    // 平台分不出來、這台又有 Windows 的跡象：沒記檔案的舊紀錄在哪個檔說不準，不從猜的那個檔拿（那裡可能是手動加的同一把），
    // 下面照實算成留著。/ The platform cannot be told on a device with signs of Windows: where a record with no file sits is
    // unknown, so it is not taken from a guessed file (which may hold a hand-added copy) and is counted as left below.
    let unknown = platform.error.is_some() && signs;
    if unknown {
        for keys in work.values_mut() {
            keys.retain(|k| own.as_deref() == Some(k.as_str()));
        }
    }
    let units = file_units(&platform, &names, names.iter());
    // 每個帳號名下 Telepy 裝過的金鑰（不管在哪個檔），只拿來算「移掉幾把」。/ Every key Telepy installed for an account,
    // in whichever file — only to count what was removed.
    let telepy_keys: BTreeSet<String> = installed.iter().map(|i| i.key_bare.clone()).chain(stranded.iter().map(|s| s.key_bare.clone())).collect();
    let mut recorded: KeysByAccount = BTreeMap::new();
    for i in &installed {
        recorded.entry(i.username.clone()).or_default().insert(i.key_bare.clone());
    }
    type UnitOutcome = (Vec<AccountCleanup>, BTreeSet<String>, bool, BTreeSet<(String, String)>);
    let outcomes: Vec<UnitOutcome> = futures::future::join_all(units.iter().map(|unit| {
        let to_clean: &[db::device_keys::Stranded] = if opts.device_keys { &stranded } else { &[] };
        let (own, work, own_file, recorded, platform, stranded, telepy_keys, held) = (&own, &work, &own_file, &recorded, &platform, to_clean, &telepy_keys, held.as_ref());
        async move {
            // 管理員帳號自己的檔先清（服務金鑰、記在那個檔的金鑰）：共用檔裡的服務金鑰一拿掉，就再也登不進這些帳號了。
            // Administrators' own files first (the service key, keys recorded in them): once the shared file's service key
            // is gone, these accounts can no longer be logged in to.
            let mut cleaned: BTreeSet<String> = BTreeSet::new();
            let mut own_step: BTreeMap<&String, Option<Vec<String>>> = BTreeMap::new();
            let mut gone: BTreeSet<(String, String)> = BTreeSet::new();
            let mut cleaned_up = |file: &remote::AuthorizedKeysFile, removed: &[String]| {
                cleaned.extend(file.paths().map(str::to_string));
                gone.extend(removed.iter().filter(|b| own.as_deref() != Some(b.as_str()) && telepy_keys.contains(*b)).map(|b| (file.path().to_string(), b.clone())));
            };
            let own_key = own.as_deref().map(|b| WantedKey { bare: b.to_string(), comment: String::new() });
            for account in unit.iter().filter(|a| platform.is_admin(a)) {
                let entries = own_file.get(account).map(Vec::as_slice).unwrap_or_default();
                if own_key.is_none() && entries.is_empty() {
                    continue;
                }
                let result = own_file_tidy(state, dev, platform, account, own_key.as_ref(), false, entries).await;
                if let Some((file, removed)) = &result {
                    cleaned_up(file, removed);
                }
                own_step.insert(account, result.map(|(_, removed)| removed));
            }
            let outcome = clean_unit(state, dev, platform, unit, (work, own_file), (own.as_deref(), stranded, held)).await;
            if let Ok((file, removed)) = &outcome {
                cleaned_up(file, removed);
            }
            let outcome = outcome.map(|(_, removed)| removed);
            let unit_failed = outcome.is_err();
            let is_own = |b: &String| own.as_deref() == Some(b.as_str());
            let rows = unit
                .iter()
                .map(|account| {
                    let managed = work.get(account);
                    let mine = recorded.get(account);
                    let counts = |removed: &[String]| removed.iter().filter(|b| !is_own(b) && mine.is_some_and(|m| m.contains(*b))).count();
                    let own_removed = own_step.get(account).and_then(Option::as_deref).map(counts).unwrap_or(0);
                    match &outcome {
                        Ok(removed) => AccountCleanup {
                            account: account.clone(),
                            removed: counts(removed).saturating_add(own_removed),
                            service_key_removed: removed.iter().any(is_own) && managed.is_some_and(|m| m.iter().any(is_own)),
                            // 自己的檔那一步失敗：帳號的清理不算成功。/ The own-file step failed: the account's cleanup did not succeed.
                            error: matches!(own_step.get(account), Some(None)).then(|| format!("{account}'s own authorized_keys could not be cleaned")),
                        },
                        Err(e) => {
                            tracing::info!(account = %account, error = %format!("{e:#}"), "device keys: cleanup after tunnel delete failed");
                            AccountCleanup { account: account.clone(), removed: own_removed, service_key_removed: false, error: Some(format!("{e:#}")) }
                        }
                    }
                })
                .collect::<Vec<_>>();
            (rows, cleaned, unit_failed, gone)
        }
    }))
    .await;
    let keys_removed = outcomes.iter().flat_map(|(_, _, _, gone)| gone.iter()).collect::<BTreeSet<_>>().len();
    let cleaned: BTreeSet<String> = outcomes.iter().flat_map(|(_, paths, _, _)| paths.iter().cloned()).collect();
    // 單位本身（不是自己的檔那一步）失敗的帳號：沒記檔案的紀錄看這個。/ Accounts whose unit itself failed (not the own-file
    // step): what decides a record with no file.
    let failed: BTreeSet<String> = outcomes.iter().filter(|(_, _, f, _)| *f).flat_map(|(rows, _, _, _)| rows.iter().map(|r| r.account.clone())).collect();
    let results: Vec<AccountCleanup> = outcomes.into_iter().flat_map(|(rows, _, _, _)| rows).collect();
    // 還留在裝置上的金鑰（不重複）：所在的檔沒有清到的——記了檔案的看那個路徑有沒有清到，沒記的看帳號的單位——加上留在檔裡、
    // 那個檔沒人清到的（例如最後一個管理員已經降級，沒有人開得了共用檔）。/ Distinct keys still on the device: those whose
    // file was not cleaned — a recorded file by whether that very path was, a record with no file by the account's unit —
    // plus stranded ones in a file nothing cleaned (say the last administrator was demoted, so nobody could open the
    // shared file).
    let still = |i: &&Installed| match i.file.as_deref() {
        Some(f) if platform::is_admin_file(f) => false,
        Some(f) => !cleaned.contains(f),
        None => unknown || failed.contains(&i.username),
    };
    let mut left: BTreeSet<&str> = if opts.device_keys { installed.iter().filter(still).map(|i| i.key_bare.as_str()).collect() } else { installed.iter().map(|i| i.key_bare.as_str()).collect() };
    // 只清服務金鑰時，共用檔雖然開過，使用者的金鑰是刻意留下的。/ With only the service key cleaned, the shared file was
    // opened but its users' keys were left on purpose.
    left.extend(stranded.iter().filter(|s| !opts.device_keys || !cleaned.contains(&s.file)).map(|s| s.key_bare.as_str()));
    Cleanup { online, accounts: results, keys_left: left.len(), keys_removed }
}

/// 帳號 → 金鑰（bare）。/ Account → keys (bare).
type KeysByAccount = BTreeMap<String, BTreeSet<String>>;
/// 帳號 → (Telepy 寫進去的檔, 金鑰)。/ Account → (the file Telepy wrote it to, key).
type KeyFiles = BTreeMap<String, Vec<(String, String)>>;

/// 一個檔案單位：移掉每個成員沒記檔案的紀錄（`work`）、一般帳號記在這個檔的（`own_file`）、留在這個檔的（`stranded`）與這條
/// 隧道自己的服務金鑰 `own`，一次寫回。用第一個開得了檔的成員登入。回傳清的是哪個檔與實際移掉的金鑰。
/// One file unit, one rewrite: each member's records with no file (`work`), a plain account's records in this very
/// file (`own_file`), those stranded in it (`stranded`) and the tunnel's own service key `own` leave. The login is the
/// first member that can open the file. Returns the file cleaned and the keys actually removed.
async fn clean_unit(state: &AppState, dev: Device, platform: &platform::Platform, unit: &[String], (work, own_file): (&KeysByAccount, &KeyFiles), (own, stranded, held): (Option<&str>, &[db::device_keys::Stranded], Option<&DeviceLock>)) -> anyhow::Result<(remote::AuthorizedKeysFile, Vec<String>)> {
    let mut opened = None;
    let mut last_error = None;
    for account in unit {
        match tokio::time::timeout(CLEANUP_STEP, remote::AuthorizedKeysFile::open_on(state, account, dev, false, true, platform)).await {
            Ok(Ok(file)) => {
                opened = Some(file);
                break;
            }
            Ok(Err(e)) => last_error = Some(e),
            Err(_) => last_error = Some(anyhow::anyhow!("{account}: no answer within {} s", CLEANUP_STEP.as_secs())),
        }
    }
    let Some(file) = opened else {
        return Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no account to clean")));
    };
    if let Some(held) = held {
        held.still_holds(state, dev.tunnel_id).await?;
    }
    if !file.exists() {
        return Ok((file, Vec::new()));
    }
    // 管理員的單位開的是共用檔：成員自己檔裡的那些不在這裡（[`forget_tunnel`] 先清了）。一般帳號的單位開的就是它自己的檔：
    // 記在這個路徑的在這裡清。/ An administrators' unit opens the shared file: what sits in the members' own files is not
    // here (cleaned first by [`forget_tunnel`]). A plain account's unit opens its own file: what is recorded at this
    // very path is cleaned here.
    let mut remove: BTreeSet<String> = unit.iter().filter_map(|a| work.get(a)).flatten().cloned().collect();
    remove.extend(unit.iter().filter(|a| !platform.is_admin(a)).filter_map(|a| own_file.get(a)).flatten().filter(|(f, _)| file.is_at(f)).map(|(_, k)| k.clone()));
    remove.extend(own.map(str::to_string));
    remove.extend(stranded.iter().filter(|s| file.is_at(&s.file)).map(|s| s.key_bare.clone()));
    let rewrite = async {
        let content = file.read().await?;
        let plan = authorized_keys::plan(&content, &[], &remove, &BTreeSet::new());
        if let Some(new) = &plan.content {
            file.write(&content, new).await?;
        }
        anyhow::Ok(plan.removed)
    };
    let removed = tokio::time::timeout(CLEANUP_STEP, rewrite).await.map_err(|_| anyhow::anyhow!("the key file did not answer within {} s", CLEANUP_STEP.as_secs()))??;
    Ok((file, removed))
}

/// 背景同步：清單變動（kick）立刻跑；平時每 TICK 檢查一次（裝置剛上線也會在這時補上）。
pub async fn run(state: AppState) {
    loop {
        tokio::select! {
            _ = state.device_keys.notify.notified() => {}
            _ = tokio::time::sleep(TICK) => {}
        }
        let dirty: HashSet<i64> = std::mem::take(&mut *state.device_keys.dirty.locked());
        let mut tunnels: BTreeSet<i64> = match db::device_keys::tunnels_with_state(&state.db).await {
            Ok(v) => v.into_iter().collect(),
            Err(e) => {
                tracing::warn!(error = %e, "device keys: cannot list tunnels");
                continue;
            }
        };
        tunnels.extend(dirty.iter().copied());
        for tunnel_id in tunnels {
            // 每條通道同時最多一個同步工作；它自己排在機器的鎖後面（同一台機器上的通道照到的順序輪，不會有一條老是被跳過）。
            // 這條已經有工作在跑：記著，它結束後再來。/ At most one sync task per tunnel; it queues on the machine's lock
            // itself (tunnels to one machine take turns in arrival order, none is skipped every round). One already runs
            // for this tunnel: noted, it comes back once that one ends.
            if !state.device_keys.running.locked().insert(tunnel_id) {
                // 只有被 kick 過的才記著（清單真的變了）；一般的一輪掃描不用，免得兩條慢的通道互相催著一直掃。/ Noted only
                // when it was kicked (the list really changed); not for an ordinary round, so two slow tunnels do not keep
                // prompting each other.
                if dirty.contains(&tunnel_id) {
                    state.device_keys.dirty.locked().insert(tunnel_id);
                }
                continue;
            }
            let state = state.clone();
            tokio::spawn(async move {
                if let Err(e) = sync_tunnel(&state, tunnel_id, false).await {
                    tracing::warn!(tunnel_id, error = %format!("{e:#}"), "device keys: sync error");
                }
                state.device_keys.running.locked().remove(&tunnel_id);
                if state.device_keys.dirty.locked().contains(&tunnel_id) {
                    state.device_keys.notify.notify_one();
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_its_first_host_key_and_a_tunnel_without_one_is_itself() {
        let ed = "ssh-ed25519 AAAAC3Nza-first host-a".to_string();
        let rsa = "ssh-rsa AAAAB3Nza-second host-a".to_string();
        assert_eq!(machine_key_of(7, &[rsa.clone(), ed.clone()]), "host ssh-ed25519 AAAAC3Nza-first", "the first in order, comment dropped");
        assert_eq!(machine_key_of(7, &[ed.clone()]), machine_key_of(9, &[ed]), "two tunnels to one machine share it");
        assert_eq!(machine_key_of(7, &[]), "tunnel 7");
        assert_ne!(machine_key_of(7, &[]), machine_key_of(9, &[]));
    }

    fn dk(bare: &str) -> DesiredKey {
        DesiredKey { bare: bare.into(), fingerprint: String::new(), comment: String::new(), user_key_id: 1, user_id: 1 }
    }

    fn inst(user: &str, bare: &str) -> Installed {
        Installed { tunnel_id: 1, username: user.into(), key_bare: bare.into(), fingerprint: String::new(), user_key_id: None, user_id: None, installed_at: String::new(), file: None }
    }

    /// 看得久的那一次（裝置慢）回來時，別人在它開始之後又讀過或寫過了：留著新的，回答也照它，不管晚到的那次看到了沒有。同一個檔的另一個
    /// 帳號拿到的，也還是那個時候看到的；看不到的就不給：這個帳號登不進去，說明不了另一個。
    /// A look that took long (a slow device) comes back after somebody read or wrote the file later than it began: the newer one
    /// stays and is what the answer goes by, whether the late one saw anything or not. What another account of the same file is given
    /// was still seen when it was; a look that saw nothing isn't passed on, since one account that can't sign in says nothing of the other.
    #[test]
    fn a_late_look_does_not_replace_a_newer_one() {
        let (keys, dev, now) = (DeviceKeys::default(), Device::new(1, 7001, "ssh-ed25519 AAAA pi"), Instant::now());
        let at = |s: u64| now.checked_add(Duration::from_secs(s)).unwrap();
        let saw = |what: &str, since: u64| FileSnapshot { since: at(since), content: Some(what.into()), at: chrono::Utc::now(), error: None, path: None, no_other: None };
        let failed = |why: &str, since: u64| FileSnapshot::failed(why.into(), at(since));
        let said = |seen: FileSnapshot| seen.error.or(seen.content).unwrap_or_default();
        let shown = |account: &str| keys.snapshot(dev, account).map(said).unwrap_or_default();
        // 記下之後，回的就是留著的那份。/ What comes back from keeping one is the one that stands.
        let kept = |seen: FileSnapshot| {
            let answer = said(keys.record(dev, "pi", seen));
            assert_eq!(answer, shown("pi"));
            answer
        };
        assert_eq!(kept(saw("written at 20", 20)), "written at 20");
        assert_eq!(kept(saw("read from 10 on", 10)), "written at 20");
        assert_eq!(kept(failed("no answer to a look from 10 on", 10)), "written at 20");
        keys.record(dev, "amy", saw("read from 30 on", 30));
        keys.shared(dev, "pi", ["amy", "root"].map(String::from).into_iter());
        assert_eq!((shown("amy"), shown("root")), ("read from 30 on".into(), "written at 20".into()));
        assert_eq!(keys.snapshot(dev, "root").unwrap().since, at(20));
        assert_eq!(kept(failed("no answer to a look from 30 on", 30)), "no answer to a look from 30 on");
        keys.shared(dev, "pi", ["root"].map(String::from).into_iter());
        assert_eq!(shown("root"), "written at 20");
    }

    #[test]
    fn an_account_is_due_by_its_difference_or_by_an_unsettled_file() {
        let mut diffs: BTreeMap<String, AccountDiff> = BTreeMap::new();
        diffs.insert("changed".into(), AccountDiff { to_add: vec!["k".into()], to_remove: vec![] });
        diffs.insert("unsettled".into(), AccountDiff::default());
        diffs.insert("fine".into(), AccountDiff::default());
        diffs.insert("waiting".into(), AccountDiff { to_add: vec![], to_remove: vec!["k".into()] });
        let unsettled = BTreeSet::from(["unsettled".to_string(), "waiting".to_string()]);
        // 差異是空的但檔案與紀錄還沒對過：照樣到期。重試時間還沒到的先等。/ An empty difference with an unsettled file is still due; one whose retry time has not come waits.
        assert_eq!(due_accounts(&diffs, &unsettled, false, |a| a != "waiting"), ["changed", "unsettled"]);
        assert_eq!(due_accounts(&diffs, &BTreeSet::new(), false, |_| true), ["changed", "waiting"]);
        assert_eq!(due_accounts(&diffs, &unsettled, true, |_| false), ["changed", "fine", "unsettled", "waiting"]);
    }

    #[test]
    fn accounts_sharing_a_file_sync_as_one_unit() {
        let names = ["guest".to_string(), "nat".to_string(), "ops".to_string(), "root".to_string()];
        let win = platform::Platform { windows: true, program_data: Some("/C:/ProgramData".into()), admins: BTreeSet::from(["nat".to_string(), "ops".to_string()]), error: None };
        // 只有 ops 到期：nat 跟它同一個檔，一起同步；guest 自己一個單位。/ Only ops is due: nat shares its file and comes along; guest is a unit of its own.
        assert_eq!(file_units(&win, &["guest".to_string(), "ops".to_string()], &names), [vec!["guest".to_string()], vec!["ops".to_string(), "nat".to_string()]]);
        // 兩個管理員都到期：還是一個單位、各出現一次。/ Both administrators due: still one unit, each once.
        assert_eq!(file_units(&win, &["nat".to_string(), "ops".to_string()], &names), [vec!["nat".to_string(), "ops".to_string()]]);
        // 不是 Windows：每個帳號自己一個。/ Not Windows: every account alone.
        assert_eq!(file_units(&platform::Platform::not_windows(), &["nat".to_string(), "ops".to_string()], &names), [vec!["nat".to_string()], vec!["ops".to_string()]]);
    }

    #[test]
    fn diff_adds_missing_and_removes_revoked() {
        let mut desired = Desired::new();
        desired.entry("ubuntu".into()).or_default().insert("k1".into(), dk("k1"));
        desired.entry("ubuntu".into()).or_default().insert("k2".into(), dk("k2"));
        let installed = vec![inst("ubuntu", "k1"), inst("ubuntu", "k3"), inst("root", "k1")];
        let d = diff(&desired, &installed);
        assert_eq!(d["ubuntu"], AccountDiff { to_add: vec!["k2".into()], to_remove: vec!["k3".into()] });
        // root 不再允許：全部移除。/ An account no longer allowed loses everything.
        assert_eq!(d["root"], AccountDiff { to_add: vec![], to_remove: vec!["k1".into()] });
    }

    #[test]
    fn diff_is_empty_when_in_sync() {
        let mut desired = Desired::new();
        desired.entry("ubuntu".into()).or_default().insert("k1".into(), dk("k1"));
        let d = diff(&desired, &[inst("ubuntu", "k1")]);
        assert!(d["ubuntu"].is_empty());
    }
}
