//! 裝置金鑰清單端到端（common::lab）：Telepy 用 russh + SFTP 把使用者金鑰寫進裝置帳號的 authorized_keys，
//! 依擁有者允許的帳號安裝、撤銷分享 / 縮小允許清單 / 移出清單 / 刪金鑰時移除，稽核與移除清單外的金鑰。
//! 每一步都用真的筆電 OpenSSH（經 gateway）確認裝置是否真的接受那把金鑰。
//! End-to-end device key lists on the SSH lab, verified with real laptop logins through the gateway.
use crate::common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{sftp_server_bin, Hop, Lab, LabUser};
use common::wait::{self, LIMIT};
use serde_json::{json, Value};
use telepy_server::operation::{self, Kind};

async fn key_id(lab: &Lab, user: &LabUser) -> i64 {
    let r = lab.app.get("/api/reverse/user/keys", Some(&user.token)).await;
    r.json[0]["id"].as_i64().unwrap()
}

fn path(tunnel_id: i64, rest: &str) -> String {
    format!("/api/reverse/server/{tunnel_id}/{rest}")
}

/// 每個帳號的狀態：`{"ubuntu": "installed", ...}`。
fn targets(entry: &Value) -> Vec<(String, String)> {
    entry["targets"].as_array().unwrap().iter().map(|t| (t["username"].as_str().unwrap().to_string(), t["status"].as_str().unwrap().to_string())).collect()
}

/// 合併檢視裡某帳號的每一列：(state, 擁有者, verified)。隧道自己的服務金鑰（`service` 列）每個帳號都有，不列。
/// Rows of one account in the merged view; the tunnel's own service key (`service`) sits in every account and is left out.
fn view_rows(device: &Value, account: &str) -> Vec<(String, String, bool)> {
    let acct = device["view"]["accounts"].as_array().unwrap().iter().find(|a| a["username"] == account).unwrap_or_else(|| panic!("no {account} in {device}"));
    acct["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["state"] != "service")
        .map(|r| (r["state"].as_str().unwrap().to_string(), r["owner"].as_str().unwrap_or("").to_string(), r["verified"].as_bool().unwrap()))
        .collect()
}

fn view_accounts(device: &Value) -> Vec<String> {
    device["view"]["accounts"].as_array().unwrap().iter().map(|a| a["username"].as_str().unwrap().to_string()).collect()
}

fn rows(v: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
    v.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), *c)).collect()
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[tokio::test]
async fn device_key_list_installs_and_revokes() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let stranger = lab.keygen("stranger");
    // 裝置：兩個帳號都信任服務金鑰（後端靠它管理 authorized_keys）；使用者金鑰只能來自檔案。
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("root", &[&lab.service])], false).await;
    let ubuntu_home = boxm.account_home("ubuntu");
    boxm.account_home("root");
    std::fs::create_dir_all(ubuntu_home.join(".ssh")).unwrap();
    let ak_path = ubuntu_home.join(".ssh/authorized_keys");
    std::fs::write(&ak_path, "# written by hand\n").unwrap();
    std::fs::set_permissions(&ak_path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.username(&alice, &dev, "root").await;
    let (alice_key, bob_key) = (key_id(&lab, &alice).await, key_id(&lab, &bob).await);
    let to_ubuntu = [(Hop::Tunnel(&dev), "ubuntu")];
    let to_root = [(Hop::Tunnel(&dev), "root")];

    // 之前：alice 過得了 gateway，但裝置不認她的金鑰。/ Before: the device does not trust alice.
    assert!(!lab.laptop_exec(&alice, &to_ubuntu, "whoami").await.ok);

    // --- alice 把自己的金鑰放進清單 → 裝進她能用的每個帳號
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["can_manage"], true);
    assert_eq!(r.json["tunnel"]["online"], true);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("root", "pending"), ("ubuntu", "pending")]));
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("root", "installed"), ("ubuntu", "installed")]));
    // 合併檢視：同步時寫過 / 讀過檔，所以是「在裝置上看到了」。/ Merged view: verified on the device by the sync.
    assert_eq!(view_accounts(&r.json), vec!["root", "ubuntu"]);
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "alice", true)]));
    assert!(r.json["view"]["accounts"][1]["checked_at"].is_string(), "{}", r.text);
    let ak = boxm.authorized_keys("ubuntu");
    assert!(ak.starts_with("# written by hand\n"), "{ak}");
    assert!(ak.contains(&format!("{} telepy:alice/alice-laptop", alice.key.bare())), "{ak}");
    // 原本的權限保留；新建的檔案是 0600。/ Mode kept; new files are 0600.
    assert_eq!(std::fs::metadata(&ak_path).unwrap().permissions().mode() & 0o777, 0o640);
    let root_ak = boxm.home.join("root/.ssh/authorized_keys");
    assert_eq!(std::fs::metadata(&root_ak).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(lab.laptop_exec(&alice, &to_ubuntu, "whereami").await.stdout, "ubuntu@box");
    assert_eq!(lab.laptop_exec(&alice, &to_root, "whereami").await.stdout, "root@box");
    // 再同步一次：檔案不變（不會重複加）。/ Idempotent.
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(boxm.authorized_keys("ubuntu"), ak);

    // --- bob：VIEW 分享、只允許 ubuntu；他放自己的金鑰 → 只進 ubuntu
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&bob.token), json!({"user_key_ids": [alice_key]})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_your_key")), "{}", r.text);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&bob.token), json!({"user_key_ids": [bob_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["can_manage"].as_bool(), r.json["accounts"].clone()), (Some(false), json!(["ubuntu"])));
    // 被分享者只看得到自己的。/ Sharees only see their own entries.
    assert_eq!(r.json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(r.json["entries"][0]["mine"], true);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&bob.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "installed")]));
    // 被分享者：只有自己能用的帳號、只有自己的金鑰。/ A sharee: only their accounts and their own keys.
    assert_eq!(view_accounts(&r.json), vec!["ubuntu"]);
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "bob", true)]));
    assert!(boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));
    assert!(!boxm.authorized_keys("root").contains(&bob.key.bare()));
    assert_eq!(lab.laptop_exec(&bob, &to_ubuntu, "whereami").await.stdout, "ubuntu@box");
    assert!(!lab.laptop_exec(&bob, &to_root, "whoami").await.ok);
    // bob 不能動 alice 的、也不能稽核。/ Bob cannot remove alice's entry or audit.
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    // 擁有者看得到全部，也知道每個人怎麼拿到這條通道（bob = 直接分享、VIEW）。被分享者拿不到這份。
    // The owner sees everyone's entries and how each person has the tunnel (bob = a direct VIEW share); sharees get none of it.
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&bob.token)).await;
    assert_eq!(r.json["people"], json!([]), "{}", r.text);
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(r.json["entries"].as_array().unwrap().len(), 2);
    let people = r.json["people"].as_array().unwrap();
    let who = |name: &str| people.iter().find(|p| p["username"] == name).cloned().unwrap_or_default();
    assert_eq!(who("alice")["access"], "owner", "{}", r.text);
    let b = who("bob");
    assert_eq!((b["access"].as_str(), b["permission"].as_str(), b["via_group"].is_null(), b["is_active"].as_bool()), (Some("share"), Some("view"), true, Some(true)), "{}", r.text);
    // 金鑰頁矩陣。/ Keys-page matrix.
    let r = lab.app.get("/api/reverse/user/keys/devices", Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json[0]["role"], "view");
    assert_eq!(r.json[0]["keys"][0]["user_key_id"], bob_key);
    assert_eq!(targets(&r.json[0]["keys"][0]), pairs(&[("ubuntu", "installed")]));

    // --- 縮小允許清單 → bob 的金鑰離開 ubuntu；放回來 → 再裝上
    let allowed = format!("/tunnels/share/{}/{}/allowed-usernames", dev.tunnel_id, bob.id);
    let r = lab.app.patch(&allowed, Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(r.json["removals"][0]["owner"], "bob", "{}", r.text);
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "alice", true), ("removing", "bob", true)]));
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "alice", true)]));
    assert!(!boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));
    assert!(!lab.laptop_exec(&bob, &to_ubuntu, "whoami").await.ok);
    lab.app.patch(&allowed, Some(&alice.token), json!({"allowed_target_username_ids": [ubuntu]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));

    // --- 撤銷分享 → bob 的金鑰離開清單與裝置
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(!boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(r.json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(r.json["removals"], json!([]));

    // --- 稽核：服務金鑰 / Telepy 管理的 / 清單外的；移除清單外的那把
    let ak = boxm.authorized_keys("ubuntu");
    std::fs::write(&ak_path, format!("{ak}no-pty {}\n", stranger.public)).unwrap();
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let acct = r.json["accounts"].as_array().unwrap().iter().find(|a| a["username"] == "ubuntu").unwrap().clone();
    let kinds: Vec<&str> = acct["lines"].as_array().unwrap().iter().map(|l| l["kind"].as_str().unwrap()).collect();
    // service = 這條隧道自己的金鑰（同步裝的）。/ The service line is the tunnel's own key, installed by the sync.
    assert_eq!(kinds, vec!["managed", "service", "unknown"], "{acct}");
    assert_eq!(acct["lines"][0]["owner"], "alice");
    assert_eq!(acct["lines"][0]["in_list"], true);
    assert_eq!(acct["lines"][2]["options"], "no-pty");
    // 讀過檔，合併檢視也看得到服務金鑰與清單外的那把。/ After that read the merged view shows them too.
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "alice", true), ("unknown", "", true)]));
    let fp = |i: usize| acct["lines"][i]["fingerprint"].as_str().unwrap().to_string();
    let remove = format!("/api/reverse/server/{}/authorized-keys/remove", dev.tunnel_id);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp(1)})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("service_key")), "{}", r.text);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp(0)})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("in_key_list")), "{}", r.text);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp(2)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["removed"], 1);
    assert!(!boxm.authorized_keys("ubuntu").contains(&stranger.bare()));

    // --- 移出清單 → 從裝置移除（其他行保留）
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    // 剩下手寫的那行與這條隧道自己的服務金鑰（同步裝的）。/ Left: the hand-written line and the tunnel's own key.
    let own = lab.tunnel_service_key(&dev).await;
    assert_eq!(boxm.authorized_keys("ubuntu"), format!("# written by hand\n{own}\n"));
    assert!(!boxm.authorized_keys("root").contains(&alice.key.bare()));
    assert!(!lab.laptop_exec(&alice, &to_root, "whoami").await.ok);

    // --- 放回去，再刪掉金鑰本身 → 也從裝置移除
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(boxm.authorized_keys("root").contains(&alice.key.bare()));
    // 最後使用：alice 前面經 gateway 登入過。/ Last use was recorded by the gateway.
    let r = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await;
    assert!(r.json[0]["last_used_at"].is_string(), "{}", r.text);
    assert_eq!(r.json[0]["last_used_ip"], "127.0.0.1");
    assert_eq!(r.json[0]["key_type"], "ED25519");
    let r = lab.app.delete(&format!("/api/reverse/user/keys/{alice_key}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(!boxm.authorized_keys("root").contains(&alice.key.bare()));
    assert!(!boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
}

/// 離線裝置：清單照存、狀態 pending，同步回 409；`key_list: "mine"` 建隧道時帶入所有金鑰。
#[tokio::test]
async fn offline_device_and_key_list_seed() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let alice_key = key_id(&lab, &alice).await;
    let dev_key = lab.keygen("offline-box");
    let r = lab
        .app
        .post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "offline", "key": dev_key.public, "reverse_port": common::lab::free_port(), "key_list": "mine"}))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let tid = r.json["id"].as_i64().unwrap();
    let r = lab.app.post("/api/reverse/server/usernames", Some(&alice.token), json!({"reverse_server": tid, "username": "pi"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let r = lab.app.get(&path(tid, "device-keys"), Some(&alice.token)).await;
    assert_eq!(r.json["tunnel"]["online"], false);
    assert_eq!(r.json["my_keys"][0]["in_list"], true);
    assert_eq!(r.json["entries"][0]["user_key_id"], alice_key);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("pi", "pending")]));
    let r = lab.app.post(&path(tid, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("device_offline")), "{}", r.text);
    let r = lab.app.get(&path(tid, "authorized-keys"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    let r = lab.app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "x", "key": lab.keygen("x").public, "reverse_port": common::lab::free_port(), "key_list": "all"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    // 別人看不到這台。/ Strangers get a 404.
    let carol = lab.user("carol").await;
    let r = lab.app.get(&path(tid, "device-keys"), Some(&carol.token)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// 合成一把 Ed25519 公鑰（不用跑 ssh-keygen：只要能解析、指紋各不相同）。/ A parseable, distinct Ed25519 public key.
fn fake_ed25519(i: u32, comment: &str) -> String {
    use base64::Engine;
    let mut blob = Vec::new();
    for part in [&b"ssh-ed25519"[..], &[&i.to_be_bytes()[..], &[7u8; 28][..]].concat()] {
        blob.extend_from_slice(&(part.len() as u32).to_be_bytes());
        blob.extend_from_slice(part);
    }
    format!("ssh-ed25519 {} {comment}", base64::engine::general_purpose::STANDARD.encode(blob))
}

/// 帳號裡有幾百把金鑰：稽核全部列出，批次移除一次改寫檔案，服務金鑰 / 清單上的 / 不存在的列在 skipped。
/// Hundreds of keys in one account: the audit lists them all, a batch removal rewrites the file once.
#[tokio::test]
async fn audit_lists_many_keys_and_removes_a_batch() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("crowd", &[("ubuntu", &[&lab.service])], false).await;
    let home = boxm.account_home("ubuntu");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let fleet: Vec<String> = (0..300).map(|i| fake_ed25519(i, &format!("fleet-{i}"))).collect();
    // 第一把出現兩次（一次帶 options）。/ The first key appears twice, once with options.
    let content = format!("# fleet\n{}\nno-pty {}\n", fleet.join("\n"), fleet[0]);
    std::fs::write(home.join(".ssh/authorized_keys"), content).unwrap();
    let dev = lab.device(&alice, "crowd", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "installed")]), "{}", r.text);

    // 面板的合併檢視：每把一列，重複的行合併並附行數。/ The panel view: one row per key, duplicates counted.
    let view_rows = |r: &common::Resp| r.json["view"]["accounts"][0]["rows"].as_array().unwrap().clone();
    let rows = view_rows(&r);
    assert_eq!(rows.iter().filter(|r| r["state"] == "unknown").count(), 300, "{}", r.text);
    let fleet0 = rows.iter().find(|r| r["comment"] == "fleet-0").unwrap();
    assert_eq!((fleet0["line_count"].as_i64(), fleet0["options"].as_str()), (Some(2), None));

    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let lines = r.json["accounts"][0]["lines"].as_array().unwrap().clone();
    let count = |kind: &str| lines.iter().filter(|l| l["kind"] == kind).count();
    assert_eq!((count("unknown"), count("service"), count("managed")), (301, 1, 1), "the tunnel's own key is the service line");
    let fp_of = |kind: &str| lines.iter().find(|l| l["kind"] == kind).unwrap()["fingerprint"].as_str().unwrap().to_string();
    // fleet-0 … fleet-249；fleet-0 有兩行。/ fleet-0 … fleet-249; fleet-0 is on two lines.
    let fps: Vec<String> = lines.iter().filter(|l| l["kind"] == "unknown").filter_map(|l| l["fingerprint"].as_str().map(str::to_string)).take(250).collect();
    let remove = path(dev.tunnel_id, "authorized-keys/remove");
    let mut batch = fps.clone();
    batch.extend([fp_of("service"), fp_of("managed"), "SHA256:not-there".to_string(), fps[0].clone()]);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprints": batch})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 250 把、251 行（fleet-0 有兩行）；服務金鑰與清單裡的那把被跳過。/ 250 keys on 251 lines; the service key and the listed one are skipped.
    assert_eq!((r.json["keys"].as_i64(), r.json["removed"].as_i64()), (Some(250), Some(251)), "{}", r.text);
    let skipped: Vec<&str> = r.json["skipped"].as_array().unwrap().iter().map(|s| s["code"].as_str().unwrap()).collect();
    assert_eq!(skipped, vec!["service_key", "in_key_list", "not_found"]);
    let ak = boxm.authorized_keys("ubuntu");
    assert!(ak.starts_with("# fleet\n") && !ak.contains(&lab.service.bare()), "{ak}");
    assert_eq!(ak.lines().filter(|l| l.contains("fleet-")).count(), 50, "{ak}");
    assert!(!ak.contains(&fleet[0]) && ak.contains(&fleet[299]));
    assert!(ak.contains(&alice.key.bare()));
    assert_eq!(lab.laptop_exec(&alice, &[(Hop::Tunnel(&dev), "ubuntu")], "whereami").await.stdout, "ubuntu@crowd");
    // 移除時寫檔的內容就是面板看到的（不用再連裝置）。/ The panel shows the file as written, without dialing the device.
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(view_rows(&r).iter().filter(|r| r["state"] == "unknown").count(), 50, "{}", r.text);

    // 只剩不能移的：200、什麼都沒改。/ Nothing removable: 200, file untouched.
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprints": [fp_of("service")]})).await;
    assert_eq!((r.status, r.json["keys"].as_i64()), (StatusCode::OK, Some(0)), "{}", r.text);
    assert_eq!(boxm.authorized_keys("ubuntu"), ak);
    for bad in [json!([]), json!(["SHA256:x", 3]), json!("SHA256:x")] {
        let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprints": bad})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_request")), "{}", r.text);
    }
}

/// 清單上的金鑰可以只裝到選定的帳號：擁有者兩個帳號都能用，金鑰只選 ubuntu → 只進 ubuntu；放寬 → 也進 root；
/// 縮回 → 離開 ubuntu；null → 全部。上限仍是允許清單。
/// A listed key can be limited to chosen accounts; widening installs it there, narrowing removes it.
#[tokio::test]
async fn key_goes_only_to_chosen_accounts() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("picky", &[("ubuntu", &[&lab.service]), ("root", &[&lab.service])], false).await;
    boxm.account_home("ubuntu");
    boxm.account_home("root");
    let dev = lab.device(&alice, "picky", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let root = lab.username(&alice, &dev, "root").await;
    let alice_key = key_id(&lab, &alice).await;
    let to_ubuntu = [(Hop::Tunnel(&dev), "ubuntu")];
    let to_root = [(Hop::Tunnel(&dev), "root")];
    let entry = format!("device-keys/{alice_key}");

    // 壞的選擇：空清單、不是這台的帳號。/ Bad choices: empty, or an account of another device.
    for bad in [json!([]), json!([999_999]), json!("ubuntu")] {
        let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": bad})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_accounts")), "{}", r.text);
    }

    // 只選 ubuntu。/ Only ubuntu.
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [ubuntu]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["entries"][0]["accounts"], json!([ubuntu]));
    assert_eq!(r.json["my_keys"][0]["accounts"], json!([ubuntu]));
    assert_eq!(r.json["account_ids"].as_array().unwrap().len(), 2, "{}", r.text);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "pending")]));
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "installed")]), "{}", r.text);
    assert!(boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(!boxm.authorized_keys("root").contains(&alice.key.bare()));
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("installed", "alice", true)]));
    assert_eq!(view_rows(&r.json, "root"), rows(&[]));
    let ubuntu_rows = r.json["view"]["accounts"].as_array().unwrap().iter().find(|a| a["username"] == "ubuntu").unwrap()["rows"].as_array().unwrap().clone();
    let alice_row = ubuntu_rows.iter().find(|row| row["state"] == "installed").unwrap();
    assert_eq!(alice_row["accounts"], json!([ubuntu]), "{}", r.text);
    assert_eq!(lab.laptop_exec(&alice, &to_ubuntu, "whereami").await.stdout, "ubuntu@picky");
    assert!(!lab.laptop_exec(&alice, &to_root, "whoami").await.ok);
    // 金鑰頁矩陣也帶選擇與帳號 id。/ The keys-page matrix carries the choice and the account ids.
    let r = lab.app.get("/api/reverse/user/keys/devices", Some(&alice.token)).await;
    assert_eq!(r.json[0]["keys"][0]["accounts"], json!([ubuntu]), "{}", r.text);
    assert_eq!(r.json[0]["account_list"].as_array().unwrap().iter().map(|a| a["username"].as_str().unwrap()).collect::<Vec<_>>(), vec!["ubuntu", "root"]);

    // 放寬到兩個。/ Widen to both.
    let r = lab.app.patch(&path(dev.tunnel_id, &entry), Some(&alice.token), json!({"accounts": [root, ubuntu]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("root", "pending"), ("ubuntu", "installed")]));
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(boxm.authorized_keys("root").contains(&alice.key.bare()));
    assert_eq!(lab.laptop_exec(&alice, &to_root, "whereami").await.stdout, "root@picky");

    // 縮回只剩 root：ubuntu 上的變成「移除中」，同步後離開。/ Narrow to root: ubuntu's copy is removed.
    let r = lab.app.patch(&path(dev.tunnel_id, &entry), Some(&alice.token), json!({"accounts": [root]})).await;
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[("removing", "alice", true)]), "{}", r.text);
    assert_eq!(r.json["removals"][0]["username"], "ubuntu");
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(view_rows(&r.json, "ubuntu"), rows(&[]));
    assert!(!boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(boxm.authorized_keys("root").contains(&alice.key.bare()));
    assert!(!lab.laptop_exec(&alice, &to_ubuntu, "whoami").await.ok);

    // null = 全部。/ null = every allowed account.
    let r = lab.app.patch(&path(dev.tunnel_id, &entry), Some(&alice.token), json!({"accounts": null})).await;
    assert_eq!(r.json["entries"][0]["accounts"], Value::Null, "{}", r.text);
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
    // 不在清單上的金鑰：404。/ Not listed: 404.
    let r = lab.app.patch(&path(dev.tunnel_id, "device-keys/424242"), Some(&alice.token), json!({"accounts": null})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
}

/// Windows 裝置：管理員的金鑰寫到共用的 `administrators_authorized_keys`（就地改寫，檔案本身不換），一般帳號照舊。
/// On a Windows device an administrator's keys go to the shared admin file, rewritten in place.
#[tokio::test]
async fn windows_administrators_use_the_shared_admin_file() {
    use std::os::unix::fs::MetadataExt;
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat"], ..Default::default() };
    let boxm = lab.machine_with("winbox", &[("nat", &[&lab.service]), ("guest", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("guest");
    let admin_file = boxm.admin_authorized_keys_path();
    std::fs::write(&admin_file, "# admins only\n").unwrap();
    let inode = std::fs::metadata(&admin_file).unwrap().ino();
    let dev = lab.device(&alice, "winbox", &boxm).await;
    lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "guest").await;
    let alice_key = key_id(&lab, &alice).await;
    let to_nat = [(Hop::Tunnel(&dev), "nat")];

    assert!(!lab.laptop_exec(&alice, &to_nat, "whoami").await.ok);
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("guest", "installed"), ("nat", "installed")]));
    assert_eq!(r.json["platform"]["windows"], true, "{}", r.text);
    let accounts = r.json["view"]["accounts"].as_array().unwrap().clone();
    let nat = accounts.iter().find(|a| a["username"] == "nat").unwrap();
    let guest = accounts.iter().find(|a| a["username"] == "guest").unwrap();
    assert_eq!((nat["windows_admin"].as_bool(), nat["file"].as_str()), (Some(true), Some("%ProgramData%\\ssh\\administrators_authorized_keys")));
    assert_eq!((guest["windows_admin"].as_bool(), guest["file"].as_str()), (Some(false), Some("~/.ssh/authorized_keys")));
    // 管理員的金鑰在共用檔裡（註解保留、檔案就地改寫），不在它自己的 ~/.ssh。/ In the shared file, in place; not in ~/.ssh.
    let admin = boxm.admin_authorized_keys();
    assert!(admin.starts_with("# admins only\n"), "{admin}");
    assert!(admin.contains(&format!("{} telepy:alice/alice-laptop", alice.key.bare())), "{admin}");
    assert_eq!(std::fs::metadata(&admin_file).unwrap().ino(), inode, "the admin file must be rewritten in place");
    assert!(!boxm.authorized_keys("nat").contains(&alice.key.bare()));
    assert!(boxm.authorized_keys("guest").contains(&alice.key.bare()));
    assert_eq!(lab.laptop_exec(&alice, &to_nat, "whereami").await.stdout, "nat@winbox");
    assert_eq!(lab.laptop_exec(&alice, &[(Hop::Tunnel(&dev), "guest")], "whereami").await.stdout, "guest@winbox");

    // 移出清單：從共用檔移除，註解還在。/ Off the list: removed from the shared file, the comment stays.
    lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let admin = boxm.admin_authorized_keys();
    assert!(!admin.contains(&alice.key.bare()), "{admin}");
    assert!(admin.starts_with("# admins only\n"), "{admin}");
    assert!(!lab.laptop_exec(&alice, &to_nat, "whoami").await.ok);
}

/// Windows 上，正被別的程式開著的檔換不掉、也打不開來寫，而那多半只有一下子（sshd 在檢查別人的登入、Telepy 自己正在看它）：
/// 隔一下再試，不是記成失敗、等兩分鐘後的下一次。等的時候有人存了檔，就不拿之前讀到的蓋過去；一直開著的照樣說為什麼，不留下暫存檔。
/// On Windows a file some program has open can't be replaced, nor opened for writing, and mostly that is for a moment (sshd
/// checking somebody's login, Telepy itself looking at it): it is tried again shortly after, instead of counting as failed
/// until the next try two minutes on. Saved by somebody meanwhile, it isn't overwritten with what was read before; one that
/// stays open is said, with why, and no temporary file is left behind.
#[tokio::test]
async fn a_key_file_open_for_a_moment_on_windows_is_tried_again() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat"], ..Default::default() };
    let boxm = lab.machine_with("winbox", &[("nat", &[&lab.service]), ("guest", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    let own_dir = boxm.account_home("guest").join(".ssh");
    std::fs::create_dir_all(&own_dir).unwrap();
    std::fs::write(own_dir.join("authorized_keys"), "# mine\n").unwrap();
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winbox", &boxm).await;
    lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "guest").await;
    let sync = || async {
        lab.app.state.device_keys.kick(dev.tunnel_id);
        telepy_server::device_keys::sync_tunnel(&lab.app.state, dev.tunnel_id, false).await.unwrap()
    };
    let listed = || async { targets(&lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await.json["entries"][0]) };
    let there = || (boxm.admin_authorized_keys().contains(&alice.key.bare()), boxm.authorized_keys("guest").contains(&alice.key.bare()));
    let files = || std::fs::read_dir(&own_dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();

    // 兩個檔各被拒絕兩次：管理員的共用檔是打不開來寫，一般帳號的是換不掉。/ Each file refused twice: the administrators' shared one can't be opened for writing, the plain account's can't be replaced.
    boxm.files_in_use(2, None);
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [key_id(&lab, &alice).await]})).await;
    sync().await;
    assert_eq!(boxm.refused_in_use(), [("administrators_authorized_keys".to_string(), 2), ("authorized_keys".to_string(), 2)]);
    assert_eq!((listed().await, there()), (pairs(&[("guest", "installed"), ("nat", "installed")]), (true, true)));
    assert!(boxm.authorized_keys("guest").starts_with("# mine\n") && boxm.admin_authorized_keys().starts_with("# admins only\n"));

    // 開著它的那個程式存了一行：那一行留著，這次不寫；下一次照新的內容寫。/ The program that has it open saves a line: it stays, nothing is written this time, and the next time goes by what is there now.
    lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{}", key_id(&lab, &alice).await)), Some(&alice.token)).await;
    boxm.files_in_use(1, Some("# added meanwhile\n"));
    sync().await;
    let both = format!("{}{}", boxm.admin_authorized_keys(), boxm.authorized_keys("guest"));
    assert!(both.contains("# added meanwhile\n"), "what somebody saved meanwhile is kept: {both}");
    boxm.files_in_use(0, None);
    sync().await;
    let both = format!("{}{}", boxm.admin_authorized_keys(), boxm.authorized_keys("guest"));
    assert!(there() == (false, false) && both.contains("# added meanwhile\n"), "{both}");

    // 一直開著：說為什麼，檔案沒動，暫存檔不留下。/ Open all the while: said, with why; the file is as it was and no temporary file stays.
    boxm.files_in_use(usize::MAX, None);
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [key_id(&lab, &alice).await]})).await;
    sync().await;
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!((targets(&r.json["entries"][0]), there()), (pairs(&[("guest", "error"), ("nat", "error")]), (false, false)), "{}", r.text);
    assert!(r.text.contains("Permission denied") && files() == ["authorized_keys"], "{:?} {}", files(), r.text);
}

/// 兩個 Windows 管理員共用同一個檔：一個帳號不再需要某把金鑰時，另一個帳號還要的那一行不能被刪掉。
/// Two Windows administrators share one file: when one account stops needing a key, the line the other account still
/// wants must stay.
#[tokio::test]
async fn windows_administrators_sharing_the_file_keep_each_others_keys() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let boxm = lab.machine_with("winpair", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winpair", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    let ops = lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    let to_nat = [(Hop::Tunnel(&dev), "nat")];
    let to_ops = [(Hop::Tunnel(&dev), "ops")];
    let recorded = || async {
        let v: Vec<String> = sqlx::query_scalar("SELECT username FROM telepy_device_key_installed WHERE tunnel_id = ? ORDER BY username").bind(dev.tunnel_id).fetch_all(&lab.app.state.db.read).await.unwrap();
        v
    };

    // 兩個帳號都要：共用檔裡一行。/ Both accounts want it: one line in the shared file.
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("nat", "installed"), ("ops", "installed")]), "{}", r.text);
    assert_eq!(boxm.admin_authorized_keys().matches(&alice.key.bare()).count(), 1, "{}", boxm.admin_authorized_keys());
    assert_eq!(lab.laptop_exec(&alice, &to_ops, "whereami").await.stdout, "ops@winpair");

    // 只留 nat：ops 那邊的紀錄拿掉，但共用檔裡那一行還在（nat 還要），nat 仍然登得進去。
    // Only nat now: ops' record goes, but the line stays in the shared file (nat still wants it) and nat still gets in.
    let r = lab.app.patch(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token), json!({"accounts": [nat]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("nat", "installed")]), "{}", r.text);
    assert!(boxm.admin_authorized_keys().contains(&alice.key.bare()), "{}", boxm.admin_authorized_keys());
    assert_eq!(lab.laptop_exec(&alice, &to_nat, "whereami").await.stdout, "nat@winpair");
    assert_eq!(recorded().await, ["nat"]);
    // ops 的卡片上也看得到那一行（同一個檔）；從那裡手動移除會被擋下來——它還在 nat 的清單上。
    // ops' card shows that line too (the same file); removing it by hand from there is refused — it is still on nat's list.
    let fp = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json[0]["fingerprint"].as_str().unwrap().to_string();
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "ops", "fingerprints": [fp]})).await;
    assert_eq!((r.status, r.json["keys"].as_i64(), r.json["skipped"][0]["code"].as_str()), (StatusCode::OK, Some(0), Some("in_key_list")), "{}", r.text);
    assert!(boxm.admin_authorized_keys().contains(&alice.key.bare()));

    // 從 nat 換到 ops：那一行不動，紀錄在同一次同步裡換手（中間沒有「檔案裡有、誰都沒記」的時候）。
    // Handed from nat to ops: the line stays put and the record changes hands in that same sync (never "in the file,
    // recorded for nobody").
    let r = lab.app.patch(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token), json!({"accounts": [ops]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ops", "installed")]), "{}", r.text);
    assert_eq!(boxm.admin_authorized_keys().matches(&alice.key.bare()).count(), 1, "{}", boxm.admin_authorized_keys());
    assert_eq!(recorded().await, ["ops"]);

    // 兩邊都不要了：這時才從共用檔移除。/ Neither wants it any more: only now does it leave the shared file.
    lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let admin = boxm.admin_authorized_keys();
    assert!(!admin.contains(&alice.key.bare()) && admin.starts_with("# admins only\n"), "{admin}");
    assert!(!lab.laptop_exec(&alice, &to_nat, "whoami").await.ok);
    assert_eq!(recorded().await, Vec::<String>::new());

    // 刪通道時的清理也是一個檔案一次：兩個管理員名下各有金鑰，共用檔只改寫一次，兩把與服務金鑰都離開。
    // The cleanup on deleting a tunnel is once per file too: both administrators have a key recorded, the shared file is
    // rewritten once, and both keys and the service key leave.
    let (desk, desk_key) = {
        let key = lab.keygen("desk");
        let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "desk", "key": key.public})).await;
        (r.json["id"].as_i64().unwrap(), key)
    };
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [desk], "accounts": [ops]})).await;
    tokio::time::sleep(std::time::Duration::from_millis(5200)).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let admin = boxm.admin_authorized_keys();
    assert!(admin.contains(&alice.key.bare()) && admin.contains(&desk_key.bare()), "{admin}");
    assert_eq!(recorded().await, ["nat", "ops"]);
    let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
    let cleanup = telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &[], &Default::default()).await;
    let report: Vec<(String, usize, bool, bool)> = cleanup.accounts.iter().map(|a| (a.account.clone(), a.removed, a.service_key_removed, a.error.is_some())).collect();
    assert_eq!(report, [("nat".to_string(), 1, true, false), ("ops".to_string(), 1, true, false)], "{report:?}");
    assert_eq!(cleanup.keys_left, 0);
    let admin = boxm.admin_authorized_keys();
    assert!(!admin.contains(&alice.key.bare()) && !admin.contains(&desk_key.bare()) && admin.starts_with("# admins only\n"), "{admin}");
    assert_eq!(admin.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count(), 0, "{admin}");
}

/// 寫檔失敗：這次才記下的「已裝」要退回去——金鑰不在檔案裡，就不能說裝好了，下一輪照常重試。
/// A failed write: the "installed" records added in that pass are taken back — the key is not in the file, so it must
/// not read as installed, and the next round retries as usual.
#[tokio::test]
async fn a_key_whose_write_failed_is_not_recorded_as_installed() {
    use std::os::unix::fs::PermissionsExt;
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("stuck", &[("ubuntu", &[&lab.service])], false).await;
    let ssh_dir = boxm.account_home("ubuntu").join(".ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    std::fs::write(ssh_dir.join("authorized_keys"), "").unwrap();
    let dev = lab.device(&alice, "stuck", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let alice_key = key_id(&lab, &alice).await;
    let recorded = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_installed WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };

    // 資料夾唯讀：暫存檔寫不進去。/ A read-only directory: the temporary file cannot be written.
    std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "error")]), "{}", r.text);
    assert!(!boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert_eq!(recorded().await, 0, "a key that is not in the file must not be recorded as installed");
    // 動過紀錄、沒做完：標著「還沒對過」，之後不管差異是不是空的都會再核對。/ Records were touched and it did not finish:
    // marked unsettled, so it is reconciled again whatever the difference says.
    let unsettled = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_sync WHERE tunnel_id = ? AND unsettled = 1").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };
    assert_eq!(unsettled().await, 1);

    // 修好之後下一次同步裝上。/ Once fixed, the next sync installs it.
    tokio::time::sleep(std::time::Duration::from_millis(5200)).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("ubuntu", "installed")]), "{}", r.text);
    assert!(boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert_eq!(recorded().await, 1);
    assert_eq!(unsettled().await, 0);
}

/// 分享到期了、清理還沒跑到（每 30 秒一次）：那個人不再列在「誰有這條通道」裡。
/// A share past its end that the cleanup (every 30 s) has not reached yet: the person is no longer listed among those who
/// have the tunnel.
#[tokio::test]
async fn an_ended_share_is_not_listed_among_the_people() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let boxm = lab.machine("ending", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "ending", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let names = |v: &Value| v["people"].as_array().unwrap().iter().map(|p| p["username"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(names(&r.json), ["alice", "bob"], "{}", r.text);
    sqlx::query("UPDATE tunnels_tunnelsharing SET expires_at = '2020-01-01 00:00:00.000000' WHERE tunnel_id = ? AND shared_with_id = ?").bind(dev.tunnel_id).bind(bob.id).execute(&lab.app.state.db.write).await.unwrap();
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await;
    assert_eq!(names(&r.json), ["alice"], "{}", r.text);
}

/// 手動（批次）移除可以還原：移掉的行記 7 天，還原接回檔尾、已經在檔案裡的跳過；還原兩次 = 什麼都不做。
/// A manual removal can be undone: the lines are kept, restore appends them back, restoring twice is a no-op.
#[tokio::test]
async fn bulk_removal_can_be_undone() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("undo", &[("ubuntu", &[&lab.service])], false).await;
    let home = boxm.account_home("ubuntu");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let keys: Vec<String> = (0..3).map(|i| fake_ed25519(100 + i, &format!("fleet-{i}"))).collect();
    std::fs::write(home.join(".ssh/authorized_keys"), format!("# fleet\n{}\n{}\nno-pty {}\n{}\n", lab.service.public, keys[0], keys[1], keys[2])).unwrap();
    let dev = lab.device(&alice, "undo", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let lines = r.json["accounts"][0]["lines"].as_array().unwrap().clone();
    let fp = |comment: &str| lines.iter().find(|l| l["comment"] == comment).unwrap()["fingerprint"].as_str().unwrap().to_string();

    let remove = path(dev.tunnel_id, "authorized-keys/remove");
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprints": [fp("fleet-0"), fp("fleet-1")]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["keys"], 2);
    let removal_id = r.json["removal_id"].as_i64().expect("removal_id");
    let after = boxm.authorized_keys("ubuntu");
    assert_eq!(after, format!("# fleet\n{}\n{}\n", lab.service.public, keys[2]));

    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys/removals"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["retention_days"], 7);
    assert_eq!(r.json["removals"][0]["id"], removal_id);
    assert_eq!((r.json["removals"][0]["keys"].as_i64(), r.json["removals"][0]["lines"].as_i64()), (Some(2), Some(2)));
    assert_eq!(r.json["removals"][0]["removed_by"], "alice");
    assert!(r.json["removals"][0]["restored_at"].is_null());

    // 還原：兩行接回檔尾（options 也保留）。/ Restore: both lines come back at the end, options kept.
    let restore = path(dev.tunnel_id, &format!("authorized-keys/restore/{removal_id}"));
    let r = lab.app.post(&restore, Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["restored"].as_i64(), r.json["skipped"].as_i64()), (Some(2), Some(0)));
    assert_eq!(boxm.authorized_keys("ubuntu"), format!("{after}{}\nno-pty {}\n", keys[0], keys[1]));
    // 再還原一次：都在了，檔案不變。/ Again: everything is present, nothing changes.
    let r = lab.app.post(&restore, Some(&alice.token), json!({})).await;
    assert_eq!((r.json["restored"].as_i64(), r.json["skipped"].as_i64()), (Some(0), Some(2)), "{}", r.text);
    assert_eq!(boxm.authorized_keys("ubuntu"), format!("{after}{}\nno-pty {}\n", keys[0], keys[1]));
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys/removals"), Some(&alice.token)).await;
    assert!(r.json["removals"][0]["restored_at"].is_string(), "{}", r.text);
    // 不存在的紀錄、單把移除也有 removal_id、沒權限的人 403。/ Unknown record; single removal has an id too; non-managers 403.
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/restore/999999"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp("fleet-2")})).await;
    assert!(r.json["removal_id"].is_i64(), "{}", r.text);
    let r = lab.app.post(&remove, Some(&alice.token), json!({"username": "ubuntu", "fingerprints": ["SHA256:nope"]})).await;
    assert!(r.json["removal_id"].is_null(), "{}", r.text);
    let bob = lab.user("bob").await;
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys/removals"), Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
}

/// 停用帳號的金鑰已經離開檔案，接著刪紀錄卻失敗：事件照樣記一筆（檔案真的變了），下一輪把紀錄收掉、不重記。
/// A disabled account's key left the file but deleting its record failed: the event is still logged (the file did
/// change), and the next pass tidies the record without logging it twice.
#[tokio::test]
async fn a_disabled_owners_removal_is_logged_when_tidying_the_record_fails() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let bob_key = key_id(&lab, &bob).await;
    let one = lab.machine("one", &[("pi", &[&lab.service])], false).await;
    one.account_home("pi");
    let d = lab.device(&alice, "one", &one).await;
    let pi = lab.username(&alice, &d, "pi").await;
    lab.share(&alice, &d, &bob, "view", &[pi]).await;
    let r = lab.app.post(&path(d.tunnel_id, "device-keys"), Some(&bob.token), json!({"user_key_ids": [bob_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sync = || async { lab.app.post(&path(d.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await };
    assert_eq!(sync().await.status, StatusCode::OK);
    let bare = bob.key.bare();
    assert!(one.authorized_keys("pi").contains(&bare));

    // 紀錄刪不掉（資料庫拒絕），檔案照寫。/ The record cannot be deleted (the database refuses); the file is written.
    sqlx::query("CREATE TRIGGER test_keep_installed BEFORE DELETE ON telepy_device_key_installed BEGIN SELECT RAISE(ABORT, 'test: kept'); END")
        .execute(&lab.app.state.db.write)
        .await
        .unwrap();
    let r = lab.app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sync().await;
    assert!(!one.authorized_keys("pi").contains(&bare), "the key left the file");
    let logged = || async {
        let events = lab.app.get(&format!("/api/log/ssh/events?tunnel_id={}", d.tunnel_id), Some(&alice.token)).await.json;
        events.as_array().unwrap().iter().filter(|e| e["event"] == "device_key_owner_disabled").count()
    };
    assert_eq!(logged().await, 1, "the removal is logged although the record could not be deleted");
    assert_eq!(common::log::about(&lab.app, &["device_key_owner_disabled"]).await, ["device_key_owner_disabled bob"], "theirs to read once the account is back");

    // 資料庫恢復：紀錄收掉，不再記一次。/ The database recovers: the record goes, nothing is logged twice.
    sqlx::query("DROP TRIGGER test_keep_installed").execute(&lab.app.state.db.write).await.unwrap();
    // 「立即同步」每台最多 5 秒一次：等到下一次真的跑了。/ "Sync now" runs at most every 5 s per device: wait for one.
    let records = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_installed WHERE tunnel_id = ? AND key_bare = ?").bind(d.tunnel_id).bind(&bare).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };
    wait::until_async("the record of the removed key to be tidied", LIMIT, async || {
        sync().await;
        records().await == 0
    })
    .await;
    assert_eq!(logged().await, 1, "logged once");
}

/// 不再是 Windows 管理員的帳號：它寫在共用管理員檔裡的那行，由還是管理員的帳號清掉，金鑰改裝到它自己的檔。一個管理員都
/// 不剩時那行記成「留在檔裡」，等有管理員帳號時再清。
/// An account that stops being a Windows administrator: its line in the shared administrators file is cleaned through
/// an account that still is one, and the key goes into its own file. With no administrator left the line is recorded
/// as stranded and cleaned once an administrator account is there again.
#[tokio::test]
async fn an_account_that_stops_being_an_administrator_leaves_the_shared_file() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let boxm = lab.machine_with("windemote", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "windemote", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    let bare = alice.key.bare();
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sync = || async { lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await };
    sync().await;
    assert!(boxm.admin_authorized_keys().contains(&bare), "nat is an administrator: {}", boxm.admin_authorized_keys());
    let file_of = || async {
        let v: Option<Option<String>> = sqlx::query_scalar("SELECT file FROM telepy_device_key_installed WHERE tunnel_id = ? AND username = 'nat'").bind(dev.tunnel_id).fetch_optional(&lab.app.state.db.read).await.unwrap();
        v.flatten().unwrap_or_default()
    };
    assert!(file_of().await.ends_with("ssh/administrators_authorized_keys"), "the record names the shared file: {}", file_of().await);
    // 管理員自己的檔也有這條隧道的服務金鑰：降級之後 Telepy 靠它登入。/ The administrator's own file holds the tunnel's
    // service key too: after a demotion Telepy logs in with it.
    let service = telepy_server::ssh::tunnel_keys::public_line(&lab.app.state, dev.tunnel_id).await.unwrap().unwrap();
    let service_bare = telepy_server::ssh::tunnel_keys::bare(&service);
    assert!(boxm.authorized_keys("nat").contains(&service_bare), "nat's own file: {}", boxm.authorized_keys("nat"));
    let stranded = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_stranded WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };

    // nat 不再是管理員：ops 把共用檔裡那行清掉，nat 自己的檔裝上，nat 照樣登得進去。
    // nat stops being an administrator: ops cleans the line from the shared file, nat's own file gets the key, nat still
    // gets in.
    boxm.set_windows_admins(&["ops"]);
    wait::until_async("nat's key to move to its own file", LIMIT, async || {
        sync().await;
        boxm.authorized_keys("nat").contains(&bare) && !boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
    assert!(boxm.admin_authorized_keys().starts_with("# admins only\n"), "{}", boxm.admin_authorized_keys());
    assert!(!file_of().await.ends_with("ssh/administrators_authorized_keys"), "the record follows the key: {}", file_of().await);
    assert_eq!(stranded().await, 0);
    assert_eq!(lab.laptop_exec(&alice, &[(Hop::Tunnel(&dev), "nat")], "whereami").await.stdout, "nat@windemote");

    // 再當回管理員，然後兩個都不是：沒有人能改共用檔，那行記成「留在檔裡」；ops 回來當管理員就清掉。
    // Back to administrator, then neither is: nobody can change the shared file, so the line is recorded as stranded;
    // once ops is an administrator again it is cleaned.
    boxm.set_windows_admins(&["nat", "ops"]);
    wait::until_async("nat's key back in the shared file", LIMIT, async || {
        sync().await;
        boxm.admin_authorized_keys().contains(&bare) && file_of().await.ends_with("ssh/administrators_authorized_keys")
    })
    .await;
    boxm.set_windows_admins(&[]);
    wait::until_async("the line to be recorded as stranded", LIMIT, async || {
        sync().await;
        stranded().await == 1
    })
    .await;
    assert!(boxm.admin_authorized_keys().contains(&bare), "nobody could clean it yet");
    boxm.set_windows_admins(&["ops"]);
    wait::until_async("ops to clean the stranded line", LIMIT, async || {
        sync().await;
        stranded().await == 0 && !boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
    assert!(boxm.authorized_keys("nat").contains(&bare), "nat keeps its key in its own file");

    // nat 再當回管理員（金鑰回到共用檔），接著沒有任何管理員時就刪通道：沒有單位開得了共用檔，刪除不能說全清了。
    // nat an administrator again (the key back in the shared file), then the tunnel deleted while nobody is one: no
    // unit can open the shared file, and the delete must not say everything was cleaned.
    boxm.set_windows_admins(&["nat"]);
    wait::until_async("nat's key back in the shared file", LIMIT, async || {
        sync().await;
        boxm.admin_authorized_keys().contains(&bare) && file_of().await.ends_with("ssh/administrators_authorized_keys")
    })
    .await;
    boxm.set_windows_admins(&[]);
    lab.app.state.device_keys.forget_platform(dev.at());
    let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
    let cleanup = wait::within("the cleanup", Duration::from_secs(60), telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &[], &Default::default())).await;
    assert!(boxm.admin_authorized_keys().contains(&bare), "nobody could reach the shared file");
    assert_eq!(cleanup.keys_left, 1, "the key left in the shared file is reported: {:?}", cleanup.accounts);
}

/// 刪通道時清共用管理員檔：第一個成員拖很久才拒絕登入，用掉的只是它自己那一步，下一個成員照樣把檔清乾淨。
/// Cleaning the shared administrators file on a tunnel delete: a first member slow to refuse a login uses up only its
/// own step, and the next member still cleans the file.
#[tokio::test]
async fn a_slow_first_member_does_not_use_up_the_cleanup_of_its_file() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let boxm = lab.machine_with("winslow", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winslow", &boxm).await;
    lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let bare = alice.key.bare();
    assert!(boxm.admin_authorized_keys().contains(&bare), "{}", boxm.admin_authorized_keys());
    let service = telepy_server::ssh::tunnel_keys::public_line(&lab.app.state, dev.tunnel_id).await.unwrap().unwrap();

    // nat 拖 25 秒才拒絕（比一步的 20 秒久）；先把連線池裡現成的登入收掉，清理才會重新登入。
    // nat stalls 25 s before refusing (longer than a 20 s step); the pooled logins go first so the cleanup logs in anew.
    boxm.set_slow_login("nat", 25);
    lab.app.state.pool.reap(Duration::ZERO);
    let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
    let cleanup = wait::within("the cleanup", Duration::from_secs(60), telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &[], &Default::default())).await;
    let report: Vec<(String, bool)> = cleanup.accounts.iter().map(|a| (a.account.clone(), a.error.is_some())).collect();
    // nat 登不進去，它自己檔裡那份服務金鑰清不到：照實說（共用檔照樣由 ops 清好）。/ nat cannot log in, so the service
    // key in its own file cannot be cleaned: that is said (ops still cleans the shared file).
    assert_eq!(report, [("nat".to_string(), true), ("ops".to_string(), false)], "{:?}", cleanup.accounts);
    assert!(boxm.authorized_keys("nat").contains(&telepy_server::ssh::tunnel_keys::bare(&service)), "nat's own file was out of reach");
    let admin = boxm.admin_authorized_keys();
    assert!(!admin.contains(&bare) && admin.starts_with("# admins only\n"), "ops cleaned the shared file: {admin}");
}

/// 刪通道的清理放掉裝置的鎖之後、通道那一列刪掉之前（還在等服務停下來），同步不能照金鑰群組的授權把金鑰和服務金鑰裝回去：
/// 刪除會報「清好了」，裝回去的再也沒人管。刪除跑著時「還原」也不寫。刪除沒做完就結束時，同步照常恢復。
/// Between the delete's cleanup letting go of the device's lock and the tunnel's row going (the service is still being
/// stopped), a sync must not put a key-group key and the service key back: the delete would report them cleaned and
/// nothing would manage them again. A restore writes nothing while the delete runs either. A delete that ends
/// unfinished lets syncs resume.
#[tokio::test]
async fn a_sync_during_a_delete_cannot_put_keys_back() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let alice_key = key_id(&lab, &alice).await;
    let boxm = lab.machine("racing", &[("pi", &[&lab.service])], false).await;
    let home = boxm.account_home("pi");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let hand = fake_ed25519(300, "by-hand");
    std::fs::write(home.join(".ssh/authorized_keys"), format!("{}\n{hand}\n", lab.service.public)).unwrap();
    let dev = lab.device(&alice, "racing", &boxm).await;
    lab.username(&alice, &dev, "pi").await;
    // 金鑰經由金鑰群組來到這台：授權不在刪除清掉的那幾張表裡。/ The key comes through a key group: the grant is not in
    // the tables the delete clears.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Laptop", "key_ids": [alice_key]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let group = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{group}/grants"), Some(&alice.token), json!({"tunnel_id": dev.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let bare = alice.key.bare();
    let service = telepy_server::ssh::tunnel_keys::public_line(&lab.app.state, dev.tunnel_id).await.unwrap().unwrap();
    let service_bare = telepy_server::ssh::tunnel_keys::bare(&service);
    assert!(boxm.authorized_keys("pi").contains(&bare) && boxm.authorized_keys("pi").contains(&service_bare), "{}", boxm.authorized_keys("pi"));
    // 手動那行先移掉，留一筆可以還原的紀錄。/ The hand-added line is removed first, leaving a record to restore.
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&alice.token)).await;
    let lines = r.json["accounts"][0]["lines"].as_array().unwrap_or_else(|| panic!("{}", r.text)).clone();
    let fp = lines.iter().find(|l| l["comment"] == "by-hand").unwrap_or_else(|| panic!("{lines:?}"))["fingerprint"].as_str().unwrap().to_string();
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "pi", "fingerprint": fp})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let removal_id = r.json["removal_id"].as_i64().expect("removal_id");

    // 刪除開始：還原不寫。清理跑完：兩把都離開裝置。/ The delete starts: a restore writes nothing. The cleanup runs: both
    // keys leave the device.
    let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let run = operation::take(&lab.app.state.db, &tunnel, Kind::Delete).await.expect("no delete running yet");
    let r = lab.app.post(&path(dev.tunnel_id, &format!("authorized-keys/restore/{removal_id}")), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("deleting")), "{}", r.text);
    assert!(!boxm.authorized_keys("pi").contains(&hand), "{}", boxm.authorized_keys("pi"));
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "pi", "fingerprint": fp})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("deleting")), "{}", r.text);
    let seen = std::sync::atomic::AtomicUsize::new(0);
    let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
    let cleanup = wait::within("the cleanup", Duration::from_secs(60), telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &["pi".to_string()], &seen)).await;
    assert_eq!(cleanup.keys_left, 0, "{:?}", cleanup.accounts);
    assert_eq!(seen.load(std::sync::atomic::Ordering::Relaxed), 1, "the cleanup counts the key it read under the lock");
    assert_eq!(cleanup.keys_removed, 1, "one key removed, the service key not counted");
    let file = boxm.authorized_keys("pi");
    assert!(!file.contains(&bare) && !file.contains(&service_bare), "{file}");

    // 通道還在、刪除還在跑：背景同步、強制同步與「立即同步」都不寫。/ The tunnel is still there and the delete still
    // runs: the background sync, a forced one and "Sync now" write nothing.
    for force in [false, true] {
        let outcome = telepy_server::device_keys::sync_tunnel(&lab.app.state, dev.tunnel_id, force).await.unwrap();
        assert_eq!(outcome, telepy_server::device_keys::SyncOutcome::Deleting, "force = {force}");
    }
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("deleting")), "{}", r.text);
    let file = boxm.authorized_keys("pi");
    assert!(!file.contains(&bare) && !file.contains(&service_bare), "nothing came back: {file}");
    // 裝過什麼的紀錄跟著通道刪，不先刪；這個帳號標成「還沒對過」。/ What was installed is on record until the tunnel itself goes; this account is marked "not checked".
    let marked: Vec<String> = sqlx::query_scalar("SELECT s.username FROM telepy_device_key_sync s JOIN telepy_device_key_installed i ON i.tunnel_id = s.tunnel_id AND i.username = s.username WHERE s.tunnel_id = ? AND s.unsettled")
        .bind(dev.tunnel_id)
        .fetch_all(&lab.app.state.db.read)
        .await
        .unwrap();
    assert_eq!(marked, ["pi"]);

    // 刪除沒做完就結束：通道還在，平常的同步（不必有人去按）自己把兩把都裝回來。/ The delete ends unfinished: the tunnel is still there, and an ordinary sync,
    // which nobody has to ask for, puts both keys back by itself.
    drop(run);
    wait::until_async("the keys to come back once no delete runs", LIMIT, async || {
        telepy_server::device_keys::sync_tunnel(&lab.app.state, dev.tunnel_id, false).await.unwrap();
        let file = boxm.authorized_keys("pi");
        file.contains(&bare) && file.contains(&service_bare)
    })
    .await;
}

/// 降級的管理員留在共用檔裡、清單上也已經拿掉的金鑰（沒有任何帳號讀它的紀錄了）：刪除前的預覽照樣列出來，標出它留在哪個
/// 檔；「跳過裝置」時回報的可能殘留數也算它（以前預覽說「沒有安裝任何金鑰」）。
/// A key left in the shared file by a demoted administrator and since taken off the list (no account reads it on
/// record any more): the delete preview still lists it, naming the file it was left in, and the "possibly left" count
/// of a skipped delete includes it (the preview used to say no key was installed).
#[tokio::test]
async fn the_delete_preview_lists_keys_left_in_the_shared_file() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat"], ..Default::default() };
    let boxm = lab.machine_with("winleft", &[("nat", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winleft", &boxm).await;
    lab.username(&alice, &dev, "nat").await;
    let alice_key = key_id(&lab, &alice).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sync = || async { lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await };
    sync().await;
    let bare = alice.key.bare();
    assert!(boxm.admin_authorized_keys().contains(&bare), "{}", boxm.admin_authorized_keys());

    // nat 降級、沒有任何管理員：那行留在共用檔；再把金鑰從清單拿掉，nat 自己檔裡那份與紀錄都走了，只剩共用檔那行。
    // nat is demoted and nobody is an administrator: the line stays in the shared file; then the key leaves the list,
    // so nat's own copy and its record go, and only the shared file's line is left.
    boxm.set_windows_admins(&[]);
    let count = |table: &'static str| {
        let db = lab.app.state.db.read.clone();
        let id = dev.tunnel_id;
        async move {
            let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table} WHERE tunnel_id = ?")).bind(id).fetch_one(&db).await.unwrap();
            n
        }
    };
    wait::until_async("the line to be recorded as stranded", LIMIT, async || {
        sync().await;
        count("telepy_device_key_stranded").await == 1
    })
    .await;
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    wait::until_async("nat's own copy to go", LIMIT, async || {
        sync().await;
        count("telepy_device_key_installed").await == 0 && !boxm.authorized_keys("nat").contains(&bare)
    })
    .await;
    assert!(boxm.admin_authorized_keys().contains(&bare), "the shared file's line is left");
    assert_eq!(count("telepy_device_key_stranded").await, 1);

    let r = lab.app.get(&format!("/api/reverse/server/{}/delete-check", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let keys = r.json["device_keys"].as_array().unwrap_or_else(|| panic!("{}", r.text)).clone();
    assert_eq!(keys.len(), 1, "the stranded key is listed: {keys:?}");
    assert_eq!((keys[0]["accounts"].clone(), keys[0]["owner"].as_str()), (json!([]), Some("alice")), "{keys:?}");
    let files = keys[0]["stranded_files"].as_array().unwrap().clone();
    assert!(files.len() == 1 && files[0].as_str().unwrap().ends_with("ssh/administrators_authorized_keys"), "{files:?}");
    let summary = telepy_server::device_keys::installed_summary(&lab.app.state.db, dev.tunnel_id).await.unwrap();
    assert_eq!(summary.len(), 1, "the count a skipped delete reports as possibly left");
}

/// 停用一個帳號：Telepy 替他裝的金鑰離開每台裝置（在線的馬上、離線的等它回來），手動加的那行留著，清單也留著；
/// 重新啟用就裝回去。直接在清單上的與金鑰群組授予的一樣；停用前的預估數得出來。
/// Disabling an account takes the keys Telepy installed for them off every device (online ones at once, offline
/// ones when they reconnect); a line added by hand stays, the list stays, and re-enabling puts the keys back.
/// Direct entries and key-group grants behave alike; the disable preview counts them.
#[tokio::test]
async fn a_disabled_accounts_keys_leave_the_devices() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    // 背景同步（kick + 15 秒一輪）：正式環境 main.rs 起的那個。/ The background sync main.rs starts in production.
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let bob_key = key_id(&lab, &bob).await;
    // bob 的第二把金鑰：Telepy 認得，但是手動貼進 one 的檔案裡。/ Bob's second key, pasted into one's file by hand.
    let bob2 = lab.keygen("bob-2");
    let r = lab.app.post("/api/reverse/user/keys", Some(&bob.token), json!({"host_friendly_name": "bob-2", "key": bob2.public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let one = lab.machine("one", &[("pi", &[&lab.service])], false).await;
    let two = lab.machine("two", &[("pi", &[&lab.service])], false).await;
    let home = one.account_home("pi");
    two.account_home("pi");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/authorized_keys"), format!("{}\n", bob2.public)).unwrap();
    let d1 = lab.device(&alice, "one", &one).await;
    let d2 = lab.device(&alice, "two", &two).await;
    let pi1 = lab.username(&alice, &d1, "pi").await;
    let pi2 = lab.username(&alice, &d2, "pi").await;
    lab.share(&alice, &d1, &bob, "view", &[pi1]).await;
    lab.share(&alice, &d2, &bob, "view", &[pi2]).await;
    // one：直接在清單上；two：經由 bob 的金鑰群組。/ one: listed directly; two: through bob's key group.
    let r = lab.app.post(&path(d1.tunnel_id, "device-keys"), Some(&bob.token), json!({"user_key_ids": [bob_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&bob.token), json!({"name": "Laptop", "key_ids": [bob_key]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let group = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{group}/grants"), Some(&bob.token), json!({"tunnel_id": d2.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    for d in [&d1, &d2] {
        let r = lab.app.post(&path(d.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }
    let bare = bob.key.bare();
    assert!(one.authorized_keys("pi").contains(&bare) && two.authorized_keys("pi").contains(&bare));

    // two 離線；停用前的預估：兩台、兩個帳號、一台離線。/ two goes offline; the preview: two devices, one offline.
    lab.disconnect_device(&d2).await;
    let preview = lab.app.get(&format!("/api/user/users/{}/disable-preview", bob.id), Some(&lab.admin_token)).await;
    assert_eq!(preview.json["device_keys"], json!({"devices": 2, "accounts": 2, "offline_devices": 1}), "{}", preview.text);

    // 停用：在線的 one 幾秒內就拿掉，手動那行留著；離線的 two 還在。/ Disable: one is cleaned at once, two keeps it.
    let r = lab.app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["disabled"]["device_keys"], json!({"devices": 2, "accounts": 2, "offline_devices": 1}));
    wait::until("one loses the key Telepy installed", Duration::from_secs(10), || !one.authorized_keys("pi").contains(&bare)).await;
    // 檔案先改，之後才刪「已裝」紀錄、最後寫事件（`device_keys::sync`）：等到事件，面板與紀錄也就是最後的樣子了。
    // The file changes first, then the installed records go, the event last (`device_keys::sync`): once the event is
    // there, the panel and the records are final.
    let owner_disabled = |tunnel_id: i64| {
        let url = format!("/api/log/ssh/events?tunnel_id={tunnel_id}");
        let token = alice.token.clone();
        let app = &lab.app;
        async move {
            wait::some("the device_key_owner_disabled event", LIMIT, async || {
                let events = app.get(&url, Some(&token)).await.json;
                events.as_array().and_then(|a| a.iter().find(|e| e["event"] == "device_key_owner_disabled").cloned())
            })
            .await
        }
    };
    let ev = owner_disabled(d1.tunnel_id).await;
    assert!(one.authorized_keys("pi").contains(&bob2.bare()), "a line added by hand stays: {}", one.authorized_keys("pi"));
    assert!(two.authorized_keys("pi").contains(&bare), "an offline device keeps it for now");
    // 面板：清單還在（擁有者停用）、手動的那行標出來；記一筆事件。/ The panel and the event.
    let v = lab.app.get(&path(d1.tunnel_id, "device-keys"), Some(&alice.token)).await.json;
    let entry = v["entries"].as_array().unwrap().iter().find(|e| e["user_key_id"] == bob_key).unwrap_or_else(|| panic!("the entry stays: {v}")).clone();
    assert_eq!((entry["owner_disabled"].as_bool(), entry["targets"].clone()), (Some(true), json!([])), "{entry}");
    let rows = v["view"]["accounts"][0]["rows"].as_array().unwrap().clone();
    let manual = rows.iter().find(|r| r["state"] == "manual").unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!((manual["owner"].as_str(), manual["owner_disabled"].as_bool()), (Some("bob"), Some(true)));
    assert!(rows.iter().all(|r| r["state"] != "removing" && r["state"] != "installed"), "{rows:?}");
    assert!(ev["message"].as_str().unwrap().contains("bob's account is disabled"), "{ev}");
    // 管理者用既有的移除鈕拿掉手動那行。/ A manager removes the hand-added line with the existing remove action.
    let fp = manual["fingerprint"].as_str().unwrap().to_string();
    let r = lab.app.post(&path(d1.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "pi", "fingerprint": fp})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!one.authorized_keys("pi").contains(&bob2.bare()));

    // two 回來：下一輪（≤ 15 秒）拿掉。/ two comes back: the next tick removes it.
    lab.reconnect_device(&d2).await;
    wait::until("two loses the key once it is back", Duration::from_secs(30), || !two.authorized_keys("pi").contains(&bare)).await;
    owner_disabled(d2.tunnel_id).await;
    assert_eq!(lab.app.get(&format!("/api/user/users/{}/disable-preview", bob.id), Some(&lab.admin_token)).await.json["device_keys"]["devices"], 0);

    // 重新啟用：兩台都裝回去（直接的與群組的）。/ Re-enable: both devices get the key back.
    let r = lab.app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    wait::until("one gets the key back", Duration::from_secs(10), || one.authorized_keys("pi").contains(&bare)).await;
    wait::until("two gets the key back", Duration::from_secs(10), || two.authorized_keys("pi").contains(&bare)).await;
    let v = lab.app.get(&path(d1.tunnel_id, "device-keys"), Some(&alice.token)).await.json;
    let entry = v["entries"].as_array().unwrap().iter().find(|e| e["user_key_id"] == bob_key).unwrap().clone();
    assert_eq!(entry["owner_disabled"], false);
    assert_eq!(lab.laptop_exec(&bob, &[(Hop::Tunnel(&d1), "pi")], "whereami").await.stdout, "pi@one");
}

/// 伺服器讀的不是 `~/.ssh/authorized_keys`（像 GL-MT3000 的 Dropbear 對 root 只讀 `/etc/dropbear/authorized_keys`），而且
/// Telepy 的金鑰兩個檔都有（舊版在 SFTP 模式寫進伺服器不讀的 `~/.ssh`）：Telepy 用一把臨時金鑰登入，試出伺服器讀的那個
/// 檔，使用者的金鑰裝到那裡（筆電真的登得進去），臨時那行不留。
/// The server reads something other than `~/.ssh/authorized_keys` (like the GL-MT3000's Dropbear, which reads only
/// `/etc/dropbear/authorized_keys` for root) and Telepy's key sits in both files (an older Telepy wrote the unread
/// `~/.ssh` in SFTP mode): a throwaway-key login finds the file the server reads, the user's key goes there (the laptop
/// really logs in), and no throwaway line is left behind.
#[tokio::test]
async fn keys_go_to_the_file_the_server_reads() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, keys_file: Some(".ssh/authorized_keys2"), ..Default::default() };
    let none: &[&common::lab::LabKey] = &[];
    let boxm = lab.machine_with("wrt-keys", &[("root", none)], opts).await;
    let ssh = boxm.account_home("root").join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let dev = lab.device(&alice, "wrt-keys", &boxm).await;
    let line = lab.tunnel_service_key(&dev).await;
    std::fs::write(ssh.join("authorized_keys"), format!("{line}\n")).unwrap();
    std::fs::write(ssh.join("authorized_keys2"), format!("# the server reads this one\n{line}\n")).unwrap();
    lab.username(&alice, &dev, "root").await;
    let alice_key = key_id(&lab, &alice).await;
    let to_root = [(Hop::Tunnel(&dev), "root")];
    assert!(!lab.laptop_exec(&alice, &to_root, "echo in").await.ok);

    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(targets(&r.json["entries"][0]), pairs(&[("root", "installed")]), "{}", r.text);
    let read = |f: &str| std::fs::read_to_string(ssh.join(f)).unwrap_or_default();
    let read_by_server = read("authorized_keys2");
    assert!(read_by_server.starts_with("# the server reads this one\n") && read_by_server.contains(&alice.key.bare()), "{read_by_server}");
    assert!(!read("authorized_keys").contains(&alice.key.bare()), "not into the file the server ignores: {}", read("authorized_keys"));
    assert!(!read_by_server.contains("telepy-locate-") && !read("authorized_keys").contains("telepy-locate-"), "the throwaway key is gone");
    assert!(!ssh.join("authorized_keys2.telepy-locate").exists() && !ssh.join("authorized_keys.telepy-locate").exists());
    assert_eq!(lab.laptop_exec(&alice, &to_root, "echo in").await.stdout, "in", "the laptop logs in with the installed key");
    let root = r.json["view"]["accounts"].as_array().unwrap().iter().find(|a| a["username"] == "root").unwrap().clone();
    assert!(root["file"].as_str().unwrap_or("").ends_with("/.ssh/authorized_keys2"), "the panel names the real file: {root}");

    // 移出清單：從伺服器讀的那個檔拿掉。/ Off the list: removed from the file the server reads.
    lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(!read("authorized_keys2").contains(&alice.key.bare()), "{}", read("authorized_keys2"));
    assert!(!lab.laptop_exec(&alice, &to_root, "echo in").await.ok);
}

/// 某台裝置的檔案裡有另一條通道的裝置金鑰（那台電腦能登入這個帳號）：面板的列說是哪條通道的，看不到那條通道的人只看到「另一條通道」。
/// A device's file holds another tunnel's device key (that computer can sign in to this account): the panel's row says
/// which tunnel; someone who cannot see that tunnel only gets "another tunnel".
#[tokio::test]
async fn a_tunnel_key_in_another_devices_file_is_named() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let mini = lab.machine("mini", &[("ubuntu", &[&lab.service])], false).await;
    let mac = lab.device(&alice, "mac-mini", &mini).await;
    let boxm = lab.machine("hd-dev", &[("ubuntu", &[&lab.service])], false).await;
    let home = boxm.account_home("ubuntu");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    // mac-mini 的通道金鑰被手動放進 hd-dev。/ mac-mini's tunnel key placed on hd-dev by hand.
    let content = format!("{}\n{}\n", std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap_or_default().trim_end(), mac.key.public);
    std::fs::write(home.join(".ssh/authorized_keys"), content).unwrap();
    let dev = lab.device(&alice, "hd-dev", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rows = r.json["view"]["accounts"][0]["rows"].as_array().unwrap().clone();
    let row = rows.iter().find(|r| !r["device_of"].as_array().unwrap().is_empty()).unwrap_or_else(|| panic!("no tunnel key row: {}", r.text));
    assert_eq!((row["device_of"][0]["id"].as_i64(), row["device_of"][0]["name"].as_str(), row["owner"].as_str()), (Some(mac.tunnel_id), Some("mac-mini"), None), "{}", r.text);

    // bob 是 hd-dev 的管理者，但看不到 mac-mini：只知道是另一條通道。/ bob manages hd-dev but cannot see mac-mini.
    lab.share(&alice, &dev, &bob, "admin", &[]).await;
    let r = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&bob.token)).await;
    let rows = r.json["view"]["accounts"][0]["rows"].as_array().unwrap().clone();
    let row = rows.iter().find(|r| !r["device_of"].as_array().unwrap().is_empty()).unwrap_or_else(|| panic!("no tunnel key row: {}", r.text));
    assert_eq!((row["device_of"][0]["id"].is_null(), row["device_of"][0]["name"].is_null()), (true, true), "{}", r.text);
}

/// 一般帳號升成 Windows 管理員：它的金鑰搬到共用檔，自己檔裡那份拿掉（手動加的那行與服務金鑰留著）；之後撤銷、再降級，
/// 撤銷的金鑰不會因為 sshd 又讀起自己的檔而重新讓人登入（#661 後續）。`.ssh` 是一個連結、記下的是經過連結的路徑，也是同一個檔。
/// A plain account becomes a Windows administrator: its key moves to the shared file and leaves its own file (a
/// hand-added line and the service key stay); revoked and then demoted, the revoked key does not let anyone in again
/// once sshd reads the own file again (#661 follow-up). With `.ssh` a link and the path through it recorded, it is the
/// same file all the same.
#[tokio::test]
async fn a_promoted_administrators_revoked_key_does_not_come_back_on_demotion() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["ops"], ..Default::default() };
    let boxm = lab.machine_with("winpromo", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    std::fs::create_dir_all(boxm.home.join("volume1/nat-ssh")).unwrap();
    std::os::unix::fs::symlink("../volume1/nat-ssh", boxm.account_home("nat").join(".ssh")).unwrap();
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winpromo", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sync = || async {
        lab.app.state.device_keys.forget_platform(dev.at());
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await
    };
    sync().await;
    let bare = alice.key.bare();
    assert!(boxm.authorized_keys("nat").contains(&bare), "nat is a plain account: {}", boxm.authorized_keys("nat"));
    let hand = fake_ed25519(310, "by-hand");
    let own_path = boxm.home.join("nat/.ssh/authorized_keys");
    let through_the_link = boxm.home.canonicalize().unwrap().join("nat/.ssh/authorized_keys");
    let recorded = sqlx::query("UPDATE telepy_device_key_installed SET file = ? WHERE tunnel_id = ? AND username = 'nat'").bind(through_the_link.to_string_lossy().into_owned()).bind(dev.tunnel_id).execute(&lab.app.state.db.write).await.unwrap();
    assert_eq!(recorded.rows_affected(), 1);
    std::fs::write(&own_path, format!("{}{hand}\n", boxm.authorized_keys("nat"))).unwrap();
    let file_of = || async {
        let v: Option<Option<String>> = sqlx::query_scalar("SELECT file FROM telepy_device_key_installed WHERE tunnel_id = ? AND username = 'nat'").bind(dev.tunnel_id).fetch_optional(&lab.app.state.db.read).await.unwrap();
        v.flatten().unwrap_or_default()
    };
    let stranded = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_stranded WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };

    // 升級：金鑰到共用檔，自己檔裡那份走了，手動那行留著；留在檔裡的紀錄交代完。/ Promoted: the key is in the shared
    // file, the own file's copy is gone, the hand-added line stays; the stranded record is settled.
    boxm.set_windows_admins(&["nat", "ops"]);
    wait::until_async("nat's key to move to the shared file", LIMIT, async || {
        sync().await;
        boxm.admin_authorized_keys().contains(&bare) && !boxm.authorized_keys("nat").contains(&bare) && stranded().await == 0
    })
    .await;
    assert!(file_of().await.ends_with("ssh/administrators_authorized_keys"), "{}", file_of().await);
    assert!(boxm.authorized_keys("nat").contains(&hand), "a hand-added line stays: {}", boxm.authorized_keys("nat"));
    assert_eq!(lab.laptop_exec(&alice, &[(Hop::Tunnel(&dev), "nat")], "whereami").await.stdout, "nat@winpromo");

    // 撤銷，然後降級：自己的檔又被讀了，撤銷的金鑰不在裡面、登不進去。/ Revoked, then demoted: the own file is read again,
    // the revoked key is not in it and cannot log in.
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    wait::until_async("the revoked key to leave the shared file", LIMIT, async || {
        sync().await;
        !boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
    boxm.set_windows_admins(&["ops"]);
    sync().await;
    assert!(!boxm.authorized_keys("nat").contains(&bare), "{}", boxm.authorized_keys("nat"));
    assert!(!lab.laptop_exec(&alice, &[(Hop::Tunnel(&dev), "nat")], "whereami").await.ok, "the revoked key must not log in after the demotion");
}

/// 刪通道時，每把金鑰從 Telepy 記著寫進去的那個檔清：升級還沒被同步看到時，帳號自己檔裡那份也清掉；降級還沒被看到時，
/// 帳號自己檔裡手動加的同一把金鑰留著（以前照帳號現在讀的檔清，兩種都錯）。
/// On a tunnel delete each key is cleaned from the file Telepy recorded writing it to: with a promotion no sync has
/// seen, the own file's copy goes too; with a demotion no sync has seen, a hand-added copy of the key in the own file
/// stays (cleaning by the file the account reads now got both wrong).
#[tokio::test]
async fn a_delete_cleans_each_key_from_the_file_it_was_written_to() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let alice_key = key_id(&lab, &alice).await;
    let bare = alice.key.bare();
    let cleanup = async |dev: &common::lab::Device| {
        lab.app.state.device_keys.forget_platform(dev.at());
        let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
        let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
        wait::within("the cleanup", Duration::from_secs(60), telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &[], &Default::default())).await
    };

    // 升級沒被看到：nat 原本是一般帳號，金鑰在它自己的檔。/ An unseen promotion: nat was plain, the key in its own file.
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["ops"], ..Default::default() };
    let up = lab.machine_with("winup", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    up.account_home("nat");
    up.account_home("ops");
    std::fs::write(up.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winup", &up).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(up.authorized_keys("nat").contains(&bare), "{}", up.authorized_keys("nat"));
    up.set_windows_admins(&["nat", "ops"]);
    let c = cleanup(&dev).await;
    assert!(!up.authorized_keys("nat").contains(&bare), "the own file's copy is cleaned: {}", up.authorized_keys("nat"));
    assert_eq!(c.keys_left, 0, "{:?}", c.accounts);

    // 降級沒被看到：nat 原本是管理員，金鑰在共用檔；nat 自己的檔裡有人手動放了同一把。/ An unseen demotion: nat was an
    // administrator, the key in the shared file; someone put the same key in nat's own file by hand.
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let down = lab.machine_with("windown", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    down.account_home("nat");
    down.account_home("ops");
    std::fs::write(down.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "windown", &down).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert!(down.admin_authorized_keys().contains(&bare), "{}", down.admin_authorized_keys());
    let own_path = down.home.join("nat/.ssh/authorized_keys");
    std::fs::write(&own_path, format!("{}{}\n", down.authorized_keys("nat"), alice.key.public)).unwrap();
    down.set_windows_admins(&["ops"]);
    let c = cleanup(&dev).await;
    assert!(!down.admin_authorized_keys().contains(&bare), "ops cleaned the shared file: {}", down.admin_authorized_keys());
    assert!(down.authorized_keys("nat").contains(&bare), "the hand-added copy stays: {}", down.authorized_keys("nat"));
    assert_eq!(c.keys_left, 0, "{:?}", c.accounts);
}

/// 已知是 Windows 的裝置上平台探測失敗（SFTP 照常）：分不出誰是管理員，新的金鑰不往任何檔寫，面板說為什麼；探測恢復後
/// 裝到共用檔。以前會寫進帳號自己的檔（管理員的 sshd 不讀它）。
/// The platform probe fails on a device known to be Windows (SFTP still works): who is an administrator cannot be
/// told, so a new key is written nowhere and the panel says why; once the probe works it goes to the shared file. It
/// used to land in the account's own file, which an administrator's sshd never reads.
#[tokio::test]
async fn a_failed_probe_on_a_windows_device_writes_no_key_to_a_guessed_file() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let boxm = lab.machine_with("winprobe", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winprobe", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    let ops = lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    let sync = || async {
        lab.app.state.device_keys.forget_platform(dev.at());
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await
    };
    sync().await;
    assert!(boxm.admin_authorized_keys().contains(&alice.key.bare()), "{}", boxm.admin_authorized_keys());

    boxm.set_probe_fails(true);
    let second = lab.keygen("alice-2");
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "alice-2", "key": second.public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let second_id = r.json["id"].as_i64().unwrap();
    // 第二把只給 ops：ops 在共用檔還沒有任何紀錄，只能靠「這台是 Windows」的跡象認出來。/ The second key is for ops
    // only, which has no record in the shared file yet: only the device's signs of Windows tell.
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [second_id], "accounts": [ops]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = sync().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!boxm.authorized_keys("ops").contains(&second.bare()), "not in a guessed own file: {}", boxm.authorized_keys("ops"));
    assert!(!boxm.admin_authorized_keys().contains(&second.bare()), "{}", boxm.admin_authorized_keys());
    let status = r.json["sync"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().find(|s| s["username"] == "ops").cloned().unwrap_or_else(|| panic!("{}", r.text));
    assert!(status["error"].as_str().unwrap_or_default().contains("Windows administrator"), "the panel says why: {status}");
    assert_eq!(r.json["platform"]["held"], true, "the panel says changes wait: {}", r.json["platform"]);

    boxm.set_probe_fails(false);
    wait::until_async("the key to reach the shared file once the probe works", LIMIT, async || {
        sync().await;
        boxm.admin_authorized_keys().contains(&second.bare())
    })
    .await;
    assert!(!boxm.authorized_keys("ops").contains(&second.bare()), "{}", boxm.authorized_keys("ops"));
}

/// 升級之後自己檔裡那份沒清掉（那一步失敗），接著帳號被移出這條通道、金鑰也撤銷了：留在自己檔裡的那份照樣會再試，檔案能讀
/// 了就清掉。以前帳號一離開就再也不試，之後降級時那份又生效。
/// After a promotion the own file's copy could not be cleaned (that step failed), then the account left the tunnel and
/// the key was revoked: the copy left in the own file is still retried and goes once the file can be read. It used to
/// be dropped with the account, and would count again after a later demotion.
#[tokio::test]
async fn an_own_file_cleanup_that_failed_is_retried_after_the_account_left() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["ops"], ..Default::default() };
    let boxm = lab.machine_with("winretry", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winretry", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    let sync = || async {
        lab.app.state.device_keys.forget_platform(dev.at());
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await
    };
    sync().await;
    let bare = alice.key.bare();
    let own_path = boxm.home.join("nat/.ssh/authorized_keys");
    let own_text = boxm.authorized_keys("nat");
    assert!(own_text.contains(&bare), "{own_text}");
    let stranded = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_stranded WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };

    // nat 的檔讀不到（變成目錄），升成管理員：金鑰到共用檔，自己檔裡那份記成留著。/ nat's file cannot be read (a
    // directory now) and nat is promoted: the key reaches the shared file, the own file's copy is recorded as left.
    std::fs::remove_file(&own_path).unwrap();
    std::fs::create_dir(&own_path).unwrap();
    boxm.set_windows_admins(&["nat", "ops"]);
    wait::until_async("the key to reach the shared file", LIMIT, async || {
        sync().await;
        boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
    assert_eq!(stranded().await, 1, "the own file's copy waits to be cleaned");

    // 撤銷、nat 離開這條通道；檔案又能讀了：那份照樣被清掉。/ Revoked, nat leaves the tunnel; the file is readable again:
    // the copy is still cleaned.
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.delete(&format!("/api/reverse/server/usernames/{nat}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    // 共用檔先清好（nat 的紀錄跟著走），自己的檔還是讀不到：之後 nat 名下只剩留在自己檔裡的那筆。/ The shared file is
    // cleaned first (nat's record goes with it) while the own file still cannot be read: all nat has left is the
    // stranded copy.
    wait::until_async("the revoked key to leave the shared file", LIMIT, async || {
        sync().await;
        !boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
    let installed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_key_installed WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert_eq!((installed, stranded().await), (0, 1), "only the stranded copy is left");
    sync().await;
    std::fs::remove_dir(&own_path).unwrap();
    std::fs::write(&own_path, &own_text).unwrap();
    wait::until_async("the own file's copy to be cleaned after nat left", LIMIT, async || {
        sync().await;
        stranded().await == 0
    })
    .await;
    assert!(!boxm.authorized_keys("nat").contains(&bare), "{}", boxm.authorized_keys("nat"));
    assert!(!boxm.admin_authorized_keys().contains(&bare), "{}", boxm.admin_authorized_keys());
}

/// 「這台是 Windows」是通道的持久事實（#734）：伺服器重開（記憶體清空）之後，就算這台沒有任何紀錄在共用管理員檔，探測失敗時
/// 也不會把管理員帳號的金鑰寫進它自己的檔（管理員的 sshd 不讀那裡）。以前只記在記憶體裡，重開就忘了。
/// "This device is Windows" is a durable fact of the tunnel (#734): after a restart (memory cleared), even with no record
/// in the shared administrators file, a failed probe does not write an administrator's key into its own file (which an
/// administrator's sshd never reads). It used to live in memory only and was lost on restart.
#[tokio::test]
async fn a_restart_does_not_forget_that_a_device_is_windows() {
    let Some(mut lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat"], ..Default::default() };
    let boxm = lab.machine_with("winrestart", &[("nat", &[&lab.service]), ("pi", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("pi");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winrestart", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    let pi = lab.username(&alice, &dev, "pi").await;
    let alice_key = key_id(&lab, &alice).await;
    let device = dev.at();
    // 只裝給一般帳號 pi：共用檔裡沒有任何紀錄。/ Installed for the plain account pi only: no record in the shared file.
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [pi]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(boxm.authorized_keys("pi").contains(&alice.key.bare()), "{}", boxm.authorized_keys("pi"));

    // 重開：狀態整個重建（DB 留著），探測也開始失敗；再把一把金鑰給管理員 nat。/ A restart: the state is rebuilt from
    // scratch (the DB stays) and the probe starts failing; then a key is given to the administrator nat.
    lab.reconfigure(|_| {});
    boxm.set_probe_fails(true);
    let second = lab.keygen("alice-2");
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "alice-2", "key": second.public})).await;
    let second_id = r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [second_id], "accounts": [nat]})).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!boxm.authorized_keys("nat").contains(&second.bare()), "not in a guessed own file: {}", boxm.authorized_keys("nat"));
    assert_eq!(r.json["platform"]["held"], true, "{}", r.json["platform"]);

    boxm.set_probe_fails(false);
    lab.app.state.device_keys.forget_platform(device);
    wait::until_async("the key to reach the shared file once the probe works", LIMIT, async || {
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
        boxm.admin_authorized_keys().contains(&second.bare())
    })
    .await;

    // 忘掉 host key（之後連上的可能是另一台機器）：存下的平台也不算了。/ The host key is forgotten (whatever connects
    // next may be another machine): the stored platform goes too.
    let platform_rows = || async {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_device_platform WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&lab.app.state.db.read).await.unwrap();
        n
    };
    assert_eq!(platform_rows().await, 1);
    let r = lab.app.delete(&format!("/api/reverse/server/{}/host-key", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(platform_rows().await, 0, "a replaced machine's platform is not kept");
    // 安裝紀錄留著（可能還是同一台，撤銷要靠它們），但每個帳號都要重新核對一次，核對完就不再是「還沒對過」。/ The install
    // records stay (it may be the same machine; revocations need them), but every account is checked again, and once
    // checked it is settled.
    let count = |sql: &'static str| {
        let db = lab.app.state.db.read.clone();
        let id = dev.tunnel_id;
        async move {
            let n: i64 = sqlx::query_scalar(sql).bind(id).fetch_one(&db).await.unwrap();
            n
        }
    };
    assert!(count("SELECT COUNT(*) FROM telepy_device_key_installed WHERE tunnel_id = ?").await > 0, "records kept");
    assert!(count("SELECT COUNT(*) FROM telepy_device_key_sync WHERE tunnel_id = ? AND unsettled = 1").await > 0, "accounts to check again");
    wait::until_async("every account to be checked again", LIMIT, async || {
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
        count("SELECT COUNT(*) FROM telepy_device_key_sync WHERE tunnel_id = ? AND unsettled = 1").await == 0
    })
    .await;
}

/// 指到同一台機器的兩條通道共用一把金鑰檔的鎖（機器＝釘選的 host key，#734）：一條的同步不能拿著另一條清理之前讀到的內容
/// 把剛清掉的金鑰寫回去。還沒釘選的通道各自一把。
/// Two tunnels leading to one machine share one key-file lock (the machine = the pinned host key, #734): one tunnel's sync
/// cannot write back, from content read before the other's cleanup, the keys it just removed. A tunnel with nothing
/// pinned has its own.
#[tokio::test]
async fn tunnels_to_one_machine_share_its_key_file_lock() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let machine = lab.machine("shared-box", &[("root", &[&lab.service])], false).await;
    let other = lab.machine("other-box", &[("root", &[&lab.service])], false).await;
    let a = lab.device(&alice, "shared-a", &machine).await;
    let b = lab.device(&alice, "shared-b", &machine).await;
    let c = lab.device(&alice, "other-c", &other).await;
    for d in [&a, &b, &c] {
        lab.username(&alice, d, "root").await;
        // 第一次登入釘選 host key。/ The first login pins the host key.
        assert_eq!(lab.backend_exec(d, "root", "whoami").await.unwrap(), "root");
    }
    let state = &lab.app.state;
    let held = state.device_keys.lock_device(state, a.tunnel_id).await.unwrap();
    let wait = Duration::from_millis(300);
    assert!(tokio::time::timeout(wait, state.device_keys.lock_device(state, b.tunnel_id)).await.is_err(), "the sibling waits while the machine's file is being changed");
    assert!(tokio::time::timeout(wait, state.device_keys.lock_device(state, c.tunnel_id)).await.is_ok(), "another machine does not wait");
    drop(held);
    assert!(tokio::time::timeout(wait, state.device_keys.lock_device(state, b.tunnel_id)).await.is_ok(), "free once released");
}

/// 紀錄只代表它記下的那個檔（#734）：紀錄記的是舊路徑（例如家目錄搬了），帳號現在的檔裡有人手動放了同一把，撤銷時手動那行
/// 留著，舊路徑那筆記成「留在檔裡」，刪通道時算成還留著。以前會把現在這個檔裡手動加的拿掉，舊路徑那份就沒人管了。
/// A record speaks for the one file it names (#734): with a record naming an old path (say a moved home) and a
/// hand-added copy of the key in the account's current file, a revocation leaves the hand-added line, records the old
/// path's line as stranded, and a delete counts it as left. It used to remove the current file's hand-added copy and
/// leave the old path's copy unmanaged.
#[tokio::test]
async fn a_record_of_another_path_is_not_taken_as_this_files() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("moved-home", &[("pi", &[&lab.service])], false).await;
    boxm.account_home("pi");
    let dev = lab.device(&alice, "moved-home", &boxm).await;
    lab.username(&alice, &dev, "pi").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let bare = alice.key.bare();
    assert!(boxm.authorized_keys("pi").contains(&bare));
    // 紀錄指到舊家目錄；現在這個檔裡那行當成手動加的。/ The record points at the old home; the line in the current file
    // stands for a hand-added copy.
    sqlx::query("UPDATE telepy_device_key_installed SET file = '/old/home/pi/.ssh/authorized_keys' WHERE tunnel_id = ?").bind(dev.tunnel_id).execute(&lab.app.state.db.write).await.unwrap();

    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(boxm.authorized_keys("pi").contains(&bare), "the current file's copy is not Telepy's to take: {}", boxm.authorized_keys("pi"));
    let left: Vec<String> = sqlx::query_scalar("SELECT file FROM telepy_device_key_stranded WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_all(&lab.app.state.db.read).await.unwrap();
    assert_eq!(left, ["/old/home/pi/.ssh/authorized_keys"], "the old path's line is recorded where it is");
    let tunnel = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let opts = telepy_server::device_keys::CleanupOptions { device_keys: true, device: true };
    let c = wait::within("the cleanup", Duration::from_secs(60), telepy_server::device_keys::forget_tunnel(&lab.app.state, &tunnel, opts, &[], &Default::default())).await;
    assert_eq!(c.keys_left, 1, "a line no unit could reach is reported as left: {:?}", c.accounts);
}

/// 家目錄在符號連結後面（NAS 的 `/var/services/homes`、把 `/home` 放在 `/var/home` 的系統），帳號原本也沒有金鑰檔：Telepy 建出
/// 那個檔時記下的路徑，就是之後每次開到的那個，所以移出清單時那把金鑰真的會離開檔案。
/// A home behind a symlink (a NAS's `/var/services/homes`, a system with its `/home` in `/var/home`) and no key file yet:
/// the path recorded when Telepy creates the file is the one it opens every time after, so a key taken off the list
/// really leaves the file.
#[tokio::test]
async fn a_key_in_a_file_telepy_created_behind_a_link_comes_off_again() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let nas = lab.machine_with("linked-home", &[("pi", &[&lab.service])], opts).await;
    std::fs::create_dir_all(nas.home.join("volume1/pi")).unwrap();
    std::os::unix::fs::symlink("volume1/pi", nas.home.join("pi")).unwrap();
    let dev = lab.device(&alice, "linked-home", &nas).await;
    lab.username(&alice, &dev, "pi").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    let bare = alice.key.bare();
    assert!(nas.authorized_keys("pi").contains(&bare), "{}", nas.authorized_keys("pi"));

    lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!nas.authorized_keys("pi").contains(&bare), "Telepy put it there, so Telepy takes it off: {}", nas.authorized_keys("pi"));

    // 記下的是經過連結的那個路徑（建檔時問不到實際位置，或以前的版本記的），之後開到的是實際的：說的是同一個檔，一樣拿得掉。
    // 已經被當成別的檔、留在那裡的也是：下次有別的事要動這個檔的時候（這裡是另一把金鑰）就跟著走。手動移除、還原，和刪掉通道時也一樣。
    // What was recorded is the path through the link (the real place couldn't be asked for as the file was created, or an earlier version recorded it) and the real one is opened later: it is the same file, and the key comes off all the same.
    // So does one that was taken for another file's and left there: it goes the next time something else is to be done to the file (another key here). Removing it by hand, putting it back and deleting the tunnel go by the same.
    let through_the_link = nas.home.join("pi/.ssh/authorized_keys").to_string_lossy().into_owned();
    let db = &lab.app.state.db.write;
    let second = lab.keygen("alice-2");
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "alice-2", "key": second.public})).await;
    let second_key = r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let fingerprint = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json[0]["fingerprint"].clone();
    #[derive(Debug, PartialEq)]
    enum How {
        Recorded,
        LeftBehind,
        ByHand,
    }
    for how in [How::Recorded, How::LeftBehind, How::ByHand] {
        lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await;
        assert!(nas.authorized_keys("pi").contains(&bare), "{how:?}: {}", nas.authorized_keys("pi"));
        lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
        let marked = sqlx::query("UPDATE telepy_device_key_installed SET file = ? WHERE key_bare = ?").bind(&through_the_link).bind(&bare).execute(db).await.unwrap();
        assert_eq!(marked.rows_affected(), 1, "{how:?}");
        if how == How::LeftBehind {
            let row = "INSERT INTO telepy_device_key_stranded (tunnel_id, file, key_bare, fingerprint, username, user_id, created_at) SELECT tunnel_id, file, key_bare, fingerprint, username, user_id, installed_at FROM telepy_device_key_installed WHERE key_bare = ?";
            sqlx::query(row).bind(&bare).execute(db).await.unwrap();
            sqlx::query("DELETE FROM telepy_device_key_installed WHERE key_bare = ?").bind(&bare).execute(db).await.unwrap();
            lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [second_key]})).await;
        }
        let r = if how == How::ByHand {
            lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "pi", "fingerprint": fingerprint})).await
        } else {
            lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await
        };
        assert_eq!(r.status, StatusCode::OK, "{how:?}: {}", r.text);
        let file = nas.authorized_keys("pi");
        assert_eq!((file.contains(&bare), file.contains(&second.bare())), (false, how != How::Recorded), "{how:?}: {file}");
        let still: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM telepy_device_key_installed WHERE key_bare = ?1) + (SELECT COUNT(*) FROM telepy_device_key_stranded WHERE key_bare = ?1)").bind(&bare).fetch_one(db).await.unwrap();
        assert_eq!(still, 0, "{how:?}: nothing is recorded any more");
        if let Some(removal) = r.json["removal_id"].as_i64() {
            sqlx::query("UPDATE telepy_device_key_removal SET file = ? WHERE id = ?").bind(&through_the_link).bind(removal).execute(db).await.unwrap();
            let r = lab.app.post(&path(dev.tunnel_id, &format!("authorized-keys/restore/{removal}")), Some(&alice.token), json!({})).await;
            assert!(r.status == StatusCode::OK && nas.authorized_keys("pi").contains(&bare), "{}", r.text);
        }
    }
    sqlx::query("UPDATE telepy_device_key_installed SET file = ? WHERE key_bare = ?").bind(&through_the_link).bind(second.bare()).execute(db).await.unwrap();
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=true", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!((r.status, r.json["keys_left"].as_i64()), (StatusCode::OK, Some(0)), "{}", r.text);
    let file = nas.authorized_keys("pi");
    assert!(!file.contains(&second.bare()) && file.contains(&bare), "Telepy's own goes, the line put back by hand stays: {file}");
}

/// 手動移除記下它開的檔；還原只寫回那個檔（#734）。帳號現在讀的已經是別的檔，就不還原、說為什麼。另一條通道的服務金鑰，
/// 手動移除一律不動。/ A manual removal records the file it opened; a restore writes back only there (#734). If the account
/// now reads another file, nothing is restored and it says why. Another tunnel's service key is never removed by hand.
#[tokio::test]
async fn a_restore_goes_back_to_the_file_it_came_from_and_service_keys_stay() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let boxm = lab.machine("restore-box", &[("ubuntu", &[&lab.service])], false).await;
    let home = boxm.account_home("ubuntu");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let hand = fake_ed25519(320, "by-hand");
    let dev = lab.device(&alice, "restore-box", &boxm).await;
    let sibling = lab.device(&alice, "restore-sibling", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let sibling_key = telepy_server::ssh::tunnel_keys::ensure(&lab.app.state, sibling.tunnel_id).await.unwrap();
    std::fs::write(home.join(".ssh/authorized_keys"), format!("{}\n{hand}\n{sibling_key}\n", lab.service.public)).unwrap();
    let r = lab.app.get(&path(dev.tunnel_id, "authorized-keys"), Some(&alice.token)).await;
    let lines = r.json["accounts"][0]["lines"].as_array().unwrap_or_else(|| panic!("{}", r.text)).clone();
    let fp = |comment: &str| lines.iter().find(|l| l["comment"].as_str().is_some_and(|c| c.contains(comment))).unwrap_or_else(|| panic!("{comment}: {lines:?}"))["fingerprint"].as_str().unwrap().to_string();

    // 另一條通道的服務金鑰：不動。/ The other tunnel's service key: left alone.
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp(&format!("telepy-tunnel-{}", sibling.tunnel_id))})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("service_key")), "{}", r.text);
    assert!(boxm.authorized_keys("ubuntu").contains(&sibling_key));

    // 手動那行移掉，紀錄的檔改成別的路徑：還原拒絕。/ The hand-added line removed, the record's file changed: refused.
    let r = lab.app.post(&path(dev.tunnel_id, "authorized-keys/remove"), Some(&alice.token), json!({"username": "ubuntu", "fingerprint": fp("by-hand")})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let removal = r.json["removal_id"].as_i64().unwrap();
    let file: Option<String> = sqlx::query_scalar("SELECT file FROM telepy_device_key_removal WHERE id = ?").bind(removal).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert!(file.as_deref().is_some_and(|f| f.ends_with(".ssh/authorized_keys")), "{file:?}");
    sqlx::query("UPDATE telepy_device_key_removal SET file = '/old/home/ubuntu/.ssh/authorized_keys' WHERE id = ?").bind(removal).execute(&lab.app.state.db.write).await.unwrap();
    let r = lab.app.post(&path(dev.tunnel_id, &format!("authorized-keys/restore/{removal}")), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("file_moved")), "{}", r.text);
    assert!(!boxm.authorized_keys("ubuntu").contains(&hand), "nothing restored elsewhere");
    // 記這一欄之前的移除（沒有檔案）：說不出從哪來，不還原。/ A removal from before the file was recorded: it cannot tell
    // where it came from, so nothing is restored.
    sqlx::query("UPDATE telepy_device_key_removal SET file = NULL WHERE id = ?").bind(removal).execute(&lab.app.state.db.write).await.unwrap();
    let r = lab.app.post(&path(dev.tunnel_id, &format!("authorized-keys/restore/{removal}")), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("file_moved")), "{}", r.text);
    // 檔對了就還原。/ With the right file it is restored.
    sqlx::query("UPDATE telepy_device_key_removal SET file = ? WHERE id = ?").bind(file).bind(removal).execute(&lab.app.state.db.write).await.unwrap();
    let r = lab.app.post(&path(dev.tunnel_id, &format!("authorized-keys/restore/{removal}")), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(boxm.authorized_keys("ubuntu").contains(&hand));
}

/// 降級的帳號登不進去（開不了任何檔），撤銷的金鑰照樣由還是管理員的帳號從共用檔清掉（#734）：升降級是探測就看得出來的，
/// 紀錄先留在原路徑，不必等那個帳號登得進去。/ A demoted account that cannot log in (cannot open any file): a revoked key
/// is still cleaned from the shared file by an account that is still an administrator (#734) — a promotion or demotion
/// shows in the probe, so the record stays at its path first instead of waiting for that account to log in.
#[tokio::test]
async fn a_demoted_account_that_cannot_log_in_does_not_keep_its_key_in_the_shared_file() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { pretend_windows: true, windows_admins: &["nat", "ops"], ..Default::default() };
    let boxm = lab.machine_with("winlocked", &[("nat", &[&lab.service]), ("ops", &[&lab.service])], opts).await;
    boxm.account_home("nat");
    boxm.account_home("ops");
    std::fs::write(boxm.admin_authorized_keys_path(), "# admins only\n").unwrap();
    let dev = lab.device(&alice, "winlocked", &boxm).await;
    let nat = lab.username(&alice, &dev, "nat").await;
    lab.username(&alice, &dev, "ops").await;
    let alice_key = key_id(&lab, &alice).await;
    lab.app.post(&path(dev.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key], "accounts": [nat]})).await;
    let sync = || async {
        lab.app.state.device_keys.forget_platform(dev.at());
        lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&alice.token), json!({})).await
    };
    sync().await;
    let bare = alice.key.bare();
    assert!(boxm.admin_authorized_keys().contains(&bare), "{}", boxm.admin_authorized_keys());

    // nat 降級、而且登不進去；金鑰撤銷。/ nat is demoted and cannot log in; the key is revoked.
    boxm.set_windows_admins(&["ops"]);
    boxm.set_slow_login("nat", 1);
    lab.app.state.pool.reap(Duration::ZERO);
    let r = lab.app.delete(&path(dev.tunnel_id, &format!("device-keys/{alice_key}")), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    wait::until_async("ops to take the revoked key out of the shared file", Duration::from_secs(40), async || {
        sync().await;
        !boxm.admin_authorized_keys().contains(&bare)
    })
    .await;
}
