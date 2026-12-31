//! 區網主機的檔案管理：經裝置的 sshd 開 direct-tcpip 到那台主機、russh 登入（Telepy 的金鑰 / 密碼 / 憑證庫）、
//! 開 SFTP；之後檔案管理的 REST 與 WebSocket 把 `~<代號>` 放在帳號的位置，每個操作都落在那台主機上。
//! 在 SSH lab 上用真的 sftp-server；沒有就跳過。
//! LAN host file management end to end on the SSH lab with a real sftp-server; skipped without one.
use crate::common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use common::lab::{file_request, sftp_server_bin, Lab, MachineOpts};
use common::log::{api_token, said, said_of};
use common::wait::{self, LIMIT};
use common::TestApp;
use telepy_server::lan::files;

const VERIFIER: &str = "verifier-verifier-verifier-verifier-verifier-0123";

async fn mcp_token(app: &TestApp, web: &str, scope: &str) -> String {
    let r = app.post("/api/oauth/register", None, json!({"client_name": "Agent", "redirect_uris": ["http://localhost:9/cb"], "token_endpoint_auth_method": "none"})).await;
    let client_id = r.json["client_id"].as_str().unwrap().to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let r = app
        .post("/api/oauth/authorize", Some(web), json!({"response_type": "code", "client_id": client_id, "redirect_uri": "http://localhost:9/cb", "code_challenge": challenge, "code_challenge_method": "S256", "scope": scope, "approve": true}))
        .await;
    let to = url::Url::parse(r.json["redirect_to"].as_str().unwrap()).unwrap();
    let code = to.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([("grant_type", "authorization_code"), ("code", code.as_str()), ("client_id", client_id.as_str()), ("code_verifier", VERIFIER)])
        .finish();
    let r = app.send(Request::post("/api/oauth/token").header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(form)).unwrap()).await;
    r.json["access_token"].as_str().unwrap().to_string()
}

async fn call(app: &TestApp, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "telepy.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()))
        .unwrap();
    let r = app.send(req).await;
    let result = &r.json["result"];
    let value = if result["structuredContent"].is_object() { result["structuredContent"].clone() } else { result["content"][0]["text"].clone() };
    (result["isError"].as_bool().unwrap_or(false), value)
}

async fn events(lab: &Lab, token: &str, tunnel_id: i64) -> Vec<Value> {
    lab.app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(token)).await.json.as_array().cloned().unwrap_or_default()
}

async fn wait_event(lab: &Lab, token: &str, tunnel_id: i64, kind: &str, needle: &str) -> Value {
    for _ in 0..100 {
        if let Some(e) = events(lab, token, tunnel_id).await.into_iter().find(|e| e["event"] == kind && e["message"].as_str().unwrap_or("").contains(needle)) {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no {kind} event with {needle:?}: {:?}", events(lab, token, tunnel_id).await);
}

/// 還在登入那台主機時，要它的人走了：停在那裡，不留下一個沒有人知道的 session，也不把舊的擠掉。開好的那一刻起就算數：之後人才走，那一行照樣寫。
/// 用 token 打的，兩次都記著是哪一把打的。
/// Whoever asked goes away while the host is still being logged in to: it stops there, and no session is left that nobody knows of, nor an older one pushed
/// out for it. From the moment it is open it counts: when they go after that, its line is written all the same. Asked for with a token, both times are on
/// record as that token's.
#[tokio::test]
async fn files_nobody_waits_for_any_more_are_not_opened() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let nas = lab.machine("nas", &[("admin", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    nas.trust_telepy(&lab.tunnel_service_key(&dev).await);
    let hosts = format!("/api/reverse/server/{}/lan/hosts", dev.tunnel_id);
    let host = app.post(&hosts, Some(&alice.token), json!({"address": "127.0.0.1", "username": "admin", "ssh_port": nas.port})).await.json["id"].clone();
    let path = format!("{hosts}/{host}/files");
    let ci = api_token(app, &alice.token, "ci", &["ssh:files"]).await;
    let open_now = || app.state.lan_files.all().len();
    // 送出去，等到 `there` 就走人。/ Sends it, and goes away once `there`.
    let ask_and_leave = async |what: &str, there: &dyn Fn() -> bool| {
        tokio::select! {
            r = app.post(&path, Some(&ci), json!({})) => panic!("answered before {what}: {} {}", r.status, r.text),
            () = wait::until(what, LIMIT, there) => {}
        }
    };

    nas.hold_next_login("admin");
    ask_and_leave("the login to be under way", &|| nas.held_logins() == 1).await;
    nas.release_login();
    wait::until("that login to end", LIMIT, || nas.dropped_connections() == 1 || open_now() == 1).await;
    assert_eq!(open_now(), 0);
    let told = events(&lab, &alice.token, dev.tunnel_id).await;
    assert!(told.iter().all(|e| e["event"] != "lan_files"), "{told:?}");

    let writer = app.state.db.write.acquire().await.unwrap();
    ask_and_leave("the files to be open", &|| open_now() == 1).await;
    drop(writer);
    wait_event(&lab, &alice.token, dev.tunnel_id, "lan_files", "alice via API token \"ci\" opened the files of admin@127.0.0.1 ").await;
    let calls = wait::some("both calls to be told", LIMIT, async || {
        let told: Vec<String> = events(&lab, &alice.token, dev.tunnel_id).await.iter().filter(|e| e["event"] == "token_call").map(|e| e["message"].as_str().unwrap().to_string()).collect();
        (told.len() >= 2).then_some(told)
    })
    .await;
    assert_eq!(calls, vec![format!("alice via API token \"ci\": POST {path} → nobody waited for the answer"); 2]);
    app.state.api_calls.flush().await;
    let r = app.get("/api/auth/tokens/calls", Some(&alice.token)).await;
    let calls: Vec<(&str, &str, i64, &str)> = r.json["calls"].as_array().unwrap().iter().map(|c| (c["method"].as_str().unwrap(), c["token"]["name"].as_str().unwrap(), c["status"].as_i64().unwrap(), c["error"].as_str().unwrap_or(""))).collect();
    assert_eq!(calls, [("POST", "ci", 499, "nobody waited for the answer"); 2], "{}", r.text);
}

/// 還在刪的時候關掉視窗，或是一按刪除就關：刪完才斷線，期間誰都不能再用它；關掉的那一行寫的是關掉它的人。刪得比閒置的期限還久也刪完。中途不能再用這條通道了，就當場斷。
/// The window is closed while something is still being deleted, or right after the press: it is disconnected once that is done, nobody can begin with it any more meanwhile, and
/// the line of its end names whoever closed it. A delete that takes longer than a session may be idle is finished too. Losing the tunnel on the way cuts it there and then.
#[tokio::test]
async fn what_is_being_done_is_finished_before_the_session_ends() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let nas = lab.machine_with("nas", &[("admin", &[])], MachineOpts { password: Some("s3cret"), ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let (id, home) = (dev.tunnel_id, nas.account_home("admin"));
    let host = app.post(&format!("/api/reverse/server/{id}/lan/hosts"), Some(&alice.token), json!({"address": "127.0.0.1", "username": "admin", "ssh_port": nas.port})).await.json["id"].clone();
    let (just_begun, half_way, too_long) = ((file_request::REALPATH, 0), (file_request::REMOVE, 1), Duration::ZERO);
    for (n, ((kind, pass), closed, access_lost, idle, line)) in (1..).zip([
        (just_begun, true, false, files::IDLE, "bob closed the files of admin@127.0.0.1 "),
        (half_way, true, false, files::IDLE, "bob closed the files of admin@127.0.0.1 "),
        (half_way, false, false, too_long, ": idle"),
        (half_way, true, true, files::IDLE, ": the device account is no longer allowed"),
    ]) {
        std::fs::create_dir_all(home.join("work")).unwrap();
        for file in ["a", "b", "c"] {
            std::fs::write(home.join("work").join(file), "").unwrap();
        }
        let r = app.post(&format!("/api/reverse/server/{id}/lan/hosts/{host}/files"), Some(&bob.token), json!({"auth": "password", "password": "s3cret"})).await;
        let session = r.json["session"].as_str().unwrap_or_else(|| panic!("{}", r.text)).to_string();
        let held = app.state.lan_files.get(&session, bob.id).unwrap();
        nas.hold_files(kind, pass);
        let delete = format!("/api/sftp/delete/{id}/{session}");
        let deleting = app.post(&delete, Some(&bob.token), json!({"paths": ["~/work"]}));
        tokio::pin!(deleting);
        tokio::select! {
            done = &mut deleting => panic!("done although the host was held up: {}", done.text),
            () = wait::until("the host to be in the middle of it", LIMIT, || nas.holds_files()) => {}
        }
        if closed {
            let r = app.delete(&format!("/api/reverse/server/{id}/lan/files/{session}"), Some(&bob.token)).await;
            assert_eq!(r.json["closed"], true, "{}", r.text);
            let r = app.get(&format!("/api/sftp/list/{id}/{session}"), Some(&bob.token)).await;
            assert_eq!(r.json["code"], "lan_files_gone", "{}", r.text);
            let r = app.get(&format!("/api/reverse/server/{id}/lan/files"), Some(&bob.token)).await;
            assert_eq!(r.json["sessions"], json!([]), "{}", r.text);
            assert!(held.at_work().is_none(), "begun after it was closed");
        }
        if access_lost {
            let r = app.patch(&format!("/tunnels/share/{id}/{}/allowed-usernames", bob.id), Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
            assert!(r.status.is_success(), "{}", r.text);
        }
        // 每一輪檢查：還在做就留著，做完了才收，看不到了就當場收。/ At each round of the check: kept while at work, closed once that is done, or at once when access is lost.
        let round = async || {
            files::reap_once(&app.state, idle).await;
            app.state.lan_files.all().is_empty()
        };
        assert_eq!(round().await, access_lost, "{n}: closed while it was still at work");
        nas.release_files();
        let done = deleting.await;
        assert_eq!(done.json["failed"] == json!([]), !access_lost, "{n}: {}", done.text);
        wait::some("the session to be closed", LIMIT, async || round().await.then_some(())).await;
        assert_eq!(home.join("work").exists(), access_lost, "{n}: only losing access cuts it");
        let ends = async || events(&lab, &alice.token, id).await.into_iter().filter(|e| e["event"] == "lan_files_close").collect::<Vec<_>>();
        let ends = wait::some("the line of its end", LIMIT, async || Some(ends().await).filter(|all| all.len() == n)).await;
        assert!(ends.last().unwrap()["message"].as_str().unwrap().contains(line), "{n}: {ends:?}");
    }
}

#[tokio::test]
async fn a_lan_hosts_files_are_managed_through_the_device() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    // nas：admin 只認這條隧道自己的服務金鑰；backup 收密碼。/ nas: admin trusts the tunnel's key; backup takes a password.
    let nas = lab.machine_with("nas", &[("admin", &[]), ("backup", &[])], MachineOpts { password: Some("s3cret"), ..Default::default() }).await;
    // pam：密碼只走 keyboard-interactive。/ pam: the password only through keyboard-interactive.
    let pam = lab.machine_with("pam", &[("ops", &[])], MachineOpts { password: Some("kbd-pass"), password_kbd_only: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    let tunnel_key = lab.tunnel_service_key(&dev).await;
    let admin_home = nas.account_home("admin");
    std::fs::create_dir_all(admin_home.join(".ssh")).unwrap();
    std::fs::write(admin_home.join(".ssh/authorized_keys"), format!("{tunnel_key}\n")).unwrap();
    std::fs::create_dir_all(admin_home.join("share")).unwrap();
    std::fs::write(admin_home.join("share/report.txt"), "quarterly\n").unwrap();
    std::fs::create_dir_all(nas.account_home("backup")).unwrap();
    std::fs::create_dir_all(pam.account_home("ops")).unwrap();
    let host = |address: &str, username: &str, port: u16| json!({"address": address, "label": username, "username": username, "ssh_port": port});
    let nas_id = app.post(&format!("/api/reverse/server/{id}/lan/hosts"), Some(&alice.token), host("127.0.0.1", "admin", nas.port)).await.json["id"].as_i64().unwrap();
    let pam_id = app.post(&format!("/api/reverse/server/{id}/lan/hosts"), Some(&alice.token), host("localhost", "ops", pam.port)).await.json["id"].as_i64().unwrap();
    let open = |user: &str, host_id: i64, body: Value| {
        let token = user.to_string();
        async move { app.post(&format!("/api/reverse/server/{id}/lan/hosts/{host_id}/files"), Some(&token), body).await }
    };

    // Telepy 的金鑰（預設）：這條隧道的服務金鑰登入了 admin，session 在帳號的位置。
    // Telepy's key (default): the tunnel's own service key logged in as admin.
    let r = open(&alice.token, nas_id, json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sid = r.json["session"].as_str().unwrap().to_string();
    assert!(sid.starts_with('~'), "{sid}");
    assert_eq!((r.json["login"].as_str(), r.json["account"].as_str(), r.json["auth"].as_str()), (Some("admin"), Some("ubuntu"), Some("Telepy's key")));
    assert!(r.json["fingerprint"].as_str().unwrap().starts_with("SHA256:"), "{}", r.text);
    assert!(nas.logged_in_bare("admin", &telepy_server::ssh::tunnel_keys::bare(&tunnel_key)));
    wait_event(&lab, &alice.token, id, "lan_files", "alice opened the files of admin@127.0.0.1 ").await;
    let url = |op: &str| format!("/api/sftp/{op}/{id}/{sid}");
    let tok = Some(alice.token.as_str());

    // 檔案管理的操作都落在 nas（不是 box）。/ Every operation lands on the nas, never the box.
    let r = app.get(&format!("{}?path=~/share", url("list")), tok).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["files"].as_array().unwrap().iter().any(|f| f["name"] == "report.txt"), "{}", r.text);
    let r = app.post(&url("mkdir"), tok, json!({"path": "~/share/new"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(admin_home.join("share/new").is_dir());
    assert!(!boxm.home.join("share").exists(), "nothing happened on the device");
    let r = app.get(&format!("{}?path=~/share/report.txt", url("text")), tok).await;
    assert_eq!(r.json["content"], "quarterly\n", "{}", r.text);
    let r = app.put(&url("text"), tok, json!({"path": "~/share/report.txt", "content": "Q4\n", "mtime": r.json["mtime_epoch"], "size": r.json["size"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(std::fs::read_to_string(admin_home.join("share/report.txt")).unwrap(), "Q4\n", "saved with the host's posix-rename");
    let r = app.post(&url("copy"), tok, json!({"paths": ["~/share/report.txt"], "destination": "~/share/new"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(std::fs::read_to_string(admin_home.join("share/new/report.txt")).unwrap(), "Q4\n");

    // 分段上傳 + 一次性下載連結。/ Upload in parts, then a one-time download link.
    let http = lab.ws_base().await.replace("ws://", "http://");
    let client = reqwest::Client::new();
    let put = |query: String, body: Vec<u8>| {
        let req = client.put(format!("{http}/api/sftp/upload-part/{id}/{sid}?{query}")).bearer_auth(&alice.token).body(body);
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (s, j) = put("path=~/share/up.bin&upload=lanup001&offset=0&total=6".into(), b"abc".to_vec()).await;
    assert_eq!((s, j["done"].as_bool()), (200, Some(false)), "{j}");
    let (s, j) = put("path=~/share/up.bin&upload=lanup001&offset=3&total=6".into(), b"def".to_vec()).await;
    assert_eq!((s, j["done"].as_bool()), (200, Some(true)), "{j}");
    assert_eq!(std::fs::read(admin_home.join("share/up.bin")).unwrap(), b"abcdef");
    let r = app.post(&url("download-link"), tok, json!({"paths": ["~/share/up.bin"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let got = client.get(format!("{http}{}", r.json["url"].as_str().unwrap())).send().await.unwrap();
    assert_eq!(got.status().as_u16(), 200);
    assert_eq!(got.bytes().await.unwrap().as_ref(), b"abcdef");

    // 檔案管理的 WebSocket 也一樣。/ The file manager's socket too.
    let listed = lab.filemanager(&alice, &dev, &sid, json!({"action": "list_files", "payload": {"path": "~/share"}})).await.expect("file manager");
    assert!(listed["data"]["files"].as_array().unwrap().iter().any(|f| f["name"] == "up.bin"), "{listed}");

    // 刪除照樣（不能刪家目錄）。/ Delete works the same (the home folder is protected).
    let r = app.post(&url("delete"), tok, json!({"paths": ["~/share/new"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!admin_home.join("share/new").exists());

    // 別人拿到代號也不能用；bob 能看隧道、用 ubuntu，但那是 alice 的 session。
    // Someone else can't use the id: bob may use the tunnel, but the session is alice's.
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let r = app.get(&format!("/api/sftp/list/{id}/{sid}"), Some(&bob.token)).await;
    assert_eq!((r.status.as_u16(), r.json["code"].as_str()), (404, Some("lan_files_gone")), "{}", r.text);
    assert_eq!(lab.filemanager(&bob, &dev, &sid, json!({"action": "list_files", "payload": {}})).await.err(), Some(4017));

    // 密碼：對的進得去，錯的說清楚。/ A password: the right one gets in, a wrong one says so.
    let r = open(&alice.token, nas_id, json!({"login": "backup", "auth": "password", "password": "nope"})).await;
    assert_eq!((r.status.as_u16(), r.json["code"].as_str()), (400, Some("lan_files_login")), "{}", r.text);
    let r = open(&alice.token, nas_id, json!({"login": "backup", "auth": "password", "password": "s3cret"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(nas.logins().iter().any(|l| l.user == "backup" && l.key == "password"), "password login recorded");
    let backup_sid = r.json["session"].as_str().unwrap().to_string();
    // keyboard-interactive 的 sshd 也收這個密碼。/ A keyboard-interactive-only sshd takes the password too.
    let r = open(&alice.token, pam_id, json!({"auth": "password", "password": "kbd-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let pam_sid = r.json["session"].as_str().unwrap().to_string();
    let r = app.get(&format!("/api/reverse/server/{id}/lan/files"), tok).await;
    assert_eq!(r.json["sessions"].as_array().unwrap().len(), 3, "{}", r.text);

    // 憑證庫的密碼。/ A saved login's password.
    let r = app.post("/api/credentials", tok, json!({"label": "nas backup", "protocol": "ssh", "tunnel_id": id, "lan_host_id": nas_id, "login": "backup", "password": "s3cret"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let cid = r.json["id"].as_i64().unwrap();
    let r = open(&alice.token, nas_id, json!({"login": "backup", "auth": "credential", "credential_id": cid})).await;
    assert_eq!((r.status.as_u16(), r.json["auth"].as_str()), (200, Some("saved login 'nas backup'")), "{}", r.text);
    let r = open(&alice.token, pam_id, json!({"auth": "credential", "credential_id": cid})).await;
    assert_eq!(r.json["code"], "lan_credential", "a saved login of another host: {}", r.text);
    // 第五個把最舊的關掉（每人最多四個）。/ A fifth closes the oldest (four per person).
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/lan/files"), tok).await.json["sessions"].as_array().unwrap().len(), 4);
    let r = open(&alice.token, nas_id, json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let latest = r.json["session"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = app.get(&format!("/api/reverse/server/{id}/lan/files"), tok).await;
    let open_now: Vec<&str> = r.json["sessions"].as_array().unwrap().iter().filter_map(|s| s["session"].as_str()).collect();
    assert_eq!(open_now.len(), 4, "{}", r.text);
    assert!(!open_now.contains(&sid.as_str()) && open_now.contains(&latest.as_str()), "the oldest went: {}", r.text);

    // 關掉時，沒傳完的暫存檔一起從那台主機刪掉。/ Closing removes its unfinished part files from the host.
    let put_b = |query: String| {
        let req = client.put(format!("{http}/api/sftp/upload-part/{id}/{backup_sid}?{query}")).bearer_auth(&alice.token).body(b"half".to_vec());
        async move { req.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(put_b("path=~/half.bin&upload=lanhalf01&offset=0&total=8".into()).await, 200);
    let part = nas.account_home("backup").join(".half.bin.telepy-upload-lanhalf01.part");
    assert!(part.exists());
    let r = app.delete(&format!("/api/reverse/server/{id}/lan/files/{backup_sid}"), tok).await;
    assert_eq!(r.json["closed"], true, "{}", r.text);
    assert!(!part.exists(), "the part file went with the session");
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_upload_part").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(left, 0, "and its ledger entry");
    wait_event(&lab, &alice.token, id, "lan_files_close", "alice closed the files of backup@127.0.0.1 ").await;
    let r = app.get(&format!("/api/sftp/list/{id}/{backup_sid}"), tok).await;
    assert_eq!(r.json["code"], "lan_files_gone", "{}", r.text);

    // 用 token 開的，打開的那一行寫是哪一把；關掉它的是誰，關掉的那一行就寫誰。/ Opened with a token: the line of its opening names it. That of its end names whoever closed it.
    let ci = api_token(app, &alice.token, "ci", &["ssh:files"]).await;
    let (r, opened) = said(app, &ci, Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{nas_id}/files"), json!({})).await;
    let by_token = "alice via API token \"ci\"";
    let line = format!("{by_token} opened the files of admin@127.0.0.1 (port {}) through ubuntu@device with Telepy's key", nas.port);
    assert!(opened.contains(&("lan_files".to_string(), line)), "{opened:?}");
    let one = format!("/api/reverse/server/{id}/lan/files/{}", r.json["session"].as_str().unwrap());
    let closed = said_of(app, &alice.token, "lan_files_close", Method::DELETE, &one, json!({})).await;
    assert!(closed.len() == 1 && closed[0].starts_with("alice closed the files of admin@127.0.0.1 "), "{closed:?}");
    let on_the_web = open(&alice.token, nas_id, json!({})).await.json["session"].as_str().unwrap().to_string();
    let closed = said_of(app, &ci, "lan_files_close", Method::DELETE, &format!("/api/reverse/server/{id}/lan/files/{on_the_web}"), json!({})).await;
    assert!(closed.len() == 1 && closed[0].starts_with(&format!("{by_token} closed the files of admin@127.0.0.1 ")), "{closed:?}");

    // 擁有者結束別人開著的：真的斷了，日誌說一次是誰結束誰的。/ The owner ends one somebody else has open: it is really cut, and the log says once who ended whose.
    let r = open(&bob.token, nas_id, json!({"login": "backup", "auth": "password", "password": "s3cret"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let (mut bobs, _) = connect_async(format!("{}/ws/filemanager/", lab.ws_base().await)).await.unwrap();
    for sent in [json!({"type": "auth", "token": bob.token, "server_id": id.to_string(), "username": r.json["session"]}), json!({"action": "list_files", "payload": {}})] {
        bobs.send(Message::Text(sent.to_string().into())).await.unwrap();
    }
    let first = tokio::time::timeout(LIMIT, bobs.next()).await.expect("a listing");
    assert!(matches!(first, Some(Ok(Message::Text(_)))), "{first:?}");
    let live = app.get("/api/sessions", tok).await.json["sessions"].as_array().unwrap().iter().find(|s| s["user"]["username"] == "bob").unwrap_or_else(|| panic!("bob's is listed")).clone();
    assert_eq!((live["kind"].as_str(), live["client"].as_str()), (Some("files"), Some("backup@127.0.0.1")), "{live}");
    let told = said_of(app, &alice.token, "session_ended", Method::DELETE, &format!("/api/sessions/{}", live["id"]), json!({})).await;
    assert_eq!(told, ["alice ended bob's files session on box"]);
    let about = common::log::about(app, &["lan_files", "lan_files_close", "session_ended"]).await;
    assert_eq!(about, ["lan_files alice", "lan_files bob", "lan_files_close alice", "session_ended bob"]);
    let cut = wait::some("bob's to be cut", LIMIT, async || match bobs.next().await {
        Some(Ok(Message::Close(frame))) => Some(frame.map(|f| u16::from(f.code))),
        Some(Ok(_)) => None,
        other => panic!("{other:?}"),
    })
    .await;
    assert_eq!(cut, Some(4009));

    // 沒了權限就關：bob 開一個，拿掉他的帳號 → 下一輪檢查就關。/ Lost access closes it.
    let r = open(&bob.token, pam_id, json!({"auth": "password", "password": "kbd-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let bob_sid = r.json["session"].as_str().unwrap().to_string();
    let r = app.patch(&format!("/tunnels/share/{id}/{}/allowed-usernames", bob.id), Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
    assert!(r.status.is_success(), "{}", r.text);
    files::reap_once(&app.state, files::IDLE).await;
    let r = app.get(&format!("/api/sftp/list/{id}/{bob_sid}"), Some(&bob.token)).await;
    assert_ne!(r.status, StatusCode::OK, "{}", r.text);
    assert!(app.state.lan_files.all().iter().all(|s| s.id != bob_sid), "bob's session was closed");
    // 沒有人關它，是 Telepy 收走的：那一行說的是誰開的、為什麼。/ Nobody closed it, Telepy did: the line says whose it was, and why.
    let gone = wait_event(&lab, &alice.token, id, "lan_files_close", "The files of ops@localhost ").await["message"].as_str().unwrap().to_string();
    assert!(gone.starts_with("The files of ops@localhost (port ") && gone.contains("), opened by bob, were closed after ") && gone.ends_with(": the device account is no longer allowed"), "{gone}");
    let _ = pam_sid;

    // MCP：lan_files 列 / 讀 / 寫，登入重用；沒有 ssh:files 就說要什麼。/ MCP: list / read / write, the login reused.
    let read_only = mcp_token(app, &alice.token, "tunnels:read").await;
    let (err, v) = call(app, &read_only, "lan_files", json!({"tunnel_id": id, "host": "admin", "action": "list"})).await;
    assert!(err && v.as_str().unwrap().contains("ssh:files"), "{v}");
    let agent = mcp_token(app, &alice.token, "tunnels:read ssh:files").await;
    let (err, v) = call(app, &agent, "lan_files", json!({"tunnel_id": id, "host": "admin", "action": "list", "path": "~/share"})).await;
    assert!(!err, "{v}");
    assert_eq!(v["host"], "admin@127.0.0.1");
    assert!(v["entries"].as_array().unwrap().iter().any(|e| e["name"] == "report.txt"), "{v}");
    let (err, v) = call(app, &agent, "lan_files", json!({"tunnel_id": id, "host": "127.0.0.1", "action": "write", "path": "~/share/agent.txt", "content": "from an agent\n"})).await;
    assert!(!err, "{v}");
    assert_eq!(std::fs::read_to_string(admin_home.join("share/agent.txt")).unwrap(), "from an agent\n");
    let (err, v) = call(app, &agent, "lan_files", json!({"tunnel_id": id, "host": "admin", "action": "read", "path": "~/share/agent.txt"})).await;
    assert!(!err && v["content"] == "from an agent\n", "{v}");
    let agent_sessions = app.state.lan_files.all().into_iter().filter(|s| s.opener.starts_with("mcp:")).count();
    assert_eq!(agent_sessions, 1, "one login, reused by the three calls");
    let line = wait_event(&lab, &alice.token, id, "lan_files", "alice via the app \"Agent\" (sign-in ").await;
    assert!(line["message"].as_str().unwrap().contains(") opened the files of admin@127.0.0.1 (port "), "{line}");
    let r = app.get(&format!("/api/ai/activity?tunnel_id={id}"), Some(&alice.token)).await;
    assert!(r.json.as_array().unwrap().iter().any(|e| e["tool"] == "lan_files" && e["detail"].as_str().unwrap_or("").contains("write admin@127.0.0.1:~/share/agent.txt")), "{}", r.text);
}
