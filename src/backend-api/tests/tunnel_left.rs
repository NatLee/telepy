//! 裝置說「這條通道的服務在我這邊被移除了」（SSH lab；`gateway::leave`）：只有通道自己的金鑰說了才算，只留一個記號，
//! 通道還連著不算、不是現在的安裝不算，重複說不會再通知，裝置再連上來記號就自己清掉。通道本身從頭到尾都在。
//! A device says its tunnel's service was removed there (the SSH lab; `gateway::leave`): only the tunnel's own key
//! can say it, and it leaves a mark and nothing else. It does not count while the tunnel is connected or from an
//! install that is not the current one; saying it again tells nobody twice; and the mark goes by itself when the
//! device connects again. The tunnel is there from start to end.
use crate::common;

use std::time::Duration;

use common::lab::{Lab, LabKey};
use serde_json::Value;
use telepy_server::db;
use tokio::process::Command;

/// 直接連 gateway 的 OpenSSH（不讀開發者的 ~/.ssh），執行一個指令。/ OpenSSH straight at the gateway (never the
/// developer's ~/.ssh), running one command.
async fn says(lab: &Lab, key: &LabKey, login: &str, command: &[&str]) -> (Option<i32>, String) {
    let mut cmd = Command::new("ssh");
    cmd.args(["-F", "/dev/null", "-T", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=10", "-i"])
        .arg(&key.path)
        .args(["-p", &lab.gw_port.to_string(), &format!("{login}@127.0.0.1")])
        .args(command)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output()).await.expect("ssh timed out").expect("spawn ssh");
    (out.status.code(), String::from_utf8_lossy(&out.stdout).to_string())
}

/// 這個人在列表裡看到的那條通道。/ The tunnel as this person's list shows it.
async fn listed(lab: &Lab, token: &str, tunnel_id: i64) -> Value {
    let r = lab.app.get("/api/reverse/server/dashboard", Some(token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    r.json["tunnels"].as_array().and_then(|l| l.iter().find(|t| t["id"] == tunnel_id)).cloned().unwrap_or_else(|| panic!("tunnel {tunnel_id} is not listed: {}", r.text))
}

#[tokio::test]
async fn a_device_says_its_tunnel_was_removed_there_and_only_a_mark_is_made() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let dave = lab.user("dave").await;
    let m1 = lab.machine("m1", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "pi-box", &m1).await;
    lab.share(&alice, &dev, &bob, "view", &[]).await;
    lab.share(&alice, &dev, &dave, "admin", &[]).await;
    let state = &lab.app.state;
    let row = async || db::tunnels::by_id(&state.db, dev.tunnel_id).await.unwrap().expect("the tunnel is still there");
    let events = async |kind: &str| sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM telepy_gateway_event WHERE event = ? AND tunnel_id = ?").bind(kind).bind(dev.tunnel_id).fetch_one(&state.db.read).await.unwrap();
    let install = db::device_install::ensure(&state.db, dev.tunnel_id).await.unwrap();
    let mine = format!("telepy-{install}");

    // 1) 通道還連著：等過了也還在，不算。/ The tunnel is connected, and still is after the wait: it does not count.
    let (code, out) = says(&lab, &dev.key, &mine, &["telepy-leave"]).await;
    assert_eq!((code, out.as_str()), (Some(1), "TELEPY|left|connected\n"));
    assert!(row().await.left_at.is_none() && events("left").await == 0 && events("leave_refused").await == 1);
    assert!(state.status.listen_ports().contains(&dev.reverse_port), "saying it does not take the tunnel down");

    lab.disconnect_device(&dev).await;
    // 2) 通道金鑰只能說那一個字：別的指令失敗，什麼都沒記。個人金鑰說那個字，拿到的還是招呼。
    // A tunnel key may say that one word only: another command fails and nothing is set. A person's key saying the
    // word gets the greeting, as for any other command.
    for other in [&["telepy-leave", "now"][..], &["id"], &[]] {
        let (code, out) = says(&lab, &dev.key, &mine, other).await;
        assert!(code != Some(0) && !out.contains("TELEPY|"), "{other:?}: {code:?} {out}");
    }
    let (code, out) = says(&lab, &alice.key, "telepy", &["telepy-leave"]).await;
    assert!(code == Some(1) && out.contains("Telepy") && !out.contains("TELEPY|left"), "{out}");
    // 不是這條通道現在的安裝（多裝的一份、改名前的服務），或登入名稱根本沒帶代號：通道有安裝代號時都不算。
    // Not the tunnel's current install (an extra copy, a service from before a rename), or a login that carries no id
    // at all: neither counts once the tunnel has an install id.
    for login in ["telepy-zzzzzzzz", "telepy"] {
        let (code, out) = says(&lab, &dev.key, login, &["telepy-leave"]).await;
        assert_eq!((code, out.as_str()), (Some(1), "TELEPY|left|other\n"), "{login}");
    }
    assert!(row().await.left_at.is_none(), "none of these set the mark");
    // 一條連線只能說一次：說過之後，通道金鑰在這條連線上再也開不了 session。/ Once a connection: after it, a tunnel
    // key gets no further session on that connection.
    let h = {
        let cfg = std::sync::Arc::new(russh::client::Config::default());
        let mut h = russh::client::connect(cfg, ("127.0.0.1", lab.gw_port), telepy_server::ssh::device::ClientHandler::unchecked()).await.unwrap();
        let k = std::sync::Arc::new(russh::keys::load_secret_key(&dev.key.path, None).unwrap());
        assert!(h.authenticate_publickey("telepy-zzzzzzzz", russh::keys::PrivateKeyWithHashAlg::new(k, None)).await.unwrap().success());
        h
    };
    let mut once = h.channel_open_session().await.expect("the one session");
    once.exec(true, "telepy-leave").await.unwrap();
    let mut answer = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_secs(10), once.wait()).await {
        match msg {
            russh::ChannelMsg::Data { data } => answer.extend_from_slice(&data),
            russh::ChannelMsg::Close => break,
            _ => {}
        }
    }
    assert_eq!(String::from_utf8_lossy(&answer), "TELEPY|left|other\n");
    assert!(h.channel_open_session().await.is_err(), "a second word on the same connection is refused");
    // 沒被採信的這幾次只記了一筆：握著金鑰的人灌不掉紀錄。/ All these refusals made one log entry: a key holder
    // cannot flood the log.
    assert_eq!(events("leave_refused").await, 1, "one entry a minute per tunnel");

    // 3) 服務停了之後說：記上了，擁有者與 ADMIN 被分享者收到，只看得到的人不收。/ Said once the service is
    // stopped: the mark is set; the owner and an ADMIN sharee hear of it, a viewer does not.
    let mut alice_rx = state.hub.subscribe_user(alice.id);
    let mut dave_rx = state.hub.subscribe_user(dave.id);
    let mut bob_rx = state.hub.subscribe_user(bob.id);
    let (code, out) = says(&lab, &dev.key, &mine, &["telepy-leave"]).await;
    assert_eq!((code, out.as_str()), (Some(0), "TELEPY|left|noted\n"));
    let t = row().await;
    assert!(t.left_at.is_some() && t.left_from.as_deref() == Some("127.0.0.1"), "{t:?}");
    assert_eq!(events("left").await, 1);
    for rx in [&mut alice_rx, &mut dave_rx] {
        let msg: Value = serde_json::from_str(&rx.try_recv().expect("the notice")).unwrap();
        let m = &msg["message"];
        assert_eq!((m["action"].as_str(), m["tunnel_id"].as_i64(), m["tunnel_name"].as_str(), m["from"].as_str(), m["notify"].as_bool()), (Some("TUNNEL-LEFT"), Some(dev.tunnel_id), Some("pi-box"), Some("127.0.0.1"), Some(true)), "{msg}");
        assert!(m["left_at"].as_str().is_some_and(|at| at.ends_with('Z')), "{msg}");
    }
    assert!(bob_rx.try_recv().is_err(), "a viewer is not told");
    // 列表：時間每個看得到的人都有，位址只給管理的人；通道照樣列著、是離線。
    // The list: the time for everyone who sees the tunnel, the address only for those who manage it; the tunnel is
    // listed as before, offline.
    let (hers, his) = (listed(&lab, &alice.token, dev.tunnel_id).await, listed(&lab, &bob.token, dev.tunnel_id).await);
    assert!(hers["left_at"].as_str().is_some_and(|at| at.ends_with('Z')) && hers["left_from"] == "127.0.0.1" && hers["health"] == "offline", "{hers}");
    assert!(his["left_at"] == hers["left_at"] && his["left_from"].is_null(), "{his}");
    // 刪除前的檢查也知道：服務已經不在裝置上，不必再叫人去那邊跑移除。/ The check before a delete knows it too: the
    // service is no longer on the device, so nobody is sent there to run the uninstall.
    let check_path = format!("/api/reverse/server/{}/delete-check", dev.tunnel_id);
    let check = lab.app.get(&check_path, Some(&alice.token)).await.json;
    assert!(check["online"] == false && check["left_at"] == hers["left_at"], "{check}");

    // 4) 再說一次：早就知道了，不再記事件、不再通知。/ Said again: known already, no second event and no second notice.
    let (code, out) = says(&lab, &dev.key, &mine, &["telepy-leave"]).await;
    assert_eq!((code, out.as_str()), (Some(0), "TELEPY|left|known\n"));
    assert_eq!(row().await.left_at, t.left_at, "the first moment stays");
    assert!(events("left").await == 1 && alice_rx.try_recv().is_err());

    // 5) 裝置又連上來：記號自己清掉。/ The device connects again: the mark goes by itself.
    lab.reconnect_device(&dev).await;
    assert!(state.gateway.flush_records(Duration::from_secs(10)).await);
    let t = row().await;
    assert!(t.left_at.is_none() && t.left_from.is_none(), "{t:?}");
    let hers = listed(&lab, &alice.token, dev.tunnel_id).await;
    assert!(hers["left_at"].is_null() && hers["left_from"].is_null(), "{hers}");
    let check = lab.app.get(&check_path, Some(&alice.token)).await.json;
    assert!(check["online"] == true && check["left_at"].is_null(), "{check}");

    // 6) 握著金鑰的人可以連上又說離開：記號照記、列表照更新，但跳出來的通知一小時內只有一次。
    // Whoever holds the key can connect and leave again: the mark is set and the list follows, but the notice that
    // pops up comes once an hour.
    lab.disconnect_device(&dev).await;
    while alice_rx.try_recv().is_ok() {}
    let (code, out) = says(&lab, &dev.key, &mine, &["telepy-leave"]).await;
    assert_eq!((code, out.as_str()), (Some(0), "TELEPY|left|noted\n"));
    let mut quiet = None;
    while let Ok(text) = alice_rx.try_recv() {
        let msg: Value = serde_json::from_str(&text).unwrap();
        if msg["message"]["action"] == "TUNNEL-LEFT" {
            quiet = msg["message"]["notify"].as_bool();
        }
    }
    assert_eq!(quiet, Some(false), "the list is told, the person is not notified twice within the hour");
    assert_eq!(events("left").await, 2, "every mark is in the log");
}
