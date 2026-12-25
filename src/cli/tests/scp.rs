//! `telepy scp` 自己傳檔（`src/xfer/`）：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy 伺服器與一個替身 `ssh`
//! （放在 PATH 最前面，「登入」之後就跑系統的 `sftp-server`）。同一件事再叫系統的 `scp` 做一次，兩邊的檔案樹要一樣。
//! `telepy scp` copying by itself (`src/xfer/`): the built `telepy` in a real pseudo-terminal, against a fake Telepy
//! server and a stand-in `ssh` (first on PATH; once "signed in" it runs the system's `sftp-server`). The system's `scp`
//! does the same thing again, and both must leave the same files.
#![cfg(unix)]

use std::fs::File;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod rig;
use rig::*;

fn set_up() -> Rig {
    Rig::of("scp")
}

/// 兩邊都有的一套東西：各種權限、連結、死掉的連結、管線、有空白與括號的名稱。/ The same set of things on both sides: permissions of all kinds, links, a dead one, a pipe, a name with a blank and brackets.
fn furnish(top: &Path) {
    let w = |p: &str, text: &str, m: u32| {
        let p = top.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        mode(&p, m);
    };
    w("a.txt", "a", 0o664);
    w("b.sh", "bb", 0o775);
    w("private", "p", 0o600);
    w("readonly", "r", 0o444);
    w("sp ace[1].txt", "s", 0o644);
    w(".hid.txt", "h", 0o644);
    w("one/x", "from one", 0o644);
    w("two/x", "from two, longer", 0o600);
    w("tree/a.txt", "tree a", 0o664);
    w("tree/資料/深/b", "deep", 0o644);
    w("tree/sub/c.sh", "c", 0o755);
    w("tree/shut/r", "r", 0o444);
    w("dir/tree/a.txt", "what was there before", 0o600);
    w("dir/tree/mine", "stays", 0o640);
    // 名稱是別人取的：控制碼不能原樣印出來。/ Names are other people's: control codes in them must not be printed as they are.
    w("tree/\u{1b}]0;owned\u{7}", "esc", 0o644);
    w("tree/new\nline", "nl", 0o644);
    w("shut/x", "shut", 0o644);
    std::fs::create_dir(top.join("tree/empty")).unwrap();
    for (to, link) in [("a.txt", "tree/link"), ("sub", "tree/linkdir"), ("nowhere", "tree/dead"), ("nowhere", "tree/\u{1b}]0;owned\u{7}too"), ("a.txt", "to-a"), ("nowhere", "dangling"), ("dir", "to-dir")] {
        symlink(to, top.join(link)).unwrap();
    }
    let pipe = std::ffi::CString::new(top.join("tree/pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
    for (d, m) in [("tree/sub", 0o775), ("tree/shut", 0o555), ("tree/empty", 0o777), ("dir/tree", 0o700), ("shut", 0o555)] {
        mode(&top.join(d), m);
    }
}

/// 讓暫存資料夾刪得掉。/ So the temporary folder can be removed.
fn open_up(top: &Path) {
    let _ = Command::new("chmod").args(["-R", "u+rwx"]).arg(top).stderr(Stdio::null()).status();
}

/// 每一種寫法各做兩次，一次是系統的 `scp`、一次是 `telepy scp`：之後兩台電腦上的東西（名稱、內容、權限）與結束碼都要一樣。
/// Every way of writing it is done twice, by the system's `scp` and by `telepy scp`: what is then on both computers (names, content, permissions) and the exit code have to be the same.
#[test]
fn it_leaves_what_scp_leaves() {
    let cases: &[&[&str]] = &[
        // 上傳。/ Uploads.
        &["a.txt", "box:"],
        &["a.txt", "box:~"],
        &["b.sh", "box:new"],
        &["readonly", "box:~/new"],
        &["private", "box:dir"],
        &["a.txt", "box:to-dir"],
        &["b.sh", "box:to-a"],
        &["b.sh", "box:dangling"],
        &["b.sh", "box:private"],
        &["b.sh", "box:readonly"],
        &["b.sh", "box:shut/x"],
        &["b.sh", "box:shut/new"],
        &["-r", "tree", "box:shut"],
        &["a.txt", "box:nope/"],
        &["a.txt", "box:nope/x"],
        &["a.txt", "b.sh", "sp ace[1].txt", "box:dir"],
        &["one/x", "two/x", "box:dir"],
        &["tree", "box:new"],
        &["tree", "a.txt", "box:dir"],
        &["-r", "tree", "box:new"],
        // 唯一不一樣的：`scp` 上傳時不肯建立寫成 `new/` 的資料夾（下載時肯），我們兩邊都建立。
        // The one that differs: uploading, `scp` won't make a folder written as `new/` (downloading, it will); we make it both ways.
        // &["-r", "tree", "box:new/"],
        &["-r", "tree", "box:dir"],
        &["-r", "tree/", "box:dir"],
        &["-r", "tree/.", "box:dir"],
        &["-r", "one", "two", "a.txt", "box:dir"],
        &["-r", "one/.", "two/.", "box:dir"],
        &["-r", "one", "box:a.txt"],
        // 下載。/ Downloads.
        &["box:a.txt", "."],
        &["box:~/b.sh", "new"],
        &["box:readonly", "new"],
        &["box:private", "dir"],
        &["box:b.sh", "to-a"],
        &["box:b.sh", "dangling"],
        &["box:b.sh", "private"],
        &["box:b.sh", "readonly"],
        &["box:b.sh", "shut/x"],
        &["box:b.sh", "shut/new"],
        &["-r", "box:tree", "shut"],
        &["box:a.txt", "nope/x"],
        &["box:nothing", "new"],
        &["box:*.txt", "dir"],
        &["box:.h*", "dir"],
        &["box:[ab]*", "dir"],
        &["box:t*/s*/c.sh", "dir"],
        &["box:sp ace\\[1\\].txt", "dir"],
        &["box:sp ace[1].txt", "dir"],
        &["box:none*", "dir"],
        &["box:one/x", "box:two/x", "dir"],
        &["box:tree", "new"],
        &["-r", "box:tree", "new"],
        &["-r", "box:tree", "new/"],
        &["-r", "box:tree", "dir"],
        &["-r", "box:tree/", "dir"],
        &["-r", "box:tree/.", "dir"],
        &["-r", "box:one", "box:two", "dir"],
        &["-r", "box:one", "a.txt"],
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(args) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (theirs, ours) = (set_up(), set_up());
                    for rig in [&theirs, &ours] {
                        furnish(&rig.at("here"));
                        furnish(&rig.at("dev"));
                    }
                    let scp = theirs.scp(args);
                    let (code, said) = ours.telepy(args, &[]).end();
                    let no_links = String::from_utf8_lossy(&scp.stderr).lines().any(|l| l.contains("linkdir") && l.contains("not a regular file"));
                    let mut bad = Vec::new();
                    // 連線之前就停的，`scp` 是 255；我們的 255 只留給連線。/ Where it stops before connecting `scp` says 255; ours is kept for the connection.
                    if code != scp.status.code().map_or(-1, |c| if c == 255 { 1 } else { c }) {
                        bad.push(format!("exit {code}, scp {:?}", scp.status.code()));
                    }
                    if said.contains("]0;owned\u{7}") {
                        bad.push("a control code out of a name was printed".into());
                    }
                    for side in ["here", "dev"] {
                        let (want, got) = (tree(&theirs.at(side)), tree(&ours.at(side)));
                        for name in want.keys().chain(got.keys()).collect::<std::collections::BTreeSet<_>>() {
                            // 有的 scp（OpenSSH 9.6）連本來就在的資料夾的權限也改掉；我們不動它。/ Some scp (OpenSSH 9.6) changes the permissions of a folder that was there already; we leave them.
                            if name == "dir/tree" && got.get(name).is_some_and(|mode| mode == "folder 700") && want.contains_key(name) {
                                continue;
                            }
                            // 舊一點的（9.2）不跟著連到資料夾的連結走，它自己會說。/ An older one (9.2) does not follow a link to a folder, and says so.
                            if no_links && name.contains("linkdir") && !want.contains_key(name) {
                                continue;
                            }
                            if want.get(name) != got.get(name) {
                                bad.push(format!("{side}/{name}: {:?}, scp {:?}", got.get(name), want.get(name)));
                            }
                        }
                        open_up(&theirs.at(side));
                        open_up(&ours.at(side));
                    }
                    if !bad.is_empty() {
                        wrong.lock().unwrap().push(format!("{args:?}\n  {}\n  said: {}\n  scp said: {}", bad.join("\n  "), left_on_screen(&said), String::from_utf8_lossy(&scp.stderr)));
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// 傳到一半被停掉（Ctrl+C、關掉終端機、`kill`）：原本的檔案一字不差、沒有暫存檔留下、那句話是真的、結束碼是那個訊號的。
/// Stopped halfway (Ctrl+C, the terminal closed, `kill`): the old file is as it was, no temporary file stays, what is said is true, and the exit code is that signal's.
#[test]
fn a_stop_leaves_everything_as_it_was() {
    for (stop, code) in [(libc::SIGINT, 130), (libc::SIGHUP, 129), (libc::SIGTERM, 143)] {
        for up in [true, false] {
            for many in [false, true] {
                let rig = set_up();
                let (from, to, target) = if up { ("here", "dev", "box:") } else { ("dev", "here", ".") };
                rig.big(&format!("{from}/big"));
                std::fs::write(rig.at(&format!("{to}/big")), "the old one").unwrap();
                let mut names = vec!["big"];
                if many {
                    for small in ["one", "two"] {
                        std::fs::write(rig.at(&format!("{from}/{small}")), small).unwrap();
                        names.push(small);
                    }
                }
                let args: Vec<String> = names.iter().map(|n| if up { n.to_string() } else { format!("box:{n}") }).chain([target.to_string()]).collect();
                let mut t = rig.telepy(&args.iter().map(String::as_str).collect::<Vec<_>>(), &[("MODE", "stall"), if up { HALF_UP } else { HALF_DOWN }]);
                rig.wait_for("reached");
                t.wait_for("%");
                if stop == libc::SIGINT { t.press("\u{3}") } else { t.signal(stop) }
                // 「Stopping」或「Stopped」：它知道要停了，裝置才又動起來。/ "Stopping" or "Stopped": it knows it has to stop before the device moves again.
                t.wait_for("Stopp");
                File::create(rig.at("go")).unwrap();
                let (got, said) = t.end();
                assert!(!said.contains("client_loop"), "signal {stop}, up {up}, many {many}: {said:?}");
                // sh 自己會再說一句「Hangup: 1」。/ sh adds a "Hangup: 1" of its own.
                let said = left_on_screen(&said).lines().next().unwrap_or_default().to_string();
                let what = format!("signal {stop}, up {up}, many {many}: {said}");
                assert_eq!(got, code, "{what}");
                assert_eq!(rig.read(&format!("{to}/big")), "the old one", "{what}");
                let there = ["one", "two"].iter().filter(|n| rig.at(&format!("{to}/{n}")).exists()).count();
                let true_words = match (many, there) {
                    (false, _) => "Stopped. The file was not copied.".to_string(),
                    (true, 0) => "Stopped. Nothing was copied.".to_string(),
                    (true, n) => format!("Stopped. {n} of 3 files were copied; the others were not changed."),
                };
                assert_eq!(said, format!("- {true_words}"), "{what}");
                rig.nothing_left();
            }
        }
    }
}

/// 問密碼的時候終端機是 ssh 的：Ctrl+C、Ctrl+Z、`kill` 都不會讓回顯留在關掉的樣子，也不會變成一次登入失敗。
/// While a password is asked for the terminal is ssh's: Ctrl+C, Ctrl+Z and `kill` never leave the echo off, nor turn into a failed sign-in.
#[test]
fn the_password_prompt_belongs_to_ssh() {
    let ask = || {
        let rig = set_up();
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let t = rig.telepy(&["a", "box:"], &[("MODE", "ask")]);
        t.wait_for("password: ");
        (rig, t)
    };
    for (stop, code) in [(libc::SIGINT, 130), (libc::SIGTERM, 143), (libc::SIGHUP, 129)] {
        let (rig, mut t) = ask();
        if stop == libc::SIGINT { t.press("\u{3}") } else { t.signal(stop) }
        let (got, said) = t.end();
        assert_eq!(got, code, "{said}");
        assert!(!rig.log().contains("said"), "an answer was sent: {}", rig.log());
        assert!(!said.contains("ssh ended"), "it did not end by itself: {said}");
        assert!(!rig.at("dev/a").exists());
        rig.nothing_left();
    }
    let (rig, mut t) = ask();
    t.press("right\n");
    let (code, said) = t.end();
    assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{said}");
    assert!(rig.log().contains("said right"));

    let (rig, mut t) = ask();
    t.press("wrong\n");
    let (code, said) = t.end();
    assert_eq!(code, 255);
    // 連空行都不多：登入時終端機借給 ssh，那不是「在背景」。/ Not even a blank line: while it signs in ssh is lent the terminal, which is not "the background".
    assert!(strip(&said).replace('\r', "").trim_end().ends_with("password: \nPermission denied, please try again."), "ssh said why, nothing is added: {said:?}");
    rig.nothing_left();

    let (rig, mut t) = ask();
    t.stop_and_go_on();
    t.press("right\n");
    let (code, said) = t.end();
    assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{said}");
}

/// 傳到一半：按 Ctrl+Z 再 `fg`、視窗變窄、沒有資料進來，都照樣傳完，畫面上只剩結果那一行。
/// Halfway: Ctrl+Z and `fg`, a window that gets narrow, no data coming; it still finishes and only the line with the result stays.
#[test]
fn it_goes_on_after_ctrl_z_and_says_when_nothing_moves() {
    let rig = set_up();
    rig.big("here/big");
    let mut t = rig.telepy(&["big", "box:"], &[("MODE", "stall"), HALF_UP]);
    rig.wait_for("reached");
    t.wait_for("no data for 3 s");
    t.stop_and_go_on();
    t.resize(30, 24);
    // 變窄之前畫的可能還在路上。/ What was drawn before it got narrow may still be on its way.
    std::thread::sleep(Duration::from_millis(300));
    let before = t.text().len();
    std::thread::sleep(Duration::from_millis(600));
    let drawn = strip(&t.text()[before..]);
    let widest = drawn.split('\r').map(|l| l.trim_end().chars().count()).max().unwrap();
    assert!(drawn.contains("big") && widest < 30, "{widest}: {drawn:?}");
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    assert_eq!(code, 0, "{said}");
    // 視窗窄了，那一行折成兩行。/ In the narrow window that line takes two.
    let said = left_on_screen(&said).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.starts_with("✓ scp big → box:~/big (") && !said.contains('%'), "{said}");
    assert!(rig.whole("dev/big"));
    rig.nothing_left();
}

/// Ctrl+Z 之後不是回到前景：`bg` 的時候畫面是 shell 的，一個字都不畫、也不擦；`fg` 回來再畫；在密碼提示停住之後 `kill`，終端機留給 shell。
/// Ctrl+Z, and then not straight back: after `bg` the screen is the shell's, nothing is drawn or wiped; after `fg` it is drawn again; `kill` after a stop at the password prompt leaves the terminal to the shell.
#[test]
fn in_the_background_the_screen_is_the_shells() {
    for then in ["bg", "fg"] {
        let rig = set_up();
        rig.big("here/big");
        std::fs::write(rig.at("here/small"), "small").unwrap();
        let mut t = rig.telepy_in_shell(&["big", "small", "box:"], &[("MODE", "stall"), HALF_UP, ("THEN", then)]);
        rig.wait_for("reached");
        t.wait_for("%");
        t.press("\u{1a}");
        t.wait_for("prompt> ");
        std::thread::sleep(Duration::from_millis(800));
        let after = |t: &Terminal| t.text().split_once("prompt> ").unwrap().1.to_string();
        assert_eq!(after(&t), "", "{then}: something was drawn over the prompt");
        if then == "fg" {
            File::create(rig.at("front")).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            while !after(&t).contains('%') {
                assert!(Instant::now() < end, "not drawn again: {:?}", after(&t));
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        File::create(rig.at("go")).unwrap();
        let (code, said) = t.end();
        assert_eq!(code, 0, "{said}");
        let said = said.split_once("prompt> ").unwrap().1;
        assert!(then == "fg" || !said.contains("\u{1b}[J"), "{said:?}");
        // 在背景裡，結果不接在 shell 那一行後面：先換一行。在前景不換：擦掉進度的地方就是結果的地方。
        // In the background the result does not land behind what is on the shell's line: a new line first. Not in front: where the progress was wiped is where the result goes.
        let plain = strip(said);
        assert_eq!(plain.starts_with("\r\n✓ scp"), then == "bg", "{then}: {said:?}");
        assert_eq!(plain.split_once("✓ scp").unwrap().0.ends_with('\n'), then == "bg", "{then}: {said:?}");
        let stays = shown(said, 100, false);
        assert!(stays[0].starts_with("✓ scp  2 items → box:~ (2 files, ") && !stays.iter().any(|l| l.contains('%')), "{then}: {stays:#?}");
        assert!(rig.whole("dev/big"));
        rig.nothing_left();
    }
    let rig = set_up();
    std::fs::write(rig.at("here/a"), "a").unwrap();
    let mut t = rig.telepy_in_shell(&["a", "box:"], &[("MODE", "ask"), ("THEN", "kill")]);
    t.wait_for("password: ");
    t.press("\u{1a}");
    t.wait_for("prompt> ");
    let (code, said) = t.end();
    assert!(code == 143 && said.contains("in front: the shell's"), "{code} {said:?}");
    rig.nothing_left();
}

/// 傳很多小檔案時在各種時候斷線：每一次都會結束（函式庫在斷線那一刻之後收到的請求，不會有回答）。
/// The connection drops at all sorts of moments among many small files: it ends every time (the library never answers a request it gets just after the drop).
#[test]
fn a_connection_dropped_at_any_moment_ends_it() {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= 48 {
                    return;
                }
                let up = i % 2 == 0;
                let rig = set_up();
                let from = rig.at(if up { "here/many" } else { "dev/many" });
                std::fs::create_dir(&from).unwrap();
                for n in 0..200 {
                    std::fs::write(from.join(format!("f{n}")), vec![b'x'; 200]).unwrap();
                }
                File::create(rig.at("gone")).unwrap();
                let args: [&str; 3] = if up { ["-r", "many", "box:"] } else { ["-r", "box:many", "."] };
                // 下載整個送出去的請求大約 19 KB。/ The requests of the whole download come to about 19 KB.
                let after = (1500 + i * 350).to_string();
                let (code, said) = rig.telepy(&args, &[("MODE", "stall"), ("AFTER", &after)]).end();
                assert_eq!(code, 255, "{up} {after}: {said}");
                assert!(said.contains("The connection to the device was lost."), "{up} {after}: {said}");
            });
        }
    });
}

/// 傳到一半斷線：這台電腦上不留暫存檔；裝置上那個刪不到了，就說它在哪裡。/ The connection drops halfway: no temporary file stays here; the one on the device is out of reach, so where it is gets said.
#[test]
fn a_dropped_connection_is_said() {
    for up in [true, false] {
        let rig = set_up();
        let (from, to) = if up { ("here", "dev") } else { ("dev", "here") };
        rig.big(&format!("{from}/big"));
        std::fs::write(rig.at(&format!("{to}/big")), "the old one").unwrap();
        let args: [&str; 2] = if up { ["big", "box:"] } else { ["box:big", "."] };
        let t = rig.telepy(&args, &[("MODE", "stall"), if up { HALF_UP } else { HALF_DOWN }]);
        rig.wait_for("reached");
        File::create(rig.at("gone")).unwrap();
        let (code, said) = t.end();
        let said = left_on_screen(&said);
        assert_eq!(code, 255, "{said}");
        assert!(said.starts_with("✗ The connection to the device was lost. The file was not copied."), "{said}");
        assert_eq!(rig.read(&format!("{to}/big")), "the old one");
        let left: Vec<String> = tree(&rig.at(to)).into_keys().filter(|n| n.contains(".part")).collect();
        if up {
            assert_eq!(left.len(), 1);
            assert!(said.contains(&format!("A temporary file may still be there: ~/{}", left[0])), "{said}");
        } else {
            assert!(left.is_empty() && !said.contains("temporary"), "{left:?} {said}");
        }
    }
}

/// 數好之後才變的來源：不見的那個算失敗、其餘照傳；變長的以讀到的為準。/ Sources that change after they were counted: one that is gone fails and the rest go on; one that grew is copied as it is read.
#[test]
fn sources_that_change_meanwhile() {
    let rig = set_up();
    let names: Vec<String> = (0..20).map(|i| format!("f{i:02}")).collect();
    std::fs::create_dir(rig.at("here/many")).unwrap();
    for n in &names {
        std::fs::write(rig.at("here/many").join(n), n).unwrap();
    }
    let t = rig.telepy(&["-r", "many", "box:"], &[("MODE", "stall"), ("AFTER", "12")]);
    rig.wait_for("reached");
    std::fs::remove_file(rig.at("here/many/f19")).unwrap();
    std::fs::write(rig.at("here/many/f18"), "longer than it was").unwrap();
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    let said = left_on_screen(&said);
    assert_eq!(code, 1, "{said}");
    assert!(said.starts_with("! scp  many → box:~/many (19 of 20 files, ") && said.contains("f19  it is not there"), "{said}");
    assert_eq!((rig.read("dev/many/f18").as_str(), rig.at("dev/many/f19").exists()), ("longer than it was", false));
    rig.nothing_left();
}

/// 代替系統的 `scp`：記下參數，再做 `then`。/ In place of the system's `scp`: notes its arguments, then does `then`.
fn stand_in(rig: &Rig, then: &str) {
    script(&rig.at("bin/scp"), &format!("#!/bin/sh\necho \"scp $*\" >> \"$RIG/log\"\n{then}\n"));
}

/// 不是給人看的、或 telepy 自己做不來的，照舊交給系統的 `scp`，參數一字不差；裝置沒有 SFTP 時說一聲，再請它用舊協定傳。
/// What nobody watches, or telepy can't do by itself, goes to the system's `scp` as before, its arguments to the letter; for a device without SFTP that is said, and `scp`'s older protocol copies.
#[test]
fn everything_else_is_still_the_systems_scp() {
    for (args, want) in [
        (vec!["--plain", "a", "box:"], "scp -F CONF a box-pi:"),
        (vec!["--ssh-opt=-p", "a", "box:~/x y"], "scp -F CONF -p a box-pi:~/x y"),
        (vec!["-r", "--ssh-opt=-l100", "box:tree", "."], "scp -F CONF -l100 -r box-pi:tree ."),
    ] {
        let rig = set_up();
        stand_in(&rig, "");
        let (code, said) = rig.telepy(&args, &[]).end();
        let conf = std::fs::read_dir(rig.at("home/ssh")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".conf")).unwrap().path();
        assert_eq!((code, rig.log().trim()), (0, want.replace("CONF", &conf.display().to_string()).as_str()), "{said}");
    }
    // 接到管線。/ Into a pipe.
    let rig = set_up();
    stand_in(&rig, "");
    let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
    rig.env(&mut c);
    let out = c.args(["scp", "--no-check", "a", "box:"]).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(rig.log().starts_with("scp -F ") && !rig.log().contains("sftp"), "{}", rig.log());

    let rig = set_up();
    stand_in(&rig, "exec /usr/bin/scp -S \"$RIG/bin/ssh\" \"$@\"");
    std::fs::write(rig.at("here/a"), "by the older protocol").unwrap();
    let (code, said) = rig.telepy(&["a", "box:b"], &[("MODE", "nosftp")]).end();
    assert_eq!((code, rig.read("dev/b").as_str()), (0, "by the older protocol"), "{said}");
    assert!(strip(&said).contains("! This device has no SFTP, so the system's scp copies with its older protocol."), "{said}");
    let (code, said) = rig.telepy(&["a", "box:x;touch y"], &[("MODE", "nosftp")]).end();
    assert_eq!((code, rig.at("dev/y").exists()), (1, false), "{said}");

    // 登不進去：只有 ssh 自己說的，結束碼也是它的。/ No way in: only what ssh says, and its exit code.
    let (code, said) = rig.telepy(&["a", "box:"], &[("MODE", "refused")]).end();
    assert_eq!((code, strip(&said).trim()), (255, "pi@box: Permission denied (publickey)."));
}

/// 終端機做不到的，不硬畫：不吃控制碼、不是 UTF-8、輸出有一條不是它的，照舊是系統的 `scp`。
/// Nothing is drawn that a terminal can't show: one without control codes or not in UTF-8, or that gets only one of the two outputs, has the system's `scp` as before.
#[test]
fn a_terminal_that_cannot_show_it_gets_the_systems_scp() {
    for (more, to) in [
        ([("TERM", "dumb")], ""),
        ([("TERM", "")], ""),
        ([("LC_ALL", "zh_TW.Big5")], ""),
        ([("TERM", "xterm")], "> out"),
        ([("TERM", "xterm")], "2> out"),
        ([("TERM", "xterm")], "< /dev/null > out 2>&1"),
    ] {
        let rig = set_up();
        stand_in(&rig, "");
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let (code, said) = rig.telepy_on(&["a", "box:"], &more, to, window(100, 24)).end();
        assert_eq!((code, unwiped(&said).trim()), (0, ""), "{more:?} {to}");
        assert!(rig.log().starts_with("scp -F ") && !rig.log().contains("sftp"), "{more:?} {to}: {}", rig.log());
    }
}

/// 各種終端機上，傳的時候最多兩行、傳完只剩結果那一行：一般的、把「━」畫成兩格寬的、很窄的、量不到大小的、字型缺字的主控台。
/// On every kind of terminal there are two lines at most during the copy and only the result after it: an ordinary one, one that draws "━" two cells wide, a narrow one, one whose size can't be told, a console whose font lacks characters.
#[test]
fn the_picture_is_wiped_on_every_kind_of_terminal() {
    for (term, size, two_lines, ascii) in [
        ("xterm-256color", window(100, 24), true, false),
        ("xterm-256color", window(80, 24), true, false),
        ("xterm-256color", window(40, 24), true, false),
        ("xterm-256color", window(12, 24), true, false),
        ("xterm-256color", window(80, 3), false, false),
        ("xterm-256color", window(0, 0), false, false),
        ("linux", window(80, 25), true, true),
    ] {
        let rig = set_up();
        std::fs::create_dir(rig.at("here/照片")).unwrap();
        rig.big("here/照片/去年夏天在北海道拍的照片.jpg");
        std::fs::write(rig.at("here/照片/a"), "a").unwrap();
        let t = rig.telepy_on(&["-r", "照片", "box:"], &[("MODE", "stall"), HALF_UP, ("TERM", term)], "", size);
        rig.wait_for("reached");
        std::thread::sleep(Duration::from_millis(700));
        let halfway = t.text();
        File::create(rig.at("go")).unwrap();
        let (code, said) = t.end();
        assert_eq!(code, 0, "{said}");
        let cols = if size.ws_col == 0 { 80 } else { usize::from(size.ws_col) };
        for wide in [false, true] {
            let what = format!("{term} {cols}x{} wide {wide}", size.ws_row);
            let now = shown(&halfway, cols, wide);
            assert_eq!(now.len(), if two_lines { 2 } else { 1 }, "{what}: {now:#?}");
            let after = shown(&said, cols, wide);
            assert!(after[0].starts_with(if cols < 23 { "✓ scp" } else { "✓ scp  照片" }) && !after.iter().any(|l| l.contains('%') || l.contains("/ 2")), "{what}: {after:#?}");
        }
        let drawn = strip(&halfway);
        assert_eq!(drawn.contains('━') || drawn.contains('⠋'), !ascii, "{term}: {drawn}");
        assert!(two_lines || !halfway.contains("\u{1b}[1A"));
    }
}

/// 裝置一次給的比它說的少：內容照樣完整，而且之後就照它給得出的大小要，不會每一塊都多跑幾趟。
/// A device that gives less at a time than it says: the content is whole all the same, and from then on it is asked for what it gives, without extra round trips for every piece.
#[test]
fn a_device_that_gives_less_than_it_says() {
    let rig = set_up();
    rig.big("dev/big");
    std::fs::write(rig.at("dev/small"), "small").unwrap();
    let (code, said) = rig.telepy(&["box:big", "box:small", "."], &[("MODE", "short")]).end();
    assert_eq!((code, rig.read("here/small").as_str()), (0, "small"), "{said}");
    assert!(rig.whole("here/big"));
    let asked: Vec<u32> = rig.read("asked").lines().map(|l| l.parse().unwrap()).collect();
    // 兩個檔案同時走，先問哪一個不一定。/ Both files go at once, and either may be asked for first.
    assert!(asked.iter().any(|len| *len > 100_000) && asked[asked.len() - 100..].iter().all(|len| *len <= 100_000), "{asked:?}");
    rig.nothing_left();
}

/// 裝置的 SFTP 很舊：照樣傳得好；不能換掉已有的檔案時直接寫進去，被停掉就說那個檔案不完整。
/// A device with an old SFTP still gets everything; where a file that is there can't be replaced it is written into, and a stop then says it is incomplete.
#[test]
fn a_device_with_an_old_sftp() {
    let rig = set_up();
    furnish(&rig.at("here"));
    for (args, there, want) in [
        (vec!["a.txt", "box:"], "dev/a.txt", "a"),
        (vec!["b.sh", "box:~/a.txt"], "dev/a.txt", "bb"),
        (vec!["-r", "tree/sub", "box:"], "dev/sub/c.sh", "c"),
        (vec!["-r", "tree/sub", "box:"], "dev/sub/c.sh", "c"),
        (vec!["box:~/a.txt", "back"], "here/back", "bb"),
        (vec!["-r", "box:s*", "dir"], "here/dir/sub/c.sh", "c"),
    ] {
        let (code, said) = rig.telepy(&args, &[("MODE", "old")]).end();
        assert_eq!((code, rig.read(there).as_str()), (0, want), "{args:?}: {said}");
    }
    rig.nothing_left();
    open_up(&rig.at("here"));
}
