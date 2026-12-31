//! 一條通道的日誌，每個人讀得到的跟網頁給他們看的一樣（`gateway/readers.rs`）：別人做了什麼，只有他本人和管理那條通道的人；裝置自己的事，看得到通道的人都讀得到，
//! 說到它的位址或狀況的，要看得到那些才行；區網的，還要有「區網探索」。哪一行說的是誰，看寫它的那件事自己的測試（`common::log::about`）。
//! What each person reads in a tunnel's log is what the pages show them (`gateway/readers.rs`): what somebody did is for that person and for who manages the tunnel,
//! what the device does for everybody who sees it, about its address or the state it is in only for who may see those, and about its LAN only with LAN discovery on top.
//! Whom a line is about is asked where that line is written, by the tests of that thing (`common::log::about`).
use std::collections::BTreeSet;

use axum::http::StatusCode;
use serde_json::{json, Value};
use telepy_server::access_change::Change;
use telepy_server::gateway::kinds::KINDS;
use telepy_server::permissions::Permission;

use crate::common::log::{login, tunnel, user_id};
use crate::common::{self, change, share, TestApp};

/// olga 的通道。adam 管得到它；edna 改得了它的名字，有一個登入帳號；vic 只看得到它。nat 是網站的管理員，沒有人分享給他。
/// olga's tunnel. adam manages it with her; edna may change what it is called and has a login account; vic only sees it. nat is the site's administrator, whom nobody
/// shared it with.
struct Rig {
    app: TestApp,
    nas: i64,
    pi: i64,
    tokens: Vec<(&'static str, String, i64)>,
}

impl Rig {
    async fn start() -> Rig {
        let app = common::spawn().await;
        let nat = app.login("nat", "pw").await;
        let r = app.post("/api/site/settings", Some(&nat), json!({"allow_registration": true})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let mut tokens = vec![("nat", nat, user_id(&app, "nat").await)];
        for name in ["olga", "adam", "edna", "vic"] {
            let token = app.login(name, "pw").await;
            tokens.push((name, token, user_id(&app, name).await));
        }
        let olga = tokens[1].1.clone();
        let nas = tunnel(&app, &olga, "nas", 41001).await;
        let pi = login(&app, &olga, nas, "pi").await;
        let rig = Rig { app, nas, pi, tokens };
        for (name, level, accounts) in [("adam", Permission::Admin, vec![]), ("edna", Permission::Edit, vec![pi]), ("vic", Permission::View, vec![])] {
            share(&rig.app.state, nas, rig.id("olga"), rig.id(name), level, &accounts).await;
        }
        rig
    }

    fn token(&self, name: &str) -> &str {
        &self.tokens.iter().find(|(who, ..)| *who == name).unwrap().1
    }

    fn id(&self, name: &str) -> i64 {
        self.tokens.iter().find(|(who, ..)| *who == name).unwrap().2
    }

    async fn lan_discovery(&self, name: Option<&str>, value: &str) {
        let (subject, id) = name.map_or(("everyone", None), |name| ("user", Some(self.id(name))));
        let r = self.app.put("/api/access/grants", Some(self.token("nat")), json!({"subject": subject, "id": id, "feature": "network", "value": value})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }

    /// 每一種各寫幾行：誰也沒說到的（有這一欄之前寫的也是這樣）、同樣但記了來源的、說到 edna 的、說到 vic 的。
    /// Of each of these kinds a few lines: one about nobody (as every line from before there was the column), the same with an address it came from, one about edna, one
    /// about vic.
    async fn write(&self, kinds: &[&str]) {
        let mut change = self.app.state.gateway.event_log().change().await.unwrap();
        for kind in kinds {
            for (about, id) in [("nobody", 0), ("nobody, from afar", 0), ("edna", self.id("edna")), ("vic", self.id("vic"))] {
                change.tell_about(Some(id), kind, Some(self.nas), &format!("said: {kind}, {about}")).await.unwrap();
            }
        }
        for sql in [
            "UPDATE telepy_gateway_event SET about_user_id = NULL WHERE about_user_id = 0",
            "UPDATE telepy_gateway_event SET peer = '203.0.113.7:50000' WHERE message LIKE 'said: %, nobody, from afar'",
        ] {
            sqlx::query(sql).execute(change.conn()).await.unwrap();
        }
        change.commit().await.unwrap();
    }

    /// 這個人在 Logs 頁上讀到的，舊的在前。/ What this person reads on the Logs page, oldest first.
    async fn page(&self, name: &str, query: &str) -> Vec<String> {
        let r = self.app.get(&format!("/api/log/ssh/events?{query}"), Some(self.token(name))).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.json.as_array().unwrap().iter().map(|e| e["message"].as_str().unwrap().to_string()).collect()
    }

    /// 其中 [`Self::write`] 寫的。/ Those of [`Self::write`] among them.
    async fn reads(&self, name: &str, query: &str) -> Vec<String> {
        self.page(name, query).await.iter().filter_map(|line| ours(line)).collect()
    }
}

fn ours(line: &str) -> Option<String> {
    line.strip_prefix("said: ").map(str::to_string)
}

const DEVICE: [&str; 8] = ["forward", "forward_released", "handover", "degraded", "recovered", "host_key_mismatch", "claim_refused", "lan_new_hosts"];
const DETAILS: [&str; 3] = ["ip_changed", "ip_rotated", "device_warning"];
const LAN: [&str; 5] = ["lan_host", "lan_scan", "lan_schedule", "lan_new_hosts", "lan_os"];

/// 每一種，每一個人；現在有什麼權限、有沒有帳號、有沒有區網探索，照讀的那一刻算。
/// Every kind, everybody; what they may do, whether they have an account and LAN discovery counts as it is when they read.
#[tokio::test]
async fn each_person_reads_what_the_pages_show_them() {
    let rig = Rig::start().await;
    rig.write(KINDS).await;
    let (all, known, none) = (KINDS.to_vec(), [&DEVICE[..], &DETAILS[..]].concat(), Vec::new());
    let device = DEVICE.to_vec();
    // 誰、誰也沒說到的、同樣但有來源的、說到 edna 的、說到 vic 的。/ Who, and of what they read: about nobody, the same with an address, about edna, about vic.
    let as_it_is = [("olga", &all, &all, &all, &all), ("adam", &all, &all, &all, &all), ("edna", &known, &known, &all, &none), ("vic", &device, &none, &none, &all)];
    let swapped = [("olga", &all, &all, &all, &all), ("adam", &all, &all, &all, &all), ("edna", &device, &none, &all, &none), ("vic", &known, &known, &none, &all)];
    let agree = async |people: &[(&str, &Vec<&str>, &Vec<&str>, &Vec<&str>, &Vec<&str>)], lan: bool| {
        for (name, nobody, from_afar, edna, vic) in people {
            let mut want = BTreeSet::new();
            for (kinds, about) in [(nobody, "nobody"), (from_afar, "nobody, from afar"), (edna, "edna"), (vic, "vic")] {
                want.extend(kinds.iter().filter(|kind| lan || !LAN.contains(kind)).map(|kind| format!("{kind}, {about}")));
            }
            let read = rig.page(name, "limit=5000").await;
            assert_eq!(read.iter().filter_map(|line| ours(line)).collect::<BTreeSet<_>>(), want, "{name}, LAN discovery: {lan}");
            assert_eq!(rig.page(name, &format!("limit=5000&tunnel_id={}", rig.nas)).await, read, "{name}, naming the tunnel");
            // 挑完才數，所以一頁都是讀得到的。/ Counted after choosing, so a page is full of what they may read.
            assert_eq!(rig.page(name, "limit=3").await, read[read.len() - 3..], "{name}");
            let text = rig.app.get("/api/log/ssh", Some(rig.token(name))).await.json;
            let text: Vec<&str> = text.as_str().unwrap().lines().map(|line| line.split_once("  ").unwrap().1).collect();
            assert_eq!(text, read[read.len().saturating_sub(500)..], "{name}, as text");
        }
    };
    agree(&as_it_is, true).await;

    rig.lan_discovery(None, "deny").await;
    agree(&as_it_is, false).await;
    // 管理員什麼功能都有，讀得到全部；分享給他當檢視的也一樣。/ An administrator has every feature and reads all of it; with a share of VIEW too.
    let everything = rig.reads("nat", "scope=all&limit=5000").await;
    assert_eq!(everything.len(), KINDS.len() * 4);
    assert_eq!(rig.reads("nat", &format!("tunnel_id={}&limit=5000", rig.nas)).await, everything);
    assert_eq!(rig.reads("nat", "limit=5000").await, Vec::<String>::new());
    share(&rig.app.state, rig.nas, rig.id("olga"), rig.id("nat"), Permission::View, &[]).await;
    assert_eq!(rig.reads("nat", "limit=5000").await, everything);
    rig.lan_discovery(None, "inherit").await;

    // vic 有了帳號，edna 的沒了。/ vic gets an account, edna loses hers.
    let accounts = |name: &str, accounts: &[i64]| Change::Edit { tunnel: rig.nas, person: rig.id(name), level: None, accounts: Some(accounts.iter().copied().collect()), expires_at: None };
    change(&rig.app.state, rig.id("olga"), accounts("vic", &[rig.pi])).await;
    change(&rig.app.state, rig.id("olga"), accounts("edna", &[])).await;
    agree(&swapped, true).await;

    // 真的改一次：自己改的自己讀得到，管理的人也是，別人讀不到。/ One real change: whoever made it reads it, so do those who manage the tunnel, and nobody else.
    let r = rig.app.patch(&format!("/api/reverse/server/keys/{}", rig.nas), Some(rig.token("edna")), json!({"description": "in the cellar"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    for (name, reads) in [("olga", true), ("adam", true), ("edna", true), ("vic", false)] {
        assert_eq!(rig.page(name, "limit=1").await == ["edna changed the tunnel nas: description changed"], reads, "{name}");
    }

    // 不再分享給 vic：連說到自己的也沒有了。/ No longer shared with vic: not even what is about vic is left.
    change(&rig.app.state, rig.id("olga"), Change::End { tunnel: rig.nas, person: rig.id("vic") }).await;
    assert_eq!(rig.reads("vic", "limit=5000").await, Vec::<String>::new());
}

/// 用 token 問一條通道怎麼樣，讀到的也是那個人讀得到的；面板上管理的事一律不說，自己做的也一樣。
/// Asked with a token how a tunnel is, what is told is what that person may read; what is managed on the panel is never told, not even when they did it themselves.
#[tokio::test]
async fn a_token_reads_no_more_than_its_person() {
    let rig = Rig::start().await;
    let args = json!({"tunnel_id": rig.nas});
    let newest = async |name: &str| -> Vec<String> {
        let (agent, _) = common::mcp::oauth_token(&rig.app, rig.token(name), "tunnels:read", json!([rig.nas])).await;
        let (failed, status) = common::mcp::call(&rig.app, &agent, "tunnel_status", args.clone()).await;
        assert!(!failed, "{status}");
        let told: &Vec<Value> = status["recent_events"].as_array().unwrap();
        told.iter().filter_map(|e| ours(e["message"].as_str().unwrap())).collect()
    };
    let lines = |of: &[&str]| of.iter().map(|line| line.to_string()).collect::<Vec<_>>();
    // 最近的十筆，新的在前。/ The latest ten, newest first.
    rig.write(&["terminal_open", "ip_changed", "lan_new_hosts", "tunnel_changed"]).await;
    let (lan, ip) = (["lan_new_hosts, nobody, from afar", "lan_new_hosts, nobody"], ["ip_changed, nobody, from afar", "ip_changed, nobody"]);
    let terminal = ["terminal_open, vic", "terminal_open, edna", "terminal_open, nobody, from afar", "terminal_open, nobody"];
    let ednas = |lan: &[&str]| lines(&[&["lan_new_hosts, edna"][..usize::from(!lan.is_empty())], lan, &["ip_changed, edna"], &ip, &terminal[1..2]].concat());
    assert_eq!(newest("edna").await, ednas(&lan));
    assert_eq!(newest("vic").await, lines(&["lan_new_hosts, vic", lan[1], "ip_changed, vic", "terminal_open, vic"]));
    assert_eq!(newest("olga").await, lines(&[&["lan_new_hosts, vic", "lan_new_hosts, edna"], &lan[..], &["ip_changed, vic", "ip_changed, edna"], &ip, &terminal[..2]].concat()));
    rig.lan_discovery(Some("edna"), "deny").await;
    assert_eq!(newest("edna").await, ednas(&[]));
}
