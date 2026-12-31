//! 稽核紀錄的雜湊鏈：`telepy_gateway_event` / `telepy_sign_in_event` / `telepy_ai_audit_event` 每一列存
//! `prev_hash`（上一列的 hash）與 `hash = SHA-256(prev_hash, id, 欄位…)`，改一列、刪中間一列、調換順序都會斷鏈。
//! 修剪（列數上限、90 天保留）前先寫一筆 `prune` 錨點（被刪的最新一列的 id + hash），驗證從最新的 prune 錨點接著走。
//! 鏈頭每 10 分鐘（以及每次修剪後）附加到 DB 外的 `<log_root>/audit-anchors.log`（JSON lines）並記一筆 `checkpoint`
//! 錨點：就算有人改完內容再把整條鏈重算一遍，檔案裡的舊鏈頭也對不上。升級前的列 hash 為 NULL，鏈從第一筆有 hash 的列開始。
//! 重新封存（[`reseal`]，管理員知道原因之後）：把現在的列重算成一條完好的鏈，錨點檔附加一行 `reseal`（誰、為什麼），
//! 它之前的行不再比對；資料庫另記一筆 `telepy_audit_reseal`。兩邊都有的 reseal 行才算數。
//!
//! Hash chain over the three audit tables. Every row stores `prev_hash` and `hash = SHA-256(prev_hash, id,
//! fields…)`, so editing, deleting or reordering rows breaks the chain. Pruning first writes a `prune` anchor
//! (id + hash of the newest deleted row); verification resumes from the newest one. The chain head is appended
//! every 10 minutes (and after each prune) to `<log_root>/audit-anchors.log` outside the database, so rewriting
//! the whole chain after an edit is still caught. Rows written before the upgrade keep NULL hashes.
//! Re-sealing ([`reseal`], once an admin knows the cause) re-hashes the rows as they are into an intact chain and
//! appends a `reseal` line (who, why) to the anchors file; earlier lines are no longer compared. The database keeps
//! a `telepy_audit_reseal` row too, and only a reseal line that both sides know counts.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, Sqlite, SqliteConnection, Transaction};
use tokio::io::AsyncWriteExt;

use super::Db;
use crate::util::{now_db, Locked};

/// 外部錨點檔名（放在 `log_root` 底下）。/ Anchors file name, under `log_root`.
pub const ANCHORS_FILE: &str = "audit-anchors.log";
/// 多久把鏈頭寫到外部錨點檔一次。/ How often the chain heads go to the anchors file.
pub const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(600);
/// 驗證時一次讀幾列。/ Rows per verification batch.
const VERIFY_BATCH: i64 = 5000;
const HASH_DOMAIN: &[u8] = b"telepy-audit-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    Gateway,
    SignIn,
    AiAudit,
}

pub const TABLES: [Table; 3] = [Table::Gateway, Table::SignIn, Table::AiAudit];

impl Table {
    pub fn name(self) -> &'static str {
        match self {
            Table::Gateway => "telepy_gateway_event",
            Table::SignIn => "telepy_sign_in_event",
            Table::AiAudit => "telepy_ai_audit_event",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        TABLES.into_iter().find(|t| t.name() == name)
    }

    /// 進 hash 的欄位（不含 id / prev_hash / hash），順序固定；v1 格式。之後新增的欄位不進 hash。
    /// Columns covered by the hash (v1 format), in this order. Columns added later are not covered.
    pub fn fields(self) -> &'static [&'static str] {
        match self {
            Table::Gateway => &["at", "event", "peer", "port", "tunnel_id", "message"],
            Table::SignIn => &["at", "user_id", "ok", "method", "second_factor", "ip", "user_agent", "reason"],
            Table::AiAudit => &[
                "at", "user_id", "grant_id", "client_name", "tool", "tunnel_id", "session_id", "target_username", "detail", "ok", "exit_code",
                "duration_ms", "bytes_out", "error", "ip",
            ],
        }
    }

    /// `CAST(col AS TEXT), …`：寫入與驗證都讓 SQLite 自己把值轉成文字，兩邊一定一致。
    /// Both writing and verifying let SQLite render the values as text, so they always agree.
    fn select_fields(self) -> String {
        self.fields().iter().map(|c| format!("CAST(\"{c}\" AS TEXT)")).collect::<Vec<_>>().join(", ")
    }
}

/// 一個欄位值（寫入用）。/ A column value for [`append`].
#[derive(Debug, Clone)]
pub enum Field {
    Text(Option<String>),
    Int(Option<i64>),
    Bool(bool),
}

impl Field {
    pub fn text(s: impl Into<String>) -> Self {
        Field::Text(Some(s.into()))
    }
    pub fn opt_text(s: Option<&str>) -> Self {
        Field::Text(s.map(str::to_string))
    }
}

/// 長度前綴，免得 `"ab","c"` 與 `"a","bc"` 算出同一個 hash。/ Length-prefixed so field boundaries count.
fn put(h: &mut Sha256, v: Option<&str>) {
    match v {
        None => h.update([0u8]),
        Some(s) => {
            h.update([1u8]);
            h.update((s.len() as u64).to_be_bytes());
            h.update(s.as_bytes());
        }
    }
}

/// 一列的 hash：SHA-256(版本, prev_hash, id, 欄位數, 每個欄位)，小寫 hex。/ Row hash, lowercase hex.
pub fn row_hash(prev_hash: Option<&str>, id: i64, fields: &[Option<&str>]) -> String {
    let mut h = Sha256::new();
    h.update(HASH_DOMAIN);
    put(&mut h, prev_hash);
    h.update(id.to_be_bytes());
    h.update((fields.len() as u64).to_be_bytes());
    for f in fields {
        put(&mut h, *f);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 所有 [`Db`] 的 clone 共用的：錨點檔在哪裡、鏈 id、最近一次驗證。鏈頭不在這裡：它只有資料庫裡那一份（[`writing`]）。
/// Shared by every clone of a [`Db`]: where the anchors file is, the chain id, the latest verification. Not the chains'
/// heads: those are in the database and nowhere else ([`writing`]).
#[derive(Default)]
pub struct AuditChains {
    anchors_file: RwLock<Option<PathBuf>>,
    /// 這個資料庫的鏈 id（第一次用時讀或建）。/ This database's chain id, read or created on first use.
    chain_id: RwLock<Option<String>>,
    /// 最近一次完整驗證的結果與時間（背景每次 checkpoint 後驗一次；伺服器狀態頁拿它，不必每次走完整條鏈）。
    /// The latest full verification and when it ran (the background loop verifies after every checkpoint; the
    /// Server health page reuses it instead of walking every chain on each visit).
    verified: RwLock<Remembered>,
    /// 正等著忙碌的資料庫的每一列，各自從什麼時候等起（[`writing`]）。/ Each row that waits for a busy database now, with the moment it began to ([`writing`]).
    waiting: Mutex<Vec<Began>>,
    /// 輪到誰重新封存（[`AuditChains::reseal_turn`]）。/ Whose turn it is to re-seal ([`AuditChains::reseal_turn`]).
    resealing: tokio::sync::Mutex<()>,
}

/// 一列開始等的那一刻：算等了多久用的，和牆上的時間（哪一次等待，給確認用）。/ The moment a row began to wait: for how long it has, and by the clock (which wait this is, for an acknowledgement).
type Began = (std::time::Instant, i64);

/// 等著寫的一列；丟掉 = 不等了（寫進去了，或呼叫的人走了）。/ A row waiting to be written; dropped = no longer waiting (written, or its caller left).
struct Waits<'a>(&'a AuditChains, Began);

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        let mut waiting = self.0.waiting.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mine) = waiting.iter().position(|began| *began == self.1) {
            waiting.swap_remove(mine);
        }
    }
}

/// 現在等著的那幾列。/ The rows that wait now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptWaiting {
    pub rows: usize,
    /// 等最久的那一列等了多久。/ For how long the one that has waited longest has.
    pub long: Duration,
    /// 它從什麼時候等起（unix 秒）：同一次等待是同一個數字。/ Since when it has (unix seconds): one and the same wait is one and the same number.
    pub since: i64,
}

/// 記著的驗證。`after` 之前開始的不記：它看到的是更早的樣子。/ The remembered verification. One that began before `after` isn't kept: it saw an earlier state.
#[derive(Default)]
struct Remembered {
    after: Option<std::time::Instant>,
    latest: Option<Verified>,
}

/// 一次完整驗證的結果。/ One full verification's result.
#[derive(Debug, Clone)]
pub struct Verified {
    pub report: Report,
    pub at: chrono::DateTime<chrono::Utc>,
}

impl AuditChains {
    /// 最近一次完整驗證（沒有 = 這個程序還沒驗過）。/ The latest full verification, if this process ran one.
    pub fn last_verified(&self) -> Option<Verified> {
        self.verified.read().ok().and_then(|g| g.latest.clone())
    }
    /// 記下 `began` 開始的那次驗證；已經知道更晚的事就不記。/ Remember the verification that began at `began`, unless something later is known already.
    fn remember_verified(&self, began: std::time::Instant, v: Verified) {
        if let Ok(mut g) = self.verified.write() {
            if g.after.is_none_or(|after| began >= after) {
                *g = Remembered { after: Some(began), latest: Some(v) };
            }
        }
    }
    /// 重新封存改了鏈或錨點檔之後：在這之前開始的驗證都不算數，記著的和還在走的都是。
    /// After a re-seal changed the chains or the anchors file: no verification that began before now counts, neither the remembered one nor one still going on.
    fn forget_verified(&self) {
        if let Ok(mut g) = self.verified.write() {
            *g = Remembered { after: Some(std::time::Instant::now()), latest: None };
        }
    }
    /// 重新封存一次一個人，從驗證之前就拿著：兩個人各自驗到同一個問題的話，會各封存一次，留下兩筆紀錄。
    /// Re-sealing is done by one at a time, who holds this from before verifying: two who each found the same problem would each re-seal it, and leave two records.
    pub async fn reseal_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.resealing.lock().await
    }
    fn waits(&self, began: Began) -> Waits<'_> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).push(began);
        Waits(self, began)
    }
    /// 現在有幾列等著忙碌的資料庫，等最久的等了多久；None = 沒有。它們都還在這個程序的記憶體裡：伺服器這時候停下來，就沒了。
    /// How many rows wait for a busy database now, and for how long the one that has waited longest has; None = none. They are in
    /// this process's memory only: were the server to stop now, they would be gone.
    pub fn waiting(&self) -> Option<KeptWaiting> {
        let waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let (began, since) = waiting.iter().min_by_key(|(began, _)| *began)?;
        Some(KeptWaiting { rows: waiting.len(), long: began.elapsed(), since: *since })
    }
    pub fn set_anchors_file(&self, path: PathBuf) {
        if let Ok(mut g) = self.anchors_file.write() {
            *g = Some(path);
        }
    }
    pub fn anchors_file(&self) -> Option<PathBuf> {
        self.anchors_file.read().ok().and_then(|g| g.clone())
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// 改鏈的都從這裡開始：先拿到 SQLite 的寫入鎖，才讀鏈現在長什麼樣子。寫這條鏈的不只這個程序（在伺服器旁邊執行的
/// `telepy-server reset-password` 也寫），所以鏈頭每次都從資料庫讀，不記在記憶體裡：記著的話，別人寫了一列之後就是舊的，下一列
/// 接在它後面，鏈從此驗不過。先讀再拿鎖也不行：中間插進來的那一列看不到。
/// Whatever changes a chain starts here: SQLite's write lock first, and only then a look at the chain as it is. This process is
/// not the only one writing it (`telepy-server reset-password`, run beside the server, does too), so the head is read from the
/// database every time and never remembered: a remembered one is out of date once somebody else wrote a row, the next row would
/// be linked to it, and the chain would never verify again. Nor may the look come before the lock: a row slipping in between
/// would be missed.
async fn writing(db: &Db) -> sqlx::Result<Transaction<'static, Sqlite>> {
    writing_for(db, false).await
}

/// 同 [`writing`]；`a_row` = 等著的是一列新的紀錄（不是修剪、checkpoint、重新封存）：只有那種算在「等著的幾列」裡。
/// As [`writing`]; `a_row` = what waits is a new row (not a pruning, a checkpoint or a re-seal): only those count among the rows kept waiting.
async fn writing_for(db: &Db, a_row: bool) -> sqlx::Result<Transaction<'static, Sqlite>> {
    // 等不到就再等：連線池等 30 秒、SQLite 等 20 秒就放棄，重新封存一張很長的表可能更久，要記的那一列不能因此不見。
    // Wait again when it takes too long: the pool gives up after 30 seconds and SQLite after 20, and re-sealing a long table can
    // take longer. The row to be recorded must not be lost for it.
    // 等著的那一列算在 `AuditChains::waiting`，伺服器狀態頁看得到：等多久都不放棄，所以要有人看得到它在等。
    // A row that waits is counted in `AuditChains::waiting`, which the Server health page shows: it never gives up, so somebody
    // has to be able to see it waiting.
    // 從開始等的那一刻算起，不是從第一次聽到「忙」算起：那已經是二三十秒之後了。/ Counted from the moment the wait began, not from the first
    // "busy" it heard: that comes twenty or thirty seconds later.
    let began = (std::time::Instant::now(), chrono::Utc::now().timestamp());
    let (mut told, mut waits) = (false, None);
    loop {
        match db.begin_write().await {
            Err(e) if busy(&e) => {
                if !std::mem::replace(&mut told, true) {
                    tracing::warn!(error = %e, "audit chain: the database is busy; still waiting for it");
                }
                if a_row && waits.is_none() {
                    waits = Some(db.audit.waits(began));
                }
            }
            done => return done,
        }
    }
}

/// 等不到寫入：這個程序的那一條連線有人拿著，或別的程序拿著寫入鎖（SQLITE_BUSY 和它的延伸碼）。
/// Writing had to wait too long: this process's one connection is taken, or another process holds the write lock (SQLITE_BUSY and
/// its extended codes).
fn busy(e: &sqlx::Error) -> bool {
    let code = e.as_database_error().and_then(|e| e.code()).and_then(|code| code.parse::<u32>().ok());
    matches!(e, sqlx::Error::PoolTimedOut) || code.is_some_and(|code| code & 0xff == 5)
}

/// 下一列要接上的雜湊：最後一列的；表被修剪到空了，就是最後一個 prune 錨點的。
/// The hash the next row links to: the last row's, or the newest prune anchor's when pruning emptied the table.
async fn head(conn: &mut SqliteConnection, table: Table) -> sqlx::Result<Option<String>> {
    let last: Option<Option<String>> = sqlx::query_scalar(&format!("SELECT hash FROM {} ORDER BY id DESC LIMIT 1", table.name())).fetch_optional(&mut *conn).await?;
    match last {
        Some(hash) => Ok(hash),
        None => Ok(newest_prune(conn, table).await?.and_then(|(_, hash)| hash)),
    }
}

/// 這張表最新的 prune 錨點：刪掉的最後一列（id 與 hash）。沒修剪過就沒有。/ The table's newest prune anchor: the last row
/// that was removed (id and hash). None when it was never pruned.
pub(super) async fn newest_prune(conn: &mut SqliteConnection, table: Table) -> sqlx::Result<Option<(i64, Option<String>)>> {
    // 'prune' 寫在句子裡，不用參數：部分索引（`telepy_audit_anchor_prune`）才用得上。/ 'prune' is written out, not bound: only
    // then can the partial index (`telepy_audit_anchor_prune`) be used.
    sqlx::query_as("SELECT row_id, row_hash FROM telepy_audit_anchor WHERE table_name = ? AND kind = 'prune' ORDER BY id DESC LIMIT 1")
        .bind(table.name())
        .fetch_optional(conn)
        .await
}

/// 只留最新的 `keep` 列：`newest` = 剛寫進去的那一列。id 連著編（鏈只從頭剪），所以往回數就好，不必走過要留的每一列。
/// Keep only the newest `keep` rows; `newest` = the row just written. Ids run on without gaps (the chain is only cut at
/// its start), so counting back is enough: the rows that stay need not be walked.
pub async fn keep_newest(db: &Db, table: Table, newest: i64, keep: i64) -> sqlx::Result<u64> {
    match newest.saturating_sub(keep) {
        last @ 1.. => prune_through(db, table, last).await,
        _ => Ok(0),
    }
}

/// 寫入一列並接上鏈（同一個 transaction 裡算好 prev_hash / hash）。回傳新列 id。
/// Insert one row and chain it (prev_hash / hash stored in the same transaction). Returns the new id.
pub async fn append(db: &Db, table: Table, values: &[(&str, Field)]) -> sqlx::Result<i64> {
    let mut tx = writing_for(db, true).await?;
    let id = append_on(&mut tx, table, values).await?;
    tx.commit().await?;
    Ok(id)
}

/// 同 [`append`]，寫在呼叫者的寫入交易裡：那個交易成立，這一列才在鏈上。出錯時不能提交：那一列可能已經在，卻還沒有雜湊。
/// As [`append`], in the caller's write transaction: the row is in the chain once that commits. On an error it must not: the row may be
/// there already, without its hash.
pub async fn append_on(conn: &mut SqliteConnection, table: Table, values: &[(&str, Field)]) -> sqlx::Result<i64> {
    let prev = head(&mut *conn, table).await?;
    let cols = values.iter().map(|(c, _)| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let marks = vec!["?"; values.len()].join(", ");
    let sql = format!("INSERT INTO {} ({cols}) VALUES ({marks})", table.name());
    let mut q = sqlx::query(&sql);
    for (_, v) in values {
        q = match v {
            Field::Text(s) => q.bind(s.clone()),
            Field::Int(i) => q.bind(*i),
            Field::Bool(b) => q.bind(*b),
        };
    }
    let id = q.execute(&mut *conn).await?.last_insert_rowid();
    let row = sqlx::query(&format!("SELECT {} FROM {} WHERE id = ?", table.select_fields(), table.name())).bind(id).fetch_one(&mut *conn).await?;
    let texts: Vec<Option<String>> = (0..table.fields().len()).map(|i| row.try_get::<Option<String>, _>(i)).collect::<Result<_, _>>()?;
    let refs: Vec<Option<&str>> = texts.iter().map(|s| s.as_deref()).collect();
    let hash = row_hash(prev.as_deref(), id, &refs);
    sqlx::query(&format!("UPDATE {} SET prev_hash = ?, hash = ? WHERE id = ?", table.name()))
        .bind(&prev)
        .bind(&hash)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(id)
}

/// 刪掉 id ≤ `max_id` 的列；先在同一個 transaction 寫 prune 錨點（被刪的最新一列）。之後寫一次外部 checkpoint。
/// Delete rows with id ≤ `max_id`, writing a prune anchor for the newest deleted row in the same transaction;
/// then checkpoint the head to the anchors file. Returns how many rows went.
pub async fn prune_through(db: &Db, table: Table, max_id: i64) -> sqlx::Result<u64> {
    let deleted = {
        let mut tx = writing(db).await?;
        let newest: Option<(i64, Option<String>)> = sqlx::query_as(&format!("SELECT id, hash FROM {} WHERE id <= ? ORDER BY id DESC LIMIT 1", table.name()))
            .bind(max_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some((row_id, row_hash)) = newest else { return Ok(0) };
        insert_anchor(&mut tx, table, "prune", row_id, row_hash.as_deref()).await?;
        let n = sqlx::query(&format!("DELETE FROM {} WHERE id <= ?", table.name())).bind(row_id).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        n
    };
    if let Err(e) = checkpoint(db, table).await {
        tracing::warn!(table = table.name(), error = %e, "audit chain: checkpoint after prune failed");
    }
    Ok(deleted)
}

async fn insert_anchor(conn: &mut SqliteConnection, table: Table, kind: &str, row_id: i64, row_hash: Option<&str>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO telepy_audit_anchor (at, table_name, kind, row_id, row_hash) VALUES (?, ?, ?, ?, ?)")
        .bind(now_db())
        .bind(table.name())
        .bind(kind)
        .bind(row_id)
        .bind(row_hash)
        .execute(conn)
        .await?;
    Ok(())
}

/// 外部錨點檔的一行。`db` = 寫這行的資料庫的鏈 id；沒有的是這個欄位出現前寫的（照樣比對）。
/// `reseal` = 這行是一次重新封存（id 對得上 `telepy_audit_reseal`）：它之前同一張表的行作廢；`by` / `note` 給讀檔的人看。
/// One line of the anchors file. `db` = the chain id of the database that wrote it; lines without one predate
/// the field and are still compared. `reseal` = this line re-seals the table (the id matches a
/// `telepy_audit_reseal` row): the table's earlier lines are set aside; `by` / `note` are for whoever reads the file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointLine {
    pub at: String,
    pub table: String,
    pub row_id: i64,
    pub row_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reseal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 附加一行到錨點檔（資料夾不在就建）。/ Append one line to the anchors file, creating its folder.
async fn write_line(path: &std::path::Path, line: &CheckpointLine) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut f = tokio::fs::OpenOptions::new().create(true).append(true).open(path).await?;
    f.write_all(format!("{}\n", serde_json::to_string(line)?).as_bytes()).await?;
    f.flush().await?;
    Ok(())
}

/// 讀這個資料庫的鏈 id（唯讀；還沒有 = None）。/ This database's chain id, read only (None = not created yet).
pub async fn chain_id(db: &Db) -> sqlx::Result<Option<String>> {
    if let Some(id) = db.audit.chain_id.read().ok().and_then(|g| g.clone()) {
        return Ok(Some(id));
    }
    let id: Option<Option<String>> =
        sqlx::query_scalar("SELECT row_hash FROM telepy_audit_anchor WHERE kind = 'chain' ORDER BY id LIMIT 1").fetch_optional(&db.read).await?;
    let id = id.flatten();
    if let (Some(v), Ok(mut g)) = (&id, db.audit.chain_id.write()) {
        *g = Some(v.clone());
    }
    Ok(id)
}

/// 鏈 id：沒有就產生一個隨機的存起來（`telepy_audit_anchor` 的 `chain` 列；兩邊同時建時取最早那列，所以冪等）。
/// 換掉或還原資料庫後，錨點檔裡舊資料庫寫的行就認得出來、不再拿來比。
/// The chain id, created once (a `chain` row in `telepy_audit_anchor`; concurrent creators both read the
/// earliest row back, so it is idempotent). Lets verification tell lines written by a previous database apart.
pub async fn ensure_chain_id(db: &Db) -> sqlx::Result<String> {
    if let Some(id) = chain_id(db).await? {
        return Ok(id);
    }
    let new: String = {
        use rand::RngCore;
        let mut b = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut b);
        b.iter().map(|x| format!("{x:02x}")).collect()
    };
    sqlx::query("INSERT INTO telepy_audit_anchor (at, table_name, kind, row_id, row_hash) VALUES (?, '', 'chain', 0, ?)")
        .bind(now_db())
        .bind(&new)
        .execute(&db.write)
        .await?;
    let id: Option<String> =
        sqlx::query_scalar("SELECT row_hash FROM telepy_audit_anchor WHERE kind = 'chain' ORDER BY id LIMIT 1").fetch_one(&db.write).await?;
    let id = id.unwrap_or(new);
    if let Ok(mut g) = db.audit.chain_id.write() {
        *g = Some(id.clone());
    }
    Ok(id)
}

/// 把這張表目前的鏈頭附加到外部錨點檔並記一筆 checkpoint 錨點。表是空的或鏈頭沒有 hash（舊列）就略過。
/// Append the table's current head to the anchors file and record a checkpoint anchor. Skipped when the
/// table is empty or its head predates the chain.
pub async fn checkpoint(db: &Db, table: Table) -> anyhow::Result<Option<CheckpointLine>> {
    // 在自己的 task 裡做完：等它的人走了的話，寫入鎖放掉了，那一行卻可能還在往檔案裡寫。
    // In a task of its own, to the end: if whoever waits for it left, the write lock would be let go while the line may still be on
    // its way into the file.
    let db = db.clone();
    tokio::spawn(async move { write_head(&db, table).await }).await?
}

async fn write_head(db: &Db, table: Table) -> anyhow::Result<Option<CheckpointLine>> {
    // 先拿鏈 id（寫入池只有一條連線，不能在下面拿著連線時再要一條）。檔案也在 `writing` 裡寫：檔案裡各行的順序才會跟鏈的變化一致。
    // Chain id first: the write pool has one connection, held below. The file is written within `writing` too, so its lines
    // come in the order in which the chain changed.
    let chain = ensure_chain_id(db).await?;
    let mut tx = writing(db).await?;
    let head: Option<(i64, Option<String>)> = sqlx::query_as(&format!("SELECT id, hash FROM {} ORDER BY id DESC LIMIT 1", table.name())).fetch_optional(&mut *tx).await?;
    let Some((row_id, Some(row_hash))) = head else { return Ok(None) };
    let line = CheckpointLine { at: now_rfc3339(), table: table.name().to_string(), row_id, row_hash, db: Some(chain), reseal: None, by: None, note: None };
    if let Some(path) = db.audit.anchors_file() {
        write_line(&path, &line).await?;
    }
    insert_anchor(&mut tx, table, "checkpoint", line.row_id, Some(&line.row_hash)).await?;
    tx.commit().await?;
    Ok(Some(line))
}

pub async fn checkpoint_all(db: &Db) {
    for t in TABLES {
        if let Err(e) = checkpoint(db, t).await {
            tracing::warn!(table = t.name(), error = %e, "audit chain: checkpoint failed");
        }
    }
}

/// 背景：開機時與之後每 [`CHECKPOINT_INTERVAL`] 寫一次 checkpoint，接著完整驗證一次並記住結果
/// （伺服器狀態頁打開時就用這份，[`verify_recent`]）。
/// Checkpoint at start and every interval, then verify everything once and remember the result (what the Server
/// health page shows on open, see [`verify_recent`]).
pub async fn run(db: Db) {
    loop {
        checkpoint_all(&db).await;
        if let Err(e) = verify(&db).await {
            tracing::warn!(error = %e, "audit chain: background verification failed");
        }
        tokio::time::sleep(CHECKPOINT_INTERVAL).await;
    }
}

/// 背景驗證的結果在這麼久之內都算新（多一分鐘給背景那一輪自己要花的時間）。
/// How long the background verification counts as current (one extra minute for the round itself).
pub const VERIFIED_FRESH: Duration = Duration::from_secs(CHECKPOINT_INTERVAL.as_secs() + 60);

/// 最近 `max_age` 內驗過就用那份，否則現在驗一次。/ The latest verification when younger than `max_age`, else verify now.
pub async fn verify_recent(db: &Db, max_age: Duration) -> anyhow::Result<Verified> {
    if let Some(v) = db.audit.last_verified() {
        let age = chrono::Utc::now().signed_duration_since(v.at);
        if age >= chrono::Duration::zero() && age.to_std().is_ok_and(|a| a <= max_age) {
            return Ok(v);
        }
    }
    let at = chrono::Utc::now();
    let report = verify(db).await?;
    Ok(Verified { report, at })
}

/// 讀外部錨點檔（不存在 = 沒有 checkpoint；壞掉的行略過）。/ Read the anchors file; missing = none.
pub async fn read_checkpoints(db: &Db) -> std::io::Result<Vec<CheckpointLine>> {
    let Some(path) = db.audit.anchors_file() else { return Ok(Vec::new()) };
    let text = match tokio::fs::read_to_string(&path).await {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(text.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect())
}

/// 一張表的驗證結果。`reason`：hash_mismatch（內容被改）、link_mismatch（前一列不見或順序被換）、
/// missing_hash（鏈開始後出現沒有 hash 的列）、checkpoint_mismatch（與外部錨點不符：整條鏈被重算過）、
/// checkpoint_missing（外部錨點記的列不見了：尾端被刪）。
/// Verification result for one table; `reason` is one of the codes above.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TableReport {
    pub table: String,
    pub ok: bool,
    pub checked: u64,
    pub first_id: Option<i64>,
    pub last_id: Option<i64>,
    pub unhashed_before: u64,
    pub broken_at: Option<i64>,
    pub reason: Option<String>,
    pub checkpoints_checked: u64,
    pub checkpoints_mismatched: u64,
    /// 鏈本身最早的問題（列 id + hash_mismatch / link_mismatch / missing_hash）。/ The chain's own first issue.
    pub chain_broken_at: Option<i64>,
    pub chain_reason: Option<String>,
    /// 鏈本身有問題的列數。/ How many rows break the chain.
    pub chain_issues: u64,
    /// 與外部錨點最早的不符（checkpoint_mismatch / checkpoint_missing）。/ The first mismatch with the anchors file.
    pub checkpoint_broken_at: Option<i64>,
    pub checkpoint_reason: Option<String>,
    /// 錨點檔裡別的資料庫寫的行（沒比對）。/ Anchors-file lines written by another database (not compared).
    pub checkpoints_foreign: u64,
    /// 被重新封存作廢的行（沒比對）。/ Lines set aside by a re-seal (not compared).
    pub checkpoints_retired: u64,
    /// 這張表最近一次重新封存。/ The table's latest re-seal.
    pub last_reseal: Option<ResealRecord>,
}

impl TableReport {
    /// 決定「是不是同一個問題」的欄位（不含會隨時間長大的計數，如 checked）。
    /// The parts that say whether it is the same problem (not counts that grow on their own, like `checked`).
    pub fn issue_key(&self) -> String {
        let o = |v: Option<i64>| v.map(|v| v.to_string()).unwrap_or_default();
        format!(
            "{}|{}|{}|{}|{}|{}|{}",
            self.table,
            o(self.chain_broken_at),
            self.chain_reason.as_deref().unwrap_or(""),
            self.chain_issues,
            o(self.checkpoint_broken_at),
            self.checkpoint_reason.as_deref().unwrap_or(""),
            self.checkpoints_mismatched
        )
    }
}

/// 驗證結果的指紋：每張有問題的表的問題組成；之後同一張表再有列被改、更多 checkpoint 對不上或尾端被刪都會變。
/// 16 個 hex 字元。/ Fingerprint of a verification result over every failing table's issues: a later edit in
/// the same table, more mismatching checkpoints or a truncated tail all change it. 16 hex characters.
pub fn fingerprint(report: &Report) -> String {
    let parts: Vec<String> = report.tables.iter().filter(|t| !t.ok).map(TableReport::issue_key).collect();
    let mut h = Sha256::new();
    h.update(b"telepy-audit-issues-v1");
    for p in &parts {
        put(&mut h, Some(p));
    }
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub ok: bool,
    pub tables: Vec<TableReport>,
}

/// 驗證三張表（外部錨點檔讀自 `db.audit`）。/ Verify all three tables against the chain and the anchors file.
/// 三張表同時走：各自一個 task（雜湊與解碼才真的分到不同執行緒）、各用 read pool 的一條連線；
/// 結果記在 `db.audit`（[`AuditChains::last_verified`]）。
/// The three tables are walked at the same time, each in its own task (so hashing and decoding really run on
/// different threads) with its own read-pool connection; the result is remembered in `db.audit`
/// ([`AuditChains::last_verified`]).
pub async fn verify(db: &Db) -> anyhow::Result<Report> {
    verify_telling(db, |_, _| {}).await
}

/// [`verify`]，邊走邊告訴 `far` 三張表加起來走了幾列、共幾列。/ [`verify`], telling `far` as it goes how many rows of the three tables were gone through, and of how many.
pub async fn verify_telling(db: &Db, far: impl Fn(u64, u64) + Send + Sync + 'static) -> anyhow::Result<Report> {
    let (began, started) = (std::time::Instant::now(), chrono::Utc::now());
    let lines = read_checkpoints(db).await?;
    let ours = chain_id(db).await?;
    // 表不在（還沒升級的舊資料庫，doctor 直接開的）= 沒有重新封存過。/ No table yet (an older database) = never re-sealed.
    let reseals = list_reseals(db).await.unwrap_or_default();
    let walked = Arc::new(Walked::of(db, &TABLES, far).await?);
    let walks = TABLES.map(|t| {
        let (cps, foreign) = lines_of(&lines, t, ours.as_deref());
        let (retired, active) = split_retired(&cps, &confirmed(&reseals, t));
        let active: Vec<CheckpointLine> = active.iter().map(|l| (*l).clone()).collect();
        let last_reseal = reseals.iter().rev().find(|x| x.table == t.name()).cloned();
        let (db, walked) = (db.clone(), walked.clone());
        tokio::spawn(async move {
            let refs: Vec<&CheckpointLine> = active.iter().collect();
            let mut r = verify_table(&db, t, &refs, &walked).await?;
            r.checkpoints_foreign = foreign;
            r.checkpoints_retired = retired;
            r.last_reseal = last_reseal;
            Ok::<_, sqlx::Error>(r)
        })
    });
    let mut tables = Vec::with_capacity(TABLES.len());
    for walk in futures::future::join_all(walks).await {
        tables.push(walk.map_err(|e| anyhow::anyhow!("audit chain verification task: {e}"))??);
    }
    let report = Report { ok: tables.iter().all(|t| t.ok), tables };
    // 時間記開始的時候：之後寫的列不在這份結果裡。/ Stamped with the start: rows written later are not in it.
    db.audit.remember_verified(began, Verified { report: report.clone(), at: started });
    Ok(report)
}

/// 走過幾列、共幾列：一開始說 0（第一批還沒走完、還在等著寫入時，也看得出到了哪一步），之後每走完一批告訴 `far` 一次。三張表同時走也加在同一個
/// 數目上，在鎖裡說，所以不會愈說愈少。
/// How many rows were gone through, of how many: `far` is told none at first (which step it is shows before the first batch is through, and while it waits to
/// write), then after every batch. Tables walked at the same time add to one number, and it is said while the lock is held, so it never goes back.
struct Walked<F> {
    of: u64,
    n: Mutex<u64>,
    far: F,
}

impl<F: Fn(u64, u64)> Walked<F> {
    async fn of(db: &Db, tables: &[Table], far: F) -> sqlx::Result<Self> {
        let mut of = 0u64;
        for t in tables {
            let rows: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {}", t.name())).fetch_one(&db.read).await?;
            of = of.saturating_add(rows.unsigned_abs());
        }
        far(0, of);
        Ok(Self { of, n: Mutex::new(0), far })
    }

    fn more(&self, rows: usize) {
        let mut n = self.n.locked();
        *n = n.saturating_add(rows as u64);
        // 走的時候又寫進來的列也走到了：總數跟著長。/ Rows written meanwhile are walked too: the total grows with them.
        (self.far)(*n, self.of.max(*n));
    }
}

/// 一張表在錨點檔裡屬於這個資料庫的行（檔案順序；沒有 `db` 的舊行算），以及別的資料庫寫的行數。
/// The table's lines that belong to this database (file order; legacy lines without `db` count), and how many
/// another database wrote.
fn lines_of<'a>(lines: &'a [CheckpointLine], table: Table, ours: Option<&str>) -> (Vec<&'a CheckpointLine>, u64) {
    let (mine, foreign): (Vec<&CheckpointLine>, Vec<&CheckpointLine>) =
        lines.iter().filter(|l| l.table == table.name()).partition(|l| l.db.is_none() || l.db.as_deref() == ours);
    (mine, foreign.len() as u64)
}

/// 資料庫裡有紀錄的重新封存 id（這張表的）。/ The table's re-seal ids the database knows.
fn confirmed(reseals: &[ResealRecord], table: Table) -> HashSet<&str> {
    reseals.iter().filter(|r| r.table == table.name()).map(|r| r.reseal_id.as_str()).collect()
}

/// 純函式：最後一個資料庫也有紀錄的 reseal 行之前的行作廢；回傳（作廢幾行, 還要比對的行，從那個 reseal 行起）。
/// 只在檔案裡、資料庫沒有的 reseal 行作廢不了誰，自己跟別的行一樣要比：可能是寫檔之後資料庫那步失敗（那時鏈本來就有問題），也可能
/// 是還原了封存之前的備份，那它就是後來那幾列不見了的證據。
/// Pure: lines before the last reseal line the database also knows are set aside; returns (how many, the lines
/// still compared, starting with that reseal line). A reseal line only the file knows sets nothing aside and is compared like
/// any other: the database step may have failed after the file was written (the chain was at fault then anyway), or a backup
/// from before the re-seal was restored, and then the line is what shows that the later rows are gone.
pub fn split_retired<'l, 'a>(lines: &'l [&'a CheckpointLine], confirmed: &HashSet<&str>) -> (u64, &'l [&'a CheckpointLine]) {
    match lines.iter().rposition(|l| l.reseal.as_deref().is_some_and(|id| confirmed.contains(id))) {
        Some(i) => (i as u64, lines.get(i..).unwrap_or_default()),
        None => (0, lines),
    }
}

/// 一次重新封存的一張表（`telepy_audit_reseal` 的一列；同一次的幾張表共用 `reseal_id`）。
/// One table of one re-seal (a `telepy_audit_reseal` row; the tables of one re-seal share `reseal_id`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, sqlx::FromRow)]
pub struct ResealRecord {
    pub reseal_id: String,
    /// RFC 3339 `…Z`
    pub at: String,
    #[sqlx(rename = "table_name")]
    pub table: String,
    /// 封存後的鏈頭（0 = 表裡沒有有 hash 的列）。/ The head afterwards (0 = no hashed rows).
    pub row_id: i64,
    /// 重算了幾列、從哪一列起。/ Rows re-hashed, and the first one.
    pub rehashed: i64,
    pub from_row: Option<i64>,
    /// 作廢的錨點檔行數。/ Anchors-file lines set aside.
    pub retired: i64,
    /// 封存前的問題（`doctor` 的說法）。/ The problem it covered, as the doctor put it.
    pub problem: String,
    pub user_id: Option<i64>,
    pub username: String,
    pub note: String,
}

/// 全部重新封存紀錄，舊的在前。/ Every re-seal record, oldest first.
pub async fn list_reseals(db: &Db) -> sqlx::Result<Vec<ResealRecord>> {
    sqlx::query_as(
        "SELECT reseal_id, at, table_name, row_id, rehashed, from_row, retired, problem, user_id, username, note FROM telepy_audit_reseal ORDER BY id",
    )
    .fetch_all(&db.read)
    .await
}

/// 重新封存要做的事（一張表）。/ What re-sealing one table would do.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ResealPlan {
    pub table: String,
    /// 要重算的列數、第一列。/ Rows to re-hash and the first one.
    pub rehash: u64,
    pub from_row: Option<i64>,
    /// 會作廢的錨點檔行數。/ Anchors-file lines that would be set aside.
    pub retire: u64,
}

/// 重算的走法：從最新的 prune 錨點起依 id 算每列該有的 prev_hash / hash（鏈開始前沒有 hash 的舊列不動，與驗證一樣）；
/// `write` 時把不同的列改掉。回傳不同的列數、第一列、之後的鏈頭（最後一列有 hash 的）。
/// The re-hash walk: from the newest prune anchor, compute each row's prev_hash / hash in id order (rows from before
/// the chain keep NULL, as in verification); with `write`, store the ones that differ. Returns how many differ, the
/// first one and the head afterwards (the last hashed row).
struct Rehash {
    rows: u64,
    from_row: Option<i64>,
    head: Option<(i64, String)>,
}

async fn rehash(conn: &mut SqliteConnection, table: Table, write: bool, walked: &Walked<impl Fn(u64, u64)>) -> sqlx::Result<Rehash> {
    let anchor = newest_prune(conn, table).await?;
    let mut cursor = anchor.as_ref().map(|a| a.0).unwrap_or(0);
    let mut expected_prev: Option<String> = anchor.and_then(|a| a.1);
    let mut out = Rehash { rows: 0, from_row: None, head: None };
    let mut started = false;
    let n_fields = table.fields().len();
    let sql = format!("SELECT id, prev_hash, hash, {} FROM {} WHERE id > ? ORDER BY id LIMIT ?", table.select_fields(), table.name());
    let update = format!("UPDATE {} SET prev_hash = ?, hash = ? WHERE id = ?", table.name());
    loop {
        let rows = sqlx::query(&sql).bind(cursor).bind(VERIFY_BATCH).fetch_all(&mut *conn).await?;
        if rows.is_empty() {
            break;
        }
        let mut changes: Vec<(Option<String>, String, i64)> = Vec::new();
        for row in &rows {
            let id: i64 = row.try_get(0)?;
            let prev: Option<String> = row.try_get(1)?;
            let hash: Option<String> = row.try_get(2)?;
            cursor = id;
            if hash.is_none() && !started {
                expected_prev = None;
                continue;
            }
            started = true;
            let mut texts: Vec<Option<String>> = Vec::with_capacity(n_fields);
            for i in 0..n_fields {
                texts.push(row.try_get(i.saturating_add(3))?);
            }
            let refs: Vec<Option<&str>> = texts.iter().map(|s| s.as_deref()).collect();
            let new = row_hash(expected_prev.as_deref(), id, &refs);
            if prev != expected_prev || hash.as_deref() != Some(new.as_str()) {
                out.rows = out.rows.saturating_add(1);
                out.from_row.get_or_insert(id);
                if write {
                    changes.push((expected_prev.clone(), new.clone(), id));
                }
            }
            expected_prev = Some(new.clone());
            out.head = Some((id, new));
        }
        for (prev, hash, id) in changes {
            sqlx::query(&update).bind(prev).bind(hash).bind(id).execute(&mut *conn).await?;
        }
        walked.more(rows.len());
    }
    Ok(out)
}

/// 試算重新封存（不寫入）：每張表要重算幾列、會作廢幾行錨點檔；`far` 同 [`verify_telling`]，只算這幾張表。
/// Dry run: rows to re-hash and lines to set aside per table; `far` as in [`verify_telling`], over these tables alone.
pub async fn reseal_plan(db: &Db, tables: &[Table], far: impl Fn(u64, u64) + Send + Sync) -> anyhow::Result<Vec<ResealPlan>> {
    if tables.is_empty() {
        return Ok(Vec::new());
    }
    let walked = Walked::of(db, tables, far).await?;
    let lines = read_checkpoints(db).await?;
    let ours = chain_id(db).await?;
    let reseals = list_reseals(db).await?;
    let mut out = Vec::new();
    for &t in tables {
        let (cps, _) = lines_of(&lines, t, ours.as_deref());
        let (_, active) = split_retired(&cps, &confirmed(&reseals, t));
        let mut tx = db.read.begin().await?;
        let walk = rehash(&mut tx, t, false, &walked).await?;
        tx.commit().await?;
        out.push(ResealPlan { table: t.name().to_string(), rehash: walk.rows, from_row: walk.from_row, retire: active.len() as u64 });
    }
    Ok(out)
}

/// 誰、為什麼重新封存。/ Who re-seals, and why.
pub struct ResealBy<'a> {
    pub user_id: Option<i64>,
    pub username: &'a str,
    pub note: &'a str,
}

/// 重新封存幾張表（呼叫端給每張表封存前的問題）：把現在的列重算成完好的鏈、錨點檔附加一行 `reseal`（之前的行作廢）、
/// 記一筆 `telepy_audit_reseal`。每張表在自己的 transaction 裡做：先重算，再寫錨點檔，最後 commit——寫檔失敗就整張表
/// 不動；commit 失敗留下的那行資料庫不認得，不算數。改的是證據的基準，不是證據本身：原來的列內容不會回來。
/// Re-seal tables (the caller passes each table's problem): re-hash the rows as they are into an intact chain,
/// append a `reseal` line to the anchors file (earlier lines are set aside) and record a `telepy_audit_reseal` row.
/// Each table in its own transaction: re-hash, write the file line, then commit — a failed file write
/// leaves the table untouched, and a line left by a failed commit is unknown to the database, so it does not count.
/// It changes the baseline, not the evidence: edited rows do not come back. `far`: as in [`reseal_plan`].
pub async fn reseal(db: &Db, targets: &[(Table, String)], by: &ResealBy<'_>, far: impl Fn(u64, u64) + Send + Sync) -> anyhow::Result<Vec<ResealRecord>> {
    let walked = Walked::of(db, &targets.iter().map(|t| t.0).collect::<Vec<_>>(), far).await?;
    // 鏈 id、錨點檔、舊紀錄先讀（寫入池只有一條連線）。/ Chain id, file and records first (the write pool has one connection).
    let chain = ensure_chain_id(db).await?;
    let lines = read_checkpoints(db).await?;
    let reseals = list_reseals(db).await?;
    let reseal_id: String = {
        use rand::RngCore;
        let mut b = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut b);
        b.iter().map(|x| format!("{x:02x}")).collect()
    };
    let mut out = Vec::new();
    for (table, problem) in targets {
        let table = *table;
        let (cps, _) = lines_of(&lines, table, Some(&chain));
        let (_, active) = split_retired(&cps, &confirmed(&reseals, table));
        let retired = active.len() as i64;
        let mut tx = writing(db).await?;
        let walk = rehash(&mut tx, table, true, &walked).await?;
        let (row_id, row_hash) = walk.head.clone().unwrap_or((0, String::new()));
        let at = now_rfc3339();
        let line = CheckpointLine {
            at: at.clone(),
            table: table.name().to_string(),
            row_id,
            row_hash: row_hash.clone(),
            db: Some(chain.clone()),
            reseal: Some(reseal_id.clone()),
            by: Some(by.username.to_string()),
            note: Some(by.note.to_string()),
        };
        let written = match db.audit.anchors_file() {
            Some(path) => write_line(&path, &line).await,
            None => Ok(()),
        };
        // 那一行從現在起就要比對，之後的步驟沒成也一樣；寫的時候出錯，也可能已經寫進去了。
        // That line is compared from now on, even when the steps after it fail; and one that failed while being written may be there all the same.
        db.audit.forget_verified();
        written?;
        let record = ResealRecord {
            reseal_id: reseal_id.clone(),
            at,
            table: table.name().to_string(),
            row_id,
            rehashed: walk.rows as i64,
            from_row: walk.from_row,
            retired,
            problem: problem.clone(),
            user_id: by.user_id,
            username: by.username.to_string(),
            note: by.note.to_string(),
        };
        sqlx::query(
            "INSERT INTO telepy_audit_reseal (reseal_id, at, table_name, row_id, row_hash, rehashed, from_row, retired, problem, user_id, username, note) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&record.reseal_id)
        .bind(&record.at)
        .bind(&record.table)
        .bind(record.row_id)
        .bind((!row_hash.is_empty()).then_some(&row_hash))
        .bind(record.rehashed)
        .bind(record.from_row)
        .bind(record.retired)
        .bind(&record.problem)
        .bind(record.user_id)
        .bind(&record.username)
        .bind(&record.note)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        db.audit.forget_verified();
        out.push(record);
    }
    Ok(out)
}

/// 依 id 順序分批走一張表（一個讀 transaction，快照一致），重算每列 hash、檢查 prev_hash 連結與外部 checkpoint。
/// Walk one table in id order in batches inside one read transaction (consistent snapshot).
async fn verify_table(db: &Db, table: Table, checkpoints: &[&CheckpointLine], walked: &Walked<impl Fn(u64, u64)>) -> sqlx::Result<TableReport> {
    let mut tx = db.read.begin().await?;
    let anchor = newest_prune(&mut tx, table).await?;
    let start = anchor.as_ref().map(|a| a.0).unwrap_or(0);
    let mut expected_prev: Option<String> = anchor.and_then(|a| a.1);
    // row_id → 外部錨點記的 hash（同一列可能被記多次）。/ Checkpointed hashes per row id.
    let mut wanted: BTreeMap<i64, Vec<&str>> = BTreeMap::new();
    for c in checkpoints.iter().filter(|c| c.row_id > start) {
        wanted.entry(c.row_id).or_default().push(&c.row_hash);
    }

    let mut r = TableReport {
        table: table.name().to_string(),
        ok: true,
        checked: 0,
        first_id: None,
        last_id: None,
        unhashed_before: 0,
        broken_at: None,
        reason: None,
        checkpoints_checked: 0,
        checkpoints_mismatched: 0,
        chain_broken_at: None,
        chain_reason: None,
        chain_issues: 0,
        checkpoint_broken_at: None,
        checkpoint_reason: None,
        checkpoints_foreign: 0,
        checkpoints_retired: 0,
        last_reseal: None,
    };
    let mut chain_issue: Option<(i64, &'static str)> = None;
    let mut cp_issue: Option<(i64, &'static str)> = None;
    let mut started = false;
    let mut cursor = start;
    let n_fields = table.fields().len();
    let sql = format!("SELECT id, prev_hash, hash, {} FROM {} WHERE id > ? ORDER BY id LIMIT ?", table.select_fields(), table.name());
    loop {
        let rows = sqlx::query(&sql).bind(cursor).bind(VERIFY_BATCH).fetch_all(&mut *tx).await?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            let id: i64 = row.try_get(0)?;
            let prev: Option<String> = row.try_get(1)?;
            let hash: Option<String> = row.try_get(2)?;
            cursor = id;
            let Some(hash) = hash else {
                if started {
                    r.chain_issues = r.chain_issues.saturating_add(1);
                    chain_issue.get_or_insert((id, "missing_hash"));
                } else {
                    r.unhashed_before = r.unhashed_before.saturating_add(1);
                }
                expected_prev = None;
                continue;
            };
            started = true;
            r.checked = r.checked.saturating_add(1);
            r.first_id.get_or_insert(id);
            r.last_id = Some(id);
            let link_bad = prev != expected_prev;
            if link_bad {
                chain_issue.get_or_insert((id, "link_mismatch"));
            }
            let mut texts: Vec<Option<String>> = Vec::with_capacity(n_fields);
            for i in 0..n_fields {
                texts.push(row.try_get(i.saturating_add(3))?);
            }
            let refs: Vec<Option<&str>> = texts.iter().map(|s| s.as_deref()).collect();
            let hash_bad = row_hash(prev.as_deref(), id, &refs) != hash;
            if hash_bad {
                chain_issue.get_or_insert((id, "hash_mismatch"));
            }
            if link_bad || hash_bad {
                r.chain_issues = r.chain_issues.saturating_add(1);
            }
            if let Some(hs) = wanted.remove(&id) {
                for h in hs {
                    r.checkpoints_checked = r.checkpoints_checked.saturating_add(1);
                    if h != hash {
                        r.checkpoints_mismatched = r.checkpoints_mismatched.saturating_add(1);
                        cp_issue.get_or_insert((id, "checkpoint_mismatch"));
                    }
                }
            }
            expected_prev = Some(hash);
        }
        walked.more(rows.len());
    }
    tx.commit().await?;
    // 剩下的 checkpoint：記的列已經不在了（不是被修剪掉的，那些 id ≤ start 已排除）。
    // Leftover checkpoints point at rows that are gone (pruned ones were excluded above).
    for (id, hs) in wanted {
        r.checkpoints_checked = r.checkpoints_checked.saturating_add(hs.len() as u64);
        r.checkpoints_mismatched = r.checkpoints_mismatched.saturating_add(hs.len() as u64);
        // 尾端被刪時鏈本身看不出來，只有外部錨點知道。/ A truncated tail is only visible through the anchors.
        if cp_issue.is_none_or(|c| id < c.0) {
            cp_issue = Some((id, "checkpoint_missing"));
        }
    }
    r.chain_broken_at = chain_issue.map(|c| c.0);
    r.chain_reason = chain_issue.map(|c| c.1.to_string());
    r.checkpoint_broken_at = cp_issue.map(|c| c.0);
    r.checkpoint_reason = cp_issue.map(|c| c.1.to_string());
    let first = match (chain_issue, cp_issue) {
        (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
        (a, b) => a.or(b),
    };
    if let Some((id, reason)) = first {
        r.ok = false;
        r.broken_at = Some(id);
        r.reason = Some(reason.to_string());
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_length_prefixed_and_binds_everything() {
        let a = row_hash(None, 1, &[Some("ab"), Some("c")]);
        assert_eq!(a.len(), 64);
        assert_ne!(a, row_hash(None, 1, &[Some("a"), Some("bc")]));
        assert_ne!(a, row_hash(None, 2, &[Some("ab"), Some("c")]));
        assert_ne!(a, row_hash(Some(""), 1, &[Some("ab"), Some("c")]));
        assert_ne!(row_hash(None, 1, &[None]), row_hash(None, 1, &[Some("")]));
        assert_ne!(row_hash(None, 1, &[Some("x"), None]), row_hash(None, 1, &[None, Some("x")]));
        assert_eq!(a, row_hash(None, 1, &[Some("ab"), Some("c")]));
    }

    async fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        db.audit.set_anchors_file(dir.path().join("logs").join(ANCHORS_FILE));
        (dir, db)
    }

    async fn gw(db: &Db, msg: &str) -> i64 {
        gw_at(db, &now_db(), msg).await
    }

    async fn gw_at(db: &Db, at: &str, msg: &str) -> i64 {
        append(db, Table::Gateway, &[("at", Field::text(at)), ("event", Field::text("accepted")), ("port", Field::Int(Some(22))), ("message", Field::text(msg))]).await.unwrap()
    }

    async fn report(db: &Db, t: Table) -> TableReport {
        verify(db).await.unwrap().tables.into_iter().find(|r| r.table == t.name()).unwrap()
    }

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(&db.write).await.unwrap();
    }

    /// 寫到一半被丟掉的那一筆（請求的人走了、連線被關掉）：不管停在哪一步，之後寫的照樣接得上，鏈驗得過。
    /// A write that is dropped half-way (the caller left, the connection was closed): wherever it stopped, what is
    /// written afterwards still links up, and the chain verifies.
    #[tokio::test]
    async fn a_write_dropped_half_way_leaves_a_chain_that_verifies() {
        let (_d, db) = db().await;
        gw(&db, "first").await;
        let mut cut: u64 = 0;
        for step in 0..1500u64 {
            // 寫到一半就丟掉，很多次：時限是 1 到 2 毫秒（計時器以毫秒為單位），一筆寫入也大約這麼久，所以每一次停在哪一步
            // 都不一樣。沒有修正時，五次裡五次都在這裡斷鏈。
            // Dropped part-way, many times: the limit is 1 to 2 ms (the timer counts in milliseconds) and a write takes
            // about as long, so each stops at another step. Without the fix the chain broke here in five runs out of five.
            let dropped = tokio::time::timeout(Duration::from_micros((step % 250).saturating_mul(8)), gw(&db, "maybe")).await;
            if dropped.is_err() {
                cut = cut.saturating_add(1);
            }
            if step % 7 == 0 || dropped.is_err() {
                gw(&db, "after").await;
            }
        }
        let rep = report(&db, Table::Gateway).await;
        assert!(rep.ok && rep.chain_broken_at.is_none(), "{rep:?}");
        // 有被丟掉的，也有寫完的：不然這個測試什麼都沒試到。/ Some were dropped and some finished: otherwise this tried nothing.
        assert!(cut > 0 && rep.checked > cut.saturating_add(1), "dropped {cut} of 1500, {} rows", rep.checked);
    }

    #[tokio::test]
    async fn intact_chain_verifies() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        append(&db, Table::SignIn, &[("at", Field::text(now_db())), ("user_id", Field::Int(Some(1))), ("ok", Field::Bool(true)), ("method", Field::text("password"))]).await.unwrap();
        checkpoint_all(&db).await;
        let rep = verify(&db).await.unwrap();
        assert!(rep.ok, "{rep:?}");
        let g = &rep.tables[0];
        assert_eq!((g.checked, g.first_id, g.last_id, g.checkpoints_checked), (10, Some(1), Some(10), 1));
        assert_eq!(rep.tables[1].checked, 1);
        assert_eq!(rep.tables[2].checked, 0);
    }

    /// 一次竄改一種：改內容、刪中間一筆、刪開頭幾筆，各自在第幾筆、以什麼理由被抓到。
    /// One tampering at a time: an edited message, a deleted middle row, deleted first rows; where each is caught and why.
    #[tokio::test]
    async fn tampering_is_caught_where_it_happened() {
        let cases = [
            ("edited message", 10, "UPDATE telepy_gateway_event SET message = 'nothing to see' WHERE id = 5", 5, "hash_mismatch"),
            ("deleted middle row", 10, "DELETE FROM telepy_gateway_event WHERE id = 5", 6, "link_mismatch"),
            ("deleted first rows", 5, "DELETE FROM telepy_gateway_event WHERE id <= 2", 3, "link_mismatch"),
        ];
        for (what, rows, sql, broken_at, reason) in cases {
            let (_d, db) = db().await;
            for i in 0..rows {
                gw(&db, &format!("m{i}")).await;
            }
            exec(&db, sql).await;
            let r = report(&db, Table::Gateway).await;
            assert_eq!((r.ok, r.broken_at, r.reason.as_deref()), (false, Some(broken_at), Some(reason)), "{what}: {r:?}");
        }
    }

    #[tokio::test]
    async fn reordered_rows_are_caught() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        // 對調第 5、6 列的 id（連同 hash）。/ Swap the ids of rows 5 and 6, hashes included.
        exec(&db, "UPDATE telepy_gateway_event SET id = -5 WHERE id = 5").await;
        exec(&db, "UPDATE telepy_gateway_event SET id = 5 WHERE id = 6").await;
        exec(&db, "UPDATE telepy_gateway_event SET id = 6 WHERE id = -5").await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.broken_at), (false, Some(5)), "{r:?}");
    }

    /// 改完再把整條鏈重算：鏈本身一致，只有外部錨點檔抓得到。/ A fully recomputed chain is caught by the anchors file.
    #[tokio::test]
    async fn recomputed_chain_is_caught_by_anchors_file() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        let cp = checkpoint(&db, Table::Gateway).await.unwrap().unwrap();
        assert_eq!(cp.row_id, 10);
        for i in 10..12 {
            gw(&db, &format!("m{i}")).await;
        }
        exec(&db, "UPDATE telepy_gateway_event SET message = 'forged' WHERE id = 5").await;
        let mut prev: Option<String> = sqlx::query_scalar("SELECT hash FROM telepy_gateway_event WHERE id = 4").fetch_one(&db.read).await.unwrap();
        for id in 5..=12i64 {
            let row = sqlx::query(&format!("SELECT {} FROM telepy_gateway_event WHERE id = ?", Table::Gateway.select_fields())).bind(id).fetch_one(&db.read).await.unwrap();
            let texts: Vec<Option<String>> = (0..6).map(|i| row.try_get(i).unwrap()).collect();
            let refs: Vec<Option<&str>> = texts.iter().map(|s| s.as_deref()).collect();
            let h = row_hash(prev.as_deref(), id, &refs);
            sqlx::query("UPDATE telepy_gateway_event SET prev_hash = ?, hash = ? WHERE id = ?").bind(&prev).bind(&h).bind(id).execute(&db.write).await.unwrap();
            prev = Some(h);
        }
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.broken_at, r.reason.as_deref()), (false, Some(10), Some("checkpoint_mismatch")), "{r:?}");
        assert_eq!((r.checkpoints_checked, r.checkpoints_mismatched), (1, 1));
    }

    async fn append_line(db: &Db, line: &CheckpointLine) {
        let path = db.audit.anchors_file().unwrap();
        tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
        let mut f = tokio::fs::OpenOptions::new().create(true).append(true).open(&path).await.unwrap();
        f.write_all(format!("{}\n", serde_json::to_string(line).unwrap()).as_bytes()).await.unwrap();
        // tokio 在背景寫；不等它，下一步可能讀不到這行。/ tokio writes in the background: without this the next read may miss the line.
        f.flush().await.unwrap();
    }

    fn line(row_id: i64, row_hash: &str, db: Option<&str>) -> CheckpointLine {
        CheckpointLine {
            at: "2026-10-30T00:00:00Z".into(),
            table: Table::Gateway.name().into(),
            row_id,
            row_hash: row_hash.into(),
            db: db.map(str::to_string),
            reseal: None,
            by: None,
            note: None,
        }
    }

    fn by() -> ResealBy<'static> {
        ResealBy { user_id: Some(1), username: "admin", note: "restored from the 28 Oct backup" }
    }

    /// 不必說做到哪。/ Nobody has to hear how far it is.
    fn silent(_: u64, _: u64) {}

    async fn problem_of(db: &Db) -> Vec<(Table, String)> {
        verify(db).await.unwrap().tables.iter().filter(|t| !t.ok).map(|t| (Table::from_name(&t.table).unwrap(), format!("{:?}", t.reason))).collect()
    }

    /// 改過一列：重新封存後鏈完好、計數對；之後再改任何一列（舊的或新的）照樣抓得到。
    /// An edited row: after a re-seal the chain is intact with the right counts, and any later edit is caught again.
    #[tokio::test]
    async fn reseal_rebuilds_the_chain_and_later_edits_still_show() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        checkpoint(&db, Table::Gateway).await.unwrap();
        exec(&db, "UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 4").await;
        assert!(!verify(&db).await.unwrap().ok);
        let plan = reseal_plan(&db, &[Table::Gateway], silent).await.unwrap();
        // 第 4 列起每一列都要重算（鏈是串起來的）；那一行 checkpoint 作廢。/ Row 4 onwards (the chain links them); the one line goes.
        assert_eq!(plan, vec![ResealPlan { table: Table::Gateway.name().into(), rehash: 7, from_row: Some(4), retire: 1 }]);
        let targets = problem_of(&db).await;
        let done = reseal(&db, &targets, &by(), silent).await.unwrap();
        assert_eq!((done.len(), done[0].rehashed, done[0].from_row, done[0].retired, done[0].row_id), (1, 7, Some(4), 1, 10));
        assert_eq!(done[0].username, "admin");
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        // reseal 行本身也是新的 checkpoint；之前那行不再比。/ The reseal line is the new checkpoint; the older one is set aside.
        assert_eq!((r.checkpoints_checked, r.checkpoints_mismatched, r.checkpoints_retired), (1, 0, 1), "{r:?}");
        assert_eq!(r.last_reseal.as_ref().map(|x| x.note.as_str()), Some("restored from the 28 Oct backup"));
        // 錨點檔多了一行 reseal（誰、為什麼）。/ The anchors file gained a reseal line saying who and why.
        let lines = read_checkpoints(&db).await.unwrap();
        let last = lines.last().unwrap();
        assert_eq!((last.reseal.as_deref(), last.by.as_deref(), last.row_id), (Some(done[0].reseal_id.as_str()), Some("admin"), 10));
        // 接著寫的列接得上封存後的最後一列。/ New rows link to the last row as re-sealed.
        gw(&db, "after").await;
        checkpoint(&db, Table::Gateway).await.unwrap();
        assert!(report(&db, Table::Gateway).await.ok);
        // 封存前的列再被改：抓得到。/ Editing a row from before the re-seal is caught.
        exec(&db, "UPDATE telepy_gateway_event SET message = 'again' WHERE id = 2").await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.chain_broken_at), (false, Some(2)), "{r:?}");
        // 沒問題的表不重算。/ Nothing to do on an intact table.
        let plan = reseal_plan(&db, &[Table::SignIn], silent).await.unwrap();
        assert_eq!((plan[0].rehash, plan[0].from_row), (0, None));
    }

    /// 重新封存之前開始、之後才走完的驗證看到的是封存前的樣子，不能蓋掉之後的結果：記著的是最近開始的那一次。
    /// A verification that began before a re-seal and ends after it saw the rows as they were before, so it must not replace what is known since: the one
    /// remembered is the one that began last.
    #[tokio::test]
    async fn a_check_that_began_before_a_reseal_is_not_remembered_after_it() {
        let (_d, db) = db().await;
        gw(&db, "m").await;
        exec(&db, "UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 1").await;
        let targets = problem_of(&db).await;
        let (began, slow) = (std::time::Instant::now(), db.audit.last_verified().unwrap());
        assert!(!slow.report.ok);
        reseal(&db, &targets, &by(), silent).await.unwrap();
        db.audit.remember_verified(began, slow.clone());
        assert!(db.audit.last_verified().is_none(), "nothing was verified since the re-seal");
        verify(&db).await.unwrap();
        db.audit.remember_verified(began, slow.clone());
        assert!(db.audit.last_verified().unwrap().report.ok);
        // 之後的兩次疊在一起走，晚開始的先走完：早開始的後到，也蓋不掉它。/ Two later ones overlap, and the one that began second ends first: the first, coming last, doesn't take its place.
        let [first, second] = [1, 2].map(|ms| (std::time::Instant::now() + Duration::from_millis(ms), Verified { at: chrono::DateTime::from_timestamp_millis(ms as i64).unwrap(), ..slow.clone() }));
        for (began, v) in [second, first] {
            db.audit.remember_verified(began, v);
        }
        assert_eq!(db.audit.last_verified().unwrap().at.timestamp_millis(), 2);
    }

    /// 錨點檔寫好了、資料庫那一步卻沒成：那一行從此也要比對，問題跟之前不一樣了，所以之前的驗證不算數。
    /// The anchors file was written and the database step failed: that line is compared from then on, so the problem is another one than before, and no verification
    /// from before it counts.
    #[tokio::test]
    async fn a_reseal_that_fails_half_way_leaves_nothing_remembered() {
        let (_d, db) = db().await;
        gw(&db, "m").await;
        exec(&db, "UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 1").await;
        let targets = problem_of(&db).await;
        let before = db.audit.last_verified().unwrap();
        exec(&db, "CREATE TRIGGER refuses BEFORE INSERT ON telepy_audit_reseal BEGIN SELECT RAISE(ABORT, 'no'); END").await;
        assert!(reseal(&db, &targets, &by(), silent).await.is_err());
        assert!(db.audit.last_verified().is_none(), "what was found before that line");
        assert_ne!(fingerprint(&verify(&db).await.unwrap()), fingerprint(&before.report));
    }

    /// 換掉 / 還原過的資料庫：舊的錨點行（沒有 `db`）對不上，鏈本身沒事——重新封存不必重算任何一列，只把舊行作廢。
    /// A replaced database: legacy anchors lines don't match, the chain itself is fine — re-sealing re-hashes nothing
    /// and only sets the old lines aside.
    #[tokio::test]
    async fn reseal_of_a_replaced_database_only_sets_old_lines_aside() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        append_line(&db, &line(6, &"0".repeat(64), None)).await;
        append_line(&db, &line(40, &"1".repeat(64), None)).await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.checkpoint_reason.as_deref(), r.chain_issues), (false, Some("checkpoint_mismatch"), 0), "{r:?}");
        let done = reseal(&db, &problem_of(&db).await, &by(), silent).await.unwrap();
        assert_eq!((done[0].rehashed, done[0].from_row, done[0].retired), (0, None, 2));
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!(r.checkpoints_retired, 2);
        // 鏈 hash 一列都沒動。/ Not a single row hash changed.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_gateway_event WHERE prev_hash IS NULL").fetch_one(&db.read).await.unwrap();
        assert_eq!(n, 1);
    }

    /// 只在檔案裡、資料庫沒有的 reseal 行不算數（別人自己加的、或資料庫那步失敗）。
    /// A reseal line the database doesn't know is ignored (added by hand, or the database step failed).
    #[tokio::test]
    async fn a_reseal_line_without_a_database_record_counts_for_nothing() {
        let (_d, db) = db().await;
        for i in 0..5 {
            gw(&db, &format!("m{i}")).await;
        }
        append_line(&db, &line(3, &"0".repeat(64), None)).await;
        let mut forged = line(5, "x", None);
        forged.reseal = Some("feedfeedfeedfeed".into());
        append_line(&db, &forged).await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.checkpoints_retired, r.checkpoint_broken_at), (false, 0, Some(3)), "{r:?}");
    }

    #[test]
    fn split_retired_keeps_lines_from_the_last_known_reseal() {
        let a = line(1, "a", None);
        let mut r1 = line(2, "b", Some("db"));
        r1.reseal = Some("r1".into());
        let c = line(3, "c", Some("db"));
        let mut r2 = line(4, "d", Some("db"));
        r2.reseal = Some("r2".into());
        let e = line(5, "e", Some("db"));
        let all = [&a, &r1, &c, &r2, &e];
        let none = HashSet::new();
        assert_eq!(split_retired(&all, &none).0, 0);
        let (n, rest) = split_retired(&all, &HashSet::from(["r1"]));
        assert_eq!((n, rest.len(), rest[0].row_id), (1, 4, 2));
        let (n, rest) = split_retired(&all, &HashSet::from(["r1", "r2"]));
        assert_eq!((n, rest.len(), rest[0].row_id), (3, 2, 4));
        // 只認得 r2：一樣從 r2 起。/ Only r2 known: still from r2.
        assert_eq!(split_retired(&all, &HashSet::from(["r2"])).0, 3);
    }

    /// 另一個資料庫寫的行略過、計數；沒有 `db` 的舊行照樣比對。/ Another database's lines are skipped and counted; legacy ones are compared.
    #[tokio::test]
    async fn foreign_checkpoints_are_skipped_and_legacy_ones_compared() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        let cp = checkpoint(&db, Table::Gateway).await.unwrap().unwrap();
        assert_eq!(cp.db.as_deref(), Some(ensure_chain_id(&db).await.unwrap().as_str()));
        append_line(&db, &line(5, &"0".repeat(64), Some("someotherdatabase"))).await;
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!((r.checkpoints_checked, r.checkpoints_foreign), (1, 1));
        append_line(&db, &line(6, &"0".repeat(64), None)).await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.broken_at, r.reason.as_deref(), r.checkpoints_foreign), (false, Some(6), Some("checkpoint_mismatch"), 1), "{r:?}");
        assert_eq!((r.checkpoint_broken_at, r.chain_broken_at, r.chain_issues), (Some(6), None, 0));
        // 鏈 id 只建一次。/ The chain id is created once.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_audit_anchor WHERE kind = 'chain'").fetch_one(&db.read).await.unwrap();
        assert_eq!(n, 1);
    }

    /// 已知的 checkpoint 不符（舊資料庫的行）被確認後，同一張表後面再有列被改，指紋要變。
    /// After a known checkpoint mismatch, editing a later row of the same table changes the fingerprint.
    #[tokio::test]
    async fn fingerprint_changes_when_a_later_row_is_edited() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        append_line(&db, &line(3, &"0".repeat(64), None)).await;
        let rep1 = verify(&db).await.unwrap();
        assert!(!rep1.ok);
        let fp1 = fingerprint(&rep1);
        assert_eq!(fp1.len(), 16);
        // 沒變就一樣（新的列、新的 checkpoint 都不算）。/ Stable while nothing changes (new rows and matching checkpoints don't count).
        gw(&db, "later").await;
        checkpoint(&db, Table::Gateway).await.unwrap();
        assert_eq!(fingerprint(&verify(&db).await.unwrap()), fp1);
        exec(&db, "UPDATE telepy_gateway_event SET message = 'forged' WHERE id = 8").await;
        let rep2 = verify(&db).await.unwrap();
        let g = &rep2.tables[0];
        assert_eq!((g.broken_at, g.chain_broken_at, g.chain_reason.as_deref()), (Some(3), Some(8), Some("hash_mismatch")), "{g:?}");
        assert_ne!(fingerprint(&rep2), fp1);
        // 尾端被刪也會變。/ So does a truncated tail.
        let fp2 = fingerprint(&rep2);
        exec(&db, "DELETE FROM telepy_gateway_event WHERE id >= 11").await;
        assert_ne!(fingerprint(&verify(&db).await.unwrap()), fp2);
    }

    #[tokio::test]
    async fn truncated_tail_is_caught_by_anchors_file() {
        let (_d, db) = db().await;
        for i in 0..10 {
            gw(&db, &format!("m{i}")).await;
        }
        checkpoint(&db, Table::Gateway).await.unwrap();
        exec(&db, "DELETE FROM telepy_gateway_event WHERE id >= 8").await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.broken_at, r.reason.as_deref()), (false, Some(10), Some("checkpoint_missing")), "{r:?}");
    }

    #[tokio::test]
    async fn pruning_by_row_cap_keeps_the_chain_valid() {
        let (_d, db) = db().await;
        for i in 0..20 {
            gw(&db, &format!("m{i}")).await;
        }
        checkpoint(&db, Table::Gateway).await.unwrap();
        assert_eq!(prune_through(&db, Table::Gateway, 7).await.unwrap(), 7);
        assert_eq!(keep_newest(&db, Table::Gateway, 20, 20).await.unwrap(), 0, "20 rows are allowed and 20 were written");
        assert_eq!(keep_newest(&db, Table::Gateway, 20, 8).await.unwrap(), 5, "8 stay, and 7 were gone already");
        gw(&db, "after").await;
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!((r.first_id, r.last_id, r.checked), (Some(13), Some(21), 9));
        // 在修剪點之後刪一列還是會被抓到。/ Deleting the first remaining row is still caught.
        exec(&db, "DELETE FROM telepy_gateway_event WHERE id = 13").await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.ok, r.broken_at), (false, Some(14)), "{r:?}");
    }

    #[tokio::test]
    async fn pruning_everything_then_appending_stays_valid() {
        let (_d, db) = db().await;
        for i in 0..5 {
            gw(&db, &format!("m{i}")).await;
        }
        prune_through(&db, Table::Gateway, 100).await.unwrap();
        // 換一個 Db（模擬重開機：鏈頭要從 prune 錨點讀回來）。/ Fresh state as after a restart.
        let db2 = Db { audit: Default::default(), ..db.clone() };
        db2.audit.set_anchors_file(db.audit.anchors_file().unwrap());
        gw(&db2, "next").await;
        let r = report(&db2, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!(r.first_id, Some(6));
    }

    #[tokio::test]
    async fn pruning_by_retention_keeps_the_chain_valid() {
        let (_d, db) = db().await;
        let old = crate::util::db_time(chrono::Utc::now() - chrono::Duration::days(super::super::retention::IP_RETENTION_DAYS + 1));
        for i in 0..5 {
            gw_at(&db, &old, &format!("old{i}")).await;
        }
        for i in 0..5 {
            gw(&db, &format!("new{i}")).await;
        }
        assert_eq!(super::super::retention::purge(&db).await.unwrap(), 5);
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!((r.first_id, r.checked, r.checkpoints_checked), (Some(6), 5, 1));
    }

    /// 錨點過了保留期就清掉，鏈的 id 留著：清掉的話，下次啟動換一個新的，錨點檔裡帶著舊 id 的行就都當成別的資料庫寫的，不再比對。
    /// Anchors past the retention period go, the chain's id stays: without it the next start makes a new one, and every line of
    /// the anchors file with the old one would count as another database's and no longer be compared.
    #[tokio::test]
    async fn the_chain_keeps_its_id_when_old_anchors_go() {
        let (_d, db) = db().await;
        for i in 0..3 {
            gw(&db, &format!("m{i}")).await;
        }
        let ours = checkpoint(&db, Table::Gateway).await.unwrap().unwrap().db;
        exec(&db, "UPDATE telepy_audit_anchor SET at = '2020-01-01 00:00:00.000000'").await;
        super::super::retention::purge(&db).await.unwrap();
        let left: Vec<String> = sqlx::query_scalar("SELECT kind FROM telepy_audit_anchor").fetch_all(&db.read).await.unwrap();
        assert_eq!(left, ["chain"]);
        let restarted = Db { audit: Default::default(), ..db.clone() };
        restarted.audit.set_anchors_file(db.audit.anchors_file().unwrap());
        assert_eq!(ensure_chain_id(&restarted).await.ok(), ours);
        let r = report(&restarted, Table::Gateway).await;
        assert_eq!((r.ok, r.checkpoints_checked, r.checkpoints_foreign), (true, 1, 0), "{r:?}");
    }

    #[tokio::test]
    async fn legacy_rows_count_as_unhashed() {
        let (_d, db) = db().await;
        for _ in 0..3 {
            exec(&db, "INSERT INTO telepy_gateway_event (at, event, message) VALUES ('2026-01-01 00:00:00.000000', 'accepted', 'legacy')").await;
        }
        for i in 0..4 {
            gw(&db, &format!("m{i}")).await;
        }
        let r = report(&db, Table::Gateway).await;
        assert!(r.ok, "{r:?}");
        assert_eq!((r.unhashed_before, r.checked, r.first_id), (3, 4, Some(4)));
        // 鏈開始之後的 NULL hash 是斷鏈。/ A NULL hash after the chain started is a break.
        exec(&db, "UPDATE telepy_gateway_event SET hash = NULL WHERE id = 6").await;
        let r = report(&db, Table::Gateway).await;
        assert_eq!((r.broken_at, r.reason.as_deref()), (Some(6), Some("missing_hash")), "{r:?}");
    }

    #[tokio::test]
    async fn concurrent_appends_form_one_chain() {
        let (_d, db) = db().await;
        let mut tasks = Vec::new();
        for i in 0..64 {
            let db = db.clone();
            tasks.push(tokio::spawn(async move {
                if i % 2 == 0 {
                    gw(&db, &format!("t{i}")).await;
                } else {
                    append(&db, Table::AiAudit, &[("at", Field::text(now_db())), ("user_id", Field::Int(Some(1))), ("client_name", Field::text("app")), ("tool", Field::text("list_tunnels")), ("ok", Field::Bool(true))]).await.unwrap();
                }
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        let rep = verify(&db).await.unwrap();
        assert!(rep.ok, "{rep:?}");
        assert_eq!(rep.tables[0].checked, 32);
        assert_eq!(rep.tables[2].checked, 32);
    }

    /// 資料庫忙著：這個程序唯一的寫入連線有人拿著（正在重新封存一張很長的表），或別的程序拿著寫入鎖。要記的那一列等到空出來為止，
    /// 不會因為等得太久就不見了。
    /// The database is busy: this process's one write connection is taken (a long table is being re-sealed), or another process
    /// holds the write lock. A row to be recorded waits until it is free, and is not lost for having waited too long.
    #[tokio::test]
    async fn a_row_waits_however_long_the_database_is_busy() {
        let (dir, command) = db().await;
        let file = sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("db.sqlite3")).busy_timeout(Duration::from_millis(100));
        let write = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).acquire_timeout(Duration::from_secs(1)).connect_with(file).await.unwrap();
        let server = Db { write, ..command.clone() };
        let row = || {
            let server = server.clone();
            tokio::spawn(async move { append(&server, Table::Gateway, &[("at", Field::text(now_db())), ("event", Field::text("x")), ("message", Field::text("late"))]).await })
        };
        // 等到它真的碰過一次忙碌的資料庫才放手（不是睡一下再猜），那時它也算在「等著的」裡，伺服器狀態頁靠這個數字說話。
        // Let go only once it has really met the busy database (a sleep would only guess); by then it also counts among those
        // waiting, the number the Server health page tells.
        let wait = async |rows: usize| {
            let end = tokio::time::Instant::now() + Duration::from_secs(30);
            while server.audit.waiting().map(|kept| kept.rows) != Some(rows) {
                assert!(tokio::time::Instant::now() < end, "{rows} rows never met the busy database: {:?}", server.audit.waiting());
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let taken = server.write.acquire().await.unwrap();
        let waiting = row();
        wait(1).await;
        // 修剪也在等，但它不是一列新的紀錄，不算在裡面。/ A pruning waits as well, and is no new row: it does not count.
        let pruning = tokio::spawn({
            let server = server.clone();
            async move { prune_through(&server, Table::Gateway, 0).await }
        });
        // 沒有東西會說「修剪也碰到忙碌了」（它正是不算的那個），所以這裡只能等：連線池一秒放棄一次，等它放棄過兩次。
        // Nothing says "the pruning has met the busy database too" (it is the very thing that is not counted), so this can only
        // wait: the pool gives up once a second, and it is given time to give up twice.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(server.audit.waiting().map(|kept| kept.rows), Some(1));
        drop(taken);
        assert_eq!((waiting.await.unwrap().unwrap(), pruning.await.unwrap().unwrap(), server.audit.waiting()), (1, 0, None), "the connection was taken");
        let mut elsewhere = command.write.begin().await.unwrap();
        sqlx::query("DELETE FROM telepy_audit_anchor").execute(&mut *elsewhere).await.unwrap();
        let (waiting, too) = (row(), row());
        wait(2).await;
        elsewhere.rollback().await.unwrap();
        let mut ids = [waiting.await.unwrap().unwrap(), too.await.unwrap().unwrap()];
        ids.sort_unstable();
        assert_eq!((ids, server.audit.waiting()), ([2, 3], None), "another process held the lock");
    }

    /// 別的程序寫到一半時，checkpoint 等它寫完才看鏈頭：先看了再等的話，記到檔案裡的是舊的鏈頭；對方那時要是在重新封存，
    /// 這一行就落在 reseal 行後面，鏈從此對不上檔案。
    /// While another process is writing, a checkpoint waits for it and only then looks at the head: looking first would put an
    /// old head into the file, and if the other one was re-sealing, after its reseal line, where the chain never matches it.
    #[tokio::test]
    async fn a_checkpoint_looks_at_the_head_once_others_are_done_writing() {
        let (dir, server) = db().await;
        gw(&server, "one").await;
        ensure_chain_id(&server).await.unwrap();
        let command = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        let mut writing = command.write.begin().await.unwrap();
        sqlx::query("INSERT INTO telepy_gateway_event (at, event, message, hash) VALUES ('2026-12-28', 'x', 'two', 'h')").execute(&mut *writing).await.unwrap();
        let line = tokio::spawn({
            let server = server.clone();
            async move { checkpoint(&server, Table::Gateway).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        writing.commit().await.unwrap();
        assert_eq!(line.await.unwrap().unwrap().map(|l| l.row_id), Some(2));
    }

    /// 在伺服器旁邊執行的指令（`telepy-server reset-password`、`create-user`）是另一個程序，寫的是同一條鏈：輪流寫、同時寫，
    /// 每一列都接在真正的前一列後面。以前伺服器記著自己上一次寫的雜湊，指令一寫，下一列就接錯，整條鏈從此驗不過。
    /// A command run beside the server (`telepy-server reset-password`, `create-user`) is another process writing into the same
    /// chain. In turns or at the same time, each row follows the one really before it. The server used to remember the hash
    /// it had written last, so after a command its next row was linked to the wrong one and the chain never verified again.
    #[tokio::test]
    async fn another_process_writes_into_the_same_chain() {
        let (dir, server) = db().await;
        let command = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        for (db, what) in [(&server, "the server"), (&command, "a command"), (&server, "the server again"), (&command, "another command")] {
            gw(db, what).await;
        }
        let both = [&server, &command].map(|db| async move {
            for i in 0..50 {
                gw(db, &format!("m{i}")).await;
            }
        });
        futures::future::join_all(both).await;
        let rep = report(&server, Table::Gateway).await;
        assert!(rep.ok && rep.checked == 104, "{rep:?}");
    }

    /// 直接批次寫入 n 列完好的鏈（省掉 n 個 transaction）。/ Bulk-insert an intact chain of n rows.
    async fn bulk(db: &Db, n: i64) {
        let mut tx = db.write.begin().await.unwrap();
        let mut prev: Option<String> = None;
        let at = now_db();
        for id in 1..=n {
            let msg = format!("Accepted publickey for telepy from 203.0.113.7 port {id} ssh2: ED25519 SHA256:abcdefghijklmnopqrstuvwxyz");
            let h = row_hash(prev.as_deref(), id, &[Some(&at), Some("accepted"), Some("203.0.113.7:5000"), Some("40001"), Some("3"), Some(&msg)]);
            sqlx::query("INSERT INTO telepy_gateway_event (id, at, event, peer, port, tunnel_id, message, prev_hash, hash) VALUES (?, ?, 'accepted', '203.0.113.7:5000', 40001, 3, ?, ?, ?)")
                .bind(id)
                .bind(&at)
                .bind(&msg)
                .bind(&prev)
                .bind(&h)
                .execute(&mut *tx)
                .await
                .unwrap();
            prev = Some(h);
        }
        tx.commit().await.unwrap();
    }

    /// 一開始說 0，之後每走完一批說一次走過幾列、共幾列：驗證是三張表加在一起，試算和重新封存只算那一張；愈說愈多，最後是全部。沒有表要試算就不說。
    /// None yet at the start, then after every batch how many rows were gone through, and of how many: the three tables together when verifying, the one table for a dry
    /// run and a re-seal. The number only grows, and the last one is all of them. With no table to work out, nothing is said.
    #[tokio::test]
    async fn the_rows_gone_through_are_told_after_every_batch() {
        let (_d, db) = db().await;
        bulk(&db, 12_001).await;
        append(&db, Table::SignIn, &[("at", Field::text(now_db())), ("user_id", Field::Int(Some(1))), ("ok", Field::Bool(true)), ("method", Field::text("password"))]).await.unwrap();
        exec(&db, "UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 2").await;
        let told: Arc<Mutex<Vec<(u64, u64)>>> = Arc::default();
        let far = || {
            let told = told.clone();
            move |n, of| told.locked().push((n, of))
        };
        let said = || std::mem::take(&mut *told.locked());

        verify_telling(&db, far()).await.unwrap();
        let all = said();
        assert!(all.len() == 5 && all.is_sorted() && all.iter().all(|s| s.1 == 12_002), "{all:?}");
        assert_eq!((all.first(), all.last()), (Some(&(0, 12_002)), Some(&(12_002, 12_002))));

        let one = [(0, 12_001), (5_000, 12_001), (10_000, 12_001), (12_001, 12_001)];
        reseal_plan(&db, &[Table::Gateway], far()).await.unwrap();
        assert_eq!(said(), one);
        reseal_plan(&db, &[], far()).await.unwrap();
        assert_eq!(said(), []);
        reseal(&db, &problem_of(&db).await, &by(), far()).await.unwrap();
        assert_eq!(said(), one);
    }

    /// 100k 列要在幾秒內驗完。/ 100k rows verify in seconds.
    #[tokio::test]
    async fn verifies_100k_rows_quickly() {
        let (_d, db) = db().await;
        bulk(&db, 100_000).await;
        let t0 = std::time::Instant::now();
        let r = report(&db, Table::Gateway).await;
        let took = t0.elapsed();
        assert!(r.ok, "{r:?}");
        assert_eq!(r.checked, 100_000);
        assert!(took < Duration::from_secs(10), "verify took {took:?}");
        eoutln!("verified 100k rows in {took:?}");
    }

    /// 100k 列、第 2 列被改：重新封存要重算幾乎每一列，也要在合理時間內做完。
    /// 100k rows with row 2 edited: re-sealing rewrites almost every row and still finishes in reasonable time.
    #[tokio::test]
    async fn reseals_100k_rows_quickly() {
        let (_d, db) = db().await;
        bulk(&db, 100_000).await;
        exec(&db, "UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 2").await;
        let t0 = std::time::Instant::now();
        let done = reseal(&db, &problem_of(&db).await, &by(), silent).await.unwrap();
        let took = t0.elapsed();
        assert_eq!((done[0].rehashed, done[0].from_row), (99_999, Some(2)));
        // 單跑約 5 秒（debug）；上限放寬給滿載的機器（和其他測試一起跑），只抓得到失控的慢。
        // About 5 s alone on a debug build; the bound leaves room for a loaded machine and only catches a runaway.
        assert!(took < Duration::from_secs(60), "re-seal took {took:?}");
        eoutln!("re-sealed 100k rows in {took:?}");
        assert!(report(&db, Table::Gateway).await.ok);
    }
}
