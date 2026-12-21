//! 一行指令加入的票（`telepy_join_ticket`）：記憶體那份（`join::JoinTickets`）照順序寫進來，重開機時載回去。
//! token 只存 SHA-256（主鍵）；`data` = 票的 JSON（`join::Stored`），`expires_at` 給清除用。
//! Join tickets (`telepy_join_ticket`): the in-memory ones (`join::JoinTickets`) are written here in order and loaded
//! back at startup. The token is kept as its SHA-256 only (the key); `data` = the ticket as JSON (`join::Stored`),
//! `expires_at` for clean-up.

use chrono::{DateTime, Utc};

use super::Db;
use crate::util::db_time;

pub async fn all(db: &Db) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar::<_, String>("SELECT data FROM telepy_join_ticket").fetch_all(&db.read).await?)
}

pub async fn upsert(db: &Db, token_hash: &str, id: &str, user_id: i64, expires_at: DateTime<Utc>, data: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO telepy_join_ticket (token_hash, id, user_id, expires_at, data) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(token_hash) DO UPDATE SET expires_at = excluded.expires_at, data = excluded.data",
    )
    .bind(token_hash)
    .bind(id)
    .bind(user_id)
    .bind(db_time(expires_at))
    .bind(data)
    .execute(&db.write)
    .await?;
    Ok(())
}

pub async fn delete(db: &Db, token_hash: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM telepy_join_ticket WHERE token_hash = ?").bind(token_hash).execute(&db.write).await?;
    Ok(())
}

pub async fn delete_expired(db: &Db, now: DateTime<Utc>) -> anyhow::Result<u64> {
    Ok(sqlx::query("DELETE FROM telepy_join_ticket WHERE expires_at <= ?").bind(db_time(now)).execute(&db.write).await?.rows_affected())
}
