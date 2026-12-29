//! `telepy vpn` 的兩半之間的線（Windows）：沒有管理員權限的 `telepy vpn` 顧 SSH，有權限的那一半開網卡、加路由。
//! Windows 沒有 sudo 讓兩半共用同一個終端機，所以特權那一半的輸出與「收工」都走一條本機的 TCP 連線：
//!
//! - **每次問（UAC）**：`telepy vpn` 在 127.0.0.1 上等，提升權限後的 `telepy _vpn --control …` 連回來，先送 32 位元組的
//!   通行碼（存在只有這個帳號讀得到的檔案裡）。
//! - **服務**：`telepy vpn` 連到服務在 127.0.0.1 上的埠，雙方用安裝時留下的金鑰互相證明（HMAC，金鑰不上線），
//!   再送一行 JSON：跟 `_vpn` 一樣的參數。
//!
//! 接上之後兩種都一樣：特權那一半 → 這一邊是一行一行的文字（引擎的輸出），`\x01` 開頭的那行是錯誤；這一邊把寫入端
//! 關掉（或整條斷掉）= 收工，特權那一半收好路由再關線。
//!
//! The line between the two halves of `telepy vpn` (Windows): the unprivileged `telepy vpn` keeps SSH up, the
//! privileged half brings up the adapter and the routes. Windows has no sudo to let both share one terminal, so the
//! privileged half's output and the "stop" travel over a local TCP connection:
//!
//! - **Ask each time (UAC):** `telepy vpn` listens on 127.0.0.1 and the elevated `telepy _vpn --control …` connects
//!   back, sending a 32-byte token first (kept in a file only this account can read).
//! - **Service:** `telepy vpn` connects to the service's port on 127.0.0.1; both prove they hold the key left at
//!   install time (HMAC; the key never travels), then one JSON line follows: the same arguments `_vpn` takes.
//!
//! From there both are the same: privileged half → this side is text, line by line (the engine's output), and a line
//! starting with `\x01` is an error; this side closing its writing end (or the connection dropping) = stop, and the
//! privileged half undoes its routes before it closes the line.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;

/// 這行是錯誤（不是一般輸出）。/ Marks a line as the error (not ordinary output).
pub const ERR_MARK: char = '\u{1}';
/// 通行碼 / 金鑰 / 亂數的長度。/ The length of tokens, keys and nonces.
pub const KEY_LEN: usize = 32;
/// 服務認得的請求格式版本。/ The request format the service understands.
pub const PROTO: u32 = 1;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

// `new_from_slice` 回 `Result` 是因為這個 trait 也給固定金鑰長度的 MAC 用；HMAC 每種長度都收，錯誤發生不了。
// `new_from_slice` returns a `Result` because the trait also serves MACs with a fixed key size; HMAC takes every
// length, so the error cannot happen.
#[allow(clippy::expect_used)]
fn keyed(key: &[u8]) -> Hmac<Sha256> {
    <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length")
}

fn tag(key: &[u8], who: &str, nonce_c: &[u8], nonce_s: &[u8]) -> Vec<u8> {
    let mut mac = keyed(key);
    mac.update(b"telepy-vpn ");
    mac.update(who.as_bytes());
    mac.update(nonce_c);
    mac.update(nonce_s);
    mac.finalize().into_bytes().to_vec()
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn nonce() -> [u8; KEY_LEN] {
    let mut n = [0u8; KEY_LEN];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut n);
    n
}

/// 連服務的這一邊：先確認對面真的是那個服務（它也有金鑰），再證明自己。回服務的 telepy 版本。
/// The side connecting to the service: first make sure the other end really is the service (it holds the key too), then
/// prove ourselves. Returns the service's telepy version.
pub fn client_handshake(stream: &mut TcpStream, key: &[u8]) -> Result<String> {
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let nc = nonce();
    stream.write_all(&nc)?;
    let mut reply = [0u8; KEY_LEN * 2];
    stream.read_exact(&mut reply).context(ts!("the service did not answer"))?;
    let (ns, proof) = reply.split_first_chunk::<KEY_LEN>().map(|(ns, proof)| (ns.as_slice(), proof)).context(ts!("the service's answer is too short"))?;
    if !same(proof, &tag(key, "server", &nc, ns)) {
        bail!(ts!("what answered on the service's port is not the Telepy VPN service installed for this account"));
    }
    stream.write_all(&tag(key, "client", &nc, ns))?;
    let version = read_line(stream)?;
    stream.set_read_timeout(None)?;
    version.strip_prefix("HELLO ").map(str::to_string).ok_or_else(|| anyhow!(ts!("the service refused this account's key")))
}

/// 服務這一邊：證明自己，再確認對方有金鑰。/ The service's side: prove itself, then check the caller holds the key.
pub fn server_handshake(stream: &mut TcpStream, key: &[u8], version: &str) -> Result<()> {
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let mut nc = [0u8; KEY_LEN];
    stream.read_exact(&mut nc)?;
    let ns = nonce();
    stream.write_all(&ns)?;
    stream.write_all(&tag(key, "server", &nc, &ns))?;
    let mut proof = [0u8; KEY_LEN];
    stream.read_exact(&mut proof)?;
    if !same(&proof, &tag(key, "client", &nc, &ns)) {
        bail!("the caller does not hold the key");
    }
    stream.write_all(format!("HELLO {version}\n").as_bytes())?;
    stream.set_read_timeout(None)?;
    Ok(())
}

/// 一個位元組一個位元組讀到換行（握手階段不能多讀，後面的資料是別人的）。
/// Read up to a newline byte by byte (nothing may be read ahead during the handshake: what follows belongs to others).
pub fn read_line(stream: &mut TcpStream) -> Result<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    while out.len() < 64 * 1024 {
        stream.read_exact(&mut b)?;
        if b[0] == b'\n' {
            return Ok(String::from_utf8_lossy(&out).trim_end_matches('\r').to_string());
        }
        out.push(b[0]);
    }
    bail!("the line is too long")
}

/// 特權那一半：把引擎的輸出接到這條線上，線一斷（或對方關掉寫入端）就請引擎收工；引擎的錯誤用 `\x01` 那行送回去。
/// `run` 拿到的旗標變成 true = 該收工了。
/// The privileged half: the engine's output goes to this line, and once the line drops (or the other side closes its
/// writing end) the engine is asked to stop; an engine error goes back as the `\x01` line. The flag `run` gets turns
/// true when it is time to stop.
pub fn serve(stream: TcpStream, run: impl FnOnce(Arc<AtomicBool>) -> Result<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let _ = stream.set_nodelay(true);
    if let Ok(mut watch) = stream.try_clone() {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            // 對方不會送資料：讀到 0 或錯誤 = 它走了 / 要收工。/ The other side sends nothing: 0 or an error = gone, or asking to stop.
            while matches!(watch.read(&mut buf), Ok(n) if n > 0) {}
            stop.store(true, Ordering::SeqCst);
        });
    }
    crate::vpn_engine::set_sink(stream.try_clone().ok());
    let result = run(stop);
    crate::vpn_engine::set_sink(None);
    let mut stream = stream;
    if let Err(e) = result {
        let _ = writeln!(stream, "{ERR_MARK}{}", format!("{e:#}").replace('\n', " "));
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

/// 沒有權限的這一邊：把那一半的輸出印出來，直到它關線。`stopping` 變成 true（Ctrl-C）就關掉寫入端請它收工，
/// 再等它收好（最多 20 秒）。回結束碼：0 = 正常，1 = 它回報了錯誤或沒收好。
/// The unprivileged side: print the other half's output until it closes the line. Once `stopping` turns true (Ctrl-C)
/// the writing end is closed to ask it to stop, and it gets up to 20 s to finish. Returns the exit code: 0 = fine,
/// 1 = it reported an error or did not finish.
pub fn drive(stream: TcpStream, stopping: impl Fn() -> bool) -> i32 {
    let (tx, rx) = std::sync::mpsc::channel::<(bool, bool)>();
    let Ok(reader) = stream.try_clone() else { return 1 };
    // 那一半是舊版的服務、把不該開的 VPN 開起來了：這一邊請它收工。/ The other half is an older service that brought up a VPN it should not have: this side asks it to stop.
    let around = Arc::new(AtomicBool::new(false));
    let went_around = around.clone();
    std::thread::spawn(move || {
        let (mut failed, mut down) = (false, false);
        for line in BufReader::new(reader).lines().map_while(std::result::Result::ok) {
            match line.strip_prefix(ERR_MARK) {
                Some(err) => {
                    failed = true;
                    crate::ui::over_spinner(|| eoutln!("{}", crate::ui::stamped(&format!("telepy: {}", crate::lang::wire::said(err)))));
                }
                // 全部流量、IPv6 卻繞過 VPN：這一版不開這種 VPN，舊版的服務會。停下來，說為什麼、怎麼辦。
                // Everything was asked for and IPv6 goes around the VPN: this version starts no such VPN, an older service
                // does. Stopped, with why and what to do.
                None if crate::vpn::v6_went_around(&line) && !went_around.swap(true, Ordering::SeqCst) => {
                    failed = true;
                    let why = ts!("The Telepy VPN service on this computer is an older one: it started the VPN although IPv6 could not be taken into it, so sites that support IPv6 would see this computer's own address. The VPN is being stopped. Bring the service to this version (telepy vpn-service install), or add --keep-ipv6 to start with IPv6 left on your own network.");
                    crate::ui::over_spinner(|| eoutln!("{}", crate::ui::stamped(&format!("telepy: {why}"))));
                }
                // 服務可能是舊版：它說完這句還在收網卡。留到它關線才印，這樣它是最後一行。
                // The service may be an older one that still takes its adapter down after saying this: kept until it closes the line, so it is the last one.
                None if line == crate::vpn::DOWN => down = true,
                None => crate::ui::over_spinner(|| eoutln!("{}", crate::vpn_line(&line))),
            }
        }
        let _ = tx.send((failed, down));
    });
    // 收工時畫面上轉著的那一行。/ The line that turns on screen while stopping.
    let mut closing = None;
    let mut asked: Option<std::time::Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok((failed, down)) => {
                drop(closing);
                if down {
                    eoutln!("{}", crate::vpn_line(crate::vpn::DOWN));
                }
                return i32::from(failed);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return 1,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        match asked {
            None if stopping() || around.load(Ordering::SeqCst) => {
                closing = crate::vpn_closing();
                let _ = stream.shutdown(Shutdown::Write);
                asked = Some(std::time::Instant::now());
            }
            Some(at) if at.elapsed() > Duration::from_secs(20) => {
                drop(closing);
                eoutln!("telepy: {}", ts!("the privileged half did not finish in 20 seconds; its routes go when its adapter does."));
                let _ = stream.shutdown(Shutdown::Both);
                return 1;
            }
            _ => {}
        }
    }
}

/// 服務會照做的 `_vpn` 參數：只收它認得的旗標（要它去讀檔的 `--agent-token`、要它連回來的 `--control` 不收），
/// 要連的位址（`--socks`、`--agent`）只能是這台電腦自己。服務是 SYSTEM，不能替叫它的人讀檔或連到別處。
/// The `_vpn` arguments the service acts on: only flags it knows (not `--agent-token`, which makes it read a file, nor
/// `--control`, which makes it connect back), and the addresses it connects to (`--socks`, `--agent`) must be this
/// computer itself. The service is SYSTEM: it must not read files or connect elsewhere on a caller's behalf.
pub fn service_accepts(argv: &[String]) -> std::result::Result<(), String> {
    const WITH_VALUE: [&str; 8] = ["--socks", "--net", "--dns-domain", "--dns-server", "--agent", "--agent-token-hex", "--bypass", "--owner"];
    const ALONE: [&str; 2] = ["--no-sshd-names", "--block-v6"];
    let mut it = argv.iter();
    if it.next().map(String::as_str) != Some("_vpn") {
        return Err(wire_str!("not a VPN request").into());
    }
    while let Some(flag) = it.next() {
        if ALONE.contains(&flag.as_str()) {
            continue;
        }
        if !WITH_VALUE.contains(&flag.as_str()) {
            return Err(wire!("the service does not take {flag}"));
        }
        let value = it.next().ok_or_else(|| wire!("{flag} needs a value"))?;
        if matches!(flag.as_str(), "--socks" | "--agent") && !value.parse::<std::net::SocketAddr>().is_ok_and(|a| a.ip().is_loopback()) {
            return Err(wire!("{flag} must be an address on this computer (127.0.0.1)"));
        }
        if flag == "--bypass" && !(value.len() <= 253 && !value.starts_with('-') && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':'))) {
            return Err(wire!("'{value}' is not a host name"));
        }
    }
    Ok(())
}

/// Windows 命令列的一個參數（照 CommandLineToArgvW 的規則加引號）。/ One argument of a Windows command line (quoted the way CommandLineToArgvW reads it).
pub fn win_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes: usize = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes = slashes.saturating_add(1),
            '"' => {
                out.push_str(&"\\".repeat(slashes.saturating_mul(2).saturating_add(1)));
                slashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes.saturating_mul(2)));
    out.push('"');
    out
}

/// 用 Windows 的「是否允許」提示（UAC）提升權限跑一個程式的 PowerShell 指令：視窗藏起來；`wait` = 等它跑完並把它的
/// 結束碼帶回來。使用者按了「否」（或 Windows 沒讓它跑）= 結束碼 1223（ERROR_CANCELLED）。
/// The PowerShell script that runs a program elevated through Windows' "allow this app" prompt (UAC), window hidden;
/// `wait` = wait for it and pass its exit code on. Declined (or not started by Windows) = exit code 1223 (ERROR_CANCELLED).
pub fn elevate_script(exe: &str, args: &[String], wait: bool) -> String {
    let ps = |s: &str| s.replace('\'', "''");
    let line = args.iter().map(|a| win_quote(a)).collect::<Vec<_>>().join(" ");
    let wait = if wait { " -Wait" } else { "" };
    format!("try {{ $p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -WindowStyle Hidden -PassThru{wait} -ErrorAction Stop }} catch {{ exit {DECLINED} }}; if ($p.HasExited) {{ exit $p.ExitCode }}", ps(exe), ps(&line))
}

/// `elevate_script` 的「沒跑起來」。/ `elevate_script`'s "it did not start".
pub const DECLINED: i32 = 1223;

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        (a, l.accept().unwrap().0)
    }

    #[test]
    fn both_ends_must_hold_the_key() {
        let key = [7u8; KEY_LEN];
        let (mut c, mut s) = pair();
        let server = std::thread::spawn(move || server_handshake(&mut s, &key, "2.24.0"));
        assert_eq!(client_handshake(&mut c, &key).unwrap(), "2.24.0");
        server.join().unwrap().unwrap();

        // 冒充服務的（沒有金鑰）：這一邊不會把請求送過去。/ Something posing as the service (no key): the caller does not go on.
        let (mut c, mut s) = pair();
        let server = std::thread::spawn(move || server_handshake(&mut s, &[9u8; KEY_LEN], "x"));
        assert!(client_handshake(&mut c, &key).unwrap_err().to_string().contains("not the Telepy VPN service"));
        drop(c);
        assert!(server.join().unwrap().is_err());

        // 沒有金鑰的呼叫者：服務不理它。/ A caller without the key: the service refuses.
        let (mut c, mut s) = pair();
        let server = std::thread::spawn(move || server_handshake(&mut s, &key, "x"));
        let nc = [1u8; KEY_LEN];
        c.write_all(&nc).unwrap();
        let mut reply = [0u8; KEY_LEN * 2];
        c.read_exact(&mut reply).unwrap();
        c.write_all(&[0u8; KEY_LEN]).unwrap();
        assert!(server.join().unwrap().is_err());
    }

    #[test]
    fn output_comes_back_and_closing_the_line_stops_the_engine() {
        // 正常：輸出回來，這一邊說收工，那一半收好才結束。/ The usual run: output comes back, this side says stop, the other half finishes.
        let (parent, helper) = pair();
        let ran = std::thread::spawn(move || {
            serve(helper, |stop| {
                crate::vpn_engine::say_line("VPN up".into());
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                crate::vpn_engine::say_line("VPN down.".into());
                Ok(())
            })
        });
        let asked = Arc::new(AtomicBool::new(false));
        let flag = asked.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::SeqCst);
        });
        assert_eq!(drive(parent, || asked.load(Ordering::SeqCst)), 0);
        ran.join().unwrap();

        // 引擎出錯：錯誤那行回來，結束碼 1。/ An engine error: its line comes back, exit code 1.
        let (parent, helper) = pair();
        let ran = std::thread::spawn(move || serve(helper, |_| Err(anyhow!("cannot create the network device"))));
        assert_eq!(drive(parent, || false), 1);
        ran.join().unwrap();

        // 舊版的服務在 IPv6 繞過 VPN 時照樣開起來：這一邊請它收工，結束碼 1。/ An older service that comes up with IPv6 going around the VPN is asked to stop: exit code 1.
        let (parent, helper) = pair();
        let was_asked = Arc::new(AtomicBool::new(false));
        let ran = std::thread::spawn({
            let was_asked = was_asked.clone();
            move || {
                serve(helper, |stop| {
                    crate::vpn_engine::say_line(crate::vpn::up_line("IPv6", "could not be taken into the VPN (x): sites that support IPv6 may still see this computer's own address"));
                    // 沒有人請它收工的話，它自己幾秒後結束，而且沒有錯誤：那樣這一邊的結束碼會是 0。/ Asked by nobody it ends by itself after a few seconds, without an error: this side's exit code would then be 0.
                    let began = std::time::Instant::now();
                    while !stop.load(Ordering::SeqCst) && began.elapsed() < Duration::from_secs(5) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    was_asked.store(stop.load(Ordering::SeqCst), Ordering::SeqCst);
                    crate::vpn_engine::say_line("VPN down.".into());
                    Ok(())
                })
            }
        });
        let code = drive(parent, || false);
        ran.join().unwrap();
        assert_eq!((code, was_asked.load(Ordering::SeqCst)), (1, true));

        // 這一邊整個不見了（被關掉）：那一半也收工。/ This side vanished (killed): the other half stops too.
        let (parent, helper) = pair();
        let ran = std::thread::spawn(move || {
            serve(helper, |stop| {
                let started = std::time::Instant::now();
                while !stop.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert!(stop.load(Ordering::SeqCst), "the engine was never told to stop");
                Ok(())
            })
        });
        drop(parent);
        ran.join().unwrap();
    }

    #[test]
    fn the_service_only_acts_on_what_it_knows() {
        let ok = |a: &[&str]| service_accepts(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:41234", "--net", "10.77.0.0/24", "--bypass", "telepy.example.com", "--block-v6"]).is_ok());
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:41234", "--agent", "127.0.0.1:5000", "--agent-token-hex", "00ff", "--no-sshd-names"]).is_ok());
        // 不替人讀檔、不連到別處、不連回去。/ No file reads, no connections elsewhere, no connecting back.
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:1", "--agent-token", "C:\\Windows\\System32\\config\\SAM"]).is_err());
        assert!(ok(&["_vpn", "--socks", "203.0.113.5:1080"]).is_err());
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:1", "--agent", "10.0.0.5:22"]).is_err());
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:1", "--control", "127.0.0.1:9"]).is_err());
        assert!(ok(&["_vpn", "--socks", "127.0.0.1:1", "--bypass", "a'; Remove-Item x"]).is_err());
        assert!(ok(&["_vpn-service", "install"]).is_err());
        assert!(ok(&["_vpn", "--net"]).is_err());
    }

    #[test]
    fn arguments_survive_the_elevation_prompt() {
        assert_eq!(win_quote("--socks"), "--socks");
        assert_eq!(win_quote(r"C:\Users\Nat Lee\AppData\t.token"), r#""C:\Users\Nat Lee\AppData\t.token""#);
        assert_eq!(win_quote(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(win_quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(win_quote(""), r#""""#);
        let s = elevate_script(r"C:\Users\O'Brien\telepy.exe", &["_vpn".into(), "--control-token".into(), r"C:\Users\O'Brien\App Data\v.token".into()], false);
        assert!(s.contains(r"-FilePath 'C:\Users\O''Brien\telepy.exe'"));
        assert!(s.contains(r#"-ArgumentList '_vpn --control-token "C:\Users\O''Brien\App Data\v.token"'"#));
        assert!(s.contains("-Verb RunAs") && !s.contains("-Wait") && s.contains("exit 1223"));
        assert!(elevate_script("t.exe", &[], true).contains("-PassThru -Wait"));
    }
}
