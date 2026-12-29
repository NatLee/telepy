//! 裝置載體的管理與自動更新：對著假的、簽過的 release 頁（測試金鑰），管理員面板的 API、每天的自動更新（比較舊的換掉、
//! 手動放的不動、設定關掉就不做）、通知（其他管理員的站內提示 + 稽核事件）、連不到 release 頁時的失敗通知只說一次。
//! Managing and auto-updating the device carriers against a fake signed release page: the admin panel's API, the
//! daily automatic update (older copies replaced, hand-placed ones left, nothing when switched off), the notices
//! (other admins' in-app notice + audit events), and a failure announced once when the release page can't be reached.
use crate::common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio::sync::Notify;
use telepy_server::carriers::{self, archive_name, sha256_hex};
use telepy_server::ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey};

const TAG: &str = "v9.9.9";
const TARGETS: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

fn targz(bin: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let enc = flate2::write::GzEncoder::new(&mut out, flate2::Compression::fast());
        let mut b = tar::Builder::new(enc);
        let mut h = tar::Header::new_gnu();
        h.set_size(bin.len() as u64);
        h.set_mode(0o755);
        h.set_cksum();
        b.append_data(&mut h, "telepy-carrier", bin).unwrap();
        b.into_inner().unwrap().finish().unwrap();
    }
    out
}

/// 假 release 頁上的一道門：關著的時候，來拿載體的等到門開了才拿到。/ A door on the fake release page: while it is shut, whoever comes for a carrier waits until it opens.
#[derive(Default)]
struct Door {
    shut: AtomicBool,
    knocked: Notify,
    opened: Notify,
}

impl Door {
    async fn pass(&self) {
        if self.shut.load(Ordering::SeqCst) {
            self.knocked.notify_one();
            self.opened.notified().await;
        }
    }
}

async fn signed_release() -> (String, String) {
    signed_release_behind(Arc::default()).await
}

/// 一個簽過的假 release（兩個平台）；回 (網址, 公鑰那一行)。/ A fake signed release; (URL, public key line).
async fn signed_release_behind(door: Arc<Door>) -> (String, String) {
    use axum::extract::{Path, State};
    use axum::response::IntoResponse;
    use axum::routing::get;
    let key = PrivateKey::random(&mut rand10::rng(), Algorithm::Ed25519).unwrap();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut sums = String::new();
    for t in TARGETS {
        let a = targz(format!("carrier {TAG} for {t}").as_bytes());
        sums.push_str(&format!("{}  {}\n", sha256_hex(&a), archive_name(t)));
        files.insert(archive_name(t), a);
    }
    files.insert("SHA256SUMS.sig".into(), key.sign(telepy_server::release_key::NAMESPACE, HashAlg::Sha512, sums.as_bytes()).unwrap().to_pem(LineEnding::LF).unwrap().into_bytes());
    files.insert("SHA256SUMS".into(), sums.into_bytes());
    let files = Arc::new(files);
    let app = axum::Router::new()
        .route("/releases/latest", get(|| async { (StatusCode::FOUND, [(axum::http::header::LOCATION, format!("/releases/tag/{TAG}"))]).into_response() }))
        .route(
            &format!("/releases/download/{TAG}/{{file}}"),
            get(move |State(f): State<Arc<HashMap<String, Vec<u8>>>>, Path(name): Path<String>| {
                let door = door.clone();
                async move {
                    if !name.starts_with("SHA256SUMS") {
                        door.pass().await;
                    }
                    match f.get(&name) {
                        Some(b) => (StatusCode::OK, b.clone()).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                }
            }),
        )
        .with_state(files);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/releases"), key.public_key().to_openssh().unwrap())
}

/// 把一個「舊的」載體放進快取（`version` = None 代表手動放的）。/ Put an "old" carrier in the cache.
fn seed(app: &common::TestApp, target: &str, version: Option<&str>) {
    let d = app.state.config.carrier_dir.join(target);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("telepy-carrier"), b"old carrier").unwrap();
    let _ = std::fs::remove_file(d.join("sha256"));
    if let Some(v) = version {
        std::fs::write(d.join("sha256"), format!("{} {v}\n", sha256_hex(b"old carrier"))).unwrap();
    }
}

fn target<'a>(view: &'a Value, t: &str) -> &'a Value {
    view["targets"].as_array().unwrap().iter().find(|x| x["target"] == t).unwrap()
}

async fn user_id(app: &common::TestApp, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM auth_user WHERE username = ?").bind(name).fetch_one(&app.state.db.read).await.unwrap()
}

async fn events(app: &common::TestApp, kind: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = ? ORDER BY id").bind(kind).fetch_all(&app.state.db.read).await.unwrap()
}

/// 收件匣裡的動作名稱（不等待）。/ The actions waiting in a hub receiver.
fn actions(rx: &mut tokio::sync::broadcast::Receiver<telepy_server::hub::Msg>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let Ok(v) = serde_json::from_str::<Value>(&m) {
            // 通知包在 `message` 裡。/ Notifications come wrapped in `message`.
            out.push(v.get("message").cloned().unwrap_or(v));
        }
    }
    out
}

#[tokio::test]
async fn carriers_are_kept_current_announced_and_managed_by_admins() {
    let (url, public) = signed_release().await;
    let app = common::spawn_with(|c| {
        c.releases_url = url.clone();
        c.release_keys = Some(public.clone());
    })
    .await;
    let (admin, user) = app.admin_and_user("admin", "bob").await;
    let other = app.login("carol", "pw").await;
    let carol = user_id(&app, "carol").await;
    telepy_server::db::users::set_superuser(&app.state.db, carol, true).await.unwrap();
    let _ = other;

    // 只有管理員。/ Admins only.
    let r = app.get("/api/site/carriers", Some(&user)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("admin_only")), "{}", r.text);
    let r = app.get("/api/site/carriers", Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["auto_update"], true);
    assert_eq!(r.json["targets"].as_array().unwrap().len(), carriers::TARGETS.len());
    assert_eq!(r.json["keys"].as_array().unwrap().len(), 1);
    assert!(r.json["latest"]["tag"].is_null(), "nothing asked yet");

    // 快取是空的：自動更新什麼都不做，也不連外。/ An empty cache: the automatic update does nothing, no network.
    assert!(carriers::auto_update_once(&app.state).await.is_none());
    assert!(app.get("/api/site/carriers", Some(&admin)).await.json["latest"]["checked_at"].is_null());

    // 從舊 release 抓來的換掉，手動放的不動；其他管理員收到通知，稽核有一筆。
    // The older release copy is replaced, the hand-placed one left; the other admins are told, the audit log has it.
    seed(&app, TARGETS[0], Some("v0.0.1"));
    seed(&app, TARGETS[1], None);
    let mut carol_rx = app.state.hub.subscribe_user(carol);
    let run = carriers::auto_update_once(&app.state).await.expect("an automatic run");
    assert!(run.ok() && run.tag.as_deref() == Some(TAG), "{run:?}");
    assert_eq!(run.updated.iter().map(|u| u.target.as_str()).collect::<Vec<_>>(), vec![TARGETS[0]]);
    let v = app.get("/api/site/carriers", Some(&admin)).await.json;
    assert_eq!(target(&v, TARGETS[0])["cached"]["version"], TAG);
    assert!(target(&v, TARGETS[1])["cached"]["version"].is_null(), "hand-placed stays");
    assert_eq!(v["latest"]["tag"], TAG);
    assert_eq!(v["last_run"]["trigger"], "auto");
    let got = actions(&mut carol_rx);
    let n = got.iter().find(|m| m["action"] == "CARRIERS-UPDATED").expect("CARRIERS-UPDATED to the admins");
    assert_eq!((n["tag"].as_str(), n["targets"][0].as_str()), (Some(TAG), Some(TARGETS[0])));
    let e = events(&app, "carriers_updated").await;
    assert!(e.len() == 1 && e[0].contains("automatically") && e[0].contains("x86_64-unknown-linux-musl (v0.0.1)"), "{e:?}");
    // 今天已經問過：不會再問。/ Already asked today: not again.
    seed(&app, TARGETS[0], Some("v0.0.1"));
    assert!(carriers::auto_update_once(&app.state).await.is_none(), "once a day");

    // 手動：立即檢查、只更新指定的平台、不存在的平台 400；按的人自己不收通知，別的管理員收。
    // Manual: check now, update a picked platform, an unknown one is 400; the clicking admin isn't notified, others are.
    let r = app.post("/api/site/carriers/check", Some(&admin), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["updating"], false, "the answer comes after the check finished");
    assert!(target(&r.json, TARGETS[0])["update_available"].as_bool().unwrap(), "{}", r.text);
    let r = app.post("/api/site/carriers/update", Some(&admin), json!({"targets": ["mips-unknown-linux-musl"]})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = app.post("/api/site/carriers/update", Some(&user), json!({})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let admin_id = user_id(&app, "admin").await;
    let mut admin_rx = app.state.hub.subscribe_user(admin_id);
    let r = app.post("/api/site/carriers/update", Some(&admin), json!({"targets": [TARGETS[0], TARGETS[1]]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let run = &r.json["run"];
    assert_eq!((run["trigger"].as_str(), run["by"].as_str()), (Some("manual"), Some("admin")));
    let was: Vec<(&str, &str)> = run["updated"].as_array().unwrap().iter().map(|u| (u["target"].as_str().unwrap(), u["was"].as_str().unwrap())).collect();
    assert_eq!(was, vec![(TARGETS[0], "release"), (TARGETS[1], "manual")], "{run}");
    assert_eq!(target(&r.json["carriers"], TARGETS[1])["cached"]["version"], TAG);
    assert_eq!(r.json["carriers"]["updating"], false);
    assert!(actions(&mut admin_rx).iter().all(|m| m["action"] != "CARRIERS-UPDATED"), "the admin who clicked is not notified");
    assert!(actions(&mut carol_rx).iter().any(|m| m["action"] == "CARRIERS-UPDATED" && m["by"] == "admin"));
    // 裝置下載的是新的。/ Devices download the new one.
    let r = app.get(&format!("/api/join/carrier/{}", TARGETS[1]), None).await;
    assert_eq!(r.text, format!("carrier {TAG} for {}", TARGETS[1]));
    // 空的 body = 全部平台：這兩個已經是最新，其他平台這個 release 沒有 → 失敗清單。
    // An empty body = every platform: these two are current, the rest are missing from this release.
    let r = app.request(axum::http::Method::POST, "/api/site/carriers/update", Some(&admin), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["run"]["current"].as_array().unwrap().len(), 2);
    assert_eq!(r.json["run"]["failed"].as_array().unwrap().len(), carriers::TARGETS.len() - 2);
    assert!(events(&app, "carriers_update_failed").await.iter().any(|m| m.contains("by admin")));

    // 設定關掉：自動更新不做。/ Switched off: no automatic update.
    let r = app.post("/api/site/settings", Some(&admin), json!({"carrier_auto_update": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/site/carriers", Some(&admin)).await.json["auto_update"], false);
}

/// 裝置要一個伺服器還沒有的載體，伺服器就去抓：稽核日誌說抓了哪一個、哪一版。已經有的、抓不到的，都沒有換掉什麼，也就沒有那一行。
/// 裝置中途離開，伺服器還是抓完、記下。
/// A device asks for a carrier the server doesn't have yet, and it goes and gets it: the audit log says which one and which version. One it
/// has, or can't get, replaced nothing, so there is no line. A device that leaves halfway doesn't stop the download or its line.
#[tokio::test]
async fn the_first_request_for_a_carrier_is_told() {
    let door = Arc::new(Door::default());
    let (url, public) = signed_release_behind(door.clone()).await;
    let app = common::spawn_with(|c| {
        c.releases_url = url.clone();
        c.release_keys = Some(public.clone());
    })
    .await;
    let path = |target: &str, more: &str| format!("/api/join/carrier/{target}{more}");
    let told = |target: &str| common::line("carriers_updated", format!("Telepy itself downloaded the device carrier for {target} ({TAG}): a device asked for it"));
    // 同時來的兩個請求只抓一次。/ Two requests at once fetch it once.
    let (sum, bin) = (path(TARGETS[0], "/sha256"), path(TARGETS[0], ""));
    let (both, lines) = common::lines_of(&app, async { tokio::join!(app.get(&sum, None), app.get(&bin, None)) }).await;
    assert_eq!((both.0.status, both.1.status), (StatusCode::OK, StatusCode::OK), "{}", both.0.text);
    assert_eq!(lines, told(TARGETS[0]));
    for (asked, status) in [(bin.as_str(), StatusCode::OK), (&path(carriers::TARGETS[2].name, "/sha256"), StatusCode::SERVICE_UNAVAILABLE)] {
        let (r, lines) = common::lines_of(&app, app.get(asked, None)).await;
        assert_eq!((r.status, lines), (status, vec![]), "{asked}");
    }
    door.shut.store(true, Ordering::SeqCst);
    let (_, lines) = common::lines_of(&app, async {
        let asked = path(TARGETS[1], "");
        tokio::select! {
            r = app.get(&asked, None) => panic!("answered while the file was held back: {}", r.status),
            () = door.knocked.notified() => {} // 檔案下載到一半，裝置離開了。/ The device leaves in the middle of the download.
        }
        door.opened.notify_one();
        common::wait::until_async("the download to be told", common::wait::LIMIT, async || events(&app, "carriers_updated").await.len() == 2).await;
    })
    .await;
    assert_eq!(lines, told(TARGETS[1]));
}

/// `telepy-server fetch-carriers`：換掉了什麼、沒抓到什麼，也寫進稽核日誌，說是在伺服器上打的指令。什麼都沒換就沒有那一行；第一次啟動之前
/// 就跑的話還沒有資料庫，它也不會建一個出來。
/// `telepy-server fetch-carriers`: what it replaced and what it couldn't get goes to the audit log too, as a command typed on the server. With
/// nothing replaced there is no line. Run before the first start there is no database yet, and it doesn't make one.
#[tokio::test]
async fn the_command_that_fetches_them_is_told() {
    let (url, public) = signed_release().await;
    let run = async |dir: &std::path::Path| {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_telepy-server"));
        let command = command.arg("fetch-carriers").env("DATA_DIR", dir).env("LOG_ROOT", dir.join("logs")).env("TELEPY_RELEASES_URL", &url).env("TELEPY_RELEASE_KEYS", &public);
        let out = command.env_remove("DB_PATH").env_remove("CARRIER_DIR").output().await.unwrap();
        // 這個假的 release 只有兩個平台，其他的抓不到，所以指令說有沒做成的。/ This fake release has two platforms only; the others can't be fetched, so the command says something failed.
        assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let bare = tempfile::tempdir().unwrap();
    assert_eq!(run(bare.path()).await, "");
    assert!(!bare.path().join("db.sqlite3").exists(), "no database was made");

    let app = common::spawn().await;
    let by = "telepy-server (command line)";
    let (said, lines) = common::lines_of(&app, run(&app.state.config.data_dir)).await;
    assert_eq!((said.as_str(), lines.len()), ("", 2), "{lines:?}");
    assert_eq!(lines[0], common::line("carriers_updated", format!("device carriers updated to {TAG} by {by}: {} (new), {} (new)", TARGETS[0], TARGETS[1]))[0]);
    assert!(lines[1].0 == "carriers_update_failed" && lines[1].1.starts_with(&format!("device carrier update by {by} failed: ")), "{lines:?}");
    // 兩個平台都是最新的了：這一次只有沒做成的那一行。/ Both platforms are current now: this time only what failed is told.
    let (_, again) = common::lines_of(&app, run(&app.state.config.data_dir)).await;
    assert_eq!(again, lines[1..]);
    // 另一個程序寫的行也在雜湊鏈裡，伺服器接著寫下去。/ Lines written by another process are in the hash chain as well, and the server goes on from them.
    app.state.gateway.event("carriers_updated", None, None, None, "the server's own".into()).await;
    assert!(telepy_server::db::audit_chain::verify(&app.state.db).await.unwrap().ok);
}

/// 抓不到的時候誰看得到什麼：管理員的面板說完整的網址（要靠它找問題）；裝置拿到的回答（不用登入）、稽核日誌、站內提示和 webhook 只到主機，
/// 因為鏡像的路徑可能就是祕密。連不到、和轉址到別的地方，都一樣。
/// Who sees what when a fetch fails: the administrators' panel has the whole address (it takes that to find the fault). What a device is answered
/// (without signing in), the audit log, the in-app notice and the webhooks stop at the host, as a mirror's path may well be the secret. The same
/// for a page that can't be reached and one that redirects elsewhere.
#[tokio::test]
async fn only_the_panel_says_the_whole_address_of_the_releases() {
    use axum::response::Redirect;
    let elsewhere = axum::Router::new().route("/private-mirror/releases/latest", axum::routing::get(|| async { Redirect::temporary("/private-mirror/sign-in?token=s3cret") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirects = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, elsewhere).await.unwrap() });
    for host in ["127.0.0.1:9", &redirects] {
        let app = common::spawn_with(|c| c.releases_url = format!("http://{host}/private-mirror/releases")).await;
        let (admin, _) = app.admin_and_user("admin", "bob").await;
        let mut inbox = app.state.hub.subscribe_user(user_id(&app, "admin").await);
        seed(&app, TARGETS[0], Some("v0.0.1"));
        let (_, lines) = common::lines_of(&app, carriers::auto_update_once(&app.state)).await;
        let answer = app.get(&format!("/api/join/carrier/{}/sha256", TARGETS[1]), None).await;
        assert_eq!((lines.len(), lines[0].0.as_str(), answer.status), (1, "carriers_update_failed", StatusCode::SERVICE_UNAVAILABLE), "{lines:?} {}", answer.text);
        let notice = actions(&mut inbox).into_iter().find(|m| m["action"] == "CARRIERS-UPDATE-FAILED").unwrap();
        for told in [&lines[0].1, &answer.text, &notice.to_string()] {
            assert!(told.contains(&format!("http://{host}/…")) && !told.contains("private-mirror") && !told.contains("s3cret"), "{told}");
        }
        let panel = app.get("/api/site/carriers", Some(&admin)).await.text;
        assert!(panel.contains(&format!("GET http://{host}/private-mirror/releases/latest")) || panel.contains("/private-mirror/sign-in"), "{panel}");
    }
}

/// 連不到 release 頁：自動更新失敗通知一次（站內 + 稽核事件），快取照常給裝置。
/// The release page unreachable: the automatic failure is announced (in-app + audit), the cache keeps serving.
#[tokio::test]
async fn an_unreachable_release_page_is_announced_and_the_cache_keeps_serving() {
    let app = common::spawn().await;
    let (admin, _) = app.admin_and_user("admin", "bob").await;
    let admin_id = user_id(&app, "admin").await;
    seed(&app, TARGETS[0], Some("v0.0.1"));
    let mut rx = app.state.hub.subscribe_user(admin_id);
    let run = carriers::auto_update_once(&app.state).await.expect("a failed run is reported");
    assert!(run.failure().unwrap().contains("cannot read the latest release"), "{run:?}");
    let got = actions(&mut rx);
    assert!(got.iter().any(|m| m["action"] == "CARRIERS-UPDATE-FAILED"), "{got:?}");
    assert_eq!(events(&app, "carriers_update_failed").await.len(), 1);
    let v = app.get("/api/site/carriers", Some(&admin)).await.json;
    assert!(v["latest"]["error"].as_str().unwrap().len() > 0);
    assert_eq!(app.get(&format!("/api/join/carrier/{}", TARGETS[0]), None).await.text, "old carrier");
}
