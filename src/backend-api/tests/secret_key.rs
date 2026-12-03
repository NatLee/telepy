//! 沒設 `SECRET_KEY` 時以前用的是原始碼裡的公開預設值。換成新金鑰後：用舊金鑰加密的資料（通道服務私鑰、webhook
//! 密鑰、TOTP）照樣解得開，`reseal_all` 把它們改用新金鑰重新加密，之後公開的舊金鑰解不開任何一個；用舊金鑰簽的
//! token 不再被接受。
//! Without `SECRET_KEY` the public default from the source used to sign and seal. After the switch to a new key: data
//! the old key sealed (tunnel service keys, webhook secrets, TOTP) still opens, `reseal_all` re-seals it under the new
//! key so the public default opens none of it, and tokens signed with the old key are refused.
mod common;

use axum::http::StatusCode;
use serde_json::json;
use telepy_server::config::DJANGO_DEFAULT_SECRET_KEY;
use telepy_server::mfa::SecretBox;
use telepy_server::secret_key::reseal_all;
use telepy_server::vault::Vault;

#[tokio::test]
async fn data_sealed_with_the_public_default_moves_to_the_new_key() {
    let app = common::spawn().await;
    assert_eq!(app.state.config.secret_key, DJANGO_DEFAULT_SECRET_KEY, "tests run with the old default, like an upgraded server");
    let web = app.login("admin", "pw").await;
    // 舊金鑰加密的資料：通道服務私鑰、webhook 密鑰、待啟用的 TOTP。/ Sealed with the old key.
    let r = app.post("/api/reverse/server/keys", Some(&web), json!({"host_friendly_name": "box", "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIsecretkeytestbox box", "reverse_port": 41071})).await;
    let tid = r.json["id"].as_i64().unwrap();
    telepy_server::ssh::tunnel_keys::ensure(&app.state, tid).await.unwrap();
    let _ = app.post("/api/site/settings", Some(&web), json!({"notify_private_targets": true})).await;
    let r = app.post("/api/webhooks", Some(&web), json!({"url": "http://127.0.0.1:9/x", "events": ["tunnel.offline"]})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let r = app.post("/api/auth/mfa/totp/setup", Some(&web), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let read = |sql: &'static str| {
        let db = app.state.db.read.clone();
        async move { sqlx::query_scalar::<_, String>(sql).fetch_one(&db).await.unwrap() }
    };
    let tunnel_key = read("SELECT private_key FROM telepy_tunnel_service_key").await;
    let hook_secret = read("SELECT secret FROM telepy_webhook").await;
    let totp = read("SELECT totp_pending_secret FROM telepy_user_mfa").await;

    let old_vault = Vault::new(DJANGO_DEFAULT_SECRET_KEY);
    let old_box = SecretBox::new(DJANGO_DEFAULT_SECRET_KEY);
    let tunnel_aad = telepy_server::ssh::tunnel_keys::aad(tid);
    assert!(old_vault.open(&tunnel_aad, &tunnel_key).is_some() && old_box.open(&totp).is_some(), "sealed with the public default");

    // 新金鑰：先照樣解得開（退回去試舊的），重新加密之後舊的就解不開。/ The new key opens old data, then re-seals it.
    let vault = Vault::new("a-generated-key");
    let totp_box = SecretBox::new("a-generated-key");
    assert!(vault.open(&tunnel_aad, &tunnel_key).is_some(), "readable before re-sealing");
    let n = reseal_all(&app.state.db, &vault, &totp_box).await.unwrap();
    assert!(n >= 3, "tunnel key, webhook secret and TOTP re-sealed: {n}");
    assert_eq!(reseal_all(&app.state.db, &vault, &totp_box).await.unwrap(), 0, "nothing left on the old key");
    let tunnel_key2 = read("SELECT private_key FROM telepy_tunnel_service_key").await;
    let hook_secret2 = read("SELECT secret FROM telepy_webhook").await;
    let totp2 = read("SELECT totp_pending_secret FROM telepy_user_mfa").await;
    assert!(tunnel_key2 != tunnel_key && hook_secret2 != hook_secret && totp2 != totp);
    assert!(old_vault.open(&tunnel_aad, &tunnel_key2).is_none(), "the public default no longer opens the tunnel key");
    assert!(old_box.open(&totp2).is_none(), "nor the TOTP secret");
    assert_eq!(vault.open(&tunnel_aad, &tunnel_key2), old_vault.open(&tunnel_aad, &tunnel_key), "same private key, new sealing");
    assert_eq!(totp_box.open(&totp2), old_box.open(&totp));

    // 用舊金鑰簽的 token：新金鑰的伺服器不收。/ A token signed with the old key is refused by a server with the new key.
    let fresh = common::spawn_with(|c| c.secret_key = "a-generated-key".into()).await;
    let forged = telepy_server::auth::jwt::Jwt::new(DJANGO_DEFAULT_SECRET_KEY).access(1, std::time::Duration::from_secs(3600));
    assert_eq!(fresh.get("/api/auth/user/profile", Some(&forged)).await.status, StatusCode::UNAUTHORIZED);
}
