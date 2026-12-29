//! 個人 API token 端到端：建立（有第二因素要 reauth）、祕密只給一次、REST 白名單 + scope + 隧道限制、到期、撤銷立即生效、
//! 管理員撤銷、「API token」功能關掉 = token 失效、`/mcp` 收 token（要「MCP app」功能）、REST 版 session 在真的裝置上跑指令
//! （同樣的稽核、指令規則路徑），敏感隧道（step-up）拒絕 token，撤銷時它開的 session 一起關。
//! Personal API tokens end to end: create (reauth with a factor), the secret shown once, the REST allow-list + scopes +
//! tunnel restriction, expiry, immediate revocation, admin revocation, the feature switch, `/mcp` accepting tokens, REST
//! exec sessions on a real device (audited), step-up tunnels refusing tokens, and revocation closing the sessions.
use crate::common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};

use common::lab::{Lab, MachineOpts};
use common::{wait, TestApp};
use telepy_server::mfa;

fn in_days(n: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(n)).to_rfc3339()
}

async fn create(app: &TestApp, web: &str, body: Value) -> (String, Value) {
    let r = app.post("/api/auth/tokens", Some(web), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    (r.json["secret"].as_str().unwrap().to_string(), r.json["token"].clone())
}

async fn mcp(app: &TestApp, token: &str, body: Value) -> common::Resp {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "telepy.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    app.send(req).await
}

fn code_at(secret_b32: &str, unix: i64) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    format!("{:06}", mfa::hotp(&secret, mfa::totp_step(unix as u64)))
}

#[tokio::test]
async fn tokens_scopes_restriction_expiry_and_revocation() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let r = app.post("/api/reverse/server/keys", Some(&web), json!({"host_friendly_name": "box-a", "key": common::device_key("box-a"), "reverse_port": 41001})).await;
    let a = r.json["id"].as_i64().unwrap();
    let r = app.post("/api/reverse/server/keys", Some(&web), json!({"host_friendly_name": "box-b", "key": common::device_key("box-b"), "reverse_port": 41002})).await;
    let b = r.json["id"].as_i64().unwrap();

    // 欄位檢查：名稱、scope、到期（一定要說）、看得到的隧道。/ Field checks.
    let bad = |body: Value, field: &'static str| {
        let app = &app;
        let web = web.clone();
        async move {
            let r = app.post("/api/auth/tokens", Some(&web), body).await;
            assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
            assert!(r.json[field].is_array(), "{field}: {}", r.text);
        }
    };
    bad(json!({"name": "", "scopes": ["tunnels:read"], "expires_at": in_days(30)}), "name").await;
    bad(json!({"name": "x", "scopes": [], "expires_at": in_days(30)}), "scopes").await;
    bad(json!({"name": "x", "scopes": ["root"], "expires_at": in_days(30)}), "scopes").await;
    bad(json!({"name": "x", "scopes": ["tunnels:read"]}), "expires_at").await;
    bad(json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": null}), "expires_at").await;
    bad(json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": in_days(-1)}), "expires_at").await;
    bad(json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": in_days(30), "tunnel_ids": [9999]}), "tunnel_ids").await;

    let (read, row) = create(&app, &web, json!({"name": "ci read", "scopes": ["tunnels:read"], "expires_at": in_days(30)})).await;
    assert!(read.starts_with("tpt_"));
    assert_eq!(row["prefix"], read[..10]);
    assert_eq!(row["scopes"], json!(["tunnels:read"]));
    assert!(row["tunnels"].is_null() && row["active"] == true);
    // 列表不會再給祕密。/ The list never shows the secret again.
    let list = app.get("/api/auth/tokens", Some(&web)).await;
    assert_eq!(list.json.as_array().unwrap().len(), 1);
    assert!(!list.text.contains(&read));

    // token 可以讀；白名單外（帳號設定、建 token）一律 403 token_route。/ Reads work; everything off the allow-list is refused.
    assert_eq!(app.get("/api/auth/user/profile", Some(&read)).await.json["username"], "admin");
    let dash = app.get("/api/reverse/server/dashboard", Some(&read)).await;
    assert_eq!(dash.status, StatusCode::OK, "{}", dash.text);
    assert_eq!(dash.json["tunnels"].as_array().unwrap().len(), 2);
    for (m, p) in [(Method::POST, "/api/auth/tokens"), (Method::GET, "/api/auth/tokens/routes"), (Method::GET, "/api/site/settings"), (Method::POST, "/api/user/settings")] {
        let r = app.request(m.clone(), p, Some(&read), Some(json!({}))).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{m} {p}: {}", r.text);
        assert_eq!(r.json["code"], "token_route", "{m} {p}");
    }
    // scope 不夠 → 403 token_scope（而且說缺哪個）。/ Missing scope → 403 token_scope naming it.
    let r = app.request(Method::DELETE, &format!("/api/reverse/server/keys/{a}"), Some(&read), None).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["scope"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope"), Some("tunnels:delete")), "{}", r.text);

    // 刪除通道是它自己的 scope：有「管理」也刪不了、連刪除前的檢查都看不到；要它的 token 建立時得再點名一次；有了才刪得掉，
    // 而且照樣受通道限制。/ Deleting a tunnel is a scope of its own: "manage" neither deletes nor sees the check before
    // a delete; a token that wants it names it once more when it is made; and with it the delete works, inside the
    // token's tunnel limit as ever.
    let (manage, row) = create(&app, &web, json!({"name": "manage", "scopes": ["tunnels:read", "tunnels:manage"], "expires_at": in_days(10)})).await;
    assert_eq!(row["scopes"], json!(["tunnels:read", "tunnels:join", "tunnels:manage"]), "manage brings join, never delete: {row}");
    for (m, p) in [(Method::DELETE, format!("/api/reverse/server/keys/{a}")), (Method::GET, format!("/api/reverse/server/{a}/delete-check")), (Method::POST, format!("/api/reverse/server/{a}/delete/skip-device"))] {
        let r = app.request(m.clone(), &p, Some(&manage), None).await;
        assert_eq!((r.status, r.json["code"].as_str(), r.json["scope"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope"), Some("tunnels:delete")), "{m} {p}: {}", r.text);
    }
    assert_eq!(app.request(Method::PATCH, &format!("/api/reverse/server/keys/{a}"), Some(&manage), Some(json!({"description": "still mine to change"}))).await.status, StatusCode::OK, "manage still changes a tunnel");
    let outlives = [("tunnels:delete", "delete tunnels for good"), ("tunnels:share", "give other people access to your tunnels, and they keep it when the token is revoked")];
    for ((scope, does), confirm) in outlives.iter().flat_map(|s| [json!(null), json!([]), json!(["tunnels:manage"])].map(|c| (s, c))) {
        let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "unsure", "scopes": ["tunnels:read", scope], "confirm": confirm, "expires_at": in_days(10)})).await;
        assert_eq!((r.status, &r.json["scopes"][0]), (StatusCode::BAD_REQUEST, &json!(format!("{scope} lets this token {does}. Name it in `confirm` as well to say you mean it."))), "{confirm}");
    }
    let r = app.post("/api/reverse/server/keys", Some(&web), json!({"host_friendly_name": "box-gone", "key": common::device_key("box-gone"), "reverse_port": 41009})).await;
    let gone = r.json["id"].as_i64().unwrap();
    let (elsewhere, _) = create(&app, &web, json!({"name": "deleter of a", "scopes": ["tunnels:read", "tunnels:delete"], "confirm": ["tunnels:delete"], "tunnel_ids": [a], "expires_at": in_days(10)})).await;
    assert_eq!(app.request(Method::DELETE, &format!("/api/reverse/server/keys/{gone}"), Some(&elsewhere), None).await.status, StatusCode::NOT_FOUND, "a token limited to another tunnel does not reach this one");
    let (deleter, row) = create(&app, &web, json!({"name": "deleter", "scopes": ["tunnels:read", "tunnels:delete"], "confirm": ["tunnels:delete"], "expires_at": in_days(10)})).await;
    assert_eq!(row["scopes"], json!(["tunnels:read", "tunnels:delete"]), "{row}");
    let check = app.get(&format!("/api/reverse/server/{gone}/delete-check"), Some(&deleter)).await;
    assert!(check.status == StatusCode::OK && check.json["tunnel"]["name"] == "box-gone", "{}", check.text);
    assert_eq!(app.request(Method::PATCH, &format!("/api/reverse/server/keys/{gone}"), Some(&deleter), Some(json!({"description": "x"}))).await.json["scope"], "tunnels:manage", "delete alone changes nothing else");
    // 要人確認身分的通道：有刪除權限的 token 也刪不了（只有人在網頁上能刪），關掉那個設定才行。
    // A tunnel that asks people to confirm it's them: a token with the delete scope still does not delete it (only a
    // person in the web app does), until that setting is off.
    sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET require_step_up = 1 WHERE id = ?").bind(gone).execute(&app.state.db.write).await.unwrap();
    let r = app.request(Method::DELETE, &format!("/api/reverse/server/keys/{gone}"), Some(&deleter), None).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{}", r.text);
    assert_eq!(app.get(&format!("/api/reverse/server/keys/{gone}"), Some(&web)).await.status, StatusCode::OK, "it is still there");
    sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET require_step_up = 0 WHERE id = ?").bind(gone).execute(&app.state.db.write).await.unwrap();
    let r = app.request(Method::DELETE, &format!("/api/reverse/server/keys/{gone}"), Some(&deleter), None).await;
    assert!(r.status == StatusCode::OK && r.json["deleted"] == true && r.json["steps"].is_array(), "{}", r.text);
    assert_eq!(app.get(&format!("/api/reverse/server/keys/{gone}"), Some(&web)).await.status, StatusCode::NOT_FOUND);

    // 隧道限制：清單只剩那條，別條 404，「不限隧道才能做」的寫入 403。/ Tunnel restriction.
    let (only_a, _) = create(&app, &web, json!({"name": "only a", "scopes": ["tunnels:read", "tunnels:manage"], "tunnel_ids": [a], "expires_at": in_days(10)})).await;
    let list = app.get("/api/reverse/server/keys", Some(&only_a)).await;
    let ids: Vec<i64> = list.json.as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![a]);
    assert_eq!(app.get(&format!("/api/reverse/server/keys/{b}"), Some(&only_a)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get(&format!("/tunnels/server/config/{a}"), Some(&only_a)).await.status, StatusCode::OK);
    let r = app.post("/api/reverse/server/keys", Some(&only_a), json!({"host_friendly_name": "box-c", "key": common::device_key("box-c"), "reverse_port": 41003})).await;
    assert_eq!(r.json["code"], "token_tunnels", "{}", r.text);
    // 指令片段也照隧道限制：限制外那條的片段讀不到（跟看不到的隧道一樣 404），限制內的照常，不指定隧道只有自己的與全站的。
    // Snippets follow the tunnel limit too: another tunnel's are not readable (404, like a tunnel you cannot see).
    for (tunnel, name) in [(a, "restart a"), (b, "restart b")] {
        let r = app.post("/api/snippets", Some(&web), json!({"scope": "tunnel", "tunnel_id": tunnel, "name": name, "command": "systemctl restart app"})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    }
    let (exec_a, _) = create(&app, &web, json!({"name": "exec a", "scopes": ["ssh:exec"], "tunnel_ids": [a], "expires_at": in_days(10)})).await;
    let names = |r: &common::Resp| r.json["snippets"].as_array().map(|l| l.iter().map(|s| s["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();
    let r = app.get(&format!("/api/snippets?tunnel_id={b}"), Some(&exec_a)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "another tunnel's snippets: {}", r.text);
    assert!(!r.text.contains("restart b"));
    let r = app.get(&format!("/api/snippets?tunnel_id={a}"), Some(&exec_a)).await;
    assert_eq!((r.status, names(&r)), (StatusCode::OK, vec!["restart a".to_string()]), "{}", r.text);
    let r = app.get("/api/snippets", Some(&exec_a)).await;
    assert_eq!((r.status, names(&r)), (StatusCode::OK, vec![]), "{}", r.text);
    // 網頁登入（沒有限制）照常讀 b 的。/ The web sign-in, with no limit, still reads b's.
    assert_eq!(names(&app.get(&format!("/api/snippets?tunnel_id={b}"), Some(&web)).await), vec!["restart b".to_string()]);
    // 寫入成功 + 記一筆 token_call 事件（誰透過哪把 token）。/ A write succeeds and leaves a token_call event.
    let r = app.put(&format!("/api/reverse/server/{a}/labels"), Some(&only_a), json!({"labels": ["env=prod"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM telepy_gateway_event WHERE event = 'token_call' AND tunnel_id = ? AND message LIKE '%via API token \"only a\"%'")
        .bind(a)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(n, 1);

    // 到期 → 401；撤銷 → 立刻 401（快取清掉）。/ Expired → 401; revoked → 401 at once.
    sqlx::query("UPDATE telepy_api_token SET expires_at = '2000-01-01 00:00:00.000000' WHERE name = 'ci read'").execute(&app.state.db.write).await.unwrap();
    app.state.api_tokens.invalidate();
    assert_eq!(app.get("/api/auth/user/profile", Some(&read)).await.status, StatusCode::UNAUTHORIZED);
    let id = app.get("/api/auth/tokens", Some(&web)).await.json.as_array().unwrap().iter().find(|t| t["name"] == "only a").unwrap()["id"].as_i64().unwrap();
    assert_eq!(app.get("/api/auth/user/profile", Some(&only_a)).await.status, StatusCode::OK);
    assert_eq!(app.request(Method::DELETE, &format!("/api/auth/tokens/{id}"), Some(&web), None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get("/api/auth/user/profile", Some(&only_a)).await.status, StatusCode::UNAUTHORIZED);
    let revoked = app.get("/api/auth/tokens", Some(&web)).await.json.as_array().unwrap().iter().find(|t| t["id"] == id).cloned().unwrap();
    assert_eq!(revoked["active"], false);
    assert!(revoked["revoked_at"].is_string());

    // 管理員看 / 撤銷別人的 token；一般人不行。/ Admins list and revoke anyone's tokens; others can't.
    app.post("/api/site/settings", Some(&web), json!({"allow_registration": true})).await;
    let bob_web = app.login("bob", "pw").await;
    let bob_id = app.get("/api/auth/user/profile", Some(&bob_web)).await.json["id"].as_i64().unwrap();
    let (bob_tok, bob_row) = create(&app, &bob_web, json!({"name": "bob laptop", "scopes": ["tunnels:read"], "expires_at": in_days(5)})).await;
    assert_eq!(app.get(&format!("/api/user/users/{bob_id}/tokens"), Some(&bob_web)).await.status, StatusCode::FORBIDDEN);
    let listed = app.get(&format!("/api/user/users/{bob_id}/tokens"), Some(&web)).await;
    assert_eq!(listed.json[0]["name"], "bob laptop");
    // 帳號停用：token 沒被撤銷，但清單標出它現在用不了；重新啟用就恢復。/ Disabled account: not revoked, but listed as refused; enabling brings it back.
    assert_eq!(listed.json[0]["owner_disabled"], false);
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE id = ?").bind(bob_id).execute(&app.state.db.write).await.unwrap();
    let off = app.get(&format!("/api/user/users/{bob_id}/tokens"), Some(&web)).await;
    assert_eq!((off.json[0]["owner_disabled"].as_bool(), off.json[0]["active"].as_bool()), (Some(true), Some(true)), "{}", off.text);
    sqlx::query("UPDATE auth_user SET is_active = 1 WHERE id = ?").bind(bob_id).execute(&app.state.db.write).await.unwrap();
    let tid = bob_row["id"].as_i64().unwrap();
    assert_eq!(app.request(Method::DELETE, &format!("/api/user/users/{bob_id}/tokens/{tid}"), Some(&web), None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_tok)).await.status, StatusCode::UNAUTHORIZED);

    // 「API token」功能關掉：建不了、既有的 token 失效。/ The feature off: no new tokens, existing ones refused.
    let (bob_tok2, _) = create(&app, &bob_web, json!({"name": "bob 2", "scopes": ["tunnels:read"], "expires_at": in_days(5)})).await;
    let r = app.put("/api/access/grants", Some(&web), json!({"subject": "user", "id": bob_id, "feature": "api.tokens", "value": "deny"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_tok2)).await.status, StatusCode::UNAUTHORIZED);
    let r = app.post("/api/auth/tokens", Some(&bob_web), json!({"name": "bob 3", "scopes": ["tunnels:read"], "expires_at": in_days(5)})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("feature_disabled")), "{}", r.text);
    // 列表與撤銷照常（收回權限永遠可以做）。/ Listing and revoking stay open.
    assert_eq!(app.get("/api/auth/tokens", Some(&bob_web)).await.status, StatusCode::OK);
}

/// 不會到期要明說（`"never"`）；站台設了最長效期之後不能不到期、也不能超過，但已經建立的照舊能用。
/// "Never" has to be said; once the site sets a lifetime, new tokens must expire within it, and existing ones keep working.
#[tokio::test]
async fn tokens_may_never_expire_unless_the_site_sets_a_lifetime() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    assert_eq!(app.get("/api/site/settings", Some(&web)).await.json["values"]["api_token_max_days"], 0, "no limit by default");

    let (forever, row) = create(&app, &web, json!({"name": "nightly", "scopes": ["tunnels:read"], "expires_at": "never"})).await;
    assert_eq!((row["expires_at"].clone(), row["never_expires"].as_bool(), row["expired"].as_bool(), row["active"].as_bool()), (Value::Null, Some(true), Some(false), Some(true)), "{row}");
    assert_eq!((row["idle_days"].as_i64(), row["unused_too_long"].as_bool()), (Some(0), Some(false)), "{row}");
    let (_, far) = create(&app, &web, json!({"name": "far", "scopes": ["tunnels:read"], "expires_at": in_days(2000)})).await;
    assert_eq!((far["never_expires"].as_bool(), far["expires_at"].is_string()), (Some(false), true), "{far}");
    // REST 回應帶到期時間給 CLI；不會到期就不帶。/ REST answers carry the expiry for the CLI; none for "never".
    assert!(app.get("/api/auth/user/profile", Some(&forever)).await.headers.get("telepy-token-expires").is_none());
    let (far_tok, _) = create(&app, &web, json!({"name": "far 0", "scopes": ["tunnels:read"], "expires_at": in_days(20)})).await;
    let got = app.get("/api/auth/user/profile", Some(&far_tok)).await.headers.get("telepy-token-expires").and_then(|v| v.to_str().ok()).map(str::to_string);
    assert!(got.as_deref().is_some_and(|v| v.ends_with('Z') && v.len() >= 20), "{got:?}");
    // token 自己看得到自己不會到期。/ The token sees that it never expires.
    let me = app.get("/api/auth/user/profile", Some(&forever)).await;
    assert_eq!((me.status, me.json["credential"]["expires_at"].clone(), me.json["credential"]["never_expires"].as_bool()), (StatusCode::OK, Value::Null, Some(true)), "{}", me.text);
    // 稽核事件說得出來。/ The audit event says so.
    let ev = app.get("/api/log/ssh/events?scope=all&tunnel_id=none", Some(&web)).await;
    assert!(ev.json.as_array().unwrap().iter().any(|e| e["message"].as_str().is_some_and(|m| m.contains("\"nightly\"") && m.contains("never expires"))), "{}", ev.text);

    // 90 天沒用：標出來（沒用過的從建立那天算）。/ Unused for 90 days: flagged (never used counts from creation).
    sqlx::query("UPDATE telepy_api_token SET created_at = ?, last_used_at = NULL WHERE name IN ('nightly', 'far')")
        .bind(telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::days(100)))
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let list = app.get("/api/auth/tokens", Some(&web)).await.json;
    let by = |name: &str| list.as_array().unwrap().iter().find(|t| t["name"] == name).cloned().unwrap();
    assert_eq!((by("nightly")["idle_days"].as_i64(), by("nightly")["unused_too_long"].as_bool()), (Some(100), Some(true)));
    assert_eq!(by("far")["unused_too_long"].as_bool(), Some(false), "a token with an expiry is not flagged");

    // 站台設了 30 天：不能不到期、不能超過；已經有的照舊。/ A 30-day site lifetime.
    let r = app.post("/api/site/settings", Some(&web), json!({"api_token_max_days": 4000})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = app.post("/api/site/settings", Some(&web), json!({"api_token_max_days": 30})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 上限有一天的寬限（網頁送的是「那天結束」）。/ The limit has a day of slack (the web sends the end of the day).
    for at in [json!("never"), json!(in_days(33)), Value::Null] {
        let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": at})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
        assert!(r.json["expires_at"][0].as_str().unwrap().contains("30 days"), "{}", r.text);
    }
    create(&app, &web, json!({"name": "short", "scopes": ["tunnels:read"], "expires_at": in_days(30)})).await;

    // 沒有天數上限，但站台關掉「個人 token 可以不到期」：never 被擋，再遠的日期都行。
    // No day limit, but the site turned "personal tokens may never expire" off: "never" is refused, any date is fine.
    let r = app.post("/api/site/settings", Some(&web), json!({"api_token_max_days": 0, "api_token_allow_never": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/auth/tokens/routes", Some(&web)).await.json["limits"]["allow_never"], false);
    let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": "never"})).await;
    assert_eq!((r.status, r.json["expires_at"][0].as_str()), (StatusCode::BAD_REQUEST, Some("Tokens on this server must have an expiry date.")), "{}", r.text);
    create(&app, &web, json!({"name": "far 2", "scopes": ["tunnels:read"], "expires_at": in_days(3000)})).await;
    let r = app.post("/api/site/settings", Some(&web), json!({"api_token_allow_never": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/auth/tokens/routes", Some(&web)).await.json["limits"]["allow_never"], true);
    create(&app, &web, json!({"name": "forever 2", "scopes": ["tunnels:read"], "expires_at": "never"})).await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&forever)).await.status, StatusCode::OK, "existing tokens keep working");
}

#[tokio::test]
async fn creating_a_token_needs_reauth_once_the_account_has_a_factor() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let r = app.post("/api/auth/mfa/totp/setup", Some(&web), json!({"password": "pw"})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let now = chrono::Utc::now().timestamp();
    let r = app.post("/api/auth/mfa/totp/enable", Some(&web), json!({"code": code_at(&secret, now)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let codes: Vec<String> = r.json["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    let body = json!({"name": "ci", "scopes": ["tunnels:read"], "expires_at": in_days(7)});
    let r = app.post("/api/auth/tokens", Some(&web), body.clone()).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("reauth_required")), "{}", r.text);
    let mut with = body;
    with["reauth"] = json!({"method": "recovery_code", "code": codes[0]});
    let (tok, _) = create(&app, &web, with).await;
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&tok)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn mcp_accepts_api_tokens_while_mcp_apps_are_allowed() {
    let app = common::spawn().await;
    let (web, carol) = app.admin_and_user("admin", "carol").await;
    let carol_id = app.get("/api/auth/user/profile", Some(&carol)).await.json["id"].as_i64().unwrap();
    let (tok, _) = create(&app, &carol, json!({"name": "agent", "scopes": ["tunnels:read"], "expires_at": in_days(7)})).await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "list_tunnels", "arguments": {}}});
    let r = mcp(&app, &tok, list.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["result"]["isError"], false, "{}", r.text);
    // audit 記成「API token "agent"」。/ Audited under the token's name.
    let (client,): (String,) = sqlx::query_as("SELECT client_name FROM telepy_ai_audit_event WHERE tool = 'list_tunnels' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(client, "API token \"agent\"");
    // 「MCP app」關掉：token 在 /mcp 失效，REST 照常。/ MCP apps off: refused on /mcp, REST still works.
    app.put("/api/access/grants", Some(&web), json!({"subject": "user", "id": carol_id, "feature": "mcp.connect", "value": "deny"})).await;
    assert_eq!(mcp(&app, &tok, list).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&tok)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn rest_exec_sessions_on_a_device_and_step_up_refusal() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let app = &lab.app;
    let (tok, row) = create(app, &alice.token, json!({"name": "deploy", "scopes": ["tunnels:read", "ssh:exec"], "tunnel_ids": [dev.tunnel_id], "expires_at": in_days(3)})).await;

    // 網頁登入不能開 REST session（那是 token 的）。/ A web sign-in can't open REST sessions.
    let r = app.post("/api/ai/sessions", Some(&alice.token), json!({"tunnel_id": dev.tunnel_id})).await;
    assert_eq!(r.json["code"], "token_required", "{}", r.text);

    let r = app.post("/api/ai/sessions", Some(&tok), json!({"tunnel_id": dev.tunnel_id, "username": "pi"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let sid = r.json["id"].as_str().unwrap().to_string();
    assert_eq!(r.json["token_id"], row["id"]);
    let r = app.post(&format!("/api/ai/sessions/{sid}/exec"), Some(&tok), json!({"command": "echo hi-from-$USER"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["exit_code"], 0);
    assert_eq!(r.json["stdout"].as_str().unwrap().trim(), "hi-from-pi");
    let (client, detail): (String, Option<String>) = sqlx::query_as("SELECT client_name, detail FROM telepy_ai_audit_event WHERE tool = 'ssh_exec' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!((client.as_str(), detail.as_deref()), ("API token \"deploy\"", Some("echo hi-from-$USER")));
    // 別把 token 的 session 不能用。/ Another token can't use this session.
    let (other, _) = create(app, &alice.token, json!({"name": "other", "scopes": ["ssh:exec"], "expires_at": in_days(3)})).await;
    assert_eq!(app.post(&format!("/api/ai/sessions/{sid}/exec"), Some(&other), json!({"command": "id"})).await.status, StatusCode::NOT_FOUND);
    let listed = app.get("/api/ai/sessions", Some(&tok)).await;
    assert_eq!(listed.json.as_array().unwrap().len(), 1);
    // 送出去的人走了：指令已經在裝置上跑，照樣記下來。/ Whoever sent it is gone: the command runs on the device already, and is written down all the same.
    let exec = format!("/api/ai/sessions/{sid}/exec");
    let slow = app.post(&exec, Some(&tok), json!({"command": "sleep 1; echo nobody waits"}));
    assert!(tokio::time::timeout(Duration::from_millis(300), slow).await.is_err());
    wait::until_async("the command to be in the list of what the token did", wait::LIMIT, async || {
        let ran: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_ai_audit_event WHERE tool = 'ssh_exec' AND detail LIKE '%nobody waits'").fetch_one(&app.state.db.read).await.unwrap();
        ran == 1
    })
    .await;

    // 撤銷 → 它開的 session 立刻關。/ Revoking closes its sessions.
    let tid = row["id"].as_i64().unwrap();
    assert_eq!(app.request(Method::DELETE, &format!("/api/auth/tokens/{tid}"), Some(&alice.token), None).await.status, StatusCode::NO_CONTENT);
    assert!(app.state.ai.get(&sid).is_none(), "the token's session closed with it");

    // 敏感隧道（step-up）：token 開不了 session，也不能拿瀏覽器的 step-up header 混過去。/ Step-up tunnels refuse tokens.
    sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET require_step_up = 1 WHERE id = ?").bind(dev.tunnel_id).execute(&app.state.db.write).await.unwrap();
    let (tok2, _) = create(app, &alice.token, json!({"name": "deploy 2", "scopes": ["ssh:exec", "ssh:files"], "expires_at": in_days(3)})).await;
    let r = app.post("/api/ai/sessions", Some(&tok2), json!({"tunnel_id": dev.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json["error"].as_str().unwrap().contains("step-up"), "{}", r.text);
    let (step, _) = app.state.step_up.grant(alice.id);
    let req = Request::get(format!("/api/sftp/list/{}/pi", dev.tunnel_id)).header(header::AUTHORIZATION, format!("Bearer {tok2}")).header("x-telepy-step-up", step).body(Body::empty()).unwrap();
    let r = app.send(req).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{}", r.text);
}
