//! `telepy rsync` 在終端機上的進度（`src/rsync/`）：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy 伺服器與一個替身 `ssh`；
//! rsync 是這台電腦真的那一個（macOS 內建的 openrsync 也行），要固定它說什麼時換成一個照稿子唸的。
//! `telepy rsync`'s progress on a terminal (`src/rsync/`): the built `telepy` in a real pseudo-terminal, against a fake Telepy
//! server and a stand-in `ssh`; rsync is this computer's real one (macOS' openrsync will do), or one that reads from a script
//! where what it says has to be fixed.
#![cfg(unix)]

use std::fs::File;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod rig;
use rig::*;

/// 沒有 rsync 就測不了。/ Without an rsync there is nothing to test.
fn has_rsync() -> bool {
    let has = Command::new("rsync").arg("--version").output().is_ok_and(|o| o.status.success());
    if !has {
        eprintln!("skipping: no rsync on this computer");
    }
    has
}

/// 40 MB 要四秒多：rsync 每秒才說一次，電腦忙的時候也看得到中間、來得及停。
/// Makes 40 MB take over four seconds: rsync says something once a second, so on a busy computer too it can be seen halfway, and stopped.
const SLOWLY: &str = "--bwlimit=9000";

/// 照稿子唸的 rsync：說的話寫在 `says`（`@` = 等 `go` 這個檔案出現），收到的參數記在 `log`，用 `CODE` 結束。
/// An rsync that reads from a script: what it says is in `says` (`@` = wait until the file `go` is there), its arguments go into `log`, and it ends with `CODE`.
const SCRIPTED: &str = r#"#!/usr/bin/perl
$| = 1;
if ($ARGV[0] eq "--version") { print "rsync  version 3.5.0  protocol version 32\n"; exit }
open L, ">>$ENV{RIG}/log"; print L join("|", "rsync", @ARGV), "\n"; close L;
$SIG{INT} = sub { print STDERR "rsync error: received SIGINT, SIGTERM, or SIGHUP (code 20)\n"; exit 20 };
$SIG{TERM} = $SIG{INT};
if (open S, "$ENV{RIG}/says") {
  local $/; $_ = <S>;
  for (split /(\@)/) { if ($_ eq "@") { open R, ">$ENV{RIG}/reached"; close R; select undef, undef, undef, 0.02 until -e "$ENV{RIG}/go" } else { print } }
}
exit($ENV{CODE} || 0);
"#;

fn scripted(says: &str) -> Rig {
    let rig = Rig::of("rsync");
    script(&rig.at("bin/rsync"), SCRIPTED);
    std::fs::write(rig.at("says"), says).unwrap();
    rig
}

/// 結果那一行說的是真的：傳了、沒有東西要傳、沒傳成；上傳與下載都一樣，檔案也真的在。
/// The result line says what is true: copied, nothing to copy, not copied; both ways, and the files are really there.
#[test]
fn the_result_is_what_happened() {
    if !has_rsync() {
        return;
    }
    for up in [true, false] {
        let rig = Rig::of("rsync");
        let (from, to) = if up { ("here", "dev") } else { ("dev", "here") };
        std::fs::create_dir_all(rig.at(&format!("{from}/site/圖"))).unwrap();
        for (name, text) in [("a", "a"), ("sp ace", "bb"), ("圖/深", "ccc")] {
            std::fs::write(rig.at(&format!("{from}/site/{name}")), text).unwrap();
        }
        let args: [&str; 3] = if up { ["-a", "site", "box:copy/"] } else { ["-a", "box:site", "copy/"] };
        let shown = if up { "site → box:copy/" } else { "box:site → copy/" };
        for want in [format!("✓ rsync  {shown} (3 files, 6 B)"), format!("✓ rsync  {shown} (nothing had to be copied)")] {
            let (code, said) = rig.telepy(&args, &[]).end();
            assert_eq!((code, left_on_screen(&said)), (0, want), "{said:?}");
            assert_eq!(tree(&rig.at(&format!("{to}/copy/site"))), tree(&rig.at(&format!("{from}/site"))));
        }
        let missing: [&str; 3] = if up { ["-a", "nope", "box:copy/"] } else { ["-a", "box:nope", "copy/"] };
        let (code, said) = rig.telepy(&missing, &[]).end();
        assert!(code != 0 && said.contains("nope") && !said.contains('✓'), "{code} {said:?}");
        rig.nothing_left();
    }
}

/// 一個大檔案：看得到百分比、名稱與是 rsync 在傳；傳完只剩結果。/ One large file: its percent, its name and that it is rsync are shown, and only the result stays.
#[test]
fn a_large_file_has_a_percent() {
    if !has_rsync() {
        return;
    }
    for up in [true, false] {
        let rig = Rig::of("rsync");
        rig.big(if up { "here/big" } else { "dev/big" });
        let args: [&str; 3] = if up { [SLOWLY, "big", "box:"] } else { [SLOWLY, "box:big", "."] };
        let t = rig.telepy(&args, &[]);
        t.wait_for("%");
        let halfway = strip(&t.text());
        assert!(halfway.contains("rsync  big  ") && !halfway.contains("checked"), "{halfway:?}");
        let (code, said) = t.end();
        let said = left_on_screen(&said);
        assert!(code == 0 && said.starts_with("✓ rsync  ") && said.contains(" (40.0 MB"), "{code} {said}");
        assert!(rig.whole(if up { "dev/big" } else { "here/big" }));
        rig.nothing_left();
    }
}

/// `-v` 說的跟沒有進度時一樣，只多了結果那一行。/ With `-v` it says what it says without a progress, and the result line besides.
#[test]
fn what_rsync_says_is_still_said() {
    if !has_rsync() {
        return;
    }
    let rig = Rig::of("rsync");
    std::fs::create_dir_all(rig.at("here/site/sub")).unwrap();
    for name in ["a", "sp ace", "sub/b"] {
        std::fs::write(rig.at("here/site").join(name), name).unwrap();
    }
    // 來源資料夾的時間是很久以前：跟剛建好的一樣的話，rsync 就不列它。/ The source folder is from long ago: with the time of the one just made, rsync would not list it.
    File::open(rig.at("here/site")).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
    // 每次的流量與時間不同，數字都換成 `#`；舊的 rsync 開了進度會換一句「building file list」的說法。
    // openrsync 沒花到時間就不印時間那兩行。
    // The traffic and the time differ from run to run, so numbers become `#`; an old rsync words "building file list" differently with its progress on; openrsync leaves out the lines about time when it took none.
    let lines = |said: &str| -> Vec<String> {
        let same = |l: String| l.split(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',')).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("#");
        shown(said, 100, false).into_iter().filter(|l| !l.ends_with(" seconds") && !l.contains("file list") && !l.contains("files to consider")).map(same).collect()
    };
    for (args, at_least) in [(&["-av"][..], 4), (&["-ai"], 4), (&["-av", "--delete", "--out-format=<%n>"], 4), (&["-a", "--delete"], 0), (&["-a", "--stats"], 8)] {
        let run = |first: &[&str]| {
            let _ = std::fs::remove_dir_all(rig.at("dev/copy"));
            std::fs::create_dir_all(rig.at("dev/copy/site")).unwrap();
            std::fs::write(rig.at("dev/copy/site/gone"), "").unwrap();
            let (code, said) = rig.telepy(&[first, args, &["site", "box:copy"]].concat(), &[]).end();
            assert_eq!(code, 0, "{said:?}");
            lines(&said)
        };
        let (plain, mut ours) = (run(&["--plain"]), run(&[]));
        assert!(ours.pop().unwrap().starts_with("✓ rsync  site → box:copy (# files"), "{args:?}: {ours:#?}");
        assert!(plain.len() >= at_least, "{args:?}: {plain:#?}");
        assert_eq!(ours, plain, "{args:?}");
    }
}

/// 停下來：Ctrl+C 由 rsync 自己收拾，只送給 telepy 的轉過去；說的是真的，結束碼是 rsync 的，什麼都沒留下。
/// Stopped: Ctrl+C is rsync's own to clean up after, and what only telepy got is passed on; what is said is true, the exit code is rsync's, and nothing stays behind.
#[test]
fn a_stop_is_cleaned_up_by_rsync() {
    if !has_rsync() {
        return;
    }
    for stop in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        let rig = Rig::of("rsync");
        rig.big("here/big");
        std::fs::write(rig.at("dev/big"), "the old one").unwrap();
        let mut t = rig.telepy(&[SLOWLY, "big", "box:"], &[]);
        t.wait_for("%");
        if stop == libc::SIGINT { t.press("\u{3}") } else { t.signal(stop) }
        let (code, said) = t.end();
        assert_eq!((code, left_on_screen(&said).as_str()), (20, "- Stopped. Copied so far: 0 files. Run it again to go on from there."), "{stop}: {said:?}");
        assert_eq!(rig.read("dev/big"), "the old one");
        rig.nothing_left();
    }
}

/// 問密碼的是 rsync 的 ssh，那之前一個字都不畫；在那裡按 Ctrl+C，回顯會回來。/ Its ssh asks for the password, and nothing is drawn before; Ctrl+C there brings the echo back.
#[test]
fn the_password_prompt_is_left_alone() {
    if !has_rsync() {
        return;
    }
    for keys in ["right\n", "\u{3}"] {
        let rig = Rig::of("rsync");
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let mut t = rig.telepy(&["a", "box:"], &[("MODE", "ask")]);
        t.wait_for("password: ");
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(unwiped(&t.text()), "pi@box's password: ", "{:?}", t.text());
        t.press(keys);
        let (code, said) = t.end();
        if keys == "\u{3}" {
            assert!(code != 0 && !rig.at("dev/a").exists() && strip(&said).contains("- Stopped. Copied so far: 0 files."), "{code} {said:?}");
        } else {
            assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{said:?}");
        }
        rig.nothing_left();
    }
}

/// 自己要看 rsync 怎麼說的、不傳檔的、沒有人看的，還是 rsync 本人，參數一字不差。/ Where rsync's own way of telling is asked for, nothing is copied, or nobody watches, it is rsync itself, its arguments to the letter.
#[test]
fn everything_else_is_still_rsync() {
    let own = |rig: &Rig, args: &str| {
        let conf = std::fs::read_dir(rig.at("home/ssh")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".conf")).unwrap().path();
        format!("rsync|-e|ssh -F {}|{args}", conf.display())
    };
    for (args, want) in [
        (&["-avP", "a", "box:"][..], "-avP|a|box-pi:"),
        (&["-a", "--progress", "a", "box:"], "-a|--progress|a|box-pi:"),
        (&["-a", "--info=progress2", "a", "box:"], "-a|--info=progress2|a|box-pi:"),
        (&["-an", "a", "box:"], "-an|a|box-pi:"),
        (&["-q", "a", "box:"], "-q|a|box-pi:"),
        (&["box:"], "box-pi:"),
        (&["--plain", "-a", "a", "box:"], "-a|a|box-pi:"),
    ] {
        let rig = scripted("as rsync says it\n");
        let (code, said) = rig.telepy(args, &[]).end();
        assert_eq!((code, unwiped(&said).trim()), (0, "as rsync says it"), "{args:?}");
        assert_eq!(rig.log().trim(), own(&rig, want), "{args:?}");
    }
    for (more, to) in [([("TERM", "dumb")], ""), ([("LC_ALL", "zh_TW.Big5")], ""), ([("TERM", "xterm")], "> out"), ([("TERM", "xterm")], "2> out")] {
        let rig = scripted("");
        let (code, said) = rig.telepy_on(&["-a", "a", "box:"], &more, to, window(100, 24)).end();
        assert_eq!((code, unwiped(&said).trim(), rig.log().trim()), (0, "", own(&rig, "-a|a|box-pi:").as_str()), "{more:?} {to}");
    }
    // 接到管線。/ Into a pipe.
    let rig = scripted("one\n");
    let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
    rig.env(&mut c);
    let out = c.args(["rsync", "--no-check", "-a", "a", "box:"]).env("CODE", "23").stdin(Stdio::null()).output().unwrap();
    assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stdout).as_ref(), out.stderr.len(), rig.log().trim()), (Some(23), "one\n", 0, own(&rig, "-a|a|box-pi:").as_str()));
}

const HALFWAY: &str = "sending incremental file list\ntelepy>site/\ntelepy>site/first\n\r      1,000,000  10%    3.85MB/s    0:00:01 (xfr#1, to-chk=126/128)\ntelepy>site/去年夏天在北海道拍的照片.jpg\n\r      5,000,000  50%    3.85MB/s    0:00:01  @\r     10,000,000 100%    3.85MB/s    0:00:02 (xfr#127, to-chk=0/128)\n";

/// 各種終端機上最多兩行、傳完只剩結果；別的話印在進度上面，自己一行。/ On every kind of terminal there are two lines at most and only the result after it; anything else said gets a line of its own above.
#[test]
fn the_picture_is_wiped_on_every_kind_of_terminal() {
    for (term, size, two_lines) in [
        ("xterm-256color", window(100, 24), true),
        ("xterm-256color", window(80, 24), true),
        ("xterm-256color", window(40, 24), true),
        ("xterm-256color", window(12, 24), true),
        ("xterm-256color", window(80, 3), false),
        ("xterm-256color", window(0, 0), false),
        ("linux", window(80, 25), true),
    ] {
        let rig = scripted(&HALFWAY.replace('@', "@\ncannot delete non-empty directory: x\n@"));
        let t = rig.telepy_on(&["-a", "site", "box:"], &[("TERM", term)], "", size);
        rig.wait_for("reached");
        t.wait_for("50%");
        std::thread::sleep(Duration::from_millis(300));
        let halfway = t.text();
        File::create(rig.at("go")).unwrap();
        let (code, said) = t.end();
        assert_eq!(code, 0, "{said:?}");
        let cols = if size.ws_col == 0 { 80 } else { usize::from(size.ws_col) };
        for wide in [false, true] {
            let what = format!("{term} {cols}x{} wide {wide}", size.ws_row);
            let now = shown(&halfway, cols, wide);
            assert_eq!(now.len(), if two_lines { 2 } else { 1 }, "{what}: {now:#?}");
            assert!(cols < 24 || now[0].contains(" rsync  site  ") || now[0].contains(" rsync  si"), "{what}: {now:#?}");
            let after = shown(&said, cols, wide);
            assert!(after[0].starts_with("cannot") && !after.iter().any(|l| l.contains('%') || l.contains("checked")), "{what}: {after:#?}");
            assert!(cols < 80 || (after.len() == 2 && untimed(&after[1]) == "✓ rsync  site → box: (127 files, 9.5 MB)"), "{what}: {after:#?}");
        }
    }
}

/// `Ctrl+Z` 之後：在背景一個字都不畫，回到前景再畫；最後都只剩結果。/ After Ctrl+Z nothing is drawn in the background and it is drawn again in front; either way only the result stays.
#[test]
fn in_the_background_the_screen_is_the_shells() {
    for then in ["bg", "fg"] {
        let rig = scripted(HALFWAY);
        let mut t = rig.telepy_in_shell(&["-a", "site", "box:"], &[("THEN", then)]);
        t.wait_for("50%");
        t.press("\u{1a}");
        t.wait_for("prompt> ");
        std::thread::sleep(Duration::from_millis(600));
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
        assert_eq!(code, 0, "{said:?}");
        let said = said.split_once("prompt> ").unwrap().1;
        // 在背景裡，結果不接在 shell 那一行後面：先換一行。在前景不換。/ In the background the result does not land behind what is on the shell's line: a new line first. Not in front.
        let plain = strip(said);
        assert_eq!(plain.starts_with("\r\n✓ rsync"), then == "bg", "{then}: {said:?}");
        assert_eq!(plain.split_once("✓ rsync").unwrap().0.ends_with('\n'), then == "bg", "{then}: {said:?}");
        let stays = shown(said, 100, false);
        assert!(stays[0].starts_with("✓ rsync  site → box: (127 files, ") && !stays.iter().any(|l| l.contains('%')), "{then}: {stays:#?}");
    }
}

/// rsync 說它沒做成：它的話照印、結束碼照給，不說做完了。/ rsync says it failed: its words are printed, its exit code is given, and nothing claims it is done.
#[test]
fn a_failure_is_rsyncs_to_tell() {
    let rig = scripted("sending incremental file list\n\r  0 100%  0.00kB/s  0:00:00 (xfr#0, to-chk=0/0)\n");
    let (code, said) = rig.telepy(&["-a", "nope", "box:"], &[("CODE", "23")]).end();
    assert_eq!((code, strip(&said).trim()), (23, ""));
    // 沒有 rsync：說要裝什麼。/ Without an rsync: what to install.
    let rig = Rig::of("rsync");
    let bare = rig.at("bin").display().to_string();
    for tool in ["stty", "tr"] {
        let at = ["/bin", "/usr/bin"].map(|d| std::path::Path::new(d).join(tool)).into_iter().find(|p| p.exists()).unwrap();
        std::os::unix::fs::symlink(at, rig.at("bin").join(tool)).unwrap();
    }
    let (code, said) = rig.telepy(&["-a", "a", "box:"], &[("PATH", &bare)]).end();
    assert!(code == 1 && strip(&said).contains("cannot run rsync: is it installed on this computer?"), "{code} {said:?}");
}
