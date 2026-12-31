//! 稽核日誌的測試共用的：送一個請求，看它寫下哪幾行；和走到那幾行需要的東西（一條通道、一把 token、第二因素）。
//! What the tests of the audit log share: send a request and see which lines it writes; and what it takes to get there (a tunnel,
//! a token, a second factor).
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::sqlite::SqliteOperation;
use telepy_server::{db, mfa};

use super::{device_key, line, lines_of, Resp, TestApp};

/// 一次請求：要成功，回它寫下的那幾行。用 token 送的寫入每次都另有一行 `token_call`，不算在內。
/// One request, which must succeed; the lines it wrote. A write sent with a token always has a `token_call` line as well, which isn't counted.
pub async fn said(app: &TestApp, token: &str, method: Method, path: &str, body: Value) -> (Resp, Vec<(String, String)>) {
    let what = format!("{method} {path} {body}");
    let (r, mut lines) = lines_of(app, app.request(method, path, Some(token), Some(body))).await;
    assert!(r.status.is_success(), "{what}: {} {}", r.status, r.text);
    lines.retain(|(kind, _)| kind != "token_call");
    (r, lines)
}

/// 同 [`said`]，只看這一種：真的裝置連著的時候，別的事也會在這時留下紀錄。
/// Like [`said`], of this one kind only: with a real device connected other things leave lines in the meantime too.
pub async fn said_of(app: &TestApp, token: &str, kind: &str, method: Method, path: &str, body: Value) -> Vec<String> {
    said(app, token, method, path, body).await.1.into_iter().filter(|(k, _)| k == kind).map(|(_, text)| text).collect()
}

/// 一步一步送出去，每一步的紀錄要正好是這幾行（都是同一種）。/ Sends these one after another; each must leave exactly these lines, all of one kind.
pub async fn steps(app: &TestApp, token: &str, kind: &str, steps: &[(Method, &str, Value, &[&str])]) {
    for (n, (method, path, body, want)) in steps.iter().enumerate() {
        let (_, lines) = said(app, token, method.clone(), path, body.clone()).await;
        let want: Vec<(String, String)> = want.iter().flat_map(|text| line(kind, *text)).collect();
        assert_eq!(lines, want, "step {n}: {method} {path} {body}");
    }
}

/// 這幾種的紀錄說的是誰（`about_user_id`）：「種類 帳號」，一樣的算一個，照字母排；誰也沒說到的是 `-`。那個人讀得到，通道不歸他管也一樣（`tests/log_reads.rs`）。
/// Whom the lines of these kinds are about (`about_user_id`), as "kind account", each once and in alphabetical order; `-` for nobody. That person reads them, on a tunnel
/// they don't manage too (`tests/log_reads.rs`).
pub async fn about(app: &TestApp, kinds: &[&str]) -> Vec<String> {
    let sql = "SELECT DISTINCT e.event || ' ' || COALESCE(u.username, '-') FROM telepy_gateway_event e LEFT JOIN auth_user u ON u.id = e.about_user_id \
               WHERE e.event IN (SELECT value FROM json_each(?)) ORDER BY 1";
    sqlx::query_scalar(sql).bind(json!(kinds).to_string()).fetch_all(&app.state.db.read).await.unwrap()
}

/// 整個資料庫現在的樣子，一張表一段。「什麼都沒變」就是這個沒變。登入上次用的時間不算：每個請求都可能更新它。
/// The whole database as it is now, table by table: nothing changed means this didn't. When a sign-in was last used doesn't count: any request may update that.
pub async fn everything(app: &TestApp) -> BTreeMap<String, Vec<String>> {
    let db = &app.state.db.read;
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").fetch_all(db).await.unwrap();
    let mut all = BTreeMap::new();
    for table in tables {
        let columns = "SELECT name FROM pragma_table_info(?1) WHERE ?1 <> 'telepy_web_session' OR name <> 'last_used_at'";
        let columns: Vec<String> = sqlx::query_scalar(columns).bind(&table).fetch_all(db).await.unwrap();
        let row = columns.iter().map(|column| format!("quote(\"{column}\")")).collect::<Vec<_>>().join(" || ', ' || ");
        let rows = sqlx::query_scalar(&format!("SELECT {row} FROM \"{table}\"")).fetch_all(db).await.unwrap();
        all.insert(table, rows);
    }
    all
}

/// 哪幾張表不一樣了，和它們現在的樣子。/ The tables that are different now, as they are now.
pub fn different(was: &BTreeMap<String, Vec<String>>, is: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    is.iter().filter(|(table, rows)| was.get(*table) != Some(*rows)).map(|(table, rows)| format!("{table}: {rows:?}")).collect()
}

/// 寫入連線每一次提交動了哪些表，和它在稽核日誌裡加了幾行。看「改動和它那幾行是同一次提交」：分成兩次，中間斷掉就是改了卻沒有紀錄。
/// Which tables each commit of the writing connection touched, and how many lines it added to the audit log. For "the change and its lines are one commit": as two, a crash
/// in between leaves a change that nothing was said about.
#[derive(Clone, Default)]
pub struct Commits(Arc<Mutex<Vec<Commit>>>);

#[derive(Default)]
struct Commit {
    tables: BTreeSet<String>,
    lines: usize,
}

impl Commits {
    /// 從現在開始看。寫入連線換了一條就看不到了：有交易在裡面斷掉的時候會換。
    /// Looks from now on. It sees nothing more once the writing connection was replaced, as it is when a transaction broke down in it.
    pub async fn watch(app: &TestApp) -> Commits {
        let commits = Commits::default();
        let touched: Arc<Mutex<Commit>> = Arc::default();
        let mut writer = app.state.db.write.acquire().await.unwrap();
        let mut handle = writer.lock_handle().await.unwrap();
        let (row, all, end) = (touched.clone(), commits.0.clone(), touched.clone());
        handle.set_update_hook(move |change| {
            let mut now = row.lock().unwrap();
            now.lines += usize::from(change.table == "telepy_gateway_event" && change.operation == SqliteOperation::Insert);
            now.tables.insert(change.table.to_string());
        });
        handle.set_commit_hook(move || {
            all.lock().unwrap().push(std::mem::take(&mut *end.lock().unwrap()));
            true
        });
        handle.set_rollback_hook(move || *touched.lock().unwrap() = Commit::default());
        drop(handle);
        commits
    }

    /// 寫了這張表的每一次提交，稽核日誌多了幾行。/ For each commit that wrote this table: how many lines it added to the audit log.
    pub fn told(&self, table: &str) -> Vec<usize> {
        self.0.lock().unwrap().iter().filter(|commit| commit.tables.contains(table)).map(|commit| commit.lines).collect()
    }
}

pub async fn user_id(app: &TestApp, name: &str) -> i64 {
    db::users::by_username(&app.state.db, name).await.unwrap().unwrap().id
}

/// 一條通道，後面沒有裝置。/ A tunnel with no device behind it.
pub async fn tunnel(app: &TestApp, token: &str, name: &str, port: u16) -> i64 {
    let r = app.post("/api/reverse/server/keys", Some(token), json!({"host_friendly_name": name, "key": device_key(name), "reverse_port": port})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

/// 通道上的一個登入帳號。/ A login account on the tunnel.
pub async fn login(app: &TestApp, token: &str, tunnel: i64, name: &str) -> i64 {
    let r = app.post("/api/reverse/server/usernames", Some(token), json!({"reverse_server": tunnel, "username": name})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

/// 叫這個名字的 API token。/ An API token of this name.
pub async fn api_token(app: &TestApp, token: &str, name: &str, scopes: &[&str]) -> String {
    let r = app.post("/api/auth/tokens", Some(token), json!({"name": name, "scopes": scopes, "confirm": scopes, "expires_at": "2099-01-01T00:00:00Z"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["secret"].as_str().unwrap().to_string()
}

pub fn code_now(secret_b32: &str) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    // 載具的測試也編這個檔，而它沒有 chrono。/ The carrier's tests compile this file too, and have no chrono.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    format!("{:06}", mfa::hotp(&secret, mfa::totp_step(now.as_secs())))
}

/// 開始設定驗證器 App，回它的金鑰。/ Begins to set up an authenticator app; its secret.
pub async fn set_up_totp(app: &TestApp, token: &str) -> String {
    let r = app.post("/api/auth/mfa/totp/setup", Some(token), json!({"password": "pw"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["secret"].as_str().unwrap().to_string()
}

/// 用驗證器再確認一次是本人；同一個 30 秒裡也能一直用。/ Confirms it's them with the app, as often as needed within the same 30 seconds.
pub async fn proof(app: &TestApp, secret: &str) -> Value {
    sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL").execute(&app.state.db.write).await.unwrap();
    json!({"reauth": {"method": "totp", "code": code_now(secret)}})
}
