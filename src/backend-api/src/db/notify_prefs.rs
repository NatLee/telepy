//! 站內通知偏好的三張表（規則在 `crate::notify_prefs`）。/ The three tables behind `crate::notify_prefs`.

use sqlx::SqliteConnection;

use super::Db;
use crate::util::now_db;

/// 全站預設的一列。/ One site-default row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DefaultRow {
    pub event: String,
    pub channel: String,
    pub enabled: Option<bool>,
    pub locked: bool,
}

/// 個人覆寫的一列。/ One personal override.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PrefRow {
    pub event: String,
    pub channel: String,
    pub enabled: bool,
}

/// 一條隧道的靜音（附隧道名稱）。/ A tunnel mute, with the tunnel's name.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MuteRow {
    pub tunnel_id: i64,
    pub scope: String,
    pub tunnel_name: String,
}

pub async fn defaults(db: &Db) -> sqlx::Result<Vec<DefaultRow>> {
    sqlx::query_as("SELECT event, channel, enabled, locked FROM telepy_notify_default").fetch_all(&db.read).await
}

/// 設全站的開 / 關（None = 回到內建），保留鎖。回傳有沒有改到什麼。沒有那一列就是內建的，所以回到內建不必新增一列。
/// Set a site value (None = built-in), keeping the lock. Whether it changed anything. No row means built-in, so going back to
/// that adds none.
pub async fn set_default(conn: &mut SqliteConnection, event: &str, channel: &str, enabled: Option<bool>) -> sqlx::Result<bool> {
    let sql = match enabled {
        None => "UPDATE telepy_notify_default SET enabled = ?3, updated_at = ?4 WHERE event = ?1 AND channel = ?2 AND enabled IS NOT NULL",
        Some(_) => {
            "INSERT INTO telepy_notify_default (event, channel, enabled, locked, updated_at) VALUES (?1, ?2, ?3, 0, ?4) \
             ON CONFLICT (event, channel) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at WHERE enabled IS NOT excluded.enabled"
        }
    };
    let done = sqlx::query(sql).bind(event).bind(channel).bind(enabled).bind(now_db()).execute(conn).await?;
    Ok(done.rows_affected() > 0)
}

/// 鎖 / 解鎖一個事件（每個管道都設）。回傳有沒有改到什麼。/ Lock or unlock an event (on every channel row). Whether it changed anything.
pub async fn set_locked(conn: &mut SqliteConnection, event: &str, channels: &[&str], locked: bool) -> sqlx::Result<bool> {
    let sql = if locked {
        "INSERT INTO telepy_notify_default (event, channel, enabled, locked, updated_at) VALUES (?1, ?2, NULL, 1, ?3) \
         ON CONFLICT (event, channel) DO UPDATE SET locked = 1, updated_at = excluded.updated_at WHERE locked = 0"
    } else {
        "UPDATE telepy_notify_default SET locked = 0, updated_at = ?3 WHERE event = ?1 AND channel = ?2 AND locked = 1"
    };
    let mut changed = false;
    for ch in channels {
        changed |= sqlx::query(sql).bind(event).bind(ch).bind(now_db()).execute(&mut *conn).await?.rows_affected() > 0;
    }
    Ok(changed)
}

pub async fn prefs(db: &Db, user_id: i64) -> sqlx::Result<Vec<PrefRow>> {
    sqlx::query_as("SELECT event, channel, enabled FROM telepy_notify_pref WHERE user_id = ?").bind(user_id).fetch_all(&db.read).await
}

/// 設我的值；None = 刪掉（繼承）。/ Set my value; None deletes it (inherit).
pub async fn set_pref(db: &Db, user_id: i64, event: &str, channel: &str, enabled: Option<bool>) -> sqlx::Result<()> {
    match enabled {
        None => {
            sqlx::query("DELETE FROM telepy_notify_pref WHERE user_id = ? AND event = ? AND channel = ?")
                .bind(user_id)
                .bind(event)
                .bind(channel)
                .execute(&db.write)
                .await?;
        }
        Some(v) => {
            sqlx::query(
                "INSERT INTO telepy_notify_pref (user_id, event, channel, enabled, updated_at) VALUES (?, ?, ?, ?, ?) \
                 ON CONFLICT (user_id, event, channel) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
            )
            .bind(user_id)
            .bind(event)
            .bind(channel)
            .bind(v)
            .bind(now_db())
            .execute(&db.write)
            .await?;
        }
    }
    Ok(())
}

pub async fn mutes(db: &Db, user_id: i64) -> sqlx::Result<Vec<MuteRow>> {
    sqlx::query_as(
        "SELECT m.tunnel_id, m.scope, t.host_friendly_name AS tunnel_name FROM telepy_notify_tunnel_mute m \
         JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = m.tunnel_id WHERE m.user_id = ? ORDER BY t.host_friendly_name",
    )
    .bind(user_id)
    .fetch_all(&db.read)
    .await
}

pub async fn set_mute(db: &Db, user_id: i64, tunnel_id: i64, scope: Option<&str>) -> sqlx::Result<()> {
    match scope {
        None => {
            sqlx::query("DELETE FROM telepy_notify_tunnel_mute WHERE user_id = ? AND tunnel_id = ?").bind(user_id).bind(tunnel_id).execute(&db.write).await?;
        }
        Some(s) => {
            sqlx::query(
                "INSERT INTO telepy_notify_tunnel_mute (user_id, tunnel_id, scope, created_at) VALUES (?, ?, ?, ?) \
                 ON CONFLICT (user_id, tunnel_id) DO UPDATE SET scope = excluded.scope",
            )
            .bind(user_id)
            .bind(tunnel_id)
            .bind(s)
            .bind(now_db())
            .execute(&db.write)
            .await?;
        }
    }
    Ok(())
}
