//! 從網頁以外分享：個人 API token 或 `telepy login`，手上要有 `tunnels:share`。
//! Sharing from outside the web: a personal API token or a `telepy login` sign-in that holds `tunnels:share`.
use crate::common;
use crate::who_gets_what::{account, decide, tunnel, Call, Scene};

use axum::http::{Method, StatusCode};
use common::lab::LabUser;
use serde_json::{json, Value};
use telepy_server::db;
use telepy_server::permissions::Permission::View;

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
}

#[tokio::test]
async fn who_may_share_over_rest() {
    let Some(s) = Scene::start().await else { return };
    let r = s.lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", s.nas), Some(&s.alice.token), json!({ "name": "box", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let machine = r.json["secret"].as_str().unwrap().to_string();
    let cases = [
        ("a token that manages tunnels", s.token(&["tunnels:read", "tunnels:manage"], None).await, Err("token_scope")),
        ("a tunnel token", machine, Err("token_scope")),
        ("another app", s.signed_in("notes", "https://notes.example/cb").await, Err("token_route")),
        ("an app that calls itself the CLI", s.signed_in("telepy command line", LOOPBACK).await, Err("token_route")),
        ("a token that shares", s.token(&["tunnels:share"], None).await, Ok("alice via API token \"ci\" shared \"nas\" with bob: view, no accounts, no end")),
        ("telepy login", s.signed_in("telepy CLI (natlee-mbp)", LOOPBACK).await, Ok("alice via telepy CLI (natlee-mbp, sign-in 3) shared \"nas\" with bob: view, no accounts, no end")),
        ("telepy login with a code", crate::oauth_api::code_sign_in(&s.lab.app, &s.alice.token, "server-7", &["tunnels:share"]).await, Ok("alice via telepy CLI (server-7, name not verified, sign-in 4) shared \"nas\" with bob: view, no accounts, no end")),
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
