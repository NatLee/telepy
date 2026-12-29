//! 稽核日誌只有這裡在寫：`telepy_gateway_event` 的一列（Logs 頁與 API 讀的），加上 `ssh-gateway.log` 裡一行 sshd 風格的文字（給運維看）。
//! gateway、webhook 服務、每小時的清理共用同一份（`Gateway::event_log`）。維護指令（`telepy-server geoip` 這些）自己開一份，只寫資料庫
//! （[`from_a_command`]）：文字檔是伺服器的，第二個程式拿著自己的輪替檔，會把伺服器開著的那個改名。
//! The audit log is written here and nowhere else: a row of `telepy_gateway_event` (what the Logs pages and the API read) and an
//! sshd-style line in `ssh-gateway.log` (for operators). The gateway, the webhook service and the hourly clean-up share one
//! (`Gateway::event_log`). A maintenance command (`telepy-server geoip` and the like) opens its own, which writes to the database only
//! ([`from_a_command`]): the text file is the server's, and a second program with its own rotating file would rename the one the server has open.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use sqlx::SqliteConnection;
use tokio::sync::Mutex;

use super::{kinds, logfile::RotatingLog};
use crate::config::Config;
use crate::db::audit_chain::{self, Field, Table};
use crate::db::Db;

/// `telepy_gateway_event` 最多保留的列數，每 [`PRUNE_EVERY`] 筆順手清一次。/ Row cap for the event table, applied once every [`PRUNE_EVERY`] events.
const RETENTION_ROWS: i64 = 100_000;
const PRUNE_EVERY: u64 = 128;
/// 一筆紀錄的訊息最長幾個字（一長串名稱也有個限度）。/ The longest message of one event, in characters (even a long run of names ends).
pub const MESSAGE_MAX_CHARS: usize = 4000;

pub struct EventLog {
    db: Db,
    file: Option<Mutex<RotatingLog>>,
    tz_offset_minutes: i32,
    written: AtomicU64,
}

/// 寫在改動的交易裡、還沒提交的一行（[`EventLog::within`]）。/ A line in a change's transaction, not committed yet ([`EventLog::within`]).
pub struct Within {
    id: i64,
    message: String,
}

impl EventLog {
    /// 伺服器的那一份。/ The server's own.
    pub fn new(config: &Config, db: Db) -> Self {
        Self { db, file: Some(Mutex::new(RotatingLog::new(config.ssh_logs_path.clone()))), tz_offset_minutes: config.tz_offset_minutes, written: AtomicU64::new(0) }
    }

    /// 維護指令的：只寫資料庫；清舊的留給伺服器，所以從 1 數起。/ A command's: the database only, and clearing old rows is left to the server, so it counts from 1.
    fn of_a_command(config: &Config, db: Db) -> Self {
        Self { db, file: None, tz_offset_minutes: config.tz_offset_minutes, written: AtomicU64::new(1) }
    }

    /// 結構化事件。`kind` 是機器可讀的類別，全部列在 [`kinds::KINDS`]。訊息收成一行、有長度上限：裡面有人自己取的名稱。
    /// 寫不進資料庫的那一筆會留在後端自己的 log，不會讓叫這裡的事失敗。
    /// A structured event. `kind` is for programs, and every one is listed in [`kinds::KINDS`]. The message is made one line and kept to a length:
    /// names people chose are in it. One the database can't take is noted in the backend's own log and fails nothing.
    pub async fn event(&self, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) {
        let _ = self.record(kind, peer, port, tunnel_id, message).await;
    }

    /// 同 [`Self::event`]，寫不進資料庫時說為什麼。/ Like [`Self::event`], and says why when the database can't take it.
    pub async fn record(&self, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) -> anyhow::Result<()> {
        let (message, row) = row(kind, peer, port, tunnel_id, &message);
        let due = self.prune_is_due();
        let db = self.db.clone();
        // 寫進資料庫的這幾步自己跑到完：叫這裡的可能是一條正要被關掉的連線的 handler（`Gateway::close` 會把它整個丟掉），
        // 而一條被關掉的連線最後做了什麼，正是紀錄裡要有的那一筆。
        // The steps that write to the database run to their end by themselves: the caller may be the handler of a
        // connection that is being closed (`Gateway::close` drops it whole), and what a connection did last before it
        // was closed is the very line the log must hold.
        let written = tokio::spawn(async move {
            let id = audit_chain::append(&db, Table::Gateway, &row).await.inspect_err(|e| tracing::warn!(error = %e, "audit log: cannot record an event"))?;
            if due {
                prune(&db, id).await;
            }
            Ok(())
        });
        let written = written.await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "audit log: the event's write stopped by itself");
            Err(e.into())
        });
        self.text(&message).await;
        written
    }

    /// 一行寫進它說的那個改動的交易裡：一起成立，行的順序就是改動的順序。寫不進去就不要提交；提交之後，把回傳的交給 [`Self::committed`]。
    /// A line in the transaction of the change it tells: they hold together, and the lines are in the order of the changes. When it can't be
    /// written, don't commit; after the commit, hand what this returns to [`Self::committed`].
    pub async fn within(&self, conn: &mut SqliteConnection, kind: &str, tunnel_id: Option<i64>, message: &str) -> sqlx::Result<Within> {
        let (message, row) = row(kind, None, None, tunnel_id, message);
        let id = audit_chain::append_on(conn, Table::Gateway, &row).await?;
        Ok(Within { id, message })
    }

    /// 改動提交了。剩下的是清舊的，和文字檔裡的那幾行。/ The change is committed. What is left is clearing old rows, and the lines in the text file.
    pub async fn committed(&self, lines: Vec<Within>) {
        for Within { id, message } in lines {
            if self.prune_is_due() {
                prune(&self.db, id).await;
            }
            self.text(&message).await;
        }
    }

    fn prune_is_due(&self) -> bool {
        self.written.fetch_add(1, Ordering::Relaxed).is_multiple_of(PRUNE_EVERY)
    }

    /// `ssh-gateway.log` 的一行：`YYYY-MM-DD HH:MM:SS.fffffffff  message`。/ One line of `ssh-gateway.log`.
    async fn text(&self, message: &str) {
        tracing::info!(target: "gateway", "{message}");
        let Some(file) = &self.file else { return };
        let ts = chrono::Utc::now().with_timezone(&crate::util::tz_offset(self.tz_offset_minutes)).format("%Y-%m-%d %H:%M:%S%.9f");
        // 檔案有上限：寫滿就輪替成 `.1`（`gateway/logfile.rs`）。/ The file is capped and rotates to `.1` when full.
        let mut file = file.lock().await;
        if let Err(e) = file.write(&format!("{ts}  {message}\n")).await {
            tracing::warn!(path = ?file.path(), error = %e, "gateway: cannot write the log file");
        }
    }
}

/// 資料庫的那一列，和收成一行、剪到長度的訊息。/ The row for the database, and the message made one line and cut to its length.
fn row(kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: &str) -> (String, [(&'static str, Field); 6]) {
    debug_assert!(kinds::KINDS.contains(&kind), "{kind} is not listed in gateway/kinds.rs");
    let message = crate::util::clip(&crate::util::one_line(message), MESSAGE_MAX_CHARS);
    let row = [
        ("at", Field::text(crate::util::now_db())),
        ("event", Field::text(kind)),
        ("peer", Field::Text(peer.map(|p| p.to_string()))),
        ("port", Field::Int(port.map(i64::from))),
        ("tunnel_id", Field::Int(tunnel_id)),
        ("message", Field::text(message.as_str())),
    ];
    (message, row)
}

/// 先寫 prune 錨點再刪，雜湊鏈照樣驗得過。/ Behind a prune anchor, so the hash chain still verifies.
async fn prune(db: &Db, newest: i64) {
    if let Err(e) = audit_chain::keep_newest(db, Table::Gateway, newest, RETENTION_ROWS).await {
        tracing::warn!(error = %e, "audit log: cannot prune events");
    }
}

/// 維護指令換掉了大家在用的東西：跟網頁上按的寫同樣的行。伺服器可能正開著、用同一個資料庫。還沒有資料庫（第一次啟動之前）就沒有日誌可寫，
/// 也不建一個出來。寫不進去就在指令自己的輸出裡說：指令不開 log。
/// A maintenance command replaced what everybody uses: it writes the lines the web would. The server may be running on the same database. With no
/// database yet (before the first start) there is no log to write to, and none is made. What can't be written is said in the command's own output:
/// commands start no logging.
pub async fn from_a_command(config: &Config, lines: Vec<(&'static str, String)>) {
    if lines.is_empty() {
        return;
    }
    let write = async {
        let Some(db) = Db::open_existing(&config.db_path).await? else { return Ok(()) };
        db.audit.set_anchors_file(config.log_root.join(audit_chain::ANCHORS_FILE));
        let log = EventLog::of_a_command(config, db);
        for (kind, message) in lines {
            log.record(kind, None, None, None, message).await?;
        }
        anyhow::Ok(())
    };
    if let Err(e) = write.await {
        eoutln!("this could not be written to the audit log: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一個放在 `dir` 裡的設定：資料庫、文字檔、錨點檔都在那裡。/ A configuration whose database, text file and anchors file are in `dir`.
    fn config(dir: &std::path::Path) -> Config {
        let mut c = Config::from_env();
        c.db_path = dir.join("db.sqlite3");
        c.log_root = dir.join("logs");
        c.ssh_logs_path = c.log_root.join("ssh-gateway.log");
        c
    }

    async fn messages(db: &Db) -> Vec<String> {
        sqlx::query_scalar("SELECT message FROM telepy_gateway_event ORDER BY id").fetch_all(&db.read).await.unwrap()
    }

    #[tokio::test]
    async fn an_event_is_one_line_in_the_table_and_in_the_text_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let db = Db::open(&config.db_path).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let log = EventLog::new(&config, db.clone());
        log.event("site_settings", None, None, None, "nat renamed it\nto something".into()).await;
        log.record("site_settings", None, None, None, "x".repeat(MESSAGE_MAX_CHARS + 50)).await.unwrap();
        let lines = messages(&db).await;
        assert_eq!(lines[0], "nat renamed it to something");
        assert_eq!(lines[1].chars().count(), MESSAGE_MAX_CHARS + 1, "cut, with … for the rest");
        let text = std::fs::read_to_string(&config.ssh_logs_path).unwrap();
        let text: Vec<&str> = text.lines().map(|l| l.split_once("  ").unwrap().1).collect();
        assert_eq!(text, lines);
    }

    /// 寫不進資料庫：說得出來，文字檔那一行還是有。/ The database can't take it: that can be told, and the text file still has the line.
    #[tokio::test]
    async fn an_event_that_cannot_be_written_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let log = EventLog::new(&config, Db::open(&config.db_path).await.unwrap());
        assert!(log.record("site_settings", None, None, None, "no table yet".into()).await.is_err());
        assert!(std::fs::read_to_string(&config.ssh_logs_path).unwrap().ends_with("  no table yet\n"));
    }

    /// 維護指令：有資料庫就寫進去、鏈接得上，伺服器的文字檔不碰；沒有資料庫就什麼都不留下。
    /// A command writes to a database that is there, in its chain, and leaves the server's text file alone; without one it leaves nothing behind.
    #[tokio::test]
    async fn a_command_writes_to_a_database_that_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let lines = || vec![("datasets_updated", "one".to_string()), ("datasets_update_failed", "two".to_string())];
        from_a_command(&config, lines()).await;
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing was made");
        let db = Db::open(&config.db_path).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        EventLog::new(&config, db.clone()).event("datasets_updated", None, None, None, "the server's".into()).await;
        std::fs::remove_file(&config.ssh_logs_path).unwrap();
        from_a_command(&config, lines()).await;
        assert_eq!(messages(&db).await, ["the server's", "one", "two"]);
        assert!(!config.ssh_logs_path.exists());
        assert!(audit_chain::verify(&db).await.unwrap().ok);
    }
}
