//! Webhook：個人 webhook 的政策與 CRUD、事件只到該收的人、全站 webhook 的精選事件、簽章、一直失敗會暫停，
//! 以及真的隧道斷線 / 重連時每個 webhook 依自己的延遲送 offline / online。監控迴圈在測試裡手動推。
//! Webhooks: personal policy and CRUD, events reaching only their audience, the site-wide curated events,
//! signatures, pausing after repeated failures, and offline / online on a real tunnel drop with per-webhook
//! timers. The monitor loop is stepped by hand.
use crate::common;

use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::{routing::post, Router};
use common::lab::{free_port, Lab, LabKey};
use common::log::{tunnel, Commits};
use common::wait::{self, LIMIT};
use serde_json::{json, Value};
use telepy_server::permissions::Permission;
use telepy_server::webhooks::{sign, Event, Kind};
use telepy_server::{db, monitor::runner};

/// 收到的一則：headers + 原始內容。/ One received request.
#[derive(Clone, Debug)]
pub(crate) struct Got {
    headers: HeaderMap,
    body: Bytes,
}

impl Got {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    fn event(&self) -> String {
        self.header("x-telepy-event")
    }
    fn header(&self, name: &str) -> String {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
    }
    /// 這一則是不是用這把密鑰簽的（Standard Webhooks）。/ Whether this one is signed with this secret (Standard Webhooks).
    fn signed_with(&self, secret: &str) -> bool {
        let signature = |at: i64| sign::signature(secret, &self.header("webhook-id"), at, &self.body);
        self.header("webhook-timestamp").parse().is_ok_and(|at| signature(at) == Some(self.header("webhook-signature")))
    }
}

pub(crate) struct Receiver {
    pub(crate) url: String,
    got: Arc<Mutex<Vec<Got>>>,
    /// 回什麼狀態碼（預設 204）。/ The status to answer with.
    status: Arc<AtomicU16>,
    /// 進來過幾個請求（記下之前就算）；拿著 `gate` 的寫鎖時請求停在記下之前。
    /// Requests that came in (counted before recording); while `gate` is write-locked they wait before recording.
    arrived: Arc<AtomicUsize>,
    gate: Arc<tokio::sync::RwLock<()>>,
}

impl Receiver {
    pub(crate) async fn start() -> Self {
        let got: Arc<Mutex<Vec<Got>>> = Arc::default();
        let status = Arc::new(AtomicU16::new(204));
        let (arrived, gate) = (Arc::new(AtomicUsize::new(0)), Arc::new(tokio::sync::RwLock::new(())));
        let (sink, code, count, held) = (got.clone(), status.clone(), arrived.clone(), gate.clone());
        let app = Router::new().route(
            "/hook",
            post(move |headers: HeaderMap, body: Bytes| {
                let (sink, code, count, held) = (sink.clone(), code.clone(), count.clone(), held.clone());
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    let _pass = held.read().await;
                    sink.lock().unwrap().push(Got { headers, body });
                    StatusCode::from_u16(code.load(Ordering::SeqCst)).unwrap()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, got, status, arrived, gate }
    }

    pub(crate) fn of(&self, event: &str) -> Vec<Got> {
        self.got.lock().unwrap().iter().filter(|g| g.event() == event).cloned().collect()
    }

    async fn wait(&self, event: &str) -> Got {
        wait::some(&format!("a {event} delivery"), LIMIT, async || self.of(event).into_iter().next()).await
    }

    /// 背景派送全部跑完之後，確定這件事沒送來。/ Once every background dispatch has finished, nothing of this event arrived.
    async fn quiet(&self, lab: &Lab, event: &str) {
        settled(lab).await;
        assert!(self.of(event).is_empty(), "unexpected {event}");
    }
}

/// 等背景派送（webhook 與推播，含重試）全部跑完：之後收件端的內容就是最後結果，「沒送」與「重複」都能直接斷言。
/// Wait until every background dispatch (webhooks and push, retries included) has finished: what the receivers hold
/// then is final, so a "not sent" or a duplicate can be asserted directly.
pub(crate) async fn settled(lab: &Lab) {
    wait::within("the background notification dispatch to finish", LIMIT, lab.app.state.webhooks.idle()).await;
}

pub(crate) async fn settings(lab: &Lab, body: Value) {
    let r = lab.app.post("/api/site/settings", Some(&lab.admin_token), body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

pub(crate) async fn create(lab: &Lab, token: &str, body: Value) -> (i64, String) {
    let r = lab.app.post("/api/webhooks", Some(token), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    (r.json["webhook"]["id"].as_i64().unwrap(), r.json["secret"].as_str().unwrap().to_string())
}

fn new_tunnel<'a>(owner: i64, name: &'a str, key: &'a LabKey) -> db::tunnels::NewTunnel<'a> {
    db::tunnels::NewTunnel { user_id: owner, host_friendly_name: name, key: &key.public, reverse_port: free_port() as i64, description: None }
}

#[tokio::test]
async fn personal_webhooks_policy_crud_and_signatures() {
    let Some(lab) = Lab::start().await else { return };
    let hook = Receiver::start().await;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;

    // 預設不准連內網（SSRF）；全站 webhook 只有管理員能建。/ Private targets are refused by default; site webhooks are admin-only.
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": hook.url})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("private_target")), "{}", r.text);
    assert!(r.json["url"].is_array());
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": "ftp://example.com/x"})).await;
    assert_eq!(r.json["code"], "invalid_url", "{}", r.text);
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"scope": "site", "url": hook.url})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);

    settings(&lab, json!({"notify_private_targets": true})).await;
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": hook.url, "events": ["user.created"]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "site-only events are not personal: {}", r.text);
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": hook.url, "events": []})).await;
    assert_eq!(r.json["code"], "no_events", "{}", r.text);
    let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": hook.url, "all_tunnels": false, "tunnel_ids": [999]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "a tunnel alice can't see: {}", r.text);

    let (id, secret) = create(&lab, &alice.token, json!({"url": hook.url, "name": "phone"})).await;
    assert!(secret.starts_with("whsec_"));
    let list = lab.app.get("/api/webhooks", Some(&alice.token)).await;
    assert_eq!(list.json["mine"].as_array().unwrap().len(), 1, "{}", list.text);
    assert_eq!(list.json["mine"][0]["events"], json!(["tunnel.offline", "tunnel.online", "tunnel.degraded", "tunnel.recovered"]), "status events by default");
    assert_eq!(list.json["mine"][0]["format_resolved"], "json");
    assert!(list.json["site"].is_null() && list.json["catalog"]["site"].is_null(), "no site webhooks for non-admins");
    assert!(list.json["catalog"]["personal"].as_array().unwrap().iter().any(|e| e["event"] == "share.received"));

    // 別人的 webhook 一律 404。/ Someone else's webhook is a 404.
    for r in [
        lab.app.get(&format!("/api/webhooks/{id}"), Some(&bob.token)).await,
        lab.app.patch(&format!("/api/webhooks/{id}"), Some(&bob.token), json!({"name": "x"})).await,
        lab.app.delete(&format!("/api/webhooks/{id}"), Some(&bob.token)).await,
        lab.app.post(&format!("/api/webhooks/{id}/test"), Some(&bob.token), json!({})).await,
        lab.app.get(&format!("/api/webhooks/{id}/secret"), Some(&bob.token)).await,
    ] {
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    }

    // 測試送出：Standard Webhooks 簽章驗得過。/ The test send carries a Standard Webhooks signature that verifies.
    let r = lab.app.post(&format!("/api/webhooks/{id}/test"), Some(&alice.token), json!({})).await;
    assert_eq!(r.json["ok"], true, "{}", r.text);
    let got = hook.wait("webhook.test").await;
    assert!(got.signed_with(&secret), "{:?}", got.headers);
    assert_eq!(got.json()["text"], "[Telepy] Test message from alice: this webhook works.");
    let r = lab.app.get(&format!("/api/webhooks/{id}/secret"), Some(&alice.token)).await;
    assert_eq!(r.json["secret"], secret.as_str());
    let rotated = lab.app.post(&format!("/api/webhooks/{id}/secret"), Some(&alice.token), json!({})).await;
    assert_ne!(rotated.json["secret"], secret.as_str());

    let r = lab.app.get(&format!("/api/webhooks/{id}/deliveries"), Some(&alice.token)).await;
    assert_eq!(r.json.as_array().unwrap().len(), 1, "{}", r.text);
    assert_eq!((r.json[0]["status"].as_str(), r.json[0]["test"].as_bool(), r.json[0]["http_status"].as_i64()), (Some("ok"), Some(true), Some(204)));
    assert!(r.json[0]["body"].as_str().unwrap().contains("webhook.test"));

    // 上限與總開關。到了上限的，網址對不對都一樣。/ The per-person limit and the site switch. At the limit it makes no difference whether the address is any good.
    settings(&lab, json!({"notify_max_webhooks": 1})).await;
    for url in [hook.url.as_str(), "ftp://example.com/x"] {
        let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": url})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("limit")), "{url}: {}", r.text);
    }
    settings(&lab, json!({"notify_user_webhooks": false})).await;
    let r = lab.app.post("/api/webhooks", Some(&bob.token), json!({"url": hook.url})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("personal_disabled")), "{}", r.text);

    // 存的時候准內網、之後管理員關掉：送的時候也擋。/ Private allowed when saved, then turned off: delivery refuses too.
    settings(&lab, json!({"notify_user_webhooks": true, "notify_private_targets": false})).await;
    let r = lab.app.post(&format!("/api/webhooks/{id}/test"), Some(&alice.token), json!({})).await;
    assert_eq!(r.json["ok"], false, "{}", r.text);
    assert!(r.json["error"].as_str().unwrap().contains("private network"), "{}", r.text);

    // PATCH 只改帶來的欄位；網址沒改不重查。/ PATCH changes only what is sent; an unchanged URL is not re-checked.
    let r = lab.app.patch(&format!("/api/webhooks/{id}"), Some(&alice.token), json!({"name": "pager", "language": "ja"})).await;
    assert_eq!((r.status, r.json["name"].as_str(), r.json["language"].as_str()), (StatusCode::OK, Some("pager"), Some("ja")), "{}", r.text);
    let r = lab.app.delete(&format!("/api/webhooks/{id}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(lab.app.get(&format!("/api/webhooks/{id}"), Some(&alice.token)).await.status, StatusCode::NOT_FOUND);
}

/// 換了簽章密鑰，下一則就用新的簽。升級前留下來、還沒有密鑰的，第一次要用的時候才有一把：同時要用的拿到同一把，剛換好的也不會被它蓋掉。
/// Once the signing secret was replaced the very next message is signed with the new one. One from before an upgrade that has none yet gets one when it is first needed:
/// all who need it in the same moment get the same, and it never takes the place of one that was just put there.
#[tokio::test]
async fn a_replaced_secret_signs_what_comes_next() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    let alice = lab.user("alice").await;
    let (id, _) = create(&lab, &alice.token, json!({"url": hook.url, "events": ["account.sign_in"]})).await;
    let path = format!("/api/webhooks/{id}/secret");
    let replace = async || lab.app.post(&path, Some(&alice.token), json!({})).await.json["secret"].as_str().unwrap().to_string();
    let hooks = lab.app.state.webhooks.clone();
    let signed_in = || Event::new(Kind::AccountSignIn).to([alice.id], None).data(json!({"user": "alice"}));
    let arrived = async || {
        settled(&lab).await;
        std::mem::take(&mut *hook.got.lock().unwrap())
    };

    // 寄的那一邊已經把它讀進來了。/ The side that sends has read it in already.
    assert_eq!(hooks.hooks().await.len(), 1);
    let new = replace().await;
    hooks.emit(signed_in());
    let got = arrived().await;
    assert!(got.len() == 1 && got[0].signed_with(&new), "{got:?}");

    for replaced in [false, true] {
        sqlx::query("UPDATE telepy_webhook SET secret = ''").execute(&lab.app.state.db.write).await.unwrap();
        hooks.invalidate();
        let without = hooks.hooks().await[0].clone();
        let put = if replaced { Some(replace().await) } else { None };
        for _ in 0..2 {
            hooks.send_to(without.clone(), signed_in());
        }
        let got = arrived().await;
        let is = lab.app.get(&path, Some(&alice.token)).await.json["secret"].as_str().unwrap().to_string();
        assert!(got.len() == 2 && got.iter().all(|one| one.signed_with(&is)), "replaced meanwhile: {replaced}, {got:?}");
        assert!(put.is_none_or(|put| put == is), "the one that was put there meanwhile is still the one");
    }
}

/// 送出去的都照送的那一刻的樣子：排隊等著送、或等著再試一次的這段時間裡換了密鑰、網址或標頭，就用新的；關掉或刪掉了就不再送。
/// Whatever goes out goes by the webhook as it is at that moment. While a message waits for its turn, or for the next try, the secret, the URL or a header may be replaced: the new one counts.
/// Once the webhook is turned off or deleted, nothing more is sent.
#[tokio::test]
async fn what_waited_goes_out_by_the_webhook_as_it_is_now() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let alice = lab.user("alice").await;
    let hooks = lab.app.state.webhooks.clone();
    hooks.set_retry_delays(vec![Duration::ZERO]);
    let signed_in = || Event::new(Kind::AccountSignIn).to([alice.id], None).data(json!({"user": "alice"}));

    // 每一次送的：送到第一個網址還是新的那個、是不是用新密鑰簽的、有沒有新標頭。第一個網址一律回 500，所以會再試一次；新的那個收下。
    // Each message that went out: to the first URL or the new one, whether the new secret signed it, whether it has the new header. The first URL answers 500 every time, so there is a second try;
    // the new one takes it.
    let old = ("first", false, false);
    for (changed, now) in [
        ("secret", Some(("first", true, false))),
        ("url", Some(("new", false, false))),
        ("header", Some(("first", false, true))),
        ("turned off", None),
        ("deleted", None),
    ] {
        for in_line in [false, true] {
            let (first, second) = (Receiver::start().await, Receiver::start().await);
            first.status.store(500, Ordering::SeqCst);
            let (id, secret) = create(&lab, &alice.token, json!({"url": first.url, "events": ["account.sign_in"]})).await;
            let path = format!("/api/webhooks/{id}");
            let as_it_was = hooks.hooks().await.iter().find(|h| h.row.id == id).unwrap().clone();
            // 送到一半：第一次已經到了，還沒回答。/ Half way: the first try has arrived and waits for its answer.
            let unanswered = first.gate.write().await;
            if !in_line {
                hooks.send_to(as_it_was.clone(), signed_in());
                wait::until("the first try to arrive", LIMIT, || first.arrived.load(Ordering::SeqCst) == 1).await;
            }
            let r = match changed {
                "secret" => lab.app.post(&format!("{path}/secret"), Some(&alice.token), json!({})).await,
                "url" => lab.app.patch(&path, Some(&alice.token), json!({"url": second.url})).await,
                "header" => lab.app.patch(&path, Some(&alice.token), json!({"headers": [{"name": "x-door", "value": "blue"}]})).await,
                "turned off" => lab.app.patch(&path, Some(&alice.token), json!({"enabled": false})).await,
                _ => lab.app.delete(&path, Some(&alice.token)).await,
            };
            assert!(r.status.is_success(), "{changed}: {}", r.text);
            let new_secret = r.json["secret"].as_str().unwrap_or("-").to_string();
            if in_line {
                hooks.send_to(as_it_was, signed_in());
            }
            drop(unanswered);
            settled(&lab).await;

            let mut went = Vec::new();
            for (to, receiver) in [("first", &first), ("new", &second)] {
                for one in receiver.of("account.sign_in") {
                    let by_new = one.signed_with(&new_secret);
                    assert!(by_new || one.signed_with(&secret), "signed with one of the two");
                    went.push((to, by_new, one.header("x-door") == "blue"));
                }
            }
            let mut expected = if in_line { vec![] } else { vec![old] };
            expected.extend(now);
            if in_line && now.is_some_and(|(to, ..)| to == "first") {
                expected.extend(now);
            }
            assert_eq!(went, expected, "{changed}, in line: {in_line}");
            if changed == "turned off" {
                let list = deliveries(&lab, &alice.token, id).await;
                let told: Vec<_> = list.as_array().unwrap().iter().map(|d| (d["status"].as_str().unwrap(), d["attempts"].as_i64().unwrap(), d["error"].as_str().unwrap())).collect();
                let once = ("failed", 1, "HTTP 500; not tried again: the webhook was turned off");
                assert_eq!(told, if in_line { vec![] } else { vec![once] });
            }
            lab.app.delete(&path, Some(&alice.token)).await;
        }
    }
}

/// 等著再試的這段時間裡，webhook 換了網址，這件事也可能不再是它的（改成只收別條通道、不收這種事、這條通道退出了）：新的網址不會收到不是要給它的。讀不到 webhook 的那一次不照舊的送，下一次再讀。
/// While a message waits for its next try the webhook may get a new URL and no longer be for it: limited to another tunnel or to other events, or the tunnel opted out of it. The new address is
/// not sent what isn't meant for it. A try that can't read the webhook doesn't send by what was read before; the next one reads it again.
#[tokio::test]
async fn a_retry_goes_only_where_the_message_is_still_meant_to_go() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let (k1, k2) = (lab.keygen("box-tunnel"), lab.keygen("lab-tunnel"));
    let a = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "box", &k1)).await.unwrap();
    let b = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "lab", &k2)).await.unwrap();
    let hooks = lab.app.state.webhooks.clone();
    hooks.set_retry_delays(vec![Duration::ZERO, Duration::from_secs(1)]);
    let table = async |sql: &'static str| {
        sqlx::query(sql).execute(&lab.app.state.db.write).await.unwrap();
    };

    let stays = |attempts| ("ok", attempts, "");
    let over = ("failed", 1, "HTTP 500; not tried again: the webhook no longer sends this");
    for (changed, told) in [("the url alone", stays(2)), ("tunnel", over), ("event", over), ("opted out", over), ("unreadable once", stays(2))] {
        let (first, second) = (Receiver::start().await, Receiver::start().await);
        first.status.store(500, Ordering::SeqCst);
        let (id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": changed, "url": first.url, "events": ["tunnel.ip_changed", "tunnel.offline"]})).await;
        let path = format!("/api/webhooks/{id}");
        let unanswered = first.gate.write().await;
        hooks.emit(Event::new(Kind::TunnelIpChanged).tunnel(&a).data(json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1"})));
        wait::until("the first try to arrive", LIMIT, || first.arrived.load(Ordering::SeqCst) == 1).await;
        let mut change = json!({"url": second.url});
        match changed {
            "tunnel" => (change["all_tunnels"], change["tunnel_ids"]) = (json!(false), json!([b.id])),
            "event" => change["events"] = json!(["tunnel.offline"]),
            _ => {}
        }
        let r = lab.app.patch(&path, Some(&lab.admin_token), change).await;
        assert_eq!(r.status, StatusCode::OK, "{changed}: {}", r.text);
        if changed == "opted out" {
            let r = lab.app.put(&format!("{path}/optout"), Some(&alice.token), json!({"tunnel_ids": [a.id]})).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        }
        if changed == "unreadable once" {
            table("ALTER TABLE telepy_webhook_tunnel RENAME TO away").await;
        }
        drop(unanswered);
        if changed == "unreadable once" {
            tokio::time::sleep(Duration::from_millis(300)).await;
            table("ALTER TABLE away RENAME TO telepy_webhook_tunnel").await;
        }
        settled(&lab).await;

        let list = deliveries(&lab, &lab.admin_token, id).await;
        let said: Vec<_> = list.as_array().unwrap().iter().map(|d| (d["status"].as_str().unwrap(), d["attempts"].as_i64().unwrap(), d["error"].as_str().unwrap_or(""))).collect();
        assert_eq!(said, vec![told], "{changed}");
        assert_eq!((first.of("tunnel.ip_changed").len(), second.of("tunnel.ip_changed").len()), (1, usize::from(told.0 == "ok")), "{changed}");
        lab.app.delete(&path, Some(&lab.admin_token)).await;
    }
}

/// 讀 webhook 讀到一半被人改了：讀到的整個是改之前的，或整個是改之後的，不會舊的網址配新的通道（那個收件的人就會收到不是要給他的）；再讀一次就一定是新的。
/// A webhook changed while it is being read: all of what is read is from before the change or all of it from after, never the old address with the new tunnels, which would
/// send its receiver what isn't meant for them. Reading once more gives the new one for sure.
#[tokio::test]
async fn a_webhook_changed_while_it_is_read_is_still_read_whole() {
    let app = common::spawn().await;
    let nat = app.login("nat", "pw").await;
    let (nas, den) = (tunnel(&app, &nat, "nas", 41001).await, tunnel(&app, &nat, "den", 41002).await);
    let (old, new) = (("http://127.0.0.1:9/old".to_string(), vec![nas]), ("http://127.0.0.1:9/new".to_string(), vec![den]));
    let r = app.post("/api/webhooks", Some(&nat), json!({"scope": "site", "url": old.0, "events": ["tunnel.offline"], "all_tunnels": false, "tunnel_ids": old.1})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let (db, hooks) = (&app.state.db, app.state.webhooks.clone());
    let read = async || {
        let all = hooks.hooks().await;
        (all[0].row.url.clone(), all[0].tunnels.clone())
    };

    // 讀用的連線都佔著，只放一條出來，用過一次就輪到這裡：改動就發生在讀了第一樣之後。
    // Every connection for reading is taken and one is let go, which comes here once it was used: so the change happens after the first thing was read.
    let mut taken = Vec::new();
    for _ in 0..db.read.options().get_max_connections() {
        taken.push(db.read.acquire().await.unwrap());
    }
    hooks.invalidate();
    let change = async {
        let mut mine = std::pin::pin!(db.read.acquire());
        assert!(tokio::time::timeout(Duration::from_millis(50), &mut mine).await.is_err(), "none is free yet");
        taken.pop();
        let mine = mine.await.unwrap();
        for (sql, value) in [("UPDATE telepy_webhook SET url = ?", new.0.clone()), ("UPDATE telepy_webhook_tunnel SET tunnel_id = ?", den.to_string())] {
            sqlx::query(sql).bind(value).execute(&db.write).await.unwrap();
        }
        hooks.invalidate();
        drop((mine, taken));
    };
    let (meanwhile, ()) = wait::within("both", LIMIT, async { tokio::join!(read(), change) }).await;
    assert!(meanwhile == old || meanwhile == new, "{meanwhile:?}");
    assert_eq!(read().await, new);
    assert!(Arc::ptr_eq(&hooks.hooks().await, &hooks.hooks().await), "nothing changed since, so nothing is read again");
}

/// 能不能再加一個自己的 webhook，照寫進去那一刻的規則：等著寫的時候管理員調低了上限，或關掉了個人的 webhook，就不能加了。
/// Whether somebody may add another webhook of their own goes by the rules at the moment it is written: an administrator lowered the limit or turned personal ones off
/// while it waited to be written, and it isn't added.
#[tokio::test]
async fn adding_a_webhook_goes_by_the_rules_when_it_is_written() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let r = app.post("/api/site/settings", Some(&nat), json!({"notify_private_targets": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let rules = |set: &str| format!("UPDATE site_settings_sitesettings SET {set}");
    for (meanwhile, status, code) in [
        ("notify_max_webhooks = 0", StatusCode::BAD_REQUEST, "limit"),
        ("notify_user_webhooks = 0", StatusCode::FORBIDDEN, "personal_disabled"),
    ] {
        let mut writer = app.state.db.write.acquire().await.unwrap();
        sqlx::query(&rules("notify_max_webhooks = 5, notify_user_webhooks = 1")).execute(&mut *writer).await.unwrap();
        let change = async {
            wait::until("bob's to be written", LIMIT, || app.state.db.waiting_to_write() == 1).await;
            sqlx::query(&rules(meanwhile)).execute(&mut *writer).await.unwrap();
            drop(writer);
        };
        let (r, ()) = tokio::join!(app.post("/api/webhooks", Some(&bob), json!({"url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]})), change);
        assert_eq!((r.status, r.json["code"].as_str()), (status, Some(code)), "{meanwhile}: {}", r.text);
    }
    assert_eq!(app.get("/api/webhooks", Some(&bob)).await.json["mine"], json!([]));
}

#[tokio::test]
async fn events_reach_only_their_audience() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let (a_all, a_only_own, b_hook, c_hook) = (Receiver::start().await, Receiver::start().await, Receiver::start().await, Receiver::start().await);
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let db = &lab.app.state.db;
    let (k1, k2) = (lab.keygen("alice-pi-tunnel"), lab.keygen("bob-nas-tunnel"));
    let own = db::tunnels::create(db, new_tunnel(alice.id, "alice-pi", &k1)).await.unwrap();
    let shared = db::tunnels::create(db, new_tunnel(bob.id, "bob-nas", &k2)).await.unwrap();

    let ev = json!(["share.received", "share.ended"]);
    create(&lab, &alice.token, json!({"url": a_all.url, "events": ev, "format": "slack", "language": "zh-TW"})).await;
    create(&lab, &alice.token, json!({"url": a_only_own.url, "events": ev, "all_tunnels": false, "tunnel_ids": [own.id]})).await;
    create(&lab, &bob.token, json!({"url": b_hook.url, "events": ev})).await;
    create(&lab, &carol.token, json!({"url": c_hook.url, "events": ev})).await;

    // bob 分享給 alice：只有 alice 不限隧道的那個收到，用她選的語言與 Slack 格式。
    // bob shares with alice: only alice's unrestricted webhook gets it, in her language and the Slack format.
    let r = lab.app.post(&format!("/tunnels/share/{}", shared.id), Some(&bob.token), json!({"shared_with_user_id": alice.id, "permission_type": "view"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let got = a_all.wait("share.received").await.json();
    let text = got["text"].as_str().unwrap();
    assert!(text.starts_with("[Telepy] bob 把 bob-nas 分享給你（VIEW） <") && text.ends_with("/tunnels|在 Telepy 開啟>"), "{got}");
    a_only_own.quiet(&lab, "share.received").await;
    b_hook.quiet(&lab, "share.received").await;
    c_hook.quiet(&lab, "share.received").await;

    // bob 撤銷：alice 收到；bob 自己動手的不送給他。/ bob revokes: alice hears about it; bob, who did it, doesn't.
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", shared.id, alice.id), Some(&bob.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    a_all.wait("share.ended").await;
    b_hook.quiet(&lab, "share.ended").await;
    c_hook.quiet(&lab, "share.ended").await;

    // 限定的隧道刪掉後從清單拿掉。/ A deleted tunnel leaves the webhook's list.
    let id = lab.app.get("/api/webhooks", Some(&alice.token)).await.json["mine"][1]["id"].as_i64().unwrap();
    common::delete_tunnel(&lab.app.state, own.id).await;
    assert!(db::webhooks::tunnels_of(db, id).await.unwrap().is_empty());
}

/// 自己的分享沒了、群組還給的：照樣送「分享結束」，多一欄寫是哪個群組。/ Someone's own share is gone and a group still gives the
/// tunnel: "share ended" is sent as before, with one more field that names the group.
#[tokio::test]
async fn a_share_that_ends_names_the_group_that_still_gives_the_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let (alice, bob, carol) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await);
    let key = lab.keygen("alice-nas-tunnel");
    let nas = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "nas", &key)).await.unwrap().id;
    let r = lab.app.post("/api/access/share-groups", Some(&lab.admin_token), json!({"name": "ops", "members": [bob.id]})).await;
    let ops = r.json["created_id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/server/{nas}/group-shares"), Some(&alice.token), json!({"group_id": ops})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    for (who, group) in [(&bob, json!("ops")), (&carol, Value::Null)] {
        let hook = Receiver::start().await;
        create(&lab, &who.token, json!({"url": hook.url, "events": ["share.ended"]})).await;
        let r = lab.app.post(&format!("/tunnels/share/{nas}"), Some(&alice.token), json!({"shared_with_user_id": who.id})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        let r = lab.app.delete(&format!("/tunnels/unshare/{nas}/{}", who.id), Some(&alice.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let got = hook.wait("share.ended").await.json();
        assert_eq!((&got["data"]["reason"], got["data"].get("now_group")), (&json!("revoked"), Some(&group)), "{got}");
    }
}

#[tokio::test]
async fn site_webhooks_get_the_curated_events() {
    let Some(lab) = Lab::start().await else { return };
    let site = Receiver::start().await;
    let mine = Receiver::start().await;
    // 全站 webhook 可以連內網（管理員設的），不用改網站設定。/ Site webhooks may target private addresses without the setting.
    let (site_id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "url": site.url, "events": ["user.created", "user.registration_requested", "account.sign_in_failed"]})).await;
    let r = lab.app.patch(&format!("/api/webhooks/{site_id}"), Some(&lab.admin_token), json!({"events": ["share.received"]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "not a site event: {}", r.text);
    let list = lab.app.get("/api/webhooks", Some(&lab.admin_token)).await;
    assert_eq!(list.json["site"][0]["id"], site_id, "{}", list.text);
    assert!(list.json["catalog"]["site"].as_array().unwrap().iter().all(|e| e["audience"] == "site"));

    // 自己註冊（預設要核准）：先送「有人申請」，核准之後才是「新帳號」。/ A sign-up waits for approval first.
    settings(&lab, json!({"allow_registration": true, "notify_private_targets": true})).await;
    let r = lab.app.post("/api/auth/register", None, json!({"username": "dave", "password": "dave-password"})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    let got = site.wait("user.registration_requested").await.json();
    assert_eq!((got["data"]["user"].as_str(), got["data"]["via"].as_str()), (Some("dave"), Some("password")), "{got}");
    let dave = db::users::by_username(&lab.app.state.db, "dave").await.unwrap().unwrap().id;
    let r = lab.app.post(&format!("/api/user/registrations/{dave}/approve"), Some(&lab.admin_token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let got = site.wait("user.created").await.json();
    assert_eq!((got["data"]["user"].as_str(), got["data"]["via"].as_str()), (Some("dave"), Some("registration")), "{got}");

    // 登入失敗：全站收到，帳號本人訂了也收到。/ A failed sign-in reaches the site webhook and the account's own.
    let alice = lab.user("alice").await;
    create(&lab, &alice.token, json!({"url": mine.url, "events": ["account.sign_in_failed"]})).await;
    let r = lab.app.post("/api/auth/token", None, json!({"username": "alice", "password": "wrong"})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);
    let got = site.wait("account.sign_in_failed").await.json();
    assert_eq!((got["data"]["user"].as_str(), got["data"]["reason"].as_str()), (Some("alice"), Some("bad_password")), "{got}");
    assert!(got["tunnel"].is_null());
    mine.wait("account.sign_in_failed").await;

    // 全站 webhook 的變動記進 Logs。/ Site webhook changes are in the Logs.
    let logs = lab.app.get("/api/log/ssh/events?limit=50&scope=all", Some(&lab.admin_token)).await;
    assert!(logs.json.as_array().unwrap().iter().any(|e| e["event"] == "webhook"), "{}", logs.text);
}

/// 兩個管理員同一刻存同一個全站 webhook：沒送的欄位照對方剛存好的留著，誰也不會把對方改的又改回去；兩個人存的是一樣的，就只說一次。
/// Two administrators save one site-wide webhook in the same moment: a field somebody didn't send stays as the other has just saved it, so neither puts back what the
/// other changed. When both save the same, it is told once.
#[tokio::test]
async fn a_webhook_saved_by_two_at_once_keeps_what_both_changed() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let made = app.post("/api/webhooks", Some(&nat), json!({"scope": "site", "name": "ops", "url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]})).await;
    let path = format!("/api/webhooks/{}", made.json["webhook"]["id"]);
    let headers = json!([{"name": "X-Team", "value": "ops"}]);
    for (one, other, said) in [
        (json!({"name": "pager"}), json!({"delay": 300}), &["delay 60 s → 300 s", "name \"ops\" → \"pager\""][..]),
        (json!({"all_tunnels": false, "tunnel_ids": [nas]}), json!({"headers": headers}), &["headers", "only for nas"]),
        (json!({"language": "ja"}), json!({"language": "ja"}), &["language en → ja"]),
    ] {
        let writer = app.state.db.write.acquire().await.unwrap();
        let release = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            drop(writer);
        };
        let save = |body: &Value| app.patch(&path, Some(&nat), body.clone());
        let ((a, b, ()), told) = common::lines_of(&app, async { tokio::join!(save(&one), save(&other), release) }).await;
        assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK), "{} {}", a.text, b.text);
        let mut saved = app.get(&path, Some(&nat)).await.json;
        saved["tunnel_ids"] = saved["tunnels"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
        for (field, value) in [&one, &other].into_iter().flat_map(|sent| sent.as_object().unwrap()) {
            assert_eq!(&saved[field], value, "{field} of {one} and {other}: {saved}");
        }
        let mut what: Vec<&str> = told.iter().map(|(_, line)| line.rsplit_once("): ").unwrap_or_else(|| panic!("{line}")).1).collect();
        what.sort_unstable();
        assert_eq!(what, said, "{told:?}");
    }
}

/// 還差一個就到上限的人，同一刻新增兩個：只進得去一個。/ Somebody one below the limit adds two in the same moment: only one gets in.
#[tokio::test]
async fn two_webhooks_added_at_once_do_not_both_pass_the_limit() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let r = app.post("/api/site/settings", Some(&nat), json!({"notify_max_webhooks": 1, "notify_private_targets": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let writer = app.state.db.write.acquire().await.unwrap();
    let release = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        drop(writer);
    };
    let add = || app.post("/api/webhooks", Some(&bob), json!({"url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]}));
    let (one, other, ()) = tokio::join!(add(), add(), release);
    let (made, refused) = if one.status == StatusCode::CREATED { (one, other) } else { (other, one) };
    assert_eq!((made.status, refused.status, refused.json["code"].as_str()), (StatusCode::CREATED, StatusCode::BAD_REQUEST, Some("limit")), "{} {}", made.text, refused.text);
    assert_eq!(app.get("/api/webhooks", Some(&bob)).await.json["mine"].as_array().unwrap().len(), 1);
}

/// 全站的 webhook 被 Telepy 暫停了，稽核日誌有一行；自己的那一個只跟擁有者有關，擁有者收得到通知，不在這裡說。最後一次還在送的時候，管理員改了它的
/// 名字和網址：那一行說的是現在這一個，也就是被關掉的那一個。日誌寫不進去也照樣暫停：這是 Telepy 自己做的，沒有人在那裡看到錯誤；那一行就只在文字檔裡。
/// A site-wide webhook that Telepy paused leaves a line in the audit log; one's own concerns its owner alone, who is told, and isn't here. While
/// the last delivery was on its way an administrator renamed it and changed its address: the line tells it as it is now, which is what was
/// switched off. It is paused all the same when the log can't take the line, for Telepy does it by itself and nobody is there to see the error; the line is
/// then in the text file only.
#[tokio::test]
async fn a_paused_site_webhook_is_in_the_log() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    hook.status.store(500, Ordering::SeqCst);
    let (site, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "ops", "url": hook.url, "events": ["account.sign_in_failed"]})).await;
    let (own, _) = create(&lab, &lab.admin_token, json!({"name": "mine", "url": hook.url, "events": ["account.sign_in"]})).await;
    let meanwhile = format!(
        "CREATE TRIGGER meanwhile AFTER UPDATE OF failures ON telepy_webhook WHEN NEW.id = {site} AND NEW.failures >= {} \
         BEGIN UPDATE telepy_webhook SET name = 'pager', url = 'https://pager.example/k3y' WHERE id = NEW.id; END",
        telepy_server::webhooks::PAUSE_AFTER
    );
    sqlx::query(&meanwhile).execute(&lab.app.state.db.write).await.unwrap();
    let hooks = lab.app.state.webhooks.clone();
    hooks.set_retry_delays(vec![]);
    let me = db::users::by_username(&lab.app.state.db, "admin").await.unwrap().unwrap().id;
    let fail = async |paused: &[i64]| {
        for _ in 0..telepy_server::webhooks::PAUSE_AFTER {
            for kind in [Kind::AccountSignIn, Kind::AccountSignInFailed] {
                hooks.emit(Event::new(kind).to([me], None).data(json!({"user": "admin"})));
            }
        }
        for id in paused {
            wait::until_async("the failing webhooks to be paused", LIMIT, async || lab.app.get(&format!("/api/webhooks/{id}"), Some(&lab.admin_token)).await.json["enabled"] == false).await;
        }
        settled(&lab).await;
    };
    let paused = format!("Telepy itself paused the site-wide webhook \"pager\" (pager.example): {} deliveries in a row failed", telepy_server::webhooks::PAUSE_AFTER);
    let commits = Commits::watch(&lab.app).await;
    let ((), lines) = common::lines_of(&lab.app, fail(&[site, own])).await;
    let lines: Vec<_> = lines.into_iter().filter(|(kind, _)| kind == "webhook").collect();
    assert_eq!(lines, common::line("webhook", &paused));
    // 每次送出的結果也寫在那張表上，沒有行；除此之外只有兩次暫停，全站的那一次帶著它的行。/ The outcome of each delivery is written to that table too, with no line; on top there are only the two
    // pauses, and the site webhook's has its line.
    let mut told = commits.told("telepy_webhook");
    told.sort_unstable();
    let deliveries = 2 * usize::try_from(telepy_server::webhooks::PAUSE_AFTER).unwrap();
    assert_eq!(told, [vec![0; deliveries + 1], vec![1]].concat(), "paused in one commit with its line");

    // 另開一個：每個 webhook 一分鐘送得出去的次數有限，同一個不夠再失敗一輪。/ With a new one: each delivers only so often in a minute, and the same one couldn't fail as often again.
    let (night, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "night", "url": hook.url, "events": ["account.sign_in_failed"]})).await;
    sqlx::query("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&lab.app.state.db.write).await.unwrap();
    let ((), lines) = common::lines_of(&lab.app, fail(&[night])).await;
    assert_eq!(lines, []);
    let text = std::fs::read_to_string(&lab.app.state.config.ssh_logs_path).unwrap();
    assert_eq!(text.matches("Telepy itself paused the site-wide webhook \"night\" (").count(), 1, "{text}");
}

#[tokio::test]
async fn failing_webhooks_are_paused_and_can_be_turned_back_on() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    hook.status.store(500, Ordering::SeqCst);
    let alice = lab.user("alice").await;
    let (id, _) = create(&lab, &alice.token, json!({"url": hook.url, "events": ["account.sign_in"]})).await;
    let hooks = lab.app.state.webhooks.clone();
    hooks.set_retry_delays(vec![Duration::ZERO]);
    for _ in 0..telepy_server::webhooks::PAUSE_AFTER {
        hooks.emit(Event::new(Kind::AccountSignIn).to([alice.id], None).data(json!({"user": "alice"})));
    }
    let row = wait::some("the failing webhook to be paused", LIMIT, async || {
        let r = lab.app.get(&format!("/api/webhooks/{id}"), Some(&alice.token)).await;
        (r.json["enabled"] == false).then_some(r.json)
    })
    .await;
    assert_eq!(row["paused_reason"], "failing", "{row}");
    assert_eq!(row["last"]["http_status"], 500);
    assert_eq!(hook.of("account.sign_in").len() as i64, telepy_server::webhooks::PAUSE_AFTER * 2, "every delivery was retried once");
    let r = lab.app.get(&format!("/api/webhooks/{id}/deliveries"), Some(&alice.token)).await;
    assert_eq!(r.json[0]["attempts"], 2, "{}", r.text);

    // 暫停後不再送；重新打開清掉暫停。/ Nothing while paused; turning it back on clears the pause.
    hooks.emit(Event::new(Kind::AccountSignIn).to([alice.id], None));
    settled(&lab).await;
    assert_eq!(hook.of("account.sign_in").len() as i64, telepy_server::webhooks::PAUSE_AFTER * 2);
    let r = lab.app.patch(&format!("/api/webhooks/{id}"), Some(&alice.token), json!({"enabled": true})).await;
    assert_eq!((r.json["enabled"].as_bool(), r.json["paused_reason"].is_null(), r.json["failures"].as_i64()), (Some(true), true, Some(0)), "{}", r.text);
}

#[tokio::test]
async fn idle_waits_for_every_delivery_and_its_retries() {
    use futures::FutureExt;
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let (fast, held, flaky) = (Receiver::start().await, Receiver::start().await, Receiver::start().await);
    flaky.status.store(500, Ordering::SeqCst);
    let alice = lab.user("alice").await;
    for r in [&fast, &held, &flaky] {
        create(&lab, &alice.token, json!({"url": r.url, "events": ["account.sign_in"]})).await;
    }
    let hooks = lab.app.state.webhooks.clone();
    // 重試隔一秒：沒被追蹤的重試會在 idle 結束之後才到。/ A retry a second later: an untracked one would land after idle ended.
    hooks.set_retry_delays(vec![Duration::from_secs(1)]);
    // 只輪詢一次，不等：這一刻 idle 結束了沒有。/ Polled once, never awaited: has idle ended at this moment.
    let ended = || hooks.idle().now_or_never().is_some();

    // held 卡住期間它的派送一定還在跑，所以以下兩個「還沒結束」都不靠時間。
    // While held is stuck its delivery is surely in flight, so neither "not ended yet" below depends on timing.
    let stuck = held.gate.write().await;
    hooks.emit(Event::new(Kind::AccountSignIn).to([alice.id], None));
    assert!(!ended(), "idle ended before the event was even dispatched");
    wait::until("the held delivery to arrive", LIMIT, || held.arrived.load(Ordering::SeqCst) == 1).await;
    assert!(!ended(), "idle ended with a delivery in flight");
    drop(stuck);

    // 放行之後：每個都送到一次，失敗的那個連一秒後的重試共兩次。/ Released: one each, the failing one twice with its retry.
    settled(&lab).await;
    let counts = [&fast, &held, &flaky].map(|r| r.of("account.sign_in").len());
    assert_eq!(counts, [1, 1, 2], "fast, held, flaky (+1 retry)");
}

/// 推監控迴圈 n 輪（去彈跳要連兩輪）。/ Step the monitor n cycles (debounce needs two in a row).
async fn step(lab: &Lab, r: &mut runner::Runner, n: usize) {
    for _ in 0..n {
        runner::cycle(&lab.app.state, r).await.unwrap();
    }
}

#[tokio::test]
async fn status_alerts_follow_each_webhooks_delay_and_audience() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let (mine, slow, theirs, site) = (Receiver::start().await, Receiver::start().await, Receiver::start().await, Receiver::start().await);
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    create(&lab, &alice.token, json!({"url": mine.url, "delay": 0})).await;
    create(&lab, &alice.token, json!({"url": slow.url, "delay": 3600})).await;
    create(&lab, &bob.token, json!({"url": theirs.url, "delay": 0})).await;
    create(&lab, &lab.admin_token, json!({"scope": "site", "url": site.url, "delay": 0, "events": ["tunnel.offline", "tunnel.online"]})).await;
    let opted = Receiver::start().await;
    let (opted_id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "url": opted.url, "delay": 0, "events": ["tunnel.offline", "tunnel.online"]})).await;

    // 真的隧道：上線 → 斷線（offline）→ 回來（online）。/ A real tunnel: up, down (offline), back (online).
    let key = lab.keygen("dev-tunnel");
    let port = free_port();
    let t = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "dev", key: &key.public, reverse_port: port as i64, description: None },
    )
    .await
    .unwrap();
    // alice 把 dev 退出其中一個全站 webhook：狀態告警也不送給它。/ alice opts dev out of one site webhook: no status alerts there either.
    let r = lab.app.put(&format!("/api/webhooks/{opted_id}/optout"), Some(&alice.token), json!({"tunnel_ids": [t.id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sshd = lab.machine("dev", &[], false).await;
    let mut r = runner::Runner::default();
    step(&lab, &mut r, 2).await; // commit "offline" for the new tunnel
    // 裝置那端的 ssh -NR：回傳時 forward 已註冊。/ The device's ssh -NR returns once the forward is registered.
    let no_pin = ["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"].map(String::from);
    let connect = || lab.spawn_tunnel_to(&key, port, sshd.port, "dev", lab.gw_port, &no_pin);
    let mut ssh = connect().await;
    step(&lab, &mut r, 3).await;
    assert_eq!(lab.app.state.status.committed_ports().get(&(port as i64)), Some(&true), "the monitor committed dev as up");
    mine.quiet(&lab, "tunnel.online").await; // coming up for the first time is not an alert

    ssh.kill().await.unwrap();
    wait::until("dev's forward to be released", LIMIT, || !lab.app.state.status.listen_ports().contains(&port)).await;
    step(&lab, &mut r, 3).await;
    let off = mine.wait("tunnel.offline").await.json();
    assert_eq!((off["tunnel"]["id"].clone(), off["tunnel"]["name"].clone()), (json!(t.id), json!("dev")), "{off}");
    assert_eq!(off["text"], format!("[Telepy] dev is offline (port {port})"));
    site.wait("tunnel.offline").await;
    slow.quiet(&lab, "tunnel.offline").await; // its delay has not passed
    opted.quiet(&lab, "tunnel.offline").await; // alice opted dev out of it
    theirs.quiet(&lab, "tunnel.offline").await; // bob cannot see alice's tunnel

    let _ssh = connect().await;
    step(&lab, &mut r, 3).await;
    mine.wait("tunnel.online").await;
    site.wait("tunnel.online").await;
    slow.quiet(&lab, "tunnel.online").await; // never announced offline, so no online either
    assert_eq!(mine.of("tunnel.offline").len(), 1, "offline is sent once");
}

#[tokio::test]
async fn custom_headers_are_sent_and_checked() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    let alice = lab.user("alice").await;

    // Telepy 自己的 header、換行、重複都不行。/ Telepy's own headers, line breaks and duplicates are refused.
    for bad in [json!([{"name": "webhook-signature", "value": "v1,x"}]), json!([{"name": "X-A", "value": "a\r\nB: c"}]), json!([{"name": "X-A", "value": "1"}, {"name": "x-a", "value": "2"}])] {
        let r = lab.app.post("/api/webhooks", Some(&alice.token), json!({"url": hook.url, "headers": bad})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_header")), "{}", r.text);
    }
    let (id, _) = create(&lab, &alice.token, json!({"url": hook.url, "headers": [{"name": "Authorization", "value": "Bearer t0ken"}, {"name": "X-Team", "value": "ops"}]})).await;
    let r = lab.app.get(&format!("/api/webhooks/{id}"), Some(&alice.token)).await;
    assert_eq!(r.json["headers"][0], json!({"name": "Authorization", "value": "Bearer t0ken"}), "{}", r.text);
    let raw: String = sqlx::query_scalar("SELECT headers FROM telepy_webhook WHERE id = ?").bind(id).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert!(!raw.contains("t0ken"), "sealed at rest");

    lab.app.post(&format!("/api/webhooks/{id}/test"), Some(&alice.token), json!({})).await;
    let got = hook.wait("webhook.test").await;
    assert_eq!(got.headers.get("authorization").unwrap(), "Bearer t0ken");
    assert_eq!(got.headers.get("x-team").unwrap(), "ops");
    assert!(got.headers.get("webhook-signature").is_some(), "signature still there");

    // PATCH 沒帶 headers = 不變；帶空的 = 清掉。/ PATCH without headers keeps them; an empty list clears them.
    let r = lab.app.patch(&format!("/api/webhooks/{id}"), Some(&alice.token), json!({"name": "renamed"})).await;
    assert_eq!(r.json["headers"].as_array().map(Vec::len), Some(2), "{}", r.text);
    let r = lab.app.patch(&format!("/api/webhooks/{id}"), Some(&alice.token), json!({"headers": []})).await;
    assert_eq!(r.json["headers"], json!([]), "{}", r.text);
}

async fn deliveries(lab: &Lab, token: &str, id: i64) -> Value {
    lab.app.get(&format!("/api/webhooks/{id}/deliveries"), Some(token)).await.json
}

#[tokio::test]
async fn failed_deliveries_can_be_sent_again() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    hook.status.store(500, Ordering::SeqCst);
    let alice = lab.user("alice").await;
    let (id, _) = create(&lab, &alice.token, json!({"url": hook.url, "events": ["account.sign_in"]})).await;
    lab.app.state.webhooks.set_retry_delays(vec![]);
    lab.app.state.webhooks.emit(Event::new(Kind::AccountSignIn).to([alice.id], None).data(json!({"user": "alice", "method": "password", "ip": "203.0.113.9"})));
    let first = hook.wait("account.sign_in").await;
    // 紀錄先以 sending 寫入、送完才改成結果，最後才算進失敗次數：等到失敗次數記下，整筆就定了。
    // The record is written as `sending` and finished after delivery; the failure count comes last, so once it is
    // recorded the whole outcome is committed.
    wait::until_async("the failed delivery to be recorded", LIMIT, async || lab.app.get(&format!("/api/webhooks/{id}"), Some(&alice.token)).await.json["failures"] == 1).await;
    let list = deliveries(&lab, &alice.token, id).await;
    assert_eq!((list[0]["status"].as_str(), list[0]["can_redeliver"].as_bool()), (Some("failed"), Some(true)), "{list}");
    let did = list[0]["id"].as_i64().unwrap();

    // 對方修好了：重送成功，同一個 webhook-id，記成新的一筆。/ The receiver is fixed: the re-send works, same id, new record.
    hook.status.store(204, Ordering::SeqCst);
    let r = lab.app.post(&format!("/api/webhooks/{id}/deliveries/{did}/redeliver"), Some(&alice.token), json!({})).await;
    assert_eq!(r.json["ok"], true, "{}", r.text);
    let again = hook.of("account.sign_in");
    assert_eq!(again.len(), 2);
    assert_eq!(again[1].headers.get("webhook-id"), first.headers.get("webhook-id"), "same message id");
    assert_eq!(again[1].json()["data"]["ip"], "203.0.113.9");
    let list = deliveries(&lab, &alice.token, id).await;
    assert_eq!((list[0]["status"].as_str(), list[0]["redelivered_from"].as_i64()), (Some("ok"), Some(did)), "{list}");
    let r = lab.app.get(&format!("/api/webhooks/{id}"), Some(&alice.token)).await;
    assert_eq!(r.json["failures"], 0, "a successful re-send clears the failure count");

    // 測試送出不能重送；別人的 webhook 一律 404。/ Test sends can't be re-sent; someone else's webhook is a 404.
    lab.app.post(&format!("/api/webhooks/{id}/test"), Some(&alice.token), json!({})).await;
    let test_id = deliveries(&lab, &alice.token, id).await[0]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/webhooks/{id}/deliveries/{test_id}/redeliver"), Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("not_redeliverable")), "{}", r.text);
    let bob = lab.user("bob").await;
    let r = lab.app.post(&format!("/api/webhooks/{id}/deliveries/{did}/redeliver"), Some(&bob.token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // 重試還在等時重啟：那一筆停在 sending，啟動時改成失敗，還能重送。
    // A restart during retries leaves the record at `sending`; startup marks it failed and it can still be re-sent.
    let db = &lab.app.state.db;
    sqlx::query("UPDATE telepy_webhook_delivery SET status = 'sending' WHERE id = ?").bind(did).execute(&db.write).await.unwrap();
    assert_eq!(db::webhooks::fail_unfinished(db).await.unwrap(), 1);
    let row = deliveries(&lab, &alice.token, id).await.as_array().unwrap().iter().find(|d| d["id"] == did).cloned().unwrap();
    assert_eq!((row["status"].as_str(), row["can_redeliver"].as_bool()), (Some("failed"), Some(true)), "{row}");
    assert!(row["error"].as_str().unwrap().contains("restarted"), "{row}");
}

/// 不會到期的 token 90 天沒用：提醒擁有者一次；又用了之後，再久沒用才再提醒。只提醒，不撤銷。
/// A never-expiring token unused for 90 days: its owner is told once; a later use re-arms it. Never revoked.
#[tokio::test]
async fn a_never_expiring_token_unused_for_long_is_announced_once() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    let alice = lab.user("alice").await;
    create(&lab, &alice.token, json!({"url": hook.url, "events": ["token.unused"]})).await;
    let token = |name: &'static str, at: Value| {
        let (lab, web) = (&lab, alice.token.clone());
        async move {
            let r = lab.app.post("/api/auth/tokens", Some(&web), json!({"name": name, "scopes": ["tunnels:read"], "expires_at": at})).await;
            assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
            r.json["secret"].as_str().unwrap().to_string()
        }
    };
    let nightly = token("nightly", json!("never")).await;
    token("dated", json!((chrono::Utc::now() + chrono::Duration::days(900)).to_rfc3339())).await;
    let state = &lab.app.state;
    use telepy_server::webhooks::tokens::run_once;
    let now = chrono::Utc::now();

    assert_eq!(run_once(state, now + chrono::Duration::days(89)).await.unwrap(), 0, "not yet");
    assert_eq!(run_once(state, now + chrono::Duration::days(91)).await.unwrap(), 1, "only the one that never expires");
    let got = hook.wait("token.unused").await.json();
    assert_eq!((got["data"]["name"].as_str(), got["data"]["idle_days"].as_i64()), (Some("nightly"), Some(91)), "{got}");
    assert!(got["text"].as_str().unwrap().contains("never expires and has not been used for 91 days"), "{got}");
    assert_eq!(run_once(state, now + chrono::Duration::days(120)).await.unwrap(), 0, "once");

    // 還能用（沒被撤銷）；用了之後記號清掉，再 90 天沒用才再提醒。/ Still works; using it re-arms the notice.
    assert_eq!(lab.app.get("/api/auth/user/profile", Some(&nightly)).await.status, StatusCode::OK);
    let id: i64 = sqlx::query_scalar("SELECT id FROM telepy_api_token WHERE name = 'nightly'").fetch_one(&state.db.read).await.unwrap();
    db::api_tokens::touch(&state.db, id, None).await.unwrap();
    assert_eq!(run_once(state, now + chrono::Duration::days(60)).await.unwrap(), 0);
    assert_eq!(run_once(state, now + chrono::Duration::days(95)).await.unwrap(), 1);
}

#[tokio::test]
async fn ssh_key_expiry_is_announced_once_per_stage() {
    let Some(lab) = Lab::start().await else { return };
    settings(&lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    let alice = lab.user("alice").await;
    create(&lab, &alice.token, json!({"url": hook.url, "events": ["key.expiring", "key.expired"]})).await;
    let key = lab.keygen("alice-work");
    let soon = (chrono::Utc::now() + chrono::Duration::days(3)).to_rfc3339();
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "work laptop", "key": key.public, "expires_at": soon})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let key_id = r.json["id"].as_i64().unwrap();
    let state = &lab.app.state;
    use telepy_server::webhooks::keys::run_once;

    assert_eq!(run_once(state, chrono::Utc::now()).await.unwrap(), 1, "the new key is within 7 days");
    let got = hook.wait("key.expiring").await.json();
    assert_eq!((got["data"]["name"].as_str(), got["data"]["days_left"].as_i64()), (Some("work laptop"), Some(3)), "{got}");
    assert!(got["text"].as_str().unwrap().contains("expires in 3 days"), "{got}");
    assert_eq!(run_once(state, chrono::Utc::now()).await.unwrap(), 0, "once per stage");

    // 兩天後到期了。/ Two days later it has expired.
    assert_eq!(run_once(state, chrono::Utc::now() + chrono::Duration::days(3) + chrono::Duration::hours(1)).await.unwrap(), 1);
    hook.wait("key.expired").await;

    // 續期改了到期時間：重新算。/ A renewal changes the expiry and re-arms the notice.
    let later = (chrono::Utc::now() + chrono::Duration::days(5)).to_rfc3339();
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{key_id}"), Some(&alice.token), json!({"expires_at": later})).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(run_once(state, chrono::Utc::now()).await.unwrap(), 1);
    wait::until("a second key.expiring", LIMIT, || hook.of("key.expiring").len() >= 2).await;
}

#[tokio::test]
async fn site_webhooks_can_be_limited_to_any_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    let site = Receiver::start().await;
    let alice = lab.user("alice").await;
    let (k1, k2) = (lab.keygen("a-tunnel"), lab.keygen("b-tunnel"));
    let a = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "alice-a", &k1)).await.unwrap();
    let b = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "alice-b", &k2)).await.unwrap();
    let list = lab.app.get("/api/webhooks", Some(&lab.admin_token)).await;
    assert!(list.json["site_tunnels"].as_array().unwrap().iter().any(|t| t["name"] == "alice-a"), "admins see every tunnel: {}", list.text);
    assert!(lab.app.get("/api/webhooks", Some(&alice.token)).await.json["site_tunnels"].is_null());
    // 管理員的全站 webhook 可以限定在別人的隧道。/ A site-wide webhook may be limited to anyone's tunnel.
    let (id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "url": site.url, "events": ["tunnel.ip_changed"], "all_tunnels": false, "tunnel_ids": [a.id]})).await;
    let r = lab.app.get(&format!("/api/webhooks/{id}"), Some(&lab.admin_token)).await;
    assert_eq!(r.json["tunnels"], json!([{"id": a.id, "name": "alice-a"}]), "{}", r.text);
    let hooks = lab.app.state.webhooks.clone();
    for t in [&b, &a] {
        hooks.emit(Event::new(Kind::TunnelIpChanged).tunnel(t).data(json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1"})));
    }
    settled(&lab).await;
    let got = site.wait("tunnel.ip_changed").await.json();
    assert_eq!(got["tunnel"]["name"], "alice-a", "{got}");
    assert_eq!(site.of("tunnel.ip_changed").len(), 1, "alice-b is not on the list");
}

#[tokio::test]
async fn everyone_sees_a_redacted_summary_of_the_site_webhooks() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let (k1, k2, k3) = (lab.keygen("a-tunnel"), lab.keygen("b-tunnel"), lab.keygen("c-tunnel"));
    let a = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "zeta-alice", &k1)).await.unwrap();
    let a2 = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "alpha-alice", &k2)).await.unwrap();
    let b = db::tunnels::create(&lab.app.state.db, new_tunnel(bob.id, "bob-secret", &k3)).await.unwrap();
    let url = "https://hooks.slack.com/services/T000/B000/s3cretpath";
    let (picked, _) = create(
        &lab,
        &lab.admin_token,
        json!({"scope": "site", "name": "Ops channel", "url": url, "events": ["tunnel.offline", "user.created"], "all_tunnels": false,
               "tunnel_ids": [a.id, a2.id, b.id], "headers": [{"name": "Authorization", "value": "Bearer h3ader"}]}),
    )
    .await;
    let (everything, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "Everything", "url": url, "events": ["tunnel.online"]})).await;
    let (off, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "Off one", "url": url, "events": ["tunnel.online"], "enabled": false})).await;
    let (paused, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "Paused one", "url": url, "events": ["tunnel.online"]})).await;
    // 沒取名 = 名稱是網址的主機：非管理員看不到。/ Left unnamed = named after the URL's host: hidden from non-admins.
    let (unnamed, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "url": "https://alerts.corp.internal.example/hook", "events": ["tunnel.online"]})).await;
    sqlx::query("UPDATE telepy_webhook SET enabled = 0, paused_reason = 'failing' WHERE id = ?").bind(paused).execute(&lab.app.state.db.write).await.unwrap();
    lab.app.state.webhooks.invalidate();
    let secret = lab.app.get(&format!("/api/webhooks/{picked}/secret"), Some(&lab.admin_token)).await.json["secret"].as_str().unwrap().to_string();

    let list = lab.app.get("/api/webhooks", Some(&alice.token)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    assert!(list.json["site"].is_null(), "still no full site list for non-admins");
    let summary = list.json["site_summary"].as_array().unwrap();
    let ids: Vec<i64> = summary.iter().map(|s| s["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![picked, everything, paused, unnamed], "the disabled one is hidden from non-admins: {}", list.text);
    assert!(summary[3]["name"].is_null(), "{}", list.text);
    let first = &summary[0];
    assert_eq!(first["name"], "Ops channel");
    assert_eq!(first["service"], "slack");
    assert_eq!(first["events"], json!(["tunnel.offline", "user.created"]));
    assert_eq!(first["all_tunnels"], false);
    assert_eq!(first["tunnels"], json!([{"id": a2.id, "name": "alpha-alice"}, {"id": a.id, "name": "zeta-alice"}]), "only alice's, by name");
    assert_eq!(first["hidden_tunnels"], 1);
    assert_eq!((first["enabled"].as_bool(), first["paused"].as_bool()), (Some(true), Some(false)));
    assert_eq!(summary[1]["all_tunnels"], true);
    assert_eq!(summary[1]["tunnels"], json!([]));
    assert_eq!((summary[2]["enabled"].as_bool(), summary[2]["paused"].as_bool()), (Some(false), Some(true)), "paused ones stay listed");
    for leak in ["s3cretpath", "hooks.slack.com", "h3ader", "Authorization", secret.as_str(), "bob-secret", "created_by", "corp.internal"] {
        assert!(!list.text.contains(leak), "{leak} leaked: {}", list.text);
    }

    // 管理員：全部（含關掉的），隧道全看得到。/ Admins: every one (disabled included), every tunnel visible.
    let admin = lab.app.get("/api/webhooks", Some(&lab.admin_token)).await;
    let summary = admin.json["site_summary"].as_array().unwrap();
    assert_eq!(summary.iter().map(|s| s["id"].as_i64().unwrap()).collect::<Vec<_>>(), vec![picked, everything, off, paused, unnamed], "{}", admin.text);
    assert_eq!(summary[4]["name"], "alerts.corp.internal.example", "admins see the name they saved");
    assert_eq!(summary[0]["tunnels"].as_array().unwrap().len(), 3);
    assert_eq!(summary[0]["hidden_tunnels"], 0);
    assert_eq!((summary[2]["enabled"].as_bool(), summary[2]["paused"].as_bool()), (Some(false), Some(false)));
}

#[tokio::test]
async fn tunnel_managers_can_opt_their_tunnels_out_of_default_site_webhooks() {
    let Some(lab) = Lab::start().await else { return };
    let (soft, hard) = (Receiver::start().await, Receiver::start().await);
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let (k1, k2) = (lab.keygen("box-tunnel"), lab.keygen("lab-tunnel"));
    let a = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "box", &k1)).await.unwrap();
    let b = db::tunnels::create(&lab.app.state.db, new_tunnel(alice.id, "lab", &k2)).await.unwrap();
    // bob = ADMIN on lab, carol = VIEW on box. / bob is an ADMIN sharee of lab, carol a VIEW sharee of box.
    common::share(&lab.app.state, b.id, alice.id, bob.id, Permission::Admin, &[]).await;
    common::share(&lab.app.state, a.id, alice.id, carol.id, Permission::View, &[]).await;

    let ev = ["tunnel.ip_changed"];
    let (soft_id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "Ops", "url": soft.url, "events": ev})).await;
    let (hard_id, _) = create(&lab, &lab.admin_token, json!({"scope": "site", "name": "Audit", "url": hard.url, "events": ev, "mode": "enforced"})).await;
    let r = lab.app.get(&format!("/api/webhooks/{soft_id}"), Some(&lab.admin_token)).await;
    assert_eq!(r.json["mode"], "default", "default unless chosen: {}", r.text);
    let r = lab.app.patch(&format!("/api/webhooks/{soft_id}"), Some(&lab.admin_token), json!({"mode": "strict"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    settings(&lab, json!({"notify_private_targets": true})).await;
    let personal = Receiver::start().await;
    let (mine_id, _) = create(&lab, &alice.token, json!({"url": personal.url, "events": ev})).await;

    // 誰能退：owner 可以；VIEW 分享對象、強制的、個人的都不行。/ Who may opt out: the owner yes; VIEW sharees, enforced, personal no.
    let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&alice.token), json!({"tunnel_ids": [a.id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["mode"], "default");
    assert_eq!(r.json["my_optout"], json!([a.id]));
    assert_eq!(r.json["managed"], json!([{"id": a.id, "name": "box", "opted_out": true, "by": ["alice"], "mine": true}, {"id": b.id, "name": "lab", "opted_out": false, "by": [], "mine": false}]), "{}", r.text);
    let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&carol.token), json!({"tunnel_ids": [a.id]})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_manager")), "{}", r.text);
    assert!(r.json["tunnel_ids"].is_array());
    // 先說的是哪一個 webhook（個人的沒有退出這回事），內容寫得對不對在後面。/ Which webhook it is comes first (a personal one has no opt-outs), whether the body is any good after it.
    for body in [json!({"tunnel_ids": [a.id]}), json!({"tunnel_ids": "all"})] {
        for (id, want) in [(hard_id, (StatusCode::BAD_REQUEST, Some("enforced"))), (mine_id, (StatusCode::NOT_FOUND, None)), (9999, (StatusCode::NOT_FOUND, None))] {
            let r = lab.app.put(&format!("/api/webhooks/{id}/optout"), Some(&alice.token), body.clone()).await;
            assert_eq!((r.status, r.json["code"].as_str()), want, "{id} {body}: {}", r.text);
        }
    }
    let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&alice.token), json!({"tunnel_ids": "all"})).await;
    assert_eq!((r.status, r.json["tunnel_ids"].is_array()), (StatusCode::BAD_REQUEST, true), "{}", r.text);

    let ip = |t: &db::tunnels::Tunnel| Event::new(Kind::TunnelIpChanged).tunnel(t).data(json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1"}));
    let hooks = lab.app.state.webhooks.clone();
    let names = |r: &Receiver| -> Vec<String> {
        let mut v: Vec<String> = r.of("tunnel.ip_changed").iter().filter(|g| g.json()["tunnel"].is_object()).map(|g| g.json()["tunnel"]["name"].as_str().unwrap_or("").to_string()).collect();
        v.sort();
        v
    };
    // 每個 webhook 各在自己的背景工作裡送（被退出的那則什麼都不記）：等派送全部跑完，再看每個收件端的完整內容，
    // 少送、多送、重複都在這裡抓到。
    // Each webhook is sent from its own background task (a delivery skipped for an opt-out leaves no trace): wait
    // until all dispatch has finished, then check each receiver's full contents — missing, extra and duplicate alike.
    hooks.emit(ip(&a));
    hooks.emit(ip(&b));
    settled(&lab).await;
    assert_eq!(names(&hard), vec!["box", "lab"], "enforced ignores opt-outs");
    assert_eq!(names(&soft), vec!["lab"], "box is opted out of Ops");

    // ADMIN 分享對象可以退，失去 ADMIN 就不算了。/ An ADMIN sharee may opt out; losing ADMIN ends it.
    let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&bob.token), json!({"tunnel_ids": [b.id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    soft.got.lock().unwrap().clear();
    hard.got.lock().unwrap().clear();
    hooks.emit(ip(&b));
    settled(&lab).await;
    assert_eq!(names(&hard), vec!["lab"], "the enforced Audit got it");
    assert!(names(&soft).is_empty(), "bob opted lab out");

    // 「管理」的期限過了、還沒有人收掉，就已經不是「管理」：他的退出不算，也不能再退。/ ADMIN whose time is up is none any more, even before it is taken back: the opt-out doesn't count, and there can be no new one.
    let until = async |end: Option<&str>| {
        sqlx::query("UPDATE tunnels_tunnelsharing SET expires_at = ? WHERE shared_with_id = ?").bind(end).bind(bob.id).execute(&lab.app.state.db.write).await.unwrap();
    };
    let path = format!("/api/webhooks/{soft_id}/optout");
    until(Some("2020-01-01 00:00:00.000000")).await;
    hooks.emit(ip(&b));
    settled(&lab).await;
    assert_eq!(names(&soft), vec!["lab"], "bob's share has run out");
    assert_eq!(lab.app.delete(&path, Some(&bob.token)).await.status, StatusCode::NO_CONTENT);
    let r = lab.app.put(&path, Some(&bob.token), json!({"tunnel_ids": [b.id]})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_manager")), "{}", r.text);
    until(None).await;
    let r = lab.app.put(&path, Some(&bob.token), json!({"tunnel_ids": [b.id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    common::only_view(&lab.app.state, b.id, alice.id, bob.id).await;
    soft.got.lock().unwrap().clear();
    hooks.emit(ip(&b));
    settled(&lab).await;
    assert_eq!(names(&soft), vec!["lab"], "bob is no longer ADMIN: his opt-out stopped counting");

    // 那筆不算數的退出不擋 bob 之後的儲存：舊畫面把它送回來不被拒絕，沒送也不會被刪；新的退出還是要他管得到。
    // The opt-out that stopped counting doesn't block bob's later saves: an old screen sending it back is not refused,
    // leaving it out doesn't delete it, and a new opt-out still needs a tunnel he manages.
    for ids in [json!([b.id]), json!([])] {
        let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&bob.token), json!({"tunnel_ids": ids})).await;
        assert_eq!((r.status, r.json["my_optout"].clone()), (StatusCode::OK, json!([b.id])), "{}", r.text);
    }
    let r = lab.app.put(&format!("/api/webhooks/{soft_id}/optout"), Some(&bob.token), json!({"tunnel_ids": [a.id]})).await;
    assert_eq!((r.status, r.json["code"].clone()), (StatusCode::BAD_REQUEST, json!("not_manager")), "{}", r.text);

    // 管理員看得到誰退了哪條（失效的標出來）；Logs 有紀錄。/ Admins see who opted what out; the Logs have it.
    let admin = lab.app.get("/api/webhooks", Some(&lab.admin_token)).await;
    let site = admin.json["site"].as_array().unwrap().iter().find(|w| w["id"] == soft_id).unwrap().clone();
    let optouts = site["optouts"].as_array().unwrap();
    assert_eq!(optouts.len(), 2, "{site}");
    assert!(optouts.iter().any(|o| o["tunnel_name"] == "box" && o["by"] == "alice" && o["active"] == true), "{site}");
    assert!(optouts.iter().any(|o| o["tunnel_name"] == "lab" && o["by"] == "bob" && o["active"] == false), "{site}");
    let logs = lab.app.get(&format!("/api/log/ssh/events?limit=50&tunnel_id={}", a.id), Some(&alice.token)).await;
    assert!(logs.json.as_array().unwrap().iter().any(|e| e["event"] == "webhook_optout" && e["message"].as_str().unwrap_or("").contains("alice opted box out of the site webhook \"Ops\"")), "{}", logs.text);

    // 改成強制：退出都不算；清掉自己的退出。/ Switched to enforced: opt-outs stop counting; clearing my own.
    let r = lab.app.patch(&format!("/api/webhooks/{soft_id}"), Some(&lab.admin_token), json!({"mode": "enforced"})).await;
    assert_eq!(r.json["mode"], "enforced", "{}", r.text);
    soft.got.lock().unwrap().clear();
    hooks.emit(ip(&a));
    settled(&lab).await;
    assert_eq!(names(&soft), vec!["box"], "enforced now");
    let r = lab.app.delete(&format!("/api/webhooks/{soft_id}/optout"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_webhook_optout WHERE user_id = ?").bind(alice.id).fetch_one(&lab.app.state.db.read).await.unwrap();
    assert_eq!(n, 0);
    // 刪了 webhook，退出也跟著刪。/ Deleting the webhook deletes its opt-outs.
    lab.app.delete(&format!("/api/webhooks/{soft_id}"), Some(&lab.admin_token)).await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_webhook_optout").fetch_one(&lab.app.state.db.read).await.unwrap();
    assert_eq!(n, 0);
}
