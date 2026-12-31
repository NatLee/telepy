//! 分享（`telepy share`），以及要自己勾的權限當場補上：編好的 `telepy` 對真的伺服器（SSH lab），提問與選單在真的虛擬終端機裡。
//! Sharing (`telepy share`), and asking on the spot for a permission that is ticked by hand: the built `telepy` against
//! the real server (the SSH lab), its questions and menus in a real pseudo-terminal.
#![cfg(unix)]

#[path = "../../backend-api/tests/common/mod.rs"]
#[allow(unused_imports, clippy::all)]
mod common;
mod rig;
#[path = "rig/web.rs"]
mod web;

use std::path::Path;
use std::process::Command;

use common::lab::{sftp_server_bin, Device, Lab, LabUser, Machine, MachineOpts};
use common::wait;
use serde_json::{json, Value};
use web::Page;

/// 終端機上的 telepy，在這個家目錄裡：說英文，不開瀏覽器，開發者自己的設定都不看。
/// telepy for a terminal, in this home: in English, starting no browser, blind to the developer's own settings.
fn telepy(home: &Path, args: &[&str], more: &[(&str, &str)]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
    c.args(args);
    for k in ["TELEPY_URL", "TELEPY_TOKEN", "TELEPY_TOKEN_FILE", "TELEPY_UI", "TELEPY_PLAIN", "SSH_CONNECTION", "SSH_TTY", "BROWSER", "CI", "NO_COLOR", "COLUMNS"] {
        c.env_remove(k);
    }
    c.env("HOME", home).env("TELEPY_CONFIG_DIR", home.join("config")).env("TELEPY_SSH_DIR", home.join("ssh"));
    c.env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_NO_BROWSER", "1").env("TERM", "xterm-256color");
    c.envs(more.iter().copied());
    c
}

/// 不是終端機：回結束碼、標準輸出、標準錯誤。/ Without a terminal: the exit code, stdout, stderr.
fn run(c: &mut Command) -> (i32, String, String) {
    let o = tokio::task::block_in_place(|| c.stdin(std::process::Stdio::null()).output().unwrap());
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// 腳本的登入：環境變數裡的網址和 token。/ What a script signs in with: the address and the token in the environment.
fn by_token<'a>(base: &'a str, token: &'a str) -> [(&'static str, &'a str); 2] {
    [("TELEPY_URL", base), ("TELEPY_TOKEN", token)]
}

/// 真的終端機上的一次執行；第二個 = 上一次按鍵時印到哪裡。/ One run on a real terminal; the second = how much had been printed at the last key press.
struct Run(rig::Terminal, usize);

impl Run {
    fn on(c: &Command) -> Run {
        Run::in_rows(c, 30)
    }

    /// 這麼高的視窗。/ In a window this high.
    fn in_rows(c: &Command, rows: u16) -> Run {
        Run(rig::Terminal::open(rig::around(c), rig::window(100, rows)), 0)
    }

    /// 等到這段字，再按這些鍵。/ Wait for this text, then press these keys.
    fn answer(&mut self, seen: &str, keys: &str) {
        tokio::task::block_in_place(|| self.0.wait_for(seen));
        self.1 = self.0.text().len();
        self.0.press(keys);
    }

    /// 同上，只看上一次按鍵之後畫出來的（同一張選單回來第二次）。/ The same, looking only at what was drawn since the last key press (the same menu coming back).
    fn then(&mut self, seen: &str, keys: &str) {
        let from = self.1;
        let since = |text: &str| text.get(from..).is_some_and(|new| rig::strip(new).contains(seen));
        tokio::task::block_in_place(|| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !since(&self.0.text()) {
                assert!(std::time::Instant::now() < end, "never saw {seen:?} again: {:?}", self.0.text().get(from..));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
        self.1 = self.0.text().len();
        self.0.press(keys);
    }

    fn wait_for(&self, seen: &str) {
        tokio::task::block_in_place(|| self.0.wait_for(seen));
    }

    fn link(&self) -> String {
        tokio::task::block_in_place(|| web::link(&self.0))
    }

    /// 印出來的登入代碼。/ The sign-in code it printed.
    fn code(&self) -> String {
        self.wait_for("Waiting for approval");
        let said = rig::strip(&self.0.text());
        said.split_once("Code: ").and_then(|(_, code)| code.split_whitespace().next()).unwrap_or_else(|| panic!("{said}")).to_string()
    }

    /// 等它結束；回結束碼與印過的字（沒有顏色碼、不看在哪裡折行）。/ To its end; the exit code and what was printed (no colour codes, and wherever it wrapped).
    fn end(self) -> (i32, String) {
        let (code, said) = tokio::task::block_in_place(|| self.0.end());
        (code, flat(&rig::strip(&said)))
    }
}

/// 一條沒有裝置連著的通道。/ A tunnel no device is connected to.
async fn tunnel(lab: &Lab, owner: &LabUser, name: &str) -> i64 {
    let r = lab.app.post("/api/reverse/server/keys", Some(&owner.token), json!({"host_friendly_name": name, "key": common::device_key(name), "reverse_port": common::lab::free_port()})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

/// 一把個人 API token，還久才到期（快到期時 CLI 會提醒）。/ A personal API token, far from its end (the CLI says when one ends soon).
async fn api_token(lab: &Lab, of: &LabUser, scopes: &[&str]) -> String {
    let danger: Vec<&&str> = scopes.iter().filter(|s| ["tunnels:share", "tunnels:delete"].contains(s)).collect();
    let later = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let r = lab.app.post("/api/auth/tokens", Some(&of.token), json!({"name": "ci", "scopes": scopes, "confirm": danger, "expires_at": later})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    r.json["secret"].as_str().unwrap().to_string()
}

/// 這條通道上的一個登入帳號（編號）。/ An account to sign in to on this tunnel (its id).
async fn account(lab: &Lab, owner: &LabUser, tunnel: i64, name: &str) -> i64 {
    let r = lab.app.post("/api/reverse/server/usernames", Some(&owner.token), json!({"reverse_server": tunnel, "username": name})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

/// 在網頁上分享；`more` 是其他的欄位。/ Share on the web; `more` = further fields.
async fn give(lab: &Lab, owner: &LabUser, tunnel: i64, to: &LabUser, level: &str, more: Value) {
    let mut body = json!({"shared_with_user_id": to.id, "permission_type": level});
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let r = lab.app.post(&format!("/tunnels/share/{tunnel}"), Some(&owner.token), body).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
}

/// `maker` 自己的群組，分享了這條通道。/ A group of `maker`'s own, and this tunnel shared with it.
async fn give_group(lab: &Lab, maker: &LabUser, name: &str, members: &[&LabUser], tunnel: i64, level: &str) -> i64 {
    let r = lab.app.post("/api/user/groups", Some(&maker.token), json!({"name": name, "members": members.iter().map(|m| m.id).collect::<Vec<_>>()})).await;
    let group = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let r = lab.app.post(&format!("/api/reverse/server/{tunnel}/group-shares"), Some(&maker.token), json!({"group_id": group, "permission_type": level})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    group
}

/// 這個人（或 `group:<名稱>`）自己在這條通道上有什麼：`view pi,root`，有期限的後面加 ` until`；沒有是空的。
/// What this person (or `group:<name>`) has on the tunnel of their own: `view pi,root`, with ` until` after it when it ends; empty for nothing.
async fn has(lab: &Lab, owner: &LabUser, tunnel: i64, who: &str) -> String {
    let (path, list, name) = match who.strip_prefix("group:") {
        Some(group) => (format!("/api/reverse/server/{tunnel}/group-shares"), "shares", ("name", group)),
        None => (format!("/tunnels/shared-users/{tunnel}"), "users", ("username", who)),
    };
    let r = lab.app.get(&path, Some(&owner.token)).await;
    let own = |v: &&Value| v[name.0] == name.1 && v["via_group"].is_null();
    let Some(v) = r.json[list].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().find(own) else { return String::new() };
    let accounts: Vec<&str> = v["allowed_target_usernames"].as_array().unwrap().iter().map(|a| a["username"].as_str().unwrap()).collect();
    format!("{} {}{}", v["permission_type"].as_str().unwrap(), accounts.join(","), if v["expires_at"].is_null() { "" } else { " until" }).trim().to_string()
}

/// `maker` 為這條通道建一把 token。/ `maker` makes a tunnel token for this tunnel.
async fn tunnel_token(lab: &Lab, maker: &LabUser, tunnel: i64, name: &str, account: &str) {
    let later = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let r = lab.app.post(&format!("/api/reverse/server/{tunnel}/machine-tokens"), Some(&maker.token), json!({"name": name, "scopes": ["tunnels:read"], "account": account, "expires_at": later})).await;
    assert!(r.status.is_success(), "{}", r.text);
}

/// 這條通道上還能用的 token，各是誰的：`nightly alice`。/ The tokens of this tunnel that still work, each with whose it is: `nightly alice`.
async fn live_tokens(lab: &Lab, owner: &LabUser, tunnel: i64) -> Vec<String> {
    let r = lab.app.get(&format!("/api/reverse/server/{tunnel}/machine-tokens"), Some(&owner.token)).await;
    let all = r.json["tokens"].as_array().unwrap_or_else(|| panic!("{}", r.text));
    let mut live: Vec<String> = all.iter().filter(|t| t["active"] == true).map(|t| format!("{} {}", t["name"].as_str().unwrap(), t["created_by"]["username"].as_str().unwrap_or("?"))).collect();
    live.sort();
    live
}

/// 這個人經由群組在這條通道上有什麼：`view pi`；沒有是空的。/ What this person has on the tunnel through a group: `view pi`; empty for nothing.
async fn through(lab: &Lab, owner: &LabUser, tunnel: i64, who: &LabUser) -> String {
    let r = lab.app.get(&format!("/tunnels/shared-users/{tunnel}"), Some(&owner.token)).await;
    let all = r.json["users"].as_array().unwrap_or_else(|| panic!("{}", r.text));
    let Some(v) = all.iter().find(|v| v["id"] == who.id && v["via_group"].is_object()) else { return String::new() };
    let accounts: Vec<&str> = v["allowed_target_usernames"].as_array().unwrap().iter().map(|a| a["username"].as_str().unwrap()).collect();
    format!("{} {}", v["permission_type"].as_str().unwrap(), accounts.join(",")).trim().to_string()
}

/// 我的群組，各有誰：`ops bob,gina`。/ My groups, each with who is in it: `ops bob,gina`.
async fn my_groups(lab: &Lab, me: &LabUser) -> Vec<String> {
    let r = lab.app.get("/api/user/groups", Some(&me.token)).await;
    let names = |g: &Value| g["member_names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<Vec<_>>().join(",");
    r.json["groups"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().map(|g| format!("{} {}", g["name"].as_str().unwrap(), names(g)).trim().to_string()).collect()
}

/// 在網頁上申請更多存取；回那個申請的編號。/ Ask for more access on the web; the number of that request.
async fn ask(lab: &Lab, who: &LabUser, tunnel: i64, wants: Value) -> i64 {
    let r = lab.app.post(&format!("/api/reverse/server/{tunnel}/access-requests"), Some(&who.token), wants).await;
    r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text))
}

/// 折行的地方不算。/ Where the lines break doesn't count.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 這台電腦現在的登入有哪些權限、限哪幾條通道。/ The permissions of this computer's sign-in now, and the tunnels it is limited to.
fn holds(home: &Path) -> (Vec<String>, Option<Vec<i64>>) {
    let (code, said, err) = run(&mut telepy(home, &["whoami", "--json"], &[]));
    assert_eq!(code, 0, "{err}");
    web::held(&serde_json::from_str::<Value>(&said).unwrap())
}

/// 在終端機上登入一次，照 `page` 核可；`more` = `telepy login` 其他的參數。回這台電腦的家目錄。
/// Sign in once on a terminal, approved as `page` says; `more` = further arguments of `telepy login`. Returns this computer's home.
async fn signed_in(lab: &Lab, who: &LabUser, more: &[&str], page: Page<'_>) -> tempfile::TempDir {
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let t = Run::on(&telepy(home.path(), &[&["login", &base], more].concat(), &[]));
    let (status, text) = web::approve(lab, &who.token, &t.link(), page).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert_eq!(code, 0, "{said}");
    home
}

/// 要自己勾的權限，缺了就當場重新登入一次去要：要的是本來就有的再加這一個，核可後接著做原本的指令。核可時沒勾就說要勾哪一個
/// 然後結束，不再開一次瀏覽器。不是終端機、要了給程式讀的格式、用 API token：只說怎麼拿到它，結束碼 4。核可的頁面不一定知道是
/// 哪一次登入在要（用代碼時、或之前是用代碼登入的），要勾的和限的通道由 CLI 先列出來。
/// A permission that is ticked by hand and is missing is asked for on the spot, by signing in once more: for what the
/// sign-in held and this one, and then the command goes on. Approved without the tick, it says which box and ends; the
/// browser is not opened again. Without a terminal, with a format for programs, or with an API token it only says how to
/// get it, exit code 4. The approval page doesn't always know which sign-in asks (with a code, or when the last one came
/// with a code), so the CLI lists what to tick and the tunnels it is limited to before that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permission_ticked_by_hand_is_asked_for_on_the_spot() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let (spare, old, box_) = (tunnel(&lab, &alice, "spare").await, tunnel(&lab, &alice, "old").await, tunnel(&lab, &alice, "box").await);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let there = |id: i64| {
        let db = lab.app.state.db.clone();
        async move { telepy_server::db::tunnels::by_id(&db, id).await.unwrap().is_some() }
    };
    let asks = "Deleting a tunnel needs the tunnels:delete permission";
    fn join(tunnels: Option<&[i64]>) -> Page<'_> {
        Page { ticked: &["tunnels:join"], tunnels }
    }

    let home = signed_in(&lab, &alice, &[], join(None)).await;
    let h = home.path();
    let before = holds(h);
    assert!(before.0.contains(&"tunnels:join".into()) && !before.0.contains(&"tunnels:delete".into()) && before.1.is_none(), "{before:?}");

    // 沒勾：說要勾哪一個，結束碼 4；網址只印過一次，通道還在。/ Not ticked: it says which box, exit code 4; one URL was printed, and the tunnel is still there.
    let t = Run::on(&telepy(h, &["rm", "spare"], &[]));
    let url = t.link();
    let asked: Vec<String> = web::query(&url)["scope"].split(' ').map(str::to_string).collect();
    let want: Vec<String> = before.0.iter().cloned().chain(["tunnels:delete".to_string()]).collect();
    assert_eq!(asked, want, "what it held, and this one");
    let (status, text) = web::approve(&lab, &alice.token, &url, Page { ticked: &["tunnels:join"], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert!(code == 4 && said.contains(asks) && said.contains("Sign in again and tick it") && said.matches("/oauth/authorize?").count() == 1, "{code}: {said}");
    assert!(there(spare).await, "nothing was deleted");

    // 勾了：接著做原本的指令（名稱照樣要打一次）。/ Ticked: the command goes on (the name is still to be typed).
    let mut t = Run::on(&telepy(h, &["rm", "spare"], &[]));
    let (status, text) = web::approve(&lab, &alice.token, &t.link(), Page { ticked: &["tunnels:join", "tunnels:delete"], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    t.answer("Type the tunnel's name (spare)", "spare\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains(asks) && said.contains("Deleted spare."), "{code}: {said}");
    assert!(!there(spare).await && holds(h).0 == want, "{:?}", holds(h));
    // 有了就不再問。/ Held now: it is not asked for again.
    let mut t = Run::on(&telepy(h, &["rm", "old"], &[]));
    t.answer("Type the tunnel's name (old)", "nope\r");
    let (code, said) = t.end();
    assert!(code == 1 && !said.contains(asks) && !said.contains("/oauth/authorize?"), "{code}: {said}");

    // 限某幾條通道的登入，瀏覽器：打開之前先說另外要勾的，和只限哪幾條。/ A limited sign-in, in the browser: what else to tick and which tunnels it is limited to are told before the page opens.
    let home = signed_in(&lab, &alice, &[], join(Some(&[old, box_]))).await;
    let h = home.path();
    let held = holds(h);
    assert_eq!(held.1, Some(vec![old, box_]));
    // 不是終端機、要了 JSON：不開瀏覽器，說怎麼拿到它，寫的是本來就有的再加這一個。/ No terminal, or JSON asked for: no browser; how to get it, naming what the sign-in held and this one.
    let get_it = format!("telepy login {base} --scope \"{} tunnels:delete\"", held.0.join(" "));
    // 照著打的人，在那一頁上一樣要自己選：另外要勾的，和只限哪幾條。/ Whoever types that has the same to choose on the page: what else to tick, and which tunnels.
    let keep = "To keep what this sign-in has now, tick these as well: Join devices. This sign-in reaches some tunnels only. To keep it that way, choose \"Only selected\": old, box.";
    let (code, said, err) = run(&mut telepy(h, &["rm", "old", "--yes"], &[]));
    assert!(code == 4 && said.is_empty() && flat(&err).contains(&get_it) && flat(&err).contains(keep) && !err.contains("/oauth/authorize?"), "{code}: {err}");
    let (code, said, err) = run(&mut telepy(h, &["share", "add", "box", "bob", "--no-accounts", "--yes"], &[]));
    assert!(code == 4 && said.is_empty() && flat(&err).contains(&format!("telepy login {base} --scope \"{} tunnels:share\" {keep}", held.0.join(" "))), "{code}: {err}");
    let (code, said) = Run::on(&telepy(h, &["rm", "old", "--yes", "--json"], &[])).end();
    assert!(code == 4 && said.contains(&get_it) && !said.contains("/oauth/authorize?"), "{code}: {said}");
    let t = Run::on(&telepy(h, &["rm", "old"], &[]));
    let _ = t.link();
    let said = flat(&rig::strip(&t.0.text()));
    for part in [asks, "To keep what this sign-in has now, tick these as well: Join devices.", "choose \"Only selected\": old, box."] {
        assert!(said.contains(part), "{part}: {said}");
    }
    drop(t);

    // 用代碼登入（這裡是 SSH 連線）：印代碼之前先列出要勾的，和要限的通道。/ Signing in with a code (an SSH session here): what to tick, and which tunnels to limit it to, is listed before the code.
    sqlx::query("UPDATE site_settings_sitesettings SET signin_device_code = 1 WHERE id = 1").execute(&lab.app.state.db.write).await.unwrap();
    let ssh = [("SSH_CONNECTION", "203.0.113.9 50022 10.0.0.2 22")];
    for (tunnels, target, left) in [(Some(vec![old, box_]), "old", Some(vec![box_])), (None, "box", None)] {
        let limited = tunnels.is_some();
        let home = signed_in(&lab, &alice, &[], join(tunnels.as_deref())).await;
        let h = home.path();
        let mut t = Run::on(&telepy(h, &["rm", target], &ssh));
        let code = t.code();
        let said = flat(&rig::strip(&t.0.text()));
        let list = said.split_once("To approve the CLI").unwrap().0;
        assert!(list.contains("Join devices") && list.contains("Delete tunnels") && !list.contains("Share tunnels"), "{list}");
        assert_eq!(list.contains("Only selected") && list.contains("old") && list.contains("box"), limited, "{list}");
        let page = Page { ticked: &["tunnels:join", "tunnels:delete"], tunnels: tunnels.as_deref() };
        let asked = web::approve_code(&lab, &alice.token, &code, page).await;
        assert!(asked.contains(&"tunnels:delete".to_string()), "{asked:?}");
        t.answer(&format!("Type the tunnel's name ({target})"), &format!("{target}\r"));
        let (code, said) = t.end();
        assert!(code == 0 && said.contains(&format!("Deleted {target}.")), "{code}: {said}");
        let now = holds(h);
        assert!(now.0.contains(&"tunnels:delete".into()) && now.0.contains(&"tunnels:join".into()) && now.1 == left, "{now:?}");
        if limited {
            // 用代碼來的登入，瀏覽器裡的那一頁也認不出來：要維持的一樣先說。/ A sign-in that came with a code isn't recognised by the page in the browser either: what is to be kept is told first all the same.
            let t = Run::on(&telepy(h, &["share", "add", "box", "bob"], &[]));
            let _ = t.link();
            let said = flat(&rig::strip(&t.0.text()));
            assert!(said.contains("tick these as well: Join devices, Delete tunnels.") && said.contains("choose \"Only selected\": box."), "{said}");
        }
    }

    // 核可的是別人：指令停下來，不用那個人的名義去做，雖然對方也管得了這條通道。/ Somebody else approves it: the command stops instead of doing it in that person's name, although they manage this tunnel too.
    let (bob, _) = (lab.user("bob").await, lab.user("carol").await);
    let ours = tunnel(&lab, &alice, "ours").await;
    give(&lab, &alice, ours, &bob, "admin", json!({})).await;
    let home = signed_in(&lab, &alice, &[], Page::default()).await;
    let t = Run::on(&telepy(home.path(), &["share", "add", "ours", "carol", "--no-accounts"], &[]));
    let (status, text) = web::approve(&lab, &bob.token, &t.link(), Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert!(code == 1 && flat(&said).contains("You are signed in as bob now, and were alice before, so nothing was done."), "{code}: {said}");
    assert_eq!(has(&lab, &alice, ours, "carol").await, "");

    // 分享不給用代碼的登入：不印代碼，說兩條別的路；什麼都沒分享。/ Sharing is not for a sign-in with a code: no code is printed, the two other ways are said, and nothing was shared.
    let nas = tunnel(&lab, &alice, "nas").await;
    let home = signed_in(&lab, &alice, &[], Page::default()).await;
    let (code, said) = Run::on(&telepy(home.path(), &["share", "add", "nas", "bob"], &ssh)).end();
    let says = "Signing in with a code can't bring tunnels:share. Run this on a computer with a browser, or make a token";
    assert!(code == 4 && said.contains(says) && !said.contains("Code: "), "{code}: {said}");
    assert_eq!(has(&lab, &alice, nas, "bob").await, "");

    // API token：沒有它的說怎麼做一把有的，不開瀏覽器。/ An API token without it: how to make one that has it, and no browser.
    let token = api_token(&lab, &alice, &["tunnels:read"]).await;
    let home = tempfile::tempdir().unwrap();
    let last = tunnel(&lab, &alice, "last").await;
    let (code, said) = Run::on(&telepy(home.path(), &["--server", &base, "--token", &token, "rm", "last"], &[])).end();
    assert!(code == 4 && said.contains("This API token was not given tunnels:delete") && !said.contains("/oauth/authorize?") && there(last).await, "{code}: {said}");
}

/// `telepy proxy` 少了它的權限，也是同一個要法：要的是現在有的再加這一個（勾過的不會弄丟），要了 JSON 就不開瀏覽器。
/// `telepy proxy` without its permission asks for it the same way: what is held now and this one (nothing ticked
/// earlier is lost), and with JSON no browser is opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_proxy_asks_for_its_permission_the_same_way() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let _ = tunnel(&lab, &alice, "box").await;
    let ticked = Page { ticked: &["tunnels:delete"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:delete"], ticked).await;
    let h = home.path();
    assert_eq!(holds(h).0, ["tunnels:read", "tunnels:delete"]);
    let (code, said) = Run::on(&telepy(h, &["proxy", "--json"], &[])).end();
    assert!(code != 0 && said.contains("lacks the proxy permission") && !said.contains("/oauth/authorize?"), "{code}: {said}");
    let t = Run::on(&telepy(h, &["proxy"], &[]));
    let url = t.link();
    assert_eq!(web::query(&url)["scope"], "tunnels:read tunnels:delete proxy:use");
    let (status, text) = web::approve(&lab, &alice.token, &url, ticked).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert!(said.contains("box") && !said.contains("lacks the proxy permission"), "{code}: {said}");
    assert_eq!(holds(h).0, ["tunnels:read", "proxy:use", "tunnels:delete"], "all three (in the server's order)");
}

/// 表格的每一列（欄位之間至少兩格）。/ The rows of a table (its columns are two cells or more apart).
fn rows(table: &str) -> Vec<Vec<&str>> {
    table.lines().map(|l| l.split("  ").map(str::trim).filter(|c| !c.is_empty()).collect()).collect()
}

/// `telepy share ls`：一條通道誰能用、我管的每一條、一個人能用哪幾條。沒有 `tunnels:share` 時照樣說得出名字、權限和經由哪個
/// 群組，讀不到的寫成不知道，再說怎麼看到其他的；什麼都看不到才是錯誤。
/// `telepy share ls`: who can use a tunnel, every tunnel I manage, which ones a person can use. Without `tunnels:share` it
/// still tells names, permissions and through which group, marks what can't be read as not known, and then says how to see
/// the rest; only seeing nothing at all is an error.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_can_use_a_tunnel_is_listed() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("erin").await);
    let (nas, web, _spare) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "web").await, tunnel(&lab, &alice, "spare").await);
    let pi = account(&lab, &alice, nas, "pi").await;
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "edit", json!({"expires_at": "2126-12-31T15:59:00Z"})).await;
    give(&lab, &alice, web, &bob, "admin", json!({})).await;
    give_group(&lab, &alice, "ops", &[&dave, &erin], nas, "admin").await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let share = |token: &str, args: &[&str]| run(&mut telepy(h, &[&["share"], args].concat(), &by_token(&base, token)));
    let full = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;

    // 一條通道：有自己設定的人、群組各一列；`--members` 再加上從群組來的人。/ One tunnel: a line for each person with settings of their own and each group; `--members` adds who comes in through a group.
    let head = ["WHO", "PERMISSION", "ACCOUNTS", "UNTIL", "VIA", "MEMBERS", "NOTE"];
    let (code, said, err) = share(&full, &["ls", "nas"]);
    assert_eq!((code, err.as_str()), (0, ""), "{said}");
    let mut want: Vec<Vec<&str>> = vec![head.to_vec(), vec!["bob", "view", "pi", "never", "-", "-", "-"], vec!["carol", "edit", "-", "2126-12-31T15:59:00Z", "-", "-", "-"], vec!["group:ops", "admin", "*", "never", "-", "2", "-"]];
    assert_eq!(rows(&said), want);
    let (_, said, _) = share(&full, &["ls", "nas", "--members"]);
    want.extend([vec!["dave", "admin", "*", "never", "group:ops", "-", "-"], vec!["erin", "admin", "*", "never", "group:ops", "-", "-"]]);
    assert_eq!(rows(&said), want);
    // 給程式讀的是伺服器自己的欄位。/ For a program: the server's own fields.
    let json_of = |out: (i32, String, String)| -> Value { serde_json::from_str(&out.1).unwrap_or_else(|e| panic!("{e}: {out:?}")) };
    let one = json_of(share(&full, &["ls", "nas", "--json"]));
    assert_eq!((&one["id"], &one["name"], &one["can_share"], &one["access_requests"]), (&json!(nas), &json!("nas"), &json!(true), &json!(0)), "{one}");
    let names = |list: &Value, key: &str| list.as_array().unwrap().iter().map(|v| v[key].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((names(&one["users"], "username"), names(&one["groups"], "name")), (vec!["bob".into(), "carol".into(), "dave".into(), "erin".into()], vec!["ops".to_string()]));
    assert_eq!((&one["users"][0]["allowed_target_usernames"][0]["username"], &one["owner"]["username"]), (&json!("pi"), &json!("alice")));

    // 我管的每一條：只打 `telepy share` 也是。/ Every tunnel I manage: `telepy share` alone too.
    for args in [&["ls"][..], &[]] {
        let (code, said, err) = share(&full, args);
        let mut table = rows(&said);
        let head = table.remove(0);
        table.sort();
        assert_eq!((code, err.as_str(), head), (0, "", vec!["TUNNEL", "SHARED WITH", "REQUESTS"]), "{said}");
        assert_eq!(table, [vec!["nas", "group:ops,bob,carol", "0"], vec!["spare", "-", "0"], vec!["web", "bob", "0"]]);
    }
    // 展開的也包括只從群組來的人。/ Written out, those who come in only through a group are there too.
    let (_, said, _) = share(&full, &["ls", "--members"]);
    assert!(rows(&said).contains(&vec!["nas", "group:ops,dave,erin,bob,carol", "0"]), "{said}");
    let all = json_of(share(&full, &["--json"]));
    assert_eq!(all.as_array().unwrap().iter().map(|t| t["users"].as_array().unwrap().len()).sum::<usize>(), 5, "{all}");
    let (code, said) = Run::on(&telepy(h, &["--server", &base, "--token", &full, "share"], &[])).end();
    assert!(code == 0 && said.contains("group:ops (2 people), bob, carol") && said.contains("1 more is shared with nobody"), "{code}: {said}");

    // 一個人（或一個群組）能用哪幾條；名字打錯不能看起來像「沒有」。/ Which ones a person (or a group) can use; a mistyped name must not look like "none".
    for (who, want) in [
        ("bob", vec![vec!["nas", "view", "pi", "never", "-", "-", "-"], vec!["web", "admin", "*", "never", "-", "-", "-"]]),
        ("dave", vec![vec!["nas", "admin", "*", "never", "group:ops", "-", "-"]]),
        ("group:ops", vec![vec!["nas", "admin", "*", "never", "-", "2", "-"]]),
    ] {
        let (code, said, err) = share(&full, &["ls", "--who", who]);
        let mut table = rows(&said);
        assert_eq!((code, err.as_str(), table.remove(0)[0]), (0, "", "TUNNEL"), "{who}: {said}");
        table.sort();
        assert_eq!(table, want, "{who}");
    }
    assert_eq!(rows(&share(&full, &["ls", "web", "--who", "bob"]).1)[1..], [["web", "admin", "*", "never", "-", "-", "-"]]);
    for (who, code, says) in [("bbo", 1, "Did you mean bob?"), ("erin", 0, ""), ("alice", 1, "That is you"), ("group:opps", 1, "group:ops")] {
        let (got, said, err) = share(&full, &["ls", "--who", who]);
        assert!(got == code && err.contains(says) && (code == 0 || said.is_empty()), "{who}: {got} {said} {err}");
    }
    let (code, said, err) = share(&full, &["ls", "web", "--who", "erin"]);
    assert!(code == 0 && said.is_empty() && err.contains("web isn't shared with erin."), "{code} {said} {err}");

    // 不是我管的通道：看得到誰在用。/ A tunnel somebody else manages: who uses it can be seen.
    let his = api_token(&lab, &bob, &["tunnels:read", "tunnels:share"]).await;
    let (code, said, err) = share(&his, &["ls", "nas"]);
    assert!(code == 0 && err.is_empty() && said.contains("carol") && said.contains("group:ops"), "{code} {said} {err}");
    // 擁有者也是能用它的人，不會說成沒有。/ Its owner can use it too, and is never told as having nothing.
    for (args, first) in [(&["ls", "nas", "--who", "alice"][..], "nas"), (&["ls", "--who", "alice"], "web")] {
        let (code, said, err) = share(&his, args);
        assert_eq!((code, err.as_str(), rows(&said)[1..].to_vec()), (0, "", vec![vec![first, "owner", "*", "never", "-", "-", "-"]]), "{args:?}");
    }

    // 沒有 `tunnels:share`：看得到的先給，怎麼看到其他的寫在標準錯誤。/ Without `tunnels:share`: what can be seen comes first, how to see the rest goes to stderr.
    let read = api_token(&lab, &alice, &["tunnels:read"]).await;
    let (code, said, err) = share(&read, &["ls", "nas"]);
    let mut table = rows(&said);
    table[1..].sort();
    assert_eq!(table, [head.to_vec(), vec!["bob", "view", "?", "?", "-", "-", "-"], vec!["carol", "edit", "?", "?", "-", "-", "-"], vec!["dave", "admin", "?", "?", "group:ops", "-", "-"], vec!["erin", "admin", "?", "?", "group:ops", "-", "-"]]);
    let lacks = "The API token from TELEPY_TOKEN was not given tunnels:share";
    assert!(code == 0 && err.contains(lacks), "{code} {err}");
    // 檔案是環境變數說的：要換掉它，說的就得是那個變數。/ The file comes from the environment: to put another in its place, it is that variable that has to be named.
    let file = home.path().join("token");
    std::fs::write(&file, &read).unwrap();
    let (_, _, err) = run(&mut telepy(home.path(), &["share", "ls", "nas"], &[("TELEPY_URL", base.as_str()), ("TELEPY_TOKEN_FILE", file.to_str().unwrap())]));
    assert!(err.contains("The API token from TELEPY_TOKEN_FILE was not given tunnels:share"), "{err}");
    let v = json_of(share(&read, &["ls", "nas", "--json"]));
    for unread in [&v["groups"], &v["users"][0]["allowed_target_usernames"]] {
        assert!(unread.is_null(), "{v}");
    }
    // 通道清單上的擁有者只有編號：名字是沒讀到。/ The tunnel list has only the owner's number: the name wasn't read.
    assert_eq!(v["owner"], json!({ "id": alice.id, "username": null }));
    // 群組讀不到：可能分享給一個還沒有人的群組，所以每一條後面都是「不知道」，單獨一條說的是現在。
    // The groups can't be read: there may be one that nobody is in yet, so "not known" stands behind every tunnel, and one alone is told as it is now.
    let (code, said, err) = share(&read, &["ls"]);
    let mut table = rows(&said);
    table[1..].sort();
    assert_eq!((code, table), (0, vec![vec!["TUNNEL", "SHARED WITH", "REQUESTS"], vec!["nas", "group:ops,bob,carol,?", "0"], vec!["spare", "?", "0"], vec!["web", "bob,?", "0"]]), "{err}");
    let (code, said, err) = share(&read, &["ls", "spare"]);
    assert!(code == 0 && said.is_empty() && err.contains("Nobody else can use spare now.") && !err.contains("isn't shared"), "{code} {said} {err}");
    // 找的是群組：它的名單就是要那個權限才讀得到的，不說成「沒有分享給它」。/ Looking for a group: its list is what the permission is for, so this isn't told as "not shared with it".
    let (code, said, err) = share(&read, &["ls", "--who", "group:ops"]);
    assert!(code == 4 && said.is_empty() && err.contains(lacks), "{code} {said} {err}");
    let theirs = api_token(&lab, &bob, &["tunnels:read"]).await;
    let (code, said, err) = share(&theirs, &["ls", "nas"]);
    assert!(code == 4 && said.is_empty() && err.contains("tunnels:share"), "{code} {said} {err}");
    // 瀏覽器登入：說出整行指令，不自己打開瀏覽器。/ A browser sign-in: the whole command is said, and no browser is opened.
    let signed = signed_in(&lab, &alice, &[], Page::default()).await;
    let (code, said) = Run::on(&telepy(signed.path(), &["share", "ls", "nas"], &[])).end();
    let get_it = format!("telepy login {base} --scope \"{} tunnels:share\"", holds(signed.path()).0.join(" "));
    assert!(code == 0 && said.contains("carol") && said.contains(&get_it) && !said.contains("/oauth/authorize?"), "{code}: {said}");
    // 通道 token 永遠拿不到這個權限。/ A tunnel token never has this permission.
    let r = lab.app.post(&format!("/api/reverse/server/{nas}/machine-tokens"), Some(&alice.token), json!({"name": "ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339()})).await;
    let (code, said, err) = share(r.json["secret"].as_str().unwrap_or_else(|| panic!("{}", r.text)), &["ls", "nas"]);
    assert!(code == 4 && said.is_empty() && err.contains("tunnel token"), "{code} {said} {err}");

    // 帳號不是通道的一部分；打錯的名字說像哪一條。/ An account is no part of a tunnel here; a mistyped name says which one it is like.
    for (raw, code, says) in [("nas@pi", 2, "--account pi"), ("naas", 1, "Did you mean nas?")] {
        let (got, said, err) = share(&full, &["ls", raw]);
        assert!(got == code && said.is_empty() && err.contains(says), "{raw}: {got} {said} {err}");
    }

    // 兩個同名的群組：只寫名字的不猜是哪一個，列出各是誰的和編號；寫編號就是那一個。
    // Two groups of one name: naming it doesn't say which, so both are listed with whose they are and their number; by its number it is that one.
    give(&lab, &alice, web, &carol, "admin", json!({})).await;
    let theirs = give_group(&lab, &carol, "ops", &[&erin], web, "view").await;
    let (code, said, err) = share(&full, &["ls", "--who", "group:ops"]);
    let both = ["group:ops (2 people; yours) group-id:".to_string(), format!("group:ops (1 person; carol made it) group-id:{theirs}")];
    assert!(code == 1 && said.is_empty() && both.iter().all(|one| flat(&err).contains(one)), "{code} {said} {err}");
    let (code, said, err) = share(&full, &["ls", "--who", &format!("group-id:{theirs}")]);
    assert_eq!((code, err.as_str(), rows(&said)[1..].to_vec()), (0, "", vec![vec!["web", "view", "-", "never", "-", "1", "-"]]));
}

/// 一個人之後會怎麼變，名單上一次一句：核准的結束、自己的到期、群組的也到期。要收回的時候，哪一刻起跟現在有什麼不同也都說。
/// How somebody's access changes later, one sentence for each change on the list: what was approved ends, their own share ends, the group's does too. Before it is taken back, every moment from which that makes a difference is told as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_later_change_is_told() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let pi = account(&lab, &alice, nas, "pi").await;
    let (ends, theirs) = ("2126-12-25T04:00:00Z", "2126-12-31T15:59:00Z");
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi], "expires_at": ends})).await;
    let r = lab.app.post("/api/user/groups", Some(&alice.token), json!({"name": "ops", "members": [bob.id]})).await;
    let r = lab.app.post(&format!("/api/reverse/server/{nas}/group-shares"), Some(&alice.token), json!({"group_id": r.json["created_id"], "permission_type": "view", "expires_at": theirs})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let full = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let share = |args: &[&str]| run(&mut telepy(home.path(), &[&["share"], args].concat(), &by_token(&base, &full)));
    let wants = ask(&lab, &bob, nas, json!({"permission": "edit", "duration_secs": 7200, "reason": ""})).await;
    let (code, said, err) = share(&["approve", &wants.to_string(), "--yes"]);
    assert_eq!(code, 0, "{said} {err}");

    let r = lab.app.get(&format!("/tunnels/shared-users/{nas}"), Some(&alice.token)).await;
    let approved = r.json["users"][0]["permission_until"].as_str().unwrap_or_else(|| panic!("{}", r.text)).to_string();
    let (code, said, err) = share(&["ls", "nas"]);
    let note = format!("from {approved} on: view, pi; from {ends} on, through group:ops: view, can't sign in; from {theirs} on: no access");
    assert_eq!((code, rows(&said)[1].clone(), err.as_str()), (0, vec!["bob", "edit", "pi", ends, "-", "-", note.as_str()], ""), "{said}");
    let (code, _, err) = share(&["rm", "nas", "bob"]);
    let err = flat(&err);
    assert!(code == 2 && err.contains("bob: edit, pi → view, can't sign in (in group:ops, which you made)") && err.contains(" on, view, pi → view, can't sign in (in group:ops, which you made)"), "{code} {err}");
    assert_eq!(has(&lab, &alice, nas, "bob").await, "edit pi until", "nothing was taken back yet");
}

/// `telepy share add` 寫清楚的直接做；少了什麼、或會動到沒點名的人，腳本就停在那裡，什麼都沒做。
/// `telepy share add`, said in full, is done at once; with something missing, or reaching people it doesn't name, a script stops there and nothing is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_shares_what_it_says_in_full() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("erin").await);
    let (nas, web, bare, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "web").await, tunnel(&lab, &alice, "bare").await, tunnel(&lab, &alice, "locked").await);
    for (on, name) in [(nas, "pi"), (nas, "root"), (web, "deploy"), (locked, "pi")] {
        account(&lab, &alice, on, name).await;
    }
    sqlx::query("UPDATE auth_user SET email = 'bob@example.com' WHERE id = ?").bind(bob.id).execute(&lab.app.state.db.write).await.unwrap();
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    let r = lab.app.post("/api/user/groups", Some(&alice.token), json!({"name": "ops", "members": [carol.id, dave.id]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let add = |args: &[&str]| run(&mut telepy(home.path(), &[&["share", "add"], args].concat(), &by_token(&base, &token)));

    // (打的, 結束碼, 標準輸出要有的, 標準錯誤要有的, 之後 (通道, 誰) 有什麼) / (what is typed, the exit code, what stdout and stderr must have, what (tunnel, who) has after)
    let link = format!("only in the web app. https://127.0.0.1/tunnels/{locked}?tab=access");
    let cases: [(&[&str], i32, &str, &str, (i64, &str), &str); 15] = [
        (&["nas", "bob", "--account", "pi"], 0, "bob (bob@example.com) can sign in to nas as pi, until you remove it", "", (nas, "bob"), "view pi"),
        (&["nas", "bob", "--account", "root"], 1, "", "nas is shared with bob (bob@example.com) already: view, pi. Change that: telepy share edit nas bob", (nas, "bob"), "view pi"),
        // 帳號一定要說：不然會悄悄變成一個都不能用。/ Which accounts has to be said: else it would quietly be none.
        (&["nas", "carol"], 2, "", "Say which accounts of nas carol may sign in to: --account <name> for each, --no-accounts for none (they only see the tunnel), or --permission admin for all of them. It has: pi, root", (nas, "carol"), ""),
        (&["nas", "carol", "--account", "pie"], 1, "", "nas has no account called 'pie'. Did you mean pi?", (nas, "carol"), ""),
        (&["nas", "carol", "--account", "pi", "--permission", "admin"], 2, "", "--permission admin is every account of the device", (nas, "carol"), ""),
        (&["nas", "carol", "--no-accounts", "--permission", "edit", "--for", "8h"], 0, "carol can see nas and change its settings, but can't sign in to it, until ", "", (nas, "carol"), "edit  until"),
        (&["nas", "--account", "pi"], 2, "", "required arguments were not provided: <WHO>", (nas, "dave"), ""),
        (&[], 2, "", "required arguments were not provided: <TUNNEL> <WHO>", (nas, "dave"), ""),
        (&["nas@pi", "dave", "--no-accounts"], 2, "", "--account pi", (nas, "dave"), ""),
        (&["nas", "alice", "--no-accounts"], 1, "", "alice is yourself", (nas, "dave"), ""),
        (&["nas", "ops", "--no-accounts"], 1, "", "No person called 'ops'. That is the name of a group: write group:ops.", (nas, "group:ops"), ""),
        (&["web", "group:ops", "--permission", "edit", "--account", "deploy"], 0, "group:ops (2 people now, and whoever joins later) can sign in to web as deploy and change its settings, until you remove it", "", (web, "group:ops"), "edit deploy"),
        // 沒有登記帳號的通道不必說，做完說一聲。/ On a tunnel with no accounts nothing has to be said about them; that they only see it is said afterwards.
        (&["bare", "dave"], 0, "dave can see bare, but can't sign in to it, until you remove it", "bare has no accounts to sign in to yet.", (bare, "dave"), "view"),
        // 群組裡已經有自己設定的人（dave）照自己的：不說成他也拿到了。/ One in the group with settings of their own already (dave) goes by those: they aren't told as getting it too.
        (&["bare", "group:ops"], 0, "group:ops (2 people now, and whoever joins later) can see bare, but can't sign in to it, until you remove it", "Settings of their own go on counting for 1 person in it.", (bare, "group:ops"), "view"),
        // 給更多之前要先確認的通道：只能在網頁上做。/ A tunnel that asks to confirm before anybody gets more: only on the web.
        (&["locked", "bob", "--no-accounts"], 4, "", &link, (locked, "bob"), ""),
    ];
    for (args, code, out, says, (on, who), after) in cases {
        let (got, said, err) = add(args);
        assert!(got == code && flat(&said).contains(out) && said.is_empty() == out.is_empty() && flat(&err).contains(says) && err.is_empty() == says.is_empty(), "{args:?}: {got} {said} {err}");
        assert_eq!(has(&lab, &alice, on, who).await, after, "{args:?}");
    }

    // 會讓沒點名的人跟著拿到：bob 當過「管理」，他建立的群組那時候也有 web。/ Reaching people who aren't named: bob was an ADMIN once, and his group had web then.
    give(&lab, &alice, web, &bob, "admin", json!({})).await;
    give_group(&lab, &bob, "bob-team", &[&erin], web, "view").await;
    let r = lab.app.delete(&format!("/tunnels/unshare/{web}/{}", bob.id), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let theirs = ["web", "bob", "--permission", "admin"];
    let (code, said, err) = add(&theirs);
    let (list, agree) = ("Others change with it: erin: no access → view, can't sign in (in group:bob-team, which bob made)", "To do it without being asked, add --yes.");
    assert!(code == 2 && said.is_empty() && flat(&err).contains(list) && flat(&err).contains(agree), "{code} {said} {err}");
    assert_eq!(has(&lab, &alice, web, "bob").await, "");
    let (code, said, _) = add(&[&theirs[..], &["--json"]].concat());
    let v: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, &v["done"], &v["needs"], v["changes"].as_array().unwrap().len()), (2, &json!(false), &json!("--yes"), 2), "{v}");
    let (code, said, _) = add(&[&theirs[..], &["--json", "--yes"]].concat());
    let v: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, &v["done"], has(&lab, &alice, web, "bob").await.as_str()), (0, &json!(true), "admin"), "{v}");

    // 只經由 alice 自己的群組當「管理」的 dave，分享給自己建的群組：分享了，但現在不算數，當場就說為什麼。
    // dave, an ADMIN only through a group of alice's own, shares with a group dave made: done, but it doesn't count now, and why is said on the spot.
    give_group(&lab, &alice, "leads", &[&dave], nas, "admin").await;
    let r = lab.app.post("/api/user/groups", Some(&dave.token), json!({"name": "dave-team", "members": [erin.id]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let his = api_token(&lab, &dave, &["tunnels:read", "tunnels:share"]).await;
    let (code, said, err) = run(&mut telepy(home.path(), &["share", "add", "nas", "group:dave-team", "--account", "pi"], &by_token(&base, &his)));
    let paused = "Paused: its members get nothing through it now. A group you made counts only while you own nas, or are an ADMIN on it directly or through a group the admins keep.";
    assert!(code == 0 && flat(&said).contains("group:dave-team (1 person now, and whoever joins later) can sign in to nas as pi") && flat(&err).contains(paused), "{code} {said} {err}");
    assert_eq!((has(&lab, &alice, nas, "group:dave-team").await.as_str(), has(&lab, &alice, nas, "erin").await.as_str()), ("view pi", ""));
}

/// 終端機上：漏了的從選單補，再出設定頁；頁面上寫著結果，按 Enter 就是答應，不再問一次。Esc 一次退一步。
/// On a terminal: what was left out is picked from menus, then the page comes up; it says what will be, its Enter agrees to that and nothing is asked again. Esc goes one step back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_left_out_is_picked_and_the_page_is_the_one_question() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, _dave) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await);
    let (nas, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "locked").await);
    for name in ["pi", "root"] {
        account(&lab, &alice, nas, name).await;
    }
    give(&lab, &alice, nas, &bob, "view", json!({})).await;
    let bobs = tunnel(&lab, &bob, "na").await;
    give(&lab, &bob, bobs, &alice, "view", json!({})).await;
    sqlx::query("UPDATE auth_user SET email = 'carol@example.com' WHERE id = ?").bind(carol.id).execute(&lab.app.state.db.write).await.unwrap();
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let h = home.path();
    let page = "Enter share";

    // 都沒打：通道 → 誰（打 email 也找得到）→ 設定頁，勾一個帳號。別人分享給你的通道不在這張選單裡，打它的名字不會變成名字像它的那一條。
    // Nothing typed: the tunnel, who (an email finds them too), then the page, with an account ticked. A tunnel somebody shared with
    // you is not in this menu, and typing its name doesn't take the one whose name looks like it.
    let mut t = Run::on(&telepy(h, &["share", "add"], &[]));
    t.answer("asks for a confirmation: share it in the web app", "na");
    t.then("na isn't in this list", "s\r");
    t.answer("shared already: telepy share edit", "carol@exa\r");
    t.answer(page, "\u{1b}[B ");
    t.then("[ ] pi", " \r");
    t.then("--account pi", "\r");
    let (code, said) = t.end();
    let shared = said.rsplit_once("→ telepy share add nas carol --account pi").map(|(_, after)| after.trim());
    assert_eq!((code, shared), (0, Some("✓ carol (carol@example.com) can sign in to nas as pi, until you remove it")), "{said}");
    assert_eq!(has(&lab, &alice, nas, "carol").await, "view pi");

    // 退一步再退一步，最後離開：什麼都沒分享。/ Back one step at a time and out: nothing is shared.
    let mut t = Run::on(&telepy(h, &["share", "add"], &[]));
    t.answer("share which tunnel?", "nas\r");
    t.then("share it with whom?", "dave\r");
    t.then(page, "\u{1b}");
    t.then("share it with whom?", "\u{1b}");
    t.then("share which tunnel?", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "dave").await.as_str()), (130, ""));

    // 人和通道都打了，沒說帳號：直接是設定頁，Esc 是取消。/ The tunnel and the person typed, no word about accounts: the page at once, whose Esc cancels.
    let mut t = Run::on(&telepy(h, &["share", "add", "nas", "dave"], &[]));
    t.answer(page, "");
    t.answer("Esc cancel", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "dave").await.as_str()), (130, ""));

    // 帳號說了、沒說是誰：從選單選了人不算答應，還是出那一頁。/ The accounts said but not who: picking somebody is no yes, so the page still comes.
    let mut t = Run::on(&telepy(h, &["share", "add", "nas", "--account", "pi"], &[]));
    t.answer("share it with whom?", "dave\r");
    t.answer(page, "\u{1b}");
    t.then("share it with whom?", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "dave").await.as_str()), (130, ""));

    // 都說了就直接做，沒有任何一頁；用 token 的什麼都不問。/ Said in full it is done with no page at all; with a token nothing is asked.
    let (code, said) = Run::on(&telepy(h, &["share", "add", "nas", "dave", "--account", "root", "--for", "1h"], &[])).end();
    assert!(code == 0 && said.starts_with("✓ dave can sign in to nas as root, until ") && has(&lab, &alice, nas, "dave").await == "view root until", "{code}: {said}");
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    // 照打的時候要回到同一台、用同一把 token，所以那兩個選項也在裡面。/ Typed again it has to reach the same server by the same token, so those two options are in it.
    let telepy_there = format!("telepy --server {base} --token …");
    for (args, says) in [(&["nas"][..], format!("Say who: {telepy_there} share add nas <who>, a username or group:<name>.")), (&[], format!("Say which tunnel, and who: {telepy_there} share add <tunnel> <who>"))] {
        let (code, said) = Run::on(&telepy(h, &[&["--server", &base, "--token", &token, "share", "add"], args].concat(), &[])).end();
        assert!(code == 2 && said.contains(&says) && said.contains("With --token or TELEPY_TOKEN nothing is asked."), "{code}: {said}");
    }
}

/// 會牽動沒點名的人：打在指令上的問一次，預設是不要；設定頁上寫過的，按了 Enter 就不再問。少了權限的，先去要，再接著做。
/// When people who aren't named change along: a typed command asks once, "no" being the default; what the page said is not
/// asked about again after its Enter. A permission that is missing is asked for first, and then the command goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn others_who_change_along_are_asked_about_once() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("erin").await);
    let web = tunnel(&lab, &alice, "web").await;
    account(&lab, &alice, web, "deploy").await;
    give(&lab, &alice, web, &bob, "admin", json!({})).await;
    give_group(&lab, &bob, "bob-team", &[&erin], web, "view").await;
    let stop = || async {
        let r = lab.app.delete(&format!("/tunnels/unshare/{web}/{}", bob.id), Some(&alice.token)).await;
        assert!(r.status.is_success(), "{}", r.text);
    };
    stop().await;
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read"], Page::default()).await;
    let h = home.path();
    let typed = ["share", "add", "web", "bob", "--permission", "admin"];
    let list = "erin: no access → view, can't sign in (in group:bob-team, which bob made)";

    // 寫了 `--yes` 就是不要人插手：不開瀏覽器，說怎麼拿到權限。/ With `--yes` nobody has to step in: no browser, only how to get the permission.
    let (code, said) = Run::on(&telepy(h, &[&typed[..], &["--yes"]].concat(), &[])).end();
    assert!(code == 4 && said.contains("Sign in again and tick \"Share tunnels\": telepy login ") && !said.contains("/oauth/authorize?") && has(&lab, &alice, web, "bob").await.is_empty(), "{code}: {said}");
    // 沒勾：說要勾哪一個，結束碼 4，瀏覽器只開一次。/ Not ticked: which box, exit code 4, one browser page only.
    let t = Run::on(&telepy(h, &typed, &[]));
    let (status, text) = web::approve(&lab, &alice.token, &t.link(), Page { ticked: &[], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert!(code == 4 && said.contains("Sharing a tunnel needs the tunnels:share permission") && said.contains("tick \"Share tunnels\"") && said.matches("/oauth/authorize?").count() == 1, "{code}: {said}");
    // 只是看自己的群組也要它：在終端機上一樣去要一次，然後接著列出來；給程式讀的不開瀏覽器。
    // Merely looking at one's groups needs it too: on a terminal it is asked for in the same way, once, and then they are listed; with JSON no browser is opened.
    let other = signed_in(&lab, &alice, &["--scope", "tunnels:read"], Page::default()).await;
    for args in [&["group", "--json"][..], &["group", "add", "ops", "--yes"], &["decline", "1", "--yes"]] {
        let (code, said) = Run::on(&telepy(other.path(), &[&["share"][..], args].concat(), &[])).end();
        assert!(code == 4 && said.contains("tick \"Share tunnels\"") && !said.contains("/oauth/authorize?"), "{args:?}: {code}: {said}");
    }
    let t = Run::on(&telepy(other.path(), &["share", "group"], &[]));
    let (status, text) = web::approve(&lab, &alice.token, &t.link(), Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains("Sharing a tunnel needs the tunnels:share permission") && said.ends_with("Make one: telepy share group add <name> <username>"), "{code}: {said}");
    // 勾了就接著做；預設是不要。/ Ticked, it goes on; the default is no.
    let mut t = Run::on(&telepy(h, &typed, &[]));
    let (status, text) = web::approve(&lab, &alice.token, &t.link(), Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    assert_eq!(status, 200, "{text}");
    t.answer("Share web with bob all the same? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains(list) && said.contains("Nothing was changed.") && has(&lab, &alice, web, "bob").await.is_empty(), "{code}: {said}");
    // 沒有回答（Ctrl+D）也是不要。/ No answer (Ctrl+D) is a no as well.
    let mut t = Run::on(&telepy(h, &typed, &[]));
    t.answer("Share web with bob all the same? [y/N]", "\u{4}");
    let (code, said) = t.end();
    assert!(code == 1 && said.matches(list).count() == 1 && said.ends_with(" - Nothing was changed.") && has(&lab, &alice, web, "bob").await.is_empty(), "{code}: {said}");
    let mut t = Run::on(&telepy(h, &typed, &[]));
    t.answer("Share web with bob all the same? [y/N]", "y\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.ends_with("✓ bob can sign in to web with every account, share it with others and delete it, until you remove it"), "{code}: {said}");
    assert_eq!(has(&lab, &alice, web, "bob").await, "admin");

    // 從選單來的：頁面上選「管理」就寫出來，Enter 之後不再問。/ From the menu: choosing ADMIN on the page says it, and after Enter nothing is asked.
    stop().await;
    let mut t = Run::on(&telepy(h, &["share", "add", "web"], &[]));
    t.answer("share it with whom?", "bob\r");
    t.answer("Enter share", "\u{1b}[C\u{1b}[C");
    t.answer("Also: erin: no access", "\r");
    let (code, said) = t.end();
    assert!(code == 0 && !said.contains("[y/N]") && said.contains("→ telepy share add web bob --permission admin"), "{code}: {said}");
    assert_eq!(has(&lab, &alice, web, "bob").await, "admin");
}

/// `telepy share edit` 只改說了的那幾樣，一次寫完；沒說清楚、或會動到沒點名的人，腳本就停在那裡，什麼都沒改。
/// `telepy share edit` changes only what it says, in one write; with something unsaid, or reaching people it doesn't name, a script stops there and nothing is changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_changes_only_what_it_says() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, grace) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("grace").await);
    let (_erin, frank) = (lab.user("erin").await, lab.user("frank").await);
    let (nas, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "locked").await);
    let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, locked, &bob, "edit", json!({})).await;
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    give_group(&lab, &alice, "ops", &[&dave], nas, "edit").await;
    give(&lab, &alice, nas, &frank, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give_group(&lab, &alice, "leads", &[&frank], nas, "admin").await;
    give_group(&lab, &carol, "carol-team", &[&grace], nas, "view").await;
    for name in ["deploy-bot", "nightly"] {
        tunnel_token(&lab, &carol, nas, name, "pi").await;
    }
    // bob 申請過 root，給了一小時。/ bob asked for root once and got it for an hour.
    let r = lab.app.post(&format!("/api/reverse/server/{nas}/access-requests"), Some(&bob.token), json!({"account_ids": [root], "duration_secs": 3600, "reason": ""})).await;
    let r = lab.app.post(&format!("/api/reverse/access-requests/{}/approve", r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text))), Some(&alice.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);

    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let edit = |args: &[&str]| run(&mut telepy(home.path(), &[&["share", "edit"], args].concat(), &by_token(&base, &token)));

    // (打的, 結束碼, 標準輸出要有的, 標準錯誤要有的, 之後 (通道, 誰) 有什麼) / (what is typed, the exit code, what stdout and stderr must have, what (tunnel, who) has after)
    let link = format!("only in the web app. https://127.0.0.1/tunnels/{locked}?tab=access");
    // 少了一個帳號，而裝置沒連上：金鑰還在上面。/ One account less while the device is away: its key is still on it.
    let away = "nas is offline: keys for the accounts they lost come off once it is back";
    let more = "Once their own settings end, a group takes over and gives more than if you change nothing: frank";
    let leads = "After that, frank has what group:leads gives: admin, every account.";
    let cases: [(&[&str], i32, &str, &[&str], (i64, &str), &str); 25] = [
        (&["nas", "bob"], 2, "", &["Say what to change: --permission <level>", "bob has now on nas: view, pi, root (until "], (nas, "bob"), "view pi,root"),
        // 暫時的帳號留著就照原本的期限；寫進清單也不會變成一直給。/ A temporary account that stays keeps its end; naming it doesn't make it last.
        (&["nas", "bob", "--permission", "edit"], 0, "and change its settings, until you remove it", &[], (nas, "bob"), "edit pi,root"),
        (&["nas", "bob", "--account", "root", "--account", "pi", "--permission", "edit"], 0, "", &["Nothing to change: bob has exactly that on nas (edit, pi, root (until ", "Still only for a while: root (until "], (nas, "bob"), "edit pi,root"),
        (&["nas", "bob", "--account", "pi", "--for", "8h"], 0, "bob can sign in to nas as pi and change its settings, until ", &[away], (nas, "bob"), "edit pi until"),
        (&["nas", "bob", "--account", "root", "--until", "never"], 0, "bob can sign in to nas as root and change its settings, until you remove it", &[away], (nas, "bob"), "edit root"),
        // 自己的先結束，群組給得更多：改短反而給更多，要先答應；馬上就給、本來說好只有一陣子的也是。/ Their own end first and a group gives more: made shorter, it gives more, which has to be agreed to; so is what is given at once and was meant for a while.
        (&["nas", "frank", "--for", "8h"], 2, "", &[more, " has now: view, pi frank", leads, "add --yes."], (nas, "frank"), "view pi"),
        (&["nas", "frank", "--permission", "admin", "--for", "8h"], 2, "", &[more, " has now: view, pi frank", leads, "add --yes."], (nas, "frank"), "view pi"),
        (&["nas", "frank", "--for", "8h", "--yes"], 0, "frank can sign in to nas as pi, until ", &[leads], (nas, "frank"), "view pi until"),
        (&["nas", "erin", "--no-accounts"], 1, "", &["nas isn't shared with erin. To share it: telepy share add nas erin"], (nas, "erin"), ""),
        (&["nas", "dave", "--no-accounts"], 1, "", &["dave has nas only through group:ops", "telepy share edit nas group:ops", "telepy share add nas dave"], (nas, "dave"), ""),
        // 寫了群組，就等於寫了裡面的人。/ Naming a group is naming the people in it.
        (&["nas", "group:ops", "--account", "pi"], 0, "group:ops (1 person now, and whoever joins later) can sign in to nas as pi and change its settings, until you remove it", &[], (nas, "group:ops"), "edit pi"),
        // 給一個群組更久：裡面的人那之後多出來的，就是要給的，不必先問。/ A group given it for longer: what the people in it have more by then is the very thing that is given, and isn't asked about.
        (&["nas", "group:ops", "--for", "8h"], 0, "can sign in to nas as pi and change its settings, until ", &[], (nas, "group:ops"), "edit pi until"),
        (&["nas", "group:ops", "--until", "never"], 0, "can sign in to nas as pi and change its settings, until you remove it", &[], (nas, "group:ops"), "edit pi"),
        (&["nas", "group:ops", "--keep-token", "x", "--no-accounts"], 1, "", &["tunnel tokens belong to one person each"], (nas, "group:ops"), "edit pi"),
        // 「管理」：只寫帳號沒有作用；降下來要說能用哪些帳號。/ An ADMIN: accounts alone have no effect; coming down, which accounts has to be said.
        (&["nas", "carol", "--account", "pi"], 2, "", &["carol is an ADMIN on nas now", "--permission view or --permission edit"], (nas, "carol"), "admin pi"),
        (&["nas", "carol", "--permission", "view"], 2, "", &["Say which accounts of nas carol may sign in to without ADMIN", "It has: pi, root", "On their list from before: pi"], (nas, "carol"), "admin pi"),
        (
            &["nas", "carol", "--permission", "view", "--account", "pi"],
            2,
            "",
            &["Others change with it: grace: view, can't sign in → no access (in group:carol-team, which carol made)", "token deploy-bot: stops working (carol made it; to keep it: --keep-token deploy-bot)", "add --yes."],
            (nas, "carol"),
            "admin pi",
        ),
        (&["nas", "carol", "--permission", "view", "--account", "pi", "--keep-token", "nigthly", "--yes"], 1, "", &["carol made no tunnel token called 'nigthly' for nas. Did you mean nightly?"], (nas, "carol"), "admin pi"),
        // 還是「管理」、有了期限：到那時候才牽動別人，照樣要先答應；token 照用，沒有要留下的事。/ Still an ADMIN, now with an end: others change by then, which has to be agreed to as well; the tokens go on working and there is nothing to keep.
        (&["nas", "carol", "--for", "7d"], 2, "", &["grace: from ", "view, can't sign in → no access", "add --yes."], (nas, "carol"), "admin pi"),
        (&["nas", "carol", "--for", "7d", "--keep-token", "nightly", "--yes"], 0, "carol can sign in to nas with every account, share it with others and delete it, until ", &["carol is still an ADMIN, and their tokens work as long as that lasts: --keep-token did nothing."], (nas, "carol"), "admin pi until"),
        // 期限拿掉：本來那時候會跟著失去的人，從此一直有，也要先答應。/ The end taken away: who would have lost it along with them keeps it for good, which has to be agreed to as well.
        (&["nas", "carol", "--until", "never"], 2, "", &["Others change with it: grace: from ", " on, no access → view, can't sign in (in group:carol-team, which carol made)", "add --yes."], (nas, "carol"), "admin pi until"),
        (&["nas", "carol", "--permission", "view", "--account", "root", "--keep-token", "nightly", "--yes"], 0, "carol can sign in to nas as root, until ", &["Kept, and yours from now on: token nightly", away], (nas, "carol"), "view root until"),
        // 給更多之前要先確認的通道：拿掉隨時可以，給更多只能在網頁上做。/ A tunnel that asks to confirm before anybody gets more: taking away works any time, more only on the web.
        (&["locked", "bob", "--permission", "view"], 0, "bob can see locked, but can't sign in to it, until you remove it", &[], (locked, "bob"), "view"),
        (&["locked", "bob", "--permission", "edit"], 4, "", &[&link], (locked, "bob"), "view"),
        (&["nas", "--permission", "view"], 2, "", &["required arguments were not provided: <WHO>"], (nas, "bob"), "edit root"),
    ];
    for (args, code, out, says, (on, who), after) in cases {
        let (got, said, err) = edit(args);
        assert!(got == code && flat(&said).contains(out) && said.is_empty() == out.is_empty() && says.iter().all(|s| flat(&err).contains(s)) && err.is_empty() == says.is_empty(), "{args:?}: {got} {said} {err}");
        assert_eq!(has(&lab, &alice, on, who).await, after, "{args:?}");
    }
    // 留下的 token 改算 alice 的，另一把失效了。/ The token that was kept is alice's now, the other one ended.
    assert_eq!(live_tokens(&lab, &alice, nas).await, ["nightly alice"]);

    let (code, said, _) = edit(&["nas", "bob", "--account", "root", "--json"]);
    assert_eq!((code, serde_json::from_str::<Value>(&said).unwrap()), (0, json!({"done": false, "changes": [], "tokens": []})));
    let (code, said, _) = edit(&["nas", "bob", "--permission", "view", "--json"]);
    let v: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, &v["done"], &v["changes"][0]["before"]["permission_type"], &v["changes"][0]["after"]["permission_type"]), (0, &json!(true), &json!("edit"), &json!("view")), "{v}");
}

/// 終端機上：選單只給得出有東西可以改的；設定頁從現在的樣子開始，只有改了的才寫進指令；從「管理」降下來時，存著的帳號勾好、寫出
/// 來，要留下的 token 當場勾；會跟著變的人寫在頁面上，按了 Enter 就不再問。
/// On a terminal: the menus offer only what there is to change; the page starts from how things are and only what was
/// changed goes into the command. Coming down from ADMIN, the accounts on the stored list are ticked and written out, and
/// the tokens to keep are ticked on the spot; who changes along is told on the page, and nothing is asked after its Enter.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_starts_from_how_things_are() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, grace) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("grace").await);
    let (nas, _spare) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "spare").await);
    let (pi, _root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give_group(&lab, &alice, "ops", &[&dave], nas, "edit").await;
    give_group(&lab, &carol, "carol-team", &[&grace], nas, "view").await;
    for name in ["deploy-bot", "nightly"] {
        tunnel_token(&lab, &carol, nas, name, "pi").await;
    }
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let h = home.path();
    let page = "Enter save";

    // 都沒打：沒分享給任何人的選不得，只經由群組的也是。/ Nothing typed: a tunnel shared with nobody can't be picked, nor can one who has it only through a group.
    let mut t = Run::on(&telepy(h, &["share", "edit"], &[]));
    t.answer("shared with nobody", "nas\r");
    t.answer("only through group:ops", "bob\r");
    t.answer(page, "\u{1b}[C");
    t.then("--permission edit", "\r");
    let (code, said) = t.end();
    let changed = said.rsplit_once("→ telepy share edit nas bob --permission edit").map(|(_, after)| after.trim());
    assert_eq!((code, changed), (0, Some("✓ bob can sign in to nas as pi and change its settings, until you remove it")), "{said}");
    assert_eq!(has(&lab, &alice, nas, "bob").await, "edit pi");

    // 沒動就按 Enter：沒有東西要改。/ Enter with nothing touched: there is nothing to change.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "bob"], &[]));
    t.answer(page, "\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.ends_with("Nothing to change: bob has exactly that on nas (edit, pi)."), "{code}: {said}");

    // 要改什麼說了、沒說是誰：從選單選了人不算答應，還是出那一頁。/ What to change said but not who: picking somebody is no yes, so the page still comes.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "--permission", "view"], &[]));
    t.answer("change whose access?", "bob\r");
    t.answer(page, "\u{1b}");
    t.then("change whose access?", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "bob").await.as_str()), (130, "edit pi"));

    // 「管理」給個期限：到那時候跟著失去的人寫在頁面上，之後不再問。/ An end for an ADMIN: who loses it by then is on the page, and isn't asked about afterwards.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "carol"], &[]));
    t.answer(page, "\u{1b}[B\u{1b}[B\u{1b}[B\u{1b}[C");
    t.then("Also, once that has ended: grace: view", "\r");
    let (code, said) = t.end();
    assert!(code == 0 && !said.contains("[y/N]") && said.contains("→ telepy share edit nas carol --for 1h") && has(&lab, &alice, nas, "carol").await == "admin pi until", "{code}: {said}");

    // 期限拿掉：到時候會跟著失去它的人，從此一直有；頁面上也說。/ The end taken away: who would have lost it along with them keeps it for good, and the page says that too.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "carol"], &[]));
    t.answer(page, "\u{1b}[B\u{1b}[B\u{1b}[B\u{1b}[C");
    t.then("Also, once you remove it: grace: view", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "carol").await.as_str()), (130, "admin pi until"));

    // 降下來：以前存的名單勾好、寫出來，要留下的 token 勾一把；頁面上寫著誰會跟著失去它，Enter 之後不再問。
    // Coming down: the stored list is ticked and written out, one token is ticked to be kept; the page says who loses it too, and nothing is asked after Enter.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "carol", "--permission", "view"], &[]));
    t.answer("Also: token nightly: stops working", "\u{1b}[B ");
    t.then("[ ] deploy-bot", " \r");
    t.then("--keep-token deploy-bot", "\r");
    let (code, said) = t.end();
    assert!(code == 0 && !said.contains("[y/N]") && said.contains("Also: grace: view") && said.contains("→ telepy share edit nas carol --account pi --keep-token deploy-bot --permission view"), "{code}: {said}");
    assert_eq!((has(&lab, &alice, nas, "carol").await.as_str(), live_tokens(&lab, &alice, nas).await), ("view pi until", vec!["deploy-bot alice".to_string()]));

    // 打在指令上、會牽動別人的：問一次，預設是不要。/ Typed out and reaching others: asked once, "no" being the default.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "carol", "--permission", "admin"], &[]));
    t.answer("Change what carol has on nas all the same? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("grace: no access → view") && said.contains("Nothing was changed.") && has(&lab, &alice, nas, "carol").await == "view pi until", "{code}: {said}");
}

/// 設定頁開著的時候，別人改了同一個人（或之後會照著的那個群組）：那一頁說的已經不是真的，它的 Enter 就不算答應過。現在是怎樣、之後
/// 會怎樣，列出來再問一次，答應了才做，結果也照現在的說；別人已經改成一樣的，就沒有東西要改；別人已經收回、已經分享、或讓對方當了
/// 「管理」，就說清楚，不會悄悄再給一次。
/// While the page is open somebody else changes the same person (or the group that counts for them afterwards): what it said
/// no longer holds, so its Enter was no yes to this. How things are now and how they would be is listed and asked about, it is
/// done only after that, and the result says how things are then. When the other has made the same change there is nothing
/// left to do; when they have taken it back, shared it already, or made the person an ADMIN, that is said, and nothing is
/// quietly given again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_counts_only_while_things_are_as_it_says() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, dave) = (lab.user("alice").await, lab.user("bob").await, lab.user("dave").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let (pi, _root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let h = home.path();
    let theirs = format!("/tunnels/share/{nas}/{}", bob.id);
    let (page, stale) = ("Enter save", "Somebody changed this just now, so nothing was done yet. What it would do by now:");
    // 頁面上做的：多勾 root；只改期限；改成編輯。/ Done on the page: root ticked too; only another end; EDIT.
    let root = &[(page, "\u{1b}[B "), ("[ ] root", "\u{1b}[B \r"), ("--account pi --account root", "")][..];
    let end = &[(page, "\u{1b}[B\u{1b}[B\u{1b}[C"), ("--for 1h", "")][..];
    let edit = &[(page, "\u{1b}[C"), ("--permission edit", "")][..];
    let none = json!({"allowed_target_username_ids": []});
    // (什麼、在頁面上做的、這時候別人改的、問題的回答、結束碼、說了什麼、bob 之後有什麼) / (what, done on the page, changed by the other by then, the answer to the question, the exit code, what is said, what bob has afterwards)
    for (what, on_page, other, answer, code, says, left) in [
        ("an account taken back meanwhile, and that is that", root, Some(&none), Some("\r"), 1, &["bob has now: view, can't sign in - bob can sign in to nas as pi, root, until you remove it", "Nothing was changed."][..], "view"),
        ("an account taken back meanwhile, and given all the same", root, Some(&none), Some("y\r"), 0, &["bob has now: view, can't sign in - bob can sign in to nas as pi, root, until you remove it", "✓ bob can sign in to nas as pi, root, until you remove it"], "view pi,root"),
        ("only the end is another", end, Some(&none), Some("y\r"), 0, &["bob has now: view, can't sign in - bob can see nas, but can't sign in to it, until ", "✓ bob can see nas, but can't sign in to it, until "], "view  until"),
        ("an ADMIN by now, for whom accounts alone mean nothing", root, Some(&json!({"permission_type": "admin"})), None, 2, &["bob is an ADMIN on nas now, and an ADMIN can use every account."], "admin pi"),
        ("the same change", edit, Some(&json!({"permission_type": "edit"})), None, 0, &["Nothing to change: bob has exactly that on nas (edit, pi)."], "edit pi"),
        ("nothing touched, and changed by the other", &[(page, "")][..], Some(&json!({"permission_type": "edit"})), None, 0, &["Nothing to change: bob has exactly that on nas (edit, pi)."], "edit pi"),
        ("nobody changed anything", root, None, None, 0, &["✓ bob can sign in to nas as pi, root, until you remove it"], "view pi,root"),
    ] {
        let r = lab.app.patch(&theirs, Some(&alice.token), json!({"permission_type": "view", "allowed_target_username_ids": [pi], "expires_at": null})).await;
        assert_eq!(r.status.as_u16(), 200, "{}", r.text);
        let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "bob"], &[]));
        for (seen, keys) in on_page {
            t.then(seen, keys);
        }
        if let Some(other) = other {
            let r = lab.app.patch(&theirs, Some(&alice.token), other.clone()).await;
            assert_eq!(r.status.as_u16(), 200, "{}", r.text);
        }
        t.0.press("\r");
        if let Some(answer) = answer {
            t.answer("Change what bob has on nas all the same? [y/N]", answer);
        }
        let (ended, said) = t.end();
        assert!(ended == code && says.iter().all(|s| said.contains(s)) && said.contains(stale) == answer.is_some() && said.contains("[y/N]") == answer.is_some(), "{what}: {ended}: {said}");
        assert_eq!(has(&lab, &alice, nas, "bob").await, left, "{what}");
    }

    // 對方自己的沒變，之後照著的群組變了：那一頁說的「之後」不是真的了。/ Their own is as it was, but the group that counts afterwards is not: what the page said comes after it no longer holds.
    give_group(&lab, &alice, "ops", &[&bob], nas, "view").await;
    let shares = format!("/api/reverse/server/{nas}/group-shares");
    let ops = lab.app.get(&shares, Some(&alice.token)).await.json["shares"][0]["id"].as_i64().unwrap();
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "bob"], &[]));
    t.then(page, "\u{1b}[B\u{1b}[B\u{1b}[C");
    t.then("After that, bob has what group:ops gives: view, can't sign in.", "");
    let r = lab.app.patch(&format!("{shares}/{ops}"), Some(&alice.token), json!({"permission_type": "admin"})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    t.0.press("\r");
    t.answer("Change what bob has on nas all the same? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains(stale) && said.contains("After that, bob has what group:ops gives: admin, every account.") && has(&lab, &alice, nas, "bob").await == "view pi,root", "{code}: {said}");
    let r = lab.app.delete(&format!("{shares}/{ops}"), Some(&alice.token)).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);

    // 別人已經收回了：不會悄悄再給一次。/ Taken back by the other: not quietly given again.
    let mut t = Run::on(&telepy(h, &["share", "edit", "nas", "bob"], &[]));
    t.then(page, "\u{1b}[C");
    t.then("--permission edit", "");
    let r = lab.app.delete(&format!("/tunnels/unshare/{nas}/{}", bob.id), Some(&alice.token)).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    t.0.press("\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("nas isn't shared with bob") && has(&lab, &alice, nas, "bob").await.is_empty(), "{code}: {said}");

    // 別人已經分享給他了：說他現在有什麼，不動它。/ Shared by the other already: it says what they have now, and leaves it.
    let mut t = Run::on(&telepy(h, &["share", "add", "nas", "dave"], &[]));
    t.then("Enter share", "");
    give(&lab, &alice, nas, &dave, "view", json!({"allowed_target_username_ids": [pi]})).await;
    t.0.press("\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("already: view, pi.") && said.contains("telepy share edit nas dave") && has(&lab, &alice, nas, "dave").await == "view pi", "{code}: {said}");
}

/// 選單或設定頁開著的時候，別人動了：通道刪了、改了名字、不再歸我管，那一份分享收回了，群組沒了。照最新的說，不拿舊的名單去做，也不是丟出
/// 伺服器那句「找不到」。
/// Behind an open menu or page somebody else goes on: the tunnel is deleted, renamed or no longer mine to manage, the share is
/// taken back, the group is gone. It is told as it is by then, and neither done by the old lists nor left at the server's "not found".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_happened_behind_a_menu_or_a_page_is_told_as_it_is_now() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await);
    // carol 的通道：alice 是「管理」，bob 用 pi。/ carol's tunnels: alice is an ADMIN on them, bob gets in as pi.
    let mut all = Vec::new();
    for name in ["gone", "renamed", "lowered", "taken", "grouped"] {
        let on = tunnel(&lab, &carol, name).await;
        let pi = account(&lab, &carol, on, "pi").await;
        give(&lab, &carol, on, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
        give(&lab, &carol, on, &alice, "admin", json!({})).await;
        all.push(on);
    }
    let [gone, renamed, lowered, taken, _grouped] = all[..] else { unreachable!() };
    let r = lab.app.post("/api/user/groups", Some(&alice.token), json!({"name": "ops", "members": [bob.id]})).await;
    let ops = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let ok = |r: common::Resp| assert!(r.status.is_success(), "{}", r.text);
    // 頁面上已經改成編輯，還沒按 Enter。/ The page with EDIT chosen, before its Enter.
    let edit = |name: &str| {
        let mut t = Run::on(&telepy(home.path(), &["share", "edit", name, "bob"], &[]));
        t.then("Enter save", "\u{1b}[C");
        t.then("--permission edit", "");
        t
    };

    let mut t = edit("gone");
    ok(lab.app.delete(&format!("/api/reverse/server/keys/{gone}"), Some(&carol.token)).await);
    t.0.press("\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.ends_with("gone is no longer among your tunnels, so nothing was done."), "{code}: {said}");

    // 改了名字的還是同一條：問的、說的都是新的名字。/ Under another name it is still the same tunnel: asked about and told by the new one.
    let mut t = edit("renamed");
    ok(lab.app.patch(&format!("/api/reverse/server/keys/{renamed}"), Some(&carol.token), json!({"host_friendly_name": "attic"})).await);
    t.0.press("\r");
    t.answer("Change what bob has on attic all the same? [y/N]", "y\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains("Somebody changed this just now") && said.contains("✓ bob can sign in to attic as pi and change its settings"), "{code}: {said}");
    assert_eq!(has(&lab, &carol, renamed, "bob").await, "edit pi");

    let mut t = edit("lowered");
    ok(lab.app.patch(&format!("/tunnels/share/{lowered}/{}", alice.id), Some(&carol.token), json!({"permission_type": "view"})).await);
    t.0.press("\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.ends_with("lowered is not yours to share: only its owner, or an ADMIN on it, decides who uses it."), "{code}: {said}");
    assert_eq!(has(&lab, &carol, lowered, "bob").await, "view pi");

    let mut t = Run::on(&telepy(home.path(), &["share", "rm", "taken"], &[]));
    t.then("stop sharing it with whom?", "");
    ok(lab.app.delete(&format!("/tunnels/unshare/{taken}/{}", bob.id), Some(&carol.token)).await);
    t.0.press("bob\r");
    let (code, said) = t.end();
    // 選到的那一份已經不在了：照打的那一行也不印。/ What was picked is gone by then, and so is any line to type for it.
    assert!(code == 1 && said.ends_with("taken isn't shared with bob, so there is nothing to take back.") && !said.contains("[y/N]") && !said.contains("→ telepy share rm"), "{code}: {said}");

    let mut t = Run::on(&telepy(home.path(), &["share", "add", "grouped", "group:ops"], &[]));
    t.then("Enter share", "");
    ok(lab.app.delete(&format!("/api/user/groups/{ops}"), Some(&alice.token)).await);
    t.0.press("\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.ends_with("group:ops is no longer on the lists of grouped, so nothing was done."), "{code}: {said}");
}

/// 視窗太矮，頁面上的結果沒有整個寫出來：沒看到的不算答應過，整份列出來問一次，點名的人會怎樣也在裡面——只動到那個人的也是。
/// In a window too low for all of what the page says it comes to: nobody agreed to what they couldn't see, so all of it is listed and asked about, how the one named will be included; also when nobody but them is touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_had_no_room_on_the_page_is_asked_about() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, grace) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("grace").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let pi = account(&lab, &alice, nas, "pi").await;
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give_group(&lab, &carol, "carol-team", &[&grace], nas, "view").await;
    for name in ["deploy-bot", "nightly"] {
        tunnel_token(&lab, &carol, nas, name, "pi").await;
    }
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let down = ["share", "edit", "nas", "carol", "--permission", "view", "--keep-token", "deploy-bot"];
    // 四行：反白的設定、按鍵，結果只剩兩行，第三行放不下。/ Four lines: the highlighted setting, the keys, and two for the result, whose third has no room.
    let mut t = Run::in_rows(&telepy(home.path(), &down, &[]), 4);
    t.answer("Enter save", "\r");
    t.answer("Change what carol has on nas all the same? [y/N]", "\r");
    let (code, said) = t.end();
    for part in ["The window was too small to show all of this, so nothing was done yet:", "carol has now: admin, every account - carol can sign in to nas as pi, until you remove it - Kept, and yours from now on: token deploy-bot", "grace: view, can't sign in → no access", "token nightly: stops working", "Nothing was changed."] {
        assert!(code == 1 && said.contains(part), "{part}: {code}: {said}");
    }
    assert_eq!(has(&lab, &alice, nas, "carol").await, "admin pi");

    // 三行只剩一行給結果，這一句要兩行：沒有別人會變，也一樣列出來問。/ Three lines leave one for the result, and this sentence takes two: nobody else changes, and it is listed and asked about all the same.
    let mut t = Run::in_rows(&telepy(home.path(), &["share", "edit", "nas", "bob"], &[]), 3);
    t.answer("Enter save", "\u{1b}[C\u{1b}[C");
    t.answer("bob can sign in to nas with every account", "\r");
    t.answer("Change what bob has on nas all the same? [y/N]", "y\r");
    let (code, said) = t.end();
    let (list, done) = ("The window was too small to show all of this, so nothing was done yet: - bob has now: view, pi - bob can sign in to nas with every account, share it with others and delete it, until you remove it", "✓ bob can sign in to nas with every account");
    assert!(code == 0 && said.contains(list) && said.contains(done) && has(&lab, &alice, nas, "bob").await == "admin pi", "{code}: {said}");
}

/// `telepy share rm` 取消點了名的；會牽動沒點名的人要寫 `--yes`，群組還讓人進得來要寫 `--back-to-group`（`--yes` 不算）。沒寫的話，什麼都沒動。
/// `telepy share rm` takes back what it names. Reaching people it doesn't name takes `--yes`, and a group that still lets them in takes `--back-to-group`, which `--yes` is not. Without that nothing is touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_takes_back_only_what_it_names() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, frank, grace) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("frank").await, lab.user("grace").await);
    let (nas, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "locked").await);
    let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    let later = (chrono::Utc::now() + chrono::Duration::days(3)).to_rfc3339();
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &dave, "edit", json!({"allowed_target_username_ids": [root], "expires_at": later})).await;
    give(&lab, &alice, locked, &bob, "edit", json!({})).await;
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    give_group(&lab, &alice, "ops", &[&bob, &frank], nas, "edit").await;
    give_group(&lab, &carol, "carol-team", &[&grace], nas, "view").await;
    for name in ["deploy-bot", "nightly"] {
        tunnel_token(&lab, &carol, nas, name, "pi").await;
    }

    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let rm = |args: &[&str]| run(&mut telepy(home.path(), &[&["share", "rm"], args].concat(), &by_token(&base, &token)));

    let (code, said, err) = rm(&["nas", "bob", "--json"]);
    let v: Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said} {err}"));
    assert_eq!((code, &v["done"], &v["needs"], &v["changes"][0]["after"]["group"]), (2, &json!(false), &json!("--back-to-group"), &json!("ops")), "{v}");

    // (打的, 結束碼, 標準輸出要有的, 標準錯誤要有的, 之後 (通道, 誰) 有什麼) / (what is typed, the exit code, what stdout and stderr must have, what (tunnel, who) has after)
    let page = format!("To share it again, in the web app: {base}/tunnels/{locked}?tab=access");
    let cases: [(&[&str], i32, &str, &[&str], (i64, &str), &str); 14] = [
        // 只動到點名的：直接做，說怎麼照原本的再給一次。/ Only the one named: done at once, and how to give the same again.
        (&["nas", "dave"], 0, "can't use nas any more: their connections through Telepy end", &["To share it again: telepy share add nas dave --permission edit --account root --until "], (nas, "dave"), ""),
        (&["nas", "dave"], 1, "", &["nas isn't shared with dave", "so there is nothing to take back."], (nas, "dave"), ""),
        // 只經由群組的，拿不掉單獨一個。/ One who has it only through a group can't be taken out alone.
        (&["nas", "frank"], 1, "", &["has nas only through group:ops", "To keep frank out: telepy share group edit ops --remove frank", "Or stop sharing nas with the whole group: telepy share rm nas group:ops"], (nas, "group:ops"), "edit"),
        // 群組還讓人進得來：`--yes` 不算答應過這件事。/ A group still lets them in: `--yes` has not agreed to that.
        (&["nas", "bob"], 2, "", &["is in group:ops as well.", "bob: view, pi → edit, can't sign in (in group:ops, which you made)", "add --back-to-group."], (nas, "bob"), "view pi"),
        (&["nas", "bob", "--yes"], 2, "", &["add --back-to-group."], (nas, "bob"), "view pi"),
        (&["nas", "bob", "--back-to-group"], 0, "bob still gets into nas, through group:ops: edit, can't sign in", &["To keep bob out: telepy share group edit ops --remove bob", "With settings of their own again: telepy share add nas bob --account pi"], (nas, "bob"), ""),
        // 會牽動別人和 token。/ Others and tokens change along.
        (
            &["nas", "carol"],
            2,
            "",
            &["Others change with it:", "grace: view, can't sign in → no access (in group:carol-team, which carol made)", "token deploy-bot: stops working (carol made it; to keep it: --keep-token deploy-bot)", "add --yes."],
            (nas, "carol"),
            "admin pi",
        ),
        (&["nas", "carol", "--keep-token", "nigthly", "--yes"], 1, "", &["carol made no tunnel token called 'nigthly' for nas. Did you mean nightly?"], (nas, "carol"), "admin pi"),
        (&["nas", "carol", "--keep-token", "nightly", "--yes"], 0, "can't use nas any more", &["To share it again: telepy share add nas carol --permission admin", "Kept, and yours from now on: token nightly"], (nas, "carol"), ""),
        // 寫了群組，就等於寫了裡面的人。/ Naming a group is naming the people in it.
        (&["nas", "group:ops"], 0, "nas is no longer shared with group:ops: 2 people can't use it any more (bob, frank)", &["To share it again: telepy share add nas group:ops --permission edit"], (nas, "group:ops"), ""),
        (&["nas", "group:ops"], 1, "", &["nas isn't shared with group:ops", "so there is nothing to take back."], (nas, "group:ops"), ""),
        // 給更多之前要先確認的通道：拿掉隨時可以，再給一次要到網頁上。/ A tunnel that asks to confirm before anybody gets more: taking away works any time, giving it again only on the web.
        (&["locked", "bob"], 0, "can't use locked any more", &[&page], (locked, "bob"), ""),
        (&["locked", "group:nope"], 1, "", &["No group called 'nope'."], (locked, "bob"), ""),
        (&["nas"], 2, "", &["required arguments were not provided: <WHO>"], (nas, "bob"), ""),
    ];
    for (args, code, out, says, (on, who), after) in cases {
        let (got, said, err) = rm(args);
        assert!(got == code && flat(&said).contains(out) && said.is_empty() == out.is_empty() && says.iter().all(|s| flat(&err).contains(s)) && err.is_empty() == says.is_empty(), "{args:?}: {got} {said} {err}");
        assert_eq!(has(&lab, &alice, on, who).await, after, "{args:?}");
    }
    // 留下的 token 改算 alice 的，另一把失效了。/ The token that was kept is alice's now, the other one ended.
    assert_eq!(live_tokens(&lab, &alice, nas).await, ["nightly alice"]);

    // 伺服器和 token 寫在指令上的，「再分享一次」的指令也寫著：照打才不會做到平常登入的那一台上。
    // With the server and the token on the command line, the command that shares it again has them too: typed as it is, it must not act on the server one is usually signed in to.
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    let file = home.path().join("token");
    std::fs::write(&file, &token).unwrap();
    let there = ["--server", &base, "--token-file", file.to_str().unwrap()];
    let (code, _, err) = run(&mut telepy(home.path(), &[&there[..], &["share", "rm", "nas", "bob"]].concat(), &[]));
    let again = format!("To share it again: telepy {} share add nas bob --account pi", there.join(" "));
    assert!(code == 0 && flat(&err).contains(&again), "{code} {err}");
    // 用存著的登入時，寫了是哪一台也一樣：之後可能登入到別台去。/ The same with the stored sign-in when the server is written out: one may be signed in to another by then.
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    for (there, again) in [(&["--server", base.as_str()][..], format!("telepy --server {base} share add nas bob --account pi")), (&[], "telepy share add nas bob --account pi".to_string())] {
        give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
        let (code, _, err) = run(&mut telepy(home.path(), &[there, &["share", "rm", "nas", "bob"]].concat(), &[]));
        assert!(code == 0 && flat(&err).contains(&format!("To share it again: {again}")), "{code} {err}");
    }
}

/// 看起來收回了、其實之後又進得來的，和說了要留下、其實留不住的 token：腳本要在做之前就知道，什麼都沒動。
/// What only looks taken back, because a group lets them in again later, and a token that was to be kept but can't be: a script learns of both before anything is done, and nothing is touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_is_told_what_it_would_find_out_later() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, carol, dave, erin) = (lab.user("alice").await, lab.user("carol").await, lab.user("dave").await, lab.user("erin").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let pi = account(&lab, &alice, nas, "pi").await;
    give(&lab, &alice, nas, &carol, "admin", json!({})).await;
    tunnel_token(&lab, &carol, nas, "deploy", "pi").await;
    // dave 只經由 carol 的群組當「管理」；erin 有自己的，carol 的另一個群組也給 erin。/ dave is an ADMIN only through carol's group; erin has a share of their own, and carol's other group gives erin some too.
    give_group(&lab, &carol, "helpers", &[&dave], nas, "admin").await;
    let night = give_group(&lab, &carol, "night-shift", &[&erin], nas, "view").await;
    let shares = format!("/api/reverse/server/{nas}/group-shares");
    let all = lab.app.get(&shares, Some(&carol.token)).await.json["shares"].as_array().unwrap().clone();
    let night = all.iter().find(|s| s["group_id"] == night).unwrap()["id"].as_i64().unwrap();
    let r = lab.app.patch(&format!("{shares}/{night}"), Some(&carol.token), json!({"allowed_target_username_ids": [pi]})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    give(&lab, &alice, nas, &erin, "view", json!({})).await;

    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let scopes = ["tunnels:read", "tunnels:share"];
    let (hers, his) = (api_token(&lab, &alice, &scopes).await, api_token(&lab, &dave, &scopes).await);
    let share = |token: &str, args: &[&str]| run(&mut telepy(home.path(), &[&["share"], args].concat(), &by_token(&base, token)));

    // token 會算 dave 的，而 dave 做完就管不了 nas 了：留不住，所以什麼都不做。/ The token would be dave's, who no longer manages nas once this is done: it can't be kept, so nothing is done.
    let why = "Nothing was changed: token deploy can't be kept. A kept token becomes yours, and with this you stop managing nas yourself, so it would end all the same.";
    for how in [&["rm", "nas", "carol"][..], &["edit", "nas", "carol", "--permission", "view", "--no-accounts"]] {
        let (code, said, err) = share(&his, &[how, &["--keep-token", "deploy", "--yes"]].concat());
        assert!(code == 1 && said.is_empty() && flat(&err).contains(why), "{how:?}: {code} {said} {err}");
        assert_eq!((has(&lab, &alice, nas, "carol").await.as_str(), live_tokens(&lab, &alice, nas).await), ("admin", vec!["deploy carol".to_string()]));
    }

    // carol 現在是檢視、明天起又是「管理」（管理員的群組給的，自己的群組才跟著算數）：night-shift 到那時候才又給 erin。
    // carol is down to view until tomorrow and an ADMIN again after that (through a group the admins keep, which is what makes carol's own groups count): only then does night-shift give erin anything again.
    let leads = lab.app.post("/api/access/share-groups", Some(&lab.admin_token), json!({"name": "leads", "members": [carol.id]})).await;
    let r = lab.app.post(&shares, Some(&alice.token), json!({"group_id": leads.json["created_id"], "permission_type": "admin"})).await;
    assert_eq!(r.status.as_u16(), 201, "{} {}", leads.text, r.text);
    let tomorrow = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let r = lab.app.patch(&format!("/tunnels/share/{nas}/{}", carol.id), Some(&alice.token), json!({"permission_type": "view", "allowed_target_username_ids": [], "expires_at": tomorrow})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    let (code, said, err) = share(&hers, &["rm", "nas", "erin", "--yes"]);
    for part in ["erin is in group:night-shift as well. Without settings of their own they are out for now, and get into nas again from ", " on, view, can't sign in → view, pi (in group:night-shift, which carol made)", "add --back-to-group."] {
        assert!(code == 2 && said.is_empty() && flat(&err).contains(part), "{part}: {code} {said} {err}");
    }
    assert_eq!(has(&lab, &alice, nas, "erin").await, "view");
    let (code, said, err) = share(&hers, &["rm", "nas", "erin", "--back-to-group"]);
    assert!(code == 0 && flat(&said).contains("erin can't use nas any more") && flat(&err).contains(" on erin gets into nas again, through group:night-shift: view, pi"), "{code} {said} {err}");
    assert_eq!(has(&lab, &alice, nas, "erin").await, "");
}

/// 終端機上：從選單選的一定問一次，預設是不要；要留下的 token 當場勾，按 Esc 回到上一張選單；群組還讓人進得來時，打完整了也要先答應。
/// On a terminal: what was picked from a menu is asked about once, "no" being the default; the tokens to keep are ticked on the
/// spot, and Esc goes back to the menu before; and where a group still lets them in, that is agreed to first even when all was typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_taken_back_is_told_first() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, frank, grace) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("frank").await, lab.user("grace").await);
    let (nas, _spare) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "spare").await);
    let pi = account(&lab, &alice, nas, "pi").await;
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give(&lab, &alice, nas, &dave, "view", json!({"allowed_target_username_ids": [pi]})).await;
    give_group(&lab, &alice, "ops", &[&bob, &frank], nas, "edit").await;
    give_group(&lab, &carol, "carol-team", &[&grace], nas, "view").await;
    for name in ["deploy-bot", "nightly"] {
        tunnel_token(&lab, &carol, nas, name, "pi").await;
    }
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let h = home.path();

    // 都沒打：沒分享給任何人的選不得，只經由群組的也是；問的時候按 Enter 就是不要。/ Nothing typed: a tunnel shared with nobody can't be picked, nor can one who has it only through a group; Enter at the question is a no.
    let mut t = Run::on(&telepy(h, &["share", "rm"], &[]));
    t.answer("shared with nobody", "nas\r");
    t.answer("only through group:ops", "dave\r");
    t.answer("Stop sharing nas with dave? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("→ telepy share rm nas dave") && said.ends_with("Nothing was changed."), "{code}: {said}");
    assert_eq!(has(&lab, &alice, nas, "dave").await, "view pi");

    // 全部打出來、只動到對方：不問。/ All of it typed, and only they change: nothing is asked.
    let (code, said) = Run::on(&telepy(h, &["share", "rm", "nas", "dave"], &[])).end();
    assert!(code == 0 && !said.contains("[y/N]") && said.contains("can't use nas any more") && has(&lab, &alice, nas, "dave").await.is_empty(), "{code}: {said}");

    // 對方建了 token：先勾要留下的，再照那樣問一次；問題裡不必再說怎麼寫。/ They made tokens: the ones to keep are ticked first, then it is asked about once, going by that; the question needn't say how to write it.
    let mut t = Run::on(&telepy(h, &["share", "rm", "nas"], &[]));
    t.answer("stop sharing it with whom?", "carol\r");
    t.answer("which of their tokens to keep?", "\u{1b}");
    t.then("stop sharing it with whom?", "carol\r");
    t.then("[ ] deploy-bot  stops working unless ticked", " \r");
    t.then("Stop sharing nas with carol? [y/N]", "y\r");
    let (code, said) = t.end();
    for part in ["→ telepy share rm nas carol --keep-token deploy-bot", "grace: view, can't sign in → no access", "token nightly: stops working (carol made it)", "Kept, and yours from now on: token deploy-bot"] {
        assert!(code == 0 && said.contains(part) && !said.contains("to keep it:") && !said.contains("token deploy-bot: stops"), "{part}: {code}: {said}");
    }
    assert_eq!((has(&lab, &alice, nas, "carol").await.as_str(), live_tokens(&lab, &alice, nas).await), ("", vec!["deploy-bot alice".to_string()]));

    // 群組還讓人進得來：打完整了也先說、先問。/ A group still lets them in: told and asked first, although all of it was typed.
    let mut t = Run::on(&telepy(h, &["share", "rm", "nas", "bob"], &[]));
    t.answer("Let bob have what the group gives? [y/N]", "y\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains("Or stop sharing nas with the whole group: telepy share rm nas group:ops") && said.contains("bob still gets into nas, through group:ops: edit, can't sign in"), "{code}: {said}");
    assert_eq!((has(&lab, &alice, nas, "bob").await.as_str(), has(&lab, &alice, nas, "group:ops").await.as_str()), ("", "edit"));

    // 寫了群組就等於寫了裡面的人：不問。/ Naming the group names the people in it: nothing is asked.
    let (code, said) = Run::on(&telepy(h, &["share", "rm", "nas", "group:ops"], &[])).end();
    assert!(code == 0 && !said.contains("[y/N]") && said.contains("2 people can't use it any more (bob, frank)"), "{code}: {said}");
    // carol 給自己的群組的還在，暫停著（不再是管理者了）；那也收回，就沒有人了。/ What carol gave a group of their own is still there, paused (carol is no ADMIN any more); with that taken back too, nobody is left.
    let mut t = Run::on(&telepy(h, &["share", "rm", "nas"], &[]));
    t.answer("view, can't sign in; paused", "carol-team\r");
    t.answer("Stop sharing nas with group:carol-team? [y/N]", "y\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains("Only carol can share it with that group again"), "{code}: {said}");
    let (code, said) = Run::on(&telepy(h, &["share", "rm", "nas"], &[])).end();
    assert!(code == 1 && said.contains("nas isn't shared with anybody, so there is nothing to take back."), "{code}: {said}");
}

/// 對方建的 token 會失效時才要勾。群組還讓對方當「管理」的話照用：沒有可勾的，寫了要留下就說沒有作用。勾過就等於選過：沒有別人跟著變也
/// 問一次；問的時候別人改了別的、名單再讀一次，等於選了什麼的那一行還是只印一次，說過而沒變的也不再問。
/// Tokens are ticked only when they would stop working. While a group still makes their maker an ADMIN they go on working: there is
/// nothing to tick, and naming one to keep is told to have done nothing. What was ticked counts as picked, and is asked about even when
/// nobody else changes. When somebody changes something else meanwhile and the lists are read again, the line it all amounts to is
/// still printed once, and what was said and still holds isn't asked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tokens_are_ticked_only_when_they_would_end() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, carol) = (lab.user("alice").await, lab.user("carol").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let pi = account(&lab, &alice, nas, "pi").await;
    let own = || give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]}));
    own().await;
    let leads = give_group(&lab, &alice, "leads", &[&carol], nas, "admin").await;
    tunnel_token(&lab, &carol, nas, "ci", "pi").await;
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let h = home.path();

    let mut t = Run::on(&telepy(h, &["share", "rm", "nas", "carol"], &[]));
    t.answer("Let carol have what the group gives? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && !said.contains("which of their tokens to keep?") && has(&lab, &alice, nas, "carol").await == "admin pi", "{code}: {said}");
    let (code, _, err) = run(&mut telepy(h, &["share", "rm", "nas", "carol", "--keep-token", "ci", "--back-to-group"], &[]));
    assert!(code == 0 && flat(&err).contains("carol is still an ADMIN, and their tokens work as long as that lasts: --keep-token did nothing.") && !err.contains("yours from now on"), "{code}: {err}");
    assert_eq!((has(&lab, &alice, nas, "carol").await.as_str(), live_tokens(&lab, &alice, nas).await), ("", vec!["ci carol".to_string()]));

    // 再給一份自己的，群組拿掉：這時候 token 會失效。/ With settings of their own again and the group gone, the token would end.
    own().await;
    let r = lab.app.delete(&format!("/api/user/groups/{leads}"), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let mut t = Run::on(&telepy(h, &["share", "rm", "nas", "carol"], &[]));
    t.answer("[ ] ci  stops working unless ticked", " \r");
    t.answer("Stop sharing nas with carol? [y/N]", "");
    account(&lab, &alice, nas, "root").await;
    t.0.press("y\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.matches("→ telepy share rm nas carol --keep-token ci").count() == 1 && said.matches("[y/N]").count() == 1 && said.contains("Kept, and yours from now on: token ci"), "{code}: {said}");
    assert_eq!((has(&lab, &alice, nas, "carol").await.as_str(), live_tokens(&lab, &alice, nas).await), ("", vec!["ci alice".to_string()]));
}

/// 一台真的裝置（帳號 pi、root），alice 和 bob 各自的 CLI，和 bob 電腦上的那把金鑰。伺服器自己會做的兩件事也在跑：放上和拿掉金鑰、期限到了就收。
/// A real device (accounts pi and root), a CLI for alice and one for bob, and the key on bob's computer. The two things a real server does by itself run as well: putting keys on and taking them off, and ending what has run out.
struct Door {
    lab: Lab,
    alice: LabUser,
    bob: LabUser,
    nas: Machine,
    dev: Device,
    /// 帳號 root 的編號。/ The number of the account root.
    root: i64,
    owner: tempfile::TempDir,
    guest: tempfile::TempDir,
}

impl Door {
    /// None = 這台電腦跑不了真的 ssh。/ None = this computer can't run the real ssh.
    async fn start() -> Option<Door> {
        let lab = Lab::start().await?;
        if sftp_server_bin().is_none() {
            eprintln!("skipping: no sftp-server");
            return None;
        }
        tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
        tokio::spawn(telepy_server::api::sharing::run_expiry(lab.app.state.clone()));
        let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
        let nas = lab.machine_with("nas", &[("pi", &[&lab.service]), ("root", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
        let dev = lab.device(&alice, "nas", &nas).await;
        nas.account_home("pi");
        nas.account_home("root");
        lab.username(&alice, &dev, "pi").await;
        let root = lab.username(&alice, &dev, "root").await;
        let base = lab.ws_base().await.replace("ws://", "http://");
        let (owner, guest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (home, secret) in [(&owner, api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await), (&guest, api_token(&lab, &bob, &["tunnels:read", "ssh:exec"]).await)] {
            let (code, _, said) = run(&mut telepy(home.path(), &["login", &base, "--token", &secret], &[]));
            assert_eq!(code, 0, "{said}");
        }
        let door = Door { lab, alice, bob, nas, dev, root, owner, guest };
        std::fs::create_dir_all(door.key().parent().unwrap()).unwrap();
        std::fs::copy(&door.bob.key.path, door.key()).unwrap();
        std::fs::write(door.key().with_extension("pub"), &door.bob.key.public).unwrap();
        Some(door)
    }

    fn key(&self) -> std::path::PathBuf {
        self.guest.path().join(".ssh/id_ed25519")
    }

    fn alices(&self, args: &[&str]) -> (i32, String, String) {
        run(&mut telepy(self.owner.path(), args, &[]))
    }

    /// bob 的電腦上的 telepy。/ telepy on bob's computer.
    fn bobs(&self, args: &[&str]) -> Command {
        telepy(self.guest.path(), args, &[("SSH_AUTH_SOCK", ""), ("TELEPY_SSH_KEEP", "0")])
    }

    fn ssh(&self, account: &str, command: &str) -> Command {
        let (device, key) = (format!("nas@{account}"), self.key());
        self.bobs(&["ssh", &device, "-i", key.to_str().unwrap(), "--via", "ssh", "--ssh-opt", "-o BatchMode=yes", "--", command])
    }

    /// bob 的金鑰在這個帳號上。/ bob's key is on this account.
    fn installed(&self, account: &str) -> bool {
        self.nas.authorized_keys(account).contains(&self.bob.key.bare())
    }

    /// bob 用自己的金鑰進得去：先放上去，再真的登入。/ bob gets in with his own key: it is put on, then he signs in for real.
    fn lets_in(&self, account: &str) {
        let (code, out, said) = run(&mut self.bobs(&["keys", "check", &format!("nas@{account}"), "--yes"]));
        assert!(code == 0 && self.installed(account), "{account}: {out}{said}");
        let (code, out, said) = run(&mut self.ssh(account, "echo in-$USER"));
        assert!(code == 0 && out.contains(&format!("in-{account}")), "{account}: {code} {out}{said}");
    }

    /// 進不去：連裝置都沒登入到。/ No way in: not even a sign-in on the device.
    fn keeps_out(&self, account: &str) {
        let signed_in = || self.nas.logins().iter().filter(|l| l.user == account && l.bare == self.bob.key.bare()).count();
        let before = signed_in();
        let (code, _, said) = run(&mut self.ssh(account, "true"));
        assert!(code != 0 && signed_in() == before, "{account}: {code} {said}");
    }

    /// 開著的一條：裝置說 up 之後一直開著。/ One that is open: the device has said "up", and it stays.
    fn stay(&self, account: &str) -> std::process::Child {
        let mut child = self.ssh(account, "echo up; sleep 60").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
        let mut said = String::new();
        tokio::task::block_in_place(|| std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut said)).unwrap();
        assert_eq!(said.trim(), "up");
        child
    }

    /// 門關上了：開著的斷掉，金鑰拿掉，進不去了。/ The door is shut: what is open ends, the key comes off, there is no way in.
    async fn is_shut(&self, account: &str, mut opened: std::process::Child) {
        wait::until("the open connection to end", wait::LIMIT, || opened.try_wait().unwrap().is_some()).await;
        wait::until("the key to come off", wait::LIMIT, || !self.installed(account)).await;
        self.keeps_out(account);
    }
}

/// 從頭到尾，對真的裝置與真的 ssh：分享了一個帳號，對方用自己的金鑰進得了那一個、進不了別的；帳號收走，開著的連線就斷，金鑰從
/// 裝置上拿掉；取消自己的那一份而群組還給，連線和金鑰都留著；期限一到，不必誰動手也收乾淨。
/// All the way, against a real device and the real ssh: with one account shared, the other person gets in to that one with
/// a key of their own and to no other; with the account taken away the open connection ends and the key comes off the
/// device; with their own share taken back while a group still gives, both stay; and once the end has come it is all
/// gone without anybody doing anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn somebody_a_tunnel_is_shared_with_gets_in_until_it_is_taken_back() {
    let Some(door) = Door::start().await else { return };
    let (lab, alice, bob, nas) = (&door.lab, &door.alice, &door.bob, door.dev.tunnel_id);
    let (code, _, said) = door.alices(&["share", "add", "nas", "bob", "--account", "pi"]);
    assert_eq!((code, has(lab, alice, nas, "bob").await), (0, "view pi".to_string()), "{said}");
    door.lets_in("pi");
    door.keeps_out("root");

    // 帳號收走：開著的斷掉，金鑰拿掉，進不去了。/ The account taken away: what is open ends, the key comes off, there is no way in.
    let opened = door.stay("pi");
    let (code, _, said) = door.alices(&["share", "edit", "nas", "bob", "--no-accounts"]);
    assert_eq!((code, has(lab, alice, nas, "bob").await), (0, "view".to_string()), "{said}");
    door.is_shut("pi", opened).await;

    // 自己的取消，群組還給一樣的帳號：腳本要寫明才做；連線和金鑰都不受影響。/ Their own taken back while a group gives the same account: a script has to say so; the connection and the key are left alone.
    let r = lab.app.post("/api/user/groups", Some(&alice.token), json!({"name": "night-shift", "members": [bob.id]})).await;
    assert!(r.json["created_id"].is_i64(), "{}", r.text);
    for args in [&["share", "edit", "nas", "bob", "--permission", "edit", "--account", "pi"][..], &["share", "add", "nas", "group:night-shift", "--account", "pi"]] {
        let (code, _, said) = door.alices(args);
        assert_eq!(code, 0, "{args:?}: {said}");
    }
    door.lets_in("pi");
    let mut opened = door.stay("pi");
    let (code, _, said) = door.alices(&["share", "rm", "nas", "bob", "--yes"]);
    assert_eq!((code, has(lab, alice, nas, "bob").await), (2, "edit pi".to_string()), "{said}");
    let (code, out, said) = door.alices(&["share", "rm", "nas", "bob", "--back-to-group"]);
    assert_eq!((code, has(lab, alice, nas, "bob").await), (0, String::new()), "{said}");
    assert!(out.contains("bob still gets into nas, through group:night-shift: view, pi"), "{out}{said}");
    let (code, out, said) = run(&mut door.ssh("pi", "echo again-$USER"));
    assert!(code == 0 && out.contains("again-pi") && door.installed("pi"), "{code} {out}{said}");
    assert!(opened.try_wait().unwrap().is_none(), "what was open goes on");

    // 期限到了：自己收乾淨。/ The end comes: it all goes by itself.
    let soon = (chrono::Utc::now() + chrono::Duration::seconds(4)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (code, _, said) = door.alices(&["share", "edit", "nas", "group:night-shift", "--until", &soon]);
    assert_eq!(code, 0, "{said}");
    door.is_shut("pi", opened).await;
    assert_eq!(has(lab, alice, nas, "group:night-shift").await, "", "nothing is left of it");
}

/// 申請和群組，也走到真的 ssh：核准了 root 就進得去，之前不行；婉拒的什麼都沒給。放進群組的人進得來；把人拿掉、或刪掉整個群組，
/// 開著的連線就斷，金鑰從裝置上拿掉。
/// Requests and groups, all the way to the real ssh: with root approved they get in, and not before; what is declined gives
/// nothing. Somebody put into a group gets in; taken out of it, or with the group deleted, what is open ends and the key comes off the device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_and_a_group_let_somebody_in_and_out_again() {
    let Some(door) = Door::start().await else { return };
    let (lab, alice, bob, nas) = (&door.lab, &door.alice, &door.bob, door.dev.tunnel_id);
    let share = |args: &[&str]| {
        let (code, out, said) = door.alices(&[&["share"], args].concat());
        assert_eq!(code, 0, "{args:?}: {out}{said}");
    };
    share(&["add", "nas", "bob", "--account", "pi"]);
    door.keeps_out("root");
    let wants = ask(lab, bob, nas, json!({"account_ids": [door.root], "duration_secs": 7200, "reason": "swap a disk"})).await;
    share(&["approve", &wants.to_string(), "--for", "15m", "--yes"]);
    assert_eq!(has(lab, alice, nas, "bob").await, "view pi,root");
    door.lets_in("root");
    let wants = ask(lab, bob, nas, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;
    share(&["decline", &wants.to_string()]);
    assert_eq!(has(lab, alice, nas, "bob").await, "view pi,root");
    let opened = door.stay("root");
    share(&["rm", "nas", "bob"]);
    door.is_shut("root", opened).await;

    share(&["group", "add", "ops", "bob"]);
    share(&["add", "nas", "group:ops", "--account", "pi"]);
    for shuts in [&["group", "edit", "ops", "--remove", "bob", "--yes"][..], &["group", "rm", "ops", "--yes"]] {
        door.lets_in("pi");
        let opened = door.stay("pi");
        share(shuts);
        door.is_shut("pi", opened).await;
        if shuts.contains(&"edit") {
            share(&["group", "edit", "ops", "--add", "bob", "--yes"]);
        }
    }
}

/// 別人的申請，在腳本裡：清單、核准、婉拒。只寫編號的核准要先答應；每一種不能回答的都說為什麼，什麼都沒改。
/// What others ask for, in a script: the list, approving, declining. A number alone has to be agreed to; whatever can't be answered says why, and nothing is changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_answers_requests() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await);
    let (nas, web, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "web").await, tunnel(&lab, &alice, "locked").await);
    let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "view", json!({"allowed_target_username_ids": [pi]})).await;
    for (on, who) in [(nas, &carol), (web, &bob), (locked, &bob)] {
        give(&lab, &alice, on, who, "view", json!({})).await;
    }
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    // 原因是別人的字：控制碼進不了終端機，也不會自己佔一行。/ The reason is somebody else's text: its control codes don't reach the terminal, and it gets no line of its own.
    let account = ask(&lab, &bob, nas, json!({"account_ids": [root], "duration_secs": 7200, "reason": "swap\u{1b}[31m a disk\n✓ Approved"})).await;
    let level = ask(&lab, &carol, nas, json!({"permission": "edit", "duration_secs": 86_400, "reason": ""})).await;
    let admin = ask(&lab, &bob, web, json!({"permission": "admin", "duration_secs": 3600, "reason": "on call"})).await;
    let first = ask(&lab, &bob, locked, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;

    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let share = |args: &[&str]| run(&mut telepy(home.path(), &[&["share"], args].concat(), &by_token(&base, &token)));

    // `share ls` 說有幾個在等、怎麼看。/ `share ls` says how many wait, and how to see them.
    assert!(share(&["ls", "nas"]).2.contains("2 access requests waiting for you: telepy share requests nas\n"));
    assert!(share(&["ls"]).2.contains("4 access requests waiting for you: telepy share requests\n"));
    assert_eq!(share(&["ls", "--json"]).2, "", "a program is told nothing else");
    // 清單：先來的在前面，一列一個。/ The list: the oldest first, one row each.
    let (code, out, err) = share(&["requests"]);
    let rows: Vec<String> = out.lines().map(flat).collect();
    assert_eq!((code, err.as_str(), rows[0].as_str()), (0, "", "ID TUNNEL WHO PERMISSION ACCOUNTS FOR ASKED REASON"));
    assert!(rows[1].starts_with(&format!("{account} nas bob - root 2h 20")) && rows[1].ends_with("Z swap[31m a disk ✓ Approved"), "{out:?}");
    assert!(rows[2].starts_with(&format!("{level} nas carol edit - 1d 20")) && rows[2].ends_with("Z -") && rows.len() == 5, "{out}");
    let (code, out, _) = share(&["requests", "nas", "--json"]);
    let list: Value = serde_json::from_str(&out).unwrap();
    let ids: Vec<(i64, &str, &str)> = list.as_array().unwrap().iter().map(|r| (r["id"].as_i64().unwrap(), r["tunnel"].as_str().unwrap(), r["requester"]["username"].as_str().unwrap())).collect();
    assert_eq!((code, ids), (0, vec![(account, "nas", "bob"), (level, "nas", "carol")]));
    // 只能看通道的登入：知道有幾個在等，其他的不知道，也說為什麼。/ A sign-in that may only read tunnels: how many wait is known, the rest isn't, and it says why.
    let reads = api_token(&lab, &alice, &["tunnels:read"]).await;
    let (code, out, err) = run(&mut telepy(home.path(), &["share", "requests", "nas"], &by_token(&base, &reads)));
    assert_eq!((code, out.lines().skip(1).map(flat).collect::<Vec<_>>()), (0, vec!["? nas ? ? ? ? ? ?".to_string(); 2]), "{err}");
    assert!(flat(&err).starts_with("Shown without who asks, and for what. The API token from TELEPY_TOKEN was not given tunnels:share."), "{err}");

    // 不是我管的：說由誰決定；連通道都沒分享給我的，跟沒有這個編號一樣。/ One that isn't mine to answer: who decides. On a tunnel that isn't even shared with me it is as if there were no such number.
    let hers = api_token(&lab, &carol, &["tunnels:read", "tunnels:share"]).await;
    for (id, exits, says) in [
        (account, 4, format!("Request {account} isn't yours to answer: only the tunnel's owner, or an ADMIN on it, decides.")),
        (admin, 1, format!("There is no request {admin} for you to answer. What waits for you: telepy share requests")),
    ] {
        let (code, _, err) = run(&mut telepy(home.path(), &["share", "decline", &id.to_string()], &by_token(&base, &hers)));
        assert_eq!((code, flat(&err)), (exits, format!("telepy: {says}")));
    }

    // (打的, 結束碼, 標準輸出開頭, 標準錯誤裡要有的, 之後 (通道, 誰) 有什麼) / (what is typed, the exit code, how stdout begins, what stderr must have, what (tunnel, who) has after)
    let (n_account, n_level, n_admin, n_first) = (account.to_string(), level.to_string(), admin.to_string(), first.to_string());
    let link = format!("only in the web app. https://127.0.0.1/tunnels/{locked}?tab=access");
    let by_now = |id: &str| format!("You approved request {id} already (just now).");
    let cases: [(&[&str], i32, &str, &[&str], (i64, &str), &str); 12] = [
        (&["approve"], 2, "", &["required arguments were not provided: <NUMBER>"], (nas, "bob"), "view pi"),
        (
            &["approve", &n_account],
            2,
            "",
            &["bob can sign in to nas as root, for 2 hours: it ends by itself at ", " Why they ask: “swap[31m a disk ✓ Approved” ", "Nothing was done: this has to be agreed to. To do it without being asked, add --yes."],
            (nas, "bob"),
            "view pi",
        ),
        (&["approve", &n_account, "--for", "5m", "--yes"], 2, "", &["An approval lasts from 15 minutes to 7 days: --for 15m up to --for 7d."], (nas, "bob"), "view pi"),
        (&["approve", &format!("#{account}"), "--for", "1h", "--yes"], 0, "bob can sign in to nas as root, until ", &[], (nas, "bob"), "view pi,root"),
        (&["approve", &n_account, "--yes"], 1, "", &[&by_now(&n_account)], (nas, "bob"), "view pi,root"),
        (&["decline", &n_level], 0, "Declined: carol wants edit on nas, for 1 day", &["They see the answer in the web app, and can ask again."], (nas, "carol"), "view"),
        (&["approve", &n_level, "--yes"], 1, "", &[&format!("You declined request {level} already (just now).")], (nas, "carol"), "view"),
        (&["approve", "999", "--yes"], 1, "", &["There is no request 999 for you to answer. What waits for you: telepy share requests"], (nas, "carol"), "view"),
        // 給更多之前要先確認是你的通道：核准只能在網頁上；婉拒誰都沒有變多，照做。/ A tunnel that confirms it's you before anybody gets more: approving works only on the web; declining gives nobody anything and is done.
        (&["approve", &n_first, "--yes"], 4, "", &[&link], (locked, "bob"), "view"),
        (&["decline", &n_first], 0, "Declined: bob wants edit on locked, for 1 hour", &["can ask again"], (locked, "bob"), "view"),
        // 一次說完的 JSON：沒答應的也有清單和要加的旗標。/ JSON says it in one piece, the list and the flag to add included when nobody agreed.
        (&["approve", &n_admin, "--json"], 2, "{", &["Then it goes back to: view, can't sign in."], (web, "bob"), "view"),
        (&["requests", "nope"], 1, "", &["No tunnel called 'nope'"], (web, "bob"), "view"),
    ];
    for (args, exits, out_starts, err_has, (on, who), after) in cases {
        let (code, out, err) = share(args);
        assert_eq!(code, exits, "{args:?}: {out} {err}");
        assert!(if out_starts.is_empty() { out.is_empty() } else { out.starts_with(out_starts) }, "{args:?}: {out}");
        for part in err_has {
            assert!(flat(&err).contains(part), "{args:?}: {part}: {err}");
        }
        assert_eq!(has(&lab, &alice, on, who).await, after, "{args:?}");
    }
    let (_, out, _) = share(&["approve", &n_admin, "--json"]);
    let asked: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((&asked["done"], &asked["needs"], &asked["changes"][0]["after"]["permission_type"]), (&json!(false), &json!("--yes"), &json!("admin")), "{out}");
    let (code, out, err) = share(&["approve", &n_admin, "--json", "--yes"]);
    let done: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out} {err}"));
    assert_eq!((code, &done["done"], &done["request"]["status"], &done["request"]["decided_by"], &done["request"]["tunnel"]), (0, &json!(true), &json!("approved"), &json!("alice"), &json!("web")), "{out}");
    assert_eq!(has(&lab, &alice, web, "bob").await, "admin");
    // 都回答完了：一列都沒有，說一聲。/ All answered: not a row, and one line that says so.
    assert_eq!(share(&["requests"]), (0, String::new(), "No access requests wait for you.\n".into()));
    // 帳號停用了的：婉拒了就好，對方看不到回答、也不能再申請，不說那一句。/ From an account that is disabled: declined, and without the sentence about seeing the answer and asking again, which they can't.
    let third = tunnel(&lab, &alice, "third").await;
    give(&lab, &alice, third, &carol, "view", json!({})).await;
    let off = ask(&lab, &carol, third, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;
    let enabled = |on: i64| sqlx::query("UPDATE auth_user SET is_active = ? WHERE id = ?").bind(on).bind(carol.id).execute(&lab.app.state.db.write);
    enabled(0).await.unwrap();
    assert_eq!(share(&["decline", &off.to_string()]), (0, "Declined: carol (disabled) wants edit on third, for 1 hour\n".into(), String::new()));
    enabled(1).await.unwrap();
    // 對方自己撤回的：說是誰。/ Withdrawn by whoever asked: it says by whom.
    let again = ask(&lab, &carol, nas, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;
    assert_eq!(lab.app.delete(&format!("/api/reverse/access-requests/{again}"), Some(&carol.token)).await.status.as_u16(), 204);
    let (code, _, err) = share(&["decline", &again.to_string()]);
    assert!(code == 1 && flat(&err).contains(&format!("carol withdrew request {again} (just now).")), "{code}: {err}");
}

/// 在終端機上：沒寫編號就從清單選，設定頁只問多久，它的 Enter 就是答應；只寫編號的先說清楚再問一次。頁面開著的時候有人先回答了、
/// 或會怎樣變了，都不會照舊的做。
/// On a terminal: without a number it is picked from the list, the page asks only for how long and its Enter is the yes; a number alone is told in full and asked about once. When somebody answers first while the page is open, or what it comes to changes, it isn't done by what was said before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_are_answered_on_a_terminal() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("erin").await);
    let (nas, locked) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "locked").await);
    let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    let team = give_group(&lab, &bob, "bob-team", &[&erin], nas, "view").await;
    let r = lab.app.patch(&format!("/tunnels/share/{nas}/{}", bob.id), Some(&alice.token), json!({"permission_type": "view"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    give(&lab, &alice, nas, &carol, "admin", json!({})).await;
    give(&lab, &alice, locked, &bob, "view", json!({})).await;
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, locked, true).await.unwrap();
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    let h = home.path();
    let wants_root = json!({"account_ids": [root], "duration_secs": 7200, "reason": "swap a disk"});
    let wants_admin = json!({"permission": "admin", "duration_secs": 7200, "reason": ""});

    let (code, said) = Run::on(&telepy(h, &["share", "approve"], &[])).end();
    assert!(code == 1 && said.contains("No access requests wait for you."), "{code}: {said}");
    let id = ask(&lab, &bob, nas, wants_root.clone()).await;
    let first = ask(&lab, &bob, locked, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;
    let (code, said) = Run::on(&telepy(h, &["share", "requests"], &[])).end();
    let answer = format!("Answer one: `telepy share approve {id}` or `telepy share decline {id}`");
    assert!(code == 0 && said.starts_with(&format!("{id} bob wants to sign in to nas as root, for 2 hours just now “swap a disk” {first} bob wants edit on locked")) && said.ends_with(&answer), "{code}: {said}");
    // 有一條通道的讀不到：其他的照樣列、照樣選；沒列出來的是哪一條，先說。寫了編號的不必說。
    // On one tunnel they can't be read: the others are listed and picked all the same, and it says first which one is missing. With a number written it goes without saying.
    let secs = |v: &'static str| sqlx::query("UPDATE telepy_access_request SET duration_secs = ? WHERE id = ?").bind(v).bind(first).execute(&lab.app.state.db.write);
    secs("unreadable").await.unwrap();
    let missing = "Telepy didn't answer for locked, so what is asked for there isn't shown. Try again in a moment.";
    let (code, said) = Run::on(&telepy(h, &["share", "requests"], &[])).end();
    assert!(code == 0 && said.contains("“swap a disk” locked: 1 access request Answer one:") && said.ends_with(missing), "{code}: {said}");
    for which in ["approve", "decline"] {
        let mut t = Run::on(&telepy(h, &["share", which], &[]));
        t.answer(&format!("{which} which request?"), "\u{1b}");
        let (code, said) = t.end();
        assert!(code == 130 && said.contains(missing), "{code}: {said}");
    }
    let mut t = Run::on(&telepy(h, &["share", "approve", &id.to_string()], &[]));
    t.answer("Approve it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && !said.contains(missing), "{code}: {said}");
    secs("3600").await.unwrap();

    // 選單 → 設定頁：Esc 回清單，再一次就離開。/ The menu, then the page: Esc goes back to the list, and once more leaves.
    let mut t = Run::on(&telepy(h, &["share", "approve"], &[]));
    t.answer("approve it in the web app", &format!("{id}\r"));
    t.then("What they asked for.", "\u{1b}");
    t.then("approve which request?", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "bob").await.as_str()), (130, "view pi"));
    // 改成一小時：進了指令，Enter 之後不再問。/ An hour instead: it goes into the command, and after Enter nothing is asked.
    let mut t = Run::on(&telepy(h, &["share", "approve"], &[]));
    t.answer("approve which request?", "bob\r");
    t.then("for 2 hours from when you press Enter", "\u{1b}[C");
    t.then("for 1 hour from when you press Enter", "\r");
    let (code, said) = t.end();
    let done = said.rsplit_once(&format!("→ telepy share approve {id} --for 1h ")).map(|(_, after)| after);
    assert!(code == 0 && done.is_some_and(|done| done.starts_with("✓ bob can sign in to nas as root, until ") && !done.contains("[y/N]")), "{code}: {said}");
    assert_eq!(said.matches("→ telepy share approve").count(), 1, "the line to type is told once: {said}");
    assert_eq!(has(&lab, &alice, nas, "bob").await, "view pi,root");

    // 只寫編號的：說清楚、問一次，預設是不要；答應了就做，剛說過的不再說。/ A number alone: told in full and asked about once, "no" being the default; agreed to, it is done, and what was just said isn't said again.
    let id = ask(&lab, &bob, nas, wants_admin.clone()).await;
    let typed = ["share", "approve", &id.to_string()];
    let also = "- Also: erin: no access → view, can't sign in, until ";
    let mut t = Run::on(&telepy(h, &typed, &[]));
    t.answer("Approve it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.starts_with("bob can sign in to nas with every account, share it with others and delete it, for 2 hours: it ends by itself at ") && said.contains(also) && said.contains("- They gave no reason.") && said.ends_with("- Nothing was changed."), "{code}: {said}");
    // 編號和多久都寫了的：照樣先問；打的就是全部，沒有什麼要補印的。/ With the number and the length written: asked about just the same, and since that is all there is to type, no line is printed.
    let mut t = Run::on(&telepy(h, &[&typed[..], &["--for", "3h"]].concat(), &[]));
    t.answer("Approve it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.starts_with("bob can sign in to nas with every account") && said.contains("for 3 hours: it ends by itself at "), "{code}: {said}");
    // 選了又說了多久的：沒有設定頁，一樣先問。/ Picked, with how long already said: no page, and asked about just the same.
    let mut t = Run::on(&telepy(h, &["share", "approve", "--for", "4h"], &[]));
    t.answer("approve which request?", "bob\r");
    t.answer("Approve it? [y/N]", "n\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains(&format!("→ telepy share approve {id} --for 4h ")) && said.contains("for 4 hours: it ends by itself at "), "{code}: {said}");

    // 設定頁開著的時候，會跟著變的人不一樣了：按了 Enter 也不照舊的做，再說一次、再問。/ Who changes along becomes another matter while the page is open: its Enter doesn't do it by the old list, it is told and asked again.
    let mut t = Run::on(&telepy(h, &["share", "approve"], &[]));
    t.answer("approve which request?", "bob\r");
    t.answer("Also: erin: no access → view, can't sign in (in group:bob-team, which bob made)", "");
    let r = lab.app.delete(&format!("/api/user/groups/{team}"), Some(&bob.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    t.answer("Enter approve", "\r");
    t.answer("Approve it? [y/N]", "\r");
    let (code, said) = t.end();
    let asked = said.rsplit_once("Somebody changed this just now, so nothing was done yet. What it would do by now:").map(|(_, after)| after);
    assert!(code == 1 && asked.is_some_and(|asked| !asked.contains("erin")) && has(&lab, &alice, nas, "bob").await == "view pi,root", "{code}: {said}");
    // 有人先回答了：說是誰、怎麼回答的。/ Somebody was first: who, and what they said.
    let mut t = Run::on(&telepy(h, &["share", "approve"], &[]));
    t.answer("approve which request?", "bob\r");
    t.answer("Enter approve", "");
    let r = lab.app.post(&format!("/api/reverse/access-requests/{id}/deny"), Some(&carol.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    t.answer("Enter approve", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.ends_with(&format!("carol declined request {id} already (just now).")) && has(&lab, &alice, nas, "bob").await == "view pi,root", "{code}: {said}");

    // 整份分享比選的那麼久先到期：選到那一個才說。選單開著的時候變成要先確認的：不出設定頁，直接說只能在網頁上。視窗放不下整份的：Enter 之後列出來再問。
    // The whole share ends before the length chosen: told with that length only. A tunnel that asks for a confirmation only since the menu is open: no page, and it says that this works on the web. A window too low for all of it: after the Enter it is listed and asked about.
    let web = tunnel(&lab, &alice, "web").await;
    let ends = (chrono::Utc::now() + chrono::Duration::hours(5)).to_rfc3339();
    give(&lab, &alice, web, &erin, "view", json!({"expires_at": ends})).await;
    sqlx::query("UPDATE auth_user SET email = username || '@example.com'").execute(&lab.app.state.db.write).await.unwrap();
    let hers = ask(&lab, &erin, web, json!({"permission": "edit", "duration_secs": 7200, "reason": "a word ".repeat(60)})).await;
    let mut t = Run::on(&telepy(h, &["share", "approve"], &[]));
    t.answer("approve which request?", "erin\r");
    t.answer("when you press Enter", "\u{1b}[D");
    t.then("That is when all of their access to web ends, which is sooner than 7 days.", "\u{1b}");
    t.then("approve which request?", "");
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, web, true).await.unwrap();
    t.answer("approve which request?", "erin\r");
    let (code, said) = t.end();
    assert!(code == 4 && said.ends_with(&format!("only in the web app. https://127.0.0.1/tunnels/{web}?tab=access")), "{code}: {said}");
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, web, false).await.unwrap();
    let mut t = Run::in_rows(&telepy(h, &["share", "approve"], &[]), 6);
    t.answer("approve which request?", "erin\r");
    t.answer("Enter approve", "\r");
    t.answer("Approve it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("The window was too small to show all of this, so nothing was done yet: - erin (erin@example.com) can see web") && has(&lab, &alice, web, "erin").await == "view  until", "{code}: {said}");
    // 自己的申請：分享歸我管了也不能自己回答；只剩這種的話，沒有清單，說是為什麼。/ A request of one's own isn't answered by oneself, also when the sharing is theirs to manage by now; with only such ones there is no list, and it says why.
    let r = lab.app.post(&format!("/api/reverse/access-requests/{hers}/deny"), Some(&alice.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let own = ask(&lab, &erin, web, json!({"permission": "edit", "duration_secs": 3600, "reason": ""})).await;
    let r = lab.app.patch(&format!("/tunnels/share/{web}/{}", erin.id), Some(&alice.token), json!({"permission_type": "admin"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let erins = signed_in(&lab, &erin, &["--scope", "tunnels:read tunnels:share"], Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    for (which, what) in [("approve", "approved"), ("decline", "answered")] {
        let (code, said) = Run::on(&telepy(erins.path(), &["share", which], &[])).end();
        assert!(code == 1 && said.ends_with(&format!("None of the requests that wait can be {what} here: {own} erin wants edit on web, for 1 hour your own request: somebody else has to answer it")), "{code}: {said}");
    }

    // 婉拒：選了就做，不問；要先確認的通道也可以。/ Declining: picked and done, nothing is asked; a tunnel that confirms it's you first can be declined too.
    let mut t = Run::on(&telepy(h, &["share", "decline"], &[]));
    t.answer("decline which request?", "bob\r");
    let (code, said) = t.end();
    let done = said.rsplit_once(&format!("→ telepy share decline {first} ")).map(|(_, after)| after);
    assert_eq!((code, done), (0, Some("✓ Declined: bob wants edit on locked, for 1 hour They see the answer in the web app, and can ask again.")), "{said}");
    // 用 token 的什麼都不問。/ With a token nothing is asked.
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let (code, said) = Run::on(&telepy(h, &["--server", &base, "--token", &token, "share", "approve"], &[])).end();
    assert!(code == 2 && said.contains(&format!("Say which request: telepy --server {base} --token … share approve <number>")) && said.contains("With --token or TELEPY_TOKEN nothing is asked."), "{code}: {said}");
}

/// 腳本管自己的群組：建、列、加人、拿掉人、改名、刪除。會動到別人的存取時不停下來等：沒寫 `--yes` 就不做，印出誰會怎麼變，
/// 結束碼 2。有一個名字找不到就整個不做。要先確認的通道：加人只能在網頁上，拿掉人可以。
/// A script keeps its groups: making, listing, adding people, taking them out, renaming, deleting. Where that changes what
/// others can use it doesn't wait for an answer: without `--yes` nothing is done, who changes and how is listed, exit code 2.
/// When one name can't be found, none of it is done. On a tunnel that asks for a confirmation first, adding works only on the web and taking out works here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_keeps_groups() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, dave, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("dave").await, lab.user("erin").await);
    let base = lab.ws_base().await.replace("ws://", "http://");
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let home = tempfile::tempdir().unwrap();
    let go = |args: &[&str]| {
        let (code, said, err) = run(&mut telepy(home.path(), &[&["share"], args].concat(), &by_token(&base, &token)));
        (code, said, flat(&err))
    };
    let is = |got: (i32, String, String), code: i32, said: &str, err: &str| assert_eq!((got.0, flat(&got.1).as_str(), got.2.as_str()), (code, said, err));

    // 還沒有群組、也還沒有可以分享的通道：建得了空的，加不了人。/ No group yet, and no tunnel to share: an empty one can be made, and nobody can be added.
    is(go(&["group"]), 0, "", "You have no groups yet. Make one: telepy share group add <name> <username>");
    is(go(&["group", "add", "early", "dave"]), 4, "", "telepy: You can't add anybody to a group yet: that takes a tunnel you own, or one you are an ADMIN on.");
    is(go(&["group", "add", "early"]), 0, "Created the group early, with nobody in it yet", "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> group:early Add people: telepy share group edit early --add <username>");

    // 沒有這個權限的 token：說少了哪一個。連通道都不能讀的也一次說完，不會先說那一個、補好了再說這一個。
    // A token without the permission: it says which one is missing. One that can't even read the tunnels is told both at once, not that first and this the next time.
    for held in ["tunnels:read", "ssh:exec"] {
        let lacking = api_token(&lab, &alice, &[held]).await;
        for args in [&["group"][..], &["group", "ls", "--json"], &["group", "add", "late"], &["add", "nas", "dave", "--no-accounts"], &["approve", "1"]] {
            let (code, said, err) = run(&mut telepy(home.path(), &[&["share"], args].concat(), &by_token(&base, &lacking)));
            let says = "telepy: The API token from TELEPY_TOKEN was not given tunnels:share. Make one with tunnels:read and tunnels:share";
            assert!(code == 4 && said.is_empty() && flat(&err).starts_with(says), "{held} {args:?} {code}: {said} {err}");
        }
    }

    let (nas, web) = (tunnel(&lab, &alice, "nas").await, tunnel(&lab, &alice, "web").await);
    account(&lab, &alice, nas, "pi").await;
    account(&lab, &alice, web, "deploy").await;
    let (code, said, err) = go(&["group", "add", "ops", "dave", "Erin", "group:early", "alice", "nobody-like-this"]);
    assert!(code == 1 && said.is_empty() && ["No person called 'Erin'. Did you mean erin?", "'group:early'", "alice is yourself", "'nobody-like-this'"].iter().all(|part| err.contains(part)), "{code}: {err}");
    assert_eq!(my_groups(&lab, &alice).await, ["early"], "nothing was made");
    is(go(&["group", "add", "ops", "dave", "erin", "dave"]), 0, "Created the group ops: dave, erin", "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> group:ops");
    is(go(&["group", "add", " OPS "]), 1, "", "telepy: You already have a group called ops. To change who is in it: telepy share group edit ops");
    for args in [&["group", "add", " "][..], &["group", "edit", "ops", "--name", " "]] {
        is(go(args), 2, "", "telepy: A group needs a name.");
    }
    // 給程式的：建好的那一個，和刪掉之後誰變了。/ For programs: the one that was made, and who changed when it was deleted.
    let made: Value = serde_json::from_str(&go(&["group", "add", "third", "dave", "--json"]).1).unwrap();
    assert_eq!((&made["done"], &made["group"]["name"], &made["group"]["member_names"]), (&json!(true), &json!("third"), &json!(["dave"])));
    let gone: Value = serde_json::from_str(&go(&["group", "rm", "third", "--json"]).1).unwrap();
    assert_eq!((&gone["done"], &gone["changes"], &gone["tokens"]), (&json!(true), &json!([]), &json!([])));

    // 照它說的分享，裡面的人就都有了。/ Shared as it says, everybody in it has it.
    for args in [&["add", "nas", "group:ops", "--permission", "edit", "--account", "pi"][..], &["add", "web", "group:ops", "--permission", "admin", "--yes"]] {
        let (code, _, err) = go(args);
        assert_eq!(code, 0, "{err}");
    }
    assert_eq!((through(&lab, &alice, nas, &dave).await, through(&lab, &alice, web, &erin).await), ("edit pi".to_string(), "admin".to_string()));
    let table = go(&["group", "ls"]).1;
    assert_eq!(rows(&table), [["GROUP", "PEOPLE", "TUNNELS"], ["early", "-", "-"], ["ops", "dave,erin", "nas,web"]]);
    let (code, said, _) = go(&["group", "--json"]);
    let all: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, &all[1]["name"], &all[1]["shares"][0]["tunnel_name"]), (0, &json!("ops"), &json!("nas")));

    // 沒寫 `--yes`：列出來，什麼都沒做。對方建的 token 會跟著失效，也在裡面。/ Without `--yes` it is listed and nothing is done, with the token one of them made, which ends with it.
    tunnel_token(&lab, &erin, web, "deploy-bot", "deploy").await;
    let change = ["group", "edit", "ops", "--add", "bob", "--remove", "erin"];
    let list = "add bob nas: no access → edit, pi web: no access → admin, every account remove erin nas: edit, pi → no access web: admin, every account → no access token deploy-bot of web: stops working (erin made it)";
    let needs = "Nothing was done: this has to be agreed to. To do it without being asked, add --yes.";
    is(go(&change), 2, "", &format!("ops will change like this: {list} {needs}"));
    let (code, said, _) = go(&[&change[..], &["--json"]].concat());
    let answer: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, &answer["done"], &answer["needs"], answer["changes"].as_array().map(Vec::len)), (2, &json!(false), &json!("--yes"), Some(4)), "{said}");
    assert_eq!((my_groups(&lab, &alice).await, live_tokens(&lab, &alice, web).await), (vec!["early".to_string(), "ops dave,erin".into()], vec!["deploy-bot erin".to_string()]));
    is(go(&[&change[..], &["--yes"]].concat()), 0, "Added bob to ops, and took erin out", &format!("{list} nas is offline: the keys come off once it is back web is offline: the keys come off once it is back"));
    assert_eq!((through(&lab, &alice, nas, &bob).await, through(&lab, &alice, nas, &erin).await, live_tokens(&lab, &alice, web).await), ("edit pi".to_string(), String::new(), vec![]));
    // 重跑的腳本：本來就是這樣，不算錯。/ A script run once more: it is so already, and that is no error.
    is(go(&change), 0, "", "Nothing to change in ops. In ops already: bob Not in ops: erin");
    let (code, said, err) = go(&[&change[..], &["--json"]].concat());
    assert_eq!((code, serde_json::from_str::<Value>(&said).unwrap(), err.as_str()), (0, json!({"done": false, "changes": [], "tokens": []}), ""));
    is(go(&["group", "edit", "ops", "--add", "dave", "--remove", "dave"]), 2, "", "telepy: dave is written after both --add and --remove.");
    // 沒有通道分享給它的：誰的存取都不會變，直接做。/ One that nothing is shared with: nobody's access changes, so it is done at once.
    is(go(&["group", "edit", "early", "--add", "erin"]), 0, "Added erin to early", "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> group:early");

    is(go(&["group", "edit", "ops", "--name", "early"]), 1, "", "telepy: You already have a group called early. To change who is in it: telepy share group edit early");
    is(go(&["group", "edit", "ops", "--name", "on-call"]), 0, "Renamed ops to on-call", "Commands that say group:ops have to say group:on-call from now on.");
    // 本來就叫這個；只改大小寫的，不算撞到自己。/ It is called that already; a different case only is no clash with itself.
    is(go(&["group", "edit", "on-call", "--name", "on-call"]), 0, "", "It is called on-call already.");
    is(go(&["group", "edit", "on-call", "--name", "On-Call"]), 0, "Renamed on-call to On-Call", "Commands that say group:on-call have to say group:On-Call from now on.");
    let (code, said, err) = go(&["group", "edit", "On-Call", "--name", "on-call", "--json"]);
    let back: Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said} {err}"));
    assert_eq!((code, &back["done"], &back["group"]["name"]), (0, &json!(true), &json!("on-call")));
    is(go(&["group", "edit", "on-call"]), 2, "", "telepy: Say what to change: telepy share group edit on-call --add <username> (or --remove <username>, or --name <new name>) Your groups: telepy share group ls");

    // 要先確認的通道：給人更多只能在網頁上，拿走一直都可以。/ A tunnel that asks for a confirmation first: giving more works only on the web, taking away works anywhere.
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, web, true).await.unwrap();
    is(go(&["group", "edit", "on-call", "--add", "erin", "--yes"]), 4, "", &format!("telepy: Nothing was changed: before anybody gets more access to web, Telepy asks for a confirmation, and that works only in the web app. {base}/tunnels/groups"));
    let (code, said, err) = go(&["group", "edit", "on-call", "--remove", "bob", "--yes"]);
    assert_eq!((code, flat(&said).as_str(), through(&lab, &alice, web, &bob).await.as_str()), (0, "Took bob out of on-call", ""), "{err}");

    // 別人的群組改不了；只限某幾條通道的 token 連看都不行。/ Somebody else's group can't be changed; with a token for some of the tunnels they can't even be seen.
    let theirs = tunnel(&lab, &bob, "bobs").await;
    give_group(&lab, &bob, "crew", &[&alice], theirs, "view").await;
    is(go(&["group", "edit", "crew", "--remove", "alice", "--yes"]), 1, "", "telepy: crew is a group bob made: only bob can change it.");
    let later = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "nas only", "scopes": ["tunnels:read", "tunnels:share"], "confirm": ["tunnels:share"], "tunnel_ids": [nas], "expires_at": later})).await;
    let limited = r.json["secret"].as_str().unwrap_or_else(|| panic!("{}", r.text)).to_string();
    let (code, said, err) = run(&mut telepy(home.path(), &["share", "group"], &by_token(&base, &limited)));
    assert!(code == 4 && said.is_empty() && flat(&err).starts_with("telepy: This sign-in works for some of your tunnels only") && flat(&err).ends_with("Use an API token that isn't limited to some tunnels."), "{code}: {err}");

    // 管理員關掉「分享通道」：建不了群組、加不了人；拿掉人、改名、刪除都還可以。
    // An admin turned "Share tunnels" off: no group can be made and nobody added; taking people out, renaming and deleting still work.
    let feature = json!({"subject": "user", "id": alice.id, "feature": "tunnels.share", "value": "deny"});
    let r = lab.app.put("/api/access/grants", Some(&lab.admin_token), feature).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    let off = "telepy: Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.";
    for args in [&["group", "add", "more"][..], &["group", "edit", "on-call", "--add", "bob"], &["group", "edit", "on-call", "--add", "bob", "--remove", "dave", "--yes"]] {
        is(go(args), 4, "", off);
    }
    is(go(&["group", "edit", "on-call", "--name", "crew"]), 0, "Renamed on-call to crew", "Commands that say group:on-call have to say group:crew from now on.");
    is(go(&["group", "edit", "crew", "--name", "on-call"]), 0, "Renamed crew to on-call", "Commands that say group:crew have to say group:on-call from now on.");
    // 沒有通道分享給它的：不教他怎麼分享，現在做不到。/ With one that nothing is shared with, how to share isn't said: it can't be done now.
    is(go(&["group", "edit", "early", "--remove", "erin"]), 0, "Took erin out of early", "");
    assert_eq!((go(&["group"]).0, my_groups(&lab, &alice).await), (0, vec!["early".to_string(), "on-call dave".into()]));

    // 刪除：先列出誰失去什麼；做完說怎麼再建一個。分享被關掉時也可以。/ Deleting: who loses what is listed first; afterwards, how to make it again. It works while sharing is turned off, too.
    let list = "dave: nas: edit, pi → no access web: admin, every account → no access";
    is(go(&["group", "rm", "on-call"]), 2, "", &format!("Without on-call, its people lose what they have through it: {list} {needs}"));
    let offline = "nas is offline: the keys come off once it is back web is offline: the keys come off once it is back";
    is(go(&["group", "rm", "on-call", "--yes"]), 0, "Deleted the group on-call", &format!("{list} {offline} You can't make it again yourself: sharing is turned off for your account"));
    assert_eq!((my_groups(&lab, &alice).await, through(&lab, &alice, nas, &dave).await), (vec!["early".to_string()], String::new()));
    is(go(&["group", "rm", "on-call"]), 1, "", "telepy: None of your groups is called 'on-call'.");
    let r = lab.app.put("/api/access/grants", Some(&lab.admin_token), json!({"subject": "user", "id": alice.id, "feature": "tunnels.share", "value": "allow"})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    go(&["group", "edit", "early", "--add", "erin"]);
    is(go(&["group", "rm", "early"]), 0, "Deleted the group early", "To make it again: telepy share group add early erin");
    // 分享給還沒有人的群組：接著說怎麼把人加進去。/ Shared with a group nobody is in yet: how to put people into it comes next.
    go(&["group", "add", "newcomers"]);
    let (code, said, err) = go(&["add", "nas", "group:newcomers", "--no-accounts"]);
    assert!(code == 0 && flat(&said).starts_with("group:newcomers (whoever joins it; nobody is in it now) can see nas") && err.contains("Add people: telepy share group edit newcomers --add <username>"), "{code}: {said} {err}");
}

/// 管理員關掉「分享通道」的人：給出去的照樣改得少、收得回、婉拒得了；要讓誰得到更多的，還沒問任何事就說為什麼。
/// Somebody whose "Share tunnels" an admin turned off: what they gave can still be made less and taken back, and requests declined; whatever would give anybody more says why before anything is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_sharing_turned_off_only_less_can_be_given() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, carol, dave, erin) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await, lab.user("dave").await, lab.user("erin").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
    give(&lab, &alice, nas, &bob, "edit", json!({"allowed_target_username_ids": [pi, root]})).await;
    give(&lab, &alice, nas, &carol, "admin", json!({"allowed_target_username_ids": [pi]})).await;
    give_group(&lab, &alice, "crew", &[&dave], nas, "edit").await;
    let wants = ask(&lab, &bob, nas, json!({"permission": "admin", "duration_secs": 3600, "reason": ""})).await.to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let ticked = Page { ticked: &["tunnels:share"], ..Page::default() };
    let home = signed_in(&lab, &alice, &["--scope", "tunnels:read tunnels:share"], ticked).await;
    let r = lab.app.put("/api/access/grants", Some(&lab.admin_token), json!({"subject": "user", "id": alice.id, "feature": "tunnels.share", "value": "deny"})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);

    let scripts = tempfile::tempdir().unwrap();
    let off = "telepy: Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.";
    let again = "You can't share it again yourself: sharing is turned off for your account";
    // (打的, 結束碼, 標準錯誤裡要有的, 誰, 之後有什麼) / (what is typed, the exit code, what stderr must have, who, what they have after)
    let cases: [(&[&str], i32, &str, &str, &str); 15] = [
        (&["add", "nas", "erin", "--no-accounts"], 4, off, "erin", ""),
        (&["approve", &wants, "--yes"], 4, off, "bob", "edit pi,root"),
        (&["decline", &wants], 0, "", "bob", "edit pi,root"),
        (&["edit", "nas", "bob", "--permission", "view"], 0, "", "bob", "view pi,root"),
        (&["edit", "nas", "bob", "--account", "pi"], 0, "", "bob", "view pi"),
        (&["edit", "nas", "bob", "--for", "8h"], 0, "", "bob", "view pi until"),
        // 給更多的，伺服器不做。/ What would give more, the server doesn't do.
        (&["edit", "nas", "bob", "--permission", "edit"], 4, off, "bob", "view pi until"),
        (&["edit", "nas", "bob", "--until", "never"], 4, off, "bob", "view pi until"),
        // 站上有這個人，可是看不到：說的是沒有分享給對方。/ There is such a person on the site, but they can't be seen: what is said is that it isn't shared with them.
        (&["edit", "nas", "erin", "--permission", "view"], 1, "telepy: This tunnel isn't shared with anybody called 'erin'.", "erin", ""),
        (&["ls", "--who", "erin"], 0, "None of the tunnels you manage is shared with 'erin'.", "erin", ""),
        (&["edit", "nas", "group:crew", "--permission", "view"], 0, "", "group:crew", "view"),
        (&["group", "edit", "crew", "--remove", "erin", "--yes"], 1, "telepy: Nobody in your groups is called 'erin'.", "group:crew", "view"),
        (&["group", "edit", "crew", "--remove", "dave", "--yes"], 0, "", "group:crew", "view"),
        (&["rm", "nas", "group:crew", "--yes"], 0, again, "group:crew", ""),
        (&["rm", "nas", "bob", "--yes"], 0, again, "bob", ""),
    ];
    for (args, exits, says, who, after) in cases {
        let (code, out, err) = run(&mut telepy(scripts.path(), &[&["share"], args].concat(), &by_token(&base, &token)));
        assert!(code == exits && flat(&err).contains(says), "{args:?} {code}: {out} {err}");
        assert_eq!(has(&lab, &alice, nas, who).await, after, "{args:?}");
    }
    assert_eq!(my_groups(&lab, &alice).await, ["crew"], "{} is out of it", dave.username);
    assert_eq!(has(&lab, &alice, nas, &erin.username).await, "");
    let r = lab.app.get(&format!("/api/reverse/server/{nas}/access-requests"), Some(&alice.token)).await;
    assert_eq!((r.json["requests"][0]["id"].to_string(), &r.json["requests"][0]["status"]), (wants.clone(), &json!("denied")), "{}", r.text);

    // 沒有分享權限的登入和 token：先說分享被關掉了，不去要一個要到了也沒有用的權限。/ A sign-in or a token without the permission to share: that sharing is turned off comes first, and no permission is asked for that would be of no use.
    let reads = api_token(&lab, &alice, &["tunnels:read"]).await;
    let plain = signed_in(&lab, &alice, &["--scope", "tunnels:read"], Page::default()).await;
    for args in [&["add", "nas", "erin", "--no-accounts"][..], &["approve", &wants], &["group", "add", "late"]] {
        let (code, _, err) = run(&mut telepy(scripts.path(), &[&["share"], args].concat(), &by_token(&base, &reads)));
        assert_eq!((code, flat(&err).as_str()), (4, off), "{args:?}");
        let (code, said) = Run::on(&telepy(plain.path(), &[&["share"], args].concat(), &[])).end();
        assert_eq!((code, said), (4, format!("✗ {off}")), "{args:?}");
    }

    // 在終端機上：選得到，設定頁說給更多的不會做，改少的照做。/ On a terminal: they can be picked, the page says that more won't be done, and less is done.
    let mut t = Run::on(&telepy(home.path(), &["share", "edit"], &[]));
    t.answer("change the sharing of which tunnel?", "nas\r");
    t.answer("change whose access?", "carol\r");
    t.answer("Enter save", "\u{1b}[D");
    t.then("--permission edit", "\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.contains("→ telepy share edit nas carol") && has(&lab, &alice, nas, "carol").await == "edit pi", "{code}: {said}");
    let mut t = Run::on(&telepy(home.path(), &["share", "edit", "nas", "carol"], &[]));
    t.answer("Enter save", "\u{1b}[C");
    t.then("This gives more than now, and Telepy won't do that", "\u{1b}");
    assert_eq!((t.end().0, has(&lab, &alice, nas, "carol").await.as_str()), (130, "edit pi"));
    let (code, said) = Run::on(&telepy(home.path(), &["share", "add"], &[])).end();
    assert_eq!((code, said), (4, format!("✗ {off}")), "before any menu");
}

/// 在終端機上改群組：選一個、在所有人的清單上勾、看清楚誰會怎麼變、答應一次。名單開著的時候別人改了，不會蓋掉；說過的不算數了就
/// 再說一次、再問。
/// Changing a group on a terminal: pick one, tick in the list of everybody, see how each person changes, agree once. What
/// somebody else changes while the list is open isn't written over; what was said and no longer holds is told and asked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_are_changed_on_a_terminal() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob, dave, erin, gina) = (lab.user("alice").await, lab.user("bob").await, lab.user("dave").await, lab.user("erin").await, lab.user("gina").await);
    let nas = tunnel(&lab, &alice, "nas").await;
    let scopes = ["--scope", "tunnels:read tunnels:share"];
    let home = signed_in(&lab, &alice, &scopes, Page { ticked: &["tunnels:share"], ..Page::default() }).await;
    let h = home.path();
    let (code, said) = Run::on(&telepy(h, &["share", "group", "edit"], &[])).end();
    assert!(code == 1 && said.ends_with("telepy: You have no groups yet. Make one: telepy share group add <name> <username>"), "{code}: {said}");
    let ops = give_group(&lab, &alice, "ops", &[&bob, &gina], nas, "view").await;
    let r = lab.app.post("/api/user/groups", Some(&alice.token), json!({"name": "spare", "members": []})).await;
    let spare = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE id = ?").bind(gina.id).execute(&lab.app.state.db.write).await.unwrap();
    sqlx::query("UPDATE auth_user SET email = username || '@example.com'").execute(&lab.app.state.db.write).await.unwrap();
    // 給人看的清單，一個群組一段。/ The list for people, a block for each group.
    assert_eq!(Run::on(&telepy(h, &["share", "group"], &[])).end(), (0, "ops people bob, gina (disabled) tunnels nas (view) spare people nobody yet tunnels none yet".into()));

    // 取的名稱不能用：先說，不必選完才知道。/ A name that won't do is told first, not once a group was picked.
    let (code, said) = Run::on(&telepy(h, &["share", "group", "edit", "--name", "group-id:5"], &[])).end();
    assert_eq!((code, said.as_str()), (2, "✗ telepy: A group's name can't begin with group: or group-id: here, since that is how a command says which group it means."));
    // 選單 → 名單：Esc 回選單，再一次就離開；打了是哪一個的，沒有選單可以回去。/ The menu, then the list: Esc goes back to the menu, and once more leaves; with the group typed there is no menu to go back to.
    let mut t = Run::on(&telepy(h, &["share", "group", "edit"], &[]));
    t.answer("change which group?", "ops\r");
    t.then("who is in it?", "");
    t.answer("Esc back", "\u{1b}");
    t.then("change which group?", "\u{1b}");
    assert_eq!(t.end().0, 130);
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "ops"], &[]));
    t.answer("Esc cancel", "\u{1b}");
    assert_eq!(t.end().0, 130);
    // 分享給它的通道要先確認是你的話，名單上面就說加人要在網頁上做。/ When a tunnel shared with it confirms it's you first, it says above the list that adding somebody works on the web.
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, nas, true).await.unwrap();
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "ops"], &[]));
    t.answer("Esc cancel", "\u{1b}");
    let (code, said) = t.end();
    assert!(code == 130 && said.contains("Adding somebody works only in the web app, because nas asks for a confirmation first: http"), "{code}: {said}");
    telepy_server::db::tunnels::set_require_step_up(&lab.app.state.db, nas, false).await.unwrap();
    // 用 token 的什麼都不問，說要寫什麼；自己說了不要問的，不必再說為什麼。/ With a token nothing is asked, and it says what to write; whoever said not to be asked isn't told why.
    let token = api_token(&lab, &alice, &["tunnels:read", "tunnels:share"]).await;
    let base = lab.ws_base().await.replace("ws://", "http://");
    let command = format!("telepy --server {base} --token … share group");
    let why = "With --token or TELEPY_TOKEN nothing is asked.";
    for (args, says, told) in [
        (&["edit", "--add", "dave"][..], format!("Say which group, and what to change: {command} edit <group> --add <username> (or --remove <username>, or --name <new name>) Your groups: {command} ls"), true),
        (&["edit", "ops"], format!("Say what to change: {command} edit ops --add <username> (or --remove <username>, or --name <new name>) Your groups: {command} ls"), true),
        (&["edit", "ops", "--yes"], format!("Say what to change: {command} edit ops --add <username>"), false),
        (&["rm"], format!("Say which group: {command} rm <group> Your groups: {command} ls"), true),
    ] {
        let (code, said) = Run::on(&telepy(h, &[&["--server", &base, "--token", &token, "share", "group"], args].concat(), &[])).end();
        assert!(code == 2 && said.contains(&says) && said.contains(why) == told, "{args:?}: {code}: {said}");
    }
    // 限了幾條通道的登入：重新登入時選全部就行。/ A sign-in limited to some tunnels: signing in again for all of them does it.
    let few = signed_in(&lab, &alice, &scopes, Page { ticked: &["tunnels:share"], tunnels: Some(&[nas]), ..Page::default() }).await;
    let (code, said) = Run::on(&telepy(few.path(), &["share", "group"], &[])).end();
    assert!(code == 4 && said.ends_with(&format!("so groups can't be seen or changed with it. Sign in again for all of your tunnels: telepy login {base}")), "{code}: {said}");
    // 已經在的勾好了、排在前面，停用的也看得到。勾 dave、取消 bob：說了、問了，答應才做。/ Those in it are ticked and stand first, a disabled one too. dave ticked, bob unticked: it is told and asked about, and done once agreed to.
    let mut t = Run::on(&telepy(h, &["share", "group", "edit"], &[]));
    t.answer("change which group?", "ops\r");
    t.answer("[ ] erin", "");
    let screen = flat(&rig::strip(&t.0.text()));
    let list = screen.rsplit_once("who is in it?").unwrap().1;
    let places: Vec<Option<usize>> = ["[✓] bob bob@", "[✓] gina gina@", "account disabled", "[ ] dave dave@", "[ ] erin erin@"].iter().map(|part| list.find(part)).collect();
    assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{places:?}: {list}");
    t.answer("[ ] erin", "bob \u{15}dave \r");
    t.answer("Apply it? [y/N]", "y\r");
    let (code, said) = t.end();
    let asked = "→ telepy share group edit ops --add dave --remove bob ops will change like this: - add dave nas: no access → view, can't sign in - remove bob nas: view, can't sign in → no access Apply it? [y/N]";
    assert!(code == 0 && said.contains(asked) && said.contains("✓ Added dave to ops, and took bob out"), "{code}: {said}");
    assert_eq!((my_groups(&lab, &alice).await, through(&lab, &alice, nas, &dave).await), (vec!["ops dave,gina".to_string(), "spare".into()], "view".to_string()));

    // 名單開著的時候，網頁上把 dave 拿掉了：只送這裡勾的，不會把 dave 加回去。問著的時候分享給的又變了：再說一次、再問。
    // While the list is open dave is taken out on the web: only what was ticked here is sent, and dave isn't put back. While it asks, the share becomes another: it is told and asked again.
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "ops"], &[]));
    t.answer("[ ] erin", "erin ");
    let r = lab.app.post(&format!("/api/user/groups/{ops}/members"), Some(&alice.token), json!({"add": [], "remove": [dave.id]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    t.then("[✓] erin", "\r");
    t.answer("Apply it? [y/N]", "");
    let share = lab.app.get(&format!("/api/reverse/server/{nas}/group-shares"), Some(&alice.token)).await.json["shares"][0]["id"].as_i64().unwrap();
    let r = lab.app.patch(&format!("/api/reverse/server/{nas}/group-shares/{share}"), Some(&alice.token), json!({"permission_type": "edit"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    t.answer("Apply it? [y/N]", "y\r");
    t.then("Apply it? [y/N]", "y\r");
    let (code, said) = t.end();
    let again = said.rsplit_once("Somebody changed this just now, so nothing was done yet. What it would do by now:").map(|(_, after)| after);
    assert!(code == 0 && said.matches("→ telepy share group edit ops --add erin").count() == 1 && said.contains("--add erin ops will change like this:") && again.is_some_and(|again| again.starts_with(" - add erin nas: no access → edit, can't sign in Apply it?")), "{code}: {said}");
    assert_eq!(my_groups(&lab, &alice).await, ["ops erin,gina", "spare"]);

    // 照打的寫法印回來；全部取消勾選也行。選了群組又寫了要加誰的：不出名單，那一行補上選的那個。
    // It is printed as it was typed; everybody can be unticked. With the group picked and whom to add typed there is no list, and the line has the picked one in it.
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "group:ops"], &[]));
    t.answer("[✓] gina", "erin \u{15}gina \r");
    t.answer("Apply it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("→ telepy share group edit group:ops --remove erin --remove gina ops will change like this: - remove erin, gina nas: "), "{code}: {said}");
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "--add", "dave"], &[]));
    t.answer("change which group?", &format!("group-id:{ops}\r"));
    t.answer("Apply it? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains("→ telepy share group edit ops --add dave ops will change like this: - add dave nas: "), "{code}: {said}");
    // 改名也能從選單選；寫不成一個字的名稱，之後的指令用編號。/ The one to rename can be picked too; a name that can't be typed as it is goes by its number from then on.
    let mut t = Run::on(&telepy(h, &["share", "group", "edit", "--name", "50% off"], &[]));
    t.answer("change which group?", "spare\r");
    let (code, said) = t.end();
    assert!(code == 0 && said.ends_with(&format!("→ telepy share group edit spare --name '50% off' ✓ Renamed spare to 50% off Commands that say group:spare have to say group-id:{spare} from now on.")), "{code}: {said}");

    // 刪除：選的一定先問，預設是不要。/ Deleting: a picked one is asked about in any case, "no" being the default.
    let mut t = Run::on(&telepy(h, &["share", "group", "rm"], &[]));
    t.answer("delete which group?", "50%\r");
    t.answer("Delete 50% off? [y/N]", "\r");
    let (code, said) = t.end();
    assert!(code == 1 && said.contains(&format!("→ telepy share group rm group-id:{spare} Nobody gets anything through 50% off now, so nothing changes for anybody.")) && said.ends_with("Nothing was changed."), "{code}: {said}");
    // 問著的時候分享給的變了：說過的不算數，重說一次再問；那一行只印一次。/ While it asks, the share becomes another: what was said no longer counts, and it is told and asked again; the line to type is printed once.
    let mut t = Run::on(&telepy(h, &["share", "group", "rm"], &[]));
    t.answer("delete which group?", "ops\r");
    t.answer("Delete ops? [y/N]", "");
    let r = lab.app.patch(&format!("/api/reverse/server/{nas}/group-shares/{share}"), Some(&alice.token), json!({"permission_type": "view"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    t.answer("Delete ops? [y/N]", "y\r");
    t.then("Delete ops? [y/N]", "y\r");
    let (code, said) = t.end();
    let again = said.rsplit_once("Somebody changed this just now, so nothing was done yet. What it would do by now:").map(|(_, after)| after);
    let made = "To make it again: telepy share group add ops erin Left out there, because their accounts are disabled: gina Then these tunnels have to be shared with it again: nas";
    assert!(code == 0 && said.contains("→ telepy share group rm ops Without ops, its people lose what they have through it: - erin, gina: nas: edit, can't sign in → no access") && said.ends_with(made), "{code}: {said}");
    assert!(said.matches("→ telepy share group rm").count() == 1 && again.is_some_and(|again| again.starts_with(" - erin, gina: nas: view, can't sign in → no access Delete ops? [y/N]")), "{said}");
    assert_eq!((my_groups(&lab, &alice).await, through(&lab, &alice, nas, &erin).await), (vec!["50% off".to_string()], String::new()));
}
