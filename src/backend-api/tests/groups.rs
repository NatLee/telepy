//! 通道群組與金鑰群組端到端（common::lab）：整組授予的金鑰真的裝進裝置、跟著群組成員增減，
//! 仍以 `allowed_usernames` 為上限，取消分享時一併清掉。每一步都用真的筆電 OpenSSH（經 gateway）確認。
//! Tunnel groups and key groups end to end on the SSH lab: a key group granted as a unit really lands on the
//! devices, follows membership changes, stays under `allowed_usernames`, and goes away on unshare.
use crate::common;

use axum::http::StatusCode;
use common::lab::{sftp_server_bin, Device, Hop, Lab, LabUser};
use serde_json::{json, Value};
use telepy_server::access_change::Actor;
use telepy_server::db;
use telepy_server::device_keys::change::{KeyChange, Of};

fn path(tunnel_id: i64, rest: &str) -> String {
    format!("/api/reverse/server/{tunnel_id}/{rest}")
}

async fn sync(lab: &Lab, user: &LabUser, dev: &Device) -> Value {
    let r = lab.app.post(&path(dev.tunnel_id, "device-keys/sync"), Some(&user.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json
}

async fn add_key(lab: &Lab, user: &LabUser, name: &str) -> (i64, common::lab::LabKey) {
    let key = lab.keygen(name);
    let r = lab.app.post("/api/reverse/user/keys", Some(&user.token), json!({"host_friendly_name": name, "key": key.public})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    (r.json["id"].as_i64().unwrap(), key)
}

async fn first_key(lab: &Lab, user: &LabUser) -> i64 {
    lab.app.get("/api/reverse/user/keys", Some(&user.token)).await.json[0]["id"].as_i64().unwrap()
}

fn group_of(list: &Value, tunnel_id: i64) -> Value {
    list.as_array().unwrap().iter().find(|t| t["id"] == tunnel_id).unwrap()["group_id"].clone()
}

#[tokio::test]
async fn key_group_follows_its_groups() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let laptop = first_key(&lab, &alice).await;
    let one = lab.machine("one", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    let two = lab.machine("two", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    for m in [&one, &two] {
        m.account_home("ubuntu");
        m.account_home("deploy");
    }
    let d1 = lab.device(&alice, "one", &one).await;
    let d2 = lab.device(&alice, "two", &two).await;
    for d in [&d1, &d2] {
        lab.username(&alice, d, "ubuntu").await;
        lab.username(&alice, d, "deploy").await;
    }
    let one_ubuntu = [(Hop::Tunnel(&d1), "ubuntu")];
    let one_deploy = [(Hop::Tunnel(&d1), "deploy")];
    let two_ubuntu = [(Hop::Tunnel(&d2), "ubuntu")];

    // --- 通道群組「Prod」裡只有 one。/ Tunnel group "Prod" holds only `one`.
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "  Prod ", "tunnel_ids": [d1.tunnel_id]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let prod = r.json["group"]["id"].as_i64().unwrap();
    assert_eq!(r.json["group"]["name"], "Prod");
    assert_eq!(r.json["group"]["tunnel_ids"], json!([d1.tunnel_id]));
    let list = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await.json["tunnels"].clone();
    assert_eq!((group_of(&list, d1.tunnel_id), group_of(&list, d2.tunnel_id)), (json!(prod), Value::Null));
    // 同名（不分大小寫）不行。/ Names are unique per person, ignoring case.
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "prod"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["name"].is_array(), "{}", r.text);

    // --- 金鑰群組「Laptops」= 筆電金鑰，授予給 Prod。/ Key group "Laptops" granted to Prod.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Laptops", "key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let laptops = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{laptops}/grants"), Some(&alice.token), json!({"tunnel_group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let grant = r.json["group"]["grants"][0].clone();
    assert_eq!((grant["tunnel_group"]["name"].as_str(), grant["tunnel"].clone(), grant["accounts"].clone()), (Some("Prod"), Value::Null, Value::Null));
    let grant_id = grant["id"].as_i64().unwrap();

    let d = sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(one.authorized_keys("deploy").contains(&alice.key.bare()));
    assert_eq!(lab.laptop_exec(&alice, &one_ubuntu, "whereami").await.stdout, "ubuntu@one");
    // 面板說它從哪來：不是直接加的，是經由 Laptops（授予給 Prod）。/ The panel says where it comes from.
    let entry = &d["entries"][0];
    assert_eq!((entry["direct"].as_bool(), entry["groups"][0]["name"].as_str()), (Some(false), Some("Laptops")), "{d}");
    assert_eq!(entry["groups"][0]["tunnel_group"]["name"], "Prod");
    assert_eq!(d["my_keys"][0]["in_list"], false);
    assert_eq!(d["my_keys"][0]["via_groups"][0]["id"], laptops);
    assert_eq!(d["my_key_groups"][0]["via_tunnel_group"]["name"], "Prod", "{d}");
    assert_eq!(d["my_key_groups"][0]["grant"], Value::Null);
    let row = d["view"]["accounts"][0]["rows"].as_array().unwrap().iter().find(|r| r["state"] == "installed").unwrap().clone();
    assert_eq!((row["direct"].as_bool(), row["groups"][0]["name"].as_str()), (Some(false), Some("Laptops")), "{d}");
    // two 不在 Prod：沒裝。/ `two` is not in Prod: nothing there.
    sync(&lab, &alice, &d2).await;
    assert!(!two.authorized_keys("ubuntu").contains(&alice.key.bare()));

    // --- two 移進 Prod → 跟著裝上。/ Moving `two` into Prod installs the key there.
    let r = lab.app.put(&path(d2.tunnel_id, "group"), Some(&alice.token), json!({"group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["group"]["tunnel_ids"], json!([d1.tunnel_id, d2.tunnel_id]));
    sync(&lab, &alice, &d2).await;
    assert_eq!(lab.laptop_exec(&alice, &two_ubuntu, "whereami").await.stdout, "ubuntu@two");
    let matrix = lab.app.get("/api/reverse/user/keys/devices", Some(&alice.token)).await.json;
    let two_row = matrix.as_array().unwrap().iter().find(|d| d["tunnel_id"] == d2.tunnel_id).unwrap().clone();
    assert_eq!((two_row["group_id"].as_i64(), two_row["keys"][0]["direct"].as_bool()), (Some(prod), Some(false)), "{matrix}");
    assert_eq!(two_row["keys"][0]["groups"][0]["name"], "Laptops");

    // --- 新金鑰放進 Laptops → 兩台都裝上。/ A new key added to Laptops lands on both devices.
    let (desk, desk_key) = add_key(&lab, &alice, "desk").await;
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{desk}"), Some(&alice.token), json!({"group_id": laptops})).await;
    assert_eq!((r.status, r.json["group_id"].as_i64()), (StatusCode::OK, Some(laptops)), "{}", r.text);
    sync(&lab, &alice, &d1).await;
    sync(&lab, &alice, &d2).await;
    assert!(one.authorized_keys("deploy").contains(&desk_key.bare()));
    assert!(two.authorized_keys("ubuntu").contains(&desk_key.bare()));
    let keys = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json;
    assert!(keys.as_array().unwrap().iter().all(|k| k["group_id"] == laptops), "{keys}");

    // --- 授予只給 deploy：ubuntu 上的被移除。/ Narrow the grant to `deploy`: ubuntu loses the keys.
    let r = lab.app.patch(&format!("/api/reverse/user/key-groups/{laptops}/grants/{grant_id}"), Some(&alice.token), json!({"accounts": ["deploy"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["group"]["grants"][0]["accounts"], json!(["deploy"]));
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(one.authorized_keys("deploy").contains(&alice.key.bare()));
    assert!(!lab.laptop_exec(&alice, &one_ubuntu, "whoami").await.ok);
    assert_eq!(lab.laptop_exec(&alice, &one_deploy, "whereami").await.stdout, "deploy@one");
    // 同一把金鑰也直接在 one 的清單上（全部帳號）→ 聯集：ubuntu 又有了。/ Also listed directly → union.
    let r = lab.app.post(&path(d1.tunnel_id, "device-keys"), Some(&alice.token), json!({"user_key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let d = sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    let entry = d["entries"].as_array().unwrap().iter().find(|e| e["user_key_id"] == laptop).unwrap().clone();
    assert_eq!((entry["direct"].as_bool(), entry["groups"].as_array().unwrap().len()), (Some(true), 1), "{d}");
    // 移出直接清單：只剩群組的（deploy）。/ Off the direct list: only the group's (deploy) remains.
    lab.app.delete(&path(d1.tunnel_id, &format!("device-keys/{laptop}")), Some(&alice.token)).await;
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(one.authorized_keys("deploy").contains(&alice.key.bare()));

    // --- one 拿出 Prod → 群組來的全部離開。/ Taking `one` out of Prod removes what the group brought.
    let r = lab.app.put(&path(d1.tunnel_id, "group"), Some(&alice.token), json!({"group_id": null})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("deploy").contains(&alice.key.bare()));
    assert!(!one.authorized_keys("deploy").contains(&desk_key.bare()));

    // --- 把 desk 拿出 Laptops → 只有 desk 離開 two。/ Taking `desk` out of Laptops removes only it.
    let r = lab.app.put(&format!("/api/reverse/user/key-groups/{laptops}/keys"), Some(&alice.token), json!({"key_ids": [laptop]})).await;
    assert_eq!((r.status, r.json["group"]["key_ids"].clone()), (StatusCode::OK, json!([laptop])), "{}", r.text);
    sync(&lab, &alice, &d2).await;
    assert!(!two.authorized_keys("deploy").contains(&desk_key.bare()));
    assert!(two.authorized_keys("deploy").contains(&alice.key.bare()));

    // --- 刪掉金鑰群組 → two 上的也離開；金鑰本身還在。/ Deleting the key group removes the rest; the keys stay.
    let r = lab.app.delete(&format!("/api/reverse/user/key-groups/{laptops}"), Some(&alice.token)).await;
    assert_eq!((r.status, r.json["groups"].clone()), (StatusCode::OK, json!([])), "{}", r.text);
    sync(&lab, &alice, &d2).await;
    assert!(!two.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert_eq!(lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json.as_array().unwrap().len(), 2);

    // --- 一個金鑰群組直接授予一條通道，刪掉通道群組不影響它。/ A direct grant survives deleting a tunnel group.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Desk", "key_ids": [desk]})).await;
    let desk_group = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{desk_group}/grants"), Some(&alice.token), json!({"tunnel_id": d2.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.delete(&format!("/api/reverse/tunnel-groups/{prod}"), Some(&alice.token)).await;
    assert_eq!((r.status, r.json["groups"].clone()), (StatusCode::OK, json!([])), "{}", r.text);
    let d = sync(&lab, &alice, &d2).await;
    assert!(two.authorized_keys("ubuntu").contains(&desk_key.bare()));
    assert_eq!(d["my_key_groups"][0]["grant"]["accounts"], Value::Null, "{d}");
    // 授予要「剛好一個」對象。/ A grant needs exactly one target.
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{desk_group}/grants"), Some(&alice.token), json!({"tunnel_id": d1.tunnel_id, "tunnel_group_id": 1})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // --- 刪掉通道：它的授予與分組一起清掉。/ Deleting a tunnel drops its grants and grouping.
    telepy_server::access_change::delete_tunnel(&lab.app.state, d2.tunnel_id, || ()).await.unwrap();
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!(r.json["groups"][0]["grants"], json!([]), "{}", r.text);
}

/// 一把金鑰在兩個金鑰群組（2026-12-15 起多對多）：兩組授予同一台裝置的不同帳號 → 裝置上是聯集；拿出其中一組只少那組的帳號；
/// 舊的單一 `group_id` 對在好幾組的金鑰會被拒絕（說不清要留哪些）；`group_ids` 整組取代。
/// A key in two key groups (many-to-many since 2026-12-15): the two grant different accounts on one device → the device
/// gets the union; leaving one group removes only that group's account; the older single `group_id` is refused for a key
/// in several groups (it cannot say which to keep); `group_ids` replaces the set.
#[tokio::test]
async fn a_key_in_two_groups_gets_the_union() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let laptop = first_key(&lab, &alice).await;
    let one = lab.machine("one", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    one.account_home("ubuntu");
    one.account_home("deploy");
    let d1 = lab.device(&alice, "one", &one).await;
    lab.username(&alice, &d1, "ubuntu").await;
    lab.username(&alice, &d1, "deploy").await;

    // Ops 給 ubuntu、Oncall 給 deploy，筆電金鑰在兩組。/ Ops grants ubuntu, Oncall grants deploy; the laptop key is in both.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Ops", "key_ids": [laptop]})).await;
    let ops = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Oncall", "key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let oncall = r.json["group"]["id"].as_i64().unwrap();
    // 放進 Oncall 不會把它從 Ops 拿出來。/ Joining Oncall does not take it out of Ops.
    let groups = r.json["groups"].as_array().unwrap().clone();
    assert!(groups.iter().all(|g| g["key_ids"] == json!([laptop])), "{groups:?}");
    for (g, acct) in [(ops, "ubuntu"), (oncall, "deploy")] {
        let r = lab.app.post(&format!("/api/reverse/user/key-groups/{g}/grants"), Some(&alice.token), json!({"tunnel_id": d1.tunnel_id, "accounts": [acct]})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }
    let keys = lab.app.get("/api/reverse/user/keys", Some(&alice.token)).await.json;
    let k = keys.as_array().unwrap().iter().find(|k| k["id"] == laptop).unwrap().clone();
    let mut want = vec![ops, oncall];
    want.sort_unstable();
    assert_eq!((k["group_ids"].clone(), k["group_id"].as_i64()), (json!(want), want.first().copied()), "{k}");

    let d = sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(one.authorized_keys("deploy").contains(&alice.key.bare()));
    let entry = d["entries"].as_array().unwrap().iter().find(|e| e["user_key_id"] == laptop).unwrap().clone();
    assert_eq!((entry["direct"].as_bool(), entry["groups"].as_array().unwrap().len()), (Some(false), 2), "{d}");
    let mine = d["my_keys"].as_array().unwrap().iter().find(|k| k["id"] == laptop).unwrap().clone();
    assert_eq!(mine["group_ids"], json!(want), "{d}");
    assert!(d["my_key_groups"].as_array().unwrap().iter().all(|g| g["key_count"] == 1), "{d}");

    // 舊的單一欄位說不清要留哪組：拒絕，什麼都不動。/ The single field cannot say which to keep: refused, nothing changes.
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_id": ops})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["group_id"].is_array(), "{}", r.text);

    // 拿出 Oncall（整組成員換掉）：deploy 上的離開，ubuntu 的留著。/ Out of Oncall: deploy loses it, ubuntu keeps it.
    let r = lab.app.put(&format!("/api/reverse/user/key-groups/{oncall}/keys"), Some(&alice.token), json!({"key_ids": []})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(!one.authorized_keys("deploy").contains(&alice.key.bare()));

    // `group_ids` 整組取代：只在 Oncall → 換成 deploy。/ `group_ids` replaces the set: only Oncall → deploy instead.
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_ids": [oncall]})).await;
    assert_eq!((r.status, r.json["group_ids"].clone()), (StatusCode::OK, json!([oncall])), "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    assert!(one.authorized_keys("deploy").contains(&alice.key.bare()));
    // 別人的、不存在的群組不行。/ Someone else's or a missing group is refused.
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_ids": [oncall, 999_999]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["group_ids"].is_array(), "{}", r.text);
    // 重複的只算一次；很長的清單（裡面一定有不是自己的）一樣是欄位錯誤，什麼都不改。
    // Repeats count once; a very long list (which must hold groups that are not yours) is the same field error and changes nothing.
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_ids": [oncall, oncall, oncall]})).await;
    assert_eq!((r.status, r.json["group_ids"].clone()), (StatusCode::OK, json!([oncall])), "{}", r.text);
    let long: Vec<i64> = (1..=50_000).collect();
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_ids": long})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["group_ids"].is_array(), "{}", r.text);
    let r = lab.app.get(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token)).await;
    assert_eq!(r.json["group_ids"], json!([oncall]), "{}", r.text);

    // 新金鑰一建立就放進兩組 → 兩個帳號都有。/ A new key created into both groups lands on both accounts.
    let key = lab.keygen("desk");
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "desk", "key": key.public, "group_ids": [ops, oncall]})).await;
    assert_eq!((r.status, r.json["group_ids"].clone()), (StatusCode::CREATED, json!(want)), "{}", r.text);
    let desk = r.json["id"].as_i64().unwrap();
    sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&key.bare()));
    assert!(one.authorized_keys("deploy").contains(&key.bare()));

    // 刪掉一組：金鑰還在另一組，那組的帳號照舊。/ Deleting one group: the key stays in the other, whose account keeps it.
    lab.app.delete(&format!("/api/reverse/user/key-groups/{ops}"), Some(&alice.token)).await;
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&key.bare()));
    assert!(one.authorized_keys("deploy").contains(&key.bare()));
    // 刪掉金鑰：每組都拿掉，裝置上也拿掉。/ Deleting the key: out of every group and off the device.
    let r = lab.app.delete(&format!("/api/reverse/user/keys/{desk}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("deploy").contains(&key.bare()));
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!(r.json["groups"][0]["key_ids"], json!([laptop]), "{}", r.text);
}

/// 升級：舊表（一把一組）的成員搬進多對多的表一次，之後再跑不會重複。/ Upgrade: the old one-group-per-key members are
/// copied into the many-to-many table once; running again changes nothing.
#[tokio::test]
async fn old_key_group_members_move_to_the_many_to_many_table() {
    let app = common::spawn().await;
    let token = app.login("root", "pw").await;
    let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHAgjb8hhCbQ4/2TIVTp6pRlUi97oIezKoHrwtI5hIDU old@box";
    let r = app.post("/api/reverse/user/keys", Some(&token), json!({"host_friendly_name": "old", "key": key})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let k = r.json["id"].as_i64().unwrap();
    let r = app.post("/api/reverse/user/key-groups", Some(&token), json!({"name": "Old"})).await;
    let g = r.json["group"]["id"].as_i64().unwrap();
    let db = &app.state.db.write;
    // 舊版本寫下的樣子：只有舊表有。/ What an older version left: only the old table has it.
    sqlx::query("INSERT INTO telepy_key_group_member (user_key_id, group_id, created_at) VALUES (?, ?, '2026-01-01 00:00:00.000000')").bind(k).bind(g).execute(db).await.unwrap();
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(db::schema::KEY_GROUPS_MANY).execute(db).await.unwrap();
    db::schema::run_data_migrations(db).await.unwrap();
    db::schema::run_data_migrations(db).await.unwrap();
    let r = app.get("/api/reverse/user/key-groups", Some(&token)).await;
    assert_eq!(r.json["groups"][0]["key_ids"], json!([k]), "{}", r.text);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_key_group_membership").fetch_one(db).await.unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn groups_stay_inside_what_you_may_use() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let bob_key = first_key(&lab, &bob).await;
    let alice_key = first_key(&lab, &alice).await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("root", &[&lab.service])], false).await;
    boxm.account_home("ubuntu");
    boxm.account_home("root");
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.username(&alice, &dev, "root").await;
    let other = lab.machine("private", &[("ubuntu", &[&lab.service])], false).await;
    let private = lab.device(&alice, "private", &other).await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;

    // bob 自己的分組（alice 看不到、不受影響）。/ Bob's own grouping (alice's view is unaffected).
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&bob.token), json!({"name": "Work", "tunnel_ids": [dev.tunnel_id]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let work = r.json["group"]["id"].as_i64().unwrap();
    let mine = lab.app.get("/api/reverse/server/dashboard", Some(&bob.token)).await.json["tunnels"].clone();
    assert_eq!(group_of(&mine, dev.tunnel_id), json!(work));
    let theirs = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await.json["tunnels"].clone();
    assert_eq!(group_of(&theirs, dev.tunnel_id), Value::Null);
    // 看不到的通道不能放進來；別人的群組 404。/ Tunnels you can't see are refused; other people's groups are 404s.
    let r = lab.app.put(&format!("/api/reverse/tunnel-groups/{work}/tunnels"), Some(&bob.token), json!({"tunnel_ids": [dev.tunnel_id, private.tunnel_id]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["tunnel_ids"].is_array(), "{}", r.text);
    let r = lab.app.put(&path(private.tunnel_id, "group"), Some(&bob.token), json!({"group_id": work})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = lab.app.patch(&format!("/api/reverse/tunnel-groups/{work}"), Some(&alice.token), json!({"name": "Mine now"})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = lab.app.put(&path(dev.tunnel_id, "group"), Some(&alice.token), json!({"group_id": work})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // 金鑰群組只能放自己的金鑰，授予只能給看得到的通道 / 自己的通道群組。
    // Key groups take only your own keys; grants go only to tunnels you see and your own tunnel groups.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&bob.token), json!({"name": "Mine", "key_ids": [alice_key]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["key_ids"].is_array(), "{}", r.text);
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&bob.token), json!({"name": "Mine", "key_ids": [bob_key]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let bob_group = r.json["group"]["id"].as_i64().unwrap();
    let grants = format!("/api/reverse/user/key-groups/{bob_group}/grants");
    let r = lab.app.post(&grants, Some(&bob.token), json!({"tunnel_id": private.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "Alice's"})).await;
    let alice_tg = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&grants, Some(&bob.token), json!({"tunnel_group_id": alice_tg})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = lab.app.patch(&format!("/api/reverse/user/keys/{bob_key}"), Some(&bob.token), json!({"group_id": 999_999})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // 授予給 Work（全部帳號）→ 只裝進 bob 被允許的 ubuntu。/ Granted to Work (all accounts) → only ubuntu, bob's ceiling.
    let r = lab.app.post(&grants, Some(&bob.token), json!({"tunnel_group_id": work})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let d = sync(&lab, &bob, &dev).await;
    assert!(boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));
    assert!(!boxm.authorized_keys("root").contains(&bob.key.bare()));
    assert_eq!(lab.laptop_exec(&bob, &[(Hop::Tunnel(&dev), "ubuntu")], "whereami").await.stdout, "ubuntu@box");
    // 擁有者在面板上看得到這把是 bob 經由群組放的。/ The owner sees that bob's key came through a group.
    let owner = lab.app.get(&path(dev.tunnel_id, "device-keys"), Some(&alice.token)).await.json;
    let entry = owner["entries"].as_array().unwrap().iter().find(|e| e["owner"]["username"] == "bob").unwrap().clone();
    assert_eq!((entry["direct"].as_bool(), entry["groups"][0]["name"].as_str()), (Some(false), Some("Mine")), "{owner}");
    assert_eq!(d["my_key_groups"][0]["via_tunnel_group"]["id"], work);

    // 取消分享 → bob 的分組與授予都清掉，金鑰離開裝置。/ Unshare → bob's grouping and grants go, and so does his key.
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sync(&lab, &alice, &dev).await;
    assert!(!boxm.authorized_keys("ubuntu").contains(&bob.key.bare()));
    let r = lab.app.get("/api/reverse/tunnel-groups", Some(&bob.token)).await;
    assert_eq!(r.json["groups"][0]["tunnel_ids"], json!([]), "{}", r.text);
    // 授予給 Work 的那筆還在（Work 是 bob 自己的群組），只是 Work 裡沒有這台了。/ The grant to Work stays; Work is empty.
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&bob.token)).await;
    assert_eq!(r.json["groups"][0]["grants"][0]["tunnel_group"]["id"], work, "{}", r.text);
}

#[tokio::test]
async fn tunnel_groups_order_and_rename() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let mut ids = Vec::new();
    for name in ["A", "B", "C"] {
        let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": name})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        ids.push(r.json["group"]["id"].as_i64().unwrap());
    }
    let names = |v: &Value| v["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    // 只列一部分：其餘照原順序接在後面。/ Listing some: the rest follow in their old order.
    let r = lab.app.put("/api/reverse/tunnel-groups/order", Some(&alice.token), json!({"ids": [ids[2]]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(names(&r.json), vec!["C", "A", "B"]);
    let r = lab.app.patch(&format!("/api/reverse/tunnel-groups/{}", ids[0]), Some(&alice.token), json!({"name": "Alpha"})).await;
    assert_eq!(names(&r.json), vec!["C", "Alpha", "B"]);
    // 改成同一個名字（自己）可以，撞別組不行，空白不行。/ Its own name is fine; another group's or blank is not.
    let r = lab.app.patch(&format!("/api/reverse/tunnel-groups/{}", ids[0]), Some(&alice.token), json!({"name": "alpha"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.patch(&format!("/api/reverse/tunnel-groups/{}", ids[0]), Some(&alice.token), json!({"name": "b"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "   "})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    // 新群組排最後。/ New groups go last.
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "D"})).await;
    assert_eq!(names(&r.json), vec!["C", "alpha", "B", "D"]);
    // 金鑰群組依名稱排。/ Key groups are ordered by name.
    for name in ["zeta", "Beta"] {
        lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": name})).await;
    }
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!(names(&r.json), vec!["Beta", "zeta"]);
}

#[tokio::test]
async fn groups_carry_description_and_labels() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    for base in ["/api/reverse/tunnel-groups", "/api/reverse/user/key-groups"] {
        // 建立時給說明與標籤：標籤整理成小寫、去重複、排序；說明去頭尾空白。
        // Created with both: labels lower-cased, de-duplicated and sorted; the description trimmed.
        let r = lab.app.post(base, Some(&alice.token), json!({"name": "Prod", "description": "  web servers\nin Tokyo ", "labels": ["Web", "env=prod", "web"]})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        let id = r.json["group"]["id"].as_i64().unwrap();
        assert_eq!(r.json["group"]["description"], "web servers\nin Tokyo", "{}", r.text);
        assert_eq!(r.json["group"]["labels"], json!(["env=prod", "web"]), "{}", r.text);
        // 只給名稱的群組：空說明、沒有標籤。/ A name-only group: empty description, no labels.
        let r = lab.app.post(base, Some(&alice.token), json!({"name": "Plain"})).await;
        assert_eq!(r.json["group"]["description"], "", "{}", r.text);
        assert_eq!(r.json["group"]["labels"], json!([]), "{}", r.text);
        // PATCH 只改有給的欄位。/ PATCH changes only what it is given.
        let r = lab.app.patch(&format!("{base}/{id}"), Some(&alice.token), json!({"labels": ["db"]})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert_eq!(r.json["group"]["name"], "Prod");
        assert_eq!(r.json["group"]["description"], "web servers\nin Tokyo");
        assert_eq!(r.json["group"]["labels"], json!(["db"]));
        let r = lab.app.patch(&format!("{base}/{id}"), Some(&alice.token), json!({"description": null, "name": "Production"})).await;
        assert_eq!(r.json["group"]["name"], "Production", "{}", r.text);
        assert_eq!(r.json["group"]["description"], "");
        assert_eq!(r.json["group"]["labels"], json!(["db"]));
        // 壞標籤、太多標籤、太長的說明 = 欄位錯誤，什麼都不改。/ Bad / too many labels and a long description are field errors.
        let r = lab.app.patch(&format!("{base}/{id}"), Some(&alice.token), json!({"labels": ["-bad"]})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
        assert!(r.json["labels"].is_array(), "{}", r.text);
        let many: Vec<String> = (0..13).map(|i| format!("l{i}")).collect();
        let r = lab.app.patch(&format!("{base}/{id}"), Some(&alice.token), json!({"labels": many})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
        let r = lab.app.patch(&format!("{base}/{id}"), Some(&alice.token), json!({"description": "x".repeat(501)})).await;
        assert!(r.json["description"].is_array(), "{}", r.text);
        let r = lab.app.get(base, Some(&alice.token)).await;
        let g = r.json["groups"].as_array().unwrap().iter().find(|g| g["id"] == id).unwrap().clone();
        assert_eq!(g["labels"], json!(["db"]), "{}", r.text);
    }
}

/// 編輯視窗一次送出：PATCH 帶名稱 / 說明 / 標籤與成員清單，全部檢查過才寫——成員不行時名稱也不會先被改掉。
/// The editor saves in one request: PATCH carries name / description / labels and the member list, all checked before
/// anything is written — a refused member list leaves the name as it was.
#[tokio::test]
async fn a_group_edit_is_one_request_and_all_or_nothing() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let laptop = first_key(&lab, &alice).await;
    let bob_key = first_key(&lab, &bob).await;
    let one = lab.machine("one", &[("ubuntu", &[&lab.service])], false).await;
    one.account_home("ubuntu");
    let d1 = lab.device(&alice, "one", &one).await;
    lab.username(&alice, &d1, "ubuntu").await;
    let other = lab.machine("private", &[("ubuntu", &[&lab.service])], false).await;
    let private = lab.device(&bob, "private", &other).await;

    // --- 金鑰群組：空的群組授予給 one，再用一個 PATCH 改名並放進金鑰。/ A key group given to `one` while empty, then one PATCH renames it and puts the key in.
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Ops"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let ops = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/user/key-groups/{ops}/grants"), Some(&alice.token), json!({"tunnel_id": d1.tunnel_id})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let key_group = format!("/api/reverse/user/key-groups/{ops}");
    // 別人的金鑰：整個請求被拒，名稱沒有改。/ Someone else's key: the whole request is refused and the name is unchanged.
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"name": "Renamed", "key_ids": [laptop, bob_key]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["key_ids"].is_array(), "{}", r.text);
    // 壞的名稱：金鑰也沒有放進去。/ A bad name: the keys are not put in either.
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"name": "  ", "key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["name"].is_array(), "{}", r.text);
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!((r.json["groups"][0]["name"].as_str(), r.json["groups"][0]["key_ids"].clone()), (Some("Ops"), json!([])), "{}", r.text);
    // 寫到一半失敗（成員那一步被資料庫擋下）：名稱也退回去——兩個寫入在同一個 transaction 裡。
    // A write failing half way (the database refuses the member step): the name rolls back too — one transaction.
    let pool = &lab.app.state.db.write;
    sqlx::query("CREATE TRIGGER refuse_key_members BEFORE INSERT ON telepy_key_group_membership BEGIN SELECT RAISE(ABORT, 'refused for the test'); END").execute(pool).await.unwrap();
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"name": "Renamed", "key_ids": [laptop]})).await;
    assert!(r.status.is_server_error(), "{} {}", r.status, r.text);
    sqlx::query("DROP TRIGGER refuse_key_members").execute(pool).await.unwrap();
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!((r.json["groups"][0]["name"].as_str(), r.json["groups"][0]["key_ids"].clone()), (Some("Ops"), json!([])), "{}", r.text);
    // 都對：一次存好，金鑰裝上那台。/ All good: saved at once, and the key lands on the device.
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"name": "On call", "labels": ["ops"], "key_ids": [laptop, laptop]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["group"]["name"].as_str(), r.json["group"]["labels"].clone(), r.json["group"]["key_ids"].clone()), (Some("On call"), json!(["ops"]), json!([laptop])), "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    // `key_ids` 沒給或 null = 成員不動；[] = 清空，金鑰離開那台。/ Absent or null `key_ids` keep the members; [] empties the group and the key leaves the device.
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"description": "people on call", "key_ids": null})).await;
    assert_eq!((r.status, r.json["group"]["key_ids"].clone()), (StatusCode::OK, json!([laptop])), "{}", r.text);
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"key_ids": []})).await;
    assert_eq!((r.status, r.json["group"]["key_ids"].clone(), r.json["group"]["description"].as_str()), (StatusCode::OK, json!([]), Some("people on call")), "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&alice.key.bare()));

    // --- 通道群組：同樣一個 PATCH。/ A tunnel group: the same single PATCH.
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "Prod"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let prod = r.json["group"]["id"].as_i64().unwrap();
    let tunnel_group = format!("/api/reverse/tunnel-groups/{prod}");
    // 看不到的通道：整個請求被拒，名稱沒有改。/ A tunnel you can't see: refused whole, the name unchanged.
    let r = lab.app.patch(&tunnel_group, Some(&alice.token), json!({"name": "Renamed", "tunnel_ids": [d1.tunnel_id, private.tunnel_id]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["tunnel_ids"].is_array(), "{}", r.text);
    let r = lab.app.get("/api/reverse/tunnel-groups", Some(&alice.token)).await;
    assert_eq!((r.json["groups"][0]["name"].as_str(), r.json["groups"][0]["tunnel_ids"].clone()), (Some("Prod"), json!([])), "{}", r.text);
    sqlx::query("CREATE TRIGGER refuse_tunnel_members BEFORE INSERT ON telepy_tunnel_group_member BEGIN SELECT RAISE(ABORT, 'refused for the test'); END").execute(pool).await.unwrap();
    let r = lab.app.patch(&tunnel_group, Some(&alice.token), json!({"name": "Renamed", "tunnel_ids": [d1.tunnel_id]})).await;
    assert!(r.status.is_server_error(), "{} {}", r.status, r.text);
    sqlx::query("DROP TRIGGER refuse_tunnel_members").execute(pool).await.unwrap();
    let r = lab.app.get("/api/reverse/tunnel-groups", Some(&alice.token)).await;
    assert_eq!((r.json["groups"][0]["name"].as_str(), r.json["groups"][0]["tunnel_ids"].clone()), (Some("Prod"), json!([])), "{}", r.text);
    let r = lab.app.patch(&tunnel_group, Some(&alice.token), json!({"name": "Production", "tunnel_ids": [d1.tunnel_id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["group"]["name"].as_str(), r.json["group"]["tunnel_ids"].clone()), (Some("Production"), json!([d1.tunnel_id])), "{}", r.text);
    // 成員換了，授予給這個通道群組的金鑰群組跟著到那台。/ The members changed, so a key group given to this tunnel group follows to that device.
    let r = lab.app.patch(&key_group, Some(&alice.token), json!({"key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let grant = r.json["group"]["grants"][0]["id"].as_i64().unwrap();
    let r = lab.app.delete(&format!("{key_group}/grants/{grant}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&format!("{key_group}/grants"), Some(&alice.token), json!({"tunnel_group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(one.authorized_keys("ubuntu").contains(&alice.key.bare()));
    // `name: null` = 名稱不動。/ `name: null` leaves the name.
    let r = lab.app.patch(&tunnel_group, Some(&alice.token), json!({"tunnel_ids": [], "name": null})).await;
    assert_eq!((r.status, r.json["group"]["tunnel_ids"].clone(), r.json["group"]["name"].as_str()), (StatusCode::OK, json!([]), Some("Production")), "{}", r.text);
    sync(&lab, &alice, &d1).await;
    assert!(!one.authorized_keys("ubuntu").contains(&alice.key.bare()));
}

/// 同一個人的其他分頁會聽到金鑰來源的變更：成功的寫入才通知、只通知本人、帶著發出請求的分頁代號（那個分頁略過自己的）。
/// The person's other tabs hear about key-source changes: only successful writes notify, only the person themselves,
/// with the id of the tab that sent the request (which skips its own).
#[tokio::test]
async fn the_persons_other_tabs_hear_about_key_source_changes() {
    use axum::body::Body;
    use axum::http::{Method, Request};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let laptop = first_key(&lab, &alice).await;
    let mut mine = lab.app.state.hub.subscribe_user(alice.id);
    let mut theirs = lab.app.state.hub.subscribe_user(bob.id);
    // 收到的 KEY-SOURCES-CHANGED（別的通知不看）。/ The KEY-SOURCES-CHANGED messages received (others ignored).
    fn heard(rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        while let Ok(text) = rx.try_recv() {
            let v: Value = serde_json::from_str(&text).unwrap();
            let m = &v["message"];
            if m["action"] == "KEY-SOURCES-CHANGED" {
                out.push((m["scope"].as_str().unwrap_or_default().to_string(), m["tab"].clone()));
            }
        }
        out
    }
    let send = |method: Method, path: &str, tab: Option<&str>, body: Value| {
        let mut req = Request::builder().method(method).uri(path).header("authorization", format!("Bearer {}", alice.token)).header("content-type", "application/json");
        if let Some(tab) = tab {
            req = req.header("x-telepy-tab", tab);
        }
        lab.app.send(req.body(Body::from(body.to_string())).unwrap())
    };

    // 建立金鑰群組：通知帶著分頁代號。/ Creating a key group: the notification carries the tab id.
    let r = send(Method::POST, "/api/reverse/user/key-groups", Some("tab-1"), json!({"name": "Ops"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let ops = r.json["group"]["id"].as_i64().unwrap();
    assert_eq!(heard(&mut mine), [("key-groups".to_string(), json!("tab-1"))]);
    // 被拒絕的寫入、讀取：不通知。/ A refused write and a read: nothing.
    let r = send(Method::POST, "/api/reverse/user/key-groups", Some("tab-1"), json!({"name": "ops"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    lab.app.get("/api/reverse/user/keys/devices", Some(&alice.token)).await;
    assert_eq!(heard(&mut mine), []);
    // 金鑰換群組、通道群組、授予：各自的範圍；沒有分頁代號（CLI、MCP）或代號不像話 = null。
    // A key's groups, a tunnel group, a grant: each its scope; no tab id (the CLI, MCP) or an odd one = null.
    let r = send(Method::PATCH, &format!("/api/reverse/user/keys/{laptop}"), None, json!({"group_ids": [ops]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = send(Method::POST, "/api/reverse/tunnel-groups", Some("not a tab id!"), json!({"name": "Prod"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let prod = r.json["group"]["id"].as_i64().unwrap();
    let r = send(Method::POST, &format!("/api/reverse/user/key-groups/{ops}/grants"), Some("tab-2"), json!({"tunnel_group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = send(Method::DELETE, &format!("/api/reverse/user/key-groups/{ops}"), Some("tab-2"), Value::Null).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(
        heard(&mut mine),
        [("keys".to_string(), Value::Null), ("tunnel-groups".to_string(), Value::Null), ("key-groups".to_string(), json!("tab-2")), ("key-groups".to_string(), json!("tab-2"))]
    );
    // 沒改到任何東西的寫入：不通知（再加一次已在清單上的金鑰、授予寫回原樣、成員寫回原樣、通道放回原本的組）。
    // A write that changes nothing notifies nobody: a key re-added to a list it is on, a grant, members or a tunnel's
    // group written back as they were.
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    boxm.account_home("ubuntu");
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let list = format!("/api/reverse/server/{}/device-keys", dev.tunnel_id);
    let r = send(Method::POST, &list, Some("tab-1"), json!({"user_key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(heard(&mut mine), [("device-keys".to_string(), json!("tab-1"))], "the first add notifies");
    let r = send(Method::POST, &list, Some("tab-1"), json!({"user_key_ids": [laptop]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = send(Method::PATCH, &format!("{list}/{laptop}"), Some("tab-1"), json!({"accounts": null})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let kg = send(Method::POST, "/api/reverse/user/key-groups", Some("tab-1"), json!({"name": "Again", "key_ids": [laptop]})).await;
    let again = kg.json["group"]["id"].as_i64().unwrap();
    let r = send(Method::POST, &format!("/api/reverse/user/key-groups/{again}/grants"), Some("tab-1"), json!({"tunnel_group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = send(Method::PUT, &format!("/api/reverse/server/{}/group", dev.tunnel_id), Some("tab-1"), json!({"group_id": prod})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(heard(&mut mine).len(), 3, "the new group, its grant and the move each notify once");
    for (method, path, body) in [
        (Method::POST, list.clone(), json!({"user_key_ids": [laptop]})),
        (Method::PATCH, format!("{list}/{laptop}"), json!({"accounts": null})),
        (Method::POST, format!("/api/reverse/user/key-groups/{again}/grants"), json!({"tunnel_group_id": prod})),
        (Method::PUT, format!("/api/reverse/user/key-groups/{again}/keys"), json!({"key_ids": [laptop]})),
        (Method::PATCH, format!("/api/reverse/user/key-groups/{again}"), json!({"name": "Again"})),
        (Method::PUT, format!("/api/reverse/server/{}/group", dev.tunnel_id), json!({"group_id": prod})),
        (Method::PUT, format!("/api/reverse/tunnel-groups/{prod}/tunnels"), json!({"tunnel_ids": [dev.tunnel_id]})),
        (Method::PATCH, format!("/api/reverse/tunnel-groups/{prod}"), json!({"name": "Prod"})),
    ] {
        let r = send(method.clone(), &path, Some("tab-1"), body).await;
        assert_eq!(r.status, StatusCode::OK, "{method} {path}: {}", r.text);
        assert_eq!(heard(&mut mine), [], "{method} {path} changed nothing and notified");
    }
    // 真的改了：照樣通知。/ A real change still notifies.
    let r = send(Method::PATCH, &format!("/api/reverse/tunnel-groups/{prod}"), Some("tab-1"), json!({"name": "Production"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(heard(&mut mine), [("tunnel-groups".to_string(), json!("tab-1"))]);
    // 別人什麼都沒聽到。/ Nobody else heard anything.
    assert_eq!(heard(&mut theirs), []);
}

/// 舊的一把一組表跟著新表走（每把金鑰記它的第一個群組），退回舊版時群組才還在；只帶標籤的寫入不碰名稱。
/// The older one-group-per-key table follows the new one (each key's first group), so going back to an older build keeps
/// the groups; and a write that carries labels only does not touch the name.
#[tokio::test]
async fn the_old_member_table_follows_and_a_patch_writes_only_its_fields() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let laptop = first_key(&lab, &alice).await;
    let (desk, _) = add_key(&lab, &alice, "desk").await;
    let old = || async {
        let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT user_key_id, group_id FROM telepy_key_group_member ORDER BY user_key_id").fetch_all(&lab.app.state.db.read).await.unwrap();
        rows
    };
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Ops", "key_ids": [laptop, desk]})).await;
    let ops = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Oncall", "key_ids": [laptop]})).await;
    let oncall = r.json["group"]["id"].as_i64().unwrap();
    assert_eq!(old().await, [(laptop, ops), (desk, ops)], "each key's first group");
    // 離開第一個群組 → 舊表換成剩下的那個；都不在了 → 沒有列。/ Leaving the first group → the old table names the one left; in none → no row.
    lab.app.patch(&format!("/api/reverse/user/keys/{laptop}"), Some(&alice.token), json!({"group_ids": [oncall]})).await;
    assert_eq!(old().await, [(laptop, oncall), (desk, ops)]);
    lab.app.patch(&format!("/api/reverse/user/key-groups/{ops}"), Some(&alice.token), json!({"key_ids": []})).await;
    assert_eq!(old().await, [(laptop, oncall)]);
    lab.app.delete(&format!("/api/reverse/user/key-groups/{oncall}"), Some(&alice.token)).await;
    assert_eq!(old().await, []);
    // 一次性的重建：把舊表弄亂再跑遷移，回到跟新表一致。/ The one-time rebuild: scramble the old table, run the migration, and it matches again.
    lab.app.patch(&format!("/api/reverse/user/key-groups/{ops}"), Some(&alice.token), json!({"key_ids": [desk]})).await;
    let pool = &lab.app.state.db.write;
    sqlx::query("DELETE FROM telepy_key_group_member").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO telepy_key_group_member (user_key_id, group_id, created_at) VALUES (999, 999, '2026-01-01 00:00:00.000000')").execute(pool).await.unwrap();
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(db::schema::KEY_GROUP_MEMBER_MIRROR).execute(pool).await.unwrap();
    db::schema::run_data_migrations(pool).await.unwrap();
    assert_eq!(old().await, [(desk, ops)]);

    // 只帶標籤的寫入不寫名稱：同時進行的改名不會被蓋回去（這裡直接對資料層做同一個順序）。
    // A write with labels only does not write the name: a rename made meanwhile is not put back (the same order, straight on the data layer).
    let labels = vec!["prod".to_string()];
    let mut change = KeyChange::begin(&lab.app.state.db, Of::Person(alice.id)).await.unwrap();
    db::groups::save_key_group(change.tx(), ops, db::groups::MetaPatch { name: Some("Renamed"), ..Default::default() }, None).await.unwrap();
    db::groups::save_key_group(change.tx(), ops, db::groups::MetaPatch { labels: Some(&labels), ..Default::default() }, None).await.unwrap();
    change.commit(&lab.app.state, &Actor::web(alice.id, "alice")).await.unwrap();
    let r = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await;
    assert_eq!((r.json["groups"][0]["name"].as_str(), r.json["groups"][0]["labels"].clone(), r.json["groups"][0]["key_ids"].clone()), (Some("Renamed"), json!(["prod"]), json!([desk])), "{}", r.text);
    // 清掉說明與標籤（null）仍然有效。/ Clearing the description and labels (null) still works.
    let r = lab.app.patch(&format!("/api/reverse/user/key-groups/{ops}"), Some(&alice.token), json!({"labels": null, "description": "x"})).await;
    assert_eq!((r.json["group"]["labels"].clone(), r.json["group"]["description"].as_str(), r.json["group"]["name"].as_str()), (json!([]), Some("x"), Some("Renamed")), "{}", r.text);
}

#[tokio::test]
async fn a_key_group_goes_to_several_places_at_once() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let laptop = first_key(&lab, &alice).await;
    let one = lab.machine("one", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    let two = lab.machine("two", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    for m in [&one, &two] {
        m.account_home("ubuntu");
        m.account_home("deploy");
    }
    let d1 = lab.device(&alice, "one", &one).await;
    let d2 = lab.device(&alice, "two", &two).await;
    for d in [&d1, &d2] {
        lab.username(&alice, d, "ubuntu").await;
        lab.username(&alice, d, "deploy").await;
    }
    let bobs = lab.machine("bobs", &[("ubuntu", &[&lab.service])], false).await;
    let hidden = lab.device(&bob, "bobs", &bobs).await;

    // 一台裝置（單數）+ 一個通道群組（複數，裡面是 two）。/ One device (singular) + one tunnel group (plural, holding `two`).
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "Prod", "tunnel_ids": [d2.tunnel_id]})).await;
    let prod = r.json["group"]["id"].as_i64().unwrap();
    let r = lab.app.post("/api/reverse/user/key-groups", Some(&alice.token), json!({"name": "Laptops", "key_ids": [laptop]})).await;
    let laptops = r.json["group"]["id"].as_i64().unwrap();
    let grants = format!("/api/reverse/user/key-groups/{laptops}/grants");

    // 一個看不到的通道 → 整批都不寫。/ One tunnel she can't see → nothing of the batch is written.
    let r = lab.app.post(&grants, Some(&alice.token), json!({"targets": [{"tunnel_id": d1.tunnel_id}, {"tunnel_id": hidden.tunnel_id}]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["targets"].is_array(), "{}", r.text);
    let r = lab.app.post(&grants, Some(&alice.token), json!({"targets": [{"tunnel_group_id": prod + 1000}]})).await;
    assert!(r.json["targets"].is_array(), "{}", r.text);
    for bad in [json!({"targets": []}), json!({"targets": [{"tunnel_id": d1.tunnel_id, "tunnel_group_id": prod}]}), json!({"targets": [{"tunnel_id": d1.tunnel_id}], "tunnel_id": d1.tunnel_id}), json!({"targets": {"tunnel_id": d1.tunnel_id}})] {
        let r = lab.app.post(&grants, Some(&alice.token), bad.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad} → {}", r.text);
    }
    let list = lab.app.get("/api/reverse/user/key-groups", Some(&alice.token)).await.json;
    assert_eq!(list["groups"][0]["grants"], json!([]), "{list}");

    // 兩個對象一次給，只給 deploy；重複的只算一次。/ Both at once, only `deploy`; a repeat counts once.
    let r = lab
        .app
        .post(&grants, Some(&alice.token), json!({"targets": [{"tunnel_id": d1.tunnel_id}, {"tunnel_group_id": prod}, {"tunnel_id": d1.tunnel_id}], "accounts": ["deploy"]}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let got = r.json["group"]["grants"].as_array().unwrap().clone();
    assert_eq!(got.len(), 2, "{}", r.text);
    assert!(got.iter().all(|g| g["accounts"] == json!(["deploy"])), "{}", r.text);
    for (dev, m) in [(&d1, &one), (&d2, &two)] {
        sync(&lab, &alice, dev).await;
        assert!(m.authorized_keys("deploy").contains(&alice.key.bare()));
        assert!(!m.authorized_keys("ubuntu").contains(&alice.key.bare()));
    }

    // 再給一次（含已有的）= 改成這次的帳號，不會多出授予。/ Again, including the existing ones = their accounts change, no new grants.
    let r = lab.app.post(&grants, Some(&alice.token), json!({"targets": [{"tunnel_group_id": prod}, {"tunnel_id": d1.tunnel_id}], "accounts": null})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let got = r.json["group"]["grants"].as_array().unwrap().clone();
    assert_eq!(got.len(), 2, "{}", r.text);
    assert!(got.iter().all(|g| g["accounts"].is_null()), "{}", r.text);
    sync(&lab, &alice, &d2).await;
    assert!(two.authorized_keys("ubuntu").contains(&alice.key.bare()));

    // 舊的單一寫法照舊。/ The older single form still works.
    let r = lab.app.post(&grants, Some(&alice.token), json!({"tunnel_id": d2.tunnel_id})).await;
    assert_eq!((r.status, r.json["group"]["grants"].as_array().map(Vec::len)), (StatusCode::OK, Some(3)), "{}", r.text);
    let r = lab.app.post(&grants, Some(&alice.token), json!({"tunnel_id": hidden.tunnel_id})).await;
    assert!(r.json["tunnel_id"].is_array(), "{}", r.text);
    // `targets: null` = 沒給。/ `targets: null` means not given.
    let r = lab.app.post(&grants, Some(&alice.token), json!({"tunnel_id": d1.tunnel_id, "targets": null, "accounts": null})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post(&grants, Some(&alice.token), json!({"targets": null})).await;
    assert!(r.json["tunnel_id"].is_array(), "{}", r.text);
}
