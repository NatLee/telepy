//! 哪把金鑰上了哪台裝置的清單、從哪條路來的、誰放的：那條通道自己的日誌都有一行，沒有變就沒有。直接加的、經由金鑰群組、經由通道群組，
//! 走的是同一條路，所以說法也只有一種。句子怎麼組由 `device_keys/told.rs` 自己的測試看；這裡看每一條路由真的說了。
//! Which key went on which device's key list, by what way and by whom: a line in that tunnel's own log, and none when nothing
//! changed. Listed directly, through a key group or through a tunnel group, there is one way of telling it. How a sentence is put
//! together is for the tests in `device_keys/told.rs`; here every route is seen to say it.
use crate::common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};

use common::lab::{sftp_server_bin, Lab, MachineOpts};
use common::wait::{self, LIMIT};
use common::{lines_of, share, TestApp};
use telepy_server::db;
use telepy_server::device_keys::authorized_keys::parse_public_key;
use telepy_server::gateway::kinds::NOT_FOR_A_TOKEN;
use telepy_server::permissions::Permission;
use telepy_server::state::AppState;

const WORK: &str = r#"through the key group "work""#;
const HOME: &str = r#"through the key group "work" given to the tunnel group "home""#;
const GROUPS: &str = "/api/reverse/user/key-groups";
const FOLDERS: &str = "/api/reverse/tunnel-groups";

/// bob 有通道和金鑰，nat 是管理員。通道後面沒有裝置，清單照樣是清單。/ bob has tunnels and keys, nat is the administrator. No device is behind the tunnels; a list is a list all the same.
struct Rig {
    app: TestApp,
    nat: String,
    bob: String,
}

struct Key {
    id: i64,
    name: &'static str,
    print: String,
}

impl Key {
    /// 日誌裡的寫法。/ How the log writes it.
    fn said(&self) -> String {
        format!("\"{}\" ({})", self.name, self.print)
    }
}

fn print(public: &str) -> String {
    parse_public_key(public).unwrap().fingerprint
}

/// 一步：請求，和它在哪條通道的日誌留下什麼。/ A step: a request, and what it leaves in which tunnel's log.
type Step = (Method, String, Value, Vec<(&'static str, String)>);

impl Rig {
    async fn start() -> Rig {
        let app = common::spawn().await;
        let (nat, bob) = app.admin_and_user("nat", "bob").await;
        Rig { app, nat, bob }
    }

    /// bob 的一把金鑰。/ A key of bob's.
    async fn key(&self, name: &'static str) -> Key {
        let public = common::device_key(name);
        let r = self.app.post("/api/reverse/user/keys", Some(&self.bob), json!({"host_friendly_name": name, "key": public})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        Key { id: r.json["id"].as_i64().unwrap(), name, print: print(&public) }
    }

    /// bob 的一條通道，清單是空的，連同它的登入帳號。/ A tunnel of bob's with an empty list, and its login accounts.
    async fn tunnel(&self, name: &str, port: i64, accounts: &[&str]) -> (i64, Vec<i64>) {
        let id = self.made("/api/reverse/server/keys", json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": port})).await["id"].as_i64().unwrap();
        let mut logins = Vec::new();
        for account in accounts {
            logins.push(self.made("/api/reverse/server/usernames", json!({"reverse_server": id, "username": account})).await["id"].as_i64().unwrap());
        }
        (id, logins)
    }

    /// bob 的一個群組。/ A group of bob's.
    async fn group(&self, kind: &str, body: Value) -> i64 {
        self.made(kind, body).await["group"]["id"].as_i64().unwrap()
    }

    async fn made(&self, path: &str, body: Value) -> Value {
        let r = self.app.post(path, Some(&self.bob), body).await;
        assert!(r.status.is_success(), "{path}: {} {}", r.status, r.text);
        r.json
    }

    /// 一步一步做，每一步留下的剛好是說好的那幾行。/ Step by step: each leaves exactly the lines it says.
    async fn walk(&self, who: &str, kind: &str, steps: Vec<Step>) {
        let token = if who == "nat" { &self.nat } else { &self.bob };
        for (method, path, body, told) in steps {
            let step = format!("{method} {path} {body}");
            let (r, lines) = lines_of(&self.app, self.app.request(method, &path, Some(token), Some(body))).await;
            assert!(r.status.is_success(), "{step}: {} {}", r.status, r.text);
            let lines: Vec<String> = lines.into_iter().filter(|(k, _)| k == kind).map(|(_, text)| text).collect();
            let told: Vec<String> = told.into_iter().map(|(tunnel, what)| format!("{who} changed the key list of {tunnel}: {what}")).collect();
            assert_eq!(lines, told, "{step}");
        }
    }

    async fn user_id(&self, name: &str) -> i64 {
        db::users::by_username(&self.app.state.db, name).await.unwrap().unwrap().id
    }

    async fn listed(&self, tunnel: i64) -> usize {
        db::device_keys::effective_entries_for_tunnel(&self.app.state.db, tunnel).await.unwrap().len()
    }

    /// 伺服器重開：記憶體裡的都沒了，資料庫還在。/ The server starts again: what was in memory is gone, the database is there.
    async fn restart(&mut self) {
        self.app.state.join.flushed().await;
        let state = AppState::new(self.app.state.config.clone(), self.app.state.db.clone()).unwrap();
        state.join.attach(state.db.clone()).await.unwrap();
        self.app.router = telepy_server::app::build(state.clone());
        self.app.state = state;
    }
}

#[tokio::test]
async fn on_the_list_and_off_it_again() {
    let rig = Rig::start().await;
    let (nas, logins) = rig.tunnel("nas", 41001, &["pi", "root"]).await;
    let (pi, root) = (logins[0], logins[1]);
    let (laptop, phone) = (rig.key("laptop").await, rig.key("phone").await);
    let (l, p) = (laptop.said(), phone.said());
    let list = format!("/api/reverse/server/{nas}/device-keys");
    let entry = format!("{list}/{}", laptop.id);
    let both = json!({"user_key_ids": [laptop.id, phone.id]});
    let nas_only = |what: String| vec![("nas", what)];
    rig.walk("bob", "device_keys", vec![
        (Method::POST, list.clone(), both.clone(), nas_only(format!("added their keys {l}, {p} for every allowed account"))),
        (Method::POST, list.clone(), both, vec![]),
        (Method::PATCH, entry.clone(), json!({"accounts": [pi]}), nas_only(format!("accounts of their key {l} every allowed account → pi"))),
        (Method::PATCH, entry.clone(), json!({"accounts": [pi]}), vec![]),
        // 已經在清單上，這次選了別的帳號。/ Listed already; other accounts this time.
        (Method::POST, list.clone(), json!({"user_key_ids": [laptop.id], "accounts": [root, pi]}), nas_only(format!("accounts of their key {l} pi → pi, root"))),
        (Method::DELETE, entry.clone(), json!({}), nas_only(format!("removed their key {l}"))),
        (Method::POST, list.clone(), json!({"user_key_ids": [laptop.id], "accounts": [root]}), nas_only(format!("added their key {l} for root"))),
    ])
    .await;
    // 管理這台裝置的人改別人的：說是誰的。/ Somebody who manages the device changes another's: it says whose.
    share(&rig.app.state, nas, rig.user_id("bob").await, rig.user_id("nat").await, Permission::Admin, &[]).await;
    rig.walk("nat", "device_keys", vec![
        (Method::PATCH, entry.clone(), json!({"accounts": null}), nas_only(format!("accounts of bob's key {l} root → every allowed account"))),
        (Method::DELETE, entry, json!({}), nas_only(format!("removed bob's key {l}"))),
    ])
    .await;
}

/// 從哪一邊改都一樣：群組裡的金鑰、金鑰的群組、授予、通道的資料夾、整個群組刪掉。一次改到好幾條通道，每一條各一行。
/// From whichever side: the group's keys, the key's groups, the grant, the tunnel's folder, a whole group deleted. A request that
/// changes several tunnels' lists has a line in each.
#[tokio::test]
async fn through_the_groups_from_whichever_side() {
    let rig = Rig::start().await;
    let ((nas, _), (cam, _)) = (rig.tunnel("nas", 41001, &["pi"]).await, rig.tunnel("cam", 41002, &[]).await);
    let (laptop, phone) = (rig.key("laptop").await, rig.key("phone").await);
    let (l, p) = (laptop.said(), phone.said());
    let work = rig.group(GROUPS, json!({"name": "work", "key_ids": [laptop.id]})).await;
    let home = rig.group(FOLDERS, json!({"name": "home", "tunnel_ids": [cam]})).await;
    let (work, home_path, folder) = (format!("{GROUPS}/{work}"), format!("{FOLDERS}/{home}"), format!("/api/reverse/server/{nas}/group"));
    let grants = format!("{work}/grants");
    let to_nas = json!({"tunnel_id": nas, "accounts": ["pi"]});
    rig.walk("bob", "device_keys", vec![
        (Method::POST, grants.clone(), to_nas.clone(), vec![("nas", format!("added their key {l} for pi {WORK}"))]),
        (Method::POST, grants.clone(), to_nas, vec![]),
    ])
    .await;
    let grant = rig.app.get(GROUPS, Some(&rig.bob)).await.json["groups"][0]["grants"][0]["id"].as_i64().unwrap();
    let laptop_path = format!("/api/reverse/user/keys/{}", laptop.id);
    let all = "for every allowed account";
    rig.walk("bob", "device_keys", vec![
        (Method::PATCH, format!("{grants}/{grant}"), json!({"accounts": null}), vec![("nas", format!("accounts of their key {l} {WORK} pi → every allowed account"))]),
        // 群組裡的金鑰。/ The keys in the group.
        (Method::PUT, format!("{work}/keys"), json!({"key_ids": [laptop.id, phone.id]}), vec![("nas", format!("added their key {p} {all} {WORK}"))]),
        (Method::PATCH, work.clone(), json!({"description": "for the office"}), vec![]),
        (Method::PATCH, work.clone(), json!({"key_ids": [phone.id]}), vec![("nas", format!("removed their key {l} that came {WORK}"))]),
        // 從金鑰那一邊。/ From the key's side.
        (Method::PATCH, laptop_path, json!({"group_ids": [last_id(&work)]}), vec![("nas", format!("added their key {l} {all} {WORK}"))]),
        // 經由通道的資料夾，再加一條路，再拿掉；另一條路還在就說。/ By the tunnel's folder: one more way, and gone again; the way that is left is told.
        (Method::POST, grants.clone(), json!({"tunnel_group_id": home}), vec![("cam", format!("added their keys {l}, {p} {all} {HOME}"))]),
        (Method::PUT, folder.clone(), json!({"group_id": home}), vec![("nas", format!("added their keys {l}, {p} {all} {HOME}"))]),
        (Method::PUT, folder.clone(), json!({"group_id": home}), vec![]),
        (Method::PUT, folder, json!({"group_id": null}), vec![("nas", format!("removed their keys {l}, {p} that came {HOME}, which are still listed {WORK}"))]),
        (Method::PUT, format!("{home_path}/tunnels"), json!({"tunnel_ids": [nas]}), vec![
            ("nas", format!("added their keys {l}, {p} {all} {HOME}")),
            ("cam", format!("removed their keys {l}, {p} that came {HOME}")),
        ]),
        (Method::PUT, format!("{FOLDERS}/order"), json!({"ids": [home]}), vec![]),
        (Method::DELETE, format!("{grants}/{grant}"), json!({}), vec![("nas", format!("removed their keys {l}, {p} that came {WORK}, which are still listed {HOME}"))]),
        // 新的資料夾把通道帶走。/ A new folder takes the tunnel with it.
        (Method::POST, FOLDERS.to_string(), json!({"name": "attic", "tunnel_ids": [nas]}), vec![("nas", format!("removed their keys {l}, {p} that came {HOME}"))]),
        (Method::PATCH, home_path.clone(), json!({"tunnel_ids": [cam]}), vec![("cam", format!("added their keys {l}, {p} {all} {HOME}"))]),
        (Method::DELETE, home_path, json!({}), vec![("cam", format!("removed their keys {l}, {p} that came {HOME}"))]),
        (Method::POST, grants, json!({"targets": [{"tunnel_id": cam}, {"tunnel_id": nas}]}), vec![
            ("nas", format!("added their keys {l}, {p} {all} {WORK}")),
            ("cam", format!("added their keys {l}, {p} {all} {WORK}")),
        ]),
        (Method::DELETE, work, json!({}), vec![
            ("nas", format!("removed their keys {l}, {p} that came {WORK}")),
            ("cam", format!("removed their keys {l}, {p} that came {WORK}")),
        ]),
    ])
    .await;
}

/// `/…/key-groups/7` 的 7。/ The 7 of `/…/key-groups/7`.
fn last_id(path: &str) -> i64 {
    path.rsplit('/').next().unwrap().parse().unwrap()
}

/// 同一個名字下換成另一把金鑰：清單上那一列沒動，進得了那台的卻是另一把。每條通道說一次；只換註解、改名、改期限不算。
/// Another key under the same name: the row on the list is as it was, yet what gets into that device is another key. Told once in
/// each tunnel; another comment, another name or another end is no change to the list.
#[tokio::test]
async fn another_key_under_the_same_name() {
    let rig = Rig::start().await;
    let ((nas, _), (cam, _)) = (rig.tunnel("nas", 41001, &[]).await, rig.tunnel("cam", 41002, &[]).await);
    let laptop = rig.key("laptop").await;
    let work = rig.group(GROUPS, json!({"name": "work", "key_ids": [laptop.id]})).await;
    rig.made(&format!("{GROUPS}/{work}/grants"), json!({"targets": [{"tunnel_id": nas}, {"tunnel_id": cam}]})).await;
    rig.made(&format!("/api/reverse/server/{nas}/device-keys"), json!({"user_key_ids": [laptop.id]})).await;
    let path = format!("/api/reverse/user/keys/{}", laptop.id);
    let (second, third, fourth) = (common::device_key("second"), common::device_key("third"), common::device_key("fourth"));
    let (a, b, c, d) = (laptop.print.clone(), print(&second), print(&third), print(&fourth));
    let other_comment = format!("{} somewhere-else", parse_public_key(&second).unwrap().bare);
    let now = |from: &str, to: &str| format!("their key \"laptop\" is another one now: {from} → {to}");
    let all = "for every allowed account";
    rig.walk("bob", "device_keys", vec![
        (Method::PATCH, path.clone(), json!({"key": second}), vec![("nas", now(&a, &b)), ("cam", now(&a, &b))]),
        (Method::PATCH, path.clone(), json!({"key": other_comment}), vec![]),
        (Method::PATCH, path.clone(), json!({"host_friendly_name": "mbp"}), vec![]),
        (Method::PATCH, path.clone(), json!({"host_friendly_name": "laptop", "expires_at": "2099-01-01T00:00:00Z"}), vec![]),
        // 換金鑰的同時離開群組、再進去：沒了的那條路是舊的那把，新來的那條是新的那把。
        // It leaves the group as it changes, then comes back: the way that went had the old key, the way that comes has the new one.
        (Method::PATCH, path.clone(), json!({"key": third, "group_ids": []}), vec![
            ("nas", format!("removed their key \"laptop\" ({b}) that came {WORK}, which is still listed directly; {}", now(&b, &c))),
            ("cam", format!("removed their key \"laptop\" ({b}) that came {WORK}")),
        ]),
        (Method::PATCH, path.clone(), json!({"key": fourth, "group_ids": [work]}), vec![
            ("nas", format!("added their key \"laptop\" ({d}) {all} {WORK}; {}", now(&c, &d))),
            ("cam", format!("added their key \"laptop\" ({d}) {all} {WORK}")),
        ]),
        (Method::DELETE, path, json!({}), vec![
            ("nas", format!("removed their key \"laptop\" ({d}); removed their key \"laptop\" ({d}) that came {WORK}")),
            ("cam", format!("removed their key \"laptop\" ({d}) that came {WORK}")),
        ]),
    ])
    .await;
    // 一加進來就在群組裡的。/ One that is in a group from the start.
    let tablet = common::device_key("tablet");
    let said = format!("added their key \"tablet\" ({}) {all} {WORK}", print(&tablet));
    let new = json!({"host_friendly_name": "tablet", "key": tablet, "group_ids": [work]});
    rig.walk("bob", "device_keys", vec![(Method::POST, "/api/reverse/user/keys".into(), new, vec![("nas", said.clone()), ("cam", said)])]).await;
}

/// 新通道帶著主人的金鑰：網頁建的、精靈的代碼（可能是別人在用）、一行指令加入的。最後這種是裝置來兌現的，所以說的是下那行指令的人，
/// 伺服器中間重開過也一樣。
/// A new tunnel with its owner's keys: made on the web, with a wizard's code (in somebody else's browser, maybe), or joined by one
/// command. The last is redeemed by the device, so what is told is who made the command, even when the server restarted in between.
#[tokio::test]
async fn a_new_tunnel_comes_with_its_owners_keys() {
    let mut rig = Rig::start().await;
    let (laptop, phone) = (rig.key("laptop").await, rig.key("phone").await);
    let keys = format!("{}, {} for every allowed account", laptop.said(), phone.said());
    let new = |name: &str, port: i64, list: &str| json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": port, "key_list": list});
    let code = rig.app.get("/api/reverse/issue/token", Some(&rig.bob)).await.json["token"].as_str().unwrap().to_string();
    rig.walk("bob", "device_keys", vec![
        (Method::POST, "/api/reverse/server/keys".into(), new("web", 41001, "mine"), vec![("web", format!("added their keys {keys}"))]),
        (Method::POST, "/api/reverse/server/keys".into(), new("bare", 41002, "empty"), vec![]),
    ])
    .await;
    let wizard = json!({"host_friendly_name": "wizard", "key": common::device_key("wizard"), "key_list": "mine"});
    rig.walk("nat", "device_keys", vec![(Method::POST, format!("/api/reverse/create/key/{code}"), wizard, vec![("wizard", format!("added bob's keys {keys}"))])]).await;

    let ci = rig.made("/api/auth/tokens", json!({"name": "ci", "scopes": ["tunnels:join"], "expires_at": "2099-01-01T00:00:00Z"})).await["secret"].as_str().unwrap().to_string();
    for (name, forgotten, who) in [("joined", false, r#"bob via API token "ci""#), ("older", true, "bob")] {
        let r = rig.app.post("/api/reverse/join", Some(&ci), json!({"name": name, "key_list": "mine"})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        rig.app.state.join.flushed().await;
        if forgotten {
            // 更新前存下的指令沒有記是誰下的：說主人。/ A command stored before the update doesn't say who made it: its owner is named.
            let sql = "UPDATE telepy_join_ticket SET data = json_remove(data, '$.by')";
            assert_ne!(sqlx::query(sql).execute(&rig.app.state.db.write).await.unwrap().rows_affected(), 0);
        }
        rig.restart().await;
        let device = json!({"public_key": common::device_key(name), "hostname": name, "username": "pi"});
        let (r, lines) = lines_of(&rig.app, rig.app.post(&format!("/api/join/{}", r.json["token"].as_str().unwrap()), None, device)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        let told: Vec<&String> = lines.iter().filter(|(kind, _)| kind == "device_keys").map(|(_, text)| text).collect();
        assert_eq!(told, [&format!("{who} changed the key list of {name}: added their keys {keys}")]);
    }
}

/// 管理裝置的人直接從裝置上的檔案拿掉、放回去的：說的是檔案裡真的少了、多了哪幾把。Telepy 認得的說是誰的，不認得的說檔案裡的註解，
/// 沒有註解的說指紋。
/// Taken out of the file on the device by hand, and put back: what is told is what the file really lost and gained. A key Telepy
/// knows is named with its owner, any other by its comment in the file, and one without a comment by its fingerprint.
#[tokio::test]
async fn by_hand_in_the_file_on_the_device() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let machine = lab.machine("nas", &[("pi", &[&lab.service])], false).await;
    let file = machine.account_home("pi").join(".ssh/authorized_keys");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let old = common::device_key("old@mac");
    let nameless = parse_public_key(&common::device_key("x")).unwrap().bare;
    std::fs::write(&file, format!("{}\n{}\n{old}\n{nameless}\n", lab.service.public, bob.key.public)).unwrap();
    let dev = lab.device(&alice, "nas", &machine).await;
    let pi = lab.username(&alice, &dev, "pi").await;
    lab.share(&alice, &dev, &bob, "admin", &[pi]).await;

    let path = |rest: &str| format!("/api/reverse/server/{}/authorized-keys/{rest}", dev.tunnel_id);
    let by_hand = async |token: &str, path: String, body: Value| {
        let (r, lines) = lines_of(&lab.app, lab.app.post(&path, Some(token), body)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        (r.json, lines.into_iter().filter(|(kind, _)| kind == "device_keys").map(|(_, text)| text).collect::<Vec<_>>())
    };
    let (bobs, olds, nameless) = (format!("bob's \"bob-laptop\" ({})", print(&bob.key.public)), format!("\"old@mac\" ({})", print(&old)), print(&nameless));
    let these = json!({"username": "pi", "fingerprints": [nameless, print(&old), print(&bob.key.public)]});
    let (r, told) = by_hand(&alice.token, path("remove"), these).await;
    assert_eq!(told, [format!("alice removed 3 keys by hand from the authorized_keys of pi on nas: {bobs}, {olds}, {nameless}")]);
    let (_, told) = by_hand(&alice.token, path("remove"), json!({"username": "pi", "fingerprints": ["SHA256:nope"]})).await;
    assert!(told.is_empty(), "nothing was in the file: {told:?}");

    // 中間有人自己放回了一把：Telepy 放回去的只有另外兩把。/ Somebody put one back meanwhile: what Telepy puts back is the other two.
    std::fs::write(&file, format!("{}{old}\n", machine.authorized_keys("pi"))).unwrap();
    let removed_at: String = sqlx::query_scalar("SELECT removed_at FROM telepy_device_key_removal").fetch_one(&lab.app.state.db.read).await.unwrap();
    let when = telepy_server::util::utc_minutes(&removed_at);
    let restore = path(&format!("restore/{}", r["removal_id"]));
    let (_, told) = by_hand(&bob.token, restore.clone(), json!({})).await;
    assert_eq!(told, [format!("bob put 2 keys back into the authorized_keys of pi on nas: {bobs}, {nameless} (removed by alice on {when})")]);
    let (_, told) = by_hand(&bob.token, restore, json!({})).await;
    assert!(told.is_empty(), "they were all there: {told:?}");
}

/// Windows 上管理員的金鑰檔是全部管理員共用的：不說成某個帳號的。/ On Windows an administrator's key file is every administrator's: it isn't called one account's.
#[tokio::test]
async fn by_hand_in_the_file_all_administrators_share() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let opts = MachineOpts { pretend_windows: true, windows_admins: &["ops"], ..Default::default() };
    let machine = lab.machine_with("winbox", &[("ops", &[&lab.service])], opts).await;
    machine.account_home("ops");
    let old = common::device_key("old@pc");
    std::fs::write(machine.admin_authorized_keys_path(), format!("{old}\n")).unwrap();
    let dev = lab.device(&alice, "winbox", &machine).await;
    lab.username(&alice, &dev, "ops").await;
    let path = format!("/api/reverse/server/{}/authorized-keys", dev.tunnel_id);
    let key = format!("\"old@pc\" ({})", print(&old));
    let file = "the administrators_authorized_keys of winbox (every administrator's; opened as ops)";
    let (r, mut lines) = lines_of(&lab.app, lab.app.post(&format!("{path}/remove"), Some(&alice.token), json!({"username": "ops", "fingerprint": print(&old)}))).await;
    // 第一次登入這台機器，它的主機金鑰也在這時記下。/ This is the first login on the machine, so its host key is noted now too.
    lines.retain(|(kind, _)| kind == "device_keys");
    assert_eq!((r.status, lines), (StatusCode::OK, common::line("device_keys", format!("alice removed 1 key by hand from {file}: {key}"))), "{}", r.text);
    let removed_at: String = sqlx::query_scalar("SELECT removed_at FROM telepy_device_key_removal").fetch_one(&lab.app.state.db.read).await.unwrap();
    let back = format!("alice put 1 key back into {file}: {key} (removed by alice on {})", telepy_server::util::utc_minutes(&removed_at));
    let (r, lines) = lines_of(&lab.app, lab.app.post(&format!("{path}/restore/{}", r.json["removal_id"]), Some(&alice.token), json!({}))).await;
    assert_eq!((r.status, lines), (StatusCode::OK, common::line("device_keys", back)), "{}", r.text);
}

/// 面板只給管理這台裝置的人看別人的金鑰和這條通道的設定，日誌也一樣：主人、管理者、管理員看得到這些行，只能用它的人看不到，也不會因此少看到幾行。
/// 通道狀態那個 MCP 工具一律不說：token 本來就讀不到清單。
/// The panel shows other people's keys and the tunnel's settings only to those who manage the device, and so does the log: the owner, an ADMIN and an
/// administrator read these lines; somebody who only uses it doesn't, and doesn't get fewer lines for it. The MCP tool about a
/// tunnel's status never tells them: a token can't read the list in the first place.
#[tokio::test]
async fn only_those_who_manage_the_device_read_what_was_changed_about_it() {
    let rig = Rig::start().await;
    let app = &rig.app;
    let (kim, lee) = (app.login("kim", "pw").await, app.login("lee", "pw").await);
    let ((nas, _), laptop) = (rig.tunnel("nas", 41001, &[]).await, rig.key("laptop").await);
    let bob = rig.user_id("bob").await;
    for (who, level) in [("kim", Permission::View), ("lee", Permission::Admin)] {
        share(&app.state, nas, bob, rig.user_id(who).await, level, &[]).await;
    }
    app.state.gateway.event("forward_released", None, None, Some(nas), "nas went away".into()).await;
    rig.made(&format!("/api/reverse/server/{nas}/device-keys"), json!({"user_key_ids": [laptop.id]})).await;
    // kim 自己的通道，自己的金鑰。/ kim's own tunnel, with kim's own key.
    let public = common::device_key("kims");
    assert_eq!(app.post("/api/reverse/user/keys", Some(&kim), json!({"host_friendly_name": "kims", "key": public})).await.status, StatusCode::CREATED);
    let r = app.post("/api/reverse/server/keys", Some(&kim), json!({"host_friendly_name": "den", "key": common::device_key("den"), "reverse_port": 41002, "key_list": "mine"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    let events = async |token: &str, query: &str| -> Vec<(String, String)> {
        let r = app.get(&format!("/api/log/ssh/events?{query}"), Some(token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let of = |e: &Value, field: &str| e[field].as_str().unwrap().to_string();
        r.json.as_array().unwrap().iter().map(|e| (of(e, "tunnel_name"), of(e, "event"))).collect()
    };
    let told = |tunnel: &str| (tunnel.to_string(), "device_keys".to_string());
    let last = format!("tunnel_id={nas}&limit=1");
    for (who, token, reads) in [("bob", &rig.bob, true), ("lee", &lee, true), ("nat", &rig.nat, true), ("kim", &kim, false)] {
        let newest = events(token, &last).await;
        assert_eq!(newest, [if reads { told("nas") } else { ("nas".to_string(), "forward_released".to_string()) }], "{who}");
        let text = app.get(if who == "nat" { "/api/log/ssh?scope=all" } else { "/api/log/ssh" }, Some(token)).await.json;
        assert_eq!(text.as_str().unwrap().contains("changed the key list of nas"), reads, "{who}");
    }
    // 每條通道各自算：自己那條的照看。/ Tunnel by tunnel: one's own is read all the same.
    let all = events(&kim, "limit=200").await;
    assert!(all.contains(&told("den")) && !all.contains(&told("nas")), "{all:?}");
    // 不只金鑰：這樣的每一種都是，kim 讀到的還是它們前面那一行。/ Not only the keys: each kind of this sort; what kim reads is still the line before them.
    let for_managers = ["device_keys", "tunnel_created", "tunnel_changed", "tunnel_deleted", "login_account", "lan_host"];
    assert_eq!(NOT_FOR_A_TOKEN, for_managers);
    for kind in for_managers {
        app.state.gateway.event(kind, None, None, Some(nas), "for its managers".into()).await;
        for (token, newest) in [(&lee, kind), (&kim, "forward_released")] {
            assert_eq!(events(token, &last).await, [("nas".to_string(), newest.to_string())], "{kind}");
        }
    }

    let (agent, _) = common::mcp::oauth_token(app, &rig.bob, "tunnels:read", json!([nas])).await;
    let (failed, status) = common::mcp::call(app, &agent, "tunnel_status", json!({"tunnel_id": nas})).await;
    let status = status.to_string();
    assert!(!failed && status.contains("nas went away") && !status.contains("key list") && !status.contains("for its managers"), "{status}");
}

/// 排隊等著寫的時候情況變了（權限收回、通道刪了、群組刪了、登入帳號沒了、金鑰能用多久改了）：回答的是現在，跟先變好了才送出一樣，什麼都沒寫。
/// Things change while a request waits for its turn to write (the rights are gone, the tunnel, the group or the login account
/// deleted, how long a key may live is another now): the answer is about now, the same as when it had changed before, and nothing is written.
#[tokio::test]
async fn what_changed_while_it_waited_counts() {
    let rig = Rig::start().await;
    let (app, db) = (&rig.app, &rig.app.state.db);
    let (nas, logins) = rig.tunnel("nas", 41001, &["pi"]).await;
    let (laptop, phone) = (rig.key("laptop").await, rig.key("phone").await);
    let (bob, nat) = (rig.user_id("bob").await, rig.user_id("nat").await);
    let (work, spare) = (rig.group(GROUPS, json!({"name": "work", "key_ids": []})).await, rig.group(GROUPS, json!({"name": "spare", "key_ids": []})).await);
    let folder = rig.group(FOLDERS, json!({"name": "home"})).await;
    let list = format!("/api/reverse/server/{nas}/device-keys");
    rig.made(&list, json!({"user_key_ids": [laptop.id]})).await;
    share(&app.state, nas, bob, nat, Permission::Admin, &[]).await;
    let mine = json!({"user_key_ids": [phone.id]});
    let entry = format!("{list}/{}", laptop.id);
    let shared = format!("WHERE tunnel_id = {nas} AND shared_with_id = {nat}");
    let tablet = |more: Value| {
        let mut body = json!({"host_friendly_name": "tablet", "key": common::device_key("tablet")});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    };
    let limit = |days: i64| format!("INSERT INTO site_settings_sitesettings (id, allow_registration, user_key_max_days) VALUES (1, 0, {days}) ON CONFLICT (id) DO UPDATE SET user_key_max_days = {days}");
    let cases = [
        ("nat", Method::DELETE, entry.clone(), json!({}), format!("UPDATE tunnels_tunnelsharing SET permission_type = 'view' {shared}"), StatusCode::FORBIDDEN),
        ("nat", Method::PATCH, entry, json!({"accounts": logins}), format!("DELETE FROM tunnels_tunnelsharing {shared}"), StatusCode::NOT_FOUND),
        ("bob", Method::POST, list.clone(), json!({"user_key_ids": [phone.id], "accounts": logins}), format!("DELETE FROM authorized_keys_reverseserverusernames WHERE id = {}", logins[0]), StatusCode::BAD_REQUEST),
        ("bob", Method::PUT, format!("{GROUPS}/{work}/keys"), json!({"key_ids": [phone.id]}), format!("DELETE FROM telepy_key_group WHERE id = {work}"), StatusCode::NOT_FOUND),
        ("bob", Method::PUT, format!("/api/reverse/server/{nas}/group"), json!({"group_id": folder}), format!("DELETE FROM telepy_tunnel_group WHERE id = {folder}"), StatusCode::BAD_REQUEST),
        ("bob", Method::POST, "/api/reverse/user/keys".into(), tablet(json!({"group_ids": [spare]})), format!("DELETE FROM telepy_key_group WHERE id = {spare}"), StatusCode::BAD_REQUEST),
        ("bob", Method::POST, "/api/reverse/user/keys".into(), tablet(json!({"expires_at": null})), limit(30), StatusCode::BAD_REQUEST),
        ("bob", Method::PATCH, format!("/api/reverse/user/keys/{}", phone.id), json!({"expires_at": null}), limit(0), StatusCode::OK),
        ("bob", Method::POST, list, mine, format!("DELETE FROM authorized_keys_reverseserverauthorizedkeys WHERE id = {nas}"), StatusCode::NOT_FOUND),
    ];
    for (who, method, path, body, meanwhile, status) in cases {
        let token = if who == "nat" { &rig.nat } else { &rig.bob };
        let step = format!("{who}: {method} {path}, {meanwhile}");
        let mut writer = db.write.acquire().await.unwrap();
        let change = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            sqlx::query(&meanwhile).execute(&mut *writer).await.unwrap();
            drop(writer);
        };
        let (r, lines) = lines_of(app, async { tokio::join!(app.request(method, &path, Some(token), Some(body)), change).0 }).await;
        assert_eq!((r.status, lines), (status, vec![]), "{step}: {}", r.text);
    }
    let rows = async |table: &str| sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&db.read).await.unwrap();
    assert_eq!((rows("telepy_device_key").await, rows("telepy_key_group_membership").await, rows("telepy_tunnel_group_member").await), (1, 0, 0), "bob's laptop stayed, and nothing came");
    assert_eq!(rows("authorized_keys_userauthorizedkeys").await, 2, "no tablet: the group it was for is gone, and a key without an end isn't allowed any more");
}

/// 改動和說它的那幾行是同一筆寫入。排在它後面的人看到改動時，那幾行已經在了：行的順序就是改動的順序，伺服器停在哪裡都不會改了卻沒說，那幾行寫不進去
/// 就什麼都沒改。金鑰自己的那一行在前，清單的在後。
/// A change and the lines that tell it are one write. Whoever writes next finds both: the lines are in the order of the changes, wherever the
/// server stops nothing is changed without a word, and when the lines can't be written nothing is changed. The key's own line comes first, the
/// lists' after it.
#[tokio::test]
async fn a_change_and_its_lines_are_one_write() {
    let rig = Rig::start().await;
    let db = &rig.app.state.db;
    let mut tunnels = Vec::new();
    for (name, port) in [("nas", 41001), ("cam", 41002), ("box", 41003)] {
        tunnels.push(rig.tunnel(name, port, &[]).await.0);
    }
    let targets: Vec<Value> = tunnels.iter().map(|id| json!({"tunnel_id": id})).collect();
    let work = rig.group(GROUPS, json!({"name": "work", "key_ids": []})).await;
    rig.made(&format!("{GROUPS}/{work}/grants"), json!({"targets": targets})).await;
    let last: i64 = sqlx::query_scalar("SELECT MAX(id) FROM telepy_gateway_event").fetch_one(&db.read).await.unwrap();
    let next_in_line = async {
        loop {
            let mut writer = db.write.acquire().await.unwrap();
            let members: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_key_group_membership").fetch_one(&mut *writer).await.unwrap();
            if members == 1 {
                return sqlx::query_scalar::<_, String>("SELECT event FROM telepy_gateway_event WHERE id > ? ORDER BY id").bind(last).fetch_all(&mut *writer).await.unwrap();
            }
            drop(writer);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let new = json!({"host_friendly_name": "laptop", "key": common::device_key("laptop"), "group_ids": [work]});
    let (made, told) = tokio::join!(rig.made("/api/reverse/user/keys", new), tokio::time::timeout(LIMIT, next_in_line));
    assert_eq!(told.unwrap(), ["user_key", "device_keys", "device_keys", "device_keys"]);

    // 最後一行寫不進去，前面幾行已經寫了：全部不算。/ The last line can't be written, those before it are: none of it counts.
    let full = format!("CREATE TRIGGER full BEFORE INSERT ON telepy_gateway_event WHEN NEW.event = 'device_keys' AND NEW.tunnel_id >= {} BEGIN SELECT RAISE(ABORT, 'no room'); END", tunnels[2]);
    sqlx::query(&full).execute(&db.write).await.unwrap();
    let there = async || {
        let mut rows = Vec::new();
        for table in ["telepy_gateway_event", "authorized_keys_userauthorizedkeys", "telepy_key_group_membership", "authorized_keys_reverseserverauthorizedkeys", "telepy_device_key"] {
            rows.push(sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&db.read).await.unwrap());
        }
        rows
    };
    let before = there().await;
    let requests = [
        (Method::DELETE, format!("/api/reverse/user/keys/{}", made["id"]), json!({})),
        (Method::POST, "/api/reverse/user/keys".into(), json!({"host_friendly_name": "phone", "key": common::device_key("phone"), "group_ids": [work]})),
        (Method::POST, "/api/reverse/server/keys".into(), json!({"host_friendly_name": "den", "key": common::device_key("den"), "reverse_port": 41004, "key_list": "mine"})),
    ];
    for (method, path, body) in requests {
        let step = format!("{method} {path}");
        let r = rig.app.request(method, &path, Some(&rig.bob), Some(body)).await;
        assert_eq!((r.status, there().await), (StatusCode::INTERNAL_SERVER_ERROR, before.clone()), "{step}: {}", r.text);
    }
    assert!(telepy_server::db::audit_chain::verify(db).await.unwrap().ok);
}

/// 送出之後馬上關掉分頁：已經排進去的還是做完，那一行也在。/ The tab closed right after the request went out: what is in the queue is still done, its line included.
#[tokio::test]
async fn it_is_finished_and_told_when_the_browser_is_gone() {
    let rig = Rig::start().await;
    let (app, db) = (&rig.app, &rig.app.state.db);
    let ((nas, _), laptop) = (rig.tunnel("nas", 41001, &[]).await, rig.key("laptop").await);
    let work = rig.group(GROUPS, json!({"name": "work", "key_ids": [laptop.id]})).await;
    let home = rig.group(FOLDERS, json!({"name": "home"})).await;
    rig.made(&format!("{GROUPS}/{work}/grants"), json!({"tunnel_group_id": home})).await;
    let requests = [
        (Method::POST, format!("/api/reverse/server/{nas}/device-keys"), json!({"user_key_ids": [laptop.id]})),
        (Method::PUT, format!("/api/reverse/server/{nas}/group"), json!({"group_id": home})),
        (Method::PUT, format!("{GROUPS}/{work}/keys"), json!({"key_ids": []})),
        (Method::PUT, format!("{GROUPS}/{work}/keys"), json!({"key_ids": [laptop.id]})),
        (Method::DELETE, format!("{FOLDERS}/{home}"), json!({})),
    ];
    let told = async || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM telepy_gateway_event WHERE event = 'device_keys'").fetch_one(&db.read).await.unwrap();
    for (done, (method, path, body)) in requests.into_iter().enumerate() {
        let step = format!("{method} {path}");
        let writer = db.write.acquire().await.unwrap();
        let cut = tokio::time::timeout(Duration::from_millis(200), app.request(method, &path, Some(&rig.bob), Some(body))).await;
        assert!(cut.is_err(), "{step}: it was still waiting when the browser went away");
        drop(writer);
        wait::until_async(&step, LIMIT, async || told().await == done as i64 + 1).await;
    }
    assert_eq!(rig.listed(nas).await, 1, "it is on the list directly, and no longer through the folder");
}
