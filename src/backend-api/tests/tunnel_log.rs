//! 一條通道從建立到刪掉：它自己、它的登入帳號、它後面的區網主機、它的設定，誰用什麼方式改了什麼，它的日誌都有一行；沒有變就沒有。
//! 句子怎麼組由 `api/tunnel_log.rs` 自己的測試看；這裡看每一條路由真的說了，而且那一行跟那個改動是一起的。
//! A tunnel from its making to its end: whoever changes the tunnel itself, its login accounts, the LAN hosts behind it or its settings leaves a line
//! in its log, with the way they came in by, and none when nothing changed. How a sentence is put together is for the tests in `api/tunnel_log.rs`;
//! here every route is seen to say it, and the line and the change to go together.
use crate::common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};

use common::log::{about, api_token, code_now, different, everything, login, proof, said, set_up_totp, steps, tunnel, user_id, Commits};
use common::{line, lines_of, share, TestApp};
use telepy_server::access_change::{settle_due, Change};
use telepy_server::db;
use telepy_server::device_keys::authorized_keys::parse_public_key;
use telepy_server::lan::schedule::run_once;
use telepy_server::permissions::Permission;
use telepy_server::presence::{Entry, Kind};

const KEYS: &str = "/api/reverse/server/keys";
const LOGINS: &str = "/api/reverse/server/usernames";

fn body(name: &str, port: u16) -> Value {
    json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": port})
}

/// 這條通道現在登記的裝置金鑰。/ The device key this tunnel has now.
async fn key_of(app: &TestApp, token: &str, tunnel: i64) -> String {
    app.get(&format!("{KEYS}/{tunnel}"), Some(token)).await.json["key"].as_str().unwrap().to_string()
}

/// 在網頁上建、用 API token 建、拿別人的精靈代碼建。最後一種建的是那個人的通道，就說是誰的。
/// Made on the web, with an API token, and with somebody else's code from the wizard. The last one makes that person's tunnel, so it says whose it is.
#[tokio::test]
async fn who_made_a_tunnel_and_by_what_way() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let ci = api_token(&app, &bob, "ci", &["tunnels:manage"]).await;
    let code = app.get("/api/reverse/issue/token", Some(&bob)).await.json["token"].as_str().unwrap().to_string();
    let wizard = format!("/api/reverse/create/key/{code}");
    for (token, path, name, port, want) in [
        (&bob, KEYS, "nas", 41001, "bob created the tunnel nas"),
        (&ci, KEYS, "pi", 41002, "bob via API token \"ci\" created the tunnel pi"),
        (&nat, wizard.as_str(), "den", 41003, "nat created the tunnel den of bob"),
    ] {
        // 精靈自己配號碼，不看送來的。/ The wizard picks the number itself, whatever was sent.
        let (r, lines) = said(&app, token, Method::POST, path, body(name, port)).await;
        assert_eq!(lines, line("tunnel_created", format!("{want} (reverse port {})", r.json["reverse_port"])));
    }
    // 名字有人用了：什麼都沒建，就沒有那一行。/ The name is taken: nothing made, no line.
    let (r, lines) = lines_of(&app, app.post(KEYS, Some(&bob), body("nas", 41009))).await;
    assert_eq!((r.status, lines), (StatusCode::BAD_REQUEST, vec![]), "{}", r.text);
}

/// 名稱、說明、預設帳號、標籤，每一條路由都說一次；再送一次一樣的，或整張表單原封不動地送回來，就沒有。說明裡寫了什麼不抄進來。
/// Name, description, default account and labels: each route says it once. The same again, or the whole form sent back as it was, says nothing.
/// What the description reads isn't copied out.
#[tokio::test]
async fn what_changed_about_a_tunnel_is_told_once() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let (pi, root) = (login(&app, &bob, nas, "pi").await, login(&app, &bob, nas, "root").await);
    let one = format!("{KEYS}/{nas}");
    let (account, labels) = (format!("/api/reverse/server/{nas}/default-username"), format!("/api/reverse/server/{nas}/labels"));
    let note = json!({"description": "the door code is 4821"});
    let key = key_of(&app, &bob, nas).await;
    let form = json!({"host_friendly_name": "nas2", "key": key, "reverse_port": 41001, "description": "the door code is 4821", "default_username": root});
    let changed = |form: &Value, field: &str, to: Value| {
        let mut form = form.clone();
        form[field] = to;
        form
    };
    steps(&app, &bob, "tunnel_changed", &[
        (Method::PATCH, &one, json!({"host_friendly_name": "nas2"}), &["bob changed the tunnel nas: name nas → nas2"]),
        (Method::PATCH, &one, json!({"host_friendly_name": "nas2"}), &[]),
        (Method::PATCH, &one, note.clone(), &["bob changed the tunnel nas2: description changed"]),
        (Method::PATCH, &one, note, &[]),
        (Method::PATCH, &one, json!({"default_username": pi}), &["bob changed the tunnel nas2: default account none → pi"]),
        (Method::PATCH, &account, json!({"default_username_id": root}), &["bob changed the tunnel nas2: default account pi → root"]),
        (Method::PATCH, &account, json!({"default_username_id": root}), &[]),
        (Method::PUT, &one, form.clone(), &[]),
        (Method::PUT, &one, changed(&form, "host_friendly_name", json!("nas")), &["bob changed the tunnel nas2: name nas2 → nas"]),
        (Method::PUT, &labels, json!({"labels": ["prod", "lab"]}), &["bob changed the tunnel nas: labels: added lab, prod"]),
        (Method::PUT, &labels, json!({"labels": ["lab", "prod", "lab"]}), &[]),
        (Method::PUT, &labels, json!({"labels": ["lab"]}), &["bob changed the tunnel nas: labels: removed prod"]),
        (Method::PATCH, &account, json!({"default_username_id": null}), &["bob changed the tunnel nas: default account root → none"]),
    ])
    .await;
}

/// 換裝置金鑰、換號碼各有自己的一行，也說是用什麼方式改的；同一個請求還改了名稱，就再有一行。
/// Another device key and another number have lines of their own, which say the way it was done too; when the same request changes the name as well, that is one more.
#[tokio::test]
async fn another_key_or_number_says_by_what_way_it_was_changed() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let ci = api_token(&app, &bob, "ci", &["tunnels:manage"]).await;
    let print = |key: &str| parse_public_key(key).unwrap().fingerprint;
    let (old, new) = (key_of(&app, &bob, nas).await, common::device_key("nas-new"));
    let one = format!("{KEYS}/{nas}");
    let (_, lines) = said(&app, &ci, Method::PATCH, &one, json!({"host_friendly_name": "box", "key": new, "reverse_port": 41002})).await;
    let by = "bob via API token \"ci\" changed the";
    assert_eq!(
        lines,
        [
            line("tunnel_changed", format!("{by} tunnel nas: name nas → box")),
            line("device_key_changed", format!("{by} device key of tunnel box: {} → {}", print(&old), print(&new))),
            line("reverse_port_changed", format!("{by} reverse port of tunnel box: 41001 → 41002")),
        ]
        .concat()
    );
}

/// 主人用 token 刪的、管理的人刪的（說是誰的通道）。再刪一次是 404，沒有第二行。通道沒了以後，它的日誌只剩管理員讀得到。
/// Deleted by its owner with a token, and by somebody who manages it (it says whose it was). Once more is a 404 and no second line. With the tunnel gone,
/// only administrators still read its log.
#[tokio::test]
async fn who_deleted_a_tunnel() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let lee = app.login("lee", "pw").await;
    let (nas, den) = (tunnel(&app, &bob, "nas", 41001).await, tunnel(&app, &bob, "den", 41002).await);
    share(&app.state, den, user_id(&app, "bob").await, user_id(&app, "lee").await, Permission::Admin, &[]).await;
    let cleaner = api_token(&app, &bob, "cleaner", &["tunnels:read", "tunnels:delete"]).await;
    for (token, id, want) in [
        (&cleaner, nas, "bob via API token \"cleaner\" deleted the tunnel nas (reverse port 41001)"),
        (&lee, den, "lee deleted the tunnel den of bob (reverse port 41002)"),
    ] {
        let one = format!("{KEYS}/{id}");
        assert_eq!(said(&app, token, Method::DELETE, &one, json!({})).await.1, line("tunnel_deleted", want));
        let (r, lines) = lines_of(&app, app.delete(&one, Some(&bob))).await;
        assert_eq!((r.status, lines), (StatusCode::NOT_FOUND, vec![]), "{}", r.text);
        let log = format!("/api/log/ssh/events?tunnel_id={id}");
        assert_eq!(app.get(&log, Some(&bob)).await.status, StatusCode::NOT_FOUND);
        let kept = app.get(&log, Some(&nat)).await.json;
        assert!(kept.as_array().unwrap().iter().any(|e| e["message"] == want), "{kept}");
    }
}

/// 登入帳號：加了、改名、刪了（預設的那一個會說）。一樣的名字、已經有的名字，都沒有那一行。有人只能用它的時候，他那一行照樣另外有。
/// Login accounts: added, renamed, removed (the default one says so). The same name again, or one that is there already, leaves no line. When somebody
/// may use only that account, their own line is there as well.
#[tokio::test]
async fn login_accounts() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let ci = api_token(&app, &bob, "ci", &["tunnels:manage"]).await;
    let add = |name: &str| json!({"reverse_server": nas, "username": name});
    let (made, lines) = said(&app, &bob, Method::POST, LOGINS, add("pi")).await;
    assert_eq!(lines, line("login_account", "bob added the login account pi to nas"));
    let pi = made.json["id"].as_i64().unwrap();
    let (r, lines) = lines_of(&app, app.post(LOGINS, Some(&bob), add("pi"))).await;
    assert_eq!((r.status, lines), (StatusCode::BAD_REQUEST, vec![]), "{}", r.text);
    said(&app, &bob, Method::PATCH, &format!("/api/reverse/server/{nas}/default-username"), json!({"default_username_id": pi})).await;
    let one = format!("{LOGINS}/{pi}");
    steps(&app, &bob, "login_account", &[
        (Method::PATCH, &one, json!({"username": "root"}), &["bob renamed the login account pi of nas to root"]),
        (Method::PATCH, &one, json!({"username": "root"}), &[]),
        (Method::PUT, &one, add("admin"), &["bob renamed the login account root of nas to admin"]),
    ])
    .await;
    said(&app, &bob, Method::POST, LOGINS, add("deploy")).await;
    share(&app.state, nas, user_id(&app, "bob").await, user_id(&app, "nat").await, Permission::View, &[pi]).await;
    let lines = said(&app, &bob, Method::DELETE, &one, json!({})).await.1;
    assert_eq!(lines[0], ("login_account".to_string(), "bob removed the login account admin of nas, which was the default".to_string()), "{lines:?}");
    assert!(lines.len() == 2 && lines[1].0 == "share" && lines[1].1.contains("nat"), "{lines:?}");
    let lines = said(&app, &ci, Method::POST, LOGINS, add("backup")).await.1;
    assert_eq!(lines, line("login_account", "bob via API token \"ci\" added the login account backup to nas"));
}

/// 區網主機：加了、改了什麼、拿掉了。備註裡寫了什麼不抄進來；只給自己看的「關注」不算。
/// Machines on the LAN: added, what was changed, removed. What the note reads isn't copied out, and watching one is for oneself, so it doesn't count.
#[tokio::test]
async fn machines_on_the_lan() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let ci = api_token(&app, &bob, "ci", &["tunnels:manage"]).await;
    let hosts = format!("/api/reverse/server/{nas}/lan/hosts");
    let (made, lines) = said(&app, &bob, Method::POST, &hosts, json!({"address": "192.168.1.5", "label": "printer"})).await;
    assert_eq!(lines, line("lan_host", "bob added the LAN host 192.168.1.5 (\"printer\") behind nas"));
    let lines = said(&app, &ci, Method::POST, &hosts, json!({"address": "192.168.1.6"})).await.1;
    assert_eq!(lines, line("lan_host", "bob via API token \"ci\" added the LAN host 192.168.1.6 behind nas"));
    let one = format!("{hosts}/{}", made.json["id"]);
    let watch = format!("{one}/watch");
    steps(&app, &bob, "lan_host", &[
        (Method::PATCH, &one, json!({"label": "scanner"}), &["bob changed the LAN host 192.168.1.5 behind nas: name \"printer\" → \"scanner\""]),
        (Method::PATCH, &one, json!({"label": "scanner"}), &[]),
        (Method::PATCH, &one, json!({"username": "pi", "ssh_port": 2222}), &["bob changed the LAN host 192.168.1.5 behind nas: login none → pi; SSH port 22 → 2222"]),
        (Method::PATCH, &one, json!({"notes": "admin / admin", "labels": ["office"]}), &["bob changed the LAN host 192.168.1.5 behind nas: note changed; labels: added office"]),
        (Method::PUT, &watch, json!({}), &[]),
        (Method::DELETE, &watch, json!({}), &[]),
        (Method::DELETE, &one, json!({}), &["bob removed the LAN host 192.168.1.5 (\"scanner\") behind nas"]),
    ])
    .await;
    let (r, lines) = lines_of(&app, app.delete(&one, Some(&bob))).await;
    assert_eq!((r.status, lines), (StatusCode::NOT_FOUND, vec![]), "{}", r.text);
    // 不管理通道的人也能加：那一行說的是他，不是主人。/ Somebody who doesn't manage the tunnel may add one too: the line is about them, not its owner.
    let edna = app.login("edna", "pw").await;
    share(&app.state, nas, user_id(&app, "bob").await, user_id(&app, "edna").await, Permission::Edit, &[]).await;
    let lines = said(&app, &edna, Method::POST, &hosts, json!({"address": "192.168.1.7"})).await.1;
    assert_eq!(lines, line("lan_host", "edna added the LAN host 192.168.1.7 behind nas"));
    assert_eq!(about(&app, &["lan_host"]).await, ["lan_host bob", "lan_host edna"]);
}

/// 通道的設定：真的變了才有一行，再送一次一樣的就沒有。/ A tunnel's settings: a line when one really changes, none for the same again.
#[tokio::test]
async fn a_setting_is_told_when_it_changes() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    login(&app, &bob, nas, "pi").await;
    let of = |setting: &str| format!("/api/reverse/server/{nas}/{setting}");
    let host_key = common::device_key("nas-host");
    let print = parse_public_key(&host_key).unwrap().fingerprint;
    db::host_keys::pin(&app.state.db, nas, "ssh-ed25519", &print, &host_key, "first_use").await.unwrap();
    let daily = json!({"every_secs": 86_400});
    for (kind, setting, asked) in [
        ("recording_setting", "recording", vec![
            (Method::PUT, json!({"enabled": true}), "bob changed tunnel nas: now records web terminal sessions"),
            (Method::PUT, json!({"enabled": true}), ""),
            (Method::PUT, json!({"enabled": false}), "bob changed tunnel nas: no longer records web terminal sessions"),
        ]),
        ("terminal_detach_setting", "terminal-detach", vec![
            (Method::PUT, json!({"policy": "never"}), "bob changed tunnel nas: web terminal shells now end as soon as the browser drops"),
            (Method::PUT, json!({"policy": "never"}), ""),
            (Method::PUT, json!({"policy": "user"}), "bob changed tunnel nas: web terminal shells are kept after a drop for each person's chosen time"),
        ]),
        ("lan_schedule", "lan/schedule", vec![
            (Method::PUT, daily.clone(), "bob set a LAN rescan of nas every day"),
            (Method::PUT, daily, ""),
            (Method::PUT, json!({"every_secs": 604_800}), "bob changed the LAN rescan of nas: every day → every week"),
            (Method::DELETE, json!({}), "bob stopped the LAN rescans of nas"),
            (Method::DELETE, json!({}), ""),
        ]),
        ("host_key_forgotten", "host-key", vec![
            (Method::DELETE, json!({}), "bob cleared the device host keys kept for nas; the next connection pins again"),
            (Method::DELETE, json!({}), ""),
        ]),
    ] {
        for (method, body, want) in asked {
            let lines = said(&app, &bob, method.clone(), &of(setting), body.clone()).await.1;
            assert_eq!(lines, if want.is_empty() { vec![] } else { line(kind, want) }, "{method} {setting} {body}");
        }
    }
    // 要先確認是本人的那一個：先有第二因素。/ The one that asks to confirm it's them: a second factor first.
    let secret = set_up_totp(&app, &bob).await;
    said(&app, &bob, Method::POST, "/api/auth/mfa/totp/enable", json!({"code": code_now(&secret)})).await;
    let mut off = proof(&app, &secret).await;
    off["required"] = json!(false);
    let ask = json!({"required": true});
    steps(&app, &bob, "step_up_setting", &[
        (Method::PUT, &of("step-up"), ask.clone(), &["bob changed tunnel nas: now asks everyone to confirm it's them before a session"]),
        (Method::PUT, &of("step-up"), ask, &[]),
        (Method::PUT, &of("step-up"), off, &["bob changed tunnel nas: no longer asks for a step-up"]),
    ])
    .await;
}

/// 那一行寫不進去，改動也就沒有發生：不會東西改了、日誌卻沒有。看的是整個資料庫，和錄影的那個檔案。
/// When the line can't be written the change doesn't happen either: never a change without its line. What is looked at is the whole database, and the
/// recording's file.
#[tokio::test]
async fn a_change_whose_line_cannot_be_written_is_not_made() {
    let app = common::spawn().await;
    let db = &app.state.db;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let (ann, kim, eve) = (app.login("ann", "pw").await, app.login("kim", "pw").await, app.login("eve", "pw").await);
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let (pi, root) = (login(&app, &bob, nas, "pi").await, login(&app, &bob, nas, "root").await);
    let bobs = user_id(&app, "bob").await;
    for who in ["kim", "eve"] {
        share(&app.state, nas, bobs, user_id(&app, who).await, Permission::View, &[pi]).await;
    }
    let of = |what: &str| format!("/api/reverse/server/{nas}/{what}");
    let made = async |path: &str, token: &str, body: Value| said(&app, token, Method::POST, path, body).await.0.json;
    let printer = made(&of("lan/hosts"), &bob, json!({"address": "192.168.1.5"})).await["id"].clone();
    said(&app, &bob, Method::PUT, &of("lan/schedule"), json!({"every_secs": 86_400, "username": "pi"})).await;
    let (pinned, refused) = (common::device_key("nas-host"), common::device_key("nas-host-new"));
    let print = |key: &str| parse_public_key(key).unwrap().fingerprint;
    db::host_keys::pin(db, nas, "ssh-ed25519", &print(&pinned), &pinned, "first_use").await.unwrap();
    db::host_keys::reject(db, nas, "ssh-ed25519", &print(&refused), &refused).await.unwrap();
    let token = |name: &str| json!({"name": name, "scopes": ["tunnels:read"], "expires_at": "2099-01-01T00:00:00Z"});
    let for_the_tunnel = |name: &str| {
        let mut token = token(name);
        token["account"] = json!("pi");
        token
    };
    let bobs_token = made("/api/auth/tokens", &bob, token("laptop")).await["token"]["id"].clone();
    let tunnels_token = made(&of("machine-tokens"), &bob, for_the_tunnel("ci")).await["token"]["id"].clone();
    let more = json!({"account_ids": [root], "duration_secs": 3600});
    let asked = made(&of("access-requests"), &kim, more.clone()).await["id"].clone();
    let recording = db::recordings::create(db, db::recordings::NewRecording { tunnel_id: nas, user_id: bobs, username: "bob", os_user: "pi", lan_host: None, kind: "terminal", file: "1/a.cast" }).await.unwrap();
    db::recordings::finish(db, recording, 1000, 20, false).await.unwrap();
    let film = app.state.config.data_dir.join("recordings/1/a.cast");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(&film, "{}").unwrap();
    // 有一項設定要自己有第二因素才開得了：ann 有，用她自己的通道。/ One setting takes a second factor of one's own to turn on: ann has one, on her own tunnel.
    let attic = tunnel(&app, &ann, "attic", 41003).await;
    let secret = set_up_totp(&app, &ann).await;
    said(&app, &ann, Method::POST, "/api/auth/mfa/totp/enable", json!({"code": code_now(&secret)})).await;
    // ann 經由 bob 的群組用得到 nas；另外兩個群組還沒分享到它。/ ann has nas through a group of bob's; two other groups don't have it yet.
    let (nats, anns, kims) = (user_id(&app, "nat").await, user_id(&app, "ann").await, user_id(&app, "kim").await);
    let group = async |area: &str, token: &str, name: &str| made(area, token, json!({"name": name})).await["created_id"].clone();
    let (crew, night) = (group("/api/user/groups", &bob, "crew").await, group("/api/user/groups", &bob, "night").await);
    let ops = group("/api/access/share-groups", &nat, "ops").await;
    made(&format!("/api/user/groups/{crew}/members"), &bob, json!({"add": [anns]})).await;
    let shared = made(&of("group-shares"), &bob, json!({"group_id": crew})).await["shares"][0]["id"].clone();
    // 兩個全站的 webhook，其中一個 bob 已經讓 nas 退出了。/ Two site-wide webhooks; bob has opted nas out of one already.
    let hook = async |name: &str| made("/api/webhooks", &nat, json!({"scope": "site", "name": name, "url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"], "mode": "default"})).await["webhook"]["id"].clone();
    let (pager, quiet) = (hook("pager").await, hook("quiet").await);
    said(&app, &bob, Method::PUT, &format!("/api/webhooks/{quiet}/optout"), json!({"tunnel_ids": [nas]})).await;

    sqlx::query("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&db.write).await.unwrap();
    let mut wrong = Vec::new();
    for (token, method, path, body) in [
        (&bob, Method::POST, KEYS.to_string(), body("den", 41002)),
        (&bob, Method::PATCH, format!("{KEYS}/{nas}"), json!({"host_friendly_name": "nas2"})),
        (&bob, Method::PATCH, format!("{KEYS}/{nas}"), json!({"key": common::device_key("nas-new")})),
        (&bob, Method::PATCH, format!("{KEYS}/{nas}"), json!({"reverse_port": 41009})),
        (&bob, Method::PUT, of("labels"), json!({"labels": ["prod"]})),
        (&bob, Method::PATCH, of("default-username"), json!({"default_username_id": pi})),
        (&bob, Method::POST, LOGINS.to_string(), json!({"reverse_server": nas, "username": "deploy"})),
        (&bob, Method::PUT, of("recording"), json!({"enabled": true})),
        (&bob, Method::PUT, of("terminal-detach"), json!({"policy": "never"})),
        (&ann, Method::PUT, format!("/api/reverse/server/{attic}/step-up"), json!({"required": true})),
        (&bob, Method::POST, of("lan/hosts"), json!({"address": "192.168.1.6"})),
        (&bob, Method::PATCH, of(&format!("lan/hosts/{printer}")), json!({"label": "printer"})),
        (&bob, Method::DELETE, of(&format!("lan/hosts/{printer}")), json!({})),
        (&bob, Method::PUT, of("lan/schedule"), json!({"every_secs": 604_800, "username": "pi"})),
        (&bob, Method::DELETE, of("lan/schedule"), json!({})),
        (&bob, Method::POST, of("host-key/accept"), json!({"fingerprint": print(&refused)})),
        (&bob, Method::DELETE, of("host-key"), json!({})),
        (&bob, Method::POST, of("machine-tokens"), for_the_tunnel("backup")),
        (&bob, Method::DELETE, of(&format!("machine-tokens/{tunnels_token}")), json!({})),
        (&bob, Method::POST, "/api/auth/tokens".into(), token("desk")),
        (&bob, Method::DELETE, format!("/api/auth/tokens/{bobs_token}"), json!({})),
        (&bob, Method::DELETE, format!("/api/recordings/{recording}"), json!({})),
        (&eve, Method::POST, of("access-requests"), more),
        (&bob, Method::POST, format!("/api/reverse/access-requests/{asked}/deny"), json!({})),
        (&kim, Method::DELETE, format!("/api/reverse/access-requests/{asked}"), json!({})),
        // 誰能用它。/ Who may use it.
        (&bob, Method::POST, format!("/api/reverse/access-requests/{asked}/approve"), json!({})),
        (&bob, Method::PATCH, format!("{LOGINS}/{pi}"), json!({"username": "ops"})),
        (&bob, Method::DELETE, format!("{LOGINS}/{root}"), json!({})),
        (&bob, Method::POST, format!("/tunnels/share/{nas}"), json!({"shared_with_user_id": anns, "permission_type": "view", "allowed_target_username_ids": [pi]})),
        (&bob, Method::PATCH, format!("/tunnels/share/{nas}/{kims}/allowed-usernames"), json!({"allowed_target_username_ids": [pi, root]})),
        (&bob, Method::PATCH, format!("/tunnels/share/{nas}/{kims}/expiry"), json!({"expires_at": "2099-01-01"})),
        (&bob, Method::PATCH, format!("/tunnels/update-permission/{nas}/{kims}"), json!({"permission_type": "edit"})),
        (&bob, Method::DELETE, format!("/tunnels/unshare/{nas}/{kims}"), json!({})),
        (&bob, Method::POST, of("group-shares"), json!({"group_id": night})),
        (&bob, Method::PATCH, of(&format!("group-shares/{shared}")), json!({"permission_type": "edit"})),
        (&bob, Method::DELETE, of(&format!("group-shares/{shared}")), json!({})),
        (&bob, Method::POST, format!("/api/user/groups/{crew}/members"), json!({"add": [nats]})),
        (&ann, Method::DELETE, format!("/api/user/groups/{crew}/membership"), json!({})),
        (&bob, Method::DELETE, format!("/api/user/groups/{crew}"), json!({})),
        (&nat, Method::POST, format!("/api/access/share-groups/{ops}/members"), json!({"add": [kims]})),
        (&nat, Method::DELETE, format!("/api/access/share-groups/{ops}"), json!({})),
        // 全站的 webhook，和退出它。/ Site-wide webhooks, and opting out of one.
        (&nat, Method::POST, "/api/webhooks".into(), json!({"scope": "site", "url": "http://127.0.0.1:9/two", "events": ["tunnel.offline"]})),
        (&nat, Method::PATCH, format!("/api/webhooks/{pager}"), json!({"name": "ops", "all_tunnels": false, "tunnel_ids": [nas], "headers": [{"name": "X-Team", "value": "ops"}]})),
        (&nat, Method::POST, format!("/api/webhooks/{pager}/secret"), json!({})),
        (&nat, Method::DELETE, format!("/api/webhooks/{pager}"), json!({})),
        (&bob, Method::PUT, format!("/api/webhooks/{pager}/optout"), json!({"tunnel_ids": [nas]})),
        (&bob, Method::DELETE, format!("/api/webhooks/{quiet}/optout"), json!({})),
        (&bob, Method::DELETE, format!("{KEYS}/{nas}"), json!({})),
    ] {
        let before = everything(&app).await;
        let r = app.request(method.clone(), &path, Some(token), Some(body)).await;
        let changed = different(&before, &everything(&app).await);
        if !r.status.is_server_error() || !changed.is_empty() || !film.exists() {
            wrong.push(format!("{method} {path}: {} {}, changed: {changed:#?}", r.status, r.text));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Telepy 為了安全自己收回的不等日誌，跟人做的改動不一樣：設定的人停用了，他設的重掃、他建的通道 token 都停；時間到了的分享和暫時的帳號也收掉。
/// 日誌寫得進去的話，收回的和說它的那一行是同一次提交；寫不進資料庫，就只在文字檔裡。
/// What Telepy takes back by itself, to be safe, doesn't wait for the log, unlike what people change: whoever made them was disabled, so the rescan they set and
/// the tunnel token they made both end; and a share and a temporary account whose time has come are over. While the log takes lines, what is taken back and the
/// line that tells of it are one commit; when the database refuses them, they are in the text file only.
#[tokio::test]
async fn what_telepy_takes_back_by_itself_does_not_wait_for_the_log() {
    for refused in [false, true] {
        telepy_takes_back(refused).await;
    }
}

async fn telepy_takes_back(refused: bool) {
    let app = common::spawn().await;
    let db = &app.state.db;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let (lee, kim) = (app.login("lee", "pw").await, app.login("kim", "pw").await);
    app.login("eve", "pw").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let (pi, root) = (login(&app, &bob, nas, "pi").await, login(&app, &bob, nas, "root").await);
    let bobs = user_id(&app, "bob").await;
    for (who, level) in [("lee", Permission::Admin), ("kim", Permission::View), ("eve", Permission::View)] {
        share(&app.state, nas, bobs, user_id(&app, who).await, level, &[pi]).await;
    }
    let of = |what: &str| format!("/api/reverse/server/{nas}/{what}");
    said(&app, &lee, Method::PUT, &of("lan/schedule"), json!({"every_secs": 86_400, "username": "pi"})).await;
    said(&app, &lee, Method::POST, &of("machine-tokens"), json!({"name": "ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "2099-01-01T00:00:00Z"})).await;
    let asked = app.post(&of("access-requests"), Some(&kim), json!({"account_ids": [root], "duration_secs": 3600})).await.json["id"].clone();
    said(&app, &bob, Method::POST, &format!("/api/reverse/access-requests/{asked}/approve"), json!({})).await;
    for sql in [
        "UPDATE tunnels_tunnelsharingallowedusername SET expires_at = '2020-01-01 00:00:00.000000' WHERE expires_at IS NOT NULL",
        "UPDATE tunnels_tunnelsharing SET expires_at = '2020-01-01 00:00:00.000000' WHERE shared_with_id = (SELECT id FROM auth_user WHERE username = 'eve')",
        "UPDATE telepy_lan_schedule SET next_at = '2020-01-01 00:00:00.000000'",
        "UPDATE auth_user SET is_active = 0 WHERE username = 'lee'",
    ] {
        sqlx::query(sql).execute(&db.write).await.unwrap();
    }
    if refused {
        // 磁碟滿了就會這樣：連那個改動一起退掉。/ What a full disk does: the change itself is taken back too.
        sqlx::query("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event BEGIN SELECT RAISE(ROLLBACK, 'no room'); END").execute(&db.write).await.unwrap();
    }

    let commits = Commits::watch(&app).await;
    let ((over, ended), lines) = lines_of(&app, async {
        let over = settle_due(&app.state).await.unwrap();
        run_once(&app.state).await;
        (over, telepy_server::api::machine_tokens::sweep(&app.state, Some(nas)).await.unwrap())
    })
    .await;
    let left = (db::lan::schedule(db, nas).await.unwrap().is_some(), db::api_tokens::live_machine_with_creator(db, Some(nas)).await.unwrap().len());
    assert_eq!((over.shares, over.temporary, ended, left), (1, 1, 1, (false, 0)), "refused: {refused}");
    let has: Vec<(String, i64)> = sqlx::query_as(
        "SELECT u.username, COUNT(a.tunnel_sharing_id) FROM tunnels_tunnelsharing s JOIN auth_user u ON u.id = s.shared_with_id LEFT JOIN tunnels_tunnelsharingallowedusername a ON a.tunnel_sharing_id = s.id \
         WHERE s.tunnel_id = ? GROUP BY 1 ORDER BY 1",
    )
    .bind(nas)
    .fetch_all(&db.read)
    .await
    .unwrap();
    assert_eq!(has, [("kim".to_string(), 1), ("lee".to_string(), 1)], "eve's share is over, and kim is back to one account");
    let text = std::fs::read_to_string(&app.state.config.ssh_logs_path).unwrap();
    for line in [
        "  eve's own share of \"nas\" expired\n",
        "  temporary access for kim ended: root\n",
        "  Scheduled LAN scan removed: the person who set it is no longer active\n",
        "  Telepy itself revoked the tunnel token \"ci\" (",
    ] {
        assert_eq!(text.matches(line).count(), 1, "{line}: {text}");
        let told = lines.iter().filter(|(_, said)| format!("  {said}\n").starts_with(line)).count();
        assert_eq!(told, usize::from(!refused), "refused: {refused}, {line}: {lines:?}");
    }
    if !refused {
        // 兩個到期是同一次收掉的，所以那一次有兩行。/ The two that ran out were ended in one go, so that commit has two lines.
        let gone = [("tunnels_tunnelsharing", 2), ("tunnels_tunnelsharingallowedusername", 2), ("telepy_lan_schedule", 1), ("telepy_api_token", 1)];
        assert_eq!(gone.map(|(table, _)| (table, commits.told(table))), gone.map(|(table, lines)| (table, vec![lines])), "each in one commit with its lines");
    }
}

/// 每一張記著是哪條通道的表，和那一欄叫什麼。/ Every table that says which tunnel a row is about, and the column that does.
async fn about_a_tunnel(app: &TestApp) -> Vec<(String, String)> {
    let sql = "SELECT t.name, c.name FROM sqlite_master t, pragma_table_info(t.name) c \
               WHERE t.type = 'table' AND c.name IN ('tunnel_id', 'reverse_server_id', 'machine_tunnel_id') ORDER BY t.name";
    sqlx::query_as(sql).fetch_all(&app.state.db.read).await.unwrap()
}

async fn rows_about(app: &TestApp, tunnel: i64, (table, column): &(String, String)) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM \"{table}\" WHERE \"{column}\" = ?")).bind(tunnel).fetch_one(&app.state.db.read).await.unwrap()
}

/// 每一張這種表都有這條通道的一列：還沒有的就放一列，其他欄位隨便填。/ Every such table has a row about this tunnel: one is put where there is none, its other columns filled with anything.
async fn a_row_everywhere(app: &TestApp, tunnel: i64) {
    for about in &about_a_tunnel(app).await {
        if rows_about(app, tunnel, about).await > 0 {
            continue;
        }
        let (table, about) = about;
        let columns: Vec<(String, String, bool)> = sqlx::query_as("SELECT name, lower(type), \"notnull\" OR pk > 0 FROM pragma_table_info(?)").bind(table).fetch_all(&app.state.db.read).await.unwrap();
        let row = columns.iter().enumerate().filter_map(|(n, (name, of, needed))| {
            let value = match (name.as_str(), of.as_str()) {
                (name, _) if name == about => tunnel.to_string(),
                ("id", _) => return None,
                _ if !needed => return None,
                ("scope", _) => "'tunnel'".into(),
                (_, "datetime") => "'2026-12-01 00:00:00.000000'".into(),
                (_, of) if of.contains("int") || of == "bool" => (7000 + n).to_string(),
                _ => format!("'filler {n}'"),
            };
            Some((format!("\"{name}\""), value))
        });
        let (names, values): (Vec<String>, Vec<String>) = row.unzip();
        let put = format!("INSERT INTO \"{table}\" ({}) VALUES ({})", names.join(", "), values.join(", "));
        sqlx::query(&put).execute(&app.state.db.write).await.unwrap_or_else(|e| panic!("{put}: {e}"));
    }
}

/// 通道、屬於它的一切、和說這件事的每一行，是同一筆寫入：有一行寫不進去，就什麼都還在，連它的 token 和 App 都是。真的刪掉之後，只剩下面這些紀錄還提到它。
/// 以後多一張記著通道的表而刪的時候沒有人清，這裡就會紅。
/// A tunnel, everything that belongs to it and every line about it are one write: when one of the lines can't be written it is all still there, its
/// tokens and apps included. Once it is really deleted, only the records below still name it. A table added later that names tunnels, and that
/// nobody clears when one is deleted, turns this red.
#[tokio::test]
async fn a_tunnel_goes_with_everything_it_had_or_not_at_all() {
    let app = common::spawn().await;
    let db = &app.state.db;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    login(&app, &bob, nas, "pi").await;
    let token = |name: &str| json!({"name": name, "scopes": ["tunnels:read"], "expires_at": "2099-01-01T00:00:00Z"});
    let (mut on_it, mut for_it) = (token("backup"), token("laptop"));
    on_it["account"] = json!("pi");
    for_it["tunnel_ids"] = json!([nas]);
    said(&app, &bob, Method::POST, &format!("/api/reverse/server/{nas}/machine-tokens"), on_it).await;
    said(&app, &bob, Method::POST, "/api/auth/tokens", for_it).await;
    common::mcp::oauth_token(&app, &bob, "tunnels:read", json!([nas])).await;
    a_row_everywhere(&app, nas).await;

    let gone = format!("{KEYS}/{nas}?revoke_grants=true");
    for kind in ["tunnel_deleted", "machine_token", "connected_app"] {
        let refuse = format!("CREATE TRIGGER no_line BEFORE INSERT ON telepy_gateway_event WHEN NEW.event = '{kind}' BEGIN SELECT RAISE(ABORT, 'no room'); END");
        sqlx::query(&refuse).execute(&db.write).await.unwrap();
        let before = everything(&app).await;
        let r = app.delete(&gone, Some(&bob)).await;
        let changed = different(&before, &everything(&app).await);
        assert!(r.status.is_server_error() && changed.is_empty(), "{kind}: {} {}, changed: {changed:#?}", r.status, r.text);
        sqlx::query("DROP TRIGGER no_line").execute(&db.write).await.unwrap();
    }

    let (_, lines) = said(&app, &bob, Method::DELETE, &gone, json!({})).await;
    let [deleted, revoked, ended] = &lines[..] else { panic!("{lines:#?}") };
    // 兩把：每張表都有一列，記著裝過的金鑰的那兩張也是。/ Two: every table has a row, and so do the two that hold which keys were installed.
    assert_eq!(deleted, &line("tunnel_deleted", "bob deleted the tunnel nas (reverse port 41001); 2 keys may still be on the device")[0]);
    assert!(revoked.0 == "machine_token" && revoked.1.starts_with("bob revoked the tunnel token \"backup\" (") && revoked.1.ends_with(") because the tunnel was deleted"), "{revoked:?}");
    assert_eq!(ended, &line("connected_app", "the app \"Test Agent\" (sign-in 1) of bob ended: the last tunnel it was for, nas, was deleted")[0]);
    let mut left = Vec::new();
    for about in about_a_tunnel(&app).await {
        if rows_about(&app, nas, &about).await > 0 {
            left.push(about.0);
        }
    }
    let records = ["telepy_ai_audit_event", "telepy_api_call", "telepy_api_token", "telepy_device_install_retired", "telepy_gateway_event", "telepy_machine_identity"];
    assert_eq!(left, records, "what still names a tunnel that is gone");
    let limited: Vec<(String, Option<String>)> = sqlx::query_as("SELECT name, tunnel_ids FROM telepy_api_token UNION ALL SELECT 'the app', tunnel_ids FROM telepy_oauth_grant ORDER BY 1").fetch_all(&db.read).await.unwrap();
    assert_eq!(limited, ["backup", "laptop", "the app"].map(|name| (name.to_string(), Some("[]".to_string()))), "limited to no tunnel now, which is not the same as every tunnel");
}

/// 一行記的是它的通道那時候的號碼：換了號碼就是新的那個，刪掉的那一行也還有。
/// A line keeps the number its tunnel had by then: the new one once it has changed, and the last line has it too.
#[tokio::test]
async fn a_line_keeps_the_number_its_tunnel_had() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    login(&app, &bob, nas, "pi").await;
    said(&app, &bob, Method::PATCH, &format!("{KEYS}/{nas}"), json!({"reverse_port": 41002})).await;
    said(&app, &bob, Method::PUT, &format!("/api/reverse/server/{nas}/labels"), json!({"labels": ["prod"]})).await;
    share(&app.state, nas, user_id(&app, "bob").await, user_id(&app, "nat").await, Permission::View, &[]).await;
    said(&app, &bob, Method::DELETE, &format!("{KEYS}/{nas}"), json!({})).await;
    let lines: Vec<(String, Option<i64>)> = sqlx::query_as("SELECT event, port FROM telepy_gateway_event WHERE tunnel_id = ? ORDER BY id").bind(nas).fetch_all(&app.state.db.read).await.unwrap();
    let want = [("tunnel_created", 41001), ("login_account", 41001), ("reverse_port_changed", 41002), ("tunnel_changed", 41002), ("share", 41002), ("tunnel_deleted", 41002)];
    assert_eq!(lines, want.map(|(kind, port)| (kind.to_string(), Some(port))));
}

/// 兩個人同一刻送出一樣的改動：先寫的那個改了，後寫的那個什麼都沒改到，所以只有一行。比的是輪到它寫的那一刻，不是它開始看的時候。
/// Two send the same change in the same moment: the first to write changes it, the second changes nothing, so there is one line. What is compared is
/// how it was when its turn to write came, not when it began to look.
#[tokio::test]
async fn the_same_change_twice_at_once_is_told_once() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let pi = login(&app, &bob, nas, "pi").await;
    let of = |what: &str| format!("/api/reverse/server/{nas}/{what}");
    let printer = of(&format!("lan/hosts/{}", app.post(&of("lan/hosts"), Some(&bob), json!({"address": "192.168.1.5"})).await.json["id"]));
    let told = async || -> Vec<(String, i64, String)> { sqlx::query_as("SELECT event, tunnel_id, message FROM telepy_gateway_event ORDER BY id").fetch_all(&app.state.db.read).await.unwrap() };
    let (ok, done, gone) = (StatusCode::OK, StatusCode::NO_CONTENT, StatusCode::NOT_FOUND);
    for (method, path, body, answers, kind, want) in [
        (Method::PATCH, format!("{KEYS}/{nas}"), json!({"host_friendly_name": "nas2"}), [ok, ok], "tunnel_changed", "the tunnel nas: name nas → nas2"),
        (Method::PUT, of("labels"), json!({"labels": ["prod"]}), [ok, ok], "tunnel_changed", "the tunnel nas2: labels: added prod"),
        (Method::PATCH, of("default-username"), json!({"default_username_id": pi}), [ok, ok], "tunnel_changed", "the tunnel nas2: default account none → pi"),
        (Method::PATCH, printer.clone(), json!({"label": "printer"}), [ok, ok], "lan_host", "the LAN host 192.168.1.5 behind nas2: name none → \"printer\""),
        (Method::PUT, of("recording"), json!({"enabled": true}), [ok, ok], "recording_setting", "tunnel nas2: now records web terminal sessions"),
        (Method::PUT, of("terminal-detach"), json!({"policy": "never"}), [ok, ok], "terminal_detach_setting", "tunnel nas2: web terminal shells now end as soon as the browser drops"),
        (Method::PUT, of("lan/schedule"), json!({"every_secs": 86_400}), [ok, ok], "lan_schedule", "bob set a LAN rescan of nas2 every day"),
        (Method::DELETE, of("lan/schedule"), json!({}), [done, done], "lan_schedule", "bob stopped the LAN rescans of nas2"),
        (Method::DELETE, printer, json!({}), [done, gone], "lan_host", "bob removed the LAN host 192.168.1.5 (\"printer\") behind nas2"),
    ] {
        let before = told().await.len();
        let writer = app.state.db.write.acquire().await.unwrap();
        let release = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(writer);
        };
        let send = || app.request(method.clone(), &path, Some(&bob), Some(body.clone()));
        let (one, other, ()) = tokio::join!(send(), send(), release);
        let mut statuses = [one.status, other.status];
        statuses.sort();
        assert_eq!(statuses, answers, "{method} {path}: {} {}", one.text, other.text);
        let want = if want.starts_with("bob ") { want.to_string() } else { format!("bob changed {want}") };
        assert_eq!(told().await[before..], [(kind.to_string(), nas, want)], "{method} {path}");
    }
    let now = db::tunnels::by_id(&app.state.db, nas).await.unwrap().unwrap();
    assert_eq!((now.host_friendly_name.as_str(), now.default_username_id, now.record_sessions, now.terminal_detach_policy.as_str()), ("nas2", Some(pi), true, "never"));
}

/// 把一個登入帳號設成預設的，同一刻它被刪掉：兩件事一前一後，預設不會指著一個不在的帳號，日誌照發生的順序說。
/// A login account is made the default while it is being removed: one after the other, so the default never points at an account that is gone, and the
/// log tells both in the order they happened.
#[tokio::test]
async fn the_default_account_is_set_while_it_is_being_removed() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    for (name, port, whole) in [("nas", 41001, false), ("den", 41002, true)] {
        let id = tunnel(&app, &bob, name, port).await;
        let pi = login(&app, &bob, id, "pi").await;
        let (path, body) = if whole { (format!("{KEYS}/{id}"), json!({"default_username": pi})) } else { (format!("/api/reverse/server/{id}/default-username"), json!({"default_username_id": pi})) };
        let after = async |ms: u64| tokio::time::sleep(Duration::from_millis(ms)).await;
        let writer = app.state.db.write.acquire().await.unwrap();
        let release = async {
            after(150).await;
            drop(writer);
        };
        let remove = async {
            after(50).await;
            app.delete(&format!("{LOGINS}/{pi}"), Some(&bob)).await
        };
        let ((set, removed, ()), lines) = lines_of(&app, async { tokio::join!(app.patch(&path, Some(&bob), body), remove, release) }).await;
        assert!(set.status.is_success() && removed.status.is_success(), "{name}: {} {}, {} {}", set.status, set.text, removed.status, removed.text);
        let set = line("tunnel_changed", format!("bob changed the tunnel {name}: default account none → pi"));
        assert_eq!(lines, [set, line("login_account", format!("bob removed the login account pi of {name}, which was the default"))].concat());
        assert_eq!(db::tunnels::by_id(&app.state.db, id).await.unwrap().unwrap().default_username_id, None, "{name}");
    }
}

/// 兩個人同一刻結束同一個 session：結束它的是先到的那個，那一行只說他。對後到的那個來說，它也一樣結束了。
/// Two people end one session in the same moment: whoever was first ended it, and the one line names them. For the other it has ended just the same.
#[tokio::test]
async fn one_session_ended_by_two_is_told_once() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let lee = app.login("lee", "pw").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    let bobs = user_id(&app, "bob").await;
    share(&app.state, nas, bobs, user_id(&app, "lee").await, Permission::Admin, &[]).await;
    // 開著的終端機；連線還沒收掉，所以它還在清單上。/ An open terminal, still in the list because its connection hasn't closed yet.
    let _open = app.state.presence.join(Entry::new(nas, bobs, "bob", Kind::Terminal, None));
    let path = format!("/api/sessions/{}", app.state.presence.for_tunnel(nas)[0].id);
    let ((by_lee, by_nat), lines) = lines_of(&app, async { tokio::join!(app.delete(&path, Some(&lee)), app.delete(&path, Some(&nat))) }).await;
    assert_eq!([by_lee.status, by_nat.status], [StatusCode::NO_CONTENT; 2]);
    let ended = &app.state.presence.recently_ended(bobs);
    assert_eq!(ended.len(), 1);
    assert_eq!(lines, line("session_ended", format!("{} ended bob's terminal session on nas", ended[0].by)));
}

/// 定時掃描再存一次一樣的：沒有那一行，下一次也照原來的時間。port 和網段換個順序、寫了兩次，還是一樣的。真的改了，就說改了哪一樣；掃哪裡、用哪個帳號，
/// 只說變了：讀得到這一行的人不一定能看那些。
/// The same rescan saved again: no line, and the next one is when it was. Ports and subnets in another order, or written twice, are still the same. A real
/// change says which part it was; where it looks and with which account are only said to have changed, for not everybody who reads the line may see those.
#[tokio::test]
async fn the_same_rescan_saved_again_keeps_its_time() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    for account in ["pi", "root"] {
        login(&app, &bob, nas, account).await;
    }
    let path = format!("/api/reverse/server/{nas}/lan/schedule");
    let daily = json!({"every_secs": 86_400, "ports": [80, 22, 80], "subnets": ["192.168.1.9/24", "10.0.0.0/30"], "username": "pi"});
    let with = |changes: Value| {
        let mut asked = daily.clone();
        asked.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        asked
    };
    let set = async |asked: Value| said(&app, &bob, Method::PUT, &path, asked).await.1;
    let kept = async || format!("{:?}", db::lan::schedule(&app.state.db, nas).await.unwrap().unwrap());
    assert_eq!(set(daily.clone()).await, line("lan_schedule", "bob set a LAN rescan of nas every day"));
    let first = kept().await;
    for asked in [daily.clone(), with(json!({"ports": [22, 80], "subnets": ["10.0.0.0/30", "192.168.1.0/24", "10.0.0.1/30"]}))] {
        assert_eq!(set(asked).await, vec![]);
        assert_eq!(kept().await, first);
    }
    for (changes, there, back) in [
        (json!({"every_secs": 3600}), "every day → every hour", "every hour → every day"),
        (json!({"ports": [22]}), "ports changed", "ports changed"),
        (json!({"subnets": ["10.0.0.0/30"]}), "subnets changed", "subnets changed"),
        (json!({"username": "root"}), "account changed", "account changed"),
        (json!({"identify": false}), "no longer recognises web pages", "now recognises web pages"),
        (json!({"every_secs": 43_200, "ports": null}), "every day → every 12 h; ports changed", "every 12 h → every day; ports changed"),
    ] {
        for (asked, want) in [(with(changes), there), (daily.clone(), back)] {
            assert_eq!(set(asked).await, line("lan_schedule", format!("bob changed the LAN rescan of nas: {want}")));
        }
    }
}

/// 設定掃描的人不再管這條通道：Telepy 停掉它，兩輪撞在一起也只說一次。可是它看到之後才有人重新設定的那個，不是它該停的；讀不到那個人，也不等於人不在了。
/// Whoever set a rescan no longer manages the tunnel: Telepy stops it, and tells it once even when two passes meet. One that somebody set anew since it
/// looked isn't its to stop, and not being able to read the person is not the same as their being gone.
#[tokio::test]
async fn a_rescan_nobody_answers_for_is_stopped_once() {
    let app = common::spawn().await;
    let (_, bob) = app.admin_and_user("nat", "bob").await;
    let lee = app.login("lee", "pw").await;
    let nas = tunnel(&app, &bob, "nas", 41001).await;
    login(&app, &bob, nas, "pi").await;
    let (bobs, lees) = (user_id(&app, "bob").await, user_id(&app, "lee").await);
    let path = format!("/api/reverse/server/{nas}/lan/schedule");
    let kept = async || db::lan::schedule(&app.state.db, nas).await.unwrap().map(|s| (s.user_id, s.every_secs));
    // lee 設的、已經到期，而通道不再分享給 lee。/ Set by lee and due, and the tunnel is no longer shared with lee.
    let left_by_lee = async || {
        share(&app.state, nas, bobs, lees, Permission::Admin, &[]).await;
        said(&app, &lee, Method::PUT, &path, json!({"every_secs": 86_400})).await;
        common::change(&app.state, bobs, Change::End { tunnel: nas, person: lees }).await;
        sqlx::query("UPDATE telepy_lan_schedule SET next_at = '2020-01-01 00:00:00.000000'").execute(&app.state.db.write).await.unwrap();
    };

    left_by_lee().await;
    let (_, lines) = lines_of(&app, async { tokio::join!(run_once(&app.state), run_once(&app.state)) }).await;
    assert_eq!((lines, kept().await), (line("lan_schedule", "Scheduled LAN scan removed: lee no longer manages the tunnel"), None));

    left_by_lee().await;
    let writer = app.state.db.write.acquire().await.unwrap();
    let look = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        tokio::join!(run_once(&app.state), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(writer);
        })
    };
    let ((r, _), lines) = lines_of(&app, async { tokio::join!(app.put(&path, Some(&bob), json!({"every_secs": 604_800})), look) }).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 之後用的是 bob 的權限，也說出來。/ From then on it scans as bob, and the line says so.
    assert_eq!((lines, kept().await), (line("lan_schedule", "bob changed the LAN rescan of nas: every day → every week; runs as lee → bob"), Some((bobs, 604_800))));

    left_by_lee().await;
    let named = async |from: &str, to: &str| sqlx::query(&format!("ALTER TABLE {from} RENAME TO {to}")).execute(&app.state.db.write).await.unwrap();
    named("auth_user", "not_readable").await;
    let (_, lines) = lines_of(&app, run_once(&app.state)).await;
    named("not_readable", "auth_user").await;
    assert_eq!((lines, kept().await), (vec![], Some((lees, 86_400))));
}
