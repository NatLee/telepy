//! `telepy_device_install`：每條隧道在裝置上用的安裝代號，與最近一次盤點（裝置上跑這條隧道的是什麼）。
//! 邏輯在 `crate::device_install`。/ A tunnel's install id on its device and the latest survey; logic in `crate::device_install`.

use crate::util::TimeMath;
use std::collections::HashMap;

use sqlx::{FromRow, SqliteConnection};

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct Row {
    pub tunnel_id: i64,
    pub install_id: String,
    pub created_at: String,
    /// `[AccountResult]` JSON（`tunnel_service::survey_keeping`）。
    pub survey: Option<String>,
    pub surveyed_at: Option<String>,
    pub survey_error: Option<String>,
    pub renamed_at: Option<String>,
    /// 改名前的服務名稱（JSON 字串陣列）。/ The service names before the rename (JSON array).
    pub renamed_from: Option<String>,
    /// 一鍵加入腳本偵測到的環境（`join::parse_facts` 的 JSON）。/ What the join script found (JSON from `join::parse_facts`).
    pub join_facts: Option<String>,
    pub join_facts_at: Option<String>,
    /// 裝置上載體最近一次檢查 / 更新的結果（`device_install::carrier_view` 的 JSON）。/ The carrier's latest check (JSON).
    pub carrier: Option<String>,
    pub carrier_checked_at: Option<String>,
}

const COLS: &str = "tunnel_id, install_id, created_at, survey, surveyed_at, survey_error, renamed_at, renamed_from, join_facts, join_facts_at, carrier, carrier_checked_at";

pub async fn get(db: &Db, tunnel_id: i64) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM telepy_device_install WHERE tunnel_id = ?")).bind(tunnel_id).fetch_optional(&db.read).await
}

/// 隧道的安裝代號；還沒有就產生一個（撞到就重抽）。通道已經刪了 = `RowNotFound`，不會替它留下一列。/ The tunnel's install
/// id, made on first use (redrawn on a clash). A tunnel that is gone is `RowNotFound`; no row is left for it.
pub async fn ensure(db: &Db, tunnel_id: i64) -> sqlx::Result<String> {
    if let Some(r) = get(db, tunnel_id).await? {
        return Ok(r.install_id);
    }
    for _ in 0..8 {
        let id = crate::device_install::names::new_id();
        // 刪掉的隧道用過的代號不再發（裝置上可能還留著它的東西）。/ Never reissue a deleted tunnel's id.
        if is_retired(db, &id).await? {
            continue;
        }
        let r = sqlx::query("INSERT INTO telepy_device_install (tunnel_id, install_id, created_at) SELECT id, ?, ? FROM authorized_keys_reverseserverauthorizedkeys WHERE id = ? ON CONFLICT (tunnel_id) DO NOTHING")
            .bind(&id)
            .bind(now_db())
            .bind(tunnel_id)
            .execute(&db.write)
            .await;
        match r {
            Ok(_) => break,
            Err(e) if crate::error::is_unique_violation(&e) => continue,
            Err(e) => return Err(e),
        }
    }
    get(db, tunnel_id).await?.map(|r| r.install_id).ok_or(sqlx::Error::RowNotFound)
}

/// 記下載體檢查 / 更新的結果。/ Record a carrier check / update.
pub async fn record_carrier(db: &Db, tunnel_id: i64, json: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE telepy_device_install SET carrier = ?, carrier_checked_at = ? WHERE tunnel_id = ?").bind(json).bind(now_db()).bind(tunnel_id).execute(&db.write).await?;
    Ok(())
}

/// 該檢查載體了嗎：沒檢查過，或上次在 `since` 之前（伺服器的快取換新之後也算）。/ Whether the carrier check is due:
/// never done, or done before `since` (also right after the server's cache changed).
pub async fn carrier_due(db: &Db, tunnel_id: i64, since: &str) -> sqlx::Result<bool> {
    let at: Option<Option<String>> = sqlx::query_scalar("SELECT carrier_checked_at FROM telepy_device_install WHERE tunnel_id = ?").bind(tunnel_id).fetch_optional(&db.read).await?;
    Ok(match at.flatten() {
        None => true,
        Some(t) => t.as_str() < since,
    })
}

/// 每條有代號的隧道 → 那一列（列表用）。/ tunnel → its row, for list items.
pub async fn all(db: &Db) -> sqlx::Result<HashMap<i64, Row>> {
    let rows: Vec<Row> = sqlx::query_as(&format!("SELECT {COLS} FROM telepy_device_install")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().map(|r| (r.tunnel_id, r)).collect())
}

/// 用代號找隧道（裝置管理員看到 `telepy-k7m2q9xd.service` 時）。/ The tunnel an install id belongs to.
pub async fn tunnel_by_install_id(db: &Db, install_id: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT tunnel_id FROM telepy_device_install WHERE install_id = ?").bind(install_id).fetch_optional(&db.read).await
}

/// 存盤點結果（失敗只記錯誤，保留上次看到的）。/ Store a survey; a failed one keeps the previous result.
pub async fn record_survey(db: &Db, tunnel_id: i64, survey: Option<&str>, error: Option<&str>) -> sqlx::Result<()> {
    ensure(db, tunnel_id).await?;
    match survey {
        Some(json) => {
            sqlx::query("UPDATE telepy_device_install SET survey = ?, surveyed_at = ?, survey_error = ? WHERE tunnel_id = ?").bind(json).bind(now_db()).bind(error).bind(tunnel_id).execute(&db.write).await?;
        }
        None => {
            sqlx::query("UPDATE telepy_device_install SET surveyed_at = ?, survey_error = ? WHERE tunnel_id = ?").bind(now_db()).bind(error).bind(tunnel_id).execute(&db.write).await?;
        }
    }
    Ok(())
}

/// 記下一鍵加入腳本回報的環境（每次加入 / 重新加入都覆蓋）。/ Store what the join script found (overwritten on every join).
pub async fn record_join_facts(db: &Db, tunnel_id: i64, facts_json: &str) -> sqlx::Result<()> {
    ensure(db, tunnel_id).await?;
    sqlx::query("UPDATE telepy_device_install SET join_facts = ?, join_facts_at = ? WHERE tunnel_id = ?").bind(facts_json).bind(now_db()).bind(tunnel_id).execute(&db.write).await?;
    Ok(())
}

pub async fn record_rename(db: &Db, tunnel_id: i64, from: &[String]) -> sqlx::Result<()> {
    let from = serde_json::to_string(from).unwrap_or_else(|_| "[]".into());
    sqlx::query("UPDATE telepy_device_install SET renamed_at = ?, renamed_from = ? WHERE tunnel_id = ?").bind(now_db()).bind(from).bind(tunnel_id).execute(&db.write).await?;
    Ok(())
}

/// 還沒盤點過，或上次盤點超過 `older_than_days` 天。/ Never surveyed, or not within `older_than_days`.
pub async fn survey_due(db: &Db, tunnel_id: i64, older_than_days: i64) -> sqlx::Result<bool> {
    let row: Option<(Option<String>, Option<String>, bool)> =
        sqlx::query_as("SELECT surveyed_at, survey_error, instr(COALESCE(survey, ''), '\"interrupted\":true') > 0 FROM telepy_device_install WHERE tunnel_id = ?").bind(tunnel_id).fetch_optional(&db.read).await?;
    let Some((Some(at), error, interrupted)) = row else { return Ok(true) };
    // 上次失敗（逾時、登不進去），或有帳號看到一半斷了：下一趟就再試，不要等一週。/ The last one failed, or an account's look
    // broke off: try again on the next pass, not a week later.
    if error.is_some() || interrupted {
        return Ok(true);
    }
    let cutoff = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(older_than_days)));
    Ok(at < cutoff)
}

/// 刪掉的隧道留下的代號（帳本裡的一列）。/ An install id of a deleted tunnel (a ledger row).
#[derive(Debug, Clone, FromRow)]
pub struct Retired {
    pub install_id: String,
    pub tunnel_id: i64,
    pub tunnel_name: String,
    pub user_id: i64,
    pub retired_at: String,
}

/// 隧道刪除時：代號記進帳本，再刪這一列，在刪它的那個交易裡。/ On tunnel delete: put the id in the ledger, then drop the row, in the transaction that deletes it.
pub async fn retire(conn: &mut SqliteConnection, tunnel_id: i64, tunnel_name: &str, user_id: i64) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO telepy_device_install_retired (install_id, tunnel_id, tunnel_name, user_id, retired_at)
         SELECT install_id, tunnel_id, ?, ?, ? FROM telepy_device_install WHERE tunnel_id = ?
         ON CONFLICT (install_id) DO NOTHING",
    )
    .bind(tunnel_name)
    .bind(user_id)
    .bind(now_db())
    .bind(tunnel_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM telepy_device_install WHERE tunnel_id = ?").bind(tunnel_id).execute(conn).await?;
    Ok(())
}

/// 帳本裡的這些代號。/ Ledger rows for these ids.
/// 換連線方式用的新代號：沒有人用、也不在紀錄裡。/ A fresh install id for a switch: unused and never retired.
pub async fn fresh_id(db: &Db) -> sqlx::Result<String> {
    loop {
        let id = crate::device_install::names::new_id();
        if !is_retired(db, &id).await? && tunnel_by_install_id(db, &id).await?.is_none() {
            return Ok(id);
        }
    }
}

/// 換連線方式成功：隧道改用新代號，舊代號進紀錄（同一條隧道，所以留下的東西認得出是它以前的安裝）。
/// After a switch: the tunnel uses the new id, the old one goes to the ledger under the same tunnel.
pub async fn adopt(db: &Db, tunnel_id: i64, new_id: &str, tunnel_name: &str, user_id: i64) -> sqlx::Result<()> {
    let mut tx = db.begin_write().await?;
    sqlx::query(
        "INSERT INTO telepy_device_install_retired (install_id, tunnel_id, tunnel_name, user_id, retired_at)
         SELECT install_id, tunnel_id, ?, ?, ? FROM telepy_device_install WHERE tunnel_id = ? AND install_id <> ?
         ON CONFLICT (install_id) DO NOTHING",
    )
    .bind(tunnel_name)
    .bind(user_id)
    .bind(now_db())
    .bind(tunnel_id)
    .bind(new_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE telepy_device_install SET install_id = ? WHERE tunnel_id = ?").bind(new_id).bind(tunnel_id).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn retired(db: &Db, ids: &[String]) -> sqlx::Result<HashMap<String, Retired>> {
    let mut out = HashMap::new();
    for id in ids {
        if let Some(r) = sqlx::query_as::<_, Retired>("SELECT install_id, tunnel_id, tunnel_name, user_id, retired_at FROM telepy_device_install_retired WHERE install_id = ?")
            .bind(id)
            .fetch_optional(&db.read)
            .await?
        {
            out.insert(id.clone(), r);
        }
    }
    Ok(out)
}

async fn is_retired(db: &Db, id: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_install_retired WHERE install_id = ?").bind(id).fetch_one(&db.read).await?;
    Ok(n > 0)
}
