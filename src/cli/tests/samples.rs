//! 範例輸出跟著 CLI 走：`examples/catalogue.rs` 裡的 `output` 是終端機真正印出來的樣子（給人看的排版、帶顏色）。這裡在 SSH lab
//! 上把每個有輸出的範例真的跑一次（`TELEPY_UI=human` + `--color always`，stdout 與 stderr 照順序合在一起），名稱換成
//! 範例用的（`Names`：伺服器位址、暫存路徑、裝置的家目錄…），再跟範例比（`check`：顏色、折行、數字不算，`…` 代表截掉的）。
//! 對不上就失敗——CLI 的輸出一改，範例非跟著改不可。平常的 `cargo test` 就會跑（有 ssh / sshd 才有 lab）。
//!
//!     cargo test --test samples                                   # 比對
//!     TELEPY_SAMPLES_UPDATE=1 cargo test --test samples           # 對不上的寫回 examples/catalogue.rs（太長的再自己用 … 截）
//!     TELEPY_SAMPLES_OUT=/tmp/samples.json cargo test --test samples   # 另外把原始執行存成 JSON
//!
//! The example output follows the CLI: `output` in examples/catalogue.rs is what a terminal really shows (the layout for
//! people, in colour). This runs every example that has output on the SSH lab (`TELEPY_UI=human` + `--color always`,
//! stdout and stderr merged in order), swaps in the examples' names (`Names`: the server address, temporary paths,
//! the devices' homes…) and compares (`check`: colour, wrapping and numbers don't count, `…` stands for what was cut).
//! A mismatch fails — change what the CLI prints and the examples have to follow. A plain `cargo test` runs it (the
//! lab needs ssh / sshd). `TELEPY_SAMPLES_UPDATE=1` writes the ones that differ back into examples/catalogue.rs (cut long ones
//! with … by hand); `TELEPY_SAMPLES_OUT=<file>` also keeps the raw runs as JSON.
#[path = "../../backend-api/tests/common/mod.rs"]
#[allow(unused_imports, clippy::all)]
mod common;
mod rig;
#[path = "rig/web.rs"]
mod web;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use common::lab::{sftp_server_bin, Lab, LabUser, MachineOpts};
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

/// 用哪個語言跑。範例輸出是英文的；`TELEPY_SAMPLES_LANG=zh-TW`（`ja`）配 `TELEPY_SAMPLES_OUT` 用來看翻譯放進真的畫面是什麼樣子。
/// The language to run in. The samples are in English; `TELEPY_SAMPLES_LANG=zh-TW` (`ja`) with `TELEPY_SAMPLES_OUT` is
/// for looking at the translations on real screens.
fn language() -> String {
    std::env::var("TELEPY_SAMPLES_LANG").unwrap_or_else(|_| "en".to_string())
}

/// 輸出裡 `lead`（一條指令的開頭，每種語言都一樣）後面的那個字。/ The word after `lead` (the start of a command, the same in every language) in the output.
fn after(text: &str, lead: &str) -> Option<String> {
    let rest = text.split_once(lead)?.1;
    rest.split_whitespace().next().map(str::to_string)
}

fn command(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> tokio::process::Command {
    command_of(&telepy_bin(), home, args, envs)
}

fn command_of(bin: &str, home: &Path, args: &[&str], envs: &[(&str, &str)]) -> tokio::process::Command {
    // `2>&1`：終端機上 stdout 與 stderr 交錯的順序。/ `2>&1`: the order a terminal shows stdout and stderr in.
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg("exec \"$0\" --color always \"$@\" 2>&1").arg(bin).args(args);
    c.envs(envs.iter().copied())
        .env("TELEPY_UI", std::env::var("TELEPY_SAMPLES_UI").unwrap_or_else(|_| "human".to_string()))
        .env("COLUMNS", columns())
        .env_remove("NO_COLOR")
        .env("FORCE_HYPERLINK", "0")
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_SSH_FALLBACK")
        .env("HOME", home)
        .env("TMPDIR", "/tmp")
        .env("USERPROFILE", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_LANG", language())
        .env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_EXEC", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        // 跑測試的人自己是 SSH 連進來的也一樣：`telepy login` 不因此改用代碼（`BROWSER` 也拿掉，結果才不看是哪個終端機）。
        // The same when whoever runs the tests is in over SSH: `telepy login` doesn't switch to a code for it (`BROWSER`
        // goes too, so the result doesn't depend on the terminal).
        .env_remove("SSH_CONNECTION")
        .env_remove("SSH_TTY")
        .env_remove("BROWSER")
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

/// 一直跑的指令（forward、proxy）：等它說完再停掉，也就是說過話、又安靜了兩秒。給固定的秒數，機器忙的時候會停得太早。
/// A command that keeps running (forward, proxy): stopped once it has said its piece, which is two seconds of silence after
/// it spoke. A fixed number of seconds is too short on a busy machine.
async fn run_till_quiet(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, args: &[&str], envs: &[(&str, &str)]) {
    use tokio::io::AsyncReadExt;
    let mut child = command(home, args, envs).spawn().expect("spawn telepy");
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = Vec::new();
    while let Ok(Ok(1..)) = tokio::time::timeout(Duration::from_secs(if buf.is_empty() { 60 } else { 2 }), stdout.read_buf(&mut buf)).await {}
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

// ---------------------------------------------------------------- 範例跟著 CLI 走 / the examples follow the CLI

/// 範例輸出是哪個測試的哪幾次執行（照順序；範例有好幾段 `$ ` 時一段一次）。`telepy` 的輸出一改，下面的比對就不過，
/// 範例非跟著更新不可——以前取樣要人記得跑，CLI 改了排版（`sessions` 多了 VIA）、版本走到 2.36，範例還是舊的。
/// Which runs of which test make up an example's output (in order; one per `$ ` section when the example has
/// several). Change what `telepy` prints and the comparison below fails until the example follows — sampling used to
/// depend on someone remembering to run it, and the examples kept an old layout (`sessions` without VIA) and an old
/// version (2.24 while the CLI was at 2.36).
const SAMPLED: &[(&str, u8, &[&str])] = &[
    ("ls", 1, &["ls"]),
    ("lsJson", 1, &["lsJson"]),
    ("loginToken", 1, &["loginToken"]),
    ("whoami", 1, &["whoami"]),
    ("configTidy", 1, &["configTidy"]),
    ("configInstall", 1, &["configInstall"]),
    ("configInstallWeb", 1, &["configInstallWeb"]),
    ("configUpdate", 1, &["configUpdate"]),
    ("configRemove", 1, &["configRemove"]),
    ("exec", 1, &["exec"]),
    ("execTwo", 1, &["execTwo"]),
    ("execJson", 1, &["execJson"]),
    ("cpUp", 1, &["cpUp"]),
    ("cpDown", 1, &["cpDown"]),
    ("snippets", 1, &["snippets"]),
    ("run", 1, &["run"]),
    ("lanAdd", 1, &["lanAdd", "lanEdit"]),
    ("lanLs", 1, &["lanLs", "lanMap"]),
    ("lanWatch", 1, &["lanSchedule", "lanWatch"]),
    ("browsePorts", 1, &["browsePorts"]),
    ("forward", 1, &["forward"]),
    ("proxyCurl", 1, &["proxyCurl"]),
    ("activity", 1, &["activity"]),
    ("apiTokens", 1, &["apiTokens"]),
    ("doctor", 1, &["doctor"]),
    ("join", 1, &["join"]),
    ("joinCheck", 1, &["joinCheck1", "joinCheck2"]),
    ("rejoin", 1, &["rejoin"]),
    ("shareAdd", 1, &["shareAdd"]),
    ("shareFor", 1, &["shareFor"]),
    ("shareLs", 1, &["shareLs1", "shareLs2"]),
    ("shareEdit", 1, &["shareEdit"]),
    ("shareRm", 1, &["shareRm"]),
    ("shareGroupAdd", 1, &["shareGroupAdd", "shareGroupLs"]),
    ("shareGroup", 1, &["shareGroup"]),
    ("shareGroupEdit", 1, &["shareGroupEdit"]),
    ("shareRequests", 1, &["shareRequests"]),
    ("shareApprove", 1, &["shareApprove", "shareDecline"]),
    ("completions", 1, &["completions"]),
    ("uninstall", 1, &["uninstall"]),
    ("logout", 1, &["logout"]),
    ("status", 1, &["status"]),
    ("mfa", 1, &["mfa"]),
    ("lanWeb", 1, &["lanWeb"]),
    ("forwardLan", 1, &["forwardLan"]),
    ("forwardRustdesk", 1, &["forwardRustdesk"]),
    ("rsync", 2, &["rsync"]),
    ("update", 3, &["update1", "update2"]),
    ("updateTo", 3, &["updateTo"]),
    ("keysAdd", 2, &["keysAdd"]),
    ("keysLs", 2, &["keysLs"]),
    ("keysCheck", 2, &["keysCheck"]),
    ("sshAccount", 2, &["sshAccount"]),
    ("sshVia", 2, &["sshVia"]),
    ("vpnAdmin", 2, &["vpnAdmin"]),
    ("execLabel", 2, &["execLabel"]),
    ("execGroup", 2, &["execGroup"]),
    ("ciEnv", 2, &["ciEnv"]),
    ("ciTunnelToken", 2, &["ciTunnelToken1", "ciTunnelToken2"]),
    ("execApproval", 2, &["execApproval"]),
    ("vpnCheck", 2, &["vpnCheck"]),
    ("proxyList", 2, &["proxyList"]),
    ("lanScan", 2, &["lanScan1", "lanScan2"]),
    ("lanWake", 2, &["lanWake1", "lanWake2"]),
    ("lanOs", 2, &["lanOs1", "lanOs2"]),
    ("lanCp", 2, &["lanCp1", "lanCp2"]),
    ("lanRm", 2, &["lanRm"]),
    ("sessions", 2, &["sessions"]),
    ("sessionsEnd", 2, &["sessionsEnd"]),
    ("recordings", 2, &["recordings"]),
    ("examples", 2, &["examples"]),
    ("scp", 2, &["scp"]),
    ("sftp", 2, &["sftp"]),
    ("login", 2, &["login"]),
    ("loginOptions", 2, &["loginOptions"]),
    ("loginDevice", 2, &["loginDevice"]),
    ("adminUsers", 2, &["adminUsers"]),
    ("adminUsersPending", 2, &["adminUsersPending"]),
];

/// 有範例輸出、但這裡不重跑的，與為什麼。加一個有輸出的範例，就要放進上面或這裡（沒有 lab 也會檢查）。
/// Examples with output that are not re-run here, and why. A new example with output goes above or here (checked even without the lab).
const NOT_RUN: &[(&str, &str)] = &[];

/// 好幾台裝置一起跑、誰先做完誰先印的範例。/ Examples where several devices run at once and print as each finishes.
const ANY_ORDER: &[&str] = &["execTwo", "execLabel", "execGroup", "ciEnv"];

/// 裝置的 `uptime`：固定一行（這台 Mac 開機不到一天時，`up 5:12` / `up 23 mins` 的詞數就跟範例不一樣）。
/// The devices' `uptime`: one fixed line (with this Mac up for less than a day, `up 5:12` / `up 23 mins` has other words than the examples).
const UPTIME: &str = "13:13  up 21 days, 17:24, 1 user, load averages: 2.67 2.07 2.18";

/// 輸出從這一行起是跑測試這台電腦自己的狀態（裝了 VPN 服務沒、有沒有登錄指紋、Touch ID 開了沒、是不是 macOS），不比。
/// Output that is, from this line on, the state of the computer running the test (the VPN service installed, a
/// fingerprint enrolled, Touch ID on, macOS at all): not compared.
const HOST_TAIL: &[(&str, &str)] = &[("vpnAdmin", "VPN service")];

/// 這台 Mac 的 `df -h /`（裝置的 df 換成它，每次跑才會一樣）。/ This Mac's `df -h /` (the devices' df prints it, so every run is the same).
const MAC_DF: &str = "Filesystem        Size    Used   Avail Capacity iused ifree %iused  Mounted on\n/dev/disk3s1s1   460Gi    13Gi   143Gi     9%    484k  1.5G    0%   /";

/// 一台真的 Debian（`docker run --hostname office-pi debian:bookworm-slim`，見下面第二個測試）印的 `uname -a` 與兩次 `free -h`。
/// What a real Debian printed for `uname -a` and `free -h` twice (`docker run --hostname office-pi debian:bookworm-slim`, see the second test).
const DEBIAN_UNAME: &str = "Linux office-pi 7.2.12… #1 SMP PREEMPT Thu Oct 22 22:17:17 UTC 2026 aarch64 GNU/Linux";
/// `uname -sr` 與 `df -Pk /`：`docker run --hostname office-pi debian:bookworm-slim`（OrbStack 的核心）印的。
/// `uname -sr` and `df -Pk /` as printed by `docker run --hostname office-pi debian:bookworm-slim` (OrbStack's kernel).
const DEBIAN_KERNEL: &str = "Linux 7.2.12-orbstack-00394-gbecdd6130068";
const DEBIAN_DF_PK: &str = "Filesystem     1024-blocks     Used Available Capacity Mounted on\noverlay          103415808 83261176  20154632      81% /";
const DEBIAN_FREE_1: &str = "               total        used        free      shared  buff/cache   available\nMem:            11Gi       5.6Gi       5.5Gi       7.0Mi       885Mi       6.2Gi\nSwap:           12Gi       307Mi        12Gi";
const DEBIAN_FREE_2: &str = "               total        used        free      shared  buff/cache   available\nMem:            11Gi       5.6Gi       5.5Gi       7.0Mi       886Mi       6.2Gi\nSwap:           12Gi       307Mi        12Gi";

/// 暫存目錄放在 /tmp：macOS 預設的 /var/folders/… 太長，路徑在 78 格裡會被折成兩行，換成 `~` 之後就對不起來（lab 自己的
/// 目錄也在 /tmp，見 `common::lab::short_tmp`；跑 telepy 時給它 `TMPDIR=/tmp`）。名字每次不同：兩份 checkout 同時跑也不會
/// 刪到對方的檔，也不改整個行程的 `TMPDIR`。
/// Temporary directories under /tmp: macOS's default /var/folders/… is so long that paths wrap inside 78 columns,
/// and a wrapped path can't be swapped for `~` (the lab's own directory is under /tmp too, see `common::lab::short_tmp`;
/// telepy runs with `TMPDIR=/tmp`). Each name is new, so two checkouts running at once never delete each other's
/// files, and the process-wide `TMPDIR` is left alone.
fn short_dir() -> tempfile::TempDir {
    tempfile::tempdir_in("/tmp").unwrap()
}

/// 「裝置上的檔案」放在哪：lab 的裝置就是這台電腦，所以是這次執行自己的 /tmp 目錄（`srv`、`syslog`、`hosts`、上傳用的 `up`）。
/// Where "files on the device" go: the lab's device is this computer, so it is this run's own /tmp directory
/// (`srv`, `syslog`, `hosts`, and `up` for uploads).
fn device_files() -> tempfile::TempDir {
    let d = short_dir();
    std::fs::create_dir_all(d.path().join("up")).unwrap();
    d
}

/// 把一次執行裡每次都不一樣、或只屬於這台電腦的字換成範例用的（唯一一份規則，以前是貼回去之前手改）。
/// Swaps what differs every run, or belongs to this computer, for what the examples show (the one set of rules;
/// this used to be hand edits before pasting).
struct Names(Vec<(String, String)>);

impl Names {
    fn new(base: &str, home: &Path, files: &Path, gw_port: u16, user_id: i64, devices: &[(&common::lab::Machine, &str)]) -> Names {
        // `config install` 的檔名與伺服器區塊別名裡的標記（伺服器網址 + user id 的雜湊，每次都不同）。
        // The tag in `config install`'s file name and server alias (a hash of the server URL and user id, different every run).
        let sample = "https://telepy.example.com";
        let (tag, sample_tag) = (telepy_cli::managed::tag(base, user_id), telepy_cli::managed::tag(sample, user_id));
        let mut v: Vec<(String, String)> = vec![
            (telepy_cli::managed::file_name(base, user_id), telepy_cli::managed::file_name(sample, user_id)),
            (tag, sample_tag),
            (base.to_string(), "https://telepy.example.com".to_string()),
            (base.replace("http://", "ws://"), "wss://telepy.example.com".to_string()),
            (format!("127.0.0.1:{gw_port}"), "telepy.example.com:24242".to_string()),
            // ssh config 裡 Telepy 那一台的名字：telepy-<主機>-<port>。/ Telepy's own host in ssh config: telepy-<host>-<port>.
            (format!("127.0.0.1-{gw_port}"), "telepy.example.com-24242".to_string()),
            // lab 的區網是 127.0.0.x，範例的是 192.168.1.x。/ The lab's LAN is 127.0.0.x, the examples' 192.168.1.x.
            ("127.0.0.".to_string(), "192.168.1.".to_string()),
            ("./telepy-sample-syslog".to_string(), "./syslog".to_string()),
            // telepy 自己把家目錄寫成 `~`。/ telepy writes the home directory as `~` itself.
            ("~/config".to_string(), "~/.config/telepy".to_string()),
            ("~/ssh".to_string(), "~/.ssh/telepy".to_string()),
            // 本機編的 telepy 沒有版本號；發行版會印版本與「最新版」。/ A local build has no version; a release prints its version and "latest".
            ("0.1.0 (a local build, not checked for updates)".to_string(), "2.36.0 (latest)".to_string()),
        ];
        // 裝置上的檔案（`device_files`）。/ Files on the device (`device_files`).
        for (name, shown) in [("srv", "/srv"), ("syslog", "/var/log/syslog"), ("up", "/tmp"), ("hosts", "/etc/hosts")] {
            for d in variants(&files.join(name)) {
                v.push((d, shown.to_string()));
            }
        }
        for (m, account) in devices {
            let dir = m.account_home(account);
            for d in variants(&dir) {
                v.push((d, format!("/home/{account}")));
            }
        }
        // 這台電腦：設定與工作檔放在 telepy 預設的地方。/ This computer: settings and working files where telepy keeps them by default.
        for d in variants(&home.join("config")) {
            v.push((d, "~/.config/telepy".to_string()));
        }
        for d in variants(&home.join("ssh")) {
            v.push((d, "~/.ssh/telepy".to_string()));
        }
        for d in variants(home) {
            v.push((d, "~".to_string()));
        }
        // 長的先換（裝置的家目錄在 lab 的暫存目錄裡）。/ Longest first (the devices' homes sit inside the lab's temporary directory).
        v.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        Names(v)
    }

    fn apply(&self, text: &str) -> String {
        let mut t = text.to_string();
        for (from, to) in &self.0 {
            t = t.replace(from.as_str(), to);
        }
        public_ips_hidden(&t)
    }
}

/// 公網 IPv4 一律換成文件用的 203.0.113.7：裝置的探測會問出這台電腦真正的對外位址，那不能進範例。私有、迴路、
/// 文件用的範圍照舊。/ Every public IPv4 becomes the documentation address 203.0.113.7: the device probe finds this
/// computer's real address, which must never reach an example. Private, loopback and documentation ranges stay.
fn public_ips_hidden(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        let starts = b[i].is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'.'));
        if starts {
            let end = (i..b.len()).find(|&j| !(b[j].is_ascii_digit() || b[j] == b'.')).unwrap_or(b.len());
            let mut cand = &text[i..end];
            while cand.ends_with('.') {
                cand = &cand[..cand.len() - 1];
            }
            if let Ok(ip) = cand.parse::<std::net::Ipv4Addr>() {
                let o = ip.octets();
                let keep = ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() || ip.is_documentation() || (o[0] == 100 && (64..128).contains(&o[1]));
                out.push_str(if keep { cand } else { "203.0.113.7" });
                i += cand.len();
                continue;
            }
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 一個路徑在 macOS 上的兩種寫法（/tmp 是 /private/tmp 的連結）。/ The two spellings of a path on macOS (/tmp links to /private/tmp).
fn variants(p: &Path) -> Vec<String> {
    let s = p.to_string_lossy().to_string();
    let mut out = vec![s.clone()];
    if let Some(rest) = s.strip_prefix("/private") {
        out.push(rest.to_string());
    } else if s.starts_with("/tmp/") || s.starts_with("/var/") {
        out.push(format!("/private{s}"));
    }
    if let Ok(c) = p.canonicalize() {
        out.push(c.to_string_lossy().to_string());
    }
    out
}

/// 比對用的形狀：拿掉顏色、照空白切開（折行不算）、數字都當 0（時間、port、id、IP、負載）、指紋只看是不是指紋。
/// The shape compared: colour removed, split on whitespace (wrapping doesn't count), every number as 0 (times, ports,
/// ids, addresses, load), a fingerprint only as being one.
fn shape(text: &str) -> Vec<String> {
    let mut words: Vec<String> = telepy_cli::tapi::strip_ansi(text)
        .split_whitespace()
        .map(|w| {
            // 網址裡編碼過的金鑰（每次都是新的一把，折行的位置也跟著變）。/ A URL-encoded key (a new one every run, so it wraps elsewhere too).
            if w.contains("%20") || w.contains("%2") {
                return "%key".to_string();
            }
            if let Some(i) = w.find("SHA256:") {
                return format!("{}SHA256:#", &w[..i]);
            }
            // 傳輸速度（KB/s、MB/s…，有沒有小數）看機器忙不忙。/ A transfer speed (KB/s, MB/s…, with a fraction or not) depends on how busy the machine is.
            if let Some(n) = w.strip_suffix("B/s").map(|n| n.trim_end_matches(['K', 'M', 'G'])).filter(|n| n.chars().all(|c| c.is_ascii_digit() || c == '.')) {
                return if n.is_empty() { "B/s".into() } else { "0B/s".into() };
            }
            let mut out = String::new();
            let mut digit = false;
            for c in w.chars() {
                if c.is_ascii_digit() {
                    if !digit {
                        out.push('0');
                    }
                    digit = true;
                } else {
                    out.push(c);
                    digit = false;
                }
            }
            out
        })
        .collect();
    words.dedup_by(|a, b| a == "%key" && b == "%key");
    // `(22 KB in 1.7 s)` 就是 `(22 KB)`：花了多久滿一秒才寫，有沒有寫看機器忙不忙。
    // `(22 KB in 1.7 s)` is `(22 KB)`: the time is only said from one second on, so whether it is there depends on how busy the machine is.
    while let Some(size) = words.windows(3).position(|w| w[0].ends_with('B') && w[1] == "in" && w[2].starts_with('0')) {
        let Some(end) = words[size + 1..].iter().position(|w| w.ends_with("s)")) else { break };
        words.drain(size + 1..=size + 1 + end);
        words[size].push(')');
    }
    words
}

#[test]
fn how_long_a_copy_took_is_not_compared() {
    for busy in ["✓ scp  a → b (3 files, 22 KB in 1.7 s)", "✓ scp  a → b (3 files, 22\u{a0}KB in 12\u{a0}s)", "✓ scp  a → b (3 files, 22 KB in 2 min 5 s)"] {
        assert_eq!(shape(busy), shape("✓ scp  a → b (3 files, 22 KB)"));
    }
    assert_ne!(shape("(3 files, 22 KB in 1.7 s)"), shape("(3 files, 22 MB)"));
}

/// 範例的形狀放得進這次執行嗎：單獨一個 `…` 可以代表任意多個詞（截掉的），帶 `…` 的詞代表一個被截短的詞。
/// Does the example's shape fit this run: a lone `…` stands for any number of words (what was cut), a word with `…` for one shortened word.
fn fits(example: &[String], run: &[String]) -> bool {
    match example.split_first() {
        None => run.is_empty(),
        Some((w, rest)) if w == "…" => (0..=run.len()).any(|skip| fits(rest, &run[skip..])),
        Some((w, rest)) => match run.split_first() {
            Some((r, run_rest)) => (w == r || w.contains('…')) && fits(rest, run_rest),
            None => false,
        },
    }
}

/// 範例輸出照 `$ ` 那幾行切成幾段（沒有 `$ ` = 一段）。/ The example's output cut at its `$ ` lines (none = one section).
fn sections(output: &[&str]) -> Vec<(Option<String>, Vec<String>)> {
    let mut out: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for l in output {
        if let Some(cmd) = l.strip_prefix("$ ") {
            out.push((Some(cmd.to_string()), Vec::new()));
        } else {
            if out.is_empty() {
                out.push((None, Vec::new()));
            }
            out.last_mut().unwrap().1.push(l.to_string());
        }
    }
    out
}

/// 掃描裡一下就過的階段：這一行有沒有印出來看機器忙不忙，比的時候兩邊都不算。
/// Phases of a scan that pass in a moment: whether they get a line depends on how busy the machine is, so neither side of a
/// comparison counts them.
const PASSING: &[&str] = &["Connecting to the device", "Finding the device's", "Checking ports on", "Recognising web pages", "Looking up names", "Listing what the device", "/32 (1/1)"];

fn passing(line: &str) -> bool {
    PASSING.iter().any(|p| line.contains(p))
}

/// 一次執行印的，名字換過、尾端空白與空行拿掉。/ What a run printed, names swapped, trailing spaces and blank lines dropped.
fn run_lines(out: &BTreeMap<String, Value>, id: &str, names: &Names) -> Option<Vec<String>> {
    let text = out.get(id)?["output"].as_str()?;
    // 終端機上看得到的：`\r` 之後重畫的那一段（進度列），`script` 多送的 ^D 不算。/ What a terminal shows: what was redrawn after the last `\r` (progress bars), without the ^D `script` adds.
    let mut lines: Vec<String> = names.apply(text).lines().map(|l| l.rsplit('\r').next().unwrap_or(l).trim_start_matches("^D").trim_start_matches('\u{8}').trim_end().to_string()).filter(|l| !passing(l)).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    Some(lines)
}

/// 第 `test` 個測試負責的範例，一個一個跟這次執行比。`TELEPY_SAMPLES_UPDATE=1`：對不上的直接寫回 examples/catalogue.rs
/// （之後照舊：太長的自己用 `…` 截、`UPDATE_CLI_EXAMPLES=1 npm test` 重產網頁那份）。
/// Compares each example this test owns with this run. `TELEPY_SAMPLES_UPDATE=1` writes the ones that differ back
/// into examples/catalogue.rs (then as before: cut long ones with `…`, regenerate the web's copy with `UPDATE_CLI_EXAMPLES=1 npm test`).
fn check(test: u8, out: &BTreeMap<String, Value>, names: &Names) {
    let update = std::env::var("TELEPY_SAMPLES_UPDATE").is_ok_and(|v| v == "1");
    let mut problems = Vec::new();
    let mut rewrites: Vec<(&str, Vec<String>)> = Vec::new();
    for (id, _, runs) in SAMPLED.iter().filter(|(_, t, _)| *t == test) {
        let ex = telepy_cli::examples::EXAMPLES.iter().find(|e| e.id == *id).unwrap_or_else(|| panic!("{id}: no such example"));
        let Some(got): Option<Vec<Vec<String>>> = runs.iter().map(|r| run_lines(out, r, names)).collect() else {
            problems.push(format!("{id}: a run is missing ({runs:?}): the lab couldn't do it this time"));
            continue;
        };
        let want = sections(ex.output);
        let same = want.len() == got.len()
            && want.iter().zip(&got).all(|((_, w), g)| {
                let tail = HOST_TAIL.iter().find(|(i, _)| i == id).map(|(_, at)| *at);
                let cut = |lines: &[String]| -> Vec<String> {
                    let end = tail.and_then(|at| lines.iter().position(|l| l.contains(at))).unwrap_or(lines.len());
                    lines[..end].iter().filter(|l| !passing(l)).cloned().collect()
                };
                let (w, g) = (&cut(w), &cut(g));
                if ANY_ORDER.contains(id) {
                    // 每台裝置做完就印：順序每次不同，比的是有哪些行。/ Each device prints when it is done: the order varies, so compare which lines there are.
                    let mut a: Vec<Vec<String>> = w.iter().map(|l| shape(l)).collect();
                    let mut b: Vec<Vec<String>> = g.iter().map(|l| shape(l)).collect();
                    a.sort();
                    b.sort();
                    a == b
                } else {
                    fits(&shape(&w.join("\n")), &shape(&g.join("\n")))
                }
            });
        if same {
            continue;
        }
        // 寫回去的樣子：原本的 `$ ` 行留著，底下換成這次印的。/ What gets written: the `$ ` lines kept, this run under each.
        let mut lines = Vec::new();
        for (i, g) in got.iter().enumerate() {
            if let Some(Some(cmd)) = want.get(i).map(|(c, _)| c.clone()) {
                lines.push(format!("$ {cmd}"));
            }
            lines.extend(g.iter().cloned());
        }
        problems.push(format!("{id}: the example's output no longer matches what telepy prints. This run:\n    {}", lines.iter().map(|l| telepy_cli::tapi::strip_ansi(l)).collect::<Vec<_>>().join("\n    ")));
        rewrites.push((id, lines));
    }
    if update && !rewrites.is_empty() {
        rewrite_examples(&rewrites);
        eprintln!("wrote {} examples' output into src/examples/catalogue.rs; cut long ones with …, then run UPDATE_CLI_EXAMPLES=1 npm test in src/frontend", rewrites.len());
        return;
    }
    assert!(problems.is_empty(), "{} example(s) out of step with the CLI (TELEPY_SAMPLES_UPDATE=1 writes them):\n\n{}", problems.len(), problems.join("\n\n"));
}

static EXAMPLES_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// examples/catalogue.rs 裡那個範例的 `output: &[…],` 那一行換掉（那個檔一個欄位一行，網頁的測試也照這個格式讀）。
/// Replaces the example's `output: &[…],` line in examples/catalogue.rs (one field per line, the format the web's test reads too).
fn rewrite_examples(rewrites: &[(&str, Vec<String>)]) {
    let _guard = EXAMPLES_FILE.lock().unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/examples/catalogue.rs");
    let mut text = std::fs::read_to_string(&path).unwrap();
    for (id, lines) in rewrites {
        // 只找範例：主題（`TOPICS`）也有 `id: "forward"` 這種行。/ Examples only: a topic (`TOPICS`) has lines like `id: "forward"` too.
        let at = text.find(&format!("    Example {{\n        id: \"{id}\",\n")).unwrap_or_else(|| panic!("{id} in examples/catalogue.rs"));
        let start = at + text[at..].find("\n        output: &[").unwrap() + 1;
        let end = start + text[start..].find('\n').unwrap();
        let body = lines.iter().map(|l| rust_string(l)).collect::<Vec<_>>().join(", ");
        text.replace_range(start..end, &format!("        output: &[{body}],"));
    }
    std::fs::write(&path, text).unwrap();
}

fn rust_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 不必有 lab：每個有輸出的範例，不是在上面的表裡重跑，就是寫了為什麼不跑。
/// Needs no lab: every example with output is either re-run by the table above or says why not.
#[test]
fn every_example_with_output_is_rerun_or_says_why_not() {
    let listed: Vec<&str> = SAMPLED.iter().map(|(id, _, _)| *id).chain(NOT_RUN.iter().map(|(id, _)| *id)).collect();
    let missing: Vec<&str> = telepy_cli::examples::EXAMPLES.iter().filter(|e| !e.output.is_empty() && !listed.contains(&e.id)).map(|e| e.id).collect();
    assert!(missing.is_empty(), "examples with output that nothing re-runs: {missing:?} (add them to SAMPLED or NOT_RUN in tests/samples.rs)");
    for id in &listed {
        let ex = telepy_cli::examples::EXAMPLES.iter().find(|e| e.id == *id);
        assert!(ex.is_some_and(|e| !e.output.is_empty()), "{id}: not an example with output");
    }
    // 比對本身：截掉的部分、截短的詞、數字與折行都不算不一樣。/ The comparison itself: cut parts, shortened words, numbers and wrapping don't count as differences.
    let s = |t: &str| shape(t);
    assert!(fits(&s("✓ Ended session 42."), &s("✓ Ended\nsession 7.")));
    assert!(fits(&s("a\n…\nz"), &s("a b c d z")));
    assert!(fits(&s("prefix tpt_fXjjtN…"), &s("prefix tpt_9abcQQ")));
    assert!(!fits(&s("ID TUNNEL USER"), &s("ID TUNNEL USER VIA")));
    assert!(!fits(&s("2 ok"), &s("2 ok, 0 failed")));
    // 公網位址不會進範例。/ No public address reaches an example.
    assert_eq!(public_ips_hidden("address 114.34.69.11 (from 192.168.1.20, 10.0.0.5, 127.0.0.1)."), "address 203.0.113.7 (from 192.168.1.20, 10.0.0.5, 127.0.0.1).");
    assert_eq!(public_ips_hidden("telepy 2.36.0 on 7.2.12-orbstack, 8.8.8.8:53"), "telepy 2.36.0 on 7.2.12-orbstack, 203.0.113.7:53");
}

/// 一個只接受連線的 port（`forward` 等到它有回應才印位址）：先試 `ports` 裡的（沒有就隨便一個）。
/// A port that only accepts connections (`forward` prints its address once the target answers): one of `ports` first, else any.
async fn listen_on(ports: &[u16]) -> u16 {
    let mut l = None;
    for p in ports {
        if let Ok(x) = tokio::net::TcpListener::bind(("127.0.0.1", *p)).await {
            l = Some(x);
            break;
        }
    }
    let l = match l {
        Some(l) => l,
        None => tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(),
    };
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { while l.accept().await.is_ok() {} });
    port
}

/// alice 的兩步驟登入：驗證器 App（真的 API，從剛用 Google 開的登入開始，用後端自己的 TOTP 算碼）、兩把通行金鑰（直接寫進 lab 的資料庫——
/// 真的 WebAuthn 要一個軟體驗證器，不值得為範例拉進 CLI）、用掉兩組備用碼；時間往前調，「多久以前」才像範例。
/// alice's two-step sign-in: the authenticator app (the real API, from a sign-in just made with Google, codes from the backend's own TOTP), two passkeys
/// (written into the lab's database: real WebAuthn needs a software authenticator, not worth pulling into the CLI
/// for a sample), two recovery codes spent; the times moved back so "how long ago" reads like the example.
async fn mfa_set_up(lab: &Lab, user: &LabUser) {
    use telepy_server::mfa;
    let signed_in = lab.app.signed_in(user.id, "google").await;
    let token = signed_in["access_token"].as_str();
    let r = lab.app.post("/api/auth/mfa/totp/setup", token, json!({})).await;
    let secret = mfa::base32_decode(r.json["secret"].as_str().unwrap_or_else(|| panic!("{}", r.text))).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let code = format!("{:06}", mfa::hotp(&secret, mfa::totp_step(now)));
    let r = lab.app.post("/api/auth/mfa/totp/enable", token, json!({"code": code})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let db = &lab.app.state.db;
    for (i, name) in ["MacBook Touch ID", "YubiKey 5C"].iter().enumerate() {
        telepy_server::db::mfa::passkey_create(&mut *db.write.acquire().await.unwrap(), user.id, name, &format!("sample-credential-{i}"), "{}").await.unwrap();
    }
    let ago = |what: &str| format!("strftime('%Y-%m-%d %H:%M:%f000', 'now', '{what}')");
    sqlx::query(&format!("UPDATE telepy_user_mfa SET totp_enabled_at = {} WHERE user_id = ?", ago("-7 days"))).bind(user.id).execute(&db.write).await.unwrap();
    sqlx::query(&format!("UPDATE telepy_passkey SET last_used_at = {} WHERE user_id = ? AND name = 'MacBook Touch ID'", ago("-3 hours"))).bind(user.id).execute(&db.write).await.unwrap();
    sqlx::query(&format!("UPDATE telepy_recovery_code SET used_at = {} WHERE id IN (SELECT id FROM telepy_recovery_code WHERE user_id = ? ORDER BY id LIMIT 2)", ago("-1 days"))).bind(user.id).execute(&db.write).await.unwrap();
}

/// 一個會回網頁的「區網主機」（其實在這台電腦上）。127.0.0.1 與 ::1 都聽：裝置連 `localhost` 時可能先試 ::1，
/// 只聽一邊的話 `forward` 認不出那是網頁。
/// A "LAN host" that answers HTTP (really on this computer), on both 127.0.0.1 and ::1: the device may try ::1 first
/// for `localhost`, and with only one of them `forward` can't tell it is a web page.
async fn serve_web(title: &'static str, usual_port: bool) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // 先試幾個「通常是網頁」的 port（`lan::web::WEB_HTTP_PORTS`）：`forward` 照 port 決定印不印成 http:// 網址。用不到
    // 這點的（`usual_port` = false）不去佔，留給同時在跑的另一份 checkout。
    // A few ports that "usually serve web pages" first (`lan::web::WEB_HTTP_PORTS`): `forward` prints an http:// URL by
    // the port. A server that doesn't need that (`usual_port` false) leaves them to another checkout running at once.
    let mut v4 = None;
    for p in [8008u16, 8081, 8888, 9090, 8000, 3000].into_iter().filter(|_| usual_port) {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            v4 = Some(l);
            break;
        }
    }
    let v4 = match v4 {
        Some(l) => l,
        None => tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(),
    };
    let port = v4.local_addr().unwrap().port();
    let mut listeners = vec![v4];
    if let Ok(v6) = tokio::net::TcpListener::bind(("::1", port)).await {
        listeners.push(v6);
    }
    for l in listeners {
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    if s.read(&mut buf).await.unwrap_or(0) > 0 {
                        let body = format!("<title>{title}</title>");
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
                    }
                });
            }
        });
    }
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sample_outputs() {
    let target = std::env::var("TELEPY_SAMPLES_OUT").ok();
    let Some(lab) = Lab::start().await else { return };
    // 正式環境的同步迴圈：放上清單的金鑰會裝到裝置上（`forward` 前面的金鑰檢查才不會多一段警告）。
    // The production sync loop: a listed key gets installed on the device (so the key check before `forward` has nothing to warn about).
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let alice = lab.user("alice").await;
    let opts = || MachineOpts { shell: true, allow_jump: true, ..Default::default() };
    let web_port = serve_web("NAS", true).await;
    // office-pi 的 80 上是 nginx（`ss` 的樣本這麼說）：`browse ports` 從裝置確認時由這台回應，不看這台電腦的 80 有沒有東西。
    // office-pi runs nginx on 80 (as its `ss` sample says): `browse ports` checks it from the device and this answers,
    // whatever this computer has on its own port 80.
    let nginx = serve_web("Welcome to nginx!", false).await;
    let pi = lab.machine_with("office-pi", &[("pi", &[&lab.service, &alice.key])], MachineOpts { port_alias: Some((80, nginx)), ..opts() }).await;
    let nas = lab.machine_with("nas-box", &[("admin", &[&lab.service, &alice.key])], opts()).await;
    // 裝置的 `hostname` 是它自己的名字（lab 的裝置其實是這台 Mac）。/ A device's `hostname` is its own name (the lab's devices are really this Mac).
    for (m, account, name) in [(&pi, "pi", "office-pi"), (&nas, "admin", "nas-box")] {
        let home = m.account_home(account);
        stub(&home, "hostname", &format!("echo {name}"));
        stub(&home, "uptime", &format!("echo '{UPTIME}'"));
        // `df -h /` 印這台 Mac 的（exec / run 的範例），裝置的探測腳本問的 `df -Pk /` 印一台 Debian 的。
        // `df -h /` prints this Mac's (the exec / run examples); the probe's `df -Pk /` prints a Debian's.
        stub(&home, "df", &format!("case \"$1\" in -Pk) cat <<'TELEPY_EOF'\n{DEBIAN_DF_PK}\nTELEPY_EOF\n;; *) cat <<'TELEPY_EOF'\n{MAC_DF}\nTELEPY_EOF\n;; esac"));
        // 探測腳本看 `uname` 決定是哪一種系統：裝置是 Debian（數字是一個 debian:bookworm-slim 容器印的）。
        // The probe script picks the system by `uname`: the device is a Debian (values printed by a debian:bookworm-slim container).
        stub(&home, "uname", &format!("case \"$*\" in -sr) echo '{DEBIAN_KERNEL}' ;; -m) echo aarch64 ;; -s) echo Linux ;; *) echo '{DEBIAN_UNAME}' ;; esac"));
        // 介面：範例裡的那個區網，加一張 wlan0（迴路位址會被當成不是區網而略過，所以直接寫 192.168.1.20）。
        // Interfaces: the examples' LAN and a wlan0 (a loopback address would be skipped as not a LAN, so 192.168.1.20 as is).
        stub(&home, "ip", "case \"$*\" in '-o -4 addr'*) echo '2: eth0    inet 192.168.1.20/24 brd 192.168.1.255 scope global eth0\\       valid_lft forever preferred_lft forever'; echo '3: wlan0    inet 10.0.0.5/24 brd 10.0.0.255 scope global dynamic wlan0\\       valid_lft 86000sec preferred_lft 86000sec' ;; *) exit 1 ;; esac");
        // 裝置在聽什麼：一台跑著 nginx 的 Debian 的 `ss -ltnH`（第二個測試同一份）。/ What the device listens on: `ss -ltnH` on a Debian running nginx (as in the second test).
        stub(&home, "ss", "cat <<'TELEPY_EOF'\nLISTEN 0      511    0.0.0.0:80 0.0.0.0:*\nLISTEN 0      511       [::]:80    [::]:*\nTELEPY_EOF");
    }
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
    let scopes = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage"];
    // 30 天後才到期：不會每個指令前面都多一段「快到期」。/ Ends in 30 days, so no "expires soon" notice before every command.
    let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "laptop", "scopes": scopes, "expires_at": day(30 * 86_400)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let base = lab.ws_base().await.replace("ws://", "http://");
    let home = short_dir();
    let h = home.path();
    let files = device_files();
    let f = files.path();
    // 這台電腦的金鑰就是 Telepy 裡的那一把（`doctor` 才看得到「金鑰在 Telepy 裡」）。/ This computer's key is the one in Telepy (so `doctor` finds it there).
    let dot = h.join(".ssh");
    std::fs::create_dir_all(&dot).unwrap();
    std::fs::copy(&alice.key.path, dot.join("id_ed25519")).unwrap();
    std::fs::write(dot.join("id_ed25519.pub"), format!("{}\n", alice.key.public)).unwrap();
    let key = dot.join("id_ed25519").to_str().unwrap().to_string();
    let names = Names::new(&base, h, f, lab.gw_port, alice.id, &[(&pi, "pi"), (&nas, "admin")]);
    let mut out = BTreeMap::new();
    let mut aside = BTreeMap::new();

    run(&mut out, "loginToken", h, &["login", &base, "--with-token", &secret], &[]).await;
    // 金鑰放上兩台裝置的清單（平常 `telepy keys add` 之後就是這樣），等同步裝好。
    // The key goes on both devices' lists (as it is after `telepy keys add`), and the sync installs it.
    run(&mut aside, "keysCheck", h, &["keys", "check", "office-pi@pi", "--yes"], &[]).await;
    run(&mut aside, "keysCheck2", h, &["keys", "check", "nas-box@admin", "--yes"], &[]).await;
    run(&mut out, "whoami", h, &["whoami"], &[]).await;
    run(&mut out, "ls", h, &["ls"], &[]).await;
    run(&mut out, "lsJson", h, &["ls", "--online", "--json"], &[]).await;
    // 裝置的探測（平常每天一次）現在就跑：主機名稱、區網位址、裝置資訊。/ The device probe (daily in production) runs now: hostname, LAN addresses, device facts.
    let mut probed = Value::Null;
    for _ in 0..20 {
        let r = lab.app.post(&format!("/api/reverse/server/{}/probe", d1.tunnel_id), Some(&alice.token), json!({})).await;
        if r.status.as_u16() == 200 && r.json["probe_error"].is_null() {
            probed = r.json;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    aside.insert("zProbe".to_string(), probed);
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
    // `config update` 要有東西可以更新：多一條通道，更新、再從檔案拿掉，最後刪掉它（後面的範例照舊只有兩台）。
    // `config update` needs something to bring in: one more tunnel, updated, taken out of the file, then deleted (the
    // examples after this still see two devices).
    let cam = lab.device(&alice, "cam", &pi).await;
    lab.username(&alice, &cam, "pi").await;
    run(&mut out, "configUpdate", h, &["config", "update"], &[]).await;
    run(&mut out, "configRemove", h, &["config", "remove", "cam"], &[]).await;
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=false", cam.tunnel_id), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    run(&mut out, "configInstallWeb", h, &["config", "install", "--all"], &[]).await;
    run(&mut out, "exec", h, &["exec", "office-pi", "--", "uptime"], &[]).await;
    run(&mut out, "execTwo", h, &["exec", "office-pi", "nas-box", "--", "df", "-h", "/"], &[]).await;
    run(&mut out, "execJson", h, &["exec", "--label", "env=prod", "--json", "--", "hostname"], &[]).await;
    std::fs::write(h.join("backup.tar.gz"), vec![7u8; 184_320]).unwrap();
    let (up, syslog) = (format!("office-pi:{}/", f.join("up").display()), format!("office-pi:{}", f.join("syslog").display()));
    run_in(&mut out, "cpUp", h, h, &["cp", "./backup.tar.gz", &up], &[]).await;
    std::fs::write(f.join("syslog"), vec![b'l'; 47 * 1024]).unwrap();
    run_in(&mut out, "cpDown", h, h, &["cp", &syslog, "./telepy-sample-syslog"], &[]).await;
    run(&mut out, "snippets", h, &["snippets", "ls", "--tunnel", "office-pi"], &[]).await;
    run(&mut out, "run", h, &["run", "disk", "office-pi"], &[]).await;
    // 區網兩台：nas（.20）與路由器（.1），只記下來、不連。/ Two LAN hosts, nas (.20) and the router (.1): recorded, never reached.
    run(&mut out, "lanAdd", h, &["lan", "add", "office-pi", "127.0.0.20", "--label", "nas", "--user", "admin"], &[]).await;
    run(&mut out, "lanEdit", h, &["lan", "edit", "office-pi", "nas", "--labels", "rack-2,prod", "--note", "top shelf, UPS on the left"], &[]).await;
    run(&mut aside, "lanAddRouter", h, &["lan", "add", "office-pi", "127.0.0.1", "--label", "router"], &[]).await;
    run(&mut out, "lanLs", h, &["lan", "ls", "office-pi"], &[]).await;
    // 範例裡沒有、但排版改了之後值得看一眼的幾個。/ Not in the examples, but worth a look after a layout change.
    run(&mut out, "zLanShow", h, &["lan", "show", "office-pi", "nas"], &[]).await;
    run(&mut out, "zKeysCheck", h, &["keys", "check", "office-pi@pi"], &[]).await;
    run(&mut out, "zKeysLs", h, &["keys", "ls"], &[]).await;
    run(&mut out, "zVpnCheck", h, &["vpn", "office-pi@pi", "10.99.0.0/24", "--check", "-i", &key], &[]).await;
    run(&mut out, "zSessions", h, &["sessions"], &[]).await;
    run(&mut out, "zStatusMissing", h, &["status", "nope"], &[]).await;
    run(&mut out, "lanMap", h, &["lan", "map", "office-pi"], &[]).await;
    run(&mut out, "lanSchedule", h, &["lan", "schedule", "office-pi", "--every", "6h", "--subnet", "127.0.0.1/32"], &[]).await;
    run(&mut out, "lanWatch", h, &["lan", "watch", "office-pi", "127.0.0.20"], &[]).await;
    run(&mut out, "browsePorts", h, &["browse", "ports", "office-pi"], &[]).await;
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    run_till_quiet(&mut out, "proxyCurl", h, &["proxy", "office-pi", "--port", &free], &[]).await;
    // 走 SSH 的指令一次問好幾件事，紀錄裡誰先誰後不一定：在它們之前錄。/ A command over SSH asks several things at once, logged in no fixed order: recorded before those.
    run(&mut out, "activity", h, &["api", "activity", "--since", "1h", "--limit", "4"], &[]).await;
    run(&mut out, "apiTokens", h, &["api", "tokens"], &[]).await;
    // forward 四種：裝置自己的網頁、區網的網頁（--open，測試裡不開瀏覽器）、HTTPS 的 port、不是網頁的 port。
    // Four forwards: the device's own web page, a LAN web page (--open; no browser in a test), an HTTPS port, a port that isn't a web page.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let to = format!("localhost:{web_port}");
    run_till_quiet(&mut out, "forward", h, &["forward", "office-pi@pi", &to, "--local", &free, "-i", &key], &[]).await;
    let no_browser = [("TELEPY_NO_BROWSER", "1")];
    let lan_web = format!("127.0.0.1:{web_port}");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    run_till_quiet(&mut out, "lanWeb", h, &["forward", "office-pi@pi", &lan_web, "--open", "--local", &free, "-i", &key], &no_browser).await;
    let https = listen_on(&[9443, 10443, 8006, 8443]).await;
    let lan_https = format!("127.0.0.1:{https}");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    run_till_quiet(&mut out, "forwardLan", h, &["forward", "office-pi@pi", &lan_https, "--local", &free, "-i", &key], &[]).await;
    let plain = listen_on(&[]).await;
    let rustdesk = format!("localhost:{plain}");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    run_till_quiet(&mut out, "forwardRustdesk", h, &["forward", "office-pi@pi", &rustdesk, "--local", &free, "-i", &key], &[]).await;
    run(&mut out, "doctor", h, &["doctor"], &[]).await;
    // 一行指令加入：發一張、看一眼、取消；office-pi 的重新加入（沒有盤點過 = 不知道層級，給 sudo 的那條）。
    // The one-command join: mint one, look at it, cancel it; a rejoin of office-pi (never surveyed = level unknown, the sudo command).
    let joined = telepy_cli::tapi::strip_ansi(&run(&mut out, "join", h, &["join", "--print"], &[]).await);
    let ticket = after(&joined, "telepy join wait ").unwrap_or_else(|| panic!("no id in: {joined}"));
    run(&mut out, "joinCheck1", h, &["join", "status", &ticket], &[]).await;
    run(&mut out, "joinCheck2", h, &["join", "cancel", &ticket], &[]).await;
    let rejoined = telepy_cli::tapi::strip_ansi(&run(&mut out, "rejoin", h, &["rejoin", "office-pi", "--print"], &[]).await);
    if let Some(id) = after(&rejoined, "telepy join wait ") {
        run(&mut aside, "rejoinCancel", h, &["join", "cancel", &id], &[]).await;
    }
    run(&mut out, "completions", h, &["completions"], &[("SHELL", "/bin/zsh")]).await;
    {
        // 分享：另一台電腦，它的登入勾過 tunnels:share。bob 的金鑰先放上 office-pi，取消分享時才有東西要拿掉。
        // Sharing, from another computer whose sign-in has tunnels:share ticked. bob's key goes on office-pi first, so that
        // taking the share back has something to take off.
        let (bob, carol, erin) = (lab.user("bob").await, lab.user("carol").await, lab.user("erin").await);
        lab.user("dave").await;
        let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "desk", "scopes": ["tunnels:read", "tunnels:share"], "confirm": ["tunnels:share"], "expires_at": day(30 * 86_400)})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        let desk = short_dir();
        let d = desk.path();
        run(&mut aside, "loginDesk", d, &["login", &base, "--token", r.json["secret"].as_str().unwrap()], &[]).await;
        run(&mut out, "shareAdd", d, &["share", "add", "office-pi", "bob", "--account", "pi"], &[]).await;
        let mine = lab.app.get("/api/reverse/user/keys", Some(&bob.token)).await.json[0]["id"].clone();
        let r = lab.app.post(&format!("/api/reverse/server/{}/device-keys", d1.tunnel_id), Some(&bob.token), json!({"user_key_ids": [mine]})).await;
        assert!(r.status.is_success(), "{}", r.text);
        run(&mut out, "shareEdit", d, &["share", "edit", "office-pi", "bob", "--permission", "edit"], &[]).await;
        run(&mut out, "shareGroupAdd", d, &["share", "group", "add", "ops", "carol", "dave"], &[]).await;
        run(&mut out, "shareGroupLs", d, &["share", "group", "ls"], &[]).await;
        run(&mut out, "shareGroup", d, &["share", "add", "office-pi", "group:ops", "--account", "pi"], &[]).await;
        run(&mut out, "shareFor", d, &["share", "add", "nas-box", "bob", "--account", "admin", "--for", "8h"], &[]).await;
        run(&mut out, "shareLs1", d, &["share", "ls"], &[]).await;
        run(&mut out, "shareLs2", d, &["share", "ls", "office-pi"], &[]).await;
        run(&mut out, "shareRm", d, &["share", "rm", "office-pi", "bob"], &[]).await;
        run_asked(&mut out, "shareGroupEdit", d, &["share", "group", "edit", "ops", "--add", "erin", "--remove", "dave"], &[("Apply it? [y/N]", "y\r")]).await;
        // 兩個申請：要一個帳號三天（說了為什麼）、要更高的權限一天。三天：結束的那天不會是今天，日期才每次都寫得一樣。編號跟範例的指令一樣。
        // Two requests: an account for three days, with a reason, and a higher permission for a day. Three days, so that the end is never today and is written the same way every time. Their numbers are those in the example's commands.
        let r = lab.app.post("/api/reverse/server/usernames", Some(&alice.token), json!({"reverse_server": d1.tunnel_id, "username": "root"})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        let asks = format!("/api/reverse/server/{}/access-requests", d1.tunnel_id);
        for (number, who, wants, minutes) in [
            (12, &carol, json!({"account_ids": [r.json["id"]], "duration_secs": 3 * 86_400, "reason": "on call this weekend"}), 3 * 60 + 5),
            (13, &erin, json!({"permission": "edit", "duration_secs": 86_400, "reason": ""}), 5),
        ] {
            let r = lab.app.post(&asks, Some(&who.token), wants).await;
            let id = r.json["id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
            let at = (chrono::Utc::now() - chrono::Duration::minutes(minutes)).naive_utc().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            sqlx::query("UPDATE telepy_access_request SET id = ?, created_at = ? WHERE id = ?").bind(number).bind(at).bind(id).execute(&lab.app.state.db.write).await.unwrap();
        }
        run(&mut out, "shareRequests", d, &["share", "requests"], &[]).await;
        run_asked(&mut out, "shareApprove", d, &["share", "approve", "12"], &[("Approve it? [y/N]", "y\r")]).await;
        run(&mut out, "shareDecline", d, &["share", "decline", "13"], &[]).await;
    }
    // 兩步驟登入都設好的帳號：驗證器 App 走真的 API（七天前開的），兩把通行金鑰（一把三小時前用過），用掉兩組備用碼。
    // An account with two-step sign-in set up: the authenticator app through the real API (turned on seven days ago),
    // two passkeys (one used three hours ago), two recovery codes spent.
    mfa_set_up(&lab, &alice).await;
    run(&mut out, "mfa", h, &["mfa"], &[]).await;
    {
        // 裝好的樣子：telepy 在 ~/.local/bin（安裝腳本放的地方），~/.zshrc 有補完那一行。
        // As installed: telepy in ~/.local/bin (where the install script puts it), the completion line in ~/.zshrc.
        let bin = h.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::copy(telepy_bin(), bin.join("telepy")).unwrap();
        std::fs::write(h.join(".zshrc"), "eval \"$(telepy completions zsh)\"\n").unwrap();
        let args = ["uninstall", "--dry-run"];
        let o = command_of(bin.join("telepy").to_str().unwrap(), h, &args, &[("SHELL", "/bin/zsh")]).output().await.expect("run telepy");
        out.insert("uninstall".to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout)}));
    }
    run(&mut out, "logout", h, &["logout"], &[]).await;

    if let Some(target) = target {
        std::fs::write(&target, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        eprintln!("wrote {} samples to {target}", out.len());
    }
    check(1, &out, &names);
}

/// 還在跑的 telepy（等瀏覽器那邊做完的 `keys add`）：先啟動，測試去做網頁那一步，再收它印的。
/// A telepy that is still running (`keys add` waiting for the web side): start it, let the test do the web's part, then keep what it printed.
fn spawn(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> tokio::process::Child {
    command(home, args, envs).spawn().expect("spawn telepy")
}

/// 收它印的，直到說出 `what`；收到的交給 [`finish`]。猜它要幾秒的話，機器忙的時候會太早。
/// Keep what it prints until it has said `what`; that goes to [`finish`]. A guess of so many seconds is too early on a busy machine.
async fn until_it_says(child: &mut tokio::process::Child, what: &str) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let stdout = child.stdout.as_mut().expect("what it prints");
    let mut said = Vec::new();
    while !String::from_utf8_lossy(&said).contains(what) {
        let more = tokio::time::timeout(Duration::from_secs(120), stdout.read_buf(&mut said)).await;
        assert!(matches!(more, Ok(Ok(1..))), "it never said {what:?}: {}", String::from_utf8_lossy(&said));
    }
    said
}

/// 一直問伺服器 `path`，直到回答裡有 `found` 要找的。/ Ask the server for `path` again and again until its answer has what `found` looks for.
async fn until_there<T>(lab: &Lab, user: &LabUser, path: &str, found: impl Fn(&Value) -> Option<T>) -> T {
    let mut last = Value::Null;
    for _ in 0..480 {
        last = lab.app.get(path, Some(&user.token)).await.json;
        if let Some(t) = found(&last) {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{path} never had it: {last}")
}

async fn finish(out: &mut BTreeMap<String, Value>, id: &str, args: &[&str], mut said: Vec<u8>, child: tokio::process::Child) -> String {
    let o = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await.expect("telepy finishes").expect("telepy output");
    said.extend(o.stdout);
    let text = String::from_utf8_lossy(&said).into_owned();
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

/// 在一個 78 格寬的假終端機裡跑（`script`）：照終端機寬度折行的（`telepy examples`）、只在終端機上自己傳、畫進度的（scp）。
/// Run inside a 78-column pseudo-terminal (`script`): for what wraps to the terminal's width (`telepy examples`) or copies by itself with its progress only on one (scp).
async fn run_tty(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, cwd: &Path, args: &[&str]) {
    let mut c = tokio::process::Command::new("script");
    c.args(["-q", "/dev/null", "sh", "-c", &format!("stty cols {} rows 40 2>/dev/null; exec \"$0\" --color always \"$@\"", columns())]).arg(telepy_bin()).args(args);
    c.current_dir(cwd)
        .env("TERM", "xterm-256color")
        .env("TELEPY_UI", "human")
        .env_remove("NO_COLOR")
        .env("FORCE_HYPERLINK", "0")
        .env_remove("TELEPY_SSH_VIA")
        .env_remove("TELEPY_SSH_FALLBACK")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .env("HOME", home)
        .env("TMPDIR", "/tmp")
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_SSH_DIR", home.join("ssh"))
        .env("TELEPY_LANG", language())
        .env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_EXEC", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .stdin(std::process::Stdio::null());
    let o = tokio::time::timeout(Duration::from_secs(60), c.output()).await.expect("telepy finishes").expect("run script");
    out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout)}));
}

/// 會問一次的那種：在終端機上照 `steps`（等到的字、按的鍵）回答；問題和回答都留在輸出裡。
/// For what asks a question: answered on a terminal by `steps` (the text waited for, the keys); the question and the answer stay in the output.
async fn run_asked(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, args: &[&str], steps: &'static [(&'static str, &'static str)]) {
    let mut c = std::process::Command::new(telepy_bin());
    c.args(["--color", "always"]).args(args);
    c.envs(command(home, &[], &[]).as_std().get_envs().filter_map(|(k, v)| Some((k, v?)))).env("TERM", "xterm-256color");
    for k in ["NO_COLOR", "TELEPY_URL", "TELEPY_TOKEN", "COLUMNS", "CI"] {
        c.env_remove(k);
    }
    let cols = columns().parse().unwrap();
    let asked = tokio::task::spawn_blocking(move || {
        let mut t = rig::Terminal::open(rig::around(&c), rig::window(cols, 40));
        for (seen, keys) in steps {
            t.wait_for(seen);
            t.press(keys);
        }
        t.end()
    });
    let (code, text) = asked.await.expect("telepy to its end");
    out.insert(id.to_string(), json!({"args": args, "code": code, "output": text}));
}

/// 在提示打字的那種（`telepy sftp`）：每一行都等提示回來才打，最後打 `exit`；輸出是留在終端機上的。
/// Typed at (`telepy sftp`): each line once the prompt is back, and `exit` at the end; the output is what stays on the terminal.
async fn run_typed(out: &mut BTreeMap<String, Value>, id: &str, home: &Path, cwd: &Path, args: &[&str], device: &'static str, lines: &'static [&'static str]) {
    let mut c = std::process::Command::new("/usr/bin/perl");
    c.args(["-e", rig::AROUND]).env("TO", "").arg(telepy_bin()).args(["--color", "always"]).args(args);
    c.envs(command(home, &[], &[]).as_std().get_envs().filter_map(|(k, v)| Some((k, v?)))).env("TERM", "xterm-256color").current_dir(cwd);
    for k in ["NO_COLOR", "TELEPY_SSH_VIA", "TELEPY_SSH_FALLBACK", "TELEPY_URL", "TELEPY_TOKEN", "SSH_AUTH_SOCK", "COLUMNS"] {
        c.env_remove(k);
    }
    let cols = columns().parse().unwrap();
    let typed = tokio::task::spawn_blocking(move || {
        let mut talk = rig::Talk::with(rig::Terminal::open(c, rig::window(cols, 40)), device);
        talk.answer("");
        for line in lines {
            talk.run(line);
        }
        talk.leave()
    });
    let (code, mut text) = typed.await.expect("telepy sftp to its end");
    for not_a_colour in ["\u{1b}[J", "\u{1b}[?7l", "\u{1b}[?7h"] {
        text = text.replace(not_a_colour, "");
    }
    out.insert(id.to_string(), json!({"args": args, "code": code, "output": text}));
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
    let target = std::env::var("TELEPY_SAMPLES_OUT").ok();
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    // 正式環境的同步迴圈（lab 沒有起）：金鑰放上清單之後才會裝到裝置上。/ The production sync loop (the lab doesn't run it): it installs a listed key on the device.
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let alice = lab.user("alice").await;
    let opts = || MachineOpts { shell: true, allow_jump: true, ..Default::default() };
    // `ss` 的樣本說 80 上有 nginx，但這個測試的範例是「80 沒人回應」：連 80 一律連不上（port 0），不看這台電腦的 80。
    // The `ss` sample lists nginx on 80, but this test's examples show nothing answering there: 80 always goes to
    // port 0, which nothing can listen on, whatever this computer has on its own port 80.
    let pi = lab.machine_with("office-pi", &[("pi", &[&lab.service, &alice.key])], MachineOpts { port_alias: Some((80, 0)), ..opts() }).await;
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
    for (home, free) in [(&pi_home, DEBIAN_FREE_1), (&nas_home, DEBIAN_FREE_2)] {
        stub(home, "uname", &format!("cat <<'TELEPY_EOF'\n{DEBIAN_UNAME}\nTELEPY_EOF"));
        stub(home, "free", &format!("cat <<'TELEPY_EOF'\n{free}\nTELEPY_EOF"));
        stub(home, "systemctl", "case \"$1\" in is-active) echo active ;; esac");
        stub(home, "uptime", &format!("echo '{UPTIME}'"));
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
    // Telepy 的金鑰在帳號的檔案裡，跟加入時裝的一樣：`keys check` 才知道裝置讀的是哪個檔。/ Telepy's key is in the account's file, as
    // joining leaves it: that is how `keys check` knows which file the device reads.
    lab.trust_tunnel_key(&d1, "pi").await;
    lab.trust_tunnel_key(&d2, "admin").await;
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
    let home = short_dir();
    let h = home.path();
    let files = device_files();
    let f = files.path();
    let names = Names::new(&base, h, f, lab.gw_port, alice.id, &[(&pi, "pi"), (&nas, "admin")]);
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
    let mut child = spawn(h, &["keys", "add"], &no_browser);
    let said = until_it_says(&mut child, "Waiting for you to add it").await;
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "laptop", "key": public("id_ed25519")})).await;
    assert!(r.status.is_success(), "{}", r.text);
    finish(&mut out, "keysAdd", &["keys", "add"], said, child).await;
    run(&mut out, "keysLs", h, &["keys", "ls"], &[]).await;
    run(&mut out, "keysCheck", h, &["keys", "check", "office-pi@pi", "--yes"], &[]).await;
    // `keys add <檔案> --device`：留著看（`z`），那個範例不印輸出（它等瀏覽器）。放上裝置的是說的那一把，不是 ssh 會送、上面已經裝好的
    // laptop。/ `keys add <file> --device`, kept for a look (`z`): that example shows no output (it waits for the browser).
    // What it puts on the device is the key it was given, not laptop, which ssh offers and which was installed above.
    let work = dot.join("id_work.pub");
    let args = ["keys", "add", work.to_str().unwrap(), "--device", "office-pi@pi"];
    let mut child = spawn(h, &args, &no_browser);
    let said = until_it_says(&mut child, "Waiting for you to add it").await;
    let r = lab.app.post("/api/reverse/user/keys", Some(&alice.token), json!({"host_friendly_name": "laptop-2", "key": public("id_work")})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let said = finish(&mut out, "zKeysAddDevice", &args, said, child).await;
    assert!(said.contains("\"laptop-2\" is installed on office-pi for pi."), "{said}");

    // ---- ssh：指令的輸出就是裝置印的。OpenSSH 展開 `~` 用帳號的家目錄、不是 $HOME，所以金鑰檔明寫。
    // ---- ssh: the output is what the device printed. OpenSSH expands `~` from the account's home, not $HOME, so the key file is named.
    let key = dot.join("id_ed25519");
    let key = key.to_str().unwrap();
    run(&mut out, "sshAccount", h, &["ssh", "office-pi@pi", "-i", key, "--ssh-opt", "-o BatchMode=yes", "--", "uname", "-a"], &[]).await;
    run(&mut out, "sshVia", h, &["config", "install", "--all", "--via", "web"], &[]).await;
    run(&mut out, "vpnAdmin", h, &["config", "vpn-admin"], &[]).await;

    // ---- 依標籤 / 群組執行，CI 的兩種。/ exec by label / group, and the two CI forms.
    run(&mut out, "execLabel", h, &["exec", "--label", "env=prod", "--", "systemctl", "is-active", "nginx"], &[]).await;
    run(&mut out, "execGroup", h, &["exec", "--group", "lab", "--", "free", "-h"], &[]).await;
    let ci = short_dir();
    run_in(&mut out, "ciEnv", ci.path(), ci.path(), &["exec", "--label", "env=prod", "--", "uptime"], &[("TELEPY_URL", &base), ("TELEPY_TOKEN", &secret)]).await;
    let r = lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", d1.tunnel_id), Some(&alice.token), json!({"name": "ci", "scopes": ["ssh:exec", "ssh:files", "proxy:use"], "account": "pi", "expires_at": day(30 * 86_400)})).await;
    assert_eq!(r.status.as_u16(), 201, "{}", r.text);
    let token_file = ci.path().join("telepy.token");
    std::fs::write(&token_file, format!("{}\n", r.json["secret"].as_str().unwrap())).unwrap();
    let ci_env = [("TELEPY_URL", base.as_str()), ("TELEPY_TOKEN_FILE", token_file.to_str().unwrap())];
    run_in(&mut out, "ciTunnelToken1", ci.path(), ci.path(), &["exec", "--", "uptime"], &ci_env).await;
    std::fs::write(ci.path().join("release.tar.gz"), vec![7u8; 48 * 1024]).unwrap();
    let up = format!(":{}/", f.join("up").display());
    run_in(&mut out, "ciTunnelToken2", ci.path(), ci.path(), &["cp", "./release.tar.gz", &up], &ci_env).await;

    // ---- 等核准：一條「sudo 要核准」的規則；telepy 等著的時候由 API 核准。
    // ---- Waiting for approval: a rule that holds sudo; the API approves while telepy waits.
    let r = lab.app.post(&format!("/api/reverse/server/{}/command-rules", d1.tunnel_id), Some(&alice.token), json!({"action": "approve", "pattern": "sudo", "note": "Ask in #ops first"})).await;
    out.insert("zRule".to_string(), json!({"status": r.status.as_u16(), "json": r.json}));
    let args = ["exec", "office-pi", "--wait-approval", "--", "sudo", "systemctl", "restart", "nginx"];
    let mut child = spawn(h, &args, &[]);
    // 伺服器先等 45 秒（`command_rules::AGENT_WAIT`）才回「還在等」，telepy 那時才印等待的那一行；看到了才核准。
    // The server holds the call for 45 s (`command_rules::AGENT_WAIT`) before it answers "still waiting"; telepy prints its waiting line then, and only then is it approved.
    let said = until_it_says(&mut child, "waiting for approval").await;
    let id = until_there(&lab, &alice, "/api/command-requests?status=pending", |r| r["requests"][0]["id"].as_i64()).await;
    let r = lab.app.post(&format!("/api/command-requests/{id}/approve"), Some(&alice.token), json!({})).await;
    assert!(r.status.is_success(), "{}", r.text);
    finish(&mut out, "execApproval", &args, said, child).await;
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
    // 拿回來的是這份，不是這台電腦真的 /etc/hosts（大小不定，超過 1 KiB 單位就變了）。/ The file fetched is this one,
    // not this computer's real /etc/hosts (whose size varies; past 1 KiB the unit changes).
    std::fs::write(f.join("hosts"), "127.0.0.1 localhost\n192.168.1.20 nas\n").unwrap();
    std::fs::create_dir_all(f.join("srv/backup")).unwrap();
    if let Some(id) = host_id {
        let r = lab.app.request(axum::http::Method::PATCH, &format!("{hosts}/{id}"), Some(&alice.token), Some(json!({"ssh_port": lan.port, "label": "nas", "username": "backup"}))).await;
        out.insert("zHostPatch2".to_string(), json!({"status": r.status.as_u16(), "text": r.text}));
    }
    let hosts = format!("office-pi/admin@127.0.0.1:{}", f.join("hosts").display());
    run_in(&mut out, "lanCp1", h, h, &["cp", &hosts, "./hosts"], &[]).await;
    std::fs::write(h.join("backup.tgz"), vec![3u8; 300 * 1024]).unwrap();
    let backup = format!("office-pi/nas:{}/", f.join("srv/backup").display());
    run_in(&mut out, "lanCp2", h, h, &["cp", "./backup.tgz", &backup], &[("TELEPY_LAN_PASSWORD", "pw-123")]).await;
    run(&mut out, "lanRm", h, &["lan", "rm", "office-pi", "nas"], &[]).await;

    // ---- 即時連線與錄影：開著一個網頁終端機。/ Live sessions and recordings: a web terminal held open.
    let r = lab.app.put(&format!("/api/reverse/server/{}/recording", d1.tunnel_id), Some(&alice.token), json!({"enabled": true})).await;
    out.insert("zRecordingOn".to_string(), json!({"status": r.status.as_u16()}));
    let mut t = lab.terminal(&alice, &d1, "pi").await.expect("a web terminal");
    t.expect("login:pi").await;
    t.input("echo hello from the office\r").await;
    t.expect("hello from the office").await;
    // 同時一個筆電的 ssh（`telepy ssh`）：VIA 與 CLIENT 那兩欄才有東西。/ A laptop's ssh (`telepy ssh`) at the same time, so VIA and CLIENT have something to show.
    let mut laptop = spawn(h, &["ssh", "office-pi@pi", "-i", key, "--ssh-opt", "-o BatchMode=yes", "--", "sleep", "60"], &[]);
    until_there(&lab, &alice, "/api/sessions", |r| r["sessions"].as_array()?.iter().find(|s| s["kind"] == "ssh").map(|_| ())).await;
    run(&mut out, "sessions", h, &["sessions"], &[]).await;
    let _ = laptop.kill().await;
    t.close().await;
    // 關掉之後才有長度。/ It has a length once it is closed.
    let recording = until_there(&lab, &alice, "/api/recordings", |r| r["recordings"].as_array()?.iter().find(|x| !x["ended_at"].is_null())?["id"].as_i64()).await;
    run(&mut out, "recordings", h, &["recordings", "ls", "--tunnel", "office-pi"], &[]).await;
    run(&mut out, "play", h, &["recordings", "play", &recording.to_string(), "--speed", "2"], &[]).await;
    // 另開一個，用 `sessions end` 結束它。前面那兩個可能還在清單上，要結束的是多出來的那個。
    // Another one, ended with `sessions end`. The two from before may still be listed: the one to end is the one that was not.
    let ids = |r: &Value| -> Vec<i64> { r["sessions"].as_array().into_iter().flatten().filter_map(|s| s["id"].as_i64()).collect() };
    let before = ids(&lab.app.get("/api/sessions", Some(&alice.token)).await.json);
    let mut t = lab.terminal(&alice, &d1, "pi").await.expect("a web terminal");
    let id = until_there(&lab, &alice, "/api/sessions", |r| ids(r).into_iter().find(|id| !before.contains(id))).await;
    run(&mut out, "sessionsEnd", h, &["sessions", "end", &id.to_string()], &[]).await;
    t.wait_closed().await;

    // ---- 其他：範例自己、登入網址。/ The rest: the examples themselves, the sign-in URL.
    // 還沒跑過 `ls` 的電腦：網頁上的範例留著 `<tunnel>`，不是 lab 的名字。/ A computer where `ls` never ran: the web's sample keeps `<tunnel>`, not the lab's names.
    let new_here = tempfile::tempdir().unwrap();
    run_tty(&mut out, "examples", new_here.path(), h, &["examples", "forward"]).await;
    std::fs::create_dir_all(h.join("project/css")).unwrap();
    std::fs::write(h.join("project/index.html"), "<h1>hi</h1>\n").unwrap();
    std::fs::write(h.join("project/app.js"), vec![b'x'; 18 * 1024]).unwrap();
    std::fs::write(h.join("project/css/site.css"), vec![b'y'; 4 * 1024]).unwrap();
    // rsync 在 scp 之前：scp 先放上去的話 rsync 就沒東西可傳了。/ rsync before scp: once scp has put the files there, rsync has nothing to send.
    run_tty(&mut out, "rsync", h, h, &["rsync", "--identity", key, "--ssh-opt", "-o BatchMode=yes", "-az", "./project", "office-pi@pi:~/"]).await;
    let _ = std::fs::remove_dir_all(pi_home.join("project"));
    run_tty(&mut out, "scp", h, h, &["scp", "-i", key, "--ssh-opt", "-o BatchMode=yes", "-r", "./project", "office-pi@pi:~/"]).await;
    out.insert("zScpLanded".to_string(), json!({"index": pi_home.join("project/index.html").exists(), "css": pi_home.join("project/css/site.css").exists()}));
    run_in(&mut out, "zScpPlain", h, h, &["scp", "-i", key, "--ssh-opt", "-o BatchMode=yes", "-r", "./project", "office-pi@pi:again"], &[]).await;
    // 剛才那個資料夾裡走走：看、下載、上傳。/ Around that same folder: look, download, upload.
    std::fs::write(h.join("new.css"), vec![b'z'; 3 * 1024]).unwrap();
    run_typed(&mut out, "sftp", h, h, &["sftp", "--identity", key, "--ssh-opt", "-o BatchMode=yes", "office-pi@pi"], "office-pi", &["cd project", "ls", "get -r css", "put new.css css"]).await;
    out.insert("zSftpLanded".to_string(), json!({"got": h.join("css/site.css").exists(), "put": pi_home.join("project/css/new.css").exists()}));

    // 瀏覽器登入：telepy 印出網址後等著；這裡代替瀏覽器核可（管理員），再把瀏覽器會打的 loopback 網址打一次。
    // The browser sign-in: telepy prints the URL and waits; the test approves it as the browser would (as the
    // administrator) and then calls the loopback address the browser would be sent to.
    for (id, extra, web) in [("login", None, &alice.token), ("loginOptions", Some("--no-browser"), &alice.token), ("zAdminLogin", None, &lab.admin_token)] {
        let fresh = short_dir();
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
        let (status, text) = web::approve(&lab, web, &url, web::Page::default()).await;
        out.insert(format!("z{id}Authorize"), json!({"status": status, "text": text}));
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

    // 在終端機上、對真的伺服器，途中用瀏覽器登入的幾種：
    // On a terminal against the real server, the ways a browser sign-in comes up on the way:
    {
        let address = "Telepy server address (for example telepy.example.com): ".to_string();
        let signed_in = format!("Signed in to {base} as alice");
        // 登入之後才印的，照這個順序。/ Printed after the sign-in, in this order.
        let then = |said: &str, what: &str| said.split_once(&signed_in).is_some_and(|(_, after)| after.contains(what));

        // 沒寫網址的 `telepy login`：問網址（貼的是某一頁的網址）、確認那是 Telepy、印出照打就能跑的那一行，然後用瀏覽器
        // 登入（問網址時拿到的登入設定直接拿去用）。存的是伺服器的網址，下一個指令用得上。
        // `telepy login` without an address: it is asked for (a page's address is pasted), checked to be a Telepy, the
        // line that runs when typed is printed, and the browser sign-in goes on (with the sign-in settings the question
        // already fetched). What is stored is the server's address, and the next command uses it.
        let fresh = short_dir();
        let (code, said) = signs_in_on_a_terminal(&lab, &alice.token, fresh.path(), &["login"], vec![(address.clone(), format!("{base}/tunnels/1?tab=keys\r"))]).await;
        assert_eq!(code, 0, "{said}");
        assert!(said.lines().any(|l| l.trim_end() == format!("→ telepy login {base}")) && said.contains(&signed_in), "{said}");
        run(&mut out, "zWhoamiAsked", fresh.path(), &["whoami"], &[]).await;
        assert!(out["zWhoamiAsked"]["code"] == 0 && out["zWhoamiAsked"]["output"].as_str().is_some_and(|o| o.contains("alice")), "{}", out["zWhoamiAsked"]);

        // 那份登入過期了（存取權杖到期、伺服器不認得那把 refresh token）：下一個指令在開始之前問，Enter = 好，重新登入，
        // 然後照跑。
        // That sign-in has expired (the access token is due, and the server doesn't know the refresh token): the next
        // command asks before it starts, Enter = yes, signs in again, and then runs.
        let stored = fresh.path().join("config/credentials.json");
        let mut secrets: Value = serde_json::from_str(&std::fs::read_to_string(&stored).unwrap()).unwrap();
        secrets[base.as_str()]["refresh"] = json!("not-one-the-server-knows");
        secrets[base.as_str()]["expires_at"] = json!(1);
        std::fs::write(&stored, secrets.to_string()).unwrap();
        let expired = format!("Your sign-in to {base} has expired. Sign in again now? [Y/n] ");
        let (code, said) = signs_in_on_a_terminal(&lab, &alice.token, fresh.path(), &["ls"], vec![(expired, "\r".to_string())]).await;
        assert_eq!(code, 0, "{said}");
        assert!(then(&said, "office-pi") && !said.contains("→ telepy"), "{said}");

        // 從沒登入過的電腦直接打 `telepy ls`：說沒登入、問網址、登入，然後印出清單。
        // `telepy ls` on a computer that never signed in: it says so, asks for the address, signs in, and prints the list.
        let fresh = short_dir();
        let (code, said) = signs_in_on_a_terminal(&lab, &alice.token, fresh.path(), &["ls"], vec![(address, format!("{base}\r"))]).await;
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("Not signed in.") && then(&said, "office-pi") && !said.contains("→ telepy"), "{said}");

        // 說了是哪一台（`--server`）：不問網址，問要不要登入。/ The server was named (`--server`): no address is asked for, only whether to sign in.
        let fresh = short_dir();
        let not_signed_in = format!("Not signed in to {base}. Sign in now? [Y/n] ");
        let (code, said) = signs_in_on_a_terminal(&lab, &alice.token, fresh.path(), &["--server", base.as_str(), "whoami"], vec![(not_signed_in, "y\r".to_string())]).await;
        assert_eq!(code, 0, "{said}");
        assert!(then(&said, "alice") && !said.contains("server address"), "{said}");

        // `telepy rejoin` 通道與做法都沒說：選通道、Enter 選到的做法是 `--print`，印出完整的指令與真的重新加入指令。
        // `telepy rejoin` with neither the tunnel nor the way: the tunnel is picked, Enter lands on `--print`, and the
        // full command is printed with a real rejoin command.
        let (code, said) = on_a_terminal(h, &["rejoin"], vec![("Choose a tunnel to set up again on its device".into(), "office-pi\r".into()), ("How to set office-pi up again".into(), "\r".into())]).await;
        assert_eq!(code, 0, "{said}");
        // （那一行接在選單收起來的控制碼後面，前面沒有換行。）/ (That line follows the codes that put the menu away, with no line break before it.)
        assert!(said.lines().any(|l| l.trim_end().ends_with("→ telepy rejoin office-pi --print")) && said.contains("tpj_") && said.contains("telepy rejoin --help"), "{said}");

        // `telepy rm` 沒說是哪一條：從清單選（選了不算確認）。名稱打錯，通道還在；打對了才真的刪掉。
        // `telepy rm` without a tunnel: picked from the list (which confirms nothing). With a wrong name typed the
        // tunnel is still there; only the right one deletes it.
        let r = lab.app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "spare", "key": common::device_key("spare"), "reverse_port": common::lab::free_port()})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        let spare = r.json["id"].as_i64().unwrap();
        let r = lab.app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "deleter", "scopes": ["tunnels:read", "tunnels:delete"], "confirm": ["tunnels:delete"], "expires_at": day(86_400)})).await;
        assert_eq!(r.status.as_u16(), 201, "{}", r.text);
        let deleter = r.json["secret"].as_str().unwrap().to_string();
        let rm = ["--server", base.as_str(), "--token", deleter.as_str(), "rm"];
        let pick = ("Choose a tunnel to delete".to_string(), "spare\r".to_string());
        let (code, said) = on_a_terminal(short_dir().path(), &rm, vec![pick.clone(), ("Type the tunnel's name (spare)".into(), "office-pi\r".into())]).await;
        assert!(code == 1 && said.contains("rm spare") && said.contains("nothing was deleted") && !said.contains(&deleter), "{code}: {said}");
        assert!(telepy_server::db::tunnels::by_id(&lab.app.state.db, spare).await.unwrap().is_some(), "another name was typed, so it is still there");
        let (code, said) = on_a_terminal(short_dir().path(), &rm, vec![pick, ("Type the tunnel's name (spare)".into(), "spare\r".into())]).await;
        assert!(code == 0 && said.contains("Deleted spare.") && !said.contains(&deleter), "{code}: {said}");
        assert!(telepy_server::db::tunnels::by_id(&lab.app.state.db, spare).await.unwrap().is_none(), "picked and named: deleted");
    }

    // 用代碼登入：打開站台設定，telepy 印出代碼後等著；這裡做另一台裝置上那一頁做的事（alice）：查代碼、核可。
    // Signing in with a code: the site setting on, telepy prints a code and waits; the test does what the page on
    // another device does (as alice): look the code up, approve.
    sqlx::query("UPDATE site_settings_sitesettings SET signin_device_code = 1 WHERE id = 1").execute(&lab.app.state.db.write).await.unwrap();
    {
        let fresh = short_dir();
        let args = ["login", base.as_str(), "--device"];
        let mut child = spawn(fresh.path(), &args, &[("COMPUTERNAME", "laptop")]);
        let mut stdout = child.stdout.take().unwrap();
        let mut seen = String::new();
        let mut buf = [0u8; 4096];
        while !seen.contains("Ctrl+C") {
            let n = tokio::time::timeout(Duration::from_secs(20), stdout.read(&mut buf)).await.expect("the code").unwrap();
            assert!(n > 0, "telepy login --device ended early: {seen}");
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        let code = seen.split_whitespace().map(|w| w.trim_start_matches(|c: char| !c.is_ascii())).find(|w| w.len() == 9 && w.char_indices().all(|(i, c)| if i == 4 { c == '-' } else { c.is_ascii_uppercase() })).expect("a code").to_string();
        let r = lab.app.post("/api/oauth/device/lookup", Some(alice.token.as_str()), json!({"user_code": code})).await;
        out.insert("zloginDeviceLookup".to_string(), json!({"status": r.status.as_u16(), "text": r.text.chars().take(300).collect::<String>()}));
        // 預設勾著的那些（opt-in 的不勾，跟頁面一樣）。/ The ones ticked by default (opt-in ones unticked, as on the page).
        let scopes: Vec<Value> = r.json["scopes"].as_array().map(|a| a.iter().filter(|s| s["opt_in"] != json!(true)).map(|s| s["name"].clone()).collect()).unwrap_or_default();
        let d = lab
            .app
            .post("/api/oauth/device/decide", Some(alice.token.as_str()), json!({"request_id": r.json["request_id"], "user_code": code, "approve": true, "scopes": scopes, "opt_in": [], "tunnel_ids": null}))
            .await;
        out.insert("zloginDeviceDecide".to_string(), json!({"status": d.status.as_u16(), "text": d.text.chars().take(300).collect::<String>()}));
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(30), stdout.read_to_end(&mut rest)).await;
        seen.push_str(&String::from_utf8_lossy(&rest));
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.ok().and_then(|s| s.ok()).and_then(|s| s.code());
        if status.is_none() {
            let _ = child.kill().await;
        }
        // 代碼每次不同：換成範例上那一組。/ The code differs every run: the example's one instead.
        out.insert("loginDevice".to_string(), json!({"args": args, "code": status, "output": seen.replace(&code, "BCDF-GHJK")}));
    }

    if let Some(target) = target {
        let more = format!("{target}.more.json");
        std::fs::write(&more, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        eprintln!("wrote {} samples to {more}", out.len());
    }
    check(2, &out, &names);
}

/// 給真的終端機跑的 telepy：跟 [`command`] 同樣的環境，但不裝成終端機（`TELEPY_UI`、`COLUMNS`），說英文，不開瀏覽器。
/// telepy for a real terminal: the environment of [`command`], without what makes a pipe pass for one (`TELEPY_UI`,
/// `COLUMNS`), in English, and never opening a browser.
fn for_a_terminal(home: &Path, args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new(telepy_bin());
    c.args(args);
    for (k, v) in command(home, &[], &[("TELEPY_NO_BROWSER", "1"), ("COMPUTERNAME", "laptop")]).as_std().get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c.env("TERM", "xterm-256color").env("TELEPY_LANG", "en");
    for k in ["NO_COLOR", "COLUMNS", "CI", "TELEPY_PLAIN", "TELEPY_UI"] {
        c.env_remove(k);
    }
    c
}

/// 在終端機上跑一個指令，照 `steps`（等到的字、按的鍵）回答，等它結束。回結束碼與印過的字（去掉顏色碼）。
/// Run a command on a terminal, answered by `steps` (the text waited for, the keys), to its end. Returns the exit code
/// and what was printed (colour codes left out).
async fn on_a_terminal(home: &Path, args: &[&str], steps: Vec<(String, String)>) -> (i32, String) {
    let c = for_a_terminal(home, args);
    tokio::task::spawn_blocking(move || {
        let mut t = rig::Terminal::open(rig::around(&c), rig::window(200, 40));
        for (seen, keys) in steps {
            t.wait_for(&seen);
            t.press(&keys);
        }
        let (code, said) = t.end();
        (code, rig::strip(&said))
    })
    .await
    .unwrap()
}

/// 在終端機上跑一個途中會用瀏覽器登入的指令：照 `steps`（等到的字、按的鍵）回答，等它印出登入網址，代替瀏覽器核可，
/// 等它結束。回結束碼與印過的字（去掉顏色碼）。
/// Run, on a terminal, a command that signs in through the browser on its way: answer by `steps` (the text waited for,
/// the keys), wait for the sign-in URL it prints, approve in the browser's place, wait for the end. Returns the exit
/// code and what was printed (colour codes left out).
async fn signs_in_on_a_terminal(lab: &Lab, web: &str, home: &Path, args: &[&str], steps: Vec<(String, String)>) -> (i32, String) {
    let c = for_a_terminal(home, args);
    let (t, url) = tokio::task::spawn_blocking(move || {
        let mut t = rig::Terminal::open(rig::around(&c), rig::window(200, 40));
        for (seen, keys) in steps {
            t.wait_for(&seen);
            t.press(&keys);
        }
        let url = web::link(&t);
        (t, url)
    })
    .await
    .unwrap();
    let (status, text) = web::approve(lab, web, &url, web::Page::default()).await;
    assert_eq!(status, 200, "{text}");
    let (code, said) = tokio::task::spawn_blocking(move || t.end()).await.unwrap();
    (code, rig::strip(&said))
}

/// `telepy update` 對著一個假的發行版伺服器（跟 `tests/update.rs` 同一種做法）：兩個版本（最新的 v2.33.0 與 v2.30.0），
/// 用一把用完即丟的發行金鑰簽（`TELEPY_RELEASE_KEYS` 只信它），archive 裡的 telepy 是一行會報版本的 sh。不用 lab。
/// `telepy update` against a fake release server (the way `tests/update.rs` does it): two releases (v2.33.0, the
/// latest, and v2.30.0), signed with a throwaway release key (`TELEPY_RELEASE_KEYS` trusts only it), the telepy in
/// each archive a one-line sh that reports its version. No lab needed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sample_outputs_of_update() {
    use telepy_cli::update::{archive_name, sha256_hex, target};
    let Some(target) = target() else { return };
    let tmp = short_dir();
    let dir = tmp.path();
    let key = dir.join("release-key");
    let made = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "release", "-f"]).arg(&key).status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("skipping: no ssh-keygen to sign the fake release with");
        return;
    }
    let public = std::fs::read_to_string(key.with_extension("pub")).unwrap().trim().to_string();
    let name = archive_name(target);
    let mut files: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    for (tag, version) in [("v2.33.0", "2.33.0"), ("v2.30.0", "2.30.0")] {
        // 跟真的差不多大（幾 MB）：「下載了多少」那一行才是同一種單位。/ About as large as the real one (a few MB), so the download line uses the same unit.
        let archive = release_archive(&format!("#!/bin/sh\necho 'telepy {version}'\n"), 4 * 1024 * 1024);
        let sums = format!("{}  {name}\n", sha256_hex(&archive));
        let f = dir.join(format!("SHA256SUMS-{version}"));
        std::fs::write(&f, &sums).unwrap();
        let signed = std::process::Command::new("ssh-keygen").args(["-Y", "sign", "-f"]).arg(&key).args(["-n", "telepy-release"]).arg(&f).status().unwrap();
        assert!(signed.success());
        files.insert(format!("/releases/download/{tag}/{name}"), archive);
        files.insert(format!("/releases/download/{tag}/SHA256SUMS"), sums.into_bytes());
        files.insert(format!("/releases/download/{tag}/SHA256SUMS.sig"), std::fs::read(format!("{}.sig", f.display())).unwrap());
    }
    let base = serve_releases(files, "v2.33.0").await;
    let home = dir.join("home");
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let envs = [("TELEPY_RELEASES_URL", base.as_str()), ("TELEPY_RELEASE_KEYS", public.as_str())];
    let mut out = BTreeMap::new();
    for (id, args) in [("update1", vec!["update", "--check"]), ("update2", vec!["update"]), ("updateTo", vec!["update", "--to", "v2.30.0"])] {
        // 每次一個新的複本（`update` 會把它換掉）。/ A fresh copy each time (`update` replaces it).
        let exe = bin.join("telepy");
        let _ = std::fs::remove_file(&exe);
        std::fs::copy(telepy_bin(), &exe).unwrap();
        let o = command_of(exe.to_str().unwrap(), &home, &args, &envs).output().await.expect("run telepy");
        out.insert(id.to_string(), json!({"args": args, "code": o.status.code(), "output": String::from_utf8_lossy(&o.stdout)}));
    }
    let mut names = vec![(base.clone(), "https://github.com/NatLee/telepy/releases".to_string())];
    for d in variants(&home) {
        names.push((d, "~".to_string()));
    }
    names.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    if let Ok(target) = std::env::var("TELEPY_SAMPLES_OUT") {
        std::fs::write(format!("{target}.update.json"), serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
    check(3, &out, &Names(names));
}

/// 一個發行版的 archive：`telepy`（給的內容）與一個不會被壓小的填充檔。/ A release archive: `telepy` (the given script) and a filler that won't compress.
fn release_archive(script: &str, filler: usize) -> Vec<u8> {
    let mut noise = Vec::with_capacity(filler);
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    while noise.len() < filler {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        noise.extend_from_slice(&x.to_le_bytes());
    }
    let mut out = Vec::new();
    {
        let gz = flate2::write::GzEncoder::new(&mut out, flate2::Compression::default());
        let mut b = tar::Builder::new(gz);
        for (name, data, mode) in [("telepy", script.as_bytes(), 0o755), ("LICENSE", &noise[..], 0o644)] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(mode);
            h.set_cksum();
            b.append_data(&mut h, name, data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap();
    }
    out
}

/// 只會發這些檔的發行版伺服器；`/releases/latest` 跟 GitHub 一樣轉到最新的 tag。回 base（`…/releases`）。
/// A release server for these files; `/releases/latest` redirects to the latest tag as GitHub does. Returns the base (`…/releases`).
async fn serve_releases(files: std::collections::HashMap<String, Vec<u8>>, latest: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let files = std::sync::Arc::new(files);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let files = files.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let reply = if path == "/releases/latest" {
                    format!("HTTP/1.1 302 Found\r\nlocation: /releases/tag/{latest}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").into_bytes()
                } else if let Some(body) = files.get(&path) {
                    let mut r = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
                    r.extend_from_slice(body);
                    r
                } else {
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec()
                };
                let _ = s.write_all(&reply).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}/releases")
}
