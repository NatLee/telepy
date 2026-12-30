---
paths:
  - "src/backend-api/src/db/**"
---

# Database — writing

Covers: Opening a write transaction, what a write answers, tables changed in one way only, tests in which somebody comes in between.

- **A write transaction is opened by `Db::begin_write()`, nowhere else** (guard: `every_write_transaction_is_opened_here` in `db/pool.rs`): it takes the write lock before anything is read. The server is not alone at the file, `telepy-server` commands write to it too, and SQLite refuses a transaction that has read and then wants to write when another process wrote in between: at once, `database is locked`, however long the busy timeout is. Not `begin_with("BEGIN IMMEDIATE")` either: sqlx 0.8 leaves that transaction open on the one write connection when the future is dropped, and axum drops a handler whenever its client goes away (#926: from then on nothing was written to the audit log).
- **A connection whose transaction SQLite ended by itself is not used again** (`connections` in `db/pool.rs`, for both pools; test `a_transaction_sqlite_ended_by_itself_does_not_stay_open`). On a full disk or an I/O error SQLite rolls the whole transaction back; sqlx's own ROLLBACK then fails, and sqlx 0.8 goes on counting that transaction as open. The next one was a savepoint inside it and its commit released only that: on the one write connection every later write looked done, was seen by no reader and was gone at the next start. So an error inside a write transaction is never swallowed there either: the statements after it may no longer be in any transaction.
- **A write answers what it changed** (`rows_affected`, `RETURNING`, an enum such as `RoleWrite`), because only the write knows: two requests at the same moment both read the state from before. The line in the audit log, the notice and the answer to the caller go by it, never by a copy read earlier (`logs-audit-changes.md`). Two writes that belong together are one transaction.
- **Tables that may only be changed in one way** have a permit of their own type (the write transaction is in it), which only one module can give and every function that writes them asks for (`access_change`'s `AccessTx`: who may use which tunnel; `device_keys::change`'s `KeyTx`: which key is on which device's list). A test looks for writes that go round it: `db/sql_writes.rs::every_write` finds every SQL in `src/` that writes a table, with its function.
- **Tests in which somebody comes in between** don't race: a trigger made for the test does the other one's write at that very moment (`CREATE TRIGGER … BEFORE UPDATE ON … BEGIN … END`; it must not delete the row being changed), or the test holds `db.write.acquire()` / `state.access.hold()` and lets go once both are waiting, where either order has to end the same.
