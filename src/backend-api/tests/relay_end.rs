//! 轉送的一頭不見了：那條轉送要自己結束，不能連同它拿著的通道與「即時 session」的那一列一直留著。
//! 規則本身（一頭結束後另一頭安靜太久就收掉、卡在寫入的方向不會讓它永遠留著）在 `relay.rs` 的單元測試裡；這裡是
//! 真的筆電 ssh 經真的 gateway 走一遍。**它在改之前也會過**：筆電裡面那層 SSH 自己的流量控制會先把路上的資料排空，
//! gateway 的通道不會停在「視窗 0」上，所以 russh 卡住的那個情況在這裡重現不出來。
//! One side of a relay is gone: the relay has to end by itself, not stay for good with the channel and the Live
//! sessions row it holds. The rule itself (once one side has ended, too long a silence from the other ends it, and
//! a direction stuck in a write can't keep it) is in `relay.rs`'s unit tests; this runs a real laptop ssh through
//! the real gateway. **It also passed before the change**: the laptop's inner SSH drains the path with its own flow
//! control first, the gateway's channel never rests on a window of 0, and so the russh stall is not reproduced here.
use crate::common;

use std::process::Stdio;
use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{Hop, Lab, LabUser, MachineOpts};
use tokio::io::AsyncReadExt;

async fn ssh_sessions(lab: &Lab, user: &LabUser) -> usize {
    let r = lab.app.get("/api/sessions", Some(&user.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["sessions"].as_array().unwrap().iter().filter(|s| s["kind"] == "ssh").count()
}

#[tokio::test]
async fn a_laptop_that_vanishes_in_the_middle_of_a_download_leaves_no_session_behind() {
    // 只縮短這個 lab 的期限：其他測試同時在同一個行程裡跑。/ Shortened for this lab only: other tests run in the same process.
    let Some(lab) = Lab::start_with(|c| c.relay_half_closed = Duration::from_secs(2)).await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine_with("box", &[("ubuntu", &[&alice.key])], MachineOpts { shell: true, stream_exec: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;

    // 筆電經 gateway 下載一個沒有盡頭的檔案。自己一個程序群組：等一下要連同它的 ProxyCommand 一起砍掉。
    // The laptop downloads an endless file through the gateway. Its own process group, to kill it later together
    // with its ProxyCommand.
    let cfg = lab.laptop_config(&alice, &[(Hop::Tunnel(&dev), "ubuntu")]);
    let mut ssh = tokio::process::Command::new("ssh");
    ssh.arg("-F").arg(&cfg).arg("hop0").arg("cat /dev/zero").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let mut ssh = ssh.spawn().unwrap();
    let mut out = ssh.stdout.take().unwrap();
    let mut some = vec![0u8; 1 << 20];
    tokio::time::timeout(Duration::from_secs(20), out.read_exact(&mut some)).await.expect("the download never started").unwrap();
    for _ in 0..100 {
        if ssh_sessions(&lab, &alice).await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(ssh_sessions(&lab, &alice).await, 1, "the laptop's ssh is a live session");

    // 筆電不再讀了（管子滿、ssh 不再放大視窗），gateway 往筆電的寫入於是停在「視窗 0」上。
    // The laptop stops reading (the pipe fills, ssh stops widening its window), so the gateway's writes towards
    // the laptop come to rest on a window of 0.
    tokio::time::sleep(Duration::from_secs(3)).await;
    // 然後整台不見：兩個 ssh 一起被砍，沒有任何道別。/ Then it is gone: both ssh processes killed, no goodbye.
    let pgid = i32::try_from(ssh.id().unwrap()).unwrap();
    assert_eq!(unsafe { libc::kill(-pgid, libc::SIGKILL) }, 0);
    let _ = ssh.wait().await;

    let mut left = usize::MAX;
    for _ in 0..150 {
        left = ssh_sessions(&lab, &alice).await;
        if left == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(left, 0, "the relay (and its Live sessions row) stayed 15 s after the laptop was gone");
}
