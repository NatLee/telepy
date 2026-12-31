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
use common::lab::{file_request, sftp_server_bin, Lab, LabUser, MachineOpts};
use common::log::{code_now, proof, set_up_totp};
use common::wait::{self, LIMIT};
use common::{Resp, TestApp};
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

    /// 等到做完的通知：回到那裡為止說過的每一步，和結果。/ Waits for the notice that it is done: every step said up to it, and the result.
    async fn finished(&mut self, request: &str) -> (Vec<Value>, Value) {
        let mut said = Vec::new();
        loop {
            let raw = tokio::time::timeout(Duration::from_secs(30), self.0.recv()).await.unwrap_or_else(|_| panic!("never finished; only {said:?}")).unwrap();
            let message = serde_json::from_str::<Value>(&raw).unwrap()["message"].clone();
            if message["action"] == "REQUEST-FINISHED" {
                assert_eq!((message["request"].as_str(), message["status"].as_u64()), (Some(request), Some(200)), "{message}");
                return (said, message["body"].clone());
            }
            said.extend(Self::step(&raw, request));
        }
    }

    /// 有沒有聽到跟這個請求有關的，做完的通知也算。/ Whether anything about this request was heard, the notice that it is done included.
    fn heard_of(&mut self, request: &str) -> bool {
        std::iter::from_fn(|| self.0.try_recv().ok()).filter(|raw| serde_json::from_str::<Value>(raw).unwrap()["message"]["request"] == request).count() > 0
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
    send(lab, user, path, request, &json!({})).await
}

async fn send(lab: &Lab, user: &LabUser, path: &str, request: Option<&str>, body: &Value) -> Resp {
    ask(&lab.app, &user.token, ("POST", path), request, body).await
}

async fn ask(app: &TestApp, token: &str, (method, path): (&str, &str), request: Option<&str>, body: &Value) -> Resp {
    let mut req = axum::http::Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}")).header("content-type", "application/json");
    if let Some(id) = request {
        req = req.header("x-telepy-request", id);
    }
    let resp = app.send(req.body(axum::body::Body::from(body.to_string())).unwrap()).await;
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
    assert!(!his.heard_of("r-1"), "only whoever asked hears it");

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

/// 每個檔案和它的權限；內容不是整份的（[`SIZE`] 個 `x`）也看得出來。/ Every file with its permissions; one whose content is not whole ([`SIZE`] times `x`) shows.
fn tree(at: &std::path::Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut left = vec![at.to_path_buf()];
    while let Some(path) = left.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let whole = meta.is_dir() || std::fs::read(&path).is_ok_and(|b| b.len() == SIZE && b.iter().all(|x| *x == b'x'));
        all.push(format!("{} {:o}{}", path.strip_prefix(at.parent().unwrap()).unwrap().display(), meta.permissions().mode() & 0o777, if whole { "" } else { " not whole" }));
        if meta.is_dir() {
            left.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        }
    }
    all.sort();
    all
}

const SIZE: usize = 100_000;

/// 檔案工作做到哪，在它做的時候說；請求被切斷了（前面的代理不等了）照樣做完，結果送到。以前複製、搬移、改權限會停在半路。每一種都壓在裝置做到
/// 一半的地方，在那裡切斷。/ File work says how far it is while it is at it, and when the request is cut (a proxy gave up on it) it goes on to the end and the result
/// arrives. Copying, moving and changing permissions used to stop half way. Each is held up on the device in the middle of it, and cut there.
#[tokio::test]
async fn file_work_says_how_far_it_is_and_goes_on_when_the_request_is_cut() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    // 沒有 shell 的裝置：複製要經過 Telepy。/ A device without a shell: copies go through Telepy.
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let home = pc.account_home("ubuntu");
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let mut hears = Hears::new(&lab, &alice);

    let whole = |mode: u32| ["", "/a", "/b", "/sub", "/sub/c"].map(|f| format!("work{f} {mode:o}")).to_vec();
    let there = home.join("there");
    let cases = [
        ("delete?count=1", json!({"paths": ["~/work"]}), (file_request::READDIR, 2), vec![json!({"step": "count", "n": 1})], json!({"files": 3, "dirs": 2, "links": 0, "bytes": 3 * SIZE, "entries": 5, "truncated": false}), (whole(0o700), vec![])),
        ("delete", json!({"paths": ["~/work"]}), (file_request::REMOVE, 1), vec![json!({"step": "delete", "n": 1})], json!({"removed": 5, "failed": []}), (vec![], vec![])),
        ("chmod", json!({"paths": ["~/work"], "mode": "750", "recursive": true}), (file_request::SETSTAT, 1), vec![json!({"step": "chmod", "n": 1})], json!({"changed": 5, "mode": "0750", "failed": []}), (whole(0o750), vec![])),
        ("rename", json!({"paths": ["~/work/a", "~/work/b", "~/work/sub"], "destination": "~/there"}), (file_request::RENAME, 1), vec![json!({"step": "move", "n": 1, "of": 3})], json!({"moved": 3, "failed": []}), (vec!["work 700".into()], vec!["there 700", "there/a 700", "there/b 700", "there/sub 700", "there/sub/c 700"])),
        ("copy", json!({"paths": ["~/work/a", "~/work/sub"], "destination": "~/there"}), (file_request::WRITE, 1), vec![json!({"step": "copy", "name": "a", "n": 1, "of": 2})], json!({"copied": 2, "method": "stream", "failed": []}), (whole(0o700), vec!["there 700", "there/a 700", "there/sub 700", "there/sub/c 700"])),
    ];
    for (op, body, (kind, pass), so_far, result, (work, moved)) in cases {
        for dir in ["work", "there"] {
            let _ = std::fs::remove_dir_all(home.join(dir));
        }
        std::fs::create_dir_all(home.join("work/sub")).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        for file in ["work/a", "work/b", "work/sub/c"] {
            std::fs::write(home.join(file), vec![b'x'; SIZE]).unwrap();
        }
        for path in ["work/a", "work/b", "work/sub/c", "work/sub", "work", "there"] {
            std::fs::set_permissions(home.join(path), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        pc.hold_files(kind, pass);
        let path = op.split_once('?').map_or_else(|| format!("/api/sftp/{op}/{}/ubuntu", dev.tunnel_id), |(op, query)| format!("/api/sftp/{op}/{}/ubuntu?{query}", dev.tunnel_id));
        tokio::select! {
            done = send(&lab, &alice, &path, Some("r-1"), &body) => panic!("{op}: done although the device was held up: {}", done.text),
            () = wait::until("the device to be in the middle of it", LIMIT, || pc.holds_files()) => {}
        }
        // 裝置還停在那裡，請求已經斷了：到這裡為止的都說過了。/ The device still stands there and the request is gone: what was done so far has been said.
        let mut said = hears.so_far("r-1");
        assert_eq!(said[..=so_far.len()], [&[begun()][..], &so_far].concat(), "{op}: {said:?}");
        tokio::time::sleep(NUMBERS_APART).await;
        pc.release_files();
        let (rest, body) = hears.finished("r-1").await;
        said.extend(rest);
        for (field, value) in result.as_object().unwrap() {
            assert_eq!(&body[field], value, "{op}: {body}");
        }
        assert_eq!((tree(&home.join("work")), tree(&there)), (work, if moved.is_empty() { vec!["there 700".to_string()] } else { moved.iter().map(ToString::to_string).collect() }), "{op}");
        // 只說這一件事，數字一直往前：第幾個，還有那一個複製了多少、共多少。/ Only this is told, and the numbers only go up: which one, and how much of it was copied, of how much.
        let steps = &said[1..];
        assert!(steps.iter().all(|s| s["step"] == so_far[0]["step"]), "{op}: {said:?}");
        let numbers: Vec<(u64, u64)> = steps.iter().map(|s| (s["n"].as_u64().unwrap(), s["bytes"].as_u64().unwrap_or(0))).collect();
        assert!(numbers.len() > 1 && numbers.is_sorted(), "{op}: {said:?}");
        assert!(op != "copy" || said.iter().any(|s| s["n"] == 1 && s["bytes"].as_u64() > Some(0) && s["total"] == SIZE), "{op}: {said:?}");
    }
}

/// 一直在變的數字隔這麼久一定又說一次（`Told::count` 的間隔再多一點）。/ After this long, numbers that keep changing are said again for sure (a little more than the pace of `Told::count`).
const NUMBERS_APART: Duration = Duration::from_millis(300);
/// 複製之前數得比這還久才會說。/ The counting before a copy is told once it took this long.
const COUNTED_LONG: Duration = Duration::from_millis(1100);

/// 改權限做到一半，一個資料夾進不去：在它之前改好的照樣算，數字不會倒退，後面選的照做。
/// Half way through a change of permissions one folder can't be entered: what was changed before it still counts, the numbers don't go back, and what else was picked is done.
#[tokio::test]
async fn what_was_changed_before_a_failure_still_counts() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let home = pc.account_home("ubuntu");
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    std::fs::create_dir_all(home.join("work/shut")).unwrap();
    for file in ["work/a", "work/b", "last"] {
        std::fs::write(home.join(file), "").unwrap();
    }
    std::fs::set_permissions(home.join("work/shut"), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(home.join("work/shut")).is_ok() {
        eprintln!("skipping: nothing is shut for this user");
        return;
    }
    let mut hears = Hears::new(&lab, &alice);
    // 停在 `last`：隔得夠久，它的數字一定會說。/ Held at `last`, for long enough that its number is said for sure.
    pc.hold_files(file_request::SETSTAT, 2);
    let chmod = format!("/api/sftp/chmod/{}/ubuntu", dev.tunnel_id);
    let body = json!({"paths": ["~/work", "~/last"], "mode": "640", "recursive": true});
    let (done, ()) = tokio::join!(send(&lab, &alice, &chmod, Some("r-1"), &body), async {
        wait::until("the device to be at the last one", LIMIT, || pc.holds_files()).await;
        tokio::time::sleep(NUMBERS_APART).await;
        pc.release_files();
    });
    std::fs::set_permissions(home.join("work/shut"), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((done.json["changed"].as_u64(), done.json["failed"][0]["code"].as_str(), done.json["failed"].as_array().map(Vec::len)), (Some(3), Some("permission_denied"), Some(1)), "{}", done.text);
    let said = hears.so_far("r-1");
    let numbers: Vec<u64> = said[1..].iter().filter(|s| s["step"] == "chmod").map(|s| s["n"].as_u64().unwrap()).collect();
    assert!(numbers.first() == Some(&1) && numbers.last() == Some(&3) && numbers.is_sorted(), "{said:?}");
}

/// 經過 Telepy 複製一個裡面都是空檔案的資料夾：數得久就說數到幾個，再說複製到第幾個，不會因為沒有內容可傳就一直沒聲音。
/// A folder of empty files is copied through Telepy: when counting takes long it says how many it has counted, then how many it has copied, instead of nothing at all because there is
/// no content to send.
#[tokio::test]
async fn a_copy_with_nothing_to_send_is_heard_of_too() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let home = pc.account_home("ubuntu");
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    std::fs::create_dir_all(home.join("work/sub")).unwrap();
    std::fs::create_dir_all(home.join("there")).unwrap();
    std::fs::write(home.join("work/sub/empty"), "").unwrap();
    let copy = format!("/api/sftp/copy/{}/ubuntu", dev.tunnel_id);
    let body = json!({"paths": ["~/work"], "destination": "~/there"});
    let mut hears = Hears::new(&lab, &alice);
    // 先停在數第二個資料夾的時候，再停在複製它的時候：第一個已經複製好了。/ Held while the second folder is counted, then while it is copied, when the first has been.
    pc.hold_files(file_request::READDIR, 2);
    let (done, ()) = tokio::join!(send(&lab, &alice, &copy, Some("r-1"), &body), async {
        wait::until("the device to be counting the second folder", LIMIT, || pc.holds_files()).await;
        tokio::time::sleep(COUNTED_LONG).await;
        pc.release_files();
        pc.hold_files(file_request::SETSTAT, 1);
        wait::until("the device to be copying the second folder", LIMIT, || pc.holds_files()).await;
        tokio::time::sleep(NUMBERS_APART).await;
        pc.release_files();
    });
    assert_eq!(done.json["copied"], 1, "{}", done.text);
    let said = hears.so_far("r-1");
    let at = json!({"step": "copy", "name": "work", "n": 1, "of": 1});
    let copied = |entries: u32| json!({"step": "copy", "name": "work", "n": 1, "of": 1, "bytes": 0, "total": 0, "entries": entries});
    assert_eq!(said[..5], [begun(), at, json!({"step": "count", "n": 3}), copied(1), copied(2)], "{said:?}");
    assert!(home.join("there/work/sub/empty").exists());
}

/// 每次打開都要再確認是你的通道：通知也送到這個人沒有確認過的瀏覽器，所以裡面沒有任何檔名和路徑，只有數目和為什麼；發出請求的那個瀏覽器，回應裡照樣都有。
/// On a tunnel that asks you to confirm it's you: notices also reach this person's browsers that did not, so no file name or path is in any of them, only the numbers and the
/// reasons. The browser that asked has it all in its answer.
#[tokio::test]
async fn no_notice_names_a_file_of_a_tunnel_that_asks_who_you_are() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let home = pc.account_home("ubuntu");
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    std::fs::create_dir_all(home.join("secret-place")).unwrap();
    for file in ["secret-plan", "secret-list", "secret-place/secret-list"] {
        std::fs::write(home.join(file), "x").unwrap();
    }
    let state = &lab.app.state;
    telepy_server::db::tunnels::set_require_step_up(&state.db, dev.tunnel_id, true).await.unwrap();
    let (confirmed, _) = state.step_up.grant(alice.id);
    let copy = format!("/api/sftp/copy/{}/ubuntu", dev.tunnel_id);
    let body = json!({"paths": ["~/secret-plan", "~/secret-list", "~/secret-gone"], "destination": "~/secret-place"});
    let ask = |step_up: Option<&str>| {
        let mut req = axum::http::Request::post(&copy).header("authorization", format!("Bearer {}", alice.token)).header("content-type", "application/json").header("x-telepy-request", "r-1");
        if let Some(token) = step_up {
            req = req.header("x-telepy-step-up", token);
        }
        lab.app.send(req.body(axum::body::Body::from(body.to_string())).unwrap())
    };
    let mut other_browser = state.hub.subscribe_user(alice.id);
    assert_eq!(ask(None).await.json["code"], "step_up_required");
    let answer = ask(Some(&confirmed)).await;
    assert_eq!((answer.json["copied"].as_u64(), answer.json["failed"][0]["path"].as_str().is_some_and(|p| p.ends_with("/secret-list"))), (Some(1), true), "{}", answer.text);

    let notices: Vec<Value> = std::iter::from_fn(|| other_browser.try_recv().ok()).map(|raw| serde_json::from_str::<Value>(&raw).unwrap()["message"].clone()).collect();
    assert!(notices.iter().all(|n| !n.to_string().contains("secret")), "{notices:#?}");
    assert_eq!(notices[1]["told"], json!({"step": "copy", "n": 1, "of": 3}));
    let end = notices.last().unwrap();
    assert_eq!((end["action"].as_str(), end["status"].as_u64()), (Some("REQUEST-FINISHED"), Some(200)));
    assert_eq!(end["body"], json!({"copied": 1, "method": "stream", "failed": [{"code": "exists"}, {"code": "not_found"}]}));
}

/// 裝置自己複製（`cp`）：說輪到哪一個、是第幾個；請求被切斷了照樣複製完。
/// The device copies by itself (`cp`): it says which one it is at and how many there are, and goes on to the last although the request is cut.
#[tokio::test]
async fn a_copy_on_the_device_names_the_one_it_is_at() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let pc = lab.machine_with("pc", &[("ubuntu", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let home = pc.account_home("ubuntu");
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    for dir in ["bin", "there"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    for file in ["one", "two", "three"] {
        std::fs::write(home.join(file), file).unwrap();
    }
    // 複製 `two` 時停住，等到有 `go`。/ At `two` it stops until there is `go`.
    std::fs::write(home.join("bin/cp"), "#!/bin/sh\ncase \"$*\" in\n*two*) : > \"$HOME/began\"; until [ -e \"$HOME/go\" ]; do sleep 0.05; done ;;\nesac\nexec /bin/cp \"$@\"\n").unwrap();
    std::fs::set_permissions(home.join("bin/cp"), std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut hears = Hears::new(&lab, &alice);
    let body = json!({"paths": ["~/one", "~/two", "~/three"], "destination": "~/there"});
    let copy = format!("/api/sftp/copy/{}/ubuntu", dev.tunnel_id);
    tokio::select! {
        done = send(&lab, &alice, &copy, Some("r-1"), &body) => panic!("done although the device was held up: {}", done.text),
        () = wait::until("the device to copy the second", LIMIT, || home.join("began").exists()) => {}
    }
    std::fs::write(home.join("go"), "").unwrap();
    let (said, body) = hears.finished("r-1").await;
    let one = |name: &str, n: u32| json!({"step": "copy", "name": name, "n": n, "of": 3});
    assert_eq!(said, [begun(), one("one", 1), one("two", 2), one("three", 3)]);
    assert_eq!((body["copied"].as_i64(), body["method"].as_str()), (Some(3), Some("device")), "{body}");
    for file in ["one", "two", "three"] {
        assert_eq!(std::fs::read_to_string(home.join("there").join(file)).unwrap(), file);
    }
}

/// 稽核紀錄的驗證、試算和重新封存都說走過幾列、共幾列，每一步從 0 說起：驗證是三張表的每一列，試算和封存是有問題的那一張。不該做的、還沒確認是本人的，在開工之前就被擋下，
/// 什麼都沒說。做完的通知就是那個回應，只給發出請求的人。
/// Verifying the audit log, the dry run of a re-seal and the re-seal say how many rows they went through and of how many, each step from 0 on: every row of the three tables
/// when verifying, those of the table at fault for the other two. What is refused, and what still needs a proof that it's them, is stopped before the work begins, so
/// nothing is said of it. The notice that it is done holds the answer, and goes to whoever asked alone.
#[tokio::test]
async fn the_audit_log_says_how_many_rows_it_went_through() {
    let app = common::spawn_with(|c| {
        c.guacd_addr = "127.0.0.1:1".into();
        c.kasm_api = "http://127.0.0.1:1".into();
    })
    .await;
    let (admin, bob) = app.admin_and_user("admin", "bob").await;
    for i in 0..6 {
        app.state.gateway.event("accepted", None, None, None, format!("Accepted publickey #{i}")).await;
    }
    sqlx::query("UPDATE telepy_gateway_event SET message = 'edited' WHERE id = 3").execute(&app.state.db.write).await.unwrap();
    let rows = |tables: &'static [&'static str]| {
        let db = app.state.db.clone();
        async move {
            let mut all = 0;
            for t in tables {
                all += sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {t}")).fetch_one(&db.read).await.unwrap();
            }
            all
        }
    };
    let (every, broken): (&[&str], &[&str]) = (&["telepy_gateway_event", "telepy_sign_in_event", "telepy_ai_audit_event"], &["telepy_gateway_event"]);
    let mut hears = Vec::new();
    for name in ["admin", "bob"] {
        let id: i64 = sqlx::query_scalar("SELECT id FROM auth_user WHERE username = ?").bind(name).fetch_one(&app.state.db.read).await.unwrap();
        hears.push(Hears(app.state.hub.subscribe_user(id)));
    }
    let fingerprint = app.get("/api/site/health/audit", Some(&admin)).await.json["fingerprint"].clone();
    let (plan, reseal) = ("/api/site/health/audit", "/api/site/health/audit/reseal");
    let because = json!({"fingerprint": fingerprint, "note": "restored from a backup"});
    let secret = set_up_totp(&app, &admin).await;
    let on = app.post("/api/auth/mfa/totp/enable", Some(&admin), json!({"code": code_now(&secret)})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text);
    let mut confirmed = because.clone();
    confirmed["reauth"] = proof(&app, &secret).await["reauth"].clone();

    let refused = [
        (("GET", "/api/log/audit/verify"), &bob, json!({}), (403, None)),
        (("GET", plan), &bob, json!({}), (403, Some("admin_only"))),
        (("POST", reseal), &bob, because.clone(), (403, Some("admin_only"))),
        (("POST", reseal), &admin, json!({"fingerprint": fingerprint, "note": ""}), (400, None)),
        (("POST", reseal), &admin, because, (403, Some("reauth_required"))),
    ];
    for (what, who, body, want) in refused {
        let no = ask(&app, who, what, Some("r-0"), &body).await;
        assert_eq!((no.status.as_u16(), no.json["code"].as_str()), want, "{what:?}: {}", no.text);
        assert!(hears.iter_mut().all(|h| !h.heard_of("r-0")), "{what:?}");
    }

    let cases = [
        (("GET", "/api/log/audit/verify"), json!({}), vec![("verify", rows(every).await)]),
        (("GET", plan), json!({}), vec![("verify", rows(every).await), ("plan", rows(broken).await)]),
        // 封存自己也寫一行，之後的那次驗證也算它。/ The re-seal writes a line of its own, which the check after it counts too.
        (("POST", reseal), confirmed, vec![("verify", rows(every).await), ("seal", rows(broken).await), ("again", rows(every).await + 1)]),
    ];
    for (what, body, want) in cases {
        let done = ask(&app, &admin, what, Some("r-1"), &body).await;
        assert_eq!(done.status, StatusCode::OK, "{what:?}: {}", done.text);
        let (said, told) = hears[0].finished("r-1").await;
        assert_eq!(told, done.json, "{what:?}: whoever lost the answer has it from here");
        assert_eq!(said.first(), Some(&begun()), "{what:?}: {said:?}");
        let mut steps = said[1..].to_vec();
        for pair in steps.windows(2) {
            assert!(pair[0]["step"] != pair[1]["step"] || pair[0]["n"].as_i64() < pair[1]["n"].as_i64(), "{what:?}, never backwards: {said:?}");
        }
        assert!(steps.iter().all(|s| s["n"].as_i64() <= s["of"].as_i64()), "{what:?}: {said:?}");
        steps.dedup_by_key(|s| s["step"].clone());
        assert!(steps.iter().all(|s| s["n"] == 0), "{what:?}, each said when it begins: {said:?}");
        assert_eq!(steps.iter().map(|s| (s["step"].as_str().unwrap(), s["of"].as_i64().unwrap())).collect::<Vec<_>>(), want, "{what:?}: {said:?}");
        assert!(!hears[1].heard_of("r-1"), "{what:?}: only whoever asked hears it");
    }
}
