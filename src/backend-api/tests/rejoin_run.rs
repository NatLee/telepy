//! Telepy 在裝置上代跑重新加入（`POST /api/reverse/server/{id}/rejoin/run`，`telepy rejoin <通道> --now`）：先看每一種
//! 不跑的情況（什麼都沒送到裝置），再在 lab 上真的跑一次——真的 `/bin/sh` 跑真的加入腳本、經通道啟動、舊連線換成新服務、
//! 驗證、收記錄、清目錄，而且 token 不出現在任何指令、事件或資料庫的 JSON 裡。
//! Telepy running a rejoin on the device: every refusal first (nothing reaches the device), then one real run on the
//! lab — a real `/bin/sh` running the real join script, started through the tunnel, the old connection replaced by the
//! new service, verified, the log collected, the folder removed — and the token in no command, event or stored JSON.
use crate::common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::lab::{Lab, MachineOpts};
use common::wait;
use telepy_server::access_change::Actor;
use telepy_server::operation::{self, Kind};

fn write_exec(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn which(bin: &str) -> String {
    String::from_utf8_lossy(&Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().unwrap().stdout).trim().to_string()
}

/// 裝置的 `<home>/bin`（lab 的 shell 把它排在 PATH 最前面）：`uname` 說它是 `os`，crontab 的表放在檔案裡，curl 照常
/// 做事但把參數記下來（token 不能出現在任何程序的參數裡）。/ The device's `<home>/bin` (first in the lab shell's
/// PATH): `uname` says `os`, crontab keeps its table in a file, curl works as usual but logs its arguments (a token must
/// never be on a process's command line).
fn device_bin(home: &Path, os: &str) -> PathBuf {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    write_exec(&bin.join("uname"), &format!("#!/bin/sh\n'{}' \"$@\" | sed 's/^Darwin/{os}/; s/^Linux/{os}/'\n", which("uname")));
    let table = home.join("crontab.txt");
    write_exec(&bin.join("crontab"), &format!("#!/bin/sh\nif [ \"$1\" = -l ]; then cat '{t}' 2>/dev/null; exit 0; fi\nif [ \"$1\" = - ]; then cat > '{t}.new' && mv '{t}.new' '{t}'; exit 0; fi\nexit 1\n", t = table.display()));
    let curl = which("curl");
    if !curl.is_empty() {
        write_exec(&bin.join("curl"), &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{curl}' \"$@\"\n", home.join("curl-argv.log").display()));
    }
    bin
}

fn days(n: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(n)).to_rfc3339()
}

/// 每一種不跑的情況：什麼都沒送到裝置、沒有票。/ Every refusal: nothing reaches the device, no ticket is made.
#[tokio::test(flavor = "multi_thread")]
async fn a_rejoin_run_is_refused_before_anything_runs() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let m = lab.machine_with("rr-mac", &[("pi", &[&lab.service]), ("amy", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let home = m.account_home("pi");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    // 這台說自己是 Mac：這一版只代跑 Linux 與 OpenWrt。/ This box says it is a Mac: Linux and OpenWrt only for now.
    device_bin(&home, "Darwin");
    let dev = lab.device_requesting(&alice, "rr-mac", &m, 0).await;
    lab.username(&alice, &dev, "pi").await;
    let path = format!("/api/reverse/server/{}/rejoin/run", dev.tunnel_id);
    let token = |scopes: Value| {
        let app = &lab.app;
        let alice = &alice;
        async move {
            let r = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "rejoin", "scopes": scopes, "expires_at": days(1)})).await;
            assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
            r.json["secret"].as_str().unwrap().to_string()
        }
    };
    let join_only = token(json!(["tunnels:join"])).await;
    let join_exec = token(json!(["tunnels:join", "ssh:exec"])).await;

    let r = app.post(&path, Some(&bob.token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    lab.share(&alice, &dev, &bob, "ADMIN", &[]).await;
    // 只有擁有者：ADMIN 分享對象也不行（擁有者 2026-12-21 定的）。/ The owner only, not an ADMIN sharee.
    let r = app.post(&path, Some(&bob.token), json!({})).await;
    assert!(r.status == StatusCode::FORBIDDEN && r.text.contains("owner"), "{}", r.text);
    let r = app.post(&path, Some(&join_only), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["scope"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope"), Some("ssh:exec")), "{}", r.text);
    // 沒設公開位址：不從請求的 header 推。/ No public URL: never derived from the request's headers.
    let r = app.post(&path, Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("no_public_url")), "{}", r.text);
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"server_public_url": base})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let tunnel = telepy_server::db::tunnels::by_id(&app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    {
        let _renaming = operation::take(&app.state.db, &tunnel, Kind::Service).await.unwrap();
        let r = app.post(&path, Some(&alice.token), json!({})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("busy")), "{}", r.text);
    }
    // 兩個 scope 都有的 token 走得到盤點；Mac 就停在那裡。/ A token with both scopes gets as far as the survey; a Mac stops there.
    for who in [&join_exec, &alice.token] {
        let r = app.post(&path, Some(who), json!({})).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("platform")), "{}", r.text);
        assert!(r.text.contains("telepy rejoin rr-mac --print"), "{}", r.text);
    }
    // 看到一半斷了：說斷在哪、再試一次，不說「看不出是哪個服務」。/ The look broke off: where, and try again; not "can't tell
    // which service".
    m.set_drops(&["pi"]);
    let r = app.post(&path, Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("survey_failed")), "{}", r.text);
    assert!(r.text.contains("pi: the connection to the device dropped") && r.text.contains("try again"), "{}", r.text);
    // 看得完的帳號已經說了是 Mac：另一個帳號斷了也照樣這麼說，再試不會變。/ The account seen through says it is a Mac:
    // another one's look breaking off does not change that, and neither would another try.
    lab.username(&alice, &dev, "amy").await;
    m.set_drops(&["amy"]);
    let r = app.post(&path, Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("platform")), "{}", r.text);
    m.set_drops(&[]);
    assert!(operation::changing(&tunnel) != Some(Kind::Service), "a refusal lets the tunnel go");
    lab.disconnect_device(&dev).await;
    let r = app.post(&path, Some(&alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("device_offline")), "{}", r.text);
    // 送到裝置的只有盤點：沒有暫存目錄、沒有腳本；也沒有發出任何票。/ Only the survey reached the device: no folder, no
    // script; and no ticket was made.
    assert!(m.execs().iter().all(|c| c != telepy_server::join::run::MKDIR && !c.contains("runner.sh")), "{:?}", m.execs());
    let tickets: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_join_ticket").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(tickets, 0);
}

/// 真的跑一次：先用真的加入腳本裝好（迴圈、獨立的 `--ssh-dir`），再請 Telepy 在裝置上代跑重新加入。
/// One real run: the real join script installs first (a loop, its own `--ssh-dir`), then Telepy runs the rejoin on the device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telepy_runs_the_rejoin_on_the_device_once() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || which("curl").is_empty() {
        eprintln!("skipping: needs /bin/sh and curl");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    // 「這台裝置」：帳號 = 跑測試的使用者（腳本不是 root 時只能裝自己的帳號），exec 是真的 shell。/ "This device": the
    // account is the user running the test (without root the script sets up its own account), exec is a real shell.
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine_with("rr-pi", &[(me.as_str(), &[])], MachineOpts { shell: true, ..Default::default() }).await;
    let home = pi.account_home(&me);
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let auth_keys = home.join(".ssh").join("authorized_keys");
    let bin = device_bin(&home, "Linux");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("rejoin-run");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let ssh_dir = dir.join("ssh");
    let path_env = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let sh = |args: &[&str]| {
        let o = Command::new("/bin/sh").args(args).env("PATH", &path_env).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
        (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };

    // 1. 第一次加入：照平常，擁有者在裝置上貼指令。/ The first join, as usual: the owner pastes the command on the device.
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "rr-lab", "key_list": "empty"})).await;
    let first = ticket.json["token"].as_str().unwrap().to_string();
    let pi_port = pi.port.to_string();
    let (rc, out) = sh(&[script.to_str().unwrap(), "--token", &first, "--via-ssh", "--ssh-port", &pi_port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--no-compat"]);
    assert_eq!(rc, 0, "{out}");
    let status = app.get(&format!("/api/join/{first}/status"), None).await;
    let tunnel_id: i64 = status.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let record = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "install")).expect("settings file");
    let launcher = record.with_extension("sh");
    let port = u16::try_from(telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap().reverse_port).unwrap();
    let old_conn = app.state.gateway.forward_conn(port).expect("the first join's service is connected");
    assert!(!std::fs::read_to_string(&record).unwrap().contains("LOGIN_TAG="), "a new tunnel's service carries no join tag");
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"server_public_url": base})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let execs_before = pi.execs().len();
    // curl 的參數紀錄從這裡重新開始：之後的每一行都是代跑的那次。/ curl's argument log starts over here: every line after
    // this is the run's.
    let argv_log = home.join("curl-argv.log");
    std::fs::write(&argv_log, "").unwrap();

    // 2. Telepy 代跑：經現在的連線登入，啟動，看到它開始就回 202。/ Telepy runs it: logs in over the current connection,
    // starts it, answers 202 once it started.
    let r = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin/run"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    let run = &r.json["run"];
    assert_eq!((run["state"].as_str(), run["account"].as_str(), run["level"].as_str(), r.json["rejoin"].as_i64()), (Some("running"), Some(me.as_str()), Some("user"), Some(tunnel_id)), "{}", r.text);
    assert!(matches!(r.json["phase"].as_str(), Some("waiting" | "registered" | "connected")), "{}", r.text);
    assert!(r.json.get("token").is_none() && r.json.get("command").is_none() && !r.text.contains("tpj_"), "{}", r.text);
    let id = r.json["id"].as_str().unwrap().to_string();
    // 再按一次：正在跑，不會再啟動一次。/ Pressed again: it is running, nothing starts twice.
    let again = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin/run"), Some(&alice.token), json!({})).await;
    assert_eq!((again.status, again.json["code"].as_str()), (StatusCode::CONFLICT, Some("busy")), "{}", again.text);

    // 3. 跟到結果：驗證過、腳本成功、目錄收掉。/ Followed to the end: verified, the script succeeded, the folder removed.
    let done = wait::some("the run to settle", Duration::from_secs(240), async || {
        let t = app.get(&format!("/api/reverse/join/{id}"), Some(&alice.token)).await;
        matches!(t.json["run"]["state"].as_str(), Some("finished" | "failed" | "unknown")).then_some(t)
    })
    .await;
    let run = &done.json["run"];
    assert_eq!((done.json["phase"].as_str(), run["state"].as_str(), run["code"].as_str(), run["cleanup"].as_str()), (Some("verified"), Some("finished"), None, Some("done")), "{}", done.text);
    let tail = run["log_tail"].as_str().unwrap_or_default();
    assert!(tail.contains("login verified         yes") && tail.contains("registered as rr-lab"), "the script's summary: {tail}");
    assert!(!done.text.contains("tpj_") && !done.text.contains("runner.sh"), "{}", done.text);

    // 舊連線換成新服務：新的登入帶著這次的加入標記，只有一個 client 在跑。/ The old connection was replaced by the new
    // service: its login carries this join's tag, and one client runs.
    let now = app.state.gateway.forward_conn(port).expect("connected");
    assert_ne!(now, old_conn, "the forward moved to the new service's connection");
    let tag = app.state.gateway.tag_of(now).expect("the new service logged in with the join's tag");
    assert!(std::fs::read_to_string(&record).unwrap().contains(&format!("LOGIN_TAG={tag}\n")));
    let clients = Command::new("pgrep").arg("-f").arg(format!("UserKnownHostsFile={}", ssh_dir.display())).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&clients.stdout).lines().count(), 1, "one client after the run");

    // 暫存目錄不在了；token 不在任何 exec 的指令、curl 的參數、事件或資料庫的 JSON 裡。/ The folder is gone; the token is in
    // no exec command, no curl argument, no event and no stored JSON.
    let execs: Vec<String> = pi.execs().split_off(execs_before);
    let upload = execs.iter().find(|c| c.ends_with("/token'")).expect("the token was written from stdin");
    let folder = upload.split('\'').nth(1).unwrap().trim_end_matches("/token").to_string();
    assert!(!Path::new(&folder).exists(), "the temporary folder {folder} was removed");
    assert!(execs.iter().any(|c| c.contains("runner.sh") && c.contains("trap '' HUP")), "{execs:?}");
    assert!(pi.execs().iter().all(|c| !c.contains("tpj_")), "a token in an exec request");
    // 代跑的那次經過裝置上的 curl（lab 的 shell 把 `<home>/bin` 排第一），只註冊一次，參數裡沒有 token。/ The run went
    // through the device's curl (the lab shell puts `<home>/bin` first), registered exactly once, with no token in its
    // arguments.
    let argv = std::fs::read_to_string(&argv_log).unwrap_or_default();
    assert_eq!(argv.lines().filter(|l| l.contains("/api/join/register")).count(), 1, "the run registered once: {argv}");
    assert!(!argv.contains("tpj_"), "{argv}");
    let events: Vec<(String, String)> = sqlx::query_as("SELECT event, message FROM telepy_gateway_event WHERE tunnel_id = ?").bind(tunnel_id).fetch_all(&app.state.db.read).await.unwrap();
    let count = |kind: &str| events.iter().filter(|(e, _)| e == kind).count();
    assert_eq!((count("rejoin_started"), count("rejoin_finished"), count("rejoin_failed")), (1, 1, 0), "started once, finished once: {events:?}");
    // 開始和結束都說是誰要的：中間可能隔了好幾分鐘。/ Its start and its end both say who asked for it: minutes may lie between.
    for (kind, asked) in [("rejoin_started", "Telepy started the rejoin of rr-lab on its device for alice: "), ("rejoin_finished", "The rejoin of rr-lab that Telepy ran on its device for alice finished and was verified (as ")] {
        assert!(events.iter().any(|(k, text)| k == kind && text.starts_with(asked)), "{kind}: {events:?}");
    }
    let launches = execs.iter().filter(|c| c.contains("/runner.sh") && !c.starts_with("umask 077; cat > ")).count();
    assert_eq!(launches, 1, "launched once: {execs:?}");
    assert!(events.iter().all(|(_, m)| !m.contains("tpj_")), "{events:?}");
    let stored: Vec<String> = sqlx::query_scalar("SELECT data FROM telepy_join_ticket").fetch_all(&app.state.db.read).await.unwrap();
    assert!(stored.iter().all(|d| !d.contains("tpj_")), "{stored:?}");

    // 4. 腳本在註冊之前就失敗（這裡是 curl 送不出註冊）：票會一直等到過期，所以跟進的工作看 `result`，很快就說失敗，
    // 附上記錄；這張票作廢，目錄收掉，舊服務沒被動到。/ The script fails before it registers (here curl cannot send the
    // registration): the ticket would wait until it expires, so the follower looks at `result` and says failed soon,
    // with the log; the ticket is ended, the folder removed, the old service untouched.
    let curl = std::fs::read_to_string(bin.join("curl")).unwrap();
    write_exec(&bin.join("curl"), &curl.replacen("exec ", "case \"$*\" in *api/join/register*) echo 'curl: (7) Failed to connect' >&2; exit 7 ;; esac\nexec ", 1));
    let before = app.state.gateway.forward_conn(port);
    std::fs::write(&argv_log, "").unwrap();
    // 這次邊做邊聽：三個階段照順序，最後是原本的回答。/ This one is listened to: the three stages in order, then the answer.
    let req = axum::http::Request::builder().method("POST").uri(format!("/api/reverse/server/{tunnel_id}/rejoin/run")).header("authorization", format!("Bearer {}", alice.token));
    let r = app.send(req.header("accept", "text/event-stream").body(axum::body::Body::empty()).unwrap()).await;
    let told: Vec<serde_json::Value> = r.text.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| serde_json::from_str(d.trim()).unwrap()).collect();
    let (result, steps) = told.split_last().expect("told something");
    assert_eq!(steps.iter().map(|s| s["step"].as_str().unwrap()).collect::<Vec<_>>(), ["look", "send", "start"], "{}", r.text);
    assert_eq!((r.status, result["status"].as_u64()), (StatusCode::OK, Some(202)), "{}", r.text);
    assert!(!r.text.contains("tpj_"), "{}", r.text);
    let id = result["body"]["id"].as_str().unwrap().to_string();
    let failed = wait::some("the failed run to settle", Duration::from_secs(90), async || {
        let t = app.get(&format!("/api/reverse/join/{id}"), Some(&alice.token)).await;
        matches!(t.json["run"]["state"].as_str(), Some("finished" | "failed" | "unknown")).then_some(t)
    })
    .await;
    let run = &failed.json["run"];
    assert_eq!((failed.json["phase"].as_str(), run["state"].as_str(), run["code"].as_str(), run["cleanup"].as_str()), (Some("failed"), Some("failed"), Some("install_failed"), Some("done")), "{}", failed.text);
    assert!(run["log_tail"].as_str().unwrap_or_default().contains("Registering this machine with Telepy"), "the log says where it stopped: {}", failed.text);
    assert!(!failed.text.contains("tpj_"), "{}", failed.text);
    assert_eq!(app.state.gateway.forward_conn(port), before, "the old service still carries the tunnel");
    let argv = std::fs::read_to_string(&argv_log).unwrap_or_default();
    assert!(argv.lines().any(|l| l.contains("/api/join/register")) && !argv.contains("tpj_"), "this run's script tried to register through the device's curl: {argv}");
    write_exec(&bin.join("curl"), &curl);

    // 收掉：啟動腳本的 uninstall，隧道斷。/ Clean up: the launcher's uninstall; the tunnel drops.
    let (rc, out) = sh(&[launcher.to_str().unwrap(), "uninstall"]);
    assert_eq!(rc, 0, "{out}");
    wait::until("the tunnel to drop after the uninstall", wait::LIMIT, || !app.state.status.listen_ports().contains(&port)).await;
}

/// Telepy 正在代跑時：同一條通道的另一行指令不能註冊（兩支腳本會同時改服務），票照樣能用；代跑的那張不能取消。
/// While Telepy runs a rejoin: another command may not register the same tunnel (two scripts would change the service
/// at once) and stays usable; the ticket being run cannot be cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn while_telepy_runs_a_rejoin_other_commands_wait_and_it_cannot_be_cancelled() {
    let Some(lab) = Lab::start().await else { return };
    let lab = &lab;
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let register = |token: String, key: String| async move {
        let app = &lab.app;
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/join/register")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(json!({"token": token, "public_key": key, "hostname": "rr-busy", "username": "pi"}).to_string()))
            .unwrap();
        app.send(req).await
    };
    let first = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "rr-busy", "key_list": "empty"})).await;
    let key = lab.keygen("rr-busy");
    let reg = register(first.json["token"].as_str().unwrap().to_string(), key.public.clone()).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let tunnel_id: i64 = reg.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();

    // Telepy 代跑中（就是 `POST …/rejoin/run` 記下的那樣）。/ Telepy running one (as `POST …/rejoin/run` records it).
    let (_, running) = app.state.join.mint_rejoin(alice.id, Actor::web(alice.id, "alice"), tunnel_id, "ssh").unwrap();
    app.state.join.start_run(&running.token_hash, telepy_server::join::run::RunInfo::new("pi", "user"), "/tmp/tmp.x");
    let pasted = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin"), Some(&alice.token), json!({})).await;
    assert_eq!(pasted.status, StatusCode::CREATED, "{}", pasted.text);
    let pasted_token = pasted.json["token"].as_str().unwrap().to_string();
    let refused = register(pasted_token.clone(), key.public.clone()).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("Telepy is rejoining this tunnel on its device right now") && refused.text.contains("REGISTERED=0"), "{}", refused.text);
    let id = pasted.json["id"].as_str().unwrap();
    assert_eq!(app.get(&format!("/api/reverse/join/{id}"), Some(&alice.token)).await.json["phase"], "waiting", "the pasted command stays usable");
    let cancel = app.delete(&format!("/api/reverse/join/{}", running.id), Some(&alice.token)).await;
    assert_eq!((cancel.status, cancel.json["code"].as_str()), (StatusCode::CONFLICT, Some("run_in_progress")), "{}", cancel.text);

    // 代跑結束：同一行指令現在註冊得了。/ The run ended: the same command registers now.
    app.state.join.end_run(&running.token_hash);
    let ok = register(pasted_token, key.public.clone()).await;
    assert_eq!(ok.status, StatusCode::CREATED, "{}", ok.text);
}
