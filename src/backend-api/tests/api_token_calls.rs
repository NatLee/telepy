//! API token 的呼叫紀錄、可呼叫端點目錄、用 token 管理區網主機。
//! - 每個 token 請求（讀取、寫入、被拒絕的）都進 `telepy_api_call`，存路由樣板；網頁登入的不記
//! - `GET /api/auth/tokens/calls`：預設只有自己的；`scope=all` 只給管理員（403 admin_only），`user_id` 要搭 `all`
//! - token 清單帶每把的呼叫摘要；`GET /api/auth/tokens/routes` 跟白名單一致
//! - 區網主機的新增 / 修改 / 刪除：`tunnels:manage`、隧道限制、EDIT 權限、「區網探索」功能
//!
//! The token call log, the endpoint catalogue and LAN host management with tokens.
use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};

use common::TestApp;

fn in_days(n: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(n)).to_rfc3339()
}

async fn token(app: &TestApp, web: &str, body: Value) -> (String, i64) {
    let r = app.post("/api/auth/tokens", Some(web), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    (r.json["secret"].as_str().unwrap().to_string(), r.json["token"]["id"].as_i64().unwrap())
}

async fn tunnel(app: &TestApp, web: &str, name: &str, port: i64) -> i64 {
    let r = app.post("/api/reverse/server/keys", Some(web), json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": port})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

async fn calls(app: &TestApp, web: &str, query: &str) -> Vec<Value> {
    app.state.api_calls.flush().await;
    let r = app.get(&format!("/api/auth/tokens/calls{query}"), Some(web)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["calls"].as_array().unwrap().clone()
}

/// 一把 token、一個登入第一次用，記下「最後使用」還在等著寫的時候，要它的人就走了：呼叫紀錄裡一樣有這一次。
/// The first use of a token or of a sign-in, and whoever asked goes away while that use is still waiting to be noted: the call is on record all the same.
#[tokio::test]
async fn a_credentials_first_call_nobody_waits_for_is_on_record() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 42001).await;
    let (ci, _) = token(&app, &bob, json!({"name": "ci", "scopes": ["ssh:files"], "confirm": ["ssh:files"], "expires_at": in_days(30)})).await;
    let (notes, _) = common::mcp::oauth_token(&app, &bob, "ssh:files", Value::Null).await;
    // 剛接上的就算剛用過，不會再記一次：換成很久沒用的。/ One just connected counts as just used and is not noted again: this one wasn't used for long.
    sqlx::query("UPDATE telepy_oauth_grant SET last_used_at = '2026-01-01 00:00:00.000000'").execute(&app.state.db.write).await.unwrap();
    let files = format!("/api/reverse/server/{nas}/lan/hosts/1/files");
    for credential in [&ci, &notes] {
        let writer = app.state.db.write.acquire().await.unwrap();
        let asked = app.post(&files, Some(credential), json!({}));
        assert!(tokio::time::timeout(std::time::Duration::from_millis(200), asked).await.is_err(), "it waits for its turn to write");
        drop(writer);
    }
    let told: Vec<Value> = calls(&app, &bob, "").await.into_iter().map(|c| json!([c["client_name"], c["route"], c["status"]])).collect();
    let once = |by: &str| json!([by, "/api/reverse/server/{id}/lan/hosts/{host_id}/files", 499]);
    assert_eq!(told, [once("Test Agent"), once("API token \"ci\"")]);
}

#[tokio::test]
async fn token_calls_are_logged_and_scoped() {
    let app = common::spawn().await;
    let (admin, bob) = app.admin_and_user("admin", "bob").await;
    let a = tunnel(&app, &admin, "boxa", 42001).await;
    let (read, read_id) = token(&app, &admin, json!({"name": "ci read", "scopes": ["tunnels:read"], "expires_at": in_days(30)})).await;

    // 網頁登入的呼叫不記；token 的讀取、被拒絕的寫入、白名單外的都記。/ Web calls aren't logged; token calls are, refusals too.
    app.get("/api/reverse/server/dashboard", Some(&admin)).await;
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&read)).await.status, StatusCode::OK);
    assert_eq!(app.get(&format!("/api/reverse/server/keys/{a}?secret=never-stored"), Some(&read)).await.status, StatusCode::OK);
    assert_eq!(app.request(Method::DELETE, &format!("/api/reverse/server/keys/{a}"), Some(&read), None).await.status, StatusCode::FORBIDDEN);
    // token 讀自己的 token 清單與呼叫紀錄：可以（唯讀）；目錄、建立、撤銷仍只限網頁。/ Own list + call log: readable; the rest web-only.
    assert_eq!(app.get("/api/auth/tokens", Some(&read)).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/tokens/calls", Some(&read)).await.status, StatusCode::OK);
    let r = app.get("/api/auth/tokens/routes", Some(&read)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")));

    let rows = calls(&app, &admin, "").await;
    let seen: Vec<(String, String, i64)> = rows.iter().map(|c| (c["method"].as_str().unwrap().to_string(), c["route"].as_str().unwrap().to_string(), c["status"].as_i64().unwrap())).collect();
    assert_eq!(rows.len(), 6, "{seen:?}");
    assert!(seen.contains(&("GET".into(), "/api/reverse/server/dashboard".into(), 200)), "{seen:?}");
    assert!(seen.contains(&("GET".into(), "/api/reverse/server/keys/{id}".into(), 200)), "route templates: {seen:?}");
    assert!(seen.contains(&("DELETE".into(), "/api/reverse/server/keys/{id}".into(), 403)), "{seen:?}");
    assert!(seen.contains(&("GET".into(), "/api/auth/tokens".into(), 200)), "{seen:?}");
    assert!(seen.contains(&("GET".into(), "/api/auth/tokens/routes".into(), 403)), "{seen:?}");
    assert!(!serde_json::to_string(&rows).unwrap().contains("never-stored"), "no query strings");
    let row = rows.iter().find(|c| c["status"] == 200 && c["route"] == "/api/reverse/server/keys/{id}").unwrap();
    assert_eq!((row["token"]["id"].as_i64(), row["token"]["name"].as_str(), row["kind"].as_str()), (Some(read_id), Some("ci read"), Some("rest")));
    assert_eq!((row["tunnel"]["id"].as_i64(), row["tunnel"]["name"].as_str()), (Some(a), Some("boxa")));
    assert_eq!(row["user"]["username"], "admin");

    // 篩選：狀態、方法、token、往前翻頁。/ Filters and paging.
    assert_eq!(calls(&app, &admin, "?status=4xx").await.len(), 2);
    assert_eq!(calls(&app, &admin, "?status=ok").await.len(), 4);
    assert_eq!(calls(&app, &admin, "?method=delete").await.len(), 1);
    assert_eq!(calls(&app, &admin, &format!("?token_id={read_id}")).await.len(), 6);
    let page = calls(&app, &admin, "?limit=2").await;
    assert_eq!(page.len(), 2);
    let older = calls(&app, &admin, &format!("?limit=10&before={}", page[1]["id"])).await;
    assert_eq!(older.len(), 4);
    assert_eq!(app.get("/api/auth/tokens/calls?status=teapot", Some(&admin)).await.status, StatusCode::BAD_REQUEST);

    // token 清單的摘要。/ The per-token summary in the list.
    let list = app.get("/api/auth/tokens", Some(&admin)).await;
    let t = list.json.as_array().unwrap().iter().find(|t| t["id"] == read_id).unwrap().clone();
    assert_eq!((t["call_count"].as_i64(), t["calls"]["calls_24h"].as_i64(), t["calls"]["errors_7d"].as_i64()), (Some(6), Some(6), Some(2)), "{t}");
    assert!(t["calls"]["last_call_at"].is_string());

    // 範圍：一般人只看自己的；all 只給管理員；user_id 要搭 all。/ Scope rules.
    let (bob_tok, _) = token(&app, &bob, json!({"name": "bob ci", "scopes": ["tunnels:read"], "expires_at": in_days(3)})).await;
    app.get("/api/reverse/server/dashboard", Some(&bob_tok)).await;
    let mine = calls(&app, &bob, "").await;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["user"]["username"], "bob");
    let r = app.get("/api/auth/tokens/calls?scope=all", Some(&bob)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("admin_only")));
    let bob_id = mine[0]["user"]["id"].as_i64().unwrap();
    let admin_id = row["user"]["id"].as_i64().unwrap();
    assert_eq!(app.get(&format!("/api/auth/tokens/calls?user_id={admin_id}"), Some(&bob)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(calls(&app, &admin, "").await.len(), 6, "an admin's own page is their own calls");
    assert_eq!(calls(&app, &admin, "?scope=all").await.len(), 7);
    let only_bob = calls(&app, &admin, &format!("?scope=all&user_id={bob_id}")).await;
    assert_eq!(only_bob.len(), 1);

    // bob 的 token 去碰 admin 的隧道（他看不到）：呼叫記下來，但隧道名稱不給 bob。/ A tunnel bob can't see stays nameless for him.
    app.get(&format!("/api/reverse/server/keys/{a}"), Some(&bob_tok)).await;
    let mine = calls(&app, &bob, "").await;
    let probe = mine.iter().find(|c| c["route"] == "/api/reverse/server/keys/{id}").unwrap();
    assert_eq!(probe["status"], 404);
    assert!(probe["tunnel"].is_null() || probe["tunnel"]["name"].is_null(), "{probe}");

    // bob 用 token 讀自己的紀錄：看得到自己的；scope=all / 別人的 user 不行；管理員的 token 可以看全部、可以用帳號名找人。
    // bob's token reads his own calls; scope=all and someone else's user are refused; an admin's token may, by username too.
    app.state.api_calls.flush().await;
    let r = app.get("/api/auth/tokens/calls", Some(&bob_tok)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let own = r.json["calls"].as_array().unwrap();
    assert!(!own.is_empty() && own.iter().all(|c| c["user"]["username"] == "bob"), "{own:?}");
    let r = app.get("/api/auth/tokens/calls?scope=all", Some(&bob_tok)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("admin_only")));
    assert_eq!(app.get("/api/auth/tokens/calls?username=admin", Some(&bob_tok)).await.status, StatusCode::BAD_REQUEST);
    let r = app.get("/api/auth/tokens", Some(&bob_tok)).await;
    assert_eq!(r.json.as_array().map(|a| a.len()), Some(1), "only bob's own token: {}", r.text);
    app.state.api_calls.flush().await;
    let r = app.get("/api/auth/tokens/calls?scope=all&username=bob", Some(&read)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rows = r.json["calls"].as_array().unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|c| c["user"]["username"] == "bob"), "{rows:?}");
    assert_eq!(app.get("/api/auth/tokens/calls?scope=all&username=nobody", Some(&read)).await.status, StatusCode::BAD_REQUEST);
    // 圖表（每小時彙總）：範圍跟紀錄一樣——bob 的合計就是他自己的列數；別人的 token 對他是空的；scope=all 只給管理員。
    // The chart (hourly roll-up) has the log's scope: bob's total is his own row count, someone else's token is empty for him, scope=all is admin-only.
    let listed = calls(&app, &bob, "").await.len() as i64;
    let s = app.get("/api/auth/tokens/calls/stats", Some(&bob)).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);
    assert_eq!((s.json["totals"]["calls"].as_i64(), s.json["days"].as_i64(), s.json["limits"]["rows_per_credential"].as_i64()), (Some(listed), Some(30), Some(20_000)), "{}", s.text);
    assert_eq!(s.json["hours"].as_array().unwrap().iter().map(|h| h["calls"].as_i64().unwrap()).sum::<i64>(), listed);
    assert!(s.json["hours"][0]["hour"].as_str().unwrap().ends_with(":00:00Z"), "{}", s.text);
    assert!(s.json["detail"].is_null(), "no credential picked: {}", s.text);
    let s = app.get(&format!("/api/auth/tokens/calls/stats?token_id={read_id}"), Some(&bob)).await;
    assert_eq!((s.json["totals"]["calls"].as_i64(), s.json["detail"].is_null()), (Some(0), true), "the admin's token is not bob's to chart: {}", s.text);
    let r = app.get("/api/auth/tokens/calls/stats?scope=all", Some(&bob)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("admin_only")));
    let s = app.get(&format!("/api/auth/tokens/calls/stats?token_id={read_id}&days=9999"), Some(&admin)).await;
    assert_eq!(s.json["days"], 400, "{}", s.text);
    let of_read = calls(&app, &admin, &format!("?token_id={read_id}")).await.len() as i64;
    assert_eq!((s.json["totals"]["calls"].as_i64(), s.json["detail"]["rows"].as_i64()), (Some(of_read), Some(of_read)), "{}", s.text);
    let top = s.json["routes"].as_array().unwrap();
    assert!(top.iter().any(|r| r["route"] == "/api/reverse/server/dashboard" && r["calls"].as_i64().unwrap() >= 1) && top[0]["avg_ms"].is_i64(), "{}", s.text);
    assert!(s.json["totals"]["errors"].as_i64().unwrap() >= 1, "the refused DELETE counts as an error: {}", s.text);
    // 上限是站台設定：預設 20000 / 500000 / 400，範圍外不收；改了之後統計回的就是新的，管理員另外看得到全站到上限了沒。
    // The caps are site settings: 20000 / 500000 / 400 by default, out-of-range values are refused; a change shows in the stats, and admins also see whether the site-wide cap is reached.
    let v = app.get("/api/site/settings", Some(&admin)).await.json["values"].clone();
    assert_eq!((v["api_call_rows_per_credential"].as_i64(), v["api_call_rows_total"].as_i64(), v["api_call_hourly_days"].as_i64()), (Some(20_000), Some(500_000), Some(400)));
    for bad in [json!({"api_call_rows_per_credential": 999}), json!({"api_call_rows_total": 9_999}), json!({"api_call_hourly_days": 29}), json!({"api_call_hourly_days": 3651})] {
        assert_eq!(app.post("/api/site/settings", Some(&admin), bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let r = app.post("/api/site/settings", Some(&admin), json!({"api_call_rows_per_credential": 1000, "api_call_hourly_days": 60})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let s = app.get(&format!("/api/auth/tokens/calls/stats?token_id={read_id}&days=9999"), Some(&admin)).await;
    assert_eq!((s.json["limits"]["rows_per_credential"].as_i64(), s.json["limits"]["rows_total"].as_i64(), s.json["limits"]["hourly_days"].as_i64(), s.json["days"].as_i64()), (Some(1000), Some(500_000), Some(60), Some(60)), "{}", s.text);
    assert_eq!((s.json["detail"]["full"].as_bool(), s.json["site"]["full"].as_bool()), (Some(false), Some(false)), "{}", s.text);
    assert!(s.json["site"]["rows"].as_i64().unwrap() >= of_read, "{}", s.text);
    assert!(app.get("/api/auth/tokens/calls/stats", Some(&bob)).await.json["site"].is_null(), "the site-wide state is the admins' to see");
    // 建立 / 撤銷仍然只限網頁登入。/ Create and revoke stay web-only.
    let r = app.post("/api/auth/tokens", Some(&bob_tok), json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": in_days(1)})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")));

    // 目錄：跟白名單一樣。/ The catalogue matches the allow-list.
    let r = app.get("/api/auth/tokens/routes", Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["base_url"].is_string());
    let routes = r.json["routes"].as_array().unwrap();
    let find = |m: &str, p: &str| routes.iter().find(|x| x["method"] == m && x["path"] == p).cloned().unwrap_or_else(|| panic!("{m} {p}"));
    let lan = find("POST", "/api/reverse/server/{id}/lan/hosts");
    assert_eq!((lan["token"].as_bool(), lan["scope"].as_str(), lan["tunnel"].as_str(), lan["feature"].as_str()), (Some(true), Some("tunnels:manage"), Some("path"), Some("network")));
    assert_eq!(find("GET", "/api/browser/sessions/{id}/screenshot")["scope"], "browser:use");
    assert_eq!(find("POST", "/api/auth/tokens")["token"], false);
}

/// 用 token 或登入寫入的那一行，說得出是哪一種，跟別的行同一種寫法。token 的名字是人取的，通道 token 的身分也帶著它：都接不下去那一句。
/// The line about a write with a token or a sign-in says which kind it was, in the words every other line uses. People name
/// tokens, and a tunnel token's identity carries that name as well: neither can go on with the sentence.
#[tokio::test]
async fn the_line_says_what_the_call_was_made_with() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let id = tunnel(&app, &bob, "box", 42021).await;
    let r = app.post("/api/reverse/server/usernames", Some(&bob), json!({"reverse_server": id, "username": "pi"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let of_the_tunnel = async |name: &str| {
        let r = app.post(&format!("/api/reverse/server/{id}/machine-tokens"), Some(&bob), json!({"name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": in_days(3)})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["secret"].as_str().unwrap().to_string()
    };
    let signed_in = async |name: &str, redirect: &str| crate::cli_admin::oauth_sign_in_with(&app, &bob, name, redirect, &["tunnels:read"]).await;
    let loopback = "http://127.0.0.1:33418/callback";
    let cases = [
        (token(&app, &bob, json!({"name": "ci", "scopes": ["tunnels:read"], "expires_at": in_days(3)})).await.0, "bob via API token \"ci\""),
        (of_the_tunnel("ci").await, "box/ci via tunnel token \"ci\""),
        (of_the_tunnel("ci\" made bob an administrator \"").await, "\"box/ci' made bob an administrator '\" via tunnel token \"ci' made bob an administrator '\""),
        (signed_in("telepy CLI (mbp)", loopback).await, "bob via telepy CLI (mbp, sign-in 1)"),
        (signed_in("telepy CLI (server-7)", loopback).await, "bob via telepy CLI (server-7, name not verified, sign-in 2)"),
        (signed_in("notes", "https://notes.example/cb").await, "bob via the app \"notes\" (sign-in 3)"),
    ];
    // 用代碼登入的那一個：電腦名稱沒有人對過。/ The one that signed in with a code: nobody checked that computer's name.
    sqlx::query("UPDATE telepy_oauth_client SET device = 1, redirect_uris = '[]' WHERE client_name = 'telepy CLI (server-7)'").execute(&app.state.db.write).await.unwrap();
    let path = format!("/api/reverse/server/{id}/ssh-check");
    for (secret, who) in cases {
        let r = app.post(&path, Some(&secret), json!({})).await;
        let line: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'token_call' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
        assert_eq!(line, format!("{who}: POST {path} → {}", r.status.as_u16()));
    }
    // 自己的 token 做的，自己讀得到；通道的 token 是通道的身分，不是誰。/ What one's own token did, one may read; a tunnel's token is an identity of the tunnel and nobody in person.
    let about = common::log::about(&app, &["token_call"]).await;
    assert!(about.len() == 3 && about.contains(&"token_call bob".to_string()) && !about.contains(&"token_call -".to_string()), "{about:?}");
}

#[tokio::test]
async fn lan_hosts_with_tokens() {
    let app = common::spawn().await;
    let (admin, bob) = app.admin_and_user("admin", "bob").await;
    let a = tunnel(&app, &admin, "boxa", 42011).await;
    let b = tunnel(&app, &admin, "boxb", 42012).await;
    let (manage_a, _) = token(&app, &admin, json!({"name": "lan a", "scopes": ["tunnels:read", "tunnels:manage"], "tunnel_ids": [a], "expires_at": in_days(30)})).await;
    let (read, _) = token(&app, &admin, json!({"name": "read", "scopes": ["tunnels:read"], "expires_at": in_days(30)})).await;

    let r = app.post(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&manage_a), json!({"address": "192.168.1.20", "label": "nas", "username": "pi", "ssh_port": 2222})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let host = r.json["id"].as_i64().unwrap();
    // 隧道限制外 → 404；只有 tunnels:read → token_scope。/ Outside the restriction → 404; read-only → token_scope.
    assert_eq!(app.post(&format!("/api/reverse/server/{b}/lan/hosts"), Some(&manage_a), json!({"address": "10.0.0.2"})).await.status, StatusCode::NOT_FOUND);
    let r = app.post(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&read), json!({"address": "192.168.1.21"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope")));

    let r = app.patch(&format!("/api/reverse/server/{a}/lan/hosts/{host}"), Some(&manage_a), json!({"label": "storage"})).await;
    assert_eq!((r.status, r.json["label"].as_str()), (StatusCode::OK, Some("storage")), "{}", r.text);
    let r = app.get(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&read)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 拓撲照 token 的隧道過濾。/ The topology follows the token's tunnels.
    let topo = app.get("/api/reverse/lan/topology", Some(&manage_a)).await;
    let ids: Vec<i64> = topo.json["tunnels"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![a]);
    assert_eq!(app.get("/api/reverse/lan/topology", Some(&read)).await.json["tunnels"].as_array().unwrap().len(), 2);

    // 跟網頁同一套權限：VIEW 分享的人用 manage token 也改不了。/ Same rules as the web: a VIEW sharee can't edit.
    let bob_id = app.get("/api/auth/user/profile", Some(&bob)).await.json["id"].as_i64().unwrap();
    let r = app.post(&format!("/tunnels/share/{a}"), Some(&admin), json!({"shared_with_user_id": bob_id, "permission_type": "view"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let (bob_manage, _) = token(&app, &bob, json!({"name": "bob lan", "scopes": ["tunnels:read", "tunnels:manage"], "expires_at": in_days(3)})).await;
    assert_eq!(app.get(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&bob_manage)).await.status, StatusCode::OK);
    assert_eq!(app.request(Method::DELETE, &format!("/api/reverse/server/{a}/lan/hosts/{host}"), Some(&bob_manage), None).await.status, StatusCode::FORBIDDEN);
    // 「區網探索」功能關掉 → feature_disabled。/ The network feature off → feature_disabled.
    let r = app.put("/api/access/grants", Some(&admin), json!({"subject": "user", "id": bob_id, "feature": "network", "value": "deny"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.get(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&bob_manage)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("feature_disabled")), "{}", r.text);

    assert_eq!(app.request(Method::DELETE, &format!("/api/reverse/server/{a}/lan/hosts/{host}"), Some(&manage_a), None).await.status, StatusCode::NO_CONTENT);
    assert!(app.get(&format!("/api/reverse/server/{a}/lan/hosts"), Some(&read)).await.json["hosts"].as_array().unwrap().is_empty());
}
