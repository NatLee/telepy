//! 不會到期的 API token 太久沒用的提醒。每小時看一次：不會到期、還沒撤銷、[`UNUSED_DAYS`] 天沒用過（沒用過的從
//! 建立那天算）→ 發 `token.unused` 給擁有者，一次；之後又用了就重新算（`db::api_tokens::touch` 會清掉記號）。
//! 只提醒，不撤銷：一年跑一次的排程不該被弄斷，要不要撤銷由擁有者決定。
//! The "unused for a long time" notice for API tokens that never expire. Checked hourly: never expires, not revoked
//! and unused for [`UNUSED_DAYS`] days (a token never used counts from its creation) → `token.unused` to its owner,
//! once; a later use re-arms it (`db::api_tokens::touch` clears the mark). A notice only, never a revocation: a job
//! that runs once a year must not break, and whether the token goes is its owner's call.

use std::time::Duration as StdDuration;

use chrono::{DateTime, Utc};
use serde_json::json;

use super::{Event, Kind};
use crate::auth::api_tokens::UNUSED_DAYS;
use crate::db;
use crate::state::AppState;

const INTERVAL: StdDuration = StdDuration::from_secs(3600);

/// 看一輪，回傳發了幾則。/ One pass; returns how many events went out.
pub async fn run_once(state: &AppState, now: DateTime<Utc>) -> sqlx::Result<usize> {
    let now = now.naive_utc();
    let mut sent = 0;
    for t in db::api_tokens::never_expiring_unnoticed(&state.db).await? {
        if !t.unused_too_long(now) {
            continue;
        }
        state.webhooks.emit(
            Event::new(Kind::TokenUnused)
                .to([t.user_id], None)
                .data(json!({
                    "token_id": t.id,
                    "name": t.name,
                    "prefix": t.prefix,
                    "idle_days": t.idle_days(now).unwrap_or(UNUSED_DAYS),
                    "last_used_at": crate::util::opt_db_to_iso_utc_z(&t.last_used_at),
                    "created_at": crate::util::db_to_iso_utc_z(&t.created_at),
                }))
                .link("/tunnels/api"),
        );
        db::api_tokens::mark_unused_notice(&state.db, t.id).await?;
        sent += 1;
    }
    Ok(sent)
}

pub async fn run(state: AppState) {
    loop {
        if let Err(e) = run_once(&state, Utc::now()).await {
            tracing::warn!(error = %e, "webhooks: unused token check failed");
        }
        tokio::time::sleep(INTERVAL).await;
    }
}
