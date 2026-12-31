//! 等得久的工作邊做邊說做到哪（`api::detached::run_telling`）：按下去的那個人，他的網頁每一步都聽得到，別人聽不到。
//! 裝置是 lab 的機器（真的 `/bin/sh`）；「還在做」的那一刻用裝置上的東西擋住，不靠時間。
//!
//! Work that takes a while says how far it is (`api::detached::run_telling`): the page of whoever started it hears every step, nobody else does. The devices
//! are the lab's machines (a real `/bin/sh`); what is said while the work is still going on is caught by holding it up on the device, not by timing.
use crate::common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{sftp_server_bin, Lab, LabUser, MachineOpts};
use common::Resp;
use serde_json::{json, Value};
use tokio::sync::broadcast::{error::TryRecvError, Receiver};

/// 一個人的通知。/ One person's notices.
struct Hears(Receiver<Arc<str>>);

impl Hears {
    fn new(lab: &Lab, user: &LabUser) -> Self {
        Self(lab.app.state.hub.subscribe_user(user.id))
    }

    fn step(raw: &str, request: &str) -> Option<Value> {
        let message = serde_json::from_str::<Value>(raw).unwrap()["message"].clone();
        (message["action"] == "REQUEST-PROGRESS").then(|| {
            assert_eq!(message["request"], request, "{message}");
            message["told"].clone()
        })
    }

    /// 等到說了 `want` 的那一步，回到那裡為止說過的每一步。/ Waits for the step that is `want`, and gives every step said up to it.
    async fn until(&mut self, request: &str, want: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut said = Vec::new();
        loop {
            let raw = tokio::time::timeout(Duration::from_secs(30), self.0.recv()).await.unwrap_or_else(|_| panic!("never said; only {said:?}")).unwrap();
            let Some(step) = Self::step(&raw, request) else { continue };
            said.push(step);
            if said.last().is_some_and(&want) {
                return said;
            }
        }
    }

    /// 說過、還沒讀的每一步。/ Every step said and not read yet.
    fn so_far(&mut self, request: &str) -> Vec<Value> {
        let mut said = Vec::new();
        loop {
            match self.0.try_recv() {
                Ok(raw) => said.extend(Self::step(&raw, request)),
                Err(TryRecvError::Empty) => return said,
                Err(e) => panic!("{e}"),
            }
        }
    }
}

/// 收到請求的那一刻就說的，在工作有得說之前。/ What is said the moment the request arrives, before the work has anything to say.
fn begun() -> Value {
    json!({"step": "begun"})
}

/// 一個 POST，帶著網頁給它的代號（`None` = 沒帶）；回應帶著同一個。/ A POST with the id the page gave it (`None`: without one); the answer carries the same.
async fn post(lab: &Lab, user: &LabUser, path: &str, request: Option<&str>) -> Resp {
    let mut req = axum::http::Request::builder().method("POST").uri(path).header("authorization", format!("Bearer {}", user.token)).header("content-type", "application/json");
    if let Some(id) = request {
        req = req.header("x-telepy-request", id);
    }
    let resp = lab.app.send(req.body(axum::body::Body::from("{}")).unwrap()).await;
    assert_eq!(resp.headers.get("x-telepy-request").map(|v| v.to_str().unwrap()), request, "whose answer it is");
    resp
}

/// 盤點：登入哪些帳號、正在看哪個帳號的哪一部分，都在它做的時候說；`docker` 一直不回的話，說的就是 Docker。沒帶代號就什麼都不說，別人也聽不到。
/// A survey says which accounts it signs in as, and which account and which part of the device it is looking at, while it does: with a `docker` that doesn't answer, that is
/// what it says. Without an id nothing is said, and nobody else hears any of it.
#[tokio::test]
async fn a_survey_says_what_it_is_looking_at() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let boxm = lab.machine_with("box", &[("root", &[&lab.service]), ("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let answer = lab.dir.path().join("docker-may-answer");
    let answered = |account: &str| lab.dir.path().join(format!("docker-answered-{account}"));
    for account in ["root", "pi"] {
        let bin = boxm.account_home(account).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (program, body) in [("docker", format!("while [ ! -e '{}' ]; do sleep 0.1; done; : > '{}'; exit 1", answer.display(), answered(account).display())), ("crontab", "exit 1".into())] {
            std::fs::write(bin.join(program), format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(bin.join(program), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let dev = lab.device_requesting(&alice, "box", &boxm, 0).await;
    lab.username(&alice, &dev, "pi").await;
    lab.username(&alice, &dev, "root").await;
    lab.share(&alice, &dev, &bob, "admin", &[]).await;
    let survey = format!("/api/reverse/server/{}/device-install/survey", dev.tunnel_id);
    let (mut hers, mut his) = (Hears::new(&lab, &alice), Hears::new(&lab, &bob));

    let (done, ()) = tokio::join!(post(&lab, &alice, &survey, Some("r-1")), async {
        let said = hers.until("r-1", |s| s["part"] == "Docker").await;
        let look = json!({"step": "look", "account": "root", "n": 1, "of": 2});
        let first = json!({"step": "look", "account": "root", "n": 1, "of": 2, "part": "sudo"});
        assert_eq!(said[..4], [begun(), json!({"step": "login", "accounts": ["root", "pi"]}), look, first], "{said:?}");
        std::fs::write(&answer, "").unwrap();
    });
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    // 腳本自己十五秒後會結束 `docker`：第一個帳號的在那之前就聽到、放它走了。/ The script ends its `docker` by itself after fifteen seconds: the first account's was heard, and let go, before that.
    assert!(answered("root").exists(), "told only once the script was done with Docker");
    let rest = hers.so_far("r-1");
    let second = json!({"step": "look", "account": "pi", "n": 2, "of": 2});
    assert!(rest.contains(&second), "the second account's turn: {rest:?}");
    assert!(rest.iter().any(|s| s["account"] == "pi" && s["part"] == "Docker"), "{rest:?}");
    assert!(rest.iter().all(|s| s["part"] != "end"), "the script's own last mark is no part of the device: {rest:?}");
    assert_eq!(his.so_far("r-1"), Vec::<Value>::new(), "only whoever asked hears it");

    let done = post(&lab, &alice, &survey, None).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    assert_eq!(hers.so_far(""), Vec::<Value>::new(), "nobody asked to hear this one");
}

/// 同步金鑰：還不認得這台機器就先登入一次、排在別人後面就說在等，然後一個一個金鑰檔說輪到哪。帳號的名字只告訴管得了這條通道的人：別人也聽得到做到哪一步，但是沒有名字，
/// 也數不出有幾個。
/// A key sync says that it signs in to get to know the machine, or that it waits when somebody else is at the device, and then goes through the key files one by one. The
/// accounts are named only to somebody who manages the tunnel: anybody else hears what is being done, without names, and can't count how many there are.
#[tokio::test]
async fn a_key_sync_says_where_it_is_and_names_accounts_only_to_a_manager() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let named = [
        json!({"step": "system"}),
        json!({"step": "write", "accounts": ["pi"], "n": 1, "of": 2}),
        json!({"step": "write", "accounts": ["root"], "n": 2, "of": 2}),
    ];
    let unnamed = [json!({"step": "system"}), json!({"step": "write"})];
    let turn = [begun(), json!({"step": "turn"})];
    let cases = [
        ("manager", &alice, true, [&turn[..], &named].concat()),
        ("viewer", &bob, true, [&turn[..], &unnamed].concat()),
        ("manager-first", &alice, false, [&[begun(), json!({"step": "login", "account": "pi"})][..], &named].concat()),
        ("viewer-first", &bob, false, [&[begun(), json!({"step": "login"})][..], &unnamed].concat()),
    ];
    for (name, who, busy, want) in cases {
        let boxm = lab.machine(name, &[("pi", &[&lab.service]), ("root", &[&lab.service])], false).await;
        for account in ["pi", "root"] {
            boxm.account_home(account);
        }
        let dev = lab.device(&alice, name, &boxm).await;
        let pi = lab.username(&alice, &dev, "pi").await;
        lab.username(&alice, &dev, "root").await;
        lab.share(&alice, &dev, &bob, "view", &[pi]).await;
        let sync = format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id);
        let mut hears = Hears::new(&lab, who);

        // `busy`：有人先拿著這台的鎖（也就認得這台機器了）：說在等，放掉之後才往下走。
        // `busy`: somebody holds the device's lock (so the machine is known by then): it says that it waits, and goes on once that is let go.
        let (done, mut said) = if busy {
            let held = lab.app.state.device_keys.lock_device(&lab.app.state, dev.tunnel_id).await.unwrap();
            tokio::join!(post(&lab, who, &sync, Some("r-1")), async {
                let said = hears.until("r-1", |s| s["step"] == "turn").await;
                drop(held);
                said
            })
        } else {
            (post(&lab, who, &sync, Some("r-1")).await, Vec::new())
        };
        assert_eq!(done.status, StatusCode::OK, "{name}: {}", done.text);
        said.extend(hears.so_far("r-1"));
        assert_eq!(said, want, "{name}");
    }
}

/// 重新讀取裝置資訊：登入哪個帳號、在問裝置、（設了查詢網址，而且還不知道公網位址時）在查公網位址。
/// Refreshing a device's facts: which account it signs in as, that it asks the device, and (with a lookup address set, and the public address not known yet) that it looks that up.
#[tokio::test]
async fn a_refresh_of_the_facts_says_what_it_asks() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    // 沒有人在聽的埠：查得到「有去查」，但不會連出去。/ A port nobody listens on: it is looked up, and nothing leaves this machine.
    let nowhere = format!("http://127.0.0.1:{}/ip", common::lab::free_port());
    let both = vec![begun(), json!({"step": "login", "account": "pi"}), json!({"step": "ask"})];
    for (name, lookup, want) in [("no-lookup", String::new(), both.clone()), ("lookup", nowhere, [both, vec![json!({"step": "public_ip"})]].concat())] {
        let set = lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({"device_ip_lookup_url": lookup})).await;
        assert!(set.status.is_success(), "{name}: {}", set.text);
        let boxm = lab.machine_with(name, &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
        let dev = lab.device(&alice, name, &boxm).await;
        lab.username(&alice, &dev, "pi").await;
        let mut hears = Hears::new(&lab, &alice);
        let done = post(&lab, &alice, &format!("/api/reverse/server/{}/probe", dev.tunnel_id), Some("r-1")).await;
        assert_eq!(done.status, StatusCode::OK, "{name}: {}", done.text);
        assert_eq!(hears.so_far("r-1"), want, "{name}");
    }
}
