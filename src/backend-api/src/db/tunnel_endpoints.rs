//! 每條隧道最後一次是從哪個公網 IP 連上 gateway 的：一條隧道一列、每次覆寫，隧道刪除時一起刪。
//! 不從 `telepy_gateway_event` 推：那張表有列數上限，常斷線的裝置會把別條隧道的舊紀錄擠掉。
//! Last known public IP of each tunnel's device: one row per tunnel, overwritten on every connect and
//! deleted with the tunnel. Not derived from the capped event log, where a flapping device can push
//! other tunnels' rows out.
//! 這裡只讀；寫在 `periods`。/ Reading only; the writes are in `periods`.

use std::collections::HashMap;

use sqlx::FromRow;

use super::Db;

#[derive(Debug, Clone, FromRow)]
pub struct LastEndpoint {
    pub tunnel_id: i64,
    pub ip: String,
    pub connected_at: String,
    pub last_seen_at: String,
    /// 上一個公網 IP（最近一次換之前的）。/ The public address before the latest change.
    pub previous_ip: Option<String>,
    pub changed_at: Option<String>,
    /// 裝置真正的公網 IP：gateway 看到的（是公網位址時）或裝置經 `/api/whoami` 回報的。
    /// The device's real public IP: the gateway's peer when public, else what the device reported via /api/whoami.
    pub public_ip: Option<String>,
    /// gateway / device / lookup
    pub public_source: Option<String>,
    /// 裝置的內網網卡（JSON：`[{iface, ip, prefix}]`）。/ The device's LAN interfaces (JSON).
    pub lan: Option<String>,
    pub hostname: Option<String>,
    /// 最後一次登入裝置查位址的時間與錯誤。/ When the device was last asked for its addresses, and the error.
    pub probed_at: Option<String>,
    pub probe_error: Option<String>,
    /// 裝置的基本狀況（`device_facts::Facts` 的 JSON）與讀到的時間。/ Device facts (JSON) and when they were read.
    pub facts: Option<String>,
    pub facts_at: Option<String>,
    /// 最後一次怎麼連上 gateway：tcp（SSH port）或 websocket（網頁 port）；升級前的列為 NULL。
    /// How the device last reached the gateway: tcp (SSH port) or websocket (web port); NULL on older rows.
    pub transport: Option<String>,
    /// websocket 那次有沒有 TLS（wss）；tcp 與升級前的列 = None。/ Whether that WebSocket had TLS; None for tcp / older rows.
    pub transport_tls: Option<bool>,
}

const E: &str = "telepy_tunnel_endpoint";
const T: &str = "authorized_keys_reverseserverauthorizedkeys";
const COLUMNS: &str = "tunnel_id, ip, connected_at, last_seen_at, previous_ip, changed_at, public_ip, public_source, lan, hostname, probed_at, probe_error, facts, facts_at, transport, transport_tls";

/// 該再問一次位址的隧道（還沒在這次連線問過，或上次問是 `stale_before` 之前）：(tunnel_id, reverse_port)。
/// Tunnels due for an address probe: never asked during the current connection, or asked before `stale_before`.
pub async fn probe_due(db: &Db, stale_before: &str) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as(&format!(
        "SELECT t.id, t.reverse_port FROM {E} e JOIN {T} t ON t.id = e.tunnel_id \
         WHERE e.probed_at IS NULL OR e.probed_at < e.connected_at OR e.probed_at < ?"
    ))
    .bind(stale_before)
    .fetch_all(&db.read)
    .await
}

/// 看得到的隧道最後一次有連線活動的時間（DB 格式）：endpoint 表的 last_seen_at，加上 gateway 的 forward /
/// disconnect 事件（endpoint 表是 #121 才有的，更早連過的隧道只在事件裡）。有值 = 曾經連上過。
/// 只有時間、沒有 IP，所以給所有看得到隧道的人。
/// Last connection activity per visible tunnel: the endpoint row plus forward / disconnect events (the endpoint
/// table is newer than some tunnels). Present = the tunnel has connected at least once. Time only, no IP.
pub async fn last_seen_visible_to(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, String>> {
    // 每條通道從 `telepy_gateway_event_connected` 的尾端拿一筆，不翻它的歷史。/ One row per tunnel from the end of
    // `telepy_gateway_event_connected`, not a walk through its history.
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!(
        "WITH mine(id) AS (SELECT id FROM {T} WHERE user_id = ? UNION SELECT tunnel_id FROM tunnels_tunnelsharing WHERE shared_with_id = ?) \
         SELECT id, MAX(at) FROM ( \
           SELECT mine.id, e.last_seen_at AS at FROM mine JOIN {E} e ON e.tunnel_id = mine.id \
           UNION ALL \
           SELECT id, (SELECT MAX(at) FROM telepy_gateway_event WHERE tunnel_id = mine.id AND event IN ('forward', 'disconnect') AND tunnel_id IS NOT NULL) FROM mine \
         ) WHERE at IS NOT NULL GROUP BY id"
    ))
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().collect())
}

/// 使用者看得到的隧道（owned ∪ shared）的最後已知來源，以 tunnel id 為鍵。
pub async fn visible_to(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, LastEndpoint>> {
    let rows: Vec<LastEndpoint> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM {E} \
         WHERE tunnel_id IN (SELECT id FROM {T} WHERE user_id = ? UNION SELECT tunnel_id FROM tunnels_tunnelsharing WHERE shared_with_id = ?)"
    ))
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().map(|r| (r.tunnel_id, r)).collect())
}

/// 一條隧道的最後紀錄（單筆 retrieve、立即重新整理、MCP 用）。/ One tunnel's row.
pub async fn of_tunnel(db: &Db, tunnel_id: i64) -> sqlx::Result<Option<LastEndpoint>> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM {E} WHERE tunnel_id = ?")).bind(tunnel_id).fetch_optional(&db.read).await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    use super::*;

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(&db.write).await.unwrap();
    }

    /// 通道清單每次都問這個：答案是兩個來源裡較晚的那個時間，而且歷史多長都一樣快。以前它把每條通道的事件全部翻過一遍，
    /// 資料不在快取裡時一次清單最久 67 秒（正式環境，2026-12-23）。
    /// Every read of the tunnel list asks this: the answer is the later of the two sources, and it takes as long however
    /// long the history is. It used to go through every event of every tunnel, and with none of it cached one list took
    /// up to 67 s (production, 2026-12-23).
    #[tokio::test]
    async fn the_last_time_seen_costs_the_same_however_long_the_history() {
        let db = Db::open_memory().await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        for id in [1, 2] {
            exec(&db, &format!("INSERT INTO auth_user (id, password, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) VALUES ({id}, '', 0, 'u{id}', '', '', 0, 1, '', '')")).await;
        }
        for (id, owner) in [(1, 1), (2, 1), (3, 1), (4, 1), (5, 2), (6, 2)] {
            exec(&db, &format!("INSERT INTO {T} (id, host_friendly_name, key, reverse_port, created_at, updated_at, user_id) VALUES ({id}, 't{id}', 'k{id}', {id}, '', '', {owner})")).await;
        }
        exec(&db, "INSERT INTO tunnels_tunnelsharing (tunnel_id, shared_with_id, shared_by_id, shared_at, updated_at, permission_type) VALUES (5, 1, 2, '', '', 'VIEW')").await;
        // 1：兩邊都有，紀錄較晚；2：只有紀錄；3：只有事件；4：從沒連上（別種事件不算）；5：分享給我的；6：別人的。
        // 1: in both, the row is later; 2: the row only; 3: events only; 4: never connected (other events do not count);
        // 5: shared with me; 6: someone else's.
        for (id, at) in [(1, "2027-01-01"), (2, "2026-02-02")] {
            exec(&db, &format!("INSERT INTO {E} (tunnel_id, ip, connected_at, last_seen_at) VALUES ({id}, '', '', '{at}')")).await;
        }
        for (tunnel, event, at) in [("3", "forward", "2026-03-01"), ("3", "disconnect", "2026-03-03"), ("3", "accepted", "2026-09-09"), ("4", "accepted", "2026-09-09"), ("5", "disconnect", "2026-05-05"), ("6", "forward", "2026-06-06"), ("NULL", "disconnect", "2026-09-09")] {
            exec(&db, &format!("INSERT INTO telepy_gateway_event (at, event, tunnel_id, message) VALUES ('{at}', '{event}', {tunnel}, '')")).await;
        }
        let steps = db.count_steps().await;
        let mut cost = Vec::new();
        for history in [50, 5_000] {
            exec(&db, &format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {history}) INSERT INTO telepy_gateway_event (at, event, tunnel_id, message) SELECT printf('2026-01-01 %05d', i), 'forward', 1, '' FROM n")).await;
            steps.store(0, Relaxed);
            let seen = last_seen_visible_to(&db, 1).await.unwrap();
            cost.push(steps.load(Relaxed));
            let want = [(1, "2027-01-01"), (2, "2026-02-02"), (3, "2026-03-03"), (5, "2026-05-05")];
            assert_eq!(seen, want.into_iter().map(|(id, at)| (id, at.to_string())).collect());
        }
        assert!(cost[1] <= cost[0] + 2, "steps of a hundred, with 50 events and with 5,000: {cost:?}");
    }
}
