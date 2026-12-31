//! 刪隧道前的檢查與刪除時的清理（common::lab）：檢查列出分享、Telepy 裝過的金鑰、MCP 授權與 AI session；
//! 刪除依選項從裝置移除金鑰（與服務金鑰）、撤銷只限這條隧道的授權、把隧道從其他授權拿掉，並踢掉裝置的連線。
//! The delete check and the cleanup on delete, on the SSH lab: keys removed from the real device files,
//! grants revoked / detached, the device's gateway connection dropped.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{sftp_server_bin, Lab, LabUser};
use serde_json::{json, Value};
use telepy_server::db;

async fn client(lab: &Lab, id: &str, name: &str) {
    db::oauth::client_create(
        &lab.app.state.db,
        db::oauth::NewClient {
            client_id: id,
            client_secret_hash: None,
            client_name: name,
            redirect_uris: &["http://localhost:9/cb".to_string()],
            token_endpoint_auth_method: "none",
            client_uri: None,
            logo_uri: None,
            device: false,
        },
    )
    .await
    .unwrap();
}

async fn grant(lab: &Lab, user: &LabUser, client_id: &str, tunnels: Option<&[i64]>) -> i64 {
    let expires = telepy_server::util::db_time(chrono::Utc::now() + chrono::Duration::days(30));
    db::oauth::grant_create(
        &mut *lab.app.state.db.write.acquire().await.unwrap(),
        db::oauth::NewGrant {
            user_id: user.id,
            client_id,
            scope: "tunnels:read ssh:exec",
            tunnel_ids: tunnels,
            resource: "http://localhost/mcp",
            refresh_token_hash: &format!("hash-{client_id}-{}", user.id),
            refresh_expires_at: &expires,
        },
    )
    .await
    .unwrap()
    .id
}

fn coverages(check: &Value) -> Vec<(String, String, String)> {
    check["grants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["client_name"].as_str().unwrap().to_string(), g["user"]["username"].as_str().unwrap().to_string(), g["coverage"].as_str().unwrap().to_string()))
        .collect()
}

fn own(v: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    v.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect()
}

/// 刪除進度通知：(step, state) 依收到的順序。/ The live delete progress as (step, state), in order.
fn progress(rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>, tunnel: i64) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        let v: Value = serde_json::from_str(&msg).unwrap();
        let m = &v["message"];
        if m["action"] == "TUNNEL-DELETE-PROGRESS" && m["tunnel_id"] == tunnel {
            out.push((m["step"].as_str().unwrap().to_string(), m["state"].as_str().unwrap().to_string()));
        }
    }
    out
}

/// 回應裡每一步怎麼結束。/ How each step ended, from the response.
fn ended(report: &Value) -> Vec<(String, String)> {
    report["steps"].as_array().unwrap().iter().map(|s| (s["step"].as_str().unwrap().to_string(), s["state"].as_str().unwrap().to_string())).collect()
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[tokio::test]
async fn delete_check_and_cleanup_on_a_live_device() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("root", &[&lab.service])], false).await;
    for account in ["ubuntu", "root"] {
        let home = boxm.account_home(account);
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/authorized_keys"), "# by hand\n").unwrap();
    }
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.username(&alice, &dev, "root").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let alice_key = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json[0]["id"].as_i64().unwrap();
    let base = format!("/api/reverse/server/{}", dev.tunnel_id);
    let r = lab.app.post(&format!("{base}/device-keys"), Some(&alice.token), json!({"user_key_ids": [alice_key]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&format!("{base}/device-keys/sync"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(boxm.authorized_keys("ubuntu").contains(&alice.key.bare()));

    let other = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "other", key: &lab.keygen("other-tunnel").public, reverse_port: 1, description: None },
    )
    .await
    .unwrap();
    for (id, name) in [("c-only", "Only App"), ("c-shared", "Shared App"), ("c-all", "All App")] {
        client(&lab, id, name).await;
    }
    let g_only = grant(&lab, &alice, "c-only", Some(&[dev.tunnel_id])).await;
    let g_shared = grant(&lab, &alice, "c-shared", Some(&[dev.tunnel_id, other.id])).await;
    let g_all = grant(&lab, &alice, "c-all", None).await;
    let g_bob = grant(&lab, &bob, "c-all", None).await;
    // carol 看不到這條隧道：她不限隧道的授權跟它無關。/ Carol cannot see the tunnel; her grant is unrelated.
    grant(&lab, &carol, "c-all", None).await;

    // --- 檢查：VIEW 的 bob 不能刪也不能看；alice 看到全部影響
    let check_path = format!("{base}/delete-check");
    assert_eq!(lab.app.get(&check_path, Some(&bob.token)).await.status, StatusCode::FORBIDDEN);
    let r = lab.app.get(&check_path, Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let c = r.json;
    assert_eq!(c["online"], true);
    assert_eq!(c["accounts"], json!(["ubuntu", "root"]));
    assert_eq!(c["sharees"], json!([{"id": bob.id, "username": "bob", "permission": "view", "is_active": true}]));
    // 移除腳本的名字：有安裝代號就用代號的，沒有就用隧道編號的舊名字。/ The uninstall script: install-id name, else the older one.
    let script = c["uninstall_script"].as_str().unwrap();
    match db::device_install::get(&lab.app.state.db, dev.tunnel_id).await.unwrap() {
        Some(r) => assert_eq!(script, format!("~/.ssh/telepy-{}-uninstall.sh", r.install_id)),
        None => assert_eq!(script, format!("~/.ssh/telepy-uninstall-{}.sh", dev.tunnel_id)),
    }
    let keys = c["device_keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1, "{c}");
    assert_eq!((keys[0]["owner"].as_str(), keys[0]["name"].as_str(), keys[0]["in_list"].as_bool()), (Some("alice"), Some("alice-laptop"), Some(true)));
    assert_eq!(keys[0]["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(
        coverages(&c),
        own(&[("Only App", "alice", "only"), ("Shared App", "alice", "shared"), ("All App", "alice", "all"), ("All App", "bob", "all")])
    );
    assert_eq!(c["grants"][1]["other_tunnels"], 1);
    assert_eq!(c["grants"][3]["mine"], false);
    // 自己的都能整個撤銷；bob 不限隧道的授權不行（只會少了這一條）。/ Alice may revoke her own; not bob's unrestricted one.
    let can: Vec<bool> = c["grants"].as_array().unwrap().iter().map(|g| g["can_revoke"].as_bool().unwrap()).collect();
    assert_eq!(can, vec![true, true, true, false]);

    // --- 刪除：移除金鑰 + 服務金鑰、撤銷只限這條的授權，再加上 alice 選的整個撤銷（bob 的那個會被忽略）
    let mut alice_rx = lab.app.state.hub.subscribe_user(alice.id);
    let mut bob_rx = lab.app.state.hub.subscribe_user(bob.id);
    let r = lab
        .app
        .delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=true&revoke_grants=true&revoke_grant_ids={g_all},{g_bob}", dev.tunnel_id), Some(&alice.token))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rep = r.json;
    assert_eq!((rep["deleted"].as_bool(), rep["online"].as_bool(), rep["keys_left"].as_i64()), (Some(true), Some(true), Some(0)), "{rep}");
    for a in rep["accounts"].as_array().unwrap() {
        assert_eq!((a["removed"].as_i64(), a["service_key_removed"].as_bool(), a["error"].clone()), (Some(1), Some(true), Value::Null), "{rep}");
    }
    assert_eq!((rep["grants_revoked"].as_i64(), rep["grants_detached"].as_i64()), (Some(2), Some(1)), "{rep}");
    assert_eq!(rep["device_disconnected"], true);
    // 沒要移除服務：那三步略過（off），金鑰與 Telepy 端照做；每步先 active 再結束，只送給按刪除的人。
    // No service removal: those steps are skipped (off); every step goes active first, and only to the person deleting.
    let want = [("service", "skipped"), ("keys", "done"), ("stop", "skipped"), ("telepy", "done"), ("disconnect", "done"), ("watch", "skipped")];
    assert_eq!(ended(&rep), pairs(&want), "{rep}");
    assert_eq!(rep["steps"][0]["reason"], "off");
    assert_eq!((rep["steps"][1]["removed"].as_i64(), rep["steps"][1]["service_key"].as_bool()), (Some(2), Some(true)), "{rep}");
    assert_eq!((rep["steps"][3]["revoked"].as_i64(), rep["steps"][3]["detached"].as_i64()), (Some(2), Some(1)));
    assert_eq!(rep["steps"][4]["was_connected"], true);
    let live = progress(&mut alice_rx, dev.tunnel_id);
    let mut expect = Vec::new();
    for (step, state) in want {
        if state != "skipped" {
            expect.push((step, "active"));
        }
        expect.push((step, state));
    }
    assert_eq!(live, pairs(&expect));
    assert!(progress(&mut bob_rx, dev.tunnel_id).is_empty(), "a sharee is not sent the deleter's progress");
    for account in ["ubuntu", "root"] {
        assert_eq!(boxm.authorized_keys(account), "# by hand\n", "{account}");
    }
    let only = db::oauth::grant_by_id(&lab.app.state.db, g_only).await.unwrap().unwrap();
    assert!(only.revoked_at.is_some());
    assert!(db::oauth::grant_by_id(&lab.app.state.db, g_all).await.unwrap().unwrap().revoked_at.is_some());
    assert!(db::oauth::grant_by_id(&lab.app.state.db, g_bob).await.unwrap().unwrap().revoked_at.is_none());
    let shared = db::oauth::grant_by_id(&lab.app.state.db, g_shared).await.unwrap().unwrap();
    assert_eq!((shared.revoked_at.is_none(), shared.tunnel_id_list()), (true, Some(vec![other.id])));
    // 裝置被踢掉，forward 釋放。/ The device was dropped and its forward released.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while lab.app.state.status.listen_ports().contains(&dev.reverse_port) {
        assert!(tokio::time::Instant::now() < deadline, "forward never released");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(lab.app.get(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn offline_delete_keeps_grants_by_default_and_app_details() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    // 從沒連上來的隧道 + 一筆「裝過」的紀錄 = 裝置離線時刪除。/ A tunnel that is offline, with an install record.
    let t = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "gone", key: &lab.keygen("gone-tunnel").public, reverse_port: 2, description: None },
    )
    .await
    .unwrap();
    db::device_keys::installed_insert(&lab.app.state.db, t.id, "pi", &alice.key.bare(), "SHA256:x", None, Some(alice.id)).await.unwrap();
    // `telepy login` 的登入也是一筆授權（不限通道）；確認畫面要說得出它不是 app。
    // A `telepy login` sign-in is a grant too (any tunnel); the confirmation has to be able to say it is not an app.
    client(&lab, "c-cli", "telepy CLI (mac)").await;
    let cli = grant(&lab, &alice, "c-cli", None).await;
    client(&lab, "c-only", "Only App").await;
    let g = grant(&lab, &alice, "c-only", Some(&[t.id])).await;
    db::ai_audit::insert(
        &lab.app.state.db,
        db::ai_audit::NewEvent { user_id: alice.id, grant_id: Some(g), client_name: "Only App", tool: "list_tunnels", ok: false, error: Some("boom"), ..Default::default() },
    )
    .await
    .unwrap();

    // --- app 詳細資料：本人看得到（client、統計、最近紀錄），別人 404
    let path = format!("/api/oauth/grants/{g}");
    assert_eq!(lab.app.get(&path, Some(&bob.token)).await.status, StatusCode::NOT_FOUND);
    let r = lab.app.get(&path, Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["tunnels"], json!([{"id": t.id, "name": "gone"}]));
    assert_eq!(r.json["client"]["redirect_hosts"], json!(["localhost:9"]));
    assert_eq!(r.json["client"]["public"], true);
    assert_eq!(r.json["user"]["username"], "alice");
    assert_eq!((r.json["stats"]["calls"].as_i64(), r.json["stats"]["failed"].as_i64()), (Some(1), Some(1)));
    assert_eq!(r.json["activity"][0]["tool"], "list_tunnels");
    assert_eq!(r.json["activity"][0]["grant_id"], g);
    assert_eq!(r.json["sessions"], json!([]));
    // 同一個 app 的紀錄也能從 /api/ai/activity 篩出來。/ The activity endpoint filters by grant too.
    let r = lab.app.get(&format!("/api/ai/activity?grant_id={g}"), Some(&alice.token)).await;
    assert_eq!(r.json.as_array().unwrap().len(), 1);
    let r = lab.app.get(&format!("/api/ai/activity?grant_id={}", g + 1), Some(&alice.token)).await;
    assert_eq!(r.json, json!([]));

    let r = lab.app.get(&format!("/api/reverse/server/{}/delete-check", t.id), Some(&alice.token)).await;
    assert_eq!((r.json["online"].as_bool(), r.json["device_keys"][0]["in_list"].as_bool()), (Some(false), Some(false)), "{}", r.text);
    assert_eq!(r.json["device_keys"][0]["owner"], "alice");
    let kinds: Vec<Value> = r.json["grants"].as_array().unwrap().iter().map(|g| json!([g["id"], g["kind"], g["cli_host"], g["device"]])).collect();
    assert_eq!(kinds, vec![json!([cli, "cli", "mac", false]), json!([g, "app", null, false])], "{}", r.text);

    // --- 沒帶選項：離線所以金鑰留在裝置上；授權不撤銷，但這條隧道從清單拿掉
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}", t.id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["online"].as_bool(), r.json["keys_left"].as_i64(), r.json["accounts"].clone()), (Some(false), Some(1), json!([])), "{}", r.text);
    assert_eq!((r.json["grants_revoked"].as_i64(), r.json["grants_detached"].as_i64()), (Some(0), Some(1)));
    assert_eq!(r.json["device_disconnected"], false);
    // 離線：裝置那幾步略過，Telepy 端照做。/ Offline: the device steps are skipped, Telepy's own are done.
    assert_eq!(ended(&r.json), pairs(&[("service", "skipped"), ("keys", "skipped"), ("stop", "skipped"), ("telepy", "done"), ("disconnect", "done"), ("watch", "skipped")]), "{}", r.text);
    assert_eq!((r.json["steps"][1]["reason"].as_str(), r.json["steps"][1]["keys_left"].as_i64()), (Some("offline"), Some(1)));
    assert_eq!(r.json["steps"][4]["was_connected"], false);
    let grants = lab.app.get("/api/oauth/grants", Some(&alice.token)).await.json;
    assert_eq!(grants[0]["tunnels"], json!([]), "{grants}");
    assert!(db::device_keys::installed_for_tunnel(&lab.app.state.db, t.id).await.unwrap().is_empty());
}

/// 刪除時連裝置上的隧道服務一起移除：裝置是真的 `/bin/sh`（HOME 在暫存目錄），隧道本身就是 lab 的 `ssh -NR`。
/// 放一份「一行指令安裝」的背景迴圈檔案 + 下載的腳本 + 不相干的檔案；刪完要：檔案沒了、不相干的還在、
/// 裝置自己斷線（停止腳本殺掉了 ssh）而且沒再連回來。
/// The tunnel service goes too: a real shell device whose own `ssh -NR` must be stopped, join files removed,
/// unrelated files kept, and the gateway sees the device drop by itself without coming back.
#[tokio::test]
async fn delete_removes_the_tunnel_service_from_the_device() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    // 裝置的 ssh 要求 -R 0（新腳本的寫法）：號碼認不出它，只有金鑰認得。/ The device asks for -R 0: only its key identifies it.
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let (id, port) = (dev.tunnel_id, dev.reverse_port);
    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let write = |name: &str, body: String| std::fs::write(home.join(name), body).unwrap();
    write(&format!(".ssh/telepy-tunnel-{id}.sh"), format!("#!/bin/sh\nwhile :; do\n    ssh -NT -i $HOME/.ssh/telepy_tunnel_ed25519 -R 0:localhost:22 telepy@gw\n    sleep 10\ndone\n"));
    write(&format!(".ssh/telepy-tunnel-{id}.log"), "connected\n".into());
    write(&format!(".ssh/telepy-uninstall-{id}.sh"), format!("#!/bin/sh\n# Stops and removes the Telepy tunnel box (#{id}) installed by the join script.\n"));
    write(".ssh/telepy_tunnel_ed25519", "private\n".into());
    write(".ssh/telepy_tunnel_ed25519.pub", format!("{}\n", dev.key.public));
    write(".ssh/telepy_tunnel_other", "private\n".into());
    write(".ssh/telepy_tunnel_other.pub", "ssh-ed25519 AAAAother other\n".into());
    write(".ssh/telepy_known_hosts", "telepy-gw-1 ssh-ed25519 AAAAhost\n".into());
    // 新式腳本（-R 0 + 金鑰）、舊式腳本（號碼）都是這條隧道的；別把金鑰或號碼的留下。/ New (key) and old (number) scripts are
    // this tunnel's; a stranger's key or number stays.
    write("telepy-ssh.sh", "ssh -i ~/.ssh/telepy_tunnel_ed25519 -NR '*:0:localhost:22' telepy@gw\n".into());
    write("telepy-old.sh", format!("ssh -NR '*:{port}:localhost:22' telepy@gw\n"));
    write("other.sh", "ssh -i ~/.ssh/telepy_tunnel_other -NR '*:0:localhost:22' telepy@gw\n".into());
    write("other-old.sh", format!("ssh -NR '*:{}:localhost:22' telepy@gw\n", port as u32 + 1));

    let mut rx = lab.app.state.hub.subscribe_user(alice.id);
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 每一步都做了：清服務與清金鑰同時開始，停了就刪，最後才看它有沒有回來（沒有）。
    // Every step ran: the service and the keys start together, the delete follows the stop, and only then is it watched
    // for coming back (it does not).
    let want = ["service", "keys", "stop", "telepy", "disconnect", "watch"];
    assert_eq!(ended(&r.json), want.iter().map(|s| (s.to_string(), "done".to_string())).collect::<Vec<_>>(), "{}", r.json["steps"]);
    assert!(r.json["steps"][0]["found"].as_i64().unwrap() >= 2, "{}", r.json["steps"]);
    assert_eq!(r.json["steps"][4]["was_connected"], false, "it had already dropped by itself");
    let live = progress(&mut rx, id);
    assert_eq!(live[..2], pairs(&[("service", "active"), ("keys", "active")]));
    assert!(live[2..4].contains(&("service".into(), "done".into())) && live[2..4].contains(&("keys".into(), "done".into())), "{live:?}");
    assert_eq!(live[4..], want[2..].iter().flat_map(|s| [(s.to_string(), "active".to_string()), (s.to_string(), "done".to_string())]).collect::<Vec<_>>());
    let svc = &r.json["service"];
    let items: Vec<(String, String, String)> = svc["accounts"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap().to_string(), i["what"].as_str().unwrap().to_string(), i["detail"].as_str().unwrap().to_string()))
        .collect();
    let has = |kind: &str, what: &str, detail: &str| items.iter().any(|(k, w, d)| k == kind && w == what && d.contains(detail));
    assert_eq!(svc["accounts"][0]["platform"], "posix", "{svc}");
    assert!(has("found", "process", "-R *:0:"), "the running ssh (asking for 0, matched by its key) was found: {items:?}");
    assert!(has("found", "loop", &format!("telepy-tunnel-{id}.sh")), "{items:?}");
    assert!(has("removed", "key", "telepy_tunnel_ed25519.pub"), "{items:?}");
    assert!(has("kept", "key", "telepy_tunnel_other"), "{items:?}");
    assert!(items.iter().any(|(k, _, _)| k == "launched"), "{items:?}");
    assert_eq!((svc["found"].as_bool(), svc["launched"].as_bool(), svc["stopped"].as_bool(), svc["came_back"].as_bool()), (Some(true), Some(true), Some(true), Some(false)), "{svc}");

    // 檔案：這條隧道的都沒了（log 由停止腳本在停掉之後刪），其他的還在。/ Files: this tunnel's are gone, the rest stay.
    let gone = [format!(".ssh/telepy-tunnel-{id}.sh"), format!(".ssh/telepy-uninstall-{id}.sh"), ".ssh/telepy_tunnel_ed25519".into(), ".ssh/telepy_tunnel_ed25519.pub".into(), ".ssh/telepy_known_hosts".into(), "telepy-ssh.sh".into(), "telepy-old.sh".into(), format!(".ssh/telepy-tunnel-{id}.log")];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while gone.iter().any(|f| home.join(f).exists()) {
        assert!(tokio::time::Instant::now() < deadline, "left behind: {:?}", gone.iter().filter(|f| home.join(f).exists()).collect::<Vec<_>>());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for kept in [".ssh/telepy_tunnel_other", ".ssh/telepy_tunnel_other.pub", "other.sh", "other-old.sh"] {
        assert!(home.join(kept).exists(), "{kept} must stay");
    }
    // 停止腳本刪掉了自己。/ The stop script deleted itself.
    let leftovers: Vec<_> = std::fs::read_dir(home.join("tmp")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// 一行指令裝在容器裡的通道：盤點說它是容器（換連線方式說明不從這裡做），刪除時照標籤只拿掉它，連同設定、載體與
/// compose 檔；名稱像、標籤是別人的容器不碰。金鑰跟著走，除非同一個資料夾裡另一個安裝（連到別台伺服器、也在容器裡，沒有
/// 服務檔說得出來）還用著它。
/// A tunnel the one command put in a container: the survey calls it one (switching says it is not done from here), and a
/// delete removes exactly the container with this install's label, its settings, carrier and compose file. A
/// container that looks alike but carries another label stays. The key goes too, unless another install in the same
/// folder (to another server, in a container as well, so no service file says so) still uses it.
#[tokio::test]
async fn a_tunnel_in_a_container_is_surveyed_and_deleted_as_one() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    for (name, shared) in [("dock", false), ("dock-shared", true)] {
        let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
        let boxm = lab.machine_with(name, &[("pi", &[&lab.service])], opts).await;
        let home = boxm.account_home("pi");
        let dev = lab.device_requesting(&alice, name, &boxm, 0).await;
        lab.username(&alice, &dev, "pi").await;
        let id = telepy_server::db::device_install::ensure(&lab.app.state.db, dev.tunnel_id).await.unwrap();
        // 用 `--ssh-dir` 裝的：檔案不在 ~/.ssh，只有容器說得出在哪。/ Joined with `--ssh-dir`: only the container says where.
        let ssh = home.join("tunnel-files");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let mine = [format!("telepy-{id}.install"), format!("telepy-{id}.sh"), format!("telepy-{id}.known_hosts"), format!("telepy-{id}-ws.bin"), format!("telepy-docker-compose-{id}.yml")];
        for f in &mine {
            std::fs::write(ssh.join(f), "x\n").unwrap();
        }
        std::fs::write(ssh.join(&mine[1]), telepy_server::device_install::conf::LAUNCHER).unwrap();
        std::fs::write(ssh.join(&mine[2]), "").unwrap();
        let key = ssh.join("telepy_tunnel_ed25519");
        std::fs::write(&key, "private\n").unwrap();
        std::fs::write(key.with_extension("pub"), format!("{}\n", dev.key.public)).unwrap();
        std::fs::write(
            ssh.join(&mine[0]),
            format!("FORMAT=1\nINSTALL_ID={id}\nSERVICE=compose\nCLIENT=builtin\nCLIENT_BIN={bin}\nGATEWAY_USER=telepy\nGATEWAY_HOST=127.0.0.1\nGATEWAY_PORT={gw}\nWAY=ssh\nKEY={key}\nFORWARD=127.0.0.1:22\n", bin = ssh.join(&mine[3]).display(), gw = lab.gw_port, key = key.display()),
        )
        .unwrap();
        let other = ["telepy-zzzz9999.sh", "telepy-zzzz9999.install", "telepy-zzzz9999.known_hosts"].map(|f| ssh.join(f));
        if shared {
            std::fs::write(&other[0], telepy_server::device_install::conf::LAUNCHER).unwrap();
            std::fs::write(&other[1], format!("FORMAT=1\nINSTALL_ID=zzzz9999\nSERVICE=docker\nCLIENT=builtin\nGATEWAY_USER=telepy\nGATEWAY_HOST=elsewhere.example\nGATEWAY_PORT=2222\nWAY=ssh\nKEY={}\nFORWARD=127.0.0.1:22\n", key.display())).unwrap();
            std::fs::write(&other[2], "elsewhere.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n").unwrap();
        }
        // 兩個容器：這個安裝的、別的安裝的。/ Two containers: this install's and another install's.
        std::fs::write(
            home.join("bin/docker"),
            format!(
                "#!/bin/sh\necho \"$*\" >> '{log}'\n[ \"$1\" != -H ] || shift 2\ncase \"$1\" in\n ps) case \"$*\" in *label=telepy.install={id}) echo c1 ;; *label=*) ;; *) echo c1; echo c2 ;; esac ;;\n inspect) case \"$3:$4\" in *.Name*:c1) echo /renamed ;; *.Name*) echo /telepy-zzzz9999 ;; *Cmd*:c1) echo sh; echo {ssh}/telepy-{id}.sh ;; *) echo ;; esac ;;\nesac\n",
                log = home.join("docker.log").display(),
                ssh = ssh.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(home.join("bin/docker"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

        let v = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), json!({})).await;
        assert_eq!(v.json["switch"]["blocker"], "container", "{}", v.text);
        let containers: Vec<&str> = v.json["parts"].as_array().unwrap().iter().filter(|p| p["kind"] == "container").filter_map(|p| p["name"].as_str()).collect();
        assert_eq!(containers, ["renamed"], "found by its label: {}", v.text);

        let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_service=true", dev.tunnel_id), Some(&alice.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let removed = || std::fs::read_to_string(home.join("docker.log")).unwrap_or_default().lines().filter(|l| l.starts_with("rm ")).map(str::to_string).collect::<Vec<_>>();
        while removed().is_empty() || mine.iter().any(|f| ssh.join(f).exists()) {
            assert!(tokio::time::Instant::now() < deadline, "removed {:?}, left {:?}\n{}", removed(), mine.iter().filter(|f| ssh.join(f).exists()).collect::<Vec<_>>(), r.text);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(removed(), ["rm -f c1"], "only this install's container");
        for f in [key.clone(), key.with_extension("pub")] {
            assert_eq!(f.exists(), shared, "{}: {}", f.display(), r.text);
        }
        assert!(!shared || (other.iter().all(|f| f.exists()) && r.text.contains("something else uses it too")), "{}", r.text);
    }
}

/// 同一個帳號的兩條通道都由 dbclient 連過來（路由器；第二條要裝在別的資料夾，`--ssh-dir`），認得 gateway 的那幾行 known_hosts 只有先裝的那條記著：刪掉它，那幾行留給另一條，由它記下；再刪另一條才拿掉。
/// Two tunnels of one account dial in with dbclient (a router; the second has to be in a folder of its own, `--ssh-dir`), and only the one that joined first lists the known_hosts
/// lines the gateway is known by: deleting it leaves them to the other one, which lists them from then on; they go when that one is deleted too.
#[tokio::test]
async fn the_host_key_another_tunnel_here_reads_goes_with_that_one() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let router = lab.machine_with("router", &[("root", &[&lab.service])], opts).await;
    let home = router.account_home("root");
    let (ssh, elsewhere) = (home.join(".ssh"), home.join("tunnels"));
    for d in [&ssh, &elsewhere, &home.join("bin")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let known_hosts = ssh.join("known_hosts");
    let (mine, ours) = ("nas.lan ssh-ed25519 AAAAC3NAS\n", ["gw.example ssh-ed25519 AAAAC3GATEWAY", "gw.example ssh-rsa AAAAB3GATEWAY"]);
    std::fs::write(&known_hosts, format!("{mine}{}\n", ours.join("\n"))).unwrap();
    let listed = ours.map(|line| format!("KNOWN_HOSTS_LINE={line}\n")).concat();
    let mut tunnels = Vec::new();
    for (name, folder, lines) in [("first", &ssh, listed.as_str()), ("second", &elsewhere, "")] {
        let dev = lab.device_requesting(&alice, name, &router, 0).await;
        lab.username(&alice, &dev, "root").await;
        let id = telepy_server::db::device_install::ensure(&lab.app.state.db, dev.tunnel_id).await.unwrap();
        let settings = folder.join(format!("telepy-{id}.install"));
        std::fs::write(folder.join(format!("telepy-{id}.sh")), telepy_server::device_install::conf::LAUNCHER).unwrap();
        let text = format!("FORMAT=1\nINSTALL_ID={id}\nCLIENT=dbclient\nCLIENT_BIN=/usr/bin/dbclient\nGATEWAY_USER=telepy\nGATEWAY_HOST=gw.example\nFORWARD=127.0.0.1:22\nSERVICE=loop\nDBCLIENT_KNOWN_HOSTS={}\n{lines}", known_hosts.display());
        std::fs::write(&settings, text).unwrap();
        tunnels.push((dev.tunnel_id, settings));
    }
    std::fs::write(home.join("jobs"), format!("@reboot /bin/sh {} run\n", tunnels[1].1.with_extension("sh").display())).unwrap();
    std::fs::write(home.join("bin/crontab"), "#!/bin/sh\ncase \"$1\" in -l) cat \"$HOME/jobs\" ;; -) cat > \"$HOME/jobs\" ;; esac\n").unwrap();
    std::fs::set_permissions(home.join("bin/crontab"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let delete = async |tunnel: i64| {
        let r = lab.app.delete(&format!("/api/reverse/server/keys/{tunnel}?remove_service=true"), Some(&alice.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let items = r.json["service"]["accounts"][0]["items"].as_array().unwrap().clone();
        items.iter().filter(|i| i["what"] == "known_hosts").map(|i| format!("{} {}", i["kind"].as_str().unwrap(), i["detail"].as_str().unwrap())).collect::<Vec<_>>()
    };
    let [(first, settings), (second, others)] = &tunnels[..] else { unreachable!() };

    assert_eq!(delete(*first).await, [format!("kept {} (still used by {})", known_hosts.display(), others.display())]);
    assert_eq!(std::fs::read_to_string(&known_hosts).unwrap(), format!("{mine}{}\n", ours.join("\n")));
    assert!(!settings.exists() && std::fs::read_to_string(others).unwrap().ends_with(&format!("DBCLIENT_KNOWN_HOSTS={}\n{listed}", known_hosts.display())));

    assert_eq!(delete(*second).await, [format!("removed {} (the lines the join added)", known_hosts.display())]);
    assert_eq!(std::fs::read_to_string(&known_hosts).unwrap(), mine);
}

/// 等某一則通知（最多 `secs` 秒）。/ Wait for one notification (at most `secs` seconds).
async fn wait_for(rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>, secs: u64, want: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let msg = tokio::time::timeout(left, rx.recv()).await.expect("the notification came in time").expect("hub open");
        let v: Value = serde_json::from_str(&msg).unwrap();
        if want(&v["message"]) {
            return v["message"].clone();
        }
    }
}

/// 要聽的請求（`Accept: text/event-stream`，`telepy rm`）在自己的回應裡一步一步聽到，最後是原本的回應；被拒絕的照一般的
/// 錯誤回。刪掉不等「有沒有又連回來」：走到那一步時通道已經不在了，而裝置拿著同一把金鑰再來，報告說得出來。
/// A request that asks to hear (`Accept: text/event-stream`, `telepy rm`) gets the steps in its own answer and the usual
/// response last; a refusal stays an ordinary error. The delete does not wait for "does it come back": by that step the
/// tunnel is gone, and a device trying again with the same key is still reported.
#[tokio::test]
async fn a_delete_tells_its_steps_and_a_device_that_tries_again() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    // 裝置上那把會被刪掉：先留一份。/ The one on the device is deleted: keep a copy.
    let key = dev.key.path.with_file_name("kept-by-something-else");
    std::fs::copy(&dev.key.path, &key).unwrap();
    let ask = |id: i64| {
        let req = axum::http::Request::builder().method("DELETE").uri(format!("/api/reverse/server/keys/{id}?remove_service=true"));
        req.header("authorization", format!("Bearer {}", alice.token)).header("accept", "text/event-stream").body(axum::body::Body::empty()).unwrap()
    };
    let refused = lab.app.send(ask(id + 1000)).await;
    assert_eq!((refused.status, refused.json.is_object()), (StatusCode::NOT_FOUND, true), "{}", refused.text);

    let res = lab.app.router.clone().oneshot(ask(id)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let header = |name: &str| res.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    assert_eq!((header("content-type").as_str(), header("x-accel-buffering").as_str()), ("text/event-stream", "no"));
    let (mut body, mut text, mut steps, mut result) = (res.into_body(), String::new(), Vec::new(), Value::Null);
    let (mut again, mut so_far) = (None, Value::Null);
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(60), body.frame()).await.expect("something always comes") {
        text.push_str(std::str::from_utf8(&frame.unwrap().into_data().unwrap()).unwrap());
        while let Some((event, rest)) = text.split_once("\n\n").map(|(e, r)| (e.to_string(), r.to_string())) {
            text = rest;
            let field = |name: &str| event.lines().find_map(|l| l.strip_prefix(name)).unwrap_or_default().trim().to_string();
            match field("event:").as_str() {
                "step" => {
                    let step: Value = serde_json::from_str(&field("data:")).unwrap();
                    if (step["step"].as_str(), step["state"].as_str()) == (Some("watch"), Some("active")) {
                        assert!(db::tunnels::by_id(&lab.app.state.db, id).await.unwrap().is_none(), "deleted before it is watched");
                        assert!((1..=13).contains(&step["secs"].as_u64().unwrap()), "{step}");
                        so_far = step["report"].clone();
                        // 裝置上還有東西把它啟動起來。/ Something on the device starts it again.
                        let ssh = tokio::process::Command::new("ssh")
                            .args(["-NT", "-F", "/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"])
                            .args(["-p", &lab.gw_port.to_string(), "-i", &key.display().to_string(), "-R", "0:127.0.0.1:22", "telepy@127.0.0.1"])
                            .stdin(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .kill_on_drop(true)
                            .spawn();
                        again = Some(ssh.unwrap());
                    }
                    steps.push(step);
                }
                "result" => result = serde_json::from_str(&field("data:")).unwrap(),
                _ => assert!(event.starts_with(':'), "only a keep-alive has no name: {event}"),
            }
        }
    }
    assert!(again.is_some() && !again.unwrap().wait().await.unwrap().success(), "the gateway refused it");
    let of = |v: &[Value]| v.iter().map(|s| (s["step"].as_str().unwrap().to_string(), s["state"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    assert_eq!(of(&steps).last(), Some(&("watch".into(), "failed".into())), "{steps:?}");
    assert_eq!((result["status"].as_i64(), result["body"]["deleted"].as_bool(), result["body"]["service"]["came_back"].as_bool()), (Some(200), Some(true), Some(true)), "{result}");
    let ends: std::collections::BTreeSet<_> = of(&steps).into_iter().filter(|(_, state)| state != "active").collect();
    assert_eq!(ends, ended(&result["body"]).into_iter().collect(), "each end was told once it happened: {steps:?}");
    // 開始看之前就說了報告，只差它有沒有又來：不等的人也看得到要自己動手的事。/ The report was told before the watch
    // began, all but whether the device comes back: someone who does not wait still sees what is left to do by hand.
    let mut all_but_the_watch = result["body"].clone();
    all_but_the_watch["service"]["came_back"] = json!(false);
    all_but_the_watch["steps"].as_array_mut().unwrap().retain(|s| s["step"] != "watch");
    assert_eq!(so_far, all_but_the_watch);
    assert!(steps.iter().all(|s| s["report"].is_null() || s["step"] == "watch"), "only the watch carries it: {steps:?}");
}

/// 裝置上有個程式一直不回（容器引擎還在啟動之類），前面的代理又先放棄了請求：刪除照樣在伺服器上做完並通知；
/// 再刪一次是 409；叫它「跳過裝置」後不再等裝置，Telepy 自己的部分做完。
/// A program on the device never answers (a container engine still starting) and a proxy gave up on the request first:
/// the delete still finishes on the server and says so; a second delete is a 409; "skip the device" ends the wait and
/// Telepy's own part completes.
#[tokio::test]
async fn a_cut_delete_finishes_on_the_server_and_can_skip_a_stuck_device() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    // `docker` 在帳號 PATH 的最前面，而且永遠不回。/ A `docker` first in the account's PATH that never answers.
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::write(home.join("bin/docker"), "#!/bin/sh\nexec sleep 300\n").unwrap();
    std::fs::set_permissions(home.join("bin/docker"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;

    let mut rx = lab.app.state.hub.subscribe_user(alice.id);
    let req = axum::http::Request::builder()
        .method("DELETE")
        .uri(format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true"))
        .header("authorization", format!("Bearer {}", alice.token))
        .header("x-telepy-request", "cut-1")
        .body(axum::body::Body::empty())
        .unwrap();
    // 兩秒後放棄這個請求（像代理回 504）：handler 的 future 被丟掉，工作不能跟著停。
    // Give up on the request after two seconds (like a proxy's 504): the handler's future is dropped, the work must go on.
    assert!(tokio::time::timeout(Duration::from_secs(2), lab.app.send(req)).await.is_err(), "the device step is still running");
    wait_for(&mut rx, 10, |m| m["action"] == "TUNNEL-DELETE-PROGRESS" && m["step"] == "service" && m["state"] == "active").await;

    let again = lab.app.delete(&format!("/api/reverse/server/keys/{id}"), Some(&alice.token)).await;
    assert_eq!((again.status, again.json["code"].as_str()), (StatusCode::CONFLICT, Some("deleting")), "{}", again.text);
    let rename = lab.app.post(&format!("/api/reverse/server/{id}/device-install/rename"), Some(&alice.token), json!({})).await;
    assert_eq!(rename.status, StatusCode::CONFLICT, "no rename while it is being deleted: {}", rename.text);

    // 金鑰不等那個程式：服務還卡著，它已經清好了。/ The keys do not wait for that program: cleaned while the service step hangs.
    wait_for(&mut rx, 30, |m| m["action"] == "TUNNEL-DELETE-PROGRESS" && m["step"] == "keys" && m["state"] == "done").await;
    let skipped_at = tokio::time::Instant::now();
    let skip = lab.app.post(&format!("/api/reverse/server/{id}/delete/skip-device"), Some(&alice.token), json!({})).await;
    assert_eq!(skip.status, StatusCode::OK, "{}", skip.text);
    let done = wait_for(&mut rx, 30, |m| m["action"] == "REQUEST-FINISHED" && m["request"] == "cut-1").await;
    assert!(skipped_at.elapsed() < Duration::from_secs(8), "skipping does not wait for the device: {:?}", skipped_at.elapsed());
    assert_eq!((done["what"].as_str(), done["tunnel_id"].as_i64(), done["status"].as_i64()), (Some("tunnel.delete"), Some(id), Some(200)), "{done}");
    let body = &done["body"];
    assert_eq!(body["deleted"], true, "{body}");
    let steps = ended(body);
    assert_eq!(
        steps,
        pairs(&[("service", "skipped"), ("keys", "done"), ("stop", "skipped"), ("telepy", "done"), ("disconnect", "done"), ("watch", "skipped")]),
        "{}",
        body["steps"]
    );
    assert!(body["steps"].as_array().unwrap().iter().filter(|s| s["state"] == "skipped").all(|s| s["reason"] == "forced"), "{}", body["steps"]);
    assert!(db::tunnels::by_id(&lab.app.state.db, id).await.unwrap().is_none(), "Telepy's part ran: the tunnel is gone");
    let late = lab.app.post(&format!("/api/reverse/server/{id}/delete/skip-device"), Some(&alice.token), json!({})).await;
    assert_eq!(late.status, StatusCode::NOT_FOUND, "{}", late.text);
}

/// 裝置上一直不回的程式最多等它 15 秒、讀不動的資料夾最多 20 秒，盤點照樣做完並說出卡在哪。
/// A survey never hangs on one stuck program or folder (each has a time limit) and still finishes, saying what was slow.
#[tokio::test]
async fn a_survey_finishes_although_a_program_on_the_device_never_answers() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    std::fs::create_dir_all(home.join("bin")).unwrap();
    // 不回的 docker、會讀 stdin 讀到 EOF 為止的 crontab，再加上一讀 Downloads 就卡住的 grep（像 macOS 等人按「允許」）。
    // A docker that never answers, a crontab reading stdin, and a grep that blocks on Downloads (like macOS waiting
    // for someone to click Allow).
    std::fs::write(home.join("bin/docker"), "#!/bin/sh\nexec sleep 300\n").unwrap();
    std::fs::write(home.join("bin/crontab"), "#!/bin/sh\ncat\n").unwrap();
    let real_grep = ["/usr/bin/grep", "/bin/grep"].into_iter().find(|p| std::path::Path::new(p).exists()).expect("a grep");
    std::fs::write(home.join("bin/grep"), format!("#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in */Downloads/*) exec sleep 300 ;; esac; done\nexec {real_grep} \"$@\"\n")).unwrap();
    std::fs::create_dir_all(home.join("Downloads")).unwrap();
    std::fs::write(home.join("Downloads/telepy-ssh.sh"), "ssh -NR '*:0:localhost:22' telepy@gw\n").unwrap();
    for f in ["docker", "crontab", "grep"] {
        std::fs::set_permissions(home.join("bin").join(f), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let started = tokio::time::Instant::now();
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(started.elapsed() < Duration::from_secs(70), "well inside the script's 90 s: {:?}", started.elapsed());
    assert!(r.json["survey_error"].is_null(), "{}", r.json);
    let row = db::device_install::get(&lab.app.state.db, dev.tunnel_id).await.unwrap().expect("recorded");
    let survey = row.survey.unwrap_or_default();
    assert!(survey.contains("did not answer within 15 s"), "the slow engine is reported: {survey}");
    assert!(survey.contains("stopped looking for downloaded tunnel scripts"), "the stuck folder is reported: {survey}");
}

/// 家目錄裡的大安裝檔（自己帶著內容的 `.sh`，裡面也有 ssh 的字樣）不逐字讀：盤點很快做完，旁邊真正的那個腳本照樣找得到。
/// 以前一個 60 MB 的檔要讀半分鐘以上，再大就用完整整 90 秒，那台裝置的盤點、換連線方式與刪除都等到逾時。
/// A large installer in the home folder (a `.sh` that carries its files, with an ssh in it) is not read word by word:
/// the survey is done quickly and still finds the real script next to it. A 60 MB one used to take over half a minute,
/// and a larger one all of the 90 seconds: that device's survey, switch and delete each waited for the timeout.
#[tokio::test]
async fn a_large_installer_in_the_home_folder_does_not_hold_the_survey() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], opts).await;
    let home = boxm.account_home("pi");
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/telepy_tunnel_ed25519"), "private\n").unwrap();
    std::fs::write(home.join(".ssh/telepy_tunnel_ed25519.pub"), format!("{}\n", dev.key.public)).unwrap();
    let tunnel = format!("ssh -i ~/.ssh/telepy_tunnel_ed25519 -p {} -NR '*:0:localhost:22' telepy@gw\n", lab.gw_port);
    std::fs::write(home.join("telepy-ssh.sh"), &tunnel).unwrap();
    // 一個有很多行、一個全擠在一行（不到 1 MB，所以會讀，但那一行跳過）。/ One of many lines, one with everything on a
    // single line (under 1 MB, so it is read, without that line).
    const LINE: &str = "cp -i \"$a\" /opt/x && echo 'done' ; ";
    std::fs::write(home.join("Miniconda3-latest.sh"), format!("#!/bin/sh\n{tunnel}{}", (LINE.repeat(40) + "\n").repeat(12_000))).unwrap();
    std::fs::write(home.join("one-line.sh"), format!("#!/bin/sh\nssh -i ~/.ssh/other x@h\n{}\n", "QUJD".repeat(230_000))).unwrap();
    let started = tokio::time::Instant::now();
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    assert!(r.json["survey_error"].is_null(), "{}", r.json);
    let scripts: Vec<&str> = r.json["parts"].as_array().unwrap().iter().filter(|p| p["kind"] == "script").filter_map(|p| p["name"].as_str()).collect();
    assert!(scripts.len() == 1 && scripts[0].ends_with("/telepy-ssh.sh"), "{scripts:?}: {}", r.json);
}

/// 看裝置看到一半斷了：會問人的 client（`stop_when_unseen`）得到 409，通道還在、那條通道也放開了；沒帶的（舊的 client）照刪，
/// 但報告說這步沒看完，不說「找不到」。登入被拒的帳號再試也一樣，不拿來問人；別的帳號上找到服務了（會停掉它）也不問。
/// The look at the device breaks off: a client that can ask (`stop_when_unseen`) gets a 409 with the tunnel still there and
/// free again; one that does not say so (an older client) deletes, with a report that says the look was not finished
/// rather than "nothing found". An account whose login is refused stays so however often it is tried: nobody is asked.
/// Nor when the service was found on another account: it is stopped there.
#[tokio::test]
async fn a_delete_asks_when_the_look_at_the_device_broke_off() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = common::lab::MachineOpts { shell: true, ..Default::default() };
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service]), ("amy", &[&lab.service])], opts).await;
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let id = dev.tunnel_id;
    boxm.set_drops(&["pi"]);
    let there = async || db::tunnels::by_id(&lab.app.state.db, id).await.unwrap().is_some();

    let mut rx = lab.app.state.hub.subscribe_user(alice.id);
    let url = format!("/api/reverse/server/keys/{id}?remove_device_keys=true&remove_service=true");
    for attempt in 1..=2 {
        let r = lab.app.delete(&format!("{url}&stop_when_unseen=true"), Some(&alice.token)).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("device_not_seen")), "attempt {attempt} (the first one let the tunnel go): {}", r.text);
        let accounts = r.json["accounts"].as_array().unwrap();
        assert!(accounts.len() == 1 && accounts[0]["account"] == "pi" && accounts[0]["error"].as_str().unwrap().contains("dropped"), "{}", r.text);
        assert!(r.json["error"].as_str().unwrap().contains("was not deleted") && there().await, "{}", r.text);
        assert_eq!(progress(&mut rx, id), pairs(&[("service", "active"), ("service", "failed")]), "nothing after the look");
    }

    let r = lab.app.delete(&url, Some(&alice.token)).await;
    assert_eq!((r.status, r.json["deleted"].as_bool()), (StatusCode::OK, Some(true)), "{}", r.text);
    let looked = &r.json["steps"][0];
    assert_eq!((looked["step"].as_str(), looked["state"].as_str(), looked["reason"].as_str()), (Some("service"), Some("failed"), Some("look_failed")), "{}", r.json["steps"]);
    assert!(r.json["service"]["accounts"][0]["interrupted"] == true && !there().await, "{}", r.text);

    let refused = lab.device_requesting(&alice, "box-refused", &boxm, 0).await;
    lab.username(&alice, &refused, "nobody-here").await;
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_service=true&stop_when_unseen=true", refused.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "a refused login is not asked about: {}", r.text);
    assert!(r.json["steps"][0]["state"] == "failed" && r.json["steps"][0].get("reason").is_none(), "{}", r.json["steps"]);

    boxm.set_drops(&["amy"]);
    let half = lab.device_requesting(&alice, "box-half", &boxm, 0).await;
    for user in ["pi", "amy"] {
        lab.username(&alice, &half, user).await;
    }
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_service=true&stop_when_unseen=true", half.tunnel_id), Some(&alice.token)).await;
    let steps = &r.json["steps"];
    assert_eq!((r.status, steps[0]["errors"].as_i64(), steps[2]["state"].as_str()), (StatusCode::OK, Some(1), Some("done")), "found on one account, stopped there: {}", r.text);
    assert!(steps[0].get("reason").is_none(), "{steps}");
}
