//! 隧道名稱 = ssh 的主機名稱（SSH lab）：建立（精靈、API）與改名都照 [`telepy_server::tunnel_name`] 的規則、不分大小寫
//! 唯一；舊的、不合規則的名稱照樣能改其他欄位，產生的 ssh config 改用 `localhost:<號碼>`，筆電照樣連得上。
//! Tunnel names are ssh host names: creating (wizard, API) and renaming follow the rule and are unique ignoring case;
//! an older non-conforming name still edits its other fields, and its generated ssh config uses `localhost:<number>`
//! so a laptop still gets through.
use crate::common;

use axum::http::StatusCode;
use common::lab::Lab;
use serde_json::json;
use telepy_server::db::{self, tunnels::NewTunnel};

/// 精靈建立一條隧道（拿一次性 token 再建立）。/ Create a tunnel through the wizard (issue token, then create).
async fn wizard(app: &common::TestApp, name: &str, key: &str, token: &str) -> common::Resp {
    let issue = app.get("/api/reverse/issue/token", Some(token)).await.json["token"].as_str().unwrap().to_string();
    app.post(&format!("/api/reverse/create/key/{issue}"), Some(token), json!({"host_friendly_name": name, "key": key})).await
}

#[tokio::test]
async fn names_are_ssh_host_names_and_unique_ignoring_case() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;

    // 精靈：空白、`-` 開頭、`@` 被擋；數字開頭可以。/ The wizard: spaces, a leading '-', '@' refused; a digit may start.
    for (i, bad) in ["My Box", "-box", "pi@box", "客廳"].into_iter().enumerate() {
        let r = wizard(app, bad, &lab.keygen(&format!("k-bad-{i}")).public, &alice.token).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.text);
        assert!(r.text.contains("SSH host name"), "{bad}: {}", r.text);
    }
    // 只有數字的也被擋（會被讀成通道的號碼），說的是這個原因；數字開頭、裡面有別的字可以。
    // Digits alone are refused too (they would read as a tunnel's number), and that is the reason given; a digit may
    // start a name that has something else in it.
    for (i, digits) in ["42", "007"].into_iter().enumerate() {
        let r = wizard(app, digits, &lab.keygen(&format!("k-digits-{i}")).public, &alice.token).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{digits}: {}", r.text);
        assert!(r.text.contains("digits alone") && r.text.contains("tunnel's number"), "{digits}: {}", r.text);
    }
    let r = wizard(app, "3d-printer", &lab.keygen("k-3d").public, &alice.token).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = wizard(app, "MyBox", &lab.keygen("k-mybox").public, &alice.token).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let mybox = r.json["id"].as_i64().unwrap();

    // 只差大小寫 = 同一個名稱（ssh 連線時轉小寫），別人也不能用。/ Case-only differences are the same name, for anyone.
    let r = wizard(app, "mybox", &lab.keygen("k-mybox-bob").public, &bob.token).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.text.contains("already exists"), "{}", r.text);

    // 精靈的預檢：不合規則的原因與（不分大小寫的）重複。/ The wizard's pre-check: the rule's code and case-insensitive taken.
    let issue = app.get("/api/reverse/issue/token", Some(&bob.token)).await.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&bob.token), json!({"host_friendly_name": "my box", "key": lab.keygen("k-dup").public})).await;
    assert_eq!(r.json["host_friendly_name_problem"], "name_chars", "{}", r.text);
    let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&bob.token), json!({"host_friendly_name": "42", "key": lab.keygen("k-dup-digits").public})).await;
    assert_eq!(r.json["host_friendly_name_problem"], "name_digits", "{}", r.text);
    let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&bob.token), json!({"host_friendly_name": "MYBOX", "key": lab.keygen("k-dup2").public})).await;
    assert_eq!(r.json["host_friendly_name_exists"], true, "{}", r.text);
    assert!(r.json["host_friendly_name_problem"].is_null(), "{}", r.text);

    // 一般的建立 API：欄位錯誤。/ The plain create API: a field error.
    let r = app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "web 01", "key": lab.keygen("k-web").public, "reverse_port": 30201})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["host_friendly_name"][0].as_str().unwrap().contains("letters, digits"), "{}", r.text);
    let r = app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "2026", "key": lab.keygen("k-year").public, "reverse_port": 30202})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["host_friendly_name"][0].as_str().unwrap().contains("digits alone"), "{}", r.text);

    // 改名：同樣的規則；只改自己的大小寫可以。/ Renaming: the same rule; changing only your own case is fine.
    let r = app.patch(&format!("/api/reverse/server/keys/{mybox}"), Some(&alice.token), json!({"host_friendly_name": "my box"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["host_friendly_name"].is_array(), "{}", r.text);
    let r = app.patch(&format!("/api/reverse/server/keys/{mybox}"), Some(&alice.token), json!({"host_friendly_name": "42"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["host_friendly_name"][0].as_str().unwrap().contains("digits alone"), "{}", r.text);
    let r = app.patch(&format!("/api/reverse/server/keys/{mybox}"), Some(&alice.token), json!({"host_friendly_name": "3D-Printer"})).await;
    assert!(r.text.contains("already exists"), "another tunnel's name in other case: {}", r.text);
    let r = app.patch(&format!("/api/reverse/server/keys/{mybox}"), Some(&alice.token), json!({"host_friendly_name": "mybox"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["host_friendly_name"], "mybox");

    // 一鍵加入的名稱也是。/ The one-command join's name too.
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "living room"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "MYBOX"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "taken ignoring case: {}", r.text);
    let r = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "42"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.text.contains("digits alone"), "{}", r.text);
}

#[tokio::test]
async fn an_older_name_keeps_working_through_the_generated_config() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine("oldname", &[("ubuntu", &[&lab.service, &alice.key])], false).await;
    // 規則之前建立的名稱（直接寫 DB，跟升級前一樣）。/ A name from before the rule (written straight to the DB).
    let dev = lab.device(&alice, "Living Room #2", &m).await;
    lab.username(&alice, &dev, "ubuntu").await;

    let (cfg, alias) = lab.generated_ssh_config(&alice, &dev, "ubuntu").await;
    let text = std::fs::read_to_string(&cfg).unwrap();
    assert!(text.contains("HostName localhost\n") && text.contains(&format!("Port {} \n", dev.reverse_port)), "{text}");
    assert!(!text.contains("HostName Living"), "{text}");
    let r = lab.ssh_with_config(&cfg, &alias, "whereami").await;
    assert_eq!(r.stdout, "ubuntu@oldname", "{r:?}");

    // 舊名稱還能改其他欄位（沒改名就不檢查）。/ Other fields of an older name can still be edited.
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token), json!({"description": "kept", "host_friendly_name": "Living Room #2"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["description"], "kept");

    // 規則之前也可能有只差大小寫的兩條：都還在，DB 本身不擋。/ Case twins from before the rule both still exist.
    let twin = db::tunnels::create(&lab.app.state.db, NewTunnel { user_id: alice.id, host_friendly_name: "living room #2", key: &lab.keygen("twin").public, reverse_port: 30999, description: None }).await;
    assert!(twin.is_ok(), "{twin:?}");
}

/// 「新名稱不能只有數字」之前就叫 `42` 的通道，以及 ssh 會改寫的其他數字寫法（`1.2`）：ssh 把 `HostName 42` 當成位址
/// `0.0.0.42` 往下傳，閘道不認得，所以產生的設定跟其他舊名稱一樣走號碼，筆電才連得上（這個測試第一版要的是
/// `HostName 42`，結果就是連不上）。其他欄位照舊能改，不必改名；只有把別條改成這種名稱才被擋。
/// A tunnel called `42` from before "a new name is not digits alone", and another numeric form ssh rewrites (`1.2`):
/// ssh hands `HostName 42` on as the address `0.0.0.42`, which the gateway does not know, so the generated config goes
/// by the number like any other older name, and that is what lets the laptop through (the first version of this test
/// wanted `HostName 42`, and the connection failed). Other fields can still be edited and no rename is needed; only
/// giving such a name to a tunnel is refused.
#[tokio::test]
async fn a_name_ssh_reads_as_an_address_connects_by_its_number() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine("digits", &[("ubuntu", &[&lab.service, &alice.key])], false).await;
    let dev = lab.device(&alice, "42", &m).await;
    lab.username(&alice, &dev, "ubuntu").await;

    let (cfg, alias) = lab.generated_ssh_config(&alice, &dev, "ubuntu").await;
    let text = std::fs::read_to_string(&cfg).unwrap();
    assert!(text.contains("HostName localhost\n") && text.contains(&format!("Port {} \n", dev.reverse_port)) && !text.contains("HostName 42"), "{text}");
    let r = lab.ssh_with_config(&cfg, &alias, "whereami").await;
    assert_eq!(r.stdout, "ubuntu@digits", "{r:?}");

    // `1.2` 是合規則的名稱（現在也還能取），但 ssh 會把它改寫成 `1.0.0.2`：一樣走號碼。
    // `1.2` follows the rule (and can still be given), but ssh rewrites it as `1.0.0.2`: by the number as well.
    let m2 = lab.machine("dotted", &[("ubuntu", &[&lab.service, &alice.key])], false).await;
    let dotted = lab.device(&alice, "1.2", &m2).await;
    lab.username(&alice, &dotted, "ubuntu").await;
    let (cfg2, alias2) = lab.generated_ssh_config(&alice, &dotted, "ubuntu").await;
    let text = std::fs::read_to_string(&cfg2).unwrap();
    assert!(text.contains("HostName localhost\n") && !text.contains("HostName 1.2"), "{text}");
    let r = lab.ssh_with_config(&cfg2, &alias2, "whereami").await;
    assert_eq!(r.stdout, "ubuntu@dotted", "{r:?}");

    // 主機名稱就叫 `localhost` 的機器加入後也叫這個名字，而閘道把 `localhost` 當成「照號碼找」：寫成 `localhost` / 22 的
    // 設定找不到通道，所以一樣要寫它的號碼。
    // A machine whose hostname is `localhost` joins under that name, and the gateway takes `localhost` for "by its
    // number": a config saying `localhost` / 22 finds no tunnel, so this one is written by its number as well.
    let m3 = lab.machine("looped", &[("ubuntu", &[&lab.service, &alice.key])], false).await;
    let looped = lab.device(&alice, "localhost", &m3).await;
    lab.username(&alice, &looped, "ubuntu").await;
    let (cfg3, alias3) = lab.generated_ssh_config(&alice, &looped, "ubuntu").await;
    let text = std::fs::read_to_string(&cfg3).unwrap();
    assert!(text.contains("HostName localhost\n") && text.contains(&format!("Port {} \n", looped.reverse_port)) && !text.contains("Port 22 \n") && !text.contains("Port 22\n"), "{text}");
    let r = lab.ssh_with_config(&cfg3, &alias3, "whereami").await;
    assert_eq!(r.stdout, "ubuntu@looped", "{r:?}");

    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token), json!({"description": "kept", "host_friendly_name": "42"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["description"].as_str(), r.json["host_friendly_name"].as_str()), (Some("kept"), Some("42")));
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token), json!({"host_friendly_name": "43"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
}
