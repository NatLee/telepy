//! 整合測試共用：臨時 SQLite + 完整 Router，用 tower `oneshot` 打請求（不開真正的 socket）。

#![allow(dead_code)]

pub mod lab;
pub mod leftovers;
pub mod log;
pub mod mcp;
pub mod wait;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use telepy_server::access_change::{self, Actor, Ask, Change};
use telepy_server::config::Config;
use telepy_server::db::{self, Db};
use telepy_server::permissions::Permission;
use telepy_server::state::AppState;

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    _dir: tempfile::TempDir,
}

/// 一把真的、每次都不同的 ed25519 公鑰（`ssh-ed25519 AAAA… <comment>`）：建通道的裝置金鑰要過格式與重複檢查。
/// A real, fresh ed25519 public key line: tunnel creation checks a device key's format and uniqueness.
#[allow(dead_code)]
pub fn device_key(comment: &str) -> String {
    use russh::keys::{Algorithm, PrivateKey};
    let k = PrivateKey::random(&mut rand10::rng(), Algorithm::Ed25519).unwrap();
    format!("{} {comment}", k.public_key().to_openssh().unwrap())
}

/// 不經過路由改存取，像這個人剛在網頁上確認過是本人。/ Changes access without a route, as this person would on the web having just confirmed it's them.
pub async fn change(state: &AppState, by: i64, change: Change) {
    let by = db::users::by_id(&state.db, by).await.unwrap().unwrap();
    // 跟路由一樣，不為這個人自己的分享再通知一次。/ Like the routes, no second notice about someone's own share.
    let told = match change {
        Change::Share { person, .. } | Change::Edit { person, .. } | Change::End { person, .. } => [person].into(),
        _ => Default::default(),
    };
    let actor = Actor::web(by.id, &by.username).confirmed();
    access_change::run(state, Ask { told, ..Ask::new(actor, vec![change]) }).await.unwrap();
}

/// 把通道分享給一個人，沒有期限。/ Shares a tunnel with someone, with no end.
pub async fn share(state: &AppState, tunnel: i64, by: i64, person: i64, level: Permission, accounts: &[i64]) {
    change(state, by, Change::Share { tunnel, person, by, level, accounts: accounts.iter().copied().collect(), expires_at: None }).await;
}

/// 改成「檢視」，帳號和期限不動。/ Down to VIEW, accounts and end as they are.
pub async fn only_view(state: &AppState, tunnel: i64, by: i64, person: i64) {
    change(state, by, Change::Edit { tunnel, person, level: Some(Permission::View), accounts: None, expires_at: None }).await;
}

/// 刪掉一條通道（不經過 API，什麼都不說）。/ Deletes a tunnel, not by way of the API and with nothing told.
pub async fn delete_tunnel(state: &AppState, id: i64) {
    access_change::delete_tunnel(state, id, async |_, _| Ok(()), || ()).await.unwrap().expect("it was there");
}

/// 做一件事，回它的結果和稽核日誌多了哪幾行（種類, 那一句）。/ Does something; its result and the lines the audit log gained: (kind, sentence).
pub async fn lines_of<T>(app: &TestApp, act: impl std::future::Future<Output = T>) -> (T, Vec<(String, String)>) {
    let last: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM telepy_gateway_event").fetch_one(&app.state.db.read).await.unwrap();
    let out = act.await;
    let lines = sqlx::query_as("SELECT event, message FROM telepy_gateway_event WHERE id > ? ORDER BY id").bind(last).fetch_all(&app.state.db.read).await.unwrap();
    (out, lines)
}

/// 日誌該多的就是這一行。/ The one line the log should gain.
pub fn line(kind: &str, text: impl Into<String>) -> Vec<(String, String)> {
    vec![(kind.to_string(), text.into())]
}

/// 公司帳號同步的請求：帶它的權杖、`application/scim+json`。/ A request of the company directory: with its token, as `application/scim+json`.
pub async fn scim(app: &TestApp, method: Method, path: &str, token: &str, body: Option<Value>) -> Resp {
    let req = Request::builder().method(method).uri(format!("/api/scim/v2{path}")).header(header::AUTHORIZATION, format!("Bearer {token}"));
    let req = match body {
        Some(b) => req.header(header::CONTENT_TYPE, "application/scim+json").body(Body::from(b.to_string())),
        None => req.header(header::ACCEPT, "application/scim+json").body(Body::empty()),
    };
    app.send(req.unwrap()).await
}

pub async fn spawn() -> TestApp {
    spawn_with(|_| {}).await
}

/// 同 `spawn`，但先讓測試改 Config（例如固定的 `TRUSTED_PROXY_HOPS`）。/ `spawn` with a Config hook.
#[allow(dead_code)]
pub async fn spawn_with(customize: impl FnOnce(&mut Config)) -> TestApp {
    // 不用環境變數（測試並行時會互相覆蓋），直接改 Config 欄位。
    // Avoid env vars (parallel tests race on them); set the Config fields directly.
    let dir = leftovers::tempdir();
    let mut config = Config::from_env();
    // 測試不碰網路：載體只從暫存目錄來，release 頁指到沒人聽的位址（測試要的話自己改）。
    // No network: carriers from the temp dir only, the release page unreachable (a test may point it elsewhere).
    config.carrier_dir = dir.path().join("carriers");
    // GeoIP / 廠商表也只在暫存目錄（更新會寫檔，不能寫進原始碼樹的 ./data）。/ GeoIP and vendor data in the temp dir too.
    config.geoip_dir = dir.path().join("geoip");
    config.oui_dir = dir.path().join("oui");
    config.releases_url = "http://127.0.0.1:9/releases".to_string();
    customize(&mut config);
    config.data_dir = dir.path().to_path_buf();
    config.db_path = dir.path().join("db.sqlite3");
    config.log_root = dir.path().join("logs");
    config.reverse_server_ssh_port = "24242".to_string();
    config.server_domain = Some("telepy.test".to_string());
    config.internal_api_token = "internal-secret".to_string();
    config.ssh_logs_path = dir.path().join("missing.log");
    let db = Db::open(&config.db_path).await.unwrap();
    db::schema::ensure_schema(&db.write).await.unwrap();
    let state = AppState::new(config, db).unwrap();
    // 跟正式執行一樣，加入的票寫進資料庫。/ As in a real run, join tickets are written to the database.
    state.join.attach(state.db.clone()).await.unwrap();
    let router = telepy_server::app::build(state.clone());
    TestApp { router, state, _dir: dir }
}

pub struct Resp {
    pub status: StatusCode,
    pub json: Value,
    pub text: String,
    pub headers: axum::http::HeaderMap,
}

impl TestApp {
    pub async fn request(&self, method: Method, path: &str, token: Option<&str>, body: Option<Value>) -> Resp {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        // 跟網頁的 `apiFetch` 一樣：每個請求都標 JSON，不帶內容的也標。/ As the web's `apiFetch`: every request is marked as JSON, one without a body too.
        let body = body.map_or_else(Body::empty, |v| Body::from(v.to_string()));
        self.send(req.header(header::CONTENT_TYPE, "application/json").body(body).unwrap()).await
    }

    /// 送任意請求（自訂 header / form body 用）。/ Send an arbitrary request (custom headers, form bodies).
    pub async fn send(&self, req: Request<Body>) -> Resp {
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).to_string();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Resp { status, json, text, headers }
    }

    pub async fn get(&self, path: &str, token: Option<&str>) -> Resp {
        self.request(Method::GET, path, token, None).await
    }
    pub async fn post(&self, path: &str, token: Option<&str>, body: Value) -> Resp {
        self.request(Method::POST, path, token, Some(body)).await
    }
    pub async fn put(&self, path: &str, token: Option<&str>, body: Value) -> Resp {
        self.request(Method::PUT, path, token, Some(body)).await
    }
    pub async fn patch(&self, path: &str, token: Option<&str>, body: Value) -> Resp {
        self.request(Method::PATCH, path, token, Some(body)).await
    }
    pub async fn delete(&self, path: &str, token: Option<&str>) -> Resp {
        self.request(Method::DELETE, path, token, None).await
    }

    /// 換掉 ssh 執行檔（terminal 測試用假程式）：重建 state + router。
    pub async fn set_ssh_binary(&mut self, path: &str) {
        let mut config = self.state.config.clone();
        config.ssh_binary = path.to_string();
        let db = self.state.db.clone();
        self.state = AppState::new(config, db).unwrap();
        self.router = telepy_server::app::build(self.state.clone());
    }

    /// 第一個使用者（管理員）+ 一個一般使用者，回 (admin token, user token)。會先開放註冊。
    /// The first user (a superuser) plus a regular user; opens registration in between.
    pub async fn admin_and_user(&self, admin: &str, user: &str) -> (String, String) {
        let a = self.login(admin, "pw").await;
        let r = self.post("/api/site/settings", Some(&a), serde_json::json!({"allow_registration": true})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let u = self.login(user, "pw").await;
        (a, u)
    }

    /// 稽核雜湊鏈的外部錨點檔（`<log_root>/audit-anchors.log`）。/ The audit chain's anchors file.
    pub fn audit_anchors_file(&self) -> std::path::PathBuf {
        self.state.config.log_root.join(telepy_server::db::audit_chain::ANCHORS_FILE)
    }

    /// 建帳號（還沒有的話），不登入。第一個帳號是管理員。/ Create the account if missing, without signing in.
    pub async fn create_user(&self, username: &str, password: &str) {
        if telepy_server::db::users::by_username(&self.state.db, username).await.unwrap().is_none() {
            let pw = password.to_string();
            let hash = tokio::task::spawn_blocking(move || telepy_server::auth::password::make_password(&pw)).await.unwrap();
            telepy_server::db::users::create(&self.state.db, telepy_server::db::users::NewUser { username, password_hash: &hash, email: "", first_name: "", last_name: "" })
                .await
                .unwrap();
        }
    }

    /// 建帳號（還沒有的話）+ 登入，回 access token。帳號直接建在資料庫：註冊有模式、密碼規則與頻率上限，跟用這個
    /// helper 的測試無關（註冊本身在 `tests/auth_api.rs` 測）。第一個帳號是管理員。
    /// Create the account (if missing) and log in; returns the access token. The account goes straight into the
    /// database: registration has modes, password rules and a rate limit that the tests using this helper don't care
    /// about (registration itself is tested in `tests/auth_api.rs`). The first account is the administrator.
    pub async fn login(&self, username: &str, password: &str) -> String {
        self.create_user(username, password).await;
        let r = self.post("/api/auth/token", None, serde_json::json!({"username": username, "password": password})).await;
        assert_eq!(r.status, StatusCode::OK, "login: {}", r.text);
        r.json["access_token"].as_str().unwrap().to_string()
    }

    /// 這個人剛用 `method`（google / sso / password / passkey）開的網頁登入，不經過登入頁；回 token pair。
    /// A web sign-in this person has just made with `method` (google / sso / password / passkey), without the sign-in page; returns the token pair.
    pub async fn signed_in(&self, user_id: i64, method: &str) -> Value {
        let meta = telepy_server::client_ip::ClientMeta { ip: Some("203.0.113.9".into()), user_agent: None };
        telepy_server::auth::sessions::issue(&self.state, user_id, &meta, method, None).await.unwrap()
    }

    /// 這個人最近一次網頁登入改成 `minutes` 分鐘前的事，提供者當時說是本人的話也是。
    /// Makes this person's latest web sign-in `minutes` old, and what a provider said about it then as well.
    pub async fn sign_in_aged(&self, user_id: i64, minutes: u64) {
        // 載具的測試也編這個檔，而它沒有 chrono。/ The carrier's tests compile this file too, and have no chrono.
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60 * minutes);
        let set = "created_at = ?1, confirmed_at = IIF(confirmed_at IS NULL, NULL, ?1)";
        let done = sqlx::query(&format!("UPDATE telepy_web_session SET {set} WHERE id = (SELECT MAX(id) FROM telepy_web_session WHERE user_id = ?2)"))
            .bind(telepy_server::util::db_time(then.into()))
            .bind(user_id)
            .execute(&self.state.db.write)
            .await
            .unwrap();
        assert_eq!(done.rows_affected(), 1, "one sign-in of {user_id}");
    }
}
