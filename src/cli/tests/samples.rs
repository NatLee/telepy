//! 範例輸出的取樣：`examples.rs` 裡的 `output` 是終端機真正印出來的樣子（給人看的排版、帶顏色）。CLI 的排版改了之後，
//! 跑這個把每個有輸出的範例在 SSH lab 上真的跑一次（`TELEPY_UI=human` + `--color always`，stdout 與 stderr 照順序合在一起），
//! 寫進 `TELEPY_SAMPLES_OUT` 指的 JSON 檔，再把名稱換成範例用的（`office-pi`、`192.168.1.20`…）、太長的用 `…` 截掉，
//! 貼回 `examples.rs`。平常的 `cargo test` 不跑它（沒設 `TELEPY_SAMPLES_OUT` 就直接結束）。
//!
//!     TELEPY_SAMPLES_OUT=/tmp/samples.json cargo test --test samples -- --nocapture
//!
//! Sampling the example output: `output` in examples.rs is what a terminal really shows (the layout for people, in
//! colour). After the CLI's layout changes, run this to run every example that has output for real on the SSH lab
//! (`TELEPY_UI=human` + `--color always`, stdout and stderr merged in order), written as JSON to `TELEPY_SAMPLES_OUT`;
//! then swap in the sample names (`office-pi`, `192.168.1.20`…), cut long runs with `…`, and paste them back into
//! examples.rs. A plain `cargo test` skips it (no `TELEPY_SAMPLES_OUT`, no run).
#[path = "../../backend-api/tests/common/mod.rs"]
#[allow(unused_imports, clippy::all)]
mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use common::lab::{sftp_server_bin, Lab, MachineOpts};
use serde_json::{json, Value};

/// 取樣時「終端機」有幾格寬：78。範例輸出在 `telepy examples --output` 與網頁上都縮兩格印在範例底下，78 + 2 剛好是
/// 80 格的終端機——句子在這個寬度折行，放不下的表格改成一筆一段。`TELEPY_SAMPLES_COLUMNS` 可以換一個寬度來看。
/// How wide the "terminal" is while sampling: 78. `telepy examples --output` and the web print the samples indented two
/// cells under their example, and 78 + 2 is an 80-column terminal — sentences wrap at this width and a table that does
/// not fit becomes one block per row. `TELEPY_SAMPLES_COLUMNS` takes a look at another width.
fn columns() -> String {
    std::env::var("TELEPY_SAMPLES_COLUMNS").unwrap_or_else(|_| telepy_cli::examples::SAMPLE_COLUMNS.to_string())
}

/// 跑哪一個 telepy、用哪一種排版。平常是剛編好的這一個、給人看的排版。排版改了之後要確認「給腳本的格式一個字都沒變」：
/// 用 `TELEPY_SAMPLES_UI=plain` 各跑一次——一次這個，一次 `TELEPY_SAMPLES_BIN=<改之前編的 telepy>`——再比兩份 JSON
/// （port、暫存路徑、時間這些每次不同的先換掉）。
/// Which telepy runs, in which layout. Normally the one just built, in the layout for people. To check after a layout
/// change that the script format did not change by a letter: run with `TELEPY_SAMPLES_UI=plain` twice — once as is,
/// once with `TELEPY_SAMPLES_BIN=<a telepy built before the change>` — and compare the two JSON files (after replacing
/// what differs every run: ports, temporary paths, times).
fn telepy_bin() -> String {
    std::env::var("TELEPY_SAMPLES_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_telepy").to_string())
}

fn command(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> tokio::process::Command {
    // `2>&1`：終端機上 stdout 與 stderr 交錯的順序。/ `2>&1`: the order a terminal shows stdout and stderr in.
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg("exec \"$0\" --color always \"$@\" 2>&1").arg(telepy_bin()).args(args);
    c.envs(envs.iter().copied())
        .env("TELEPY_UI", std::env::var("TELEPY_SAMPLES_UI").unwrap_or_else(|_| "human".to_string()))
        .env("COLUMNS", columns())
        .env_remove("NO_COLOR")
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_SSH_FALLBACK")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_EXEC", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped());
    c
}

/// 跑完一次，記下輸出。/ Run once and keep the output.
async fn run(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let o = command(home, args, envs).output().await.expect("run telepy");
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": text}));
    text
}

/// 一直跑的指令（forward、proxy）：讓它跑一下，收下到那時為止印的，再停掉。
/// A command that keeps running (forward, proxy): let it run a moment, keep what it printed by then, stop it.
async fn run_for(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, args: &[&str], secs: u64) {
    use tokio::io::AsyncReadExt;
    let mut child = command(home, args, &[]).spawn().expect("spawn telepy");
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(secs), stdout.read_to_end(&mut buf)).await;
    let _ = child.kill().await;
    out.insert(id.to_string(), json!({"args": args, "code": null, "output": String::from_utf8_lossy(&buf)}));
}

fn day(secs_from_now: u64) -> String {
    let secs = (std::time::SystemTime::now() + Duration::from_secs(secs_from_now)).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sample_outputs() {
    let Ok(target) = std::env::var("TELEPY_SAMPLES_OUT") else { return };
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let opts = || MachineOpts { shell: true, stream_exec: true, ..Default::default() };
    let pi = lab.machine_with("office-pi", &[("pi", &[&lab.service, &alice.key])], opts()).await;
    let nas = lab.machine_with("nas-box", &[("admin", &[&lab.service, &alice.key])], opts()).await;
    let d1 = lab.device(&alice, "office-pi", &pi).await;
    let d2 = lab.device(&alice, "nas-box", &nas).await;
    lab.username(&alice, &d1, "pi").await;
    lab.username(&alice, &d2, "admin").await;
    for d in [&d1, &d2] {
        let r = lab.app.put(&format!("/api/reverse/server/{}/labels", d.tunnel_id), Some(&alice.token), json!({"labels": ["env=prod"]})).await;
        assert!(r.status.is_success(), "{}", r.text);
    }
    let r = lab.app.post("/api/snippets", Some(&alice.token), json!({"scope": "user", "name": "disk", "command": "df -h /", "description": ""})).await;
    assert!(r.status.is_success(), "{}", r.text);
    // 一個會回網頁的「區網主機」（其實在這台電腦上）。/ A "LAN host" that answers HTTP (really on this computer).
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut s, _)) = web.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if s.read(&mut buf).await.unwrap_or(0) > 0 {
                    let body = "<title>NAS</title>";
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
                }
            });
        }
    });
    let scopes = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage"];
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": scopes, "expires_at": day(2 * 86_400)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let key = alice.key.path.to_str().unwrap().to_string();
    let mut out = BTreeMap::new();

    run(&mut out, "loginToken", h, &["login", &base, "--with-token", &secret], &[]).await;
    run(&mut out, "whoami", h, &["whoami"], &[]).await;
    run(&mut out, "ls", h, &["ls"], &[]).await;
    run(&mut out, "status", h, &["status", "office-pi"], &[]).await;
    // `config tidy` 要有東西可以簡化：先把區塊直接寫進 ~/.ssh/config（`--file`，以前的做法），簡化完再拿掉那個檔，
    // 接著才是現在的 `config install`。
    // `config tidy` needs something to simplify: the blocks first go straight into ~/.ssh/config (`--file`, the
    // former way), and that file is removed again before today's `config install`.
    let ssh_config = h.join(".ssh").join("config");
    run(&mut out, "zConfigInstallFile", h, &["config", "install", "--all", "--file", ssh_config.to_str().unwrap()], &[]).await;
    run(&mut out, "configTidy", h, &["config", "tidy"], &[]).await;
    let _ = std::fs::remove_file(&ssh_config);
    run(&mut out, "configInstall", h, &["config", "install", "--all"], &[]).await;
    run(&mut out, "configInstallWeb", h, &["config", "install", "--all", "--via", "auto"], &[]).await;
    run(&mut out, "exec", h, &["exec", "office-pi", "--", "uptime"], &[]).await;
    run(&mut out, "execTwo", h, &["exec", "office-pi", "nas-box", "--", "echo", "hello"], &[]).await;
    std::fs::write(h.join("backup.tar.gz"), b"backup").unwrap();
    run(&mut out, "cpUp", h, &["cp", h.join("backup.tar.gz").to_str().unwrap(), "office-pi:"], &[]).await;
    run(&mut out, "cpDown", h, &["cp", "office-pi:backup.tar.gz", h.join("back.tar.gz").to_str().unwrap()], &[]).await;
    run(&mut out, "snippets", h, &["snippets", "ls", "--tunnel", "office-pi"], &[]).await;
    run(&mut out, "run", h, &["run", "disk", "office-pi"], &[]).await;
    run(&mut out, "lanAdd", h, &["lan", "add", "office-pi", "127.0.0.1", "--label", "nas", "--user", "admin"], &[]).await;
    run(&mut out, "lanEdit", h, &["lan", "edit", "office-pi", "nas", "--labels", "rack-2,prod", "--note", "top shelf, UPS on the left"], &[]).await;
    run(&mut out, "lanLs", h, &["lan", "ls", "office-pi"], &[]).await;
    // 範例裡沒有、但排版改了之後值得看一眼的幾個。/ Not in the examples, but worth a look after a layout change.
    run(&mut out, "zLanShow", h, &["lan", "show", "office-pi", "nas"], &[]).await;
    run(&mut out, "zKeysCheck", h, &["keys", "check", "office-pi@pi"], &[]).await;
    run(&mut out, "zKeysLs", h, &["keys", "ls"], &[]).await;
    run(&mut out, "zConfigFallback", h, &["config", "fallback"], &[]).await;
    run(&mut out, "zVpnCheck", h, &["vpn", "office-pi@pi", "10.99.0.0/24", "--check", "-i", &key], &[]).await;
    run(&mut out, "zSessions", h, &["sessions"], &[]).await;
    run(&mut out, "zStatusMissing", h, &["status", "nope"], &[]).await;
    run(&mut out, "lanMap", h, &["lan", "map", "office-pi"], &[]).await;
    run(&mut out, "lanSchedule", h, &["lan", "schedule", "office-pi", "--every", "6h", "--subnet", "127.0.0.1/32"], &[]).await;
    run(&mut out, "lanWatch", h, &["lan", "watch", "office-pi", "127.0.0.1"], &[]).await;
    run(&mut out, "browsePorts", h, &["browse", "ports", "office-pi"], &[]).await;
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let to = format!("127.0.0.1:{web_port}");
    run_for(&mut out, "forward", h, &["forward", "office-pi@pi", &to, "--local", &free, "-i", &key], 6).await;
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    run_for(&mut out, "proxyCurl", h, &["proxy", "office-pi", "--port", &free], 4).await;
    run(&mut out, "activity", h, &["api", "activity", "--since", "1h", "--limit", "4"], &[]).await;
    run(&mut out, "apiTokens", h, &["api", "tokens"], &[]).await;
    run(&mut out, "doctor", h, &["doctor"], &[]).await;
    run(&mut out, "completions", h, &["completions"], &[("SHELL", "/bin/zsh")]).await;
    // `telepy mfa` 在 lab 上是「什麼都還沒設定」；範例的那份是 `account::status_groups` 餵了示意資料（像 `status`）。
    // `telepy mfa` on the lab shows nothing set up; the example's sample is `account::status_groups` fed sample data (like `status`).
    run(&mut out, "zMfa", h, &["mfa"], &[]).await;
    run(&mut out, "logout", h, &["logout"], &[]).await;

    std::fs::write(&target, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    eprintln!("wrote {} samples to {target}", out.len());
}

/// 還在跑的 telepy（等瀏覽器那邊做完的 `keys add`）：先啟動，測試去做網頁那一步，再收它印的。
/// A telepy that is still running (`keys add` waiting for the web side): start it, let the test do the web's part, then keep what it printed.
fn spawn(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> tokio::process::Child {
    command(home, args, envs).spawn().expect("spawn telepy")
}

async fn finish(out: &mut BTreeMap<String, Value>, id: &str, args: &[&str], child: tokio::process::Child) -> String {
    let o = tokio::time::timeout(Duration::from_secs(60), child.wait_with_output()).await.expect("telepy finishes").expect("telepy output");
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": text}));
    text
}

/// 在 `cwd` 裡跑（範例用 `./檔案` 的相對路徑），`envs` 蓋過 `command` 拿掉的那幾個（`TELEPY_URL`、`TELEPY_TOKEN`）。
/// Run inside `cwd` (the examples use relative `./file` paths); `envs` win over what `command` removes (`TELEPY_URL`, `TELEPY_TOKEN`).
async fn run_in(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, cwd: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let mut c = command(home, args, &[]);
    c.current_dir(cwd).envs(envs.iter().copied());
    let o = c.output().await.expect("run telepy");
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": text}));
    text
}

/// 在一個 78 格寬的假終端機裡跑（`script`）：照終端機寬度折行的（`telepy examples`）、只在終端機上畫進度的（scp）。
/// Run inside a 78-column pseudo-terminal (`script`): for what wraps to the terminal's width (`telepy examples`) or only draws progress on one (scp).
async fn run_tty(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, cwd: &Path, args: &[&str]) {
    let mut c = tokio::process::Command::new("script");
    c.args(["-q", "/dev/null", "sh", "-c", &format!("stty cols {} rows 40 2>/dev/null; exec \"$0\" --color always \"$@\"", columns())]).arg(telepy_bin()).args(args);
    c.current_dir(cwd)
        .env("TELEPY_UI", "human")
        .env_remove("NO_COLOR")
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_SSH_FALLBACK")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .env("HOME", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_EXEC", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .stdin(std::process::Stdio::null());
    let o = tokio::time::timeout(Duration::from_secs(60), c.output()).await.expect("telepy finishes").expect("run script");
    out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout)}));
}

/// 裝置上的假指令：`<home>/bin` 排在 PATH 最前面（lab 的規矩）。印的是一台真的 Linux 印過的（見下面每一段的來源）。
/// A stub on the device: `<home>/bin` is first in PATH (the lab's rule). What it prints was printed by a real Linux box (see each one's source below).
fn stub(home: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let p = bin.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// 其餘的範例：金鑰、ssh、VPN 的試跑、依標籤 / 群組執行、等核准、即時連線、錄影、區網主機、代理、CI、登入網址。
/// 寫進 `<TELEPY_SAMPLES_OUT>.more.json`。裝置上的指令在 lab 是這台 Mac 的 `/bin/sh` 在跑；範例寫的是 Linux 裝置，所以
/// `uname` / `free` / `systemctl` / `sudo` 用 `stub` 換成一台真的 Debian（systemd、nginx）印過的那幾行——telepy 自己印的
/// （前綴、✓、等待核准的那幾行）都是這裡真的跑出來的。那幾行從環境變數來（沒給就略過那個範例）：
/// `TELEPY_SAMPLES_UNAME`、`TELEPY_SAMPLES_FREE1`、`TELEPY_SAMPLES_FREE2`。
/// The rest of the examples: keys, ssh, the VPN's trial run, exec by label / group, waiting for approval, live
/// sessions, recordings, LAN hosts, the proxy, CI and the sign-in URL. Written to `<TELEPY_SAMPLES_OUT>.more.json`.
/// A device's commands run under this Mac's `/bin/sh` on the lab, while the examples are about Linux devices: `uname`,
/// `free`, `systemctl` and `sudo` are stubs that print what a real Debian (systemd, nginx) printed. Everything telepy
/// prints itself (prefixes, ticks, the lines while waiting for approval) is from these runs. Those lines come from
/// the environment: `TELEPY_SAMPLES_UNAME`, `TELEPY_SAMPLES_FREE1`, `TELEPY_SAMPLES_FREE2`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sample_outputs_of_the_rest() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(target) = std::env::var("TELEPY_SAMPLES_OUT") else { return };
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    // 正式環境的同步迴圈（lab 沒有起）：金鑰放上清單之後才會裝到裝置上。/ The production sync loop (the lab doesn't run it): it installs a listed key on the device.
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let alice = lab.user("alice").await;
    let opts = || MachineOpts { shell: true, stream_exec: true, allow_jump: true, ..Default::default() };
    let pi = lab.machine_with("office-pi", &[("pi", &[&lab.service, &alice.key])], opts()).await;
    let nas = lab.machine_with("nas-box", &[("admin", &[&lab.service, &alice.key])], opts()).await;
    // 「區網裡的另一台」：收密碼的 sshd。/ "Another machine on the LAN": an sshd that takes a password.
    let lan = lab.machine_with("lan-nas", &[("admin", &[]), ("backup", &[])], MachineOpts { password: Some("pw-123"), ..Default::default() }).await;
    let pi_home = pi.account_home("pi");
    let nas_home = nas.account_home("admin");
    std::fs::create_dir_all(&pi_home).unwrap();
    std::fs::create_dir_all(&nas_home).unwrap();
    // 來源：`docker run --hostname office-pi debian:bookworm-slim` 加上 systemd + nginx + procps + sudo，真的跑
    // `uname -a`、`free -h`（兩次）、`systemctl is-active nginx`（印 active）、`sudo systemctl restart nginx`（什麼都不印）。
    // Source: a `debian:bookworm-slim` container named office-pi with systemd, nginx, procps and sudo, really running
    // `uname -a`, `free -h` (twice), `systemctl is-active nginx` (prints active) and `sudo systemctl restart nginx` (prints nothing).
    let uname = std::env::var("TELEPY_SAMPLES_UNAME").unwrap_or_default();
    let free = |n: &str| std::env::var(format!("TELEPY_SAMPLES_FREE{n}")).unwrap_or_default();
    for (home, n) in [(&pi_home, "1"), (&nas_home, "2")] {
        stub(home, "uname", &format!("cat <<'TELEPY_EOF'\n{}\nTELEPY_EOF", uname.trim_end()));
        stub(home, "free", &format!("cat <<'TELEPY_EOF'\n{}\nTELEPY_EOF", free(n).trim_end()));
        stub(home, "systemctl", "case \"$1\" in is-active) echo active ;; esac");
        stub(home, "sudo", "exec \"$@\"");
    }
    let d1 = lab.device(&alice, "office-pi", &pi).await;
    let d2 = lab.device(&alice, "nas-box", &nas).await;
    lab.username(&alice, &d1, "pi").await;
    lab.username(&alice, &d2, "admin").await;
    for d in [&d1, &d2] {
        let r = lab.app.put(&format!("/api/reverse/server/{}/labels", d.tunnel_id), Some(&alice.token), json!({"labels": ["env=prod"]})).await;
        assert!(r.status.is_success(), "{}", r.text);
    }
    let r = lab.app.post("/api/reverse/tunnel-groups", Some(&alice.token), json!({"name": "lab", "tunnel_ids": [d1.tunnel_id, d2.tunnel_id]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    // 一個會回網頁的「區網主機」。/ A "LAN host" that answers HTTP.
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = web.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if s.read(&mut buf).await.unwrap_or(0) > 0 {
                    let body = "<title>NAS</title>";
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
                }
            });
        }
    });
    let scopes = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage"];
    // 30 天後才到期：不會每個指令前面都多一段「快到期」。/ Ends in 30 days, so no "expires soon" notice before every command.
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": scopes, "expires_at": day(30 * 86_400)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut out = BTreeMap::new();
    out.insert("zMeta".to_string(), json!({"base": base, "home": h, "web_port": web_port, "lan_port": lan.port, "gw_port": lab.gw_port}));
    run(&mut out, "zLogin", h, &["login", &base, "--with-token", &secret], &[]).await;

    // ---- 金鑰：這台電腦的兩把（預設的與 id_work），在瀏覽器確認那一步由 API 代替。
    // ---- Keys: this computer's two (the default one and id_work); the API stands in for confirming in the browser.
    let dot = h.join(".ssh");
    std::fs::create_dir_all(&dot).unwrap();
    for (file, comment) in [("id_ed25519", "alice@laptop"), ("id_work", "alice@work")] {
        let st = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"]).arg(dot.join(file)).status().unwrap();
        assert!(st.success());
    }
    let public = |file: &str| std::fs::read_to_string(dot.join(format!("{file}.pub"))).unwrap().trim().to_string();
    // 這台電腦叫 laptop（金鑰預設用電腦的名字）；第二把因為名字用掉了，telepy 自己取成 laptop-2。
    // This computer is called laptop (a key is named after the computer); the second one becomes laptop-2, the name being taken.
    let no_browser = [("TELEPY_NO_BROWSER", "1"), ("COMPUTERNAME", "laptop")];
    let child = spawn(h, &["keys", "add"], &no_browser);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "laptop", "key": public("id_ed25519")})).await;
    assert!(r.status.is_success(), "{}", r.text);
    finish(&mut out, "keysAdd", &["keys", "add"], child).await;
    run(&mut out, "keysLs", h, &["keys", "ls"], &[]).await;
    run(&mut out, "keysCheck", h, &["keys", "check", "office-pi@pi", "--yes"], &[]).await;
    // `keys add <檔案> --device`：留著看（`z`），不是範例的輸出——它放上裝置的是 ssh 會送的那把（上面已經裝好的 laptop），
    // 不是剛指定的那個檔。/ `keys add <file> --device`, kept for a look (`z`), not an example's output: what it puts on
    // the device is the key ssh offers (laptop, installed above), not the file just named.
    let work = dot.join("id_work.pub");
    let args = ["keys", "add", work.to_str().unwrap(), "--device", "office-pi@pi"];
    let child = spawn(h, &args, &no_browser);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "laptop-2", "key": public("id_work")})).await;
    assert!(r.status.is_success(), "{}", r.text);
    finish(&mut out, "zKeysAddDevice", &args, child).await;

    // ---- ssh：指令的輸出就是裝置印的。OpenSSH 展開 `~` 用帳號的家目錄、不是 $HOME，所以金鑰檔明寫。
    // ---- ssh: the output is what the device printed. OpenSSH expands `~` from the account's home, not $HOME, so the key file is named.
    let key = dot.join("id_ed25519");
    let key = key.to_str().unwrap();
    run(&mut out, "sshAccount", h, &["ssh", "office-pi@pi", "-i", key, "--ssh-opt", "-o BatchMode=yes", "--", "uname", "-a"], &[]).await;
    run(&mut out, "sshVia", h, &["config", "fallback", "always"], &[]).await;
    run(&mut out, "zConfigFallbackAsk", h, &["config", "fallback", "ask"], &[]).await;
    run(&mut out, "vpnAdmin", h, &["config", "vpn-admin"], &[]).await;

    // ---- 依標籤 / 群組執行，CI 的兩種。/ exec by label / group, and the two CI forms.
    run(&mut out, "execLabel", h, &["exec", "--label", "env=prod", "--", "systemctl", "is-active", "nginx"], &[]).await;
    run(&mut out, "execGroup", h, &["exec", "--group", "lab", "--", "free", "-h"], &[]).await;
    let ci = tempfile::tempdir().unwrap();
    run_in(&mut out, "ciEnv", ci.path(), ci.path(), &["exec", "--label", "env=prod", "--", "uptime"], &[("TELEPY_URL", &base), ("TELEPY_TOKEN", &secret)]).await;
    let r = lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", d1.tunnel_id), Some(&alice.token), json!({"name": "ci", "scopes": ["ssh:exec", "ssh:files", "proxy:use"], "account": "pi", "expires_at": day(30 * 86_400)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let token_file = ci.path().join("telepy.token");
    std::fs::write(&token_file, format!("{}\n", r.json["secret"].as_str().unwrap())).unwrap();
    let ci_env = [("TELEPY_URL", base.as_str()), ("TELEPY_TOKEN_FILE", token_file.to_str().unwrap())];
    run_in(&mut out, "ciTunnelToken1", ci.path(), ci.path(), &["exec", "--", "uptime"], &ci_env).await;
    std::fs::write(ci.path().join("release.tar.gz"), vec![7u8; 48 * 1024]).unwrap();
    run_in(&mut out, "ciTunnelToken2", ci.path(), ci.path(), &["cp", "./release.tar.gz", ":/tmp/"], &ci_env).await;
    let _ = std::fs::remove_file("/tmp/release.tar.gz");

    // ---- 等核准：一條「sudo 要核准」的規則；telepy 等著的時候由 API 核准。
    // ---- Waiting for approval: a rule that holds sudo; the API approves while telepy waits.
    let r = lab.app.post(&format!("/api/reverse/server/{}/command-rules", d1.tunnel_id), Some(&alice.token), json!({"action": "approve", "pattern": "sudo", "note": "Ask in #ops first"})).await;
    out.insert("zRule".to_string(), json!({"status": r.status.as_u16(), "json": r.json}));
    let args = ["exec", "office-pi", "--wait-approval", "--", "sudo", "systemctl", "restart", "nginx"];
    let child = spawn(h, &args, &[]);
    let started = std::time::Instant::now();
    let mut approved = false;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let r = lab.app.get("/api/command-requests?status=pending", Some(&alice.token)).await;
        if let Some(id) = r.json["requests"].as_array().and_then(|a| a.first()).and_then(|q| q["id"].as_i64()) {
            // 伺服器先等 45 秒（`command_rules::AGENT_WAIT`）才回「還在等」，telepy 那時才印等待的那一行。
            // The server holds the call for 45 s (`command_rules::AGENT_WAIT`) before it answers "still waiting"; telepy prints its waiting line then.
            tokio::time::sleep(Duration::from_secs(48)).await;
            let r = lab.app.post(&format!("/api/command-requests/{id}/approve"), Some(&alice.token), json!({})).await;
            assert!(r.status.is_success(), "{}", r.text);
            approved = true;
            break;
        }
    }
    out.insert("zApproved".to_string(), json!({"approved": approved}));
    let o = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await.expect("exec finishes").expect("exec output");
    out.insert("execApproval".to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout), "secs": started.elapsed().as_secs()}));
    // 核准用過了；規則拿掉，後面的範例才不會被它擋。/ The approval is spent; the rule goes, so it doesn't hold the samples below.
    if let Some(id) = out["zRule"]["json"]["id"].as_i64() {
        let r = lab.app.request(axum::http::Method::DELETE, &format!("/api/command-rules/{id}"), Some(&alice.token), None).await;
        out.insert("zRuleGone".to_string(), json!({"status": r.status.as_u16()}));
    }
    let r = lab.app.get(&format!("/api/reverse/server/{}/command-rules", d1.tunnel_id), Some(&alice.token)).await;
    out.insert("zRules".to_string(), r.json.clone());

    // ---- VPN 的試跑：不啟動、不要管理員權限。/ The VPN's trial run: starts nothing, no admin rights.
    let probe = format!("127.0.0.1:{web_port}");
    run(&mut out, "vpnCheck", h, &["vpn", "office-pi@pi", "--all", "--check", "--probe", &probe, "-i", key], &[]).await;
    run(&mut out, "zVpnCheckProxy", h, &["vpn", "office-pi", "--all", "--check", "--probe", &probe, "--over", "proxy"], &[]).await;
    run(&mut out, "proxyList", h, &["proxy"], &[]).await;

    // ---- 區網主機：掃描、看一台、認作業系統、喚醒、經裝置搬檔案、移除。
    // ---- LAN hosts: scan, one in detail, its OS, wake it, files through the device, remove.
    // 裝置自己在聽什麼、鄰居表：一台真的 Debian（跑著 nginx）的 `ss -ltnH` 與 `ip neigh show` 印的（鄰居那一行的位址
    // 換成 lab 裡代表區網主機的 127.0.0.1）。`wakeonlan` 是空的：測試不從這台電腦送魔術封包，而 Telepy 本來就不看它印什麼。
    // What the device listens on and its neighbour table: printed by `ss -ltnH` and `ip neigh show` on a real Debian
    // running nginx (the neighbour line's address is the lab's stand-in for the LAN host, 127.0.0.1). `wakeonlan` is
    // empty: a test sends no magic packet from this computer, and Telepy never reads what the tool prints anyway.
    stub(&pi_home, "ss", "cat <<'TELEPY_EOF'\nLISTEN 0      511    0.0.0.0:80 0.0.0.0:*\nLISTEN 0      511       [::]:80    [::]:*\nTELEPY_EOF");
    stub(&pi_home, "ip", "case \"$1\" in neigh) echo '127.0.0.1 dev eth0 lladdr 1e:ed:6d:ff:38:8f REACHABLE' ;; *) exit 1 ;; esac");
    stub(&pi_home, "wakeonlan", "exit 0");
    let ports = web_port.to_string();
    run(&mut out, "lanScan1", h, &["lan", "scan", "office-pi", "--subnet", "127.0.0.1/32", "--ports", &ports], &[]).await;
    run(&mut out, "lanScan2", h, &["lan", "show", "office-pi", "127.0.0.1"], &[]).await;
    run(&mut out, "lanWake1", h, &["lan", "wake", "office-pi", "127.0.0.1"], &[]).await;
    run(&mut out, "lanWake2", h, &["lan", "check", "office-pi", "127.0.0.1", "--ports", &ports], &[]).await;
    run(&mut out, "zLanLs", h, &["lan", "ls", "office-pi"], &[]).await;
    // 認作業系統：假的 ping / nmap（測試不對這台電腦的網路 ping、也不跑真的 nmap），一個只回 SSH 問候的 port。
    // The OS: stub ping / nmap (a test never pings this computer's network or runs nmap) and a port that only sends an SSH greeting.
    stub(&pi_home, "ping", "echo '64 bytes from 127.0.0.1: icmp_seq=0 ttl=64 time=0.1 ms'");
    stub(&pi_home, "nmap", "exit 1");
    stub(&pi_home, "sudo", "exit 1");
    let greeting = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let greeting_port = greeting.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = greeting.accept().await {
            let _ = s.write_all(b"SSH-2.0-OpenSSH_8.9p1 Ubuntu-3ubuntu0.10\r\n").await;
        }
    });
    let hosts = format!("/api/reverse/server/{}/lan/hosts", d1.tunnel_id);
    let r = lab.app.get(&hosts, Some(&alice.token)).await;
    out.insert("zHosts".to_string(), r.json.clone());
    let host_id = r.json.as_array().and_then(|a| a.first()).and_then(|x| x["id"].as_i64()).or(r.json["hosts"].as_array().and_then(|a| a.first()).and_then(|x| x["id"].as_i64()));
    if let Some(id) = host_id {
        let r = lab.app.request(axum::http::Method::PATCH, &format!("{hosts}/{id}"), Some(&alice.token), Some(json!({"ssh_port": greeting_port}))).await;
        out.insert("zHostPatch".to_string(), json!({"status": r.status.as_u16(), "text": r.text}));
    }
    run(&mut out, "lanOs1", h, &["lan", "os", "office-pi", "127.0.0.1"], &[]).await;
    run(&mut out, "lanOs2", h, &["lan", "show", "office-pi", "127.0.0.1"], &[]).await;
    // 經裝置到區網的那台：Telepy 的金鑰（admin），與密碼（backup）。/ Through the device to the LAN machine: Telepy's key (admin) and a password (backup).
    let tunnel_key = lab.tunnel_service_key(&d1).await;
    let admin_home = lan.account_home("admin");
    std::fs::create_dir_all(admin_home.join(".ssh")).unwrap();
    std::fs::write(admin_home.join(".ssh/authorized_keys"), format!("{tunnel_key}\n")).unwrap();
    std::fs::write(admin_home.join("hosts"), "127.0.0.1 localhost\n192.168.1.20 nas\n").unwrap();
    let srv = Path::new("/tmp/telepy-sample-srv");
    let _ = std::fs::remove_dir_all(srv);
    std::fs::create_dir_all(srv.join("backup")).unwrap();
    if let Some(id) = host_id {
        let r = lab.app.request(axum::http::Method::PATCH, &format!("{hosts}/{id}"), Some(&alice.token), Some(json!({"ssh_port": lan.port, "label": "nas", "username": "backup"}))).await;
        out.insert("zHostPatch2".to_string(), json!({"status": r.status.as_u16(), "text": r.text}));
    }
    run_in(&mut out, "lanCp1", h, h, &["cp", "office-pi/admin@127.0.0.1:/etc/hosts", "./hosts"], &[]).await;
    std::fs::write(h.join("backup.tgz"), vec![3u8; 300 * 1024]).unwrap();
    run_in(&mut out, "lanCp2", h, h, &["cp", "./backup.tgz", "office-pi/nas:/tmp/telepy-sample-srv/backup/"], &[("TELEPY_LAN_PASSWORD", "pw-123")]).await;
    let _ = std::fs::remove_dir_all(srv);
    run(&mut out, "lanRm", h, &["lan", "rm", "office-pi", "nas"], &[]).await;

    // ---- 即時連線與錄影：開著一個網頁終端機。/ Live sessions and recordings: a web terminal held open.
    let r = lab.app.put(&format!("/api/reverse/server/{}/recording", d1.tunnel_id), Some(&alice.token), json!({"enabled": true})).await;
    out.insert("zRecordingOn".to_string(), json!({"status": r.status.as_u16()}));
    match lab.terminal(&alice, &d1, "pi").await {
        Ok(mut t) => {
            t.idle(Duration::from_secs(1)).await;
            t.input("echo hello from the office\r").await;
            t.idle(Duration::from_secs(1)).await;
            run(&mut out, "sessions", h, &["sessions"], &[]).await;
            let r = lab.app.get("/api/sessions", Some(&alice.token)).await;
            out.insert("zSessionsApi".to_string(), r.json.clone());
            t.close().await;
        }
        Err(code) => {
            out.insert("zTerminal".to_string(), json!({"error": code}));
        }
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    run(&mut out, "recordings", h, &["recordings", "ls", "--tunnel", "office-pi"], &[]).await;
    let r = lab.app.get("/api/recordings", Some(&alice.token)).await;
    if let Some(id) = r.json["recordings"].as_array().and_then(|a| a.first()).and_then(|x| x["id"].as_i64()) {
        run(&mut out, "play", h, &["recordings", "play", &id.to_string(), "--speed", "2"], &[]).await;
    }
    // 另開一個，用 `sessions end` 結束它。/ Another one, ended with `sessions end`.
    if let Ok(mut t) = lab.terminal(&alice, &d1, "pi").await {
        t.idle(Duration::from_secs(1)).await;
        let r = lab.app.get("/api/sessions", Some(&alice.token)).await;
        let id = r.json["sessions"].as_array().and_then(|a| a.first()).and_then(|x| x["id"].as_i64()).or(r.json.as_array().and_then(|a| a.first()).and_then(|x| x["id"].as_i64()));
        out.insert("zSessionsApi2".to_string(), r.json.clone());
        if let Some(id) = id {
            run(&mut out, "sessionsEnd", h, &["sessions", "end", &id.to_string()], &[]).await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), t.wait_closed()).await;
    }

    // ---- 其他：範例自己、登入網址。/ The rest: the examples themselves, the sign-in URL.
    run_tty(&mut out, "examples", h, h, &["examples", "forward"]).await;
    std::fs::create_dir_all(h.join("project/css")).unwrap();
    std::fs::write(h.join("project/index.html"), "<h1>hi</h1>\n").unwrap();
    std::fs::write(h.join("project/app.js"), vec![b'x'; 18 * 1024]).unwrap();
    std::fs::write(h.join("project/css/site.css"), vec![b'y'; 4 * 1024]).unwrap();
    run_tty(&mut out, "scp", h, h, &["scp", "-i", key, "--ssh-opt", "-o BatchMode=yes", "-r", "./project", "office-pi@pi:~/"]).await;
    out.insert("zScpLanded".to_string(), json!({"index": pi_home.join("project/index.html").exists(), "css": pi_home.join("project/css/site.css").exists()}));
    run_in(&mut out, "zScpPlain", h, h, &["scp", "-i", key, "--ssh-opt", "-o BatchMode=yes", "-r", "./project", "office-pi@pi:again"], &[]).await;

    // 瀏覽器登入：telepy 印出網址後等著；這裡代替瀏覽器核可（管理員），再把瀏覽器會打的 loopback 網址打一次。
    // The browser sign-in: telepy prints the URL and waits; the test approves it as the browser would (as the
    // administrator) and then calls the loopback address the browser would be sent to.
    for (id, extra, web) in [("login", None, &alice.token), ("loginOptions", Some("--no-browser"), &alice.token), ("zAdminLogin", None, &lab.admin_token)] {
        let fresh = tempfile::tempdir().unwrap();
        let mut args = vec!["login", base.as_str()];
        args.extend(extra);
        let mut child = spawn(fresh.path(), &args, &[("TELEPY_NO_BROWSER", "1"), ("COMPUTERNAME", "laptop")]);
        let mut stdout = child.stdout.take().unwrap();
        let mut seen = String::new();
        let mut buf = [0u8; 4096];
        let url = loop {
            let n = tokio::time::timeout(Duration::from_secs(20), stdout.read(&mut buf)).await.expect("the sign-in URL").unwrap();
            assert!(n > 0, "telepy login ended early: {seen}");
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
            if let Some(line) = seen.lines().find(|l| l.contains("/oauth/authorize?") && l.contains("scope=")) {
                if seen.ends_with('\n') {
                    break line.trim().to_string();
                }
            }
        };
        let query = url.split_once('?').unwrap().1;
        let q: std::collections::HashMap<String, String> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), pct(v))).collect();
        let r = lab
            .app
            .post(
                "/api/oauth/authorize",
                Some(web.as_str()),
                json!({"response_type": "code", "client_id": q["client_id"], "redirect_uri": q["redirect_uri"], "code_challenge": q["code_challenge"], "code_challenge_method": "S256", "scope": q["scope"], "state": q["state"], "resource": q.get("resource"), "approve": true}),
            )
            .await;
        out.insert(format!("z{id}Authorize"), json!({"status": r.status.as_u16(), "text": r.text.chars().take(300).collect::<String>()}));
        if let Some(to) = r.json["redirect_to"].as_str() {
            // `http://127.0.0.1:<port>/callback?code=…&state=…`
            let rest = to.strip_prefix("http://").unwrap_or(to);
            let (hostport, path) = rest.split_once('/').unwrap_or((rest, ""));
            if let Ok(mut s) = tokio::net::TcpStream::connect(hostport).await {
                let _ = s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n").as_bytes()).await;
                let mut page = Vec::new();
                let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut page)).await;
            }
        }
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(20), stdout.read_to_end(&mut rest)).await;
        seen.push_str(&String::from_utf8_lossy(&rest));
        let code = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.ok().and_then(|s| s.ok()).and_then(|s| s.code());
        if code.is_none() {
            let _ = child.kill().await;
        }
        out.insert(id.to_string(), json!({"args": args, "code": code, "output": seen}));
        if id == "zAdminLogin" {
            // 用這個登入（管理員、`telepy login`）：帳號清單。/ With this sign-in (an administrator, through `telepy login`): the account list.
            run(&mut out, "zWhoamiAdmin", fresh.path(), &["whoami"], &[]).await;
            run(&mut out, "adminUsers", fresh.path(), &["admin", "users", "ls"], &[]).await;
            run(&mut out, "adminUsersPending", fresh.path(), &["admin", "users", "ls", "--pending"], &[]).await;
        }
    }

    // `telepy update`：要一個帶著發行版號的 telepy 的拋棄式複本（`TELEPY_SAMPLES_UPDATE_BIN`，例如用
    // `TELEPY_VERSION=<最新版> cargo build` 編出來再複製一份）；會真的連到發行頁，`--to` 會把那個複本換掉。
    // `telepy update`: needs a throwaway copy of a telepy that carries a release version (`TELEPY_SAMPLES_UPDATE_BIN`,
    // e.g. built with `TELEPY_VERSION=<the latest> cargo build` and copied); it really asks the release page, and `--to`
    // replaces that copy.
    if let Ok(bin) = std::env::var("TELEPY_SAMPLES_UPDATE_BIN") {
        for (id, args) in [("update1", vec!["update", "--check"]), ("update2", vec!["update"]), ("updateTo", vec!["update", "--to", "v2.30.0"])] {
            let mut c = tokio::process::Command::new("sh");
            c.arg("-c").arg("exec \"$0\" --color always \"$@\" 2>&1").arg(&bin).args(&args);
            c.env("TELEPY_UI", "human").env("COLUMNS", columns()).env_remove("NO_COLOR").env("HOME", h).env("TELEPY_CONFIG_DIR", h.join("update-config")).env("TELEPY_NO_KEYRING", "1").env_remove("TELEPY_URL").env_remove("TELEPY_TOKEN").env_remove("CI").stdin(std::process::Stdio::null());
            let o = tokio::time::timeout(Duration::from_secs(180), c.output()).await.expect("update finishes").expect("run update");
            out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout)}));
        }
    }

    let more = format!("{target}.more.json");
    std::fs::write(&more, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    eprintln!("wrote {} samples to {more}", out.len());
}

/// `%XX` 與 `+` 解回來（登入網址的參數）。/ Decode `%XX` and `+` (the sign-in URL's parameters).
fn pct(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' && i + 2 < b.len() + 1 { std::str::from_utf8(&b[i + 1..(i + 3).min(b.len())]).ok().filter(|h| h.len() == 2).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match (b[i], hex) {
            (_, Some(c)) => {
                out.push(c);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
