//! 選用的 Telepy VPN 服務：裝了之後 `telepy vpn` 不必每次問權限（Windows 的「是否允許」提示、macOS / Linux 的 sudo）。
//! Windows 是系統服務（SYSTEM），macOS 是 LaunchDaemon，Linux 是 systemd 的服務（root）；三邊共用下面的核心。
//!
//! 它是高權限的常駐程式，所以幾件事不能馬虎：
//! - **它跑的是只有管理員 / root 改得了的那份 telepy**（`dir()`：`%ProgramFiles%\Telepy`、
//!   `/Library/PrivilegedHelperTools/telepy-vpn`、`/usr/local/lib/telepy-vpn`），不是使用者資料夾裡那份——不然任何以
//!   這個帳號跑的程式換掉 telepy 就拿到最高權限。
//! - **版本跟著 telepy 走，但只收 Telepy 簽過的發行版，而且只升不降**（`apply_update`）：`telepy update` 之後、或
//!   `telepy vpn` 發現版本不同時，把那份發行檔連同 `SHA256SUMS` 與簽章交給服務；服務用編在自己裡面的發行金鑰驗過，
//!   確認比自己新才換，然後結束讓系統把它重新叫起來。所以叫得動服務的人最多只能讓它跑「Telepy 發過的較新版本」。
//! - **只有安裝它的那個帳號叫得動**：安裝時產生一把金鑰，一份在那個帳號的設定目錄，一份在服務這邊（只有管理員 /
//!   root 讀得到）。連線在 127.0.0.1 上，雙方用 HMAC 互相證明（`vpn_link.rs`）。
//! - **它只照 `_vpn` 的參數做事**（`vpn_link::service_accepts`）：不替人讀檔、不連到這台電腦以外的地方、不執行別的東西。
//! - 一次一個 VPN。被砍掉（工作管理員、kill）由系統重新叫起來，不必重新取得權限。
//!
//! `telepy vpn-service install | remove | status` 是使用者下的指令；真正動手的是提升權限後的
//! `telepy _vpn-service install | remove`，服務本體是 `telepy _vpn-service run`。
//!
//! The optional Telepy VPN service: with it `telepy vpn` is not asked for rights each time (Windows' "allow this app"
//! prompt, sudo on macOS / Linux). A system service on Windows (SYSTEM), a LaunchDaemon on macOS, a systemd service on
//! Linux (root); all three share the core below.
//!
//! It is a resident, highly privileged program, so a few things matter:
//! - **It runs a telepy only administrators / root can change** (`dir()`), not the copy in the user's folder —
//!   otherwise any program running as that account could swap telepy and get full rights.
//! - **Its version follows telepy, but it only takes releases Telepy signed, and only newer ones** (`apply_update`):
//!   after `telepy update`, or when `telepy vpn` finds the versions differ, the release archive goes to the service
//!   with `SHA256SUMS` and its signature; the service checks them against the release keys compiled into itself,
//!   makes sure the release is newer than itself, swaps, and exits so the system starts it again. So whoever can drive
//!   the service can at most make it run a newer release Telepy published.
//! - **Only the account that installed it can drive it**: install makes a key, one copy in that account's config
//!   directory, one on the service's side (readable by administrators / root only). The connection is on 127.0.0.1
//!   and both ends prove themselves with HMAC (`vpn_link.rs`).
//! - **It only acts on `_vpn` arguments** (`vpn_link::service_accepts`): it reads no file for a caller, connects
//!   nowhere but this computer, runs nothing else.
//! - One VPN at a time. When it is killed (Task Manager, kill) the system starts it again; no rights are asked anew.
//!
//! `telepy vpn-service install | remove | status` is what the person runs; the work is done by the elevated
//! `telepy _vpn-service install | remove`, and the service itself is `telepy _vpn-service run`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::vpn_link;

/// 服務在 Windows 裡的名字（`sc query TelepyVpn`）。/ The service's name in Windows (`sc query TelepyVpn`).
pub const NAME: &str = "TelepyVpn";
pub const DISPLAY: &str = "Telepy VPN";
pub const DESCRIPTION: &str = "Adds the network adapter and routes for `telepy vpn` so it needs no administrator prompt each time. Only the account that installed it can use it. Remove it with: telepy vpn-service remove";

/// 金鑰檔（兩邊各一份，內容一樣）。/ The key file (one copy on each side, same content).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// 服務在 127.0.0.1 上聽的埠。/ The port the service listens on, on 127.0.0.1.
    pub port: u16,
    /// 64 個十六進位字元。/ 64 hex characters.
    pub key: String,
}

impl Key {
    pub fn new() -> Key {
        let mut raw = [0u8; vpn_link::KEY_LEN];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut raw);
        // 20000–29999：不在系統自己發的臨時埠範圍裡（Windows 是 49152 起）。/ Outside the range the system hands out by itself (49152 up on Windows).
        let port = ((rand::RngCore::next_u32(&mut rand::thread_rng()) % 10000) as u16).saturating_add(20000);
        Key { port, key: hex(&raw) }
    }

    pub fn bytes(&self) -> Option<Vec<u8>> {
        unhex(&self.key).filter(|b| b.len() == vpn_link::KEY_LEN)
    }
}

impl Default for Key {
    fn default() -> Self {
        Self::new()
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    s.as_bytes().as_chunks::<2>().0.iter().map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect()
}

/// 這個帳號的那一份。/ This account's copy.
pub fn user_key_path() -> PathBuf {
    crate::creds::config_dir().join("vpn-service.json")
}

pub fn read_key(path: &Path) -> Option<Key> {
    let key: Key = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (key.port != 0 && key.bytes().is_some()).then_some(key)
}

/// 請求那一行：開一個 VPN（`argv`），或換成新版（`update`，後面接著三段原始資料）。
/// The request line: start a VPN (`argv`), or move to a newer release (`update`, followed by three raw parts).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Request {
    pub proto: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateParts>,
}

/// 新版的三段資料各多長（依序：`SHA256SUMS`、它的簽章、發行檔）。/ How long the three parts of a new release are (in order: `SHA256SUMS`, its signature, the archive).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateParts {
    pub name: String,
    pub sums: usize,
    pub sig: usize,
    pub archive: usize,
}

/// 收的那一邊（root / SYSTEM）肯收的大小上限。/ The most the receiving side (root / SYSTEM) takes.
const MAX_SUMS: usize = 256 * 1024;
const MAX_SIG: usize = 64 * 1024;
const MAX_ARCHIVE: usize = 128 * 1024 * 1024;

/// 一份發行版怎麼交給高權限的那一邊：先說各段多長，再依序送。VPN 服務（socket）與 `telepy update` 經 sudo 換檔（管子）共用。
/// How a release is handed to the side with the rights: how long each part is, then the parts in order. Shared by the VPN
/// service (a socket) and `telepy update`'s swap through sudo (a pipe).
impl UpdateParts {
    pub fn of(r: &crate::update::Release) -> UpdateParts {
        UpdateParts { name: r.name.clone(), sums: r.sums.len(), sig: r.sig.len(), archive: r.archive.len() }
    }

    pub fn fits(&self) -> bool {
        self.sums <= MAX_SUMS && self.sig <= MAX_SIG && self.archive <= MAX_ARCHIVE
    }

    pub fn send(r: &crate::update::Release, to: &mut impl Write) -> std::io::Result<()> {
        to.write_all(&r.sums)?;
        to.write_all(&r.sig)?;
        to.write_all(&r.archive)
    }

    pub fn read(&self, from: &mut impl Read) -> std::io::Result<crate::update::Release> {
        let mut read = |len: usize| -> std::io::Result<Vec<u8>> {
            let mut buf = vec![0u8; len];
            from.read_exact(&mut buf)?;
            Ok(buf)
        };
        Ok(crate::update::Release { name: self.name.clone(), sums: read(self.sums)?, sig: read(self.sig)?, archive: read(self.archive)? })
    }
}

/// 連上這個帳號的服務並互相確認；回（連線、服務的 telepy 版本）。沒裝過 = 錯誤訊息說怎麼裝。
/// Connect to this account's service and check each other; returns (the connection, the service's telepy version).
pub fn connect() -> Result<(TcpStream, String)> {
    let key = read_key(&user_key_path()).ok_or_else(|| anyhow!(ts!("it is not installed for this account")))?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], key.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| anyhow!(tr!("nothing answers on its port ({e})")))?;
    let version = vpn_link::client_handshake(&mut stream, &key.bytes().unwrap_or_default())?;
    Ok((stream, version))
}

/// 把這次 VPN 的參數交給服務；它說好才算開始。/ Hand this VPN's arguments to the service; it starts once the service agrees.
pub fn request(stream: &mut TcpStream, argv: &[String]) -> Result<()> {
    use std::io::Write;
    let line = serde_json::to_string(&Request { proto: vpn_link::PROTO, argv: argv.to_vec(), update: None })?;
    stream.write_all(format!("{line}\n").as_bytes())?;
    answer(stream).map(|_| ())
}

fn answer(stream: &mut TcpStream) -> Result<String> {
    let reply = vpn_link::read_line(stream).context(ts!("the service closed the connection"))?;
    if let Some(why) = reply.strip_prefix("ERR ") {
        // 服務說的是英文（`wire!`）：這一側才翻。/ The service speaks English (`wire!`): translated on this side.
        bail!(tr!("the Telepy VPN service refused: {why}", why = crate::lang::wire::said(why)));
    }
    match reply.strip_prefix("OK") {
        Some(rest) => Ok(rest.trim().to_string()),
        None => bail!(ts!("the Telepy VPN service answered something unexpected")),
    }
}

/// 把一份發行檔交給服務換版；回它換成的版本。換好後服務會自己重啟。
/// Hand a release to the service to move to; returns the version it moved to. The service restarts itself afterwards.
pub fn push_update(stream: &mut TcpStream, r: &crate::update::Release) -> Result<String> {
    let line = serde_json::to_string(&Request { proto: vpn_link::PROTO, argv: vec![], update: Some(UpdateParts::of(r)) })?;
    stream.write_all(format!("{line}\n").as_bytes())?;
    UpdateParts::send(r, stream)?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    answer(stream)
}

/// 服務的東西放哪裡（只有管理員 / root 改得了）。/ Where the service's files live (only administrators / root can change them).
pub fn dir() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).ok_or_else(|| anyhow!(wire_str!("Windows did not say where Program Files is")))?;
        Ok(PathBuf::from(base).join("Telepy"))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(PathBuf::from("/Library/PrivilegedHelperTools/telepy-vpn"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Ok(PathBuf::from("/usr/local/lib/telepy-vpn"))
    }
}

/// 服務跑的那份 telepy 叫什麼。/ The file name of the telepy the service runs.
pub const EXE: &str = if cfg!(windows) { "telepy.exe" } else { "telepy" };

/// 換成一份新的發行版（服務這一邊）：要是 `keys` 簽過的、是這個平台的、而且比 `current` 新。回新版本。
/// 新檔先寫在旁邊並跑一次 `--version` 確認它自己報的版本，再換上去。
/// Move to a new release (the service's side): signed by one of `keys`, for this platform, and newer than `current`.
/// Returns the new version. The new file is written beside the old one and asked for its `--version` before the swap.
pub fn apply_update(keys: &[crate::ssh_key::PublicKey], r: &crate::update::Release, dir: &Path, current: &str) -> Result<String> {
    use crate::update;
    let target = update::target().ok_or_else(|| anyhow!(wire_str!("there is no release for this platform")))?;
    if r.name != update::archive_name(target) {
        bail!(wire!("{} is not this platform's archive", r.name));
    }
    update::check_release(keys, r)?;
    let binary = update::extract_binary(&r.archive, &r.name)?;
    let new = dir.join(format!("new-{EXE}"));
    std::fs::write(&new, &binary).with_context(|| wire!("writing {}", new.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    let reported = std::process::Command::new(&new).arg("--version").output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let version = reported.as_deref().and_then(|l| l.strip_prefix("telepy ")).map(str::to_string);
    let Some(version) = version else {
        let _ = std::fs::remove_file(&new);
        bail!(wire_str!("the release's telepy did not start"));
    };
    if !update::newer(&version, current) {
        let _ = std::fs::remove_file(&new);
        bail!(wire!("the service runs telepy {current} and only moves to a newer release, not to {version}; to put that one in, run: telepy vpn-service install"));
    }
    let exe = dir.join(EXE);
    // Windows 不能蓋掉正在跑的 exe，但可以把它改名：先移開（不成就停，新的刪掉），新的放不上去就把舊的放回來；放不回來
    // 就照實說舊的在哪。/ Windows can't overwrite a running exe, but it can rename it: moved aside first (if that fails,
    // stop and delete the new one), the old one put back when the new one can't go in; if even that fails, say where
    // the old one is.
    #[cfg(windows)]
    {
        let old = dir.join(format!("old-{}-{EXE}", std::process::id()));
        if exe.exists() {
            if let Err(e) = std::fs::rename(&exe, &old) {
                let _ = std::fs::remove_file(&new);
                return Err(e).with_context(|| wire!("moving the running telepy aside ({})", exe.display()));
            }
        }
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::remove_file(&new);
            if old.exists() && (std::fs::rename(&old, &exe).is_err() || !exe.exists()) {
                bail!(wire!("putting the new telepy at {} failed ({e}), and the old one could not be put back: it is {}", exe.display(), old.display()));
            }
            return Err(e).with_context(|| wire!("putting the new telepy at {}", exe.display()));
        }
        if let Some(dll) = update::extract_named(&r.archive, &r.name, crate::wintun::DLL) {
            let _ = crate::wintun::install(&exe, &dll);
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(&new, &exe).with_context(|| wire!("putting the new telepy at {}", exe.display()))?;
    Ok(version)
}

/// 服務該停了（系統說的）。/ The system asked the service to stop.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// 換了新版：結束，讓系統用新的那份重新叫起來。/ A new version is in place: exit, so the system starts the new one.
static RESTART: AtomicBool = AtomicBool::new(false);
/// 正在跑一個 VPN（或正在換版）。/ A VPN is running (or an update is being applied).
static BUSY: AtomicBool = AtomicBool::new(false);

/// 服務的主迴圈：在金鑰檔寫的埠上等，直到系統叫停或換了新版。回 true = 換了新版，該用非零結束碼結束。
/// The service's main loop: wait on the key file's port until the system says stop or a new version is in place.
/// True = a new version is in place: exit with a failure code so the system restarts it.
pub fn listen() -> Result<bool> {
    let dir = dir()?;
    // 上一版留下的檔。/ What an earlier version left behind.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("old-") || name.starts_with("new-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // 上次被硬停時沒收掉的名稱規則（路由跟著網卡走了，規則不會）。/ Name rules an abruptly stopped run left (routes went with the adapter; rules don't).
    if cfg!(windows) {
        let cmd = crate::vpn::windows_nrpt_remove_all();
        if let Some((program, args)) = cmd.split_first() {
            let _ = std::process::Command::new(program).args(args).output();
        }
    }
    let key = read_key(&dir.join("vpn-service.json")).ok_or_else(|| anyhow!("the service has no key"))?;
    let secret = key.bytes().unwrap_or_default();
    let listener = std::net::TcpListener::bind(("127.0.0.1", key.port))?;
    listener.set_nonblocking(true)?;
    while !STOP.load(Ordering::SeqCst) && !RESTART.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let (secret, dir) = (secret.clone(), dir.clone());
                std::thread::spawn(move || {
                    let _ = stream.set_nonblocking(false);
                    handle(stream, &secret, &dir);
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    // 正在跑的 VPN 收好再走（最多 15 秒）。/ Let a running VPN undo its setup first (15 s at most).
    for _ in 0..75 {
        if !BUSY.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(RESTART.load(Ordering::SeqCst))
}

fn handle(mut stream: TcpStream, secret: &[u8], dir: &Path) {
    if vpn_link::server_handshake(&mut stream, secret, crate::VERSION).is_err() {
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(line) = vpn_link::read_line(&mut stream) else { return };
    let refuse = |stream: &mut TcpStream, why: &str| {
        let _ = stream.write_all(format!("ERR {}\n", why.replace('\n', " ")).as_bytes());
    };
    if let Ok(Request { proto, update: Some(parts), .. }) = serde_json::from_str::<Request>(&line) {
        if proto != vpn_link::PROTO || !parts.fits() {
            return refuse(&mut stream, wire_str!("not an update this service understands"));
        }
        if BUSY.swap(true, Ordering::SeqCst) {
            return refuse(&mut stream, wire_str!("a VPN is running through the service; it is updated once that one stops"));
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let release = parts.read(&mut stream);
        // 發行金鑰只認編在服務裡的那幾把（不看環境變數）。/ Only the release keys compiled into the service count (no environment variable).
        let keys = crate::release_key::parse_keys(&crate::release_key::RELEASE_KEYS.join("\n"));
        let done = match release {
            Ok(r) => apply_update(&keys, &r, dir, crate::VERSION).map_err(|e| format!("{e:#}")),
            Err(e) => Err(wire!("the release did not arrive whole ({e})")),
        };
        match done {
            Ok(version) => {
                let _ = stream.write_all(format!("OK {version}\n").as_bytes());
                RESTART.store(true, Ordering::SeqCst);
            }
            Err(why) => refuse(&mut stream, &why),
        }
        BUSY.store(false, Ordering::SeqCst);
        return;
    }
    let _ = stream.set_read_timeout(None);
    let args = check_request(&line).and_then(|argv| crate::parse_helper_args(&argv));
    let args = match args {
        Ok(a) => a,
        Err(why) => return refuse(&mut stream, &why),
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return refuse(&mut stream, wire_str!("another VPN is already running through the service; stop that one first"));
    }
    let _ = stream.write_all(b"OK\n");
    vpn_link::serve(stream, |stop| {
        // 系統要服務停下來時，正在跑的 VPN 也收工。/ When the system stops the service, the running VPN stops too.
        let (flag, done) = (stop.clone(), Arc::new(AtomicBool::new(false)));
        let finished = done.clone();
        std::thread::spawn(move || {
            while !finished.load(Ordering::SeqCst) {
                if STOP.load(Ordering::SeqCst) {
                    flag.store(true, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let result = crate::run_helper(&args, Some(stop));
        done.store(true, Ordering::SeqCst);
        result
    });
    BUSY.store(false, Ordering::SeqCst);
}

/// 把這份 telepy（Windows 還有核對過的 wintun.dll）與金鑰放進服務的資料夾。金鑰檔先收好權限再寫內容。
/// Put this telepy (and, on Windows, the checked wintun.dll) and the key into the service's folder. The key file gets
/// its permissions before its content.
fn place_files(key: &Key) -> Result<PathBuf> {
    let exe = std::env::current_exe().context(wire_str!("find this telepy"))?;
    let dir = dir()?;
    std::fs::create_dir_all(&dir).with_context(|| wire!("creating {}", dir.display()))?;
    let service_exe = dir.join(EXE);
    let mut copied = std::fs::copy(&exe, &service_exe);
    for _ in 0..20 {
        if copied.is_ok() {
            break;
        }
        // 剛停掉的服務可能還抓著檔案一下子。/ A service that just stopped may hold its file a moment longer.
        std::thread::sleep(Duration::from_millis(300));
        copied = std::fs::copy(&exe, &service_exe);
    }
    copied.with_context(|| wire!("copying telepy to {}", dir.display()))?;
    let key_path = dir.join("vpn-service.json");
    #[cfg(windows)]
    {
        let dll = std::fs::read(crate::wintun::beside(&exe)).with_context(|| wire!("{} is not beside telepy.exe", crate::wintun::DLL))?;
        if !crate::wintun::genuine(&dll) {
            bail!(wire!("the {} beside telepy.exe is not Wintun {}'s", crate::wintun::DLL, crate::wintun::VERSION));
        }
        std::fs::write(dir.join(crate::wintun::DLL), &dll).with_context(|| wire!("copying {} to {}", crate::wintun::DLL, dir.display()))?;
        // ACL 收到只剩 SYSTEM 與管理員（S-1-5-18、S-1-5-32-544，不受系統語言影響）。/ The ACL cut down to SYSTEM and administrators (by SID, so the system language doesn't matter).
        std::fs::write(&key_path, b"").with_context(|| wire!("writing {}", key_path.display()))?;
        let out = std::process::Command::new("icacls").args([key_path.display().to_string().as_str(), "/inheritance:r", "/grant:r", "*S-1-5-18:F", "/grant:r", "*S-1-5-32-544:F"]).output().context(wire_str!("cannot run icacls"))?;
        if !out.status.success() {
            bail!(wire!("protecting the service's key: {}", String::from_utf8_lossy(&out.stdout).trim()));
        }
        std::fs::write(&key_path, serde_json::to_vec(key)?)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))?;
        std::fs::set_permissions(&service_exe, std::fs::Permissions::from_mode(0o755))?;
        let _ = std::fs::remove_file(&key_path);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key_path).with_context(|| wire!("writing {}", key_path.display()))?;
        f.write_all(&serde_json::to_vec(key)?)?;
    }
    Ok(service_exe)
}

/// 提升權限後的安裝：停掉舊的、放好檔案與金鑰、向系統註冊並啟動。/ The elevated install: stop an old one, place the files and
/// the key, register with the system and start.
pub fn install(key_file: &Path) -> Result<()> {
    let key = read_key(key_file).ok_or_else(|| anyhow!(wire!("{} holds no key", key_file.display())))?;
    platform::unregister()?;
    let exe = place_files(&key)?;
    platform::register(&exe)
}

/// 提升權限後的移除：停掉、取消註冊，再刪掉服務的資料夾。/ The elevated removal: stop, unregister, then delete the service's folder.
pub fn remove() -> Result<()> {
    platform::unregister()?;
    let dir = dir()?;
    let mut gone = std::fs::remove_dir_all(&dir);
    for _ in 0..20 {
        if gone.is_ok() || !dir.exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
        gone = std::fs::remove_dir_all(&dir);
    }
    gone.with_context(|| wire!("the service is gone, but {} could not be deleted", dir.display()))
}

/// 這台電腦上有沒有註冊這個服務（不用權限）。/ Whether the service is registered on this computer (no rights needed).
pub fn registered() -> bool {
    platform::registered()
}

/// `telepy _vpn-service run`：由系統啟動。/ `telepy _vpn-service run`: started by the system.
pub fn run_service() -> Result<()> {
    platform::run()
}

/// macOS 的 LaunchDaemon 設定：開機就跑，結束了就再叫起來。/ The LaunchDaemon definition on macOS: started at boot, started again whenever it ends.
pub fn launchd_plist(exe: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>{LAUNCHD_LABEL}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>{exe}</string>\n\t\t<string>_vpn-service</string>\n\t\t<string>run</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n\t<key>KeepAlive</key>\n\t<true/>\n</dict>\n</plist>\n"
    )
}

pub const LAUNCHD_LABEL: &str = "info.natlee.telepy.vpn";
pub const LAUNCHD_PLIST: &str = "/Library/LaunchDaemons/info.natlee.telepy.vpn.plist";
pub const SYSTEMD_UNIT: &str = "/etc/systemd/system/telepy-vpn.service";

/// Linux 的 systemd 服務：開機就跑，結束了就再叫起來。/ The systemd unit on Linux: started at boot, started again whenever it ends.
pub fn systemd_unit(exe: &str) -> String {
    format!("[Unit]\nDescription={DISPLAY}: the network device and routes for telepy vpn (remove with: telepy vpn-service remove)\nAfter=network.target\n\n[Service]\nExecStart={exe} _vpn-service run\nRestart=always\nRestartSec=1\n\n[Install]\nWantedBy=multi-user.target\n")
}

#[cfg(unix)]
fn sh(cmd: &str, args: &[&str]) -> Result<()> {
    let out = std::process::Command::new(cmd).args(args).output().with_context(|| wire!("cannot run {}", cmd))?;
    if !out.status.success() {
        bail!("{cmd} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// 沒有主控台的常駐程式：SIGTERM / SIGINT = 收工。/ A resident program without a console: SIGTERM / SIGINT = stop.
#[cfg(unix)]
fn run_until_signalled() -> Result<()> {
    extern "C" fn on_stop(_: libc::c_int) {
        STOP.store(true, Ordering::SeqCst);
    }
    unsafe {
        libc::signal(libc::SIGTERM, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    if listen()? {
        // 換了新版：用失敗的結束碼走，launchd / systemd 會用新的那份再叫起來。/ A new version: leave with a failure code; launchd / systemd start the new one.
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub fn registered() -> bool {
        Path::new(LAUNCHD_PLIST).exists()
    }

    pub fn unregister() -> Result<()> {
        let _ = sh("launchctl", &["bootout", &format!("system/{LAUNCHD_LABEL}")]);
        if registered() {
            std::fs::remove_file(LAUNCHD_PLIST).with_context(|| wire!("deleting {}", LAUNCHD_PLIST))?;
        }
        Ok(())
    }

    pub fn register(exe: &Path) -> Result<()> {
        std::fs::write(LAUNCHD_PLIST, launchd_plist(&exe.display().to_string())).with_context(|| wire!("writing {}", LAUNCHD_PLIST))?;
        sh("launchctl", &["bootstrap", "system", LAUNCHD_PLIST]).context(wire_str!("starting the service"))
    }

    pub fn run() -> Result<()> {
        run_until_signalled()
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::*;

    pub fn registered() -> bool {
        Path::new(SYSTEMD_UNIT).exists()
    }

    pub fn unregister() -> Result<()> {
        if registered() {
            let _ = sh("systemctl", &["disable", "--now", "telepy-vpn.service"]);
            std::fs::remove_file(SYSTEMD_UNIT).with_context(|| wire!("deleting {}", SYSTEMD_UNIT))?;
            let _ = sh("systemctl", &["daemon-reload"]);
        }
        Ok(())
    }

    pub fn register(exe: &Path) -> Result<()> {
        if !Path::new("/run/systemd/system").exists() {
            bail!(wire_str!("this Linux does not run systemd, so there is nothing to keep the service running; telepy vpn keeps asking through sudo"));
        }
        std::fs::write(SYSTEMD_UNIT, systemd_unit(&exe.display().to_string())).with_context(|| wire!("writing {}", SYSTEMD_UNIT))?;
        sh("systemctl", &["daemon-reload"])?;
        sh("systemctl", &["enable", "telepy-vpn.service"])?;
        sh("systemctl", &["restart", "telepy-vpn.service"]).context(wire_str!("starting the service"))
    }

    pub fn run() -> Result<()> {
        run_until_signalled()
    }
}

/// 服務收到一行請求後的判斷：格式版本要認得、參數要是它肯做的。/ What the service decides about a request line: a format it knows, arguments it is willing to act on.
pub fn check_request(line: &str) -> std::result::Result<Vec<String>, String> {
    let req: Request = serde_json::from_str(line).map_err(|_| wire_str!("not a request").to_string())?;
    if req.proto != vpn_link::PROTO {
        return Err(wire!("this telepy and the service speak different versions; update the service: telepy vpn-service install (service: telepy {})", crate::VERSION));
    }
    vpn_link::service_accepts(&req.argv)?;
    Ok(req.argv)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::OsString;

    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    pub fn registered() -> bool {
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).is_ok_and(|m| m.open_service(NAME, ServiceAccess::QUERY_STATUS).is_ok())
    }

    /// 停掉並刪除已有的服務（沒有就算了）；等它真的結束，檔案才換得掉。/ Stop and delete an existing service (fine when
    /// there is none); wait until it really ended, or its files can't be replaced.
    pub fn unregister() -> Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).context(wire_str!("opening the Windows service manager"))?;
        let Ok(service) = manager.open_service(NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE) else { return Ok(()) };
        if service.query_status().is_ok_and(|s| s.current_state != ServiceState::Stopped) {
            let _ = service.stop();
        }
        for _ in 0..100 {
            if service.query_status().map_or(true, |s| s.current_state == ServiceState::Stopped) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        service.delete().context(wire_str!("deleting the old service"))?;
        drop(service);
        // Windows 要等最後一個 handle 關掉才真的刪。/ Windows really deletes it once the last handle is closed.
        for _ in 0..50 {
            if manager.open_service(NAME, ServiceAccess::QUERY_STATUS).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    pub fn register(exe: &Path) -> Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).context(wire_str!("opening the Windows service manager"))?;
        let info = ServiceInfo {
            name: OsString::from(NAME),
            display_name: OsString::from(DISPLAY),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe.to_path_buf(),
            launch_arguments: vec![OsString::from("_vpn-service"), OsString::from("run")],
            dependencies: vec![],
            account_name: None,
            account_password: None,
        };
        let service = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START).context(wire_str!("registering the service"))?;
        let _ = service.set_description(DESCRIPTION);
        // 被砍掉（工作管理員）或換了新版自己結束：Windows 把它再叫起來，不必重新取得權限。一直起不來就越等越久。
        // Killed (Task Manager), or ended by itself after moving to a new version: Windows starts it again, with no
        // rights asked anew. One that keeps failing waits longer each time.
        let again = |secs: u64| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(secs) };
        let _ = service.update_failure_actions(ServiceFailureActions { reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)), reboot_msg: None, command: None, actions: Some(vec![again(1), again(5), again(30)]) });
        let _ = service.set_failure_actions_on_non_crash_failures(true);
        service.start::<&str>(&[]).context(wire_str!("starting the service"))?;
        Ok(())
    }

    windows_service::define_windows_service!(ffi_service_main, service_main);

    pub fn run() -> Result<()> {
        windows_service::service_dispatcher::start(NAME, ffi_service_main).context("this command is started by Windows as a service, not by hand")
    }

    fn service_main(_: Vec<OsString>) {
        let handle = service_control_handler::register(NAME, |event| match event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                STOP.store(true, Ordering::SeqCst);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        });
        let Ok(handle) = handle else { return };
        let status = |state: ServiceState, code: u32| ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::from_secs(15),
            process_id: None,
        };
        let _ = handle.set_service_status(status(ServiceState::Running, 0));
        // 失敗或換了新版 = 非零結束碼，Windows 照「失敗時重新啟動」把它叫起來。/ A failure or a new version = a non-zero exit code, and Windows restarts it as set up above.
        let code = match listen() {
            Ok(false) => 0,
            Ok(true) | Err(_) => 1,
        };
        let _ = handle.set_service_status(status(ServiceState::Stopped, code));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_requests() {
        let key = Key::new();
        assert_eq!(key.key.len(), 64);
        assert_eq!(key.bytes().unwrap().len(), 32);
        assert!((20000..30000).contains(&key.port));
        assert_eq!(unhex(&hex(&[0, 255, 16])).unwrap(), [0, 255, 16]);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex("abc"), None);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vpn-service.json");
        assert_eq!(read_key(&path), None);
        std::fs::write(&path, serde_json::to_vec(&key).unwrap()).unwrap();
        assert_eq!(read_key(&path), Some(key));
        std::fs::write(&path, br#"{"port":0,"key":"00"}"#).unwrap();
        assert_eq!(read_key(&path), None);

        let line = |argv: &[&str], proto: u32| serde_json::to_string(&Request { proto, argv: argv.iter().map(|s| s.to_string()).collect(), update: None }).unwrap();
        assert!(check_request(&line(&["_vpn", "--socks", "127.0.0.1:1080", "--net", "10.0.0.0/8"], vpn_link::PROTO)).is_ok());
        assert!(check_request(&line(&["_vpn", "--socks", "127.0.0.1:1080"], vpn_link::PROTO + 1)).unwrap_err().contains("telepy vpn-service install"));
        assert!(check_request(&line(&["_vpn", "--socks", "10.0.0.9:1080"], vpn_link::PROTO)).is_err());
        assert!(check_request("hello").is_err());
    }

    #[test]
    fn what_telepy_vpn_sends_is_what_the_service_reads() {
        // `telepy vpn` 產生的參數，服務要收、而且讀回來一樣。/ The arguments `telepy vpn` builds are accepted by the service and read back the same.
        let h = crate::vpn::Helper {
            socks_port: 41234,
            nets: vec![crate::vpn::parse_net("10.77.0.0/24").unwrap(), crate::vpn::EVERYTHING],
            dns_domains: vec!["corp.lan".into()],
            dns_server: Some(std::net::Ipv4Addr::new(10, 77, 0, 1)),
            agent: None,
            sshd_names: false,
            bypass: vec!["telepy.example.com".into()],
            block_v6: true,
            owner: 77,
        };
        let mut argv = crate::vpn::helper_argv(&h);
        argv.extend(["--agent".to_string(), "127.0.0.1:41300".to_string(), "--agent-token-hex".to_string(), hex(&[7u8; 32])]);
        let line = serde_json::to_string(&Request { proto: vpn_link::PROTO, argv, update: None }).unwrap();
        let a = crate::parse_helper_args(&check_request(&line).unwrap()).unwrap();
        assert_eq!(a.socks, "127.0.0.1:41234".parse().unwrap());
        assert_eq!(a.nets, ["10.77.0.0/24", "0.0.0.0/0"]);
        assert_eq!(a.dns_domain, ["corp.lan"]);
        assert_eq!(a.bypass, ["telepy.example.com"]);
        assert!(a.block_v6 && a.no_sshd_names && a.control.is_none() && a.agent_token.is_none());
        assert_eq!(a.agent_token_hex.as_deref().and_then(unhex), Some(vec![7u8; 32]));
        assert!(crate::parse_helper_args(&["_vpn".to_string(), "--socks".to_string(), "nonsense".to_string()]).is_err());
    }

    #[test]
    fn a_release_travels_to_the_service_whole() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let service = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let req: Request = serde_json::from_str(&vpn_link::read_line(&mut s).unwrap()).unwrap();
            let parts = req.update.expect("an update request");
            assert!(req.argv.is_empty() && req.proto == vpn_link::PROTO);
            let r = parts.read(&mut s).unwrap();
            s.write_all(b"OK 9.9.9\n").unwrap();
            r
        });
        let sent = crate::update::Release { name: "telepy-x.tar.gz".into(), sums: b"abc  telepy-x.tar.gz\n".to_vec(), sig: b"-----BEGIN SSH SIGNATURE-----".to_vec(), archive: (0..200_000u32).map(|i| i as u8).collect() };
        let mut c = TcpStream::connect(addr).unwrap();
        assert_eq!(push_update(&mut c, &sent).unwrap(), "9.9.9");
        let got = service.join().unwrap();
        assert_eq!((got.name, got.sums, got.sig, got.archive), (sent.name, sent.sums, sent.sig, sent.archive));
    }

    #[test]
    fn the_system_keeps_it_running() {
        let plist = launchd_plist("/Library/PrivilegedHelperTools/telepy-vpn/telepy");
        assert!(plist.contains("<string>info.natlee.telepy.vpn</string>"));
        assert!(plist.contains("<string>/Library/PrivilegedHelperTools/telepy-vpn/telepy</string>\n\t\t<string>_vpn-service</string>\n\t\t<string>run</string>"));
        assert!(plist.contains("<key>KeepAlive</key>\n\t<true/>") && plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(LAUNCHD_PLIST.ends_with(&format!("{LAUNCHD_LABEL}.plist")));
        let unit = systemd_unit("/usr/local/lib/telepy-vpn/telepy");
        assert!(unit.contains("ExecStart=/usr/local/lib/telepy-vpn/telepy _vpn-service run\n"));
        assert!(unit.contains("Restart=always") && unit.contains("WantedBy=multi-user.target"));
    }

    #[test]
    fn a_request_reaches_only_a_service_that_holds_the_key() {
        let key = Key::new();
        let secret = key.bytes().unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let service = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            vpn_link::server_handshake(&mut s, &secret, "9.9.9").unwrap();
            let line = vpn_link::read_line(&mut s).unwrap();
            let reply = match check_request(&line) {
                Ok(_) => "OK\n".to_string(),
                Err(why) => format!("ERR {why}\n"),
            };
            s.write_all(reply.as_bytes()).unwrap();
            let line = vpn_link::read_line(&mut s).unwrap();
            let reply = match check_request(&line) {
                Ok(_) => "OK\n".to_string(),
                Err(why) => format!("ERR {why}\n"),
            };
            s.write_all(reply.as_bytes()).unwrap();
        });
        let mut c = TcpStream::connect(addr).unwrap();
        assert_eq!(vpn_link::client_handshake(&mut c, &key.bytes().unwrap()).unwrap(), "9.9.9");
        request(&mut c, &["_vpn".into(), "--socks".into(), "127.0.0.1:1080".into()]).unwrap();
        let refused = request(&mut c, &["_vpn".into(), "--socks".into(), "127.0.0.1:1080".into(), "--agent-token".into(), "C:\\secret".into()]).unwrap_err();
        assert!(refused.to_string().contains("does not take --agent-token"));
        service.join().unwrap();
    }
}
