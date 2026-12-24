//! 這台電腦的登入只有一份，好幾個 `telepy` 一起用：誰換了新的，別人接著用那一份。對照著真的規則換登入的假 Telepy：每把
//! refresh token 只能用一次，用過的又拿來就當作外流，整個登入作廢。
//! The sign-in on this computer is one, shared by every `telepy` that runs: whoever renews it, the others go on with
//! that. Against a fake Telepy that renews by the real one's rules: a refresh token is good for one use, and one used
//! already counts as leaked when it turns up again, which ends the whole sign-in.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{json, Value};
use telepy_cli::api::Api;
use telepy_cli::creds;

#[derive(Default)]
struct SignIn {
    /// 換過幾次。/ How often it was renewed.
    renewed: usize,
    /// 要換、要撤銷的一共來過幾次。/ How many came to renew or to revoke it.
    came: usize,
    /// 換好了，回答在路上多久；這段時間裡又有人來換或撤銷就不等了。/ How long the answer to a renewal is on its way; no longer once another comes to renew or revoke it meanwhile.
    slow: Duration,
    /// 用 token 來問過是誰。/ Somebody asked with a token who they are.
    token_seen: bool,
    /// 過期的存取權杖換到第幾個。/ Access tokens up to this one have expired.
    expired: Option<usize>,
    gone: bool,
}

/// 假的 Telepy，一個登入：`a0` / `r0`，換一次變成 `a1` / `r1`。/ The fake Telepy with one sign-in: `a0` / `r0`, once renewed `a1` / `r1`.
struct Telepy {
    url: String,
    sign_in: Arc<Mutex<SignIn>>,
}

fn answer(sign_in: &Mutex<SignIn>, head: &str, body: &str) -> (u16, Value) {
    let refused = (400, json!({ "error": "invalid_grant" }));
    if head.starts_with("POST /api/oauth/token") {
        let (to, came, until) = {
            let mut s = sign_in.lock().unwrap();
            s.came += 1;
            s.gone |= !body.contains(&format!("refresh_token=r{}&", s.renewed));
            if s.gone {
                return refused;
            }
            s.renewed += 1;
            (s.renewed, s.came, Instant::now() + s.slow)
        };
        while Instant::now() < until && sign_in.lock().unwrap().came == came {
            std::thread::sleep(Duration::from_millis(5));
        }
        return (200, json!({ "access_token": format!("a{to}"), "refresh_token": format!("r{to}"), "expires_in": 3600 }));
    }
    let mut s = sign_in.lock().unwrap();
    if head.starts_with("POST /api/oauth/revoke") {
        s.came += 1;
        s.gone |= body.contains(&format!("token=r{}&", s.renewed));
        return (200, json!({}));
    }
    if head.contains("Bearer tpt_") {
        s.token_seen = true;
        return (200, json!({ "id": 8, "username": "eve" }));
    }
    let bearer = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("authorization: bearer a").and_then(|n| n.trim().parse::<usize>().ok()));
    let good = !s.gone && bearer.is_some_and(|n| s.expired.is_none_or(|e| n > e));
    if good { (200, json!({ "id": 7, "username": "nat" })) } else { (401, json!({ "detail": "Token expired" })) }
}

fn serve(mut stream: TcpStream, sign_in: &Mutex<SignIn>) {
    let (mut seen, mut buf) = (Vec::new(), [0u8; 4096]);
    let whole = |seen: &[u8]| {
        let text = String::from_utf8_lossy(seen).into_owned();
        let (head, body) = text.split_once("\r\n\r\n")?;
        let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
        (body.len() >= length).then(|| (head.to_string(), format!("{body}&")))
    };
    let (head, body) = loop {
        if let Some(whole) = whole(&seen) {
            break whole;
        }
        match stream.read(&mut buf) {
            Ok(n @ 1..) => seen.extend_from_slice(&buf[..n]),
            _ => return,
        }
    };
    let (status, says) = answer(sign_in, &head, &body);
    let says = says.to_string();
    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{says}", says.len());
}

impl Telepy {
    fn start() -> Telepy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let telepy = Telepy { url: format!("http://{}", listener.local_addr().unwrap()), sign_in: Arc::default() };
        let sign_in = telepy.sign_in.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let sign_in = sign_in.clone();
                std::thread::spawn(move || serve(stream, &sign_in));
            }
        });
        telepy
    }

    /// 發出去的存取權杖都過期。/ Every access token handed out has expired.
    fn expires(&self) {
        let mut s = self.sign_in.lock().unwrap();
        s.expired = Some(s.renewed);
    }

    /// 換新的要一陣子才有回答（[`OVERLAP`]），另一個 telepy 有時間在中間插進來。/ Renewing takes a while to be answered ([`OVERLAP`]): time for another telepy to come in between.
    fn slow(self) -> Telepy {
        self.sign_in.lock().unwrap().slow = OVERLAP;
        self
    }

    fn wait_until(&self, so: impl Fn(&SignIn) -> bool) {
        while !so(&self.sign_in.lock().unwrap()) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 換過幾次、登入還在不在。/ How often it was renewed, and whether the sign-in is still there.
    fn renewed(&self) -> (usize, bool) {
        let s = self.sign_in.lock().unwrap();
        (s.renewed, !s.gone)
    }
}

/// 夠另一個 telepy 在這段時間裡做出不該做的事，忙碌的機器上也是。/ Long enough for another telepy to do meanwhile what it must not, on a busy machine as well.
const OVERLAP: Duration = Duration::from_secs(2);

/// 一台登入過的電腦：這個程序裡的 [`Api::open`] 用的就是它。/ A computer that is signed in: what [`Api::open`] in this process goes by.
struct Computer {
    config: tempfile::TempDir,
    _one_at_a_time: MutexGuard<'static, ()>,
}

static CONFIG_DIR: Mutex<()> = Mutex::new(());

impl Computer {
    fn signed_in(telepy: &Telepy) -> Computer {
        let one_at_a_time = CONFIG_DIR.lock().unwrap_or_else(|e| e.into_inner());
        let config = tempfile::tempdir().unwrap();
        std::env::set_var("TELEPY_CONFIG_DIR", config.path());
        std::env::set_var("TELEPY_NO_KEYRING", "1");
        let computer = Computer { config, _one_at_a_time: one_at_a_time };
        computer.sign_in(telepy, "c0", "nat", "0");
        computer
    }

    /// 一個小時過去了：都過期了，存著的那一把也看得出來。/ An hour goes by: everything has expired, and the stored one says so.
    fn an_hour_later(&self, telepy: &Telepy) {
        telepy.expires();
        let file = self.config.path().join("credentials.json");
        let mut kept: Value = std::fs::read_to_string(&file).map_or(json!({}), |s| serde_json::from_str(&s).unwrap());
        if let Some(of) = kept.get_mut(&telepy.url) {
            of["expires_at"] = json!(0);
            std::fs::write(&file, kept.to_string()).unwrap();
        }
    }

    /// 在這台電腦上跑一個 telepy 指令。/ A telepy command run on this computer.
    fn telepy(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
        c.args(args).env("TELEPY_CONFIG_DIR", self.config.path()).env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_LANG", "en").env_remove("TELEPY_URL").env_remove("TELEPY_TOKEN");
        c
    }

    /// `telepy login` 寫下的。/ What `telepy login` writes.
    fn sign_in(&self, telepy: &Telepy, client: &str, who: &str, token: &str) {
        let write = |name: &str, what: Value| std::fs::write(self.config.path().join(name), what.to_string()).unwrap();
        write("credentials.json", json!({ &telepy.url: { "access": format!("a{token}"), "refresh": format!("r{token}"), "expires_at": 9_000_000_000_i64 } }));
        write("config.json", json!({ "server": telepy.url, "kind": "oauth", "client_id": client, "username": who, "store": "file" }));
    }

    /// 存著的那一把（有 refresh token 就是它，API token 就是那個 token）。/ The one that is stored (its refresh token, or the API token).
    fn stored(&self, telepy: &Telepy) -> Option<String> {
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(self.config.path().join("credentials.json")).ok()?).unwrap();
        let one = kept.get(&telepy.url)?;
        one["refresh"].as_str().or(one["access"].as_str()).map(str::to_string)
    }
}

fn who(api: &Api) -> bool {
    api.get("/api/auth/user/profile").is_ok()
}

/// 一直開著的 telepy（VPN）：別的 telepy 換過登入之後，它接著用新的那一份，不拿自己手上那把用過的去換；中間隔了幾次都一樣。
/// A telepy that has been open all along (a VPN): once another has renewed the sign-in it goes on with the new one, however often that was, and doesn't try to renew with the used token it holds.
#[test]
fn whoever_renews_it_renews_it_for_all() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    let open = || Api::open(None, None).unwrap();
    let (vpn, window, asleep) = (open(), open(), open());
    for (hours, used) in [vec![&window, &vpn], vec![&vpn, &window], vec![&window], vec![&asleep, &vpn, &window]].into_iter().enumerate() {
        computer.an_hour_later(&telepy);
        for api in used {
            assert!(who(api), "after {hours} hours: {:?}", telepy.renewed());
        }
        assert!(who(&open()));
        assert_eq!(telepy.renewed(), (hours + 1, true));
    }
}

/// 伺服器說過期了，這台電腦卻以為還能用（時鐘被調慢了）：照樣換新的，每次都是。
/// The server says it has expired while the computer takes it for good (its clock was set back): it is renewed all the same, every time.
#[test]
fn what_the_server_refuses_is_renewed() {
    let telepy = Telepy::start();
    let _computer = Computer::signed_in(&telepy);
    let vpn = Api::open(None, None).unwrap();
    for times in 1..=3 {
        telepy.expires();
        assert!(who(&vpn));
        assert_eq!(telepy.renewed(), (times, true));
    }
}

/// 中途換人登入、登出、或解除安裝了：一直開著的那個不能把自己的登入寫回去，也不能變成別人。
/// Somebody else signs in meanwhile, it is signed out, or uninstalled: the one open all along neither writes its own sign-in back nor turns into the other person.
#[test]
fn another_sign_in_is_left_alone() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    let vpn = Api::open(None, None).unwrap();
    computer.sign_in(&telepy, "c1", "eve", "99");
    computer.an_hour_later(&telepy);
    assert!(who(&vpn), "its own sign-in is as good as ever");
    assert_eq!((telepy.renewed(), computer.stored(&telepy).as_deref()), ((1, true), Some("r99")));
    creds::forget(&telepy.url).unwrap();
    computer.an_hour_later(&telepy);
    assert!(who(&vpn));
    assert_eq!((telepy.renewed(), computer.stored(&telepy)), ((2, true), None));
    std::fs::remove_dir_all(computer.config.path()).unwrap();
    telepy.expires();
    assert!(who(&vpn));
    assert!(!computer.config.path().exists());
}

/// 過期之後一次開好幾個視窗：只換一次，每一個都進得去。/ Several windows opened at once after it expired: it is renewed once, and every one of them gets in.
#[test]
fn windows_opened_at_once_renew_it_once() {
    let telepy = Telepy::start().slow();
    let computer = Computer::signed_in(&telepy);
    computer.an_hour_later(&telepy);
    let whoami = || computer.telepy(&["whoami"]).output().unwrap();
    let all: Vec<_> = std::thread::scope(|s| (0..4).map(|_| s.spawn(whoami)).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    for out in &all {
        assert!(out.status.success(), "{:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
    }
    assert_eq!(telepy.renewed(), (1, true));
}

/// 登出時別的 telepy 正好換了新的、還沒存好：等它存好，撤銷的才是換好的那一把，什麼都不留。
/// Signing out while another telepy has just renewed it and not stored it yet: it waits for that, so the one it revokes is the renewed one, and nothing stays behind.
#[test]
fn signing_out_waits_for_a_renewal_under_way() {
    let telepy = Telepy::start().slow();
    let computer = Computer::signed_in(&telepy);
    computer.an_hour_later(&telepy);
    let mut renewing = computer.telepy(&["whoami"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    telepy.wait_until(|s| s.renewed == 1);
    let out = computer.telepy(&["logout"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    renewing.wait().unwrap();
    assert_eq!((telepy.renewed(), computer.stored(&telepy), creds::load_profile().is_none()), ((1, false), None, true));
}

/// 換人登入也要等輪到自己才寫：不然正在換新的那個存下來時，會蓋在新的登入上面。
/// Signing in as somebody else writes when its turn has come, too: what is being renewed would otherwise be stored on top of it.
#[test]
fn signing_in_waits_for_its_turn() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    let renewing = creds::alone(None).unwrap();
    let mut login = computer.telepy(&["login", &telepy.url, "--with-token", "tpt_eves"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    telepy.wait_until(|s| s.token_seen);
    let end = Instant::now() + OVERLAP;
    while Instant::now() < end {
        assert_eq!(computer.stored(&telepy).as_deref(), Some("r0"));
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(renewing);
    assert!(login.wait().unwrap().success());
    assert_eq!(computer.stored(&telepy).as_deref(), Some("tpt_eves"));
}

/// 別的 telepy 換過了，它存的這裡卻讀不到（放在金鑰圈，後來對這邊鎖上了）：手上那把用過了，不拿去換；讀得到了就接著用。
/// Another telepy has renewed it, and what it stored can't be read here (in a keyring that has locked for this one since): the one at hand is used, so it isn't tried; once the stored one can be read, it goes on with that.
#[test]
fn one_that_cannot_be_read_has_been_renewed() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    let (vpn, window) = (Api::open(None, None).unwrap(), Api::open(None, None).unwrap());
    computer.an_hour_later(&telepy);
    assert!(who(&window));
    let (file, away) = (computer.config.path().join("credentials.json"), computer.config.path().join("away"));
    std::fs::rename(&file, &away).unwrap();
    let why = vpn.get("/api/auth/user/profile").unwrap_err().to_string();
    assert!(why.contains("You are still signed in"), "{why}");
    assert_eq!(telepy.renewed(), (1, true));
    std::fs::rename(&away, &file).unwrap();
    assert!(who(&vpn));
    assert_eq!(telepy.renewed(), (1, true));
}

/// 一樣讀不到，但最後存的就是手上這一把，沒有別人換過：接著換，放得下的地方放。從 SSH 連進 Mac 開著的 proxy，人走了、鑰匙圈鎖上了就是這樣。
/// It can't be read either, but the one stored last is the one at hand and nobody has renewed it: it goes on, and stores it where that works. A proxy opened over SSH on a Mac, whose keychain has locked since the person left.
#[test]
fn one_that_cannot_be_read_and_nobody_renewed_goes_on() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    let proxy = Api::open(None, None).unwrap();
    // 第一次是舊版存的，沒有留下是哪一把。/ The first was stored by an older version, which leaves no word of which one.
    for hours in 1..=3 {
        computer.an_hour_later(&telepy);
        std::fs::remove_file(computer.config.path().join("credentials.json")).unwrap();
        assert!(who(&proxy), "{hours}");
        assert_eq!((telepy.renewed(), computer.stored(&telepy)), ((hours, true), Some(format!("r{hours}"))));
    }
}

/// 只肯等一下子的（VPN 斷線時問一句，問不到就先重連）：輪不到也只等那麼久。
/// One that only has a moment (a VPN that dropped asks something and reconnects without an answer) waits no longer than that for its turn either.
#[test]
fn whoever_is_in_a_hurry_does_not_wait_for_its_turn() {
    let telepy = Telepy::start();
    let computer = Computer::signed_in(&telepy);
    computer.an_hour_later(&telepy);
    let vpn = Api::open(None, None).unwrap();
    let _renewing = creds::alone(None).unwrap();
    let since = Instant::now();
    assert!(vpn.json_timeout(Method::GET, "/api/auth/user/profile", None, Some(Duration::from_millis(200))).is_err());
    assert!(since.elapsed() < Duration::from_secs(20), "{:?}", since.elapsed());
}

/// 換好了卻存不進去（磁碟滿了、資料夾唯讀）：存著的還是用過的那一把，所以下次接著用手上的，存得進去時就存好了。
/// Renewed, but it could not be stored (a full disk, a read-only folder): the used one is still what is stored, so the next time goes by the one at hand, which is stored once it can be.
#[cfg(unix)]
#[test]
fn one_that_could_not_be_stored_is_still_the_one() {
    use std::os::unix::fs::PermissionsExt;
    // 手上那一把是從別人那裡接過來的，或是自己換的；存著的後來還讀得到，或讀不到了。
    // The one at hand was taken over from another, or renewed by itself; the stored one can be read later on, or not any more.
    for (taken_over, readable) in [(true, true), (false, true), (true, false), (false, false)] {
        let telepy = Telepy::start();
        let computer = Computer::signed_in(&telepy);
        let (vpn, window) = (Api::open(None, None).unwrap(), Api::open(None, None).unwrap());
        computer.an_hour_later(&telepy);
        assert!(who(if taken_over { &window } else { &vpn }) && who(&vpn));
        let writable = |mode: u32| std::fs::set_permissions(computer.config.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        writable(0o500);
        if std::fs::write(computer.config.path().join("root"), "").is_ok() {
            eprintln!("skipped: root writes anywhere");
            return;
        }
        computer.an_hour_later(&telepy);
        assert!(!who(&vpn) && who(&vpn), "it says so once, and goes on");
        writable(0o700);
        assert_eq!((telepy.renewed(), computer.stored(&telepy).as_deref()), ((2, true), Some("r1")));
        computer.an_hour_later(&telepy);
        if !readable {
            std::fs::remove_file(computer.config.path().join("credentials.json")).unwrap();
        }
        assert!(who(&vpn));
        assert_eq!((telepy.renewed(), computer.stored(&telepy).as_deref()), ((3, true), Some("r3")));
    }
}
