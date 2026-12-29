//! 帶來源 IP（個資）的紀錄只留 90 天：gateway 事件、登入紀錄、AI 稽核。每小時清一次；列數上限仍由各表寫入時處理。
//! Rows that carry source IPs are kept for 90 days: gateway events, sign-ins, AI audit. Purged hourly;
//! the per-table row caps stay with the inserts.

use crate::util::TimeMath;
use std::sync::Arc;
use std::time::Duration;

use super::{audit_chain, registrations, Db};
use crate::access_change::Actor;
use crate::gateway::event_log::EventLog;
use crate::util::db_time;

pub const IP_RETENTION_DAYS: i64 = 90;
const INTERVAL: Duration = Duration::from_secs(3600);

/// 刪掉超過保留期的列，回傳刪了幾列。刪的是「最後一筆過期列」以前的整段（雜湊鏈只能從頭剪），
/// 經 `audit_chain::prune_through` 先寫 prune 錨點。錨點本身也只留 90 天（各表最新的 prune 錨點和鏈的 id 除外）。
/// Delete expired rows; returns how many went. Removes the prefix up to the newest expired row through
/// `audit_chain::prune_through` (prune anchor first). Anchors older than 90 days go too, except each
/// table's newest prune anchor, which verification starts from, and the chain's id, by which it knows its own lines in the
/// anchors file.
pub async fn purge(db: &Db) -> sqlx::Result<u64> {
    let cutoff = db_time(chrono::Utc::now().minus(crate::util::span::days(IP_RETENTION_DAYS)));
    let mut deleted: u64 = 0;
    for t in audit_chain::TABLES {
        if let Some(cut) = newest_before(db, t, &cutoff).await? {
            deleted = deleted.saturating_add(audit_chain::prune_through(db, t, cut).await?);
        }
    }
    // 連線紀錄也帶 IP：結束超過保留期的刪掉。/ Connection history carries IPs too.
    deleted = deleted.saturating_add(sqlx::query("DELETE FROM telepy_tunnel_session WHERE disconnected_at IS NOT NULL AND disconnected_at < ?")
        .bind(&cutoff)
        .execute(&db.write)
        .await?
        .rows_affected());
    // 指令紀錄（指令裡可能有機密）。/ Command records (commands may hold secrets).
    deleted = deleted.saturating_add(sqlx::query("DELETE FROM telepy_command_event WHERE status != 'pending' AND created_at < ?")
        .bind(&cutoff)
        .execute(&db.write)
        .await?
        .rows_affected());
    // webhook 送出紀錄（內容可能有 IP 與指令）：留 30 天。/ Webhook deliveries (bodies may hold IPs and commands): 30 days.
    deleted = deleted.saturating_add(sqlx::query("DELETE FROM telepy_webhook_delivery WHERE at < ?")
        .bind(db_time(chrono::Utc::now().minus(crate::util::span::days(30))))
        .execute(&db.write)
        .await?
        .rows_affected());
    // 手動移除的 authorized_keys 行（還原用）：7 天。/ Removed authorized_keys lines (for undo): 7 days.
    deleted = deleted.saturating_add(super::device_keys::removals_purge(db).await?);
    // 網頁登入 session（帶 IP）：到期或登出超過一天就沒用了。/ Web sign-in sessions (with IPs): gone a day after expiry or logout.
    deleted = deleted.saturating_add(super::web_sessions::purge(db, &db_time(chrono::Utc::now().minus(crate::util::span::days(1)))).await?);
    // 單一登入的 id_token：登入不在了就刪（用來登出身分提供者）。/ SSO id_tokens of sign-ins that are gone.
    deleted = deleted.saturating_add(super::oidc::purge_sessions(db).await?);
    // 登入已經不在的推播訂閱（到期的登入不會經過撤銷）。/ Push subscriptions of sign-ins that are gone (expiry doesn't revoke).
    deleted = deleted.saturating_add(super::push::delete_orphans(db).await?);
    // 密碼重設連結：結束（用掉、撤銷、過期）30 天後刪。/ Password reset links: 30 days after they ended.
    deleted = deleted.saturating_add(super::passwords::purge_links(db, &db_time(chrono::Utc::now().minus(crate::util::span::days(30)))).await?);
    // 還在等的註冊申請：申請留著，來源位址過了保留期就清掉。/ Sign-ups still waiting keep their place, not their address.
    deleted = deleted.saturating_add(super::registrations::forget_addresses(db, &cutoff).await?);
    // 委派 token 的呼叫紀錄（帶 IP）：90 天，連同已刪除使用者的列。/ The token call log (with IPs): 90 days, plus deleted users' rows.
    let caps = super::settings::get_solo(db).await?.api_call_caps();
    deleted = deleted.saturating_add(super::api_calls::purge(db, &cutoff, caps).await?);
    sqlx::query("DELETE FROM telepy_audit_anchor WHERE at < ? AND kind != 'chain' AND id NOT IN (SELECT MAX(id) FROM telepy_audit_anchor WHERE kind = 'prune' GROUP BY table_name)")
        .bind(&cutoff)
        .execute(&db.write)
        .await?;
    Ok(deleted)
}

/// 比 `cutoff` 早的最新一列。`+id`：照 `at` 的索引找，只看過期的那幾列；沒有它 SQLite 會從最新的一路往回走，通常一列都沒過期，
/// 就是整張表。/ The newest row from before `cutoff`. `+id` makes it use the index on `at`, reading only expired rows;
/// without it SQLite walks back from the newest row, which is the whole table as long as nothing has expired.
async fn newest_before(db: &Db, table: audit_chain::Table, cutoff: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(&format!("SELECT MAX(+id) FROM {} WHERE at < ?", table.name())).bind(cutoff).fetch_one(&db.read).await
}

/// 一輪清理：先是被拒絕超過 7 天的註冊申請，連帳號一起刪（那是一個帳號，不是到期的紀錄：稽核日誌說刪了誰），再清到期的列。兩步都做完才回
/// 第一個錯誤。
/// One round: first the sign-ups declined more than 7 days ago, which go with their accounts (an account, not an expired record: the audit log
/// says whose), then the expired rows. Both steps are done before the first error is returned.
pub async fn round(db: &Db, log: &EventLog) -> sqlx::Result<u64> {
    let declined = delete_declined(db, log).await;
    let purged = purge(db).await;
    Ok(declined?.saturating_add(purged?))
}

async fn delete_declined(db: &Db, log: &EventLog) -> sqlx::Result<u64> {
    let gone = registrations::purge_declined(db, &db_time(chrono::Utc::now().minus(crate::util::span::days(registrations::DECLINED_KEEP_DAYS)))).await?;
    for name in &gone {
        let what = format!("{} deleted the account {name}: its sign-up was declined over {} days ago", Actor::time(), registrations::DECLINED_KEEP_DAYS);
        log.event("registration", None, None, None, what).await;
    }
    Ok(gone.len() as u64)
}

pub async fn run(db: Db, log: Arc<EventLog>) {
    loop {
        match round(&db, &log).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(rows = n, "retention: purged rows older than {IP_RETENTION_DAYS} days"),
            Err(e) => tracing::warn!(error = %e, "retention: purge failed"),
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每小時、每幾十筆就跑一次的清理，什麼都不用刪時不隨歷史變長而變慢；要刪時刪到對的那一列。
    /// The clean-ups that run every hour or every few dozen rows do not get slower as the history grows while there is
    /// nothing to remove, and find the right row when there is.
    #[tokio::test]
    async fn looking_for_old_rows_does_not_read_the_history() {
        use std::sync::atomic::Ordering::Relaxed;
        let db = Db::open_memory().await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        let grow = async |kind: &str, table: &str, n: i64| {
            let sql = match table {
                "telepy_audit_anchor" => format!("INSERT INTO telepy_audit_anchor (at, table_name, kind, row_id, row_hash) SELECT '2026-12-01', 'telepy_gateway_event', '{kind}', i, 'h' FROM n"),
                _ => format!("INSERT INTO {table} (at, event, message) SELECT '2026-12-01', '{kind}', '' FROM n"),
            };
            sqlx::query(&format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) {sql}")).execute(&db.write).await.unwrap();
        };
        grow("forward", "telepy_gateway_event", 50).await;
        grow("checkpoint", "telepy_audit_anchor", 50).await;
        let steps = db.count_steps().await;
        let mut cost = Vec::new();
        for history in [0, 5_000] {
            if history > 0 {
                grow("forward", "telepy_gateway_event", history).await;
                grow("checkpoint", "telepy_audit_anchor", history).await;
            }
            steps.store(0, Relaxed);
            assert_eq!(newest_before(&db, audit_chain::Table::Gateway, "2026-11-01").await.unwrap(), None);
            assert_eq!(audit_chain::newest_prune(&mut *db.read.acquire().await.unwrap(), audit_chain::Table::Gateway).await.unwrap(), None);
            cost.push(steps.load(Relaxed));
        }
        assert!(cost[1] <= cost[0] + 2, "steps of a hundred, with 50 rows and with 5,000: {cost:?}");
        // 時鐘往回跳過：過期的列後面還有沒過期的，照樣找到最新的那一列過期的。/ The clock once went back: with rows that are not
        // expired between them, the newest expired one is still found.
        for (id, at) in [(6_001, "2026-10-01"), (6_002, "2026-12-01"), (6_003, "2026-10-02"), (6_004, "2026-12-01")] {
            sqlx::query("INSERT INTO telepy_gateway_event (id, at, event, message) VALUES (?, ?, 'x', '')").bind(id).bind(at).execute(&db.write).await.unwrap();
        }
        assert_eq!(newest_before(&db, audit_chain::Table::Gateway, "2026-11-01").await.unwrap(), Some(6_003));
    }

    #[tokio::test]
    async fn purges_only_expired_rows_of_ip_tables() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        let old = db_time(chrono::Utc::now() - chrono::Duration::days(IP_RETENTION_DAYS + 1));
        let recent = db_time(chrono::Utc::now() - chrono::Duration::days(IP_RETENTION_DAYS - 1));
        for at in [&old, &recent] {
            use audit_chain::{append, Field, Table};
            let at = Field::text(at.as_str());
            append(&db, Table::Gateway, &[("at", at.clone()), ("event", Field::text("accepted")), ("message", Field::text("x"))]).await.unwrap();
            append(&db, Table::SignIn, &[("at", at.clone()), ("user_id", Field::Int(Some(1))), ("ok", Field::Bool(true)), ("method", Field::text("password"))]).await.unwrap();
            append(&db, Table::AiAudit, &[("at", at), ("user_id", Field::Int(Some(1))), ("client_name", Field::text("app")), ("tool", Field::text("list_tunnels")), ("ok", Field::Bool(true))])
                .await
                .unwrap();
        }
        assert_eq!(purge(&db).await.unwrap(), 3);
        assert!(audit_chain::verify(&db).await.unwrap().ok);
        for t in audit_chain::TABLES.map(|t| t.name()) {
            let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {t}")).fetch_one(&db.read).await.unwrap();
            assert_eq!(n, 1, "{t}");
        }
        assert_eq!(purge(&db).await.unwrap(), 0);
    }

    /// 等太久的註冊申請：申請還在，來源位址沒了；新的申請不動。
    /// A sign-up that waited past the retention period is still there, without its address; a recent one is untouched.
    #[tokio::test]
    async fn a_sign_up_left_waiting_loses_its_address_not_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("db.sqlite3")).await.unwrap();
        super::super::schema::ensure_schema(&db.write).await.unwrap();
        let new = |name| super::super::users::NewUser { username: name, password_hash: "!none", email: "", first_name: "", last_name: "" };
        super::super::users::create(&db, new("root")).await.unwrap();
        let old = super::super::registrations::create_account(&db, new("old"), "password", None, "still here", Some("198.51.100.7")).await.unwrap();
        let recent = super::super::registrations::create_account(&db, new("recent"), "password", None, "", Some("198.51.100.8")).await.unwrap();
        sqlx::query("UPDATE telepy_registration SET requested_at = ? WHERE user_id = ?")
            .bind(db_time(chrono::Utc::now() - chrono::Duration::days(IP_RETENTION_DAYS + 1)))
            .bind(old.id)
            .execute(&db.write)
            .await
            .unwrap();
        assert_eq!(purge(&db).await.unwrap(), 1);
        let get = |id| super::super::registrations::get(&db, id);
        let r = get(old.id).await.unwrap().unwrap();
        assert_eq!((r.ip.as_deref(), r.pending(), r.note.as_str()), (None, true, "still here"));
        assert_eq!(get(recent.id).await.unwrap().unwrap().ip.as_deref(), Some("198.51.100.8"));
        assert_eq!(purge(&db).await.unwrap(), 0);
    }
}
