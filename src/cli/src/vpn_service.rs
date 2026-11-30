//! Windows 的 Telepy VPN 服務（選用）：裝了之後 `telepy vpn` 不必每次過 Windows 的「是否允許」提示。
//!
//! 它是 SYSTEM 權限的常駐程式，所以幾件事不能馬虎：
//! - **它跑的是 `%ProgramFiles%\Telepy` 底下的那份 telepy.exe 與 wintun.dll**（只有管理員改得了），不是使用者資料夾裡
//!   那份——不然任何以這個帳號跑的程式換掉 telepy.exe 就拿到 SYSTEM。`telepy update` 之後要再 `telepy vpn-service install`
//!   一次才會換新（版本不同時 `telepy vpn` 會提醒）。
//! - **只有安裝它的那個帳號叫得動**：安裝時產生一把金鑰，一份在那個帳號的設定目錄（別的帳號讀不到），一份在服務這邊
//!   （ACL 收到只剩 SYSTEM 與管理員）。連線在 127.0.0.1 上，雙方用 HMAC 互相證明（`vpn_link.rs`）。
//! - **它只照 `_vpn` 的參數做事**（`vpn_link::service_accepts`）：不替人讀檔、不連到這台電腦以外的地方、不執行別的東西。
//! - 一次一個 VPN。
//!
//! `telepy vpn-service install | remove | status` 是使用者下的指令（各過一次 Windows 的提示）；真正動手的是提升權限後的
//! `telepy _vpn-service install | remove`，服務本體是 `telepy _vpn-service run`。
//!
//! The optional Telepy VPN service on Windows: with it `telepy vpn` needs no "allow this app" prompt each time.
//!
//! It is a resident program running as SYSTEM, so a few things matter:
//! - **It runs the telepy.exe and wintun.dll under `%ProgramFiles%\Telepy`** (only administrators can change them),
//!   not the copy in the user's folder — otherwise any program running as that account could swap telepy.exe and get
//!   SYSTEM. After `telepy update`, `telepy vpn-service install` again brings the service up to date (`telepy vpn`
//!   says so when the versions differ).
//! - **Only the account that installed it can drive it**: install makes a key, one copy in that account's config
//!   directory (unreadable to other accounts), one on the service's side (ACL cut down to SYSTEM and administrators).
//!   The connection is on 127.0.0.1 and both ends prove themselves with HMAC (`vpn_link.rs`).
//! - **It only acts on `_vpn` arguments** (`vpn_link::service_accepts`): it reads no file for a caller, connects
//!   nowhere but this computer, runs nothing else.
//! - One VPN at a time.
//!
//! `telepy vpn-service install | remove | status` is what the person runs (one Windows prompt each); the work is done
//! by the elevated `telepy _vpn-service install | remove`, and the service itself is `telepy _vpn-service run`.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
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
        let port = 20000 + (rand::RngCore::next_u32(&mut rand::thread_rng()) % 10000) as u16;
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
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// 這個帳號的那一份。/ This account's copy.
pub fn user_key_path() -> PathBuf {
    crate::creds::config_dir().join("vpn-service.json")
}

pub fn read_key(path: &Path) -> Option<Key> {
    let key: Key = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (key.port != 0 && key.bytes().is_some()).then_some(key)
}

/// 請求那一行。/ The request line.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub proto: u32,
    pub argv: Vec<String>,
}

/// 連上這個帳號的服務並互相確認；回（連線、服務的 telepy 版本）。沒裝過 = 錯誤訊息說怎麼裝。
/// Connect to this account's service and check each other; returns (the connection, the service's telepy version).
pub fn connect() -> Result<(TcpStream, String)> {
    let key = read_key(&user_key_path()).ok_or_else(|| anyhow!("it is not installed for this account"))?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], key.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| anyhow!("nothing answers on its port ({e})"))?;
    let version = vpn_link::client_handshake(&mut stream, &key.bytes().unwrap_or_default())?;
    Ok((stream, version))
}

/// 把這次 VPN 的參數交給服務；它說好才算開始。/ Hand this VPN's arguments to the service; it starts once the service agrees.
pub fn request(stream: &mut TcpStream, argv: &[String]) -> Result<()> {
    use std::io::Write;
    let line = serde_json::to_string(&Request { proto: vpn_link::PROTO, argv: argv.to_vec() })?;
    stream.write_all(format!("{line}\n").as_bytes())?;
    let reply = vpn_link::read_line(stream).context("the service closed the connection")?;
    match reply.strip_prefix("ERR ") {
        Some(why) => bail!("the Telepy VPN service refused: {why}"),
        None if reply == "OK" => Ok(()),
        None => bail!("the Telepy VPN service answered something unexpected"),
    }
}

/// 服務收到一行請求後的判斷：格式版本要認得、參數要是它肯做的。/ What the service decides about a request line: a format it knows, arguments it is willing to act on.
pub fn check_request(line: &str) -> std::result::Result<Vec<String>, String> {
    let req: Request = serde_json::from_str(line).map_err(|_| "not a request".to_string())?;
    if req.proto != vpn_link::PROTO {
        return Err(format!("this telepy and the service speak different versions; update the service: telepy vpn-service install (service: telepy {})", crate::VERSION));
    }
    vpn_link::service_accepts(&req.argv)?;
    Ok(req.argv)
}

#[cfg(windows)]
pub use windows::*;

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::OsString;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use windows_service::service::{ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType};
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    /// 服務該停了（Windows 說的）。/ Windows asked the service to stop.
    static STOP: AtomicBool = AtomicBool::new(false);
    /// 正在跑一個 VPN。/ A VPN is running.
    static BUSY: AtomicBool = AtomicBool::new(false);

    /// 服務的東西放哪裡（只有管理員改得了）。/ Where the service's files live (only administrators can change them).
    pub fn program_dir() -> Result<PathBuf> {
        let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).ok_or_else(|| anyhow!("Windows did not say where Program Files is"))?;
        Ok(PathBuf::from(base).join("Telepy"))
    }

    fn run(cmd: &str, args: &[&str]) -> Result<()> {
        let out = std::process::Command::new(cmd).args(args).output().with_context(|| format!("cannot run {cmd}"))?;
        if !out.status.success() {
            let said = if out.stderr.iter().any(|b| !b.is_ascii_whitespace()) { &out.stderr } else { &out.stdout };
            bail!("{cmd}: {}", String::from_utf8_lossy(said).trim());
        }
        Ok(())
    }

    /// 停掉並刪除已有的服務（沒有就算了）；等它真的結束，檔案才換得掉。/ Stop and delete an existing service (fine when
    /// there is none); wait until it really ended, or its files can't be replaced.
    fn drop_service(manager: &ServiceManager) -> Result<()> {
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
        service.delete().context("deleting the old service")?;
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

    /// 提升權限後的安裝：把這份 telepy.exe 與核對過的 wintun.dll 複製到 Program Files、放好金鑰、註冊並啟動服務。
    /// The elevated install: copy this telepy.exe and the checked wintun.dll to Program Files, put the key in place,
    /// register the service and start it.
    pub fn install(key_file: &Path) -> Result<()> {
        let key = read_key(key_file).ok_or_else(|| anyhow!("{} holds no key", key_file.display()))?;
        let exe = std::env::current_exe().context("find this telepy")?;
        let dll = std::fs::read(crate::wintun::beside(&exe)).with_context(|| format!("{} is not beside telepy.exe", crate::wintun::DLL))?;
        if !crate::wintun::genuine(&dll) {
            bail!("the {} beside telepy.exe is not Wintun {}'s", crate::wintun::DLL, crate::wintun::VERSION);
        }
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).context("opening the Windows service manager")?;
        drop_service(&manager)?;
        let dir = program_dir()?;
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let service_exe = dir.join("telepy.exe");
        let mut copied = std::fs::copy(&exe, &service_exe);
        for _ in 0..20 {
            if copied.is_ok() {
                break;
            }
            // 剛停掉的服務可能還抓著檔案一下子。/ A service that just stopped may hold its file a moment longer.
            std::thread::sleep(Duration::from_millis(300));
            copied = std::fs::copy(&exe, &service_exe);
        }
        copied.with_context(|| format!("copying telepy.exe to {}", dir.display()))?;
        std::fs::write(dir.join(crate::wintun::DLL), &dll).with_context(|| format!("copying {} to {}", crate::wintun::DLL, dir.display()))?;
        // 金鑰：先建空檔、把 ACL 收到只剩 SYSTEM 與管理員（S-1-5-18、S-1-5-32-544，不受系統語言影響），再寫內容。
        // The key: an empty file first, its ACL cut down to SYSTEM and administrators (by SID, so the system language
        // doesn't matter), and only then the content.
        let key_path = dir.join("vpn-service.json");
        std::fs::write(&key_path, b"").with_context(|| format!("writing {}", key_path.display()))?;
        let key_str = key_path.display().to_string();
        run("icacls", &[&key_str, "/inheritance:r", "/grant:r", "*S-1-5-18:F", "/grant:r", "*S-1-5-32-544:F"]).context("protecting the service's key")?;
        std::fs::write(&key_path, serde_json::to_vec(&key)?)?;
        let info = ServiceInfo {
            name: OsString::from(NAME),
            display_name: OsString::from(DISPLAY),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: service_exe,
            launch_arguments: vec![OsString::from("_vpn-service"), OsString::from("run")],
            dependencies: vec![],
            account_name: None,
            account_password: None,
        };
        let service = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START).context("registering the service")?;
        let _ = service.set_description(DESCRIPTION);
        service.start::<&str>(&[]).context("starting the service")?;
        Ok(())
    }

    /// 提升權限後的移除：停掉、刪除服務，再刪掉 Program Files 底下那個資料夾。/ The elevated removal: stop and delete the
    /// service, then delete its folder under Program Files.
    pub fn remove() -> Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).context("opening the Windows service manager")?;
        drop_service(&manager)?;
        let dir = program_dir()?;
        let mut gone = std::fs::remove_dir_all(&dir);
        for _ in 0..20 {
            if gone.is_ok() || !dir.exists() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(300));
            gone = std::fs::remove_dir_all(&dir);
        }
        gone.with_context(|| format!("the service is gone, but {} could not be deleted", dir.display()))
    }

    /// 這台電腦上有沒有註冊這個服務（不用管理員）。/ Whether the service is registered on this computer (no administrator needed).
    pub fn registered() -> bool {
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).is_ok_and(|m| m.open_service(NAME, ServiceAccess::QUERY_STATUS).is_ok())
    }

    windows_service::define_windows_service!(ffi_service_main, service_main);

    /// `telepy _vpn-service run`：由 Windows 的服務管理員啟動。/ `telepy _vpn-service run`: started by the Windows service manager.
    pub fn run_service() -> Result<()> {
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
        let code = u32::from(listen().is_err());
        let _ = handle.set_service_status(status(ServiceState::Stopped, code));
    }

    fn listen() -> Result<()> {
        let key = read_key(&program_dir()?.join("vpn-service.json")).ok_or_else(|| anyhow!("the service has no key"))?;
        let secret = key.bytes().unwrap_or_default();
        let listener = std::net::TcpListener::bind(("127.0.0.1", key.port))?;
        listener.set_nonblocking(true)?;
        while !STOP.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let secret = secret.clone();
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        handle(stream, &secret);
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
        Ok(())
    }

    fn handle(mut stream: TcpStream, secret: &[u8]) {
        if vpn_link::server_handshake(&mut stream, secret, crate::VERSION).is_err() {
            return;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let Ok(line) = vpn_link::read_line(&mut stream) else { return };
        let _ = stream.set_read_timeout(None);
        let args = check_request(&line).and_then(|argv| crate::parse_helper_args(&argv));
        let args = match args {
            Ok(a) => a,
            Err(why) => {
                let _ = stream.write_all(format!("ERR {}\n", why.replace('\n', " ")).as_bytes());
                return;
            }
        };
        if BUSY.swap(true, Ordering::SeqCst) {
            let _ = stream.write_all(b"ERR another VPN is already running through the service; stop that one first\n");
            return;
        }
        let _ = stream.write_all(b"OK\n");
        vpn_link::serve(stream, |stop| {
            // Windows 要服務停下來時，正在跑的 VPN 也收工。/ When Windows stops the service, the running VPN stops too.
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

        let line = |argv: &[&str], proto: u32| serde_json::to_string(&Request { proto, argv: argv.iter().map(|s| s.to_string()).collect() }).unwrap();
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
        let line = serde_json::to_string(&Request { proto: vpn_link::PROTO, argv }).unwrap();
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
    fn a_request_reaches_only_a_service_that_holds_the_key() {
        use std::io::Write;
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
