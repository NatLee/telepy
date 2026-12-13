//! 帶來源 IP（個資）的紀錄只留 90 天：gateway 事件、登入紀錄、AI 稽核。每小時清一次；列數上限仍由各表寫入時處理。
//! Rows that carry source IPs are kept for 90 days: gateway events, sign-ins, AI audit. Purged hourly;
//! the per-table row caps stay with the inserts.

use crate::util::TimeMath;
use std::time::Duration;

use super::audit_chain;
use super::Db;
use crate::util::db_time;

pub const IP_RETENTION_DAYS: i64 = 90;
const INTERVAL: Duration = Duration::from_secs(3600);

/// 刪掉超過保留期的列，回傳刪了幾列。刪的是「最後一筆過期列」以前的整段（雜湊鏈只能從頭剪），
/// 經 `audit_chain::prune_through` 先寫 prune 錨點。錨點本身也只留 90 天（各表最新的 prune 錨點除外）。
/// Delete expired rows; returns how many went. Removes the prefix up to the newest expired row through
/// `audit_chain::prune_through` (prune anchor first). Anchors older than 90 days go too, except each
/// table's newest prune anchor, which verification starts from.
pub async fn purge(db: &Db) -> sqlx::Result<u64> {
    let cutoff = db_time(chrono::Utc::now().minus(crate::util::span::days(IP_RETENTION_DAYS)));
    let mut deleted: u64 = 0;
    for t in audit_chain::TABLES {
        let cut: Option<i64> = sqlx::query_scalar(&format!("SELECT MAX(id) FROM {} WHERE at < ?", t.name())).bind(&cutoff).fetch_one(&db.read).await?;
        if let Some(cut) = cut {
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
    // 被拒絕超過 7 天的註冊申請：帳號一起刪。/ Sign-ups declined more than 7 days ago go with their accounts.
    deleted = deleted.saturating_add(super::registrations::purge_declined(db, &db_time(chrono::Utc::now().minus(crate::util::span::days(super::registrations::DECLINED_KEEP_DAYS)))).await?);
    // 還在等的註冊申請：申請留著，來源位址過了保留期就清掉。/ Sign-ups still waiting keep their place, not their address.
    deleted = deleted.saturating_add(super::registrations::forget_addresses(db, &cutoff).await?);
    // 委派 token 的呼叫紀錄（帶 IP）：90 天，連同已刪除使用者的列。/ The token call log (with IPs): 90 days, plus deleted users' rows.
    let caps = super::settings::get_solo(db).await?.api_call_caps();
    deleted = deleted.saturating_add(super::api_calls::purge(db, &cutoff, caps).await?);
    sqlx::query("DELETE FROM telepy_audit_anchor WHERE at < ? AND id NOT IN (SELECT MAX(id) FROM telepy_audit_anchor WHERE kind = 'prune' GROUP BY table_name)")
        .bind(&cutoff)
        .execute(&db.write)
        .await?;
    Ok(deleted)
}

pub async fn run(db: Db) {
    loop {
        match purge(&db).await {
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
