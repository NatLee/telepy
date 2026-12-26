//! Telepy 關掉一條 gateway 連線時不靠對方（`Gateway::close`、`serve`）：對方不讀、不寫、也不關——筆電睡著了、
//! 斷網了，或故意不理——那條連線照樣在幾秒內不見，它佔的位置歸還。兩種：還沒登入就被請走的，和通道換了主人的裝置。
//! （金鑰不在了的那一種在 `access_loss.rs`。）
//! Telepy closing a gateway connection never relies on the other end (`Gateway::close`, `serve`): when the
//! other end neither reads nor writes nor closes — a laptop asleep, off the network, or one that does not care — the
//! connection is gone within seconds all the same, and its place is given back. Two kinds here: one shown out before
//! it signed in, and a device whose tunnel changed hands. (The one whose key is gone is in `access_loss.rs`.)
use crate::common;

use std::process::Stdio;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::lab::Lab;
use common::wait;
use serde_json::json;

/// 被停住的程式：測試在恢復它之前就失敗的話，離開時把它結束掉（停住的程式不會自己走）。
/// A program that was stopped: when the test fails before it lets it go, it is ended on the way out (a stopped
/// program never leaves by itself).
struct Stopped(u32);

impl Stopped {
    fn stop(pid: u32) -> Stopped {
        let stopped = Stopped(pid);
        assert!(stopped.signal("-STOP"), "the program is stopped");
        stopped
    }

    fn signal(&self, sig: &str) -> bool {
        std::process::Command::new("kill").args([sig, &self.0.to_string()]).status().is_ok_and(|s| s.success())
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        self.signal("-KILL");
    }
}

/// 一條連線做完金鑰交換、沒登入，被請走了（登入的時限到了）也不放手：它佔的「還沒登入」的位置照樣歸還。不然每一條這樣的
/// 連線佔一個位置，佔到滿，誰都做得到（不需要帳號）。
/// 做法：真的 ssh，它的 agent 永遠不回話——ssh 問完 agent 有哪些金鑰就停在那裡等，連 gateway 的話都不讀。
/// A connection that finished the key exchange, never signed in, and does not let go when it is shown out (the time to
/// sign in is over): the unauthenticated slot it holds is given back all the same. Otherwise every such connection
/// keeps a slot until none is left, and anybody can do that (no account needed).
/// How: a real ssh whose agent never answers; ssh asks the agent for its keys and waits there, reading nothing the
/// gateway says.
#[tokio::test]
async fn a_connection_shown_out_before_it_signed_in_gives_its_slot_back() {
    // 自己走的時間設成 6 秒（`GATEWAY_CLOSE_LEAVE_SECS`；預設 3 秒）：名額在那之前不會回來，看得出設定有被照著做。
    // The time to leave by itself is set to 6 s (`GATEWAY_CLOSE_LEAVE_SECS`; 3 s unless set): the slot does not come
    // back before that, which shows the setting is followed.
    let Some(lab) = Lab::start_with(|c| {
        c.gateway_login_grace = Duration::from_secs(2);
        c.gateway_close_leave = Duration::from_secs(6);
    })
    .await
    else {
        return;
    };
    let gw = lab.app.state.gateway.clone();
    let sock = lab.dir.path().join("agent");
    let agent = tokio::net::UnixListener::bind(&sock).unwrap();
    let held = tokio::spawn(async move {
        let mut asked = Vec::new();
        while let Ok((conn, _)) = agent.accept().await {
            asked.push(conn);
        }
    });
    wait::until("no unauthenticated connection yet", Duration::from_secs(5), || gw.preauth_counts() == (0, 0)).await;
    let mut ssh = tokio::process::Command::new("ssh")
        .args(["-F", "/dev/null", "-p", &lab.gw_port.to_string(), "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR"])
        .arg("-o")
        .arg(format!("IdentityAgent={}", sock.display()))
        .arg("-o")
        .arg(format!("IdentityFile={}", lab.dir.path().join("no-such-key").display()))
        .arg("telepy@127.0.0.1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait::until("the connection to hold a slot", Duration::from_secs(10), || gw.preauth_counts() == (1, 1)).await;
    let (since, live) = (Instant::now(), gw.live());
    // 2 秒的登入時限到了、說一聲為什麼、6 秒讓它自己走，然後 Telepy 自己關。/ The 2 s to sign in are over, the word is
    // said, 6 s to leave by itself, then Telepy closes it.
    wait::until("the slot to come back although the other end never let go", Duration::from_secs(30), || gw.preauth_counts() == (0, 0)).await;
    assert_eq!(gw.live(), live.saturating_sub(1), "and the connection itself is gone");
    // 登入時限從對方送出版本那一行算起，`since` 晚一點點才開始：算下來大約 8 秒，兩邊各留一秒半。預設的 3 秒會在 5 秒
    // 左右就回來。
    // The time to sign in counts from the other end's version line and `since` starts a little later: about 8 s then,
    // with a second and a half of room on either side. With the default 3 s the slot would be back at about 5 s.
    assert!(since.elapsed() >= Duration::from_millis(6500), "not before the time to sign in and the time to leave were over: {:?}", since.elapsed());
    // 關的是 Telepy：那個 ssh 還停在那裡等它的 agent，什麼都沒做。/ Telepy did the closing: that ssh is still there waiting
    // for its agent, having done nothing.
    assert!(ssh.try_wait().unwrap().is_none(), "the ssh never let go by itself");
    let _ = ssh.kill().await;
    held.abort();
}

/// 通道沒了（或換了號碼、換了金鑰），它的裝置那條連線被請走；裝置不回應時，這一步不等它，連線也照樣在幾秒內不見。
/// A tunnel is gone (or got another number or key) and its device's connection is shown out; when the device does not
/// answer, that step does not wait for it, and the connection is gone within seconds all the same.
#[tokio::test]
async fn a_port_that_changed_hands_does_not_wait_for_a_silent_device() {
    let Some(lab) = Lab::start().await else { return };
    let gw = lab.app.state.gateway.clone();
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    // 手動建的通道：裝置的 ssh 是這個測試自己的，才停得住它。/ A tunnel made by hand, so the device's ssh is this test's own to stop.
    let key = lab.keygen("pc-device");
    let issue = lab.app.get("/api/reverse/issue/token", Some(&alice.token)).await.json["token"].as_str().unwrap().to_string();
    let r = lab.app.post(&format!("/api/reverse/create/key/{issue}"), Some(&alice.token), json!({"host_friendly_name": "pc", "key": key.public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let (id, port) = (r.json["id"].as_i64().unwrap(), u16::try_from(r.json["reverse_port"].as_i64().unwrap()).unwrap());
    let opts = ["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"].map(String::from);
    let device = lab.spawn_tunnel_to(&key, port, pc.port, "pc", lab.gw_port, &opts).await;
    wait::until("the device to carry its port", wait::LIMIT, || gw.has_forward(port) && gw.tunnel_conns(id).len() == 1).await;

    let live = gw.live();
    let _stopped = Stopped::stop(device.id().expect("the device's ssh runs"));
    let dev = telepy_server::ports::Device::new(id, i64::from(port), &key.public);
    let withdrawn = gw.publish(&telepy_server::ports::changes(Some(dev), None));
    let cut = tokio::time::timeout(Duration::from_secs(5), gw.cut(withdrawn, "the tunnel was deleted")).await.expect("showing a silent device out does not wait for it");
    assert_eq!((cut, gw.has_forward(port)), (1, false), "its forward is taken away at once");
    wait::until("the silent device's connection to be gone", Duration::from_secs(20), || gw.tunnel_conns(id).is_empty() && gw.live() < live).await;
}
