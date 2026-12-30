//! 誰改了整個網站、別人的帳號，或是一種進得了帳號的方式，稽核日誌就有一行：誰、用什麼方式、對誰、改了什麼。沒有變就
//! 沒有那一行。每一條寫入路由都要說它留下哪一種、或為什麼不留，由 `every_write.rs` 把關。
//! Whoever changes the whole site, somebody else's account or a way into an account leaves one line in the audit log: who, by
//! what way in, to whom and what changed. Nothing changed, no line. `every_write.rs` is the guard: each write route says which
//! kind it leaves, or why it leaves none.
use crate::common;

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use common::log::{code_now, different, everything, proof, said, set_up_totp, steps, tunnel, user_id};
use common::{line, lines_of, wait, TestApp};
use telepy_server::auth::sessions;
use telepy_server::client_ip::ClientMeta;
use telepy_server::device_keys::authorized_keys::parse_public_key;
use telepy_server::db;

/// 帳號：管理員身分、停用與啟用。沒有變的那幾次沒有紀錄。/ An account: the administrator role, disabling, enabling. No line when nothing changed.
#[tokio::test]
async fn what_an_administrator_changes_about_an_account() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = format!("/api/user/users/{}", user_id(&app, "bob").await);
    for (body, want) in [
        (json!({"is_superuser": false}), vec![]),
        (json!({"is_superuser": true}), line("admin_role", "nat made bob an administrator")),
        (json!({"is_superuser": true}), vec![]),
        (json!({"is_superuser": false}), line("admin_role", "nat took the administrator role from bob")),
        (json!({"is_active": true}), vec![]),
        (json!({"is_active": false}), line("user_disabled", "nat disabled bob: 1 browser signed out")),
        (json!({"is_active": false}), vec![]),
        (json!({"is_active": true}), line("user_enabled", "nat enabled bob")),
        // 沒有東西好切的時候，就只說停用了。/ With nothing to cut, only that it was disabled.
        (json!({"is_active": false}), line("user_disabled", "nat disabled bob")),
        // 顯示語言是偏好，不是存取。/ The display language is a preference, not access.
        (json!({"language": "ja"}), vec![]),
    ] {
        assert_eq!(said(&app, &nat, Method::POST, &bob, body.clone()).await.1, want, "{body}");
    }
}

/// 一個請求同時改兩樣：兩件事，兩行。可能被擋下來的那一步先做，所以停用在前。/ One request that changes two things: two lines. The step that may be refused comes first, so the account is disabled before.
#[tokio::test]
async fn one_request_that_changes_two_things_leaves_two_lines() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = format!("/api/user/users/{}", user_id(&app, "bob").await);
    said(&app, &nat, Method::POST, &bob, json!({"is_superuser": true})).await;
    let (_, lines) = said(&app, &nat, Method::POST, &bob, json!({"is_superuser": false, "is_active": false})).await;
    assert_eq!(lines, [line("user_disabled", "nat disabled bob: 1 browser signed out"), line("admin_role", "nat took the administrator role from bob")].concat());
}

/// 一行裡的人太多，就說前面的和還有幾個：排在後面的話（拿掉了誰）不會被一行的長度切掉。角色和群組都一樣。
/// With too many people for one line it names the first and says how many more, so what comes after them (who was taken out) is never cut off by
/// how long a line may be. The same for roles and for groups.
#[tokio::test]
async fn a_line_about_very_many_people_is_told_to_its_end() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let people = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200) \
         INSERT INTO auth_user (username, password, email, first_name, last_name, is_active, is_staff, is_superuser, date_joined) \
         SELECT printf('p%03d-%s', i, ?), '!', '', '', '', 1, 0, 0, '2026-12-28 00:00:00' FROM n RETURNING id";
    let ids: Vec<i64> = sqlx::query_scalar(people).bind("x".repeat(60)).fetch_all(&app.state.db.write).await.unwrap();
    let (before, after) = ids.split_at(100);
    for groups in ["/api/access/groups", "/api/access/share-groups"] {
        let (made, created) = said(&app, &nat, Method::POST, groups, json!({"name": "everyone", "members": before})).await;
        let members = format!("{groups}/{}/members", made.json["created_id"]);
        let (_, moved) = said(&app, &nat, Method::POST, &members, json!({"add": after, "remove": before})).await;
        for (_, text) in created.iter().chain(&moved) {
            assert!(text.ends_with(" more"), "{groups}: {text}");
        }
        assert!(moved.len() == 1 && moved[0].1.contains(": added p101-") && moved[0].1.contains(" more; removed p001-"), "{moved:?}");
    }
}

/// 內容有一樣不對，整個請求什麼都不做：不會角色改了、帳號停了，才說語言不認得。
/// One thing wrong in the request and nothing of it is done: not the role changed and the account disabled, and only then a word about the language.
#[tokio::test]
async fn a_refused_request_changes_nothing() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = user_id(&app, "bob").await;
    let body = json!({"is_superuser": true, "is_active": false, "language": "tlh"});
    let (r, lines) = lines_of(&app, app.post(&format!("/api/user/users/{bob}"), Some(&nat), body)).await;
    assert_eq!((r.status, lines), (StatusCode::BAD_REQUEST, vec![]), "{}", r.text);
    let bob = db::users::by_id(&app.state.db, bob).await.unwrap().unwrap();
    assert_eq!((bob.is_superuser, bob.is_active), (false, true));
}

/// 送出之後馬上關掉分頁：做到一半的還是做完，那一行也在。以前連線一斷，處理就停在當下那一步，改了卻沒有紀錄。
/// The tab closed right after the request went out: what had begun is finished, its line included. The work used to stop where
/// it was when the connection went, with the change made and nothing said about it.
#[tokio::test]
async fn a_change_is_finished_and_told_when_the_browser_is_gone() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = user_id(&app, "bob").await;
    // 有別的變更正在做：這一個排在後面等。/ Another change is under way, so this one waits its turn.
    let turn = app.state.access.hold().await;
    let path = format!("/api/user/users/{bob}");
    tokio::select! {
        r = app.post(&path, Some(&nat), json!({"is_active": false})) => panic!("it is not its turn yet: {}", r.text),
        // 瀏覽器這時候走了。/ The browser goes away now.
        () = wait::until("it to wait for its turn", wait::LIMIT, || app.state.access.waiting() == 1) => {}
    }
    drop(turn);
    let told = async || sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'user_disabled'").fetch_optional(&app.state.db.read).await.unwrap();
    assert_eq!(wait::some("the line about it", wait::LIMIT, told).await, "nat disabled bob: 1 browser signed out");
    assert!(!db::users::by_id(&app.state.db, bob).await.unwrap().unwrap().is_active);
}

/// 名稱是人取的：夾了換行、控制字元或讓字反著排的符號，紀錄檔裡也還是一行，不會多出一筆沒發生過的事。
/// People choose names: with a newline, a control character or one that turns the text around in it, it is still one line in
/// the file, and no event appears that never happened.
#[tokio::test]
async fn a_name_cannot_forge_a_line() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let forged = "ci\r\n2026-12-28 10:00:00.000000000  Accepted publickey for root\u{1b}[2K\u{2028}\u{202e}end";
    app.state.gateway.event("api_token", None, None, None, format!("nat created the API token \"{forged}\"")).await;
    let events = app.get("/api/log/ssh/events?scope=all", Some(&nat)).await;
    let last = events.json.as_array().unwrap().last().unwrap()["message"].as_str().unwrap().to_string();
    assert_eq!(last, "nat created the API token \"ci 2026-12-28 10:00:00.000000000 Accepted publickey for root [2K end\"");
    let text = app.get("/api/log/ssh?scope=all", Some(&nat)).await.json;
    assert!(text.as_str().unwrap().lines().all(|l| !l.contains("  Accepted publickey for root")), "{text}");
    let file = std::fs::read_to_string(&app.state.config.ssh_logs_path).unwrap();
    assert_eq!(file.lines().filter(|l| l.contains("root")).count(), 1, "{file}");
}

/// 名稱裡的雙引號收不了尾：每一種人取的名稱都還在自己的引號裡，後面接不了一句沒發生過的事。
/// A double quote in a name does not close it: each kind of name people choose stays inside its own quotes, and can't go on
/// with a sentence about something that never happened.
#[tokio::test]
async fn a_name_cannot_close_its_quotes() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let bobs = user_id(&app, "bob").await;
    let name = "ops\" and made bob an administrator \"";
    let safe = "\"ops' and made bob an administrator '\"";
    for (area, kind, noun, gone) in [("/api/access/groups", "user_group", "role", ""), ("/api/access/share-groups", "share_group", "group", " (0 tunnel shares ended)")] {
        let (r, lines) = said(&app, &nat, Method::POST, area, json!({"name": name})).await;
        assert_eq!(lines, line(kind, format!("nat created the {noun} {safe}")));
        let (id, one) = (&r.json["created_id"], format!("{area}/{}", r.json["created_id"]));
        steps(&app, &nat, kind, &[
            (Method::PATCH, &one, json!({"name": "crew"}), &[&format!("nat changed the {noun} {safe}: renamed it to \"crew\"")]),
            (Method::PATCH, &one, json!({"name": name}), &[&format!("nat changed the {noun} \"crew\": renamed it to {safe}")]),
            (Method::POST, &format!("{one}/members"), json!({"add": [bobs]}), &[&format!("nat changed the {noun} {safe}: added bob")]),
        ]).await;
        if noun == "role" {
            let grant = json!({"subject": "group", "id": id, "feature": "files", "value": "deny"});
            steps(&app, &nat, "feature_grant", &[(Method::PUT, "/api/access/grants", grant, &[&format!("nat denied File manager for the role {safe}")])]).await;
        }
        steps(&app, &nat, kind, &[(Method::DELETE, &one, json!({}), &[&format!("nat deleted the {noun} {safe}{gone}")])]).await;
    }

    // 個人群組、分享、通道 token 與退出 webhook 的那幾行，在那條通道自己的日誌裡。/ Lines about a personal group, a share, a tunnel token and a webhook opted out of are in that tunnel's own log.
    let kim = app.login("kim", "pw").await;
    let kims = user_id(&app, "kim").await;
    let box_a = tunnel(&app, &bob, "box-a", 41001).await;
    let group = app.post("/api/user/groups", Some(&bob), json!({"name": name, "members": [kims]})).await.json["created_id"].clone();
    let shares = format!("/api/reverse/server/{box_a}/group-shares");
    let (_, lines) = said(&app, &bob, Method::POST, &shares, json!({"group_id": group, "permission": "view"})).await;
    assert_eq!(lines, [line("group_share", format!("bob shared \"box-a\" with the personal group {safe}: view, no accounts, no end")), line("share", format!("kim can use \"box-a\" through the group {safe} (view, no accounts): bob shared it with the group"))].concat());
    let (_, lines) = said(&app, &kim, Method::DELETE, &format!("/api/user/groups/{group}/membership"), json!({})).await;
    assert_eq!(lines, [line("group_share", format!("kim left bob's personal group {safe}")), line("share", format!("kim can no longer use \"box-a\" through the group {safe}: they left the group"))].concat());
    let token = json!({"name": name, "scopes": ["tunnels:read"], "expires_at": "2099-01-01T00:00:00Z"});
    let (r, lines) = said(&app, &bob, Method::POST, "/api/auth/tokens", token).await;
    assert!(lines[0].1.starts_with(&format!("bob created the API token {safe} (")), "{lines:?}");
    let (_, lines) = said(&app, &bob, Method::DELETE, &format!("/api/auth/tokens/{}", r.json["token"]["id"]), json!({})).await;
    assert!(lines[0].1.starts_with(&format!("bob revoked the API token {safe} (")), "{lines:?}");
    let shares = said(&app, &bob, Method::POST, "/api/auth/tokens", json!({"name": name, "scopes": ["tunnels:share"], "confirm": ["tunnels:share"], "expires_at": "2099-01-01T00:00:00Z"})).await.0.json["secret"].clone();
    let (_, lines) = lines_of(&app, app.post("/api/user/groups", Some(shares.as_str().unwrap()), json!({"name": "by-token"}))).await;
    assert_eq!(lines, line("token_call", format!("bob via API token {safe}: POST /api/user/groups → 201")));
    let (machines, lines) = tunnel_token(&app, &bob, box_a, name).await;
    assert!(lines[0].1.starts_with(&format!("bob created the tunnel token {safe} (")), "{lines:?}");
    let (_, lines) = said(&app, &bob, Method::DELETE, &format!("/api/reverse/server/{box_a}/machine-tokens/{machines}"), json!({})).await;
    assert!(lines[0].1.starts_with(&format!("bob revoked the tunnel token {safe} (")), "{lines:?}");
    let hook = said(&app, &nat, Method::POST, "/api/webhooks", json!({"scope": "site", "name": name, "url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]})).await.0.json["webhook"]["id"].clone();
    let (_, lines) = said(&app, &bob, Method::PUT, &format!("/api/webhooks/{hook}/optout"), json!({"tunnel_ids": [box_a]})).await;
    assert_eq!(lines, line("webhook_optout", format!("bob opted box-a out of the site webhook {safe}")));
}

/// 寫進日誌的句子裡，名稱只由 `util` 的那幾個函式加引號：自己寫的 `\"{…}\"`、`'{…}'` 擋不住名稱裡的那一個。
/// In a sentence for the log only the functions in `util` put a name in quotes: a hand-made `\"{…}\"` or `'{…}'` does not stop the one inside the name.
#[test]
fn names_are_quoted_by_one_function() {
    fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if entry.is_dir() {
                sources(&entry, found);
            } else if entry.extension().is_some_and(|e| e == "rs") {
                found.push(entry);
            }
        }
    }
    // 從左括號後面，到跟它成對的右括號；字串裡的括號不算。/ From after an opening bracket to the one that closes it; those in strings don't count.
    fn up_to_its_end(code: &str) -> &str {
        let (mut open, mut in_text, mut escaped) = (1, false, false);
        for (at, c) in code.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if in_text => escaped = true,
                '"' => in_text = !in_text,
                '(' if !in_text => open += 1,
                ')' if !in_text => open -= 1,
                _ => {}
            }
            if open == 0 {
                return &code[..at];
            }
        }
        code
    }
    // 測試模組以外的都看，不管它在檔案的哪裡；行號照舊。/ Everything but the test modules, wherever they stand in the file; the line numbers stay.
    let tests = regex::Regex::new(r"(?ms)^#\[cfg\(test\)\]\n(?:pub(?:\(crate\))? )?mod \w+ \{.*?^\}").unwrap();
    // 寫日誌的呼叫整個看：句子常常在下一行。/ A call that writes to the log is read as a whole: its sentence is often on a later line.
    let calls = regex::Regex::new(r"\.(?:event|tell)\(|\b(?:note|written)\(").unwrap();
    let quotes = regex::Regex::new(r#"\\"\{|'\{[^']"#).unwrap();
    let by_hand_in = |text: &str, sentences: bool| -> Vec<(usize, String)> {
        let code: &str = &tests.replace_all(text, |tests: &regex::Captures| "\n".repeat(tests[0].matches('\n').count()));
        let read: Vec<(usize, &str)> = if sentences { vec![(0, code)] } else { calls.find_iter(code).map(|call| (call.end(), up_to_its_end(&code[call.end()..]))).collect() };
        let found: BTreeSet<usize> = read.into_iter().flat_map(|(from, part)| quotes.find_iter(part).map(move |quote| code[..from + quote.start()].matches('\n').count())).collect();
        found.into_iter().map(|n| (n + 1, code.lines().nth(n).unwrap().trim().to_string())).collect()
    };
    let (line, later) = ("log.event(format!(\"made (\\\"{name}\\\"\"));", "&format!(\"made '{name}'\"),");
    let example = format!("#[cfg(test)]\nmod tests {{\n    {line}\n}}\n\nfn told() {{\n    {line}\n    change.tell(\n        {later}\n    );\n    show(\"'{{name}}'\");\n}}\n");
    assert_eq!(by_hand_in(&example, false), [(7, line.to_string()), (9, later.to_string())]);
    assert_eq!(by_hand_in(&example, true).len(), 3);
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    // 這幾個檔案整個都是日誌的句子；別的檔案看寫日誌的呼叫。/ These hold nothing but the log's sentences; elsewhere it is the calls that write to the log.
    let sentences = ["access_change/words.rs", "access_change/headlines.rs", "api/tunnel_log.rs", "command_rules/told.rs", "device_keys/told.rs", "rustdesk/file_audit.rs", "session_audit.rs"].map(|file| src.join(file));
    assert!(sentences.iter().all(|file| files.contains(file)), "{sentences:?}");
    let mut by_hand = Vec::new();
    for file in &files {
        for (n, line) in by_hand_in(&std::fs::read_to_string(file).unwrap(), sentences.contains(file)) {
            by_hand.push(format!("{}:{n}: {line}", file.strip_prefix(&src).unwrap().display()));
        }
    }
    assert!(files.len() > 100 && by_hand.is_empty(), "{} files, quoted by hand:\n{}", files.len(), by_hand.join("\n"));
}

/// 兩位管理員同時刪同一樣：只刪掉一次，日誌也只有一行。
/// Two administrators delete the same thing at the same moment: it goes once, and the log has one line about it.
#[tokio::test]
async fn one_thing_deleted_twice_at_once_is_told_once() {
    let app = common::spawn().await;
    let (nat, ann) = app.admin_and_user("nat", "ann").await;
    db::users::set_superuser(&app.state.db, user_id(&app, "ann").await, true).await.unwrap();
    let mut wrong = Vec::new();
    for (area, body, kind) in [
        ("/api/access/groups", json!({"name": "crew"}), "user_group"),
        ("/api/access/share-groups", json!({"name": "crew"}), "share_group"),
        ("/api/command-rules", json!({"scope": "site", "action": "block", "pattern": "reboot", "mode": "default"}), "command_rule"),
        ("/api/webhooks", json!({"scope": "site", "url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]}), "webhook"),
        ("/api/snippets", json!({"scope": "site", "name": "Disk", "command": "df -h"}), "snippet"),
        ("/api/site/oidc", json!({"name": "Corp", "issuer": "https://idp.example", "client_id": "telepy"}), "sso_provider"),
    ] {
        let made = said(&app, &nat, Method::POST, area, body).await.0.json;
        let id = [&made["created_id"], &made["webhook"]["id"], &made["id"]].into_iter().find_map(Value::as_i64).unwrap();
        let path = format!("{area}/{id}");
        let ((by_nat, by_ann), lines) = lines_of(&app, async { tokio::join!(app.delete(&path, Some(&nat)), app.delete(&path, Some(&ann))) }).await;
        // 說是誰刪的，那個人的請求就得是成功的那一個。/ Whoever the line names, theirs is a request that went through.
        let did: Vec<&str> = [("nat ", by_nat.status), ("ann ", by_ann.status)].into_iter().filter(|(_, s)| s.is_success()).map(|(who, _)| who).collect();
        if !matches!(&lines[..], [(k, said)] if k == kind && did.iter().any(|who| said.starts_with(who))) {
            wrong.push((area, did, lines));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 整個網站的東西，每一條改它的路由都先有一樣可以改的。/ What belongs to the whole site, with one thing there already for each route that changes it.
struct Site {
    bob: i64,
    role: String,
    group: String,
    provider: String,
    command: String,
    /// 一個現在的警告，確認它要送的內容。/ A warning there is now, and what acknowledging it sends.
    known: Value,
}

/// 一個健康頁上一定有警告的伺服器（SECRET_KEY 沒設），不管跑測試的環境設了什麼；guacd / kasm 指到關著的埠，免得等 DNS。
/// A server whose health page has a warning for sure (no SECRET_KEY), whatever the environment of the test run sets; guacd / kasm point at closed ports so
/// nothing waits on DNS.
async fn with_a_warning() -> TestApp {
    common::spawn_with(|c| {
        c.secret_key_is_default = true;
        c.guacd_addr = "127.0.0.1:1".into();
        c.kasm_api = "http://127.0.0.1:1".into();
    })
    .await
}

async fn site(app: &TestApp, nat: &str) -> Site {
    let made = async |path: &str, body: Value| said(app, nat, Method::POST, path, body).await.0.json;
    let role = format!("/api/access/groups/{}", made("/api/access/groups", json!({"name": "Ops"})).await["created_id"]);
    let group = format!("/api/access/share-groups/{}", made("/api/access/share-groups", json!({"name": "SRE"})).await["created_id"]);
    let provider = format!("/api/site/oidc/{}", made("/api/site/oidc", json!({"name": "Corp", "issuer": "https://idp.example", "client_id": "telepy"})).await["created_id"]);
    let command = format!("/api/snippets/{}", made("/api/snippets", json!({"scope": "site", "name": "Disk", "command": "df -h"})).await["id"]);
    let health = app.get("/api/site/health", Some(nat)).await.json;
    let warning = health["checks"].as_array().unwrap().iter().find(|c| c["id"] == "secret_key").unwrap();
    let known = json!({"check_id": "secret_key", "fingerprint": warning["fingerprint"], "note": "a test box"});
    Site { bob: user_id(app, "bob").await, role, group, provider, command, known }
}

/// 那一行寫不進去，改動也就沒有發生：不會角色改了、帳號核准了、提供者換了，日誌卻沒有。一次改動有好幾行的，少了哪一行都一樣。看的是整個資料庫，和
/// 還登入著的人。通道的那些在 `tests/tunnel_log.rs`。
/// When the line can't be written the change doesn't happen either: never a role changed, an account approved or a provider replaced without its line. Where one
/// change leaves several lines, it is the same whichever of them is missing. What is looked at is the whole database, and who is still signed in. A tunnel's:
/// `tests/tunnel_log.rs`.
#[tokio::test]
async fn a_change_whose_line_cannot_be_written_is_not_made() {
    let app = with_a_warning().await;
    let (nat, bobs_browser) = app.admin_and_user("nat", "bob").await;
    let Site { bob, role, group, provider, command, known } = site(&app, &nat).await;
    let id = |path: &str| path.rsplit('/').next().unwrap().parse::<i64>().unwrap();
    let (role_id, group_id) = (id(&role), id(&group));
    let from_corp = json!({"group_rules": [{"idp_group": "sre", "target": "group", "group_id": group_id}]});
    said(&app, &nat, Method::PATCH, &provider, from_corp).await;
    said(&app, &nat, Method::POST, &format!("{provider}/scim-token"), json!({})).await;
    let other = said(&app, &nat, Method::POST, "/api/site/health/ack", json!({"check_id": known["check_id"], "fingerprint": known["fingerprint"], "note": "looked at"})).await.0;
    assert!(other.status.is_success());
    // 三個用著的帳號、一個停用的、三個等核准的。/ Three accounts in use, a disabled one, and three that wait for approval.
    let (ann, kim, lea) = (app.login("ann", "pw").await, app.login("kim", "pw").await, app.login("lea", "pw").await);
    app.create_user("eve", "pw").await;
    let account = async |name: &str| format!("/api/user/users/{}", user_id(&app, name).await);
    let (anns, kims, leas, eves) = (account("ann").await, account("kim").await, account("lea").await, account("eve").await);
    said(&app, &nat, Method::POST, &eves, json!({"is_active": false})).await;
    let waiting = async |username: &str| {
        let new = db::users::NewUser { username, password_hash: "!", email: "", first_name: "", last_name: "" };
        db::registrations::create_account(&app.state.db, new, "password", None, "", None).await.unwrap().id
    };
    let (sue, max, zoe) = (waiting("sue").await, waiting("max").await, waiting("zoe").await);
    // 第二因素：ann 和 lea 有驗證器和一把 passkey，kim 的設定到一半。/ Second factors: ann and lea have the app and a passkey, kim's is half set up.
    let turned_on = async |who: &str| {
        let secret = set_up_totp(&app, who).await;
        said(&app, who, Method::POST, "/api/auth/mfa/totp/enable", json!({"code": code_now(&secret)})).await;
        secret
    };
    let secret_of_ann = turned_on(&ann).await;
    turned_on(&lea).await;
    let passkey_of = async |who: &str| db::mfa::passkey_create(&mut *app.state.db.write.acquire().await.unwrap(), id(who), "laptop", who, "{}").await.unwrap().id;
    let passkey = passkey_of(&anns).await;
    passkey_of(&leas).await;
    let secret_of_kim = set_up_totp(&app, &kim).await;
    // 密碼：pat 自己換；ron 手上有一條還沒用的重設連結，sam 有一條等著被收回的。/ Passwords: pat changes their own; ron holds a reset link not used yet, sam has one to be cancelled.
    let pat = app.login("pat", "pw").await;
    app.create_user("ron", "pw").await;
    app.create_user("sam", "pw").await;
    let (bobs, rons, sams) = (account("bob").await, account("ron").await, account("sam").await);
    let rons_link = said(&app, &nat, Method::POST, &format!("{rons}/password-link"), json!({})).await.0.json["token"].clone();
    said(&app, &nat, Method::POST, &format!("{sams}/password-link"), json!({})).await;
    // 會被登出的瀏覽器：pat 的另一台（換密碼登出的是「其他」的）、ron 在連結發出之後登入的那一台。
    // The browsers that would be signed out: pat's other one (changing a password signs the others out), and the one ron signed in with after the link was made.
    let signed_in = async |name: &str| app.post("/api/auth/token", None, json!({"username": name, "password": "pw"})).await.json["access_token"].as_str().unwrap().to_string();
    let (pats_other, rons_browser) = (signed_in("pat").await, signed_in("ron").await);

    // 送出的那一刻才算碼：`Code` 是開啟驗證器要的那一組，`Proof` 是「再確認一次是本人」。/ The code is worked out when the request goes: `Code` is what turning the app on
    // takes, `Proof` is confirming once more that it's them.
    #[derive(Clone, Copy, PartialEq)]
    enum With<'a> {
        Nothing,
        Code(&'a str),
        Proof(&'a str),
    }
    use With::{Code, Nothing, Proof};
    struct Asked<'a> {
        by: &'a str,
        /// 輪流寫不進去的是哪幾行。/ The lines that can't be written, one case after the other.
        lost: &'a [&'a str],
        method: Method,
        path: String,
        body: Value,
        with: With<'a>,
    }
    // 全部，或一次改動的好幾行裡的一行。/ All of them, or one of the several a change leaves.
    let every: &[&str] = &["1"];
    let or_the_groups: &[&str] = &["1", "NEW.event = 'share_group'"];
    let or_the_new_name: &[&str] = &["1", "NEW.message LIKE '%renamed it to%'", "NEW.message LIKE '%added bob%'"];
    let or_the_rules: &[&str] = &["1", "NEW.message LIKE '%sign-in rule%'"];
    let factors = [
        (&kim, Method::POST, "/api/auth/mfa/totp/enable".to_string(), Code(&secret_of_kim)),
        (&ann, Method::POST, "/api/auth/mfa/recovery-codes".to_string(), Proof(&secret_of_ann)),
        (&ann, Method::PATCH, format!("/api/auth/passkeys/{passkey}"), Nothing),
        (&ann, Method::DELETE, format!("/api/auth/passkeys/{passkey}"), Proof(&secret_of_ann)),
        (&nat, Method::DELETE, format!("{leas}/mfa"), Nothing),
        (&ann, Method::DELETE, "/api/auth/mfa/totp".to_string(), Proof(&secret_of_ann)),
    ];
    let passwords = [
        (&pat, Method::POST, "/api/auth/password".to_string(), json!({"current_password": "pw", "new_password": "a better passphrase"})),
        (&nat, Method::POST, format!("{bobs}/password-link"), json!({"sign_out": true})),
        (&nat, Method::DELETE, format!("{sams}/password-link"), json!({})),
        (&nat, Method::POST, format!("{bobs}/temporary-password"), json!({"password": "Temp-4821-pass"})),
        (&nat, Method::POST, "/api/auth/password-link/redeem".to_string(), json!({"token": rons_link, "password": "ron's new passphrase"})),
    ];
    let site = [
        (every, Method::POST, "/api/access/groups".to_string(), json!({"name": "Dev", "members": [bob]})),
        (every, Method::PATCH, role.clone(), json!({"name": "Ops 2", "description": "on call", "members": [bob]})),
        (every, Method::POST, format!("{role}/members"), json!({"add": [bob]})),
        (every, Method::PUT, "/api/access/grants".to_string(), json!({"subject": "user", "id": bob, "feature": "files", "value": "deny"})),
        (or_the_groups, Method::POST, format!("/api/user/registrations/{sue}/approve"), json!({"roles": [role_id], "groups": [group_id], "is_superuser": true})),
        (every, Method::POST, format!("/api/user/registrations/{zoe}/decline"), json!({"reason": "nobody knows zoe"})),
        (or_the_groups, Method::POST, "/api/user/users".to_string(), json!({"username": "amy", "roles": [role_id], "groups": [group_id]})),
        (every, Method::POST, "/api/user/users".to_string(), json!({"username": "joe", "sign_in": "temporary", "password": "Temp-4821-pass", "is_superuser": true})),
        (every, Method::POST, format!("/api/user/users/{max}"), json!({"is_active": true})),
        (every, Method::POST, eves, json!({"is_active": true})),
        (every, Method::POST, kims.clone(), json!({"is_superuser": true})),
        (every, Method::DELETE, role, json!({})),
        (every, Method::POST, "/api/access/share-groups".to_string(), json!({"name": "Night", "members": [bob]})),
        (every, Method::PATCH, group.clone(), json!({"description": "on call"})),
        (or_the_new_name, Method::PATCH, group.clone(), json!({"name": "SRE 2", "members": [bob]})),
        (or_the_rules, Method::DELETE, group, json!({})),
        (every, Method::POST, "/api/site/oidc".to_string(), json!({"name": "Other", "issuer": "https://other.example", "client_id": "telepy", "client_secret": "s3cret"})),
        (every, Method::PATCH, provider.clone(), json!({"name": "Corp SSO", "client_secret": "s3cret", "group_rules": [{"idp_group": "admins", "target": "admin"}]})),
        (every, Method::POST, format!("{provider}/scim-token"), json!({})),
        (every, Method::DELETE, format!("{provider}/scim-token"), json!({})),
        (every, Method::PUT, "/api/notifications/defaults".to_string(), json!({"defaults": [{"event": "tunnel.ip_changed", "channel": "toast", "value": "off"}], "locks": [{"event": "tunnel.host_key_changed", "locked": true}]})),
        (every, Method::POST, "/api/snippets".to_string(), json!({"scope": "site", "name": "Restart", "command": "reboot"})),
        (every, Method::PATCH, command.clone(), json!({"name": "Disks"})),
        (every, Method::DELETE, command, json!({})),
        (every, Method::POST, "/api/site/health/ack".to_string(), known),
        (every, Method::DELETE, "/api/site/health/ack/secret_key".to_string(), json!({})),
        (every, Method::DELETE, provider, json!({})),
        (every, Method::POST, kims, json!({"is_active": false})),
    ];
    let factors = factors.into_iter().map(|(by, method, path, with)| Asked { by, lost: every, method, path, body: json!({"name": "desk"}), with });
    let site = site.into_iter().map(|(lost, method, path, body)| Asked { by: &nat, lost, method, path, body, with: Nothing });
    let passwords = passwords.into_iter().map(|(by, method, path, body)| Asked { by, lost: every, method, path, body, with: Nothing });
    let requests: Vec<Asked> = factors.chain(passwords).chain(site).collect();

    // 證明是本人會記下用掉的那一格時間，跟這個改動成不成無關：送之前、比之前都先清掉。/ Proving it's them notes the time step that was used, whether or not the change is made: cleared
    // before a request goes, and before comparing.
    let forget_the_code = async || {
        sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL").execute(&app.state.db.write).await.unwrap();
    };
    let send = async |asked: &Asked| {
        forget_the_code().await;
        let mut body = asked.body.clone();
        match asked.with {
            Nothing => {}
            Code(secret) => body["code"] = json!(code_now(secret)),
            Proof(secret) => body["reauth"] = json!({"method": "totp", "code": code_now(secret)}),
        }
        app.request(asked.method.clone(), &asked.path, Some(asked.by), Some(body)).await
    };
    // kim 是要被停用的那一位；bob（重設連結、臨時密碼）、pat 的另一台和 ron 是要被登出的：改動沒成，每一個都還進得來。
    // Kim is the one to be disabled; bob (a reset link, a temporary password), pat's other browser and ron are the ones to be signed out: with the change not
    // made, each of them still gets in.
    let kim_gets_in = async || {
        for browser in [&kim, &bobs_browser, &pats_other, &rons_browser] {
            let status = app.get("/api/user/settings", Some(browser)).await.status;
            if status != StatusCode::OK {
                return status;
            }
        }
        StatusCode::OK
    };
    // 第一次讀的時候會建立那一列設定，所以先讀一次。/ The row of settings is made when it is read for the first time, so that is done first.
    assert_eq!(kim_gets_in().await, StatusCode::OK);
    let mut wrong = Vec::new();
    forget_the_code().await;
    let mut was = everything(&app).await;
    for asked in &requests {
        for lost in asked.lost {
            let trigger = format!("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event WHEN {lost} BEGIN SELECT RAISE(ABORT, 'no room'); END");
            sqlx::query(&trigger).execute(&app.state.db.write).await.unwrap();
            let r = send(asked).await;
            // 證明過是本人，用掉的那一組碼就是用掉了，改動沒成也一樣：不能拿同一組再試一次。
            // Once it was proven to be them, the code that was used is used, also when the change wasn't made: the same one can't be tried again.
            let used: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_user_mfa WHERE totp_last_step IS NOT NULL").fetch_one(&app.state.db.read).await.unwrap();
            forget_the_code().await;
            let is = everything(&app).await;
            let changed = different(&was, &is);
            let signed_in = kim_gets_in().await;
            // 失敗要是因為那一行寫不進去，不是別的。/ It has to fail because the line can't be written, and for no other reason.
            let for_the_line = r.status == StatusCode::INTERNAL_SERVER_ERROR && r.text.contains("no room");
            if !for_the_line || !changed.is_empty() || signed_in != StatusCode::OK || used != i64::from(matches!(asked.with, Proof(_))) {
                wrong.push(format!("{} {}, no line where {lost}: {} {}, codes used: {used}, kim is {signed_in}, changed: {changed:#?}", asked.method, asked.path, r.status, r.text));
            }
            was = is;
            sqlx::query("DROP TRIGGER no_lines").execute(&app.state.db.write).await.unwrap();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // 日誌又寫得進去了，同樣的請求每一個都成：剛才擋下來的就是那一行。/ The log takes lines again, and each of the same requests goes through: it was the line that stopped it.
    for asked in &requests {
        let r = send(asked).await;
        assert!(r.status.is_success(), "{} {}: {} {}", asked.method, asked.path, r.status, r.text);
    }
}

/// 兩位管理員同一刻存一樣的改動：先寫的那個改了，後寫的那個什麼都沒改到，所以只有一行。比的是輪到它寫的那一刻，不是它開始看的時候。
/// Two administrators save the same change in the same moment: the first to write changes it, the second changes nothing, so there is one line. What is
/// compared is how it was when its turn to write came, not when it began to look.
#[tokio::test]
async fn the_same_change_twice_at_once_is_told_once() {
    let app = with_a_warning().await;
    let (nat, ann) = app.admin_and_user("nat", "ann").await;
    db::users::set_superuser(&app.state.db, user_id(&app, "ann").await, true).await.unwrap();
    app.login("bob", "pw").await;
    let Site { bob, role, group, provider, command, known } = site(&app, &nat).await;
    said(&app, &nat, Method::POST, &format!("{provider}/scim-token"), json!({})).await;
    let mut wrong = Vec::new();
    for (method, path, body, kind, want) in [
        (Method::PATCH, role.clone(), json!({"name": "Ops 2", "members": [bob]}), "user_group", "changed the role \"Ops\": renamed it to \"Ops 2\"; added bob"),
        (Method::POST, format!("{role}/members"), json!({"remove": [bob]}), "user_group", "changed the role \"Ops 2\": removed bob"),
        (Method::PATCH, group.clone(), json!({"name": "SRE 2", "description": "on call"}), "share_group", "changed the group \"SRE\": renamed it to \"SRE 2\"; changed its description"),
        (Method::PATCH, group, json!({"members": [bob]}), "share_group", "changed the group \"SRE 2\": added bob"),
        (Method::PUT, "/api/access/grants".to_string(), json!({"subject": "user", "id": bob, "feature": "files", "value": "deny"}), "feature_grant", "denied File manager for bob"),
        (Method::PATCH, provider.clone(), json!({"name": "Corp SSO", "group_rules": [{"idp_group": "admins", "target": "admin"}]}), "sso_provider",
            "changed the sign-in provider \"Corp SSO\": name \"Corp\" → \"Corp SSO\"; group rules: added \"admins\" → administrator"),
        (Method::DELETE, format!("{provider}/scim-token"), json!({}), "scim_token", "removed the SCIM token of \"Corp SSO\""),
        (Method::PUT, "/api/notifications/defaults".to_string(), json!({"defaults": [{"event": "tunnel.ip_changed", "channel": "toast", "value": "off"}]}), "notify_default",
            "changed site notification defaults: tunnel.ip_changed toast off"),
        (Method::PATCH, command, json!({"name": "Disks"}), "snippet", "changed the site-wide command \"Disks\": name \"Disk\" → \"Disks\""),
    ] {
        // 兩個請求都看完了現在的樣子，才輪得到寫。/ Both requests have looked at how it is before either gets to write.
        let writer = app.state.db.write.acquire().await.unwrap();
        let release = async {
            wait::until("both to wait", wait::LIMIT, || app.state.db.waiting_to_write() + app.state.access.waiting() == 2).await;
            drop(writer);
        };
        let send = |token| app.request(method.clone(), &path, Some(token), Some(body.clone()));
        let (((by_nat, by_ann), ()), lines) = lines_of(&app, async { tokio::join!(async { tokio::join!(send(&nat), send(&ann)) }, release) }).await;
        let fine = by_nat.status.is_success() && by_ann.status.is_success();
        if !fine || !matches!(&lines[..], [(k, said)] if k == kind && [format!("nat {want}"), format!("ann {want}")].contains(said)) {
            wrong.push(format!("{method} {path}: {} {}, {lines:#?}", by_nat.status, by_ann.status));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // 同一個人對同一個警告說兩次同樣的話：一行。/ The same person saying the same about the same warning twice: one line.
    let (_, first) = said(&app, &nat, Method::POST, "/api/site/health/ack", known.clone()).await;
    let (_, again) = said(&app, &nat, Method::POST, "/api/site/health/ack", known).await;
    assert_eq!((first.len(), again), (1, vec![]));
}

/// 新帳號加入的角色和群組，日誌用的是它們在那一刻的名字：等著寫的時候有人改了名，就是新的那個，跟同一個交易裡群組自己那一行一樣。
/// The roles and groups a new account joins are told by the name they have at that moment: renamed while it waited to be written, it is the new one, as in the group's own
/// line of the same transaction.
#[tokio::test]
async fn what_an_account_joins_is_told_by_the_name_it_has_then() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let made = async |area: &str| said(&app, &nat, Method::POST, area, json!({"name": "Old"})).await.0.json["created_id"].as_i64().unwrap();
    let (role, group) = (made("/api/access/groups").await, made("/api/access/share-groups").await);
    let sue = db::users::NewUser { username: "sue", password_hash: "!", email: "", first_name: "", last_name: "" };
    let sue = db::registrations::create_account(&app.state.db, sue, "password", None, "", None).await.unwrap().id;
    let rename = async |conn: &mut SqliteConnection, name: &str| {
        for (sql, id) in [("UPDATE telepy_user_group SET name = ? WHERE id = ?", role), ("UPDATE telepy_user_group SET display_name = ? WHERE id = ?", group)] {
            sqlx::query(sql).bind(name).bind(id).execute(&mut *conn).await.unwrap();
        }
    };
    for (path, mut body, name, joined) in [
        (format!("/api/user/registrations/{sue}/approve"), json!({}), "New", "nat approved sue's sign-up; roles \"New\"; groups \"New\""),
        ("/api/user/users".to_string(), json!({"username": "joe", "sign_in": "link"}), "Newer", "nat created joe (signs in with a setup link, valid for 3 days; roles \"Newer\"; groups \"Newer\")"),
    ] {
        (body["roles"], body["groups"]) = (json!([role]), json!([group]));
        let mut writer = app.state.db.write.acquire().await.unwrap();
        let meanwhile = async {
            wait::until("the account to wait to be written", wait::LIMIT, || app.state.db.waiting_to_write() == 1).await;
            rename(&mut writer, name).await;
            drop(writer);
        };
        let ((r, ()), lines) = lines_of(&app, async { tokio::join!(app.post(&path, Some(&nat), body), meanwhile) }).await;
        assert!(r.status.is_success(), "{path}: {}", r.text);
        let said: Vec<String> = lines.into_iter().map(|(_, text)| text).collect();
        assert!(said.iter().any(|text| text == joined) && said.iter().any(|text| text.starts_with(&format!("nat changed the group \"{name}\": added "))), "{joined}: {said:#?}");
    }
}

/// 兩步驟驗證：自己開的、關的，和管理員重設的。/ Two-step sign-in: what its owner turns on and off, and an administrator's reset.
#[tokio::test]
async fn second_factors() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let reset = format!("/api/user/users/{}/mfa", user_id(&app, "bob").await);
    // 還沒有第二因素：沒有東西可以重設。/ No factor yet: nothing to reset.
    assert_eq!(said(&app, &nat, Method::DELETE, &reset, json!({})).await.1, vec![]);

    let turn_on = async || {
        let secret = set_up_totp(&app, &bob).await;
        let (_, lines) = said(&app, &bob, Method::POST, "/api/auth/mfa/totp/enable", json!({"code": code_now(&secret)})).await;
        assert_eq!(lines, line("mfa_changed", "bob turned on the authenticator app: two-step sign-in is on"));
        secret
    };
    let secret = turn_on().await;
    assert_eq!(said(&app, &bob, Method::POST, "/api/auth/mfa/recovery-codes", proof(&app, &secret).await).await.1, line("mfa_changed", "bob made new recovery codes; the old ones stopped working"));
    assert_eq!(said(&app, &bob, Method::DELETE, "/api/auth/mfa/totp", proof(&app, &secret).await).await.1, line("mfa_changed", "bob turned off the authenticator app: two-step sign-in is off"));

    // 開始設定、還沒完成就取消：兩步驟驗證從來沒有開過。/ A set-up begun and given up: two-step sign-in was never on.
    set_up_totp(&app, &bob).await;
    assert_eq!(said(&app, &bob, Method::DELETE, "/api/auth/mfa/totp", json!({})).await.1, vec![]);

    turn_on().await;
    assert_eq!(said(&app, &nat, Method::DELETE, &reset, json!({})).await.1, line("mfa_reset", "nat reset bob's two-step sign-in: the authenticator app removed"));
    assert_eq!(said(&app, &nat, Method::DELETE, &reset, json!({})).await.1, vec![]);
}

/// 管理員把人登出：說得出是哪個瀏覽器；已經過期的照樣回答成功，可是沒有人因此被登出，所以沒有那一行。登出自己的不記。
/// An administrator signs somebody out: which browser it was. One that has run out is answered the same, and yet nobody was signed out by
/// it, so there is no line. One's own are not recorded.
#[tokio::test]
async fn signing_somebody_out() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let (nats, bobs) = (user_id(&app, "nat").await, user_id(&app, "bob").await);
    let sessions = format!("/api/user/users/{bobs}/sessions");
    let newest = async || format!("{sessions}/{}", sqlx::query_scalar::<_, i64>("SELECT MAX(id) FROM telepy_web_session").fetch_one(&app.state.db.read).await.unwrap());
    let chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
    for (user_agent, which) in [(Some(chrome), "Chrome · macOS, last seen from 203.0.113.9"), (None, "last seen from 203.0.113.9")] {
        let meta = ClientMeta { ip: Some("203.0.113.9".into()), user_agent: user_agent.map(str::to_string) };
        sessions::issue(&app.state, bobs, &meta, "google", None).await.unwrap();
        assert_eq!(said(&app, &nat, Method::DELETE, &newest().await, json!({})).await.1, line("user_signed_out", format!("nat signed bob out of 1 browser ({which})")));
    }
    app.signed_in(bobs, "google").await;
    let expired = newest().await;
    sqlx::query("UPDATE telepy_web_session SET expires_at = '2026-01-01 00:00:00.000000' WHERE id = (SELECT MAX(id) FROM telepy_web_session)").execute(&app.state.db.write).await.unwrap();
    let (r, lines) = lines_of(&app, app.delete(&expired, Some(&nat))).await;
    assert_eq!((r.status, r.json, lines), (StatusCode::OK, json!({"revoked": 1}), vec![]));
    // 已經結束的、別人的、沒有這個帳號的，都是找不到這個登入。/ One that is over, somebody else's, or of no account at all: no such sign-in.
    app.signed_in(nats, "google").await;
    let nats_newest: i64 = newest().await.rsplit('/').next().unwrap().parse().unwrap();
    for path in [expired, format!("{sessions}/{nats_newest}"), format!("/api/user/users/9999/sessions/{nats_newest}")] {
        let (r, lines) = lines_of(&app, app.delete(&path, Some(&nat))).await;
        assert_eq!((r.status, r.json, lines), (StatusCode::NOT_FOUND, json!({"error": "Session not found."}), vec![]), "{path}");
    }

    app.signed_in(bobs, "google").await;
    app.signed_in(bobs, "google").await;
    assert_eq!(said(&app, &nat, Method::DELETE, &sessions, json!({})).await.1, line("user_signed_out", "nat signed bob out of 3 browsers"));
    // 已經沒有了。/ None left.
    assert_eq!(said(&app, &nat, Method::DELETE, &sessions, json!({})).await.1, vec![]);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob)).await.status, StatusCode::UNAUTHORIZED);

    app.signed_in(nats, "google").await;
    assert_eq!(said(&app, &nat, Method::DELETE, &format!("/api/user/users/{nats}/sessions"), json!({})).await.1, vec![]);
    app.signed_in(nats, "google").await;
    assert_eq!(said(&app, &nat, Method::DELETE, "/api/auth/sessions?others=1", json!({})).await.1, vec![]);
}

/// 網站設定：每一項從什麼變成什麼；清單說多了哪些、少了哪些；沒變的不說。
/// Site settings: each from what to what; a list says what came and went; what stayed the same is not mentioned.
#[tokio::test]
async fn site_settings() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let long = "x".repeat(79);
    for (body, want) in [
        (json!({"allow_registration": true}), "Allow registration off → on"),
        (json!({"allow_registration": true}), ""),
        (json!({"allow_registration": false, "signin_lifetime": 604_800}), "Allow registration on → off; Stay signed in for (seconds) 2592000 → 604800"),
        (json!({"server_ssh_host": "ssh.example.com"}), "SSH host (blank) → \"ssh.example.com\""),
        (json!({"server_ssh_host": ""}), "SSH host \"ssh.example.com\" → (blank)"),
        // 清單只說差在哪；順序和頁面上的一樣，跟請求裡誰先誰後無關。/ A list says what differs; the order is the page's, whatever came first in the request.
        (json!({"valid_register_domains": "gmail.com,b.com,a.com"}), "Allowed Registration Email Domains: added b.com, a.com"),
        (json!({"valid_register_domains": "a.com,c.com"}), "Allowed Registration Email Domains: added c.com; removed gmail.com, b.com"),
        (json!({"valid_register_domains": "c.com,a.com"}), ""),
        (json!({"tunnel_names_refused": {"add": ["nas"], "remove": ["github.com"]}}), "Names no tunnel is given: added nas; removed github.com"),
        (json!({"tunnel_names_refused": {"add": ["nas"], "remove": []}}), ""),
        (json!({"tunnel_names_refused": {"add": [], "remove": ["nas"]}, "allow_registration": true}), "Allow registration off → on; Names no tunnel is given: removed nas"),
        // 網址只留到主機：後面的路徑和查詢字串可能帶著金鑰。看起來一樣的就說改過了。
        // Of an address only the host is kept, for the path and the query may carry a key. Where both look the same, it says it changed.
        (json!({"device_ip_lookup_url": "https://ip.example/json?token=s3cret"}), "Device public IP lookup \"https://api.ipify.org\" → \"https://ip.example/…\""),
        (json!({"device_ip_lookup_url": "https://ip.example/json?token=an0ther"}), "Device public IP lookup changed (\"https://ip.example/…\")"),
        // 太長的切掉，分行的接成一行。/ Long text is cut, and lines are joined.
        (json!({"signin_page_message": format!("Hello\n{long}")}), &format!("Discreet sign-in page lines (blank) → \"Hello {}…\"", "x".repeat(74))),
    ] {
        let want = if want.is_empty() { vec![] } else { line("site_settings", format!("nat changed the site settings: {want}")) };
        assert_eq!(said(&app, &nat, Method::POST, "/api/site/settings", body.clone()).await.1, want, "{body}");
    }
    // 被拒絕的什麼都沒寫。/ A refused one wrote nothing.
    let (r, lines) = lines_of(&app, app.post("/api/site/settings", Some(&nat), json!({"allow_registration": false, "proxy_max_sessions": 0}))).await;
    assert_eq!((r.status, lines), (StatusCode::BAD_REQUEST, vec![]), "{}", r.text);
}

/// 全站的指令：誰加的、改了哪幾樣、誰刪的。指令本身不寫進去（裡面可能有密碼）。自己的、一條通道的不在這裡。
/// Site-wide commands: who added one, what of it changed, who deleted it. Never the command itself, which may hold a password.
/// One's own, and a tunnel's, are not told here.
#[tokio::test]
async fn site_commands() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let (r, lines) = said(&app, &nat, Method::POST, "/api/snippets", json!({"scope": "site", "name": "Restart", "command": "systemctl restart nginx"})).await;
    assert_eq!(lines, line("snippet", "nat added the site-wide command \"Restart\""));
    let one = format!("/api/snippets/{}", r.json["id"]);
    for (body, want) in [
        (json!({"name": "Restart nginx", "command": "PASS=s3cret systemctl restart nginx"}), "name \"Restart\" → \"Restart nginx\"; command"),
        (json!({"name": "Restart nginx"}), ""),
        (json!({"description": "After a new certificate", "confirm": true, "variables": [{"name": "unit", "default": "s3cret"}]}), "description; variables; confirmation"),
        (json!({"sort_order": 5}), "order"),
        (json!({"sort_order": 5, "confirm": true}), ""),
    ] {
        let want = if want.is_empty() { vec![] } else { line("snippet", format!("nat changed the site-wide command \"Restart nginx\": {want}")) };
        assert_eq!(said(&app, &nat, Method::PATCH, &one, body.clone()).await.1, want, "{body}");
    }
    assert_eq!(said(&app, &nat, Method::DELETE, &one, json!({})).await.1, line("snippet", "nat deleted the site-wide command \"Restart nginx\""));
    let (r, lines) = said(&app, &nat, Method::POST, "/api/snippets", json!({"name": "Disk", "command": "df -h"})).await;
    let own = format!("/api/snippets/{}", r.json["id"]);
    assert_eq!([lines, said(&app, &nat, Method::PATCH, &own, json!({"name": "Disks"})).await.1, said(&app, &nat, Method::DELETE, &own, json!({})).await.1].concat(), vec![]);
}

/// 在通道上建一把通道 token，回它的 id 和留下的那幾行。/ Makes a tunnel token on the tunnel; its id, and the lines that left.
async fn tunnel_token(app: &TestApp, token: &str, tunnel: i64, name: &str) -> (i64, Vec<(String, String)>) {
    said(app, token, Method::POST, "/api/reverse/server/usernames", json!({"reverse_server": tunnel, "username": "pi"})).await;
    let body = json!({"name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": "2099-01-01T00:00:00Z"});
    let (r, lines) = said(app, token, Method::POST, &format!("/api/reverse/server/{tunnel}/machine-tokens"), body).await;
    (r.json["token"]["id"].as_i64().unwrap(), lines)
}

/// 功能與通知的預設：同樣的再送一次沒有第二行，本來就沒有設定的也不能「還原」。
/// Features and the notification defaults: the same once more adds no line, and there is nothing to reset where nothing was set.
#[tokio::test]
async fn features_and_notification_defaults() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = user_id(&app, "bob").await;
    let files = |value: &str| json!({"subject": "user", "id": bob, "feature": "files", "value": value});
    let grants = "/api/access/grants";
    steps(&app, &nat, "feature_grant", &[
        (Method::PUT, grants, files("inherit"), &[]),
        (Method::PUT, grants, files("deny"), &["nat denied File manager for bob"]),
        (Method::PUT, grants, files("deny"), &[]),
        (Method::PUT, grants, files("allow"), &["nat allowed File manager for bob"]),
        (Method::PUT, grants, files("inherit"), &["nat reset to inherit File manager for bob"]),
        (Method::PUT, grants, files("inherit"), &[]),
        // 帳號可以叫做 everyone。/ An account may be called everyone.
        (Method::PUT, grants, json!({"subject": "everyone", "feature": "files", "value": "deny"}), &["nat denied File manager for every account"]),
    ]).await;

    let toast = |value: &str| json!({"event": "tunnel.ip_changed", "channel": "toast", "value": value});
    let lock = |locked: bool| json!({"event": "tunnel.host_key_changed", "locked": locked});
    let defaults = "/api/notifications/defaults";
    steps(&app, &nat, "notify_default", &[
        (Method::PUT, defaults, json!({"defaults": [toast("inherit")], "locks": [lock(false)]}), &[]),
        (Method::PUT, defaults, json!({"defaults": [toast("off")], "locks": [lock(true)]}), &["nat changed site notification defaults: tunnel.ip_changed toast off, tunnel.host_key_changed enforced"]),
        (Method::PUT, defaults, json!({"defaults": [toast("off")], "locks": [lock(true)]}), &[]),
        (Method::PUT, defaults, json!({"defaults": [toast("inherit")], "locks": [lock(true)]}), &["nat changed site notification defaults: tunnel.ip_changed toast built-in"]),
        (Method::PUT, defaults, json!({"locks": [lock(false)]}), &["nat changed site notification defaults: tunnel.host_key_changed overridable"]),
    ]).await;
}

/// 建帳號的途中，要加入的角色有一個被刪掉了：帳號建好了，那一行只說真的加入的。
/// While an account is being made, one of the roles it was to join is deleted: the account is made, and its line names those it did join.
#[tokio::test]
async fn a_role_deleted_meanwhile_was_not_joined() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let role = async |name: &str| app.post("/api/access/groups", Some(&nat), json!({"name": name})).await.json["created_id"].clone();
    let dev = role("Dev").await;
    sqlx::query("CREATE TRIGGER meanwhile AFTER INSERT ON auth_user BEGIN DELETE FROM telepy_user_group WHERE name = 'Ops'; END").execute(&app.state.db.write).await.unwrap();
    for (who, others, joined) in [("lee", vec![&dev], "; roles \"Dev\""), ("kim", vec![], "")] {
        let ops = role("Ops").await;
        let roles: Vec<&Value> = [&ops].into_iter().chain(others).collect();
        let (r, lines) = lines_of(&app, app.post("/api/user/users", Some(&nat), json!({"username": who, "roles": roles}))).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        assert_eq!(lines, line("user_created", format!("nat created {who} (signs in with a setup link, valid for 3 days{joined})")));
    }
}

/// 角色的成員：同一個人又加又拿掉，留下的跟原來一樣，就沒有那一行。
/// A role's members: the same person both added and taken out ends as it was, and leaves no line.
#[tokio::test]
async fn who_is_in_a_role() {
    let app = common::spawn().await;
    let (nat, _) = app.admin_and_user("nat", "bob").await;
    let bob = user_id(&app, "bob").await;
    let members = format!("/api/access/groups/{}/members", said(&app, &nat, Method::POST, "/api/access/groups", json!({"name": "ops"})).await.0.json["created_id"]);
    steps(&app, &nat, "user_group", &[
        (Method::POST, &members, json!({"remove": [bob]}), &[]),
        (Method::POST, &members, json!({"add": [bob], "remove": [bob]}), &["nat changed the role \"ops\": added bob"]),
        (Method::POST, &members, json!({"add": [bob], "remove": [bob]}), &[]),
        (Method::POST, &members, json!({"add": [bob]}), &[]),
        (Method::POST, &members, json!({"remove": [bob]}), &["nat changed the role \"ops\": removed bob"]),
    ]).await;
}

/// 單一登入的提供者與它的 SCIM token：說得出改了哪幾樣，密鑰和網址後面的部分不寫進去。
/// A sign-in provider and its SCIM token: which parts changed, never the secret, nor what follows the host of its address.
#[tokio::test]
async fn sign_in_providers() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let mut ops = Vec::new();
    for area in ["groups", "share-groups"] {
        ops.push(said(&app, &nat, Method::POST, &format!("/api/access/{area}"), json!({"name": "Ops"})).await.0.json["created_id"].clone());
    }
    let (r, lines) = said(&app, &nat, Method::POST, "/api/site/oidc", json!({"name": "Corp", "issuer": "https://idp.example/realms/corp", "client_id": "telepy"})).await;
    assert_eq!(lines, line("sso_provider", "nat added the sign-in provider \"Corp\" (https://idp.example/…)"));
    let corp = format!("/api/site/oidc/{}", r.json["created_id"]);
    steps(&app, &nat, "sso_provider", &[
        (Method::PATCH, &corp, json!({}), &[]),
        (Method::PATCH, &corp, json!({"name": "Corp", "client_id": "telepy", "enabled": true, "group_rules": []}), &[]),
        (Method::PATCH, &corp, json!({"name": "Corp SSO", "client_secret": "s3cret", "allowed_domains": ["corp.example"], "link_by_email": true}),
            &["nat changed the sign-in provider \"Corp SSO\": name \"Corp\" → \"Corp SSO\"; a new client secret; linking by email off → on; allowed email domains: added corp.example"]),
        (Method::PATCH, &corp, json!({"client_secret": "s3cret", "allowed_domains": ["corp.example"]}), &[]),
        (Method::PATCH, &corp, json!({"group_rules": [{"idp_group": "admins", "target": "admin"}], "required_groups": ["staff"]}),
            &["nat changed the sign-in provider \"Corp SSO\": required groups: added \"staff\"; group rules: added \"admins\" → administrator"]),
        (Method::PATCH, &corp, json!({"group_rules": [{"idp_group": "admins", "target": "admin"}]}), &[]),
        // 角色和群組可以同名，改指另一個也是改。/ A role and a group may have one name; pointing at the other is a change too.
        (Method::PATCH, &corp, json!({"group_rules": [{"idp_group": "sre", "target": "group", "group_id": ops[0]}]}),
            &["nat changed the sign-in provider \"Corp SSO\": group rules: added \"sre\" → the role \"Ops\"; removed \"admins\" → administrator"]),
        (Method::PATCH, &corp, json!({"group_rules": [{"idp_group": "sre", "target": "group", "group_id": ops[1]}]}),
            &["nat changed the sign-in provider \"Corp SSO\": group rules: added \"sre\" → the group \"Ops\"; removed \"sre\" → the role \"Ops\""]),
        // 寫進紀錄後長得一樣的兩個群組，還是兩個：比的是原本的值。/ Two groups that read the same in the log are still two: the values themselves are compared.
        (Method::PATCH, &corp, json!({"group_rules": [], "required_groups": ["night \"shift\""]}),
            &["nat changed the sign-in provider \"Corp SSO\": required groups: added \"night 'shift'\"; removed \"staff\"; group rules: removed \"sre\" → the group \"Ops\""]),
        (Method::PATCH, &corp, json!({"required_groups": ["night 'shift'"]}),
            &["nat changed the sign-in provider \"Corp SSO\": required groups: added \"night 'shift'\"; removed \"night 'shift'\""]),
        (Method::PATCH, &corp, json!({"enabled": false}), &["nat turned off the sign-in provider \"Corp SSO\""]),
        (Method::PATCH, &corp, json!({"enabled": true, "client_secret": "", "issuer": "https://idp.example/realms/new"}), &["nat turned on and changed the sign-in provider \"Corp SSO\": issuer changed (https://idp.example/…); client secret removed"]),
    ]).await;
    let token = format!("{corp}/scim-token");
    steps(&app, &nat, "scim_token", &[
        (Method::DELETE, &token, json!({}), &[]),
        (Method::POST, &token, json!({}), &["nat made a SCIM token for \"Corp SSO\""]),
        (Method::POST, &token, json!({}), &["nat made a SCIM token for \"Corp SSO\" (the earlier one stopped working)"]),
        (Method::DELETE, &token, json!({}), &["nat removed the SCIM token of \"Corp SSO\""]),
        (Method::DELETE, &token, json!({}), &[]),
    ]).await;
    // 跟著它走的帳號連結、它管過的帳號和群組，在 `tests/directory_log.rs`。/ The account links that go with it and what it managed: `tests/directory_log.rs`.
    steps(&app, &nat, "sso_provider", &[(Method::DELETE, &corp, json!({}), &["nat removed the sign-in provider \"Corp SSO\""])]).await;
}

/// 全站的 webhook：改了哪幾樣，一次一行。自己的 webhook 只有自己收得到，不在這裡說。
/// A site-wide webhook: which parts changed, one line each time. One's own reaches nobody else, and is not told here.
#[tokio::test]
async fn site_webhooks() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let (r, lines) = said(&app, &nat, Method::POST, "/api/webhooks", json!({"scope": "site", "name": "ops", "url": "http://127.0.0.1:9/in?key=s3cret", "events": ["user.created"]})).await;
    assert_eq!(lines, line("webhook", "nat added the site-wide webhook \"ops\" (127.0.0.1)"));
    let ops = format!("/api/webhooks/{}", r.json["webhook"]["id"]);
    let key = json!([{"name": "X-Key", "value": "s3cret"}]);
    steps(&app, &nat, "webhook", &[
        (Method::PATCH, &ops, json!({"name": "ops", "events": ["user.created"], "headers": []}), &[]),
        (Method::PATCH, &ops, json!({"events": ["user.created", "tunnel.offline"], "headers": key, "url": "http://127.0.0.2:9/in"}), 
            &["nat changed the site-wide webhook \"ops\" (127.0.0.2): address http://127.0.0.1:9/… → http://127.0.0.2:9/…; events: added tunnel.offline; headers"]),
        (Method::PATCH, &ops, json!({"headers": key, "url": "http://127.0.0.2:9/in"}), &[]),
        (Method::PATCH, &ops, json!({"mode": "enforced", "name": "Ops"}), &["nat changed the site-wide webhook \"Ops\" (127.0.0.2): name \"ops\" → \"Ops\"; enforced (tunnel owners can no longer opt out)"]),
        (Method::PATCH, &ops, json!({"mode": "default"}), &["nat changed the site-wide webhook \"Ops\" (127.0.0.2): tunnel owners may opt out"]),
        (Method::PATCH, &ops, json!({"enabled": false}), &["nat turned off the site-wide webhook \"Ops\" (127.0.0.2)"]),
        (Method::PATCH, &ops, json!({"enabled": true, "delay": 5}), &["nat turned on and changed the site-wide webhook \"Ops\" (127.0.0.2): delay 60 s → 5 s"]),
        (Method::DELETE, &ops, json!({}), &["nat removed the site-wide webhook \"Ops\" (127.0.0.2)"]),
    ]).await;
    assert_eq!(said(&app, &nat, Method::POST, "/api/webhooks", json!({"url": "https://1.1.1.1/in", "events": ["account.sign_in"]})).await.1, vec![]);
}

/// 全站的指令規則；在自己的通道上把它關掉，換一條通道的時候，前一條又算數了，那也是一行。
/// A site-wide command rule; and turning it off on one's own tunnels, where another tunnel instead means it counts again on the first, which is a line too.
#[tokio::test]
async fn command_rules() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let (r, lines) = said(&app, &nat, Method::POST, "/api/command-rules", json!({"scope": "site", "action": "block", "pattern": "reboot", "mode": "default"})).await;
    assert_eq!(lines, line("command_rule", "nat added a site-wide rule for every tunnel: block `reboot` (everyone, web terminal and MCP agents)"));
    let rule = format!("/api/command-rules/{}", r.json["id"]);
    steps(&app, &nat, "command_rule", &[
        (Method::PATCH, &rule, json!({"pattern": "reboot", "enabled": true}), &[]),
        (Method::PATCH, &rule, json!({"note": "ask first"}), &["nat changed a site-wide rule for every tunnel: block `reboot` (everyone, web terminal and MCP agents); changed: note"]),
        (Method::PATCH, &rule, json!({"action": "warn"}),
            &["nat changed a site-wide rule for every tunnel: block `reboot` (everyone, web terminal and MCP agents) → reminder `reboot` (everyone, web terminal and MCP agents)"]),
        (Method::PATCH, &rule, json!({"action": "warn", "note": "ask first"}), &[]),
    ]).await;
    let (a, b) = (tunnel(&app, &bob, "box-a", 41001).await, tunnel(&app, &bob, "box-b", 41002).await);
    let off = format!("{rule}/off");
    steps(&app, &bob, "command_rule", &[
        (Method::PUT, &off, json!({"all_tunnels": false, "tunnel_ids": [a]}), &["bob turned off the site-wide rule `reboot` on box-a"]),
        (Method::PUT, &off, json!({"all_tunnels": false, "tunnel_ids": [a]}), &[]),
        (Method::PUT, &off, json!({"all_tunnels": false, "tunnel_ids": [b]}), &["bob turned back on the site-wide rule `reboot` on box-a", "bob turned off the site-wide rule `reboot` on box-b"]),
        (Method::PUT, &off, json!({}), &["bob turned off the site-wide rule `reboot` on every tunnel they own or administer"]),
        (Method::PUT, &off, json!({}), &[]),
        (Method::PUT, &off, json!({"all_tunnels": false, "tunnel_ids": [b]}), &["bob turned back on the site-wide rule `reboot` on every tunnel they own or administer", "bob turned off the site-wide rule `reboot` on box-b"]),
        (Method::DELETE, &off, json!({}), &["bob turned back on the site-wide rule `reboot` on box-b"]),
        (Method::DELETE, &off, json!({}), &[]),
    ]).await;
    // 規則列出來的通道，各自的日誌說各自的：清單多了一條，只有那一條的說加了；規則本身變了，還在清單上的才說改了。
    // A rule with a list of tunnels is told in each one's own log: one more on the list is news to that one alone, and a change to the rule itself to those still on it.
    let on = |ids: &[i64], pattern: &str| json!({"all_tunnels": false, "tunnel_ids": ids, "pattern": pattern});
    steps(&app, &nat, "command_rule", &[
        (Method::PATCH, &rule, on(&[a], "reboot"), &["nat removed a site-wide rule for every tunnel: reminder `reboot` (everyone, web terminal and MCP agents)", "nat added a site-wide rule: reminder `reboot` (everyone, web terminal and MCP agents)"]),
        (Method::PATCH, &rule, on(&[a, b], "reboot"), &["nat added a site-wide rule: reminder `reboot` (everyone, web terminal and MCP agents)"]),
        (Method::PATCH, &rule, on(&[b], "halt"), &["nat removed a site-wide rule: reminder `reboot` (everyone, web terminal and MCP agents)", "nat changed a site-wide rule: reminder `reboot` (everyone, web terminal and MCP agents) → reminder `halt` (everyone, web terminal and MCP agents)"]),
        (Method::DELETE, &rule, json!({}), &["nat removed a site-wide rule: reminder `halt` (everyone, web terminal and MCP agents)"]),
    ]).await;
}

/// API token：撤銷說得出是誰的；早就到期的已經不能用，沒有第二件事可以說，可是照樣標成撤銷了（它開著的工作階段也一起關）。
/// API tokens: revoking one tells whose it was; one that had run out was of no use already, and there is nothing more to say, but it
/// is marked revoked all the same (and the sessions it still had open are closed).
#[tokio::test]
async fn api_tokens() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let of_bob = user_id(&app, "bob").await;
    let mut made = Vec::new();
    for name in ["ci", "backup", "old"] {
        let (r, _) = said(&app, &bob, Method::POST, "/api/auth/tokens", json!({"name": name, "scopes": ["tunnels:read"], "expires_at": "2099-01-01T00:00:00Z"})).await;
        made.push((r.json["token"]["id"].as_i64().unwrap(), r.json["token"]["prefix"].as_str().unwrap().to_string()));
    }
    sqlx::query("UPDATE telepy_api_token SET expires_at = '2026-01-01 00:00:00.000000' WHERE name = 'old'").execute(&app.state.db.write).await.unwrap();
    let [(ci, ci_starts), (backup, backup_starts), (old, _)] = <[(i64, String); 3]>::try_from(made).unwrap();
    let (own, theirs) = (|id: i64| format!("/api/auth/tokens/{id}"), |id: i64| format!("/api/user/users/{of_bob}/tokens/{id}"));
    steps(&app, &bob, "api_token", &[
        (Method::DELETE, &own(ci), json!({}), &[&format!("bob revoked the API token \"ci\" ({ci_starts}…)")]),
        (Method::DELETE, &own(ci), json!({}), &[]),
        (Method::DELETE, &own(old), json!({}), &[]),
    ]).await;
    assert!(db::api_tokens::by_id(&app.state.db, old).await.unwrap().unwrap().revoked_at.is_some());
    steps(&app, &nat, "api_token", &[(Method::DELETE, &theirs(backup), json!({}), &[&format!("nat revoked the API token \"backup\" of bob ({backup_starts}…)")])]).await;

    // 通道 token 是一條通道的，不是誰的帳號的：在它那條通道上撤銷，這裡找不到。/ A tunnel token belongs to a tunnel, not to anybody's account: it is revoked there, and not found here.
    let machines = tunnel_token(&app, &bob, tunnel(&app, &bob, "box-a", 41001).await, "ci").await.0;
    let machine: i64 = sqlx::query_scalar("SELECT user_id FROM telepy_api_token WHERE id = ?").bind(machines).fetch_one(&app.state.db.read).await.unwrap();
    let (r, lines) = lines_of(&app, app.delete(&format!("/api/user/users/{machine}/tokens/{machines}"), Some(&nat))).await;
    assert_eq!((r.status, lines), (StatusCode::NOT_FOUND, vec![]), "{}", r.text);
    assert!(db::api_tokens::by_id(&app.state.db, machines).await.unwrap().unwrap().revoked_at.is_none());
}

/// 個人 SSH 金鑰進得了這個人連得到的每台裝置：加了、換了、改名、改期限、刪了都有一行，說得出是哪一把。
/// A personal SSH key opens every device its owner reaches: added, replaced, renamed, another end, removed. Each has a line that tells which key.
#[tokio::test]
async fn personal_ssh_keys() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let print = |key: &str| parse_public_key(key).unwrap().fingerprint;
    let (first, second) = (common::device_key("bob@laptop"), common::device_key("bob@mbp"));
    let (r, lines) = said(&app, &bob, Method::POST, "/api/reverse/user/keys", json!({"host_friendly_name": "laptop", "key": first, "expires_at": "2099-01-05T12:00:00Z"})).await;
    assert_eq!(lines, line("user_key", format!("bob added the personal SSH key \"laptop\" ({}), until 2099-01-05 12:00 UTC", print(&first))));
    let one = format!("/api/reverse/user/keys/{}", r.json["id"]);
    let swapped = format!("name \"laptop\" → \"mbp\"; key {} → {}", print(&first), print(&second));
    for (body, want) in [
        (json!({"host_friendly_name": "mbp", "key": second}), swapped.as_str()),
        (json!({"host_friendly_name": "mbp", "key": second}), ""),
        (json!({"expires_at": "2099-01-05T12:00:59Z"}), "end changed (2099-01-05 12:00 UTC)"),
        (json!({"expires_at": null}), "end 2099-01-05 12:00 UTC → no end"),
        // 說明和放在哪個金鑰群組，不是這把金鑰能不能用。/ Its note and its key group are not about what the key opens.
        (json!({"description": "s3cret"}), ""),
    ] {
        let want = if want.is_empty() { vec![] } else { line("user_key", format!("bob changed the personal SSH key \"mbp\": {want}")) };
        assert_eq!(said(&app, &bob, Method::PATCH, &one, body.clone()).await.1, want, "{body}");
    }
    // 只改了公鑰的註解：還是同一把。/ Only the comment of the public key: still the same key.
    let commented = second.replace("bob@mbp", "work");
    assert_eq!(said(&app, &bob, Method::PATCH, &one, json!({"key": commented})).await.1, vec![]);
    assert_eq!(said(&app, &bob, Method::DELETE, &one, json!({})).await.1, line("user_key", format!("bob removed the personal SSH key \"mbp\" ({})", print(&second))));
}

/// 第一個管理員也可以在伺服器上用指令建立。/ The first administrator may also be made on the server, with a command.
#[tokio::test]
async fn an_administrator_made_on_the_server() {
    let app = common::spawn().await;
    let create = async |name: &str| lines_of(&app, telepy_server::api::passwords::create_superuser(&app.state, name, "", "correct horse battery")).await;
    // 第二個也是：第一個帳號本來就會是管理員。/ The second one too: the first account is made an administrator anyway.
    for name in ["nat", "ivy"] {
        let (done, lines) = create(name).await;
        assert_eq!((done.unwrap(), lines), (0, line("user_created", format!("telepy-server (command line) created the administrator {name} (signs in with a password)"))));
        assert!(app.login(name, "correct horse battery").await.len() > 20);
        assert!(db::users::by_username(&app.state.db, name).await.unwrap().unwrap().is_superuser, "{name}");
    }
    // 已經有了、名稱不能用的：什麼都沒做。/ Already there, or a name that can't be used: nothing done.
    for name in ["nat", "bad name"] {
        let (done, lines) = create(name).await;
        assert_eq!((done.unwrap(), lines), (1, vec![]), "{name}");
    }
}
