//! 在這台電腦上直接加入：`telepy join`（新裝置）與 `telepy rejoin <通道> --here`（把一條通道在它自己的裝置上重新裝好）。
//! 發票、下載伺服器的加入腳本、把一次性 token 放進只有自己讀得到的檔案、跑腳本（需要時用 sudo），再等 Telepy 登入成功。
//! 登入與發票都是這個帳號做的，只有腳本用 sudo 跑；腳本自己決定要做什麼、缺東西時自己問，這裡不替人回答。
//!
//! `telepy join` 只加新裝置（票的 `new_only`，伺服器擋）：這個帳號的金鑰已經是一條通道時，再加一次會悄悄換掉它的服務，要做
//! 那件事得明說（`rejoin`）。`rejoin --here` 在 SSH 連線裡不做：這個 shell 可能就是經過那條通道進來的，換到一半會把自己
//! 切斷，而沒有可靠的方法分辨（通道的另一端可以是任何位址），所以請 Telepy 代跑（`--now`）。
//!
//! Join from the computer itself: `telepy join` (a new device) and `telepy rejoin <tunnel> --here` (a tunnel set up again
//! on its own device). Mints the ticket, downloads the server's join script, puts the one-time token in a file only this
//! account can read, runs the script (with sudo where it needs it), then waits for Telepy's login. Signing in and minting
//! are this account's; only the script runs under sudo. The script decides what to do and asks about anything missing;
//! nothing is answered for the person here.
//!
//! `telepy join` adds new devices only (the ticket's `new_only`, enforced by the server): when this account's key already is
//! a tunnel, joining again would quietly replace its service, and that has to be asked for by name (`rejoin`). `rejoin
//! --here` is refused inside an SSH session: this shell may have come in through that very tunnel and would be cut off half
//! way, and nothing tells that reliably (a tunnel's far end can be any address), so Telepy does it (`--now`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;

use super::*;
use crate::signals::Stop;

/// 加入腳本最大多大（現在約 120 KB）。/ The largest join script accepted (about 120 KB today).
const SCRIPT_MAX: u64 = 2 * 1024 * 1024;

/// 這台電腦與這個 shell 的情況。/ This computer and this shell.
#[derive(Debug, Clone, Default)]
pub(crate) struct Place {
    pub windows: bool,
    /// 經 SSH 進來的（Telepy 的網頁終端機也是）。/ Came in over SSH (Telepy's web terminal too).
    pub ssh: bool,
    pub root: bool,
    pub has_sudo: bool,
    pub terminal: bool,
    /// Telepy 之後登入用的帳號，跟加入腳本挑的一樣：用 sudo 進來的是原本那個人。/ The account Telepy will log in as,
    /// the one the join script picks: behind sudo, whoever ran it.
    pub account: Option<String>,
}

/// 環境變數說這是 SSH 連線嗎。不用 `oauth` 的判斷：那個在有 `BROWSER` 時會說不是。純函式。
/// Whether the environment says this is an SSH session. Not `oauth`'s check, which says no when `BROWSER` is set. Pure.
pub(crate) fn in_ssh(var: impl Fn(&str) -> Option<String>) -> bool {
    ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"].iter().any(|k| var(k).is_some_and(|v| !v.is_empty()))
}

fn this_place() -> Place {
    #[cfg(unix)]
    // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
    let root = unsafe { libc::geteuid() } == 0;
    #[cfg(not(unix))]
    let root = false;
    let on_path = |name: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let account = var("SUDO_USER").filter(|_| root).or_else(|| var("USER")).or_else(|| var("USERNAME"));
    Place { account, windows: cfg!(windows), ssh: in_ssh(|k| std::env::var(k).ok()), root, has_sudo: on_path("sudo"), terminal: keycheck::interactive() }
}

/// `sudo telepy join` 找不到登入：登入是一般帳號的，不是 root 的。/ `sudo telepy join` finds no sign-in: it belongs to the
/// person's own account, not to root.
pub(crate) fn signed_in(opened: Result<Api>) -> Result<Api> {
    let behind_sudo = this_place().root && std::env::var_os("SUDO_USER").is_some();
    opened.map_err(|e| if behind_sudo { anyhow!("{e:#}\n{}", ts!("Run it without sudo: telepy join uses your own sign-in and asks for sudo itself where it has to.")) } else { e })
}

/// 人給的選項。/ What the person asked for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub no_sudo: bool,
    pub yes: bool,
    /// 這次執行是從選單走到這裡的：「要繼續嗎？」要明確答「好」（見 [`go_ahead`]）。/ This run came here through a menu: "Continue?" needs a plain yes (see [`go_ahead`]).
    pub careful: bool,
}

/// 「要繼續嗎？」。平常 Enter 就是好（`[Y/n]`）。`careful` = 這次執行是從選單走到這裡的（通道或做法是選的，不是打的）：
/// 預設是不（`[y/N]`），要打 y 才做。選單一收起來問題就出現，連按兩下 Enter 的第二下會落在問題出現之後，丟掉先按的鍵
/// 也擋不住它；預設是「好」的話，一個手勢就重啟了通道，等於沒有確認。沒有回答（Ctrl+D）= 不做。
/// "Continue?". Normally Enter is a yes (`[Y/n]`). `careful` = this run came here through a menu (the tunnel or the way
/// was picked, not typed): the default is no (`[y/N]`), and only a y goes ahead. The question follows the menu at
/// once, so the second Enter of a double one lands after it appeared, where throwing away what was typed ahead no
/// longer catches it; with yes as the default one gesture would restart the tunnel, which is no confirmation at all.
/// No answer (Ctrl+D) = no.
pub(crate) fn go_ahead(careful: bool) -> bool {
    if careful {
        matches!(uninstall_cmd::ask(ts!("Continue? [y/N] ")).as_deref(), Some("y" | "yes"))
    } else {
        matches!(uninstall_cmd::ask(ts!("Continue? [Y/n] ")).as_deref(), Some("" | "y" | "yes"))
    }
}

/// 開始之前就知道不行的（什麼都還沒做）。純函式。/ What is known to be wrong before anything is done. Pure.
pub(crate) fn refused_here(p: &Place, no_sudo: bool, rejoin: Option<(&str, &str)>) -> Option<String> {
    // 重新設定的那一條：叫什麼、指令裡怎麼寫（名稱指令不收時是 id）。/ The tunnel set up again: what it is called, and
    // how a command writes it (its id where the command does not take the name).
    if let Some((called, written)) = rejoin.filter(|_| p.ssh) {
        return Some(tr!("This shell came in over SSH, maybe through '{called}' itself: setting it up again from here could cut you off half way.\nHave Telepy do it instead: telepy rejoin {written} --now. Or run this at the computer itself."));
    }
    if p.windows && no_sudo {
        return Some(ts!("Windows has no sudo: the window decides. In PowerShell opened with \"Run as administrator\" the tunnel starts with the computer, in a normal one when you sign in.").to_string());
    }
    // 重新加入要不要 sudo 得看它現在是哪種服務，發票之後才知道。/ Whether a rejoin needs sudo depends on the service it has
    // now, known once the ticket is made.
    if rejoin.is_none() && !p.windows && !p.root && !no_sudo && !p.has_sudo {
        return Some(ts!("This account is not root and there is no sudo here. Run it as root, or add --no-sudo for a tunnel that runs as a service of this account.").to_string());
    }
    None
}

/// 動手前說清楚會做什麼。純函式。/ What is about to happen, said before anything does. Pure.
pub(crate) fn plan_text(p: &Place, no_sudo: bool, server: &str, who: Option<&str>, name: Option<&str>, rejoin: Option<&str>) -> String {
    let server = who.map(|w| tr!("{server} (signed in as {w})")).unwrap_or_else(|| server.to_string());
    // 服務是一段名詞，兩句都放得進去。/ The service is a noun phrase that fits both sentences.
    let service = match (p.windows, p.root || !no_sudo) {
        (true, _) => ts!("a task that starts with the computer (an administrator is asked for permission) or, for a standard account, when it signs in"),
        (false, true) if rejoin.is_some() => ts!("the kind of service it has now (sudo may ask for your password)"),
        (false, true) if p.root => ts!("a system service that starts with the computer"),
        (false, true) => ts!("a system service that starts with the computer (sudo may ask for your password)"),
        (false, false) => ts!("a service of this account, which may stop when it signs out"),
    };
    match (rejoin, name, p.account.as_deref()) {
        (Some(t), _, _) => tr!("This sets '{t}' up again on this computer, against {server}: its service is replaced, so the tunnel restarts. It keeps running as {service}."),
        (None, Some(n), Some(a)) => tr!("This adds this computer to Telepy at {server} as '{n}'. It gets its own tunnel key and {service}, and Telepy can then log in to it over SSH as {a}."),
        (None, Some(n), None) => tr!("This adds this computer to Telepy at {server} as '{n}'. It gets its own tunnel key and {service}, and Telepy can then log in to it over SSH."),
        (None, None, Some(a)) => tr!("This adds this computer to Telepy at {server}. It gets its own tunnel key and {service}, and Telepy can then log in to it over SSH as {a}."),
        (None, None, None) => tr!("This adds this computer to Telepy at {server}. It gets its own tunnel key and {service}, and Telepy can then log in to it over SSH."),
    }
}

/// 跑腳本的指令。token 只以檔案的路徑出現。純函式。/ The command that runs the script; the token appears only as a
/// file's path. Pure.
pub(crate) fn installer(p: &Place, sudo: bool, script: &Path, token: &Path, transport: &str) -> Vec<String> {
    let path = |x: &Path| x.to_string_lossy().into_owned();
    if p.windows {
        return ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &path(script), "-TokenFile", &path(token)].map(String::from).to_vec();
    }
    let mut argv: Vec<String> = Vec::new();
    if sudo && !p.root {
        argv.push("sudo".into());
        // 沒有終端機就不要等密碼。/ Without a terminal, don't wait for a password.
        if !p.terminal {
            argv.push("-n".into());
        }
    }
    let way = match transport {
        "websocket" => "--via-web",
        "ssh" => "--via-ssh",
        _ => "--auto",
    };
    argv.extend(["sh", &path(script), "--token-file", &path(token), way].map(String::from));
    argv
}

/// 下載伺服器的加入腳本：只跟設定好的那台伺服器要、不跟著轉址、大小有上限；太舊、不會從檔案讀 token 的不用。
/// Download the server's join script: from the configured server only, following no redirect, with a size limit; one too
/// old to read its token from a file is not used.
fn fetch_script(server: &str, windows: bool) -> Result<String> {
    use std::io::Read;
    let (name, knows) = if windows { ("install.ps1", "TokenFile") } else { ("install.sh", "--token-file") };
    let http = reqwest::blocking::Client::builder().user_agent(api::user_agent()).connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(60)).redirect(reqwest::redirect::Policy::none()).build()?;
    let url = format!("{server}/api/join/{name}");
    let r = http.get(&url).send().map_err(crate::unreached::unreached(server))?;
    if !r.status().is_success() {
        bail!(tr!("Telepy did not hand out its join script ({url}: HTTP {}).", r.status().as_u16()));
    }
    let mut text = String::new();
    r.take(SCRIPT_MAX.saturating_add(1)).read_to_string(&mut text).context(ts!("reading the join script"))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > SCRIPT_MAX {
        bail!(tr!("The join script from {url} is far larger than it should be, so it was not run."));
    }
    // 網站是 HTTPS，腳本卻要把 token 送到 HTTP：設定錯了，不跑。/ An HTTPS server whose script would send the token over
    // HTTP is set up wrong: not run.
    if server.starts_with("https://") && (text.contains("TELEPY_URL='http://") || text.contains("TelepyUrl = 'http://")) {
        bail!(tr!("{server} hands out a join script that would talk to Telepy without encryption (its public address is set to http://). Nothing was run; an admin can fix it with PUBLIC_URL."));
    }
    if !text.contains(knows) {
        bail!(ts!("This Telepy server is older than telepy join on the computer itself. Update the server, or use --print and run the command it prints."));
    }
    Ok(text)
}

fn script_name(p: &Place) -> &'static str {
    if p.windows {
        "install.ps1"
    } else {
        "install.sh"
    }
}

/// 放腳本與 token 的暫存資料夾：只有這個帳號進得去，離開時刪掉。/ The folder for the script and the token: only this
/// account can enter it, and it goes away in the end.
struct Staging(PathBuf);

impl Staging {
    fn new() -> Result<Staging> {
        use rand::RngCore;
        let mut r = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut r);
        let dir = std::env::temp_dir().join(format!("telepy-join-{}", r.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        #[cfg(unix)]
        let made = {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&dir)
        };
        // Windows：使用者自己的暫存資料夾本來就只有他（與管理員）進得去。/ Windows: a person's own temp folder is
        // closed to everyone but them (and administrators) already.
        #[cfg(not(unix))]
        let made = std::fs::create_dir(&dir);
        made.with_context(|| tr!("making the folder {}", dir.display()))?;
        Ok(Staging(dir))
    }

    fn file(&self, name: &str, text: &str) -> Result<PathBuf> {
        use std::io::Write;
        let path = self.0.join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&path).and_then(|mut f| f.write_all(text.as_bytes())).with_context(|| tr!("writing {}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 從發票起，要它停下來的訊號不直接結束這個程式：等腳本停下來，這裡再收拾（刪檔、取消票）。
/// From the mint on, a signal to stop does not end this program at once: once the script stopped, the cleanup happens
/// here (files removed, ticket cancelled).
#[derive(Clone, Default)]
struct Held {
    /// 收到過任何一種。/ Any of them came.
    stopped: Arc<AtomicBool>,
    /// 腳本可能沒收到的那個訊號，還沒轉給它（0 = 沒有）。/ The signal the script may not have got, not passed on yet (0 = none).
    pass_on: Arc<AtomicI32>,
}

impl Held {
    fn watch() -> Held {
        let held = Held::default();
        let seen = held.clone();
        crate::signals::watch(move |stop| {
            // 照原樣轉：登記之後腳本不理 HUP（會把安裝做完），但 TERM 會停。/ Passed on as it is: once registered the script
            // ignores HUP (it finishes the install) but stops on TERM.
            match stop {
                Stop::CtrlC => {}
                Stop::Closed => seen.pass_on.store(1, Ordering::SeqCst),
                Stop::Asked => seen.pass_on.store(15, Ordering::SeqCst),
            }
            seen.stopped.store(true, Ordering::SeqCst);
        });
        held
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// 問一句；等回答時被要求停下來就是 None（讀鍵盤的那條執行緒留著，程式馬上就結束了）。
    /// Ask; None when told to stop while waiting for the answer (the thread reading the keyboard is left behind, the
    /// program is about to end).
    fn ask(&self, question: &'static str) -> Option<String> {
        let (tell, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tell.send(uninstall_cmd::ask(question));
        });
        loop {
            match answer.recv_timeout(LOOK_AGAIN) {
                Ok(a) => return a,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !self.stopped() => {}
                Err(_) => return None,
            }
        }
    }

    /// 等腳本結束。Ctrl+C 它自己也收得到；`kill` 只有我們收到，關掉終端機也可能只有我們（`ssh -t 主機 telepy join`，沒有 shell
    /// 替它轉），所以轉給它。sudo 不收一般帳號的訊號，那就等它做完。
    /// Wait for the script to end. Ctrl+C reaches it too; a `kill` reached only us, and so may a closed terminal (`ssh -t
    /// host telepy join`: no shell passes it on), so it is told. sudo takes no signal from a plain account: then the
    /// script is waited for.
    fn wait(&self, child: &mut std::process::Child) -> std::io::Result<std::process::ExitStatus> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            #[cfg(unix)]
            if let signal @ 1.. = self.pass_on.swap(0, Ordering::SeqCst) {
                if let Ok(pid) = libc::pid_t::try_from(child.id()) {
                    // SAFETY: 送訊號給我們自己啟動、還沒收回的子程序。/ A signal to a child we started and have not reaped.
                    unsafe { libc::kill(pid, signal) };
                }
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    }
}

/// 等的時候多久看一次。/ How often to look while waiting.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// 腳本沒做完時，票現在怎樣、該怎麼辦。純函式。/ The script did not finish: where the ticket is and what to do. Pure.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum After {
    /// 還沒用：取消它。/ Still unused: cancel it.
    Cancel,
    /// 伺服器正在登記，結果還沒定（成功 = 有通道，被拒 = 回到還沒用）。/ Being registered right now: it either gets a
    /// tunnel or goes back to unused.
    Wait,
    /// 已經通過了（腳本最後才出錯）。/ Verified all the same (the script stumbled at the very end).
    Joined,
    /// 裝置已經用了它：Telepy 還會繼續看。/ The device used it: Telepy goes on checking.
    Follow,
    Failed,
}

pub(crate) fn after_a_stop(phase: &str, has_tunnel: bool) -> After {
    match phase {
        "waiting" => After::Cancel,
        "registered" if !has_tunnel => After::Wait,
        "verified" => After::Joined,
        "failed" => After::Failed,
        _ => After::Follow,
    }
}

/// 沒做完的加入收拾之後。/ A join that did not finish, tidied up.
enum Left {
    /// 其實加入成功了。/ It joined after all.
    Joined,
    /// 裝置已經登記，還在驗證。/ The device registered; the check goes on.
    Checking,
    /// 沒加入：給人的一句話。/ It did not join: a sentence for the person.
    Out(String),
}

fn tidy(api: &Api, id: &str) -> Left {
    // 登記到一半的票會離開「等待中」又可能回來：等它定下來，才不會留一張還能用的票。/ A ticket being registered leaves
    // "waiting" and may come back: wait for it to settle, or a usable ticket would stay behind.
    for _ in 0..20 {
        let Ok(Look::Ticket(t)) = look_up(api, id) else { break };
        match after_a_stop(s(&t, "phase"), t.at("tunnel_id").as_i64().is_some()) {
            After::Joined => return Left::Joined,
            After::Failed => return Left::Out(step(&t).1),
            After::Follow => return Left::Checking,
            After::Cancel if api.json_timeout(Method::DELETE, &format!("/api/reverse/join/{id}"), None, Some(LOOK_TIMEOUT)).is_ok() => return Left::Out(ts!("Nothing was set up, and the join command was cancelled.").to_string()),
            After::Cancel | After::Wait => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    Left::Out(tr!("Whether the join command was used can't be told right now: telepy join status {id}"))
}

/// 在這台電腦上加入。`rejoin` = 重新加入的通道 (id, 名稱)。/ Join on this computer; `rejoin` = the tunnel to set up again.
pub(crate) fn run_here(api: &Api, name: Option<&str>, via: &str, asked: Asked, rejoin: Option<(i64, &str, &str)>) -> Result<i32> {
    let Asked { no_sudo, yes, .. } = asked;
    let place = this_place();
    // 重新設定的那一條：id、訊息裡叫它什麼、指令裡怎麼寫它。/ The tunnel set up again: its id, what messages call it, how
    // a command writes it.
    let tunnel = rejoin.map(|(_, called, _)| called);
    if let Some(why) = refused_here(&place, no_sudo, rejoin.map(|(_, called, written)| (called, written))) {
        print_error(&anyhow!("{why}"));
        return Ok(2);
    }
    // 用誰的 Telepy 帳號（root 自己也可能登入過）；問不到就不說。/ Whose Telepy account (root may have a sign-in of its
    // own); left out when it can't be asked.
    let me = ui::wait(ts!("Checking the sign-in"), || api.get_quick("/api/auth/user/profile", LOOK_TIMEOUT)).ok();
    let who = me.as_ref().map(|m| s(m, "username")).filter(|u| !u.is_empty());
    ui::say(ui::Mark::Off, &plan_text(&place, no_sudo, &api.server, who, name, tunnel));
    if !yes {
        if !place.terminal {
            print_error(&anyhow!(ts!("There is no terminal to ask on. Add --yes to go ahead, or --print for the command to run yourself.")));
            return Ok(2);
        }
        if !go_ahead(asked.careful) {
            ui::say(ui::Mark::Off, ts!("Nothing was changed."));
            return Ok(1);
        }
    }
    let script = ui::wait(ts!("Getting the join script"), || fetch_script(&api.server, place.windows))?;
    let staging = Staging::new()?;
    staging.file(script_name(&place), &script)?;

    let held = Held::watch();
    let t = match rejoin {
        Some((id, ..)) => ui::wait(ts!("Making the rejoin command"), || api.json(Method::POST, &format!("/api/reverse/server/{id}/rejoin"), None)),
        None => {
            let mut body = json!({ "transport": api_transport(via), "new_only": true });
            if let Some(n) = name {
                body.put("name", json!(n));
            }
            ui::wait(ts!("Making the join command"), || api.json(Method::POST, "/api/reverse/join", Some(&body)))
        }
    }
    .map_err(|e| explained(e, api))?;
    let id = ticket_id(s(&t, "id"))?.to_string();
    // 發票的時候就要停了：不要再啟動。/ Told to stop while the ticket was made: don't start any more.
    let ended = if held.stopped() { Ok(Ended::stopped()) } else { start(api, &place, &t, asked, rejoin.is_some(), &staging, &held) };
    drop(staging);
    // 新的 sudo 讓指令在自己的終端機裡跑，Ctrl+C 只有腳本收到：看它的結束碼。/ Newer sudo runs the command on a terminal
    // of its own and only the script gets the Ctrl+C: its exit code tells.
    let interrupted = held.stopped() || matches!(ended, Ok(Ended { interrupted: true, .. }));
    match ended {
        Ok(Ended { code: Some(0), .. }) if !interrupted => return wait_for(api, &id, Some(t), JoinedOn::ThisComputer),
        Ok(_) => {}
        // 腳本根本沒跑起來。/ The script never ran.
        Err(e) => {
            return Err(match tidy(api, &id) {
                Left::Out(left) => anyhow!("{e:#}\n{left}"),
                _ => e,
            });
        }
    }
    let left = tidy(api, &id);
    // 收拾的時候才被要求停下也算。/ Told to stop during the cleanup counts too.
    if interrupted || held.stopped() {
        let what = match left {
            Left::Joined => ts!("The join had just finished, though: Telepy can log in to this computer.").to_string(),
            Left::Checking => tr!("The device had registered already; see how it ends with: telepy join wait {id}"),
            Left::Out(what) => what,
        };
        ui::say(ui::Mark::Off, &tr!("Stopped. {what}"));
        return Ok(130);
    }
    match left {
        // 腳本等不下去了，但驗證要有人繼續查才會往前。/ The script gave up waiting, but the check only moves on while
        // someone keeps asking.
        Left::Joined | Left::Checking => wait_for(api, &id, Some(t), JoinedOn::ThisComputer),
        Left::Out(what) => Err(anyhow!(tr!("The join script stopped; its reason is above. {what}"))),
    }
}

/// 腳本怎麼結束的。/ How the script ended.
struct Ended {
    code: Option<i32>,
    /// 被人停的（Ctrl+C、關掉終端機、`kill`）：腳本回 128 + 訊號，或 sudo 自己被那個訊號結束。/ Stopped by someone (Ctrl+C,
    /// a closed terminal, `kill`): the script says 128 + the signal, or sudo itself ended by it.
    interrupted: bool,
}

impl Ended {
    fn stopped() -> Ended {
        Ended { code: Some(130), interrupted: true }
    }
}

/// 結束碼說它是被人停的嗎（128 + HUP / INT / TERM）。/ Whether an exit code says someone stopped it.
fn says_stopped(code: Option<i32>) -> bool {
    matches!(code, Some(129 | 130 | 143))
}

/// 發好的票 → 跑腳本。/ A minted ticket → run the script.
fn start(api: &Api, place: &Place, t: &Value, asked: Asked, rejoin: bool, staging: &Staging, held: &Held) -> Result<Ended> {
    let Asked { no_sudo, yes, .. } = asked;
    // 票上沒有 `new_only` = 舊伺服器：它擋不住換掉既有的通道，它的腳本也可能把 token 放上 wget 的指令列。
    // No `new_only` on the ticket = an older server: it can't keep an existing tunnel from being replaced, and its script
    // may still put the token on wget's command line.
    if t.at("new_only").as_bool() != Some(!rejoin) {
        bail!(tr!("This Telepy server ({}) is older than telepy join on the computer itself. Update the server, or use --print and run the command it prints.", api.server));
    }
    // 先看它是不是容器：`--no-sudo` 會讓 `choose` 略過這件事。/ Whether it is a container comes first: `--no-sudo` makes
    // `choose` skip that.
    if matches!(t.at("service").as_str(), Some("docker" | "compose")) {
        bail!(ts!("This tunnel runs in a container. Use --print and run the command it prints."));
    }
    // 這裡跑的是 CLI 自己抓來的腳本：OpenWrt 那一種只差在「貼上的指令怎麼下載」，要不要 sudo 照樣只看層級。
    // What runs here is the script the CLI fetched itself: the OpenWrt kind only differs in how a pasted command is
    // downloaded, so whether sudo is needed still follows the level alone.
    let kind = t.at("service").as_str().filter(|kind| *kind != "openwrt");
    let (flavour, _) = choose(no_sudo.then_some(Flavour::NoSudo), t.at("level").as_str(), kind, rejoin);
    let sudo = flavour == Flavour::Sudo;
    // 不知道它現在是哪種服務：猜成系統服務會把這個帳號的服務換掉，所以問。/ What kind of service it has isn't known:
    // guessing "system" would replace a service of this account, so ask.
    if rejoin && sudo && !place.windows && !place.root && t.at("level").as_str().is_none() {
        let why = ts!("Telepy hasn't seen yet how this tunnel runs on this computer. With sudo it becomes a system service; --no-sudo keeps it a service of this account.");
        if yes || !place.terminal {
            bail!("{why}\n{}", ts!("Add --no-sudo for that, or leave --yes out and answer here."));
        }
        ui::say(ui::Mark::Warn, why);
        let answer = held.ask(ts!("Go on with sudo? [Y/n] "));
        if held.stopped() {
            return Ok(Ended::stopped());
        }
        if !matches!(answer.as_deref(), Some("" | "y" | "yes")) {
            bail!(ts!("Not set up again, as you said."));
        }
    }
    if sudo && !place.windows && !place.root && !place.has_sudo {
        bail!(ts!("This tunnel runs as a system service, which only root can replace, and there is no sudo here. Run it as root."));
    }
    let secret = t.at("token").as_str().filter(|x| !x.is_empty()).ok_or_else(|| anyhow!(ts!("Telepy's answer has no token for the join; update the server or telepy (`telepy update`).")))?;
    let token = staging.file("token", secret)?;
    let argv = installer(place, sudo, &staging.0.join(script_name(place)), &token, s(t, "transport"));
    let (program, args) = argv.split_first().ok_or_else(|| anyhow!("nothing to run"))?;
    let status = std::process::Command::new(program).args(args).env_remove("TELEPY_TOKEN").env_remove("TELEPY_TOKEN_FILE").spawn().and_then(|mut c| held.wait(&mut c)).with_context(|| tr!("starting {program}"))?;
    #[cfg(unix)]
    let by_signal = std::os::unix::process::ExitStatusExt::signal(&status).is_some_and(|n| [libc::SIGHUP, libc::SIGINT, libc::SIGTERM].contains(&n));
    #[cfg(not(unix))]
    let by_signal = false;
    Ok(Ended { code: status.code(), interrupted: by_signal || says_stopped(status.code()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Place {
        Place { windows: false, ssh: false, root: false, has_sudo: true, terminal: true, account: Some("pi".into()) }
    }

    #[test]
    fn a_shell_over_ssh_is_told_by_its_variables() {
        for (set, want) in [(vec![], false), (vec![("SSH_CONNECTION", "1.2.3.4 5 6.7.8.9 22")], true), (vec![("SSH_TTY", "/dev/pts/1")], true), (vec![("SSH_CLIENT", "")], false), (vec![("SSH_CLIENT", "x"), ("BROWSER", "code")], true)] {
            let var = |k: &str| set.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
            assert_eq!(in_ssh(var), want, "{set:?}");
        }
    }

    #[test]
    fn what_cannot_work_is_said_before_anything_is_done() {
        let cases: Vec<(&str, Place, bool, Option<(&str, &str)>, Option<&str>)> = vec![
            ("a plain account with sudo", place(), false, None, None),
            ("a new device over SSH: the server guards it", Place { ssh: true, ..place() }, false, None, None),
            ("a rejoin over SSH", Place { ssh: true, ..place() }, false, Some(("nas", "nas")), Some("telepy rejoin nas --now")),
            ("a rejoin over SSH is called by its name", Place { ssh: true, ..place() }, false, Some(("42", "7")), Some("through '42' itself")),
            ("a rejoin over SSH is written as its command takes it", Place { ssh: true, ..place() }, false, Some(("42", "7")), Some("telepy rejoin 7 --now")),
            ("a rejoin at the computer", place(), false, Some(("nas", "nas")), None),
            ("no sudo here", Place { has_sudo: false, ..place() }, false, None, Some("--no-sudo")),
            ("no sudo here, a rejoin may not need it", Place { has_sudo: false, ..place() }, false, Some(("nas", "nas")), None),
            ("no sudo here, none asked for", Place { has_sudo: false, ..place() }, true, None, None),
            ("root needs none", Place { has_sudo: false, root: true, ..place() }, false, None, None),
            ("Windows without sudo", Place { windows: true, has_sudo: false, ..place() }, false, None, None),
            ("--no-sudo on Windows", Place { windows: true, ..place() }, true, None, Some("Run as administrator")),
        ];
        for (what, p, no_sudo, rejoin, want) in cases {
            let got = refused_here(&p, no_sudo, rejoin);
            assert_eq!(got.is_some(), want.is_some(), "{what}: {got:?}");
            assert!(want.is_none_or(|w| got.as_deref().is_some_and(|g| g.contains(w))), "{what}: {got:?}");
        }
    }

    #[test]
    fn the_command_names_the_token_file_never_the_token() {
        let (script, token) = (Path::new("/tmp/j/install.sh"), Path::new("/tmp/j/token"));
        let cases: Vec<(&str, Place, bool, &str, &str)> = vec![
            ("sudo asks on the terminal", place(), true, "auto", "sudo sh /tmp/j/install.sh --token-file /tmp/j/token --auto"),
            ("no terminal: sudo must not ask", Place { terminal: false, ..place() }, true, "websocket", "sudo -n sh /tmp/j/install.sh --token-file /tmp/j/token --via-web"),
            ("root", Place { root: true, ..place() }, true, "ssh", "sh /tmp/j/install.sh --token-file /tmp/j/token --via-ssh"),
            ("without sudo", place(), false, "auto", "sh /tmp/j/install.sh --token-file /tmp/j/token --auto"),
            ("Windows", Place { windows: true, ..place() }, true, "auto", "powershell.exe -NoProfile -ExecutionPolicy Bypass -File /tmp/j/install.sh -TokenFile /tmp/j/token"),
        ];
        for (what, p, sudo, transport, want) in cases {
            assert_eq!(installer(&p, sudo, script, token, transport).join(" "), want, "{what}");
        }
    }

    #[test]
    fn the_plan_says_what_kind_of_service_it_will_be() {
        let url = "https://t.example";
        for (what, p, no_sudo, name, rejoin, want) in [
            ("new", place(), false, Some("nas"), None, "at https://t.example (signed in as alice) as 'nas'. It gets its own tunnel key and a system service that starts with the computer (sudo may"),
            ("no sudo", place(), true, None, None, "a service of this account, which may stop"),
            ("root says no sudo", Place { root: true, ..place() }, true, None, None, "a system service that starts with the computer, and"),
            ("the account is named", place(), false, None, None, "log in to it over SSH as pi."),
            ("rejoin", place(), false, None, Some("nas"), "sets 'nas' up again"),
            ("Windows", Place { windows: true, ..place() }, false, None, None, "an administrator is asked for permission"),
        ] {
            let text = plan_text(&p, no_sudo, url, Some("alice"), name, rejoin);
            assert!(text.contains(want), "{what}: {text}");
        }
    }

    #[test]
    fn a_stopped_script_leaves_no_usable_ticket_behind() {
        for (phase, tunnel, want) in [("waiting", false, After::Cancel), ("registered", false, After::Wait), ("registered", true, After::Follow), ("connected", true, After::Follow), ("verified", true, After::Joined), ("failed", false, After::Failed)] {
            assert_eq!(after_a_stop(phase, tunnel), want, "{phase} {tunnel}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_staged_files_are_private_and_go_away() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let st = Staging::new().unwrap();
        let (dir, f) = (st.0.clone(), st.file("token", "tpj_x").unwrap());
        assert_eq!((mode(&dir), mode(&f)), (0o700, 0o600));
        assert!(st.file("token", "again").is_err(), "never over an existing file");
        drop(st);
        assert!(!dir.exists());
    }
}
