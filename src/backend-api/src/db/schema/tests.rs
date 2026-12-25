//! 測試：對一個空的資料庫建出整份 schema、再跑一次不變（冪等）、舊資料庫補上欄位，以及各個 data migration。
//! Tests: the whole schema built on an empty database, a second run changing nothing (idempotent), an older
//! database gaining its columns, and the data migrations.

use super::*;
use crate::db::pool::Db;

#[test]
fn migrated_group_names_never_collide_among_admin_kept_groups() {
    let taken: std::collections::HashSet<String> = ["ops".to_string(), "ops (shared)".to_string()].into_iter().collect();
    assert_eq!(free_group_name("dev", &taken), "dev");
    assert_eq!(free_group_name("OPS", &taken), "OPS (shared 2)");
    let one: std::collections::HashSet<String> = ["ops".to_string()].into_iter().collect();
    assert_eq!(free_group_name("Ops", &one), "Ops (shared)");
}

#[tokio::test]
async fn fresh_db_gets_full_schema_and_is_idempotent() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    assert!(column_exists(&db.write, "site_settings_sitesettings", "remote_browser_language").await.unwrap());
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM site_settings_sitesettings WHERE id = 1")
        .fetch_one(&db.read)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn tunnel_tokens_lose_network_scan_once_and_personal_tokens_keep_it() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(TUNNEL_TOKEN_NO_SCAN).execute(&db.write).await.unwrap();
    let now = crate::util::now_db();
    for (id, scope, machine) in [
        (1, "tunnels:read network:scan ssh:exec", Some(5)),
        (2, "tunnels:read ssh:files", Some(5)),
        (3, "tunnels:read network:scan", None),
    ] {
        sqlx::query("INSERT INTO telepy_api_token (id, user_id, name, prefix, token_hash, scope, expires_at, created_at, machine_tunnel_id) VALUES (?, 1, 't', 'tpt_x', ?, ?, '2099-01-01 00:00:00.000000', ?, ?)")
            .bind(id).bind(format!("hash{id}")).bind(scope).bind(&now).bind(machine).execute(&db.write).await.unwrap();
    }
    ensure_schema(&db.write).await.unwrap();
    let scopes: Vec<String> = sqlx::query_scalar("SELECT scope FROM telepy_api_token ORDER BY id").fetch_all(&db.read).await.unwrap();
    assert_eq!(scopes, ["tunnels:read ssh:exec", "tunnels:read ssh:files", "tunnels:read network:scan"]);
    // 只跑一次：之後放回去的不會再被拿掉。/ Runs once: put back afterwards, it stays.
    sqlx::query("UPDATE telepy_api_token SET scope = 'tunnels:read network:scan' WHERE id = 1").execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    let first: String = sqlx::query_scalar("SELECT scope FROM telepy_api_token WHERE id = 1").fetch_one(&db.read).await.unwrap();
    assert_eq!(first, "tunnels:read network:scan");
}

/// 從 `tunnels:manage` 分出去的（刪除、分享）：分出去之前發的管理 token 補上它，因為本來就做得到；其他的一把都不多：沒有
/// `tunnels:manage` 的、通道 token、已經有的。各只跑一次，所以之後刻意不給的不會被補上。
/// What left `tunnels:manage` (deleting, sharing): manage tokens from before get it, since they could do it already; no
/// other token gains anything: ones without `tunnels:manage`, tunnel tokens, ones that have it. Each runs once, so a
/// token made afterwards without it on purpose is never given it.
#[tokio::test]
async fn what_left_manage_stays_with_the_tokens_that_could_do_it() {
    for (upgrade, left) in [("2026-12-23-manage-tokens-keep-delete", "tunnels:delete"), ("2026-12-26-manage-tokens-keep-share", "tunnels:share")] {
        let db = Db::open_memory().await.unwrap();
        ensure_schema(&db.write).await.unwrap();
        let ran = sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(upgrade).execute(&db.write).await.unwrap();
        assert_eq!(ran.rows_affected(), 1, "{upgrade} runs, and says so");
        // 沒有它的管理 token 該補在哪裡：標準順序。/ Where a manage token without it gets it: in the canonical order.
        let everything = "tunnels:read ssh:exec tunnels:join tunnels:share tunnels:delete tunnels:manage";
        let without = everything.replace(&format!("{left} "), "");
        let tokens = [
            ("tunnels:read tunnels:manage", None, format!("tunnels:read {left} tunnels:manage")),
            (&without, None, everything.to_string()),
            (everything, None, everything.to_string()),
            ("tunnels:read ssh:exec", None, "tunnels:read ssh:exec".to_string()),
            ("tunnels:read ssh:exec", Some(5), "tunnels:read ssh:exec".to_string()),
        ];
        for (id, (scope, machine, _)) in (1i64..).zip(&tokens) {
            sqlx::query("INSERT INTO telepy_api_token (id, user_id, name, prefix, token_hash, scope, expires_at, created_at, machine_tunnel_id) VALUES (?, 1, 't', 'tpt_x', ?, ?, '2099-01-01 00:00:00.000000', ?, ?)")
                .bind(id).bind(format!("hash{id}")).bind(scope).bind(crate::util::now_db()).bind(machine).execute(&db.write).await.unwrap();
        }
        ensure_schema(&db.write).await.unwrap();
        let scopes: Vec<String> = sqlx::query_scalar("SELECT scope FROM telepy_api_token ORDER BY id").fetch_all(&db.read).await.unwrap();
        assert_eq!(scopes, tokens.map(|(_, _, want)| want), "{upgrade}");
        for s in &scopes {
            let held: Vec<String> = s.split_whitespace().map(str::to_string).collect();
            let canonical = crate::auth::api_tokens::parse_scopes(&held).unwrap();
            assert!(canonical.iter().filter(|c| held.contains(c)).eq(held.iter()), "stored in the canonical order: {s}");
        }
        sqlx::query("UPDATE telepy_api_token SET scope = 'tunnels:read tunnels:manage' WHERE id = 1").execute(&db.write).await.unwrap();
        ensure_schema(&db.write).await.unwrap();
        let first: String = sqlx::query_scalar("SELECT scope FROM telepy_api_token WHERE id = 1").fetch_one(&db.read).await.unwrap();
        assert_eq!(first, "tunnels:read tunnels:manage", "{upgrade} runs once");
    }
}

#[tokio::test]
async fn clients_posing_as_the_cli_are_renamed_and_revoked_once() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(FAKE_CLI_CLIENTS).execute(&db.write).await.unwrap();
    let now = crate::util::now_db();
    for (id, name, uris) in [
        ("real", "telepy CLI (mac)", r#"["http://127.0.0.1/callback"]"#),
        ("fake", "telepy CLI (mac)", r#"["https://127.0.0.1.attacker.example/cb"]"#),
        ("mixed", "Telepy  cli", r#"["http://localhost/cb","https://evil.example/cb"]"#),
        ("app", "Claude Code", r#"["https://claude.ai/api/mcp/auth_callback"]"#),
    ] {
        sqlx::query("INSERT INTO telepy_oauth_client (client_id, client_name, redirect_uris, token_endpoint_auth_method, created_at) VALUES (?, ?, ?, 'none', ?)")
            .bind(id).bind(name).bind(uris).bind(&now).execute(&db.write).await.unwrap();
        sqlx::query("INSERT INTO telepy_oauth_grant (user_id, client_id, scope, resource, refresh_expires_at, created_at) VALUES (1, ?, 'tunnels:read', 'r', '2099-01-01 00:00:00.000000', ?)")
            .bind(id).bind(&now).execute(&db.write).await.unwrap();
    }
    ensure_schema(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    let rows: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT c.client_id, c.client_name, g.revoked_at FROM telepy_oauth_client c JOIN telepy_oauth_grant g ON g.client_id = c.client_id ORDER BY c.client_id").fetch_all(&db.read).await.unwrap();
    let get = |id: &str| rows.iter().find(|r| r.0 == id).unwrap().clone();
    assert_eq!((get("real").1.as_str(), get("real").2.is_none()), ("telepy CLI (mac)", true), "the real CLI is untouched");
    assert_eq!((get("app").1.as_str(), get("app").2.is_none()), ("Claude Code", true));
    for id in ["fake", "mixed"] {
        let (_, name, revoked) = get(id);
        assert!(name.starts_with("Unverified app (") && !crate::oauth::reserved_cli_name(&name) && crate::oauth::cli_host(&name).is_none(), "{name}");
        assert!(revoked.is_some(), "{id}: its grant is revoked");
    }
}

#[tokio::test]
async fn proxy_connections_at_the_old_default_become_128_once() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    let fresh: i64 = sqlx::query_scalar("SELECT proxy_max_connections FROM site_settings_sitesettings WHERE id = 1").fetch_one(&db.read).await.unwrap();
    assert_eq!(fresh, 128, "a new install starts at 128");
    let read = || async { sqlx::query_scalar::<_, i64>("SELECT proxy_max_connections FROM site_settings_sitesettings WHERE id = 1").fetch_one(&db.read).await.unwrap() };
    // 舊預設 64 → 128，只跑一次。/ The old default 64 becomes 128, once.
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(PROXY_CONNECTIONS_128).execute(&db.write).await.unwrap();
    sqlx::query("UPDATE site_settings_sitesettings SET proxy_max_connections = 64 WHERE id = 1").execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    assert_eq!(read().await, 128);
    sqlx::query("UPDATE site_settings_sitesettings SET proxy_max_connections = 64 WHERE id = 1").execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    assert_eq!(read().await, 64, "an admin setting 64 afterwards keeps it");
    // 管理員選的其他值不動。/ Any other value an admin chose is kept.
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(PROXY_CONNECTIONS_128).execute(&db.write).await.unwrap();
    sqlx::query("UPDATE site_settings_sitesettings SET proxy_max_connections = 32 WHERE id = 1").execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    assert_eq!(read().await, 32);
}

#[tokio::test]
async fn the_old_alert_url_becomes_a_site_webhook_once() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(SITE_WEBHOOK_FROM_SETTINGS).execute(&db.write).await.unwrap();
    sqlx::query("UPDATE site_settings_sitesettings SET notify_webhook_url = ' https://hooks.slack.com/services/x ', notify_down_delay = 90 WHERE id = 1").execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    let rows: Vec<(String, String, i64, String)> = sqlx::query_as("SELECT scope, url, delay, events FROM telepy_webhook").fetch_all(&db.read).await.unwrap();
    assert_eq!(rows.len(), 1, "migrated once");
    assert_eq!((rows[0].0.as_str(), rows[0].1.as_str(), rows[0].2), ("site", "https://hooks.slack.com/services/x", 90));
    assert!(rows[0].3.contains("tunnel.ip_changed"));
    let url: String = sqlx::query_scalar("SELECT notify_webhook_url FROM site_settings_sitesettings WHERE id = 1").fetch_one(&db.read).await.unwrap();
    assert_eq!(url, "");
}

#[tokio::test]
async fn rustdesk_server_leftovers_go_once() {
    let db = Db::open_memory().await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    // 一個跑過那個功能的 DB：兩張表、一筆綁裝置的密碼（tunnel_id 0）、一筆一般的。/ A DB that ran the removed feature.
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(DROP_RUSTDESK_SERVER).execute(&db.write).await.unwrap();
    sqlx::query(r#"CREATE TABLE "telepy_rustdesk_device" ("id" integer NOT NULL PRIMARY KEY AUTOINCREMENT, "rustdesk_id" varchar(32) NOT NULL)"#).execute(&db.write).await.unwrap();
    sqlx::query(r#"CREATE TABLE "telepy_rustdesk_session" ("id" integer NOT NULL PRIMARY KEY AUTOINCREMENT, "ip" varchar(64) NULL)"#).execute(&db.write).await.unwrap();
    for tunnel in [0, 5] {
        sqlx::query("INSERT INTO telepy_credential (user_id, label, protocol, tunnel_id, login, domain, secret, created_at, updated_at) VALUES (1, 'x', 'rustdesk', ?, '', '', 's', '2026-10-26 00:00:00', '2026-10-26 00:00:00')")
            .bind(tunnel)
            .execute(&db.write)
            .await
            .unwrap();
    }
    ensure_schema(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    let left: Vec<i64> = sqlx::query_scalar("SELECT tunnel_id FROM telepy_credential").fetch_all(&db.read).await.unwrap();
    assert_eq!(left, vec![5], "only the device-bound login goes");
    let tables: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name LIKE 'telepy_rustdesk_%'").fetch_one(&db.read).await.unwrap();
    assert_eq!(tables, 0);
}

#[tokio::test]
async fn stale_db_gets_missing_columns() {
    let db = Db::open_memory().await.unwrap();
    // 模擬 2025 年的舊 DB：settings 表只有兩欄。/ An old DB whose settings table has two columns.
    sqlx::query(r#"CREATE TABLE "site_settings_sitesettings" ("id" integer NOT NULL PRIMARY KEY AUTOINCREMENT, "allow_registration" bool NOT NULL, "remote_browser_session_idle_timeout" integer NOT NULL)"#)
        .execute(&db.write).await.unwrap();
    ensure_schema(&db.write).await.unwrap();
    assert!(column_exists(&db.write, "site_settings_sitesettings", "remote_browser_homepage").await.unwrap());
    let hp: String = sqlx::query_scalar("SELECT remote_browser_homepage FROM site_settings_sitesettings WHERE id = 1")
        .fetch_one(&db.read).await.unwrap();
    assert_eq!(hp, "https://www.google.com");
}
