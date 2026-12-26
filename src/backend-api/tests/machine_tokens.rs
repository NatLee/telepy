//! 通道 token 端到端（真的 gateway 與裝置）：只有隧道的 owner / ADMIN 能發；它只到自己那條隧道、只能用釘住的帳號、
//! 拿不到 `tunnels:manage`；擁有者建的跟人脫鉤，ADMIN 分享對象建的在他失去 ADMIN 或被停用時結束；撤銷與刪隧道立即生效；它的身分不是「人」（清單、分享、群組、
//! 管理使用者都碰不到它，硬塞的分享也不給它任何東西）；站台開關與功能權限；稽核落在隧道的日誌與呼叫紀錄。
//! Tunnel tokens end to end (the real gateway and a device): only the tunnel's owner / ADMIN mint them; one reaches
//! its own tunnel only, as its pinned account only, never with `tunnels:manage`; the owner's are decoupled from a
//! person, an ADMIN sharee's end when they lose ADMIN or are disabled; revoking and deleting the tunnel bite at once; its identity is not a person (no list, share, group or
//! user-management route reaches it, and a share forced into the table grants nothing); the site switches and the
//! feature permission; the audit trail on the tunnel's log and in the call log.
use crate::common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};

use common::lab::{Lab, MachineOpts};

fn in_days(n: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(n)).to_rfc3339()
}

fn url(tunnel: i64) -> String {
    format!("/api/reverse/server/{tunnel}/machine-tokens")
}

#[tokio::test]
async fn a_machine_token_works_on_its_own_tunnel_as_its_own_account_and_nothing_else() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service]), ("root", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    let pi = lab.username(&alice, &dev, "pi").await;
    lab.username(&alice, &dev, "root").await;
    let m2 = lab.machine_with("other", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let other = lab.device(&alice, "other", &m2).await;
    lab.username(&alice, &other, "pi").await;

    // 誰能發：owner / ADMIN；VIEW 的 sharee 403，看不到隧道的人 404。/ Who may mint.
    lab.share(&alice, &dev, &bob, "view", &[pi]).await;
    let body = json!({"name": "ci deploy", "scopes": ["tunnels:read", "ssh:exec", "ssh:files"], "account": "pi", "expires_at": in_days(30)});
    assert_eq!(app.post(&url(dev.tunnel_id), Some(&bob.token), body.clone()).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(&url(dev.tunnel_id), Some(&bob.token)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(&url(other.tunnel_id), Some(&bob.token)).await.status, StatusCode::NOT_FOUND);

    // 欄位檢查。/ Field checks.
    let rules = app.get(&url(dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(rules.status, StatusCode::OK, "{}", rules.text);
    assert_eq!(rules.json["accounts"], json!(["pi", "root"]));
    assert!(!rules.json["scopes"].as_array().unwrap().contains(&json!("tunnels:manage")), "{}", rules.text);
    // 掃描要 owner / ADMIN，通道 token 只有 VIEW：不給選。/ Scans need owner or ADMIN; a tunnel token only has VIEW.
    assert!(!rules.json["scopes"].as_array().unwrap().contains(&json!("network:scan")), "{}", rules.text);
    assert_eq!((rules.json["can_create"].as_bool(), rules.json["limits"]["allow_never"].as_bool()), (Some(true), Some(true)));
    for (patch, field) in [
        (json!({"scopes": ["tunnels:read", "tunnels:manage"]}), "scopes"),
        (json!({"scopes": ["tunnels:read", "network:scan"]}), "scopes"),
        (json!({"account": "nobody"}), "account"),
        (json!({"account": ""}), "account"),
        (json!({"expires_at": null}), "expires_at"),
        (json!({"name": ""}), "name"),
    ] {
        let mut b = body.clone();
        b.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
        let r = app.post(&url(dev.tunnel_id), Some(&alice.token), b).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}: {}", r.text);
        assert!(r.json[field].is_array(), "{field}: {}", r.text);
    }

    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), body.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let tok = r.json["secret"].as_str().unwrap().to_string();
    let tid = r.json["token"]["id"].as_i64().unwrap();
    assert_eq!((r.json["token"]["account"].as_str(), r.json["token"]["created_by"]["username"].as_str(), r.json["token"]["machine"].as_bool()), (Some("pi"), Some("alice"), Some(true)), "{}", r.text);

    // 它是誰：通道的機器，不是 alice。/ Who it is: the tunnel's machine, not alice.
    let me = app.get("/api/auth/user/profile", Some(&tok)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text);
    assert_eq!((me.json["credential"]["kind"].as_str(), me.json["credential"]["machine"]["tunnel_name"].as_str(), me.json["credential"]["machine"]["account"].as_str()), (Some("machine_token"), Some("box"), Some("pi")), "{}", me.text);
    assert_ne!(me.json["id"].as_i64(), Some(alice.id));
    assert_eq!(me.json["is_superuser"], false);
    let machine_user = me.json["id"].as_i64().unwrap();
    // 帳號名稱看得懂：通道/token 名稱（日誌、即時連線、AI 活動都顯示它）。/ A readable name: tunnel/token name.
    assert_eq!(me.json["username"], "box/ci deploy", "{}", me.text);

    // MCP 不收通道 token：MCP app 要一個人登入網站用 OAuth 同意。401 + resource_metadata，說明改用 OAuth。
    // No MCP for a tunnel token: an MCP app is approved by a signed-in person through OAuth.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "telepy.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header(header::AUTHORIZATION, format!("Bearer {tok}"))
        .body(Body::from(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string()))
        .unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);
    assert!(r.json["error_description"].as_str().unwrap_or_default().contains("Tunnel tokens can't be used for MCP"), "{}", r.text);

    // 只看得到自己那條；另一條（同一個 owner 的）404。/ It sees its own tunnel only.
    let list = app.get("/api/reverse/server/keys", Some(&tok)).await;
    let names: Vec<&str> = list.json.as_array().unwrap().iter().map(|t| t["host_friendly_name"].as_str().unwrap()).collect();
    assert_eq!(names, ["box"], "{}", list.text);
    assert!(list.json[0]["key"].is_null(), "the device key stays with owner / ADMIN: {}", list.text);
    assert_eq!(app.get(&format!("/api/reverse/server/keys/{}", other.tunnel_id), Some(&tok)).await.status, StatusCode::NOT_FOUND);

    // 在裝置上跑指令：以釘住的帳號；別的帳號不行；另一條隧道不行。/ Commands run as the pinned account only.
    let r = app.post("/api/ai/sessions", Some(&tok), json!({"tunnel_id": dev.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let sid = r.json["id"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/ai/sessions/{sid}/exec"), Some(&tok), json!({"command": "echo hi-from-$USER"})).await;
    assert_eq!((r.status, r.json["stdout"].as_str().map(str::trim)), (StatusCode::OK, Some("hi-from-pi")), "{}", r.text);
    let r = app.post("/api/ai/sessions", Some(&tok), json!({"tunnel_id": dev.tunnel_id, "username": "root"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "root is not its account: {}", r.text);
    let r = app.post("/api/ai/sessions", Some(&tok), json!({"tunnel_id": other.tunnel_id, "username": "pi"})).await;
    assert!(r.status == StatusCode::NOT_FOUND || r.status == StatusCode::FORBIDDEN || r.status == StatusCode::BAD_REQUEST, "{}", r.text);
    assert_ne!(r.status, StatusCode::CREATED);
    // 檔案：自己的帳號可以，別的帳號不行。/ Files: its account only.
    assert_eq!(app.get(&format!("/api/sftp/list/{}/pi", dev.tunnel_id), Some(&tok)).await.status, StatusCode::OK);
    assert_ne!(app.get(&format!("/api/sftp/list/{}/root", dev.tunnel_id), Some(&tok)).await.status, StatusCode::OK);

    // 管理隧道、帳號、token 的路由一律不行。/ Nothing that manages the tunnel, an account or tokens.
    for (m, p, b) in [
        (Method::DELETE, format!("/api/reverse/server/keys/{}", dev.tunnel_id), None),
        (Method::POST, format!("/tunnels/share/{}", dev.tunnel_id), Some(json!({"shared_with_user_id": bob.id, "permission_type": "admin"}))),
        (Method::POST, url(dev.tunnel_id), Some(body.clone())),
        (Method::GET, url(dev.tunnel_id), None),
        (Method::POST, "/api/auth/tokens".to_string(), Some(json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": in_days(1)}))),
        (Method::GET, "/api/user/users".to_string(), None),
    ] {
        let r = app.request(m.clone(), &p, Some(&tok), b).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{m} {p}: {}", r.text);
    }

    // 稽核：建立事件在這條隧道的日誌；指令在 agent 稽核，行為者寫的是通道 token；owner 看得到它的呼叫紀錄。
    // Audit: creation on the tunnel's log, the command in the agent audit under the tunnel token's name, its calls for the owner.
    let ev = app.get(&format!("/api/log/ssh/events?tunnel_id={}", dev.tunnel_id), Some(&alice.token)).await;
    assert!(ev.json.as_array().unwrap().iter().any(|e| e["event"] == "machine_token" && e["message"].as_str().is_some_and(|m| m.contains("alice created the tunnel token \"ci deploy\"") && m.contains("account pi"))), "{}", ev.text);
    let (client, user_id): (String, i64) = sqlx::query_as("SELECT client_name, user_id FROM telepy_ai_audit_event WHERE tool = 'ssh_exec' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!((client.as_str(), user_id), ("Tunnel token \"ci deploy\"", machine_user));
    app.state.api_calls.flush().await;
    let calls = app.get(&format!("{}/{tid}/calls", url(dev.tunnel_id)), Some(&alice.token)).await;
    assert_eq!(calls.status, StatusCode::OK, "{}", calls.text);
    assert!(calls.json["calls"].as_array().unwrap().iter().any(|c| c["route"] == "/api/auth/user/profile"), "{}", calls.text);
    assert_eq!(app.get(&format!("{}/{tid}/calls", url(dev.tunnel_id)), Some(&bob.token)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(&format!("{}/{tid}/calls", url(other.tunnel_id)), Some(&alice.token)).await.status, StatusCode::NOT_FOUND, "a token of another tunnel");
    // 整合的地方：管理者在「所有我管理的隧道的通道 token」清單與自己的呼叫紀錄裡都看得到它；VIEW 的分享對象與 token 自己看不到別人的。
    // The one place: a manager finds it in the list across the tunnels they manage and in their own call log; a VIEW sharee does not, and a token reads only its own.
    let hub = app.get("/api/reverse/machine-tokens", Some(&alice.token)).await;
    assert_eq!(hub.status, StatusCode::OK, "{}", hub.text);
    let row = hub.json["tokens"].as_array().unwrap().iter().find(|k| k["id"] == tid).unwrap_or_else(|| panic!("{}", hub.text));
    assert_eq!((row["tunnel"]["name"].as_str(), row["tunnel"]["id"].as_i64(), row["account"].as_str()), (Some("box"), Some(dev.tunnel_id), Some("pi")), "{}", hub.text);
    let hub = app.get("/api/reverse/machine-tokens", Some(&bob.token)).await;
    assert_eq!((hub.status, hub.json["tokens"].as_array().map(Vec::len)), (StatusCode::OK, Some(0)), "{}", hub.text);
    assert_eq!(app.get("/api/reverse/machine-tokens", Some(&tok)).await.status, StatusCode::FORBIDDEN, "web sign-ins only");
    let of = |v: &Value| -> Vec<Value> { v["calls"].as_array().unwrap().iter().filter(|c| c["token"]["id"] == tid).cloned().collect() };
    let mine = app.get("/api/auth/tokens/calls", Some(&alice.token)).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text);
    assert!(of(&mine.json).iter().any(|c| c["route"] == "/api/auth/user/profile" && c["token"]["machine"] == true), "{}", mine.text);
    let one = app.get(&format!("/api/auth/tokens/calls?token_id={tid}"), Some(&alice.token)).await;
    let rows = one.json["calls"].as_array().unwrap();
    assert!(!rows.is_empty() && rows.len() == of(&one.json).len(), "{}", one.text);
    let theirs = app.get("/api/auth/tokens/calls", Some(&bob.token)).await;
    assert!(of(&theirs.json).is_empty(), "a VIEW sharee does not read the tunnel token's calls: {}", theirs.text);
    let theirs = app.get(&format!("/api/auth/tokens/calls?token_id={tid}"), Some(&bob.token)).await;
    assert_eq!(theirs.json["calls"].as_array().map(Vec::len), Some(0), "{}", theirs.text);

    // ADMIN 分享對象建的通道 token 跟著他：他被停用就結束（擁有者建的才跟人脫鉤）。
    // One an ADMIN sharee made follows them: disabling them ends it (only the owner's are decoupled from a person).
    let r = app.patch(&format!("/tunnels/update-permission/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token), json!({"permission_type": "admin"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let r = app.post(&url(dev.tunnel_id), Some(&bob.token), json!({"name": "from bob", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "an ADMIN sharee may mint: {}", r.text);
    let bobs = r.json["secret"].as_str().unwrap().to_string();
    assert_eq!(r.json["token"]["never_expires"], true);
    let r = app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": false})).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob.token)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["disabled"]["machine_tokens"], 1, "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bobs)).await.status, StatusCode::UNAUTHORIZED, "a sharee's tunnel token ends with their account");
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::OK, "the owner's own token is untouched");

    // 撤銷：立即 401，它開的 session 一起關，事件記在隧道上。/ Revoking bites at once.
    assert_eq!(app.request(Method::DELETE, &format!("{}/{tid}", url(other.tunnel_id)), Some(&alice.token), None).await.status, StatusCode::NOT_FOUND, "not through another tunnel");
    assert_eq!(app.request(Method::DELETE, &format!("{}/{tid}", url(dev.tunnel_id)), Some(&alice.token), None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::UNAUTHORIZED);
    assert!(app.state.ai.get(&sid).is_none(), "its session closed with it");

    // 刪隧道：剩下的通道 token 一起撤銷。/ Deleting the tunnel revokes the rest.
    let r = app.request(Method::DELETE, &format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token), None).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bobs)).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_machine_identity_is_not_a_person() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let m2 = lab.machine_with("vault", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let vault = lab.device(&alice, "vault", &m2).await;
    let vault_pi = lab.username(&alice, &vault, "pi").await;
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), json!({"name": "ci", "scopes": ["tunnels:read", "ssh:exec"], "account": "pi", "expires_at": in_days(5)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let tok = r.json["secret"].as_str().unwrap().to_string();
    let machine = app.get("/api/auth/user/profile", Some(&tok)).await.json["id"].as_i64().unwrap();
    let name: String = sqlx::query_scalar("SELECT username FROM auth_user WHERE id = ?").bind(machine).fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(name, "box/ci");
    // 同名的第二把：加編號；舊版的 `machine:…` 名稱在例行清理時改成看得懂的。/ A second with the same name gets a number; old names are tidied.
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), json!({"name": "ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": in_days(5)})).await;
    let second = app.get("/api/auth/user/profile", Some(r.json["secret"].as_str().unwrap())).await;
    assert_eq!(second.json["username"], "box/ci #2", "{}", second.text);
    sqlx::query("UPDATE auth_user SET username = 'machine:1:abcd1234' WHERE id = ?").bind(machine).execute(&app.state.db.write).await.unwrap();
    assert_eq!(telepy_server::db::machines::tidy_names(&app.state.db).await.unwrap(), 1);
    let tidied: String = sqlx::query_scalar("SELECT username FROM auth_user WHERE id = ?").bind(machine).fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(tidied, "box/ci");

    // 清單、選人、計數都沒有它。/ In no list, picker or count.
    let users = app.get("/api/user/users", Some(&lab.admin_token)).await;
    assert!(!users.text.contains(&name), "{}", users.text);
    let avail = app.get(&format!("/tunnels/available-users/{}", vault.tunnel_id), Some(&alice.token)).await;
    assert!(!avail.text.contains(&name), "{}", avail.text);
    let access = app.get("/api/access", Some(&lab.admin_token)).await;
    assert!(!access.text.contains(&name), "{}", access.text);
    let people: i64 = telepy_server::db::users::count(&app.state.db).await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM auth_user").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(rows, people + 2, "one row more than there are people for each tunnel token");

    // 不能登入、不能被管理、不能被分享、不能進群組或角色。/ No sign-in, no management, no share, no group or role.
    let r = app.post("/api/auth/token", None, json!({"username": name, "password": "!"})).await;
    assert_ne!(r.status, StatusCode::OK, "{}", r.text);
    for body in [json!({"is_superuser": true}), json!({"is_active": false})] {
        assert_eq!(app.post(&format!("/api/user/users/{machine}"), Some(&lab.admin_token), body).await.status, StatusCode::NOT_FOUND);
    }
    let r = app.post(&format!("/tunnels/share/{}", vault.tunnel_id), Some(&alice.token), json!({"shared_with_user_id": machine, "permission_type": "admin", "allowed_target_username_ids": [vault_pi]})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = app.post("/api/access/share-groups", Some(&lab.admin_token), json!({"name": "ops", "members": [machine]})).await;
    assert_ne!(r.status, StatusCode::CREATED, "{}", r.text);
    let r = app.post("/api/access/groups", Some(&lab.admin_token), json!({"name": "role", "members": [machine]})).await;
    assert_ne!(r.status, StatusCode::CREATED, "{}", r.text);

    // 就算有人把分享硬塞進資料表（ADMIN、允許帳號都給），它還是只有自己那條隧道。
    // Even with a share forced into the table (ADMIN, an allowed account), it still has its own tunnel only.
    let now = telepy_server::util::now_db();
    let sid = sqlx::query("INSERT INTO tunnels_tunnelsharing (tunnel_id, shared_by_id, shared_with_id, permission_type, shared_at, updated_at) VALUES (?, ?, ?, 'admin', ?, ?)")
        .bind(vault.tunnel_id)
        .bind(alice.id)
        .bind(machine)
        .bind(&now)
        .bind(&now)
        .execute(&app.state.db.write)
        .await
        .unwrap()
        .last_insert_rowid();
    sqlx::query("INSERT INTO tunnels_tunnelsharingallowedusername (tunnel_sharing_id, reverse_server_username_id) VALUES (?, ?)").bind(sid).bind(vault_pi).execute(&app.state.db.write).await.unwrap();
    let list = app.get("/api/reverse/server/keys", Some(&tok)).await;
    let names: Vec<&str> = list.json.as_array().unwrap().iter().map(|t| t["host_friendly_name"].as_str().unwrap()).collect();
    assert_eq!(names, ["box"], "{}", list.text);
    let r = app.post("/api/ai/sessions", Some(&tok), json!({"tunnel_id": vault.tunnel_id, "username": "pi"})).await;
    assert_ne!(r.status, StatusCode::CREATED, "{}", r.text);
    // 把它在自己那條隧道也「升」成 ADMIN：仍然拿不到裝置金鑰，也管不了隧道。/ "Promoted" on its own tunnel too: still no device key, no management.
    sqlx::query("UPDATE tunnels_tunnelsharing SET tunnel_id = ? WHERE id = ?").bind(dev.tunnel_id).bind(sid).execute(&app.state.db.write).await.unwrap();
    let list = app.get("/api/reverse/server/keys", Some(&tok)).await;
    assert!(list.json[0]["key"].is_null(), "{}", list.text);
    assert_eq!(list.json[0]["user_permission"], "view", "{}", list.text);
}

#[tokio::test]
async fn site_switches_the_feature_and_step_up() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let m = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    let body = |at: Value| json!({"name": "ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": at});
    let admin: &str = &lab.admin_token;
    let settings = |v: Value| async move {
        let r = app.post("/api/site/settings", Some(admin), v).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    };

    // 兩個開關各管各的：關掉機器的，個人的照樣能不到期；反過來也是。/ The two "never" switches are independent.
    assert_eq!(app.get("/api/site/settings", Some(&lab.admin_token)).await.json["values"]["machine_token_allow_never"], true, "allowed by default");
    settings(json!({"machine_token_allow_never": false})).await;
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), body(json!("never"))).await;
    assert_eq!((r.status, r.json["expires_at"][0].as_str()), (StatusCode::BAD_REQUEST, Some("Tokens on this server must have an expiry date.")), "{}", r.text);
    assert_eq!(app.get(&url(dev.tunnel_id), Some(&alice.token)).await.json["limits"]["allow_never"], false);
    let r = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "mine", "scopes": ["tunnels:read"], "expires_at": "never"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "personal tokens follow their own switch: {}", r.text);
    settings(json!({"machine_token_allow_never": true, "api_token_allow_never": false})).await;
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), body(json!("never"))).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let tok = r.json["secret"].as_str().unwrap().to_string();
    // 天數上限兩種都管。/ The lifetime in days binds both.
    settings(json!({"api_token_allow_never": true, "api_token_max_days": 30})).await;
    assert_eq!(app.post(&url(dev.tunnel_id), Some(&alice.token), body(json!("never"))).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::OK, "existing tokens keep working");
    settings(json!({"api_token_max_days": 0})).await;

    // 全站要求兩步驟：機器沒有第二因素可設，token 照樣能用。/ Required two-step sign-in doesn't stop a tunnel token.
    sqlx::query("UPDATE site_settings_sitesettings SET mfa_require_totp = 1").execute(&app.state.db.write).await.unwrap();
    app.state.mfa.requirement.invalidate_all();
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::OK, "a machine has no factor to enrol");
    sqlx::query("UPDATE site_settings_sitesettings SET mfa_require_totp = 0").execute(&app.state.db.write).await.unwrap();
    app.state.mfa.requirement.invalidate_all();

    // 功能權限：對 alice 關掉 = 她不能發（既有的照樣能用）；對所有人關掉 = 通道 token 全部停用。
    // The feature: off for alice = she can't mint (existing ones keep working); off for everyone = every tunnel token stops.
    let grant = |subject: &'static str, id: Value, value: &'static str| async move {
        let r = app.request(Method::PUT, "/api/access/grants", Some(admin), Some(json!({"subject": subject, "id": id, "feature": "tunnels.tokens", "value": value}))).await;
        assert!(r.status.is_success(), "{}", r.text);
    };
    grant("user", json!(alice.id), "deny").await;
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), body(json!(in_days(3)))).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("feature_disabled")), "{}", r.text);
    assert_eq!(app.get(&url(dev.tunnel_id), Some(&alice.token)).await.json["can_create"], false);
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::OK);
    grant("user", json!(alice.id), "inherit").await;
    grant("everyone", Value::Null, "deny").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::UNAUTHORIZED, "off for everyone = the site-wide switch");
    grant("everyone", Value::Null, "inherit").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.status, StatusCode::OK);

    // 要求確認身分的隧道：不能發，既有的也開不了 session。/ A step-up tunnel: no minting, and existing tokens open nothing.
    // 沒要「查看通道」也會有：看不到通道什麼都做不了。/ "See the tunnel" is granted even when not asked for.
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), json!({"name": "exec", "scopes": ["ssh:exec"], "account": "pi", "expires_at": in_days(3)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["token"]["scopes"], json!(["tunnels:read", "ssh:exec"]), "{}", r.text);
    assert_eq!(app.get(&url(dev.tunnel_id), Some(&alice.token)).await.json["required_scopes"], json!(["tunnels:read"]));
    let exec = r.json["secret"].as_str().unwrap().to_string();
    sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET require_step_up = 1 WHERE id = ?").bind(dev.tunnel_id).execute(&app.state.db.write).await.unwrap();
    let r = app.post(&url(dev.tunnel_id), Some(&alice.token), body(json!(in_days(3)))).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("step_up_refused")), "{}", r.text);
    let rules = app.get(&url(dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!((rules.json["step_up"].as_bool(), rules.json["can_create"].as_bool()), (Some(true), Some(false)), "{}", rules.text);
    // 已經發出去的那把還在清單上，而且每一把都標著「通道現在不收」。/ The token made before is still listed, and each one says the tunnel refuses it now.
    assert!(!rules.json["tokens"].as_array().unwrap().is_empty() && rules.json["tokens"].as_array().unwrap().iter().all(|t| t["step_up"] == true), "{}", rules.text);
    let hub = app.get("/api/reverse/machine-tokens", Some(&alice.token)).await;
    assert!(!hub.json["tokens"].as_array().unwrap().is_empty() && hub.json["tokens"].as_array().unwrap().iter().all(|t| t["step_up"] == true), "{}", hub.text);
    let r = app.post("/api/ai/sessions", Some(&exec), json!({"tunnel_id": dev.tunnel_id})).await;
    assert_ne!(r.status, StatusCode::CREATED, "{}", r.text);
}

/// ADMIN 分享對象建的通道 token 跟著他的 ADMIN：取消分享、降級都撤銷；取消分享時管理者可以勾「留著」，留下的交給
/// 擁有者（之後跟他無關）；擁有者自己建的不受影響；分享名單列出每個人建的。
/// An ADMIN sharee's tunnel tokens follow their ADMIN: unsharing or downgrading revokes them; a manager may tick
/// "keep" when unsharing and the kept ones go to the owner (no tie to that person after); the owner's own are untouched;
/// the share list shows what each person made.
#[tokio::test]
async fn a_sharees_machine_tokens_end_when_they_stop_managing_the_tunnel_unless_kept() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let m = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    lab.share(&alice, &dev, &bob, "admin", &[]).await;
    lab.share(&alice, &dev, &carol, "admin", &[]).await;
    let mint = |token: String, name: &'static str| async move {
        let r = app.post(&url(dev.tunnel_id), Some(&token), json!({"name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": in_days(30)})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        (r.json["token"]["id"].as_i64().unwrap(), r.json["secret"].as_str().unwrap().to_string())
    };
    let works = |secret: String| async move { app.get("/api/auth/user/profile", Some(&secret)).await.status == StatusCode::OK };
    let (_, a1) = mint(alice.token.clone(), "alice ci").await;
    let (_b1, b1) = mint(bob.token.clone(), "bob ci").await;
    let (b2_id, b2) = mint(bob.token.clone(), "bob backup").await;
    let (_, c1) = mint(carol.token.clone(), "carol ci").await;

    // 分享名單：管理者看得到每個人建的。/ The share list shows each person's tokens to managers.
    let users = app.get(&format!("/tunnels/shared-users/{}", dev.tunnel_id), Some(&alice.token)).await;
    let bob_row = users.json["users"].as_array().unwrap().iter().find(|u| u["id"] == bob.id).unwrap().clone();
    let names: Vec<&str> = bob_row["machine_tokens"].as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["bob ci", "bob backup"], "{}", users.text);

    // 取消分享 bob、留下 b2：b1 撤銷，b2 照用且歸擁有者。/ Unshare bob keeping b2.
    let r = app.request(Method::DELETE, &format!("/tunnels/unshare/{}/{}?keep_machine_tokens={b2_id}", dev.tunnel_id, bob.id), Some(&alice.token), None).await;
    assert_eq!((r.status, r.json["machine_tokens_revoked"].as_i64()), (StatusCode::OK, Some(1)), "{}", r.text);
    assert!(!works(b1).await, "bob's other token ended with his share");
    assert!(works(b2.clone()).await, "the kept one still works");
    let list = app.get(&url(dev.tunnel_id), Some(&alice.token)).await;
    let kept = list.json["tokens"].as_array().unwrap().iter().find(|k| k["id"] == b2_id).unwrap().clone();
    assert_eq!(kept["created_by"]["username"], "alice", "the owner looks after it now: {kept}");

    // carol 降到 EDIT：她建的撤銷。/ carol down to EDIT: hers end.
    let r = app.patch(&format!("/tunnels/update-permission/{}/{}", dev.tunnel_id, carol.id), Some(&alice.token), json!({"permission_type": "edit"})).await;
    assert_eq!(r.json["machine_tokens_revoked"].as_i64(), Some(1), "{}", r.text);
    assert!(!works(c1).await);

    // 擁有者自己的、被留下的都還在。/ The owner's own and the kept one stay.
    assert!(works(a1).await && works(b2).await);
}

/// 「留下」不能被拿來讓 token 活得比建立者的 ADMIN 久：自己降級時留不了自己的；另一位 ADMIN 留下的歸那位 ADMIN，
/// 他不再管這條通道時一樣結束（只有擁有者留下的才跟人脫鉤）。
/// "Keep" cannot make a token outlive its maker's ADMIN: lowering yourself cannot keep your own, and what another
/// ADMIN keeps becomes that ADMIN's and ends with their ADMIN (only what the owner keeps is decoupled from people).
#[tokio::test]
async fn keeping_a_token_never_parks_it_under_the_owners_name() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let m = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &m).await;
    lab.username(&alice, &dev, "pi").await;
    lab.share(&alice, &dev, &bob, "admin", &[]).await;
    lab.share(&alice, &dev, &carol, "admin", &[]).await;
    let mint = |token: String, name: &'static str| async move {
        let r = app.post(&url(dev.tunnel_id), Some(&token), json!({"name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": in_days(30)})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        (r.json["token"]["id"].as_i64().unwrap(), r.json["secret"].as_str().unwrap().to_string())
    };
    let works = |secret: String| async move { app.get("/api/auth/user/profile", Some(&secret)).await.status == StatusCode::OK };
    let owner_token = &alice.token;
    let creator = |id: i64| async move {
        let list = app.get(&url(dev.tunnel_id), Some(owner_token)).await;
        list.json["tokens"].as_array().unwrap().iter().find(|k| k["id"] == id).map(|k| k["created_by"]["username"].as_str().unwrap_or("").to_string())
    };
    let (b1_id, b1) = mint(bob.token.clone(), "bob ci").await;
    let (_, b2) = mint(bob.token.clone(), "bob backup").await;

    // bob 把自己降成 EDIT，又說要留下自己的 token：留不住，所以什麼都不做；不留就做，兩把都結束。
    // bob lowers themself and says to keep one of their own: it can't be, so nothing is done; without that it is done, and both end.
    let lower = |keep: &[i64]| json!({"permission_type": "edit", "keep_machine_tokens": keep});
    let own = format!("/tunnels/update-permission/{}/{}", dev.tunnel_id, bob.id);
    let r = app.patch(&own, Some(&bob.token), lower(&[b1_id])).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("cannot_keep")), "{}", r.text);
    assert!(works(b1.clone()).await, "nothing was done");
    let r = app.patch(&own, Some(&bob.token), lower(&[])).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!works(b1).await && !works(b2.clone()).await, "a token cannot be kept by the person who made it");

    // bob 再當 ADMIN、再建一把；carol（另一位 ADMIN）取消分享他並留下：歸 carol，不是擁有者。
    // bob is ADMIN again with a new token; carol (another ADMIN) unshares him keeping it: it is carol's, not the owner's.
    let r = app.patch(&format!("/tunnels/update-permission/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token), json!({"permission_type": "admin"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let (b3_id, b3) = mint(bob.token.clone(), "bob again").await;
    let r = app.request(Method::DELETE, &format!("/tunnels/unshare/{}/{}?keep_machine_tokens={b3_id}", dev.tunnel_id, bob.id), Some(&carol.token), None).await;
    assert_eq!((r.status, r.json["machine_tokens_revoked"].as_i64()), (StatusCode::OK, Some(0)), "{}", r.text);
    assert!(works(b3.clone()).await, "kept");
    assert_eq!(creator(b3_id).await.as_deref(), Some("carol"));
    // 別處的清理在 carol 留下它之前就讀到「是 bob 建的」：輪到它的時候，那把已經不算 bob 的了。
    // A clean-up elsewhere read that bob made it, before carol kept it: by the time it gets to that one, it is no longer bob's.
    let mut read = telepy_server::db::api_tokens::live_machine_with_creator(&app.state.db, Some(dev.tunnel_id)).await.unwrap();
    read.iter_mut().for_each(|k| k.created_by = Some(bob.id));
    assert_eq!(telepy_server::api::machine_tokens::end_those_over(&app.state, read).await.unwrap(), 0);
    assert!(works(b3.clone()).await, "still kept");
    // carol 不再管這條通道：她留下的那把跟著結束。/ carol stops managing the tunnel: what she kept ends with it.
    let r = app.request(Method::DELETE, &format!("/tunnels/unshare/{}/{}", dev.tunnel_id, carol.id), Some(&alice.token), None).await;
    assert_eq!((r.status, r.json["machine_tokens_revoked"].as_i64()), (StatusCode::OK, Some(1)), "{}", r.text);
    assert!(!works(b3).await, "bob still holds the secret, so it must not outlive both of them");
}

/// 直接的 ADMIN 分享被取消、但人還在一個分享這條通道的群組裡：看群組實際給的等級——只給 VIEW 的話 token 照樣結束，
/// 給 ADMIN 的話留著。/ The direct ADMIN share ends while the person is still in a group the tunnel is shared with: the
/// level the group gives decides. VIEW does not keep the token alive; ADMIN does.
#[tokio::test]
async fn a_group_that_gives_less_than_admin_does_not_keep_a_machine_token_alive() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let m = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &m).await;
    let pi = lab.username(&alice, &dev, "pi").await;
    let (site_admin, owner_token) = (&lab.admin_token, &alice.token);
    let group = |name: &'static str, member: i64, level: &'static str| async move {
        let r = app.post("/api/access/share-groups", Some(site_admin), json!({"name": name, "members": [member]})).await;
        assert!(r.status.is_success(), "{}", r.text);
        let id = r.json["created_id"].as_i64().unwrap();
        let r = app.post(&format!("/api/reverse/server/{}/group-shares", dev.tunnel_id), Some(owner_token), json!({"group_id": id, "permission_type": level, "allowed_target_username_ids": [pi]})).await;
        assert!(r.status.is_success(), "{}", r.text);
    };
    group("viewers", bob.id, "view").await;
    group("managers", carol.id, "admin").await;
    for who in [&bob, &carol] {
        let r = app.post(&format!("/tunnels/share/{}", dev.tunnel_id), Some(&alice.token), json!({"shared_with_user_id": who.id, "permission_type": "admin"})).await;
        assert!(r.status.is_success(), "{}", r.text);
    }
    let mint = |token: String, name: &'static str| async move {
        let r = app.post(&url(dev.tunnel_id), Some(&token), json!({"name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": in_days(30)})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["secret"].as_str().unwrap().to_string()
    };
    let works = |secret: String| async move { app.get("/api/auth/user/profile", Some(&secret)).await.status == StatusCode::OK };
    let b = mint(bob.token.clone(), "bob ci").await;
    let c = mint(carol.token.clone(), "carol ci").await;

    for who in [&bob, &carol] {
        let r = app.request(Method::DELETE, &format!("/tunnels/unshare/{}/{}", dev.tunnel_id, who.id), Some(&alice.token), None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }
    assert!(!works(b).await, "bob is left with VIEW through his group: his token ends");
    assert!(works(c).await, "carol is still ADMIN through hers: her token stays");
}
