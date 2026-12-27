//! `POST /api/reverse/server/{id}/ssh-check` on the SSH lab: what `telepy ssh` asks before handing over to OpenSSH.
//! Each answer is confirmed against the real path — the laptop's OpenSSH through the gateway into the device's sshd —
//! so "ready" means it really gets in and every problem means it really doesn't. Also: the token allow-list (a read
//! with `tunnels:read`, placing your own key with `ssh:exec`, your key list without a scope, registering a key never).
//! 「這台電腦的 ssh 進得去嗎」端到端：每個回答都用筆電的 OpenSSH 經 gateway 進裝置驗證過。
use crate::common;

use axum::http::StatusCode;
use common::lab::{sftp_server_bin, Device, Hop, Lab, LabKey, LabUser, MachineOpts};
use common::wait::{self, LIMIT};
use serde_json::{json, Value};
use telepy_server::db;
use telepy_server::device_keys::{self, authorized_keys::parse_public_key, FileSnapshot};

fn fp(public: &str) -> String {
    parse_public_key(public).unwrap().fingerprint
}

async fn check(lab: &Lab, token: &str, tunnel: i64, account: Option<&str>, fps: &[&str]) -> Value {
    ask(lab, token, tunnel, json!({"account": account, "fingerprints": fps})).await
}

async fn ask(lab: &Lab, token: &str, tunnel: i64, body: Value) -> Value {
    let r = lab.app.post(&format!("/api/reverse/server/{tunnel}/ssh-check"), Some(token), body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json
}

fn problems(v: &Value) -> Vec<String> {
    v["problems"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect()
}

/// 一把金鑰進不進得去 `pi` 這個帳號：Telepy 怎麼說（[`Checked::now`]），還有真的試（[`Checked::gets_in`]）。裝置跟真的一樣，Telepy 靠檔案裡
/// 那把服務金鑰登入。
/// Whether a key gets into the account `pi`: what Telepy says ([`Checked::now`]), and a real try ([`Checked::gets_in`]). The
/// device is like a real one: what lets Telepy in is its service key in a file there.
struct Checked<'a> {
    lab: &'a Lab,
    user: &'a LabUser,
    dev: Device,
    account_id: i64,
    service: String,
}

impl<'a> Checked<'a> {
    async fn new(lab: &'a Lab, user: &'a LabUser) -> Checked<'a> {
        Self::with(lab, user, "box", MachineOpts { shell: true, ..Default::default() }, &[".ssh/authorized_keys"]).await
    }

    /// 服務金鑰在家目錄下的這幾個檔裡。/ With the service key in these files, seen from the home.
    async fn with(lab: &'a Lab, user: &'a LabUser, name: &str, opts: MachineOpts, files: &[&str]) -> Checked<'a> {
        let none: &[&LabKey] = &[];
        let m = lab.machine_with(name, &[("pi", none)], opts).await;
        let home = m.account_home("pi");
        let dev = lab.device(user, name, &m).await;
        let account_id = lab.username(user, &dev, "pi").await;
        let service = lab.tunnel_service_key(&dev).await;
        for file in files {
            std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
            std::fs::write(home.join(file), format!("{service}\n")).unwrap();
        }
        Checked { lab, user, dev, account_id, service }
    }

    fn path(&self, file: &str) -> std::path::PathBuf {
        self.dev.target.home.join("pi").join(file)
    }

    async fn answer(&self, read_now: Option<bool>) -> Value {
        ask(self.lab, &self.user.token, self.dev.tunnel_id, json!({"account": "pi", "fingerprints": [fp(&self.user.key.public)], "read_now": read_now})).await
    }

    /// (擋著的、金鑰的狀況)。/ (what is in the way, how the key stands).
    async fn now(&self, read_now: Option<bool>) -> (String, String) {
        let v = self.answer(read_now).await;
        (problems(&v).join(" "), v["device"]["state"].as_str().unwrap().to_string())
    }

    /// Telepy 上次看到（或寫好）的檔案。/ The file as Telepy last saw (or wrote) it.
    fn last(&self) -> Option<FileSnapshot> {
        self.lab.app.state.device_keys.snapshot(self.dev.at(), "pi")
    }

    /// 上次是什麼時候。/ When that was.
    fn seen(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.last().map(|s| s.at)
    }

    async fn gets_in(&self) -> bool {
        self.lab.laptop_exec(self.user, &[(Hop::Tunnel(&self.dev), "pi")], "whoami").await.ok
    }

    async fn step_up(&self, on: bool) {
        db::tunnels::set_require_step_up(&self.lab.app.state.db, self.dev.tunnel_id, on).await.unwrap();
    }

    /// 把金鑰放上清單，給這個帳號，再跑一輪背景同步。/ Put the key on the list, for this account, and run a round of the background sync.
    async fn install(&self) {
        self.place(json!([self.account_id])).await;
        self.sync().await;
    }

    /// 她的金鑰在 Telepy 的 id。/ Her key's id at Telepy.
    async fn key_id(&self) -> i64 {
        self.lab.app.get("/api/reverse/user/keys", Some(&self.user.token)).await.json[0]["id"].as_i64().unwrap()
    }

    /// 把金鑰放上清單，給這些帳號（null = 每一個）；裝上去是同步的事。/ Put the key on the list, for these accounts (null: every one);
    /// installing it is up to the sync.
    async fn place(&self, accounts: Value) {
        let r = self.lab.app.post(&format!("/api/reverse/server/{}/device-keys", self.dev.tunnel_id), Some(&self.user.token), json!({"user_key_ids": [self.key_id().await], "accounts": accounts})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }

    /// 一筆比其他的都早的安裝紀錄：這把金鑰在這個檔裡。/ An install record older than all the others: this key, in this file.
    async fn recorded_before(&self, older: &LabKey, file: &str) {
        let q = "INSERT INTO telepy_device_key_installed (id, tunnel_id, username, key_bare, fingerprint, installed_at, file) VALUES (0, ?, 'pi', ?, ?, '2026-01-01 00:00:00.000000', ?)";
        let row = sqlx::query(q).bind(self.dev.tunnel_id).bind(older.bare()).bind(fp(&older.public)).bind(self.path(file).to_string_lossy().into_owned());
        row.execute(&self.lab.app.state.db.write).await.unwrap();
    }

    /// 從清單拿掉，再跑一輪背景同步。/ Take the key off the list, and run a round of the background sync.
    async fn take_off(&self) {
        let r = self.lab.app.delete(&format!("/api/reverse/server/{}/device-keys/{}", self.dev.tunnel_id, self.key_id().await), Some(&self.user.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        self.sync().await;
    }

    /// 背景同步的一輪（lab 沒有起那個迴圈）。/ One round of the background sync (the lab doesn't run its loop).
    async fn sync(&self) {
        device_keys::sync_tunnel(&self.lab.app.state, self.dev.tunnel_id, false).await.unwrap();
    }

    /// 那個帳號的檔案跟紀錄對過了嗎。/ Whether the account's file and records are settled.
    async fn settled(&self) -> bool {
        !db::device_keys::sync_for_tunnel(&self.lab.app.state.db, self.dev.tunnel_id).await.unwrap().iter().any(|s| s.unsettled)
    }
}

fn is(problems: &str, state: &str) -> (String, String) {
    (problems.to_string(), state.to_string())
}

fn holds(file: &std::path::Path, key: &LabKey) -> bool {
    std::fs::read_to_string(file).unwrap().contains(&key.bare())
}

/// 現在看到（或寫好）的檔案。/ The file as seen (or written) now.
fn saw(content: String) -> FileSnapshot {
    let now = std::time::Instant::now();
    FileSnapshot { since: now, content: Some(content), at: chrono::Utc::now(), error: None, path: None, no_other: Some(now) }
}

/// 有人在裝置上把這把金鑰的那一行拿掉。/ Somebody takes the key's line out of the file on the device.
fn take_out(file: &std::path::Path, key: &LabKey) {
    let lines = std::fs::read_to_string(file).unwrap();
    std::fs::write(file, lines.lines().filter(|l| !l.contains(&key.bare())).map(|l| format!("{l}\n")).collect::<String>()).unwrap();
}

#[tokio::test]
async fn ssh_check_follows_the_path_hop_by_hop() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let stranger = lab.keygen("stranger");
    let none: &[&LabKey] = &[];
    let boxm = lab.machine_with("box", &[("pi", none), ("root", none)], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    for account in ["pi", "root"] {
        lab.trust_tunnel_key(&dev, account).await;
    }
    let pi = lab.username(&alice, &dev, "pi").await;
    let root = lab.username(&alice, &dev, "root").await;
    let to_pi = [(Hop::Tunnel(&dev), "pi")];
    let expires = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "cli", "scopes": ["tunnels:read", "ssh:exec"], "expires_at": expires})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let token = r.json["secret"].as_str().unwrap().to_string();
    let (a_fp, s_fp) = (fp(&alice.key.public), fp(&stranger.public));

    // 1) 一把 Telepy 不認得的金鑰：gateway 會拒絕，裝置那一關無從看起。/ A key Telepy doesn't know: refused at the gateway.
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&s_fp]).await;
    assert_eq!((v["ready"].as_bool(), problems(&v)), (Some(false), vec!["no_key".to_string()]), "{v}");
    assert_eq!((v["gateway"].as_str(), v["device"]["state"].as_str(), v["registered"].as_i64()), (Some("no_key"), Some("unknown"), Some(1)), "{v}");
    assert!(v["matched"].as_array().unwrap().is_empty());
    let none = check(&lab, &token, dev.tunnel_id, Some("pi"), &[]).await;
    assert_eq!(problems(&none), ["no_key"], "nothing offered at all");
    // 指紋格式不對 = 400。/ Bad fingerprints are a 400.
    let r = lab.app.post(&format!("/api/reverse/server/{}/ssh-check", dev.tunnel_id), Some(&token), json!({"fingerprints": ["MD5:aa"]})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_fingerprints")), "{}", r.text);

    // 2) alice 的金鑰（排在一把陌生的後面）：過得了 gateway，但不在裝置的清單上——Telepy 也還沒讀過那個帳號的檔案。
    // Alice's key behind a stranger's: passes the gateway, isn't on the device's list, and the file hasn't been read yet.
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&s_fp, &a_fp]).await;
    assert_eq!((v["gateway"].as_str(), problems(&v)), (Some("ok"), vec!["not_listed".to_string()]), "{v}");
    assert_eq!(v["matched"].as_array().unwrap().len(), 1, "only the offered keys that are alice's: {v}");
    assert_eq!(v["device"]["key"]["fingerprint"].as_str(), Some(a_fp.as_str()));
    assert_eq!(v["device"]["place_accounts"], json!([pi]), "placing it names only this account: {v}");
    assert!(!lab.laptop_exec(&alice, &to_pi, "whoami").await.ok, "the device really refuses it");

    // 3) 用 token 放上清單（ssh:exec），只到 pi → 排隊中 → 同步完就進得去。
    // Put on the list with the token (ssh:exec), pi only → queued → in once synced.
    let key_id = v["device"]["key"]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", dev.tunnel_id), Some(&token), json!({"user_key_ids": [key_id], "accounts": v["device"]["place_accounts"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert_eq!(problems(&v), ["pending"], "{v}");
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&s_fp, &a_fp]).await;
    assert_eq!((v["ready"].as_bool(), v["device"]["state"].as_str()), (Some(true), Some("installed")), "{v}");
    assert!(v["device"]["file_read_at"].is_string(), "the sync read the file: {v}");
    assert_eq!(lab.laptop_exec(&alice, &to_pi, "echo $USER").await.stdout, "pi");
    // root：同步時讀過它的檔案，金鑰確定不在 → 不在裝置上；放上去時帳號 = pi + root（不是「全部」）。
    // root: the sync read its file and the key is certainly absent → not_on_device; placing names pi + root.
    let v = check(&lab, &token, dev.tunnel_id, Some("root"), &[&a_fp]).await;
    assert_eq!((problems(&v), v["device"]["place_accounts"].clone()), (vec!["not_on_device".to_string()], json!([pi.min(root), pi.max(root)])), "{v}");
    let to_root = [(Hop::Tunnel(&dev), "root")];
    assert!(!lab.laptop_exec(&alice, &to_root, "whoami").await.ok);
    // root 的檔案裡有這台電腦的另一把，Telepy 不認得的：gateway 看 alice 的，裝置看那一把，進得去。只送 alice 的就不行。
    // Root's file has another key of this computer, one Telepy doesn't know: the gateway goes by alice's and the device by that
    // one, and it gets in. Offering alice's alone it doesn't.
    let root_ak = boxm.home.join("root/.ssh/authorized_keys");
    let add_by_hand = |key: &LabKey| {
        let text = std::fs::read_to_string(&root_ak).unwrap();
        std::fs::write(&root_ak, format!("{text}{}\n", key.public)).unwrap();
    };
    add_by_hand(&stranger);
    let v = check(&lab, &token, dev.tunnel_id, Some("root"), &[&a_fp]).await;
    assert_eq!(problems(&v), ["not_on_device"], "{v}");
    let v = check(&lab, &token, dev.tunnel_id, Some("root"), &[&a_fp, &s_fp]).await;
    assert_eq!((v["ready"].as_bool(), v["device"]["state"].as_str(), v["device"]["key"].is_null()), (Some(true), Some("added_by_hand"), true), "{v}");
    assert!(lab.laptop_exec_with(&alice, &stranger, &to_root, "whoami").await.ok);
    // alice 的手動加進去 → 「別的方式加的」，進得去。/ Alice's added by hand → added_by_hand, gets in.
    add_by_hand(&alice.key);
    let v = check(&lab, &token, dev.tunnel_id, Some("root"), &[&a_fp]).await;
    assert_eq!((v["ready"].as_bool(), v["device"]["state"].as_str(), v["device"]["key"]["fingerprint"].as_str()), (Some(true), Some("added_by_hand"), Some(a_fp.as_str())), "{v}");
    assert!(lab.laptop_exec(&alice, &to_root, "whoami").await.ok);

    // 4) 沒指定帳號：跟終端機一樣挑（兩個帳號、沒有預設 = 挑不出來；設了預設就是它）。
    // No account given: picked like the terminal (two accounts, no default = none; with a default, that one).
    let v = check(&lab, &token, dev.tunnel_id, None, &[&a_fp]).await;
    assert_eq!((v["account"]["username"].clone(), problems(&v)), (Value::Null, vec!["account_not_allowed".to_string()]), "{v}");
    let r = lab.app.patch(&format!("/api/reverse/server/{}/default-username", dev.tunnel_id), Some(&alice.token), json!({"default_username_id": pi})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let v = check(&lab, &token, dev.tunnel_id, None, &[&a_fp]).await;
    assert_eq!((v["account"]["username"].as_str(), v["ready"].as_bool()), (Some("pi"), Some(true)), "{v}");

    // 5) bob：只看狀態的分享 = 連不到；只允許 root → pi 不允許。/ Bob: status-only = no access; root only → pi not allowed.
    lab.share(&alice, &dev, &bob, "view", &[]).await;
    let b_fp = fp(&bob.key.public);
    let v = check(&lab, &bob.token, dev.tunnel_id, Some("pi"), &[&b_fp]).await;
    assert_eq!((problems(&v), v["reach"].as_bool()), (vec!["no_access".to_string()], Some(false)), "{v}");
    let r = lab.app.patch(&format!("/tunnels/share/{}/{}/allowed-usernames", dev.tunnel_id, bob.id), Some(&alice.token), json!({"allowed_target_username_ids": [root]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let v = check(&lab, &bob.token, dev.tunnel_id, Some("pi"), &[&b_fp]).await;
    assert_eq!(problems(&v), ["account_not_allowed"], "{v}");
    let v = check(&lab, &bob.token, dev.tunnel_id, Some("root"), &[&b_fp]).await;
    assert_eq!(problems(&v), ["not_on_device"], "{v}");
    // 看不到的隧道 = 404。/ A tunnel you can't see is a 404.
    let other = lab.machine("other", &[("pi", &[&lab.service])], false).await;
    let other_dev = lab.device(&alice, "other", &other).await;
    let r = lab.app.post(&format!("/api/reverse/server/{}/ssh-check", other_dev.tunnel_id), Some(&bob.token), json!({"fingerprints": [b_fp]})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);

    // 6) 敏感隧道：最近沒在網頁確認過 → step_up；確認過 → 沒事。/ Step-up: needed until confirmed in the web.
    db::tunnels::set_require_step_up(&lab.app.state.db, dev.tunnel_id, true).await.unwrap();
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert_eq!((problems(&v), v["step_up"]["confirmed"].as_bool()), (vec!["step_up".to_string()], Some(false)), "{v}");
    assert!(!lab.laptop_exec(&alice, &to_pi, "whoami").await.ok, "the gateway really refuses it");
    lab.app.state.step_up.grant(alice.id);
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert_eq!((v["ready"].as_bool(), v["step_up"]["confirmed"].as_bool()), (Some(true), Some(true)), "{v}");
    db::tunnels::set_require_step_up(&lab.app.state.db, dev.tunnel_id, false).await.unwrap();

    // 7) 到期的金鑰：gateway 不認。/ An expired key: the gateway refuses it.
    sqlx::query("UPDATE authorized_keys_userauthorizedkeys SET expires_at = '2001-01-01 00:00:00.000000' WHERE id = ?").bind(key_id).execute(&lab.app.state.db.write).await.unwrap();
    let v = check(&lab, &token, dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert_eq!((problems(&v), v["matched"][0]["expired"].as_bool(), v["registered"].as_i64()), (vec!["key_expired".to_string()], Some(true), Some(0)), "{v}");
    assert!(!lab.laptop_exec(&alice, &to_pi, "whoami").await.ok);
    sqlx::query("UPDATE authorized_keys_userauthorizedkeys SET expires_at = NULL WHERE id = ?").bind(key_id).execute(&lab.app.state.db.write).await.unwrap();

    // 8) 「個人 SSH 金鑰」被關掉：任何金鑰都沒用。/ Personal keys turned off: no key helps.
    let r = lab.app.put("/api/access/grants", Some(&lab.admin_token), json!({"subject": "user", "id": alice.id, "feature": "keys.personal", "value": "deny"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = check(&lab, &alice.token, dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert_eq!(problems(&v), ["keys_off"], "{v}");
    assert!(!lab.laptop_exec(&alice, &to_pi, "whoami").await.ok);
    lab.app.put("/api/access/grants", Some(&lab.admin_token), json!({"subject": "user", "id": alice.id, "feature": "keys.personal", "value": "inherit"})).await;

    // 9) 離線：裝置的轉發沒了就說。/ Offline once the device's forward is gone.
    let v = check(&lab, &token, other_dev.tunnel_id, Some("pi"), &[&a_fp]).await;
    assert!(!problems(&v).contains(&"offline".to_string()), "{v}");
    let off = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "never-on", key: &lab.keygen("never-on-tunnel").public, reverse_port: 1, description: None },
    )
    .await
    .unwrap();
    let v = check(&lab, &token, off.id, None, &[&a_fp]).await;
    assert!(problems(&v).contains(&"offline".to_string()), "{v}");
}

/// 「你的金鑰不在裝置上」會讓 `telepy ssh` 停下來，所以要現在看過那個檔案才說；看不了（要先在網頁確認、離線、讀不到）就是不確定。
/// 「在」不擋人，可以憑上次看到的。`telepy keys check`（`read_now`）問的是裝置現在的樣子，兩種都現在看；等的時候一直重問的
/// 說不用看，就沒有「不在」這個答案。
/// "Your key isn't on the device" stops `telepy ssh`, so it is only said after looking at the file now; when it can't look (a
/// confirmation in the web first, offline, a file that can't be read) it isn't sure. A "yes" stops nobody and may rest on
/// the last look. `telepy keys check` (`read_now`) asks how the device is now and looks for either; what asks again and
/// again while it waits says not to look, and never gets a "no".
#[tokio::test]
async fn a_no_rests_on_a_look_taken_now() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let key = Checked::new(&lab, &alice).await;
    let (absent, by_hand, unsure) = (is("not_on_device", "not_on_device"), is("", "added_by_hand"), is("not_listed", "not_listed"));
    // 有人在裝置上直接改那個檔案（Telepy 那一行留著）。/ Somebody edits the file on the device itself (Telepy's own line stays).
    let ssh_dir = key.path(".ssh");
    let edit = |lines: &str| std::fs::write(ssh_dir.join("authorized_keys"), format!("{}\n{lines}", key.service)).unwrap();

    // 還沒讀過那個帳號的檔案：`telepy ssh` 之前不為了問而登入（被拒絕的登入，裝置的 sshd 會算在同一個來源頭上），
    // `telepy keys check` 就去讀。
    // Never read: before `telepy ssh` nothing signs in just to find out (the device's sshd holds a refused sign-in against
    // the address both come from); `telepy keys check` goes and reads.
    assert_eq!((key.now(None).await, key.seen()), (unsure.clone(), None));
    assert_eq!(key.now(Some(true)).await, absent);
    assert!(!key.gets_in().await, "the device really refuses it");
    // telepy 等人在網頁放金鑰時每一秒半問一次：不為了這個一直登入裝置。/ While telepy waits for somebody to place the key in the
    // web it asks every second and a half: nothing signs in to the device over and over for that.
    let last = key.seen();
    assert_eq!((key.now(Some(false)).await, key.seen()), (unsure.clone(), last));

    // 加進去：下一次檢查就看得到，不必等 Telepy 哪天再讀。/ Added: the very next check sees it, whenever Telepy would have read again.
    edit(&format!("{}\n", alice.key.public));
    assert_eq!(key.now(None).await, by_hand);
    assert!(key.gets_in().await);
    // 要先在網頁確認：不碰裝置，上次看到的「在」還算。/ A confirmation comes first: the device is left alone, and the last look's yes stands.
    let last = key.seen();
    key.step_up(true).await;
    assert_eq!((key.now(Some(true)).await, key.seen()), (is("step_up", "added_by_hand"), last));
    key.step_up(false).await;
    // 又拿掉。/ And taken out again.
    edit("");
    assert_eq!(key.now(None).await, by_hand, "ssh itself is told no; nobody waits for a look first");
    assert_eq!(key.now(Some(true)).await, absent, "and this is what people run then");
    assert!(!key.gets_in().await);

    // 這時要先在網頁確認：上次看到的「不在」不算數，所以不確定。/ A confirmation first now: the last look's no doesn't count, so it isn't sure.
    let last = key.seen();
    key.step_up(true).await;
    for read_now in [None, Some(true)] {
        assert_eq!((key.now(read_now).await, key.seen()), (is("step_up not_listed", "not_listed"), last), "{read_now:?}");
    }
    lab.app.state.step_up.grant(alice.id);
    assert_eq!(key.now(None).await, absent, "confirmed: it looks");
    key.step_up(false).await;

    // 離線：一樣不確定。/ Offline: not sure either.
    lab.disconnect_device(&key.dev).await;
    for read_now in [None, Some(true)] {
        assert_eq!(key.now(read_now).await, is("offline not_listed", "not_listed"), "{read_now:?}");
    }
    lab.reconnect_device(&key.dev).await;
    assert_eq!(key.now(Some(true)).await, absent, "back online");

    // 讀不到：不確定，說得出為什麼；馬上再問，不再登入一次。/ It can't be read: not sure, and it says why; asked again at once, nothing signs in again.
    let last = key.seen();
    std::fs::rename(&ssh_dir, ssh_dir.with_extension("away")).unwrap();
    std::fs::write(&ssh_dir, "not a folder").unwrap();
    assert_eq!(key.now(None).await, unsure);
    let failed = key.seen();
    assert_ne!(failed, last);
    assert_eq!((key.now(Some(true)).await, key.seen()), (unsure, failed));
    let v = key.answer(Some(true)).await;
    assert!(v["device"]["error"].as_str().is_some_and(|e| !e.is_empty()) && v["device"]["file_read_at"].is_null(), "{v}");
}

/// Telepy 裝上去的金鑰，問現在的樣子時也要看檔案：有人在裝置上拿掉了，就不是「裝好了」，背景同步會放回去；看不到檔案，就說看不到、
/// 為什麼。`telepy ssh` 之前憑紀錄就好：不擋人，不必多等一次登入。
/// A key Telepy installed is looked at too when the question is how it is now: taken out on the device it isn't "installed" any
/// more, and the background sync puts it back; when the file can't be seen, that is the answer, and why. Before `telepy ssh`
/// the record will do: it stops nobody, and nobody waits for one more sign-in.
#[tokio::test]
async fn an_installed_key_that_somebody_took_out_is_said_and_put_back() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let key = Checked::new(&lab, &alice).await;
    let (installed, pending) = (is("", "installed"), is("pending", "pending"));
    key.install().await;
    let first = key.last().unwrap();
    assert_eq!((key.now(None).await, key.now(Some(true)).await), (installed.clone(), installed.clone()));
    assert!(key.gets_in().await);

    take_out(&key.path(".ssh/authorized_keys"), &alice.key);
    let last = key.seen();
    assert_eq!((key.now(None).await, key.seen()), (installed.clone(), last), "by the record: nobody waits for a look before ssh");
    assert!(!key.gets_in().await, "the device really refuses it");
    assert_eq!(key.now(Some(true)).await, pending);
    assert_eq!((key.now(None).await, key.now(Some(false)).await), (pending.clone(), pending), "what was seen counts until it is back");
    key.sync().await;
    // 寫的人照它第一次找到的地方寫，沒有再看有哪些檔，寫好的那份就不能說它剛看過。/ A writer goes by the place it found the first time and doesn't look
    // which files there are again, so what it wrote must not say that it just did.
    let again = key.last().unwrap();
    assert!(again.since > first.since && again.no_other.is_some() && again.no_other == first.no_other, "{again:?} {first:?}");
    assert_eq!((key.now(None).await, key.now(Some(true)).await), (installed.clone(), installed.clone()), "the look told the sync, which put it back");
    assert!(key.gets_in().await);

    // 那個帳號的 .ssh 壞了：誰的金鑰都沒用，Telepy 也看不到檔案。/ The account's .ssh is broken: nobody's key works, and Telepy can't see the file either.
    let ssh_dir = key.path(".ssh");
    std::fs::rename(&ssh_dir, ssh_dir.with_extension("away")).unwrap();
    std::fs::write(&ssh_dir, "not a folder").unwrap();
    assert!(!key.gets_in().await);
    let v = key.answer(Some(true)).await;
    assert_eq!((v["ready"].as_bool(), problems(&v), v["device"]["state"].as_str()), (Some(false), vec!["unverified".to_string()], Some("unverified")), "{v}");
    assert!(v["device"]["error"].as_str().is_some_and(|e| !e.is_empty()), "why it couldn't look: {v}");
    assert!(v["device"]["file_read_at"].is_null() && v["device"]["place_accounts"].is_null(), "{v}");
    let failed = key.seen();
    assert_eq!((key.now(Some(true)).await, key.seen()), (is("unverified", "unverified"), failed), "asked again at once: nothing signs in again");
    assert_eq!((key.now(None).await, key.seen()), (installed, failed), "before ssh the record will do");
}

/// 檢查會叫醒背景同步，但只有一次，不催它：剛失敗過的帳號照樣等到重試時間。`telepy` 等人在網頁確認時每一秒半問一次，每次都催，一台寫不進去
/// 的裝置就會被一直試。
/// The check wakes the background sync, but once, and doesn't hurry it: an account that just failed still waits for its retry
/// time. While telepy waits for a confirmation in the web it asks every second and a half, and a device that can't be written
/// to would be tried again each time.
#[tokio::test]
async fn asking_again_and_again_does_not_hurry_a_sync_that_just_failed() {
    use std::os::unix::fs::PermissionsExt;
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let key = Checked::new(&lab, &alice).await;
    let (ssh_dir, file) = (key.path(".ssh"), key.path(".ssh/authorized_keys"));
    key.install().await;
    assert_eq!(key.now(Some(true)).await, is("", "installed"));

    // 有人拿掉了，資料夾又唯讀：放不回去。/ Taken out, and the folder is read-only: it can't be put back.
    take_out(&file, &alice.key);
    std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert_eq!(key.now(Some(true)).await, is("pending", "pending"));
    key.sync().await;
    let failed = is("sync_error", "error");
    assert_eq!((key.now(Some(true)).await, key.now(Some(false)).await), (failed.clone(), failed.clone()));

    // 有人按了「立即同步」：正在試的時候，上次為什麼失敗不算數，要等這一次的結果。/ Somebody presses "Sync now": while it is being
    // tried, why it failed the last time doesn't count, and what this try comes to has yet to be seen.
    let m = &key.dev.target;
    m.hold_session_opens(1);
    let meanwhile = async {
        wait::until("the sync to be under way", LIMIT, || m.held_opens() == 1).await;
        let said = key.now(Some(false)).await;
        m.release_held();
        said
    };
    let path = format!("/api/reverse/server/{}/device-keys/sync", key.dev.tunnel_id);
    let (tried, meanwhile) = tokio::join!(lab.app.post(&path, Some(&alice.token), json!({})), meanwhile);
    assert_eq!((tried.status, meanwhile, key.now(Some(false)).await), (StatusCode::OK, is("pending", "pending"), failed), "{}", tried.text);

    std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    key.sync().await;
    assert!(!holds(&file, &alice.key), "its retry time hasn't come");

    // 清單變了：馬上會再試一次，上次為什麼失敗說的不是這一次。`telepy` 正等著它裝好，不該為了舊的錯誤就停下來。
    // The list changed: it is about to be tried again, and why it failed the last time says nothing about this one. telepy, waiting for
    // it to be installed, must not stop over the old error.
    key.place(Value::Null).await;
    assert_eq!(key.now(Some(false)).await, is("pending", "pending"));
    key.sync().await;
    assert_eq!(key.now(Some(true)).await, is("", "installed"));
}

/// 同步先記下要裝的、再寫檔（檔案裡有卻沒有紀錄的，以後拿不掉）。還沒寫好時，那筆紀錄說明不了什麼：檔案說不準就是還沒裝好，不然 `telepy`
/// 會在金鑰到之前就連過去。
/// The sync records what it is about to install, and writes the file after (a key there without a record could never be taken off).
/// Until that is done the record proves nothing: where the file can't tell, the key isn't installed yet, or telepy would connect
/// before it is there.
#[tokio::test]
async fn a_key_recorded_ahead_of_the_write_is_not_installed_yet() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let (file, other) = (".ssh/authorized_keys", ".ssh/authorized_keys2");
    let key = Checked::with(&lab, &alice, "both", posix(".ssh/authorized_keys .ssh/authorized_keys2"), &[file]).await;
    std::fs::write(key.path(other), "# another key file\n").unwrap();
    key.place(json!([key.account_id])).await;
    let queued = is("pending", "pending");
    assert_eq!(key.now(Some(false)).await, queued);
    // 同步做到一半的樣子：記下了，還沒寫。/ As the sync leaves it half way: recorded, not written yet.
    let (db, tunnel, bare, print) = (&lab.app.state.db, key.dev.tunnel_id, alice.key.bare(), fp(&alice.key.public));
    let row = db::device_keys::NewInstalled { username: "pi", key_bare: &bare, fingerprint: &print, user_key_id: key.key_id().await, user_id: alice.id };
    db::device_keys::sync_unsettled(db, tunnel, &["pi"], true).await.unwrap();
    db::device_keys::installed_insert_many(db, tunnel, &[row], &key.path(file).to_string_lossy()).await.unwrap();
    assert_eq!((key.now(Some(false)).await, key.now(None).await), (queued.clone(), queued));
    assert!(!key.gets_in().await);
    key.sync().await;
    assert_eq!(key.now(Some(true)).await, is("", "installed"));
    assert!(key.gets_in().await);
}

/// 看一次不改變接下來寫哪個檔：寫的人照他上次寫的那個。Telepy 自己的金鑰被人搬到另一個檔的時候剛好有人看，之後撤銷就會去改那個檔，真正放著
/// 她那把的沒有人動，她照樣進得去。
/// Looking doesn't change which file is written next: a write goes by the one written before. If somebody looks just when Telepy's own
/// key was moved to another file, a removal would go on to change that one, and nobody the one her key is in: she would still get in.
#[tokio::test]
async fn looking_does_not_change_which_file_is_written_next() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let (file, other) = (".ssh/authorized_keys", ".ssh/authorized_keys2");
    let key = Checked::with(&lab, &alice, "both", posix(".ssh/authorized_keys .ssh/authorized_keys2"), &[file]).await;
    key.install().await;
    std::fs::write(key.path(other), format!("{}\n", key.service)).unwrap();
    std::fs::write(key.path(file), format!("{}\n", alice.key.public)).unwrap();
    assert_eq!(key.now(Some(true)).await, is("unverified", "unverified"));
    key.take_off().await;
    assert!(!holds(&key.path(file), &alice.key) && !key.gets_in().await);
}

/// 放著 Telepy 那把金鑰的檔被改了名，同步在它記得的地方重新建一個。裝置讓 Telepy 進去，靠的不是這個新的，所以它說不了裝置只讀這一個：她的
/// 還在改了名的那個檔裡，照樣進得去。
/// The file with Telepy's key was given another name, and the sync makes a new one at the place it remembers. That one isn't what let
/// Telepy in, so it doesn't say that the device reads no other: hers is still in the renamed one and gets in.
#[tokio::test]
async fn a_file_made_anew_does_not_say_that_the_device_reads_no_other() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let (file, other) = (".ssh/authorized_keys", ".ssh/authorized_keys2");
    let key = Checked::with(&lab, &alice, "both", posix(".ssh/authorized_keys .ssh/authorized_keys2"), &[file]).await;
    key.install().await;
    assert!(key.last().unwrap().no_other.is_some());
    std::fs::rename(key.path(file), key.path(other)).unwrap();
    key.take_off().await;
    assert!(std::fs::read_to_string(key.path(file)).unwrap().contains(&key.service) && key.gets_in().await);
    assert_eq!(key.last().unwrap().no_other, None);
}

/// Windows 管理員讀的那個共用檔。/ The shared file Windows administrators read.
const ADMINS_FILE: &str = "../ProgramData/ssh/administrators_authorized_keys";

fn posix(reads: &'static str) -> MachineOpts {
    MachineOpts { shell: true, keys_file: Some(reads), ..Default::default() }
}

fn windows() -> MachineOpts {
    MachineOpts { pretend_windows: true, windows_admins: &["pi"], ..Default::default() }
}

/// 一個檔裡沒有，裝置讀的也許是別的檔，或者還有別的：說明不了什麼。不確定，說得出為什麼，不擋人（真的進得去）。有哪些檔也是現在看的，
/// 不憑剛才看到的。
/// A key missing from one file says nothing when the device may read another, instead of it or as well: not sure, with the reason,
/// and nobody is stopped (it really gets in). Which files there are is looked at now too, not taken from the look before.
#[tokio::test]
async fn a_file_the_device_may_not_read_cannot_say_no() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    // Telepy 的金鑰在哪些檔、alice 的加在哪個，還有加進去之前怎麼說。/ Which files have Telepy's key, which one alice's is put in, and
    // what is said before it is.
    let cases: [(&str, &str, MachineOpts, &[&str], &str, &str); 5] = [
        ("router", "two files hold Telepy's key, and no login has shown yet which of them counts", posix(".ssh/authorized_keys2"), &[".ssh/authorized_keys", ".ssh/authorized_keys2"], ".ssh/authorized_keys2", "not_listed"),
        ("both", "OpenSSH reads two files unless told otherwise, and hers is in the other one", posix(".ssh/authorized_keys .ssh/authorized_keys2"), &[".ssh/authorized_keys"], ".ssh/authorized_keys2", "not_on_device"),
        ("elsewhere", "Telepy gets in by something else than the files it knows of", posix(".ssh/keys"), &[".ssh/keys"], ".ssh/keys", "not_listed"),
        ("windows", "the device doesn't say who its administrators are", windows(), &[ADMINS_FILE], ADMINS_FILE, "not_listed"),
        ("git", "nor does this one, whose Git shell finds one file with Telepy's key", MachineOpts { shell: true, ..windows() }, &[".ssh/authorized_keys", ADMINS_FILE], ADMINS_FILE, "not_listed"),
    ];
    for (name, what, opts, files, hers, before) in cases {
        let key = Checked::with(&lab, &alice, name, opts, files).await;
        key.dev.target.set_probe_fails(true);
        assert_eq!(key.now(Some(true)).await, is(before, before), "{what}: before hers is there");
        let telepys = if files.contains(&hers) { key.service.as_str() } else { "" };
        std::fs::write(key.path(hers), format!("{telepys}\n{}\n", alice.key.public)).unwrap();
        assert!(key.gets_in().await, "{what}");
        let v = key.answer(Some(true)).await;
        assert_eq!((problems(&v), v["device"]["state"].as_str()), (vec!["not_listed".to_string()], Some("not_listed")), "{what}: {v}");
        assert!(v["device"]["error"].as_str().unwrap_or_default().contains("which key file"), "{what}: {v}");
        assert_eq!(key.now(None).await, is("not_listed", "not_listed"), "{what}: nor does it say no the next time");
    }
}

/// 同上，Telepy 裝的那把：看得到就說裝好了；沒看到的時候照紀錄，說不能確認，不說被人拿掉了。
/// The same for a key Telepy installed: seen, it is installed; not seen, it goes by the record and can't be confirmed, never as
/// taken out.
#[tokio::test]
async fn nor_can_it_say_an_installed_key_was_taken_out() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let router = MachineOpts { shell_without_sftp: true, ..posix(".ssh/authorized_keys2") };
    let take_it_out = |key: &Checked| take_out(&key.path(".ssh/authorized_keys2"), &alice.key);
    let ask_no_more = |key: &Checked| key.dev.target.set_probe_fails(true);
    type Then<'a> = &'a dyn Fn(&Checked);
    let cases: [(&str, &str, MachineOpts, &[&str], Then); 2] = [
        ("router", "taken out of one of two files that hold Telepy's key", router, &[".ssh/authorized_keys", ".ssh/authorized_keys2"], &take_it_out),
        ("windows", "it no longer says who its administrators are", windows(), &[ADMINS_FILE], &ask_no_more),
    ];
    for (name, what, opts, files, then) in cases {
        let key = Checked::with(&lab, &alice, name, opts, files).await;
        key.install().await;
        assert!(holds(&key.path(files.last().unwrap()), &alice.key) && key.gets_in().await, "{what}");
        assert_eq!(key.last().unwrap().no_other.is_some(), files.len() == 1, "{what}: what the sync just wrote");
        if let [first, _] = files {
            key.recorded_before(&lab.keygen("older"), first).await;
        }
        // 伺服器重開：平台、哪個檔、上次看到的都不記得了，紀錄還在。路由器上看的是最近一次裝金鑰的那個檔，不是第一個有 Telepy 金鑰的，
        // 也不是更早的紀錄說的那個。
        // The server restarts: the platform, which file it was and what was last seen are forgotten, the records are not. On the
        // router the file looked at is the one a key was installed in last, not the first that holds Telepy's key, nor the one an
        // older record names.
        lab.app.state.device_keys.forget_tunnel(key.dev.at());
        assert_eq!(key.now(Some(true)).await, is("", "installed"), "{what}");
        then(&key);
        lab.app.state.device_keys.forget_tunnel(key.dev.at());
        assert_eq!(key.now(Some(true)).await, is("unverified", "unverified"), "{what}");
        let v = key.answer(None).await;
        assert_eq!((v["device"]["state"].as_str(), key.settled().await), (Some("installed"), true), "{what}: {v}");
        assert!(v["device"]["file_read_at"].is_null(), "{what}: this goes by the record, not by the file: {v}");
    }
}

/// 找是哪個檔找到一半斷線了：看之前找到的那個，不是預設的位置（路由器讀的是別的檔）。看到的算數，沒看到的說不準。
/// The connection goes while Telepy finds out which file it is: it looks at the one it found before, not at the default place (a
/// router reads another). What it sees there counts; what it doesn't is not certain.
#[tokio::test]
async fn when_the_file_cannot_be_found_out_again_the_one_from_before_is_looked_at() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let file = ".ssh/authorized_keys2";
    let key = Checked::with(&lab, &alice, "router", posix(file), &[file]).await;
    key.install().await;
    assert_eq!(key.now(Some(true)).await, is("", "installed"));
    key.dev.target.set_drops(&["pi"]);
    let last = key.seen();
    assert_eq!(key.now(Some(true)).await, is("", "installed"));
    assert_ne!(key.seen(), last, "it looked again");
    take_out(&key.path(file), &alice.key);
    assert_eq!((key.now(Some(true)).await, key.now(None).await), (is("unverified", "unverified"), is("", "installed")), "nor is it said to be taken out afterwards");
    key.dev.target.set_drops(&[]);
    assert_eq!(key.now(Some(true)).await, is("pending", "pending"));
}

/// 看一次最多被裝置拒絕一次登入：OpenSSH（9.8 起）把被拒絕的登入算在來源位址頭上，三次就先不理那個位址，而這個人接下來的 ssh 在裝置看來
/// 是同一個位址。（找平台、找檔案、開檔案各要登入一次，以前就是三次。）
/// One look is refused one sign-in at most: OpenSSH (since 9.8) holds a refused sign-in against the address it came from and turns
/// that address away after three, and the ssh this person runs next comes from the same one as far as the device can tell. (Telling
/// the platform, finding the file and opening it each sign in: three, as it was.)
#[tokio::test]
async fn a_look_that_is_refused_signs_in_once() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let key = Checked::with(&lab, &alice, "box", MachineOpts::default(), &[]).await;
    let before = lab.app.state.pool.connect_attempts();
    let v = key.answer(Some(true)).await;
    assert_eq!(problems(&v), ["not_listed"], "{v}");
    assert!(v["device"]["error"].as_str().unwrap().contains("does not accept this tunnel's service key"), "{v}");
    assert_eq!(lab.app.state.pool.connect_attempts() - before, 1);
}

/// 裝置太久沒回音，就照問了之後看到的最新那份回答（Telepy 自己剛寫好的也算）；沒有的話就是「不確定」。那次讀取照樣做完，不在半途丟掉（丟掉的話，
/// 裝置會一直算著一個沒有人要的 session），下一次問就用得到。
/// A device that takes too long gets the answer by the newest that was seen since the question (what Telepy itself has just written
/// counts too), and with none "not sure". The read itself runs to its end instead of being dropped half way (the device would go on
/// counting a session nobody uses), and is there for the next question.
#[tokio::test]
async fn a_look_that_takes_too_long_is_still_finished() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let hers = |key: &Checked| format!("{}\n{}\n", key.service, alice.key.public);
    // 裝置停在登入那裡的時候問，`comes` 這時才記下。/ Asked while the device hangs at the sign-in; `comes` is recorded just then.
    async fn meanwhile(key: &Checked<'_>, comes: impl FnOnce() -> FileSnapshot) -> Value {
        let m = &key.dev.target;
        m.hold_next_login("pi");
        let comes = async {
            wait::until("the login to be held", LIMIT, || m.held_logins() == 1).await;
            key.lab.app.state.device_keys.record(key.dev.at(), "pi", comes());
        };
        let (v, ()) = tokio::join!(key.answer(Some(true)), comes);
        assert_eq!(m.held_logins(), 1);
        v
    }
    let (key, other) = (Checked::new(&lab, &alice).await, Checked::with(&lab, &alice, "other", posix(".ssh/authorized_keys"), &[".ssh/authorized_keys"]).await);
    std::fs::write(key.path(".ssh/authorized_keys"), hers(&key)).unwrap();
    // 早就開始的另一次看（稽核）這時才回來：看到的是她加進去之前的樣子，回答不了現在問的。Telepy 這時才寫好的，就可以。
    // Another look, begun long before (an audit), comes back meanwhile: it saw the file from before she was added, and is no answer to
    // what is asked now. What Telepy finished writing just then is.
    let earlier = saw(format!("{}\n", key.service));
    let (v, by_then) = tokio::join!(meanwhile(&key, || earlier), meanwhile(&other, || saw(hers(&other))));
    assert_eq!((problems(&v), problems(&by_then), by_then["device"]["state"].as_str()), (vec!["not_listed".to_string()], vec![], Some("added_by_hand")), "{v} {by_then}");
    assert!(v["device"]["error"].as_str().unwrap().contains("didn't answer within"), "{v}");
    let m = &key.dev.target;
    m.release_login();
    wait::until("the file to be read after all", LIMIT, || lab.app.state.device_keys.snapshot(key.dev.at(), "pi").is_some_and(|s| s.error.is_none())).await;
    assert_eq!(key.now(None).await, is("", "added_by_hand"));
}

/// 看，從找是哪個檔開始算：哪些檔在、裡面有什麼，都是那之後的事。那中間別人看完了，或 Telepy 自己寫好了檔案，那份就比較新：留著它，也照它
/// 回答。裡面有她的就進得去；沒有的話，要看它是什麼時候知道沒有別的檔的：寫的人照他記得的，那是問之前的事，她的也許就在別的檔裡，所以說不準。
/// A look begins with finding out which file it is: which files there are is as old as that. When somebody else's look ends meanwhile, or
/// Telepy itself finishes writing the file, that one is the newer: it stays, and the answer goes by it. With her key in it she gets in.
/// Without, it depends on when that one saw that there is no other file: a writer goes by what it remembers from before the question, and
/// hers may well be in another file, so it can't be told.
#[tokio::test]
async fn a_look_counts_from_where_it_began() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let alice = lab.user("alice").await;
    let (file, other, hers) = (".ssh/authorized_keys", ".ssh/authorized_keys2", format!("{}\n", alice.key.public));
    let (yes, no, unsure) = (is("", "added_by_hand"), is("not_on_device", "not_on_device"), is("not_listed", "not_listed"));
    let busy = "Telepy was busy with the file at that moment";
    // (放著 Telepy 金鑰的檔、裡面有沒有她的、怎麼說)，(中間來的那份有沒有她的、沒有別的檔是不是問了之後看的)，(照它怎麼說、為什麼說不準)。
    // (The files with Telepy's key, whether they have hers, what is said), (whether the one that comes meanwhile has hers, whether it looked for
    // other files after the question), (what is said by it, why it can't be told).
    let cases: [(&str, (&[&str], &str, &(String, String)), (&str, bool), (&(String, String), &str)); 4] = [
        ("hers was just written", (&[file], "", &no), (&hers, false), (&yes, "")),
        ("somebody else looked as well", (&[file], "", &no), ("", true), (&no, "")),
        ("one of two files was written", (&[file, other], "", &unsure), ("", false), (&unsure, busy)),
        ("hers is in another file by now", (&[other], &hers, &yes), ("", false), (&unsure, busy)),
    ];
    for (n, (what, (files, there, before), (came, looked), (after, why))) in cases.into_iter().enumerate() {
        let key = Checked::with(&lab, &alice, &format!("box{n}"), posix(".ssh/authorized_keys .ssh/authorized_keys2"), files).await;
        for file in files {
            std::fs::write(key.path(file), format!("{}\n{there}", key.service)).unwrap();
        }
        assert_eq!(&key.now(Some(true)).await, before, "{what}: before");
        let (m, long_ago) = (&key.dev.target, std::time::Instant::now());
        let meanwhile = async {
            wait::until("the look to be under way", LIMIT, || m.held_opens() == 1).await;
            let now = saw(format!("{}\n{came}", key.service));
            let newer = FileSnapshot { no_other: if looked { now.no_other } else { Some(long_ago) }, ..now };
            lab.app.state.device_keys.record(key.dev.at(), "pi", newer.clone());
            m.release_held();
            newer.since
        };
        m.hold_session_opens(1);
        let (v, newer) = tokio::join!(key.answer(Some(true)), meanwhile);
        assert_eq!((&is(&problems(&v).join(" "), v["device"]["state"].as_str().unwrap()), v["device"]["error"].as_str().unwrap_or_default()), (after, why), "{what}: {v}");
        assert_eq!(key.last().unwrap().since, newer, "{what}: the newer one stays");
    }
}

#[tokio::test]
async fn tokens_read_keys_and_place_their_own_but_never_register_one() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &m).await;
    let other_m = lab.machine("other", &[("pi", &[&lab.service])], false).await;
    let other = lab.device(&alice, "other", &other_m).await;
    let pi = lab.username(&alice, &dev, "pi").await;
    let token = |scopes: Value, tunnels: Value| {
        let lab = &lab;
        let web = alice.token.clone();
        async move {
            let expires = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
            let r = lab.app.post("/api/auth/tokens", Some(&web), json!({"name": format!("t{}", rand_suffix()), "scopes": scopes, "tunnel_ids": tunnels, "expires_at": expires})).await;
            assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
            r.json["secret"].as_str().unwrap().to_string()
        }
    };
    let read = token(json!(["tunnels:read"]), json!(null)).await;
    // 自己的金鑰清單：任何 token 都能讀。/ Your key list: any token reads it.
    let r = lab.app.get("/api/reverse/user/keys", Some(&read)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let key_id = r.json[0]["id"].as_i64().unwrap();
    assert_eq!(r.json[0]["fingerprint"].as_str(), Some(fp(&alice.key.public).as_str()));
    // 登記 / 刪除金鑰：token 永遠不行（一把金鑰是一個身分）。/ Registering or deleting a key: never with a token.
    let extra = lab.keygen("extra");
    let r = lab.app.post("/api/reverse/user/keys", Some(&read), json!({"host_friendly_name": "extra", "key": extra.public})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")), "{}", r.text);
    assert_eq!(lab.app.delete(&format!("/api/reverse/user/keys/{key_id}"), Some(&read)).await.status, StatusCode::FORBIDDEN);
    // 放上清單要 ssh:exec。/ Placing needs ssh:exec.
    let place = json!({"user_key_ids": [key_id], "accounts": [pi]});
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", dev.tunnel_id), Some(&read), place.clone()).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope")), "{}", r.text);
    // 限定在 other 的 token：box 看不到（404），金鑰清單裡也不會說它是 box 的裝置金鑰。
    // A token limited to `other`: box is a 404, and the key list doesn't name box.
    let limited = token(json!(["tunnels:read", "ssh:exec"]), json!([other.tunnel_id])).await;
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", dev.tunnel_id), Some(&limited), place.clone()).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = lab.app.post(&format!("/api/reverse/server/{}/ssh-check", dev.tunnel_id), Some(&limited), json!({"fingerprints": []})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let exec = token(json!(["tunnels:read", "ssh:exec"]), json!(null)).await;
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", dev.tunnel_id), Some(&exec), place).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 別人的金鑰不行（跟網頁一樣）。/ Not someone else's key (as in the web).
    let bob = lab.user("bob").await;
    let bob_key = lab.app.get("/api/reverse/user/keys", Some(&bob.token)).await.json[0]["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", dev.tunnel_id), Some(&exec), json!({"user_key_ids": [bob_key]})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_your_key")), "{}", r.text);
}

fn rand_suffix() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}
