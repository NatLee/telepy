//! 同一台區網主機還能經由哪台裝置到達：公網 IP 相同的裝置才互相比對，只在看的人看得到位址的裝置之間，
//! token 的隧道限制照樣算。拓樸與單一隧道的主機清單都帶 `also_via` / `same_public_ip`。
//! Other paths to a LAN host: only devices with the same public IP are compared, only among devices whose address
//! the viewer may see. Both the topology and a tunnel's host list carry `also_via` / `same_public_ip`.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::TestApp;
use telepy_server::db;

async fn uid(app: &TestApp, token: &str) -> i64 {
    app.get("/api/auth/user/profile", Some(token)).await.json["id"].as_i64().unwrap()
}

/// 一條隧道 + 它的端點：gateway 看到內部位址，裝置回報 `public_ip`。/ A tunnel whose device reported `public_ip`.
async fn device(app: &TestApp, user_id: i64, name: &'static str, port: u16, public_ip: &str) -> i64 {
    let db_ = &app.state.db;
    let key = format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{port:0>40} {name}");
    let t = db::tunnels::create(db_, db::tunnels::NewTunnel { user_id, host_friendly_name: name, key: &key, reverse_port: port as i64, description: None }).await.unwrap();
    let at = telepy_server::util::now_db();
    db::periods::open(db_, &db::periods::Opening { tunnel_id: t.id, at: &at, ip: "192.168.167.1", public: false, transport: "tcp", tls: None }).await.unwrap();
    let probed = db::periods::Probed { public_ip: Some((public_ip.into(), "device")), ..Default::default() };
    db::periods::probed(db_, t.id, &at, &probed, &at).await.unwrap();
    t.id
}

async fn add_host(app: &TestApp, token: &str, tunnel_id: i64, address: &str) -> i64 {
    let r = app.post(&format!("/api/reverse/server/{tunnel_id}/lan/hosts"), Some(token), json!({"address": address})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

#[tokio::test]
async fn hosts_name_the_other_devices_that_reach_them() {
    let app = common::spawn().await;
    let admin = app.login("admin", "pw").await;
    app.post("/api/site/settings", Some(&admin), json!({"allow_registration": true})).await;
    let bob = app.login("bob", "pw").await;
    let carol = app.login("carol", "pw").await;
    let (bob_id, carol_id) = (uid(&app, &bob).await, uid(&app, &carol).await);

    let office = device(&app, bob_id, "office-pi", 2201, "203.0.113.9").await;
    let garage = device(&app, bob_id, "garage-nas", 2202, "203.0.113.9").await;
    let cabin = device(&app, bob_id, "cabin", 2203, "198.51.100.1").await;
    // carol 的裝置也在同一個公網 IP 後面（同一棟樓），但 bob 看不到它。/ Carol's device shares the address; bob cannot see it.
    let theirs = device(&app, carol_id, "carol-box", 2204, "203.0.113.9").await;

    let printer_office = add_host(&app, &bob, office, "192.168.1.20").await;
    let printer_garage = add_host(&app, &bob, garage, "192.168.1.20").await;
    add_host(&app, &bob, office, "192.168.1.30").await;
    add_host(&app, &bob, cabin, "192.168.1.20").await;
    add_host(&app, &carol, theirs, "192.168.1.20").await;

    let top = app.get("/api/reverse/lan/topology", Some(&bob)).await;
    assert_eq!(top.status, StatusCode::OK, "{}", top.text);
    let tunnel = |v: &Value, id: i64| v["tunnels"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned().unwrap_or_else(|| panic!("no tunnel {id}"));
    let host = |t: &Value, address: &str| t["hosts"].as_array().unwrap().iter().find(|h| h["address"] == address).cloned().unwrap();
    let o = tunnel(&top.json, office);
    assert_eq!(o["same_public_ip"], json!([{"id": garage, "name": "garage-nas"}]), "carol's device is not named");
    assert_eq!(host(&o, "192.168.1.20")["also_via"], json!([{"tunnel_id": garage, "tunnel_name": "garage-nas", "host_id": printer_garage, "address": "192.168.1.20"}]));
    assert_eq!(host(&o, "192.168.1.30")["also_via"], json!([]), "only office-pi lists it");
    let g = tunnel(&top.json, garage);
    assert_eq!(host(&g, "192.168.1.20")["also_via"][0]["host_id"], printer_office);
    // 另一個地方的同一個私有位址不是同一台。/ The same private address somewhere else is another machine.
    let c = tunnel(&top.json, cabin);
    assert_eq!((c["same_public_ip"].clone(), host(&c, "192.168.1.20")["also_via"].clone()), (json!([]), json!([])));

    // 單一隧道的主機清單（CLI / API 用的）也一樣。/ The per-tunnel list (what the CLI reads) says the same.
    let list = app.get(&format!("/api/reverse/server/{office}/lan/hosts"), Some(&bob)).await;
    assert_eq!(list.json["same_public_ip"], json!([{"id": garage, "name": "garage-nas"}]), "{}", list.text);
    assert_eq!(host(&list.json, "192.168.1.20")["also_via"][0]["tunnel_name"], "garage-nas");

    // carol 只看得到自己的那台：沒有夥伴。/ Carol sees only her own device: no peers.
    let hers = app.get(&format!("/api/reverse/server/{theirs}/lan/hosts"), Some(&carol)).await;
    assert_eq!((hers.json["same_public_ip"].clone(), host(&hers.json, "192.168.1.20")["also_via"].clone()), (json!([]), json!([])));

    // 管理員不是這些隧道的成員：看不到也不會被列名。/ The admin is not on these tunnels and learns nothing.
    assert_eq!(app.get("/api/reverse/lan/topology", Some(&admin)).await.json["tunnels"], json!([]));

    // 公網 IP 換了就不再是夥伴。/ A device that moved is no longer a peer.
    let since = db::tunnel_endpoints::of_tunnel(&app.state.db, garage).await.unwrap().unwrap().connected_at;
    let probed = db::periods::Probed { public_ip: Some(("198.51.100.77".into(), "device")), ..Default::default() };
    db::periods::probed(&app.state.db, garage, &since, &probed, &telepy_server::util::now_db()).await.unwrap();
    let top = app.get("/api/reverse/lan/topology", Some(&bob)).await;
    let o = tunnel(&top.json, office);
    assert_eq!((o["same_public_ip"].clone(), host(&o, "192.168.1.20")["also_via"].clone()), (json!([]), json!([])));
}
