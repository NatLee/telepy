//! 從網頁以外分享：個人 API token 或 `telepy login`，手上要有 `tunnels:share`。
//! Sharing from outside the web: a personal API token or a `telepy login` sign-in that holds `tunnels:share`.
use crate::common;
use crate::webhooks::{create, settings, settled, Receiver};
use crate::who_gets_what::{account, asking, cells, decide, tunnel, with, Call, Inbox, Scene, WHO_HAS_WHAT};

use std::collections::{BTreeMap, BTreeSet};

use axum::http::{Method, StatusCode};
use common::lab::LabUser;
use serde_json::{json, Value};
use telepy_server::db;
use telepy_server::permissions::Permission::{Admin, Edit, View};

const LOOPBACK: &str = "http://127.0.0.1:33418/callback";

impl Scene {
    /// alice 的個人 API token，叫 ci；`only` = 只限這些通道。/ alice's personal API token, called ci; `only` = limited to these tunnels.
    async fn token(&self, scopes: &[&str], only: Option<&[i64]>) -> String {
        let r = self.lab.app.post("/api/auth/tokens", Some(&self.alice.token), json!({ "name": "ci", "scopes": scopes, "confirm": scopes, "tunnel_ids": only, "expires_at": "never" })).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["secret"].as_str().unwrap().to_string()
    }

    /// alice 核可了一個拿著 `tunnels:share` 的登入。/ A sign-in alice approved, holding `tunnels:share`.
    async fn signed_in(&self, app: &str, redirect: &str) -> String {
        crate::cli_admin::oauth_sign_in_with(&self.lab.app, &self.alice.token, app, redirect, &["tunnels:share"]).await
    }

    fn view(&self, tunnel: i64, with: &LabUser) -> Call {
        (Method::POST, format!("/tunnels/share/{tunnel}"), json!({ "shared_with_user_id": with.id, "permission_type": "view" }))
    }

    /// nas 的名單說它是照哪一份狀況寫的。/ Which state the list of nas says it was written from.
    async fn state(&self, token: &str) -> Value {
        let r = self.lab.app.get(&format!("/tunnels/shared-users/{}", self.nas), Some(token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.json["state"].clone()
    }

    /// 在 nas 上建一把通道 token；回編號與秘密。/ Makes a tunnel token on nas: its id and secret.
    pub(crate) async fn tunnel_token(&self, by: &LabUser, name: &str) -> (i64, String) {
        let body = json!({ "name": name, "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" });
        let r = self.lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", self.nas), Some(&by.token), body).await;
        (r.json["token"]["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text)), r.json["secret"].as_str().unwrap().to_string())
    }

    /// nas 上還有效的通道 token：名字 → 誰負責。/ The live tunnel tokens of nas: the name → who answers for it.
    async fn tunnel_tokens(&self) -> Value {
        let r = self.lab.app.get(&format!("/api/reverse/server/{}/machine-tokens", self.nas), Some(&self.alice.token)).await;
        let live = r.json["tokens"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().filter(|k| k["revoked_at"].is_null());
        live.map(|k| (k["name"].as_str().unwrap().to_string(), k["created_by"]["username"].clone())).collect()
    }

    /// nas 上每個人有什麼，照名單（`shared-users`）說的；經由哪個群組看編號，名字可能剛好在改。
    /// What everyone has on nas, as the list (`shared-users`) says it; which group it comes through goes by the number, for its name may be what is being changed.
    async fn list(&self) -> BTreeMap<String, Value> {
        let r = self.lab.app.get(&format!("/tunnels/shared-users/{}", self.nas), Some(&self.alice.token)).await;
        let has = |u: &Value| {
            let every = u["permission_type"] == "admin";
            let accounts: Vec<&Value> = u["allowed_target_usernames"].as_array().unwrap().iter().filter(|_| !every).map(|a| &a["username"]).collect();
            json!({ "permission_type": u["permission_type"], "every_account": every, "accounts": accounts, "expires_at": u["expires_at"], "group_id": u["via_group"]["group_id"] })
        };
        r.json["users"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().map(|u| (u["username"].as_str().unwrap().to_string(), has(u))).collect()
    }

    /// 先問，再照看到的做：問的時候一格都沒寫，做完之後名單上的差別就是剛才說的那些。回剛才說的。
    /// Asks first, then does what was shown: asking writes not one cell, and afterwards the list differs by exactly what was said.
    /// Returns what was said.
    async fn ask_then_do(&self, token: &str, call: Call) -> Value {
        let tables = [&WHO_HAS_WHAT[..], &["telepy_gateway_event"]].concat();
        let (written, before) = (cells(&self.lab.app.state.db, &tables).await, self.list().await);
        let r = self.send(token, None, asking(&call)).await;
        assert_eq!((r.status, &r.json["dry_run"], &r.json["refused"]), (StatusCode::OK, &json!(true), &Value::Null), "{call:?}: {}", r.text);
        assert_eq!(cells(&self.lab.app.state.db, &tables).await, written, "{call:?}: asking writes nothing");
        let told = r.json;
        // 群組叫現在的名字，正要改名的也是。/ A group is called what it is called now, also one that is about to be renamed.
        let groups = sqlx::query_as("SELECT id, COALESCE(display_name, name) FROM telepy_user_group").fetch_all(&self.lab.app.state.db.read).await.unwrap();
        let called: BTreeMap<i64, String> = groups.into_iter().collect();
        for side in told["changes"].as_array().unwrap().iter().flat_map(|c| [&c["before"], &c["after"]]) {
            assert_eq!(side["group"].as_str(), side["group_id"].as_i64().map(|id| called[&id].as_str()), "{call:?}: {told}");
        }

        let r = self.send(token, None, with(&call, &format!("seen={}", told["seen"].as_str().unwrap()))).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        let after = self.list().await;
        let has = |list: &BTreeMap<String, Value>, who: &String| list.get(who).cloned().unwrap_or_default();
        let people: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        let differs = |(_, (was, is)): &(String, (Value, Value))| was != is;
        let changed: BTreeMap<String, (Value, Value)> = people.into_iter().map(|who| (who.clone(), (has(&before, who), has(&after, who)))).filter(differs).collect();
        // 名單上沒有的（群組叫什麼、是誰的）不比。/ What the list doesn't have (what the group is called and whose it is) is left out.
        let side = |v: &Value| v.as_object().map_or(Value::Null, |v| v.iter().filter(|(key, _)| !["group", "personal", "owner"].contains(&key.as_str())).map(|(key, v)| (key.clone(), v.clone())).collect());
        let people = told["changes"].as_array().unwrap().iter().filter_map(|c| Some((c["person"]["username"].as_str()?.to_string(), (side(&c["before"]), side(&c["after"])))));
        assert_eq!(people.filter(differs).collect::<BTreeMap<_, _>>(), changed, "{call:?}: {told}");
        told
    }
}

/// 清單上有誰：名字（群組寫成 group:…），和改動說的是不是他們。/ Who is on a list: the name (a group as group:…) and whether the change named them.
fn reached(told: &Value) -> Vec<(String, bool)> {
    let who = |c: &Value| c["person"]["username"].as_str().map_or_else(|| format!("group:{}", c["group"]["name"].as_str().unwrap()), str::to_string);
    told["changes"].as_array().unwrap_or_else(|| panic!("{told}")).iter().map(|c| (who(c), c["named"] == true)).collect()
}

#[tokio::test]
async fn who_may_share_over_rest() {
    let Some(s) = Scene::start().await else { return };
    let r = s.lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", s.nas), Some(&s.alice.token), json!({ "name": "box", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let machine = r.json["secret"].as_str().unwrap().to_string();
    // 用代碼登入的現在要不到分享；之前核准過、還帶著它的，也不能用。/ A sign-in with a code can't ask for sharing now; one approved earlier that still carries it can't use it.
    let with_a_code = s.signed_in("telepy CLI (server-7)", LOOPBACK).await;
    let marked = sqlx::query("UPDATE telepy_oauth_client SET device = 1, redirect_uris = '[]' WHERE client_name = 'telepy CLI (server-7)'").execute(&s.lab.app.state.db.write).await.unwrap();
    assert_eq!(marked.rows_affected(), 1);
    let cases = [
        ("a token that manages tunnels", s.token(&["tunnels:read", "tunnels:manage"], None).await, Err("token_scope")),
        ("a tunnel token", machine, Err("token_scope")),
        ("another app", s.signed_in("notes", "https://notes.example/cb").await, Err("token_route")),
        ("an app that calls itself the CLI", s.signed_in("telepy command line", LOOPBACK).await, Err("token_route")),
        ("a token that shares", s.token(&["tunnels:share"], None).await, Ok("alice via API token \"ci\" shared \"nas\" with bob: view, no accounts, no end")),
        ("telepy login", s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, Ok("alice via telepy CLI (natlee-mbp, sign-in 4) shared \"nas\" with bob: view, no accounts, no end")),
        ("telepy login with a code", with_a_code, Err("token_scope")),
    ];
    for (what, secret, want) in cases {
        let r = s.send(&secret, None, s.view(s.nas, &s.bob)).await;
        match want {
            Err(code) => {
                assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some(code)), "{what}: {}", r.text);
                assert!(code != "token_scope" || r.json["scope"] == "tunnels:share", "{what}: says which one is missing: {}", r.text);
                assert_eq!(s.row(&s.bob).await, None, "{what}");
            }
            Ok(line) => {
                assert_eq!(r.status, StatusCode::CREATED, "{what}: {}", r.text);
                assert_eq!(s.log(&["share"]).await.pop().as_deref(), Some(line), "{what}");
                s.change(&s.alice, s.end(&s.bob)).await.unwrap();
            }
        }
    }
}

#[tokio::test]
async fn a_tunnel_outside_the_token_does_not_exist() {
    let Some(s) = Scene::start().await else { return };
    let web = tunnel(&s.lab, &s.alice, "web-01").await;
    let root = account(&s.lab, &s.alice, web, "root").await;
    let r = s.send(&s.alice.token, None, s.view(web, &s.bob)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let r = s.lab.app.post(&format!("/api/reverse/server/{web}/access-requests"), Some(&s.bob.token), json!({ "account_ids": [root], "duration_secs": 3600 })).await;
    let request = r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let status = async || db::access_requests::get(&s.lab.app.state.db, request).await.unwrap().unwrap().status;

    // 只限 nas 的 token：web-01 上的申請對它來說不存在，跟一個從來沒有的編號一樣。
    // A token limited to nas: a request on web-01 does not exist for it, just like a number that never was.
    let (only_nas, all) = (s.token(&["tunnels:share"], Some(&[s.nas])).await, s.token(&["tunnels:share"], None).await);
    for answer in ["approve", "deny"] {
        let (there, never) = (s.send(&only_nas, None, decide(request, answer)).await, s.send(&only_nas, None, decide(request + 1000, answer)).await);
        assert_eq!((there.status, &there.json), (StatusCode::NOT_FOUND, &never.json), "{answer}: {}", there.text);
        assert_eq!(status().await, "pending", "{answer}");
    }
    for (method, path) in [(Method::POST, format!("/tunnels/share/{web}")), (Method::GET, format!("/tunnels/shared-users/{web}")), (Method::GET, format!("/api/reverse/server/{web}/access-requests"))] {
        let r = s.send(&only_nas, None, (method, path.clone(), Value::Null)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}: {}", r.text);
    }
    // 自己的群組不屬於哪一條通道：只有沒限制的 token 能動。/ A group of one's own belongs to no tunnel: only a token without a limit.
    let r = s.send(&only_nas, None, (Method::GET, "/api/user/groups".into(), Value::Null)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_tunnels")), "{}", r.text);
    let r = s.send(&all, None, decide(request, "approve")).await;
    assert_eq!((r.status, status().await.as_str()), (StatusCode::OK, "approved"), "{}", r.text);
}

#[tokio::test]
async fn renaming_an_account_somebody_has_takes_sharing() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi])).await.unwrap();
    let rename = |id: i64, to: &str| (Method::PATCH, format!("/api/reverse/server/usernames/{id}"), json!({ "username": to }));
    let (manages, both) = (s.token(&["tunnels:manage"], None).await, s.token(&["tunnels:manage", "tunnels:share"], None).await);
    // bob 有 pi：改了名，bob 進得去的帳號就不同了。/ bob has pi: once renamed, bob gets into another account.
    let r = s.send(&manages, None, rename(s.pi, "ubuntu")).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["scope"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope"), Some("tunnels:share")), "{}", r.text);
    for (secret, id, to) in [(&manages, s.root, "admin"), (&both, s.pi, "ubuntu")] {
        let r = s.send(secret, None, rename(id, to)).await;
        assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some(to)), "{}", r.text);
    }
}

/// 每一條改分享、申請和自己群組的路由，都可以先問：回答的就是真的做了之後的樣子，而且問的時候什麼都沒寫。
/// Every route for sharing, requests and one's own groups can be asked first: the answer is what doing it comes to, and asking writes nothing.
#[tokio::test]
async fn asking_first_writes_nothing_and_says_what_doing_it_does() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave, erin, frank) = (s.admin(), s.lab.user("dave").await, s.lab.user("erin").await, s.lab.user("frank").await);
    let cli = s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await;
    let named = |who: &[(&str, bool)]| who.iter().map(|(who, named)| (who.to_string(), *named)).collect::<Vec<_>>();
    let to_group = |group: i64| (Method::POST, s.group_shares(), json!({ "group_id": group, "permission_type": "view", "allowed_target_username_ids": [s.pi] }));

    // 一個人的分享：給、一樣一樣改、一次改完、收回。/ One person's share: given, changed bit by bit and in one go, taken back.
    let at_once = (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.bob.id), json!({ "permission_type": "admin", "expires_at": "2099-01-01" }));
    for call in s.gives(&s.bob).into_iter().chain([at_once]).chain(s.takes(&s.bob)) {
        let told = s.ask_then_do(&cli, call.clone()).await;
        assert!(reached(&told).iter().all(|who| *who == ("bob".into(), true)), "{call:?}: {told}");
    }

    // carol 是「管理」，erin 在 carol 的群組 night 裡；bob 和 dave 在管理員維護的 ops 裡。
    // carol holds ADMIN and erin is in carol's group night; bob and dave are in ops, which the admins keep.
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let (night, ops) = (s.own_group(&s.carol, "night", &[&erin]).await, s.group("ops", &[&s.bob, &dave]).await);
    assert_eq!(reached(&s.ask_then_do(&s.carol.token, to_group(night)).await), named(&[("erin", true), ("group:night", true)]));
    s.ask_then_do(&cli, to_group(ops)).await;
    let more = (Method::PATCH, format!("{}/{}", s.group_shares(), s.share_of(ops).await), json!({ "permission_type": "edit" }));
    assert_eq!(reached(&s.ask_then_do(&cli, more).await), named(&[("bob", true), ("dave", true), ("group:ops", true)]));
    let asked = s.asks(&dave, json!({ "account_ids": [s.root], "duration_secs": 3600 })).await;
    let told = s.ask_then_do(&cli, decide(asked, "approve")).await;
    assert_eq!((reached(&told), told["changes"][0]["until"].is_string()), (named(&[("dave", true)]), true), "for an hour: {told}");

    // 自己的群組：剛建的還沒分享到哪裡，沒有人會變；分享給它的時候，沒有人在裡面也說得出它拿到什麼；只改名字，沒有人會變。
    // One's own group: a new one is shared nowhere yet, so nobody changes; sharing with it says what it gets even with nobody in it; a new name changes nobody.
    let new = (Method::POST, "/api/user/groups".to_string(), json!({ "name": "late", "members": [frank.id] }));
    assert_eq!(reached(&s.ask_then_do(&cli, new).await), vec![]);
    let day = s.own_group(&s.alice, "day", &[]).await;
    assert_eq!(reached(&s.ask_then_do(&cli, to_group(day)).await), named(&[("group:day", true)]));
    let own = format!("/api/user/groups/{day}");
    for (token, call, who) in [
        (&cli, (Method::POST, format!("{own}/members"), json!({ "add": [frank.id] })), named(&[("frank", true)])),
        (&frank.token, (Method::DELETE, format!("{own}/membership"), Value::Null), named(&[("frank", true)])),
        (&cli, (Method::PATCH, own.clone(), json!({ "description": "by day", "members": [frank.id] })), named(&[("frank", true)])),
        (&cli, (Method::PATCH, own.clone(), json!({ "name": "daytime" })), vec![]),
        (&cli, (Method::DELETE, own, Value::Null), named(&[("frank", true), ("group:daytime", true)])),
    ] {
        assert_eq!(reached(&s.ask_then_do(token, call.clone()).await), who, "{call:?}");
    }

    // 收回 carol 的：erin 跟著沒有了，carol 建的通道 token 也會失效；留下的不算另一份清單。
    // Taking carol's away: erin loses it too, and the tunnel token carol made ends. Keeping it does not make it another list.
    let (id, secret) = s.tunnel_token(&s.carol, "box").await;
    let ends = |keep: bool| json!([{ "id": id, "name": "box", "made_by": "carol", "tunnel_id": s.nas, "keep": keep }]);
    let first = s.send(&cli, None, asking(&s.unshare(&s.carol, ""))).await;
    assert_eq!((reached(&first.json), &first.json["tokens"]), (named(&[("carol", true), ("erin", false)]), &ends(false)), "{}", first.text);
    let kept = s.ask_then_do(&cli, s.unshare(&s.carol, &format!("?keep_machine_tokens={id}"))).await;
    assert_eq!((&kept["tokens"], &kept["seen"]), (&ends(true), &first.json["seen"]));
    assert_eq!(s.lab.app.get("/api/reverse/server/dashboard", Some(&secret)).await.status, StatusCode::OK, "kept, so it still works");

    // 帳號改名、刪除：拿著它的人都會變，但沒有人被點名。管理員維護的群組也一樣可以先問。
    // An account renamed or deleted: everyone who has it changes, and nobody was named. Groups the admins keep can be asked about as well.
    let (account, kept) = (|id: i64| format!("/api/reverse/server/usernames/{id}"), format!("/api/access/share-groups/{ops}"));
    for (token, call, who) in [
        (&s.alice.token, (Method::PATCH, account(s.pi), json!({ "username": "ubuntu" })), named(&[("bob", false), ("dave", false), ("group:night", false), ("group:ops", false)])),
        (&s.alice.token, (Method::PATCH, account(s.pi), json!({})), vec![]),
        (&s.alice.token, (Method::DELETE, account(s.root), Value::Null), named(&[("dave", false)])),
        (&admin.token, (Method::POST, format!("{kept}/members"), json!({ "add": [frank.id], "remove": [dave.id] })), named(&[("dave", true), ("frank", true)])),
        (&admin.token, (Method::PATCH, kept.clone(), json!({ "members": [s.bob.id] })), named(&[("frank", true)])),
        (&admin.token, (Method::PATCH, kept.clone(), json!({ "description": "nights" })), vec![]),
        // 名稱和成員一起改：看到的跟做出來的是同一份。/ Its name and its members in one go: what was shown is what is done.
        (&admin.token, (Method::PATCH, kept.clone(), json!({ "name": "days", "members": [s.bob.id, frank.id] })), named(&[("frank", true)])),
        (&admin.token, (Method::DELETE, kept, Value::Null), named(&[("bob", true), ("frank", true), ("group:days", true)])),
    ] {
        assert_eq!(reached(&s.ask_then_do(token, call.clone()).await), who, "{call:?}");
    }

    // token 的呼叫紀錄看得出那一次只是問。/ The record of what a token called tells an ask from the real thing.
    s.lab.app.state.api_calls.flush().await;
    let routes: Vec<String> = sqlx::query_scalar("SELECT DISTINCT route FROM telepy_api_call WHERE route LIKE '/tunnels/share/{id}%' ORDER BY route").fetch_all(&s.lab.app.state.db.read).await.unwrap();
    let (one, person) = ("/tunnels/share/{id}", "/tunnels/share/{id}/{uid}");
    let parts = ["", "/allowed-usernames", "/expiry"].map(|part| format!("{person}{part}"));
    let mut want: Vec<String> = [one.to_string()].into_iter().chain(parts).flat_map(|route| [route.clone(), format!("{route}?dry_run=true")]).collect();
    want.sort();
    assert_eq!(routes, want);
}

/// 問了卻連問都被拒絕的，也只是問：通道的紀錄裡沒有它，呼叫紀錄看得出來。
/// An ask that is refused outright is still only an ask: the tunnel's log has nothing of it, and the call log tells it apart.
#[tokio::test]
async fn an_ask_that_is_refused_is_still_only_an_ask() {
    let Some(s) = Scene::start().await else { return };
    let cli = s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await;
    // bob 沒有分享可以改。/ There is no share of bob's to change.
    let change = (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.bob.id), json!({ "permission_type": "edit" }));
    let mut logged = Vec::new();
    for call in [asking(&change), change] {
        let r = s.send(&cli, None, call.clone()).await;
        assert!(r.status.is_client_error(), "{call:?}: {}", r.text);
        logged.push(s.log(&["token_call"]).await.len());
    }
    assert_eq!(logged, [0, 1]);
    s.lab.app.state.api_calls.flush().await;
    let routes: Vec<String> = sqlx::query_scalar("SELECT route FROM telepy_api_call WHERE method = 'PATCH' ORDER BY id").fetch_all(&s.lab.app.state.db.read).await.unwrap();
    assert_eq!(routes, ["/tunnels/share/{id}/{uid}?dry_run=true", "/tunnels/share/{id}/{uid}"]);
}

#[tokio::test]
async fn what_was_shown_is_what_is_done() {
    let Some(s) = Scene::start().await else { return };
    let (erin, frank) = (s.lab.user("erin").await, s.lab.user("frank").await);
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let night = s.own_group(&s.carol, "night", &[&erin]).await;
    let r = s.lab.app.post(&s.group_shares(), Some(&s.carol.token), json!({ "group_id": night, "permission_type": "view", "allowed_target_username_ids": [s.pi] })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    let (cli, rm) = (s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, s.unshare(&s.carol, ""));
    let shown = s.send(&cli, None, asking(&rm)).await.json;
    // 看完之後，carol 又讓 frank 進了 night。/ After it was shown, carol let frank into night.
    let r = s.lab.app.post(&format!("/api/user/groups/{night}/members"), Some(&s.carol.token), json!({ "add": [frank.id] })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let before = (s.shares().await, s.log(&["share"]).await);
    let seen = |told: &Value| with(&rm, &format!("seen={}", told["seen"].as_str().unwrap()));
    let r = s.send(&cli, None, seen(&shown)).await;
    let who = |told: &Value| reached(told).into_iter().map(|(who, _)| who).collect::<Vec<_>>();
    assert_eq!((r.status, r.json["code"].as_str(), who(&shown), who(&r.json)), (StatusCode::CONFLICT, Some("share_changed"), vec!["carol".into(), "erin".into()], vec!["carol".into(), "erin".into(), "frank".into()]), "{}", r.text);
    assert_eq!((s.shares().await, s.log(&["share"]).await), before, "nothing was done");

    let r = s.send(&cli, None, seen(&r.json)).await;
    assert_eq!((r.status, s.shares().await), (StatusCode::OK, vec![]), "the new list was seen: {}", r.text);
}

/// 名單說它是照哪一份狀況寫的，先問的回答也說：一樣，就是照同一份說的，兩邊的話才能合在一起講。看得到的有一樣變了，兩邊都跟著換。
/// The list says which state it was written from, and so does the answer to asking first: the same one on both sides means what they say
/// can be put together. Once anything that shows is different, both have another one.
#[tokio::test]
async fn the_list_and_the_answer_say_which_state_they_speak_of() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave, erin, frank) = (s.admin(), s.lab.user("dave").await, s.lab.user("erin").await, s.lab.user("frank").await);
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let (web, ops, leads) = (tunnel(&s.lab, &s.alice, "web-01").await, s.group("ops", &[&dave]).await, s.group("leads", &[&dave]).await);
    s.change(&s.alice, s.share_with_group(ops, View, &[s.pi])).await.unwrap();
    let on_both = async |what: &str| {
        let (list, told) = (s.state(&s.alice.token).await, s.send(&s.alice.token, None, asking(&s.view(s.nas, &frank))).await);
        assert_eq!((list.as_str().map(str::len), &told.json["states"]), (Some(16), &json!({ s.nas.to_string(): list })), "{what}: {}", told.text);
        list
    };
    let people = |group: i64, add: &LabUser| (Method::POST, format!("/api/access/share-groups/{group}/members"), json!({ "add": [add.id] }));
    let mut was = on_both("to begin with").await;
    for (what, another, by, call) in [
        ("somebody is let in", true, &s.alice, s.view(s.nas, &s.bob)),
        ("somebody joins a group it is shared with", true, &admin, people(ops, &erin)),
        ("somebody joins a group it is not shared with", false, &admin, people(leads, &erin)),
        ("another tunnel is shared", false, &s.alice, s.view(web, &s.bob)),
        ("somebody makes a tunnel token", true, &s.carol, (Method::POST, format!("/api/reverse/server/{}/machine-tokens", s.nas), json!({ "name": "box", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" }))),
        ("the owner makes one, which is on no list", false, &s.alice, (Method::POST, format!("/api/reverse/server/{}/machine-tokens", s.nas), json!({ "name": "lamp", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" }))),
    ] {
        let r = s.send(&by.token, None, call).await;
        assert!(r.status.is_success(), "{what}: {}", r.text);
        let is = on_both(what).await;
        assert_eq!(is != was, another, "{what}");
        was = is;
    }
    // 只有管得了那條通道的人看得到。/ Only for those who manage the tunnel.
    assert_eq!(s.state(&s.bob.token).await, Value::Null);
    let r = s.send(&admin.token, None, asking(&people(ops, &frank))).await;
    assert_eq!((reached(&r.json), &r.json["states"]), (vec![("frank".into(), true)], &json!({})), "{}", r.text);
}

/// 做的時候也可以說是照哪一份名單算的（`state`）：名單不是那樣了，就算會改到的還是一樣也不做。
/// Doing it can also say which list it was worked out from (`state`): once that is another one, nothing is done, even while it would change the very same.
#[tokio::test]
async fn what_was_worked_out_from_a_list_is_made_only_while_it_holds() {
    let Some(s) = Scene::start().await else { return };
    let (cli, dave) = (s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, s.lab.user("dave").await);
    let (to_bob, to_carol) = (s.view(s.nas, &s.bob), s.view(s.nas, &s.carol));
    let list = s.state(&cli).await;
    let (bob, carol) = (s.send(&cli, None, asking(&to_bob)).await.json, s.send(&cli, None, asking(&to_carol)).await.json);
    let mark = |v: &Value| v.as_str().unwrap_or_else(|| panic!("no mark: {v}")).to_string();
    let from = |told: &Value, state: &Value| format!("seen={}&state={}", mark(&told["seen"]), mark(state));
    // 看完之後 dave 也進來了：bob 會拿到的還是一樣，名單卻不是看過的那一份。/ After that dave got in too: what bob gets is the same, but the list is no longer the one that was read.
    s.change(&s.alice, s.share(&s.alice, &dave, View, &[])).await.unwrap();
    let before = (s.shares().await, s.log(&["share"]).await);
    let now = s.state(&cli).await;
    for query in [from(&bob, &list), format!("state={}", mark(&list))] {
        let r = s.send(&cli, None, with(&to_bob, &query)).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("share_changed")), "{query}: {}", r.text);
        assert_eq!((&r.json["seen"], &r.json["states"]), (&bob["seen"], &json!({ s.nas.to_string(): now })), "{query}");
        assert_eq!((s.shares().await, s.log(&["share"]).await), before, "{query}: nothing was done");
    }
    // 沒說是照哪一份名單的（網頁）只看會改到的；照新的名單來就做得成。/ Without saying which list (the web) only what it changes counts; from the new list it is made.
    let made = async |call: &Call, query: &str| {
        let r = s.send(&cli, None, with(call, query)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{query}: {}", r.text);
    };
    made(&to_carol, &format!("seen={}", mark(&carol["seen"]))).await;
    made(&to_bob, &from(&bob, &s.state(&cli).await)).await;
    // 沒有改到誰能用什麼的請求，沒有名單可以比。/ A request that changes nobody's access has no list to compare.
    let r = s.send(&s.alice.token, None, (Method::PATCH, format!("/api/reverse/server/usernames/{}?state={}", s.pi, mark(&list)), json!({}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

/// 說要留下的通道 token，要嘛真的留下，要嘛什麼都不做。本來就不會失效的照舊，不會換人負責。
/// A tunnel token that is to be kept is kept, or nothing is done at all. One that doesn't end anyway stays as it is, with whoever answered for it before.
#[tokio::test]
async fn a_token_to_keep_is_kept_or_nothing_is_done() {
    let Some(s) = Scene::start().await else { return };
    let (erin, frank) = (s.lab.user("erin").await, s.lab.user("frank").await);
    // carol 是「管理」；erin 和 frank 經由 carol 的群組也是。/ carol holds ADMIN, and erin and frank do through carol's group.
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let helpers = s.own_group(&s.carol, "helpers", &[&erin, &frank]).await;
    let r = s.lab.app.post(&s.group_shares(), Some(&s.carol.token), json!({ "group_id": helpers, "permission_type": "admin" })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let (lamp, _) = s.tunnel_token(&s.carol, "lamp").await;
    let (oven, _) = s.tunnel_token(&erin, "oven").await;
    let keep = |ids: &[i64]| s.unshare(&s.carol, &format!("?keep_machine_tokens={}", ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")));

    // 接手的人自己也靠 carol 才管得了 nas，或就是要離開的 carol：留不住，所以不做；先問也聽得到。
    // Whoever would take it over manages nas only through carol too, or is carol, leaving: it can't be kept, so nothing is done, and asking first says so.
    let before = (s.shares().await, s.tunnel_tokens().await);
    for (who, by) in [("frank", &frank), ("carol", &s.carol)] {
        let (told, real) = (s.send(&by.token, None, asking(&keep(&[lamp]))).await, s.send(&by.token, None, keep(&[lamp])).await);
        assert_eq!((real.status, real.json["code"].as_str(), &real.json["tokens"]), (StatusCode::CONFLICT, Some("cannot_keep"), &json!([{ "id": lamp, "name": "lamp" }])), "{who}: {}", real.text);
        assert_eq!((&told.json["refused"], &told.json["tokens"][0]["keep"]), (&real.json, &json!(false)), "{who}: {}", told.text);
        assert_eq!((s.shares().await, s.tunnel_tokens().await), before, "{who}");
    }
    // 改動自己的那一行寫不進日誌：分享還在，token 也還是原來那個人的，日誌也沒說留下了。
    // The change's own line can't be written: the share is still there, the token is still its maker's, and the log doesn't say that it was kept.
    let db = &s.lab.app.state.db;
    sqlx::query("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event WHEN NEW.event = 'share' BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&db.write).await.unwrap();
    let said = s.log(&["machine_token"]).await;
    let r = s.send(&s.alice.token, None, keep(&[oven])).await;
    assert_eq!((r.status, s.shares().await, s.tunnel_tokens().await), (StatusCode::INTERNAL_SERVER_ERROR, before.0, before.1), "{}", r.text);
    assert_eq!(s.log(&["machine_token"]).await, said);
    sqlx::query("DROP TRIGGER no_lines").execute(&db.write).await.unwrap();

    // 還管得了的人，跟著失效的哪一把都留得住，不只是 carol 建的。/ Whoever still manages it can keep any that would end, not only those carol made.
    let r = s.send(&s.alice.token, None, keep(&[oven])).await;
    assert_eq!((r.status, &r.json["machine_tokens_revoked"], s.tunnel_tokens().await), (StatusCode::OK, &json!(1), json!({ "oven": "alice" })), "{}", r.text);

    // carol 經由管理員的群組還是「管理」：lamp2 不會失效，說要留下也還是 carol 的，跟著 carol 結束。
    // carol still holds ADMIN through a group the admins keep: lamp2 doesn't end, stays carol's even when it is to be kept, and ends with carol.
    let ops = s.group("ops", &[&s.carol]).await;
    for change in [s.share_with_group(ops, Admin, &[]), s.share(&s.alice, &s.carol, Admin, &[])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let (again, _) = s.tunnel_token(&s.carol, "lamp2").await;
    let told = s.ask_then_do(&s.alice.token, keep(&[again])).await;
    assert_eq!((&told["tokens"], s.tunnel_tokens().await), (&json!([]), json!({ "lamp2": "carol", "oven": "alice" })), "{told}");
}

/// 會被擋的也先說得出來，而且跟真的做的時候聽到的一樣。/ What would be refused is said first too, in the very words the real request hears.
#[tokio::test]
async fn a_refusal_is_part_of_the_answer() {
    let Some(s) = Scene::start().await else { return };
    let ops = s.group("ops", &[&s.bob]).await;
    for change in [s.share(&s.alice, &s.bob, View, &[]), s.share_with_group(ops, Admin, &[])] {
        s.change(&s.alice, change).await.unwrap();
    }
    s.change(&s.alice, s.share(&s.alice, &s.carol, View, &[s.pi])).await.unwrap();
    let dave = s.lab.user("dave").await;
    let asked = s.asks(&s.carol, json!({ "permission": "edit", "duration_secs": 3600 })).await;
    s.ask_first().await;
    let (cli, manages) = (s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, s.token(&["tunnels:manage"], None).await);
    let before = (s.shares().await, s.log(&["share", "access_request"]).await);
    let rename = (Method::PATCH, format!("/api/reverse/server/usernames/{}", s.pi), json!({ "username": "ubuntu" }));
    for (what, token, call, code) in [
        ("the web asks for a confirmation", &s.alice.token, s.view(s.nas, &dave), "step_up_required"),
        ("only the web can", &cli, s.view(s.nas, &dave), "step_up_refused"),
        ("their group gives more", &s.alice.token, s.unshare(&s.bob, ""), "back_to_group"),
        ("leaving gives more", &s.bob.token, s.unshare(&s.bob, ""), "leave_gives_more"),
        ("a token that may not share", &manages, rename, "token_scope"),
    ] {
        let (told, real) = (s.send(token, None, asking(&call)).await, s.send(token, None, call.clone()).await);
        assert_eq!((told.status, told.json["refused"]["code"].as_str()), (StatusCode::OK, Some(code)), "{what}: {}", told.text);
        assert_eq!(told.json["refused"], real.json, "{what}");
        assert!(!reached(&told.json).is_empty(), "{what}: {}", told.text);
    }
    // 管不了這條通道的人，連會怎樣都看不到。/ Whoever does not manage the tunnel does not even see what would happen.
    let not_theirs = (Method::PATCH, format!("/tunnels/update-permission/{}/{}", s.nas, s.bob.id), json!({ "permission_type": "edit" }));
    let (told, real) = (s.send(&s.carol.token, None, asking(&not_theirs)).await, s.send(&s.carol.token, None, not_theirs).await);
    assert_eq!((told.status, &told.json), (StatusCode::BAD_REQUEST, &real.json));
    // 不能只問的、寫錯的：說出來，不能當作沒寫就真的做了。/ What can't only be asked, and a value written wrong: said, not taken for nothing and done.
    let deny = decide(asked, "deny");
    for (call, code) in [(asking(&deny), Some("no_dry_run")), (with(&deny, "seen=1234"), Some("no_dry_run")), (with(&deny, "state=1234"), Some("no_dry_run")), (with(&s.unshare(&s.carol, ""), "dry_run=1"), None)] {
        let r = s.send(&s.alice.token, None, call.clone()).await;
        assert_eq!((r.status, r.json["code"].as_str(), r.json["error"].is_string()), (StatusCode::BAD_REQUEST, code, true), "{call:?}: {}", r.text);
    }
    assert_eq!((s.shares().await, s.log(&["share", "access_request"]).await), before, "nothing was done");
}

/// 只能看通道的 token 看得出誰是經由哪個群組拿到的；看不到帳號、期限，也看不到群組裡還有誰。
/// A token that may only read tunnels sees through which group somebody has one. Not the accounts, the end, or who else is in the group.
#[tokio::test]
async fn the_tunnel_list_says_through_which_group_somebody_has_it() {
    let Some(s) = Scene::start().await else { return };
    let ops = s.group("ops", &[&s.bob]).await;
    for change in [s.share_with_group(ops, View, &[s.pi]), s.share(&s.alice, &s.carol, Edit, &[s.root])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let reads = s.token(&["tunnels:read"], None).await;
    let r = s.lab.app.get("/api/reverse/server/dashboard", Some(&reads)).await;
    let nas = r.json["tunnels"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().find(|t| t["id"] == s.nas).unwrap();
    let want = json!([
        { "id": s.bob.id, "username": "bob", "permission": "view", "is_active": true, "via_group": { "name": "ops" } },
        { "id": s.carol.id, "username": "carol", "permission": "edit", "is_active": true, "via_group": null },
    ]);
    assert_eq!(nas["shared_with"], want, "{}", r.text);
}

/// 用你的帳號、但不是在網頁上改的分享，一次改動告訴你一則。只是問問、或拒絕申請，沒有改到什麼，所以不說。
/// Whatever your account changes about sharing outside the web is told to you, one notice for each change. Only asking, or declining a request, changes nothing, so nothing is told.
#[tokio::test]
async fn what_ones_account_did_outside_the_web_is_told() {
    let Some(s) = Scene::start().await else { return };
    settings(&s.lab, json!({"notify_private_targets": true})).await;
    let hook = Receiver::start().await;
    create(&s.lab, &s.alice.token, json!({"url": hook.url, "events": ["share.by_credential"]})).await;
    let (cli, ci) = (s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, s.token(&["tunnels:share"], None).await);
    let (mut to_alice, mut to_bob) = (s.inbox(&s.alice), s.inbox(&s.bob));
    let told = |inbox: &mut Inbox| inbox.all().into_iter().filter(|m| m["action"] == "SHARE-BY-CREDENTIAL").collect::<Vec<_>>();
    let view = s.view(s.nas, &s.bob);

    let r = s.send(&s.alice.token, None, view.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let asked = s.asks(&s.bob, json!({ "permission": "edit", "duration_secs": 3600 })).await;
    for call in [asking(&s.unshare(&s.bob, "")), decide(asked, "deny")] {
        let r = s.send(&cli, None, call.clone()).await;
        assert_eq!(r.status, StatusCode::OK, "{call:?}: {}", r.text);
    }
    assert_eq!(told(&mut to_alice), Vec::<Value>::new(), "on the web, only asked, or declined");

    let end = "Not you? Revoke it on the API page.";
    for (token, call, en, zh) in [
        (
            &cli,
            s.unshare(&s.bob, ""),
            format!("telepy CLI (natlee-mbp, sign-in 1) changed sharing with your account: bob on nas (no access any more). {end}"),
            "telepy CLI（natlee-mbp，登入 1）用你的帳號改了分享：nas 的 bob（不能用了）。不是你的話，請到 API 頁撤銷。",
        ),
        (&ci, view, format!("API token \"ci\" changed sharing with your account: bob on nas (VIEW, no account). {end}"), "API token「ci」用你的帳號改了分享：nas 的 bob（VIEW，沒有登入帳號）。不是你的話，請到 API 頁撤銷。"),
    ] {
        let r = s.send(token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        let notices = told(&mut to_alice);
        let [notice] = &notices[..] else { panic!("one notice for {call:?}, not {notices:?}") };
        assert_eq!((&notice["details"], &notice["texts"]["en"], &notice["texts"]["zh-TW"], &notice["tunnel_id"]), (&json!(en), &json!(en), &json!(zh), &json!(s.nas)));
        assert!(notice["texts"]["ja"].as_str().is_some_and(|ja| ja.contains("bob")), "{notice}");
    }
    assert_eq!(told(&mut to_bob), Vec::<Value>::new(), "whose account it was is told, not whom it reached");
    // 連瀏覽器都沒開也收得到：webhook 送的是同一件事。/ Not even a browser has to be open: the webhook tells the same thing.
    settled(&s.lab).await;
    let mut kinds: Vec<String> = hook.of("share.by_credential").iter().map(|got| got.json()["data"]["via"]["kind"].as_str().unwrap().to_string()).collect();
    kinds.sort();
    assert_eq!(kinds, ["cli", "token"]);
}
