//! `telepy ssh` 留著的那條連線：在背景另外開、問它還在不在與群組變了沒、請它不再接新的。規則在 `keep.rs`，為什麼這樣開在
//! `.claude/rules/cli-ssh-keep.md`。只有 Unix：Windows 的 ssh 不會共用連線。
//! The connection `telepy ssh` keeps: started apart in the background, asked whether it is still there and whether the
//! groups changed, told to take no new ones. The rules are in `keep.rs`. Unix only: Windows' ssh shares no connection.

use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime};

use super::ssh::{files_for, last_way, ssh_dir, Prepared};
use super::*;
use crate::keep::{self, Groups};

/// 留著的那條怎麼回答。/ What the kept one answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    /// 沒有留著的。/ None is kept.
    None,
    /// 有，但是連不上：不能用。/ One is, but it can't be reached: not to be used.
    Gone,
    /// 有，但是到時間還沒回答：線斷了，或裝置太慢。/ One is, but no answer came in time: a dead line, or a device too slow.
    Silent,
    Alive(Groups),
}

/// 等 `child` 結束，最多 `limit`；還沒結束就是 None。/ Wait for `child`, `limit` at most; None when it has not ended.
fn wait(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let since = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if since.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => return None,
        }
    }
}

fn beside(sock: &Path, kind: &str) -> PathBuf {
    sock.with_extension(kind)
}

/// 這個登入是誰的：哪台 Telepy、哪一次 `telepy login`。/ Whose sign-in this is: which Telepy, which `telepy login`.
fn who() -> Option<String> {
    let p = creds::load_profile()?;
    Some(format!("{}\n{}", p.server, p.client_id.or(p.username).unwrap_or_default()))
}

/// 這兩個檔說的那條連線放在哪裡。讀不到檔、路徑 ssh 不能用（太長、有 `%`）就是 None。
/// Where the connection these two files describe lives. None when a file can't be read or ssh can't have the path (too long, a `%`).
fn place(config: &Path, known_hosts: &Path) -> Option<PathBuf> {
    let (text, hosts) = (std::fs::read_to_string(config).ok()?, std::fs::read_to_string(known_hosts).ok()?);
    let sock = ssh_dir().join(keep::name(&[&config.to_string_lossy(), &text, &hosts, &who()?, crate::VERSION]));
    keep::fits(&sock).then_some(sock)
}

/// 在留著的那條上問一次：它的群組，與現在登入會拿到的。有回答就是還活著（`ssh -O check` 不行：線斷了它也說在）。這一問自己不會去
/// 連（`ProxyCommand=false`）：沒有留著的就馬上失敗。
/// One question on the kept one: its groups, and what a sign-in now would get. An answer means it is alive (`ssh -O check`
/// won't do: it says "running" on a dead line). The question never connects by itself (`ProxyCommand=false`): with none
/// kept it fails at once.
fn ask(config: &Path, sock: &Path, alias: &str, account: &str) -> Answer {
    if std::fs::symlink_metadata(sock).is_err() {
        return Answer::None;
    }
    let words = if keep::plain_account(account) { format!("id -G; id -G {account}") } else { "id -G".to_string() };
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(config).arg("-S").arg(sock).args(["-o", "ProxyCommand=false", "-o", "BatchMode=yes", "-o", "ControlMaster=no"]).arg(alias).arg(words);
    let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return Answer::Gone };
    match wait(&mut child, keep::ANSWER) {
        // 255 是 ssh 自己說連不上；其他的是裝置上那一句的結果。/ 255 is ssh itself saying it can't; anything else is how the command ended on the device.
        Some(status) if status.code() != Some(255) => {
            let mut said = String::new();
            let _ = child.stdout.take().map(|mut out| std::io::Read::read_to_string(&mut out, &mut said));
            Answer::Alive(keep::groups(&said))
        }
        Some(_) => Answer::Gone,
        // 到時間就不等了。結束這個還在等回答的程式不會傷到留著的那條與它上面的視窗（OpenSSH 10.3 上試過裝置卡住時的 KILL / INT / TERM）。
        // Not waited for any longer. Ending this one while it still waits harms neither the kept connection nor the windows on
        // it (tried on OpenSSH 10.3 with the device stalled: KILL, INT and TERM).
        None => {
            let _ = child.kill();
            let _ = child.wait();
            Answer::Silent
        }
    }
}

/// 請它不再接新的：開著的視窗繼續用到自己關掉，沒有人在用就馬上結束。永遠不用 `-O exit`，那會把開著的視窗一起切斷。
/// Tell it to take no new ones: open windows go on until they close, and with none it ends at once. Never `-O exit`,
/// which would cut the open windows too.
fn stop(sock: &Path) {
    let mut cmd = Command::new("ssh");
    cmd.args(["-F", "/dev/null", "-S"]).arg(sock).args(["-O", "stop", "telepy"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = cmd.spawn() {
        if wait(&mut child, Duration::from_secs(3)).is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    let _ = std::fs::remove_file(sock);
}

/// 在背景登入一條，留 `keep` 這麼久；回它登入時說的話（banner、警告）。自己的 session，輸入是空的，輸出到檔案：留在使用者終端機上的
/// 東西一樣都沒有。不加 `-f`：登入好了它自己退到背景、回 0；連線的位置建不成的話它不會退，等到時限就整組收掉，不留孤兒。
/// Sign one in in the background, kept for `keep`; returns what it said while signing in (a banner, warnings). A session
/// of its own, no input, output to a file: nothing of it stays on the person's terminal. No `-f`: once signed in it goes
/// to the background by itself and returns 0, and where the connection's place can't be made it never does, so at the
/// limit the whole group is ended and no orphan is left.
fn start(config: &Path, sock: &Path, alias: &str, keep: Duration) -> Option<String> {
    let _ = std::fs::remove_file(sock);
    let log = beside(sock, "log");
    let open = || OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&log);
    let (Ok(out), Ok(err)) = (open(), open()) else { return None };
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(config).arg("-M").arg("-S").arg(sock).args(["-o", &format!("ControlPersist={}", keep.as_secs()), "-o", "BatchMode=yes", "-N"]).arg(alias);
    // 它會在背景待上幾分鐘：不佔著使用者當時所在的資料夾。/ It stays in the background for minutes: not holding on to the folder the person happened to be in.
    cmd.stdin(Stdio::null()).stdout(out).stderr(err).current_dir("/");
    // SAFETY: setsid 在 fork 之後、exec 之前叫，只動這個子程序自己；它可以在那裡叫（async-signal-safe）。
    // SAFETY: setsid runs after the fork and before the exec, touches only this child, and may be called there (async-signal-safe).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    // telepy 在它登入到一半時被結束（Ctrl+C）：Linux 上它跟著結束。/ When telepy is ended while it signs in (Ctrl+C), on Linux it ends too.
    super::vpn_socks::dies_with_us(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let ended = wait(&mut child, keep::START);
    if ended.is_some_and(|status| status.success()) && std::fs::symlink_metadata(sock).is_ok() {
        return Some(std::fs::read_to_string(&log).unwrap_or_default());
    }
    if ended.is_none() {
        // SAFETY: 它是自己那一組的頭（setsid），負的編號 = 整組；編號是我們剛開的子程序，還沒被回收。
        // SAFETY: it leads a group of its own (setsid), and a negative id means the whole group; the id is the child we just started and have not reaped.
        if let Ok(pid) = i32::try_from(child.id()) {
            unsafe { libc::kill(pid.saturating_neg(), libc::SIGTERM) };
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = std::fs::remove_file(sock);
    let _ = std::fs::write(beside(sock, "no"), "");
    None
}

/// 留著的那條（或正在背景登入的那條）有開著的視窗在用嗎。一條連線同時只給一個視窗：斷了、在 Telepy 按「結束」的時候，別的視窗不會
/// 跟著斷。用它的 telepy 記下自己的編號，之後它換成 ssh，編號不變；視窗關掉，那個編號就不在了。編號後來是別的程式的也不要緊：這一次
/// 自己登入而已，而那條沒有人用，幾分鐘就沒了。
/// Whether a window is open on the kept one (or on the one being signed in in the background). A connection is for one
/// window at a time, so that when it drops, or **End** is pressed in Telepy, no other window goes with it. The telepy
/// that uses it notes its process id, which stays the same when it becomes ssh; once the window is closed there is no
/// such process. Should the id be another program's by then, this run merely signs in on its own, and the kept one,
/// used by nobody, is gone in minutes.
fn in_use(sock: &Path) -> bool {
    let noted = std::fs::read_to_string(beside(sock, "user")).ok().and_then(|id| id.trim().parse::<i32>().ok());
    let other = noted.filter(|id| *id > 0 && u32::try_from(*id).ok() != Some(std::process::id()));
    // SAFETY: 訊號 0 什麼都不送，只問這個編號在不在。/ SAFETY: signal 0 sends nothing, it only asks whether the id is there.
    other.is_some_and(|id| unsafe { libc::kill(id, 0) } == 0)
}

/// 記下是我們在用。輪到我們的時候才能叫。/ Note that we are the one using it. Only to be called in our turn.
fn take(sock: &Path) -> bool {
    let file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(beside(sock, "user"));
    file.is_ok_and(|mut file| std::io::Write::write_all(&mut file, std::process::id().to_string().as_bytes()).is_ok())
}

/// 開、問、收，一次只有一個 telepy 在做。拿不到（等太久、這裡不能鎖）就是 None。
/// Starting, asking and ending are for one telepy at a time. None when the turn can't be had (too long a wait, nothing
/// can be locked here).
fn turn(sock: &Path, within: Duration) -> Option<File> {
    turn_unless(sock, within, || false)
}

/// 同 [`turn`]，還沒輪到的時候 `never_mind` 成立就不等了。/ Like [`turn`], and no longer waited for once `never_mind` holds.
fn turn_unless(sock: &Path, within: Duration, never_mind: impl Fn() -> bool) -> Option<File> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(beside(sock, "lock")).ok()?;
    let since = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) if since.elapsed() < within && !never_mind() => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
}

fn younger_than(file: &Path, limit: Duration) -> bool {
    age(file).is_some_and(|old| old < limit)
}

/// 這個位置上現在是哪一條：收掉再開的是另一條，就算名字一樣。/ Which one is at this place now: one ended and started again is another, under the same name.
fn which(sock: &Path) -> Option<(u64, SystemTime)> {
    let made = std::fs::symlink_metadata(sock).ok()?;
    Some((std::os::unix::fs::MetadataExt::ino(&made), made.modified().ok()?))
}

fn age(file: &Path) -> Option<Duration> {
    let made = std::fs::symlink_metadata(file).and_then(|m| m.modified()).ok()?;
    Some(SystemTime::now().duration_since(made).unwrap_or_default())
}

/// 留著的全部請它們不再接新的，旁邊的小檔也清掉：登出、換人登入、解除安裝的時候。別人的資料夾不碰。
/// Every kept one is told to take no new ones, and the small files beside them go: on signing out, signing in as
/// somebody else, uninstalling. Somebody else's folder is left alone.
pub(crate) fn stop_all() {
    let dir = ssh_dir();
    if !creds::ours(&dir) {
        return;
    }
    // 有鎖檔的也算：正在背景登入的那一條還沒有位置，等它登入好再收。/ Those with a lock file count too: one being signed in in the background has no place yet, and is ended once it has.
    let names = || std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path());
    let named = |p: &PathBuf| p.file_stem().and_then(|n| n.to_str()).is_some_and(keep::is_name);
    let mut kept: Vec<PathBuf> = names().filter(named).filter(|p| p.extension().is_none_or(|x| x == "lock")).map(|p| p.with_extension("")).collect();
    kept.sort();
    kept.dedup();
    each(&kept, |sock| {
        // 輪到我們才收：不然會收到別的 telepy 問到一半、開到一半的。拿不到（它卡住了）也照收。
        // Ended in our turn, or it would hit one another telepy is half-way through asking or starting. Without the turn (that one is stuck) it is ended all the same.
        let _mine = turn(sock, keep::START.saturating_add(Duration::from_secs(5)));
        if std::fs::symlink_metadata(sock).is_ok() {
            stop(sock);
        }
    });
    // 鎖檔留著：拿掉正被別的 telepy 鎖著的檔，下一個就會鎖到另一個新檔，兩個同時進來。
    // The lock files stay: with one removed while another telepy holds it, the next would lock a new file, and both would be in at once.
    for beside in names().filter(|p| named(p) && p.extension().is_some_and(|x| x == "log" || x == "no" || x == "slow" || x == "user")) {
        let _ = std::fs::remove_file(beside);
    }
}

/// 這樣叫的 `telepy ssh`，在問 Telepy 之前看得出來的部分。/ What can be told of a `telepy ssh` called this way before Telepy is asked.
fn asked(api: &Api, a: &SshArgs) -> keep::Asked {
    let terminals = std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && std::io::stderr().is_terminal();
    let forwards = !a.local.is_empty() || !a.remote.is_empty() || a.dynamic.is_some();
    let extra = !a.opts.ssh_opt.is_empty();
    let relative_key = a.opts.identity.as_ref().is_some_and(|key| !key.is_absolute());
    // 不檢查金鑰的兩種說法都算。/ Both ways of saying "no key check" count.
    let no_check = a.opts.no_check || std::env::var_os("TELEPY_NO_KEY_CHECK").is_some();
    keep::Asked { shell: a.command.is_empty() && !a.no_shell, terminals, forwards, extra, relative_key, no_check, stored: api.is_stored(), step_up: false, touch_key: false, ours: creds::ours(&ssh_dir()) }
}

fn keep_time() -> Option<Duration> {
    keep::keep_for(std::env::var("TELEPY_SSH_KEEP").ok().as_deref())
}

/// 搶先問的那一問：問的是哪一條，與回答。/ The question asked ahead: of which one, and its answer.
pub(super) struct Ahead {
    sock: PathBuf,
    /// 問的時候那裡是哪一條（[`which`]），與什麼時候問的。/ Which one was there when it was asked ([`which`]), and when that was.
    asked: (u64, SystemTime),
    at: Instant,
    answer: std::thread::JoinHandle<Answer>,
}

/// 上次連過這裡、設定還在：留著的那一條現在就問起來，跟問 Telepy 的事同時進行。這次的設定寫出來還是同一條的話，回答就用上了。
/// Connected to before, and the config is still there: the kept one is asked now, while Telepy is being asked. When this
/// time's config turns out to be for the same one, the answer is used.
pub(super) fn ahead(api: &Api, a: &SshArgs) -> Option<Ahead> {
    if a.new || keep_time().is_none() || !keep::may_keep(&asked(api, a)) {
        return None;
    }
    let typed = a.target.as_deref()?;
    let way = last_way(api, |w| w.typed == typed)?;
    let (config, hosts) = files_for(&api.server, way.tunnel, &way.alias, &way.account, &a.opts);
    let sock = place(&config, &hosts)?;
    let asked = which(&sock)?;
    if in_use(&sock) {
        return None;
    }
    let at = sock.clone();
    let answer = std::thread::spawn(move || ask(&config, &at, &way.alias, &way.account));
    Some(Ahead { sock, asked, at: Instant::now(), answer })
}

/// 要進去打字的 `telepy ssh`，設定都寫好了：用留著的那條，或在背景登入一條留著，回接上去的那個 ssh；不留的、留不成的、那條有別的
/// 視窗在用的回 None，照以前的方式連。那一行（正在連到哪裡）由這裡說。
/// A `telepy ssh` for a shell, its config written: the kept connection is used, or one is signed in in the background
/// and kept; returns the ssh that goes onto it. None when none is to be kept or can be, or another window is on it:
/// connect as before. The line that says where it is connecting is said here.
pub(super) fn shell(api: &Api, a: &SshArgs, p: &Prepared, ahead: Option<Ahead>) -> Option<Command> {
    let keep = keep_time()?;
    let asked = asked(api, a);
    if !keep::may_keep(&asked) {
        return None;
    }
    let sock = place(&p.file, &p.known_hosts)?;
    // 留著之後這條通道才改成每次都要再驗證：留著的那條不能再用，也不該留著。等搶先問的問完、輪到我們再收。
    // The tunnel came to ask for verification every time after one was kept: that one is no longer to be used, nor to
    // stay. It is ended once the question asked ahead is over and our turn has come.
    if p.step_up {
        let _ = ahead.map(|early| early.answer.join());
        let _mine = turn(&sock, keep::START.saturating_add(Duration::from_secs(5)));
        if std::fs::symlink_metadata(&sock).is_ok() {
            stop(&sock);
        }
        return None;
    }
    let not_again = || younger_than(&beside(&sock, "no"), keep::NOT_AGAIN);
    if not_again() {
        return None;
    }
    let onto = || {
        let mut cmd = Command::new("ssh");
        cmd.arg("-F").arg(&p.file).arg("-S").arg(&sock).arg(&p.alias);
        cmd
    };
    // 等輪到自己、等留著的那條回答的時候，那一行繼續轉；要說話之前擦掉。/ While waiting for our turn and for the kept one's answer the line goes on turning, and is wiped before anything is said.
    let busy = ui::busy(&tr!("Connecting to {to}", to = p.tunnel), ui::SPIN_AFTER);
    // `--new` 不看有沒有人在用：那條不再接新的，開著的視窗照用，我們另外登入一條。
    // `--new` does not mind it being in use: that one takes no new ones, its window goes on, and we sign in another.
    let taken = || !a.new && in_use(&sock);
    // 搶先問的那一問還沒答完也不等：接下來不會用到那條連線，它自己會結束。/ A question asked ahead is not waited for either: that connection is not used next, and the question ends by itself.
    let mine = turn_unless(&sock, keep::START.saturating_add(Duration::from_secs(5)), taken)?;
    // 等的時候，前一個可能剛試過、沒成。/ While we waited, the one before us may just have tried and failed.
    if not_again() || (std::fs::symlink_metadata(&sock).is_ok() && taken()) || !take(&sock) {
        return None;
    }
    // 結果沒有用到留著的：不算在用。/ It came to not using a kept one: not in use then.
    let on_our_own = || {
        let _ = std::fs::remove_file(beside(&sock, "user"));
        plain(a, p)
    };
    let answer = match ahead {
        _ if a.new => Answer::Gone,
        // 搶先問的要等它問完才往下走，不然它會跟接下來的事同時用那條連線。它的回答只在問的還是現在這一條、而且還新的時候算數：
        // 等輪到我們的時候，別的 telepy 可能已經把它收掉、另外登入了一條；中間要是等人回答了問題，線也可能已經斷了。
        // The one asked ahead is waited for before going on, or it would use the connection at the same time as what comes
        // next. Its answer counts only while what it asked is still the one that is there, and while it is fresh: by the
        // time our turn came another telepy may have ended that one and signed in another, and where a person answered a
        // question in between the line may be gone.
        Some(early) => match early.answer.join() {
            Ok(answer) if early.sock == sock && which(&sock) == Some(early.asked) && early.at.elapsed() < keep::FRESH => answer,
            _ => ask(&p.file, &sock, &p.alias, &p.account),
        },
        None => ask(&p.file, &sock, &p.alias, &p.account),
    };
    drop(busy);
    let silent = beside(&sock, "slow");
    match answer {
        Answer::Alive(groups) => {
            let _ = std::fs::remove_file(&silent);
            if groups == Groups::Changed {
                stop(&sock);
            } else {
                let kept = keep::Kept { seconds_ago: age(&sock).unwrap_or_default().as_secs(), groups_known: groups == Groups::Same };
                ui::still(&keep::line(&p.tunnel, &p.account, Some(kept)));
                return Some(onto());
            }
        }
        Answer::Gone => stop(&sock),
        // 第一次沒回答：多半是線斷了（電腦睡過、換了網路），重新登入一條。接連兩次：這台裝置回答得比我們等的慢，留著也用不上，
        // 每次還白等，所以這陣子照以前的方式連。
        // No answer once: most likely a dead line (the computer slept, the network changed), so a new one is signed in.
        // Twice in a row: this device answers slower than we wait, a kept one would never be used and every run would
        // wait for nothing, so for a while it is the way it always was.
        Answer::Silent => {
            stop(&sock);
            if younger_than(&silent, keep::TWICE) {
                let _ = std::fs::write(beside(&sock, "no"), "");
                let _ = std::fs::remove_file(&silent);
                ui::still(&keep::line(&p.tunnel, &p.account, None));
                return Some(on_our_own());
            }
            let _ = std::fs::write(&silent, "");
        }
        Answer::None => {}
    }
    ui::still(&keep::line(&p.tunnel, &p.account, None));
    // 要碰一下的金鑰：背景那條沒有人看得到它在等。/ A key that has to be touched: nobody would see the background one wait for it.
    let touch = keys::offered(&p.file, &p.alias, &[], &creds::home_dir()).keys.iter().any(|k| keep::touch(&k.line));
    let said = if touch { None } else { start(&p.file, &sock, &p.alias, keep) };
    let cmd = match said {
        Some(said) => {
            if !said.is_empty() {
                eout!("{said}");
            }
            onto()
        }
        // 那一行已經說了；照以前的方式連。/ The line is said already; connect as before.
        None => on_our_own(),
    };
    drop(mine);
    Some(cmd)
}

/// 以前的方式：`ssh -F <設定> <別名>`。/ As before: `ssh -F <config> <alias>`.
fn plain(a: &SshArgs, p: &Prepared) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(&p.file).args(super::ssh::forward_args(a)).args(super::ssh::extra_opts(&a.opts)).arg(&p.alias).args(&a.command);
    cmd
}
