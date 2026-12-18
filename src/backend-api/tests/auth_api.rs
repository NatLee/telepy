use crate::common;

use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn setup_status_register_login_profile_refresh() {
    let app = common::spawn().await;

    let r = app.get("/api/auth/setup-status", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json, json!({"first_time_setup": true}));

    // register: first user becomes superuser
    let r = app.post("/api/auth/register", None, json!({"username": "admin", "password": "admin-password-1234"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["status"], "success");
    assert_eq!(r.json["data"]["user"]["username"], "admin");
    assert_eq!(r.json["details"], "User created successfully");

    let r = app.get("/api/auth/setup-status", None).await;
    assert_eq!(r.json, json!({"first_time_setup": false}));

    // registration is closed by default after the first user
    let r = app.post("/api/auth/register", None, json!({"username": "bob", "password": "x"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json["error"], "Registration is currently disabled.");

    // missing fields → DRF field errors
    let r = app.post("/api/auth/token", None, json!({"username": "admin"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json, json!({"password": ["This field is required."]}));

    // wrong password
    let r = app.post("/api/auth/token", None, json!({"username": "admin", "password": "nope"})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["detail"], "No active account found with the given credentials");

    // login
    let r = app.post("/api/auth/token", None, json!({"username": "admin", "password": "admin-password-1234"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let refresh = r.json["refresh_token"].as_str().unwrap().to_string();
    assert!(r.json.get("access").is_none(), "simplejwt keys must be renamed");

    // profile
    let r = app.get("/api/auth/user/profile", Some(&access)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["username"], "admin");
    assert_eq!(r.json["is_superuser"], true);
    assert_eq!(r.json["is_staff"], true);
    assert_eq!(r.json["language"], serde_json::Value::Null);
    assert_eq!(r.json["theme"], "system");
    assert_eq!(r.json["terminal_font_size"], 14);
    assert_eq!(r.json["ui_scale"], 100);
    assert_eq!(r.json["terminal_font"], "hack");
    assert_eq!(r.json["terminal_scheme"], "telepy");
    assert_eq!(r.json["terminal_bold"], "face");
    assert_eq!(r.json["terminal_ligatures"], false);
    assert!(r.json["date_joined"].as_str().unwrap().ends_with('Z'));
    assert!(r.json["last_login"].is_string(), "a password login records last_login: {}", r.text);

    // unauthenticated / bad token
    let r = app.get("/api/auth/user/profile", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["detail"], "Authentication credentials were not provided.");
    let r = app.get("/api/auth/user/profile", Some("garbage")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["code"], "token_not_valid");

    // refresh token cannot be used as access token
    let r = app.get("/api/auth/user/profile", Some(&refresh)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // refresh：換發新的 access + refresh（詳細規則在 tests/web_sessions.rs）。/ Rotation; the rules live in tests/web_sessions.rs.
    let r = app.post("/api/auth/token/refresh", None, json!({"refresh": refresh})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["access_token"].is_string());
    assert!(r.json["refresh_token"].is_string(), "the refresh token rotates: {}", r.text);
    assert!(r.json.get("access").is_none() && r.json.get("refresh").is_none(), "simplejwt keys must be renamed");
    let r = app.post("/api/auth/token/refresh", None, json!({"refresh": access})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["code"], "token_not_valid");

    // verify
    let r = app.post("/api/auth/token/verify", None, json!({"token": access})).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json, json!({}));
    let r = app.post("/api/auth/token/verify", None, json!({"token": "x.y.z"})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // google: missing credential → field error; bogus credential → a specific error with a code (#23)
    let r = app.post("/api/auth/google/token", None, json!({})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json, json!({"credential": ["This field is required."]}));
}

#[tokio::test]
async fn google_token_errors_are_specific() {
    // 沒設 client ID → 伺服器設定錯誤；有設 → 壞掉的 token 是 400。/ Not configured → 500; configured → 400.
    let mut app = common::spawn().await;
    for (client_id, status, code) in [(None, StatusCode::INTERNAL_SERVER_ERROR, "google_not_configured"), (Some("cid.apps.googleusercontent.com"), StatusCode::BAD_REQUEST, "google_invalid")] {
        let mut config = app.state.config.clone();
        config.google_client_id = client_id.map(str::to_string);
        app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
        app.router = telepy_server::app::build(app.state.clone());
        let r = app.post("/api/auth/google/token", None, json!({"credential": "not-a-jwt"})).await;
        assert_eq!(r.status, status, "{}", r.text);
        assert_eq!(r.json["code"], code);
        assert_eq!(r.json["status"], "error");
        assert!(r.json["detail"].as_str().unwrap().len() > 10);
    }
}

#[tokio::test]
async fn malformed_json_is_a_400_with_detail() {
    let app = common::spawn().await;
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/auth/token")
        .header("content-type", "application/json")
        .body(axum::body::Body::from("{not json"))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app.router.clone(), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// 同時送出一批錯的密碼（全部在第一個雜湊算完前就到了）：真的比對密碼的最多只有上限那麼多個——登入紀錄裡的
/// `bad_password` 一筆就是一次比對——其餘直接 429；之後連對的密碼也要等。
/// A burst of wrong passwords that all arrive before the first hash finishes: only the cap's worth get their password
/// checked (each check leaves one `bad_password` row in the sign-in history), the rest are refused at once, and
/// afterwards even the right password waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_parallel_wrong_passwords_gets_only_the_caps_worth_of_checks() {
    let app = common::spawn().await;
    app.login("admin", "pw").await;
    sqlx::query("UPDATE site_settings_sitesettings SET signin_max_failures = 2").execute(&app.state.db.write).await.unwrap();
    let burst = (0..8).map(|i| app.post("/api/auth/token", None, json!({"username": "admin", "password": format!("guess-{i}")})));
    let answers: Vec<StatusCode> = futures::future::join_all(burst).await.into_iter().map(|r| r.status).collect();
    assert!(answers.iter().all(|s| *s == StatusCode::UNAUTHORIZED || *s == StatusCode::TOO_MANY_REQUESTS), "{answers:?}");
    let checked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_sign_in_event WHERE reason = 'bad_password'").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(checked, 2, "passwords checked in a burst of 8 with a cap of 2: {answers:?}");
    let r = app.post("/api/auth/token", None, json!({"username": "admin", "password": "pw"})).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
}

/// 密碼登入的失敗上限（預設 5 次、鎖 15 分鐘）：第 5 次錯就 429 `too_many_attempts`，鎖住期間連正確的密碼都不收；
/// 別的帳號名稱不受影響；站台把上限設 0 就不擋。
/// The password failure cap (5 by default, 15 minutes): the fifth wrong password answers 429 `too_many_attempts`, the
/// right password is refused while locked, another account name is unaffected, and a cap of 0 turns it off.
#[tokio::test]
async fn too_many_wrong_passwords_lock_that_account_name_for_a_while() {
    let app = common::spawn().await;
    app.login("admin", "pw").await;
    let try_login = |user: &'static str, pw: &'static str| {
        let app = &app;
        async move { app.post("/api/auth/token", None, json!({"username": user, "password": pw})).await }
    };
    for i in 1..=4 {
        assert_eq!(try_login("admin", "nope").await.status, StatusCode::UNAUTHORIZED, "failure {i}");
    }
    let r = try_login("admin", "nope").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_attempts")), "{}", r.text);
    let wait = r.json["retry_after"].as_u64().unwrap();
    assert!((14 * 60..=15 * 60).contains(&wait), "{wait}");
    assert_eq!(try_login("admin", "pw").await.status, StatusCode::TOO_MANY_REQUESTS, "the right password waits too");
    // 不存在的帳號也照樣計數、照樣回 401（看不出存不存在）。/ Unknown names count and answer 401 like any wrong password.
    assert_eq!(try_login("ghost", "x").await.status, StatusCode::UNAUTHORIZED);
    // 上限設 0：不擋。/ A cap of 0 turns it off.
    sqlx::query("UPDATE site_settings_sitesettings SET signin_max_failures = 0").execute(&app.state.db.write).await.unwrap();
    assert_eq!(try_login("admin", "pw").await.status, StatusCode::OK);
    // 站台設定的範圍。/ The settings' ranges.
    let admin = app.login("admin", "pw").await;
    for (field, bad) in [("signin_max_failures", 101), ("signin_lockout_minutes", 0)] {
        let r = app.post("/api/site/settings", Some(&admin), json!({ field: bad })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}: {}", r.text);
    }
}
