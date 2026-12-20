//! Gateway 的 port 對整個網際網路開著：還沒認證的連線有自己的額度（每個來源、全部），不佔已認證連線的上限，
//! 連上來不說話的很快就被請走，它們產生的事件也只記前幾筆。這裡在 SSH lab 上對真的 gateway 灌 200 條「不說話的連線」
//! （記憶體裡的串流，來源位址是測試指定的），同時讓真的裝置用真的 ssh 連上來。
//! The gateway's port is open to the internet: connections that have not authenticated have an allowance of their
//! own (per source and overall), never count against authenticated ones, are shown out quickly when they stay
//! silent, and cause only a few recorded events. On the SSH lab this floods the real gateway with 200 silent
//! connections (in-memory streams with the source address the test picks) while real devices connect with a real ssh.
use crate::common;

use std::net::SocketAddr;
use std::time::Duration;

use common::lab::Lab;
use common::wait;
use telepy_server::gateway::{self, preauth, Transport};

async fn events_from(lab: &Lab, source: &str) -> Vec<String> {
    sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE peer LIKE ? ORDER BY id").bind(format!("{source}:%")).fetch_all(&lab.app.state.db.read).await.unwrap()
}

#[tokio::test]
async fn silent_connections_cannot_keep_devices_out_or_flood_the_audit_log() {
    let Some(lab) = Lab::start_with(|c| {
        c.gateway_preauth_per_source = 4;
        c.gateway_preauth_max = 1000;
        c.gateway_banner_timeout = Duration::from_secs(2);
    })
    .await
    else {
        return;
    };
    let gw = lab.app.state.gateway.clone();
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let before = lab.device(&alice, "before", &pc).await;
    wait::until("the first device's slot to come back", Duration::from_secs(5), || gw.preauth_counts() == (0, 0)).await;

    // 200 條不說話的連線，全部來自同一個位址。/ 200 silent connections, all from one address.
    let attacker = "203.0.113.9";
    let mut held = Vec::new();
    let mut tasks = Vec::new();
    for i in 0..200u16 {
        let (client, server) = tokio::io::duplex(4096);
        held.push(client);
        let peer: SocketAddr = format!("{attacker}:{}", 40_000 + i).parse().unwrap();
        tasks.push(tokio::spawn(gateway::serve(gw.clone(), server, peer, Transport::Tcp)));
    }
    // 只有 4 條佔到位置，其餘 196 條當場被拒（那些 task 立刻結束）。/ Four hold a slot; the other 196 are refused at once.
    wait::until("the refused connections to return", Duration::from_secs(5), || tasks.iter().filter(|t| t.is_finished()).count() == 196).await;
    assert_eq!(gw.preauth_counts(), (4, 1));

    // 同時，別的來源的裝置照常連得上、認證得過；原本連著的那台照常能用。
    // Meanwhile a device from another source connects and authenticates as usual, and the one already connected works.
    let nas = lab.machine("nas", &[("ubuntu", &[&lab.service])], false).await;
    let during = lab.device(&alice, "during", &nas).await;
    lab.username(&alice, &before, "ubuntu").await;
    lab.username(&alice, &during, "ubuntu").await;
    assert_eq!(lab.backend_exec(&before, "ubuntu", "whoami").await.unwrap(), "ubuntu", "the device connected before the flood still answers");
    assert_eq!(lab.backend_exec(&during, "ubuntu", "whoami").await.unwrap(), "ubuntu", "a device that connected during the flood answers");

    // 認證過的連線不佔「還沒認證」的位置：同一個來源（127.0.0.1）連上第 5、6 台也沒問題，雖然每個來源只有 4 個位置。
    // Authenticated connections hold no unauthenticated slot: a fifth and a sixth device from the same source
    // (127.0.0.1) connect too, although a source has four slots.
    let mut more = Vec::new();
    for name in ["d3", "d4", "d5", "d6"] {
        let m = lab.machine(name, &[("ubuntu", &[&lab.service])], false).await;
        more.push(lab.device(&alice, name, &m).await);
    }
    assert_eq!(more.len(), 4);

    // 不說話的那 4 條在版本那一行的時限（這裡 2 秒）過後被請走，位置歸還。
    // The four silent ones are shown out once the wait for the version line (2 s here) is over, and their slots return.
    wait::until("the silent connections to be dropped", Duration::from_secs(10), || gw.preauth_counts() == (0, 0)).await;
    wait::until("every flood task to end", Duration::from_secs(5), || tasks.iter().all(|t| t.is_finished())).await;

    // 200 次嘗試只留下幾筆事件，不是 200 筆。被拒的那些在 task 結束前就寫好了；不說話的 4 條在 handler drop 時另起
    // task 寫（多半被額度略過，看不到「寫完了」），所以這段 sleep 是「之後也沒有更多」的觀察時間，不是等它準備好。
    // Two hundred attempts left a handful of events, not two hundred. The refused ones are written before their task
    // ends; the four silent ones write from a task spawned on drop (mostly skipped by the allowance, so there is no
    // "done" to see): this sleep is the "and nothing more after that" window, not a readiness wait.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let events = events_from(&lab, attacker).await;
    assert!(!events.is_empty() && events.len() <= preauth::EVENTS_PER_SOURCE as usize, "{} events: {events:?}", events.len());
    assert!(events.iter().any(|m| m.contains("too many unauthenticated connections from this address")), "{events:?}");
    drop(held);

    // 位置還回去之後，同一個來源又可以連（然後照樣因為不說話被請走）。/ With the slots back, the same source may connect again.
    let (client, server) = tokio::io::duplex(4096);
    let again = tokio::spawn(gateway::serve(gw.clone(), server, format!("{attacker}:50000").parse().unwrap(), Transport::Tcp));
    wait::until("the new connection to take a slot", Duration::from_secs(5), || gw.preauth_counts() == (1, 1)).await;
    drop(client);
    wait::until("it to end when the peer goes away", Duration::from_secs(5), || again.is_finished()).await;
    assert_eq!(gw.preauth_counts(), (0, 0));
}
