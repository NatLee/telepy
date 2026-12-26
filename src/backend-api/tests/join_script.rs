//! 一鍵加入的**腳本本身**端到端：真的 `/bin/sh` 跑 `join_install.sh`，對著 lab 的真 gateway、真 HTTP listener 與一台 lab 機器
//! （假 sshd，當「這台裝置的 SSH server」）。先 `--check`（不消耗 token：偵測、嚴格握手驗 host key、gateway 可達、
//! keepalive 探測），再 `--token` 真的加入（`--service loop`，crontab 是 `<dir>/bin` 的替身，金鑰 / known_hosts / 紀錄都寫在
//! 暫存目錄；`--authorized-keys` 指到 lab 機器那個帳號讀的檔案，所以 Telepy 的驗證登入是真的），最後跑啟動腳本的 uninstall。
//! The join script itself, end to end on the lab: a real `/bin/sh`, the real gateway, the real HTTP listener and a lab
//! machine as "this device's SSH server". `--check` first (no token), then a real join as a background loop (stub
//! crontab; every file under a temp dir; the service key goes where the lab sshd reads it, so the verification login is
//! real), then the launcher's uninstall.
use crate::common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;

use common::lab::Lab;

fn write_exec(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// 假的 crontab：表存在 `<dir>/crontab.txt`，永遠不碰開發者的 crontab。/ A stub crontab keeping its table in a file.
fn stub_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let table = dir.join("crontab.txt");
    write_exec(
        &bin.join("crontab"),
        &format!("#!/bin/sh\nif [ \"$1\" = -l ]; then cat '{t}' 2>/dev/null; exit 0; fi\nif [ \"$1\" = - ]; then cat > '{t}.new' && mv '{t}.new' '{t}'; exit 0; fi\nexit 1\n", t = table.display()),
    );
    // curl 照常做事，但把每次的參數記到 curl-argv.log：加入的 token 不能出現在任何程序的參數裡（同一台機器的人都看得到）。
    // curl works as usual but logs its arguments to curl-argv.log: a join token must never be on a process's command
    // line (anyone on the machine can read it there).
    let real = String::from_utf8_lossy(&Command::new("sh").args(["-c", "command -v curl"]).output().map(|o| o.stdout).unwrap_or_default()).trim().to_string();
    if !real.is_empty() {
        write_exec(&bin.join("curl"), &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\nexec '{real}' \"$@\"\n", log = dir.join("curl-argv.log").display()));
    }
    bin
}

/// curl 被叫過的參數裡有沒有加入 token（先確定紀錄裡真的有註冊那一次，不然空紀錄會讓檢查假通過）。
/// Whether any curl call carried a join token in its arguments (the log must hold the registration call, or an empty
/// log would pass the check by itself).
fn token_in_curl_args(dir: &Path) -> Option<String> {
    let log = std::fs::read_to_string(dir.join("curl-argv.log")).unwrap_or_default();
    assert!(log.contains("/api/join/register"), "the curl stub logged no registration call:\n{log}");
    log.lines().find(|l| l.contains("tpj_")).map(str::to_string)
}

struct Run {
    status: i32,
    out: String,
}


/// 編好的 telepy-carrier（`cargo build -p telepy-carrier` 的產物，在共用的 target 目錄）；沒有就 None（測試改走 python3）。
/// The built telepy-carrier from the shared target dir; None when it was never built (the test then uses python3).
fn built_carrier() -> Option<std::path::PathBuf> {
    let target = std::env::var("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    let p = target.join("debug").join("telepy-carrier");
    p.is_file().then_some(p)
}

/// 這台機器的 target（跟 join 腳本的 `uname -s` / `uname -m` 一樣）。/ This machine's target, as the join script sees it.
fn host_target() -> Option<&'static str> {
    let u = |a: &str| String::from_utf8_lossy(&std::process::Command::new("uname").arg(a).output().ok()?.stdout).trim().to_string().into();
    let (os, m): (Option<String>, Option<String>) = (u("-s"), u("-m"));
    telepy_server::carriers::target_for(&os?, &m?)
}

/// 把編好的載體放進 lab 的快取（像 `telepy-server fetch-carriers` 做的那樣）。/ Place the built carrier in the lab's cache.
fn cache_carrier(app: &common::TestApp) -> Option<&'static str> {
    let (bin, target) = (built_carrier()?, host_target()?);
    let dir = app.state.config.carrier_dir.join(target);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(&bin, dir.join("telepy-carrier")).unwrap();
    Some(target)
}

fn run_script(script: &Path, bin: &Path, args: &[&str]) -> Run {
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let mut c = Command::new("/bin/sh");
    c.arg(script).args(args).env("PATH", path).env_remove("SUDO_USER").stdin(Stdio::null());
    own_home_for_an_uninstall(&mut c, script, args);
    let o = c.output().unwrap();
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    Run { status: o.status.code().unwrap_or(-1), out }
}

/// uninstall 會看家目錄的 `.ssh` 裡還有沒有別的安裝在用同一把金鑰：測試裡的家目錄是安裝自己的資料夾，不是這台機器真的那個。
/// An uninstall looks in the home's `.ssh` for other installs that still use the key: in a test that home is the
/// install's own folder, never this machine's real one.
fn own_home_for_an_uninstall(c: &mut Command, script: &Path, args: &[&str]) {
    if args.first() == Some(&"uninstall") {
        if let Some(dir) = script.parent() {
            c.env("HOME", dir);
        }
    }
}

// 多執行緒：腳本（curl、ssh）是同步跑的，lab 的 HTTP listener 與 gateway 得在別的 worker 上回應。
// Multi-threaded: the script runs synchronously (curl, ssh); the lab's HTTP listener and gateway answer on other workers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_join_script_checks_joins_and_uninstalls_for_real() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() {
        eprintln!("skipping: needs /bin/sh and curl");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    // 「這台裝置」的 sshd：帳號 = 跑測試的使用者（腳本沒有 root 時只能設定自己的帳號），它的 authorized_keys 由腳本寫
    // （服務金鑰），所以一開始沒有金鑰。/ "This device's" sshd: the account is the user running the test (without root
    // the script only sets up its own account); the script itself writes the service key there, so it starts empty.
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("pi", &[(me.as_str(), &[])], false).await;
    let my_home = pi.account_home(&me);
    let auth_keys = my_home.join(".ssh").join("authorized_keys");

    // 真的 HTTP listener：腳本用 curl 連它；Host header 決定 TELEPY_URL 與 GATEWAY_HOST（127.0.0.1）。
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    let fetched = Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap();
    assert!(fetched.success());
    let text = std::fs::read_to_string(&script).unwrap();
    assert!(text.starts_with("#!/bin/sh\n") && text.contains(&format!("TELEPY_URL='{base}'")), "{}", &text[..300]);
    assert!(text.lines().last().unwrap().starts_with("# telepy-sha256: "), "the served script ends with its checksum");
    let bin = stub_bin(&dir);
    let ssh_dir = dir.join("ssh");
    let common_args = ["--ssh-port", &pi.port.to_string(), "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--no-compat"];

    // 壞掉的下載被抓到。開頭掉字（路由器上發生過的那種）由下載指令裡的 `sh -n` 擋下；內文掉字由腳本自己的校驗碼擋下，
    // 兩者都不是莫名的 ash 語法錯誤。/ A damaged download is caught: damage at the top by the `sh -n` of the download
    // command, damage in the body by the script's own checksum — neither as a baffling syntax error.
    let damaged_top = dir.join("damaged-top.sh");
    std::fs::write(&damaged_top, text.replacen("# Telepy: join this machine", "in this machine", 1)).unwrap();
    assert!(!Command::new("/bin/sh").arg("-n").arg(&damaged_top).output().unwrap().status.success(), "sh -n refuses the damaged head");
    assert!(Command::new("/bin/sh").arg("-n").arg(&script).output().unwrap().status.success(), "sh -n accepts the real script");
    let damaged = dir.join("damaged.sh");
    std::fs::write(&damaged, text.replacen("Preflight passed. This machine", "Preflight passed This machine", 1)).unwrap();
    let r = run_script(&damaged, &bin, &["--check"]);
    assert!(r.status != 0 && r.out.contains("damaged or incomplete"), "{}", r.out);
    // CRLF：sh 在第一個 `set -eu` 就停了（腳本自己來不及說明），`sh -n` 一樣擋下來。/ CRLF stops sh at the first line already.
    let crlf = dir.join("crlf.sh");
    std::fs::write(&crlf, text.replace('\n', "\r\n")).unwrap();
    assert!(!Command::new("/bin/sh").arg("-n").arg(&crlf).output().unwrap().status.success(), "sh -n refuses CRLF");
    assert!(run_script(&crlf, &bin, &["--check"]).status != 0);

    // --check：不用 token，偵測 + host key 嚴格握手 + gateway 探測。/ Preflight without a token.
    let r = run_script(&script, &bin, &[&["--check"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("Preflight passed") && r.out.contains("verified by a strict handshake") && r.out.contains("ssh client       OpenSSH_"), "{}", r.out);
    assert!(r.out.contains(&format!("gateway          telepy@127.0.0.1:{}", lab.gw_port)) && r.out.contains("host key pinned: yes"), "{}", r.out);
    assert!(r.out.contains("handshake with ServerAliveInterval=30 completed"), "a healthy ssh keeps SSH keepalives: {}", r.out);
    assert!(!ssh_dir.exists(), "--check writes nothing");
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&alice.token)).await.json["tunnels"].as_array().unwrap().len(), 0, "--check registers nothing");

    // --auto：載體先是這台機器的預編 telepy-carrier（從 lab 的快取下載、核對 sha256），沒有就 python3，再沒有就只走 SSH 的
    // port；同一套探測經載體跑（先 SSH 的 port）。/ --auto: the prebuilt carrier first (downloaded from the lab's cache,
    // sha256 checked), else python3, else the SSH port only; the same probes run through it.
    let cached = cache_carrier(&lab.app);
    let r = run_script(&script, &bin, &[&["--check", "--auto"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    if let Some(target) = cached {
        assert!(r.out.contains(&format!("transport: automatic, the SSH port 127.0.0.1:{} first", lab.gw_port)) && r.out.contains(&format!("carrier: telepy-carrier ({target}, checksum verified)")), "{}", r.out);
        assert!(r.out.contains("  web port         telepy-carrier"), "{}", r.out);
    } else if common::lab::have("python3") {
        assert!(r.out.contains(&format!("transport: automatic, the SSH port 127.0.0.1:{} first", lab.gw_port)) && r.out.contains("carrier: python3"), "{}", r.out);
        assert!(r.out.contains("no telepy-carrier for") || r.out.contains("trying python3"), "no cached binary: says so and falls back: {}", r.out);
    } else {
        assert!(r.out.contains("no prebuilt telepy-carrier for") && r.out.contains("the tunnel uses the SSH port only"), "{}", r.out);
    }
    assert!(r.out.contains("Preflight passed") && r.out.contains("handshake with ServerAliveInterval=30 completed"), "{}", r.out);
    assert!(!ssh_dir.exists(), "--check writes nothing");
    // 不帶 --auto 也一樣：腳本的預設就是自動（2026-12-10 起）。/ Without --auto it is the same: the script defaults to automatic.
    let plain = run_script(&script, &bin, &[&["--check"][..], &common_args[..]].concat());
    assert_eq!(plain.status, 0, "{}", plain.out);
    assert!(cached.is_none() && !common::lab::have("python3") || plain.out.contains(&format!("transport: automatic, the SSH port 127.0.0.1:{} first", lab.gw_port)), "{}", plain.out);
    // --carrier python 強制 python3；--carrier binary 在沒有預編 binary 的機器上就只走 SSH 的 port。/ --carrier python / binary.
    if common::lab::have("python3") {
        let r = run_script(&script, &bin, &[&["--check", "--auto", "--carrier", "python"][..], &common_args[..]].concat());
        assert_eq!(r.status, 0, "{}", r.out);
        assert!(r.out.contains("carrier: python3") && !r.out.contains("carrier: telepy-carrier"), "{}", r.out);
    }
    let r = run_script(&script, &bin, &[&["--check", "--auto", "--carrier", "nope"][..], &common_args[..]].concat());
    assert!(r.status != 0 && r.out.contains("--carrier must be auto, binary or python"), "{}", r.out);

    // 錯的 port：清楚說沒有 SSH server 在那裡，而不是叫人裝 openssh-server。/ A wrong port is reported as "nothing answers there".
    let r = run_script(&script, &bin, &["--check", "--ssh-port", "1", "--ssh-dir", ssh_dir.to_str().unwrap()]);
    assert!(r.status != 0 && r.out.contains("no SSH server answers on 127.0.0.1:1") && !r.out.contains("apt install"), "{}", r.out);

    // 真的加入，只走 SSH 的 port（--via-ssh；預設是自動）。/ The real join, the SSH port only (--via-ssh; the default is automatic).
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt-lab", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap().to_string();
    // 這次從檔案讀 token（Telepy 代跑時就這樣交給它）：讀完就刪。/ This time the token comes from a file (how Telepy
    // hands it over when it runs the join itself): removed once read.
    let token_file = dir.join("join-token");
    std::fs::write(&token_file, format!("{token}\n")).unwrap();
    let r = run_script(&script, &bin, &["--token", &token, "--token-file", token_file.to_str().unwrap()]);
    assert!(r.status != 0 && r.out.contains("can't be used together"), "{}", r.out);
    let link = dir.join("join-token-link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&token_file, &link).unwrap();
    let r = run_script(&script, &bin, &["--token-file", link.to_str().unwrap()]);
    assert!(r.status != 0 && r.out.contains("is a symbolic link") && token_file.exists(), "{}", r.out);
    let r = run_script(&script, &bin, &[&["--check", "--token-file", token_file.to_str().unwrap()][..], &common_args[..]].concat());
    assert!(token_file.exists(), "--check leaves the token file alone: {}", r.out);
    // 只有一個 token 會上指令列的 wget：不用它，什麼都不裝（token 檔已經讀掉）。/ Only a wget that would put the token on
    // its command line: not used, nothing installed (the token file is read by then).
    let poor = dir.join("no-curl-bin");
    std::fs::create_dir_all(&poor).unwrap();
    for from in ["/usr/sbin", "/sbin", "/usr/bin", "/bin"] {
        for e in std::fs::read_dir(from).into_iter().flatten().flatten().filter(|e| !["curl", "wget", "uclient-fetch"].iter().any(|n| e.file_name() == *n)) {
            let _ = std::os::unix::fs::symlink(e.path(), poor.join(e.file_name()));
        }
    }
    let wget = poor.join("wget");
    let wget_said = dir.join("wget.args");
    std::fs::write(&wget, format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\necho 'Usage: wget [--post-data STR] URL'\n", wget_said.display())).unwrap();
    std::fs::set_permissions(&wget, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
    let other = dir.join("other-token");
    std::fs::write(&other, "tpj_unused\n").unwrap();
    let o = Command::new("/bin/sh").arg(&script).args(["--token-file", other.to_str().unwrap(), "--via-ssh"]).args(common_args).env("PATH", &poor).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(!o.status.success() && said.contains("wget has no --post-file") && said.contains("nothing was installed"), "{said}");
    assert!(!std::fs::read_to_string(&wget_said).unwrap().contains("tpj_") && !ssh_dir.exists(), "{said}");
    // 這台裝置上還有舊名稱的安裝在跑（`telepy-tunnel-<編號>`，連的是這台伺服器）：新服務啟動之後它才走。迴圈自己的檔案
    // 不見了就結束，所以測試中途失敗也不會留下它。
    // An install under the older names is still running on this device (`telepy-tunnel-<number>`, dialling this server):
    // it goes after the new service was started. The loop ends when its own file is gone, so a failed test leaves none.
    std::fs::create_dir_all(dir.join("old")).unwrap();
    std::fs::create_dir_all(&ssh_dir).unwrap();
    std::fs::set_permissions(&ssh_dir, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700)).unwrap();
    write_exec(&dir.join("old/ssh"), "#!/bin/sh\nexec sleep 300\n");
    let older = ssh_dir.join("telepy-tunnel-1.sh");
    write_exec(
        &older,
        &format!(
            "#!/bin/sh\nwhile [ -f \"$0\" ]; do\n    '{old}/ssh' -NT -i '{s}/telepy_tunnel_ed25519' -p {port} -R 0:localhost:22 telepy@127.0.0.1\n    sleep 10\ndone\n",
            old = dir.join("old").display(),
            s = ssh_dir.display(),
            port = lab.gw_port
        ),
    );
    let older_helper = ssh_dir.join("telepy-ws-1.sh");
    std::fs::write(&older_helper, "#!/bin/sh\n").unwrap();
    std::fs::write(dir.join("crontab.txt"), format!("@reboot {} >/dev/null 2>&1\n", older.display())).unwrap();
    let mut older_loop = Command::new(&older).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let older_client = (0..150)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            let c = String::from_utf8_lossy(&Command::new("pgrep").args(["-P", &older_loop.id().to_string()]).output().unwrap().stdout).trim().to_string();
            (!c.is_empty()).then_some(c)
        })
        .expect("the older loop started its client");
    let r = run_script(&script, &bin, &[&["--token-file", token_file.to_str().unwrap(), "--via-ssh"][..], &common_args[..]].concat());
    let older_gone = ended(&older_loop.id().to_string()) && ended(&older_client);
    let _ = older_loop.kill();
    let _ = older_loop.wait();
    assert_eq!(r.status, 0, "{}", r.out);
    let (started, removed) = (r.out.find("Starting the tunnel"), r.out.find("removed the earlier install of this tunnel (telepy-tunnel-1)"));
    assert!(matches!((started, removed), (Some(a), Some(b)) if a < b), "the older install goes after the new service was started: {}", r.out);
    assert!(older_gone && !older.exists() && !older_helper.exists(), "the older loop, its client and its files are gone: {}", r.out);
    assert!(!token_file.exists(), "the token file is removed once read");
    assert_eq!(token_in_curl_args(&dir), None, "the token never went on curl's command line");
    for needle in ["registered as wrt-lab", "added the service key to", "login verified         yes", "starts at boot         yes (loop", "process running        yes", "tunnel connected       yes"] {
        assert!(r.out.contains(needle), "missing {needle:?} in:\n{}", r.out);
    }
    let r_status = app.get(&format!("/api/join/{token}/status"), None).await;
    assert!(r_status.text.contains("PHASE=verified"), "{}", r_status.text);
    let tunnel_id: i64 = r_status.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    assert_eq!(tunnel_id, 1, "the older install planted above was named after this number");
    // 服務金鑰真的進了 lab 機器那個帳號的檔案；Telepy 真的登入過。/ The service key is in the account's file; Telepy really logged in.
    let ak = std::fs::read_to_string(&auth_keys).unwrap();
    assert_eq!(ak.lines().filter(|l| l.starts_with("ssh-ed25519 ")).count(), 1, "{ak}");
    assert!(pi.logins().iter().any(|l| l.user == me), "Telepy's verification login reached the device");
    // 設定檔：這個安裝的每個值都在這裡（服務讀的就是它），加上裝了什麼、哪裡、以誰執行；沒有 token。
    // The settings file: every value of the install (the service reads it), plus what, where, as whom; no token.
    let record = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "install")).expect("settings file");
    let rec = std::fs::read_to_string(&record).unwrap();
    for needle in ["FORMAT=1\n", "SERVICE=loop\n", "CLIENT=openssh\n", "WAY=ssh\n", "GATEWAY_USER=telepy\n", &format!("GATEWAY_PORT={}\n", lab.gw_port), "KEY_FORMAT=openssh\n", "KEEPALIVE=30\n", "KEEPALIVE_COUNT=3\n", &format!("AUTHORIZED_KEYS={}\n", auth_keys.display()), &format!("TUNNEL_ID={tunnel_id}\n")] {
        assert!(rec.contains(needle), "missing {needle:?} in the settings:\n{rec}");
    }
    assert!(!rec.contains("CARRIER=") && !rec.contains("WS_URL="), "the SSH port only: no carrier in the settings\n{rec}");
    assert!(!rec.contains(&token) && !r.out.contains(&token[5..]), "neither the settings nor the output shows the token");
    let conf = telepy_server::device_install::conf::Conf::parse(&rec);
    assert_eq!(conf.check(), Ok(()), "{rec}");
    // 版面跟 Telepy 從伺服器重裝寫的一樣：Conf::render 的分組與順序（服務那幾行在 Telepy 的那組）。
    // The same layout a reinstall from Telepy leaves: Conf::render's groups and order (the service lines in Telepy's).
    assert_eq!(conf.render(), rec, "the join's settings are laid out as Conf::render lays them out");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&record).unwrap().permissions().mode() & 0o777, 0o600);
    // Telepy 記下了腳本偵測到的環境。/ Telepy recorded what the script found.
    let view = app.get(&format!("/api/reverse/server/{tunnel_id}/device-install"), Some(&alice.token)).await;
    let summary = view.json["join"]["summary"].as_str().unwrap_or("");
    assert!(summary.contains("OpenSSH_") && summary.contains("loop") && summary.contains("keepalive ssh"), "{}", view.text);
    let crontab = std::fs::read_to_string(dir.join("crontab.txt")).unwrap();
    assert!(crontab.contains("@reboot") && crontab.contains(".sh"), "{crontab}");
    // 裝置上不留 log：沒有 log 檔，迴圈與 crontab 都不往檔案寫，輸出有講怎麼看訊息。
    // No log is kept on the device: no log file, neither the loop nor crontab writes to one, and the output says how to see the messages.
    let files: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!files.iter().any(|f| f.ends_with(".log")), "{files:?}");
    assert!(!crontab.contains(".log") && crontab.contains(">/dev/null 2>&1") && r.out.contains("Logs: none kept on this device."), "{crontab}\n{}", r.out);
    // 啟動腳本：每台機器逐位元組相同（加入腳本填變數時不能動到它），會變的值一個都不在裡面。
    // The launcher: byte for byte the same on every machine (filling in the join script's variables must not touch
    // it), with none of the values in it.
    let record_stem = record.file_stem().unwrap().to_string_lossy().into_owned();
    let launcher = ssh_dir.join(format!("{record_stem}.sh"));
    let runner = std::fs::read_to_string(&launcher).unwrap();
    assert!(runner == telepy_server::device_install::conf::LAUNCHER, "the launcher on the device is not the one file:\n{runner}");
    assert!(!runner.contains(&lab.gw_port.to_string()) && !runner.contains(".log"), "{runner}");
    // 它會跑的指令，問它就知道；登入名稱帶著安裝代號。/ What it runs, by asking it; the login name carries the install id.
    let shown = run_script(&launcher, &bin, &["show"]);
    let install_id = record_stem.trim_start_matches("telepy-");
    assert!(shown.status == 0 && shown.out.contains(&format!(" -p {} -R 0:127.0.0.1:{} telepy-{install_id}@127.0.0.1", lab.gw_port, pi.port)), "{}", shown.out);
    assert!(files.iter().all(|f| !f.ends_with("-uninstall.sh") && !f.ends_with("-ws.sh")), "no uninstall script and no wrapper any more: {files:?}");

    // 在同一個安裝上再跑一次（同一把金鑰 = 同一條通道、同一個代號）：照樣裝得起來，手加在「這台機器的」那一段的設定留著，
    // 只有一個 client 在跑。/ The join run again over the same install (the same key = the same tunnel and id): it
    // installs as before, a line added by hand to the machine's part of the settings stays, and one client runs.
    {
        let mut edited = std::fs::read_to_string(&record).unwrap();
        edited.push_str("ARG=-o\nARG=LogLevel=ERROR\n");
        std::fs::write(&record, edited).unwrap();
        // 已經有的通道：設定等驗證通過才改。先把連線方式改成別的，驗證通過後應該回到這次裝的 ssh。
        // An existing tunnel takes its settings once verified: the way in is set to something else first, and the
        // verified re-run puts back the ssh it installed.
        telepy_server::db::tunnels::set_way_in(&app.state.db, tunnel_id, "websocket").await.unwrap();
        let again = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt-lab-again", "key_list": "empty"})).await;
        let token_again = again.json["token"].as_str().unwrap().to_string();
        // 這次用相對的 --ssh-dir（從 dir 執行）：服務從 / 啟動，所以腳本要把它變成絕對路徑。
        // This time a relative --ssh-dir (run from dir): services start from /, so the script makes it absolute.
        let relative: Vec<&str> = common_args.iter().map(|a| if *a == ssh_dir.to_str().unwrap() { "ssh" } else { *a }).collect();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new("/bin/sh").arg(&script).args([&["--token", &token_again, "--via-ssh"][..], &relative[..]].concat()).current_dir(&dir).env("PWD", &dir).env("PATH", path).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
        let r = Run { status: o.status.code().unwrap_or(-1), out: format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) };
        assert_eq!(r.status, 0, "{}", r.out);
        let cron = std::fs::read_to_string(dir.join("crontab.txt")).unwrap();
        assert!(cron.lines().filter(|l| l.contains("@reboot")).all(|l| l.contains(&format!("@reboot /bin/sh '{}/", ssh_dir.display()))) && cron.matches("@reboot").count() == 1, "one @reboot line, naming the folder absolutely: {cron}");
        for needle in ["registered as wrt-lab", "kept from the earlier settings of this install: ARG=-o ARG=LogLevel=ERROR", "login verified         yes", "process running        yes"] {
            assert!(r.out.contains(needle), "missing {needle:?} in:\n{}", r.out);
        }
        let way_in = telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap().way_in;
        assert_eq!(way_in.as_deref(), Some("ssh"), "the verified re-run applied its settings");
        let rec = std::fs::read_to_string(&record).unwrap();
        assert!(rec.contains("ARG=-o\nARG=LogLevel=ERROR\n") && rec.matches("FORMAT=1\n").count() == 1, "{rec}");
        let shown = run_script(&launcher, &bin, &["show"]);
        assert!(shown.out.contains(" -o LogLevel=ERROR "), "{}", shown.out);
        let clients = Command::new("pgrep").arg("-f").arg(format!("UserKnownHostsFile={}", ssh_dir.display())).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&clients.stdout).lines().count(), 1, "one client after the re-run");
    }

    // --auto 真的加入：載體與包裝腳本放在金鑰旁、事實說裝了哪種、服務的 ssh 帶 ProxyCommand。
    // A real --auto join: the carrier and its wrapper next to the key, the facts say which one, the service's ssh has the ProxyCommand.
    if cached.is_some() || common::lab::have("python3") {
        let ticket2 = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt-lab-auto", "key_list": "empty", "transport": "auto"})).await;
        let token2 = ticket2.json["token"].as_str().unwrap().to_string();
        let auto_dir = dir.join("ssh-auto");
        let pi_port = pi.port.to_string();
        let auto_args = ["--ssh-port", &pi_port, "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--ssh-dir", auto_dir.to_str().unwrap(), "--auto"];
        // 網站設定的載體 User-Agent 進包裝腳本（export，舊載體忽略）。/ The site's carrier User-Agent goes into the wrapper.
        app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": "Corp-Allowed/3.1 (lab; x)"})).await;
        let r = run_script(&script, &bin, &[&["--token", &token2][..], &auto_args[..]].concat());
        app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": ""})).await;
        assert_eq!(r.status, 0, "{}", r.out);
        assert!(r.out.contains("login verified         yes") && r.out.contains("the tunnel will connect through ws://"), "{}", r.out);
        let names: Vec<String> = std::fs::read_dir(&auto_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.ends_with("-ws.sh")), "no wrapper: the launcher is the ProxyCommand: {names:?}");
        let rec2 = std::fs::read_to_string(auto_dir.join(names.iter().find(|n| n.ends_with(".install")).unwrap())).unwrap();
        let st2 = app.get(&format!("/api/join/{token2}/status"), None).await;
        let tid2: i64 = st2.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
        let view2 = app.get(&format!("/api/reverse/server/{tid2}/device-install"), Some(&alice.token)).await;
        let carrier_fact = view2.json["join"]["facts"]["carrier"].as_str().unwrap_or("").to_string();
        if let Some(target) = cached {
            assert!(names.iter().any(|n| n.ends_with("-ws.bin")) && !names.iter().any(|n| n.ends_with("-ws.py")), "the binary, not the script: {names:?}");
            assert!(rec2.contains("-ws.bin\n") && rec2.contains("WAY=auto\n") && !rec2.contains("CARRIER_ARG="), "{rec2}");
            assert_eq!(carrier_fact, format!("binary {target}"), "{}", view2.text);
        } else {
            assert!(names.iter().any(|n| n.ends_with("-ws.py")), "{names:?}");
            assert!(rec2.contains("python3\n") && rec2.contains("-ws.py\n") && rec2.contains("CARRIER_ARG="), "{rec2}");
            assert_eq!(carrier_fact, "python3", "{}", view2.text);
        }
        // 網址、先試的 SSH port 與 User-Agent 都在設定檔；啟動腳本照它組出載體的指令。
        // The URL, the SSH port to try first and the User-Agent are in the settings; the launcher builds the carrier's command from them.
        assert!(rec2.contains("WS_URL=ws://") && rec2.contains("USER_AGENT=Corp-Allowed/3.1%20%28lab%3B%20x%29\n"), "{rec2}");
        let launcher2 = auto_dir.join(names.iter().find(|n| n.ends_with(".sh")).unwrap());
        assert!(std::fs::read_to_string(&launcher2).unwrap() == telepy_server::device_install::conf::LAUNCHER, "the same launcher as the other install's");
        let shown2 = run_script(&launcher2, &bin, &["show"]);
        assert!(shown2.out.contains(" carrier ") && shown2.out.contains(&format!("--tcp 127.0.0.1:{} ws://", lab.gw_port)), "{}", shown2.out);
        let gone = run_script(&launcher2, &bin, &["uninstall"]);
        assert_eq!(gone.status, 0, "{}", gone.out);
        // 沒人說要動金鑰（也不在終端機前）：兩樣都留著，並說怎麼自己拿掉、Telepy 那邊還列著這條通道。
        // Nobody said to take the keys (and this is no terminal): both stay, with how to remove them and a word
        // that Telepy still lists the tunnel.
        assert!(gone.out.contains("Kept Telepy's login key in") && gone.out.contains("Kept the key"), "{}", gone.out);
        let left: Vec<String> = std::fs::read_dir(&auto_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with("telepy_tunnel_")).collect();
        assert!(left.is_empty(), "everything but the key is gone: {left:?}");
    }

    // 啟動腳本的 uninstall --keys：隧道斷、迴圈停、crontab 行走、設定檔與 known_hosts 刪；加入時寫進 authorized_keys 的
    // 那一行（設定檔記著原文）與通道自己的金鑰也拿掉，檔案裡其他行不變。
    // The launcher's uninstall --keys: the tunnel drops, the loop stops, the crontab line and the settings go; the line
    // the join wrote into authorized_keys (the settings hold it as written) and the tunnel's own key go too, and the
    // file's other lines stay as they were.
    let uninstall = launcher.clone();
    let settings = std::fs::read_to_string(&record).unwrap();
    let login_line = settings.lines().find_map(|l| l.strip_prefix("AUTHORIZED_KEYS_LINE=")).expect("the settings record Telepy's line in authorized_keys").to_string();
    let auth_before = std::fs::read_to_string(&auth_keys).unwrap();
    assert!(login_line.starts_with("ssh-ed25519 ") && auth_before.lines().filter(|l| *l == login_line).count() == 1, "{login_line}\n{auth_before}");
    std::fs::write(&auth_keys, format!("{auth_before}ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMineMineMineMineMineMineMineMineMineMineMine me@laptop\n")).unwrap();
    let r = run_script(&uninstall, &bin, &["uninstall", "--keys"]);
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("Removed Telepy's login key from") && r.out.contains("Deleted the key"), "{}", r.out);
    // uninstall 停掉服務後跟 Telepy 說了一聲（真的 ssh 連真的 gateway）：通道還在，只是記著「在裝置上被移除了」。
    // Once the service was stopped the uninstall told Telepy (the real ssh to the real gateway): the tunnel is still
    // there, marked as removed on its device.
    assert!(r.out.contains("Telepy was told that the tunnel was removed here"), "{}", r.out);
    let left = telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().expect("the tunnel is not deleted");
    assert!(left.left_at.is_some() && left.left_from.as_deref() == Some("127.0.0.1"), "{left:?}");
    let auth_after = std::fs::read_to_string(&auth_keys).unwrap();
    let expected: String = format!("{auth_before}ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMineMineMineMineMineMineMineMineMineMineMine me@laptop\n").lines().filter(|l| *l != login_line).map(|l| format!("{l}\n")).collect();
    assert_eq!(auth_after, expected, "only Telepy's line left the file");
    let port = u16::try_from(telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap().reverse_port).unwrap();
    for _ in 0..100 {
        if !app.state.status.listen_ports().contains(&port) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!app.state.status.listen_ports().contains(&port), "the tunnel dropped after the uninstall");
    assert!(!record.exists() && !uninstall.exists(), "the settings and the launcher are removed");
    let left: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("telepy")).collect();
    assert!(left.is_empty(), "nothing of Telepy's is left, the key and its public half included: {left:?}");
    assert!(!std::fs::read_to_string(dir.join("crontab.txt")).unwrap().contains("@reboot"), "the crontab line is gone");
}

/// PATH 裡沒有任何 ssh 工具（`ssh`、`ssh-keygen`、`ssh-keyscan`、`dbclient`）：系統目錄的其他程式都連過來，只拿掉它們。
/// A PATH without any ssh tool: every other program of the system directories is linked in, the ssh ones left out.
fn path_without_ssh(dir: &Path) -> PathBuf {
    path_without(dir, &["ssh", "dbclient", "dropbear"])
}

/// 系統的工具，名稱以這幾個字開頭的除外。/ The system's tools, but those whose names start with one of these.
fn path_without(dir: &Path, hidden: &[&str]) -> PathBuf {
    let tools = dir.join(format!("no-{}-bin", hidden.first().copied().unwrap_or_default()));
    std::fs::create_dir_all(&tools).unwrap();
    for sys in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        let Ok(entries) = std::fs::read_dir(sys) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden.iter().any(|h| name.starts_with(h)) || tools.join(&name).exists() {
                continue;
            }
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(e.path(), tools.join(&name));
        }
    }
    tools
}

fn run_with_path(script: &Path, path: &str, args: &[&str]) -> Run {
    let mut c = Command::new("/bin/sh");
    c.arg(script).args(args).env("PATH", path).env_remove("SUDO_USER").env_remove("HTTPS_PROXY").env_remove("https_proxy").stdin(Stdio::null());
    own_home_for_an_uninstall(&mut c, script, args);
    let o = c.output().unwrap();
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    Run { status: o.status.code().unwrap_or(-1), out }
}

/// 裝置上沒有任何 SSH client（也沒有 ssh-keygen / ssh-keyscan），但 Telepy 有這台機器的 telepy-carrier：腳本選內建的
/// client，用它自己的 `keygen` 做金鑰、用 `tunnel --probe` 讀與驗 host key、探 gateway，服務直接跑 `telepy-carrier
/// tunnel`，Telepy 真的經它登入裝置；`--check --client builtin` 也走同一條。
/// No SSH client on the device (no ssh-keygen / ssh-keyscan either) but Telepy has a telepy-carrier for it: the script
/// picks the built-in client, makes the key with its `keygen`, reads and verifies the host key and probes the gateway
/// with `tunnel --probe`, the service runs `telepy-carrier tunnel`, and Telepy really logs in through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_any_ssh_client_the_join_uses_the_built_in_one() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() {
        eprintln!("skipping: needs /bin/sh and curl");
        return;
    }
    let Some(target) = cache_carrier(&lab.app) else {
        eprintln!("skipping: no built telepy-carrier (cargo build in src/carrier) or no carrier for this platform");
        return;
    };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("wrt", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-builtin");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let stubs = stub_bin(&dir);
    let tools = path_without_ssh(&dir);
    let path = format!("{}:{}", stubs.display(), tools.display());
    assert!(Command::new("/bin/sh").args(["-c", "command -v ssh || command -v ssh-keygen || command -v dbclient"]).env("PATH", &path).output().unwrap().stdout.is_empty(), "no ssh tool on that PATH");
    let ssh_dir = dir.join("ssh");
    let pi_port = pi.port.to_string();
    let common_args = ["--ssh-port", &pi_port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop"];

    // --check：選了內建的 client，host key 由它讀、由它嚴格驗證；gateway 也由它探，沒有 compat 模式。
    // --check: the built-in client is chosen, reads and strictly verifies the host key, probes the gateway; no compat mode.
    for extra in [&[][..], &["--client", "builtin"][..]] {
        let r = run_with_path(&script, &path, &[&["--check"][..], extra, &common_args[..]].concat());
        assert_eq!(r.status, 0, "{}", r.out);
        assert!(r.out.contains("ssh client       builtin (telepy-carrier") && r.out.contains(target), "{}", r.out);
        assert!(r.out.contains("from telepy-carrier tunnel --probe: verified by a strict handshake"), "{}", r.out);
        assert!(r.out.contains("key tool: telepy-carrier keygen") && r.out.contains("handshake completed over the ssh port"), "{}", r.out);
        assert!(!r.out.contains("compat mode"), "{}", r.out);
    }
    assert!(!ssh_dir.exists(), "--check writes nothing");
    // 網站設定的 User-Agent：這個內建 client 認得 --user-agent，經載體的探測照樣通。
    // The site's User-Agent: this built-in client knows --user-agent, and the probe through it still works.
    app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": "Corp-Allowed/3.1 (lab; x)"})).await;
    let r = run_with_path(&script, &path, &[&["--check", "--auto"][..], &common_args[..]].concat());
    app.post("/api/site/settings", Some(&lab.admin_token), json!({"carrier_user_agent": ""})).await;
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("handshake completed") && !r.out.contains("predates the site's User-Agent"), "{}", r.out);
    // 指定 OpenSSH 卻沒有：說清楚。/ Asking for OpenSSH without one says so.
    let r = run_with_path(&script, &path, &[&["--check", "--client", "openssh"][..], &common_args[..]].concat());
    assert!(r.status != 0 && r.out.contains("no OpenSSH client found"), "{}", r.out);

    // OpenWrt 25.12：`ssh-keygen` 是 Dropbear 的連結，收下同樣的參數、寫出 Dropbear 格式的金鑰（內建 client 讀不了，以前加入
    // 到最後連不上）。不能用它；前一次用它做壞的那把移到 Dropbear 的檔名，做一把新的。
    // OpenWrt 25.12: `ssh-keygen` is a link to Dropbear, takes the same options and writes a Dropbear-format key (the
    // built-in client can't read it, and a join used to end without a tunnel). It is not used, and a key an earlier join
    // made with it goes to the Dropbear name while a new one is made.
    write_exec(&stubs.join("ssh-keygen"), "#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do case \"$1\" in -f) out=$2; shift ;; -\\?) echo 'Usage: ssh-keygen -t <type> -f <filename> [-s bits]'; exit 1 ;; esac; shift; done\nprintf 'DROPBEAR-FORMAT' > \"$out\"\n");
    write_exec(&stubs.join("dropbearkey"), "#!/bin/sh\n[ \"$1 $2\" = '-y -f' ] && grep -q '^DROPBEAR-FORMAT' \"$3\" && echo 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDROPBEARDROPBEARDROPBEARDROPBEARDROPBEAR x'\n");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    std::fs::write(ssh_dir.join("telepy_tunnel_ed25519"), "DROPBEAR-FORMAT").unwrap();
    std::fs::write(ssh_dir.join("telepy_tunnel_ed25519.pub"), "ssh-ed25519 AAAASTALE x\n").unwrap();
    std::fs::write(ssh_dir.join("telepy_tunnel_dropbear"), "DROPBEAR-FORMAT an older one").unwrap();

    // 真的加入，只走 SSH 的 port（--via-ssh；預設是自動）。/ The real join, the SSH port only (--via-ssh; the default is automatic).
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt-builtin", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap().to_string();
    let r = run_with_path(&script, &path, &[&["--token", &token, "--via-ssh"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    for needle in ["created", "(telepy-carrier keygen)", "registered as wrt-builtin", "the built-in client runs from", "login verified         yes", "process running        yes"] {
        assert!(r.out.contains(needle), "missing {needle:?} in:\n{}", r.out);
    }
    let st = app.get(&format!("/api/join/{token}/status"), None).await;
    assert!(st.text.contains("PHASE=verified"), "{}", st.text);
    let tunnel_id: i64 = st.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let ticket_now = app.get(&format!("/api/reverse/join/{}", ticket.json["id"].as_str().unwrap()), Some(&alice.token)).await;
    assert!(ticket_now.json["facts"]["client"].as_str().unwrap_or("").starts_with("builtin"), "{}", ticket_now.text);
    let view = app.get(&format!("/api/reverse/server/{tunnel_id}/device-install"), Some(&alice.token)).await;
    assert!(view.json["join"]["facts"]["client"].as_str().unwrap_or("").starts_with("builtin"), "{}", view.text);
    assert!(view.json["join"]["facts"]["compat"].is_null(), "no compat mode: {}", view.text);
    let names: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let rec = std::fs::read_to_string(ssh_dir.join(names.iter().find(|n| n.ends_with(".install")).unwrap())).unwrap();
    for needle in ["CLIENT=builtin\n", "KEY_FORMAT=openssh\n", "KEEPALIVE=30\n", "WAY=ssh\n", "-ws.bin\n"] {
        assert!(rec.contains(needle), "missing {needle:?} in the settings:\n{rec}");
    }
    assert_eq!(telepy_server::device_install::conf::Conf::parse(&rec).render(), rec, "laid out as Conf::render lays it out");
    assert!(names.iter().any(|n| n.ends_with("-ws.bin")) && !names.iter().any(|n| n.ends_with("-ws.sh")), "the client binary, no wrapper: {names:?}");
    // 內建 client 的指令也由同一支啟動腳本從設定檔組出來。/ The built-in client's command comes from the same launcher and settings.
    let launcher = ssh_dir.join(names.iter().find(|n| n.ends_with(".sh")).unwrap());
    assert!(std::fs::read_to_string(&launcher).unwrap() == telepy_server::device_install::conf::LAUNCHER);
    let runner = run_with_path(&launcher, &path, &["show"]).out;
    assert!(runner.contains("-ws.bin tunnel --identity ") && runner.contains(" --user telepy-") && runner.contains(&format!("--server 127.0.0.1:{}", lab.gw_port)) && runner.contains(&format!("--forward 0:127.0.0.1:{}", pi.port)), "{runner}");
    // 金鑰是 OpenSSH 格式（之後裝了 OpenSSH 也讀得懂）。/ The key is OpenSSH format.
    assert!(std::fs::read_to_string(ssh_dir.join("telepy_tunnel_ed25519")).unwrap().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    // 兩把舊的都還在：Dropbear 的檔名已經有人，就放旁邊，不蓋掉。/ Both older keys are still there: Dropbear's name was
    // taken, so this one went beside it and replaced nothing.
    for (file, was) in [("telepy_tunnel_dropbear", "DROPBEAR-FORMAT an older one"), ("telepy_tunnel_ed25519.dropbear", "DROPBEAR-FORMAT")] {
        assert_eq!(std::fs::read_to_string(ssh_dir.join(file)).unwrap(), was, "{file}");
    }
    assert!(!std::fs::read_to_string(ssh_dir.join("telepy_tunnel_ed25519.pub")).unwrap().contains("STALE"), "the public key is the new one's");

    // 腳本寫的 uninstall：隧道斷、內建 client 與紀錄都走。/ The uninstall: the tunnel drops, the client and the record go.
    let uninstall = launcher.clone();
    let r = run_with_path(&uninstall, &path, &["uninstall"]);
    assert_eq!(r.status, 0, "{}", r.out);
    let port = u16::try_from(telepy_server::db::tunnels::by_id(&app.state.db, tunnel_id).await.unwrap().unwrap().reverse_port).unwrap();
    for _ in 0..100 {
        if !app.state.status.listen_ports().contains(&port) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!app.state.status.listen_ports().contains(&port), "the tunnel dropped after the uninstall");
    let left: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!left.iter().any(|n| n.ends_with("-ws.bin") || n.ends_with(".install")), "{left:?}");
}

/// OpenSSH 一設 `ServerAliveInterval` 就逾時、不設就握手成功（openwrt/openwrt #12574 的樣子；這裡用一個包住真的 ssh 的
/// 替身重現）：沒用 `--client` 指定時，腳本改用自己有 keepalive 計時器的 client，條件是裝置還是同一台（同一把金鑰）。
/// dbclient / dropbearkey / dropbearconvert 用替身（只走 `--check`，不真的連）：OpenSSH 格式的金鑰沒有 dropbearconvert
/// 就留在相容模式並說要裝什麼；轉得出同一把才換 dbclient，轉出別把、或兩個金鑰檔是兩把不同的就不換；裝置原本就是
/// Dropbear 金鑰時先給 dbclient，不去轉格式給內建 client。有內建 client 時新裝置換它，真的加入也走它。
/// `--client openssh` 照舊進相容模式；`--no-compat` 在沒有別的 client 時照舊停下。
/// OpenSSH times out as soon as `ServerAliveInterval` is set and completes without it (the shape of openwrt/openwrt
/// #12574, reproduced by a stand-in wrapping the real ssh): without `--client`, the script hands the tunnel to a client
/// with its own keepalive timer, as long as the device stays the same device (the same key). dbclient, dropbearkey and
/// dropbearconvert are stand-ins (`--check` only, nothing connects): an OpenSSH-format key without dropbearconvert stays
/// on compat mode and names the package; dbclient only when the conversion gives the same key, never when it gives
/// another or when the two key files hold two different keys; a device already known by a Dropbear key goes to dbclient
/// first instead of being converted for the built-in client. With a built-in client a new device takes it, and the real
/// join runs it. `--client openssh` still gets compat mode; `--no-compat` still stops when nothing can take over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_openssh_whose_keepalive_misfires_hands_the_tunnel_to_a_client_with_its_own() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() {
        eprintln!("skipping: needs /bin/sh and curl");
        return;
    }
    let which = |tool: &str| String::from_utf8_lossy(&Command::new("/bin/sh").args(["-c", &format!("command -v {tool}")]).output().unwrap().stdout).trim().to_string();
    let real_ssh = which("ssh");
    if real_ssh.is_empty() || !String::from_utf8_lossy(&Command::new(&real_ssh).arg("-V").output().unwrap().stderr).starts_with("OpenSSH_") {
        eprintln!("skipping: needs OpenSSH");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("mips", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-misfire");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    // 替身 ssh：帶 ServerAliveInterval=30 就像 ppoll 壞掉那樣立刻「逾時」，其他照真的 ssh 跑；ssh-keygen / ssh-keyscan 是真的。
    // The stand-in ssh "times out" at once with ServerAliveInterval=30, like the broken ppoll; anything else is the real ssh.
    let stubs = stub_bin(&dir);
    write_exec(
        &stubs.join("ssh"),
        &format!("#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in ServerAliveInterval=30) echo \"Connection to 127.0.0.1 port 22 timed out\" >&2; exit 255 ;; esac; done\nexec '{real_ssh}' \"$@\"\n"),
    );
    for tool in ["ssh-keygen", "ssh-keyscan"] {
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(which(tool), stubs.join(tool));
    }
    let tools = path_without_ssh(&dir);
    let path = format!("{}:{}", stubs.display(), tools.display());
    assert!(Command::new("/bin/sh").args(["-c", "command -v dbclient"]).env("PATH", &path).output().unwrap().stdout.is_empty(), "no dbclient on that PATH");
    let ssh_dir = dir.join("ssh");
    let pi_port = pi.port.to_string();
    let common_args = ["--ssh-port", &pi_port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop"];

    // 內建 client 用不了（--carrier python）、又沒有 dbclient：相容模式，並說兩個都為什麼不行。
    // No built-in client (--carrier python) and no dbclient: compat mode, saying why for both.
    let r = run_with_path(&script, &path, &[&["--check", "--carrier", "python"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("no other client can take over the keepalive: no built-in client (--carrier python leaves no telepy-carrier to run the tunnel); no dbclient"), "{}", r.out);
    assert!(r.out.contains("compat mode: SSH keepalives are OFF") && r.out.contains("ssh client       OpenSSH"), "{}", r.out);
    // --no-compat 而沒有別的 client：照舊停下。/ --no-compat with no other client: still stops.
    let r = run_with_path(&script, &path, &[&["--check", "--carrier", "python", "--no-compat"][..], &common_args[..]].concat());
    assert!(r.status != 0 && r.out.contains("this build's ssh timeouts misfire"), "{}", r.out);
    // --client openssh：照指定，不換 client。/ --client openssh: as asked, compat mode.
    let r = run_with_path(&script, &path, &[&["--check", "--client", "openssh"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("compat mode: SSH keepalives are OFF") && !r.out.contains("no other client can take over"), "{}", r.out);
    assert!(!ssh_dir.exists(), "--check writes nothing");

    // dbclient 與 Dropbear 工具的替身：假的 Dropbear 金鑰檔第二行就是公鑰；dropbearconvert 照實轉（或在 WRONG 時轉出別把）。
    // Stand-ins for dbclient and the Dropbear tools: a fake Dropbear key file holds its public line on line two;
    // dropbearconvert converts faithfully (or, with WRONG set, gives another key).
    let db_stubs = dir.join("db-bin");
    std::fs::create_dir_all(&db_stubs).unwrap();
    write_exec(&db_stubs.join("dbclient"), "#!/bin/sh\ncase \"$1\" in\n-V) echo 'Dropbear v2022.82' >&2; exit 0 ;;\n-h) printf '%s\\n' '-K <keepalive>  (0 is never, default 0)' '-R <[listenaddr:]listenport:desthost:destport>' >&2; exit 0 ;;\n-o) echo 'ExitOnForwardFailure' >&2; exit 0 ;;\nesac\necho 'dbclient: Connection to telepy@127.0.0.1 exited: No auth methods could be used.' >&2\nexit 1\n");
    write_exec(&db_stubs.join("dropbearkey"), "#!/bin/sh\nif [ \"$1\" = -y ]; then echo 'Public key portion is:'; sed -n 2p \"$3\"; exit 0; fi\nif [ \"$1\" = -t ]; then printf 'FAKE\\nssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINEWNEWNEWNEWNEWNEWNEWNEWNEWNEWNEWNEWNEWNEW\\n' > \"$4\"; exit 0; fi\nexit 1\n");
    let conv_dir = dir.join("conv-bin");
    std::fs::create_dir_all(&conv_dir).unwrap();
    write_exec(&conv_dir.join("dropbearconvert"), &format!("#!/bin/sh\n[ \"$1 $2\" = 'openssh dropbear' ] || exit 1\nif [ -n \"${{WRONG:-}}\" ]; then printf 'FAKE\\nssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOTHEROTHEROTHEROTHEROTHEROTHEROTHEROTHER\\n' > \"$4\"; exit 0; fi\nprintf 'FAKE\\n%s\\n' \"$('{kg}' -y -f \"$3\" | cut -d' ' -f1,2)\" > \"$4\"\n", kg = which("ssh-keygen")));
    let db_path = format!("{}:{}", db_stubs.display(), path);
    let conv_path = format!("{}:{}", conv_dir.display(), db_path);
    // dbclient 會讀這個帳號真的 ~/.ssh/known_hosts（只讀）：裡面已經有 127.0.0.1 的行，就沒辦法斷定換不換，跳過這段。
    // dbclient reads this account's real ~/.ssh/known_hosts (read only): with a 127.0.0.1 line in it the outcome is not
    // ours to assert, so that part is skipped.
    let home_kh = std::env::var("HOME").map(|h| std::fs::read_to_string(Path::new(&h).join(".ssh/known_hosts")).unwrap_or_default()).unwrap_or_default();
    if home_kh.lines().any(|l| l.starts_with("127.0.0.1 ") || l.starts_with("127.0.0.1,")) {
        eprintln!("skipping the dbclient part: ~/.ssh/known_hosts already names 127.0.0.1");
    } else {
        std::fs::create_dir_all(&ssh_dir).unwrap();
        let okey = ssh_dir.join("telepy_tunnel_ed25519");
        assert!(Command::new(which("ssh-keygen")).args(["-q", "-t", "ed25519", "-N", "", "-f", okey.to_str().unwrap()]).status().unwrap().success());
        let dkey = ssh_dir.join("telepy_tunnel_dropbear");
        let check = |p: &str, extra: &[&str], env: Option<(&str, &str)>| {
            let mut c = Command::new("/bin/sh");
            c.arg(&script).args([&["--check", "--carrier", "python"][..], extra, &common_args[..]].concat()).env("PATH", p).env_remove("SUDO_USER").env_remove("HTTPS_PROXY").env_remove("https_proxy").stdin(Stdio::null());
            if let Some((k, v)) = env {
                c.env(k, v);
            }
            let o = c.output().unwrap();
            Run { status: o.status.code().unwrap_or(-1), out: format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }
        };
        // OpenSSH 格式的金鑰、沒有 dropbearconvert：相容模式，說要裝什麼。/ An OpenSSH key without dropbearconvert: compat, names the package.
        let r = check(&db_path, &[], None);
        assert_eq!(r.status, 0, "{}", r.out);
        assert!(r.out.contains("dropbearconvert is not here to convert it (install it: ") && r.out.contains("compat mode: SSH keepalives are OFF"), "{}", r.out);
        // 轉得出同一把：換 dbclient。/ The conversion gives the same key: dbclient.
        let r = check(&conv_path, &[], None);
        assert_eq!(r.status, 0, "{}", r.out);
        assert!(r.out.contains("dbclient 2022.82 runs the tunnel instead") && r.out.contains("ssh client       dbclient 2022.82") && !r.out.contains("compat mode"), "{}", r.out);
        // 轉出別把：不換。/ It gives another key: no.
        let r = check(&conv_path, &[], Some(("WRONG", "1")));
        assert!(r.out.contains("dropbearconvert gave another key") && r.out.contains("compat mode: SSH keepalives are OFF"), "{}", r.out);
        // 兩個金鑰檔是兩把不同的：不換。/ The two key files hold two different keys: no.
        std::fs::write(&dkey, "FAKE\nssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOTHEROTHEROTHEROTHEROTHEROTHEROTHEROTHER\n").unwrap();
        let r = check(&conv_path, &[], None);
        assert!(r.out.contains("hold two different keys") && r.out.contains("compat mode: SSH keepalives are OFF"), "{}", r.out);
        // 裝置原本就是 Dropbear 金鑰：dbclient 直接用它（沒有 dropbearconvert 也行）。/ A Dropbear key already: dbclient as is.
        std::fs::remove_file(&okey).unwrap();
        let _ = std::fs::remove_file(ssh_dir.join("telepy_tunnel_ed25519.pub"));
        let r = check(&db_path, &[], None);
        assert!(r.out.contains("ssh client       dbclient 2022.82") && !r.out.contains("compat mode"), "{}", r.out);
        std::fs::remove_dir_all(&ssh_dir).unwrap();
    }

    let Some(target) = cache_carrier(&lab.app) else {
        eprintln!("skipping the built-in client part: no built telepy-carrier (cargo build in src/carrier) or no carrier for this platform");
        return;
    };
    // 沒指定 client、新裝置：OpenSSH 的 keepalive 壞了，換內建 client，不進相容模式。/ No --client, a new device: the built-in client.
    let r = run_with_path(&script, &path, &[&["--check"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("OpenSSH's ServerAliveInterval misfires here (Connection to 127.0.0.1 port 22 timed out)") && r.out.contains("runs the tunnel instead"), "{}", r.out);
    assert!(r.out.contains("ssh client       builtin (telepy-carrier") && r.out.contains(target), "{}", r.out);
    assert!(!r.out.contains("compat mode"), "{}", r.out);

    // 真的加入：內建 client 跑通道，事實與設定都沒有相容模式，金鑰是 OpenSSH 格式。
    // The real join: the built-in client runs the tunnel, no compat mode in the facts or the settings, an OpenSSH-format key.
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "mips-misfire", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap().to_string();
    let r = run_with_path(&script, &path, &[&["--token", &token, "--via-ssh"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("login verified         yes") && r.out.contains("the built-in client runs from"), "{}", r.out);
    let st = app.get(&format!("/api/join/{token}/status"), None).await;
    let tunnel_id: i64 = st.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let view = app.get(&format!("/api/reverse/server/{tunnel_id}/device-install"), Some(&alice.token)).await;
    assert!(view.json["join"]["facts"]["client"].as_str().unwrap_or("").starts_with("builtin"), "{}", view.text);
    assert!(view.json["join"]["facts"]["compat"].is_null(), "no compat mode: {}", view.text);
    assert!(view.json["join"]["facts"]["keepalive"].as_str().unwrap_or("").starts_with("ssh (built-in"), "{}", view.text);
    let names: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let rec = std::fs::read_to_string(ssh_dir.join(names.iter().find(|n| n.ends_with(".install")).unwrap())).unwrap();
    for needle in ["CLIENT=builtin\n", "KEY_FORMAT=openssh\n", "KEEPALIVE=30\n"] {
        assert!(rec.contains(needle), "missing {needle:?} in the settings:\n{rec}");
    }
    assert!(!rec.contains("COMPAT=no_server_alive"), "{rec}");
    assert!(std::fs::read_to_string(ssh_dir.join("telepy_tunnel_ed25519")).unwrap().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    let launcher = ssh_dir.join(names.iter().find(|n| n.ends_with(".sh")).unwrap());
    let r = run_with_path(&launcher, &path, &["uninstall"]);
    assert_eq!(r.status, 0, "{}", r.out);
}

/// OpenWrt 的韌體升級只還原檔案，不還原套件：OpenSSH 是套件時（`/rom` 裡沒有它背後的那個檔；這裡用 `ROM_DIR` 假裝），
/// 沒指定 `--client` 就由內建 client 用同一把金鑰接手。韌體自帶的 OpenSSH、`--client openssh`、沒有內建 client、手動加過
/// 跳板機、內建 client 讀不了的金鑰，都照舊用 OpenSSH，並說為什麼。最後真的加入一次：同一把金鑰、內建 client、驗證登入。
/// A firmware upgrade puts back files, never packages: an OpenSSH that is only a package (the file behind it is not in
/// `/rom`; `ROM_DIR` plays it here) gives way to the built-in client with the same key. The firmware's own OpenSSH,
/// `--client openssh`, no built-in client, a jump host added by hand and a key the built-in client cannot use leave
/// OpenSSH, saying why. Then a real join: the same key, the built-in client, the login verified.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_openssh_that_is_only_a_package_gives_way_to_the_built_in_client() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let which = |tool: &str| String::from_utf8_lossy(&Command::new("/bin/sh").args(["-c", &format!("command -v {tool}")]).output().unwrap().stdout).trim().to_string();
    if which("curl").is_empty() || which("ssh").is_empty() || cache_carrier(app).is_none() {
        eprintln!("skipping: needs curl, OpenSSH and a built telepy-carrier for this platform (cargo build in src/carrier)");
        return;
    }
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let router = lab.machine("router", &[(me.as_str(), &[])], false).await;
    let auth_keys = router.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-package");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let stubs = stub_bin(&dir);
    // 兩個假的韌體：一個沒有 ssh，一個有（同一條路徑下的真檔）。/ Two firmwares: one without ssh, one with it at the same path.
    let ssh_file = std::fs::canonicalize(which("ssh")).unwrap();
    let (bare, full) = (dir.join("rom-bare"), dir.join("rom-full"));
    for rom in [&bare, &full] {
        std::fs::create_dir_all(rom.join("bin")).unwrap();
    }
    let in_full = full.join(ssh_file.strip_prefix("/").unwrap());
    std::fs::create_dir_all(in_full.parent().unwrap()).unwrap();
    std::fs::write(&in_full, "").unwrap();

    let ssh_dir = dir.join("ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    let key = ssh_dir.join("telepy_tunnel_ed25519");
    let make_key = |kind: &str| {
        let _ = std::fs::remove_file(&key);
        assert!(Command::new("ssh-keygen").args(["-q", "-t", kind, "-N", "", "-f", key.to_str().unwrap()]).status().unwrap().success());
    };
    let port = router.port.to_string();
    let run = |rom: &Path, extra: &[&str]| {
        let mut c = Command::new("/bin/sh");
        c.arg(&script).args(extra).args(["--ssh-port", &port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop"]);
        c.env("PATH", format!("{}:{}", stubs.display(), std::env::var("PATH").unwrap_or_default())).env("ROM_DIR", rom).env_remove("SUDO_USER").stdin(Stdio::null());
        let o = c.output().unwrap();
        Run { status: o.status.code().unwrap_or(-1), out: format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }
    };
    let own_lines = ssh_dir.join("telepy-abcd1234.install");
    let no_rom = dir.join("no-rom");
    // (韌體、多給的參數、金鑰、先前的設定、是不是內建、要說的話) / (firmware, extra arguments, key, earlier settings, built-in?, what it says)
    let gone = "is a package here, which a firmware upgrade takes away";
    let cases: [(&str, &Path, &[&str], &str, &str, bool, &str); 8] = [
        ("a package", &bare, &[], "ed25519", "", true, "runs the tunnel instead (--client openssh keeps OpenSSH)"),
        ("a package, settings without lines of their own", &bare, &[], "ed25519", "CLIENT=openssh\nPROXY_JUMP=\n", true, gone),
        ("in the firmware", &full, &[], "ed25519", "", false, "ssh client       OpenSSH"),
        ("not OpenWrt", &no_rom, &[], "ed25519", "", false, "ssh client       OpenSSH"),
        ("asked for by name", &bare, &["--client", "openssh"], "ed25519", "", false, "ssh client       OpenSSH"),
        ("no built-in client", &bare, &["--carrier", "python"], "ed25519", "", false, "but it runs the tunnel: no built-in client (--carrier python"),
        ("a jump host added by hand", &bare, &[], "ed25519", "CLIENT=openssh\nPROXY_JUMP=me@jump\n", false, "telepy-abcd1234.install has lines of its own for OpenSSH"),
        ("another kind of key", &bare, &[], "rsa", "", false, "no built-in client for a ssh-rsa key"),
    ];
    for (what, rom, extra, kind, settings, builtin, says) in cases {
        make_key(kind);
        std::fs::write(&own_lines, settings).unwrap();
        let r = run(rom, &[&["--check", "--via-ssh"][..], extra].concat());
        assert_eq!(r.status, 0, "{what}: {}", r.out);
        assert_eq!(r.out.contains("ssh client       builtin (telepy-carrier"), builtin, "{what}: {}", r.out);
        assert_eq!(r.out.contains("ssh client       OpenSSH"), !builtin, "{what}: {}", r.out);
        assert!(r.out.contains(says), "{what}: {}", r.out);
        assert!(matches!(what, "in the firmware" | "not OpenWrt" | "asked for by name") || r.out.contains(gone), "{what}: {}", r.out);
    }
    std::fs::remove_file(&own_lines).unwrap();

    make_key("ed25519");
    let before = std::fs::read(&key).unwrap();
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "router", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap().to_string();
    let r = run(&bare, &["--token", &token]);
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(r.out.contains("login verified         yes") && r.out.contains("the built-in client runs from"), "{}", r.out);
    assert_eq!(std::fs::read(&key).unwrap(), before, "the device keeps its key");
    let names: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let rec = std::fs::read_to_string(ssh_dir.join(names.iter().find(|n| n.ends_with(".install")).unwrap())).unwrap();
    assert!(rec.contains("CLIENT=builtin\n") && rec.contains("-ws.bin\n"), "{rec}");
    let r = run_script(&ssh_dir.join(names.iter().find(|n| n.starts_with("telepy-") && n.ends_with(".sh")).unwrap()), &stubs, &["uninstall"]);
    assert_eq!(r.status, 0, "{}", r.out);
}

/// 這台的 SSH server 沒說它讀哪個 authorized_keys（不是 OpenSSH，或 `sshd -T` 問不到）：腳本在安裝時把一把臨時金鑰依序
/// 放進已知的位置、用它登入看看，能登入的那個就是。這台 lab sshd 只讀 `~/.ssh/authorized_keys2`（像有些 Dropbear 對 root
/// 只讀 `/etc/dropbear/authorized_keys`），不靠任何發行版判斷也找得到；`--check` 不寫任何東西，只說會這樣找。
/// The server does not say which authorized_keys it reads: during the install the script puts a throwaway key into each
/// known location in turn and logs in with it; the one that works is the file. This lab sshd reads only
/// `~/.ssh/authorized_keys2` (like a Dropbear reading `/etc/dropbear/authorized_keys` for root), found without any
/// distribution check; `--check` writes nothing and only says it will look.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_join_finds_the_keys_file_the_server_reads_by_logging_in() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() || !common::lab::have("ssh-keygen") {
        eprintln!("skipping: needs /bin/sh, curl and ssh-keygen");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let opts = common::lab::MachineOpts { shell: true, keys_file: Some(".ssh/authorized_keys2"), ..Default::default() };
    let pi = lab.machine_with("wrt-ak2", &[(me.as_str(), &[])], opts).await;
    let ssh_dir = pi.account_home(&me).join(".ssh");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-keys-file");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let bin = stub_bin(&dir);
    let pi_port = pi.port.to_string();
    let common_args = ["--ssh-port", &pi_port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--service", "loop", "--no-compat"];

    // 這台的 SSH 暫時不收連線（OpenSSH 9.8 起，短時間連太多次）：等它好了再繼續，不當成沒有 SSH。
    // This machine's SSH server refuses connections for a moment (OpenSSH 9.8 and later, after many in a row): waited
    // for, not taken for a machine without one.
    let nc = String::from_utf8_lossy(&Command::new("sh").args(["-c", "command -v nc"]).output().unwrap().stdout).trim().to_string();
    if !nc.is_empty() {
        let asked = dir.join("nc-asked");
        write_exec(&bin.join("nc"), &format!("#!/bin/sh\necho x >> '{a}'\n[ \"$(wc -l < '{a}')\" -gt 2 ] || {{ printf 'Not allowed at this time\\r\\n'; exit 0; }}\nexec '{nc}' \"$@\"\n", a = asked.display()));
    }
    let r = run_script(&script, &bin, &[&["--check"][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(nc.is_empty() || (r.out.contains("refuses new connections for a moment") && r.out.contains("it answers again (10 s)")), "{}", r.out);
    assert!(r.out.contains("authorized_keys  found by a login during the install, among:") && r.out.contains("authorized_keys2"), "{}", r.out);
    assert!(!ssh_dir.exists(), "--check writes nothing");

    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "wrt-ak2", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap().to_string();
    let r = run_script(&script, &bin, &[&["--token", &token][..], &common_args[..]].concat());
    assert_eq!(r.status, 0, "{}", r.out);
    let found = format!("authorized_keys: {}/authorized_keys2 (a login with a throwaway key worked through this file)", ssh_dir.display());
    assert!(r.out.contains(&found), "missing {found:?} in:\n{}", r.out);
    assert!(r.out.contains("login verified         yes"), "Telepy's own login works through that file:\n{}", r.out);
    let ak2 = std::fs::read_to_string(ssh_dir.join("authorized_keys2")).unwrap();
    assert_eq!(ak2.lines().filter(|l| l.starts_with("ssh-ed25519 ")).count(), 1, "only the service key: {ak2}");
    assert!(!ak2.contains("telepy-join-locate"), "the throwaway key is gone: {ak2}");
    assert!(!ssh_dir.join("authorized_keys").exists(), "the file made only for the test is removed again");
    let record = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "install")).expect("install record");
    let rec = std::fs::read_to_string(&record).unwrap();
    assert!(rec.contains(&format!("AUTHORIZED_KEYS={}/authorized_keys2", ssh_dir.display())), "{rec}");

    let launcher = record.with_extension("sh");
    assert_eq!(run_script(&launcher, &bin, &["uninstall"]).status, 0);
}

/// 通道頁的「重新加入這條通道」碰到不對的機器：(1) 金鑰不是那條通道的 → Telepy 拒絕登記，這次新建的金鑰刪掉，什麼都沒
/// 留；(2) 沒有 root、而這台機器已經有一個系統層服務用同一把金鑰連這台伺服器 → 在動任何東西之前就停下來叫人用 sudo，指令
/// 也還沒用掉（不會在旁邊多裝一個使用者層的、兩個搶同一條通道）。
/// "Rejoin this tunnel" on the wrong machine: (1) a key that is not that tunnel's → Telepy refuses the registration and
/// the key this run created goes, nothing stays; (2) no root while a system service already dials this server with
/// the same key → it stops before touching anything and asks for sudo, the command still unused (no user-level copy
/// next to it fighting over the tunnel).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rejoin_on_the_wrong_machine_changes_nothing() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() || !common::lab::have("ssh-keygen") {
        eprintln!("skipping: needs /bin/sh, curl and ssh-keygen");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("pi", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("rejoin-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let bin = stub_bin(&dir);

    // 一條既有的通道（別台機器的金鑰）。/ An existing tunnel (another machine's key).
    let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "the-mac", "key_list": "empty"})).await;
    let token = ticket.json["token"].as_str().unwrap();
    let reg = app.post(&format!("/api/join/{token}"), None, json!({"public_key": lab.keygen("the-mac").public, "hostname": "the-mac", "username": "nobody"})).await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.text);
    let tunnel_id: i64 = reg.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let tunnels = || async { app.get("/api/reverse/server/dashboard", Some(&alice.token)).await.json["tunnels"].as_array().unwrap().len() };
    assert_eq!(tunnels().await, 1);

    // (1) 這台沒有金鑰：腳本新建一把，Telepy 說不是 the-mac 的，金鑰刪掉。/ No key here: one is made, refused, removed.
    let ssh_dir = dir.join("ssh-new");
    let rejoin = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin"), Some(&alice.token), json!({})).await;
    let rejoin_token = rejoin.json["token"].as_str().unwrap().to_string();
    let args = |ssh_dir: &Path| -> Vec<String> {
        ["--token", &rejoin_token, "--via-ssh", "--ssh-port", &pi.port.to_string(), "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--no-compat"].iter().map(|s| s.to_string()).collect()
    };
    let a: Vec<String> = args(&ssh_dir);
    let r = run_script(&script, &bin, &a.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(r.status != 0 && r.out.contains("is not the key of 'the-mac'") && r.out.contains("removed the key this run had created"), "{}", r.out);
    assert!(!ssh_dir.join("telepy_tunnel_ed25519").exists() && !ssh_dir.join("telepy_tunnel_ed25519.pub").exists(), "the new key is gone");
    assert!(!auth_keys.exists() || std::fs::read_to_string(&auth_keys).unwrap().trim().is_empty(), "authorized_keys untouched");
    assert_eq!(tunnels().await, 1, "no new tunnel");

    // (2) 一個系統層 unit 已經用這把金鑰連這台伺服器，而這次沒有 root：登記之前就停下來。/ A system unit already dials this
    // server with this key, and this run has no root: it stops before the registration.
    let ssh_dir = dir.join("ssh-sys");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    let key = ssh_dir.join("telepy_tunnel_ed25519");
    assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()]).status().unwrap().success());
    let sys = dir.join("sysroot");
    std::fs::create_dir_all(sys.join("etc/systemd/system")).unwrap();
    let unit = sys.join("etc/systemd/system/telepy-abcd1234.service");
    std::fs::write(&unit, format!("[Service]\nExecStart=/usr/bin/ssh -NT -i {} -p {} -R 0:localhost:22 telepy@127.0.0.1\n", key.display(), lab.gw_port)).unwrap();
    let a: Vec<String> = args(&ssh_dir);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let o = Command::new("/bin/sh").arg(&script).args(&a).env("PATH", path).env("JOIN_SYS_ROOT", &sys).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let me_root = String::from_utf8_lossy(&Command::new("id").arg("-u").output().unwrap().stdout).trim() == "0";
    if !me_root {
        assert!(!o.status.success() && out.contains("only root can replace it") && out.contains(&unit.display().to_string()) && out.contains("run the same command again with sudo"), "{out}");
        assert!(!out.contains("Registering this machine"), "stopped before the registration: {out}");
        assert!(app.get(&format!("/api/join/{rejoin_token}/status"), None).await.text.contains("PHASE=waiting"), "the command is still unused");
        assert!(key.exists(), "the existing key stays");
    }
    // 設定檔格式的系統服務：unit 只啟動啟動腳本，值在旁邊的設定檔裡。/ A settings-layout system unit: it starts the launcher,
    // the values are in the settings file next to it.
    std::fs::write(&unit, format!("[Service]\nExecStart=/bin/sh {}/telepy-abcd1234.sh\n", ssh_dir.display())).unwrap();
    std::fs::write(ssh_dir.join("telepy-abcd1234.install"), format!("FORMAT=1\nGATEWAY_HOST=127.0.0.1\nGATEWAY_PORT={}\nFORWARD=127.0.0.1:22\nKEY={}\n", lab.gw_port, key.display())).unwrap();
    if !me_root {
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new("/bin/sh").arg(&script).args(&a).env("PATH", path).env("JOIN_SYS_ROOT", &sys).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
        let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(!o.status.success() && out.contains("only root can replace it"), "the settings layout: {out}");
    }
    std::fs::remove_file(ssh_dir.join("telepy-abcd1234.install")).unwrap();
    // 同一台主機、別的 port；名稱更長的主機；名字多一截的金鑰檔：都是別的東西，不擋。/ The same host on another port, a
    // longer host name, a key path with a suffix: other things, not stopped.
    for other in [
        format!("ExecStart=/usr/bin/ssh -NT -i {} -p 2{} -R 0:localhost:22 telepy@127.0.0.1\n", key.display(), lab.gw_port),
        format!("ExecStart=/usr/bin/ssh -NT -i {} -p {} -R 0:localhost:22 telepy@127.0.0.10\n", key.display(), lab.gw_port),
        format!("ExecStart=/usr/bin/ssh -NT -i {}.backup -p {} -R 0:localhost:22 telepy@127.0.0.1\n", key.display(), lab.gw_port),
    ] {
        std::fs::write(&unit, format!("[Service]\n{other}")).unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new("/bin/sh").arg(&script).args(&a).env("PATH", path).env("JOIN_SYS_ROOT", &sys).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
        let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(!out.contains("only root can replace it") && out.contains("is not the key of 'the-mac'"), "{other}\n{out}");
    }
    // 換成連別台伺服器的 unit：不相干，照常往下走（這裡會因為金鑰不對被 Telepy 拒絕）。/ A unit dialing another server is
    // unrelated: the run goes on (and is refused here for the wrong key).
    std::fs::write(&unit, format!("[Service]\nExecStart=/usr/bin/ssh -NT -i {} -p 22 -R 0:localhost:22 telepy@other.example\n", key.display())).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let o = Command::new("/bin/sh").arg(&script).args(&a).env("PATH", path).env("JOIN_SYS_ROOT", &sys).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(!o.status.success() && out.contains("is not the key of 'the-mac'") && !out.contains("only root can replace it"), "{out}");
    assert!(key.exists(), "a key that was there before is never removed");
    assert_eq!(tunnels().await, 1);
}

/// 假的 docker：容器記在 `<dir>/dk/<名稱>/`，「跑」就是在這台機器上直接執行（掛載的路徑裡外相同，所以做得到）。要求
/// `host.docker.internal` 的探測一律連不上；`NO_REACH` 時本機網路也是。`fail-start` 這個檔在時，下一次啟動失敗一次。
/// A stand-in docker: containers are folders under `<dir>/dk/<name>/`, and running one runs its command right here
/// (mounts have the same path inside and out, which makes that possible). Anything asked of `host.docker.internal`
/// is out of reach; with `NO_REACH` this machine's network is too. A file `fail-start` makes the next start fail once.
fn stub_docker(dir: &Path, bin: &Path) {
    write_exec(
        &bin.join("docker"),
        &r#"#!/bin/sh
S='@DIR@/dk'; mkdir -p "$S"
printf '%s\n' "$*" >> '@DIR@/docker-argv.log'
[ "$1" != -H ] || shift 2
# A container is a folder named like it: id, label, launcher, project, log, run. Commands take its name or its id.
at() { for d in "$S"/*; do [ "${d##*/}" = "$1" ] || [ "$(cat "$d/id" 2>/dev/null)" = "$1" ] || continue; echo "$d"; return 0; done; echo "$S/none-such"; return 1; }
make() { mkdir -p "$S/$1"; echo "$1-$$" > "$S/$1/id"; echo "$2" > "$S/$1/launcher"; echo "${1#telepy-}" | cut -c1-8 > "$S/$1/label"; }
start() {
    if [ -f '@DIR@/fail-start' ]; then rm -f '@DIR@/fail-start'; echo "Error: simulated start failure" >&2; return 1; fi
    # Restarted a second after it ends, as Docker does (--restart), until it is stopped. What runs is named by a number of
    # its own: the container may be renamed meanwhile.
    d=$(at "$1") || return 1
    [ ! -f "$d/run" ] || return 0
    id="@DIR@/dk-run-$$"; echo "$id" > "$d/run"; launcher=$(cat "$d/launcher"); : > "$id"
    ( trap '' HUP; while [ -f "$id" ]; do sh "$launcher" & echo $! > "$id.pid"; [ -f "$id" ] || kill $!; wait $!; sleep 1; done ) </dev/null >>"$d/log" 2>&1 &
}
stop() { d=$(at "$1"); [ ! -f "$d/run" ] || { id=$(cat "$d/run"); rm -f "$id" "$d/run"; pid=$(cat "$id.pid" 2>/dev/null); [ -z "$pid" ] || kill "$pid" 2>/dev/null; }; }
remove() { d=$(at "$1") || return 0; stop "$1"; ( cd "$d" && rm -f ./id ./label ./launcher ./project ./log ); rmdir "$d"; }
case "$1" in
    context) echo 'unix:///var/run/docker.sock' ;;
    info) echo "linux|$(uname -m)|Stand-in Linux|[name=seccomp]" ;;
    image|pull) exit 0 ;;
    ps)
        for want in "$@"; do :; done
        for d in "$S"/*; do
            [ -d "$d" ] || continue
            case "$*" in
                *"name=^/"*) [ "name=^/${d##*/}\$" = "$want" ] || continue ;;
                *label=*) [ "label=telepy.install=$(cat "$d/label")" = "$want" ] || continue ;;
            esac
            cat "$d/id"
        done ;;
    run)
        # The program is started at its place in the container, never at one in somebody's home.
        while [ "$#" -gt 0 ]; do case "$1" in *,target=/telepy-carrier,*) p=${1#*source=}; p=${p%%,*}; shift ;; *busybox*) shift; break ;; *) shift ;; esac; done
        [ "$1" = /telepy-carrier ] || { echo "exec: $1: permission denied" >&2; exit 126; }
        shift; set -- "$p" "$@"
        case "$*" in *"--server host.docker.internal"*) exit 4 ;; *--probe*) [ -z "${NO_REACH:-}" ] || exit 4 ;; esac
        exec "$@" ;;
    create)
        while [ "$#" -gt 0 ]; do case "$1" in --name) n=$2; shift 2 ;; sh) l=$2; break ;; *) shift ;; esac; done
        make "$n" "$l" ;;
    start) start "$2" ;;
    stop) shift; [ "$1" != -t ] || shift 2; stop "$1" ;;
    rename) d=$(at "$2") && mv "$d" "$S/$3" ;;
    rm) shift 2; for n in "$@"; do remove "$n"; done ;;
    logs) cat "$(at "$4")/log" ;;
    inspect)
        d=$(at "$4") || exit 1
        case "$3" in
            *project*) cat "$d/project" 2>/dev/null || echo ;;
            *ExitCode*) if [ -f '@DIR@/bad-exit' ]; then rm -f '@DIR@/bad-exit'; echo 2; else echo 0; fi ;;
        esac ;;
    compose)
        case "$*" in
            *version*) echo v2 ;;
            *"config -q"*) if [ "$5" = - ]; then grep -q '^services:'; else grep -q '^services:' "$5"; fi ;;
            *" up -d"*)
                for d in "$S"/*; do [ "$(cat "$d/project" 2>/dev/null)" != "$3" ] || remove "${d##*/}"; done
                make "$3" "$(sed -n 's/^ *command: \["sh", "\(.*\)"\]$/\1/p' "$5")"; echo "$3" > "$S/$3/project"
                start "$3" ;;
        esac ;;
esac
"#
        .replace("@DIR@", &dir.display().to_string()),
    );
}

/// `--service docker` / `compose`：同一支腳本把通道放進容器。動手前就擋下來的（別台機器的 Docker、容器連不到這台的 SSH）
/// 不用掉代碼、什麼都不寫；真的加入時容器沒有任何權限、代碼不在任何 docker 指令裡；docker、compose、背景迴圈互換時永遠
/// 只有一個在跑；新的起不來，舊的容器回來。
/// `--service docker` / `compose`: the same script puts the tunnel in a container. What cannot work is refused before
/// anything is written and the token stays unused (a Docker on another machine, a container that cannot reach this
/// machine's SSH server). A real join gives the container no privileges and never puts the token on a docker command.
/// Between docker, compose and a loop only one ever runs; when the new container cannot start, the old one is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_join_runs_the_tunnel_in_a_container_and_replaces_it_safely() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || !["curl", "ssh-keygen"].iter().all(|t| Command::new("sh").args(["-c", &format!("command -v {t}")]).status().is_ok_and(|s| s.success())) {
        eprintln!("skipping: needs /bin/sh, curl and ssh-keygen");
        return;
    }
    let app = &lab.app;
    let Some(built) = built_carrier() else {
        eprintln!("skipping: no built telepy-carrier (cargo build in src/carrier)");
        return;
    };
    // 引擎是 Linux：要的是 Linux 的載體，這裡放進去的其實是這台機器跑得動的那支。/ The engine is Linux and so is the carrier
    // asked for; what is served under that name is one this machine can run.
    let arch = String::from_utf8_lossy(&Command::new("uname").arg("-m").output().unwrap().stdout).trim().to_string();
    let Some(target) = telepy_server::carriers::target_for("Linux", &arch) else { return };
    let served = app.state.config.carrier_dir.join(target);
    std::fs::create_dir_all(&served).unwrap();
    std::fs::copy(&built, served.join("telepy-carrier")).unwrap();

    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("dock", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("join-docker");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
    let bin = stub_bin(&dir);
    stub_docker(&dir, &bin);
    let ssh_dir = dir.join("ssh");
    let port = pi.port.to_string();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let run = |service: &str, token: &str, env: &[(&str, &str)]| {
        let mut c = Command::new("/bin/sh");
        c.arg(&script).args(["--token", token, "--ssh-port", &port, "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", service]);
        let o = c.env("PATH", &path).env_remove("SUDO_USER").env_remove("DOCKER_HOST").envs(env.iter().copied()).stdin(Stdio::null()).output().unwrap();
        Run { status: o.status.code().unwrap_or(-1), out: format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }
    };
    let mint = |name: Option<&'static str>| {
        let bearer = alice.token.clone();
        async move {
            let t = app.post("/api/reverse/join", Some(&bearer), json!({"name": name, "key_list": "empty"})).await;
            (t.json["token"].as_str().unwrap_or_else(|| panic!("{}", t.text)).to_string(), t)
        }
    };
    let containers = || {
        let mut v: Vec<String> = std::fs::read_dir(dir.join("dk")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort();
        v
    };

    // 給的指令：同一支腳本，不帶 sudo。/ The commands handed out: the same script, no sudo.
    let (token, created) = mint(Some("dock-box")).await;
    for (field, service) in [("command_docker", "docker"), ("command_compose", "compose")] {
        assert!(created.json[field].as_str().unwrap().ends_with(&format!("| sh -s -- --token {token} --auto --service {service}")), "{}", created.text);
    }
    // 動手前就擋下來。/ Refused before anything happens.
    for (env, why) in [(("DOCKER_HOST", "ssh://elsewhere"), "talks to another machine"), (("NO_REACH", "1"), "cannot reach this machine's SSH server")] {
        let r = run("docker", &token, &[env]);
        assert!(r.status != 0 && r.out.contains(why), "{}", r.out);
        assert!(!ssh_dir.exists() && containers().is_empty(), "nothing written: {}", r.out);
    }
    assert!(app.get(&format!("/api/join/{token}/status"), None).await.text.contains("PHASE=waiting"), "the token is unused");

    // 加入。/ The join.
    let r = run("docker", &token, &[]);
    assert_eq!(r.status, 0, "{}", r.out);
    for needle in ["host key checked)", "the built-in client runs from", "started the container telepy-", "login verified         yes"] {
        assert!(r.out.contains(needle), "missing {needle:?} in:\n{}", r.out);
    }
    let status = app.get(&format!("/api/join/{token}/status"), None).await.text;
    let tunnel_id: i64 = status.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let one = containers();
    assert_eq!(one.len(), 1, "{one:?}");
    let id = one[0].strip_prefix("telepy-").unwrap().to_string();
    let log = std::fs::read_to_string(dir.join("docker-argv.log")).unwrap();
    let create = log.lines().find(|l| l.contains(" create ")).unwrap();
    assert!(log.lines().all(|l| l.starts_with("context ") || l.starts_with("-H unix:///var/run/docker.sock ")), "every command names the engine: {log}");
    for limit in ["--read-only", "--cap-drop ALL", "--security-opt no-new-privileges", "--restart unless-stopped", "--log-opt max-size=1m", &format!("--label telepy.install={id}"), "@sha256:"] {
        assert!(create.contains(limit), "missing {limit} in {create}");
    }
    assert!(create.matches(",readonly").count() == 5 && create.matches("type=bind").count() == 5, "five files, all read-only: {create}");
    assert!(!log.contains("tpj_"), "the token is in no docker command");
    let settings = std::fs::read_to_string(ssh_dir.join(format!("telepy-{id}.install"))).unwrap();
    assert!(settings.contains("SERVICE=docker\n") && settings.contains("CLIENT=builtin\n") && settings.contains(&format!("FORWARD=127.0.0.1:{port}\n")), "{settings}");
    assert_eq!(telepy_server::device_install::conf::Conf::parse(&settings).render(), settings, "laid out as Conf::render lays it out");

    // 重新加入給同一種指令；換成 compose：還是那條通道、一個容器，compose 檔在設定旁邊。/ A rejoin offers the same kind. As
    // compose: the same tunnel, one container, the compose file next to the settings.
    let again = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin"), Some(&alice.token), json!({})).await;
    assert_eq!((again.json["service"].as_str(), again.json["level"].as_str()), (Some("docker"), None), "{}", again.text);
    let r = run("compose", again.json["token"].as_str().unwrap(), &[]);
    assert!(r.status == 0 && r.out.contains("login verified         yes"), "{}", r.out);
    let yml = ssh_dir.join(format!("telepy-docker-compose-{id}.yml"));
    let text = std::fs::read_to_string(&yml).unwrap();
    assert!(text.contains(&format!("container_name: telepy-{id}\n")) && text.matches("create_host_path: false").count() == 5, "{text}");
    assert_eq!(containers(), one, "one container, the same name");
    assert!(dir.join("dk").join(&one[0]).join("project").exists(), "compose's own now");

    // 新的起不來：原來的回來，compose 檔也還在。/ The new one cannot start: the one before is back, its compose file too.
    std::fs::write(dir.join("fail-start"), "").unwrap();
    let r = run("docker", &mint(None).await.0, &[]);
    assert!(r.status != 0 && r.out.contains("simulated start failure") && r.out.contains("the container from before this run is back"), "{}", r.out);
    assert!(containers() == one && dir.join("dk").join(&one[0]).join("project").exists() && yml.exists(), "{:?}", containers());
    let back = std::fs::read_to_string(ssh_dir.join(format!("telepy-{id}.install"))).unwrap();
    assert!(back.contains("SERVICE=compose\n") && back.contains("DOCKER_HOST=unix:///var/run/docker.sock\n") && !ssh_dir.join(format!("telepy-{id}.before")).exists(), "its settings too: {back}");

    // 回來的那個真的又在載通道。/ And the one that came back carries the tunnel again.
    for _ in 0..200 {
        if app.state.status.listen_ports().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(app.state.status.listen_ports().len(), 1, "the tunnel is up again");

    // 整組檔案（設定、啟動腳本、host key、用戶端、compose 檔）的內容。/ The whole set of files, by content.
    let files = || {
        let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(&ssh_dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap_or_default())).collect();
        v.sort();
        v
    };
    // compose 換 compose 也一樣：起不來、或用戶端一開始就因為永遠不會好的錯結束（結束碼 2），都回到原來那個。
    // Compose replacing its own: one that cannot start, or whose client ends for good (exit code 2), goes back too.
    for (trouble, why) in [("fail-start", "simulated start failure"), ("bad-exit", "the container did not start")] {
        let before = files();
        std::fs::write(dir.join(trouble), "").unwrap();
        // 第二次時它被改過名：還是認得、還是回得來。/ The second time it was renamed: still known, still brought back.
        if trouble == "bad-exit" {
            std::fs::rename(dir.join("dk").join(&one[0]), dir.join("dk").join("renamed-by-hand")).unwrap();
        }
        let r = run("compose", &mint(None).await.0, &[]);
        assert!(r.status != 0 && r.out.contains(why) && r.out.contains("the container from before this run is back"), "{trouble}: {}", r.out);
        assert!(files() == before && containers() == one, "{trouble}: every file as it was: {:?}", containers());
    }
    // 換到一半整支被砍（舊的已經移到旁邊、設定已經是新的）：下一次先收拾好再換。/ Cut off half way (the old one set
    // aside, the settings already new): the next run puts that right first, then does its own.
    let kept = ssh_dir.join(format!("telepy-{id}.before"));
    std::fs::create_dir(&kept).unwrap();
    std::fs::write(kept.join("telepy-owner"), "99999999\n").unwrap();
    for (name, bytes) in files().iter().filter(|(n, _)| n.contains(&id) && !n.ends_with(".before")) {
        std::fs::write(kept.join(name), bytes).unwrap();
    }
    std::fs::write(ssh_dir.join(format!("telepy-{id}.install")), "FORMAT=1\n").unwrap();
    std::fs::rename(dir.join("dk").join(&one[0]), dir.join("dk").join(format!("{}-old", one[0]))).unwrap();
    let r = run("docker", &mint(None).await.0, &[]);
    assert!(r.status == 0 && r.out.contains("putting that right first") && r.out.contains("login verified         yes"), "{}", r.out);
    assert!(containers() == one && !kept.exists() && !yml.exists(), "{:?}", containers());

    // 換成不用 Docker 的：容器收掉。/ Without Docker again: the container goes.
    let r = run("loop", &mint(None).await.0, &[]);
    assert!(r.status == 0 && r.out.contains("ran as another service before (docker)"), "{}", r.out);
    assert!(containers().is_empty() && !yml.exists(), "{:?}", containers());
    assert!(!std::fs::read_to_string(ssh_dir.join(format!("telepy-{id}.install"))).unwrap().contains("DOCKER_HOST="), "no container left, no engine named");
    // 從它換到容器卻起不來：它的檔案（用戶端是這台機器的，不是容器的）原封不動，也還在跑。/ From it to a container that
    // cannot start: its files (the client is this machine's, not the container's) are as they were, and it still runs.
    let before = files();
    std::fs::write(dir.join("fail-start"), "").unwrap();
    let r = run("compose", &mint(None).await.0, &[]);
    assert!(r.status != 0 && r.out.contains("simulated start failure"), "{}", r.out);
    assert!(files() == before && containers().is_empty(), "{:?} {:?}", files().iter().map(|f| &f.0).collect::<Vec<_>>(), containers());
    // 再換回來，然後由啟動腳本解除安裝。/ And back, then removed by its launcher.
    let r = run("compose", &mint(None).await.0, &[]);
    assert!(r.status == 0 && r.out.contains("ran as another service before (loop)"), "{}", r.out);
    let r = run_with_path(&ssh_dir.join(format!("telepy-{id}.sh")), &path, &["uninstall"]);
    assert_eq!(r.status, 0, "{}", r.out);
    assert!(containers().is_empty() && !yml.exists() && !ssh_dir.join(format!("telepy-{id}.install")).exists(), "{}", r.out);

    // 設定檔出現以前裝的迴圈（最早的連紀錄都沒有）：容器起不來時它一直沒停過、檔案原封不動；起得來才收掉它和它的 ssh。
    // A loop from before the settings file (the first ones had no record either): when the container cannot start, it never
    // stopped and its files are as they were; only a container that runs ends it, with what it had started.
    let runner = ssh_dir.join(format!("telepy-{id}.sh"));
    for record in [true, false] {
        write_exec(&runner, "#!/bin/sh\nwhile true; do sleep 987; done\n");
        std::fs::write(ssh_dir.join(format!("telepy-{id}.known_hosts")), "old pins\n").unwrap();
        if record {
            std::fs::write(ssh_dir.join(format!("telepy-{id}.install")), "SERVICE=loop\n").unwrap();
        }
        let mut old = Command::new(&runner).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        let child = || String::from_utf8_lossy(&Command::new("pgrep").args(["-P", &old.id().to_string()]).output().unwrap().stdout).trim().to_string();
        let before = files();
        std::fs::write(dir.join("fail-start"), "").unwrap();
        let r = run("docker", &mint(None).await.0, &[]);
        assert!(r.status != 0 && r.out.contains("simulated start failure"), "{}", r.out);
        let client = child();
        assert!(old.try_wait().unwrap().is_none() && !client.is_empty(), "record {record}: the old loop runs on: {}", r.out);
        assert!(files() == before && containers().is_empty(), "record {record}: {:?}", files().iter().map(|f| &f.0).collect::<Vec<_>>());
        // 其中一次先被砍在一半：設定已經是新的、compose 的容器已經在跑。下一次先收掉它，再換。/ Once after a run that was
        // killed half way (the settings already new, its compose container up): the next one takes that away first.
        if record {
            std::fs::create_dir(&kept).unwrap();
            std::fs::write(kept.join("telepy-owner"), "99999999\n").unwrap();
            for (name, bytes) in before.iter().filter(|(n, _)| n.contains(&id)) {
                std::fs::write(kept.join(name), bytes).unwrap();
            }
            std::fs::write(ssh_dir.join(format!("telepy-{id}.install")), "FORMAT=1\nSERVICE=compose\nDOCKER_HOST=unix:///var/run/docker.sock\n").unwrap();
            let half = dir.join("dk").join(&one[0]);
            std::fs::create_dir_all(&half).unwrap();
            for (f, text) in [("id", "cut-off-1"), ("label", id.as_str()), ("launcher", "/none"), ("project", one[0].as_str())] {
                std::fs::write(half.join(f), format!("{text}\n")).unwrap();
            }
        }
        let r = run(if record { "compose" } else { "docker" }, &mint(None).await.0, &[]);
        assert!(r.status == 0 && r.out.contains("login verified         yes") && containers() == one, "{}", r.out);
        assert!(r.out.contains("putting that right first") == record && !kept.exists(), "{}", r.out);
        assert!(old.try_wait().unwrap().is_some(), "record {record}: the old loop is gone: {}", r.out);
        assert!(!Command::new("kill").args(["-0", &client]).stderr(Stdio::null()).status().unwrap().success(), "record {record}: and what it had started");
        let r = run_with_path(&runner, &path, &["uninstall"]);
        assert!(r.status == 0 && containers().is_empty(), "{}", r.out);
    }
}

/// 腳本裡的函式：去掉最後呼叫 main 的那行（與後面的校驗行）。/ The script's functions: without the line at the end that calls
/// main (and the checksum after it).
fn functions_of(script: &str) -> &str {
    script.rsplit_once("\nmain \"$@\"").expect("the script ends by calling main").0
}

/// 問這台機器的 SSH 伺服器「第一句話是什麼」只有一個地方（`sshd_ask`），偵測只問一次：nc 沒讀到時由 OpenSSH 的客戶端問，
/// 同一次就知道是被拒（沒有東西在聽）還是沒回應；伺服器暫時不收連線就等，等到的那一句就是它的招呼，不再從頭偵測一遍。
/// 以前 nc 沒讀到時 `ssh -v` 跑兩次（位址丟封包時多等 10 秒），等完又整個重來。
/// One place asks this machine's SSH server for its first line (`sshd_ask`), and the detection asks once: when nc reads
/// nothing the OpenSSH client asks, and that same answer says refused (nothing listens) or no answer; a server that
/// refuses for a moment is waited for, and the line that ends the wait is its banner, with no detection from the top
/// again. Before, a silent nc meant `ssh -v` twice (10 s more on an address that drops packets), and the wait a restart.
#[tokio::test]
async fn this_machines_ssh_server_is_asked_in_one_place() {
    let app = common::spawn().await;
    let text = app.get("/api/join/install.sh", None).await.text;
    let functions = functions_of(&text);
    const REFUSAL: &str = "Not allowed at this time";
    const VERSION: &str = "debug1: Remote protocol version 2.0, remote software version OpenSSH_10.0";
    const REFUSED_LINE: &str = "debug1: kex_exchange_identification: banner line 0: Not allowed at this time";
    // 說明、nc 每次說的（None = 這台沒有 nc）、ssh -v 每次說的、偵測的結果、ssh 被叫幾次。/ What, nc's answers in turn
    // (None = no nc on the machine), ssh -v's in turn, what the detection found, how often ssh ran.
    let cases: [(&str, Option<&[&str]>, &[&str], &str, usize); 8] = [
        ("nc reads the banner", Some(&["SSH-2.0-OpenSSH_9.6"]), &[], "banner=[SSH-2.0-OpenSSH_9.6] refused=0 nolisten=0 kind=openssh waited=0", 0),
        ("nc reads nothing, the client does", Some(&[]), &["debug1: Remote protocol version 2.0, remote software version dropbear_2022.83"], "banner=[SSH-2.0-dropbear_2022.83] refused=0 nolisten=0 kind=dropbear waited=0", 1),
        ("nothing listens", Some(&[]), &["ssh: connect to host 127.0.0.1 port 2022: Connection refused"], "banner=[] refused=1 nolisten=1 kind=unknown waited=0", 1),
        ("no answer in time", Some(&[]), &["ssh: connect to host 127.0.0.1 port 2022: Operation timed out"], "banner=[] refused=1 nolisten=0 kind=unknown waited=0", 1),
        ("refused for a moment, read by nc", Some(&[REFUSAL, REFUSAL, "SSH-2.0-OpenSSH_10.0"]), &[], "banner=[SSH-2.0-OpenSSH_10.0] refused=0 nolisten=0 kind=openssh waited=10", 0),
        ("refused for a moment, read by the client", Some(&[]), &[REFUSED_LINE, VERSION], "banner=[SSH-2.0-OpenSSH_10.0] refused=0 nolisten=0 kind=openssh waited=5", 2),
        ("no nc on the machine, refused for a moment", None, &[REFUSED_LINE, REFUSED_LINE, VERSION], "banner=[SSH-2.0-OpenSSH_10.0] refused=0 nolisten=0 kind=openssh waited=10", 3),
        // 招呼之前先說別的（RFC 4253 允許）：nc 讀到的不是招呼，客戶端讀得過去。/ Something else before the banner
        // (RFC 4253 allows it): what nc read is no banner, and the client reads past it.
        ("a line before the banner", Some(&["Welcome", "Welcome"]), &["debug1: kex_exchange_identification: banner line 0: Welcome\ndebug1: Remote protocol version 2.0, remote software version OpenSSH_9.6"], "banner=[SSH-2.0-OpenSSH_9.6] refused=0 nolisten=0 kind=openssh waited=0", 1),
    ];
    let tmp = common::leftovers::tempdir();
    let no_nc = path_without(tmp.path(), &["nc", "netcat"]);
    for (i, (what, nc, ssh, found, ssh_runs)) in cases.into_iter().enumerate() {
        for sh in ["/bin/sh", "/bin/dash", "/bin/bash"].into_iter().filter(|sh| Path::new(sh).exists()) {
            let dir = tmp.path().join(format!("{i}{}", sh.replace('/', "-")));
            std::fs::create_dir_all(&dir).unwrap();
            let bin = stub_bin(&dir);
            // 替身：第 n 次被叫就說第 n 份（沒有那一份 = 什麼都不說）。/ Stand-ins: the nth call says the nth answer (none = silence).
            for (tool, says, to) in [("nc", nc, ""), ("ssh", Some(ssh), " >&2")] {
                let Some(says) = says else { continue };
                for (n, answer) in says.iter().enumerate() {
                    std::fs::write(dir.join(format!("{tool}.says.{}", n + 1)), format!("{answer}\n")).unwrap();
                }
                write_exec(&bin.join(tool), &format!("#!/bin/sh\necho x >> '{d}/{tool}.runs'\nf=\"{d}/{tool}.says.$(wc -l < '{d}/{tool}.runs' | tr -d ' ')\"\n[ ! -f \"$f\" ] || cat \"$f\"{to}\nexit 0\n", d = dir.display()));
            }
            // 等待不真的睡；時限交給一個只管執行的替身（腳本自己的看門狗要用 sleep）。/ The wait does not really sleep; the
            // time limit is a stand-in that only runs the command (the script's own watchdog needs sleep).
            write_exec(&bin.join("timeout"), "#!/bin/sh\nshift\nexec \"$@\"\n");
            let script = dir.join("ask.sh");
            let body = format!(
                "{functions}\nsleep() {{ :; }}\nTIMEOUT_BIN='{b}/timeout'; TMP='{d}'; SSH_PORT=2022; SSH_HOST_OPT=127.0.0.1; TARGET_USER=u; CLIENT=openssh; OSSH_BIN='{b}/ssh'; SSH_BIN=$OSSH_BIN\n\
                 detect_ssh_server 2>/dev/null\necho \"banner=[$BANNER] refused=$PROBE_REFUSED nolisten=$PROBE_NOLISTEN kind=$SERVER_KIND waited=$SSHD_WAITED\"\n",
                d = dir.display(),
                b = bin.display()
            );
            std::fs::write(&script, body).unwrap();
            let path = if nc.is_some() { format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()) } else { format!("{}:{}", bin.display(), no_nc.display()) };
            let out = Command::new(sh).arg(&script).env("PATH", &path).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert_eq!(said.lines().last().unwrap_or_default(), found, "{what} ({sh}):\n{said}{}", String::from_utf8_lossy(&out.stderr));
            let runs = std::fs::read_to_string(dir.join("ssh.runs")).map(|r| r.lines().count()).unwrap_or(0);
            assert_eq!(runs, ssh_runs, "{what} ({sh}): how often the OpenSSH client asked");
        }
    }
}

/// 舊名稱（`telepy-tunnel-<編號>`）的安裝：編號每台 Telepy 都從 1 數起，所以只有真的連這台伺服器的才收掉；連別台的、看不出
/// 連哪台的留著，它的輔助檔也是。伺服器換過位址的，用釘住的主機金鑰認。認的時候什麼都不動；收的時候服務照它那一種的
/// 停法（`ti_stop_service`），從不照指令列的樣子去找程序。
/// An install under the older names (`telepy-tunnel-<number>`): every Telepy counts from 1, so only one that really dials
/// this server goes; one that dials another, or does not say, stays with its helpers. A server that has moved is known by
/// its pinned host key. Telling which is which changes nothing; a service then goes the way its kind is stopped
/// (`ti_stop_service`), and no process is ever looked for by the shape of its command line.
#[tokio::test]
async fn an_older_install_goes_only_when_it_dials_this_server() {
    let app = common::spawn().await;
    let text = app.get("/api/join/install.sh", None).await.text;
    let functions = functions_of(&text);
    let ours = "ssh-ed25519 AAAAours";
    // 說明、撥給誰、別名、釘住的金鑰、要不要收掉。/ What, whom it dials, the alias, the pinned key, whether it goes.
    let cases = [
        ("this server", "-p 2222 -R 0:localhost:22 telepy@tp.example", "telepy-tp.example-2222", ours, true),
        ("another server, the same number", "-p 2222 -R 0:localhost:22 telepy@other.example", "telepy-other.example-2222", "ssh-ed25519 AAAAother", false),
        ("another port of the same host", "-p 2223 -R 0:localhost:22 telepy@tp.example", "telepy-tp.example-2223", "ssh-ed25519 AAAAother", false),
        ("this server under its earlier address", "-p 22 -R 0:localhost:22 telepy@old.example", "telepy-old.example-22", ours, true),
        ("another server behind the same address", "-p 2222 -R 0:localhost:22 telepy@tp.example", "telepy-tp.example-2222", "ssh-ed25519 AAAAother", false),
        ("this server, nothing pinned", "-p 2222 -R 0:localhost:22 telepy@tp.example", "telepy-tp.example-2222", "", true),
        ("nothing that says where", "-V", "x", "ssh-ed25519 AAAAother", false),
    ];
    let tmp = common::leftovers::tempdir();
    let dir = tmp.path();
    for (i, (what, args, alias, pinned, goes)) in cases.into_iter().enumerate() {
        for kind in ["loop", "systemd-user"] {
            let home = dir.join(format!("{i}-{kind}"));
            let ssh = home.join(".ssh");
            std::fs::create_dir_all(home.join(".config/systemd/user")).unwrap();
            std::fs::create_dir_all(&ssh).unwrap();
            let bin = stub_bin(&home);
            for tool in ["systemctl", "launchctl", "pkill"] {
                write_exec(&bin.join(tool), &format!("#!/bin/sh\necho \"{tool} $*\" >> '{}/calls'\n", home.display()));
            }
            std::fs::write(ssh.join("telepy_known_hosts"), format!("{alias} {pinned}\n")).unwrap();
            let command = format!("/usr/bin/ssh -NT -o UserKnownHostsFile={s}/telepy_known_hosts -o HostKeyAlias={alias} -i {s}/telepy_tunnel_ed25519 {args}", s = ssh.display());
            let (file, content) = match kind {
                "loop" => (ssh.join("telepy-tunnel-7.sh"), format!("#!/bin/sh\nwhile :; do\n    {command}\n    sleep 10\ndone\n")),
                _ => (home.join(".config/systemd/user/telepy-tunnel-7.service"), format!("[Service]\nExecStart={command}\n")),
            };
            std::fs::write(&file, content).unwrap();
            let helper = ssh.join("telepy-ws-7.sh");
            std::fs::write(&helper, "#!/bin/sh\n").unwrap();
            let script = home.join("run.sh");
            std::fs::write(
                &script,
                format!(
                    "{functions}\nTUNNEL_ID=7 UNIT=telepy-abcd1234 IS_ROOT=0 TARGET_UID=$(id -u) TI_USER=$(id -un) TI_SUDO='' TARGET_HOME='{h}' SSH_DIR='{s}' TMP='{h}' GATEWAY_HOST=tp.example GATEWAY_PORT=2222 ALIAS=telepy-tp.example-2222 GW_HOST_KEYS='{ours} telepy'\n\
                     note_older_join\necho \"NOTED [$OLDER_OURS] file=$([ -f '{f}' ] && echo there) calls=$(cat '{h}/calls' 2>/dev/null | wc -l | tr -d ' ')\"\n\
                     TI_SERVICE=systemd-user TI_NAME=telepy-abcd1234.service TI_FILE='{h}/new.service' TI_RUNNING=yes\nretire_older_join\necho DONE\n",
                    h = home.display(),
                    s = ssh.display(),
                    f = file.display()
                ),
            )
            .unwrap();
            let r = run_script(&script, &bin, &[]);
            assert!(r.status == 0 && r.out.contains("DONE"), "{what} ({kind}): {}", r.out);
            // 認出來的那一刻什麼都還沒動。/ Telling it apart changed nothing yet.
            assert!(r.out.contains(&format!("NOTED [{}] file=there calls=0", if goes { kind } else { "" })), "{what} ({kind}): {}", r.out);
            assert_eq!((file.exists(), helper.exists()), (!goes, !goes), "{what} ({kind}): {}", r.out);
            assert_eq!(r.out.contains("left alone"), !goes, "{what} ({kind}): {}", r.out);
            assert_eq!(r.out.contains("removed the earlier install of this tunnel (telepy-tunnel-7)"), goes, "{what} ({kind}): {}", r.out);
            let calls = std::fs::read_to_string(home.join("calls")).unwrap_or_default();
            // 留著的一個都沒被停；要走的 unit 由它的服務管理員停；迴圈沒有程序在跑，沒有東西要停。
            // Nothing kept is stopped; a unit that goes is stopped by its manager; a loop with no process has nothing to stop.
            assert_eq!(calls.contains("systemctl --user disable --now telepy-tunnel-7.service"), goes && kind == "systemd-user", "{what} ({kind}): {calls}");
            assert!(!calls.contains("pkill") && (goes && kind == "systemd-user" || calls.is_empty()), "{what} ({kind}): {calls}");
        }
    }
}

/// 一個行程是不是結束了（最多等 3 秒；已經結束、還沒被回收的也算）。/ Whether a process has ended (up to 3 s; one that
/// ended and was not reaped yet counts).
fn ended(pid: &str) -> bool {
    for _ in 0..60 {
        let st = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if st.is_empty() || st.starts_with('Z') {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// 這次加入之前載著通道的東西（舊名稱的迴圈、舊名稱的 unit、設定檔出現以前的迴圈）只有一條規則：新服務就位之後才走。
/// 新服務被服務管理員拒絕、或迴圈根本沒跑起來時，裝置跟執行前一樣：舊的行程、檔案、crontab 那一行都在，半裝好的新服務
/// 沒留下；再跑一次（這次起得來）照樣認得舊的，新服務先啟動，才收掉舊的 shell 和它啟動的用戶端。每個 sh 都跑，用真的行程。
/// What carried the tunnel before this join (a loop of the older names, a unit of the older names, a loop from before
/// the settings file) has one rule: it goes once the new service is in place. When the service manager refuses the
/// new one, or its loop never appears, the device is as it was: the old processes, files and crontab line are there,
/// and nothing of the half-made new service stays. The next run, which can start, still knows the old one: the new
/// service is started first, and only then do the old shell and the client it had started go. In every sh on this
/// machine, with real processes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_carried_the_tunnel_before_goes_only_once_the_new_service_is_in_place() {
    let app = common::spawn().await;
    let text = app.get("/api/join/install.sh", None).await.text;
    let functions = functions_of(&text);
    let shells: Vec<&str> = ["/bin/sh", "/bin/dash", "/bin/bash"].into_iter().filter(|s| Path::new(s).exists()).collect();
    let one = |sh: &str, before: &str, service: &str| {
        let what = format!("{sh}, {before}, a new {service}");
        let tmp = common::leftovers::tempdir();
        let home = tmp.path().canonicalize().unwrap();
        let ssh = home.join(".ssh");
        let units = home.join(".config/systemd/user");
        for d in [&units, &home.join("old"), &ssh] {
            std::fs::create_dir_all(d).unwrap();
        }
        let bin = stub_bin(&home);
        let h = home.display();
        // systemctl 記下每次怎麼被叫、那時舊的迴圈和新的迴圈在不在（順序的證據）；`refuse` 在的時候 restart 失敗。
        // systemctl logs each call and whether the old loop and the new one were alive then (the evidence of the order);
        // with `refuse` there, restart fails.
        write_exec(
            &bin.join("systemctl"),
            &format!(
                "#!/bin/sh\nlives() {{ P=$(cat \"$1\" 2>/dev/null); [ -n \"$P\" ] && kill -0 \"$P\" 2>/dev/null && echo alive || echo gone; }}\n\
                 echo \"systemctl $* old=$(lives '{h}/old.pid') new=$(lives '{h}/.ssh/telepy-abcd1234.pid')\" >> '{h}/calls'\n\
                 case \"$*\" in *restart*) [ ! -f '{h}/refuse' ] || exit 1 ;; *is-active*) exit 3 ;; esac\nexit 0\n"
            ),
        );
        for tool in ["launchctl", "pkill", "pgrep"] {
            write_exec(&bin.join(tool), &format!("#!/bin/sh\necho \"{tool} $*\" >> '{h}/calls'\n"));
        }
        write_exec(&bin.join("client"), "#!/bin/sh\nexec sleep 300\n");
        write_exec(&home.join("old/ssh"), "#!/bin/sh\nexec sleep 300\n");
        // 舊的用戶端那一行：連這台伺服器。迴圈自己的檔案不見了就結束（測試中途失敗也不會留下它）。
        // The old client's line dials this server. A loop ends when its own file is gone (a failed test leaves none behind).
        let line = format!("'{h}/old/ssh' -NT -i '{h}/.ssh/telepy_tunnel_ed25519' -p 2222 -R 0:localhost:22 telepy@tp.example");
        let runner_text = format!("#!/bin/sh\nwhile [ -f \"$0\" ]; do\n    {line}\n    sleep 10\ndone\n");
        let (file, text, beside) = match before {
            "older loop" => (ssh.join("telepy-tunnel-7.sh"), runner_text.clone(), ssh.join("telepy-ws-7.sh")),
            "older unit" => (units.join("telepy-tunnel-7.service"), format!("[Service]\nExecStart={line}\n"), ssh.join("telepy-ws-7.sh")),
            _ => (ssh.join("telepy-abcd1234.sh"), runner_text.clone(), ssh.join("telepy-abcd1234-ws.sh")),
        };
        std::fs::write(&beside, "#!/bin/sh\n").unwrap();
        let record = ssh.join("telepy-abcd1234.install");
        if before == "earlier loop" {
            std::fs::write(&record, "SERVICE=loop\n").unwrap();
        }
        let mut old = None;
        if before == "older unit" {
            std::fs::write(&file, &text).unwrap();
        } else {
            write_exec(&file, &text);
            std::fs::write(home.join("crontab.txt"), format!("@reboot {} >/dev/null 2>&1\n", file.display())).unwrap();
            let child = Command::new(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            std::fs::write(home.join("old.pid"), child.id().to_string()).unwrap();
            old = Some(child);
        }
        // 舊迴圈啟動的用戶端。/ The client the old loop started.
        let client = old.as_ref().map(|o| {
            let id = o.id().to_string();
            for _ in 0..150 {
                let c = String::from_utf8_lossy(&Command::new("pgrep").args(["-P", &id]).output().unwrap().stdout).trim().to_string();
                if !c.is_empty() {
                    return c;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("{what}: the old loop started no client");
        });
        // main 自己用的那幾個函式、同一個順序、同一個出口：開始交換、記下先前的、裝；沒就位就經 join_undo 放回。
        // The functions main itself uses, in its order, with its way out: open the exchange, note what was there, install;
        // an end before the service is in place goes through join_undo.
        let script = home.join("run.sh");
        std::fs::write(
            &script,
            format!(
                "{functions}\nTUNNEL_ID=7 INSTALL_ID=abcd1234 UNIT=telepy-abcd1234 IS_ROOT=0 IN_CONTAINER=0 TARGET_UID=$(id -u) TARGET_USER=$(id -un) TARGET_HOME='{h}' SSH_DIR='{h}/.ssh' TMP='{h}'\n\
                 RECORD=\"$SSH_DIR/$UNIT.install\" LAUNCHER=\"$SSH_DIR/$UNIT.sh\" GATEWAY_HOST=tp.example GATEWAY_PORT=2222 ALIAS=telepy-tp.example-2222 GW_HOST_KEYS='ssh-ed25519 AAAAours telepy'\n\
                 TI_RETIRE_OTHERS=1; TI_ID=$INSTALL_ID; TI_DIR=$SSH_DIR; TI_USER=$TARGET_USER; TI_HOME=$TARGET_HOME; TI_SUDO=''; TI_SYSTEM=0; TI_SERVICE={service}\n\
                 trap 'join_undo || :' EXIT\ndj_open\njoin_before_start\n\
                 ti_begin && ti_set CLIENT openssh && ti_set CLIENT_BIN '{h}/bin/client' && ti_set GATEWAY_USER telepy && ti_set GATEWAY_HOST gw.example && ti_set GATEWAY_PORT 24242 && ti_set FORWARD localhost:22 || exit 3\n\
                 join_start\necho \"ok running=$TI_RUNNING replaced=[$TI_REPLACED] left=[$TI_LEFT]\"\n"
            ),
        )
        .unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let run = || {
            let o = Command::new(sh).arg(&script).env("PATH", &path).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
            format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
        };
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let unit = units.join("telepy-abcd1234.service");
        let pid_file = ssh.join("telepy-abcd1234.pid");
        let cron_file = home.join("crontab.txt");
        let calls_file = home.join("calls");
        let cron_was = read(&cron_file);
        // 第一次：新服務起不來。/ The first run: the new service cannot start.
        match service {
            "systemd-user" => std::fs::write(home.join("refuse"), "").unwrap(),
            _ => write_exec(&bin.join("setsid"), "#!/bin/sh\nexit 0\n"),
        }
        let first = run();
        let after_first = (|| {
            let (calls, cron) = (read(&calls_file), read(&cron_file));
            let said = match (service, before) {
                ("systemd-user", _) => first.contains("error: systemctl --user restart telepy-abcd1234.service failed") && !first.contains("ok running"),
                // 新迴圈沒出現：有交換的那一種到此為止、整組放回；其他的說一聲、照舊往下。/ The new loop never appeared: where
                // there is an exchange the run ends there and the set goes back; elsewhere it says so and goes on.
                (_, "earlier loop") => first.contains("error: the tunnel's new service did not start") && !first.contains("ok running"),
                _ => first.contains("background loop has not started") && first.contains("ok running=no replaced=[] left=[]"),
            };
            if !said {
                return Err("the run did not say what happened to the new service".to_string());
            }
            if calls.contains("pkill") || calls.contains("pgrep") {
                return Err("a process was looked for by the shape of its command line".to_string());
            }
            if old.as_mut().is_some_and(|o| o.try_wait().unwrap().is_some()) || client.as_ref().is_some_and(|c| ended(c)) {
                return Err("the old loop or its client was stopped although the new service is not in place".to_string());
            }
            if read(&file) != text || !beside.exists() || calls.contains("telepy-tunnel-7.service") || first.contains("removed the earlier install") {
                return Err("something of the old install was changed or taken away".to_string());
            }
            // 被拒絕的新服務沒留下半套：不然下次開機新舊兩個一起跑。/ Nothing of the refused new service stays, or the next
            // boot would start it next to the old one.
            if service == "systemd-user" && (unit.exists() || !calls.contains("--user disable --now telepy-abcd1234.service")) {
                return Err("the new service that was refused left its unit behind".to_string());
            }
            if before == "earlier loop" {
                // 整組放回：設定是原本那份，半裝好的新 unit 沒留下，crontab 還是會在開機時啟動那個迴圈。
                // The whole set is back: the settings are the ones from before, no half-made unit stays, and the crontab
                // still starts that loop at boot.
                if read(&record) != "SERVICE=loop\n" || unit.exists() || ssh.join("telepy-abcd1234.before").exists() || cron.matches("@reboot").count() != 1 || !cron.contains(&file.display().to_string()) {
                    return Err(format!("the earlier install was not put back as it was: settings {:?}, crontab {cron:?}", read(&record)));
                }
            } else if service == "systemd-user" && cron != cron_was {
                return Err(format!("the crontab changed: {cron:?}"));
            } else if !cron_was.is_empty() && !cron.contains(cron_was.trim()) {
                return Err(format!("the old loop's crontab line is gone: {cron:?}"));
            }
            Ok(())
        })();
        // 第二次：起得來。/ The second run: it can start.
        let _ = std::fs::remove_file(home.join("refuse"));
        let _ = std::fs::remove_file(bin.join("setsid"));
        let _ = std::fs::remove_file(&calls_file);
        let second = if after_first.is_ok() { run() } else { String::new() };
        let after_second = after_first.and_then(|()| {
            let (calls, cron) = (read(&calls_file), read(&cron_file));
            let want = if service == "loop" { "ok running=yes" } else { "ok running=no" };
            if !second.contains(want) {
                return Err(format!("expected {want}"));
            }
            if calls.contains("pkill") || calls.contains("pgrep") {
                return Err("a process was looked for by the shape of its command line".to_string());
            }
            // 新的先：服務管理員被叫去啟動新服務的那一刻，舊迴圈還在。/ The new one first: the old loop was still alive when
            // the manager was told to start the new service.
            if service == "systemd-user" && old.is_some() && !calls.contains("--user restart telepy-abcd1234.service old=alive") {
                return Err("the old loop was not alive when the new service was started".to_string());
            }
            if let (Some(o), Some(c)) = (old.as_mut(), client.as_ref()) {
                if !ended(&o.id().to_string()) || !ended(c) {
                    return Err("the old loop or the client it had started is still there".to_string());
                }
            }
            if before == "earlier loop" {
                // 檔名由新的啟動腳本接手；它自己的 wrapper 走了；交換結束。/ The new launcher has the file's name; its own
                // wrapper went; the exchange is over.
                if beside.exists() || !read(&file).contains("Telepy tunnel launcher") || !read(&record).contains("FORMAT=1\n") || ssh.join("telepy-abcd1234.before").exists() {
                    return Err("the earlier layout's files".to_string());
                }
            } else {
                if file.exists() || beside.exists() || !second.contains("removed the earlier install of this tunnel (telepy-tunnel-7)") {
                    return Err("the older install is still there, or its going was not said".to_string());
                }
                if before == "older unit" {
                    let stopped = calls.lines().position(|l| l.contains("--user disable --now telepy-tunnel-7.service"));
                    let in_place = match service {
                        "loop" => calls.lines().position(|l| l.contains("disable --now telepy-tunnel-7.service") && l.contains("new=alive")),
                        _ => calls.lines().position(|l| l.contains("--user restart telepy-abcd1234.service")),
                    };
                    if !matches!((in_place, stopped), (Some(a), Some(b)) if a <= b) {
                        return Err("the older unit was not stopped after the new service was in place".to_string());
                    }
                }
            }
            // crontab：只剩新迴圈自己的那一行，或一行都沒有。/ The crontab: the new loop's own line alone, or none.
            let lines = cron.matches("@reboot").count();
            if lines != usize::from(service == "loop") || (lines == 1 && !cron.contains("@reboot /bin/sh '")) {
                return Err(format!("the crontab: {cron:?}"));
            }
            Ok(())
        });
        // 收拾：這個測試啟動的行程一個都不留。/ Clean up: nothing this test started stays.
        let new_pid = read(&pid_file).trim().to_string();
        if let Some(mut o) = old {
            let _ = o.kill();
            let _ = o.wait();
        }
        for pid in [client.as_deref().unwrap_or(""), new_pid.as_str()].into_iter().filter(|p| !p.is_empty()) {
            let _ = Command::new("pkill").args(["-P", pid]).status();
            let _ = Command::new("kill").arg(pid).stderr(Stdio::null()).status();
        }
        if let Err(why) = after_second {
            panic!("{what}: {why}\n--- first run\n{first}\n--- second run\n{second}\n--- calls (second run)\n{}\n--- crontab\n{}", read(&calls_file), read(&cron_file));
        }
    };
    // 被打斷的兩邊（systemctl 的替身在指定的那一次呼叫對腳本送 TERM）。新服務就位之前：這次啟動整個收回，舊的沒動。
    // 就位之後：不能回頭，也不被打斷，照樣把舊的收完；不然舊的走了、新的又被收掉，或留下一個下次認不出來的。
    // Both sides of an interrupt (the stand-in systemctl sends the script a TERM at the call it is told). Before the new
    // service is in place: the start is taken back whole, the old one untouched. After: there is no way back and no
    // interrupting, and what ran before is retired all the same; else the old one would be gone and the new one taken
    // away too, or one left that the next run could not tell apart.
    let interrupted = |sh: &str, at: &str, in_place: bool| {
        let tmp = common::leftovers::tempdir();
        let home = tmp.path().canonicalize().unwrap();
        let (ssh, units) = (home.join(".ssh"), home.join(".config/systemd/user"));
        std::fs::create_dir_all(&units).unwrap();
        std::fs::create_dir_all(&ssh).unwrap();
        let bin = stub_bin(&home);
        let h = home.display();
        write_exec(
            &bin.join("systemctl"),
            &format!("#!/bin/sh\necho \"systemctl $*\" >> '{h}/calls'\ncase \"$*\" in *\"{at}\"*) kill -TERM \"$PPID\" ;; esac\ncase \"$*\" in *is-active*) exit 3 ;; esac\nexit 0\n"),
        );
        write_exec(&bin.join("client"), "#!/bin/sh\nexec sleep 300\n");
        let older = units.join("telepy-tunnel-7.service");
        std::fs::write(&older, format!("[Service]\nExecStart=/usr/bin/ssh -NT -i {h}/.ssh/telepy_tunnel_ed25519 -p 2222 -R 0:localhost:22 telepy@tp.example\n")).unwrap();
        let script = home.join("run.sh");
        std::fs::write(
            &script,
            format!(
                "{functions}\nTUNNEL_ID=7 INSTALL_ID=abcd1234 UNIT=telepy-abcd1234 IS_ROOT=0 IN_CONTAINER=0 TARGET_UID=$(id -u) TARGET_USER=$(id -un) TARGET_HOME='{h}' SSH_DIR='{h}/.ssh' TMP='{h}'\n\
                 RECORD=\"$SSH_DIR/$UNIT.install\" LAUNCHER=\"$SSH_DIR/$UNIT.sh\" GATEWAY_HOST=tp.example GATEWAY_PORT=2222 ALIAS=telepy-tp.example-2222 GW_HOST_KEYS='ssh-ed25519 AAAAours telepy'\n\
                 TI_RETIRE_OTHERS=1; TI_ID=$INSTALL_ID; TI_DIR=$SSH_DIR; TI_USER=$TARGET_USER; TI_HOME=$TARGET_HOME; TI_SUDO=''; TI_SYSTEM=0; TI_SERVICE=systemd-user\n\
                 trap 'join_undo || :' EXIT\njoin_signals\ndj_open\njoin_before_start\n\
                 ti_begin && ti_set CLIENT openssh && ti_set CLIENT_BIN '{h}/bin/client' && ti_set GATEWAY_USER telepy && ti_set GATEWAY_HOST gw.example && ti_set GATEWAY_PORT 24242 && ti_set FORWARD localhost:22 || exit 3\n\
                 join_start\njoin_signals\necho ran-to-the-end\n"
            ),
        )
        .unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new(sh).arg(&script).env("PATH", &path).env_remove("SUDO_USER").stdin(Stdio::null()).output().unwrap();
        let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let calls = std::fs::read_to_string(home.join("calls")).unwrap_or_default();
        let new_unit = units.join("telepy-abcd1234.service");
        assert!(calls.contains(at), "{sh}, a TERM at {at:?}: the call it was sent at was made: {calls}");
        if in_place {
            assert!(o.status.code() == Some(0) && out.contains("ran-to-the-end"), "{sh}, a TERM at {at:?}: nothing interrupts the run once the service is in place: {:?} {out}", o.status);
            assert!(new_unit.exists() && !calls.contains("disable --now telepy-abcd1234.service"), "{sh}, a TERM at {at:?}: the new service stays: {calls}");
            assert!(!older.exists() && out.contains("removed the earlier install of this tunnel (telepy-tunnel-7)"), "{sh}, a TERM at {at:?}: what ran before was retired all the same: {out}");
        } else {
            assert!(o.status.code() == Some(143) && !out.contains("ran-to-the-end"), "{sh}, a TERM at {at:?}: the run ends there: {:?} {out}", o.status);
            assert!(!new_unit.exists() && calls.contains("disable --now telepy-abcd1234.service"), "{sh}, a TERM at {at:?}: the start is taken back: {calls}");
            assert!(older.exists() && !calls.contains("telepy-tunnel-7.service"), "{sh}, a TERM at {at:?}: what ran before is untouched: {calls}");
        }
    };
    std::thread::scope(|scope| {
        for sh in &shells {
            let interrupted = &interrupted;
            scope.spawn(move || interrupted(sh, "restart telepy-abcd1234.service", false));
            scope.spawn(move || interrupted(sh, "disable --now telepy-tunnel-7.service", true));
            for before in ["older loop", "older unit", "earlier loop"] {
                for service in ["systemd-user", "loop"] {
                    let one = &one;
                    scope.spawn(move || one(sh, before, service));
                }
            }
        }
    });
}

/// 終端機關掉：登記之前就停下來、收拾乾淨，什麼都沒裝；登記之後照樣裝完（那時停下來會只剩半套），印不出字也不算失敗。
/// The terminal is closed: before the registration the run stops and cleans up, nothing installed; after it the install
/// is finished all the same (stopping there would leave half of one), and not being able to print is no failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_the_terminal_stops_the_join_cleanly_or_lets_it_finish() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() || !common::lab::have("ssh-keygen") {
        eprintln!("skipping: needs /bin/sh, curl and ssh-keygen");
        return;
    }
    use std::os::unix::process::CommandExt;
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("pi", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    // 哪個程式第一次被叫到時把 HUP 送給整組：curl 註冊之前（問 gateway 時）/ 正要註冊時 / crontab 裝服務時。只一次：之後的移除跟測試同一組。
    // Which program, when first called, hangs the whole group up: curl before it registers (asking for the gateway) / as
    // it registers / crontab while the service is installed. Once: the uninstall later runs in the test's own group.
    for (when, tool, on) in [("before", "curl", "*/api/join/gateway*"), ("during", "curl", "*/api/join/register*"), ("after", "crontab", "*")] {
        let dir = lab.dir.path().join(format!("hangup-{when}"));
        let (ssh_dir, tmp) = (dir.join("ssh"), dir.join("tmp"));
        std::fs::create_dir_all(&tmp).unwrap();
        let script = dir.join("telepy-join.sh");
        assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());
        let bin = stub_bin(&dir);
        std::fs::rename(bin.join(tool), bin.join(format!("{tool}-real"))).unwrap();
        write_exec(&bin.join(tool), &format!("#!/bin/sh\ncase \"$*\" in {on}) [ -e '{d}/hung-up' ] || {{ : > '{d}/hung-up'; kill -HUP 0; }} ;; esac\nexec '{b}/{tool}-real' \"$@\"\n", d = dir.display(), b = bin.display()));
        let ticket = app.post("/api/reverse/join", Some(&alice.token), json!({"name": format!("hup-{when}"), "key_list": "empty"})).await;
        let token = ticket.json["token"].as_str().unwrap().to_string();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new("/bin/sh")
            .arg(&script)
            .args(["--token", &token, "--via-ssh", "--ssh-port", &pi.port.to_string(), "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--no-compat"])
            .env("PATH", path)
            .env("TMPDIR", &tmp)
            .env_remove("SUDO_USER")
            .process_group(0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(dir.join("hung-up").exists(), "{when}: never got there:\n{out}");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{when}: temporary files are left:\n{out}");
        let launcher = std::fs::read_dir(&ssh_dir).ok().into_iter().flatten().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "install")).map(|p| p.with_extension("sh"));
        if when == "before" {
            assert_eq!(o.status.code(), Some(129), "{out}");
            assert!(launcher.is_none(), "nothing is installed:\n{out}");
        } else {
            assert!(o.status.success() && out.contains("login verified         yes"), "{out}");
            assert_eq!(run_script(&launcher.expect("installed"), &bin, &["uninstall"]).status, 0);
        }
    }

    let text = app.get("/api/join/install.sh", None).await.text;
    let functions = functions_of(&text);
    let script = lab.dir.path().join("mute.sh");
    let end = lab.dir.path().join("mute.end");
    std::fs::write(&script, format!("{functions}\nexec >&- 2>&-\nsay a; step b; note c; warn d\n: > '{}'\n", end.display())).unwrap();
    assert!(Command::new("/bin/sh").arg(&script).stdin(Stdio::null()).status().unwrap().success() && end.exists(), "output that goes nowhere ended the run");
    // 讀的人走了的管線（`| tee` 被關掉）。/ A pipe whose reader has left (`| tee`, closed).
    let end = lab.dir.path().join("pipe.end");
    std::fs::write(&script, format!("{functions}\n{{ sleep 0.3; say a; warn b 2>&1; say c; : > '{}'; }} | true\n", end.display())).unwrap();
    assert!(Command::new("/bin/sh").arg(&script).stdin(Stdio::null()).status().unwrap().success() && end.exists(), "a pipe nobody reads ended the run");
}

/// 同一個金鑰資料夾同時跑兩個加入：先到的剛做好金鑰、被 Telepy 拒絕、把金鑰刪掉；後到的要等它結束，做自己的一把，不能拿到
/// 那把再被刪掉。被砍掉的加入留下的鎖（同一個程序編號、別的啟動時間）不擋人。
/// Two joins in one key folder at the same moment: the first has just made the key, is refused by Telepy and removes it; the
/// second waits for that and makes its own, instead of registering with a key that then goes. A lock left by a killed run (a
/// process number in use again, another start time) stops nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_joins_at_once_do_not_share_a_key() {
    let Some(lab) = Lab::start().await else { return };
    if !Path::new("/bin/sh").exists() || Command::new("curl").arg("--version").output().is_err() || !common::lab::have("ssh-keygen") {
        eprintln!("skipping: needs /bin/sh, curl and ssh-keygen");
        return;
    }
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let me = String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout).trim().to_string();
    let pi = lab.machine("pi", &[(me.as_str(), &[])], false).await;
    let auth_keys = pi.account_home(&me).join(".ssh").join("authorized_keys");
    let base = lab.ws_base().await.replacen("ws://", "http://", 1);
    let dir = lab.dir.path().join("two-joins");
    let ssh_dir = dir.join("ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    let script = dir.join("telepy-join.sh");
    assert!(Command::new("curl").args(["-fsS", "-o", script.to_str().unwrap(), &format!("{base}/api/join/install.sh")]).status().unwrap().success());

    let other = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "the-mac", "key_list": "empty"})).await;
    let reg = app.post(&format!("/api/join/{}", other.json["token"].as_str().unwrap()), None, json!({"public_key": lab.keygen("the-mac").public, "hostname": "the-mac", "username": "nobody"})).await;
    let tunnel_id: i64 = reg.text.lines().find_map(|l| l.strip_prefix("TUNNEL_ID=")).unwrap().parse().unwrap();
    let refused = app.post(&format!("/api/reverse/server/{tunnel_id}/rejoin"), Some(&alice.token), json!({})).await.json["token"].as_str().unwrap().to_string();
    let good = app.post("/api/reverse/join", Some(&alice.token), json!({"name": "two-at-once", "key_list": "empty"})).await.json["token"].as_str().unwrap().to_string();

    // 會被拒絕的那個停在登記之前，等測試放行。/ The one that will be refused stops before it registers until the test lets it go on.
    let bin = stub_bin(&dir);
    let gated = dir.join("gated");
    std::fs::create_dir_all(&gated).unwrap();
    write_exec(
        &gated.join("curl"),
        &format!("#!/bin/sh\ncase \"$*\" in */api/join/register*) : > '{d}/at-register'; while [ ! -e '{d}/go' ]; do sleep 0.1; done ;; esac\nexec '{b}/curl' \"$@\"\n", d = dir.display(), b = bin.display()),
    );
    let lock = ssh_dir.join("telepy-join.lock");
    std::fs::write(&lock, format!("{} 1\n", std::process::id())).unwrap();
    // 兩個終端機的語系、時區不同，同一個行程的開始時間寫法就不同（macOS 的 ps）。/ Two terminals in two languages and time zones.
    let start = |token: &str, first: &Path, log: &Path, locale: &str, zone: &str| {
        let out = std::fs::File::create(log).unwrap();
        Command::new("/bin/sh")
            .arg(&script)
            .env("LC_ALL", locale)
            .env("TZ", zone)
            .args(["--token", token, "--via-ssh", "--ssh-port", &pi.port.to_string(), "--ssh-dir", ssh_dir.to_str().unwrap(), "--authorized-keys", auth_keys.to_str().unwrap(), "--service", "loop", "--no-compat"])
            .env("PATH", format!("{}:{}:{}", first.display(), bin.display(), std::env::var("PATH").unwrap_or_default()))
            .env_remove("SUDO_USER")
            .stdin(Stdio::null())
            .stderr(out.try_clone().unwrap())
            .stdout(out)
            .spawn()
            .unwrap()
    };
    let until = |what: &'static str, log: PathBuf, done: Box<dyn Fn() -> bool>| async move {
        for _ in 0..600 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{what}: {}", std::fs::read_to_string(log).unwrap_or_default());
    };
    let (log_a, log_b) = (dir.join("a.log"), dir.join("b.log"));
    let mut a = start(&refused, &gated, &log_a, "zh_TW.UTF-8", "Asia/Taipei");
    until("the first never registered (is the stale lock in its way?)", log_a.clone(), Box::new({ let f = dir.join("at-register"); move || f.exists() })).await;
    let key = ssh_dir.join("telepy_tunnel_ed25519");
    let first_key = std::fs::read(&key).unwrap();
    let mut b = start(&good, &bin, &log_b, "C", "UTC0");
    until("the second does not wait", log_b.clone(), Box::new({ let f = log_b.clone(); move || std::fs::read_to_string(&f).unwrap_or_default().contains("another join is running on this machine") })).await;
    std::fs::write(dir.join("go"), "").unwrap();
    let (a, b) = tokio::task::spawn_blocking(move || (a.wait().unwrap(), b.wait().unwrap())).await.unwrap();
    let (out_a, out_b) = (std::fs::read_to_string(&log_a).unwrap(), std::fs::read_to_string(&log_b).unwrap());
    assert!(!a.success() && out_a.contains("removed the key this run had created"), "{out_a}");
    assert!(b.success() && out_b.contains("login verified         yes"), "{out_b}");
    assert_ne!(std::fs::read(&key).expect("the second's key is there"), first_key, "a key of its own");
    let names: Vec<String> = std::fs::read_dir(&ssh_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.contains(".lock")), "no lock is left: {names:?}");
    let launcher = ssh_dir.join(names.iter().find(|n| n.ends_with(".install")).unwrap()).with_extension("sh");
    assert_eq!(run_script(&launcher, &bin, &["uninstall"]).status, 0);
}

/// OpenWrt 的韌體升級只帶回列在 keep.d 的檔案：清單有這條通道的每個檔（在的才列、名字會被 shell 拆開的不列）和它自己，
/// 服務拿掉時一起走。整個過程（真的刷韌體）在虛擬機上看過，見 `device-join-dropbear.md`。
/// OpenWrt's firmware upgrade brings back only what keep.d names: the list has every file of this tunnel (those that are
/// there; none whose name the shell would split) and itself, and goes with the service. A real upgrade was seen on a virtual
/// machine, see `device-join-dropbear.md`.
#[tokio::test]
async fn a_firmware_upgrade_is_told_which_files_to_keep() {
    let app = common::spawn().await;
    let text = app.get("/api/join/install.sh", None).await.text;
    let tmp = common::leftovers::tempdir();
    let dir = tmp.path().canonicalize().unwrap();
    let (ssh, keep, init) = (dir.join("ssh"), dir.join("keep.d"), dir.join("init.d"));
    for d in [&ssh, &init, &dir.join("with space")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let at = |n: &str| ssh.join(n).display().to_string();
    let service = init.join("telepy-abcd1234").display().to_string();
    for f in [at("telepy-abcd1234.sh"), at("telepy-abcd1234.known_hosts"), at("telepy-abcd1234-ws.bin"), at("key"), at("key.pub"), service.clone(), dir.join("with space/authorized_keys").display().to_string()] {
        write_exec(Path::new(&f), "#!/bin/sh\nexit 0\n");
    }
    std::fs::write(at("telepy-abcd1234.install"), format!("FORMAT=1\nKEY={}\nAUTHORIZED_KEYS={}/with space/authorized_keys\n", at("key"), dir.display())).unwrap();
    let script = dir.join("run.sh");
    let run = |what: &str| {
        std::fs::write(
            &script,
            format!("{}\nTI_ID=abcd1234 TI_DIR='{}' TI_USER=root TI_HOME='{}' TI_SUDO='' TI_SERVICE=procd TI_NAME=telepy-abcd1234 TI_FILE='{service}' TI_KEEP_DIR='{}'\n{what}\n", functions_of(&text), ssh.display(), dir.display(), keep.display()),
        )
        .unwrap();
        run_script(&script, &dir, &[]).out
    };
    // 不是 OpenWrt（沒有那個資料夾）：什麼都不寫。/ Not OpenWrt (no such folder): nothing is written.
    assert_eq!(run("ti_keep; echo \"kept=[$TI_KEPT]\""), "kept=[]\n");
    assert!(!keep.exists());
    std::fs::create_dir_all(&keep).unwrap();
    assert_eq!(run("ti_keep; echo \"kept=[$TI_KEPT]\""), "kept=[yes]\n");
    let list = keep.join("telepy-abcd1234");
    let got = std::fs::read_to_string(&list).unwrap();
    let want = [list.display().to_string(), service.clone(), at("telepy-abcd1234.install"), at("telepy-abcd1234.sh"), at("telepy-abcd1234.known_hosts"), at("telepy-abcd1234-ws.bin"), at("key"), at("key.pub")];
    assert_eq!(got.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>(), want, "{got}");
    run("ti_stop_service");
    assert!(!list.exists() && !Path::new(&service).exists(), "the list goes with the service");
}
