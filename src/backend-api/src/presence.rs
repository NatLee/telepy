//! 誰正在用哪條隧道（只在記憶體）：網頁終端機、檔案管理、遠端瀏覽器、筆電經 gateway 的 ssh、AI session。
//! 每條連線持有一個 [`PresenceGuard`]，連線結束 drop 就移除。有變動的隧道記進 dirty，由 monitor runner
//! 每輪推 `UPDATE-TUNNEL-PRESENCE`（同步的 drop 裡不碰 DB / hub）。
//! Who is using which tunnel right now (memory only). Each connection holds a guard that removes its
//! entry on drop; changed tunnels are marked dirty and the monitor runner sends the notifications.
//! 每筆都能被結束（即時 session 頁的「結束」）：[`Presence::end`] 通知持有 guard 的連線，它的迴圈等
//! [`PresenceGuard::ended`] 就收掉自己。/ Every entry can be ended (the live sessions page): [`Presence::end`]
//! signals the connection holding the guard, whose loop waits on [`PresenceGuard::ended`].

use crate::util::Locked;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use tokio::sync::watch;

use crate::util::now_db;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Terminal,
    Files,
    Browser,
    /// 筆電的 ssh 經 gateway（ProxyCommand / ProxyJump）。/ A laptop's ssh through the gateway.
    Ssh,
    Ai,
    /// 網頁內遠端桌面（RDP / VNC）。/ In-browser remote desktop.
    Desktop,
    /// 網頁內 RustDesk。/ In-browser RustDesk.
    RustDesk,
    /// 在看別人的網頁終端機（`crate::terminal_watch`）。/ Watching someone's web terminal.
    Watch,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Terminal => "terminal",
            Kind::Files => "files",
            Kind::Browser => "browser",
            Kind::Ssh => "ssh",
            Kind::Ai => "ai",
            Kind::Desktop => "desktop",
            Kind::RustDesk => "rustdesk",
            Kind::Watch => "watch",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// 加入時才配發（`join` 之前是 0）。/ Assigned on join (0 before).
    pub id: u64,
    pub tunnel_id: i64,
    pub user_id: i64,
    pub username: String,
    pub kind: Kind,
    pub ip: Option<String>,
    /// DB 格式。/ DB format.
    pub since: String,
    /// 同一個時刻，用不會被調整的時鐘記（算「這個 session 活了多久」用）。/ The same moment by a clock nobody can adjust (for "how long did this session live").
    pub started: Instant,
    /// AI session 的 app 名稱：agent 開的（連線、遠端瀏覽器）才有，結束它的方式也不一樣（`api::sessions::end_entry`）。
    /// The app behind an AI session: only what an agent opened (a connection, a remote browser) has one, and it is ended in its own way (`api::sessions::end_entry`).
    pub client: Option<String>,
    /// 檔案是通道後面哪一台區網主機的（`帳號@位址`）；裝置自己的沒有。/ Which LAN host behind the tunnel the files are on (`account@address`); none for the device's own.
    pub lan_host: Option<String>,
    /// 網頁終端機斷線保留中：(從何時起, 何時結束)，DB 格式（見 `crate::terminal_detach`）。
    /// A detached web terminal: (since, ends at) in DB format (see `crate::terminal_detach`).
    pub detached: Option<(String, String)>,
    /// 看別人的終端機時：看的是誰的哪個 shell。/ When watching: whose shell.
    pub watching: Option<WatchOf>,
    /// 這個 session 用哪個裝置帳號登入（終端機、檔案、遠端瀏覽器、遠端桌面、RustDesk 的跳板帳號）；
    /// 失去權限的重新檢查（`crate::access_recheck`）看它還在不在允許清單裡。
    /// The device account the session runs as (terminal, files, remote browser, desktop / RustDesk hop account);
    /// the access recheck (`crate::access_recheck`) checks it is still allowed.
    pub account: Option<String>,
    /// 筆電的 ssh 經 gateway 時走哪個 port：`ssh` / `wss` / `ws`（`gateway::Transport::via`）；其他種類沒有。
    /// For a laptop's ssh through the gateway, which port it came in on: `ssh` / `wss` / `ws`; none for other kinds.
    pub via: Option<&'static str>,
    /// 筆電的 ssh 經 gateway 時，登入那條連線的個人金鑰（`類型 base64`）；其他種類沒有。金鑰被刪掉或到期了，
    /// `crate::access_recheck` 就結束它。
    /// For a laptop's ssh through the gateway, the personal key that signed the connection in (`type base64`); none for
    /// other kinds. `crate::access_recheck` ends it once that key is deleted or has expired.
    pub key: Option<String>,
}

/// 被看的那個 shell。/ The shell being watched.
#[derive(Debug, Clone)]
pub struct WatchOf {
    pub shell: String,
    pub user_id: i64,
    pub username: String,
}

impl Entry {
    pub fn new(tunnel_id: i64, user_id: i64, username: &str, kind: Kind, ip: Option<String>) -> Self {
        Self { id: 0, tunnel_id, user_id, username: username.to_string(), kind, ip, since: now_db(), started: Instant::now(), client: None, lan_host: None, detached: None, watching: None, account: None, via: None, key: None }
    }

    /// 清單上寫在種類旁邊的那個名字：agent 的 app，或是哪一台區網主機。/ The name lists write beside the kind: an agent's app, or which LAN host.
    pub fn shown_with(&self) -> Option<&str> {
        self.client.as_deref().or(self.lan_host.as_deref())
    }

    /// 帶上走哪個 port 進來的。/ With the port it came in on.
    pub fn via(mut self, via: &'static str) -> Self {
        self.via = Some(via);
        self
    }

    /// 帶上登入那條連線的個人金鑰。/ With the personal key that signed the connection in.
    pub fn signed_in_with(mut self, key: Option<&str>) -> Self {
        self.key = key.map(str::to_string);
        self
    }

    /// 同 [`new`](Self::new)，帶上登入的裝置帳號。/ Like [`new`](Self::new), with the device account.
    pub fn as_account(mut self, account: &str) -> Self {
        self.account = Some(account.to_string());
        self
    }
}

#[derive(Default)]
pub struct Presence {
    next: AtomicU64,
    map: DashMap<u64, (Entry, watch::Sender<Option<Ended>>)>,
    dirty: Mutex<HashSet<i64>>,
    /// 最近被結束的（新的在後）。/ The recently ended ones, newest last.
    ended: Mutex<VecDeque<EndedSession>>,
}

/// 被結束的 session 記多久、最多幾筆。/ How long an ended session is remembered, and how many at most.
pub const ENDED_KEEP: Duration = Duration::from_secs(600);
const ENDED_MAX: usize = 4096;
/// 每個人最多記幾筆：一個帳號一直開、一直結束自己的 session，只會擠掉自己的，擠不掉別人的那一筆（別人的 VPN 靠它
/// 知道自己是被結束的）。/ At most this many per person: an account opening and ending its own sessions over and over
/// only pushes out its own records, never someone else's (which that person's VPN needs to learn it was ended).
const ENDED_PER_USER: usize = 32;

/// 一個被結束的 session（[`Presence::end`] / [`Presence::end_because`]）。會自己重連的用戶端（`telepy vpn`）斷線時
/// 來問：是被人結束的就停下來，不是才重連。
/// A session that was ended ([`Presence::end`] / [`Presence::end_because`]). A client that reconnects by itself
/// (`telepy vpn`) asks when its connection drops: ended by someone = stop, anything else = reconnect.
#[derive(Debug, Clone)]
pub struct EndedSession {
    pub entry: Entry,
    pub by: String,
    pub why: Option<String>,
    pub at: Instant,
}

/// 叫一個 session 結束的結果。兩個人同一刻要結束同一個，結束它的只有先到的那個；對後到的來說，它也一樣是結束了。
/// What came of asking a session to end. When two people ask in the same moment only the first ended it; for the other it is over all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// 這一次結束了它。/ This call ended it.
    Now,
    /// 已經有人結束了它，連線還在收。/ Somebody ended it already; its connection is still closing.
    Already,
    /// 沒有這個 session（了）。/ There is no such session (any more).
    Gone,
}

/// 誰結束的，以及（有的話）為什麼（例如「終端機功能被關掉了」），寫進結束事件。
/// Who ended it and, when given, why (e.g. "Terminal was turned off for this account"); goes into the close event.
#[derive(Debug, Clone)]
struct Ended {
    by: String,
    why: Option<String>,
}

/// 連線期間持有；drop = 離開。/ Held for the connection's lifetime; dropping it leaves.
pub struct PresenceGuard {
    presence: Arc<Presence>,
    id: u64,
    tunnel_id: i64,
    ended: watch::Receiver<Option<Ended>>,
}

impl PresenceGuard {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// 被結束時回傳是誰結束的；沒被結束就一直等。放在連線迴圈的 `select!` 裡。
    /// Resolves with who ended this session; pends forever otherwise. Put it in the connection loop's `select!`.
    pub async fn ended(&mut self) -> String {
        // 讀鎖要在 await 之前放掉（不然 future 不是 Send）。/ Drop the read guard before any further await.
        let by = self.ended.wait_for(Option::is_some).await.ok().and_then(|v| v.as_ref().map(|e| e.by.clone()));
        match by {
            Some(by) => by,
            None => std::future::pending().await,
        }
    }
}

impl PresenceGuard {
    /// 被結束時附的原因（[`Presence::end_because`]）；在 [`ended`](Self::ended) 回來之後讀。
    /// Why it was ended ([`Presence::end_because`]); read after [`ended`](Self::ended) resolved.
    pub fn why(&self) -> Option<String> {
        self.ended.borrow().as_ref().and_then(|e| e.why.clone())
    }

    /// 結束事件的那句：`ended by <誰>[: <為什麼>]`。/ The close event's note: `ended by <who>[: <why>]`.
    pub fn ended_note(&self, by: &str) -> String {
        match self.why() {
            Some(why) => format!("ended by {by}: {why}"),
            None => format!("ended by {by}"),
        }
    }

    /// 標成斷線保留中（Some((since, ends_at))）或接回來了（None）。/ Mark as detached (since, ends at) or attached again.
    pub fn set_detached(&self, detached: Option<(String, String)>) {
        if let Some(mut slot) = self.presence.map.get_mut(&self.id) {
            slot.0.detached = detached;
        }
        self.presence.mark(self.tunnel_id);
    }
}

impl Drop for PresenceGuard {
    fn drop(&mut self) {
        self.presence.map.remove(&self.id);
        self.presence.mark(self.tunnel_id);
    }
}

impl Presence {
    pub fn join(self: &Arc<Self>, mut entry: Entry) -> PresenceGuard {
        let id = self.next.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        entry.id = id;
        let tunnel_id = entry.tunnel_id;
        let (tx, rx) = watch::channel(None);
        self.map.insert(id, (entry, tx));
        self.mark(tunnel_id);
        PresenceGuard { presence: self.clone(), id, tunnel_id, ended: rx }
    }

    /// 結束一筆（`by` = 誰結束的）；連線自己收掉並 drop guard。/ End one session (`by` = who ended it); the connection tears itself down.
    pub fn end(&self, id: u64, by: &str) -> Ending {
        self.signal(id, by, None)
    }

    /// 同 [`end`](Self::end)，再附上為什麼（功能被關掉、權限被拿掉…），連線把它寫進結束事件。
    /// Same as [`end`](Self::end), with why (a feature turned off, access removed…) for the close event.
    pub fn end_because(&self, id: u64, by: &str, why: &str) -> Ending {
        self.signal(id, by, Some(why.to_string()))
    }

    fn signal(&self, id: u64, by: &str, why: Option<String>) -> Ending {
        let Some(slot) = self.map.get(&id) else { return Ending::Gone };
        let first = slot.1.send_if_modified(|ended| {
            let first = ended.is_none();
            if first {
                *ended = Some(Ended { by: by.to_string(), why: why.clone() });
            }
            first
        });
        let entry = slot.0.clone();
        drop(slot);
        if !first {
            return Ending::Already;
        }
        let mut ended = self.ended.locked();
        let now = Instant::now();
        while ended.front().is_some_and(|e| now.duration_since(e.at) > ENDED_KEEP) || ended.len() >= ENDED_MAX {
            ended.pop_front();
        }
        if ended.iter().filter(|e| e.entry.user_id == entry.user_id).count() >= ENDED_PER_USER {
            if let Some(oldest) = ended.iter().position(|e| e.entry.user_id == entry.user_id) {
                ended.remove(oldest);
            }
        }
        ended.push_back(EndedSession { entry, by: by.to_string(), why, at: now });
        Ending::Now
    }

    /// 這個人最近（[`ENDED_KEEP`] 內）被結束的 session，新的在前。/ This person's sessions ended within [`ENDED_KEEP`], newest first.
    pub fn recently_ended(&self, user_id: i64) -> Vec<EndedSession> {
        let now = Instant::now();
        self.ended.locked().iter().rev().filter(|e| e.entry.user_id == user_id && now.duration_since(e.at) <= ENDED_KEEP).cloned().collect()
    }

    pub fn get(&self, id: u64) -> Option<Entry> {
        self.map.get(&id).map(|s| s.0.clone())
    }

    /// 全部（依開始時間）。/ Every entry, oldest first.
    pub fn all(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> = self.map.iter().map(|s| s.value().0.clone()).collect();
        v.sort_by(|a, b| a.since.cmp(&b.since).then(a.id.cmp(&b.id)));
        v
    }

    fn mark(&self, tunnel_id: i64) {
        self.dirty.locked().insert(tunnel_id);
    }

    /// 依隧道分組，每組依開始時間排序。/ Entries grouped by tunnel, oldest first.
    pub fn by_tunnel(&self) -> HashMap<i64, Vec<Entry>> {
        let mut out: HashMap<i64, Vec<Entry>> = HashMap::new();
        for e in self.map.iter() {
            let entry = &e.value().0;
            out.entry(entry.tunnel_id).or_default().push(entry.clone());
        }
        for v in out.values_mut() {
            v.sort_by(|a, b| a.since.cmp(&b.since));
        }
        out
    }

    pub fn for_tunnel(&self, tunnel_id: i64) -> Vec<Entry> {
        self.by_tunnel().remove(&tunnel_id).unwrap_or_default()
    }

    /// 取出並清空「有變動的隧道」。/ Drain the set of tunnels whose presence changed.
    pub fn take_dirty(&self) -> Vec<i64> {
        self.dirty.locked().drain().collect()
    }
}

/// 「有幾個人在用」：同一人開多個分頁只算一次。/ Distinct users (several tabs count once).
pub fn distinct_users(entries: &[Entry]) -> usize {
    entries.iter().map(|e| e.user_id).collect::<HashSet<_>>().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_join_and_leave() {
        let p = Arc::new(Presence::default());
        let a = p.join(Entry::new(1, 10, "alice", Kind::Terminal, Some("198.51.100.7".into())));
        let b = p.join(Entry::new(1, 10, "alice", Kind::Files, None));
        let c = p.join(Entry::new(2, 11, "bob", Kind::Ssh, None));
        assert_eq!(distinct_users(&p.for_tunnel(1)), 1, "two tabs of one user count once");
        assert_eq!(p.for_tunnel(1).len(), 2);
        let mut dirty = p.take_dirty();
        dirty.sort();
        assert_eq!(dirty, vec![1, 2]);
        assert!(p.take_dirty().is_empty());
        drop(a);
        drop(b);
        assert!(p.for_tunnel(1).is_empty());
        assert_eq!(p.take_dirty(), vec![1]);
        drop(c);
        assert!(p.by_tunnel().is_empty());
    }

    #[tokio::test]
    async fn sessions_can_be_ended() {
        let p = Arc::new(Presence::default());
        let mut a = p.join(Entry::new(1, 10, "alice", Kind::Terminal, None));
        let b = p.join(Entry::new(1, 11, "bob", Kind::Files, None));
        assert_ne!(a.id(), b.id());
        assert_eq!(p.all().len(), 2);
        assert_eq!(p.get(a.id()).unwrap().username, "alice");
        a.set_detached(Some(("2026-10-27 01:00:00.000000".into(), "2026-10-27 01:05:00.000000".into())));
        assert_eq!(p.get(a.id()).unwrap().detached.unwrap().1, "2026-10-27 01:05:00.000000");
        a.set_detached(None);
        assert!(p.get(a.id()).unwrap().detached.is_none());
        assert_eq!(p.end(a.id(), "carol"), Ending::Now);
        // 後到的什麼都不改：誰結束的、為什麼，留的是先到的那一次。/ Whoever comes second changes nothing: who and why stay the first one's.
        assert_eq!(p.end_because(a.id(), "dave", "too late"), Ending::Already);
        assert_eq!(a.ended().await, "carol");
        assert_eq!(a.why(), None);
        assert_eq!(p.recently_ended(10).iter().map(|e| (e.entry.id, e.by.as_str(), e.why.as_deref())).collect::<Vec<_>>(), [(a.id(), "carol", None)]);
        assert_eq!(p.end(999, "carol"), Ending::Gone);
        // 附原因的結束。/ An end with a reason.
        let mut c = p.join(Entry::new(1, 12, "dave", Kind::Terminal, None));
        assert_eq!(p.end_because(c.id(), "admin", "Terminal was turned off for this account"), Ending::Now);
        assert_eq!(c.ended().await, "admin");
        assert_eq!(c.why().as_deref(), Some("Terminal was turned off for this account"));
        drop(c);
        // 被結束的記得住（只給本人看）；自己離開的不算。/ Ended ones are remembered (for that person only); leaving by itself is not one.
        let mine = p.recently_ended(12);
        assert_eq!(mine.len(), 1);
        assert_eq!((mine[0].by.as_str(), mine[0].why.as_deref(), mine[0].entry.kind), ("admin", Some("Terminal was turned off for this account"), Kind::Terminal));
        assert_eq!(p.recently_ended(10)[0].by, "carol");
        assert!(p.recently_ended(11).is_empty());
        // 一個人灌再多筆也只擠掉自己的。/ One person's flood only pushes out their own.
        for _ in 0..ENDED_PER_USER * 3 {
            let g = p.join(Entry::new(1, 12, "dave", Kind::Files, None));
            assert_eq!(p.end(g.id(), "dave"), Ending::Now);
        }
        assert_eq!(p.recently_ended(12).len(), ENDED_PER_USER);
        assert_eq!(p.recently_ended(10)[0].by, "carol", "someone else's record stays");
        // 沒被結束的一直等。/ An entry nobody ended keeps waiting.
        let mut b = b;
        assert!(tokio::time::timeout(std::time::Duration::from_millis(20), b.ended()).await.is_err());
        drop(a);
        assert_eq!(p.all().len(), 1);
    }
}
