//! 建立通道是一步（#773）：請求中途斷了，不是什麼都沒建，就是連金鑰名單整條建好；精靈的一個代碼只建得出一條。
//! Making a tunnel is one step (#773): a request that goes away leaves either no tunnel or a whole one, key list
//! included; one wizard token makes one tunnel.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{free_port, Lab};
use common::wait::{self, LIMIT};
use serde_json::json;
use telepy_server::db::{device_keys::entries_for_tunnel, tunnels};

async fn issue(app: &common::TestApp, token: &str) -> String {
    app.get("/api/reverse/issue/token", Some(token)).await.json["token"].as_str().unwrap().to_string()
}

/// 三條建立的路（API、精靈、一行加入），都在等寫入時被切斷。加入的那張票不會卡在一半：同一個 token 拿得到設定。
/// The three ways to create (API, wizard, one-command join), each cut while it waits to write. The join's ticket is not
/// left halfway: the same token fetches its configuration.
#[tokio::test]
async fn a_create_cut_midway_leaves_a_whole_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    let (app, db) = (&lab.app, &lab.app.state.db);
    let alice = lab.user("alice").await;
    let wizard = issue(app, &alice.token).await;
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "joined", "key_list": "mine"})).await;
    let join = r.json["token"].as_str().unwrap().to_string();
    let key = |name: &str| lab.keygen(name).public;
    let ways = [
        ("plain", "/api/reverse/server/keys".to_string(), json!({"host_friendly_name": "plain", "key": key("k1"), "reverse_port": free_port(), "key_list": "mine"})),
        ("wizard", format!("/api/reverse/create/key/{wizard}"), json!({"host_friendly_name": "wizard", "key": key("k2"), "key_list": "mine"})),
        ("joined", format!("/api/join/{join}"), json!({"public_key": key("k3"), "hostname": "joined", "username": "ubuntu"})),
    ];
    for (name, path, body) in ways {
        let writer = db.write.acquire().await.unwrap();
        let cut = tokio::time::timeout(Duration::from_millis(300), app.post(&path, Some(&alice.token), body)).await;
        assert!(cut.is_err(), "{name}: it waits for its turn to write");
        drop(writer);
        let t = wait::some(&format!("the tunnel '{name}'"), LIMIT, async || tunnels::by_name(db, name).await.unwrap()).await;
        assert_eq!(entries_for_tunnel(db, t.id).await.unwrap().len(), 1, "{name}: made together with its key list");
    }
    assert!(app.state.tokens.issue_token_user(&wizard).is_none(), "the wizard's token went with its tunnel");
    wait::some("the join's configuration", LIMIT, async || {
        let r = app.get(&format!("/api/join/{join}/config"), None).await;
        (r.status == StatusCode::OK && r.text.contains("SERVICE_KEY=")).then_some(())
    })
    .await;
}

/// 加入指令建的通道連同登入帳號是一筆交易：帳號寫不進去就什麼都沒建，同一行指令照樣能用。/ A join makes its tunnel and its
/// login account in one transaction: when the account cannot be written nothing is made, and the same command still works.
#[tokio::test]
async fn a_join_makes_its_login_account_with_the_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    let (app, db) = (&lab.app, &lab.app.state.db);
    let alice = lab.user("alice").await;
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "joined"})).await;
    let path = format!("/api/join/{}", r.json["token"].as_str().unwrap());
    let body = json!({"public_key": lab.keygen("k1").public, "hostname": "joined", "username": "ubuntu"});
    sqlx::query("CREATE TRIGGER no_logins BEFORE INSERT ON authorized_keys_reverseserverusernames BEGIN SELECT RAISE(ABORT, 'no'); END").execute(&db.write).await.unwrap();
    let r = app.post(&path, None, body.clone()).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert!(tunnels::by_name(db, "joined").await.unwrap().is_none(), "no tunnel without its account");
    sqlx::query("DROP TRIGGER no_logins").execute(&db.write).await.unwrap();
    let r = app.post(&path, None, body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let t = tunnels::by_name(db, "joined").await.unwrap().unwrap();
    let logins = tunnels::usernames_for_tunnel(db, t.id).await.unwrap();
    assert_eq!((logins.len(), t.default_username_id, t.way_in.is_some()), (1, Some(logins[0].id), true));
}

/// 貼上的裝置金鑰中間是 tab：存起來是一個空白（gateway 用前綴找它），再送一次就是重複（400）。/ A device key pasted with a tab is
/// stored with one space (the gateway finds it by its prefix), and sending it again is a duplicate (400).
#[tokio::test]
async fn a_key_pasted_with_a_tab_is_stored_with_one_space() {
    let Some(lab) = Lab::start().await else { return };
    let (app, db) = (&lab.app, &lab.app.state.db);
    let alice = lab.user("alice").await;
    let clean = lab.keygen("k1").public.trim().to_string();
    let tabbed = clean.replacen(' ', "\t", 1);
    let make = |name: &str| app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": name, "key": tabbed, "reverse_port": free_port()}));
    let r = make("one").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(tunnels::by_name(db, "one").await.unwrap().unwrap().key, clean);
    let r = make("two").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
}

/// 被拒絕的建立不用掉代碼；同一個代碼同時送兩次，只建出一條。/ A refused create does not spend the token; the same token sent
/// twice at once makes one tunnel.
#[tokio::test]
async fn one_wizard_token_makes_one_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    let (app, db) = (&lab.app, &lab.app.state.db);
    let alice = lab.user("alice").await;
    let path = format!("/api/reverse/create/key/{}", issue(app, &alice.token).await);
    let make = |name: &str, key: &str| app.post(&path, Some(&alice.token), json!({"host_friendly_name": name, "key": lab.keygen(key).public}));
    let refused = make("not a name", "k0").await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text);

    let writer = db.write.acquire().await.unwrap();
    let both = async { tokio::join!(make("one", "k1"), make("two", "k2")) };
    let release = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(writer);
    };
    let ((a, b), ()) = tokio::join!(both, release);
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::BAD_REQUEST], "{} / {}", a.text, b.text);
    assert_eq!(tunnels::visible_to(db, alice.id).await.unwrap().len(), 1);
}
