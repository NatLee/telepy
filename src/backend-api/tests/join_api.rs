//! 一行指令加入裝置（#14）端到端：網頁發票 → 「裝置」用 token 註冊 → 用回傳的設定（釘住 gateway host key）
//! 把隧道連上 → 伺服器真的透過隧道登入一次 → verified。也測 token 單次使用、撤銷、重新加入與失敗的登入。
//! One-command device join end to end on the SSH lab: mint, register, connect with the pinned host keys,
//! and the server's test login; plus single use, revocation, rejoin and a failed login.
use crate::common;

use std::collections::HashMap;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};

use common::lab::Lab;
use common::wait::{self, LIMIT};
use common::{Resp, TestApp};
use telepy_server::operation::{self, Kind};

async fn device_post(app: &TestApp, token: &str, body: Value) -> Resp {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/join/{token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "text/plain")
        .body(Body::from(body.to_string()))
        .unwrap();
    app.send(req).await
}

/// `KEY=value` 行 → map（重複的 key 收成多個值）。/ Parse `KEY=value` lines.
fn kv(text: &str) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            m.entry(k.to_string()).or_default().push(v.to_string());
        }
    }
    m
}

fn one(m: &HashMap<String, Vec<String>>, k: &str) -> String {
    m.get(k).and_then(|v| v.first()).cloned().unwrap_or_default()
}

/// 等票走到 `want`（或停在 failed / verified），最多 20 秒（原本的上限）。/ Wait for the ticket to reach `want` (or settle), at most 20 s.
async fn wait_phase(app: &TestApp, token: &str, want: &str) -> HashMap<String, Vec<String>> {
    let url = format!("/api/join/{token}/status");
    let (text, m) = wait::some(&format!("the join to reach {want}"), Duration::from_secs(20), async || {
        let r = app.get(&url, None).await;
        let m = kv(&r.text);
        let phase = one(&m, "PHASE");
        (phase == want || phase == "failed" || phase == "verified").then_some((r.text, m))
    })
    .await;
    assert_eq!(one(&m, "PHASE"), want, "status: {text}");
    m
}

#[tokio::test]
async fn one_command_join() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let pi = lab.machine("pi", &[("ubuntu", &[&lab.service]), ("nobody", &[])], false).await;

    // 網頁發票。/ Mint a ticket on the web.
    // 名稱 = ssh 主機名稱：空白不行（數字開頭可以）。/ The name is an ssh host name: no spaces (a leading digit is fine).
    assert_eq!(app.post("/api/reverse/join", Some(&alice.token), json!({"name": "office pi"})).await.status, StatusCode::BAD_REQUEST);
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "office-pi", "key_list": "mine"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let token = r.json["token"].as_str().unwrap().to_string();
    let id = r.json["id"].as_str().unwrap().to_string();
    assert!(token.starts_with("tpj_"));
    // 沒選方式 = 自動，指令明寫 --auto。/ No way picked = automatic, spelled out as --auto.
    assert!(r.json["command"].as_str().unwrap().ends_with(&format!("/api/join/install.sh' | sudo sh -s -- --token {token} --auto")), "{}", r.json["command"]);
    assert!(!r.json["command_no_sudo"].as_str().unwrap().contains("sudo"));
    assert_eq!(r.json["phase"], "waiting");
    assert_eq!(app.get(&format!("/api/reverse/join/{id}"), Some(&bob.token)).await.status, StatusCode::NOT_FOUND, "only the owner sees it");

    // 安裝腳本：公開、帶入伺服器網址。/ The install script is public and carries the server URL.
    let r = app.get("/api/join/install.sh", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.text.starts_with("#!/bin/sh") && r.text.contains("TELEPY_URL='http://") && !r.text.contains("${server_url}"), "{}", &r.text[..200]);
    // Windows：PowerShell 腳本與它的一行指令（PowerShell 與 cmd 都能貼）。只有 ASCII（Windows PowerShell 5.1 把沒標字元集的
    // 下載當 Latin-1 讀），填值只動 server_url。/ Windows: the PowerShell script and its command (for PowerShell or cmd).
    // ASCII only (Windows PowerShell 5.1 reads a download without a charset as Latin-1); only server_url is filled in.
    let created = app.post("/api/reverse/join", Some(&alice.token), json!({})).await;
    let win = created.json["command_windows"].as_str().unwrap();
    let win_token = created.json["token"].as_str().unwrap();
    assert!(win.starts_with("powershell -NoProfile -ExecutionPolicy Bypass -Command \"") && win.ends_with(&format!("/api/join/install.ps1'))) -Token {win_token}\"")), "{win}");
    assert!(!win.contains('$'), "nothing for an outer PowerShell to expand inside the double quotes: {win}");
    assert!(created.json["install_url_windows"].as_str().unwrap().ends_with("/api/join/install.ps1"));
    assert_eq!(app.delete(&format!("/api/reverse/join/{}", created.json["id"].as_str().unwrap()), Some(&alice.token)).await.status, StatusCode::NO_CONTENT);
    let r = app.get("/api/join/install.ps1", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.text.is_ascii(), "the PowerShell script must stay ASCII");
    assert!(r.text.contains("$TelepyUrl = 'http://") && !r.text.contains("${server_url}"), "{}", &r.text[..400]);
    let template = include_str!("../templates/join_install.ps1");
    let lib = include_str!("../templates/telepy_install_lib.ps1");
    assert!(!template.contains("$$") && !lib.contains("$$"), "safe_substitute turns $$ into $");
    // 要連線的 ssh.exe 一律用 `Run-Ssh`：在沒有終端機的 SSH 登入裡，它寫進 stderr 管線之後永遠不結束（Windows 實機測試）。
    // Every ssh.exe that connects goes through `Run-Ssh`: in an SSH login without a terminal it never ends once it has
    // written to a stderr pipe (the Windows lab).
    let bare: Vec<&str> = r.text.lines().filter(|l| l.contains("Run-Native $ssh ") && !l.contains("Run-Native $ssh @('-V')")).collect();
    assert!(bare.is_empty() && template.matches("Run-Ssh $ssh ").count() == 2, "{bare:#?}");
    assert!(r.text.contains(lib.trim_end()) && !r.text.contains("# @TELEPY_INSTALL_LIB_PS@"), "the shared installer goes in whole, in place of its mark");
    assert_eq!(r.text.lines().filter(|l| !l.starts_with("# telepy-sha256: ")).count(), template.lines().count() - 1 + lib.lines().count(), "the template only gains the shared installer and its checksum line");

    // 裝置註冊。/ The device registers.
    let device_key = lab.keygen("pi-device");
    let bad = device_post(app, &token, json!({"public_key": "not a key", "username": "ubuntu"})).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(bad.text.starts_with("ERROR="), "{}", bad.text);
    let bad = device_post(app, &token, json!({"public_key": device_key.public, "username": "-oProxyCommand=x"})).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "unsafe login names are refused");
    // 裝置自己帶的 `--name`：照建立通道的規則，說的是規則自己的原因（只有數字 = 會被讀成通道的號碼）。
    // The device's own `--name`: the rule of creating a tunnel, with the rule's own reason (digits alone would read as a tunnel's number).
    for (name, why) in [("42", "digits alone"), ("my box", "letters, digits")] {
        let bad = device_post(app, &token, json!({"public_key": device_key.public, "username": "ubuntu", "name": name})).await;
        assert!(bad.status == StatusCode::BAD_REQUEST && bad.text.starts_with("ERROR=--name: ") && bad.text.contains(why), "{name}: {}", bad.text);
    }
    let reg = device_post(app, &token, json!({"public_key": device_key.public, "hostname": "raspberrypi", "username": "ubuntu", "ssh_port": 22, "os": "Linux aarch64", "host_keys": [pi.host_key, "garbage"]})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let m = kv(&reg.text);
    assert_eq!(one(&m, "TUNNEL_NAME"), "office-pi", "the name chosen on the web wins");
    assert!(m.get("SAME_MACHINE_AS").is_none(), "{}", reg.text);
    assert_eq!(one(&m, "GATEWAY_USER"), "telepy");
    assert_eq!(one(&m, "GATEWAY_PORT"), lab.gw_port.to_string());
    // 裝置拿到的是這條隧道自己的服務金鑰，不是全站共用的那把。/ The device gets the tunnel's own key, not the shared one.
    assert_ne!(one(&m, "SERVICE_KEY").split_whitespace().take(2).collect::<Vec<_>>(), lab.service.public.split_whitespace().take(2).collect::<Vec<_>>());
    assert!(one(&m, "SERVICE_KEY").starts_with("ssh-ed25519 ") && one(&m, "SERVICE_KEY").ends_with(&format!("telepy-tunnel-{}", one(&m, "TUNNEL_ID"))), "{}", reg.text);
    let host_keys = m.get("HOST_KEY").cloned().unwrap_or_default();
    assert!(!host_keys.is_empty() && host_keys.iter().all(|k| k.starts_with("ssh-")), "{}", reg.text);
    let tunnel_id: i64 = one(&m, "TUNNEL_ID").parse().unwrap();
    let reverse_port: u16 = one(&m, "REVERSE_PORT").parse().unwrap();
    assert!(one(&m, "WEB_URL").ends_with("/tunnels"));
    // 腳本送來的 host key 先記成未證實（誰都能貼別台的公開金鑰），第一次連線證實後才釘選。
    // The host key the script sent is unverified (anyone can paste another machine's public key) until a connection proves it.
    let r = app.get(&format!("/api/reverse/server/{tunnel_id}/host-key"), Some(&alice.token)).await;
    assert_eq!((r.json["pinned"].as_array().unwrap().len(), r.json["unverified"].as_array().unwrap().len()), (0, 1), "{}", r.text);
    assert_eq!(r.json["unverified"][0]["public_key"], pi.host_key);

    // 單次使用。/ Single use.
    let again = device_post(app, &token, json!({"public_key": device_key.public, "username": "ubuntu"})).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);

    // 建好的隧道：預設帳號、我的金鑰清單、描述。/ The tunnel: default login, key list seeded, description.
    let r = app.get(&format!("/api/reverse/server/{tunnel_id}/usernames"), Some(&alice.token)).await;
    assert_eq!(r.json["usernames"][0]["username"], "ubuntu", "{}", r.text);
    assert_eq!(r.json["default_username_id"], r.json["usernames"][0]["id"]);
    let t = telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap();
    assert_eq!(t.description.as_deref(), Some("Joined from raspberrypi (Linux aarch64)"));
    // 這張票沒選方式 = 自動：還沒連上就知道它是怎麼加進來的。/ The ticket named no way = automatic, known before it connects.
    assert_eq!(t.way_in.as_deref(), Some("auto"));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key WHERE tunnel_id = ?").bind(tunnel_id).fetch_one(&app.state.db.read).await.unwrap();
    assert!(n >= 1, "key list seeded with alice's key");
    assert_eq!(wait_phase(app, &token, "registered").await.get("TUNNEL_ID").unwrap()[0], tunnel_id.to_string());

    // 隧道連上（host key 釘住）→ 伺服器登入一次 → verified。/ Up with pinned host keys → verified.
    let mut rx = app.state.hub.subscribe_user(alice.id);
    lab.connect_joined(tunnel_id, &device_key, reverse_port, &pi, &host_keys).await;
    wait_phase(app, &token, "verified").await;
    // 證實了：同一把升成釘選，來源記成 join。/ Proven: the same key is now pinned, source join.
    let r = app.get(&format!("/api/reverse/server/{tunnel_id}/host-key"), Some(&alice.token)).await;
    assert_eq!((r.json["pinned"].as_array().unwrap().len(), r.json["pinned"][0]["source"].as_str(), r.json["unverified"].as_array().unwrap().len()), (1, Some("join"), 0), "{}", r.text);
    assert_eq!(r.json["pinned"][0]["public_key"], pi.host_key);
    let r = app.get(&format!("/api/reverse/join/{id}"), Some(&alice.token)).await;
    assert_eq!((r.json["phase"].as_str(), r.json["tunnel_id"].as_i64(), r.json["hostname"].as_str(), r.json["ssh_port"].as_i64()), (Some("verified"), Some(tunnel_id), Some("raspberrypi"), Some(22)), "{}", r.text);
    // 票先變 verified，背景驗證之後才寫 `join` 事件、通知擁有者（`api::join::advance`）：收到 verified 的通知 = 兩樣都好了。
    // The ticket turns verified before the background check logs `join` and tells the owner: the verified notice means both are done.
    let mut phases = Vec::new();
    wait::within("the verified JOIN-UPDATED notification", LIMIT, async {
        while !phases.iter().any(|p| p == "verified") {
            let msg = match rx.recv().await {
                Ok(msg) => msg,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("hub closed: {e}"),
            };
            let v: Value = serde_json::from_str(&msg).unwrap();
            if v["message"]["action"] == "JOIN-UPDATED" {
                phases.push(v["message"]["phase"].as_str().unwrap().to_string());
            }
        }
    })
    .await;
    assert!(phases.contains(&"connected".to_string()) && phases.contains(&"verified".to_string()), "{phases:?}");
    let r = app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(&alice.token)).await;
    let told = |kind: &str| r.json.as_array().unwrap().iter().filter(|e| e["event"] == kind).map(|e| e["message"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(told("tunnel_created"), [format!("alice created the tunnel office-pi (reverse port {reverse_port}) with a one-command install, for the login account ubuntu")]);
    let joins = told("join");
    assert!(joins.len() == 2 && joins[0].contains("with a one-command install by alice (login ubuntu") && joins[1].contains("verified"), "{joins:?}");

    // 同一台再跑一次（新票、同一把金鑰）→ 同一條隧道。/ Re-running on the same machine rejoins the same tunnel.
    let token2 = app.post("/api/reverse/join", Some(&alice.token), json!({})).await.json["token"].as_str().unwrap().to_string();
    // 這時帶的 `--name` 用不到（通道不改名），所以不檢查、也不拿去用：新通道不收的名稱帶著也照樣加入，通道還是原本的名稱。
    // A `--name` sent now goes unused (the tunnel is not renamed), so it is neither checked nor used: one a new tunnel could not have joins all the same, and the tunnel keeps its name.
    let m = kv(&device_post(app, &token2, json!({"public_key": device_key.public, "hostname": "raspberrypi", "username": "ubuntu", "login_tags": true, "name": "42"})).await.text);
    assert_eq!((one(&m, "TUNNEL_ID"), one(&m, "TUNNEL_NAME")), (tunnel_id.to_string(), "office-pi".to_string()));
    // 已經有的通道：會用標記的腳本拿到這次加入的標記。/ An existing tunnel: a script that uses tags gets this join's tag.
    let tag = one(&m, "LOGIN_TAG");
    assert!(telepy_server::join::is_login_tag(&tag), "{m:?}");
    let tagged_login = format!("telepy-{}.{tag}", one(&m, "INSTALL_ID"));
    // 舊的連線還帶著通道：它不算，要等換上的新服務連上才驗證（不然舊服務會被當成新的驗證過）。
    // The old connection still carries the tunnel: it does not count; verification waits for the replacement.
    for _ in 0..6 {
        let s = app.get(&format!("/api/join/{token2}/status"), None).await.text;
        assert!(s.contains("PHASE=registered"), "the old connection was taken for the new service: {s}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // 舊服務斷了又自己連回來（沒有這次的標記）：一樣不算。/ The old service dropping and reconnecting on its own
    // (without this join's tag): it does not count either.
    lab.drop_joined(tunnel_id, reverse_port).await;
    lab.connect_joined(tunnel_id, &device_key, reverse_port, &pi, &host_keys).await;
    for _ in 0..6 {
        let s = app.get(&format!("/api/join/{token2}/status"), None).await.text;
        assert!(s.contains("PHASE=registered"), "the reconnected old service was taken for the new one: {s}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // 帶著標記的新服務：驗證通過。/ The new service, with the tag: verified.
    lab.drop_joined(tunnel_id, reverse_port).await;
    lab.connect_joined_as(tunnel_id, &device_key, reverse_port, &pi, &host_keys, &tagged_login).await;
    wait_phase(app, &token2, "verified").await;
    // 別人的金鑰不能拿來加入。/ Another user's device key cannot be claimed.
    let token3 = app.post("/api/reverse/join", Some(&bob.token), json!({})).await.json["token"].as_str().unwrap().to_string();
    let r = device_post(app, &token3, json!({"public_key": device_key.public, "username": "ubuntu"})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    // 別人的機器也不能：host key 已經被 Alice 的隧道釘選 → 拒絕、告訴 Alice（事件 + 通知），票還能再用。
    // Nor another user's machine: its host key is pinned by Alice's tunnel → refused, Alice is told, the ticket stays usable.
    drop(rx.try_recv());
    while rx.try_recv().is_ok() {}
    let r = device_post(app, &token3, json!({"public_key": lab.keygen("bob-on-alices-pi").public, "hostname": "raspberrypi", "username": "ubuntu", "host_keys": [pi.host_key]})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    assert!(r.text.contains("another Telepy account") && r.text.contains("ssh-keygen -A"), "{}", r.text);
    let r = app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(&alice.token)).await;
    let attempt = r.json.as_array().unwrap().iter().find(|e| e["event"] == "claim_attempt").expect("alice's tunnel logs the attempt");
    assert!(attempt["message"].as_str().unwrap().starts_with("The tunnel raspberrypi of bob pointed at this device's SSH server and was refused (same host key "), "{}", attempt["message"]);
    let mut told = false;
    while let Ok(msg) = rx.try_recv() {
        let v: Value = serde_json::from_str(&msg).unwrap();
        told |= v["message"]["action"] == "DEVICE-CLAIM-ATTEMPT" && v["message"]["by"] == "bob";
    }
    assert!(told, "alice is notified");
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&bob.token)).await.json["tunnels"].as_array().unwrap().len(), 0, "nothing was created for bob");
    // Alice 自己在同一台再跑一次（另一把金鑰）：可以，但回答與票上都說這是同一台。
    // Alice again on the same machine with another key: allowed, but the answer and the ticket say it is the same machine.
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({})).await;
    let (token4, id4) = (r.json["token"].as_str().unwrap().to_string(), r.json["id"].as_str().unwrap().to_string());
    let m = kv(&device_post(app, &token4, json!({"public_key": lab.keygen("pi-second-account").public, "hostname": "raspberrypi", "username": "nobody", "host_keys": [pi.host_key]})).await.text);
    assert_eq!((one(&m, "SAME_MACHINE_AS").as_str(), one(&m, "SAME_MACHINE_ID").as_str()), ("office-pi", tunnel_id.to_string().as_str()), "{m:?}");
    assert_eq!(one(&m, "TUNNEL_NAME"), "raspberrypi");
    let r = app.get(&format!("/api/reverse/join/{id4}"), Some(&alice.token)).await;
    assert_eq!(r.json["same_machine_as"], json!({"id": tunnel_id, "name": "office-pi"}), "{}", r.text);
    let second: i64 = one(&m, "TUNNEL_ID").parse().unwrap();
    // 第二條還沒連過：它送來的金鑰只是未證實，還不算同一台。/ The second one never connected: its keys are unverified only.
    let r = app.get(&format!("/api/reverse/server/{second}/host-key"), Some(&alice.token)).await;
    assert_eq!((r.json["same_machine"].clone(), r.json["unverified"].as_array().unwrap().len()), (json!([]), 1), "{}", r.text);

    // 名稱沿用主機名稱、撞名加 -2；登入失敗會說明原因。/ Hostname naming with a suffix; a failed login is explained.
    let r = app.post("/api/reverse/join", Some(&bob.token), json!({"name": "office-pi"})).await;
    assert_eq!(r.json["name"][0], "A tunnel with this name already exists.", "{}", r.text);
    let other_key = lab.keygen("pi2-device");
    let m = kv(&device_post(app, &token3, json!({"public_key": other_key.public, "hostname": "office-pi", "username": "nobody"})).await.text);
    assert_eq!(one(&m, "TUNNEL_NAME"), "office-pi-2");
    let tid: i64 = one(&m, "TUNNEL_ID").parse().unwrap();
    let pi2 = lab.machine("pi2", &[("ubuntu", &[&lab.service]), ("nobody", &[])], false).await;
    lab.connect_joined(tid, &other_key, one(&m, "REVERSE_PORT").parse().unwrap(), &pi2, &m["HOST_KEY"]).await;
    let m = wait_phase(app, &token3, "failed").await;
    assert!(one(&m, "DETAIL").contains("did not accept Telepy's key for nobody"), "{m:?}");

    // Bob 的這一條再加入一次（新票、同一把金鑰），帶著沒人檢查過的 `--name`，又說自己是 Alice 的那台機器：照樣被拒，而
    // Alice 的紀錄裡寫的是 Bob 那條通道自己的名稱。已經有的通道不改名，裝置送來的名稱不檢查、也到不了別人的紀錄。
    // Bob's tunnel joins once more (a new ticket, the same key) with a `--name` nobody checked, claiming to be Alice's
    // machine: refused all the same, and Alice's log names Bob's tunnel by its own name. A tunnel that exists is not
    // renamed, and the name its device sends is neither checked nor does it reach anybody else's log.
    let token5 = app.post("/api/reverse/join", Some(&bob.token), json!({})).await.json["token"].as_str().unwrap().to_string();
    let r = device_post(app, &token5, json!({"public_key": other_key.public, "hostname": "office-pi", "username": "nobody", "name": "open http://elsewhere.example now", "host_keys": [pi.host_key]})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    assert!(r.text.contains("another Telepy account"), "{}", r.text);
    let r = app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(&alice.token)).await;
    let attempts: Vec<&str> = r.json.as_array().unwrap().iter().filter(|e| e["event"] == "claim_attempt").filter_map(|e| e["message"].as_str()).collect();
    assert!(attempts.iter().any(|m| m.contains("The tunnel office-pi-2 of bob pointed at")) && !r.text.contains("elsewhere.example"), "{attempts:?}");

    // 撤銷與無效 token。/ Revocation and unknown tokens.
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({})).await;
    let (tok, tid) = (r.json["token"].as_str().unwrap().to_string(), r.json["id"].as_str().unwrap().to_string());
    assert_eq!(app.delete(&format!("/api/reverse/join/{tid}"), Some(&bob.token)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(&format!("/api/reverse/join/{tid}"), Some(&alice.token)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(device_post(app, &tok, json!({"public_key": lab.keygen("x").public, "username": "ubuntu"})).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get("/api/join/tpj_nope/status", None).await.status, StatusCode::NOT_FOUND);
}

/// 精簡裝置（OpenWrt 的 uclient-fetch）需要的那些：`?soft=1` 把狀態碼放進 body、不看 Content-Type 的註冊、預檢用的
/// `/api/join/gateway`、回應丟了之後再拿一次的 `/config`，以及腳本回報的環境記在票、事件與隧道上。
/// What a minimal device (OpenWrt's uclient-fetch) needs: `?soft=1`, registration regardless of Content-Type, the
/// public `/api/join/gateway` for the preflight, `/config` after a lost answer, and the facts on ticket, event and tunnel.
#[tokio::test]
async fn soft_answers_gateway_info_config_recovery_and_facts() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;

    // 預檢資料：公開、不用 token；soft 時第一行 STATUS=200。/ Public gateway facts; STATUS first with soft.
    let r = app.get("/api/join/gateway", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let m = kv(&r.text);
    assert_eq!(one(&m, "GATEWAY_PORT"), lab.gw_port.to_string());
    assert_eq!(one(&m, "GATEWAY_USER"), "telepy");
    assert!(m.get("HOST_KEY").is_some_and(|k| !k.is_empty()) && one(&m, "WS_URL").starts_with("ws://"), "{}", r.text);
    let r = app.get("/api/join/gateway?soft=1", None).await;
    assert!(r.text.starts_with("STATUS=200\nGATEWAY_HOST="), "{}", r.text);
    // 網站設定了載體的 User-Agent 才送 CARRIER_UA，編成放哪都不必加引號的樣子。
    // CARRIER_UA only when the site sets a carrier User-Agent, encoded so it needs no quoting anywhere.
    assert!(m.get("CARRIER_UA").is_none(), "{}", r.text);
    let set = app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": "Corp-Allowed/3.1 (lab; x)"})).await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    let r = app.get("/api/join/gateway", None).await;
    assert_eq!(one(&kv(&r.text), "CARRIER_UA"), "Corp-Allowed/3.1%20%28lab%3B%20x%29", "{}", r.text);
    app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": ""})).await;

    // soft 的錯誤：200 + STATUS=404 + ERROR。/ A soft error: 200 with STATUS=404.
    let r = app.get("/api/join/tpj_nope/status?soft=1", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.text.starts_with("STATUS=404\nERROR="), "{}", r.text);
    assert_eq!(app.get("/api/join/tpj_nope/config", None).await.status, StatusCode::NOT_FOUND);

    let token = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt"})).await.json["token"].as_str().unwrap().to_string();
    assert_eq!(app.get(&format!("/api/join/{token}/config"), None).await.status, StatusCode::CONFLICT, "not registered yet");

    // uclient-fetch 的 POST：x-www-form-urlencoded、看不到狀態碡 → soft。/ A uclient-fetch style POST: form content type + soft.
    let key = lab.keygen("wrt-device");
    let body = json!({"public_key": key.public, "hostname": "GL-AR750S", "username": "root", "ssh_port": 22, "os": "Linux mips",
        "facts": {"shell": "ash (BusyBox v1.36.1)", "client": "OpenSSH_8.9p1", "server": "Dropbear 2022.82", "init": "procd", "keepalive": "tcp", "http": "uclient-fetch", "transport": "auto", "carrier": "binary armv7-unknown-linux-musleabihf", "compat": ["no_server_alive"], "token": "leak?"}});
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/join/{token}?soft=1"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap();
    let reg = app.send(req).await;
    assert_eq!(reg.status, StatusCode::OK, "{}", reg.text);
    assert!(reg.text.starts_with("STATUS=201\n"), "{}", reg.text);
    let m = kv(&reg.text);
    assert_eq!(one(&m, "TUNNEL_NAME"), "wrt");
    assert_eq!(one(&m, "USERNAME"), "root");
    let tunnel_id: i64 = one(&m, "TUNNEL_ID").parse().unwrap();

    // 回應丟了：同一張票再拿一次設定，內容相同。/ Lost answer: the config comes again, identical.
    let again = app.get(&format!("/api/join/{token}/config"), None).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text);
    let m2 = kv(&again.text);
    for k in ["TUNNEL_ID", "INSTALL_ID", "SERVICE_KEY", "GATEWAY_HOST", "GATEWAY_PORT", "WEB_URL", "USERNAME"] {
        assert_eq!(one(&m, k), one(&m2, k), "{k}");
    }
    assert_eq!(m.get("HOST_KEY"), m2.get("HOST_KEY"));
    // 再 POST 同一張票 = 已用過（不會建第二條隧道）。/ Posting again is refused; no second tunnel.
    let dup = device_post(app, &token, json!({"public_key": key.public, "username": "root"})).await;
    assert_eq!(dup.status, StatusCode::CONFLICT);
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&alice.token)).await.json["tunnels"].as_array().unwrap().len(), 1);

    // 腳本回報的環境：票上有（白名單，token 欄位丟掉）、事件一句話、隧道的 device-install 也有。
    // The facts: on the ticket (allow-listed), in the event line, on the tunnel's device-install view.
    let t = app.state.join.by_token(&token).unwrap();
    let facts = t.facts.expect("facts recorded");
    assert_eq!(facts["server"], "Dropbear 2022.82");
    assert_eq!(facts["compat"], json!(["no_server_alive"]));
    assert_eq!(facts["carrier"], "binary armv7-unknown-linux-musleabihf", "which web-port carrier was installed is recorded");
    assert!(facts.get("token").is_none());
    let web = app.get(&format!("/api/reverse/join/{}", t.id), Some(&alice.token)).await;
    assert_eq!(web.json["facts"]["init"], "procd", "{}", web.text);
    let events = app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(&alice.token)).await;
    let join_msg = events.json.as_array().unwrap().iter().find(|e| e["event"] == "join").unwrap()["message"].as_str().unwrap().to_string();
    assert!(join_msg.contains("found: \"ash (BusyBox v1.36.1), OpenSSH_8.9p1 → Dropbear 2022.82, procd, keepalive tcp, compat: no_server_alive\")"), "{join_msg}");
    let view = app.get(&format!("/api/reverse/server/{tunnel_id}/device-install"), Some(&alice.token)).await;
    assert_eq!(view.json["join"]["facts"]["client"], "OpenSSH_8.9p1", "{}", view.text);
    assert!(view.json["join"]["summary"].as_str().unwrap().contains("compat: no_server_alive"));
    assert!(view.json["join"]["at"].is_string());

    // 非 JSON 的 body：清楚的 400。/ A body that is not JSON: a clear 400.
    let token2 = app.post("/api/reverse/join", Some(&alice.token), json!({})).await.json["token"].as_str().unwrap().to_string();
    let req = Request::builder().method(Method::POST).uri(format!("/api/join/{token2}")).body(Body::from("public_key=ssh-ed25519")).unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.text.contains("not JSON"), "{}", r.text);
    assert!(app.state.join.by_token(&token2).unwrap().open(), "a bad body does not consume the ticket");
}

/// 自動的票：腳本說它實際裝了什麼（沒有 python3 = 只走 SSH 的 port），就記那個；舊腳本沒說就記票上的。
/// An automatic ticket: what the script says it installed is recorded (no python3 = the SSH port only); an older
/// script that says nothing gets the ticket's way.
#[tokio::test]
async fn an_automatic_join_records_what_was_installed() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    for (name, facts, want) in [("auto-noproxy", json!({"transport": "ssh"}), "ssh"), ("auto-carrier", json!({"transport": "auto"}), "auto"), ("auto-old", json!(null), "auto")] {
        let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": name, "transport": "auto", "key_list": "empty"})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        assert!(r.json["command"].as_str().unwrap().ends_with(" --auto"), "{}", r.json["command"]);
        let token = r.json["token"].as_str().unwrap().to_string();
        let key = lab.keygen(name);
        let reg = device_post(app, &token, json!({"public_key": key.public, "hostname": name, "username": "ubuntu", "ssh_port": 22, "facts": facts})).await;
        assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
        let id: i64 = one(&kv(&reg.text), "TUNNEL_ID").parse().unwrap();
        let t = telepy_server::db::tunnels::by_id(&app.state.db, id).await.unwrap().unwrap();
        assert_eq!(t.way_in.as_deref(), Some(want), "{name}");
    }
}

/// 裝置端載體的端點：快取裡有的照給（sha256 / 大小 / 本體 + 標頭），沒有預編的平台 404，抓不到（release 頁連不上）503；
/// 都是裝置看得懂的 KEY=value（`?soft=1` 時狀態碼進第一行）。/ The carrier endpoints: a cached binary is served with its
/// sha256; an unknown target is 404; a target the server cannot fetch is 503; KEY=value lines, soft when asked.
#[tokio::test]
async fn carrier_endpoints_serve_the_cache_and_say_when_there_is_none() {
    let app = common::spawn().await;
    let target = "x86_64-unknown-linux-musl";
    let dir = app.state.config.carrier_dir.join(target);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("telepy-carrier"), b"#!/bin/sh\necho fake carrier\n").unwrap();
    let want = telepy_server::carriers::sha256_hex(b"#!/bin/sh\necho fake carrier\n");
    let r = app.get(&format!("/api/join/carrier/{target}/sha256?soft=1"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.text, format!("STATUS=200\nSHA256={want}\nSIZE={}\nFILE=telepy-carrier\n", "#!/bin/sh\necho fake carrier\n".len()), "{}", r.text);
    let r = app.get(&format!("/api/join/carrier/{target}"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.text, "#!/bin/sh\necho fake carrier\n");
    assert_eq!(r.headers.get("x-telepy-sha256").and_then(|v| v.to_str().ok()), Some(want.as_str()));
    assert_eq!(r.headers.get("content-type").and_then(|v| v.to_str().ok()), Some("application/octet-stream"));
    // 沒有這個平台的預編版本。/ No prebuilt binary for this target.
    let r = app.get("/api/join/carrier/mips-unknown-linux-musl/sha256?soft=1", None).await;
    assert!(r.text.starts_with("STATUS=404\nERROR=no carrier is built for mips-unknown-linux-musl"), "{}", r.text);
    assert_eq!(app.get("/api/join/carrier/mips-unknown-linux-musl", None).await.status, StatusCode::NOT_FOUND);
    // 有這個平台、但快取沒有、release 頁連不上：503，說明原因；第二次直接從記憶裡回答。/ Known target, nothing cached, release page unreachable: 503.
    let r = app.get("/api/join/carrier/aarch64-unknown-linux-musl/sha256?soft=1", None).await;
    assert!(r.text.starts_with("STATUS=503\nERROR=cannot fetch the carrier for aarch64-unknown-linux-musl"), "{}", r.text);
    let r = app.get("/api/join/carrier/aarch64-unknown-linux-musl", None).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(r.text.contains("not retried for 10 min"), "{}", r.text);
}

/// 一行加入送來的 host key 不能替別台機器宣告主人：bob 把 alice 那台（還沒連過）的公開 host key 貼進自己的加入，
/// 以前會直接釘選在 bob 的通道上，alice 自己的通道之後連那台就被當成「別人的機器」擋掉。現在那只是未證實，
/// alice 照常連上、釘選；bob 那條在第一次真的握手時看到的是他自己機器的金鑰。
/// Host keys sent at join can't claim someone else's machine: bob pasted the public host key of alice's machine (not
/// connected yet) into his own join, which pinned it on his tunnel, and alice's own tunnel was then refused as "another
/// account's machine". Now it is only unverified: alice connects and pins as usual.
#[tokio::test]
async fn host_keys_sent_at_join_claim_nothing_until_a_connection_proves_them() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let pi = lab.machine("pi", &[("ubuntu", &[&lab.service])], false).await;

    // bob 的加入帶著 alice 那台的 host key。/ bob's join carries the host key of alice's machine.
    let token = app.post("/api/reverse/join", Some(&bob.token), json!({"name": "bobs-box"})).await.json["token"].as_str().unwrap().to_string();
    let reg = device_post(app, &token, json!({"public_key": lab.keygen("bobs-box").public, "hostname": "bobs-box", "username": "ubuntu", "host_keys": [pi.host_key]})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let bobs: i64 = one(&kv(&reg.text), "TUNNEL_ID").parse().unwrap();
    let r = app.get(&format!("/api/reverse/server/{bobs}/host-key"), Some(&bob.token)).await;
    assert_eq!(r.json["pinned"].as_array().unwrap().len(), 0, "nothing pinned on bob's word alone: {}", r.text);

    // alice 自己的通道連那台：照常，釘選的是 alice 的。/ alice's own tunnel to it works and pins.
    let dev = lab.device(&alice, "pi", &pi).await;
    lab.username(&alice, &dev, "ubuntu").await;
    // 後端登入裝置（握手 + 認領檢查）。/ The backend logs in to the device (handshake + claim check).
    let conn = telepy_server::ssh::device::connect(&app.state, "ubuntu", dev.at()).await;
    assert!(conn.is_ok(), "alice reaches her own machine: {:?}", conn.err());
    let r = app.get(&format!("/api/reverse/server/{}/host-key", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!((r.json["pinned"].as_array().unwrap().len(), r.json["refused_claim"].is_null()), (1, true), "{}", r.text);
}

/// 通道頁的「重新加入這條通道」：發出來的指令只認那條通道的金鑰。別條通道的金鑰、新的金鑰都拒絕（409，說是哪條通道），
/// 不另開通道、也不動任何通道的金鑰，而且那張指令還能用；對的金鑰落回同一條通道。看不到的人發不出來。
/// "Rejoin this tunnel" on the tunnel's page: the command accepts that tunnel's key only. Another tunnel's key or a
/// new key is refused (409, naming the tunnel) without a new tunnel or a changed key, and the command stays usable;
/// the right key lands on the same tunnel. Someone who cannot see the tunnel cannot mint one.
#[tokio::test]
async fn a_rejoin_command_accepts_its_own_tunnel_only() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let mut ids = Vec::new();
    let mut keys = Vec::new();
    for name in ["rejoin-a", "rejoin-b"] {
        let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": name, "key_list": "empty"})).await;
        let token = r.json["token"].as_str().unwrap().to_string();
        let key = lab.keygen(name);
        let reg = device_post(app, &token, json!({"public_key": key.public, "hostname": name, "username": "ubuntu", "facts": {"transport": "ssh"}})).await;
        assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
        ids.push(one(&kv(&reg.text), "TUNNEL_ID").parse::<i64>().unwrap());
        keys.push(key);
    }
    let (a, b) = (ids[0], ids[1]);
    let count = || async { sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM authorized_keys_reverseserverauthorizedkeys").fetch_one(&app.state.db.read).await.unwrap() };
    let before = count().await;

    assert_eq!(app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(&bob.token), json!({})).await.status, StatusCode::NOT_FOUND);
    // 只有擁有者：ADMIN 分享對象能管通道，但不能在裝置上重新加入（擁有者 2026-12-21 定的）。
    // The owner only: an ADMIN sharee manages the tunnel but may not rejoin it on the device (the owner's call, 2026-12-21).
    let shared = app.post(&format!("/tunnels/share/{a}"), Some(&alice.token), json!({"shared_with_user_id": bob.id, "permission_type": "ADMIN", "allowed_target_username_ids": []})).await;
    assert!(shared.status.is_success(), "{}", shared.text);
    let refused = app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(&bob.token), json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    assert!(refused.text.contains("owner"), "{}", refused.text);
    // 舊的 tunnels:manage token 照樣能發（它包含 tunnels:join）。/ An older tunnels:manage token still may (it includes tunnels:join).
    let tok = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "manage", "scopes": ["tunnels:manage"], "expires_at": (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339()})).await;
    assert_eq!(tok.status, StatusCode::CREATED, "{}", tok.text);
    assert_eq!(tok.json["token"]["scopes"], json!(["tunnels:join", "tunnels:manage"]), "listed with what it includes: {}", tok.text);
    let by_token = app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(tok.json["secret"].as_str().unwrap()), json!({})).await;
    assert_eq!(by_token.status, StatusCode::CREATED, "{}", by_token.text);
    // 限定在這條通道的 token：能發它的重新加入，也能跟到底、取消；新加入的票它發不出也看不到。
    // A token limited to this tunnel: mints its rejoin and may follow and cancel it; new joins it can neither make nor see.
    let limited = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "only a", "scopes": ["tunnels:join"], "tunnel_ids": [a], "expires_at": (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339()})).await;
    assert_eq!(limited.status, StatusCode::CREATED, "{}", limited.text);
    let lim = limited.json["secret"].as_str().unwrap().to_string();
    let mine = app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(&lim), json!({})).await;
    assert_eq!(mine.status, StatusCode::CREATED, "{}", mine.text);
    let mine_id = mine.json["id"].as_str().unwrap().to_string();
    assert_eq!(app.get(&format!("/api/reverse/join/{mine_id}"), Some(&lim)).await.json["phase"], "waiting");
    let new_join = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "x"})).await;
    let new_id = new_join.json["id"].as_str().unwrap().to_string();
    let seen = app.get(&format!("/api/reverse/join/{new_id}"), Some(&lim)).await;
    assert_eq!((seen.status, seen.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_tunnels")), "{}", seen.text);
    assert_eq!(app.delete(&format!("/api/reverse/join/{new_id}"), Some(&lim)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.delete(&format!("/api/reverse/join/{mine_id}"), Some(&lim)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.delete(&format!("/api/reverse/join/{new_id}"), Some(&alice.token)).await.status, StatusCode::NO_CONTENT);
    let r = app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!((r.json["rejoin"].as_i64(), r.json["tunnel_name"].as_str(), r.json["level"].is_null()), (Some(a), Some("rejoin-a"), true), "{}", r.json);
    assert!(r.json["command"].as_str().unwrap().ends_with(" --via-ssh"), "the tunnel's own way in: {}", r.json["command"]);
    // 換成容器的指令不帶 sudo；現在是系統服務的例外，只有 root 換得掉它。/ The container commands carry no sudo, but for a
    // tunnel that runs as a system service now: only root can replace that one.
    assert!(r.json["command_docker"].as_str().unwrap().contains("| sh -s"), "{}", r.json);
    // OpenWrt：指令是 wget、不帶 sudo（原廠映像沒有 curl 也沒有 sudo）；加入時回報的 os 認出路由器。/ OpenWrt: wget and no sudo
    // (a stock image has neither curl nor sudo); the router is recognised by what its join reported.
    let router = r.json["command_openwrt"].as_str().unwrap();
    assert_eq!(router, format!("wget -O- '{}' | sh -s -- --token {} --via-ssh", r.json["install_url"].as_str().unwrap(), r.json["token"].as_str().unwrap()));
    assert!(r.json["service"].is_null() && r.json.get("openwrt").is_none(), "one field says which kind: {}", r.json);
    // 這台裝置是什麼（每天一次的裝置資訊）只在沒有更有力的說法時才算。`a` 是用加入腳本加入的（不是 PowerShell）：裝置資訊
    // 說 Windows 也還是 sh。精靈裝的、沒盤點過的 `pc` 只有裝置資訊知道：回答與裝置安裝的檢視說同一件事（網頁在開票前讀後者）。
    // What the device is (the daily facts) counts only when nothing stronger speaks. `a` was joined with the join script
    // (not PowerShell): sh even when its facts say Windows. `pc`, installed by the wizard and never surveyed, is known by
    // its facts alone: the answer and the device-install view say the same (the page reads the latter before a ticket).
    let pc = telepy_server::db::tunnels::create(&app.state.db, telepy_server::db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "rejoin-pc", key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIrejoinpc0000000000000000000000000000000000 pc", reverse_port: 61234, description: None }).await.unwrap().id;
    let at = telepy_server::util::now_db();
    let facts = json!({"os": "Microsoft Windows 11 Pro 10.0.26100", "kernel": "Windows 10.0.26100"}).to_string();
    for tunnel in [a, pc] {
        telepy_server::db::periods::open(&app.state.db, &telepy_server::db::periods::Opening { tunnel_id: tunnel, at: &at, ip: "192.168.167.1", public: false, transport: "tcp", tls: None }).await.unwrap();
        telepy_server::db::periods::probed(&app.state.db, tunnel, &at, &telepy_server::db::periods::Probed { facts: Some(facts.clone()), ..Default::default() }, &at).await.unwrap();
    }
    for (tunnel, kind) in [(a, None), (pc, Some("windows"))] {
        let view = app.get(&format!("/api/reverse/server/{tunnel}/device-install"), Some(&alice.token)).await;
        let ticket = app.post(&format!("/api/reverse/server/{tunnel}/rejoin"), Some(&alice.token), json!({})).await;
        assert_eq!((ticket.json["service"].as_str(), view.json["service"].as_str()), (kind, kind), "tunnel {tunnel}: {} {}", ticket.text, view.json["service"]);
        assert_eq!(app.delete(&format!("/api/reverse/join/{}", ticket.json["id"].as_str().unwrap()), Some(&alice.token)).await.status, StatusCode::NO_CONTENT);
    }
    common::delete_tunnel(&app.state, pc).await;
    let install = telepy_server::db::device_install::ensure(&app.state.db, a).await.unwrap();
    telepy_server::db::device_install::record_join_facts(&app.state.db, a, r#"{"os": "OpenWrt 23.05.5", "init": "procd"}"#).await.unwrap();
    let seen = json!([{"account": "ubuntu", "platform": "posix", "os": "Linux", "error": null, "items": [{"kind": "found", "what": "systemd", "detail": format!("telepy-{install}.service")}]}]).to_string();
    telepy_server::db::device_install::record_survey(&app.state.db, a, Some(&seen), None).await.unwrap();
    let sys = app.post(&format!("/api/reverse/server/{a}/rejoin"), Some(&alice.token), json!({})).await;
    assert_eq!((sys.json["level"].as_str(), sys.json["service"].as_str()), (Some("system"), Some("openwrt")), "{}", sys.text);
    assert!(sys.json["command_openwrt"].as_str().unwrap().contains("' | sh -s -- "), "no sudo on a router, whatever the level: {}", sys.json);
    for (field, service) in [("command_docker", "docker"), ("command_compose", "compose")] {
        let c = sys.json[field].as_str().unwrap();
        assert!(c.contains("| sudo sh -s") && c.ends_with(&format!("--service {service}")), "{c}");
    }
    let token = r.json["token"].as_str().unwrap().to_string();

    let key_b_before = telepy_server::db::tunnels::by_id(&app.state.db, b).await.unwrap().unwrap().key;
    for other in [keys[1].public.clone(), lab.keygen("rejoin-new").public] {
        let refused = device_post(app, &token, json!({"public_key": other, "hostname": "x", "username": "ubuntu"})).await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
        assert!(refused.text.contains("'rejoin-a'") && refused.text.contains("nothing was changed"), "{}", refused.text);
    }
    assert_eq!(count().await, before, "no new tunnel");
    // 網頁看得到裝置那邊被拒的原因（票還在等）。/ The page sees why the device was refused (the ticket still waits).
    let id = r.json["id"].as_str().unwrap();
    let seen = app.get(&format!("/api/reverse/join/{id}"), Some(&alice.token)).await;
    assert_eq!(seen.json["phase"], "waiting", "{}", seen.text);
    assert!(seen.json["detail"].as_str().unwrap_or("").contains("'rejoin-a'"), "{}", seen.text);
    assert_eq!(telepy_server::db::tunnels::by_id(&app.state.db, b).await.unwrap().unwrap().key, key_b_before, "no key changed");

    let ok = device_post(app, &token, json!({"public_key": keys[0].public, "hostname": "rejoin-a", "username": "ubuntu"})).await;
    assert_eq!(ok.status, StatusCode::CREATED, "the command was still usable: {}", ok.text);
    assert_eq!(one(&kv(&ok.text), "TUNNEL_ID").parse::<i64>().unwrap(), a);
    assert_eq!(count().await, before);
}

/// 裝置端用 body 帶 token 的那三個端點（網址裡沒有 token）。/ The device endpoints that take the token in the body.
async fn device_call(app: &TestApp, path: &str, body: Value) -> Resp {
    let req = Request::builder().method(Method::POST).uri(path).header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())).unwrap();
    app.send(req).await
}

/// 「重開機」：一份新的記憶體，從同一個資料庫載回來。/ A "restart": fresh memory loaded from the same database.
async fn reloaded(app: &TestApp) -> telepy_server::join::JoinTickets {
    app.state.join.flushed().await;
    let fresh = telepy_server::join::JoinTickets::default();
    fresh.attach(app.state.db.clone()).await.unwrap();
    fresh
}

#[tokio::test]
async fn join_commands_survive_a_restart_and_keep_the_token_out_of_urls() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let r = app.post("/api/reverse/join", Some(&web), json!({"name": "kept"})).await;
    let token = r.json["token"].as_str().unwrap().to_string();
    let id = r.json["id"].as_str().unwrap().to_string();
    // OpenAPI 說的形狀：票的欄位就在最上層。/ The documented shape: the ticket's fields at the top level.
    assert_eq!((r.json["id"].is_string(), r.json["phase"].as_str()), (true, Some("waiting")), "{}", r.text);

    // 重開機後票還在、還能用。/ After a restart the command is still there and still works.
    let after = reloaded(&app).await;
    let t = after.by_token(&token).expect("the ticket survives a restart");
    assert_eq!((t.id.as_str(), t.phase), (id.as_str(), telepy_server::join::Phase::Waiting));

    // token 在 body：沒帶就 400，帶了跟舊的網址版一樣。/ The token in the body: 400 without, otherwise as the URL form.
    let none = device_call(&app, "/api/join/status", json!({})).await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST, "{}", none.text);
    let st = device_call(&app, "/api/join/status", json!({"token": token})).await;
    assert_eq!((st.status, one(&kv(&st.text), "PHASE")), (StatusCode::OK, "waiting".to_string()), "{}", st.text);
    let key = common::device_key("kept-device");
    let (reg, lines) = common::lines_of(&app, device_call(&app, "/api/join/register", json!({"token": token, "public_key": key, "hostname": "kept", "username": "pi", "facts": {"transport": "ssh"}}))).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let tunnel = one(&kv(&reg.text), "TUNNEL_ID");
    // 登記的是裝置，要它來的是拿指令的那個人：那一行說的是那個人。/ The device registers; whoever took the command had it do so, and the line names them.
    let made = common::line("tunnel_created", format!("admin created the tunnel kept (reverse port {}) with a one-command install, for the login account pi", one(&kv(&reg.text), "REVERSE_PORT")));
    assert!(lines.contains(&made[0]), "{lines:?}");
    let cfg = device_call(&app, "/api/join/config", json!({"token": token})).await;
    assert_eq!((cfg.status, one(&kv(&cfg.text), "TUNNEL_ID")), (StatusCode::OK, tunnel.clone()), "{}", cfg.text);
    assert_eq!(device_call(&app, "/api/join/register", json!({"token": token, "public_key": key, "username": "pi"})).await.status, StatusCode::CONFLICT, "still single use");

    // 註冊過的也記得（重開後照樣查得到、通道照樣對得上）。/ A registered one is remembered too.
    let after = reloaded(&app).await;
    let t = after.by_token(&token).unwrap();
    assert_eq!((t.phase, t.tunnel_id.map(|i| i.to_string())), (telepy_server::join::Phase::Registered, Some(tunnel)));
    // 撤銷 / 過期的會從資料庫消失。/ Revoked ones leave the database.
    let other = app.post("/api/reverse/join", Some(&web), json!({})).await;
    let other_token = other.json["token"].as_str().unwrap().to_string();
    assert_eq!(app.delete(&format!("/api/reverse/join/{}", other.json["id"].as_str().unwrap()), Some(&web)).await.status, StatusCode::NO_CONTENT);
    assert!(reloaded(&app).await.by_token(&other_token).is_none(), "a cancelled command stays cancelled after a restart");
}

#[tokio::test]
async fn a_known_public_key_changes_an_existing_tunnel_only_once_verified() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let key = common::device_key("known-key");
    let first = app.post("/api/reverse/join", Some(&web), json!({"name": "known"})).await.json["token"].as_str().unwrap().to_string();
    let reg = device_post(&app, &first, json!({"public_key": key, "hostname": "known", "username": "pi", "facts": {"transport": "ssh"}})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let tunnel_id: i64 = one(&kv(&reg.text), "TUNNEL_ID").parse().unwrap();
    let accounts = || async { telepy_server::db::tunnels::usernames_for_tunnel(&app.state.db, tunnel_id).await.unwrap().into_iter().map(|u| u.username).collect::<Vec<_>>() };
    let way_in = || async { telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap().way_in };
    assert_eq!((accounts().await, way_in().await.as_deref().map(str::to_string)), (vec!["pi".to_string()], Some("ssh".to_string())), "a new tunnel takes its settings at once");

    // 登記之後擁有者換了裝置金鑰：連上來的會是別台機器，這張票不拿它當驗證過。/ The owner replaced the device key after the
    // registration: what connects is another machine, and the command does not verify on it.
    let phase = async |token: &str| one(&kv(&app.get(&format!("/api/join/{token}/status"), None).await.text), "PHASE");
    assert_eq!(phase(&first).await, "registered");
    let rekey = async |key: String| app.patch(&format!("/api/reverse/server/keys/{tunnel_id}"), Some(&web), json!({"key": key})).await;
    assert_eq!(rekey(common::device_key("another-machine")).await.status, StatusCode::OK);
    assert_eq!(phase(&first).await, "failed");
    assert_eq!(rekey(key.clone()).await.status, StatusCode::OK);

    // 另一張票、同一把公鑰（公鑰誰都可能知道）：通道還是那條，但設定等驗證通過才改。
    // Another command with the same public key (anyone may know it): the same tunnel, settings only once verified.
    let second = app.post("/api/reverse/join", Some(&web), json!({})).await.json["token"].as_str().unwrap().to_string();
    let reg = device_post(&app, &second, json!({"public_key": key, "hostname": "elsewhere", "username": "intruder", "facts": {"transport": "websocket"}})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    assert_eq!(one(&kv(&reg.text), "TUNNEL_ID"), tunnel_id.to_string());
    assert!(!kv(&reg.text).contains_key("LOGIN_TAG"), "a script that doesn't say it uses tags gets none (and its check isn't bound to one)");
    assert_eq!(accounts().await, vec!["pi".to_string()], "no account added before a verified login");
    assert_eq!(way_in().await.as_deref(), Some("ssh"), "the way in is not changed yet");
    assert!(app.state.join.by_token(&second).unwrap().pending.is_some(), "kept until the check");

    // 通道被刪了（port 可能給了別人）：這張票不再驗證，設定也作廢。/ The tunnel deleted (its port may go to
    // someone else): the command is not checked any more and its settings are dropped.
    common::delete_tunnel(&app.state, tunnel_id).await;
    let st = app.get(&format!("/api/join/{second}/status"), None).await;
    let m = kv(&st.text);
    assert_eq!(one(&m, "PHASE"), "failed", "{}", st.text);
    assert!(one(&m, "DETAIL").contains("deleted"), "{}", st.text);
    assert!(app.state.join.by_token(&second).unwrap().pending.is_none());
}

/// 正在刪除的通道不把服務金鑰交給任何裝置（#734）：重新加入的註冊、加入的設定、安裝腳本都拒絕，詳細資訊不給那行。刪除的
/// 清理已經把它從裝置拿掉，再交出去裝置就會裝回去。刪除沒做完就結束時一切照常。
/// A tunnel being deleted hands its service key to no device (#734): a rejoin registration, the join configuration and
/// the install scripts are refused, and the details leave the line out. The delete's cleanup has taken it off the
/// device; handed out again, the device would put it back. Once the delete ends unfinished, all is as before.
#[tokio::test]
async fn a_tunnel_being_deleted_hands_its_service_key_to_nobody() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "leaving", "key_list": "empty"})).await;
    let token = r.json["token"].as_str().unwrap().to_string();
    let key = lab.keygen("leaving");
    let reg = device_post(app, &token, json!({"public_key": key.public, "hostname": "leaving", "username": "ubuntu", "facts": {"transport": "ssh"}})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let id = one(&kv(&reg.text), "TUNNEL_ID").parse::<i64>().unwrap();
    let r = app.post(&format!("/api/reverse/server/{id}/rejoin"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let rejoin = r.json["token"].as_str().unwrap().to_string();

    let tunnel = telepy_server::db::tunnels::by_id(&app.state.db, id).await.unwrap().unwrap();
    // 金鑰正在交給裝置（一個加入或腳本拿著它）：刪除等它交完。/ The key is being handed to a device (a join or a
    // script holds it): the delete waits until that is done.
    let db = app.state.db.clone();
    let handing = operation::take(&db, &tunnel, Kind::HandKey).await.expect("no delete running yet");
    let mut deleting = Box::pin(operation::take(&db, &tunnel, Kind::Delete));
    assert!(tokio::time::timeout(Duration::from_millis(200), &mut deleting).await.is_err(), "the delete waits for the key being handed out");
    drop(handing);
    let run = deleting.await.expect("the delete goes on once the key is out");
    let refused = device_post(app, &rejoin, json!({"public_key": key.public, "hostname": "leaving", "username": "ubuntu"})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("being deleted"), "{}", refused.text);
    let config = app.get(&format!("/api/join/{token}/config"), None).await;
    assert_eq!(config.status, StatusCode::CONFLICT, "{}", config.text);
    assert!(!config.text.contains("SERVICE_KEY"), "{}", config.text);
    let script = app.get(&format!("/tunnels/server/script/docker-run/{id}/22"), Some(&alice.token)).await;
    assert_eq!((script.status, script.json["code"].as_str()), (StatusCode::CONFLICT, Some("deleting")), "{}", script.text);
    let details = app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!(details.status, StatusCode::OK, "{}", details.text);
    assert!(details.json["service_key"].is_null(), "{}", details.json["service_key"]);

    // 刪除沒做完就結束：照常。/ The delete ends unfinished: as before.
    drop(run);
    let config = app.get(&format!("/api/join/{token}/config"), None).await;
    assert_eq!(config.status, StatusCode::OK, "{}", config.text);
    assert!(config.text.contains("SERVICE_KEY="), "{}", config.text);
    let script = app.get(&format!("/tunnels/server/script/docker-run/{id}/22"), Some(&alice.token)).await;
    assert_eq!(script.status, StatusCode::OK, "{}", script.text);
    assert!(app.get(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await.json["service_key"].is_string());
}

/// `telepy join` 在本機跑時要的票：只收新裝置。已經是通道的機器被拒、什麼都沒動，指令還能用在別台。
/// The ticket `telepy join` asks for on the computer itself: new devices only. A machine that already is a tunnel is
/// refused with nothing changed, and the command still works for another.
#[tokio::test]
async fn a_new_devices_only_command_leaves_an_existing_tunnel_alone() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let web = alice.token.as_str();
    let mint = |new_only: bool| async move { app.post("/api/reverse/join", Some(web), json!({"key_list": "empty", "new_only": new_only})).await };
    let register = |token: String, key: String, name: &'static str| async move { device_post(app, &token, json!({"public_key": key, "hostname": name, "username": "ubuntu", "facts": {"transport": "ssh"}})).await };
    let token_of = |r: &common::Resp| r.json["token"].as_str().unwrap().to_string();

    let (old, new) = (lab.keygen("old-box"), lab.keygen("new-box"));
    let first = mint(false).await;
    assert_eq!(first.json["new_only"], false, "{}", first.text);
    assert_eq!(register(token_of(&first), old.public.clone(), "old-box").await.status, StatusCode::CREATED);

    let guarded = mint(true).await;
    assert_eq!(guarded.json["new_only"], true, "{}", guarded.text);
    let refused = register(token_of(&guarded), old.public.clone(), "old-box").await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("already is the tunnel 'old-box'") && refused.text.contains("telepy rejoin old-box --now") && refused.text.contains("--here") && refused.text.contains("REGISTERED=0"), "{}", refused.text);
    let id = guarded.json["id"].as_str().unwrap();
    assert_eq!(app.get(&format!("/api/reverse/join/{id}"), Some(web)).await.json["phase"], "waiting", "the command stays usable");
    assert_eq!(register(token_of(&guarded), new.public.clone(), "new-box").await.status, StatusCode::CREATED);
}

/// 加入時取的新名稱都問同一個問題（規則，再來是管理員的名單）：主機名稱變成的名稱被擋就換一個，指定的名稱被擋就說
/// 原因、不替它改（票放著的期間名單改了也算），撞名時加的 `-2` 被擋就跳過。被拒絕的票還能用。
/// Every new name a join gives asks the same question (the rule, then the administrators' list): a name made from the
/// hostname that is refused becomes another, a chosen name that is refused is told why and never altered (also when
/// the list changed while the ticket waited), and a refused `-2` on a taken name is passed over. A refused ticket
/// stays usable.
#[tokio::test]
async fn a_join_gives_no_name_the_rule_or_the_list_refuses() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let web = alice.token.as_str();
    let mint = |body: Value| async move { app.post("/api/reverse/join", Some(web), body).await };
    let token_of = |r: &common::Resp| r.json["token"].as_str().unwrap().to_string();
    let admin = lab.admin_token.as_str();
    let set_list = |list: &'static str| async move { app.post("/api/site/settings", Some(admin), json!({"tunnel_names_refused": list})).await };
    let mut n = 0;
    let mut key = || {
        n += 1;
        lab.keygen(&format!("names-{n}")).public
    };

    // 網頁上填的名稱：規則與名單（預設就有 github.com）都在發票時說。/ A name typed in the web: the rule and the list
    // (github.com is on it from the start) both speak when the ticket is made.
    for (name, why) in [("10.0.0.5", "IP address"), ("box-", "End with a letter"), ("localhost", "localhost"), ("GitHub.com", "does not give this name"), ("42", "digits alone")] {
        let r = mint(json!({"name": name})).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["name"][0].as_str().is_some_and(|m| m.contains(why)), "{name}: {}", r.text);
    }

    // 主機名稱變成的名稱。/ Names made from a hostname.
    let r = set_list("github.com, *.corp.example, office-2").await;
    assert_eq!(r.json["values"]["tunnel_names_refused"], "github.com,*.corp.example,office-2", "{}", r.text);
    for (hostname, name) in [("10.0.0.5", "device-10.0.0.5"), ("localhost", "device-localhost"), ("github.com", "github"), ("git.corp.example", "git"), ("office", "office"), ("box-", "box")] {
        let reg = device_post(app, &token_of(&mint(json!({"key_list": "empty"})).await), json!({"public_key": key(), "hostname": hostname, "username": "ubuntu", "facts": {"transport": "ssh"}})).await;
        assert_eq!((reg.status, one(&kv(&reg.text), "TUNNEL_NAME").as_str()), (StatusCode::CREATED, name), "{hostname}: {}", reg.text);
    }
    // 撞名：`office` 被用掉，`office-2` 在名單上，所以是 `office-3`。/ `office` is taken and `office-2` is listed, so `office-3`.
    let reg = device_post(app, &token_of(&mint(json!({"key_list": "empty"})).await), json!({"public_key": key(), "hostname": "office", "username": "ubuntu", "facts": {"transport": "ssh"}})).await;
    assert_eq!(one(&kv(&reg.text), "TUNNEL_NAME"), "office-3", "{}", reg.text);

    // 裝置自己帶的 `--name`：不替它改，說原因，票還能用。/ The device's own `--name`: never altered, the reason is given, the ticket stays usable.
    let ticket = mint(json!({"key_list": "empty"})).await;
    let (token, id) = (token_of(&ticket), ticket.json["id"].as_str().unwrap().to_string());
    let named_key = key();
    let device_key = named_key.clone();
    for (name, why) in [("github.com", "does not give this name"), ("a.corp.example", "does not give this name"), ("10.0.0.5", "IP address"), ("github.com-", "End with a letter"), ("localhost", "localhost")] {
        let bad = device_post(app, &token, json!({"public_key": device_key, "hostname": "named", "username": "ubuntu", "name": name})).await;
        assert!(bad.status == StatusCode::BAD_REQUEST && bad.text.starts_with("ERROR=--name: ") && bad.text.contains(why) && bad.text.contains("REGISTERED=0"), "{name}: {}", bad.text);
    }
    assert_eq!(app.get(&format!("/api/reverse/join/{id}"), Some(web)).await.json["phase"], "waiting", "the command stays usable");
    let reg = device_post(app, &token, json!({"public_key": device_key, "hostname": "named", "username": "ubuntu", "name": "named-by-hand", "facts": {"transport": "ssh"}})).await;
    assert_eq!((reg.status, one(&kv(&reg.text), "TUNNEL_NAME").as_str()), (StatusCode::CREATED, "named-by-hand"), "{}", reg.text);

    // 票上填的名稱在發票時可以，之後管理員把它列進名單：註冊時照現在的名單，不替它改名，說要帶 `--name`；帶了就成。
    // A ticket's name was fine when it was made and the administrators list it afterwards: registration goes by
    // today's list, does not rename it, and says to pass `--name`; with one it goes through.
    let ticket = mint(json!({"name": "lab-nas", "key_list": "empty"})).await;
    assert_eq!(ticket.status, StatusCode::CREATED, "{}", ticket.text);
    let (token, device_key) = (token_of(&ticket), key());
    set_list("lab-*").await;
    let late = device_post(app, &token, json!({"public_key": device_key, "hostname": "nas", "username": "ubuntu"})).await;
    assert!(late.status == StatusCode::BAD_REQUEST && late.text.contains("lab-nas") && late.text.contains("does not give this name") && late.text.contains("--name") && late.text.contains("REGISTERED=0"), "{}", late.text);
    let reg = device_post(app, &token, json!({"public_key": device_key, "hostname": "nas", "username": "ubuntu", "name": "nas-of-the-lab", "facts": {"transport": "ssh"}})).await;
    assert_eq!((reg.status, one(&kv(&reg.text), "TUNNEL_NAME").as_str()), (StatusCode::CREATED, "nas-of-the-lab"), "{}", reg.text);

    // 主機名稱的每一個備用名稱都被擋：說要帶 `--name`。/ Every try for a hostname is refused: it says to pass `--name`.
    set_list("stuck*, device-stuck*").await;
    let stuck = device_post(app, &token_of(&mint(json!({"key_list": "empty"})).await), json!({"public_key": key(), "hostname": "stuck.example", "username": "ubuntu"})).await;
    assert!(stuck.status == StatusCode::BAD_REQUEST && stuck.text.contains("hostname") && stuck.text.contains("--name") && stuck.text.contains("REGISTERED=0"), "{}", stuck.text);

    // 已經有的通道帶著自己的名稱再加入：名單現在擋這個名稱也照樣可以，名稱不變。/ A tunnel that exists joins once more
    // under its own name although the list now refuses it, and keeps the name.
    let r = set_list("named-by-hand").await;
    assert_eq!(r.json["values"]["tunnel_names_refused"], "named-by-hand", "{}", r.text);
    // 名單現在真的擋這個名稱：新的加入帶這個名稱會被拒。/ The list really refuses the name now: a new join with it is refused.
    let fresh = device_post(app, &token_of(&mint(json!({"key_list": "empty"})).await), json!({"public_key": key(), "hostname": "another", "username": "ubuntu", "name": "named-by-hand"})).await;
    assert!(fresh.status == StatusCode::BAD_REQUEST && fresh.text.contains("does not give this name"), "{}", fresh.text);
    let again = device_post(app, &token_of(&mint(json!({"key_list": "empty"})).await), json!({"public_key": named_key, "hostname": "named", "username": "ubuntu", "name": "named-by-hand"})).await;
    assert!(again.status.is_success() && one(&kv(&again.text), "TUNNEL_NAME") == "named-by-hand", "{}", again.text);
}

/// Windows 腳本的 token 檔：讀一次就刪，只收一般檔案；要求權限後接手的那個視窗，指令列上也沒有 token。
/// The Windows script's token file: removed once read, plain files only; and the elevated window that takes over after
/// UAC has no token on its command line either.
#[tokio::test]
async fn the_windows_script_hands_the_token_over_in_a_file() {
    let app = common::spawn().await;
    let text = app.get("/api/join/install.ps1", None).await.text;
    let again = text.lines().find(|l| l.trim_start().starts_with("$again = ")).expect("the relaunch line");
    assert!(again.contains("-TokenFile $handed") && !again.contains("-Token $Token"), "{again}");

    // 真的 PowerShell（PWSH = pwsh 的路徑；沒有就只看上面的文字）。/ A real PowerShell (PWSH = its path; without it only the text above).
    let Ok(pwsh) = std::env::var("PWSH") else { return };
    let dir = std::env::temp_dir().join(format!("telepy-ps-token-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    for (name, body) in [("plain", "  tpj_abc \r\nsecond line\n"), ("target", "tpj_kept\n")] {
        std::fs::write(dir.join(name), body).unwrap();
    }
    std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
    let functions = text.split("# --- HTTP:").next().unwrap();
    let cases = "foreach ($n in 'plain', 'plain', 'folder', 'link') { try { \"$n=\" + (Read-TokenFile (Join-Path $env:HOME $n)) } catch { \"$n!\" + ($_.Exception.Message -replace '.*(cannot read|is a folder|is a link).*', '$1') } }";
    let script = dir.join("cases.ps1");
    std::fs::write(&script, format!("{functions}\n{cases}\n")).unwrap();
    let out = std::process::Command::new(&pwsh).args(["-NoProfile", "-File"]).arg(&script).env("HOME", &dir).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(said.lines().collect::<Vec<_>>(), ["plain=tpj_abc", "plain!cannot read", "folder!is a folder", "link!is a link"], "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!dir.join("plain").exists() && dir.join("target").exists() && dir.join("link").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
