//! 稽核日誌只有這裡在寫：`telepy_gateway_event` 的一列（Logs 頁與 API 讀的），加上 `ssh-gateway.log` 裡一行 sshd 風格的文字（給運維看）。
//! gateway、webhook 服務、每小時的清理共用同一份（`Gateway::event_log`）。維護指令（`telepy-server geoip` 這些）自己開一份，只寫資料庫
//! （[`from_a_command`]）：文字檔是伺服器的，第二個程式拿著自己的輪替檔，會把伺服器開著的那個改名。
//! The audit log is written here and nowhere else: a row of `telepy_gateway_event` (what the Logs pages and the API read) and an
//! sshd-style line in `ssh-gateway.log` (for operators). The gateway, the webhook service and the hourly clean-up share one
//! (`Gateway::event_log`). A maintenance command (`telepy-server geoip` and the like) opens its own, which writes to the database only
//! ([`from_a_command`]): the text file is the server's, and a second program with its own rotating file would rename the one the server has open.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use sqlx::{Sqlite, SqliteConnection, Transaction};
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

/// 一個改動的那幾行，寫在它的交易裡：一起成立，行的順序就是改動的順序。寫不進去就不要提交；提交之後叫 [`Self::committed`]，文字檔才有它們。
/// 自己開交易的才用它（[`EventLog::lines`]），其他的用 [`LoggedChange`]。
/// The lines of a change, in its transaction: they hold together, and the lines are in the order of the changes. When one can't be written, don't
/// commit; after the commit call [`Self::committed`], and only then does the text file have them. Only for who opens the transaction by itself
/// ([`EventLog::lines`]); everybody else uses [`LoggedChange`].
pub struct Lines {
    log: Arc<EventLog>,
    /// 每一行，和它在表裡的那一列（沒寫進表裡的沒有）。/ Every line, and its row in the table (none for one that isn't there).
    told: Vec<(Option<i64>, String)>,
    /// false = 只寫文字檔（[`EventLog::take_back`] 的第二次）。/ False: the text file alone (the second try of [`EventLog::take_back`]).
    in_the_table: bool,
}

impl Lines {
    /// `conn` 是那個改動的交易。通道那時候的 port 跟著記下來，之後換了號碼、整條刪了也還查得到。
    /// `conn` is that change's transaction. The port the tunnel has by then is kept with the line, for when its number changes or it is gone.
    pub async fn tell(&mut self, conn: &mut SqliteConnection, kind: &str, tunnel_id: Option<i64>, line: &str) -> sqlx::Result<()> {
        self.tell_about(conn, None, kind, tunnel_id, line).await
    }

    /// 同 [`Self::tell`]，說的是 `about`（[`EventLog::event_about`]）。/ Like [`Self::tell`], and it is about `about` ([`EventLog::event_about`]).
    pub async fn tell_about(&mut self, conn: &mut SqliteConnection, about: Option<i64>, kind: &str, tunnel_id: Option<i64>, line: &str) -> sqlx::Result<()> {
        let port = match tunnel_id.filter(|_| self.in_the_table) {
            Some(id) => crate::db::tunnels::number_of(&mut *conn, id).await?.and_then(|port| u16::try_from(port).ok()),
            None => None,
        };
        let (message, row) = row(about, kind, None, port, tunnel_id, line);
        let id = if self.in_the_table { Some(audit_chain::append_on(conn, Table::Gateway, &row).await?) } else { None };
        self.told.push((id, message));
        Ok(())
    }

    /// 改動提交了。剩下的是清舊的，和文字檔裡的那幾行。/ The change is committed. What is left is clearing old rows, and the lines in the text file.
    pub async fn committed(self) {
        for (id, message) in self.told {
            if let Some(id) = id.filter(|_| self.log.prune_is_due()) {
                prune(&self.log.db, id).await;
            }
            self.log.text(&message).await;
        }
    }
}

/// 一個改動和它在日誌裡的那幾行，同一個寫入交易：一起成立，行的順序就是改動的順序，伺服器停在哪裡都不會改了卻沒說。先開（[`EventLog::change`]），
/// 再問這個人能不能改、東西還在不在：答案到提交為止都不會變。這段時間 `db.read` 讀到的是已經提交的；拿著它的時候不能用 `db.write`，也不能用
/// [`EventLog::event`]：都會等自己。還沒提交就丟掉的話，什麼都沒改。
/// A change and its lines in the log, one write transaction: they hold together, the lines are in the order of the changes, and wherever the
/// server stops nothing is changed without a word. Opened first ([`EventLog::change`]); whether this person may, and whether the thing is still
/// there, is asked afterwards, and the answer holds until the commit. Meanwhile `db.read` reads what is committed, and neither `db.write` nor
/// [`EventLog::event`] may be used: both would wait for it. Dropped without a commit, nothing has changed.
pub struct LoggedChange {
    tx: Transaction<'static, Sqlite>,
    lines: Lines,
}

impl LoggedChange {
    pub fn conn(&mut self) -> &mut SqliteConnection {
        &mut self.tx
    }

    /// 交易和那幾行分開拿，給自己又寫又記的那一步（[`Lines::tell`]）。/ The transaction and the lines apart, for a step that both writes and tells ([`Lines::tell`]).
    pub fn parts(&mut self) -> (&mut SqliteConnection, &mut Lines) {
        (&mut *self.tx, &mut self.lines)
    }

    pub async fn tell(&mut self, kind: &str, tunnel_id: Option<i64>, line: &str) -> sqlx::Result<()> {
        self.lines.tell(&mut self.tx, kind, tunnel_id, line).await
    }

    /// 同 [`Self::tell`]，說的是 `about`（[`EventLog::event_about`]）。/ Like [`Self::tell`], and it is about `about` ([`EventLog::event_about`]).
    pub async fn tell_about(&mut self, about: Option<i64>, kind: &str, tunnel_id: Option<i64>, line: &str) -> sqlx::Result<()> {
        self.lines.tell_about(&mut self.tx, about, kind, tunnel_id, line).await
    }

    pub async fn commit(self) -> sqlx::Result<()> {
        self.tx.commit().await?;
        self.lines.committed().await;
        Ok(())
    }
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
        self.event_about(None, kind, peer, port, tunnel_id, message).await;
    }

    /// 同 [`Self::event`]，說的是一個人（`about`）：他做的，或對他的東西做的（他的 session 被誰結束了、他的權限怎麼變）。那個人讀得到這一行，通道不歸他管也一樣；
    /// 別的看得到通道的人讀不到（[`super::readers`]）。
    /// Like [`Self::event`], about a person (`about`): what they did, or what was done to what is theirs (who ended their session, how their access changed). They
    /// may read the line on a tunnel they don't manage too, and nobody else who only sees that tunnel may ([`super::readers`]).
    pub async fn event_about(&self, about: Option<i64>, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) {
        let _ = self.write(row(about, kind, peer, port, tunnel_id, &message)).await;
    }

    /// 同 [`Self::event`]，寫不進資料庫時說為什麼。/ Like [`Self::event`], and says why when the database can't take it.
    pub async fn record(&self, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: String) -> anyhow::Result<()> {
        self.write(row(None, kind, peer, port, tunnel_id, &message)).await
    }

    async fn write(&self, (message, row): (String, Row)) -> anyhow::Result<()> {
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

    /// 開始一個改動，寫入的鎖從這裡起在手上。/ Begins a change; the write lock is held from here on.
    pub async fn change(self: &Arc<Self>) -> sqlx::Result<LoggedChange> {
        Ok(LoggedChange { tx: self.db.begin_write().await?, lines: self.lines() })
    }

    /// 給 Telepy 自己收回的東西（洩漏的登入、沒有人管得了的 token 和排程）：跟別的改動一樣做；做不成就不寫那幾行再做一次，不然能進來的東西會一直留著，也沒有人在那裡
    /// 看到錯誤。整個重來，因為寫不進一行的時候，SQLite 可能把那個改動也一起退掉了（磁碟滿了）。寫不進去的那幾行在後端自己的 log 和文字檔裡。有人要求的改動不用這個：
    /// 他會聽到為什麼沒改成。
    /// For what Telepy takes back by itself (a leaked sign-in, a token or a schedule nobody answers for): made like any other change, and when that fails once more without
    /// its lines, or what lets somebody in would stay, with nobody there to see the error. All of it anew, because a line that can't be written may have taken the change
    /// with it (what SQLite does when the disk is full). The lines are then in the backend's own log and in the text file. Not for a change somebody asks for: they hear why
    /// it wasn't made.
    pub async fn take_back<T, E: From<sqlx::Error> + std::fmt::Debug>(self: &Arc<Self>, work: impl AsyncFnOnce(&mut LoggedChange) -> Result<T, E> + Copy) -> Result<T, E> {
        match self.make(true, work).await {
            Ok(done) => Ok(done),
            Err(e) => {
                tracing::warn!(error = ?e, "audit log: cannot record what is being taken back; taking it back all the same");
                self.make(false, work).await
            }
        }
    }

    async fn make<T, E: From<sqlx::Error>>(self: &Arc<Self>, in_the_table: bool, work: impl AsyncFnOnce(&mut LoggedChange) -> Result<T, E>) -> Result<T, E> {
        let mut change = self.change().await?;
        change.lines.in_the_table = in_the_table;
        let done = work(&mut change).await?;
        change.commit().await?;
        Ok(done)
    }

    /// 給自己開交易的改動（[`Lines`]）。/ For a change that opens its transaction by itself ([`Lines`]).
    pub fn lines(self: &Arc<Self>) -> Lines {
        Lines { log: self.clone(), told: Vec::new(), in_the_table: true }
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

/// 資料庫的那一列：欄位，和各放什麼。/ The row for the database: its columns, and what goes into each.
type Row = Vec<(&'static str, Field)>;

/// 資料庫的那一列，和收成一行、剪到長度的訊息。/ The row for the database, and the message made one line and cut to its length.
fn row(about: Option<i64>, kind: &str, peer: Option<SocketAddr>, port: Option<u16>, tunnel_id: Option<i64>, message: &str) -> (String, Row) {
    debug_assert!(kinds::KINDS.contains(&kind), "{kind} is not listed in gateway/kinds.rs");
    debug_assert!(about.is_some() || !kinds::ABOUT_SOMEBODY.contains(&kind), "{kind} is about somebody: say whom (gateway/kinds.rs)");
    let message = crate::util::clip(&crate::util::one_line(message), MESSAGE_MAX_CHARS);
    // 說到誰才寫那一欄：維護指令會在新版伺服器第一次啟動之前跑，那時資料庫還沒有它。/ That column only when it is about somebody: a command also runs before a new version's first start, and the database hasn't got it then.
    let about = about.map(|person| ("about_user_id", Field::Int(Some(person))));
    let row = [
        ("at", Field::text(crate::util::now_db())),
        ("event", Field::text(kind)),
        ("peer", Field::Text(peer.map(|p| p.to_string()))),
        ("port", Field::Int(port.map(i64::from))),
        ("tunnel_id", Field::Int(tunnel_id)),
        ("message", Field::text(message.as_str())),
    ];
    (message, row.into_iter().chain(about).collect())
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

    /// 改動和它的那幾行：提交了就都在，照說的順序；沒提交就都沒有，文字檔裡也沒有。
    /// A change and its lines: once committed all of it is there, in the order told; without a commit none of it, nor in the text file.
    #[tokio::test]
    async fn a_change_and_its_lines_hold_together() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let db = Db::open(&config.db_path).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let log = Arc::new(EventLog::new(&config, db.clone()));
        for (commit, there) in [(false, &[][..]), (true, &["nat made it", "nat named it"][..])] {
            let mut change = log.change().await.unwrap();
            sqlx::query("INSERT INTO telepy_tunnel_label (tunnel_id, label) VALUES (1, 'prod')").execute(change.conn()).await.unwrap();
            for line in ["nat made it", "nat named it"] {
                change.tell("site_settings", None, line).await.unwrap();
            }
            if commit { change.commit().await.unwrap() } else { drop(change) }
            let labels: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_tunnel_label").fetch_one(&db.read).await.unwrap();
            let text = std::fs::read_to_string(&config.ssh_logs_path).unwrap_or_default();
            assert_eq!((labels, messages(&db).await, text.lines().count()), (i64::from(commit), there.iter().map(|l| l.to_string()).collect(), there.len()));
        }
        assert!(audit_chain::verify(&db).await.unwrap().ok);
    }

    /// 一行說的是誰，跟著那一行存起來，直接寫的和改動裡的都是；說的是誰不在鏈上，鏈照樣驗得過。
    /// Whom a line is about is kept with it, for one written by itself and for one of a change; that is no part of the chain, which still verifies.
    #[tokio::test]
    async fn a_line_says_whom_it_is_about() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let db = Db::open(&config.db_path).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let log = Arc::new(EventLog::new(&config, db.clone()));
        log.event_about(Some(7), "terminal_open", None, Some(40001), Some(1), "ann opened a terminal".into()).await;
        log.event("forward", None, Some(40001), Some(1), "the device is there".into()).await;
        let mut change = log.change().await.unwrap();
        change.tell_about(Some(8), "share", Some(1), "nat shared it with bob").await.unwrap();
        change.tell("tunnel_created", Some(1), "nat made it").await.unwrap();
        change.commit().await.unwrap();
        let told: Vec<(String, Option<i64>)> = sqlx::query_as("SELECT message, about_user_id FROM telepy_gateway_event ORDER BY id").fetch_all(&db.read).await.unwrap();
        let want = [("ann opened a terminal", Some(7)), ("the device is there", None), ("nat shared it with bob", Some(8)), ("nat made it", None)];
        assert_eq!(told, want.map(|(line, about)| (line.to_string(), about)));
        assert!(audit_chain::verify(&db).await.unwrap().ok);
    }

    /// 日誌寫不進去的時候：有人要求的改動跟著不成立；Telepy 自己收回的照樣成立，那一行只在文字檔裡。寫到一半的那一列（雜湊寫不進去）不會留在鏈上；SQLite 連那個改動都一起
    /// 退掉（磁碟滿了）也一樣收回。日誌好好的時候，收回的跟別的一樣有它的一行。
    /// When the log can't take a line: a change somebody asked for doesn't hold either, and what Telepy takes back by itself holds, its line in the text file alone.
    /// No row that was half written (its hash refused) stays in the chain, and it is taken back as well when SQLite ends the whole transaction (what a full disk does). With
    /// nothing wrong with the log, what is taken back has its line like anything else.
    #[tokio::test]
    async fn what_telepy_takes_back_holds_without_its_line() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let db = Db::open(&config.db_path).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let log = Arc::new(EventLog::new(&config, db.clone()));
        log.event("site_settings", None, None, None, "before".into()).await;
        let label = async |change: &mut LoggedChange, tunnel: i64, line: &str| {
            sqlx::query("INSERT INTO telepy_tunnel_label (tunnel_id, label) VALUES (?, ?)").bind(tunnel).bind(line).execute(change.conn()).await?;
            change.tell("site_settings", None, line).await
        };
        log.take_back(async |change| label(change, 2, "ALL WELL").await).await.unwrap();
        for (refused, how) in [("INSERT", "ABORT"), ("UPDATE", "ABORT"), ("INSERT", "ROLLBACK")] {
            sqlx::query(&format!("CREATE TRIGGER no_lines BEFORE {refused} ON telepy_gateway_event BEGIN SELECT RAISE({how}, 'no room'); END")).execute(&db.write).await.unwrap();
            let line = &format!("{refused} {how}");
            let mut asked_for = log.change().await.unwrap();
            assert!(label(&mut asked_for, 1, line).await.is_err(), "{line}");
            drop(asked_for);
            log.take_back(async |change| label(change, 2, line).await).await.unwrap();
            sqlx::query("DROP TRIGGER no_lines").execute(&db.write).await.unwrap();
        }
        log.event("site_settings", None, None, None, "after".into()).await;
        let changed: Vec<(i64, String)> = sqlx::query_as("SELECT tunnel_id, label FROM telepy_tunnel_label ORDER BY label").fetch_all(&db.read).await.unwrap();
        assert_eq!(changed, ["ALL WELL", "INSERT ABORT", "INSERT ROLLBACK", "UPDATE ABORT"].map(|label| (2, label.to_string())));
        assert_eq!(messages(&db).await, ["before", "ALL WELL", "after"]);
        let text = std::fs::read_to_string(&config.ssh_logs_path).unwrap();
        assert_eq!(text.lines().map(|l| l.split_once("  ").unwrap().1).collect::<Vec<_>>(), ["before", "ALL WELL", "INSERT ABORT", "UPDATE ABORT", "INSERT ROLLBACK", "after"]);
        assert!(audit_chain::verify(&db).await.unwrap().ok);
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
        // 新版的指令在新版伺服器第一次啟動之前跑：資料庫還沒有後來才加的那一欄，照樣寫得進去。
        // A new version's command run before the new server's first start: the database hasn't got the column added since, and it is written all the same.
        sqlx::query("ALTER TABLE telepy_gateway_event DROP COLUMN about_user_id").execute(&db.write).await.unwrap();
        from_a_command(&config, lines()).await;
        assert_eq!(messages(&db).await, ["the server's", "one", "two", "one", "two"]);
    }
}
