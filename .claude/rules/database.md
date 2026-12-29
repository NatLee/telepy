---
paths:
  - "src/backend-api/src/db/**"
---

# Database — writing

Covers: Opening a write transaction.

- **A write transaction is opened by `Db::begin_write()`, nowhere else** (guard: `every_write_transaction_is_opened_here` in `db/pool.rs`): it takes the write lock before anything is read. The server is not alone at the file, `telepy-server` commands write to it too, and SQLite refuses a transaction that has read and then wants to write when another process wrote in between: at once, `database is locked`, however long the busy timeout is. Not `begin_with("BEGIN IMMEDIATE")` either: sqlx 0.8 leaves that transaction open on the one write connection when the future is dropped, and axum drops a handler whenever its client goes away (#926: from then on nothing was written to the audit log).
