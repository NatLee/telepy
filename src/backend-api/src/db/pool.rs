//! SQLite 連線池：一個「寫入」池（max 1 連線，寫入在 process 內序列化，避免 SQLITE_BUSY）
//! 加一個「讀取」池。WAL + busy_timeout 與 Django 版 settings 相同。
//! Two pools: a single-connection writer (serialises writes in-process) and a reader pool.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Connection, Sqlite, SqliteConnection, Transaction};

use crate::queue::Queue;

#[derive(Clone)]
pub struct Db {
    pub read: SqlitePool,
    pub write: SqlitePool,
    /// 稽核表雜湊鏈共用的狀態（所有 clone 一份）。/ What the audit hash chains share, one for all clones.
    pub audit: Arc<super::audit_chain::AuditChains>,
    /// 等著開始寫的（所有 clone 一份）。/ Those waiting to begin writing, one for all clones.
    pub queue: Arc<Queue>,
}

impl Db {
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::connect(path, true).await
    }

    /// 已經在那裡的資料庫，只是打開、不動它；還沒有就是 None，不建一個出來（維護指令用：第一次啟動之前也會跑，那裡的檔案也可能不是 Telepy 的）。
    /// The database that is there already, only opened and left as it is; None when there is none yet, and none is made (for maintenance commands:
    /// they also run before the first start, and the file found there may not be Telepy's).
    pub async fn open_existing(path: &Path) -> anyhow::Result<Option<Self>> {
        if !path.is_file() {
            return Ok(None);
        }
        Self::connect(path, false).await.map(Some)
    }

    async fn connect(path: &Path, create: bool) -> anyhow::Result<Self> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(create)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(20))
            .foreign_keys(false); // Django 建的表沒有 ON DELETE CASCADE；串聯刪除由程式負責。
        // WAL 記在檔案裡，設定它就是改那個檔案（空的也會寫進東西）。/ WAL is kept in the file, so setting it changes that file (an empty one gets written to).
        let opts = if create { opts.journal_mode(SqliteJournalMode::Wal) } else { opts };
        let write = connections(1).connect_with(opts.clone()).await?;
        let read = connections(8).connect_with(opts.read_only(false)).await?;
        Ok(Self { read, write, audit: Default::default(), queue: Default::default() })
    }

    /// 開一個寫入交易，寫入鎖從一開始就在手上，所以在裡面讀到的到提交為止都不會變。SQLite 自己要到第一次寫入才去拿鎖：先讀再寫的話，別的
    /// 程序（在伺服器旁邊執行的 `telepy-server` 指令）在那中間寫了，這個交易就再也寫不進去，等再久都一樣。所以寫入交易都從這裡開（有測試看著）。
    /// Opens a write transaction that holds the write lock from the start, so what is read in it stays true until the commit. SQLite by itself
    /// takes the lock only at the first write: when a transaction reads first and another process (a `telepy-server` command run beside the
    /// server) writes in between, it can never write any more, however long it waits. So every write transaction is opened here (a test
    /// watches over that).
    pub async fn begin_write(&self) -> sqlx::Result<Transaction<'static, Sqlite>> {
        let turn = async {
            let mut tx = self.write.begin().await?;
            take_write_lock(&mut tx).await?;
            Ok(tx)
        };
        self.queue.wait_for(turn).await
    }

    /// 有幾個在等著開始一個寫入交易（[`Queue`]）。/ How many are waiting to begin a write transaction ([`Queue`]).
    pub fn waiting_to_write(&self) -> usize {
        self.queue.waiting()
    }

    /// 測試用：記憶體資料庫（讀寫同一條連線才看得到同一份資料）。
    #[cfg(test)]
    pub async fn open_memory() -> anyhow::Result<Self> {
        let opts = SqliteConnectOptions::new()
            .filename(":memory:")
            .journal_mode(SqliteJournalMode::Memory);
        let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await?;
        Ok(Self { read: pool.clone(), write: pool, audit: Default::default(), queue: Default::default() })
    }

    /// 測試用（[`Db::open_memory`] 的那一條連線）：SQLite 每走約一百步就加一。看一個查詢會不會隨著歷史變長而變慢。
    /// For tests, on the one connection of [`Db::open_memory`]: goes up by one about every hundred steps SQLite takes,
    /// to see whether a query gets slower as a history grows.
    #[cfg(test)]
    pub async fn count_steps(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        let steps = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = steps.clone();
        self.read.acquire().await.unwrap().lock_handle().await.unwrap().set_progress_handler(100, move || {
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        });
        steps
    }
}

/// 最多 `max` 條連線的池。還在交易裡的連線不放回去，關掉，下一個人拿到新的：SQLite 有時會自己把整個交易退掉（磁碟滿了、讀寫出錯），sqlx 的 ROLLBACK 就失敗，
/// 從此以為那個交易還開著，之後的每一個都只是裡面的一段：說提交了，卻誰也看不到，重開就沒了。這是讀 sqlx-sqlite 0.8.6 得到的（`connection/worker.rs` 的
/// `Command::Rollback` 失敗時不減深度）：升級 sqlx 時再讀一次。
/// A pool of at most `max` connections. One still inside a transaction is closed instead of being put back, and the next caller gets a new one: SQLite sometimes ends
/// a whole transaction by itself (a full disk, an I/O error); sqlx's ROLLBACK then fails, it takes that transaction for open from there on, and every later one is only a
/// part of it: said to be committed, seen by nobody and gone at the next start. Read in sqlx-sqlite 0.8.6 (`Command::Rollback` in `connection/worker.rs` doesn't lower
/// the depth when it fails): read it again when sqlx is upgraded.
fn connections(max: u32) -> SqlitePoolOptions {
    SqlitePoolOptions::new().max_connections(max).after_release(|conn, _| {
        Box::pin(async move {
            if !conn.is_in_transaction() {
                return Ok(true);
            }
            // 沒提交就丟掉的交易只留了話要收回：等那件事做完再看。/ A transaction dropped without a commit has only left word to be rolled back: look again once that is done.
            conn.ping().await?;
            let over = !conn.is_in_transaction();
            if !over {
                tracing::warn!("closing a database connection: SQLite had ended its transaction by itself (is the disk full?)");
            }
            Ok(over)
        })
    })
}

/// 同 [`Db::begin_write`]，開在已經拿在手上的寫入連線上：提交之後還要做一件事才放手的人用（`db::tunnels::create_and`）。
/// As [`Db::begin_write`], on a write connection already held: for whoever has one more thing to do between the commit and letting go of it
/// (`db::tunnels::create_and`).
pub(super) async fn begin_write_on(writer: &mut SqliteConnection) -> sqlx::Result<Transaction<'_, Sqlite>> {
    let mut tx = writer.begin().await?;
    take_write_lock(&mut tx).await?;
    Ok(tx)
}

/// 這一句什麼都不改，但 SQLite 要拿到寫入鎖才執行它。不用 `begin_with("BEGIN IMMEDIATE")`：sqlx 0.8 在交易開始之後還要再等一步，
/// 在那一步被丟掉（請求的人走了）的話，沒有人收回那個交易，唯一的寫入連線從此就卡在裡面。這是讀 sqlx-sqlite 0.8.6 得到的
/// （`TransactionManager::begin` 在 worker 回覆之後還要等 `conn.lock_handle()`）：升級 sqlx 時，先重讀那個函式再決定要不要改這裡。
/// This changes nothing, but SQLite takes the write lock to run it. Not `begin_with("BEGIN IMMEDIATE")`: once the transaction
/// has begun sqlx 0.8 waits for one more step, and dropped there (the caller left) nobody ends that transaction: the only
/// write connection would stay inside it for good. Read in sqlx-sqlite 0.8.6 (`TransactionManager::begin` awaits
/// `conn.lock_handle()` after the worker has answered, and the worker rolls back only a begin nobody waited for the answer of):
/// when sqlx is upgraded, read that function again before changing this.
async fn take_write_lock(conn: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::query("UPDATE telepy_audit_anchor SET id = id WHERE FALSE").execute(conn).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::users::{self, NewUser};

    /// 在伺服器旁邊執行的指令（另一個程序）寫到一半，伺服器這時要建一個帳號：建帳號先看有沒有別人（第一位是管理員）再寫，它等對方寫完才看，
    /// 所以寫得進去，看到的也是真的。先看再去拿寫入鎖的話，看過的已經是舊的，SQLite 馬上說不行，等也沒有用。
    /// A command run beside the server (another process) is halfway through writing when the server makes an account. That looks whether there
    /// is anybody yet (the first one is an administrator) before it writes: it waits for the other to be done and looks then, so the write goes
    /// through and what it saw is true. Were it to look first and take the write lock after, what it saw would be old already, and SQLite
    /// refuses at once, however long one is willing to wait.
    #[tokio::test]
    async fn a_write_transaction_waits_for_other_processes_before_it_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite3");
        let (server, command) = (Db::open(&path).await.unwrap(), Db::open(&path).await.unwrap());
        crate::db::schema::ensure_schema(&server.write).await.unwrap();
        let mut writing = command.write.begin().await.unwrap();
        sqlx::query("INSERT INTO auth_user (password, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) VALUES ('', 1, 'ann', '', '', 1, 1, '', '')")
            .execute(&mut *writing)
            .await
            .unwrap();
        let bob = tokio::spawn(async move { users::create(&server, NewUser { username: "bob", password_hash: "", email: "", first_name: "", last_name: "" }).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        writing.commit().await.unwrap();
        assert!(!bob.await.unwrap().unwrap().is_superuser, "ann was the first");
    }

    /// 上面那件事對每一個寫入交易都要成立，所以都從 [`Db::begin_write`]（或 [`begin_write_on`]）開。
    /// The above has to hold for every write transaction, so all of them are opened by [`Db::begin_write`] (or [`begin_write_on`]).
    #[test]
    fn every_write_transaction_is_opened_here() {
        let tests = regex::Regex::new(r"(?ms)^#\[cfg\(test\)\]\n(?:pub(?:\(crate\))? )?mod \w+ \{.*?^\}").unwrap();
        let begins = regex::Regex::new(r"(\w+)\s*\.\s*begin(?:_with)?\([^)]*\)\s*\.\s*await").unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut left, mut folders) = (Vec::new(), vec![src.clone()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let file = path.strip_prefix(&src).unwrap().to_str().unwrap().replace('\\', "/");
                // 升級資料表的時候還沒有別人在用。/ Nobody else is at work yet while the tables are upgraded.
                if !file.ends_with(".rs") || file == "db/pool.rs" || file.starts_with("db/schema/") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                left.extend(begins.captures_iter(&tests.replace_all(&text, "")).filter(|found| &found[1] != "read").map(|found| format!("{file}: {}", &found[0])));
            }
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// SQLite 自己把整個交易退掉的時候（磁碟滿了、讀寫出錯；這裡是觸發器），sqlx 還以為它開著。那條連線不能再用：之後寫的都會在一個沒有人提交的交易裡，
    /// 別的連線看不到，重開就沒了。平常沒提交就丟掉的不用換連線：它自己的暫存表還在。
    /// When SQLite ends a whole transaction by itself (a full disk, an I/O error; here a trigger), sqlx still takes it for open. That connection must not be used
    /// again: what is written from then on would be in a transaction nobody commits, unseen by every other connection and gone at the next start. One dropped in the
    /// ordinary way costs no connection: its own temporary table is still there.
    #[tokio::test]
    async fn a_transaction_sqlite_ended_by_itself_does_not_stay_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let full = "CREATE TRIGGER full BEFORE INSERT ON telepy_tunnel_label WHEN NEW.label = 'one too many' BEGIN SELECT RAISE(ROLLBACK, 'disk full'); END";
        sqlx::query(full).execute(&db.write).await.unwrap();
        let put = async |label: &str, commit: bool| {
            let mut tx = db.begin_write().await.unwrap();
            let done = sqlx::query("INSERT INTO telepy_tunnel_label (tunnel_id, label) VALUES (1, ?)").bind(label).execute(&mut *tx).await.is_ok();
            if commit {
                tx.commit().await.unwrap();
            }
            done
        };
        sqlx::query("CREATE TEMP TABLE of_this_connection (id INTEGER)").execute(&db.write).await.unwrap();
        let same_one = async || sqlx::query_scalar::<_, bool>("SELECT COUNT(*) > 0 FROM sqlite_temp_master").fetch_one(&db.write).await.unwrap();
        let left_halfway = (put("left halfway", false).await, same_one().await);
        let ended_by_sqlite = (put("one too many", false).await, same_one().await);
        assert_eq!((left_halfway, ended_by_sqlite, put("after", true).await), ((true, true), (false, false), true));
        let there: Vec<String> = sqlx::query_scalar("SELECT label FROM telepy_tunnel_label").fetch_all(&db.read).await.unwrap();
        assert_eq!(there, ["after"]);
    }

    /// 只是打開已經在那裡的，不會動到它：空的檔案還是空的，用別種日誌的不會被換成 WAL，還沒有的不會被建出來。
    /// Opening what is there already leaves it alone: an empty file stays empty, one with another kind of journal isn't switched to WAL, and
    /// none is made when there is none.
    #[tokio::test]
    async fn opening_what_is_there_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (none, empty, old) = (dir.path().join("none"), dir.path().join("empty"), dir.path().join("old"));
        std::fs::write(&empty, b"").unwrap();
        let made = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&old).create_if_missing(true).journal_mode(SqliteJournalMode::Delete)).await.unwrap();
        sqlx::query("CREATE TABLE kept (id INTEGER)").execute(&made).await.unwrap();
        made.close().await;
        assert!(Db::open_existing(&none).await.unwrap().is_none() && !none.exists());
        for path in [&empty, &old] {
            let before = std::fs::read(path).unwrap();
            let db = Db::open_existing(path).await.unwrap().unwrap();
            for pool in [&db.write, &db.read] {
                sqlx::query("SELECT COUNT(*) FROM sqlite_master").execute(pool).await.unwrap();
                pool.close().await;
            }
            assert!(std::fs::read(path).unwrap() == before, "{}", path.display());
        }
    }
}
