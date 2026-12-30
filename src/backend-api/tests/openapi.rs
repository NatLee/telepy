//! OpenAPI 文件與 Swagger UI：spec 覆蓋所有 REST 路由、安全方案正確、兩者都要登入、可用 OPENAPI_ENABLED 關掉。
//! OpenAPI document + Swagger UI: every REST route is in the spec, security schemes are right, both need a login,
//! and OPENAPI_ENABLED=false hides both.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use telepy_server::db;

#[tokio::test]
async fn spec_is_served_and_covers_the_rest_api() {
    let app = common::spawn().await;
    // 規格要登入。/ The spec needs a login.
    assert_eq!(app.get("/api/openapi.json", None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/openapi.json", Some("not-a-token")).await.status, StatusCode::UNAUTHORIZED);
    let token = app.login("admin", "pw").await;
    let r = app.get("/api/openapi.json", Some(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.headers.get("content-type").unwrap().to_str().unwrap().starts_with("application/json"));
    let spec = r.json;
    assert_eq!(spec["openapi"].as_str().unwrap_or("").split('.').next(), Some("3"));
    assert_eq!(spec["info"]["title"], "Telepy API");

    // 核心路徑都在，而且動詞對得上前端 lib/api.ts 用的那些。/ The key paths and verbs the frontend uses.
    let paths = spec["paths"].as_object().unwrap();
    // 角色不能被分享，所以角色的預告拿掉了。/ Roles can't be shared with, so the role preview is gone.
    assert!(!paths.contains_key("/api/access/groups/{id}/preview"));
    for (path, verbs) in [
        ("/api/auth/token", vec!["post"]),
        ("/api/access", vec!["get"]),
        ("/api/access/groups", vec!["post"]),
        ("/api/access/groups/{id}", vec!["patch", "delete"]),
        ("/api/access/share-groups", vec!["post"]),
        ("/api/access/share-groups/{id}", vec!["patch", "delete"]),
        ("/api/access/share-groups/{id}/preview", vec!["post"]),
        ("/api/snippets", vec!["get", "post"]),
        ("/api/snippets/{id}", vec!["patch", "delete"]),
        ("/api/snippets/{id}/used", vec!["post"]),
        ("/api/notifications/preferences", vec!["get", "put"]),
        ("/api/notifications/mute/{tunnel_id}", vec!["put", "delete"]),
        ("/api/notifications/defaults", vec!["get", "put"]),
        ("/api/webhooks", vec!["get", "post"]),
        ("/api/webhooks/{id}", vec!["get", "patch", "delete"]),
        ("/api/webhooks/{id}/test", vec!["post"]),
        ("/api/webhooks/{id}/deliveries", vec!["get"]),
        ("/api/webhooks/{id}/deliveries/{delivery_id}/redeliver", vec!["post"]),
        ("/api/webhooks/{id}/secret", vec!["get", "post"]),
        ("/api/webhooks/{id}/optout", vec!["put", "delete"]),
        ("/api/auth/user/profile", vec!["get"]),
        ("/api/reverse/server/dashboard", vec!["get"]),
        ("/api/reverse/join", vec!["post"]),
        ("/api/reverse/join/{id}", vec!["get", "delete"]),
        ("/api/join/{token}", vec!["post"]),
        ("/api/reverse/server/keys", vec!["get", "post"]),
        ("/api/reverse/server/keys/{id}", vec!["get", "put", "patch", "delete"]),
        ("/api/reverse/server/{id}/delete-check", vec!["get"]),
        ("/api/reverse/server/usernames/{id}", vec!["get", "put", "patch", "delete"]),
        ("/api/reverse/user/keys/{id}", vec!["get", "put", "patch", "delete"]),
        ("/api/reverse/user/keys/devices", vec!["get"]),
        ("/api/reverse/user/keys/limits", vec!["get"]),
        ("/api/reverse/server/{id}/device-keys", vec!["get", "post"]),
        ("/api/reverse/server/{id}/device-keys/{key_id}", vec!["delete"]),
        ("/api/reverse/server/{id}/device-keys/sync", vec!["post"]),
        ("/api/reverse/server/{id}/authorized-keys", vec!["get"]),
        ("/api/reverse/server/{id}/authorized-keys/remove", vec!["post"]),
        ("/api/reverse/create/key/{token}", vec!["post"]),
        ("/tunnels/share/{id}", vec!["post"]),
        ("/tunnels/server/script/{kind}/{id}/{ssh_port}", vec!["get"]),
        ("/tunnels/server/config", vec!["get"]),
        ("/api/sftp/upload/{id}/{username}", vec!["post"]),
        ("/api/reverse/server/{id}/remote-browser/start", vec!["post"]),
        ("/api/credentials", vec!["get", "post"]),
        ("/api/credentials/{id}", vec!["patch", "delete"]),
        ("/api/log/ssh/events", vec!["get"]),
        ("/api/log/tunnels", vec!["get"]),
        ("/api/log/audit/verify", vec!["get"]),
        ("/.well-known/oauth-authorization-server", vec!["get"]),
        ("/api/oauth/authorize", vec!["get", "post"]),
        ("/api/oauth/authorize/preview", vec!["get"]),
        ("/api/oauth/token", vec!["post"]),
        ("/api/oauth/device_authorization", vec!["post"]),
        ("/api/oauth/device/lookup", vec!["post"]),
        ("/api/oauth/device/decide", vec!["post"]),
        ("/api/oauth/grants/{id}", vec!["get", "delete"]),
        ("/api/ai/sessions", vec!["get"]),
        ("/api/ai/sessions/{id}", vec!["delete"]),
        ("/api/ai/activity", vec!["get"]),
        ("/api/auth/mfa", vec!["get"]),
        ("/api/auth/client-ip-check", vec!["get"]),
        ("/api/site/health", vec!["get"]),
        ("/api/site/health/audit", vec!["get"]),
        ("/api/site/health/audit/reseal", vec!["post"]),
        ("/api/site/address-sources", vec!["get"]),
        ("/api/reverse/server/{id}/lan/hosts", vec!["get", "post"]),
        ("/api/reverse/server/{id}/lan/hosts/{host_id}", vec!["patch", "delete"]),
        ("/api/reverse/server/{id}/lan/scan", vec!["get", "post"]),
        ("/api/reverse/lan/topology", vec!["get"]),
        ("/api/reverse/server/{id}/terminal-profile", vec!["get", "put", "delete"]),
        ("/api/reverse/server/{id}/shell-history", vec!["get", "put"]),
        ("/api/user/terminal-schemes", vec!["get", "post"]),
        ("/api/user/terminal-schemes/{id}", vec!["patch", "delete"]),
        ("/api/auth/passkeys/{id}", vec!["patch", "delete"]),
        ("/api/user/users/{id}/mfa", vec!["delete"]),
        ("/api/auth/password", vec!["post"]),
        ("/api/user/users", vec!["get", "post"]),
        ("/api/user/users/{id}/password", vec!["get"]),
        ("/api/user/users/{id}/password-link", vec!["post", "delete"]),
        ("/api/user/users/{id}/temporary-password", vec!["post"]),
        ("/api/site/oidc", vec!["get", "post"]),
        ("/api/site/oidc/{id}", vec!["patch", "delete"]),
        ("/api/auth/oidc/links/{id}", vec!["post", "delete"]),
    ] {
        let item = paths.get(path).unwrap_or_else(|| panic!("missing path {path}"));
        for verb in verbs {
            assert!(item.get(verb).is_some(), "{path} lacks {verb}");
        }
    }
    assert!(paths.len() >= 45, "only {} paths documented", paths.len());

    // 每個操作都有 tag；公開端點沒有 security，其餘要求 bearer。
    // Every operation is tagged; public ones carry no security, the rest require bearer.
    let public = ["/api/auth/setup-status", "/api/auth/sign-in-page", "/api/auth/token", "/api/auth/token/refresh", "/api/auth/logout", "/api/auth/token/verify", "/api/auth/register", "/api/auth/google/token", "/tunnels/server/script/one-time/{token}",
        "/.well-known/oauth-authorization-server", "/.well-known/oauth-protected-resource", "/.well-known/oauth-protected-resource/mcp", "/api/oauth/register", "/api/oauth/token", "/api/oauth/revoke", "/api/oauth/authorize/preview", "/api/oauth/device_authorization",
        "/api/auth/mfa/verify", "/api/auth/mfa/passkey/options", "/api/auth/passkey/options", "/api/auth/passkey/login",
        // OIDC 單一登入：整頁導向與用綁定 cookie 兌換的票券。/ OIDC sign-in: navigations and the cookie-bound ticket.
        "/api/auth/oidc/{slug}/start", "/api/auth/oidc/{slug}/callback", "/api/auth/oidc/redeem",
        // 密碼重設連結頁：祕密就是授權（打開連結的人還沒登入）。/ The reset link page: the secret is the authorisation.
        "/api/auth/password-link/check", "/api/auth/password-link/redeem",
        "/api/join/install.sh", "/api/join/install.ps1", "/api/join/telepy-ws.py", "/api/join/carrier/{target}", "/api/join/carrier/{target}/sha256", "/api/join/gateway", "/api/join/{token}", "/api/join/{token}/status", "/api/join/{token}/config", "/api/join/register", "/api/join/status", "/api/join/config", "/api/whoami",
        // 一次性下載連結：權杖本身就是授權（瀏覽器自己下載，帶不了 Authorization）。/ The one-time token is the authorisation.
        "/api/sftp/fetch/{token}",
        // 裝成 app 的 manifest：瀏覽器抓它不帶登入。/ The app manifest: browsers fetch it without credentials.
        "/api/app/manifest.webmanifest"];
    for (path, item) in paths {
        for (verb, op) in item.as_object().unwrap() {
            assert!(op["tags"].as_array().map(|t| !t.is_empty()).unwrap_or(false), "{verb} {path} has no tag");
            let sec = &op["security"];
            if public.contains(&path.as_str()) {
                assert!(sec.is_null(), "{verb} {path} must be public");
            } else {
                assert_eq!(sec, &serde_json::json!([{"bearer": []}]), "{verb} {path}");
            }
        }
    }
    let schemes = &spec["components"]["securitySchemes"];
    assert_eq!(schemes["bearer"]["scheme"], "bearer");
    assert_eq!(schemes["bearer"]["bearerFormat"], "JWT");
    // 回應 schema 真的被收進 components。/ Response schemas actually land in components.
    assert!(spec["components"]["schemas"]["Tunnel"]["properties"]["reverse_port"].is_object());
    assert!(spec["components"]["schemas"]["Dashboard"]["properties"]["tunnels"].is_object());
    assert!(spec["components"]["schemas"]["DeviceKeys"]["properties"]["entries"].is_object());
    assert!(spec["components"]["schemas"]["UserKey"]["properties"]["fingerprint"].is_object());

    // 程式內的 openapi() 與 HTTP 端點給的是同一份。/ The in-process document equals the served one.
    let inproc: Value = serde_json::from_str(&telepy_server::app::openapi().to_json().unwrap()).unwrap();
    assert_eq!(inproc["paths"], spec["paths"]);
}

/// 拿著 `tunnels:share` 能打的寫入路由，每一條都可以先問：聽不懂 `dry_run` 的會當作沒看到，真的做下去。
/// Every write open to `tunnels:share` can be asked first: one that does not know `dry_run` would overlook it and go ahead.
#[tokio::test]
async fn every_write_open_to_sharing_can_be_asked_first() {
    use telepy_server::auth::api_tokens::{rest_route, sample_path, SHARE};
    let app = common::spawn().await;
    let token = app.login("admin", "pw").await;
    let spec = app.get("/api/openapi.json", Some(&token)).await.json;
    let mut cannot = Vec::new();
    let mut can = 0;
    for (path, item) in spec["paths"].as_object().unwrap() {
        for method in ["post", "put", "patch", "delete"] {
            let Some(op) = item.get(method) else { continue };
            if rest_route(&method.to_uppercase(), &sample_path(path)).and_then(|r| r.scope) != Some(SHARE) {
                continue;
            }
            let says = |name: &str| op["parameters"].as_array().is_some_and(|all| all.iter().any(|p| p["name"] == name));
            if says("dry_run") && says("seen") {
                can += 1;
            } else {
                cannot.push(format!("{method} {path}"));
            }
        }
    }
    cannot.sort();
    // 回絕不改誰的存取，問了會說不行；預告本來就什麼都不寫。/ Declining changes nobody's access and says it can't be asked; a preview writes nothing anyway.
    assert_eq!(cannot, ["post /api/reverse/access-requests/{rid}/deny", "post /api/user/groups/{id}/preview"]);
    assert!(can > 10, "the routes were looked at: {can}");
}

/// 409 可能是好幾種的（會改到的跟看過的不一樣了、token 留不住…），規格寫的是它們都符合的型別：只寫其中一種的話，照規格產生的程式讀不了別種。
/// Where a 409 can be one of several (what it would change is no longer what was shown, a token can't be kept…), the document names the
/// type all of them fit: naming one of them, a program generated from the document can't read the others.
#[test]
fn a_conflict_that_can_be_one_of_several_is_described_as_what_they_have_in_common() {
    let spec: Value = serde_json::from_str(&telepy_server::app::openapi().to_json().unwrap()).unwrap();
    let others = ["cannot_keep", "back_to_group", "leave_gives_more", "already_decided", "share_gone"];
    let (mut lists, mut wrong) = (0, Vec::new());
    for (path, item) in spec["paths"].as_object().unwrap() {
        for (verb, op) in item.as_object().unwrap() {
            let conflict = &op["responses"]["409"];
            if conflict["content"]["application/json"]["schema"]["$ref"] != "#/components/schemas/AccessChanges" {
                continue;
            }
            lists += 1;
            let said = conflict["description"].as_str().unwrap();
            if others.iter().any(|code| said.contains(code)) {
                wrong.push(format!("{verb} {path}"));
            }
        }
    }
    assert!(lists > 5, "the ones with a single body were looked at: {lists}");
    assert_eq!(wrong, Vec::<String>::new());
}

/// 跟看過的不一樣了（409 `share_changed`），可能是 `seen` 那一份清單，也可能是 `state` 那一份狀況：收這兩個的路由，兩個都要說到。
/// No longer what was shown (409 `share_changed`) can be about the list `seen` stands for or the state `state` stands for: a route that takes both says both.
#[test]
fn a_changed_share_is_explained_by_both_marks_that_can_be_sent() {
    let spec: Value = serde_json::from_str(&telepy_server::app::openapi().to_json().unwrap()).unwrap();
    let changes_access = [
        "patch /api/access/share-groups/{id}",
        "delete /api/access/share-groups/{id}",
        "post /api/access/share-groups/{id}/members",
        "post /api/reverse/access-requests/{rid}/approve",
        "post /api/reverse/server/{id}/group-shares",
        "patch /api/reverse/server/{id}/group-shares/{gsid}",
        "delete /api/reverse/server/{id}/group-shares/{gsid}",
        "patch /api/reverse/server/usernames/{id}",
        "put /api/reverse/server/usernames/{id}",
        "delete /api/reverse/server/usernames/{id}",
        "patch /api/user/groups/{id}",
        "delete /api/user/groups/{id}",
        "post /api/user/groups/{id}/members",
        "delete /api/user/groups/{id}/membership",
        "post /tunnels/share/{id}",
        "patch /tunnels/share/{id}/{uid}",
        "patch /tunnels/share/{id}/{uid}/allowed-usernames",
        "patch /tunnels/share/{id}/{uid}/expiry",
        "delete /tunnels/unshare/{id}/{uid}",
        "patch /tunnels/update-permission/{id}/{uid}",
    ];
    for route in changes_access {
        let (verb, path) = route.split_once(' ').unwrap();
        let op = &spec["paths"][path][verb];
        let takes = |name: &str| op["parameters"].as_array().is_some_and(|all| all.iter().any(|p| p["name"] == name));
        let said = op["responses"]["409"]["description"].as_str().unwrap_or_default();
        assert!(takes("dry_run") && takes("seen") && takes("state"), "{route} can be asked first");
        assert!(["share_changed", "`seen`", "`state`"].iter().all(|word| said.contains(word)), "{route}: {said}");
    }
}

/// 回答跟規格寫的不一樣的地方：沒寫到的欄位、說一定有卻沒有的、型別不對的、指到不存在的型別的。
/// Where an answer isn't what the document says: a field it doesn't name, one it says is always there and isn't, another type, a type that isn't in it.
fn unlike(spec: &Value, schema: &Value, answer: &Value, at: &str) -> Vec<String> {
    if let Some(named) = schema["$ref"].as_str() {
        return match named.strip_prefix("#/components/schemas/").and_then(|name| spec["components"]["schemas"].get(name)) {
            Some(schema) => unlike(spec, schema, answer, at),
            None => vec![format!("{at}: {named} is not in the document")],
        };
    }
    if let Some(ways) = schema["oneOf"].as_array() {
        // 有值的時候不拿「可以是 null」那一個來比。/ With a value there, the way that says "or null" is not one to compare with.
        let each: Vec<Vec<String>> = ways.iter().filter(|way| answer.is_null() || way["type"] != "null").map(|way| unlike(spec, way, answer, at)).collect();
        return match each.iter().filter(|found| found.is_empty()).count() {
            1 => Vec::new(),
            // 一個都不合：說差最少的那一個差在哪裡。/ None fits: what the nearest one lacks.
            0 => each.into_iter().min_by_key(Vec::len).unwrap_or_default(),
            _ => vec![format!("{at}: fits more than one")],
        };
    }
    let kinds: Vec<&str> = schema["type"].as_str().into_iter().chain(schema["type"].as_array().into_iter().flatten().filter_map(Value::as_str)).collect();
    let is = |kind: &&str| match *kind {
        "null" => answer.is_null(),
        "boolean" => answer.is_boolean(),
        "integer" => answer.is_i64() || answer.is_u64(),
        "number" => answer.is_number(),
        "string" => answer.is_string(),
        "array" => answer.is_array(),
        "object" => answer.is_object(),
        _ => false,
    };
    if !kinds.is_empty() && !kinds.iter().any(is) {
        return vec![format!("{at}: {answer} is no {}", kinds.join(" or "))];
    }
    match answer {
        Value::Array(all) => all.iter().flat_map(|one| unlike(spec, &schema["items"], one, at)).collect(),
        Value::Object(has) => {
            // 沒寫有哪些欄位的，就是什麼都可以。/ One that names no fields may hold anything.
            let Some(says) = schema["properties"].as_object() else { return Vec::new() };
            let always = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
            let missing = always.filter(|k| !has.contains_key(*k)).map(|k| vec![format!("{at}.{k}: not in the answer")]);
            let there = has.iter().map(|(k, v)| match says.get(k) {
                Some(schema) => unlike(spec, schema, v, &format!("{at}.{k}")),
                None => vec![format!("{at}.{k}: not in the document")],
            });
            missing.chain(there).flatten().collect()
        }
        _ => Vec::new(),
    }
}

/// 比對本身抓得到每一種不一樣。/ The comparison itself finds every kind of difference.
#[test]
fn an_answer_that_is_not_what_the_document_says_is_found() {
    let spec = json!({"components": {"schemas": {"Dog": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}, "age": {"type": ["integer", "null"]}}}}}});
    let dog = json!({"$ref": "#/components/schemas/Dog"});
    let maybe = json!({"oneOf": [{"type": "null"}, dog]});
    for (schema, answer, found) in [
        (&dog, json!({"name": "Rex", "age": null}), None),
        (&dog, json!({"name": "Rex", "age": 3, "tail": true}), Some("a.tail: not in the document")),
        (&dog, json!({"age": 3}), Some("a.name: not in the answer")),
        (&dog, json!({"name": ["Rex"]}), Some("a.name: [\"Rex\"] is no string")),
        (&dog, json!({"name": null}), Some("a.name: null is no string")),
        (&dog, json!({"name": "Rex", "age": 3.5}), Some("a.age: 3.5 is no integer or null")),
        (&dog, json!("Rex"), Some("a: \"Rex\" is no object")),
        (&json!({"type": "array", "items": dog}), json!([{"name": "Rex"}, {}]), Some("a.name: not in the answer")),
        (&maybe, json!(null), None),
        (&maybe, json!({"name": "Rex"}), None),
        (&maybe, json!({"name": 1}), Some("a.name: 1 is no string")),
        (&json!({"oneOf": [dog, dog]}), json!({"name": "Rex"}), Some("a: fits more than one")),
        (&json!({"$ref": "#/components/schemas/Bird"}), json!({}), Some("a: #/components/schemas/Bird is not in the document")),
        (&json!({"type": "object"}), json!({"anything": 1}), None),
        (&json!({}), json!(1), None),
    ] {
        assert_eq!(unlike(&spec, schema, &answer, "a"), found.into_iter().map(str::to_string).collect::<Vec<_>>(), "{answer} as {schema}");
    }
}

/// 真的送出去和收回來的，跟規格寫的一樣：照規格產生的程式才用得了這幾個。/ What is really sent and answered is what the document says: only then does a program generated from it work with these.
#[tokio::test]
async fn what_is_sent_and_answered_is_what_the_document_says() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let spec = app.get("/api/openapi.json", Some(&web)).await.json;
    let me = app.get("/api/auth/user/profile", Some(&web)).await.json["id"].as_i64().unwrap();
    let box_ = db::tunnels::NewTunnel { user_id: me, host_friendly_name: "box", key: "ssh-ed25519 AAAA box", reverse_port: 31011, description: None };
    let tunnel = db::tunnels::create(&app.state.db, box_).await.unwrap().id;
    let mut found = Vec::new();
    let mut looks = |route: &str, verb: &str, part: &str, json: &Value| {
        let op = &spec["paths"][route][verb];
        let at = if part == "sent" { &op["requestBody"] } else { &op["responses"][part] };
        let schema = &at["content"]["application/json"]["schema"];
        assert!(schema.is_object(), "{verb} {route} says nothing about {part}");
        found.extend(unlike(&spec, schema, json, &format!("{verb} {route} {part}")));
    };

    // 指令規則：全站的只在一條通道上、個人的寫了核准人。/ Command rules: a site-wide one for one tunnel, a personal one that names an approver.
    for rule in [
        json!({"scope": "site", "action": "warn", "kind": "command", "pattern": "reboot", "all_tunnels": false, "tunnel_ids": [tunnel]}),
        json!({"action": "approve", "kind": "command", "pattern": "halt", "approver_ids": [me]}),
    ] {
        let r = app.post("/api/command-rules", Some(&web), rule.clone()).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        looks("/api/command-rules", "post", "sent", &rule);
        looks("/api/command-rules", "post", "201", &r.json);
    }
    // 同意頁看到的：要明說的、收不回來的 scope。/ What a consent page reads: the scopes given by name only, those that can't be taken back.
    let client = app.post("/api/oauth/register", None, json!({"client_name": "script", "redirect_uris": ["http://127.0.0.1:4000/cb"], "token_endpoint_auth_method": "none"})).await;
    let ask = format!("/api/oauth/authorize?response_type=code&client_id={}&redirect_uri=http://127.0.0.1:4000/cb&code_challenge={}&code_challenge_method=S256&scope=tunnels:read%20tunnels:delete", client.json["client_id"].as_str().unwrap(), "x".repeat(43));
    for (route, path) in [
        ("/api/command-rules", "/api/command-rules".to_string()),
        ("/api/reverse/server/{id}/command-rules", format!("/api/reverse/server/{tunnel}/command-rules")),
        ("/api/oauth/authorize", ask),
    ] {
        let r = app.get(&path, Some(&web)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
        looks(route, "get", "200", &r.json);
    }
    // 收不回來的 scope 要再點名一次才建得了 token；拿 token 再建一把會被拒絕，帶著 `code`。
    // A token with a scope that can't be taken back is made only when it is named again; making another one with that token is refused, with a `code`.
    let wanted = json!({"name": "cleaner", "scopes": ["tunnels:read", "tunnels:delete"], "confirm": ["tunnels:delete"], "expires_at": "never"});
    let made = app.post("/api/auth/tokens", Some(&web), wanted.clone()).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    looks("/api/auth/tokens", "post", "sent", &wanted);
    looks("/api/auth/tokens", "post", "201", &made.json);
    let r = app.post("/api/auth/tokens", made.json["secret"].as_str(), wanted).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")), "{}", r.text);
    looks("/api/auth/tokens", "post", "403", &r.json);
    // 要確認是本人的時候少了碼：`code` 一律是哪一種錯誤，不會變成一串文字。
    // A confirmation without its code: `code` always names the error, it never turns into a list of texts.
    db::mfa::passkey_create(&mut *app.state.db.write.acquire().await.unwrap(), me, "laptop", "an-id", "{}").await.unwrap();
    let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "x", "scopes": ["tunnels:read"], "expires_at": "never", "reauth": {"method": "totp"}})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    looks("/api/auth/tokens", "post", "400", &r.json);

    assert_eq!(found, Vec::<String>::new());
    // 要有裝置才跑得出來的那一個。/ The one that takes a device to come about.
    assert!(spec["components"]["schemas"]["AiExecResult"]["properties"]["reminder"].is_object());
}

#[tokio::test]
async fn swagger_ui_page_is_served_behind_the_web_login() {
    let app = common::spawn().await;
    // 無斜線 → 導到有斜線（相對路徑的資產才找得到）。/ No slash → redirect so the relative asset URLs resolve.
    let r = app.get("/api/__hidden_swagger", None).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.headers.get("location").unwrap(), "/api/__hidden_swagger/");

    // 頁殼本身不含任何 API 資訊；沒 token 時第一個 script 就導去 /login。
    // The shell holds no API information; without a stored token its first script redirects to /login.
    let r = app.get("/api/__hidden_swagger/", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.get("content-type").unwrap().to_str().unwrap().starts_with("text/html"));
    assert!(r.text.contains(r#"location.replace("/login")"#), "{}", r.text);
    assert!(r.text.contains("swagger-initializer.js"));
    assert!(!r.text.contains("/api/reverse/"), "shell must not embed the spec");

    // 初始化腳本：先 verify/refresh 再載入規格，並把 Bearer 帶進每個請求。
    // Initializer: verify/refresh first, then load the spec with the Bearer header on every request.
    let r = app.get("/api/__hidden_swagger/swagger-initializer.js", None).await;
    assert_eq!(r.status, StatusCode::OK);
    for needle in ["/api/openapi.json", "/api/auth/token/verify", "/api/auth/token/refresh", "requestInterceptor", r#"location.replace(LOGIN)"#] {
        assert!(r.text.contains(needle), "initializer lacks {needle}");
    }

    // 靜態資產來自 vendored bundle；不存在的檔案 404。/ Assets come from the vendored bundle; unknown files 404.
    let r = app.get("/api/__hidden_swagger/swagger-ui-bundle.js", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.get("content-type").unwrap().to_str().unwrap().contains("javascript"));
    let r = app.get("/api/__hidden_swagger/swagger-ui.css", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(app.get("/api/__hidden_swagger/nope.js", None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get("/api/__hidden_swagger/../openapi.json", None).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn openapi_can_be_disabled() {
    let mut app = common::spawn().await;
    let mut config = app.state.config.clone();
    config.openapi_enabled = Some(false);
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    let token = app.login("admin", "pw").await;
    assert_eq!(app.get("/api/openapi.json", Some(&token)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get("/api/__hidden_swagger/", None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get("/api/__hidden_swagger/swagger-ui-bundle.js", None).await.status, StatusCode::NOT_FOUND);
    // 其餘 API 不受影響。/ The rest of the API is unaffected.
    assert_eq!(app.get("/api/auth/setup-status", None).await.status, StatusCode::OK);
}
