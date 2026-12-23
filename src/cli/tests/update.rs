//! `telepy update` 對著一個假的發行版伺服器（`TELEPY_RELEASES_URL`）：`--check` 說有新版；雜湊對不上 → 什麼都沒換；
//! 新的 binary 跑不起來 → 換回原本的；正常的 → 換成新版、不留備份檔。編好的 `telepy` 複製到暫存目錄再跑，不碰真的安裝。
//! `telepy update` against a fake release server (`TELEPY_RELEASES_URL`): `--check` reports the newer release; a
//! checksum mismatch changes nothing; a new binary that doesn't start is rolled back; a good one replaces it and
//! leaves no backup behind. The built `telepy` is copied to a temp dir first, never touching a real install.
//!
//! 只有管理員能改的資料夾：虛擬終端機 + 一支假的 `sudo`（絕不叫真的）。/ A folder only an admin can change: a
//! pseudo-terminal and a stand-in `sudo` (never the real one).
#![cfg(unix)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use telepy_cli::update::{archive_name, sha256_hex, target};

const TAG: &str = "v99.0.0";

/// 一個只會發這幾個檔的發行版伺服器；回 base URL（`…/releases`）。/ A release server for these files; returns its base.
fn serve(files: HashMap<String, Vec<u8>>) -> String {
    counted(files).0
}

/// 同上，連同發行檔被下載了幾次。/ The same, with how often a release's file was downloaded.
fn counted(files: HashMap<String, Vec<u8>>) -> (String, Arc<AtomicUsize>) {
    let downloads = Arc::new(AtomicUsize::new(0));
    let count = downloads.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            reader.read_line(&mut line).unwrap_or(0);
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            let reply = if path == "/releases/latest" {
                // 跟 GitHub 一樣：轉址到那個 tag 的頁面。/ Like GitHub: a redirect to the tag's page.
                format!("HTTP/1.1 302 Found\r\nlocation: /releases/tag/{TAG}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").into_bytes()
            } else if let Some(body) = path.strip_prefix(&format!("/releases/download/{TAG}/")).and_then(|f| files.get(f)) {
                count.fetch_add(1, Ordering::SeqCst);
                let mut r = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
                r.extend_from_slice(body);
                r
            } else {
                b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec()
            };
            let _ = stream.write_all(&reply);
        }
    });
    (format!("http://127.0.0.1:{port}/releases"), downloads)
}

/// 跟發行一樣打包：`telepy` + LICENSE。/ Packed like a release: `telepy` plus LICENSE.
fn archive(binary: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let gz = flate2::write::GzEncoder::new(&mut out, flate2::Compression::default());
        let mut b = tar::Builder::new(gz);
        for (name, data, mode) in [("telepy", binary, 0o755), ("LICENSE", &b"AGPL"[..], 0o644)] {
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

/// 一把用完即丟的發行金鑰（`ssh-keygen`）：回 (私鑰檔, 公鑰那一行)。/ A throwaway release key: (private key file, public key line).
fn release_key(dir: &Path, name: &str) -> (PathBuf, String) {
    let key = dir.join(name);
    let ok = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"]).arg(&key).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "ssh-keygen makes the test's release key");
    (key.clone(), std::fs::read_to_string(key.with_extension("pub")).unwrap().trim().to_string())
}

/// 像 CI 一樣簽 SHA256SUMS：`ssh-keygen -Y sign -n telepy-release`。/ Sign SHA256SUMS the way CI does.
fn sign(dir: &Path, key: &Path, sums: &[u8]) -> Vec<u8> {
    let f = dir.join(format!("SHA256SUMS-{}", std::process::id()));
    std::fs::write(&f, sums).unwrap();
    let _ = std::fs::remove_file(f.with_extension("sig"));
    let ok = Command::new("ssh-keygen").args(["-Y", "sign", "-f"]).arg(key).args(["-n", "telepy-release"]).arg(&f).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "ssh-keygen signs");
    std::fs::read(format!("{}.sig", f.display())).unwrap()
}

/// 發行版的檔案：archive + SHA256SUMS + 它的簽章（`good_sum` = 雜湊是否正確；`key` = 簽的金鑰，None = 沒簽）。
/// The release files: the archive, SHA256SUMS and its signature (`good_sum` = a right checksum; `key` None = unsigned).
fn release(dir: &Path, binary: &[u8], good_sum: bool, key: Option<&Path>) -> HashMap<String, Vec<u8>> {
    let name = archive_name(target().expect("a release target for this platform"));
    let bytes = archive(binary);
    let hash = if good_sum { sha256_hex(&bytes) } else { "0".repeat(64) };
    let sums = format!("{hash}  {name}\n").into_bytes();
    let mut files = HashMap::from([(name.clone(), bytes)]);
    if let Some(k) = key {
        files.insert("SHA256SUMS.sig".to_string(), sign(dir, k, &sums));
    }
    files.insert("SHA256SUMS".to_string(), sums);
    files
}

/// 把編好的 telepy 複製到自己的目錄。/ A private copy of the built telepy.
fn install(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let exe = bin.join("telepy");
    std::fs::copy(env!("CARGO_BIN_EXE_telepy"), &exe).unwrap();
    exe
}

fn telepy(exe: &Path, home: &Path, releases: &str, args: &[&str]) -> (bool, String, String) {
    telepy_trusting(exe, home, releases, "", args)
}

/// `keys` = `TELEPY_RELEASE_KEYS`（信任的發行公鑰）。/ With the trusted release keys.
fn telepy_trusting(exe: &Path, home: &Path, releases: &str, keys: &str, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(exe)
        .args(args)
        .env("HOME", home)
        .env("TELEPY_CONFIG_DIR", home.join("config"))
        .env("TELEPY_RELEASES_URL", releases)
        .env("TELEPY_RELEASE_KEYS", keys)
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn version(exe: &Path) -> String {
    String::from_utf8_lossy(&Command::new(exe).arg("--version").output().unwrap().stdout).trim().to_string()
}

fn leftovers(exe: &Path) -> Vec<String> {
    std::fs::read_dir(exe.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "telepy").collect()
}

#[test]
fn update_checks_verifies_rolls_back_and_replaces() {
    if Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("skipping: no ssh-keygen to sign the fake release with");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let exe = install(tmp.path());
    let before = version(&exe);
    assert!(before.starts_with("telepy "), "{before}");
    let (key, pub_line) = release_key(tmp.path(), "release-key");
    let (other_key, _) = release_key(tmp.path(), "other-key");
    let bin = b"#!/bin/sh\necho 'telepy 99.0.0'\n";

    // 沒簽、別人簽的：拒絕，連 archive 都不下載。/ Unsigned or signed by someone else: refused before the archive is fetched.
    let unsigned = serve(release(tmp.path(), bin, true, None));
    let (ok, _, err) = telepy_trusting(&exe, tmp.path(), &unsigned, &pub_line, &["update"]);
    assert!(!ok && err.contains("SHA256SUMS.sig") && err.contains("signed with a Telepy release key"), "{err}");
    let foreign = serve(release(tmp.path(), bin, true, Some(&other_key)));
    let (ok, _, err) = telepy_trusting(&exe, tmp.path(), &foreign, &pub_line, &["update"]);
    assert!(!ok && err.contains("none of the Telepy release keys"), "{err}");
    // 信任清單是空的（沒有設定公鑰）：也拒絕。/ An empty trust list refuses too.
    let signed = serve(release(tmp.path(), bin, true, Some(&key)));
    let (ok, _, err) = telepy_trusting(&exe, tmp.path(), &signed, "", &["update"]);
    assert!(!ok && (err.contains("no Telepy release key is configured") || err.contains("none of the Telepy release keys")), "{err}");
    assert_eq!(version(&exe), before);
    assert_eq!(leftovers(&exe), Vec::<String>::new());

    // 簽對了但雜湊對不上：拒絕，什麼都沒換。/ Signed, but a wrong checksum: refused, nothing changed.
    let bad_sum = serve(release(tmp.path(), bin, false, Some(&key)));
    let (ok, out, err) = telepy_trusting(&exe, tmp.path(), &bad_sum, &pub_line, &["update", "--check"]);
    assert!(ok, "{err}");
    assert!(out.contains("telepy 99.0.0 is out"), "{out}");
    let (ok, _, err) = telepy_trusting(&exe, tmp.path(), &bad_sum, &pub_line, &["update"]);
    assert!(!ok && err.contains("doesn't match its checksum"), "{err}");
    assert_eq!(version(&exe), before);
    assert_eq!(leftovers(&exe), Vec::<String>::new());

    // 新的 binary 跑不起來：換回原本的。/ A new binary that doesn't start: the old one comes back.
    let broken = serve(release(tmp.path(), b"#!/bin/sh\nexit 3\n", true, Some(&key)));
    let (ok, _, err) = telepy_trusting(&exe, tmp.path(), &broken, &pub_line, &["update"]);
    assert!(!ok && err.contains("didn't start"), "{err}");
    assert_eq!(version(&exe), before, "rolled back");
    assert_eq!(leftovers(&exe), Vec::<String>::new());

    // 正常的：換上新版，不留備份。/ A good one: replaced, no backup left behind.
    let good = serve(release(tmp.path(), bin, true, Some(&key)));
    let (ok, out, err) = telepy_trusting(&exe, tmp.path(), &good, &pub_line, &["update"]);
    assert!(ok, "{err}");
    assert!(out.contains("to 99.0.0 (telepy 99.0.0)"), "{out}");
    assert_eq!(version(&exe), "telepy 99.0.0");
    assert_eq!(leftovers(&exe), Vec::<String>::new());
    // 記下最新的版本（一天一次的檢查用）。/ The latest version is remembered for the daily check.
    let cache = std::fs::read_to_string(tmp.path().join("config/update-check.json")).unwrap();
    assert!(cache.contains("v99.0.0"), "{cache}");
}

#[test]
fn update_refuses_a_version_that_isnt_one() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = install(tmp.path());
    let (ok, _, err) = telepy(&exe, tmp.path(), "http://127.0.0.1:9/releases", &["update", "--to", "latest-and-greatest"]);
    assert!(!ok && err.contains("is not a version"), "{err}");
}

/// VPN 服務換版（`vpn_service::apply_update`）：只收發行金鑰簽過、雜湊對得上、而且比自己新的發行版。
/// The VPN service moving to a new version: only a release signed by a release key, matching its checksum, and newer than itself.
#[test]
fn the_vpn_service_only_moves_to_a_signed_newer_release() {
    use telepy_cli::update::Release;
    use telepy_cli::vpn_service::{apply_update, EXE};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (key, public) = release_key(dir, "release");
    let keys = telepy_cli::release_key::parse_keys(&public);
    let name = archive_name(target().unwrap());
    // 「新版的 telepy」：一支會報版本的小程式。/ "The new telepy": a little program that reports a version.
    let new_telepy = b"#!/bin/sh\necho 'telepy 9.9.9'\n";
    let as_release = |files: &HashMap<String, Vec<u8>>| Release { name: name.clone(), sums: files["SHA256SUMS"].clone(), sig: files.get("SHA256SUMS.sig").cloned().unwrap_or_default(), archive: files[&name].clone() };
    let service = dir.join("service");
    std::fs::create_dir_all(&service).unwrap();
    let running = service.join(EXE);
    std::fs::write(&running, b"the telepy the service runs now").unwrap();
    let untouched = |why: &str| {
        assert_eq!(std::fs::read(&running).unwrap(), b"the telepy the service runs now", "{why}: the running telepy is left alone");
        assert_eq!(std::fs::read_dir(&service).unwrap().count(), 1, "{why}: nothing is left beside it");
    };

    // 別的金鑰簽的。/ Signed with some other key.
    let (stranger, _) = release_key(dir, "stranger");
    let err = apply_update(&keys, &as_release(&release(dir, new_telepy, true, Some(&stranger))), &service, "2.0.0").unwrap_err();
    assert!(format!("{err:#}").contains("not signed with a Telepy release key"), "{err:#}");
    untouched("a stranger's signature");

    // 沒簽。/ Not signed at all.
    assert!(apply_update(&keys, &as_release(&release(dir, new_telepy, true, None)), &service, "2.0.0").is_err());
    untouched("no signature");

    // 簽章是真的，但發行檔被換過。/ A real signature, but the archive was swapped.
    let good = release(dir, new_telepy, true, Some(&key));
    let mut swapped = as_release(&good);
    swapped.archive = archive(b"#!/bin/sh\necho 'telepy 99.0.0'\n");
    let err = apply_update(&keys, &swapped, &service, "2.0.0").unwrap_err();
    assert!(format!("{err:#}").contains("doesn't match its checksum"), "{err:#}");
    untouched("a swapped archive");

    // 簽過、也對得上，但不比現在的新（同版或舊版）：不換。/ Signed and matching, but not newer than what runs (same or older): no swap.
    for current in ["9.9.9", "10.0.0"] {
        let err = apply_update(&keys, &as_release(&good), &service, current).unwrap_err();
        assert!(format!("{err:#}").contains("only moves to a newer release"), "{err:#}");
        untouched("not newer");
    }

    // 簽過、對得上、比較新：換上去。/ Signed, matching and newer: it goes in.
    assert_eq!(apply_update(&keys, &as_release(&good), &service, "2.0.0").unwrap(), "9.9.9");
    assert_eq!(std::fs::read(&running).unwrap(), new_telepy);
    assert_eq!(version(&running), "telepy 9.9.9");
    assert_eq!(std::fs::read_dir(&service).unwrap().count(), 1, "the new file replaced the old one");
}

// ---------------------------------------------------------------- a folder only an admin can change

/// 只有管理員能改的資料夾裡的 telepy：`bin` 寫不進去（0555），旁邊一支假的 `sudo`。它跟真的一樣：從終端機問密碼、清掉環境
/// 變數、放行才讓裡面的指令寫得進去；`right` 以外的密碼都不放行。絕不叫真的 sudo。
/// A telepy in a folder only an admin can change: `bin` is read-only (0555), with a stand-in `sudo` that behaves like the
/// real one: it asks for the password on the terminal, clears the environment, and only when it lets the command run can
/// that write there; any password but `right` is refused. The real sudo is never called.
struct AdminOnly {
    tmp: tempfile::TempDir,
    exe: PathBuf,
    key: PathBuf,
    public: String,
}

impl AdminOnly {
    /// None = 這裡沒辦法測（root 什麼都寫得進去；沒有 ssh-keygen 簽不了發行版）。/ None = can't be tested here (root writes
    /// anywhere; without ssh-keygen there is no signed release).
    fn new() -> Option<Self> {
        // SAFETY: takes nothing, cannot fail.
        if unsafe { libc::geteuid() } == 0 || Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("skipping: needs an ordinary account and ssh-keygen");
            return None;
        }
        let tmp = tempfile::tempdir().unwrap();
        let exe = install(tmp.path()).canonicalize().unwrap();
        let (key, public) = release_key(tmp.path(), "release-key");
        let (bin, tools) = (exe.parent().unwrap().to_path_buf(), tmp.path().join("tools"));
        std::fs::create_dir(&tools).unwrap();
        let sudo = tools.join("sudo");
        let (bin_at, log) = (bin.display(), tmp.path().join("sudo.log"));
        std::fs::write(
            &sudo,
            format!(
                "#!/bin/sh\nprintf '%s ' \"$@\" >> '{log}'; echo >> '{log}'\n[ \"$1\" = -- ] && shift\nprintf 'Password:' > /dev/tty\nread -r said < /dev/tty\n\
                 [ \"$said\" = right ] || {{ echo 'sudo: 1 incorrect password attempt' >&2; exit 1; }}\n\
                 chmod 755 '{bin_at}'\nenv -i HOME=/nowhere PATH=/usr/bin:/bin \"$@\"\ncode=$?\nchmod 555 '{bin_at}'\nexit $code\n",
                log = log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&sudo, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o555)).unwrap();
        Some(Self { tmp, exe, key, public })
    }

    fn serve(&self, binary: &[u8]) -> (String, Arc<AtomicUsize>) {
        counted(release(self.tmp.path(), binary, true, Some(&self.key)))
    }

    fn command(&self, releases: &str, path: &str) -> Command {
        let mut c = Command::new(&self.exe);
        c.arg("update")
            .env("HOME", self.tmp.path())
            .env("TELEPY_CONFIG_DIR", self.tmp.path().join("config"))
            .env("TELEPY_RELEASES_URL", releases)
            .env("TELEPY_RELEASE_KEYS", &self.public)
            .env("TELEPY_NO_KEYRING", "1")
            .env("TERM", "xterm")
            .env("PATH", path);
        c
    }

    fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.tmp.path().join("tools").display())
    }

    /// 假的 sudo 被叫了幾次、怎麼叫。/ How the stand-in sudo was called, a line each time.
    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.tmp.path().join("sudo.log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// 在虛擬終端機裡跑 `telepy update`，看到 `Password:` 就打 `keys`；回（結束碼、畫面上的字）。
    /// Run `telepy update` in a pseudo-terminal, type `keys` at `Password:`; returns (exit code, what was on screen).
    fn update(&self, releases: &str, keys: &str) -> (Option<i32>, String) {
        self.update_in("en", releases, keys)
    }

    fn update_in(&self, lang: &str, releases: &str, keys: &str) -> (Option<i32>, String) {
        let (mut m, mut s) = (0, 0);
        let mut size = libc::winsize { ws_row: 40, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
        // 一次開一個（見 picker.rs）。/ One at a time (see picker.rs).
        static OPENING: Mutex<()> = Mutex::new(());
        let opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) }, 0);
        drop(opening);
        let (mut master, slave) = unsafe { (File::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
        for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        let end = || Stdio::from(slave.try_clone().unwrap());
        let mut c = self.command(releases, &self.path());
        c.env("TELEPY_LANG", lang).stdin(end()).stdout(end()).stderr(end());
        unsafe {
            c.pre_exec(|| {
                // 測試被放到 shell 的背景跑時，Ctrl+C 一開始就是不理會的，telepy 會照辦；這裡的是坐在終端機前的人。
                // Run as a shell's background job, the tests start with Ctrl+C ignored and telepy keeps to that; here
                // somebody sits at the terminal.
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let mut child = c.spawn().unwrap();
        // 這一頭不留著另一端：程式結束後讀的那條執行緒才讀得到盡頭。/ This side keeps none of the other end, so the
        // reading thread reaches the end once the programs are gone.
        drop((c, slave));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mut from, to) = (master.try_clone().unwrap(), seen.clone());
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                to.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let text = || String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
        let give_up = Instant::now() + Duration::from_secs(60);
        let mut typed = false;
        let status = loop {
            if !typed && text().contains("Password:") {
                master.write_all(keys.as_bytes()).unwrap();
                typed = true;
            }
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < give_up, "still running: {}", text());
            std::thread::sleep(Duration::from_millis(10));
        };
        // 最後那幾行可能還在路上：讀到盡頭（最多 5 秒）。/ The last lines may still be on their way: read to the end (5 s at most).
        let give_up = Instant::now() + Duration::from_secs(5);
        while !reader.is_finished() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(10));
        }
        // 句子照寬度折行，比對時接回一行。/ Sentences wrap to the width; joined into one line to compare.
        (status.code(), text().split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

impl Drop for AdminOnly {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(self.exe.parent().unwrap(), std::fs::Permissions::from_mode(0o755));
    }
}

const NEW: &[u8] = b"#!/bin/sh\necho 'telepy 99.0.0'\n";

/// 寫不進去的資料夾：先說會問密碼、下載、驗過，最後只有換檔那一步經 sudo；問一次。
/// A folder it can't write to: it says up front that a password is coming, downloads, checks, and only the swap goes
/// through sudo; asked once.
#[test]
fn an_admin_only_folder_is_updated_by_asking_for_the_password_once() {
    let Some(t) = AdminOnly::new() else { return };
    let (releases, _) = t.serve(NEW);
    let (code, seen) = t.update(&releases, "right\n");
    assert_eq!(code, Some(0), "{seen}");
    let at = |what: &str| seen.find(what).unwrap_or_else(|| panic!("{what:?} is not in: {seen}"));
    assert!(at("only an admin can change") < at("Downloaded") && at("checksum matches") < at("Password:") && at("Password:") < at("to 99.0.0 (telepy 99.0.0)"), "{seen}");
    assert_eq!(version(&t.exe), "telepy 99.0.0");
    assert_eq!(leftovers(&t.exe), Vec::<String>::new());
    let asked = t.asked();
    assert!(asked.len() == 1 && asked[0].starts_with(&format!("-- {} _update", t.exe.display())), "{asked:?}");
}

/// 密碼不對、問密碼時按 Ctrl+C、新的 telepy 跑不起來：什麼都沒換，也說清楚。
/// A wrong password, Ctrl+C at the password, a new telepy that doesn't start: nothing is changed, and it says so.
#[test]
fn an_admin_only_folder_keeps_the_old_telepy_when_the_swap_does_not_happen() {
    let Some(t) = AdminOnly::new() else { return };
    let before = version(&t.exe);
    // 跟真的一樣比管子裝得下的大：sudo 不放行時，telepy 正卡在把它寫過去。/ Larger than a pipe holds, like a real one: when
    // sudo says no, telepy is in the middle of writing it.
    let mut noise = vec![0u8; 1_000_000];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut noise);
    let large: Vec<u8> = NEW.iter().copied().chain(*b"exit\n#").chain(noise.into_iter().map(|b| b | 0x80)).collect();
    assert!(archive(&large).len() > 512 * 1024, "it must not compress to less than a pipe holds");
    let (good, _) = t.serve(&large);
    let (broken, _) = t.serve(b"#!/bin/sh\nexit 3\n");
    for (releases, keys, code, says) in [(&good, "wrong\n", 1, "sudo did not let"), (&good, "\x03", 130, "Stopped. Nothing was changed"), (&broken, "right\n", 1, "didn't start")] {
        let (got, seen) = t.update(releases, keys);
        assert!(got == Some(code) && seen.contains(says), "{keys:?}: {got:?} {seen}");
        assert_eq!(version(&t.exe), before, "{keys:?}");
        assert_eq!(leftovers(&t.exe), Vec::<String>::new(), "{keys:?}");
    }
    // sudo 那一半的錯誤也用這次的語言（`--speak`：sudo 不帶環境變數）。/ What the half under sudo says is in this run's language too (`--speak`: sudo drops the environment).
    let (got, seen) = t.update_in("zh-TW", &broken, "right\n");
    assert!(got == Some(1) && seen.contains("跑不起來") && !seen.contains("didn't start"), "{got:?} {seen}");
}

/// 問不了密碼（沒有終端機）或沒有 sudo：下載之前就停，說該怎麼做。/ No terminal to ask in: it stops before the download and says what to do.
#[test]
fn an_admin_only_folder_without_a_terminal_stops_before_the_download() {
    let Some(t) = AdminOnly::new() else { return };
    let (releases, downloads) = t.serve(NEW);
    let none = t.tmp.path().join("empty");
    for (path, says) in [(t.path(), "sudo telepy update"), (none.display().to_string(), "no sudo")] {
        let out = t.command(&releases, &path).stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains("only an admin can change") && err.contains(says) && err.contains("Nothing was downloaded"), "{err}");
    }
    assert_eq!(downloads.load(Ordering::SeqCst), 0);
    assert_eq!(t.asked(), Vec::<String>::new());
}

/// root 那一半（`_update`）自己再驗一次：別人簽的發行版不放上去。/ The root half (`_update`) checks for itself: a release
/// signed by someone else is not put in.
#[test]
fn the_half_run_as_root_checks_the_release_itself() {
    let Some(t) = AdminOnly::new() else { return };
    std::fs::set_permissions(t.exe.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let before = version(&t.exe);
    let (stranger, _) = release_key(t.tmp.path(), "stranger");
    let name = archive_name(target().unwrap());
    let ask = |files: &HashMap<String, Vec<u8>>, trust: &[&str]| {
        let release = telepy_cli::update::Release { name: name.clone(), sums: files["SHA256SUMS"].clone(), sig: files["SHA256SUMS.sig"].clone(), archive: files[&name].clone() };
        let mut child = Command::new(&t.exe).arg("_update").args(trust).env_remove("TELEPY_RELEASE_KEYS").env("HOME", t.tmp.path()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        telepy_cli::update_rights::hand_over(&release, &mut child.stdin.take().unwrap()).unwrap();
        String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned()
    };
    let foreign = release(t.tmp.path(), NEW, true, Some(&stranger));
    let ours = release(t.tmp.path(), NEW, true, Some(&t.key));
    // 沒說信任誰 = 只認編在裡面的發行金鑰。/ With nobody named, only the built-in release keys count.
    for (files, trust) in [(&foreign, vec!["--trust", t.public.as_str()]), (&ours, vec![])] {
        let said = ask(files, &trust);
        assert!(said.contains("not signed with a Telepy release key"), "{said}");
        assert_eq!(version(&t.exe), before);
        assert_eq!(leftovers(&t.exe), Vec::<String>::new());
    }
    let said = ask(&ours, &["--trust", &t.public]);
    assert!(said.contains("telepy 99.0.0"), "{said}");
    assert_eq!(version(&t.exe), "telepy 99.0.0");
}
