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

    // 讀起來像位址的、不是字母或數字結尾的、`localhost`：每一條路都擋，說各自的原因。
    // What reads as an address, what does not end with a letter or digit, and `localhost`: refused on every path,
    // each with its own reason.
    for (i, (name, code, why)) in [("10.0.0.5", "name_address", "IP address"), ("1.2", "name_address", "IP address"), ("0x1F", "name_address", "IP address"), ("box-", "name_last_char", "End with a letter"), ("github.com-", "name_last_char", "End with a letter"), ("LocalHost", "name_localhost", "localhost")].into_iter().enumerate() {
        let r = wizard(app, name, &lab.keygen(&format!("k-shape-{i}")).public, &alice.token).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.text.contains(why), "wizard {name}: {}", r.text);
        let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&bob.token), json!({"host_friendly_name": name, "key": lab.keygen(&format!("k-shape-dup-{i}")).public})).await;
        assert_eq!((r.status, r.json["host_friendly_name_problem"].as_str()), (StatusCode::BAD_REQUEST, Some(code)), "pre-check {name}: {}", r.text);
        assert!(r.json["error"].as_str().is_some_and(|e| e.contains(why)), "pre-check {name}: {}", r.text);
        let r = app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": name, "key": lab.keygen(&format!("k-shape-api-{i}")).public, "reverse_port": 30210 + i})).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["host_friendly_name"][0].as_str().is_some_and(|m| m.contains(why)), "create {name}: {}", r.text);
        let r = app.patch(&format!("/api/reverse/server/keys/{mybox}"), Some(&alice.token), json!({"host_friendly_name": name})).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["host_friendly_name"][0].as_str().is_some_and(|m| m.contains(why)), "rename {name}: {}", r.text);
    }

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

    // `1.2`（新名稱現在也不收了，這一條是之前就有的）ssh 會把它改寫成 `1.0.0.2`：一樣走號碼。
    // `1.2` (no longer given to a new tunnel either; this one is from before) is rewritten by ssh as `1.0.0.2`: by the
    // number as well.
    let m2 = lab.machine("dotted", &[("ubuntu", &[&lab.service, &alice.key])], false).await;
    let dotted = lab.device(&alice, "1.2", &m2).await;
    lab.username(&alice, &dotted, "ubuntu").await;
    let (cfg2, alias2) = lab.generated_ssh_config(&alice, &dotted, "ubuntu").await;
    let text = std::fs::read_to_string(&cfg2).unwrap();
    assert!(text.contains("HostName localhost\n") && !text.contains("HostName 1.2"), "{text}");
    let r = lab.ssh_with_config(&cfg2, &alias2, "whereami").await;
    assert_eq!(r.stdout, "ubuntu@dotted", "{r:?}");

    // 主機名稱就叫 `localhost` 的機器以前加入後也叫這個名字（現在會叫 `device-localhost`），而閘道把 `localhost` 當成
    // 「照號碼找」：寫成 `localhost` / 22 的設定找不到通道，所以一樣要寫它的號碼。
    // A machine whose hostname is `localhost` used to join under that name (it is `device-localhost` now), and the
    // gateway takes `localhost` for "by its number": a config saying `localhost` / 22 finds no tunnel, so this one is
    // written by its number as well.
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

/// 管理員的名單（網站設定 `tunnel_names_refused`）：新伺服器一開始就列著三個程式碼代管服務；名單上的名稱（可以有 `*`、
/// 不分大小寫）建立、精靈、改名都不給，說的是名單的原因；管理員改了立刻生效，清空就什麼都不擋；壞掉的那一筆會被點名；
/// 不是管理員的人改不了。
/// The administrators' list (the site setting `tunnel_names_refused`): a new server starts with three code hosts on
/// it; a listed name (`*` allowed, case ignored) is given by neither create, the wizard nor a rename, with the list's
/// own reason; a change by an administrator holds at once and an empty list refuses nothing; a bad entry is named;
/// nobody else can change it.
#[tokio::test]
async fn administrators_keep_a_list_of_names_no_tunnel_is_given() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let listed = "does not give this name to tunnels";
    let admin = lab.admin_token.as_str();
    let set_list = |list: &'static str| async move { app.post("/api/site/settings", Some(admin), json!({"tunnel_names_refused": list})).await };
    let mut n = 0;
    let mut key = || {
        n += 1;
        lab.keygen(&format!("listed-{n}")).public
    };

    let r = app.get("/api/site/settings", Some(&lab.admin_token)).await;
    assert_eq!(r.json["values"]["tunnel_names_refused"], "github.com,gitlab.com,bitbucket.org", "{}", r.text);
    let r = wizard(app, "office-nas", &key(), &alice.token).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let nas = r.json["id"].as_i64().unwrap();

    // 預設的名單：三條路都擋，大小寫不同也一樣。/ The list a server starts with: all three paths, in any case.
    let issue = app.get("/api/reverse/issue/token", Some(&alice.token)).await.json["token"].as_str().unwrap().to_string();
    for name in ["github.com", "GitLab.com", "BITBUCKET.ORG"] {
        let r = wizard(app, name, &key(), &alice.token).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.text.contains(listed), "wizard {name}: {}", r.text);
        let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&alice.token), json!({"host_friendly_name": name, "key": key()})).await;
        assert_eq!((r.status, r.json["host_friendly_name_problem"].as_str(), r.json["host_friendly_name_exists"].as_bool()), (StatusCode::BAD_REQUEST, Some("name_refused"), Some(false)), "pre-check {name}: {}", r.text);
        let r = app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": name, "key": key(), "reverse_port": 30301})).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["host_friendly_name"][0].as_str().is_some_and(|m| m.contains(listed)), "create {name}: {}", r.text);
        let r = app.patch(&format!("/api/reverse/server/keys/{nas}"), Some(&alice.token), json!({"host_friendly_name": name})).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["host_friendly_name"][0].as_str().is_some_and(|m| m.contains(listed)), "rename {name}: {}", r.text);
    }
    // 名單沒列的照樣可以。/ What the list does not name is fine.
    let r = app.post(&format!("/api/reverse/create/key/duplicate/{issue}"), Some(&alice.token), json!({"host_friendly_name": "github.company", "key": key()})).await;
    assert!(r.status == StatusCode::OK && r.json["host_friendly_name_problem"].is_null(), "{}", r.text);

    // 管理員改名單：整理成存的樣子（小寫、去重、逗號分開），立刻生效。/ An administrator changes the list: tidied into
    // its stored form, and it holds at once.
    let r = set_list("  NAS.home\n*.Corp.Example ; nas.home, prod-*").await;
    assert_eq!((r.status, r.json["values"]["tunnel_names_refused"].as_str()), (StatusCode::OK, Some("nas.home,*.corp.example,prod-*")), "{}", r.text);
    for (name, refused) in [("nas.home", true), ("git.corp.example", true), ("a.b.Corp.Example", true), ("prod-db", true), ("corp.example", false), ("preprod-db", false), ("github.com", false)] {
        let r = wizard(app, name, &key(), &alice.token).await;
        assert_eq!(r.status == StatusCode::BAD_REQUEST && r.text.contains(listed), refused, "{name}: {}", r.text);
        assert_eq!(r.status == StatusCode::OK, !refused, "{name}: {}", r.text);
    }
    // 壞掉的那一筆會被點名，名單不變。/ A bad entry is named and the list stays as it was.
    for (list, named) in [("ok.example, my@box", "\"my@box\""), ("*", "every name"), ("a/b", "\"a/b\"")] {
        let r = set_list(list).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["tunnel_names_refused"][0].as_str().is_some_and(|m| m.contains(named)), "{list}: {}", r.text);
    }
    assert_eq!(app.get("/api/site/settings", Some(&lab.admin_token)).await.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,prod-*");
    // 送增減（管理員的面板這樣送）：照伺服器現在的名單套用。面板以為名單只有 `nas.home`，加一筆也不會把別筆蓋掉；拿掉
    // 名單上沒有的不算錯；要加的有一筆不行，就什麼都不變，那一筆會被點名。
    // A change (what the administrators' panel sends) is applied to the list the server holds now. A panel that
    // believes the list is `nas.home` alone loses nothing by adding one; removing what is not there is no error; one
    // bad entry among those added changes nothing, and it is named.
    let change = |body: serde_json::Value| async move { app.post("/api/site/settings", Some(admin), json!({"tunnel_names_refused": body})).await };
    let r = change(json!({"add": ["Wiki.Example"]})).await;
    assert_eq!((r.status, r.json["values"]["tunnel_names_refused"].as_str()), (StatusCode::OK, Some("nas.home,*.corp.example,prod-*,wiki.example")), "{}", r.text);
    let r = change(json!({"remove": ["PROD-*", "never-there"], "add": ["nas.home"]})).await;
    assert_eq!((r.status, r.json["values"]["tunnel_names_refused"].as_str()), (StatusCode::OK, Some("nas.home,*.corp.example,wiki.example")), "{}", r.text);
    for (body, named) in [(json!({"add": ["ok.example", "my@box"]}), "\"my@box\""), (json!({"add": ["*"]}), "every name"), (json!({"add": "nas.home"}), "lists of text"), (json!({"remove": [42]}), "lists of text")] {
        let r = change(body.clone()).await;
        assert!(r.status == StatusCode::BAD_REQUEST && r.json["tunnel_names_refused"][0].as_str().is_some_and(|m| m.contains(named)), "{body}: {}", r.text);
    }
    assert_eq!(app.get("/api/site/settings", Some(admin)).await.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,wiki.example");
    let r = change(json!({"remove": ["wiki.example"], "add": ["prod-*"]})).await;
    assert_eq!(r.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,prod-*", "{}", r.text);
    // 同一個請求裡還改了別的設定，而名單的增減被拒絕（加了之後太長）：別的設定也沒寫。
    // A request that also changes another setting while its change to the list is refused (too long once added):
    // the other setting is not written either.
    let filler: Vec<String> = (0..25).map(|i| format!("{}-{i:02}.example", "x".repeat(66))).collect();
    assert_eq!(change(json!({"add": filler})).await.status, StatusCode::OK);
    let before = app.get("/api/site/settings", Some(admin)).await.json["values"].clone();
    assert!(before["tunnel_names_refused"].as_str().unwrap().len() > 1900 && before["lan_scan_enabled"] == true, "{before}");
    let r = app.post("/api/site/settings", Some(admin), json!({"lan_scan_enabled": false, "tunnel_names_refused": {"add": [format!("{}.example", "y".repeat(72))]}})).await;
    assert!(r.status == StatusCode::BAD_REQUEST && r.json["tunnel_names_refused"][0].as_str().is_some_and(|m| m.contains("2000")), "{}", r.text);
    assert_eq!(app.get("/api/site/settings", Some(admin)).await.json["values"], before, "nothing of the refused request was written");
    assert_eq!(change(json!({"remove": filler})).await.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,prod-*");

    // 一起送出的兩個增減，誰也不會蓋掉誰。/ Two changes sent at once never overwrite each other.
    let (a, b) = tokio::join!(change(json!({"add": ["one.example"]})), change(json!({"add": ["two.example"]})));
    assert!(a.status == StatusCode::OK && b.status == StatusCode::OK, "{} {}", a.text, b.text);
    let both = app.get("/api/site/settings", Some(admin)).await.json["values"]["tunnel_names_refused"].as_str().unwrap().to_string();
    assert!(both.contains("one.example") && both.contains("two.example"), "{both}");
    assert_eq!(change(json!({"remove": ["one.example", "two.example"]})).await.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,prod-*");

    // 不是管理員：改不了。/ Not an administrator: no change.
    let r = app.post("/api/site/settings", Some(&alice.token), json!({"tunnel_names_refused": ""})).await;
    assert!(!r.status.is_success(), "{}", r.text);
    assert_eq!(app.get("/api/site/settings", Some(&lab.admin_token)).await.json["values"]["tunnel_names_refused"], "nas.home,*.corp.example,prod-*");
    // 寫入的那一刻再問一次：API 先問過之後名單改了、或別人拿走了只差大小寫的名稱（這裡直接叫寫入的那一步，等於 API 的
    // 檢查已經過了），照樣被擋，而且什麼都沒寫。
    // Asked once more at the moment of writing: when the list changed after the API asked, or somebody took the name
    // in another case (the writing step is called directly here, as if the API's check had passed), it is stopped all
    // the same and nothing is written.
    use telepy_server::db::tunnels::{NameStopped, TunnelPatch};
    let rename = |name: &'static str| async move {
        let patch = TunnelPatch { host_friendly_name: Some(name), key: None, reverse_port: None, description: Some(Some("written")), default_username_id: None };
        db::tunnels::update(&app.state.db, nas, patch, async |_, _, _| Ok(()), |_, _| ()).await.unwrap().map(|written| written.map(|w| w.after.host_friendly_name))
    };
    assert!(matches!(rename("git.corp.example").await, Err(NameStopped::Refused(_))));
    assert!(matches!(rename("10.0.0.5").await, Err(NameStopped::Refused(_))));
    assert_eq!(rename("PREPROD-DB").await, Err(NameStopped::Taken), "preprod-db exists in another case");
    let kept = app.get(&format!("/api/reverse/server/keys/{nas}"), Some(&alice.token)).await;
    assert_eq!((kept.json["host_friendly_name"].as_str(), kept.json["description"].as_str()), (Some("office-nas"), Some("")), "nothing was written: {}", kept.text);
    assert_eq!(rename("Office-NAS").await, Ok(Some("Office-NAS".to_string())), "its own name in another case is its own");
    assert_eq!(rename("office-nas").await, Ok(Some("office-nas".to_string())));

    // 清空 = 名單什麼都不擋（規則照舊）。/ Empty = the list refuses nothing (the rule still does).
    let r = set_list("").await;
    assert_eq!(r.json["values"]["tunnel_names_refused"], "", "{}", r.text);
    assert_eq!(wizard(app, "nas.home", &key(), &alice.token).await.status, StatusCode::OK);
    let r = wizard(app, "localhost", &key(), &alice.token).await;
    assert!(r.status == StatusCode::BAD_REQUEST && r.text.contains("localhost"), "{}", r.text);
}

/// 規則與名單之前就有的名稱照舊：叫 `10.0.0.5` 的通道照樣用名稱連（ssh 不改寫標準四段的位址），名單上的名稱
/// （`github.com`）與結尾是 `-` 的也一樣；其他欄位能改，沒人要它改名。只有取新名稱才被擋：把它改成只差大小寫的寫法也算
/// 改名。
/// Names from before the rule and the list go on as they were: a tunnel called `10.0.0.5` still connects by its name
/// (ssh leaves the canonical four parts alone), and so do a listed name (`github.com`) and one that ends with `-`;
/// their other fields can be edited and nothing asks for a rename. Only giving a name is refused, and writing such a
/// name in another case counts as giving one.
#[tokio::test]
async fn a_name_from_before_the_rule_or_the_list_goes_on_as_it_was() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    // also = 設定的回應對這個字說的話（`hosts[].also`）：它在別人電腦上還有別的意思。/ also = what a config response
    // says about the word (`hosts[].also`): it means something else on a computer.
    for (machine, name, alias, also) in [("quad", "10.0.0.5", "10.0.0.5", Some("address")), ("hosted", "github.com", "github.com", Some("listed")), ("dashed", "old-box-", "old-box", None)] {
        let m = lab.machine(machine, &[("ubuntu", &[&lab.service, &alice.key])], false).await;
        // 直接寫 DB，跟升級前就有的一樣。/ Written straight to the DB, like one from before the upgrade.
        let dev = lab.device(&alice, name, &m).await;
        lab.username(&alice, &dev, "ubuntu").await;
        let (cfg, host) = lab.generated_ssh_config(&alice, &dev, "ubuntu").await;
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains(&format!("HostName {name}\n")) && text.contains(&format!("Host {alias}\n")), "{name}: {text}");
        assert_eq!(host, alias, "{name}");
        let r = lab.ssh_with_config(&cfg, &host, "whereami").await;
        assert_eq!(r.stdout, format!("ubuntu@{machine}"), "{name}: {r:?}");
        let r = lab.app.get(&format!("/tunnels/server/config/{}", dev.tunnel_id), Some(&alice.token)).await;
        assert_eq!((r.json["hosts"][0]["alias"].as_str(), r.json["hosts"][0]["also"].as_str()), (Some(alias), also), "{name}: {}", r.json["hosts"]);
        // 沒有可說的就沒有這個欄位。/ Nothing to say = no such field.
        assert_eq!(r.json["hosts"][0].get("also").is_some(), also.is_some(), "{name}");

        let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token), json!({"description": "kept", "host_friendly_name": name})).await;
        assert_eq!((r.status, r.json["description"].as_str(), r.json["host_friendly_name"].as_str()), (StatusCode::OK, Some("kept"), Some(name)), "{name}: {}", r.text);
    }
    // 多台的設定說的一樣；問的是寫進去的那個字，所以有前綴的人就沒有這句話（`work-github.com` 沒有別的意思）。
    // The config for several says the same; the word as written is what is asked, so somebody with a prefix is told
    // nothing (`work-github.com` means nothing else).
    let marks = |json: &serde_json::Value| -> Vec<(String, Option<String>)> {
        let hosts = json["tunnels"].as_array().unwrap().iter().flat_map(|t| t["hosts"].as_array().unwrap().clone());
        hosts.map(|h| (h["alias"].as_str().unwrap().to_string(), h["also"].as_str().map(str::to_string))).collect()
    };
    let own = |pairs: &[(&str, Option<&str>)]| pairs.iter().map(|(a, m)| (a.to_string(), m.map(str::to_string))).collect::<Vec<_>>();
    let r = lab.app.get("/tunnels/server/config", Some(&alice.token)).await;
    assert_eq!(marks(&r.json), own(&[("10.0.0.5", Some("address")), ("github.com", Some("listed")), ("old-box", None)]), "{}", r.json["tunnels"]);
    let r = lab.app.post("/api/user/settings", Some(&alice.token), json!({ "ssh_alias_prefix": "work-" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.get("/tunnels/server/config", Some(&alice.token)).await;
    assert_eq!(marks(&r.json), own(&[("work-10.0.0.5", None), ("work-github.com", None), ("work-old-box", None)]), "{}", r.json["tunnels"]);
    // 管理員把名單清空：名單的那句話就沒了，位址的還在（那是規則）。/ The administrators empty the list: its word
    // goes, the one about an address stays (that is the rule).
    let r = lab.app.post("/api/user/settings", Some(&alice.token), json!({ "ssh_alias_prefix": "" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({ "tunnel_names_refused": "" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.get("/tunnels/server/config", Some(&alice.token)).await;
    assert_eq!(marks(&r.json), own(&[("10.0.0.5", Some("address")), ("github.com", None), ("old-box", None)]), "{}", r.json["tunnels"]);
    let r = lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({ "tunnel_names_refused": "github.com" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // 名單上的舊名稱改成只差大小寫的寫法 = 取新名稱：被擋。/ A listed older name written in another case is a name being
    // given: refused.
    let hosted = lab.app.get("/api/reverse/server/keys", Some(&alice.token)).await.json.as_array().unwrap().iter().find(|t| t["host_friendly_name"] == "github.com").and_then(|t| t["id"].as_i64()).unwrap();
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{hosted}"), Some(&alice.token), json!({"host_friendly_name": "GitHub.com"})).await;
    assert!(r.status == StatusCode::BAD_REQUEST && r.text.contains("does not give this name"), "{}", r.text);
}
