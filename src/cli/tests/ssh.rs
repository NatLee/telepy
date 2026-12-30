//! `telepy ssh` 從按下 Enter 到 ssh 接手：要問 Telepy 的事一起問。編好的 `telepy` 對一個假的 Telepy 與替身 `ssh`、`scp`……。
//! `telepy ssh` from Enter until ssh takes over: what has to be asked of Telepy is asked at once. The built `telepy`
//! against a fake Telepy and stand-ins for `ssh`, `scp` and so on.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

mod rig;
use rig::{around, script, shown, strip, window, Terminal};

const TELEPY: &str = env!("CARGO_BIN_EXE_telepy");

/// 一把真的公鑰（`ssh-keygen -lf` 說的指紋是 [`FINGERPRINT`]）。/ A real public key ([`FINGERPRINT`] is what `ssh-keygen -lf` says of it).
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP9okCJLGxc8/j1w3aE8G8wpr4HPc58yJqSSkyHATPgP alice@laptop\n";
const FINGERPRINT: &str = "SHA256:XrAviYRuym9sxS6l8fdPR+9txtD69RctrPT1vHi+5YY";
/// 另一把。/ Another one.
const OTHER_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIINnHZLxPfA0dcJOEXxddnczxMCwiaXiI7PNBj2XxjRn bob@laptop\n";
const OTHER_FINGERPRINT: &str = "SHA256:5STu0AihlhTQyhSXzHpJCGIWGT2KBM5+xu8Cz7Piedk";

/// 替身 `ssh`、`scp`……：`ssh -G` 說會送哪一把金鑰（設定檔裡寫的，沒寫就是 `key`），其他的把收到的字記下來。
/// The stand-in for `ssh`, `scp` and so on: `ssh -G` names the key it would offer (the one in the config, else `key`), anything else writes down the words it got.
/// 留著的連線（`-S <位置>`）照 `$HOME` 裡的檔案演：`-M` 開一條（`slow` = 先等幾秒、`no-start` = 開不成、`banner` = 登入時說的話），
/// `id -G…` 是問它（`dead` = 連不上，內容是 `hang` 就不回答；每個 `dead-…` 檔讓一次連不上，刪得掉的那個算用掉；`ids` = 它答的），`-O stop` 收掉。
/// 進去之後馬上離開；有 `stay` 就等按下 Enter。
/// A kept connection (`-S <place>`) is played by the files in `$HOME`: `-M` starts one (`slow` = wait that many seconds
/// first, `no-start` = it can't, `banner` = what it says while signing in), `id -G…` asks it (`dead` = unreachable, and
/// with `hang` in it no answer at all; each `dead-…` file is one time without an answer, used up by whoever manages to
/// delete it; `ids` = what it answers), `-O stop` ends it. A shell is left at once, or with `stay` when Enter is
/// pressed.
const TOOL: &str = r#"#!/bin/sh
if [ "$1" = -G ]; then
  echo identitiesonly yes
  sed -n 's/^ *IdentityFile/identityfile/p' "$3" | grep . || echo "identityfile $HOME/key"
  exit 0
fi
echo "${0##*/} $*" >> "$HOME/log"
sock=; before=
for word in "$@"; do [ "$before" = -S ] && sock=$word; before=$word; done
case " $* " in
*" -O stop "*) rm -f "$sock"; exit 0;;
*" -M "*)
  [ -f "$HOME/slow" ] && sleep "$(cat "$HOME/slow")"
  [ -f "$HOME/no-start" ] && { echo "Permission denied (publickey)." >&2; exit 255; }
  [ -f "$HOME/banner" ] && cat "$HOME/banner" >&2
  : > "$sock"; exit 0;;
*" id -G"*)
  [ -e "$sock" ] || exit 255
  for one in "$HOME"/dead-*; do rm "$one" 2>/dev/null && exit 255; done
  if [ -f "$HOME/dead" ]; then
    [ "$(cat "$HOME/dead")" = hang ] && sleep 30
    exit 255
  fi
  if [ -f "$HOME/ids" ]; then cat "$HOME/ids"; else echo 1000 27; echo 27 1000; fi
  exit 0;;
esac
echo signed in
[ -f "$HOME/stay" ] && read -r _
exit 0
"#;

/// 先不回答，等到 `want` 個問題都在手上。/ No answer yet, until `want` questions are in hand.
#[derive(Default)]
struct Held {
    want: usize,
    have: usize,
    /// 等不到那麼多。/ That many never came.
    late: bool,
}

type Says = Arc<Mutex<Box<dyn FnMut(&str) -> (u16, Value) + Send>>>;

/// 假的 Telepy。/ The fake Telepy.
struct Telepy {
    url: String,
    /// `GET /路徑`，有內容的接在後面。/ `GET /path`, with the body after it where there is one.
    asked: Arc<Mutex<Vec<String>>>,
    held: Arc<(Mutex<Held>, Condvar)>,
    says: Says,
}

fn serve(mut stream: TcpStream, asked: &Mutex<Vec<String>>, held: &(Mutex<Held>, Condvar), says: &Says) {
    let (mut seen, mut buf) = (Vec::new(), [0u8; 4096]);
    let (head, mut body) = loop {
        match stream.read(&mut buf) {
            Ok(n @ 1..) => seen.extend_from_slice(&buf[..n]),
            _ => return,
        }
        if let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
            break (String::from_utf8_lossy(&seen[..end]).into_owned(), seen[end + 4..].to_vec());
        }
    };
    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
    while body.len() < length {
        match stream.read(&mut buf) {
            Ok(n @ 1..) => body.extend_from_slice(&buf[..n]),
            _ => return,
        }
    }
    let mut words = head.split_whitespace();
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    asked.lock().unwrap().push(format!("{method} {path} {}", String::from_utf8_lossy(&body)).trim_end().to_string());
    let (lock, told) = held;
    let mut now = lock.lock().unwrap();
    now.have += 1;
    told.notify_all();
    let (mut now, _) = told.wait_timeout_while(now, Duration::from_secs(5), |h| h.have < h.want).unwrap();
    if now.have < now.want {
        now.late = true;
        now.want = 0;
        told.notify_all();
    }
    drop(now);
    let (status, answer) = (says.lock().unwrap())(path);
    let answer = answer.to_string();
    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
}

/// 一條通道 `box`（編號 `tunnel`），上面有一個帳號 `account`（編號 `id`）。/ One tunnel `box` (number `tunnel`) with one account, `account` (number `id`).
fn with_device(tunnel: i64, id: i64, account: &'static str) -> impl FnMut(&str) -> (u16, Value) + Send {
    move |path| {
        let of = |rest: &str| path == format!("/api/reverse/server/{tunnel}/{rest}");
        if path == "/api/auth/user/profile" {
            (200, json!({ "id": 7, "username": "nat" }))
        } else if path == "/api/reverse/server/dashboard" {
            (200, json!({ "tunnels": [{ "id": tunnel, "host_friendly_name": "box", "health": "online", "reverse_port": 7001, "is_owner": true, "labels": [] }], "latency": {} }))
        } else if of("usernames") {
            (200, json!({ "usernames": [{ "id": id, "username": account }], "default_username_id": id }))
        } else if path == format!("/tunnels/server/config/{tunnel}?username_id={id}") {
            let config = format!("Host telepy-ssh\n    HostName 127.0.0.1\n    User telepy\nHost box-{account}\n    HostName box\n    User {account}\n    ProxyCommand ssh -W %h:%p telepy-ssh\n");
            (200, json!({ "known_hosts": "", "server": { "alias": "telepy-ssh" }, "hosts": [{ "alias": format!("box-{account}") }], "config": config }))
        } else if of("ssh-check") {
            (200, json!({ "ready": true, "problems": [] }))
        } else if path == "/api/oauth/token" {
            (200, json!({ "access_token": "a2", "refresh_token": "r2", "expires_in": 3600 }))
        } else {
            (404, json!({ "detail": format!("nothing at {path}") }))
        }
    }
}

/// 連到那個帳號之前要問的四件事，照一件一件問的順序。/ The four questions before getting into that account, in the order they are asked one by one.
fn questions(tunnel: i64, id: i64, account: &str) -> [String; 4] {
    let check = json!({ "account": account, "fingerprints": [FINGERPRINT] });
    [
        "GET /api/reverse/server/dashboard".into(),
        format!("GET /api/reverse/server/{tunnel}/usernames"),
        format!("GET /tunnels/server/config/{tunnel}?username_id={id}"),
        format!("POST /api/reverse/server/{tunnel}/ssh-check {check}"),
    ]
}

impl Telepy {
    fn new(says: impl FnMut(&str) -> (u16, Value) + Send + 'static) -> Telepy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let telepy = Telepy { url: format!("http://{}", listener.local_addr().unwrap()), asked: Arc::default(), held: Arc::default(), says: Arc::new(Mutex::new(Box::new(says))) };
        let (asked, held, says) = (telepy.asked.clone(), telepy.held.clone(), telepy.says.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (asked, held, says) = (asked.clone(), held.clone(), says.clone());
                std::thread::spawn(move || serve(stream, &asked, &held, &says));
            }
        });
        telepy
    }

    fn now_says(&self, says: impl FnMut(&str) -> (u16, Value) + Send + 'static) {
        *self.says.lock().unwrap() = Box::new(says);
    }

    /// 從這裡起，`want` 個問題都到了才回答（0 = 馬上，正在等的也是）。/ From here on it answers once `want` questions have come (0 = at once, those that wait already too).
    fn hold(&self, want: usize) {
        *self.held.0.lock().unwrap() = Held { want, have: 0, late: false };
        self.held.1.notify_all();
        self.asked.lock().unwrap().clear();
    }

    /// 等到上次 [`Self::hold`] 之後來了 `n` 個問題。/ Until `n` questions have come since the last [`Self::hold`].
    fn until_asked(&self, n: usize) {
        let now = self.held.0.lock().unwrap();
        let (now, _) = self.held.1.wait_timeout_while(now, Duration::from_secs(20), |h| h.have < n).unwrap();
        assert!(now.have >= n, "only {} questions came: {:?}", now.have, self.asked.lock().unwrap());
    }

    /// 上次 [`Self::hold`] 之後被問了什麼；那麼多個真的一起到了。/ What was asked since the last [`Self::hold`]; that many did come together.
    fn asked(&self) -> Vec<String> {
        assert!(!self.held.0.lock().unwrap().late, "asked one after another: {:?}", self.asked.lock().unwrap());
        self.asked.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy, Debug)]
enum SignIn {
    Browser { expired: bool },
    Token,
}

const BROWSER: SignIn = SignIn::Browser { expired: false };

/// 用 token 時多問一次自己是誰（通道的 token 沒有 SSH 金鑰）。/ With a token one more question comes first: whose it is (a tunnel's has no SSH key).
const WHO: &str = "GET /api/auth/user/profile";

struct Laptop {
    home: tempfile::TempDir,
}

impl Laptop {
    fn new() -> Laptop {
        let home = rig::leftovers::tempdir();
        std::fs::create_dir(home.path().join("bin")).unwrap();
        for tool in ["ssh", "scp", "sftp", "rsync"] {
            script(&home.path().join("bin").join(tool), TOOL);
        }
        for (key, public) in [("key", KEY), ("other", OTHER_KEY)] {
            std::fs::write(home.path().join(key), "private\n").unwrap();
            std::fs::write(home.path().join(key).with_extension("pub"), public).unwrap();
        }
        Laptop { home }
    }

    /// `telepy login` 過的電腦：在瀏覽器登入的，或用 API token 的。/ A computer that did `telepy login`: in the browser, or with an API token.
    fn signed_in(telepy: &Telepy, how: SignIn) -> Laptop {
        let laptop = Laptop::new();
        match how {
            SignIn::Token => drop(laptop.run(&["login", &telepy.url, "--with-token", "tpt_test"], &[])),
            SignIn::Browser { expired } => {
                let config = laptop.home.path().join("config");
                std::fs::create_dir(&config).unwrap();
                std::fs::write(config.join("config.json"), json!({ "server": telepy.url, "kind": "oauth", "client_id": "c1", "username": "nat", "store": "file" }).to_string()).unwrap();
                let until = if expired { 1_000 } else { 9_000_000_000_i64 };
                std::fs::write(config.join("credentials.json"), json!({ &telepy.url: { "access": "a1", "refresh": "r1", "expires_at": until } }).to_string()).unwrap();
            }
        }
        laptop
    }

    fn telepy(&self, args: &[&str], more: &[(&str, &str)]) -> Command {
        self.program(TELEPY, args, more)
    }

    fn program(&self, name: &str, args: &[&str], more: &[(&str, &str)]) -> Command {
        let home = self.home.path();
        let path = format!("{}:{}", home.join("bin").display(), std::env::var("PATH").unwrap());
        let mut c = Command::new(name);
        c.args(args).current_dir(home).env("PATH", path).env("HOME", home).env("TELEPY_CONFIG_DIR", home.join("config")).env("TELEPY_SSH_DIR", home.join("ssh"));
        // 連線留不留，只有說要留的測試才留（[`KEEP`]）。/ A connection is kept only by the tests that say so ([`KEEP`]).
        c.env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_LANG", "en").env("TELEPY_SSH_KEEP", "0");
        for k in ["CI", "TELEPY_URL", "TELEPY_TOKEN", "TELEPY_TOKEN_FILE", "TELEPY_PLAIN", "TELEPY_UI", "SSH_AUTH_SOCK"] {
            c.env_remove(k);
        }
        c.envs(more.iter().copied());
        c
    }

    fn run(&self, args: &[&str], more: &[(&str, &str)]) {
        self.run_with(TELEPY, args, more);
    }

    /// 用電腦上的哪一個 telepy。/ With which telepy of those on the computer.
    fn run_with(&self, telepy: &str, args: &[&str], more: &[(&str, &str)]) {
        let out = self.program(telepy, args, more).output().unwrap();
        // 替身不會真的轉發，所以 `forward` 說它沒開成。/ The stand-in forwards nothing, so `forward` says it did not come up.
        assert!(out.status.success() || args[0] == "forward", "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn on_a_terminal(&self, args: &[&str]) -> Terminal {
        self.on_one_of(args, 100)
    }

    /// `cols` 格寬的。/ One `cols` cells wide.
    fn on_one_of(&self, args: &[&str], cols: u16) -> Terminal {
        Terminal::open(around(&self.telepy(args, &[("TERM", "xterm-256color")])), window(cols, 24))
    }

    /// 在夠寬的終端機上；要開網頁時只說網址。/ On a wide terminal; a page to open is only named.
    fn without_a_browser(&self, args: &[&str]) -> Terminal {
        Terminal::open(around(&self.telepy(args, &[("TERM", "xterm-256color"), ("TELEPY_NO_BROWSER", "1")])), window(200, 24))
    }

    /// 記得連過的地方。/ The places it remembers having been to.
    fn ways(&self) -> Value {
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(self.home.path().join("config/completion.json")).unwrap()).unwrap();
        kept["ways"].clone()
    }

    /// 替身收到的字；讀完就清掉。/ The words the stand-ins got; read once, then gone.
    fn handed_over(&self) -> String {
        let log = self.home.path().join("log");
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(log);
        said
    }
}

/// 三條通道，上面都有 `pi` 與 `root`。跟真的 Telepy 一樣：別名由名稱來（`box!` 的也是 `box`），主機金鑰只有它自己的（`gateway`），和問的那台裝置的。
/// Three tunnels, `pi` and `root` on each. As the real Telepy has it: the alias comes from the name (that of `box!` is `box` too), and the host keys are its own (`gateway`) and those of the device asked about.
fn three_devices(gateway: &'static str) -> impl FnMut(&str) -> (u16, Value) + Send {
    let names = ["box", "nas", "box!"];
    move |path| {
        let asked_about = path.strip_prefix("/tunnels/server/config/").and_then(|rest| rest.split_once("?username_id=")).map(|(id, account)| (id, if account == "3" { "pi" } else { "root" }));
        if path == "/api/reverse/server/dashboard" {
            let tunnels = names.iter().enumerate().map(|(i, name)| json!({ "id": i + 1, "host_friendly_name": name, "health": "online", "reverse_port": 7001 + i, "is_owner": true, "labels": [] }));
            (200, json!({ "tunnels": tunnels.collect::<Vec<_>>(), "latency": {} }))
        } else if path.ends_with("/usernames") {
            (200, json!({ "usernames": [{ "id": 3, "username": "pi" }, { "id": 4, "username": "root" }], "default_username_id": 3 }))
        } else if let Some((id, account)) = asked_about {
            let name = names[id.parse::<usize>().unwrap() - 1].trim_end_matches('!');
            let keys = |alias: &str| format!("StrictHostKeyChecking yes\n    UserKnownHostsFile ~/.ssh/telepy_known_hosts\n    HostKeyAlias {alias}");
            let config = format!("Host telepy-ssh\n    HostName 127.0.0.1\n    User telepy\n    {}\nHost {name}\n    HostName {name}\n    User {account}\n    {}\n    ProxyCommand ssh -W %h:%p telepy-ssh\n", keys("telepy-ssh"), keys(&format!("telepy-ssh-device-{id}")));
            let known_hosts = format!("telepy-ssh ssh-ed25519 {gateway}\ntelepy-ssh-device-{id} ssh-ed25519 AAAA{id}\n");
            (200, json!({ "known_hosts": known_hosts, "server": { "alias": "telepy-ssh", "host": "127.0.0.1", "port": 2222 }, "ws_url": "ws://127.0.0.1/ws/ssh/", "hosts": [{ "alias": name }], "config": config }))
        } else {
            with_device(1, 3, "pi")(path)
        }
    }
}

/// 交給 ssh 的設定，和它說的主機金鑰檔：每個檔的路徑與內容。/ The config ssh was handed and the host keys it names: each file's path and what is in it.
fn given(laptop: &Laptop) -> Vec<(String, String)> {
    let said = laptop.handed_over();
    let config = said.split_whitespace().skip_while(|w| *w != "-F").nth(1).unwrap().to_string();
    let text = std::fs::read_to_string(&config).unwrap();
    let hosts = text.lines().find_map(|l| l.trim().strip_prefix("UserKnownHostsFile ")).unwrap().to_string();
    let known = std::fs::read_to_string(&hosts).unwrap();
    vec![(config, text), (hosts, known)]
}

/// 一次執行交給 ssh 的檔，別次的不會去動：ssh 稍後才讀它們（問完金鑰之後；連到裝置那一段更晚），VPN 重新連線時又讀一次。
/// The files one run gave ssh are touched by no other run: ssh reads them a moment later (after the question about the keys; for the hop to the device later still), and a VPN that reconnects reads them again.
#[test]
fn what_one_run_gave_ssh_is_nobody_elses() {
    let (telepy, another) = (Telepy::new(three_devices("AAAA")), Telepy::new(three_devices("BBBB")));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    // 電腦上的另一個 telepy（自己編譯的，或另一處裝的）。/ Another telepy on the computer (one built by hand, or installed elsewhere).
    let copy = laptop.home.path().join("another-telepy");
    std::fs::copy(TELEPY, &copy).unwrap();
    let copy = copy.to_str().unwrap();
    let runs: [(&str, &[&str], &[(&str, &str)], &str, i32); 10] = [
        (TELEPY, &["ssh", "box"], &[], "User pi", 1),
        (TELEPY, &["ssh", "nas"], &[], "User pi", 2),
        (TELEPY, &["ssh", "box!"], &[], "User pi", 3),
        (TELEPY, &["ssh", "box@root"], &[], "User root", 1),
        (TELEPY, &["ssh", "-i", "other", "box"], &[], "IdentityFile other", 1),
        (TELEPY, &["ssh", "--via", "web", "box"], &[], " _carrier --url ws://", 1),
        (TELEPY, &["ssh", "--via", "ssh", "box"], &[], "User pi", 1),
        (TELEPY, &["--server", &another.url, "--token", "tpt_test", "ssh", "box"], &[], "User pi", 1),
        (TELEPY, &["ssh", "box"], &[("TELEPY_WS_URL", "ws://mirror/")], " --url ws://mirror/ ", 1),
        (copy, &["ssh", "box"], &[], copy, 1),
    ];
    let all: Vec<_> = runs.iter().map(|(program, args, more, says, device)| {
        laptop.run_with(program, args, more);
        let files = given(&laptop);
        assert!(files[0].1.contains(says) && files[1].1.contains(&format!("telepy-ssh-device-{device} ")), "{args:?} {more:?}: {files:?}");
        (args, files)
    }).collect();
    for (args, files) in &all {
        for (path, was) in files {
            assert_eq!(&std::fs::read_to_string(path).unwrap(), was, "what {args:?} was given: {path}");
        }
    }
    // 同樣的連法還是同樣的檔，不會越來越多。/ The same way of connecting has the same files still; they don't pile up.
    let count = || std::fs::read_dir(laptop.home.path().join("ssh")).unwrap().count();
    let before = count();
    laptop.run(&["ssh", "box"], &[]);
    assert_eq!((given(&laptop), count()), (all[0].1.clone(), before));
}

/// 同一台第二次起，要問的一起問：Telepy 等到問題都到了才回答，一件一件問的話它就等不到。第一次還不知道編號，一件一件來。
/// From the second time on, all that has to be asked about the same device is asked at once: Telepy answers only when all
/// the questions are there, which asked one after another they never are. The first time the numbers aren't known yet and
/// they come one by one.
#[test]
fn from_the_second_time_on_everything_is_asked_at_once() {
    for how in [BROWSER, SignIn::Token] {
        let telepy = Telepy::new(with_device(1, 3, "pi"));
        let laptop = Laptop::signed_in(&telepy, how);
        let mut questions = questions(1, 3, "pi").to_vec();
        if matches!(how, SignIn::Token) {
            questions.insert(0, WHO.into());
        }
        telepy.hold(0);
        laptop.run(&["ssh", "box"], &[]);
        assert_eq!(telepy.asked(), questions, "{how:?}");
        let said = laptop.handed_over();
        for args in [&["ssh", "box"][..], &["ssh", "box", "--", "uptime"], &["ssh", "--no-check", "box"], &["sftp", "box"], &["scp", "box:there", "here"], &["rsync", "-a", "box:there", "here"], &["forward", "box", "localhost:8080"]] {
            let mut questions = questions.clone();
            questions.retain(|q| !(args.contains(&"--no-check") && q.contains("/ssh-check")));
            telepy.hold(questions.len());
            laptop.run(args, &[]);
            assert_eq!(sorted(telepy.asked()), sorted(questions), "{how:?} {args:?}");
            let now = laptop.handed_over();
            assert!(args.len() > 2 || now.replacen("sftp", "ssh", 1) == said, "{args:?} is handed over as before: {now:?} {said:?}");
        }
    }
}

fn sorted(mut questions: Vec<String>) -> Vec<String> {
    questions.sort();
    questions
}

/// 從選單挑的也是：挑完就一起問。/ One picked in the menu too: once it is picked, all is asked at once.
#[test]
fn a_device_picked_in_the_menu_is_asked_about_at_once() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    let said = laptop.handed_over();
    let mut screen = laptop.on_a_terminal(&["ssh"]);
    screen.wait_for("Choose a device");
    telepy.hold(3);
    screen.press("\r");
    let (code, shown) = screen.end();
    assert!(code == 0 && shown.contains("telepy ssh box@pi"), "{code} {shown:?}");
    assert_eq!(sorted(telepy.asked()), sorted(questions(1, 3, "pi")[1..].to_vec()));
    assert_eq!(laptop.handed_over(), said);
}

/// 用別把金鑰：問的就是那一把，一次都不拿另一把去問。第一次還沒有照它寫的設定，寫好才問；之後一樣一起問，兩把各問各的。
/// Another key: that one is asked about, and never the other instead. The first time there is no config written for it
/// yet, so the question waits for that; from then on it goes out with the rest, for each key its own.
#[test]
fn the_keys_asked_about_are_this_times() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    for (args, together, key) in [(&["ssh", "-i", "other", "box"][..], 3, OTHER_FINGERPRINT), (&["ssh", "-i", "other", "box"], 4, OTHER_FINGERPRINT), (&["ssh", "box"], 4, FINGERPRINT)] {
        telepy.hold(together);
        laptop.run(args, &[]);
        assert_eq!(sorted(telepy.asked()), sorted(questions(1, 3, "pi").map(|q| q.replace(FINGERPRINT, key)).to_vec()));
    }
}

/// 登入過期了：先換一次新的，再一起問，每個問題都帶著新的。/ The sign-in has expired: it is renewed once, and then all is asked at once with the new one.
#[test]
fn an_expired_sign_in_is_renewed_once_and_first() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    let credentials = laptop.home.path().join("config/credentials.json");
    std::fs::write(&credentials, std::fs::read_to_string(&credentials).unwrap().replace("9000000000", "1000")).unwrap();
    telepy.hold(0);
    laptop.run(&["ssh", "box"], &[]);
    let asked = telepy.asked();
    assert_eq!(asked[0], "POST /api/oauth/token grant_type=refresh_token&refresh_token=r1&client_id=c1");
    assert_eq!(asked.len(), 5, "{asked:?}");
    let kept = std::fs::read_to_string(&credentials).unwrap();
    assert!(kept.contains("\"r2\""));
    // 換不成：照樣說要重新登入，別的都不必問。/ When it can't be renewed: signing in again is asked for as ever, and nothing else is asked.
    let mut kept: Value = serde_json::from_str(&kept).unwrap();
    kept[&telepy.url]["expires_at"] = json!(1000);
    std::fs::write(&credentials, kept.to_string()).unwrap();
    telepy.now_says(|_| (400, json!({ "error": "invalid_grant" })));
    telepy.hold(0);
    let out = laptop.telepy(&["ssh", "box"], &[]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.code() == Some(3) && said.contains("telepy login"), "{:?} {said}", out.status);
    assert_eq!(telepy.asked().len(), 1, "{:?}", telepy.asked());
}

/// 上次的編號這次不對了（同一個名字，換了一條通道、換了帳號）：用的一定是這次問到的。/ Last time's numbers are wrong now (the same name, another tunnel and account): what is used is always what was asked for this time.
#[test]
fn a_device_that_changed_is_asked_for_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    assert!(laptop.handed_over().ends_with(" box-pi\n"));
    // 最後一種：編號都一樣，只有帳號改了名。/ The last one: the same numbers, only the account has another name.
    for (account, together) in [("root", 0), ("root", 4), ("admin", 4)] {
        telepy.now_says(with_device(7, 9, account));
        telepy.hold(together);
        laptop.run(&["ssh", "box"], &[]);
        assert!(laptop.handed_over().ends_with(&format!(" box-{account}\n")));
        let asked = telepy.asked();
        assert!(questions(7, 9, account).iter().all(|q| asked.iter().filter(|a| *a == q).count() == 1), "{account}: {asked:?}");
    }
    assert_eq!(laptop.ways(), json!([{ "typed": "box", "tunnel": 7, "account_id": 9, "account": "admin", "alias": "box-admin" }]), "a tunnel that is gone is forgotten");
}

/// 先問的那一次失敗了就當作沒問過：照平常再問一次，不會因為搶快而連不上。/ An early question that failed counts as never asked: it is asked again in the usual way, so being early never costs the connection.
#[test]
fn an_early_question_that_failed_is_asked_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    laptop.handed_over();
    let mut failed = std::collections::HashSet::new();
    let mut well = with_device(1, 3, "pi");
    telepy.now_says(move |path| if path != "/api/reverse/server/dashboard" && failed.insert(path.to_string()) { (502, json!({})) } else { well(path) });
    telepy.hold(4);
    laptop.run(&["ssh", "box"], &[]);
    assert!(laptop.handed_over().ends_with(" box-pi\n"));
    assert_eq!(telepy.asked().len(), 7);
}

/// 這次才給的 token（CI）：不在這台電腦上留東西，每次都一件一件問；電腦上那個登入記得的編號也不用。
/// A token given for this run (CI): nothing is kept on this computer, and every run asks one by one; the numbers that the sign-in on this computer remembers are not used either.
#[test]
fn a_token_of_this_run_leaves_nothing_behind() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::new();
    for _ in 0..2 {
        telepy.hold(0);
        laptop.run(&["ssh", "box"], &[("TELEPY_URL", &telepy.url), ("TELEPY_TOKEN", "tpt_test")]);
        let asked = telepy.asked();
        assert_eq!((asked[0].as_str(), &asked[1..]), (WHO, &questions(1, 3, "pi")[..]));
    }
    assert!(!laptop.home.path().join("config").exists());
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    let known = laptop.ways();
    telepy.now_says(with_device(7, 9, "root"));
    telepy.hold(0);
    laptop.run(&["--server", &telepy.url, "--token", "tpt_test", "ssh", "box"], &[]);
    let asked = telepy.asked();
    assert_eq!((asked[0].as_str(), &asked[1..], laptop.ways()), (WHO, &questions(7, 9, "root")[..], known));
}

/// `cols` 格寬的畫面上最後留下的；有選單（另一個畫面）的話，是它關掉之後的。/ What is left on a screen of `cols` cells; after the menu (another screen) where there was one.
fn left(output: &str, cols: u16) -> Vec<String> {
    shown(output.rsplit("\x1b[?1049l\x1b[?25h").next().unwrap(), cols.into(), false)
}

/// 要進去打字的：一按下去就說正在連到哪裡，不等 Telepy 回答；交給 ssh 之後那句話還在，不會動了。
/// For a shell: where it is going is on screen at once, before Telepy has answered anything; once ssh took over the words stay, standing still.
#[test]
fn a_shell_says_at_once_where_it_is_going() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    // Telepy 馬上答完的時候也說了：不是等一下還沒好才說。/ Also when Telepy answers right away: it is not only said once that takes a moment.
    assert!((0..5).any(|_| laptop.on_a_terminal(&["ssh", "box"]).end().1.contains("Connecting to box…")));
    for (cols, stays) in [(100, &["… Connecting to box as pi", "signed in"][..]), (20, &["… Connecting to box", "as pi", "signed in"])] {
        telepy.hold(usize::MAX);
        let screen = laptop.on_one_of(&["ssh", "box"], cols);
        screen.wait_for("Connecting to bo");
        std::thread::sleep(Duration::from_millis(500));
        telepy.hold(0);
        let (code, output) = screen.end();
        assert!(!output.contains("Reading"), "two lines at once: {output:?}");
        assert_eq!((code, &left(&output, cols)[..]), (0, &stays.iter().map(|s| s.to_string()).collect::<Vec<_>>()[..]), "{output:?}");
    }
}

/// 其他的什麼都不留（`telepy sftp` 的提示也算是進去打字的，在 `sftp.rs`）：指令的輸出是它自己的，`-N` 之後永遠不會有別的字，`--plain` 與管線一個字都不多。
/// Anything else leaves nothing (the prompt of `telepy sftp` counts as a shell, see `sftp.rs`): a command's output is its own, after `-N` no other word would ever come, and with `--plain` or into a pipe not a word is added.
#[test]
fn only_a_shell_leaves_a_word_of_it() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    for args in [&["ssh", "box", "--", "uptime"][..], &["ssh", "-N", "box"], &["--plain", "ssh", "box"], &["--plain", "sftp", "box"]] {
        telepy.hold(usize::MAX);
        let screen = laptop.on_a_terminal(args);
        // 等久了它們也說正在連到哪裡，交給 ssh 之前擦掉。/ When it takes a while they too say where they are connecting, and wipe it before ssh takes over.
        if args.contains(&"--plain") { std::thread::sleep(Duration::from_millis(600)) } else { screen.wait_for("Connecting to box…") }
        telepy.hold(0);
        let (code, output) = screen.end();
        assert!(!args.contains(&"--plain") || !output.contains("Connecting"), "{output:?}");
        assert_eq!((code, left(&output, 100)), (0, vec!["signed in".to_string()]), "{args:?}: {output:?}");
    }
    // 在背景開的：畫面是 shell 的（有的 shell 會自己多說一句做完了）。/ Started in the background: the screen is the shell's (some shells add that it is done).
    let behind = laptop.program("/bin/sh", &["-c", "set -m; \"$0\" ssh box & wait", TELEPY], &[("TERM", "xterm-256color")]);
    let (_, output) = Terminal::open(around(&behind), window(100, 24)).end();
    assert!(left(&output, 100)[0] == "signed in" && !output.contains("Connecting"), "{output:?}");
    // 中間要說別的，也不會接在那一行後面。/ Something else said meanwhile does not end up behind it on its line.
    let (_, output) = laptop.on_a_terminal(&["ssh", "--fallback", "web", "box"]).end();
    let said = left(&output, 100);
    assert!(said[0].starts_with("telepy: --fallback ") && said.ends_with(&["… Connecting to box as pi".into(), "signed in".into()]), "{said:?}");
    let piped = laptop.telepy(&["ssh", "box"], &[]).output().unwrap();
    assert_eq!((String::from_utf8_lossy(&piped.stdout), String::from_utf8_lossy(&piped.stderr)), ("signed in\n".into(), "".into()));
}

/// 不必連了就擦掉：打錯名字的只剩錯誤，按 Ctrl+C 的什麼都不剩。/ Gone when there is nothing to connect to any more: a mistyped name leaves the error alone, Ctrl+C leaves nothing.
#[test]
fn the_words_go_when_it_does_not_connect() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let (code, output) = laptop.on_a_terminal(&["ssh", "nobox"]).end();
    let said = left(&output, 100);
    assert!(code == 1 && said[0].starts_with("✗ telepy: ") && !said.concat().contains("Connecting"), "{code} {output:?}");
    telepy.hold(usize::MAX);
    let mut screen = laptop.on_a_terminal(&["ssh", "box"]);
    screen.wait_for("Connecting to box…");
    screen.press("\u{3}");
    let (code, output) = screen.end();
    assert_eq!((code, left(&output, 100).concat().replace("^C", "")), (130, String::new()), "{output:?}");
}

/// 要問人的時候先讓開：選單裡、問題後面都沒有東西在轉。/ It makes way for a question: nothing turns in a menu or behind a question.
#[test]
fn nothing_turns_while_a_question_is_open() {
    let mut well = with_device(1, 3, "pi");
    let telepy = Telepy::new(move |path| match path {
        "/api/reverse/server/1/usernames" => (200, json!({ "usernames": [{ "id": 3, "username": "pi" }, { "id": 4, "username": "root" }], "default_username_id": null })),
        "/api/reverse/server/1/ssh-check" => (200, json!({ "ready": false, "problems": ["not_on_device"], "tunnel": { "online": true }, "device": { "state": "missing", "place_accounts": ["pi"], "key": { "id": 1, "name": "laptop", "fingerprint": FINGERPRINT } } })),
        path => well(path),
    });
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let mut screen = laptop.on_a_terminal(&["ssh", "box"]);
    for (question, answer) in [("Choose an account", "\r"), ("[Y/n]", "n\r")] {
        screen.wait_for(question);
        std::thread::sleep(Duration::from_millis(600));
        let after = strip(screen.text().rsplit(question).next().unwrap());
        assert!(!after.contains("Connecting"), "{question}: {after:?}");
        screen.press(answer);
    }
    let (code, output) = screen.end();
    let said = left(&output, 100);
    // 問題以前什麼都沒留下；說了不用，就接著連線。/ Nothing is left above the question; after the no it goes on to connect.
    let (asked, then) = said.split_at(said.iter().position(|line| line.contains("[Y/n]")).map_or(0, |at| at + 1));
    assert!(code == 0 && asked.first().is_some_and(|line| line == "→ telepy ssh box@pi") && !asked.concat().contains("Connecting"), "{code} {said:?}");
    assert_eq!(then, ["… Connecting to box as pi", "signed in"]);
}

/// 金鑰不在裝置那個帳號的檔案裡：說一聲，照樣讓 ssh 試，因為裝置也可能從別的地方認得它（一個指令、只有 root 讀得到的檔）。問要不要放上去；說過
/// 不用就不再問這台，沒有終端機的也不問。`telepy keys check` 不連線，所以每次都問，說的也不是「照樣試」。
/// The key isn't in that account's file on the device: it is said, and ssh gets its try all the same, since the device may know the key from
/// elsewhere (a command, a file only root can read). Putting it there is offered; after a no this device isn't asked about again, and without a
/// terminal nothing is asked. `telepy keys check` doesn't connect, so it asks each time, and not about trying anyway.
#[test]
fn a_key_that_is_not_on_the_device_is_tried_all_the_same() {
    let mut well = with_device(1, 3, "pi");
    let telepy = Telepy::new(move |path| match path {
        "/api/reverse/server/1/ssh-check" => (200, json!({ "ready": false, "problems": ["not_on_device"], "gateway": "ok", "tunnel": { "online": true }, "device": { "state": "not_on_device", "place_accounts": [3], "key": { "id": 5, "name": "laptop", "fingerprint": FINGERPRINT } } })),
        path => well(path),
    });
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let warns = "isn't in pi's authorized_keys on box";
    let or_try = "(n = try anyway; won't ask again for this device)";
    for (what, run, typed, asks, code) in [
        ("asked, and no", CONNECT, Some("n\r"), or_try, 0),
        ("no once is enough", CONNECT, None, "", 0),
        ("a check asks all the same", CHECK, Some("n\r"), "Telepy installs it within seconds.", 1),
    ] {
        let mut screen = laptop.on_a_terminal(run);
        if let Some(keys) = typed {
            screen.wait_for("[Y/n]");
            screen.press(keys);
        }
        let (ended, output) = screen.end();
        let text = strip(&output).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!((ended, text.matches("[Y/n]").count(), placed(&telepy).len()), (code, usize::from(typed.is_some()), 0), "{what}: {text}");
        assert!(text.contains(warns) && text.contains(asks) && text.contains(or_try) == (asks == or_try), "{what}: {text}");
        assert_eq!(laptop.handed_over().lines().count(), usize::from(run == CONNECT), "{what}: {text}");
    }
    let piped = laptop.telepy(CONNECT, &[]).output().unwrap();
    let said = String::from_utf8_lossy(&piped.stderr);
    assert!(piped.status.success() && String::from_utf8_lossy(&piped.stdout) == "signed in\n" && said.contains(warns) && said.contains("Fix: telepy keys check box@pi --yes"), "{said}");
}

/// 連線的時候按 Ctrl+Z、再 `bg` 的 `telepy sftp`：交給系統的那一個，它會等到 `fg`。telepy 自己的提示在背景沒辦法把終端機借給 ssh 問密碼，之後也沒有人會再問。
/// `telepy sftp` stopped with Ctrl+Z while it was connecting, then `bg`: left to the system's, which waits for the `fg`. In the background telepy's own prompt could not lend ssh the terminal to ask for a password on, and nobody would ask again.
#[test]
fn sent_to_the_background_while_connecting_it_is_the_systems_sftp() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let rig = laptop.home.path().display().to_string();
    for (then, tool, questions) in [("bg", "sftp -F ", 1), ("fg", "ssh -x ", 4)] {
        telepy.hold(usize::MAX);
        let shell = laptop.program("/usr/bin/perl", &["-e", rig::SHELL, TELEPY, "sftp", "box"], &[("TERM", "xterm-256color"), ("THEN", then), ("RIG", &rig)]);
        let mut screen = Terminal::open(shell, window(100, 24));
        screen.wait_for("Connecting to box…");
        // 問題都到了才停它：查金鑰的 `ssh -G` 剛要啟動、還沒換成 ssh 的那一瞬間，Linux 停不住它（子程式先停了，`vfork` 的
        // 這一邊還在等它）。
        // Stopped once its questions are all there: in the instant the `ssh -G` that looks for the keys is started and has
        // not become ssh yet, Linux cannot stop it (the child stopped first, and `vfork`'s side still waits for it).
        telepy.until_asked(questions);
        screen.press("\u{1a}");
        screen.wait_for("prompt> ");
        if then == "fg" {
            std::fs::write(laptop.home.path().join("front"), "").unwrap();
            screen.wait_until("the line again", |text| text.rsplit_once("prompt> ").is_some_and(|(_, since)| since.contains("Connecting to box…")));
        }
        telepy.hold(0);
        let (_, output) = screen.end();
        assert!(laptop.handed_over().starts_with(tool), "{then}: {output:?}");
    }
}

/// 網頁那邊的狀態：加了哪一把（指紋）、放上裝置了沒、加好之後金鑰清單與檢查各先漏答一次了沒、一放上清單就有人把它從 Telepy 刪掉嗎。
/// What the web side holds: which key was added (its fingerprint), whether it is on the device, whether the key list
/// and the check each went unanswered once after it was added, and whether somebody deletes it from Telepy as soon as it is on the list.
#[derive(Default)]
struct Web {
    added: Option<String>,
    placed: bool,
    failed_once: bool,
    check_failed_once: bool,
    deleted_once_placed: bool,
}

/// 假的 Telepy 照網頁那邊的狀態回答金鑰的事：不認得送來的金鑰 → 認得但不在裝置上 → 都好了。加好之後頭一次看金鑰清單、
/// 頭一次檢查都先答 502。
/// The fake Telepy answers about keys from what the web side holds: none of the offered keys known → known but not on
/// the device → all well. After the key was added, the first look at the key list and the first check each get a 502.
fn with_keys(telepy: &Telepy) -> Arc<Mutex<Web>> {
    let web = Arc::new(Mutex::new(Web::default()));
    let (asked, now, mut well) = (telepy.asked.clone(), web.clone(), with_device(1, 3, "pi"));
    telepy.now_says(move |path| {
        let mut web = now.lock().unwrap();
        match path {
            "/api/reverse/user/keys" => {
                if web.added.is_some() && !std::mem::replace(&mut web.failed_once, true) {
                    return (502, json!({}));
                }
                (200, web.added.iter().map(|fp| json!({ "id": 5, "host_friendly_name": "laptop", "fingerprint": fp })).collect())
            }
            "/api/reverse/server/1/ssh-check" if web.added.is_some() && !std::mem::replace(&mut web.check_failed_once, true) => (502, json!({})),
            "/api/reverse/server/1/ssh-check" => {
                let body = asked.lock().unwrap().iter().rev().find_map(|a| a.strip_prefix("POST /api/reverse/server/1/ssh-check ").map(str::to_string)).unwrap();
                let offered: Value = serde_json::from_str(&body).unwrap();
                let known = web.added.clone().filter(|fp| offered["fingerprints"].as_array().unwrap().iter().any(|f| f == fp.as_str()));
                match (known, web.placed) {
                    (None, _) => (200, json!({ "ready": false, "problems": ["no_key"], "registered": web.added.iter().count() })),
                    (Some(fp), false) => (200, json!({ "ready": false, "problems": ["not_on_device"], "tunnel": { "online": true }, "device": { "state": "missing", "place_accounts": ["pi"], "key": { "id": 5, "name": "laptop", "fingerprint": fp } } })),
                    (Some(fp), true) => (200, json!({ "ready": true, "problems": [], "device": { "state": "installed", "key": { "id": 5, "name": "laptop", "fingerprint": fp } } })),
                }
            }
            "/api/reverse/server/1/device-keys" => {
                web.placed = true;
                if web.deleted_once_placed {
                    web.added = None;
                }
                (200, json!({}))
            }
            path => well(path),
        }
    });
    web
}

/// 沒有金鑰的電腦上的 `telepy ssh …`：那一題答好，讓 ssh-keygen 做一把（它自己問兩次密碼），然後在網頁按下去。回那一題。
/// `telepy ssh …` on a computer without a key: yes to the question, ssh-keygen makes one (asking for the passphrase
/// itself, twice), then the click in the web. Returns the question.
fn says_yes_and_adds_the_key(laptop: &Laptop, args: &[&str], web: &Mutex<Web>) -> (Terminal, String) {
    // `FORCE_HYPERLINK=0`：從認得超連結的終端機（VS Code、iTerm2…）跑測試時，網址外面不包連結，下面才讀得到它。
    // `FORCE_HYPERLINK=0`: run from a terminal that takes hyperlinks (VS Code, iTerm2…), the address is not wrapped in one, so it can be read below.
    let mut screen = Terminal::open(around(&laptop.telepy(args, &[("TERM", "xterm-256color"), ("TELEPY_NO_BROWSER", "1"), ("FORCE_HYPERLINK", "0")])), window(100, 24));
    screen.wait_for("[Y/n]");
    let question = strip(&screen.text());
    screen.press("\r");
    for asks in ["passphrase", "same passphrase"] {
        screen.wait_for(asks);
        screen.press("\r");
    }
    screen.wait_for("Waiting for you to add it");
    // 要人打開的網址是完整的一行（比這個 100 格的視窗寬）：telepy 自己切成兩行的話，不認得超連結的終端機點下去只開得到前半段，
    // 那一頁的視窗沒有名稱、按鈕也按不下去。
    // The address to open is one whole line (wider than this 100-column window): cut in two by telepy, a click in a
    // terminal without hyperlinks opens the first half, a page whose dialog has no name and a dead button.
    let said = strip(&screen.text());
    let address = said.lines().map(str::trim).find(|l| l.starts_with("http")).unwrap_or_default();
    assert!(address.len() > 100 && address.contains("/tunnels/keys?add=ssh-ed25519%20") && address.ends_with("&from=cli"), "{said}");
    let public = std::fs::read_to_string(laptop.home.path().join(".ssh/id_ed25519.pub")).unwrap();
    web.lock().unwrap().added = telepy_cli::keys::fingerprint(public.trim());
    (screen, question)
}

/// 放上裝置的請求。/ The requests that put a key on the device.
fn placed(telepy: &Telepy) -> Vec<Value> {
    telepy.asked.lock().unwrap().iter().filter_map(|a| a.strip_prefix("POST /api/reverse/server/1/device-keys ").map(|body| serde_json::from_str(body).unwrap())).collect()
}

/// 這台電腦沒有金鑰：答一次好，telepy 就做一把、等網頁那邊加好，然後自己放上裝置、連進去（網頁加完時說的是「可以回終端機了，
/// telepy 會自己接著做」）。再檢查時拿的要是剛做好的那一把：拿做之前的清單（空的）去問，Telepy 會再說一次「沒有金鑰」，
/// telepy 就又問要不要做一把，答好還撞上「已經有了」而結束。等的時候有一次沒問到答案也不算數。
/// A computer without a key: one yes, and telepy makes one, waits for the web to add it, then puts it on the device and
/// gets in by itself (the web says "you can go back to your terminal; telepy carries on by itself" once it is added).
/// The check after that has to offer the key just made: asked with the list from before (empty), Telepy says "no key"
/// once more, telepy asks again whether to make one, and a yes ends it on "already exists". A look that got no answer
/// while waiting counts for nothing.
#[test]
fn a_computer_without_a_key_gets_in_after_one_yes() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let home = laptop.home.path();
    for file in ["key", "key.pub", "other", "other.pub"] {
        std::fs::remove_file(home.join(file)).unwrap();
    }
    // 沒有別的設定時 ssh 送的是 ~/.ssh 裡的那幾把。/ With nothing else set, ssh offers the ones in ~/.ssh.
    std::fs::write(home.join("bin/ssh"), TOOL.replace("$HOME/key", "$HOME/.ssh/id_ed25519")).unwrap();
    let web = with_keys(&telepy);
    let (screen, question) = says_yes_and_adds_the_key(&laptop, &["ssh", "box"], &web);
    assert!(question.contains("add it to Telepy and put it on box for pi now?"), "the one question says all it will do: {question}");
    let (code, output) = screen.end();
    let said = strip(&output);
    assert_eq!((code, said.matches("[Y/n]").count()), (0, 1), "one question, then in: {said}");
    assert!(said.contains("Telepy isn't answering just now; still waiting") && said.contains("Added \"laptop\" to Telepy."), "{said}");
    assert!(said.contains("\"laptop\" is installed on box for pi.") && said.contains("signed in"), "{said}");
    assert!(!said.contains("isn't in pi's authorized_keys"), "what comes next is not a second refusal: {said}");
    assert_eq!(placed(&telepy), [json!({ "user_key_ids": [5], "accounts": ["pi"] })]);
    assert!(laptop.handed_over().starts_with("ssh "), "ssh took over");
}

/// 加好的那一把 ssh 這次還是不送（`-i` 指定了一把不存在的）：說清楚、給下一步，不再問一次同樣的事，也不交給 ssh。
/// The key that was added is still not one ssh offers this time (`-i` names one that isn't there): that is said, with
/// what to do; the same thing is not asked again, and ssh is not started.
#[test]
fn a_key_that_ssh_does_not_offer_is_said_not_asked_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let web = with_keys(&telepy);
    let (screen, _) = says_yes_and_adds_the_key(&laptop, &["ssh", "-i", "gone", "box"], &web);
    let (code, output) = screen.end();
    let said = strip(&output);
    assert_eq!((code, said.matches("[Y/n]").count()), (1, 1), "{said}");
    assert!(said.contains("ssh still doesn't offer ~/.ssh/id_ed25519 for this connection") && said.contains("Run it again without that option"), "{said}");
    assert_eq!((placed(&telepy), laptop.handed_over()), (vec![], String::new()), "nothing was put on the device, and ssh was not started for a refusal that is certain");
}

/// 剛加進 Telepy 的那一把，等它裝好的時候又被人從 Telepy 刪掉了：ssh 送的就是它，所以說的是 Telepy 不認得，不是 ssh 不送。
/// The key just added is deleted from Telepy again while it is being installed: ssh does offer it, so what is said is that Telepy
/// doesn't know it, and not that ssh doesn't send it.
#[test]
fn a_key_deleted_again_is_one_telepy_does_not_know() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let web = with_keys(&telepy);
    web.lock().unwrap().deleted_once_placed = true;
    let mut screen = laptop.without_a_browser(CONNECT);
    screen.wait_for("[Y/n]");
    screen.press("\r");
    screen.wait_for("Waiting for you to add it");
    web.lock().unwrap().added = Some(FINGERPRINT.into());
    let (code, output) = screen.end();
    let text = strip(&output).split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!((code, placed(&telepy).len(), laptop.handed_over()), (1, 1, String::new()), "{text}");
    let after = text.rsplit("waiting for Telepy to install it").next().unwrap();
    assert!(after.contains("Telepy doesn't know any SSH key this computer offers") && !after.contains("ssh still doesn't offer"), "{text}");
}

/// 有做不到的事擋著（這裡是裝置離線）：那一題只問加金鑰，不答應放上裝置。擋著的每一樣，問之前就說過了。
/// With something in the way that telepy can't put right (here the device is offline), the question is about adding
/// the key only and promises nothing about the device. Everything in the way is said before it asks.
#[test]
fn the_question_promises_only_what_can_be_done() {
    let mut well = with_device(1, 3, "pi");
    let telepy = Telepy::new(move |path| match path {
        "/api/reverse/server/1/ssh-check" => (200, json!({ "ready": false, "problems": ["no_key", "offline"], "registered": 0, "tunnel": { "online": false } })),
        path => well(path),
    });
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let mut screen = laptop.on_a_terminal(&["ssh", "box"]);
    screen.wait_for("[Y/n]");
    let question = strip(&screen.text()).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(question.contains("Add ~/key.pub to Telepy now?") && !question.contains("put it on"), "{question}");
    assert!(question.contains("Telepy doesn't know any SSH key this computer offers") && question.contains("box is offline right now"), "{question}");
    screen.press("n\r");
    assert_eq!(screen.end().0, 1);
}

/// 每一次檢查送的指紋，照順序。/ The fingerprints of each check, in order.
fn offered(asked: &Mutex<Vec<String>>) -> Vec<Value> {
    asked.lock().unwrap().iter().filter_map(|a| a.strip_prefix("POST /api/reverse/server/1/ssh-check ")).map(|body| serde_json::from_str::<Value>(body).unwrap()["fingerprints"].clone()).collect()
}

/// 上次 [`Telepy::hold`] 之後，跟這台裝置的金鑰有關的，照順序：要伺服器現在去看的檢查（look）、說不用看的（wait）、沒說的（check），還有
/// 放上清單（place）。
/// What was asked about keys on this device since the last [`Telepy::hold`], in order: a check that wants the server to look now ("look"),
/// one that says it needn't ("wait"), one that doesn't say ("check"), and putting a key on the list ("place").
fn about_keys(telepy: &Telepy) -> Vec<&'static str> {
    let kind = |asked: &String| {
        if asked.starts_with("POST /api/reverse/server/1/device-keys ") {
            return Some("place");
        }
        let body: Value = serde_json::from_str(asked.strip_prefix("POST /api/reverse/server/1/ssh-check ")?).unwrap();
        Some(match body["read_now"].as_bool() {
            Some(true) => "look",
            Some(false) => "wait",
            None => "check",
        })
    };
    telepy.asked().iter().filter_map(kind).collect()
}

/// 要不要伺服器現在登入裝置去看金鑰檔，跟著問題一起說：`telepy ssh` 不說（伺服器說「不在」之前自己會看），等的時候一直重問的
/// 說不用，`telepy keys check` 說要。裝置上的金鑰正要裝（回去）時，`keys check` 跟 `ssh` 一樣等它裝好；腳本裡沒有 `--yes` 的不等，看到什麼說什麼。
/// Whether the server is to sign in to the device and look at the key file now goes with the question: `telepy ssh` doesn't
/// say (the server looks by itself before a "not there"), what asks again and again while it waits says no, `telepy keys
/// check` says yes. While a key is about to be put (back) on the device, `keys check` waits for it as `ssh` does; in a script
/// without `--yes` it doesn't, and says what it sees.
#[test]
fn the_server_is_told_when_to_look_at_the_device() {
    let (mut well, queued) = (with_device(1, 3, "pi"), Arc::new(AtomicBool::new(false)));
    let first = queued.clone();
    let telepy = Telepy::new(move |path| match path {
        "/api/reverse/server/1/ssh-check" if first.swap(false, Ordering::SeqCst) => (200, json!({ "ready": false, "problems": ["pending"], "device": { "state": "pending" } })),
        path => well(path),
    });
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let cases: [(&[&str], i32, &[&str]); 3] = [
        (CONNECT, 0, &["check", "wait", "check"]),
        (CHECK, 1, &["look"]),
        (FIX, 0, &["look", "wait", "look"]),
    ];
    for (args, code, asked) in cases {
        queued.store(true, Ordering::SeqCst);
        telepy.hold(0);
        let out = laptop.telepy(args, &[]).output().unwrap();
        assert_eq!((out.status.code(), about_keys(&telepy).as_slice()), (Some(code), asked), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

const CONNECT: &[&str] = &["ssh", "box"];
const CHECK: &[&str] = &["keys", "check", "box"];
/// 不問，直接修。/ Puts right what it can without asking.
const FIX: &[&str] = &["keys", "check", "box", "--yes"];
/// 加這台電腦的那一把，並放上裝置。/ Adds this computer's key and puts it on the device.
const ADD: &[&str] = &["keys", "add", "--device", "box"];
/// `telepy ssh` 放上金鑰、等過之後，再問一次才決定。/ `telepy ssh` puts the key there, waits, and asks once more before it decides.
const BY_THE_END: &[&str] = &["check", "place", "wait", "check"];

/// 一次檢查會遇到的。/ What one check meets.
struct Course<'a> {
    what: &'a str,
    run: &'a [&'a str],
    /// 在那一題按的鍵；None = 不會問。/ The keys pressed at the question; None: it doesn't ask.
    typed: Option<&'a str>,
    /// 放上清單時伺服器的狀態碼。/ What the server says to putting the key on the list.
    placing: u16,
    answers: Vec<&'a Value>,
    code: i32,
    asked: &'a [&'a str],
    said: &'a str,
    not_said: &'a str,
}

/// `telepy keys check` 一樣一樣修到底：在網頁確認過了才看得到裝置，那裡的金鑰正要放回去就等它。做過一樣（成不成都算）就要伺服器再看一次；
/// 等不到的（裝置離線了、裝不上去）馬上停；修不了的說為什麼，而且說的是最後的樣子（裝不上去的，不再說它「不在清單上」）。`telepy ssh`
/// 也照最後的樣子決定連不連：等的時候裝置離線了、又要先確認了，就說清楚、不交給 ssh；一開始確定進不去、後來說不準了的，照樣連。
/// `telepy keys check` goes on from one thing to the next to the end: the device is only seen once the person has confirmed it's them in the
/// web, and a key about to be put back there is waited for. The server is to look anew after each, whether it worked or not. A wait
/// for something that isn't coming (the device went offline, the key can't be installed) ends at once; what can't be put right is
/// explained, as it stands in the end (a key that failed to install isn't said to be missing from the list). `telepy ssh` goes by the
/// end as well: with the device gone offline while it waited, or a confirmation needed again, that is said and ssh isn't started;
/// certain to be refused at first and no longer so by then, it connects. With the device offline a key is put on its list all the same, since Telepy installs
/// it once the device is back: nobody is asked to come back and run it again. Only what connects has nothing to do there.
#[test]
fn a_check_goes_on_to_the_end_and_says_what_is_left() {
    // `key` = 伺服器說的是哪一把（要放上去的是 FINGERPRINT）。編號都一樣：同一列的公鑰可以換掉。/ `key`: which one the server speaks of (the
    // one to put there is FINGERPRINT). The number is the same for all: the public key behind one can be replaced.
    let answer = |problems: &[&str], state: &str, key: &str| {
        let key = json!({ "id": 5, "name": "laptop", "fingerprint": key });
        json!({
            "ready": problems.is_empty(), "problems": problems, "gateway": "ok",
            "step_up": { "required": true, "confirmed": !problems.contains(&"step_up") },
            "tunnel": { "online": !problems.contains(&"offline") },
            "device": { "state": state, "error": "no such luck", "place_accounts": [3], "key": key },
        })
    };
    let of_it = |problems: &[&str], state: &str| answer(problems, state, FINGERPRINT);
    let (confirm, well, another) = (of_it(&["step_up"], "installed"), of_it(&[], "installed"), answer(&[], "installed", OTHER_FINGERPRINT));
    let (missing, unsure, pending) = (of_it(&["not_on_device"], "not_on_device"), of_it(&["not_listed"], "not_listed"), of_it(&["pending"], "pending"));
    let (gone, failed, unread) = (of_it(&["offline", "pending"], "pending"), of_it(&["sync_error"], "error"), of_it(&["unverified"], "unverified"));
    let (locked, new) = (of_it(&["step_up", "pending"], "pending"), of_it(&["no_key", "step_up"], "unknown"));
    let (unlisted, unknown, by_hand) = (of_it(&["offline", "not_listed"], "not_listed"), of_it(&["no_key"], "unknown"), of_it(&["offline"], "added_by_hand"));
    let (away_and_locked, away, unseen) = (of_it(&["step_up", "offline"], "installed"), of_it(&["offline"], "installed"), of_it(&["step_up", "not_listed"], "not_listed"));
    // Telepy 不認得的一把在裝置上。/ One that Telepy doesn't know is on the device.
    let mut stranger = of_it(&[], "added_by_hand");
    stranger["device"]["key"] = Value::Null;
    let cases = [
        Course { what: "put back while it waits", run: CHECK, typed: Some("\r"), placing: 200, answers: vec![&confirm, &pending, &pending, &well, &well], code: 0, asked: &["look", "wait", "look", "wait", "look"], said: "your key is installed", not_said: "but not installed for pi yet" },
        Course { what: "the file can't be read", run: CHECK, typed: Some("\r"), placing: 200, answers: vec![&confirm, &pending, &unread], code: 1, asked: &["look", "wait", "look"], said: "no such luck", not_said: "confirm it's you in the Telepy web app" },
        Course { what: "the device goes offline while it waits", run: CHECK, typed: Some("\r"), placing: 200, answers: vec![&confirm, &pending, &pending, &gone, &gone], code: 1, asked: &["look", "wait", "look", "wait", "look"], said: "box is offline right now", not_said: "Telepy isn't answering" },
        Course { what: "no answer to the question (Ctrl+D)", run: CHECK, typed: Some("\u{4}"), placing: 200, answers: vec![&missing], code: 1, asked: &["look"], said: "it isn't on box's key list for pi", not_said: "On the list" },
        Course { what: "it can't be installed", run: FIX, typed: None, placing: 200, answers: vec![&missing, &failed, &failed], code: 1, asked: &["look", "place", "wait", "look"], said: "Telepy couldn't install your key \"laptop\" (SHA256:", not_said: "it isn't on box's key list" },
        Course { what: "ticked in the web, and it can't be installed", run: FIX, typed: None, placing: 403, answers: vec![&missing, &unsure, &failed, &failed], code: 1, asked: &["look", "place", "wait", "wait", "look"], said: "Telepy couldn't install your key \"laptop\" (SHA256:", not_said: "it isn't on box's key list" },
        Course { what: "installed at the next look", run: FIX, typed: None, placing: 200, answers: vec![&missing, &failed, &well], code: 0, asked: &["look", "place", "wait", "look"], said: "your key is installed", not_said: "couldn't install" },
        Course { what: "another key gets in meanwhile", run: FIX, typed: None, placing: 200, answers: vec![&missing, &another, &another], code: 0, asked: &["look", "place", "wait", "look"], said: "your key is installed", not_said: "\"laptop\" is installed on box for pi" },
        Course { what: "one Telepy doesn't know gets in meanwhile", run: FIX, typed: None, placing: 200, answers: vec![&missing, &stranger, &stranger], code: 0, asked: &["look", "place", "wait", "look"], said: "added another way", not_said: "\"laptop\" is installed on box for pi" },
        Course { what: "offline by now", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&unsure, &gone, &gone], code: 1, asked: BY_THE_END, said: "box is offline right now", not_said: "Still not installed" },
        Course { what: "to be confirmed again by now", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&unsure, &failed, &locked], code: 1, asked: BY_THE_END, said: "box asks you to confirm it's you in the Telepy web app first", not_said: "Still not installed" },
        Course { what: "no longer certain to be refused", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&missing, &failed, &failed], code: 0, asked: BY_THE_END, said: "ssh will probably be refused; see", not_said: "Ready; connecting" },
        Course { what: "on its way after all", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&missing, &failed, &pending], code: 0, asked: BY_THE_END, said: "Still not installed; trying anyway.", not_said: "but not installed for pi yet" },
        Course { what: "installed after all", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&missing, &failed, &well], code: 0, asked: BY_THE_END, said: "Ready; connecting.", not_said: "couldn't install" },
        // 裝置離線，金鑰還不在清單上。/ The device is offline, and the key isn't on the list yet.
        Course { what: "offline, and put on the list after a yes", run: CHECK, typed: Some("\r"), placing: 200, answers: vec![&unlisted, &gone], code: 1, asked: &["look", "place", "look"], said: "now? It is offline, so Telepy installs it once it is back. [Y/n]", not_said: "Run this again" },
        Course { what: "offline, and left alone after a no", run: CHECK, typed: Some("n\r"), placing: 200, answers: vec![&unlisted], code: 1, asked: &["look"], said: "Run this again when it is back online.", not_said: "On the list" },
        Course { what: "offline, and put on the list unasked", run: FIX, typed: None, placing: 200, answers: vec![&unlisted, &gone], code: 1, asked: &["look", "place", "look"], said: "On the list; box is offline, so Telepy installs it once the device is back.", not_said: "Run this again" },
        Course { what: "offline, and ticked in the web", run: FIX, typed: None, placing: 403, answers: vec![&unlisted, &unlisted, &gone, &gone], code: 1, asked: &["look", "place", "wait", "wait", "look"], said: "Telepy installs it once the device is back.", not_said: "Run this again" },
        Course { what: "added while it is offline", run: ADD, typed: None, placing: 200, answers: vec![&unlisted, &gone], code: 0, asked: &["look", "place", "look"], said: "On the list; box is offline, so Telepy installs it once the device is back.", not_said: "Run this again" },
        Course { what: "added before, and it is offline now", run: ADD, typed: None, placing: 200, answers: vec![&away], code: 0, asked: &["look"], said: "your key is installed", not_said: "Run this again" },
        // 檔案裡有、清單上沒有：正要拿掉的也是這個樣子，不能說做好了。/ In the file and not on the list: one about to be taken off looks just like that, so it isn't said to be done.
        Course { what: "there another way, and it is offline now", run: ADD, typed: None, placing: 200, answers: vec![&by_hand], code: 1, asked: &["look"], said: "Run this again when it is back online.", not_said: "On the list" },
        Course { what: "away since the yes to the whole way", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&unknown, &unlisted, &gone], code: 1, asked: &["check", "check", "place", "check"], said: "On the list; box is offline, so Telepy installs it once the device is back.", not_said: "Run this again" },
        Course { what: "offline is where a connection ends", run: CONNECT, typed: None, placing: 200, answers: vec![&unlisted], code: 1, asked: &["check"], said: "box is offline right now", not_said: "On the list" },
        // 試過了，還是跟一開始一樣：再說一次，不能一句話都沒有就停。/ Tried, and it stands as at the start: that is said again, never stopping without a word.
        Course { what: "confirmed, and the device is still offline", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&away_and_locked, &away, &away], code: 1, asked: &["check", "wait", "check"], said: "Confirmed for 15 minutes. ✗ box is offline right now", not_said: "to try anyway. ✗ box is offline" },
        // 說好了整條路：接著要做的不再說一次它擋著。/ The whole way was agreed to: what comes next isn't said to be in the way once more.
        Course { what: "added, confirmed and put there", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&new, &unseen, &unsure, &missing, &well, &well], code: 0, asked: &["check", "check", "wait", "check", "place", "wait", "check"], said: "is already in Telepy as \"laptop\". Open this in your browser", not_said: "Telepy hasn't put your key" },
        Course { what: "taken off the list again while it waits", run: CONNECT, typed: Some("\r"), placing: 200, answers: vec![&missing, &failed, &missing], code: 0, asked: BY_THE_END, said: "waiting for Telepy to install it on box for pi… ! Your key \"laptop\"", not_said: "couldn't install" },
    ];
    for Course { what, run, typed, placing, answers, code, asked, said, not_said } in cases {
        let (mut well, mut answers) = (with_device(1, 3, "pi"), answers.into_iter().cloned().collect::<std::collections::VecDeque<_>>());
        let telepy = Telepy::new(move |path| match path {
            "/api/reverse/server/1/ssh-check" => answers.pop_front().map_or((500, json!({})), |answer| (200, answer)),
            "/api/reverse/server/1/device-keys" => (placing, json!({})),
            "/api/reverse/user/keys" => (200, json!([{ "id": 5, "host_friendly_name": "laptop", "fingerprint": FINGERPRINT }])),
            path => well(path),
        });
        let laptop = Laptop::signed_in(&telepy, BROWSER);
        let mut screen = laptop.without_a_browser(run);
        if let Some(keys) = typed {
            screen.wait_for("[Y/n]");
            screen.press(keys);
        }
        let (ended, output) = screen.end();
        // 照終端機的寬度換行的，接回一行。/ Lines broken to the terminal's width, in one again.
        let text = strip(&output).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!((ended, text.matches("[Y/n]").count()), (code, usize::from(typed.is_some())), "{what}: {text}");
        assert!(text.contains(said) && !text.contains(not_said), "{what}: {text}");
        assert_eq!((about_keys(&telepy).as_slice(), laptop.handed_over().is_empty()), (asked, run != CONNECT || code != 0), "{what}: {text}");
    }
}

/// 答應的是那一題說的那一把。人在網頁那邊的時候，這台電腦換成送另一把了（那把 Telepy 也認得）：放上裝置之前再問一次，說的是它的名稱；說不要
/// 就不放。`telepy ssh` 先說為什麼再問，`keys check` 的說明放在最後。
/// A yes is for the key its question named. While the person was in the web this computer came to offer another one (which Telepy knows
/// as well): putting that on the device is asked about, by its name; no, and nothing is put there. `telepy ssh` says why before it asks,
/// `keys check` keeps its explanations for the end.
#[test]
fn a_yes_is_for_the_key_it_named() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let (switched, tool) = (laptop.home.path().join("switched"), laptop.home.path().join("bin/ssh"));
    std::fs::write(tool, TOOL.replace("echo \"identityfile $HOME/key\"", "echo \"identityfile $HOME/$([ -f \"$HOME/switched\" ] && echo other || echo key)\"")).unwrap();
    for run in [CONNECT, CHECK] {
        let _ = std::fs::remove_file(&switched);
        telepy.hold(0);
        let (by_now, asked, mut well) = (switched.clone(), telepy.asked.clone(), with_device(1, 3, "pi"));
        telepy.now_says(move |path| match (path, by_now.exists()) {
            ("/api/reverse/user/keys", false) => (200, json!([])),
            ("/api/reverse/user/keys", true) => (200, json!([{ "id": 5, "host_friendly_name": "laptop", "fingerprint": FINGERPRINT }, { "id": 9, "host_friendly_name": "desk", "fingerprint": OTHER_FINGERPRINT }])),
            ("/api/reverse/server/1/ssh-check", false) => (200, json!({ "ready": false, "problems": ["no_key"], "registered": 0 })),
            ("/api/reverse/server/1/ssh-check", true) => {
                // 跟真的一樣：說的是送來的第一把。/ As the real one does: it speaks of the first one offered.
                let first = offered(&asked).last().unwrap()[0].clone();
                let (id, name) = if first == FINGERPRINT { (5, "laptop") } else { (9, "desk") };
                (200, json!({ "ready": false, "problems": ["not_on_device"], "gateway": "ok", "device": { "state": "not_on_device", "place_accounts": [3], "key": { "id": id, "name": name, "fingerprint": first } } }))
            }
            (path, _) => well(path),
        });
        let mut screen = laptop.without_a_browser(run);
        screen.wait_for("Add ~/key.pub to Telepy and put it on box for pi now?");
        screen.press("\r");
        screen.wait_for("Waiting for you to add it");
        std::fs::write(&switched, "").unwrap();
        screen.wait_for("Put \"desk\" on box's key list for pi now?");
        screen.press("n\r");
        let (code, output) = screen.end();
        let text = strip(&output).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!((code, placed(&telepy), laptop.handed_over().is_empty()), (i32::from(run != CONNECT), vec![], run != CONNECT), "{run:?}: {text}");
        let why = text.find(&format!("Your key \"desk\" ({OTHER_FINGERPRINT}) isn't in pi's authorized_keys on box"));
        assert!(why.is_some() && (why < text.find("Put \"desk\" on box's")) == (run == CONNECT), "{run:?}: {text}");
    }
}

/// 每修好一樣，這台電腦會送哪些金鑰也重新看：人在網頁那邊的時候，這裡的檔可能換了，拿開始時的清單去問，答的就不是現在的事。
/// Which keys this computer offers is looked at again after each fix, too: files here may change while the person is in the web, and
/// an answer about the list from the beginning would not be about now.
#[test]
fn what_ssh_offers_is_looked_at_again_after_each_fix() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    let files = ["key", "key.pub"].map(|file| laptop.home.path().join(file));
    let (still, mut well) = (files.clone(), with_device(1, 3, "pi"));
    telepy.now_says(move |path| match path {
        "/api/reverse/server/1/ssh-check" => {
            let waits = still.iter().any(|file| file.exists());
            (200, json!({ "ready": !waits, "problems": if waits { vec!["step_up"] } else { vec![] }, "gateway": "ok", "step_up": { "required": true, "confirmed": !waits } }))
        }
        path => well(path),
    });
    let was = files.clone().map(|file| std::fs::read(file).unwrap());
    for run in [CONNECT, CHECK] {
        for (file, was) in files.iter().zip(&was) {
            std::fs::write(file, was).unwrap();
        }
        telepy.hold(0);
        let mut screen = laptop.without_a_browser(run);
        screen.wait_for("[Y/n]");
        screen.press("\r");
        screen.wait_for("Waiting for you to confirm");
        for file in &files {
            std::fs::remove_file(file).unwrap();
        }
        let (code, output) = screen.end();
        let offered = offered(&telepy.asked);
        assert_eq!((code, offered.first(), offered.last()), (0, Some(&json!([FINGERPRINT])), Some(&json!([]))), "{run:?}: {output}");
    }
}

// ---------------------------------------------------------------- 留著的連線 / the kept connection

/// 留五分鐘（預設）。/ Kept for five minutes (the default).
const KEEP: (&str, &str) = ("TELEPY_SSH_KEEP", "5");
/// 一把要碰一下才能用的公鑰。/ The public half of a key that has to be touched.
const TOUCH_KEY: &str = "sk-ssh-ed25519@openssh.com AAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29tAAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fAAAABHNzaDo= touch@laptop\n";

impl Laptop {
    /// 在終端機上，連線會留著。/ On a terminal, with connections kept.
    fn keeping(&self, args: &[&str], more: &[(&str, &str)]) -> Terminal {
        let mut all = vec![("TERM", "xterm-256color"), KEEP];
        all.extend_from_slice(more);
        Terminal::open(around(&self.telepy(args, &all)), window(100, 24))
    }

    /// 留著的連線放在哪裡。/ Where the kept connections are.
    fn kept(&self) -> Vec<String> {
        self.working_files().into_iter().filter(|n| n.starts_with("k-") && !n.contains('.')).collect()
    }

    /// ssh 的工作資料夾裡有哪些檔。/ The files in ssh's working folder.
    fn working_files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.home.path().join("ssh")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.home.path().join(name), text).unwrap();
    }
}

/// 替身 ssh 被叫去做了哪幾件事，照順序：`start` 在背景登入一條、`ask` 問留著的、`stop` 收掉、`onto` 接上留著的、`plain` 以前的方式。
/// What the stand-in ssh was called for, in order: `start` signs one in in the background, `ask` asks the kept one, `stop`
/// ends it, `onto` goes onto the kept one, `plain` is the way it always was.
fn steps(log: &str) -> Vec<&'static str> {
    let step = |line: &str| {
        let words = format!(" {line} ");
        match () {
            () if words.contains(" -M ") => "start",
            () if words.contains(" -O stop ") => "stop",
            () if words.contains(" id -G") => "ask",
            () if words.contains(" -S ") => "onto",
            () => "plain",
        }
    };
    log.lines().map(step).collect()
}

/// 離開之後那條連線還在；下一次問它一句就接上去，不再登入，畫面上說了是沿用的。
/// After leaving, the connection is still there; the next run asks it one thing and goes onto it without signing in, and the screen says it is a kept one.
#[test]
fn a_shell_leaves_its_connection_for_the_next() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.put("banner", "Welcome to box\n");
    let (code, output) = laptop.keeping(&["ssh", "box"], &[]).end();
    let (log, kept) = (laptop.handed_over(), laptop.kept());
    assert_eq!((steps(&log), kept.len()), (vec!["start", "onto"], 1), "{log}");
    let sock = laptop.home.path().join("ssh").join(&kept[0]);
    let config = laptop.home.path().join("ssh").join(laptop.working_files().into_iter().find(|name| name.ends_with(".conf")).unwrap());
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], format!("ssh -F {} -M -S {} -o ControlPersist=300 -o BatchMode=yes -N box-pi", config.display(), sock.display()));
    assert_eq!(lines[1], format!("ssh -F {} -S {} box-pi", config.display(), sock.display()));
    // 背景那條登入時說的話照樣看得到。/ What the background one said while signing in is shown all the same.
    assert_eq!((code, left(&output, 100)), (0, vec!["… Connecting to box as pi".to_string(), "Welcome to box".into(), "signed in".into()]), "{output:?}");
    let (code, output) = laptop.keeping(&["ssh", "box"], &[]).end();
    let log = laptop.handed_over();
    assert_eq!((steps(&log), laptop.kept()), (vec!["ask", "onto"], kept), "{log}");
    assert_eq!(log.lines().next().unwrap(), format!("ssh -F {} -S {} -o ProxyCommand=false -o BatchMode=yes -o ControlMaster=no box-pi id -G; id -G pi", config.display(), sock.display()));
    assert_eq!((code, left(&output, 100)), (0, vec!["… Connecting to box as pi (signed in just now)".to_string(), "signed in".into()]), "{output:?}");
}

/// 留著的那條不能用的時候：群組變了、連不上、不回答。請它不再接新的，重新登入一條，那一行不說沿用。
/// When the kept one is not to be used: its groups changed, it can't be reached, it gives no answer. It is told to take no new ones, a new one is signed in, and the line says nothing of a kept one.
#[test]
fn a_kept_one_that_will_not_do_is_replaced() {
    for (file, text) in [("ids", "1000\n1000 998\n"), ("ids", "1000 998\n1000\n"), ("dead", ""), ("dead", "hang")] {
        let again = file == "dead" && text == "hang";
        let telepy = Telepy::new(with_device(1, 3, "pi"));
        let laptop = Laptop::signed_in(&telepy, BROWSER);
        laptop.keeping(&["ssh", "box"], &[]).end();
        laptop.handed_over();
        laptop.put(file, text);
        let since = std::time::Instant::now();
        let (code, output) = laptop.keeping(&["ssh", "box"], &[]).end();
        let log = laptop.handed_over();
        assert_eq!(steps(&log), ["ask", "stop", "start", "onto"], "{file} {text:?}: {log}");
        assert_eq!((code, left(&output, 100)), (0, vec!["… Connecting to box as pi".to_string(), "signed in".into()]), "{file} {text:?}: {output:?}");
        // 不回答的不等它（替身要三十秒才會回）。/ One that gives no answer is not waited for (the stand-in would take thirty seconds).
        assert!(since.elapsed() < Duration::from_secs(20), "{file} {text:?}: {:?}", since.elapsed());
        if again {
            // 接連第二次不回答：這台裝置答得比我們等的慢。不再開一條，照以前的方式連，接下來一陣子也不問了。
            // No answer a second time in a row: this device answers slower than we wait. No new one is started, it is the way it always was, and for a while nothing is asked either.
            laptop.keeping(&["ssh", "box"], &[]).end();
            assert_eq!(steps(&laptop.handed_over()), ["ask", "stop", "plain"]);
            laptop.keeping(&["ssh", "box"], &[]).end();
            assert_eq!((steps(&laptop.handed_over()), laptop.kept().len()), (vec!["plain"], 0));
        }
    }
}

/// 沒回答一次之後又答了：那一次不算數，之後再沒回答也是重新登入一條。/ An answer after one that never came: that one counts no more, and the next time none comes a new one is signed in again.
#[test]
fn one_time_without_an_answer_is_forgotten_by_the_next_answer() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    for _ in 0..2 {
        laptop.put("dead", "hang");
        laptop.keeping(&["ssh", "box"], &[]).end();
        std::fs::remove_file(laptop.home.path().join("dead")).unwrap();
        laptop.handed_over();
        laptop.keeping(&["ssh", "box"], &[]).end();
        assert_eq!(steps(&laptop.handed_over()), ["ask", "onto"]);
    }
}

/// 群組比不出來（裝置沒有 `id`、不認得帳號）：照用，那一行多說怎麼重新登入。
/// Groups that can't be compared (a device without `id`, an account it doesn't know by name): used all the same, and the line adds how to sign in again.
#[test]
fn groups_that_cannot_be_told_are_said() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    laptop.handed_over();
    laptop.put("ids", "1000\nid: unknown user pi\n");
    let (_, output) = laptop.keeping(&["ssh", "box"], &[]).end();
    assert_eq!(steps(&laptop.handed_over()), ["ask", "onto"]);
    assert_eq!(left(&output, 100), ["… Connecting to box as pi (signed in just now; --new signs in again)", "signed in"], "{output:?}");
}

/// 背景登入不成（裝置要密碼）：照以前的方式連，一個字都不差，接下來一陣子也不再試。
/// A background sign-in that fails (the device wants a password): connect as before, to the letter, and don't try again for a while.
#[test]
fn a_start_that_fails_connects_as_before_and_is_not_tried_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    let before = laptop.handed_over();
    laptop.put("no-start", "");
    let (code, output) = laptop.keeping(&["ssh", "box"], &[]).end();
    let log = laptop.handed_over();
    assert_eq!((steps(&log), log.lines().last().unwrap()), (vec!["start", "plain"], before.trim_end()), "{log}");
    assert_eq!((code, left(&output, 100), laptop.kept().len()), (0, vec!["… Connecting to box as pi".to_string(), "signed in".into()], 0), "{output:?}");
    std::fs::remove_file(laptop.home.path().join("no-start")).unwrap();
    laptop.keeping(&["ssh", "box"], &[]).end();
    assert_eq!(laptop.handed_over(), before);
}

/// `--new`：不問，收掉留著的，重新登入一條。/ `--new`: no question; the kept one is ended and a new one signed in.
#[test]
fn new_signs_in_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    laptop.handed_over();
    let (code, output) = laptop.keeping(&["ssh", "--new", "box"], &[]).end();
    assert_eq!(steps(&laptop.handed_over()), ["stop", "start", "onto"]);
    assert_eq!((code, left(&output, 100)), (0, vec!["… Connecting to box as pi".to_string(), "signed in".into()]), "{output:?}");
}

/// 開著的視窗有自己的連線，不跟別的共用：第二個自己登入，跟不留的時候一字不差，也不去碰第一個的。第一個關掉之後，它留下的那條
/// 給第三個用，那時第二個還開著也一樣。
/// An open window has its connection to itself: a second one signs in on its own, to the letter as with keeping turned
/// off, and leaves the first one's alone. Once the first is closed, what it left is for the third, also while the second
/// is still open.
#[test]
fn an_open_window_has_its_connection_to_itself() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.run(&["ssh", "box"], &[]);
    let alone = laptop.handed_over();
    laptop.put("stay", "");
    let open = || {
        let window = laptop.keeping(&["ssh", "box"], &[]);
        window.wait_for("signed in\r\n");
        (window, laptop.handed_over())
    };
    let leave = |mut window: Terminal| {
        window.press("\r");
        let (code, output) = window.end();
        assert_eq!(code, 0, "{output:?}");
        output
    };
    let (first, log) = open();
    assert_eq!(steps(&log), ["start", "onto"], "{log}");
    let (second, log) = open();
    assert_eq!((log, laptop.kept().len()), (alone, 1));
    leave(first);
    let (third, log) = open();
    assert_eq!(steps(&log), ["ask", "onto"], "{log}");
    let output = leave(second);
    assert!(!output.contains("just now"), "{output:?}");
    let output = leave(third);
    assert!(output.contains("(signed in just now)"), "{output:?}");
}

/// `--new` 的時候還有視窗開著：那個視窗的連線不再接新的，這一個在背景另外登入一條，兩個視窗還是各用各的。
/// `--new` with a window open: that window's connection takes no new ones, this one signs in another in the background, and each window still has its own.
#[test]
fn new_beside_an_open_window_leaves_it_its_connection() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.put("stay", "");
    let mut windows = Vec::new();
    for (args, did) in [(vec!["ssh", "box"], vec!["start", "onto"]), (vec!["ssh", "--new", "box"], vec!["stop", "start", "onto"]), (vec!["ssh", "box"], vec!["plain"])] {
        let window = laptop.keeping(&args, &[]);
        window.wait_for("signed in\r\n");
        assert_eq!(steps(&laptop.handed_over()), did, "{args:?}");
        windows.push(window);
    }
    for mut window in windows {
        window.press("\r");
        assert_eq!(window.end().0, 0);
    }
}

/// 兩個視窗同時開，還沒有留著的：一個在背景登入一條留著，另一個不等它，自己登入。/ Two windows opened together with none kept: one signs one in in the background to keep, the other does not wait for it and signs in on its own.
#[test]
fn two_windows_at_once_each_have_their_own() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.put("slow", "3");
    let windows = [laptop.keeping(&["ssh", "box"], &[]), laptop.keeping(&["ssh", "box"], &[])];
    for window in windows {
        assert_eq!(window.end().0, 0);
    }
    // 以前的方式那個在背景登入好之前就進去了（跟「開始登入」誰先寫下來不一定）。/ The one that goes the old way is in before the background sign-in is done (whether before or after that began is open).
    let log = laptop.handed_over();
    let mut did = steps(&log);
    assert_eq!((did.pop(), laptop.kept().len()), (Some("onto"), 1), "{log}");
    did.sort_unstable();
    assert_eq!(did, ["plain", "start"], "{log}");
}

/// 搶先問到的回答說的是舊的那一條：問了之後，別的 telepy 把它收掉、另外登入了一條。要再問一次，接上新的那條，不是把它也收掉。
/// The answer had ahead is about the old one: after it was asked, another telepy ended it and signed another one in. It is asked again and gone onto, not ended too.
#[test]
fn an_answer_about_a_replaced_one_is_asked_again() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    laptop.handed_over();
    laptop.put("dead-1", "");
    // Telepy 先不回答，等它問過留著的那條。/ Telepy holds its answers until the kept one has been asked.
    telepy.hold(usize::MAX);
    let window = laptop.keeping(&["ssh", "box"], &[]);
    let asked = (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        !laptop.home.path().join("dead-1").exists()
    });
    let sock = laptop.home.path().join("ssh").join(&laptop.kept()[0]);
    std::fs::remove_file(&sock).unwrap();
    std::fs::write(&sock, "").unwrap();
    telepy.hold(0);
    assert!(asked && window.end().0 == 0);
    assert_eq!(steps(&laptop.handed_over()), ["ask", "ask", "onto"]);
}

/// 背景登入不成，而有人在等它（`--new` 會等輪到自己）：只試一次，等的那個不再試。/ A background sign-in that fails while somebody waits for it (`--new` waits for its turn): it is tried once, and the one that waited does not try again.
#[test]
fn a_start_that_fails_is_not_tried_by_the_one_that_waited() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.put("slow", "3");
    laptop.put("no-start", "");
    let first = laptop.keeping(&["ssh", "box"], &[]);
    let started = (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        std::fs::read_to_string(laptop.home.path().join("log")).is_ok_and(|log| steps(&log) == ["start"])
    });
    let second = laptop.keeping(&["ssh", "--new", "box"], &[]);
    assert!(started && first.end().0 == 0 && second.end().0 == 0);
    assert_eq!(steps(&laptop.handed_over()), ["start", "plain", "plain"]);
}

/// 只有要進去打字的、用這台電腦上的登入的才留。其他的交給 ssh 的跟不留的時候一字不差，也不去問、不去開；已經有一條留著也一樣。
/// Only a shell, under the sign-in stored on this computer, keeps one. Anything else hands ssh what it does with keeping
/// turned off, to the letter, and neither asks nor starts; also when one is already kept.
#[test]
fn only_a_plain_shell_keeps_one() {
    let step_up = |path: &str| {
        let (status, mut answer) = with_device(1, 3, "pi")(path);
        if let Some(tunnel) = answer.pointer_mut("/tunnels/0") {
            tunnel["require_step_up"] = json!(true);
        }
        (status, answer)
    };
    let odd = tempfile::tempdir().unwrap();
    let (odd, deep) = (odd.path().join("50%").display().to_string(), odd.path().join("d".repeat(90)).display().to_string());
    type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);
    let cases: [Case; 12] = [
        ("a command", &["ssh", "box", "--", "uptime"], &[]),
        ("a forward", &["ssh", "-N", "-L", "1:x:1", "box"], &[]),
        ("a forward beside a shell", &["ssh", "-D", "1080", "box"], &[]),
        ("--ssh-opt", &["ssh", "--ssh-opt", "-v", "box"], &[]),
        ("--no-check", &["ssh", "--no-check", "box"], &[]),
        ("no key check, by the variable", &["ssh", "box"], &[("TELEPY_NO_KEY_CHECK", "1")]),
        ("a key named from this folder", &["ssh", "-i", "key", "box"], &[]),
        ("turned off", &["ssh", "box"], &[("TELEPY_SSH_KEEP", "0")]),
        ("a folder ssh would read as something else", &["ssh", "box"], &[("TELEPY_SSH_DIR", &odd)]),
        ("a folder too deep for a socket", &["ssh", "box"], &[("TELEPY_SSH_DIR", &deep)]),
        ("step-up", &["ssh", "box"], &[]),
        ("a key to touch", &["ssh", "box"], &[]),
    ];
    for (what, args, more) in cases {
        let telepy = Telepy::new(with_device(1, 3, "pi"));
        let laptop = Laptop::signed_in(&telepy, BROWSER);
        // 失敗的時候看得出是哪一個。/ So that a failure says which one it was.
        println!("{what}");
        // 先留一條（照平常的方式連一次），看有了留著的之後它們會不會去用。/ One is kept first (by an ordinary run), to see whether they would use it once it is there.
        let there = !more.iter().any(|(name, _)| *name == "TELEPY_SSH_DIR");
        if there {
            laptop.keeping(&["ssh", "box"], &[]).end();
            assert_eq!(laptop.kept().len(), 1, "{what}");
            laptop.handed_over();
        }
        match what {
            "step-up" => telepy.now_says(step_up),
            "a key to touch" => laptop.put("key.pub", TOUCH_KEY),
            _ => {}
        }
        // 不留的時候交給 ssh 的。/ What ssh is handed with keeping turned off.
        let mut off = more.to_vec();
        off.push(("TELEPY_SSH_KEEP", "0"));
        laptop.keeping(args, &off).end();
        let before = laptop.handed_over();
        let (code, _) = laptop.keeping(args, more).end();
        let log = laptop.handed_over();
        // 要碰一下的金鑰：有留著的就用（它登入時不必碰），沒有的話不在背景開。/ A key to touch: a kept one is used (it took no touch to sign in), and none is started in the background.
        if what == "a key to touch" {
            assert_eq!((code, steps(&log)), (0, vec!["ask", "onto"]), "{what}: {log}");
            laptop.run(&["logout"], &[]);
            let laptop = Laptop::signed_in(&telepy, BROWSER);
            laptop.put("key.pub", TOUCH_KEY);
            laptop.keeping(args, more).end();
            assert_eq!((steps(&laptop.handed_over()), laptop.kept().len()), (vec!["plain"], 0), "{what}");
            continue;
        }
        // 留著之後才改成每次都要再驗證的通道：留著的那條先被問到（那時 Telepy 還沒回答），知道之後收掉，不用它。
        // A tunnel that came to ask for verification every time after one was kept: the kept one is asked first (Telepy has not answered yet), then ended once that is known, and not used.
        if what == "step-up" {
            assert_eq!((code, steps(&log), laptop.kept().len()), (0, vec!["ask", "stop", "plain"], 0), "{what}: {log}");
            assert_eq!(log.lines().last().unwrap(), before.trim_end(), "{what}");
            continue;
        }
        assert_eq!((code, steps(&log), laptop.kept().len()), (0, vec!["plain"], usize::from(there)), "{what}: {log}");
        assert!(!log.contains(" -S ") && log == before && !before.is_empty(), "{what}: {log} / {before}");
    }
    // 這次才給的 token。/ A token given for this run.
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::new();
    let (code, _) = laptop.keeping(&["ssh", "box"], &[("TELEPY_URL", &telepy.url), ("TELEPY_TOKEN", "tpt_test")]).end();
    assert_eq!((code, steps(&laptop.handed_over()), laptop.kept().len()), (0, vec!["plain"], 0));
    // 輸入、輸出、錯誤有一個不是終端機。/ Input, output or errors that are no terminal.
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    laptop.handed_over();
    assert!(laptop.telepy(&["ssh", "box"], &[KEEP]).output().unwrap().status.success());
    assert_eq!(steps(&laptop.handed_over()), ["plain"], "no input");
    for (what, elsewhere) in [("output", "\"$0\" ssh box > \"$HOME/out\""), ("errors", "\"$0\" ssh box 2> \"$HOME/err\"")] {
        let wrapped = laptop.program("/bin/sh", &["-c", elsewhere, TELEPY], &[("TERM", "xterm-256color"), KEEP]);
        assert_eq!(Terminal::open(around(&wrapped), window(100, 24)).end().0, 0, "{what}");
        assert_eq!(steps(&laptop.handed_over()), ["plain"], "{what}");
    }
}

/// 留著的那一問跟問 Telepy 的事同時進行：Telepy 一個字都還沒答，它已經問了。
/// The question to the kept one goes out while Telepy is being asked: it is asked before Telepy has answered a thing.
#[test]
fn the_kept_one_is_asked_while_telepy_is() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    laptop.keeping(&["ssh", "box"], &[]).end();
    laptop.handed_over();
    telepy.hold(usize::MAX);
    let screen = laptop.keeping(&["ssh", "box"], &[]);
    let asked = (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        std::fs::read_to_string(laptop.home.path().join("log")).is_ok_and(|log| steps(&log) == ["ask"])
    });
    telepy.hold(0);
    assert!(asked && screen.end().0 == 0);
    assert_eq!(steps(&laptop.handed_over()), ["ask", "onto"]);
}

/// 登出、再登入：留著的都收掉，旁邊的小檔也不留。之後連的是新的一條。
/// Signing out, signing in again: every kept one is ended, and the small files beside them go too. What is connected to afterwards is a new one.
#[test]
fn signing_out_or_in_ends_what_was_kept() {
    let telepy = Telepy::new(with_device(1, 3, "pi"));
    let laptop = Laptop::signed_in(&telepy, BROWSER);
    // 鎖檔會留著（空的）：別的 telepy 可能正鎖著它。/ The lock files stay (empty): another telepy may be holding one.
    let files = |laptop: &Laptop| laptop.working_files().into_iter().filter(|name| name.starts_with("k-") && !name.ends_with(".lock")).count();
    laptop.keeping(&["ssh", "box"], &[]).end();
    assert!(laptop.kept().len() == 1 && files(&laptop) > 1, "{:?}", laptop.working_files());
    laptop.handed_over();
    laptop.run(&["logout"], &[]);
    assert_eq!((steps(&laptop.handed_over()), files(&laptop)), (vec!["stop"], 0), "{:?}", laptop.working_files());
    laptop.run(&["login", &telepy.url, "--with-token", "tpt_test"], &[]);
    laptop.keeping(&["ssh", "box"], &[]).end();
    assert_eq!((steps(&laptop.handed_over()), laptop.kept().len()), (vec!["start", "onto"], 1));
    laptop.run(&["login", &telepy.url, "--with-token", "tpt_other"], &[]);
    assert_eq!((steps(&laptop.handed_over()), files(&laptop)), (vec!["stop"], 0));
}
