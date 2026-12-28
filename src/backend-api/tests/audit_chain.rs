//! `/api/log/audit/verify`：管理員才能驗；完整的鏈 ok，改過一列就指出哪一列；外部錨點檔一起檢查。
//! 旁邊執行的指令寫的也接在同一條鏈上。
//! The audit verify endpoint: superusers only; an intact chain is ok, an edited row is reported, and the
//! anchors file outside the database is checked too. What a command run beside the server writes is on the same chain.
use crate::common;

use axum::http::StatusCode;

use telepy_server::db::audit_chain;

#[tokio::test]
async fn verify_endpoint_reports_tampering_to_admins_only() {
    let app = common::spawn().await;
    let (admin, bob) = app.admin_and_user("admin", "bob").await;
    let gw = app.state.gateway.clone();
    for i in 0..5 {
        gw.event("accepted", None, None, None, format!("Accepted publickey #{i}")).await;
    }
    audit_chain::checkpoint_all(&app.state.db).await;
    let anchors = std::fs::read_to_string(app.audit_anchors_file()).unwrap();
    assert!(anchors.contains("\"table\":\"telepy_gateway_event\"") && anchors.contains("\"table\":\"telepy_sign_in_event\""), "{anchors}");

    let r = app.get("/api/log/audit/verify", Some(&bob)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    assert!(r.json["error"].is_string());
    assert_eq!(app.get("/api/log/audit/verify", None).await.status, StatusCode::UNAUTHORIZED);

    let r = app.get("/api/log/audit/verify", Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["ok"], true, "{}", r.text);
    let tables = r.json["tables"].as_array().unwrap();
    assert_eq!(tables.len(), 3);
    let gw_report = &tables[0];
    assert_eq!(gw_report["table"], "telepy_gateway_event");
    // 上面的 5 筆，加上 `admin_and_user` 改的那個網站設定。/ The 5 above, and the site setting `admin_and_user` changed.
    assert_eq!(gw_report["checked"], 6);
    assert_eq!(gw_report["checkpoints_checked"], 1);
    // admin + bob 的登入各一筆（或更多）。/ Sign-ins of admin and bob.
    assert!(tables[1]["checked"].as_u64().unwrap() >= 2, "{}", r.text);

    sqlx::query("UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 3").execute(&app.state.db.write).await.unwrap();
    let r = app.get("/api/log/audit/verify", Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json["ok"], false);
    assert_eq!(r.json["tables"][0]["ok"], false);
    assert_eq!(r.json["tables"][0]["broken_at"], 3);
    assert_eq!(r.json["tables"][0]["reason"], "hash_mismatch");
    assert_eq!(r.json["tables"][1]["ok"], true);
}

/// 伺服器開著的時候執行 `telepy-server reset-password`（`docker compose exec backend …`）：指令寫了一列，伺服器接著寫的接在它後面。
/// `telepy-server reset-password` run while the server is up (`docker compose exec backend …`): the command writes a row, and what the
/// server writes next follows it.
#[tokio::test]
async fn a_command_run_beside_the_server_leaves_the_chain_intact() {
    let app = common::spawn().await;
    app.login("root", "pw").await;
    let event = |said: &str| {
        let (gateway, said) = (app.state.gateway.clone(), said.to_string());
        async move { gateway.event("accepted", None, None, None, said).await }
    };
    event("before the command").await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy-server"));
    command.args(["reset-password", "root"]).env("DATA_DIR", &app.state.config.data_dir).env("LOG_ROOT", &app.state.config.log_root).env_remove("DB_PATH");
    let out = command.output().await.unwrap();
    assert!(out.status.success(), "{} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    event("after the command").await;

    let rows: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert!(rows.len() == 3 && rows[1].starts_with("telepy-server (command line) made a password reset link for root"), "{rows:?}");
    let report = audit_chain::verify(&app.state.db).await.unwrap();
    assert!(report.ok, "{report:?}");
}
