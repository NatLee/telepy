//! 裝置說「這條通道的服務在我這邊被移除了」。
//!
//! 在裝置上跑啟動腳本的 uninstall，Telepy 這邊原本只看得到「離線」，跟斷網分不出來。現在 uninstall 停掉服務之後，用通道
//! 自己的金鑰再連一次 gateway，執行 [`COMMAND`]（session channel 的 exec；除此之外通道金鑰的 session 什麼都做不了）。
//! gateway 只在通道上留一個記號（`left_at` / `left_from`）、記一筆事件、告訴管理這條通道的人；**通道本身不動**，刪不刪由
//! 擁有者決定（握有裝置帳號的人本來就能讓通道斷線，但不該能把伺服器上的分享、錄影、授權一起帶走）。
//!
//! 會說這句話的只有握著通道金鑰的人，所以它能造成的事要有限：
//! - 只留記號，同一個記號不會留第二次（已經記著 = 不再有事件、不再通知）。
//! - 通道還連著（等 [`WAIT`] 之後轉發還在）就不算：證據跟它說的相反。之後轉發一登記上來，記號也自己清掉
//!   （`db::periods::open`）。
//! - 通道有安裝代號時，登入名稱要帶著同一個：沒帶、或帶別的（多裝的一份、改名前的舊服務）都不算。登入之後通道被刪了、
//!   換了號碼或金鑰，也不算。
//! - 一條連線只能說一次；沒被採信的每條通道每 [`REFUSAL_EVERY`] 只記一筆（紀錄有筆數上限，不能被灌掉）。
//! - 通知每條通道每 [`NOTICE_EVERY`] 最多一次：握著金鑰的人可以連上又說離開，一直重複。
//!
//! A device says "this tunnel's service was removed here". An uninstall run on the device used to look like any
//! other offline tunnel. Now the uninstall, once the service is stopped, connects once more with the tunnel's own key
//! and runs [`COMMAND`] (an exec on a session channel: the one thing a tunnel key's session can do). The gateway only
//! leaves a mark on the tunnel, logs an event and tells those who manage it; **the tunnel itself is not touched**, and
//! deleting it stays the owner's call (whoever holds the device's account can always take the tunnel offline, but
//! should not be able to take the shares, recordings and grants on the server with it).
//!
//! Only a holder of the tunnel's key can say this, and what it can cause is kept small: a mark, set once (a mark
//! already there means no event and no notice); nothing while the tunnel is still connected after [`WAIT`] (the
//! evidence says otherwise), and a forward that registers later clears the mark by itself (`db::periods::open`);
//! nothing unless the login carries the tunnel's current install id, once it has one (none, an extra copy, a service
//! from before a rename do not count), and nothing for a tunnel deleted or changed since the login; once a
//! connection; one log entry per tunnel per [`REFUSAL_EVERY`] for what was not taken (the log keeps a fixed number
//! of rows and must not be flooded); and one notice per tunnel per [`NOTICE_EVERY`], since a key holder could
//! connect and leave over and over.

use super::*;

/// 裝置執行的那個字。/ The word the device runs.
pub const COMMAND: &str = "telepy-leave";
/// 剛停掉的服務，它的轉發多久內會自己斷。/ How long the forward of a service that was just stopped gets to drop.
const WAIT: Duration = Duration::from_secs(5);
/// 同一條通道兩次通知至少隔多久。/ The least time between two notices for one tunnel.
const NOTICE_EVERY: Duration = Duration::from_secs(3600);
/// 同一條通道兩筆「沒被採信」的紀錄至少隔多久。/ The least time between two "not taken" log entries for one tunnel.
const REFUSAL_EVERY: Duration = Duration::from_secs(60);

/// 一次 [`COMMAND`] 的結果。/ What one [`COMMAND`] came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// 記上了。/ The mark was set.
    Noted,
    /// 早就記著了。/ It was set already.
    Known,
    /// 通道還連著，沒記。/ The tunnel is still connected: nothing was set.
    Connected,
    /// 不是這條通道現在的安裝，沒記。/ Not the tunnel's current install: nothing was set.
    Other,
    /// 寫不進去。/ It could not be written.
    Failed,
}

impl Left {
    pub fn word(self) -> &'static str {
        match self {
            Self::Noted => "noted",
            Self::Known => "known",
            Self::Connected => "connected",
            Self::Other => "other",
            Self::Failed => "failed",
        }
    }

    /// 回給裝置的那一行（啟動腳本讀它）。/ The line the device gets (the launcher reads it).
    pub fn line(self) -> String {
        format!("TELEPY|left|{}\n", self.word())
    }

    /// 回給裝置的結束碼：Telepy 現在知道了 = 0。/ The exit status the device gets: 0 when Telepy now knows.
    pub fn status(self) -> u32 {
        match self {
            Self::Noted | Self::Known => 0,
            Self::Connected | Self::Other | Self::Failed => 1,
        }
    }
}

/// exec 的內容是不是那個字（整個就是它，前後不能有別的）。純函式。/ Whether an exec request is the word, and nothing
/// but it. Pure.
pub fn is_leave(command: &[u8]) -> bool {
    command == COMMAND.as_bytes()
}

impl Gateway {
    /// 通道金鑰的連線說它那邊的服務被移除了。`install` 是登入名稱帶的安裝代號。
    /// A connection with the tunnel's key says its service was removed there. `install`: the id its login name carried.
    pub(super) async fn leave(&self, dev: Device, install: Option<&str>, peer: SocketAddr) -> Left {
        // 剛停掉的服務，轉發要一下子才斷。/ The forward of a service that was just stopped takes a moment to drop.
        let until = Instant::now().checked_add(WAIT);
        while self.forward_of(dev).is_some() {
            if until.is_none_or(|u| Instant::now() >= u) {
                self.refused(dev, peer, "the tunnel is still connected").await;
                return Left::Connected;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // 現在的通道：登入之後被刪了，或換了號碼 / 金鑰，這條連線說的就不是它了。/ The tunnel as it is now: deleted since
        // this login, or with another number or key, it is no longer what this connection speaks for.
        let tunnel = match db::tunnels::by_id(&self.db, dev.tunnel_id).await {
            Ok(Some(t)) if Device::of(&t) == dev => t,
            Ok(_) => {
                self.refused(dev, peer, "the tunnel was deleted or changed since this login").await;
                return Left::Other;
            }
            Err(e) => {
                tracing::warn!(error = %e, tunnel = dev.tunnel_id, "gateway: cannot read the tunnel");
                return Left::Failed;
            }
        };
        // 通道有安裝代號時，說話的那個登入要帶著同一個：沒帶（`telepy`）或帶別的（多裝的一份、改名前的服務）都不算。
        // Once the tunnel has an install id, the login that speaks carries that very one: none (`telepy`) or another
        // (an extra copy, a service from before a rename) does not count.
        match db::device_install::get(&self.db, tunnel.id).await {
            Ok(Some(row)) if install != Some(row.install_id.as_str()) => {
                self.refused(dev, peer, "not the tunnel's current install").await;
                return Left::Other;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, tunnel = tunnel.id, "gateway: cannot read the tunnel's install");
                return Left::Failed;
            }
        }
        // 早就記著：不寫、不記事件、不通知。/ Marked already: no write, no event, no notice.
        if tunnel.left_at.is_some() {
            return Left::Known;
        }
        match db::tunnels::mark_left(&self.db, tunnel.id, &peer.ip().to_string()).await {
            Ok(true) => {}
            Ok(false) => return Left::Known,
            Err(e) => {
                tracing::warn!(error = %e, tunnel = tunnel.id, "gateway: cannot record that the tunnel left");
                return Left::Failed;
            }
        }
        // 寫的那一下轉發登記上來了：連著的贏。/ A forward registered while this was written: connected wins.
        if self.forward_of(dev).is_some() {
            if let Err(e) = db::tunnels::clear_left(&self.db, tunnel.id).await {
                tracing::warn!(error = %e, tunnel = tunnel.id, "gateway: cannot take the mark off again");
            }
            return Left::Connected;
        }
        self.event("left", Some(peer), u16::try_from(dev.port).ok(), Some(tunnel.id), said(dev, peer, "")).await;
        self.announce_left(&tunnel, peer).await;
        Left::Noted
    }

    /// 沒被採信的那一次：記一筆，每條通道每 [`REFUSAL_EVERY`] 最多一筆（握著金鑰的人可以一直試，紀錄只留最近十萬筆，
    /// 不能讓他把別的紀錄擠掉）。/ One that was not taken: logged, at most once per tunnel per [`REFUSAL_EVERY`] (a key
    /// holder can keep trying, and the log keeps a fixed number of rows: he must not push the rest out of it).
    async fn refused(&self, dev: Device, peer: SocketAddr, why: &str) {
        let now = Instant::now();
        let last = self.leave_refusals.get(&dev.tunnel_id).map(|at| *at);
        if last.is_some_and(|at| now.duration_since(at) < REFUSAL_EVERY) {
            return;
        }
        self.leave_refusals.insert(dev.tunnel_id, now);
        self.event("leave_refused", Some(peer), u16::try_from(dev.port).ok(), Some(dev.tunnel_id), said(dev, peer, &format!("; refused: {why}"))).await;
    }

    /// 告訴擁有者與 ADMIN 被分享者（網頁、推播、webhook）；同一條通道在 [`NOTICE_EVERY`] 內只說一次。
    /// Tell the owner and ADMIN sharees (the web, push, webhooks), once per tunnel per [`NOTICE_EVERY`].
    async fn announce_left(&self, tunnel: &db::tunnels::Tunnel, peer: SocketAddr) {
        let now = Instant::now();
        let last = self.left_notices.get(&tunnel.id).map(|at| *at);
        let due = last.is_none_or(|at| now.duration_since(at) >= NOTICE_EVERY);
        if due {
            self.left_notices.insert(tunnel.id, now);
        }
        let mut users = vec![tunnel.user_id];
        users.extend(db::sharing::admin_sharee_ids(&self.db, tunnel.id).await.unwrap_or_default());
        // 剛寫進去的時間（這份 `tunnel` 是寫之前讀的）。/ The moment just written (this `tunnel` was read before it).
        let left_at = db::tunnels::by_id(&self.db, tunnel.id).await.ok().flatten().and_then(|t| t.left_at).map(|at| crate::util::db_to_iso_utc_z(&at));
        // 列表要換成「已在裝置上移除」：每次都說；通知（會跳出來的）才節流。/ The list has to show the new state every
        // time; only the notice that pops up is throttled.
        self.hub.notify_users(
            users.clone(),
            &serde_json::json!({
                "action": "TUNNEL-LEFT",
                "tunnel_id": tunnel.id,
                "tunnel_name": tunnel.host_friendly_name,
                "left_at": left_at,
                "from": peer.ip().to_string(),
                "notify": due,
            }),
        );
        if !due {
            return;
        }
        self.webhooks.emit(
            crate::webhooks::Event::new(crate::webhooks::Kind::TunnelLeft)
                .tunnel_ref(crate::webhooks::TunnelRef { id: tunnel.id, name: tunnel.host_friendly_name.clone(), reverse_port: tunnel.reverse_port })
                .to(users, None)
                .data(serde_json::json!({ "from": peer.ip().to_string(), "left_at": left_at })),
        );
    }
}

/// 事件的那一句。純函式。/ The event's sentence. Pure.
fn said(dev: Device, peer: SocketAddr, why: &str) -> String {
    format!("Tunnel {} was reported removed on its device from {} port {}{why}", dev.tunnel_id, peer.ip(), peer.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只有整個就是那個字才算；結果的字、行與結束碼是裝置那邊的腳本在讀的。/ Only the word itself counts; the launcher
    /// on the device reads the outcome's word, line and exit status.
    #[test]
    fn the_word_and_what_the_device_reads() {
        for (command, is) in [("telepy-leave", true), ("telepy-leave ", false), (" telepy-leave", false), ("telepy-leave; id", false), ("telepy-leave\n", false), ("", false), ("id", false)] {
            assert_eq!(is_leave(command.as_bytes()), is, "{command:?}");
        }
        for (left, line, status) in [(Left::Noted, "TELEPY|left|noted\n", 0), (Left::Known, "TELEPY|left|known\n", 0), (Left::Connected, "TELEPY|left|connected\n", 1), (Left::Other, "TELEPY|left|other\n", 1), (Left::Failed, "TELEPY|left|failed\n", 1)] {
            assert_eq!((left.line().as_str(), left.status()), (line, status), "{left:?}");
        }
    }
}
