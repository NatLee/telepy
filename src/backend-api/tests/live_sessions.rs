//! 即時 session：誰看得到（自己的、擁有 / ADMIN 的隧道上的、陌生人看不到）、結束一個網頁終端機（WebSocket 4009）
//! 與一條筆電經 gateway 的 ssh（真的被切斷，不用等它跑完），記一筆事件。
//! Live sessions: who sees what (your own, everything on tunnels you own / ADMIN, nothing for strangers), ending
//! a web terminal (WebSocket 4009) and a laptop's ssh through the gateway (really cut, not run to completion).
use crate::common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::lab::{Hop, Lab, LabUser};
use serde_json::Value;

async fn sessions(lab: &Lab, user: &LabUser) -> Vec<Value> {
    let r = lab.app.get("/api/sessions", Some(&user.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["sessions"].as_array().unwrap().clone()
}

/// 等某種 session 出現，回它的 id。/ Wait for a session of `kind`; returns its id.
async fn wait_for(lab: &Lab, viewer: &LabUser, kind: &str) -> u64 {
    for _ in 0..100 {
        if let Some(s) = sessions(lab, viewer).await.iter().find(|s| s["kind"] == kind) {
            return s["id"].as_u64().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no {kind} session showed up");
}

#[tokio::test]
async fn live_sessions_can_be_seen_and_ended() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let dave = lab.user("dave").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service, &bob.key])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    lab.share(&alice, &dev, &carol, "admin", &[]).await;

    // bob 開一個網頁終端機。/ bob opens a web terminal.
    let mut term = lab.terminal(&bob, &dev, "ubuntu").await.expect("terminal");
    term.expect("login:ubuntu@box").await;
    let id = wait_for(&lab, &alice, "terminal").await;

    // 誰看得到：owner、ADMIN sharee、bob 自己；dave 看不到也結束不了。/ Who sees it; dave neither sees nor ends it.
    let s = sessions(&lab, &alice).await;
    assert_eq!((s[0]["user"]["username"].as_str(), s[0]["tunnel"]["name"].as_str(), s[0]["mine"].as_bool()), (Some("bob"), Some("box"), Some(false)), "{s:?}");
    assert_eq!(sessions(&lab, &carol).await.len(), 1);
    assert_eq!(sessions(&lab, &bob).await[0]["mine"], true);
    assert!(sessions(&lab, &dave).await.is_empty());
    assert_eq!(lab.app.delete(&format!("/api/sessions/{id}"), Some(&dave.token)).await.status, StatusCode::NOT_FOUND);

    // 管理員：自己的清單只有自己的（他沒有隧道 = 空的），全站的要 `scope=all`（管理區）；非管理員要 = 403。
    // An admin's own list holds only their own (no tunnels = empty); everyone's needs `scope=all` (the admin
    // section); a non-admin asking for it gets 403.
    let r = lab.app.get("/api/sessions", Some(&lab.admin_token)).await;
    assert_eq!(r.json["sessions"], serde_json::json!([]), "{}", r.text);
    let r = lab.app.get("/api/sessions?scope=all", Some(&lab.admin_token)).await;
    assert_eq!(r.json["sessions"][0]["user"]["username"], "bob", "{}", r.text);
    let r = lab.app.get("/api/sessions?scope=all", Some(&dave.token)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("admin_only")), "{}", r.text);

    // carol（ADMIN）結束它：bob 的終端機以 4009 關掉，清單上也沒了。/ carol ends it: 4009, and it leaves the list.
    assert_eq!(lab.app.delete(&format!("/api/sessions/{id}"), Some(&carol.token)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(term.wait_closed().await, Some(4009));
    for _ in 0..50 {
        if sessions(&lab, &alice).await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sessions(&lab, &alice).await.is_empty());
    assert_eq!(lab.app.delete(&format!("/api/sessions/{id}"), Some(&carol.token)).await.status, StatusCode::NOT_FOUND, "already gone");

    // 筆電的 ssh（跑 20 秒的指令）：alice 中途結束，它馬上斷，不會跑完。/ A laptop ssh running 20 s is cut at once.
    let laptop = [(Hop::Tunnel(&dev), "ubuntu")];
    let started = Instant::now();
    let (run, _) = tokio::join!(lab.laptop_exec(&bob, &laptop, "sleep 20"), async {
        let id = wait_for(&lab, &alice, "ssh").await;
        // 走哪個 port 進來的：lab 的筆電直接連 SSH 的 port。/ Which port it came in on: the lab's laptop uses the SSH port.
        let listed = sessions(&lab, &alice).await;
        let s = listed.iter().find(|s| s["id"] == id).expect("listed");
        assert_eq!(s["via"], "ssh", "{s}");
        assert!(listed.iter().filter(|s| s["kind"] != "ssh").all(|s| s["via"].is_null()), "only laptop ssh says which port");
        let r = lab.app.delete(&format!("/api/sessions/{id}"), Some(&alice.token)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    });
    assert!(!run.ok, "the laptop ssh must be cut: {run:?}");
    assert!(started.elapsed() < Duration::from_secs(15), "cut early, not after the command finished");

    // 被結束的人問得到「剛剛是誰結束的」（`telepy vpn` 靠它決定不重連）；別人問不到。
    // The person whose session was ended can ask who ended it (`telepy vpn` stops instead of reconnecting); others can't.
    let r = lab.app.get("/api/sessions/ended", Some(&bob.token)).await;
    let list = r.json["ended"].as_array().expect("ended list");
    assert_eq!(list.len(), 2, "{}", r.text);
    let ssh = &list[0];
    assert_eq!((ssh["kind"].as_str(), ssh["by"].as_str(), ssh["by_me"].as_bool(), ssh["tunnel"]["name"].as_str()), (Some("ssh"), Some("alice"), Some(false), Some("box")), "{}", r.text);
    assert_eq!(ssh["tunnel"]["id"], dev.tunnel_id);
    assert!(ssh["reason"].is_null() && ssh["ms_ago"].as_u64().is_some_and(|ms| ms < 15_000), "{}", r.text);
    // 活了多久：從 ssh 連上到被結束，不會比這段測試久。/ How long it lived: from the ssh connecting to its end, never longer than this part of the test.
    assert!(ssh["lived_ms"].as_u64().is_some_and(|ms| ms > 0 && u128::from(ms) <= started.elapsed().as_millis()), "{}", r.text);
    assert_eq!((list[1]["kind"].as_str(), list[1]["by"].as_str()), (Some("terminal"), Some("carol")));
    assert_eq!(lab.app.get("/api/sessions/ended", Some(&alice.token)).await.json["ended"], serde_json::json!([]));

    // bob 可以結束自己的。/ bob may end his own.
    let mut term = lab.terminal(&bob, &dev, "ubuntu").await.expect("terminal");
    term.expect("login:ubuntu@box").await;
    let id = wait_for(&lab, &bob, "terminal").await;
    assert_eq!(lab.app.delete(&format!("/api/sessions/{id}"), Some(&bob.token)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(term.wait_closed().await, Some(4009));
    let r = lab.app.get("/api/sessions/ended", Some(&bob.token)).await;
    assert_eq!((r.json["ended"][0]["by"].as_str(), r.json["ended"][0]["by_me"].as_bool()), (Some("bob"), Some(true)), "{}", r.text);

    // 結束別人的，每次記一筆，不寫那個人的位址；自己結束自己的，關閉那一行就說完了。
    // Every end of somebody else's is told, without that person's address; one's own is told by its closing line.
    let events = lab.app.get(&format!("/api/log/ssh/events?tunnel_id={}", dev.tunnel_id), Some(&alice.token)).await;
    let ended: Vec<&str> = events.json.as_array().unwrap().iter().filter(|e| e["event"] == "session_ended").filter_map(|e| e["message"].as_str()).filter(|m| !m.starts_with("Laptop SSH")).collect();
    assert_eq!(ended, ["carol ended bob's terminal session on box", "alice ended bob's ssh session on box"], "{}", events.text);
    assert_eq!(common::log::about(&lab.app, &["session_ended", "terminal_open"]).await, ["session_ended bob", "terminal_open bob"]);
}
