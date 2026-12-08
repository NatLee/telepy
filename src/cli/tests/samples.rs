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

use common::lab::{Lab, MachineOpts};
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
