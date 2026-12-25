//! 一次性 data migration：名稱（記在 `telepy_data_migration`）、各自的函式，以及依序執行的清單 `run_data_migrations`。
//! One-off data migrations: their names (recorded in `telepy_data_migration`), their functions, and
//! `run_data_migrations`, the one list that runs them in order.

use super::*;

/// 只有擁有者 / ADMIN 能管理 OS 帳號之後，非 ADMIN 被分享者以前自己建的 username 一律失效（連同允許清單與預設值）。
pub const DROP_SHAREE_USERNAMES: &str = "2026-10-22-drop-usernames-created-by-non-admin-sharees";

/// 管理員在網站設定填的那一個告警網址，搬成一個全站 webhook（同樣的狀態事件 + IP 變更、同樣的延遲），再清掉設定。
/// The admins' single alert URL from the site settings becomes a site-wide webhook (same status events + IP
/// changes, same delay); the setting is cleared afterwards.
pub const SITE_WEBHOOK_FROM_SETTINGS: &str = "2026-10-26-site-webhook-from-settings";

/// 「Telepy 當 RustDesk 伺服器」移除後（只經隧道連 RustDesk）：綁那些裝置的已存密碼（`tunnel_id` = 0，只有那個功能會建）
/// 刪掉，兩張表（裝置、帶 IP 的連線紀錄 —— 它們的 90 天清理跟著功能一起沒了）也刪掉。欄位照規則不動。
/// After Telepy-as-RustDesk-server was removed (RustDesk only through tunnels): delete the saved logins bound to
/// those devices (`tunnel_id` = 0, which only that feature created) and drop its two tables (devices, and the session
/// history with IPs whose 90-day purge went with the feature). Columns stay, as always.
pub const DROP_RUSTDESK_SERVER: &str = "2026-10-26-drop-rustdesk-server-devices";

/// CLI 的登入頁有了自己的樣子設定：先抄 OAuth 登入頁現在的樣子，升級後看起來跟以前一樣。
/// The CLI sign-in got its own look setting: start from the OAuth page's current look, so upgrades look the same.
pub const CLI_SIGNIN_STYLE: &str = "2026-10-28-cli-signin-style-from-oauth";

/// 每條隧道記下「怎麼加進來的」（`way_in`）：升級前的隧道從現有的證據補上 —— 最早一次「Accepted」事件有沒有
/// `(over websocket)`、最後一次連線的 `transport`；網頁 port 的載體（#189，2026-10-24 19:18 UTC）之前建立的隧道只可能是 SSH。
/// Every tunnel records how it was added (`way_in`); older tunnels get it from the evidence there is: whether their
/// earliest "Accepted" event says `(over websocket)`, the last connection's `transport`, and tunnels created before the
/// web-port carrier existed (#189, 2026-10-24 19:18 UTC) can only have come in over SSH.
pub const TUNNEL_WAY_IN: &str = "2026-10-30-tunnel-way-in";

/// 組織群組多了「可以被分享」（預設關）：升級前已經有通道分享給它的群組打開，現有分享照舊。
/// Organization groups got "can be shared" (off by default); groups that already had tunnels shared with them get it
/// on, so existing shares keep working.
pub const SHAREABLE_GROUPS: &str = "2026-11-08-shareable-organization-groups";
pub const PROXY_ON_BY_DEFAULT: &str = "2026-11-25-device-proxy-on-by-default";

/// 角色與群組分開：被分享的組織群組變成群組。只為分享存在的（沒有功能規則、單一登入規則、SCIM 對應）就地轉成管理員
/// 維護的群組；同時也當角色用的就複製一個同名群組（成員一樣）、把群組分享改指向它，角色留下它的成員、規則與對應。
/// 從沒算數過的分享（指向沒開放分享的組織群組）刪掉。個人群組標成群組，`shareable` 全部歸零。誰拿得到哪條通道、
/// 哪些功能都不變（成員的分享列指的是群組分享 id，那些不變）。
/// Roles and groups split: organization groups that are shared with become groups. One that exists only for sharing (no
/// feature grant, no sign-in rule, no SCIM mapping) is converted in place into an admin-kept group; one also used as a
/// role gets a copy (same name, same members) its group shares move to, and the role keeps its members, grants, rules and
/// mapping. Shares that never counted (an organization group closed to sharing) are deleted. Personal groups are marked
/// as groups and `shareable` is cleared everywhere. Nobody gains or loses a tunnel or a feature (members' share rows
/// point at group share ids, which don't change).
pub const ROLES_AND_GROUPS: &str = "2026-11-09-roles-and-groups";

/// 網頁 port 的載體（SSH over WebSocket）出貨的時間；在那之前建立的隧道只會走 SSH port。
/// When the web-port carrier shipped; tunnels created before it can only use the SSH port.
const WS_CARRIER_SHIPPED: &str = "2026-10-24 19:18:11";

/// 指令規則改成「個人 + 全站」：舊的隧道規則變成建立者的個人規則（只套用那條隧道；建立者已經不是 owner / ADMIN 就給隧道
/// owner），舊的全站規則照舊套用所有隧道。隧道已經不在的規則刪掉。
/// Command rules became personal + site-wide: a tunnel's rule becomes its creator's personal rule limited to that
/// tunnel (the tunnel owner's when the creator no longer owns or administers it); site-wide rules keep covering every
/// tunnel. Rules of tunnels that no longer exist are deleted.
pub const PERSONAL_COMMAND_RULES: &str = "2026-10-28-personal-command-rules";

/// `telepy CLI…` 這個 OAuth client 名稱改成保留給回呼到本機的 client（`oauth::client_name_problem`）。規則之前註冊、名稱像
/// CLI 但回呼網址不在本機的，是冒用這個名稱的別人的網站：改名（之後列在一般的 app 那邊、同意頁不再用第一方的說法）並
/// 撤銷它拿到的授權。
/// The OAuth client name `telepy CLI…` became reserved for clients that return to the local computer. A client from
/// before that rule with the CLI's name and a callback elsewhere is someone else's site using the name: it is renamed
/// (so it is listed with ordinary apps and the consent page drops the first-party wording) and its grants are revoked.
pub const FAKE_CLI_CLIENTS: &str = "2026-12-03-fake-cli-clients";

/// 呼叫紀錄多了每小時彙總（`telepy_api_call_hourly`）：把升級當下還在的明細算進去一次，圖表與摘要才不會從零開始。
/// The call log got an hourly roll-up: the detail rows present at the upgrade are counted into it once, so charts and
/// summaries don't start from zero.
pub const API_CALL_HOURLY: &str = "2026-12-03-api-call-hourly";

/// 金鑰與金鑰群組改成多對多：舊表（一把一組）的成員搬進新表一次。舊表留著不動（不刪欄、不刪表）。
/// Keys ↔ key groups became many-to-many: the old one-group-per-key members are copied into the new table once. The old
/// table stays as it is (no column or table is dropped).
pub const KEY_GROUPS_MANY: &str = "2026-12-15-key-groups-many";

/// 舊的一把一組表跟上新表一次（之後由 `db::groups::mirror_old_members` 保持同步），退回舊版時群組才還在。
/// The older one-group-per-key table catches up with the new one once (kept in step afterwards), so going back to an
/// older build keeps the groups.
pub const KEY_GROUP_MEMBER_MIRROR: &str = "2026-12-16-key-group-member-mirror";

/// 通道 token 不再能拿 `network:scan`（掃描要 owner / ADMIN，通道 token 只有 VIEW，從來沒用得上）：從已經發出去的
/// 通道 token 的 scope 裡拿掉，清單上就不會再列出一個永遠被拒的權限。
/// Tunnel tokens no longer carry `network:scan` (scans need owner or ADMIN, a tunnel token only has VIEW, so it never
/// worked): it is taken out of the tokens already issued, so their lists stop showing a permission that is always refused.
pub const TUNNEL_TOKEN_NO_SCAN: &str = "2026-12-04-tunnel-token-no-scan";

/// 裝置代理每個憑證經每條通道的連線上限預設從 64 改成 128：還是舊預設 64 的資料庫調一次；管理員設成別的值就不動，之後
/// 改回 64 也維持 64。
/// The device proxy's connections per credential and tunnel went from 64 to 128 by default: databases still at the old
/// default are raised once; any other value an administrator chose is kept, and setting 64 again afterwards stays 64.
pub const PROXY_CONNECTIONS_128: &str = "2026-12-04-proxy-connections-128";

/// 註冊多了「要核准」（新欄位預設要）：已經開放註冊的站維持直接開通，升級不會突然改成要核准。
/// Registration gained "needs approval" (the new column defaults to on): a site that already had registration open
/// keeps activating sign-ups directly, so an upgrade doesn't quietly change it.
pub const REGISTRATION_KEEPS_OPEN: &str = "2026-12-08-registration-keeps-open";

/// 刪除通道從 `tunnels:manage` 分出來成 `tunnels:delete`：分出來之前發的 `tunnels:manage` token 本來就刪得了，補上新的
/// scope，升級不會讓它們突然少一件能做的事。之後發的 token 要自己勾（而且要再確認一次）。
/// Deleting a tunnel left `tunnels:manage` for a scope of its own, `tunnels:delete`: tokens issued with
/// `tunnels:manage` before the split could delete, so they get the new scope and an upgrade takes nothing from them.
/// Tokens made afterwards tick it themselves (and confirm it once more).
pub const MANAGE_TOKENS_KEEP_DELETE: &str = "2026-12-23-manage-tokens-keep-delete";

/// 分享也從 `tunnels:manage` 分出來了（`tunnels:share`），一樣補給之前發的。
/// Sharing left `tunnels:manage` as well (`tunnels:share`), and tokens from before it get it the same way.
pub const MANAGE_TOKENS_KEEP_SHARE: &str = "2026-12-26-manage-tokens-keep-share";

async fn applied(pool: &SqlitePool, name: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_data_migration WHERE name = ?").bind(name).fetch_one(pool).await?;
    Ok(n > 0)
}

/// 依序套用還沒跑過的一次性 data migration（同一個 transaction 裡寫入完成紀錄）。
pub async fn run_data_migrations(pool: &SqlitePool) -> anyhow::Result<()> {
    drop_sharee_usernames(pool).await?;
    site_webhook_from_settings(pool).await?;
    drop_rustdesk_server(pool).await?;
    cli_signin_style(pool).await?;
    fake_cli_clients(pool).await?;
    personal_command_rules(pool).await?;
    tunnel_way_in(pool).await?;
    proxy_on_by_default(pool).await?;
    shareable_groups(pool).await?;
    roles_and_groups(pool).await?;
    api_call_hourly(pool).await?;
    tunnel_token_no_scan(pool).await?;
    proxy_connections_128(pool).await?;
    registration_keeps_open(pool).await?;
    key_groups_many(pool).await?;
    key_group_member_mirror(pool).await?;
    manage_tokens_keep(pool, MANAGE_TOKENS_KEEP_DELETE, crate::auth::api_tokens::DELETE).await?;
    manage_tokens_keep(pool, MANAGE_TOKENS_KEEP_SHARE, crate::auth::api_tokens::SHARE).await
}

/// 舊的一把一組表重建一次，跟上多對多之後的變動（之後每次成員變動都由 `db::groups` 同步）。
/// The older one-group-per-key table is rebuilt once to catch up with changes made since keys ↔ key groups became
/// many-to-many (from then on `db::groups` keeps it in step on every membership write).
async fn key_group_member_mirror(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, KEY_GROUP_MEMBER_MIRROR).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM telepy_key_group_member").execute(&mut *tx).await?;
    let rows = sqlx::query(
        "INSERT INTO telepy_key_group_member (user_key_id, group_id, created_at) \
         SELECT m.user_key_id, m.group_id, m.created_at FROM telepy_key_group_membership m \
         WHERE m.group_id = (SELECT MIN(group_id) FROM telepy_key_group_membership WHERE user_key_id = m.user_key_id)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(KEY_GROUP_MEMBER_MIRROR).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(rows, "data migration: the one-group-per-key table follows the many-to-many one");
    Ok(())
}

async fn key_groups_many(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, KEY_GROUPS_MANY).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let copied = sqlx::query(
        "INSERT OR IGNORE INTO telepy_key_group_membership (user_key_id, group_id, created_at) \
         SELECT user_key_id, group_id, created_at FROM telepy_key_group_member",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(KEY_GROUPS_MANY).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(copied, "data migration: key group members copied into the many-to-many table");
    Ok(())
}

async fn registration_keeps_open(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, REGISTRATION_KEEPS_OPEN).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let kept = sqlx::query("UPDATE site_settings_sitesettings SET registration_approval = 0 WHERE allow_registration = 1").execute(&mut *tx).await?.rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(REGISTRATION_KEEPS_OPEN).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(kept, "data migration: open registration stays open (no approval) after the upgrade");
    Ok(())
}

async fn proxy_connections_128(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, PROXY_CONNECTIONS_128).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let raised = sqlx::query("UPDATE site_settings_sitesettings SET proxy_max_connections = 128 WHERE proxy_max_connections = 64").execute(&mut *tx).await?.rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(PROXY_CONNECTIONS_128).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(raised, "data migration: device proxy connections per credential and tunnel default to 128");
    Ok(())
}

async fn tunnel_token_no_scan(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, TUNNEL_TOKEN_NO_SCAN).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, scope FROM telepy_api_token WHERE machine_tunnel_id IS NOT NULL").fetch_all(&mut *tx).await?;
    let mut changed = 0u64;
    for (id, scope) in rows {
        let kept: Vec<&str> = scope.split_whitespace().filter(|s| *s != "network:scan").collect();
        if kept.len() == scope.split_whitespace().count() {
            continue;
        }
        changed = changed.saturating_add(sqlx::query("UPDATE telepy_api_token SET scope = ? WHERE id = ?").bind(kept.join(" ")).bind(id).execute(&mut *tx).await?.rows_affected());
    }
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(TUNNEL_TOKEN_NO_SCAN).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    if changed > 0 {
        tracing::info!(changed, "data migration: network:scan taken out of tunnel tokens (they could never scan)");
    }
    Ok(())
}

/// `left` 從 `tunnels:manage` 分出來了：之前發的管理 token 補上它，只補這一次。通道 token 從來沒有 `tunnels:manage`。
/// `left` is no longer part of `tunnels:manage`: manage tokens from before get it, this once. Tunnel tokens never held
/// `tunnels:manage`.
async fn manage_tokens_keep(pool: &SqlitePool, upgrade: &str, left: &str) -> anyhow::Result<()> {
    use crate::auth::api_tokens::{with_scope, MANAGE};
    if applied(pool, upgrade).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, scope FROM telepy_api_token WHERE machine_tunnel_id IS NULL").fetch_all(&mut *tx).await?;
    let mut changed = 0u64;
    for (id, scope) in rows {
        let held: Vec<String> = scope.split_whitespace().map(str::to_string).collect();
        if !held.iter().any(|s| s == MANAGE) || held.iter().any(|s| s == left) {
            continue;
        }
        let with = with_scope(held, left);
        changed = changed.saturating_add(sqlx::query("UPDATE telepy_api_token SET scope = ? WHERE id = ?").bind(with.join(" ")).bind(id).execute(&mut *tx).await?.rows_affected());
    }
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(upgrade).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    if changed > 0 {
        tracing::info!(changed, added = left, "data migration: tokens with tunnels:manage keep what left it");
    }
    Ok(())
}

async fn api_call_hourly(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, API_CALL_HOURLY).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let hours = sqlx::query(
        "INSERT INTO telepy_api_call_hourly (hour, user_id, token_id, grant_id, method, route, calls, errors, duration_ms, max_ms) \
         SELECT substr(at, 1, 13), user_id, IFNULL(token_id, 0), IFNULL(grant_id, 0), method, route, COUNT(*), COALESCE(SUM(status >= 400), 0), COALESCE(SUM(duration_ms), 0), COALESCE(MAX(duration_ms), 0) \
         FROM telepy_api_call GROUP BY 1, 2, 3, 4, 5, 6 \
         ON CONFLICT (hour, user_id, token_id, grant_id, method, route) DO NOTHING",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(API_CALL_HOURLY).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(hours, "data migration: the API call log's hourly roll-up is filled from the rows kept so far");
    Ok(())
}

/// 管理員維護的群組裡沒人用的名稱：同名就加「 (shared)」，再撞就加數字。/ A name no admin-kept group uses yet.
pub fn free_group_name(name: &str, taken: &std::collections::HashSet<String>) -> String {
    if !taken.contains(&name.to_lowercase()) {
        return name.to_string();
    }
    let shared = format!("{name} (shared)");
    if !taken.contains(&shared.to_lowercase()) {
        return shared;
    }
    (2..).map(|n| format!("{name} (shared {n})")).find(|c| !taken.contains(&c.to_lowercase())).unwrap_or(shared)
}

async fn roles_and_groups(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, ROLES_AND_GROUPS).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let shared: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT id, name, description, shareable FROM telepy_user_group \
         WHERE owner_id IS NULL AND purpose = 'role' AND id IN (SELECT group_id FROM telepy_group_share) ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut taken: std::collections::HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT lower(COALESCE(display_name, name)) FROM telepy_user_group WHERE owner_id IS NULL AND purpose = 'group'")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let (mut converted, mut copied, mut dropped) = (0i32, 0i32, 0i32);
    let mut unsynced: Vec<String> = Vec::new();
    for (id, name, description, shareable) in shared {
        if !shareable {
            // 沒開放分享的組織群組，它的分享從來不算（比對會跳過）：刪掉，誰都不會因此多或少。
            // Closed to sharing: its shares never counted (the reconcile skipped them), so deleting them changes nothing.
            sqlx::query("DELETE FROM telepy_group_share_username WHERE group_share_id IN (SELECT id FROM telepy_group_share WHERE group_id = ?)").bind(id).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM telepy_group_share WHERE group_id = ?").bind(id).execute(&mut *tx).await?;
            dropped = dropped.saturating_add(1);
            continue;
        }
        // 只有功能規則才讓它是角色：沒有功能規則的成員資格什麼功能都不決定，所以就地轉成群組不會改到任何人的功能，
        // 而且單一登入規則、授予紀錄、SCIM 對應都留在同一個 id 上 —— 身分提供者照樣維護它的成員（被移出團隊的人一樣
        // 會失去通道）。/ Only feature rules make it a role: membership without rules decides no feature, so converting
        // it in place changes nobody's features, and its sign-in rules, grant records and SCIM mapping stay on the same id —
        // the identity provider keeps its members as before (someone taken out of the team still loses the tunnel).
        let used_as_role: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telepy_feature_grant WHERE subject_kind = 'group' AND subject_id = ?)")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let label = free_group_name(&name, &taken);
        taken.insert(label.to_lowercase());
        let placeholder = super::features::placeholder("group");
        if used_as_role {
            let new_id = sqlx::query("INSERT INTO telepy_user_group (name, description, created_at, display_name, purpose) VALUES (?, ?, ?, ?, 'group')")
                .bind(&placeholder)
                .bind(&description)
                .bind(crate::util::now_db())
                .bind(&label)
                .execute(&mut *tx)
                .await?
                .last_insert_rowid();
            sqlx::query("INSERT OR IGNORE INTO telepy_user_group_member (group_id, user_id) SELECT ?, user_id FROM telepy_user_group_member WHERE group_id = ?")
                .bind(new_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE telepy_group_share SET group_id = ? WHERE group_id = ?").bind(new_id).bind(id).execute(&mut *tx).await?;
            // 單一登入規則與授予紀錄也複製一份給新群組：身分提供者把人移出團隊時，這個群組一樣會拿掉他，通道跟著收回。
            // Copy the sign-in rules and grant records to the new group too: when the identity provider takes someone out
            // of the team, this group drops them as well and the tunnel goes with it.
            sqlx::query("INSERT INTO telepy_oidc_group_rule (provider_id, idp_group, target, group_id) SELECT provider_id, idp_group, target, ? FROM telepy_oidc_group_rule WHERE target = 'group' AND group_id = ?")
                .bind(new_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT OR IGNORE INTO telepy_oidc_grant (provider_id, user_id, target, group_id, created_at) SELECT provider_id, user_id, target, ?, created_at FROM telepy_oidc_grant WHERE target = 'group' AND group_id = ?")
                .bind(new_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            // SCIM 只認得原本的 id，沒辦法同時維護這份複本：說出來，請管理員看一下。/ SCIM only knows the old id: say so.
            let scim: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telepy_scim_group WHERE group_id = ?)").bind(id).fetch_one(&mut *tx).await?;
            if scim {
                unsynced.push(label.clone());
            }
            copied = copied.saturating_add(1);
        } else {
            sqlx::query("UPDATE telepy_user_group SET purpose = 'group', display_name = ?, name = ? WHERE id = ?").bind(&label).bind(&placeholder).bind(id).execute(&mut *tx).await?;
            converted = converted.saturating_add(1);
        }
    }
    sqlx::query("UPDATE telepy_user_group SET purpose = 'group' WHERE owner_id IS NOT NULL").execute(&mut *tx).await?;
    // 新程式不再讀 `shareable`；管理員維護的群組留 1，萬一退回舊版，舊版的比對也照樣算它們的分享。
    // Nothing reads `shareable` any more; admin-kept groups keep 1 so a rollback to an older build still counts their shares.
    sqlx::query("UPDATE telepy_user_group SET shareable = CASE WHEN owner_id IS NULL AND purpose = 'group' THEN 1 ELSE 0 END").execute(&mut *tx).await?;
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(ROLES_AND_GROUPS).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(converted, copied, dropped, "data migration: shared organization groups became groups");
    if !unsynced.is_empty() {
        tracing::warn!(groups = ?unsynced, "data migration: these groups were copied from SCIM-pushed roles that also had feature rules; SCIM keeps the roles, not the copies — check the copies' members on the admin Groups page");
    }
    Ok(())
}

/// 裝置代理改成預設開：v2.20.0 建的那一欄預設是關，分不出「沒動過」與「刻意關掉」，所以開一次；之後管理員關掉就維持關。
/// The device proxy became on by default: the column v2.20.0 created defaulted to off, and "never touched" can't be
/// told from "turned off on purpose", so it is switched on once; an administrator turning it off afterwards stays off.
async fn proxy_on_by_default(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, PROXY_ON_BY_DEFAULT).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let switched = sqlx::query("UPDATE site_settings_sitesettings SET proxy_enabled = 1 WHERE proxy_enabled = 0").execute(&mut *tx).await?.rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(PROXY_ON_BY_DEFAULT).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(switched, "data migration: the device proxy is on by default");
    Ok(())
}

async fn shareable_groups(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, SHAREABLE_GROUPS).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let opened = sqlx::query("UPDATE telepy_user_group SET shareable = 1 WHERE owner_id IS NULL AND id IN (SELECT group_id FROM telepy_group_share)")
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(SHAREABLE_GROUPS).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(opened, "data migration: organization groups already shared with tunnels stay shareable");
    Ok(())
}

async fn tunnel_way_in(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, TUNNEL_WAY_IN).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let filled = sqlx::query(
        "UPDATE authorized_keys_reverseserverauthorizedkeys SET way_in = COALESCE( \
             (SELECT CASE WHEN e.message LIKE '%(over websocket)' THEN 'websocket' ELSE 'ssh' END FROM telepy_gateway_event e \
              WHERE e.tunnel_id = authorized_keys_reverseserverauthorizedkeys.id AND e.event = 'accepted' ORDER BY e.id LIMIT 1), \
             (SELECT CASE p.transport WHEN 'websocket' THEN 'websocket' WHEN 'tcp' THEN 'ssh' END FROM telepy_tunnel_endpoint p \
              WHERE p.tunnel_id = authorized_keys_reverseserverauthorizedkeys.id), \
             CASE WHEN created_at < ? THEN 'ssh' END) \
         WHERE way_in IS NULL",
    )
    .bind(WS_CARRIER_SHIPPED)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(TUNNEL_WAY_IN).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::debug!(filled, "data migration: tunnels know how they were added");
    Ok(())
}

async fn personal_command_rules(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, PERSONAL_COMMAND_RULES).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE telepy_command_rule SET scope = 'site', all_tunnels = 1 WHERE scope IS NULL AND tunnel_id IS NULL").execute(&mut *tx).await?;
    let gone = sqlx::query(
        "DELETE FROM telepy_command_rule WHERE scope IS NULL AND tunnel_id IS NOT NULL \
         AND tunnel_id NOT IN (SELECT id FROM authorized_keys_reverseserverauthorizedkeys)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    // 建立者還是 owner / ADMIN 就歸他，否則歸隧道 owner。/ The creator while they still own / administer it, else the owner.
    let moved = sqlx::query(
        "UPDATE telepy_command_rule SET scope = 'user', all_tunnels = 0, user_id = ( \
             SELECT CASE WHEN r.created_by_id = t.user_id OR EXISTS ( \
                 SELECT 1 FROM tunnels_tunnelsharing s WHERE s.tunnel_id = t.id AND s.shared_with_id = r.created_by_id \
                 AND LOWER(s.permission_type) = 'admin') THEN r.created_by_id ELSE t.user_id END \
             FROM telepy_command_rule r JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = r.tunnel_id \
             WHERE r.id = telepy_command_rule.id) \
         WHERE scope IS NULL AND tunnel_id IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query(
        "INSERT OR IGNORE INTO telepy_command_rule_target (rule_id, tunnel_id) \
         SELECT id, tunnel_id FROM telepy_command_rule WHERE scope = 'user' AND tunnel_id IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(PERSONAL_COMMAND_RULES).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    if moved > 0 || gone > 0 {
        tracing::info!(moved, gone, "data migration: tunnel command rules are now their creators' personal rules");
    }
    Ok(())
}

async fn fake_cli_clients(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, FAKE_CLI_CLIENTS).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let clients: Vec<(String, String, String)> = sqlx::query_as("SELECT client_id, client_name, redirect_uris FROM telepy_oauth_client").fetch_all(&mut *tx).await?;
    let now = crate::util::now_db();
    let (mut renamed, mut revoked) = (0u64, 0u64);
    for (id, name, uris) in clients {
        let uris: Vec<String> = serde_json::from_str(&uris).unwrap_or_default();
        if crate::oauth::client_name_problem(&name, &uris, false).is_none() {
            continue;
        }
        let new_name: String = format!("Unverified app ({})", name.trim()).chars().take(crate::oauth::MAX_CLIENT_NAME_LEN).collect();
        sqlx::query("UPDATE telepy_oauth_client SET client_name = ? WHERE client_id = ?").bind(&new_name).bind(&id).execute(&mut *tx).await?;
        revoked = revoked.saturating_add(sqlx::query("UPDATE telepy_oauth_grant SET revoked_at = ? WHERE client_id = ? AND revoked_at IS NULL").bind(&now).bind(&id).execute(&mut *tx).await?.rows_affected());
        renamed = renamed.saturating_add(1);
        tracing::warn!(client_id = %id, name = %name, redirect_uris = ?uris, "data migration: an OAuth client used the telepy CLI's name with a callback that is not local; renamed and its grants revoked");
    }
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(FAKE_CLI_CLIENTS).bind(&now).execute(&mut *tx).await?;
    tx.commit().await?;
    if renamed > 0 {
        tracing::warn!(renamed, revoked, "data migration: OAuth clients posing as the telepy CLI were renamed and their grants revoked");
    }
    Ok(())
}

async fn cli_signin_style(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, CLI_SIGNIN_STYLE).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE site_settings_sitesettings SET signin_cli_style = signin_oauth_style WHERE id = 1").execute(&mut *tx).await?;
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(CLI_SIGNIN_STYLE).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn drop_rustdesk_server(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, DROP_RUSTDESK_SERVER).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let logins = sqlx::query("DELETE FROM telepy_credential WHERE tunnel_id = 0").execute(&mut *tx).await?.rows_affected();
    sqlx::query("DROP TABLE IF EXISTS telepy_rustdesk_session").execute(&mut *tx).await?;
    sqlx::query("DROP TABLE IF EXISTS telepy_rustdesk_device").execute(&mut *tx).await?;
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(DROP_RUSTDESK_SERVER).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    if logins > 0 {
        tracing::info!(logins, "data migration: removed saved logins of RustDesk-server devices");
    }
    Ok(())
}

async fn site_webhook_from_settings(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, SITE_WEBHOOK_FROM_SETTINGS).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let row: Option<(String, i64)> = sqlx::query_as("SELECT notify_webhook_url, notify_down_delay FROM site_settings_sitesettings WHERE id = 1").fetch_optional(&mut *tx).await?;
    if let Some((url, delay)) = row.filter(|(u, _)| !u.trim().is_empty()) {
        let now = crate::util::now_db();
        sqlx::query(
            "INSERT INTO telepy_webhook (user_id, scope, name, url, format, language, events, all_tunnels, delay, enabled, created_at, updated_at) \
             VALUES (NULL, 'site', 'Status alerts', ?, 'auto', 'en', 'tunnel.offline,tunnel.online,tunnel.degraded,tunnel.recovered,tunnel.ip_changed', 1, ?, 1, ?, ?)",
        )
        .bind(url.trim())
        .bind(delay.max(0))
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE site_settings_sitesettings SET notify_webhook_url = '' WHERE id = 1").execute(&mut *tx).await?;
        tracing::info!("data migration: the site's alert webhook URL is now a site-wide webhook");
    }
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(SITE_WEBHOOK_FROM_SETTINGS).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn drop_sharee_usernames(pool: &SqlitePool) -> anyhow::Result<()> {
    if applied(pool, DROP_SHAREE_USERNAMES).await? {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let victims: Vec<i64> = sqlx::query_scalar(
        "SELECT u.id FROM authorized_keys_reverseserverusernames u \
         JOIN authorized_keys_reverseserverauthorizedkeys t ON t.id = u.reverse_server_id \
         WHERE u.user_id <> t.user_id AND NOT EXISTS ( \
             SELECT 1 FROM tunnels_tunnelsharing s \
             WHERE s.tunnel_id = t.id AND s.shared_with_id = u.user_id AND LOWER(s.permission_type) = 'admin')",
    )
    .fetch_all(&mut *tx)
    .await?;
    for id in &victims {
        sqlx::query("DELETE FROM tunnels_tunnelsharingallowedusername WHERE reverse_server_username_id = ?").bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET default_username_id = NULL WHERE default_username_id = ?").bind(id).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM authorized_keys_reverseserverusernames WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("INSERT INTO telepy_data_migration (name, applied_at) VALUES (?, ?)").bind(DROP_SHAREE_USERNAMES).bind(crate::util::now_db()).execute(&mut *tx).await?;
    tx.commit().await?;
    if !victims.is_empty() {
        tracing::info!(removed = victims.len(), "data migration: dropped target usernames created by non-admin sharees");
    }
    Ok(())
}
