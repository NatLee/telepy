//! 把關：每一條寫入路由，不是在這裡走一遍、看到它在稽核日誌的那一行，就是說得出哪個測試看過，或為什麼不留。新的路由什麼都沒說，這裡就過
//! 不了。會留一行的還要說得出為什麼一定寫得到：請求的人走了也做完（`app::ON_THE_RECORD`），或本來就在自己的 task 裡跑。
//! 看不到的有兩種，由 `oidc.rs` 看：公司目錄（SCIM）不在 API 文件裡，單一登入回來的那一頁是 GET。
//! The guard: each write route is walked here and its line in the audit log seen, or names the test that sees it, or says why there
//! is none. A new route that says nothing doesn't get past it. One that leaves a line also has to say why it is always written: the
//! request is finished although whoever sent it is gone (`app::ON_THE_RECORD`), or its work runs in a task of its own anyway.
//! Two kinds it can't see, and `oidc.rs` looks at those: the company directory (SCIM), which is not in the API document, and the page
//! a single sign-on comes back to, which is a GET.
use crate::common;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

use regex::Regex;
use serde_json::{json, Value};

use common::log::{code_now, login, proof, said, set_up_totp, tunnel, user_id};
use common::TestApp;
use telepy_server::app::{is_finished, openapi, WHILE_SOMEBODY_LISTENS};
use telepy_server::db;
use telepy_server::device_keys::authorized_keys::parse_public_key;
use telepy_server::gateway::kinds::KINDS;

/// 每條路由真的做一次。/ Every route is really used once.
struct Walk<'a> {
    app: &'a TestApp,
    routes: BTreeSet<String>,
}

impl Walk<'_> {
    /// `route` 照 API 文件的寫法，`{…}` 依序換成 `ids`。要成功，而且留下一行 `kind`。
    /// `route` is written as in the API document, each `{…}` replaced by the next of `ids`. It must succeed and leave a line of `kind`.
    async fn go(&mut self, token: &str, route: &str, ids: &[&dyn Display], body: Value, kind: &str) -> Value {
        let (method, path) = route.split_once(' ').unwrap();
        let path = ids.iter().fold(path.to_string(), |path, id| {
            let (before, rest) = path.split_once('{').unwrap();
            format!("{before}{id}{}", rest.split_once('}').unwrap().1)
        });
        let (r, lines) = said(self.app, token, method.parse().unwrap(), &path, body).await;
        assert!(lines.iter().any(|(k, _)| k == kind), "{route} left no {kind} line: {lines:?}");
        self.routes.insert(route.to_string());
        r.json
    }
}

/// nat 管整個網站，bob 有通道，kim 是他分享的人。/ nat runs the site, bob has the tunnels, and kim is who bob shares with.
struct People {
    nat: String,
    bob: String,
    kim: String,
    bobs: i64,
    kims: i64,
}

/// 誰能用什麼、誰在哪一組。/ Who may use what, and who is in which group.
async fn features_and_groups(walk: &mut Walk<'_>, People { nat, bob, kim, bobs, kims }: &People) {
    walk.go(nat, "PUT /api/access/grants", &[], json!({"subject": "user", "id": bobs, "feature": "files", "value": "deny"}), "feature_grant").await;
    for (area, kind) in [("/api/access/groups", "user_group"), ("/api/access/share-groups", "share_group")] {
        let id = walk.go(nat, &format!("POST {area}"), &[], json!({"name": "crew"}), kind).await["created_id"].clone();
        walk.go(nat, &format!("PATCH {area}/{{id}}"), &[&id], json!({"name": "night crew"}), kind).await;
        walk.go(nat, &format!("POST {area}/{{id}}/members"), &[&id], json!({"add": [kims]}), kind).await;
        walk.go(nat, &format!("DELETE {area}/{{id}}"), &[&id], json!({}), kind).await;
    }
    // 個人群組只有建立的人看得到，所以說的是誰經由它多了或少了哪條通道。/ Only its maker sees a personal group, so what is told is who gets or loses which tunnel by it.
    let shed = tunnel(walk.app, bob, "shed", 41001).await;
    let id = walk.app.post("/api/user/groups", Some(bob), json!({"name": "crew"})).await.json["created_id"].clone();
    let shared = async |walk: &mut Walk| walk.go(bob, "POST /api/reverse/server/{id}/group-shares", &[&shed], json!({"group_id": id}), "group_share").await["shares"][0]["id"].clone();
    let share = shared(walk).await;
    walk.go(bob, "PATCH /api/reverse/server/{id}/group-shares/{gsid}", &[&shed, &share], json!({"permission_type": "edit"}), "group_share").await;
    walk.go(bob, "DELETE /api/reverse/server/{id}/group-shares/{gsid}", &[&shed, &share], json!({}), "group_share").await;
    shared(walk).await;
    walk.go(bob, "PATCH /api/user/groups/{id}", &[&id], json!({"members": [kims]}), "share").await;
    walk.go(kim, "DELETE /api/user/groups/{id}/membership", &[&id], json!({}), "group_share").await;
    walk.go(bob, "POST /api/user/groups/{id}/members", &[&id], json!({"add": [kims]}), "share").await;
    walk.go(bob, "DELETE /api/user/groups/{id}", &[&id], json!({}), "group_share").await;
}

/// 誰能用一條通道：分享、改、結束，和對方自己開口要。/ Who may use a tunnel: shared, changed, ended, and asked for.
async fn sharing_a_tunnel(walk: &mut Walk<'_>, People { bob, kim, kims, .. }: &People) {
    let shop = tunnel(walk.app, bob, "shop", 41002).await;
    let (pi, root) = (login(walk.app, bob, shop, "pi").await, login(walk.app, bob, shop, "root").await);
    walk.go(bob, "POST /tunnels/share/{id}", &[&shop], json!({"shared_with_user_id": kims, "permission_type": "view", "allowed_target_username_ids": [pi]}), "share").await;
    walk.go(bob, "PATCH /tunnels/share/{id}/{uid}", &[&shop, kims], json!({"expires_at": "2099-01-01"}), "share").await;
    walk.go(bob, "PATCH /tunnels/share/{id}/{uid}/allowed-usernames", &[&shop, kims], json!({"allowed_target_username_ids": [pi, root]}), "share").await;
    walk.go(bob, "PATCH /tunnels/share/{id}/{uid}/allowed-usernames", &[&shop, kims], json!({"allowed_target_username_ids": [pi]}), "share").await;
    walk.go(bob, "PATCH /tunnels/share/{id}/{uid}/expiry", &[&shop, kims], json!({"expires_at": null}), "share").await;
    for answer in ["POST /api/reverse/access-requests/{rid}/deny", "DELETE /api/reverse/access-requests/{rid}", "POST /api/reverse/access-requests/{rid}/approve"] {
        let asked = walk.go(kim, "POST /api/reverse/server/{id}/access-requests", &[&shop], json!({"account_ids": [root], "duration_secs": 3600}), "access_request").await["id"].clone();
        // 收回是要的人自己做的，答覆是管通道的人。/ Whoever asked takes it back; whoever manages the tunnel answers.
        walk.go(if answer.starts_with("DELETE") { kim } else { bob }, answer, &[&asked], json!({}), "access_request").await;
    }
    walk.go(bob, "PATCH /tunnels/update-permission/{id}/{uid}", &[&shop, kims], json!({"permission_type": "edit"}), "share").await;
    walk.go(bob, "DELETE /tunnels/unshare/{id}/{uid}", &[&shop, kims], json!({}), "share").await;
}

/// 一條通道：它自己、登入帳號、設定、裝置的主機金鑰、後面的區網、它的 token 和指令規則。
/// A tunnel: itself, its login accounts, its settings, the device's host key, the LAN behind it, its tokens and command rules.
async fn a_tunnel_itself(walk: &mut Walk<'_>, app: &TestApp) {
    // 有一項設定要先確認是本人，所以是另一個人的通道，這個人有第二因素。/ One setting asks to confirm it's them first, so this is somebody else's tunnel, and they have a second factor.
    let ann = &app.login("ann-with-a-factor", "pw").await;
    let form = |name: &str, port: u16| json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": port});
    let id = &walk.go(ann, "POST /api/reverse/server/keys", &[], form("nas", 41003), "tunnel_created").await["id"].clone();
    let code = app.get("/api/reverse/issue/token", Some(ann)).await.json["token"].as_str().unwrap().to_string();
    walk.go(ann, "POST /api/reverse/create/key/{token}", &[&code], form("den", 41004), "tunnel_created").await;

    let pi = &walk.go(ann, "POST /api/reverse/server/usernames", &[], json!({"reverse_server": id, "username": "pi"}), "login_account").await["id"].clone();
    walk.go(ann, "PATCH /api/reverse/server/usernames/{id}", &[pi], json!({"username": "root"}), "login_account").await;
    walk.go(ann, "PUT /api/reverse/server/usernames/{id}", &[pi], json!({"reverse_server": id, "username": "pi"}), "login_account").await;
    walk.go(ann, "PATCH /api/reverse/server/{id}/default-username", &[id], json!({"default_username_id": pi}), "tunnel_changed").await;
    walk.go(ann, "PUT /api/reverse/server/{id}/labels", &[id], json!({"labels": ["lab"]}), "tunnel_changed").await;
    walk.go(ann, "PATCH /api/reverse/server/keys/{id}", &[id], json!({"description": "in the attic"}), "tunnel_changed").await;
    walk.go(ann, "PUT /api/reverse/server/keys/{id}", &[id], form("nas2", 41003), "tunnel_changed").await;

    walk.go(ann, "PUT /api/reverse/server/{id}/recording", &[id], json!({"enabled": true}), "recording_setting").await;
    walk.go(ann, "PUT /api/reverse/server/{id}/terminal-detach", &[id], json!({"policy": "never"}), "terminal_detach_setting").await;
    walk.go(ann, "POST /api/reverse/server/{id}/command-rules", &[id], json!({"action": "block", "pattern": "reboot"}), "command_rule").await;
    let token = json!({"name": "ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "2099-01-01T00:00:00Z"});
    let token = walk.go(ann, "POST /api/reverse/server/{id}/machine-tokens", &[id], token, "machine_token").await["token"]["id"].clone();
    walk.go(ann, "DELETE /api/reverse/server/{id}/machine-tokens/{tid}", &[id, &token], json!({}), "machine_token").await;

    let host_key = common::device_key("nas-host");
    let print = parse_public_key(&host_key).unwrap().fingerprint;
    db::host_keys::reject(&app.state.db, id.as_i64().unwrap(), "ssh-ed25519", &print, &host_key).await.unwrap();
    walk.go(ann, "POST /api/reverse/server/{id}/host-key/accept", &[id], json!({"fingerprint": print}), "host_key_accepted").await;
    walk.go(ann, "DELETE /api/reverse/server/{id}/host-key", &[id], json!({}), "host_key_forgotten").await;

    let host = walk.go(ann, "POST /api/reverse/server/{id}/lan/hosts", &[id], json!({"address": "192.168.1.5"}), "lan_host").await["id"].clone();
    walk.go(ann, "PATCH /api/reverse/server/{id}/lan/hosts/{host_id}", &[id, &host], json!({"label": "printer"}), "lan_host").await;
    walk.go(ann, "DELETE /api/reverse/server/{id}/lan/hosts/{host_id}", &[id, &host], json!({}), "lan_host").await;
    walk.go(ann, "PUT /api/reverse/server/{id}/lan/schedule", &[id], json!({"every_secs": 86_400}), "lan_schedule").await;
    walk.go(ann, "DELETE /api/reverse/server/{id}/lan/schedule", &[id], json!({}), "lan_schedule").await;

    walk.go(ann, "DELETE /api/reverse/server/usernames/{id}", &[pi], json!({}), "login_account").await;
    let secret = set_up_totp(app, ann).await;
    walk.go(ann, "POST /api/auth/mfa/totp/enable", &[], json!({"code": code_now(&secret)}), "mfa_changed").await;
    walk.go(ann, "PUT /api/reverse/server/{id}/step-up", &[id], json!({"required": true}), "step_up_setting").await;
    walk.go(ann, "DELETE /api/reverse/server/keys/{id}", &[id], json!({}), "tunnel_deleted").await;
}

/// 哪把金鑰上了哪台裝置的清單：直接、經由金鑰群組、經由通道的資料夾。/ Which key is on which device's list: directly, through a key group, through the tunnel's folder.
async fn keys_on_devices(walk: &mut Walk<'_>, People { bob, .. }: &People) {
    let attic = tunnel(walk.app, bob, "attic", 41005).await;
    let pi = login(walk.app, bob, attic, "pi").await;
    let desk = walk.app.post("/api/reverse/user/keys", Some(bob), json!({"host_friendly_name": "desk", "key": common::device_key("bob@desk")})).await.json["id"].clone();
    walk.go(bob, "POST /api/reverse/server/{id}/device-keys", &[&attic], json!({"user_key_ids": [desk]}), "device_keys").await;
    walk.go(bob, "PATCH /api/reverse/server/{id}/device-keys/{key_id}", &[&attic, &desk], json!({"accounts": [pi]}), "device_keys").await;
    walk.go(bob, "DELETE /api/reverse/server/{id}/device-keys/{key_id}", &[&attic, &desk], json!({}), "device_keys").await;
    let work = walk.app.post("/api/reverse/user/key-groups", Some(bob), json!({"name": "work", "key_ids": [desk]})).await.json["group"]["id"].clone();
    let home = walk.app.post("/api/reverse/tunnel-groups", Some(bob), json!({"name": "home", "tunnel_ids": [attic]})).await.json["group"]["id"].clone();
    let given = async |walk: &mut Walk, to: Value| walk.go(bob, "POST /api/reverse/user/key-groups/{id}/grants", &[&work], to, "device_keys").await["group"]["grants"][0]["id"].clone();
    let grant = given(walk, json!({"tunnel_group_id": home})).await;
    walk.go(bob, "PATCH /api/reverse/user/key-groups/{id}/grants/{grant_id}", &[&work, &grant], json!({"accounts": ["pi"]}), "device_keys").await;
    walk.go(bob, "PUT /api/reverse/user/key-groups/{id}/keys", &[&work], json!({"key_ids": []}), "device_keys").await;
    walk.go(bob, "PATCH /api/reverse/user/key-groups/{id}", &[&work], json!({"key_ids": [desk]}), "device_keys").await;
    walk.go(bob, "PUT /api/reverse/tunnel-groups/{id}/tunnels", &[&home], json!({"tunnel_ids": []}), "device_keys").await;
    walk.go(bob, "PATCH /api/reverse/tunnel-groups/{id}", &[&home], json!({"tunnel_ids": [attic]}), "device_keys").await;
    walk.go(bob, "POST /api/reverse/tunnel-groups", &[], json!({"name": "spare", "tunnel_ids": [attic]}), "device_keys").await;
    walk.go(bob, "PUT /api/reverse/server/{id}/group", &[&attic], json!({"group_id": home}), "device_keys").await;
    walk.go(bob, "DELETE /api/reverse/tunnel-groups/{id}", &[&home], json!({}), "device_keys").await;
    let grant = given(walk, json!({"tunnel_id": attic})).await;
    walk.go(bob, "DELETE /api/reverse/user/key-groups/{id}/grants/{grant_id}", &[&work, &grant], json!({}), "device_keys").await;
    given(walk, json!({"tunnel_id": attic})).await;
    walk.go(bob, "DELETE /api/reverse/user/key-groups/{id}", &[&work], json!({}), "device_keys").await;
}

/// 自己的登入方式。/ One's own ways of signing in.
async fn ways_to_sign_in(walk: &mut Walk<'_>, People { nat, bob, kim, bobs, kims }: &People) {
    let secret = set_up_totp(walk.app, kim).await;
    walk.go(kim, "POST /api/auth/mfa/totp/enable", &[], json!({"code": code_now(&secret)}), "mfa_changed").await;
    walk.go(kim, "POST /api/auth/mfa/recovery-codes", &[], proof(walk.app, &secret).await, "mfa_changed").await;
    walk.go(kim, "DELETE /api/auth/mfa/totp", &[], proof(walk.app, &secret).await, "mfa_changed").await;
    let secret = set_up_totp(walk.app, kim).await;
    walk.go(kim, "POST /api/auth/mfa/totp/enable", &[], json!({"code": code_now(&secret)}), "mfa_changed").await;
    walk.go(nat, "DELETE /api/user/users/{id}/mfa", &[kims], json!({}), "mfa_reset").await;
    walk.go(kim, "POST /api/auth/password", &[], json!({"current_password": "pw", "new_password": "a better passphrase"}), "password_changed").await;
    let token = |name: &str| json!({"name": name, "scopes": ["tunnels:read"], "expires_at": "2099-01-01T00:00:00Z"});
    let id = walk.go(bob, "POST /api/auth/tokens", &[], token("ci"), "api_token").await["token"]["id"].clone();
    walk.go(bob, "DELETE /api/auth/tokens/{id}", &[&id], json!({}), "api_token").await;
    let id = walk.go(bob, "POST /api/auth/tokens", &[], token("backup"), "api_token").await["token"]["id"].clone();
    walk.go(nat, "DELETE /api/user/users/{id}/tokens/{tid}", &[bobs, &id], json!({}), "api_token").await;
    let key = |name: &str| json!({"host_friendly_name": name, "key": common::device_key(name)});
    let id = walk.go(bob, "POST /api/reverse/user/keys", &[], key("laptop"), "user_key").await["id"].clone();
    walk.go(bob, "PUT /api/reverse/user/keys/{id}", &[&id], key("mbp"), "user_key").await;
    walk.go(bob, "PATCH /api/reverse/user/keys/{id}", &[&id], json!({"host_friendly_name": "work"}), "user_key").await;
    walk.go(bob, "DELETE /api/reverse/user/keys/{id}", &[&id], json!({}), "user_key").await;
}

/// 管理員對別人的帳號。/ What an administrator does to somebody's account.
async fn other_peoples_accounts(walk: &mut Walk<'_>, People { nat, .. }: &People) {
    let lee = walk.go(nat, "POST /api/user/users", &[], json!({"username": "lee"}), "user_created").await["user"]["id"].as_i64().unwrap();
    walk.go(nat, "POST /api/user/users/{id}", &[&lee], json!({"is_superuser": true}), "admin_role").await;
    walk.go(nat, "POST /api/user/users/{id}/password-link", &[&lee], json!({}), "password_link").await;
    walk.go(nat, "DELETE /api/user/users/{id}/password-link", &[&lee], json!({}), "password_link").await;
    let link = walk.go(nat, "POST /api/user/users/{id}/password-link", &[&lee], json!({}), "password_link").await;
    walk.go(nat, "POST /api/auth/password-link/redeem", &[], json!({"token": link["token"], "password": "lee's new password"}), "password_link").await;
    walk.go(nat, "POST /api/user/users/{id}/temporary-password", &[&lee], json!({"password": "Temp-4821-pass"}), "password_temporary").await;
    walk.app.signed_in(lee, "google").await;
    let browser: i64 = sqlx::query_scalar("SELECT MAX(id) FROM telepy_web_session").fetch_one(&walk.app.state.db.read).await.unwrap();
    walk.go(nat, "DELETE /api/user/users/{id}/sessions/{sid}", &[&lee, &browser], json!({}), "user_signed_out").await;
    walk.app.signed_in(lee, "google").await;
    walk.go(nat, "DELETE /api/user/users/{id}/sessions", &[&lee], json!({}), "user_signed_out").await;
    for (name, answer) in [("ann", "approve"), ("cat", "decline")] {
        walk.go(nat, "POST /api/auth/register", &[], json!({"username": name, "password": "a-long-password"}), "registration").await;
        let id = user_id(walk.app, name).await;
        walk.go(nat, &format!("POST /api/user/registrations/{{id}}/{answer}"), &[&id], json!({}), "registration").await;
    }
}

/// 整個網站的規則、webhook、指令與設定。/ The whole site's rules, webhooks, commands and settings.
async fn the_whole_site(walk: &mut Walk<'_>, People { nat, bob, .. }: &People) {
    let id = walk.go(nat, "POST /api/command-rules", &[], json!({"scope": "site", "action": "block", "pattern": "reboot", "mode": "default"}), "command_rule").await["id"].clone();
    walk.go(nat, "PATCH /api/command-rules/{rid}", &[&id], json!({"pattern": "halt"}), "command_rule").await;
    walk.go(bob, "PUT /api/command-rules/{rid}/off", &[&id], json!({}), "command_rule").await;
    walk.go(bob, "DELETE /api/command-rules/{rid}/off", &[&id], json!({}), "command_rule").await;
    walk.go(nat, "DELETE /api/command-rules/{rid}", &[&id], json!({}), "command_rule").await;
    let barn = tunnel(walk.app, bob, "barn", 41006).await;
    let id = walk.go(nat, "POST /api/webhooks", &[], json!({"scope": "site", "url": "http://127.0.0.1:9/in", "events": ["tunnel.offline"]}), "webhook").await["webhook"]["id"].clone();
    walk.go(nat, "PATCH /api/webhooks/{id}", &[&id], json!({"name": "ops"}), "webhook").await;
    walk.go(nat, "POST /api/webhooks/{id}/secret", &[&id], json!({}), "webhook").await;
    walk.go(bob, "PUT /api/webhooks/{id}/optout", &[&id], json!({"tunnel_ids": [barn]}), "webhook_optout").await;
    walk.go(bob, "DELETE /api/webhooks/{id}/optout", &[&id], json!({}), "webhook_optout").await;
    walk.go(nat, "DELETE /api/webhooks/{id}", &[&id], json!({}), "webhook").await;
    let id = walk.go(nat, "POST /api/snippets", &[], json!({"scope": "site", "name": "Disk", "command": "df -h"}), "snippet").await["id"].clone();
    walk.go(nat, "PATCH /api/snippets/{id}", &[&id], json!({"command": "df"}), "snippet").await;
    walk.go(nat, "DELETE /api/snippets/{id}", &[&id], json!({}), "snippet").await;
    let id = walk.go(nat, "POST /api/site/oidc", &[], json!({"name": "Corp", "issuer": "https://idp.example", "client_id": "telepy"}), "sso_provider").await["created_id"].clone();
    walk.go(nat, "PATCH /api/site/oidc/{id}", &[&id], json!({"enabled": false}), "sso_provider").await;
    walk.go(nat, "POST /api/site/oidc/{id}/scim-token", &[&id], json!({}), "scim_token").await;
    walk.go(nat, "DELETE /api/site/oidc/{id}/scim-token", &[&id], json!({}), "scim_token").await;
    walk.go(nat, "DELETE /api/site/oidc/{id}", &[&id], json!({}), "sso_provider").await;
    walk.go(nat, "PUT /api/notifications/defaults", &[], json!({"locks": [{"event": "tunnel.host_key_changed", "locked": true}]}), "notify_default").await;
    walk.go(nat, "POST /api/site/settings", &[], json!({"allow_registration": false}), "site_settings").await;
    let health = walk.app.get("/api/site/health", Some(nat)).await.json;
    let warning = health["checks"].as_array().unwrap().iter().find(|c| c["id"] == "secret_key").unwrap();
    walk.go(nat, "POST /api/site/health/ack", &[], json!({"check_id": "secret_key", "fingerprint": warning["fingerprint"], "note": "a test"}), "health_ack").await;
    walk.go(nat, "DELETE /api/site/health/ack/{check_id}", &[&"secret_key"], json!({}), "health_ack").await;
}

/// 要有別的伺服器、一台裝置、瀏覽器的 passkey 或整套 OAuth 才走得到的，在別的測試裡看過：路由、種類、檔案、測試。
/// What takes another server, a device, a browser's passkey or the whole of OAuth is seen in another test: the route, its kind, the file and the test.
const ELSEWHERE: &[(&str, &str, &str, &str)] = &[
    ("POST /api/auth/google/token", "google_link", include_str!("create_users.rs"), "a_google_invite_links_the_first_sign_in_with_exactly_that_verified_email"),
    ("POST /api/auth/passkeys/register", "mfa_changed", include_str!("mfa_api.rs"), "passkeys_register_second_factor_usernameless_and_reauth"),
    ("PATCH /api/auth/passkeys/{id}", "mfa_changed", include_str!("mfa_api.rs"), "passkeys_register_second_factor_usernameless_and_reauth"),
    ("DELETE /api/auth/passkeys/{id}", "mfa_changed", include_str!("mfa_api.rs"), "passkeys_register_second_factor_usernameless_and_reauth"),
    ("DELETE /api/auth/oidc/links/{id}", "sso_link", include_str!("oidc.rs"), "linking_unlinking_and_test_sign_ins"),
    ("POST /api/oauth/token", "connected_app", include_str!("oauth_api.rs"), "the_log_tells_how_an_app_was_connected_and_why_it_ended"),
    ("POST /api/oauth/revoke", "cli_sign_in", include_str!("oauth_api.rs"), "the_log_tells_how_a_cli_was_signed_in_and_why_it_ended"),
    ("DELETE /api/oauth/grants/{id}", "cli_sign_in", include_str!("oauth_api.rs"), "the_log_tells_how_a_cli_was_signed_in_and_why_it_ended"),
    ("POST /api/site/carriers/update", "carriers_updated", include_str!("carriers.rs"), "carriers_are_kept_current_announced_and_managed_by_admins"),
    ("POST /api/site/datasets/update", "datasets_updated", include_str!("datasets.rs"), "ip_and_vendor_data_are_downloaded_reloaded_and_kept_current"),
    ("POST /api/site/health/audit/reseal", "audit_reseal", include_str!("audit_reseal.rs"), "a_failing_audit_log_can_be_resealed_and_later_edits_still_show"),
    // 裝置自己加進來、重新加入、它的服務和金鑰。/ A device that joins or rejoins, its service and its keys.
    ("POST /api/join/register", "tunnel_created", include_str!("join_api.rs"), "join_commands_survive_a_restart_and_keep_the_token_out_of_urls"),
    ("POST /api/join/{token}", "tunnel_created", include_str!("join_api.rs"), "one_command_join"),
    ("POST /api/reverse/server/{id}/rejoin/run", "rejoin_started", include_str!("rejoin_run.rs"), "telepy_runs_the_rejoin_on_the_device_once"),
    ("POST /api/reverse/server/{id}/device-install/rename", "service_renamed", include_str!("device_install.rs"), "survey_rename_and_delete_follow_the_install_id"),
    ("POST /api/reverse/server/{id}/device-install/switch", "service_switched", include_str!("device_install.rs"), "switching_moves_the_service_to_a_fresh_install_id_and_back"),
    ("POST /api/reverse/server/{id}/device-install/tidy", "service_extra_removed", include_str!("device_install.rs"), "a_deleted_tunnels_leftover_is_an_extra_copy_removed_without_a_drop"),
    ("POST /api/reverse/server/{id}/device-install/update", "service_renamed", include_str!("device_install.rs"), "updating_the_files_moves_an_earlier_install_to_the_settings_layout_with_its_route_kept"),
    ("POST /api/reverse/server/{id}/device-install/carrier", "carrier_updated", include_str!("device_install.rs"), "carriers_on_devices_are_kept_current"),
    ("POST /api/reverse/server/{id}/authorized-keys/remove", "device_keys", include_str!("key_log.rs"), "by_hand_in_the_file_on_the_device"),
    ("POST /api/reverse/server/{id}/authorized-keys/restore/{removal_id}", "device_keys", include_str!("key_log.rs"), "by_hand_in_the_file_on_the_device"),
    // 裝置後面的區網。/ The LAN behind a device.
    ("POST /api/reverse/server/{id}/lan/scan", "lan_scan", include_str!("lan_api.rs"), "lan_discovery_through_the_device"),
    ("POST /api/reverse/server/{id}/lan/hosts/{host_id}/check", "lan_scan", include_str!("lan_api.rs"), "schedules_checks_and_watched_hosts"),
    ("POST /api/reverse/server/{id}/lan/hosts/{host_id}/os", "lan_os", include_str!("lan_api.rs"), "identifying_one_hosts_os_on_request"),
    ("POST /api/reverse/server/{id}/lan/hosts/{host_id}/wake", "lan_wake", include_str!("lan_api.rs"), "waking_a_host_and_its_notes_and_labels"),
    ("POST /api/reverse/server/{id}/lan/hosts/{host_id}/files", "lan_files", include_str!("lan_files.rs"), "a_lan_hosts_files_are_managed_through_the_device"),
    ("DELETE /api/reverse/server/{id}/lan/files/{session}", "lan_files_close", include_str!("lan_files.rs"), "a_lan_hosts_files_are_managed_through_the_device"),
    // 做到一半的 session：別人的結束了、檔案刪了改了、指令放行了。/ A session under way: somebody else's ended, files deleted and edited, a command let through.
    ("DELETE /api/sessions/{id}", "session_ended", include_str!("live_sessions.rs"), "live_sessions_can_be_seen_and_ended"),
    ("DELETE /api/ai/sessions/{id}", "session_ended", include_str!("mcp_api.rs"), "sharees_agents_notify_the_owner_and_can_be_closed_by_them"),
    ("POST /api/reverse/server/desktop/{sid}/stop", "session_ended", include_str!("desktop_api.rs"), "desktop_session_through_the_device"),
    ("POST /api/reverse/server/rustdesk/{sid}/stop", "session_ended", include_str!("rustdesk_api.rs"), "rustdesk_session_is_bridged_through_the_device"),
    ("POST /api/sftp/delete/{id}/{username}", "files_delete", include_str!("sftp_ops.rs"), "file_operations_over_the_shared_sftp_channel"),
    ("PUT /api/sftp/text/{id}/{username}", "files_edit", include_str!("sftp_ops.rs"), "file_operations_over_the_shared_sftp_channel"),
    ("DELETE /api/recordings/{id}", "recording_deleted", include_str!("terminal_recording.rs"), "terminal_sessions_can_be_recorded"),
    ("POST /api/command-requests/{id}/approve", "command_approved", include_str!("command_rules.rs"), "the_web_terminal_blocks_and_holds_commands"),
    ("POST /api/command-requests/{id}/deny", "command_denied", include_str!("command_rules.rs"), "the_web_terminal_blocks_and_holds_commands"),
    ("POST /api/command-requests/{id}/cancel", "command_cancelled", include_str!("command_rules.rs"), "the_web_terminal_blocks_and_holds_commands"),
];

/// 不留紀錄的，和為什麼。/ What leaves no line, and why.
const SILENT: &[(&str, &[&str])] = &[
    ("it only looks, or checks something first", &[
        "POST /api/access/share-groups/{id}/preview",
        "POST /api/auth/oidc/test-result",
        "POST /api/auth/password-link/check",
        "POST /api/auth/token/verify",
        "POST /api/command-rules/check",
        "POST /api/join/config",
        "POST /api/join/status",
        "POST /api/oauth/device/lookup",
        "POST /api/reverse/create/key/duplicate/{token}",
        "POST /api/reverse/server/{id}/device-install/survey",
        "POST /api/reverse/server/{id}/probe",
        "POST /api/reverse/server/{id}/ssh-check",
        "POST /api/site/carriers/check",
        "POST /api/site/oidc/discover",
        "POST /api/site/oidc/{id}/test",
        "POST /api/user/groups/{id}/preview",
    ]),
    ("it only confirms that it's them", &["POST /api/auth/google/confirm", "POST /api/auth/mfa/reauth/options", "POST /api/auth/oidc/links/{id}/confirm", "POST /api/auth/step-up"]),
    ("a sign-in is in that account's list of sign-ins", &[
        "POST /api/auth/mfa/passkey/options",
        "POST /api/auth/mfa/verify",
        "POST /api/auth/oidc/redeem",
        "POST /api/auth/passkey/login",
        "POST /api/auth/passkey/options",
        "POST /api/auth/token",
    ]),
    ("a sign-in that is there already goes on", &["POST /api/auth/token/refresh"]),
    ("one's own browsers", &["POST /api/auth/logout", "DELETE /api/auth/sessions", "DELETE /api/auth/sessions/{id}"]),
    ("nothing has changed yet: the line comes with the step that finishes it", &[
        "POST /api/auth/mfa/totp/setup",
        "POST /api/auth/oidc/links/{id}",
        "POST /api/auth/passkeys/register/options",
        "POST /api/oauth/authorize",
        "POST /api/oauth/device/decide",
        "POST /api/oauth/device_authorization",
        "POST /api/reverse/join",
        "DELETE /api/reverse/join/{id}",
        "POST /api/reverse/server/{id}/rejoin",
        "POST /api/sftp/download-link/{id}/{username}",
        "POST /tunnels/server/script/one-time/token",
    ]),
    ("an app says its name, which opens nothing until somebody lets it in", &["POST /api/oauth/register"]),
    ("it only counts how often something was used", &["POST /api/snippets/{id}/used"]),
    ("a group of one's own, shared nowhere yet", &["POST /api/user/groups"]),
    ("a key group just made is given to no tunnel yet", &["POST /api/reverse/user/key-groups"]),
    ("it carries out what the list says", &["POST /api/reverse/server/{id}/device-keys/sync"]),
    ("the line about the deletion says that the device was skipped, and by whom", &["POST /api/reverse/server/{id}/delete/skip-device"]),
    ("a preference of one's own", &[
        "PUT /api/reverse/tunnel-groups/order",
        "PUT /api/reverse/server/{id}/pin",
        "DELETE /api/reverse/server/{id}/pin",
        "PUT /api/reverse/server/{id}/shell-history",
        "PUT /api/reverse/server/{id}/terminal-profile",
        "DELETE /api/reverse/server/{id}/terminal-profile",
        "PUT /api/reverse/server/{id}/lan/hosts/{host_id}/watch",
        "DELETE /api/reverse/server/{id}/lan/hosts/{host_id}/watch",
        "PUT /api/command-rules/{rid}/mute",
        "DELETE /api/command-rules/{rid}/mute",
        "PUT /api/notifications/mute/{tunnel_id}",
        "DELETE /api/notifications/mute/{tunnel_id}",
        "PUT /api/notifications/preferences",
        "POST /api/push/subscriptions",
        "PATCH /api/push/subscriptions/{id}",
        "DELETE /api/push/subscriptions/{id}",
        "POST /api/user/settings",
        "POST /api/user/terminal-schemes",
        "PATCH /api/user/terminal-schemes/{id}",
        "DELETE /api/user/terminal-schemes/{id}",
    ]),
    ("a login of one's own for a machine, kept for oneself: using it opens a session, which has lines of its own", &["POST /api/credentials", "PATCH /api/credentials/{id}", "DELETE /api/credentials/{id}"]),
    ("a session has a line when it opens and one when it closes, whichever way it ends", &[
        "POST /api/ai/sessions",
        "POST /api/browser/sessions",
        "DELETE /api/browser/sessions/{id}",
        "DELETE /api/proxy/sessions/{id}",
        "POST /api/reverse/server/{id}/desktop/start",
        "POST /api/reverse/server/{id}/remote-browser/start",
        "POST /api/reverse/server/remote-browser/{sid}/open",
        "POST /api/reverse/server/remote-browser/{sid}/ping",
        "POST /api/reverse/server/remote-browser/{sid}/stop",
        "POST /api/reverse/server/{id}/rustdesk/start",
        "POST /api/reverse/server/rustdesk/{sid}/files",
    ]),
    ("what an app or a token does in a session is in the list of what they did", &[
        "POST /api/ai/sessions/{id}/exec",
        "POST /api/browser/sessions/{id}/click",
        "POST /api/browser/sessions/{id}/navigate",
        "POST /api/browser/sessions/{id}/type",
    ]),
    ("somebody at work with files: what is deleted and what is edited is told, the rest is not", &[
        "POST /api/sftp/chmod/{id}/{username}",
        "POST /api/sftp/copy/{id}/{username}",
        "POST /api/sftp/mkdir/{id}/{username}",
        "POST /api/sftp/rename/{id}/{username}",
        "POST /api/sftp/touch/{id}/{username}",
        "POST /api/sftp/upload/{id}/{username}",
        "POST /api/sftp/upload-start/{id}/{username}",
        "PUT /api/sftp/upload-part/{id}/{username}",
        "DELETE /api/sftp/upload-part/{id}/{username}",
        "POST /api/sftp/zip/{id}/{username}",
    ]),
    ("a message sent once more, or as a test", &["POST /api/webhooks/{id}/deliveries/{delivery_id}/redeliver", "POST /api/webhooks/{id}/test", "POST /api/push/subscriptions/{id}/test"]),
];

/// 會留一行、但請求本身不必做完的：真正的工作在自己的 task 裡跑（`api/detached.rs`），請求斷了照樣做完、照樣寫。
/// What leaves a line though the request itself needn't be finished: the work runs in a task of its own (`api/detached.rs`), which ends and writes its line with the request gone.
const IN_A_TASK: &[&str] = &[
    "/api/join/register",
    "/api/join/{token}",
    "/api/reverse/create/key/{token}",
    "/api/reverse/server/{id}/device-install/carrier",
    "/api/reverse/server/{id}/device-install/rename",
    "/api/reverse/server/{id}/device-install/switch",
    "/api/reverse/server/{id}/device-install/tidy",
    "/api/reverse/server/{id}/device-install/update",
    "/api/reverse/server/{id}/lan/hosts/{host_id}/files",
    "/api/reverse/server/{id}/rejoin/run",
];

fn path(route: &str) -> &str {
    route.split_once(' ').unwrap().1
}

/// 一個測試的字串裡的每一段（路徑照 `/` 切開），連同它叫到的同檔幫手的。註解裡寫的不算。
/// Every piece of the strings of a test (a path is cut at its `/`), with those of the helpers of its file that it calls. What a comment says doesn't count.
fn pieces_in(file: &str, test: &str) -> BTreeSet<String> {
    let code: String = file.lines().filter(|line| !line.trim_start().starts_with("//")).flat_map(|line| [line, "\n"]).collect();
    let functions: BTreeMap<&str, &str> = Regex::new(r"(?ms)^(?:async )?fn (\w+)\b.*?^\}").unwrap().captures_iter(&code).map(|f| f.extract::<1>()).map(|(text, [name])| (name, text)).collect();
    let (calls, strings) = (Regex::new(r"\b(\w+)\(").unwrap(), Regex::new(r#"(?s)"((?:[^"\\]|\\.)*)""#).unwrap());
    let (mut read, mut next, mut pieces) = (BTreeSet::new(), vec![test], BTreeSet::new());
    while let Some(name) = next.pop() {
        let Some(text) = functions.get(name).filter(|_| read.insert(name)) else { continue };
        next.extend(calls.captures_iter(text).map(|call| call.extract::<1>().1[0]));
        pieces.extend(strings.captures_iter(text).flat_map(|s| s.extract::<1>().1[0].split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c)))).map(str::to_string));
    }
    pieces.remove("");
    pieces
}

#[tokio::test]
async fn every_write_leaves_its_line_or_says_why_not() {
    let app = common::spawn_with(|c| {
        // 一定有一項警告可以確認，而且沒有檢查在等 DNS。/ There is always a warning to acknowledge, and no check waits on DNS.
        c.secret_key_is_default = true;
        c.guacd_addr = "127.0.0.1:1".into();
        c.kasm_api = "http://127.0.0.1:1".into();
    })
    .await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let kim = app.login("kim", "pw").await;
    let people = People { nat, bob, kim, bobs: user_id(&app, "bob").await, kims: user_id(&app, "kim").await };
    let mut walk = Walk { app: &app, routes: BTreeSet::new() };
    features_and_groups(&mut walk, &people).await;
    sharing_a_tunnel(&mut walk, &people).await;
    a_tunnel_itself(&mut walk, &app).await;
    keys_on_devices(&mut walk, &people).await;
    ways_to_sign_in(&mut walk, &people).await;
    other_peoples_accounts(&mut walk, &people).await;
    the_whole_site(&mut walk, &people).await;

    // 別的測試看過的：那個測試真的用了那條路由，也找了那一種。/ Seen in another test: that one really uses the route, and looks for the kind.
    let example = "async fn told() {\n    // carrier_updated, \"/api/site/carriers\"\n    helper(&url(\"delete\"));\n}\n\nfn helper(path: &str) {\n    \"files_delete at /api/{path}\";\n}\n\nfn other() {\n    \"unused\";\n}\n";
    assert_eq!(pieces_in(example, "told"), ["api", "at", "delete", "files_delete", "path"].map(str::to_string).into());
    let mut unseen = Vec::new();
    for (route, kind, file, test) in ELSEWHERE {
        assert!(KINDS.contains(kind), "{kind}");
        let said = pieces_in(file, test);
        // 這一條要 Google 簽的 token 才走得到，測試從它裡面的函式開始。/ This one takes a token signed by Google: its test begins at the function inside it.
        let by_route = *route != "POST /api/auth/google/token";
        let missing: Vec<&str> = path(route).split('/').filter(|part| by_route && !part.is_empty() && !part.starts_with('{')).chain([*kind]).filter(|part| !said.contains(*part)).collect();
        if !missing.is_empty() {
            unseen.push(format!("{route}: {test} never says {missing:?}"));
        }
    }
    assert!(unseen.is_empty(), "{unseen:#?}");
    let writes: BTreeSet<String> = serde_json::to_value(openapi()).unwrap()["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, operations)| operations.as_object().unwrap().keys().filter(|method| *method != "get").map(move |method| format!("{} {path}", method.to_uppercase())))
        .collect();
    let mut told = walk.routes;
    for (route, ..) in ELSEWHERE {
        assert!(told.insert(route.to_string()), "{route} is told twice");
    }
    // 有一行的：不管要它的人還在不在，都寫得到。/ What has a line: it is written, whether or not whoever asked is still there.
    for route in told.iter().map(|route| path(route)) {
        assert!(is_finished(route) != IN_A_TASK.contains(&route), "{route}: is it finished (`app::ON_THE_RECORD`) when nobody listens any more, or does it run in a task of its own?");
    }
    // 沒有人在聽就停下來的：沒有哪一行會因此少掉。不留紀錄，或有了一行可說的那一刻起就在自己的 task 裡。/ What stops when nobody listens has no line to lose:
    // it leaves none, or runs in a task of its own from the moment there is one.
    let silent = || SILENT.iter().flat_map(|(_, routes)| *routes).copied();
    for route in WHILE_SOMEBODY_LISTENS {
        assert!(silent().any(|quiet| path(quiet) == *route) || IN_A_TASK.contains(route), "{route}");
    }
    for route in silent() {
        assert!(told.insert(route.to_string()), "{route} is told twice");
    }
    let only_in = |a: &BTreeSet<String>, b: &BTreeSet<String>| a.difference(b).cloned().collect::<Vec<_>>();
    assert_eq!((only_in(&writes, &told), only_in(&told, &writes)), (vec![], vec![]), "(routes that say nothing about the log, routes that are gone)");
    for route in IN_A_TASK {
        assert!(writes.iter().any(|write| path(write) == *route), "{route} is gone");
    }
}
