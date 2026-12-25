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

/// 40 MB 要四秒多：rsync 每秒才說一次，看得到中間、來得及停。但這個限制算的是平均（openrsync 量過）：接收的那邊晚了幾秒才動的話，它一口氣補上，
/// 4.3 秒的變成 1.0 秒，電腦很忙時那一趟就沒有中間。需要中間的測試遇到傳完了的就再來一趟，最多 [`TRIES`] 趟。
/// Makes 40 MB take over four seconds: rsync says something once a second, so it can be seen halfway, and stopped. The limit is
/// an average, though (measured with openrsync): when the receiving side got going some seconds late it catches up at once,
/// 4.3 s became 1.0 s, and on a very busy computer such a run has no halfway. A test that needs one has another go then, [`TRIES`] at most.
const SLOWLY: &str = "--bwlimit=9000";
const TRIES: usize = 5;

/// 照稿子唸的 rsync：說的話寫在 `says`（`@` = 等 `go` 這個檔案出現，`<!…!>` = 這一段說到 stderr），收到的參數記在 `log`，用 `CODE` 結束；`DEAF` = 叫它結束它不理。
/// An rsync that reads from a script: what it says is in `says` (`@` = wait until the file `go` is there, `<!…!>` = this part goes to its stderr), its arguments go into `log`, and it ends with `CODE`; `DEAF` = told to end, it goes on.
const SCRIPTED: &str = r#"#!/usr/bin/perl
$| = 1;
if ($ARGV[0] eq "--version") { print "rsync  version 3.5.0  protocol version 32\n"; exit }
open L, ">>$ENV{RIG}/log"; print L join("|", "rsync", @ARGV), "\n"; close L;
$SIG{INT} = sub { print STDERR "rsync error: received SIGINT, SIGTERM, or SIGHUP (code 20)\n"; exit 20 };
$SIG{TERM} = $SIG{INT};
$SIG{TERM} = "IGNORE" if $ENV{DEAF};
if (open S, "$ENV{RIG}/says") {
  local $/; $_ = <S>;
  for (split /(\@|<!.*?!>)/s) {
    if ($_ eq "@") { open R, ">$ENV{RIG}/reached"; close R; select undef, undef, undef, 0.02 until -e "$ENV{RIG}/go" }
    elsif (/^<!(.*)!>$/s) { print STDERR $1 }
    else { print }
  }
}
exit($ENV{CODE} || 0);
"#;

fn scripted(says: impl AsRef<[u8]>) -> Rig {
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
        let seen = (0..TRIES).any(|_| {
            let rig = Rig::of("rsync");
            rig.big(if up { "here/big" } else { "dev/big" });
            let args: [&str; 3] = if up { [SLOWLY, "big", "box:"] } else { [SLOWLY, "box:big", "."] };
            let mut t = rig.telepy(&args, &[]);
            let halfway = t.sees("%").then(|| strip(&t.text()));
            let (code, said) = t.end();
            let said = left_on_screen(&said);
            assert!(code == 0 && said.starts_with("✓ rsync  ") && said.contains(" (40.0 MB"), "{code} {said}");
            assert!(rig.whole(if up { "dev/big" } else { "here/big" }));
            rig.nothing_left();
            halfway.is_some_and(|halfway| {
                assert!(halfway.contains("rsync  big  ") && !halfway.contains("checked"), "{halfway:?}");
                true
            })
        });
        assert!(seen, "{up}: {TRIES} copies, and none was seen halfway");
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

/// 停下來：收拾的是 rsync；telepy 被叫停就轉告它，不管 rsync 自己收到了沒有（終端機的 Ctrl+C 兩個都收到，`kill -INT` 只有 telepy 收到）。
/// 說的是真的，結束碼是 rsync 的，什麼都沒留下。
/// Stopped: rsync cleans up; telepy passes on that it was told to stop, whether rsync heard it itself or not (the terminal's Ctrl+C reaches both, a `kill -INT` telepy alone).
/// What is said is true, the exit code is rsync's, and nothing stays behind.
#[test]
fn a_stop_is_cleaned_up_by_rsync() {
    if !has_rsync() {
        return;
    }
    // 下載時這台電腦上的 rsync 是兩個程序，終端機的 Ctrl+C 兩個都收到。/ On a download rsync is two processes on this computer, and the terminal's Ctrl+C reaches both.
    for (up, stop, key) in [(true, libc::SIGINT, true), (true, libc::SIGINT, false), (true, libc::SIGTERM, false), (true, libc::SIGHUP, false), (false, libc::SIGINT, true), (false, libc::SIGINT, false)] {
        let stopped = (0..TRIES).any(|_| {
            let rig = Rig::of("rsync");
            let (from, to) = if up { ("here", "dev") } else { ("dev", "here") };
            rig.big(&format!("{from}/big"));
            std::fs::write(rig.at(&format!("{to}/big")), "the old one").unwrap();
            let args: [&str; 3] = if up { [SLOWLY, "big", "box:"] } else { [SLOWLY, "box:big", "."] };
            let mut t = rig.telepy(&args, &[]);
            if t.sees("%") {
                if key { t.press("\u{3}") } else { t.signal(stop) }
            }
            let (code, said) = t.end();
            // 它傳完了：這一趟沒有中間，或者那一聲來得太晚。從外面分不出這兩種與「根本沒轉告 rsync」，所以再來；每一趟都這樣就是沒轉告。
            // It copied to the end: this run had no halfway, or the stop came too late. From outside those can't be told from "rsync was never told", so it is tried again; when every run ends like this, it was never told.
            if code == 0 && left_on_screen(&said).starts_with("✓ rsync") {
                return false;
            }
            assert_eq!((code, left_on_screen(&said).as_str()), (20, "- Stopped. Copied so far: 0 files. Run it again to go on from there."), "{up} {stop} {key}: {said:?}");
            // rsync 都走了之後：舊的還在，它寫到一半的那個不在了。/ Once every rsync is gone: the old one is still there, and the one it was writing is not.
            rig.nothing_left();
            assert_eq!(tree(&rig.at(to)).into_keys().collect::<Vec<_>>(), ["big"], "{up} {stop} {key}");
            assert_eq!(rig.read(&format!("{to}/big")), "the old one");
            true
        });
        assert!(stopped, "{up} {stop} {key}: {TRIES} copies, and each went on to its end: the stop does not reach rsync (or, on a very busy computer, each was over first)");
    }
}

/// 問密碼的是 rsync 的 ssh，那之前一個字都不畫：`-vv` 的 rsync 連線之前就先說話了也一樣。在那裡停下來（Ctrl+C，或只送給 telepy 的），回顯會回來。
/// Its ssh asks for the password, and nothing is drawn before: also not when rsync, with `-vv`, speaks before it has a connection. A stop there (Ctrl+C, or one that only telepy got) brings the echo back.
#[test]
fn the_password_prompt_is_left_alone() {
    if !has_rsync() {
        return;
    }
    const ASKS: &str = "pi@box's password: ";
    for (args, keys) in [(&["a", "box:"][..], "right\n"), (&["-vv", "a", "box:"], "right\n"), (&["a", "box:"], "\u{3}"), (&["a", "box:"], "kill")] {
        let rig = Rig::of("rsync");
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let mut t = rig.telepy(args, &[("MODE", "ask")]);
        t.wait_for(ASKS);
        std::thread::sleep(Duration::from_millis(800));
        // 留在畫面上的只有提示，`-vv` 多一行 rsync 的話：那一行是 telepy 轉印的，跟 ssh 自己寫的提示誰先到不一定。畫過的話，提示在下一格就被擦掉了。
        // Only the prompt is left on screen, and with `-vv` one line of rsync's: telepy passes that one on, and whether it or the prompt ssh writes itself comes first is not fixed. Had anything been drawn, the next frame would have wiped the prompt.
        let asked = unwiped(&t.text()).replace('\r', "");
        let besides = asked.replacen(ASKS, "", 1);
        assert!(asked.contains(ASKS), "{args:?}: {asked:?}");
        if args.len() > 2 {
            assert!(besides.starts_with("opening connection using") && besides.ends_with('\n') && besides.matches('\n').count() == 1, "{args:?}: {asked:?}");
        } else {
            assert_eq!(besides, "", "{args:?}: {asked:?}");
        }
        if keys == "kill" { t.signal(libc::SIGINT) } else { t.press(keys) }
        let (code, said) = t.end();
        if keys == "right\n" {
            assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{args:?}: {said:?}");
            assert!(left_on_screen(&said).ends_with("✓ rsync  a → box: (1 B)"), "{args:?}: {said:?}");
        } else {
            assert!(code != 0 && !rig.at("dev/a").exists() && strip(&said).contains("- Stopped. Copied so far: 0 files."), "{keys:?}: {code} {said:?}");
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
    // 只看留在畫面上的：電腦忙的時候，telepy 自己的「Connecting…」會畫幾格再擦掉。/ Only what stays on screen: on a busy computer telepy's own "Connecting…" is drawn for some frames and wiped.
    let (code, said) = rig.telepy(&["-a", "nope", "box:"], &[("CODE", "23")]).end();
    assert_eq!((code, left_on_screen(&said).as_str()), (23, ""));
    // rsync 說它是被訊號叫停的（20）：telepy 自己什麼都沒聽到也照說。終端機的 Ctrl+C rsync 直接收到，可以比 telepy 早一步。
    // rsync says a signal stopped it (20): telepy says so too, even when it heard nothing itself. The terminal's Ctrl+C reaches rsync directly, which can be a step ahead of telepy.
    let rig = scripted("sending incremental file list\n");
    let (code, said) = rig.telepy(&["-a", "site", "box:"], &[("CODE", "20")]).end();
    assert_eq!((code, left_on_screen(&said).as_str()), (20, "- Stopped. Copied so far: 0 files. Run it again to go on from there."));
    // 反過來：叫停的那一聲來得太晚，rsync 還是做完了（0）：說的是做完了，不是「再跑一次」。
    // The other way round: the stop came too late and rsync finished all the same (0): what is said is that it is done, not "run it again".
    let rig = scripted(HALFWAY);
    let t = rig.telepy(&["-a", "site", "box:"], &[("DEAF", "1")]);
    rig.wait_for("reached");
    t.signal(libc::SIGTERM);
    t.wait_for("Stopping");
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    assert_eq!((code, untimed(&left_on_screen(&said)).as_str()), (0, "✓ rsync  site → box: (127 files, 9.5 MB)"), "{said:?}");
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

/// rsync 與它的 ssh 說的話裡有別人取的檔名：終端機會照著做的字元不照轉，寫成 rsync 自己的寫法（`\#033`）。兩條路（stdout、stderr）都一樣，其他的一字不差。
/// What rsync and its ssh say has file names in it that somebody else chose: what a terminal would act upon is not passed on but written the way rsync writes such bytes (`\#033`). On both ways out (stdout, stderr), and everything else to the letter.
#[test]
fn a_name_cannot_drive_the_terminal() {
    let odd = "clear\u{1b}[2J title\u{1b}]0;x\u{7} c1\u{9b}31m del\u{7f} back\u{8} turned\u{202e}txt";
    let tame = "clear\\#033[2J title\\#033]0;x\\#007 c1\\#302\\#23331m del\\#177 back\\#010 turned\\#342\\#200\\#256txt";
    for (args, mark) in [(&["-a"][..], "telepy>"), (&["-av"], "telepy>"), (&["-ai"], ">f+++++++++ ")] {
        // ssh 的話用 `\r\n` 結尾，那個留著；不成字的位元組也改寫。/ ssh ends its lines with `\r\n`, which stays; bytes that are no text are rewritten too.
        let complains = format!("<!rsync: send_files failed to open \"{odd}\": Permission denied (13)\ndebug1: a\ttab\r\nover\rwritten\n");
        let says = format!("sending incremental file list\nskipping non-regular file \"{odd}\"\n{mark}site/{odd}\n\r  5 100%  1.00kB/s  0:00:00 (xfr#1, to-chk=0/1)\n");
        let rig = scripted([complains.as_bytes(), b"rsync: readlink \"in\xe6\x9bvalid\" failed\n!>", says.as_bytes()].concat());
        let (code, said) = rig.telepy(&[args, &["site", "box:"]].concat(), &[]).end();
        // 終端機把 `\n` 寫成 `\r\n`。/ The terminal writes `\n` as `\r\n`.
        let said = said.replace("\r\r\n", "\n").replace("\r\n", "\n");
        assert_eq!(code, 0, "{args:?}: {said:?}");
        for bad in ["\u{1b}[2J", "\u{1b}]0;", "\u{7}", "\u{9b}", "\u{7f}", "\u{8}", "\rwritten", "\u{202e}", "\u{fffd}"] {
            assert!(!said.contains(bad), "{args:?}: {bad:?} reached the terminal: {said:?}");
        }
        let plain = strip(&said);
        assert!(plain.contains(&format!("skipping non-regular file \"{tame}\"\n")), "{args:?}: {said:?}");
        assert!(plain.contains(&format!("rsync: send_files failed to open \"{tame}\": Permission denied (13)\ndebug1: a\ttab\nover\\#015written\nrsync: readlink \"in\\#346\\#233valid\" failed\n")), "{args:?}: {said:?}");
        // 檔名那一行有人要才印。/ The line of a name only where it was asked for.
        assert_eq!(plain.contains(&format!("site/{tame}\n")), args != ["-a"], "{args:?}: {said:?}");
    }
}

/// GNU rsync 抱怨之前先在 stderr 換一行，為了結束它那一行數字；那一行沒印出來，空行也就不印。
/// Before GNU rsync complains it writes a line break to stderr, to end its line of numbers; that line was never printed, so neither is the empty one.
#[test]
fn a_complaint_halfway_brings_no_empty_line() {
    let rig = scripted("sending incremental file list\ntelepy>site/a\n\r  5  50%  1.00kB/s  0:00:01  @<!\nrsync: send_files failed to open \"b\": Permission denied (13)\n!>\r  10 100%  1.00kB/s  0:00:00 (xfr#1, to-chk=0/2)\n");
    let t = rig.telepy(&["-a", "site", "box:"], &[("CODE", "23")]);
    rig.wait_for("reached");
    t.wait_for("50%");
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    assert_eq!((code, unwiped(&said).replace('\r', "").as_str()), (23, "rsync: send_files failed to open \"b\": Permission denied (13)\n"), "{said:?}");
}
