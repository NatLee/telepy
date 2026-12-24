//! `telepy sftp` 自己的提示（`src/sftp/`）：編好的 `telepy` 在真的虛擬終端機裡，對著替身 `ssh` 與系統的 `sftp-server` 打字。
//! 會改東西的指令再叫系統的 `sftp` 做一次，兩台電腦上的東西要一樣。
//! `telepy sftp`'s own prompt (`src/sftp/`): the built `telepy` in a real pseudo-terminal, typed at, against the stand-in
//! `ssh` and the system's `sftp-server`. Commands that change something are done again by the system's `sftp`, and both
//! computers must then hold the same things.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::{symlink, MetadataExt};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod rig;
use rig::*;

/// 沒有暫存檔留在任何一邊（ssh 還連著）。/ No temporary file on either side (ssh is still connected).
fn no_temporary_file(rig: &Rig) {
    let left: Vec<String> = everything(rig, false).into_keys().filter(|n| n.contains(".part")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// `text` 裡 `what` 出現幾次。/ How many times `what` is in `text`.
fn times(text: &str, what: &str) -> usize {
    text.matches(what).count()
}

fn set_up() -> Rig {
    Rig::of("sftp")
}

fn furnish(rig: &Rig) {
    let w = |p: &str, text: &str, m: u32| {
        let p = rig.at(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        mode(&p, m);
    };
    for side in ["here", "dev"] {
        w(&format!("{side}/site/new.css"), "new", 0o644);
        w(&format!("{side}/site/old.css"), "old one", 0o600);
        w(&format!("{side}/site/資料/照片.jpg"), "a photo", 0o644);
        w(&format!("{side}/logs/a.log"), "a", 0o644);
        w(&format!("{side}/logs/b.log"), "bb", 0o755);
        w(&format!("{side}/notes.md"), side, 0o664);
        w(&format!("{side}/my file.txt"), "blank", 0o644);
        w(&format!("{side}/.hidden"), "h", 0o644);
        symlink("site", rig.at(side).join("current")).unwrap();
        symlink("nowhere", rig.at(side).join("dead")).unwrap();
        std::fs::create_dir(rig.at(side).join("empty")).unwrap();
    }
}

/// 兩邊各多一個資料夾 `name`，裡面有連結。/ One more folder `name` on both sides, with links in it.
fn links(rig: &Rig, name: &str) {
    for side in ["here", "dev"] {
        let folder = rig.at(side).join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("real.txt"), side).unwrap();
        for (to, link) in [("real.txt", "file"), ("../site", "folder"), ("nowhere", "gone"), ("..", "round")] {
            symlink(to, folder.join(link)).unwrap();
        }
    }
}

/// 兩台電腦上的東西；`times` = 檔案最後改的時間也算。/ What is on both computers; `times` = when files were last changed counts as well.
fn everything(rig: &Rig, times: bool) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for side in ["here", "dev"] {
        for (name, said) in tree(&rig.at(side)) {
            let changed = std::fs::symlink_metadata(rig.at(side).join(&name)).unwrap().mtime();
            out.insert(format!("{side}/{name}"), if times && !said.starts_with("link") { format!("{said} at {changed}") } else { said });
        }
    }
    out
}

/// 同一串指令，系統的 `sftp` 做一次、我們的提示做一次：之後兩台電腦上的東西（名稱、內容、權限）要一樣。
/// The same lines, done by the system's `sftp` and at our prompt: what is then on both computers (names, content, permissions) has to be the same.
#[test]
fn it_leaves_what_sftp_leaves() {
    let cases: &[&str] = &[
        "get notes.md",
        "get notes.md copy",
        "get notes.md empty",
        "get notes.md empty/copy",
        "get site/*.css",
        "get site/*.css empty",
        "get \"my file.txt\"",
        "get my\\ file.txt 'a b'",
        "get nothing",
        "get none*",
        "get site",
        "get -r site",
        "get -r site new",
        "get -r site empty",
        "get -R site/ empty",
        "get -r logs notes.md",
        "get current/new.css",
        "get dead",
        "get .h* copy",
        // 資料夾裡的連結不傳；指名的（與萬用字元找到的）才跟過去。/ Links inside a folder are left out; one that is named (or found by a wildcard) is followed.
        "get -r mixed",
        "get -r mixed empty",
        "get -r current new",
        "get -r * new2\nget -r c* empty",
        "cd mixed\nget -r *",
        "cd site\nget new.css\nlcd logs\nget old.css",
        "cd site/資料\nget 照片.jpg",
        "cd nowhere\nget notes.md copy",
        "put notes.md",
        "put notes.md copy",
        "put notes.md empty",
        "put notes.md nope/x",
        "put site/*.css",
        "put site/*.css empty",
        "put \"my file.txt\" 'a b'",
        "put nothing",
        "put site",
        "put -r site",
        "put -r site new",
        "put -r site empty",
        "put -r logs notes.md",
        "put current/new.css",
        "put dead",
        "put -r mixed",
        "put -r mixed empty",
        "put -r current new",
        "put -r c* empty",
        "lcd mixed\nput -r *",
        "lcd site\nput new.css\ncd logs\nput old.css",
        // `~` 後面接著字的只是名稱。/ A `~` with something right behind it is only a name.
        "mkdir ~a\nput notes.md ~a/x\ncd ~a\nget x ~b\nmkdir ~c\nrename x ~d\nchmod 600 ~d\ncd ~c",
        "mkdir a\nmkdir a/b\nrmdir a\nmkdir a\nrmdir a/b\nrmdir a",
        "mkdir nope/a",
        "mkdir \"a b\"\ncd \"a b\"\nput notes.md",
        "rmdir empty\nrmdir site\nrmdir notes.md",
        "rm notes.md\nrm nothing\nrm site\nrm dead\nrm current",
        "rm site/*",
        "rm *",
        "rm *.md\nrm none*",
        "rename notes.md n\nrename nothing x\nrename site s2",
        "rename notes.md \"my file.txt\"",
        "rename notes.md site\nrename notes.md site/there",
        "rename notes.md nope/x",
        "chmod 600 notes.md\nchmod 755 site/*\nchmod 700 site\nchmod 640 current/new.css\nchmod 600 nothing",
        "ln notes.md n2\nln nothing n3\nln notes.md logs",
        "ln -s notes.md n2\nsymlink site s\nln -s ../notes.md site/up\nln -s notes.md logs",
        "lmkdir x\nlcd x\nget notes.md\nlcd ..\nput x/notes.md site/back",
        "!mkdir y\nlcd y\n!touch z",
        "GET notes.md copy\nBYE",
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(lines) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (theirs, ours) = (set_up(), set_up());
                    for rig in [&theirs, &ours] {
                        furnish(rig);
                        links(rig, "mixed");
                    }
                    let sftp = theirs.sftp(&format!("{lines}\n"));
                    let mut t = Talk::begin(&ours, &[]);
                    let said: Vec<String> = lines.lines().filter(|l| *l != "BYE").map(|l| t.run(l)).collect();
                    let (code, _) = t.leave();
                    let (want, got) = (everything(&theirs, false), everything(&ours, false));
                    let differ: Vec<String> = want.keys().chain(got.keys()).collect::<std::collections::BTreeSet<_>>().into_iter().filter(|n| want.get(*n) != got.get(*n)).map(|n| format!("{n}: {:?}, sftp {:?}", got.get(n), want.get(n))).collect();
                    if code != 0 || !differ.is_empty() {
                        wrong.lock().unwrap().push(format!("{lines:?} exit {code}\n  {}\n  said: {said:?}\n  sftp said: {}{}", differ.join("\n  "), String::from_utf8_lossy(&sftp.stdout), String::from_utf8_lossy(&sftp.stderr)));
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// `-p`：時間與權限照來源的，兩個方向都跟系統的 `sftp` 一樣。/ `-p`: times and permissions as the source has them, both ways as the system's `sftp` leaves them.
#[test]
fn times_and_permissions_are_kept_when_asked() {
    for lines in ["get -p site/old.css", "get -rp site new", "get -rp site", "get -p logs/b.log notes.md", "put -p site/old.css", "put -Pr site new", "put -rp site", "put -p logs/b.log notes.md"] {
        let (theirs, ours) = (set_up(), set_up());
        for rig in [&theirs, &ours] {
            furnish(rig);
            // 兩邊的資料夾權限不同，其中一個還比 umask 寬。/ Folders with other permissions on either side, one of them wider than the umask.
            for (folder, m) in [("here/site", 0o700), ("dev/site", 0o775), ("here/site/資料", 0o777), ("dev/site/資料", 0o750)] {
                mode(&rig.at(folder), m);
            }
            // 開頭是別人的，看得出有沒有被改。/ Old times to begin with, so a change shows.
            let old = Command::new("find").args([rig.at("here"), rig.at("dev")]).args(["!", "-type", "l", "-exec", "touch", "-t", "202001020304.05", "{}", "+"]).status().unwrap();
            assert!(old.success());
        }
        let sftp = theirs.sftp(&format!("{lines}\n"));
        let mut t = Talk::begin(&ours, &[]);
        let said = t.run(lines);
        t.leave();
        let copied = |rig: &Rig| everything(rig, true).into_iter().filter(|(n, _)| !matches!(n.as_str(), "here" | "dev")).collect::<BTreeMap<_, _>>();
        assert_eq!(copied(&ours), copied(&theirs), "{lines}: {said}\nsftp said: {}", String::from_utf8_lossy(&sftp.stderr));
    }
}

/// 每個指令說的話：做成了多半不說話，做不成說得出真正的原因與該打什麼。/ What each command says: mostly nothing when it worked, and the real reason and what to type when it did not.
#[test]
fn what_is_said_at_the_prompt() {
    let rig = set_up();
    furnish(&rig);
    links(&rig, ".mixed");
    let home = std::fs::canonicalize(rig.at("dev")).unwrap().display().to_string();
    let here = std::fs::canonicalize(rig.at("here")).unwrap().display().to_string();
    let mut t = Talk::begin(&rig, &[]);
    let mut wrong = Vec::new();
    for (line, want) in [
        ("ls", "empty/   logs/   site/   current@   dead@   my file.txt   notes.md"),
        ("ls -r", "notes.md   my file.txt   dead@   current@   site/   logs/   empty/"),
        ("ls -1 site", "資料/\nnew.css\nold.css"),
        ("ls -a logs", "./   ../   a.log   b.log"),
        ("ls -S logs", "b.log   a.log"),
        ("ls empty", ""),
        ("ls s*", "site/"),
        ("ls logs/*", "logs/a.log   logs/b.log"),
        ("ls current", "資料/   new.css   old.css"),
        ("ls dead", "dead@"),
        ("ls .h*", ".hidden"),
        ("ls ~/logs/a.log", "logs/a.log"),
        ("ls nothing", "✗ nothing: it is not there"),
        ("ls none*", "✗ none*: it is not there"),
        ("pwd", &home),
        ("cd si*", ""),
        ("ls new.css ../logs", "✗ `ls` takes less than that: ls [-1afhlnrSt] [<path>]\n  A name with blanks goes in quotes; for several files use a wildcard such as *.log."),
        ("ls ..", "empty/   logs/   site/   current@   dead@   my file.txt   notes.md"),
        ("ls ../logs/*", "../logs/a.log   ../logs/b.log"),
        ("pwd", &format!("{home}/site")),
        ("cd", ""),
        ("cd current", ""),
        ("pwd", &format!("{home}/site")),
        ("cd ~", ""),
        ("cd *", "✗ *: several folders fit that: current, empty, logs, site"),
        ("cd n*", "✗ n*: not a folder"),
        ("cd *.*", "✗ *.*: no folder fits that"),
        ("cd notes.md", "✗ notes.md: not a folder"),
        ("cd nothing", "✗ nothing: it is not there"),
        ("get logs", "✗ logs is a folder. To copy it: `get -r logs`"),
        ("put 'my file.txt' logs/", "✓ sftp  my file.txt → box:~/logs/my file.txt (5 B)"),
        ("put site", "✗ site is a folder. To copy it: `put -r site`"),
        ("get -p logs 'a b'", "✗ logs is a folder. To copy it: `get -rp logs \"a b\"`"),
        ("put l* empty/x", "✗ logs is a folder. To copy it: `put -r logs empty/x`"),
        ("cd empty", ""),
        ("put logs ~/logs", "✗ logs is a folder. To copy it: `put -r logs ~/logs`"),
        ("get ~/logs", "✗ ~/logs is a folder. To copy it: `get -r ~/logs`"),
        ("rm ~/logs", "✗ ~/logs: a folder. To remove it once it is empty: `rmdir ~/logs`"),
        ("rmdir ~/'my file.txt'", "✗ ~/my file.txt: not a folder. To remove it: `rm ~/\"my file.txt\"`"),
        ("rename ~/logs/a.log ~/site", "✗ ~/site: a folder. To move it in there: `rename ~/logs/a.log ~/site/a.log`"),
        ("mkdir ./~", ""),
        ("rm ~*", "✗ ./~: a folder. To remove it once it is empty: `rmdir ./~`"),
        ("rmdir ./~", ""),
        ("put notes.md ./-x", "✓ sftp  notes.md → box:~/empty/./-x (4 B)"),
        ("rmdir -- -x", "✗ -x: not a folder. To remove it: `rm \"-x\"`"),
        ("rm \"-x\"", ""),
        ("cd", ""),
        ("get logs/*.log empty", "✓ sftp  logs/*.log → empty (2 files, 3 B)"),
        ("get nothing", "✗ nothing: it is not there"),
        ("get -r site", "✓ sftp  site → ./site (3 files, …"),
        ("lmkdir \"~\"", ""),
        ("put \"~\" empty", "✗ ./~ is a folder. To copy it: `put -r ./~ empty`"),
        ("get site \"~/in\"", "✗ site is a folder. To copy it: `get -r site ./~/in`"),
        ("get -r .mixed tmp", "✓ sftp  .mixed → tmp (3 B)\n  4 links inside left out, as sftp does; `telepy scp -r` follows links."),
        ("put -r .mixed tmp", "✓ sftp  .mixed → box:~/tmp (4 B)\n  4 links inside left out, as sftp does; `telepy scp -r` follows links."),
        ("mkdir site", "✗ site: it is already there"),
        ("mkdir a/b", "✗ a/b: the folder it should go into is not there"),
        ("mkdir a", ""),
        ("rmdir site", "✗ site: it is not empty"),
        ("rmdir 'my file.txt'", "✗ my file.txt: not a folder. To remove it: `rm \"my file.txt\"`"),
        ("rmdir a", ""),
        ("rm site", "✗ site: a folder. To remove it once it is empty: `rmdir site`"),
        ("rm nothing", "✗ nothing: it is not there"),
        ("rm logs/*.log", "✓ 2 files removed."),
        ("rm s*", "✗ site: a folder. To remove it once it is empty: `rmdir site`"),
        ("rm [ls]*", "✗ 0 of 2 files removed.\n  logs  a folder. To remove it once it is empty: `rmdir logs`\n  site  a folder. To remove it once it is empty: `rmdir site`"),
        ("rm *e*", "! 4 of 6 files removed.\n  empty  a folder. To remove it once it is empty: `rmdir empty`\n  site   a folder. To remove it once it is empty: `rmdir site`"),
        ("put notes.md", "✓ sftp  notes.md → box:~/notes.md (4 B)"),
        ("rename nothing x", "✗ nothing: it is not there"),
        ("rename notes.md site", "✗ site: a folder. To move it in there: `rename notes.md site/notes.md`"),
        ("rename notes.md a/b", "✗ a/b: the folder it should go into is not there"),
        ("rename site logs", "✗ logs: it is already there"),
        ("chmod 600 nothing", "✗ nothing: it is not there"),
        ("chmod 700 site", ""),
        ("chmod 644 site/*.css", "✓ 2 items changed."),
        ("ln notes.md site", "✗ site: it is already there"),
        ("ln -s x notes.md", "✗ notes.md: it is already there"),
        ("ln nothing y", "✗ nothing: it is not there"),
        ("lpwd", &here),
        ("lcd logs", ""),
        ("lpwd", &format!("{here}/logs")),
        ("lls -1", "a.log\nb.log"),
        ("lcd nothing", "✗ nothing: not a folder"),
        ("lcd ..", ""),
        ("lmkdir logs", "✗ logs: it is already there"),
        ("!echo $((6 * 7)); exit 3", "42\n  exit code 3"),
        ("!true", ""),
        ("mv a b", "✗ There is no command `mv` here. Did you mean `rename`?"),
        ("reget x", "✗ `reget` is not in this prompt. The system's sftp has it: `telepy sftp --plain box`"),
        ("get 'x", "✗ A quote is opened and never closed."),
        ("help nothing", "✗ There is no command `nothing` here. `help` lists them."),
        ("help reget", "✗ `reget` is not in this prompt. The system's sftp has it: `telepy sftp --plain box`"),
        ("help !", "!<command>\n  Run a command on this computer; `!` alone opens a shell"),
        ("", ""),
        ("# a note", ""),
    ] {
        let said = t.run(line);
        let right = match want.strip_suffix('…') {
            Some(start) => said.starts_with(start),
            None => said == want,
        };
        if !right {
            wrong.push(format!("{line}\n  said {said:?}\n  want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(t.run("ls -l").lines().any(|l| l.starts_with("drwx------  ") && l.ends_with("  site/")));
    let help = t.run("help");
    assert!(help.starts_with("Copy\n  get [-r] [-p] <path> [<local path>]  ") && help.contains("\n\nOn the device\n") && help.contains("Ctrl+C stops a copy without leaving."), "{help}");
    assert!(t.run("df").starts_with("Size "));
    let (code, said) = t.leave();
    assert_eq!(code, 0, "{said}");
    rig.nothing_left();
}

/// 傳到一半按 Ctrl+C：只停那一次。原本的檔案一字不差、沒有暫存檔；那之前先打好的不算數，之後打的照做；提示回來之後同一個指令再打一次就完整地傳好。
/// Ctrl+C halfway through a copy stops only that one: the old file is as it was and no temporary file stays; what was typed before it is given up, what is typed after it is done; and the same command typed again copies it whole.
#[test]
fn ctrl_c_stops_only_that_copy() {
    for (up, folder) in [(true, false), (false, false), (true, true), (false, true)] {
        let rig = set_up();
        let (from, to, verb) = if up { ("here", "dev", "put") } else { ("dev", "here", "get") };
        let (name, inside) = if folder { ("many", "many/big") } else { ("big", "big") };
        for side in [from, to] {
            std::fs::create_dir(rig.at(side).join("many")).unwrap();
        }
        rig.big(&format!("{from}/{inside}"));
        std::fs::write(rig.at(to).join(inside), "the old one").unwrap();
        let line = if folder { format!("{verb} -r {name}") } else { format!("{verb} {name}") };
        let mut t = Talk::begin(&rig, &[("MODE", "stall"), if up { HALF_UP } else { HALF_DOWN }]);
        t.halfway(&rig, &line);
        t.t.press("mkdir ahead\r");
        std::thread::sleep(Duration::from_millis(100));
        t.t.press("\u{3}");
        t.t.wait_for("Stopp");
        t.t.press("mkdir later\r");
        std::thread::sleep(Duration::from_millis(100));
        File::create(rig.at("go")).unwrap();
        t.t.wait_for("> mkdir later\r\n");
        let said = t.new();
        assert!(said.contains("- Stopped. The file was not copied.\r\n") && !said.contains("ahead"), "{line}: {said}");
        assert_eq!(t.answer("> mkdir later\r\n"), "", "{line}");
        assert!(rig.at("dev/later").is_dir(), "{line}");
        assert_eq!(rig.read(&format!("{to}/{inside}")), "the old one", "{line}");
        no_temporary_file(&rig);
        // 游標前面沒有留著先打好的字；裝置上也沒有照做。/ Nothing typed ahead is left before the cursor, and it was not done either.
        assert_eq!(t.run("ls ahead"), "✗ ahead: it is not there");
        let said = t.run(&line);
        assert!(said.contains(&format!("✓ sftp  {name} → ")), "{line}: {said}");
        assert!(rig.whole(&format!("{to}/{inside}")), "{line} again");
        no_temporary_file(&rig);
        assert_eq!(t.leave().0, 0);
        rig.nothing_left();
    }
}

/// 裝置一直不回答時，Ctrl+C 也不必等：第一次停下來收拾，再按一次就回到提示。之後它醒過來，下一個檔案照樣完整。
/// Even when the device stays silent Ctrl+C is not a wait: the first press stops and puts things right, another one brings the prompt back. Once the device wakes up, the next file arrives whole all the same.
#[test]
fn a_silent_device_does_not_keep_the_prompt() {
    let rig = set_up();
    rig.big("here/big");
    std::fs::write(rig.at("here/small"), "small").unwrap();
    let mut t = Talk::begin(&rig, &[("MODE", "stall"), HALF_UP]);
    t.halfway(&rig, "put big");
    t.t.press("\u{3}");
    t.t.wait_for("Stopping");
    let pressed = Instant::now();
    t.t.press("\u{3}");
    let said = t.answer("> put big\r\n");
    assert!(pressed.elapsed() < Duration::from_secs(2), "{:?}", pressed.elapsed());
    assert!(said.contains("- Stopped. The file was not copied."), "{said}");
    // 不回答的裝置：問它也停得下來，沒有問到的不亂說。/ A device that does not answer: a question can be stopped as well, and nothing is made up.
    t.ask("mkdir new");
    t.t.press("\u{3}");
    assert!(t.answer("> mkdir new\r\n").ends_with("- Stopped waiting for the answer. The device may still have done it."));
    t.ask("ls");
    t.t.press("\u{3}");
    assert!(t.answer("> ls\r\n").ends_with("- Stopped."));
    File::create(rig.at("go")).unwrap();
    assert_eq!(t.run("put small"), "✓ sftp  small → box:~/small (5 B)");
    assert!(t.run("put big").contains("✓ sftp  big → box:~/big ("));
    assert!(rig.whole("dev/big") && rig.read("dev/small") == "small");
    no_temporary_file(&rig);
    assert_eq!(t.leave().0, 0);
    rig.nothing_left();
}

/// 停下來的時候裝置卡住很久（磁碟忙不過來）：提示照樣回來，說的也是真的；它回神之後暫存檔就不見了。
/// A device that is stuck for long at the stop (its disk can't keep up): the prompt comes back all the same and what is said is true, and once the device is itself again the temporary file goes.
#[test]
fn a_stuck_device_removes_it_later() {
    let rig = set_up();
    rig.big("here/big");
    let mut t = Talk::begin(&rig, &[("MODE", "stall"), HALF_UP]);
    t.halfway(&rig, "put big");
    t.t.press("\u{3}");
    let said = t.answer("> put big\r\n");
    let part = said.rsplit_once("- Stopped. The file was not copied.\n  A temporary file may still be there: ~/").unwrap_or_else(|| panic!("{said}")).1;
    assert!(rig.at("dev").join(part).exists(), "{said}");
    File::create(rig.at("go")).unwrap();
    // 裝置照順序做：這個有了回答，前面的都做完了。/ The device goes in order: with this answered, all before it is done.
    assert_eq!(t.run("ls -1"), "");
    no_temporary_file(&rig);
    assert_eq!(t.leave().0, 0);
}

/// 傳的時候先打好的下一行：不印在進度中間，傳完就照著做。/ The next line typed during a copy: it is not printed amid the progress, and is done once the copy is over.
#[test]
fn what_is_typed_ahead_is_done_next() {
    let rig = set_up();
    rig.big("here/big");
    let mut t = Talk::begin(&rig, &[("MODE", "stall"), HALF_UP]);
    t.halfway(&rig, "put big");
    // Ctrl+\ 平常會讓程式當場死掉，留下不顯示字的終端機。/ Ctrl+\ usually kills a program on the spot, and the terminal would be left showing nothing that is typed.
    t.t.press("mkdir after\r\u{1c}ls -1\r");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!t.new().contains("mkdir"), "{}", t.new());
    File::create(rig.at("go")).unwrap();
    assert_eq!(t.answer("> ls -1\r\n"), "after/\nbig");
    assert_eq!(t.leave().0, 0);
    assert!(rig.whole("dev/big"));
}

/// 萬用字元刪到一半按 Ctrl+C：不再開始新的，說的數字就是真的刪掉的。/ Ctrl+C in the middle of removing by wildcard: no new one begins, and the number that is said is what was really removed.
#[test]
fn a_wildcard_stopped_halfway_says_how_many() {
    let rig = set_up();
    for n in 0..200 {
        std::fs::write(rig.at(&format!("dev/f{n:03}")), "x").unwrap();
    }
    // 一個刪除的請求大約 80 個位元組。/ A request to remove one takes about 80 bytes.
    let mut t = Talk::begin(&rig, &[("MODE", "stall"), ("AFTER", "6000")]);
    t.t.press("rm f*\r");
    rig.wait_for("reached");
    t.t.press("\u{3}");
    // 它收到了沒，畫面上看不出來。/ Nothing on screen tells that it was taken.
    std::thread::sleep(Duration::from_millis(500));
    File::create(rig.at("go")).unwrap();
    let said = t.answer("> rm f*\r\n");
    let gone = 200 - tree(&rig.at("dev")).len();
    assert!(gone > 0 && gone < 200, "{gone}: {said}");
    assert!(said.ends_with(&format!("- Stopped. {gone} of 200 files removed.")), "{gone}: {said}");
    assert_eq!(t.leave().0, 0);
}

/// 連線斷了：在提示上、在等回答、在傳檔，都只說一次，結束碼 255，終端機照原樣。/ The connection drops at the prompt, during a question, during a copy: said once each time, exit code 255, the terminal as it was.
#[test]
fn a_lost_connection_ends_it() {
    let lost = "✗ The connection to the device was lost.";
    let rig = set_up();
    let mut t = Talk::begin(&rig, &[("MODE", "drop")]);
    t.types("get some", "get some");
    File::create(rig.at("gone")).unwrap();
    let (code, said) = t.t.end();
    let said = shown(&said, 100, false);
    assert_eq!(code, 255, "{said:?}");
    // ssh 說的話印在打到一半的那一行上面。/ What ssh says goes above the line being typed.
    assert_eq!(said[2..], ["Connection to box closed by remote host.", "box:~> get some", lost], "{said:?}");
    rig.nothing_left();

    for (line, after, want) in [("ls", "60", ""), ("put big", HALF_UP.1, " The file was not copied."), ("get big", HALF_DOWN.1, " The file was not copied.")] {
        let rig = set_up();
        for side in ["here", "dev"] {
            rig.big(&format!("{side}/big"));
        }
        let mut t = Talk::begin(&rig, &[("MODE", "stall"), ("AFTER", after)]);
        t.t.press(&format!("{line}\r"));
        rig.wait_for("reached");
        std::thread::sleep(Duration::from_millis(100));
        File::create(rig.at("gone")).unwrap();
        let (code, said) = t.t.end();
        let screen = shown(&said, 100, false).join("\n");
        assert_eq!((code, times(&screen, lost)), (255, 1), "{line}: {screen}");
        assert!(screen.contains(&format!("{lost}{want}")) && screen.contains("client_loop") == false, "{line}: {screen}");
        assert_eq!(screen.contains("A temporary file may still be there: ~/.telepy-"), line == "put big", "{line}: {screen}");
        assert!(rig.whole("here/big") && rig.whole("dev/big"));
        rig.dir.path().join("here").read_dir().unwrap().flatten().for_each(|e| assert!(!e.file_name().to_string_lossy().contains(".part"), "{line}"));
    }
}

/// `kill` 與關掉視窗：在提示上、在傳檔、在 `!command`，終端機都照原樣，結束碼是那個訊號的，沒有 ssh 留著；傳到一半的照樣收拾乾淨。
/// `kill` and a closed window, at the prompt, during a copy and during a `!command`: the terminal as it was, that signal's exit code, no ssh left behind; a copy cut short is put away as well.
#[test]
fn a_signal_ends_it_cleanly() {
    for (signal, code) in [(libc::SIGTERM, 143), (libc::SIGHUP, 129)] {
        for line in ["", "!echo out; sleep 1", "put big", "get big"] {
            let rig = set_up();
            for side in ["here", "dev"] {
                rig.big(&format!("{side}/big"));
            }
            let after = if line == "get big" { HALF_DOWN } else { HALF_UP };
            let mut t = Talk::begin(&rig, &[("MODE", if line.ends_with("big") { "stall" } else { "" }), after]);
            match line {
                "" => t.types("half a", "half a"),
                "put big" | "get big" => t.halfway(&rig, line),
                _ => {
                    t.t.press(&format!("{line}\r"));
                    t.t.wait_for("\r\nout");
                }
            }
            t.t.signal(signal);
            if line.ends_with("big") {
                t.t.wait_for("Stopp");
                File::create(rig.at("go")).unwrap();
            }
            let (got, said) = t.t.end();
            let screen = shown(&said, 100, false).join("\n");
            assert_eq!(got, code, "{line}: {screen}");
            assert_eq!(times(&screen, "- Stopped. The file was not copied."), usize::from(line.ends_with("big")), "{line}: {screen}");
            assert!(!screen.contains("was lost"), "{line}: {screen}");
            assert!(rig.whole("here/big") && rig.whole("dev/big"));
            rig.nothing_left();
        }
    }
}

/// 登入是 ssh 的事：問密碼照它的樣子；登不進去、裝置沒有 SFTP，都說得清楚。/ Signing in is ssh's business: it asks for the password as it does; no way in, or no SFTP on the device, is told plainly.
#[test]
fn signing_in_is_left_to_ssh() {
    let connecting = "… Connecting to box as pi";
    let ask = || {
        let rig = set_up();
        let t = rig.telepy(&["box"], &[("MODE", "ask")]);
        t.wait_for("password: ");
        // 上面有一行說正在連到哪裡，不會動：這時候畫面是 ssh 的。/ Above it one line says where it is connecting, standing still: the screen is ssh's now.
        assert_eq!(shown(&t.text(), 100, false), [connecting, "pi@box's password:"]);
        (rig, t)
    };
    let (rig, mut t) = ask();
    t.stop_and_go_on();
    t.press("right\n");
    t.wait_for("Connected to box as pi.");
    t.press("pwd\rexit\r");
    let (code, said) = t.end();
    assert!(code == 0 && strip(&said).contains("> pwd\r\n/") && rig.log().contains("said right"), "{said}");
    rig.nothing_left();
    for (keys, signal, want) in [("\u{3}", 0, 130), ("", libc::SIGTERM, 143), ("", libc::SIGHUP, 129), ("wrong\n", 0, 255)] {
        let (rig, mut t) = ask();
        if signal != 0 { t.signal(signal) } else { t.press(keys) }
        let (code, said) = t.end();
        assert_eq!(code, want, "{keys:?} {said}");
        assert!(!said.contains("Connected") && !said.contains("ssh ended") && (want == 255) == rig.log().contains("said"), "{said}");
        // ssh 說的話前面不多一行空白：登入時終端機借給它，那不是「在背景」。/ No blank line before what ssh says: while it signs in it is lent the terminal, which is not "the background".
        assert!(!strip(&said).replace('\r', "").contains("\n\n"), "{keys:?} {said:?}");
        rig.nothing_left();
    }
    for (mode, want) in [
        ("refused", &["pi@box: Permission denied (publickey)."][..]),
        ("nosftp", &["✗ This device has no SFTP. `telepy scp` copies to and from it with an older protocol, and", "  `telepy ssh box` opens a shell."]),
    ] {
        let rig = set_up();
        let (code, said) = rig.telepy(&["box"], &[("MODE", mode)]).end();
        assert_eq!((code, shown(&said, 100, false)), (255, [&[connecting], want].concat().iter().map(|l| l.to_string()).collect()), "{mode}");
    }
}

/// 裝置的 SFTP 很舊：做不到的說得出來，也說得出該打什麼。/ A device with an old SFTP: what it can't do is said, and what to type instead.
#[test]
fn a_device_with_an_old_sftp() {
    let rig = set_up();
    furnish(&rig);
    let mut t = Talk::begin(&rig, &[("MODE", "old")]);
    for (line, want) in [
        ("df", "✗ This device does not tell over SFTP how full its disk is."),
        ("ln notes.md n2", "✗ This device can't give a file a second name over SFTP. A symbolic link does nearly the same: `ln -s notes.md n2`"),
        ("rename notes.md site/new.css", "✗ site/new.css: it is already there"),
        ("rename notes.md n", ""),
        ("cd ~/site", ""),
        ("put notes.md ~", "✓ sftp  notes.md → box:~/notes.md (4 B)"),
        ("put notes.md ~", "✓ sftp  notes.md → box:~/notes.md (4 B)"),
        ("get ~/notes.md back", "✓ sftp  ~/notes.md → back (4 B)"),
    ] {
        assert_eq!(t.run(line).split_whitespace().collect::<Vec<_>>().join(" "), want.split_whitespace().collect::<Vec<_>>().join(" "), "{line}");
    }
    assert_eq!(t.leave().0, 0);
}

/// 按鍵：改正在打的那一行、叫回之前的、補名稱。/ Keys: editing the line, bringing earlier ones back, completing names.
#[test]
fn keys_at_the_prompt() {
    let rig = set_up();
    furnish(&rig);
    std::fs::write(rig.at("here/only here.txt"), "h").unwrap();
    let mut t = Talk::begin(&rig, &[]);
    let (left, right, up, down, home, end, delete) = ("\u{1b}[D", "\u{1b}[C", "\u{1b}[A", "\u{1b}[B", "\u{1b}[H", "\u{1b}[F", "\u{1b}[3~");
    t.types("lz", "lz");
    t.types(&format!("{left}{delete}s sitf"), "ls sitf");
    t.types("\u{7f}e", "ls site");
    t.types(&format!("{home}{right}{right} -1{end}/"), "ls -1 site/");
    assert_eq!({ t.t.press("\r"); t.answer("> ls -1 site/\r\n") }, "資料/\nnew.css\nold.css");
    t.run("pwd");
    // 打到一半的留著，下箭頭回得來。/ A half-typed line is kept: the down arrow brings it back.
    t.types("get no", "get no");
    t.types(up, "pwd");
    t.types(up, "ls -1 site/");
    t.types(&format!("{down}{down}"), "get no");
    t.types("\t", "get notes.md ");
    t.types("\u{15}", "");
    t.types("he\t", "help ");
    t.types("\u{17}cd s\t", "cd site/");
    t.types("\t", "cd site/資料/");
    t.types("\u{17}", "cd ");
    t.types("\u{15}get my\t", "get my\\ file.txt ");
    t.types("\u{15}get \"my\t", "get \"my file.txt\" ");
    t.types("\u{15}put on\t", "put only\\ here.txt ");
    // 補不下去：列出來，那一行留著。/ Nothing to add: they are listed, and the line stays.
    t.types("\u{15}get site/", "get site/");
    t.t.press("\t");
    t.t.wait_for("new.css   old.css   資料/");
    t.types("n\t", "get site/new.css ");
    // 指到資料夾的連結也算資料夾。/ A link to a folder counts as one.
    t.types("\u{15}cd c\t", "cd current/");
    // Ctrl+C 清掉那一行；空的時候說怎麼走。/ Ctrl+C clears the line, and says how to leave when it is empty.
    t.t.press("\u{3}");
    assert_eq!(t.answer("> cd current/^C\r\n"), "");
    t.t.press("\u{3}");
    assert_eq!(t.answer("> ^C\r\n"), "  `exit` or Ctrl+D leaves.");
    assert_eq!(t.run("pwd"), std::fs::canonicalize(rig.at("dev")).unwrap().display().to_string(), "the line that was dropped is not done");
    t.t.press("\u{4}");
    let (code, said) = t.t.end();
    assert_eq!(code, 0, "{said}");
    rig.nothing_left();
}

/// 裝置還沒回答 Tab 就繼續打：補好了才輪到那些字，照打的順序；Ctrl+C 不等。/ Typing on before the device has answered Tab: once the name is completed it is their turn, in the order typed; Ctrl+C does not wait.
#[test]
fn what_is_typed_after_tab_waits_for_it() {
    let listed = ("*.css\rpwd\r", "> ls site/*.css\r\nsite/new.css   site/old.css\r\n");
    for (put_away, (rest, want)) in [(false, listed), (true, listed), (false, ("/x\u{3}", "> ls si^C\r\n"))] {
        let rig = set_up();
        furnish(&rig);
        // 登入問的不到 60 個位元組，再來就是 Tab 問的。/ Signing in asks with fewer than 60 bytes; what comes next is Tab's question.
        let mut t = Talk::begin(&rig, &[("MODE", "stall"), ("AFTER", "60")]);
        t.t.press("ls si\t");
        rig.wait_for("reached");
        if put_away {
            t.t.stop_and_go_on();
        }
        t.t.press(rest);
        let stopped = rest.ends_with('\u{3}');
        if stopped {
            t.t.wait_for(want);
        } else {
            std::thread::sleep(Duration::from_millis(200));
            assert!(!t.new().contains('*'), "{}", t.new());
        }
        File::create(rig.at("go")).unwrap();
        t.t.wait_for(want);
        let home = std::fs::canonicalize(rig.at("dev")).unwrap().display().to_string();
        assert_eq!(if stopped { t.run("pwd") } else { t.answer("> pwd\r\n") }, home);
        assert_eq!(t.leave().0, 0);
    }
}

/// 名稱是別人取的：控制碼不會原樣印出來，Tab 也不補它。/ Names are other people's: control codes in them are never printed as they are, and Tab does not complete to them.
#[test]
fn hostile_names_are_harmless() {
    let rig = set_up();
    let bad = "\u{1b}]0;owned\u{7}";
    for side in ["here", "dev"] {
        for name in [bad.to_string(), "new\nline".into(), "ok".into(), format!("{}.txt", "長".repeat(80))] {
            std::fs::write(rig.at(side).join(name), "x").unwrap();
        }
        std::fs::create_dir(rig.at(side).join("dir\u{1b}[2J")).unwrap();
    }
    let mut t = Talk::begin(&rig, &[]);
    // 補得到的只有打得出來的那兩個。/ Only the two that can be typed are completed to.
    t.types("rm n\t\t", "rm n");
    t.types("\u{15}get o\t", "get ok ");
    t.types("\u{15}cd \t\t", "cd ");
    t.t.press("\u{15}get \t");
    t.t.wait_for("\nok\r\n長長");
    t.t.press("\u{15}pwd\r");
    t.answer("> pwd\r\n");
    for line in ["ls", "ls -l", "ls *", "get *", "put *", "get dir*", "put dir*", "rm new*", "rm dir*", "cd dir*", "pwd", "cd", "rm *", "ls"] {
        t.run(line);
    }
    let (_, said) = t.leave();
    assert!(!said.contains(bad) && !said.contains("\u{1b}]") && !said.contains("\u{1b}[2J") && !said.contains('\u{7}'), "{said:?}");
}

/// 名稱不是文字的（只有 Linux 存得了）：萬用字元碰到它就說為什麼、該用什麼，其他的照做；系統的 `sftp` 刪得掉它。
/// A name that is not text (only Linux can store one): a wildcard that meets it says why and what to use instead, and the others are done; the system's `sftp` can remove it.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_text() {
    let rig = set_up();
    let name = |bytes: &[u8]| rig.at("dev").join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes));
    std::fs::write(name(b"caf\xe9.txt"), "x").unwrap();
    std::fs::write(name(b"tea.txt"), "x").unwrap();
    let mut t = Talk::begin(&rig, &[]);
    let instead = "  With --plain the system's sftp is used: it can handle names that are not UTF-8.";
    for (line, want) in [
        ("chmod 600 *", format!("! 1 of 2 items changed.\n  caf\u{fffd}.txt  its name is not UTF-8\n{instead}")),
        ("rm *", format!("! 1 of 2 files removed.\n  caf\u{fffd}.txt  its name is not UTF-8\n{instead}")),
        ("rm c*", format!("✗ caf\u{fffd}.txt: its name is not UTF-8\n{instead}")),
        ("get *", format!("✗ caf\u{fffd}.txt: its name is not UTF-8\n{instead}")),
    ] {
        assert_eq!(t.run(line), want, "{line}");
    }
    t.leave();
    assert!(name(b"caf\xe9.txt").exists() && !name(b"tea.txt").exists());
    let gone = rig.sftp("rm c*\n");
    assert!(!name(b"caf\xe9.txt").exists(), "{}", String::from_utf8_lossy(&gone.stderr));
}

/// 各種視窗：提示那一行從不折到第二行，拉窄拉寬之後也只有一行；寬的字、比視窗長的行都一樣。
/// Windows of all kinds: the prompt's line never folds, and there is just one of it after the window was made narrower or wider; with wide characters and lines longer than the window as well.
#[test]
fn the_line_fits_every_window() {
    let long = "get 資料/去年夏天在北海道拍的照片與影片/第一天/照片.jpg downloads/照片";
    // 每按一個鍵重畫一次：提示印兩遍，最後是這個碼。等到第 `keys` 個鍵也畫好、最後一行有 `last`，回整個畫面。
    // Every key draws the line once: the prompt twice, and this code at the end. Waits until that is done for key number `keys` and `last` is on the last line; returns the whole screen.
    let screen = |t: &Talk, cols: u16, keys: usize, last: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let said = t.t.text();
            if said.ends_with("\u{1b}[?7h") && times(&strip(&said), "box:") >= 2 * (1 + keys) {
                let now = shown(&said, usize::from(cols), false);
                if now.last().unwrap().contains(last) {
                    return now;
                }
            }
            assert!(Instant::now() < end, "{cols}, {keys}: {said:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let keys = long.chars().count();
    for cols in [120u16, 80, 40, 20, 10] {
        // 最窄的只剩游標，看不到打的字。/ In the narrowest one only the cursor is left, and nothing typed is seen.
        let (its_end, its_start) = if cols > 10 { ("loads/照片", "> get 資料/") } else { ("", "") };
        let rig = set_up();
        furnish(&rig);
        let mut t = Talk::with(rig.telepy_on(&["box"], &[], "", window(cols, 24)), "box");
        let greeting = screen(&t, cols, 0, "").len();
        for (press, keys, last) in [(long, keys, its_end), ("\u{1b}[H", keys + 1, its_start)] {
            t.t.press(press);
            let now = screen(&t, cols, keys, last);
            assert_eq!(now.len(), greeting, "{cols}: {now:#?}");
        }
        // 拉寬之後重畫一次，還是一行。/ Made wider it is drawn once more, still one line.
        t.t.resize(140, 24);
        let now = screen(&t, 140, keys + 2, &format!("> {long}"));
        assert_eq!(now.iter().filter(|l| l.contains("get 資料")).count(), 1, "{cols}: {now:#?}");
        t.t.press("\u{3}");
        t.answer(&format!("{long}^C\r\n"));
        assert_eq!(t.leave().0, 0);
    }
}

/// `Ctrl+Z`：停著的時候終端機是 shell 的、照原樣；`fg` 回來，提示重畫，打的字照樣一鍵一鍵來，中間在 shell 打過別的也一樣。在提示上、在傳檔都一樣；停著的時候被結束也不留下什麼。
/// `Ctrl+Z`: while it is stopped the terminal is the shell's, as it was; after `fg` the prompt is drawn again and keys come one by one as before, also when something was typed at the shell meanwhile. The same at the prompt and during a copy; ended while stopped, it leaves nothing behind.
#[test]
fn ctrl_z_gives_the_terminal_back() {
    for (halfway, then) in [(false, "fg"), (true, "fg"), (false, "fg later"), (true, "fg later"), (false, "kill"), (true, "bg"), (false, "bg")] {
        let rig = set_up();
        rig.big("here/big");
        let mut t = rig.telepy_in_shell(&["box"], &[("MODE", if halfway { "stall" } else { "drop" }), HALF_UP, ("THEN", then)]);
        t.wait_for("Connected to box as pi.");
        t.wait_for("box:~> ");
        t.press(if halfway { "put big\rmkdir next\r" } else { "help l" });
        if halfway {
            rig.wait_for("reached");
            t.wait_for("%");
        } else {
            t.wait_for("> help l");
        }
        t.press("\u{1a}");
        t.wait_for("prompt> ");
        let what = format!("halfway {halfway}, {then}");
        if then != "kill" {
            std::thread::sleep(Duration::from_millis(600));
            let after = t.text().split_once("prompt> ").unwrap().1.to_string();
            assert_eq!(after, "", "{what}: something was drawn over the shell's prompt");
            File::create(rig.at("go")).unwrap();
            if then == "fg later" {
                if halfway {
                    t.wait_for("✓ sftp  big → box:~/big (");
                    // 結果不接在 shell 那一行後面：先換一行。/ The result does not land behind what is on the shell's line: a new line first.
                    assert!(strip(t.text().split_once("prompt> ").unwrap().1).starts_with("\r\n✓ sftp"), "{what}: {:?}", t.text());
                }
                // 等它在背景裡走到提示。/ Until it has come to its prompt in the background.
                std::thread::sleep(Duration::from_millis(500));
                assert!(!strip(t.text().split_once("prompt> ").unwrap().1).contains("box:~> "), "{what}: the prompt was drawn over the shell's: {:?}", t.text());
                assert!(!rig.at("dev/next").exists(), "{what}: the next line was done in the background");
                t.press("date\r");
                t.wait_for("the shell got date");
            }
            File::create(rig.at("front")).unwrap();
        }
        if then.starts_with("fg") {
            if halfway {
                t.wait_for("> mkdir next\r\n");
                let end = Instant::now() + Duration::from_secs(10);
                while !strip(&t.text()).ends_with("> ") {
                    assert!(Instant::now() < end, "{what}: no prompt {:?}", t.text());
                    std::thread::sleep(Duration::from_millis(10));
                }
                t.press("lz\u{7f}s -1 bi\t\r");
                t.wait_for("> ls -1 big \r\nbig");
                assert!(rig.at("dev/next").is_dir(), "{what}");
            } else {
                let end = Instant::now() + Duration::from_secs(10);
                while !t.text().split_once("prompt> ").unwrap().1.contains("help l") {
                    assert!(Instant::now() < end, "{what}: not drawn again {:?}", t.text());
                    std::thread::sleep(Duration::from_millis(10));
                }
                t.press("s\r");
                t.wait_for("List a folder");
            }
            t.press("exit\r");
        }
        if then == "bg" && !halfway {
            // 在背景裡斷線：說一聲就結束，提示那一行不畫到 shell 的畫面上。/ The connection drops in the background: that is said, and nothing of the prompt lands on the shell's screen.
            File::create(rig.at("gone")).unwrap();
            let (code, said) = t.end();
            assert_eq!(code, 255, "{said:?}");
            let after = strip(said.split_once("prompt> ").unwrap().1).replace('\r', "");
            assert!(after.starts_with("\nConnection to box closed by remote host.\n✗ The connection to the device was lost.\n\nwhile stopped: "), "{after:?}");
            continue;
        }
        if then == "bg" {
            // 傳完了，提示要讀鍵盤：背景裡讀不到，停在那裡等 `fg`。/ The copy is over and the prompt wants the keyboard, which the background does not have: it waits there for `fg`.
            let end = Instant::now() + Duration::from_secs(20);
            while !rig.whole("dev/big") {
                assert!(Instant::now() < end, "{what}: the copy did not go on");
                std::thread::sleep(Duration::from_millis(20));
            }
            continue;
        }
        let (code, said) = t.end();
        assert_eq!(code, if then == "kill" { 143 } else { 0 }, "{what}: {said:?}");
        let stopped = said.split_once("while stopped: ").unwrap().1.lines().next().unwrap();
        for flag in ["echo", "icanon", "isig", "icrnl"] {
            assert!(stopped.split([' ', ';']).any(|w| w == flag), "{what}: without {flag} while stopped: {stopped}");
        }
        assert!(said.contains("in front: the shell's") || then.starts_with("fg"), "{what}: {said:?}");
        rig.nothing_left();
    }
}

/// 傳到一半停住（`Ctrl+Z`，或別人的 `kill -STOP`）、放到背景、再 `fg`，還沒傳完：打的字照樣不印在進度中間，傳完就照著做。那個 `fg` 不一定有訊號。
/// Stopped halfway through a copy (`Ctrl+Z`, or somebody's `kill -STOP`), sent to the background and back with `fg` before it is over: what is typed still does not land in the progress, and is done after the copy. That `fg` need not come with a signal.
#[test]
fn a_copy_brought_back_keeps_the_terminal() {
    for from_outside in [false, true] {
        let rig = set_up();
        rig.big("here/big");
        let mut t = rig.telepy_in_shell(&["box"], &[("MODE", "stall"), HALF_UP, ("THEN", "fg")]);
        t.wait_for("box:~> ");
        t.press("put big\r");
        rig.wait_for("reached");
        t.wait_for("%");
        if from_outside {
            t.signal(libc::SIGSTOP);
        } else {
            t.press("\u{1a}");
        }
        t.wait_for("prompt> ");
        File::create(rig.at("front")).unwrap();
        t.wait_until_silent();
        t.press("mkdir next\r");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!t.text().contains("mkdir"), "{from_outside}: {:?}", t.text());
        File::create(rig.at("go")).unwrap();
        t.wait_for("> mkdir next\r\n");
        t.press("exit\r");
        let (code, said) = t.end();
        assert_eq!(code, 0, "{from_outside}: {said:?}");
        assert!(rig.whole("dev/big") && rig.at("dev/next").is_dir(), "{from_outside}: {said:?}");
        rig.nothing_left();
    }
}

/// `!`：這台電腦的 shell 用完，提示照樣讀得到鍵盤；它自己的 Ctrl+C 只停那個指令。/ `!`: once this computer's shell is done the prompt has its keyboard back; Ctrl+C during a command there stops only that command.
#[test]
fn a_shell_of_this_computer() {
    for shell in ["/bin/sh", "/bin/bash", "/bin/zsh"].into_iter().filter(|s| std::path::Path::new(s).exists()) {
        let rig = set_up();
        for quiet in [".zshrc", ".bashrc"] {
            std::fs::write(rig.at("home").join(quiet), "").unwrap();
        }
        let mut t = Talk::begin(&rig, &[("SHELL", shell), ("PS1", "outside> "), ("BASH_SILENCE_DEPRECATION_WARNING", "1")]);
        // 等它的提示出來才打下一行，不然那個提示會印在打的字後面；長什麼樣子每種 shell 不同。/ Each line is typed once its prompt is there, or that prompt lands behind it; what it looks like differs from shell to shell.
        let prompted = |after: &str| after.rsplit(['\r', '\n']).next().is_some_and(|last| ["> ", "$ ", "% ", "# "].iter().any(|end| last.ends_with(end)));
        for (line, typed) in [("!\r", "> !\r\n"), ("echo $((6 * 7)) > made\r", "> made\r")] {
            t.t.press(line);
            let end = Instant::now() + Duration::from_secs(20);
            while !t.new().split_once(typed).is_some_and(|(_, after)| prompted(after)) {
                assert!(Instant::now() < end, "{shell}: {:?}", t.new());
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        t.t.press("exit 3\r");
        t.answer("exit 3\r");
        assert_eq!(rig.read("here/made"), "42\n", "{shell}");
        assert_eq!(t.run("lls -1"), "made", "{shell}");
        t.start("!sleep 30; echo no");
        std::thread::sleep(Duration::from_millis(300));
        t.t.press("\u{3}");
        assert!(!t.answer("> !sleep 30; echo no\r\n").contains("no\n"), "{shell}");
        assert_eq!(t.run("lls -1"), "made", "{shell}");
        assert_eq!(t.leave().0, 0);
        rig.nothing_left();
    }
}

/// 沒有人在打字、終端機做不到、或明說要系統的：照舊是系統的 `sftp`，參數一字不差。/ Nobody types, the terminal can't show it, or the system's was asked for: the system's `sftp` as before, its arguments to the letter.
#[test]
fn everything_else_is_still_the_systems_sftp() {
    for (args, more, to, extra) in [
        (vec!["--plain", "box"], ("TERM", "xterm"), "", ""),
        (vec!["--ssh-opt=-l100", "--ssh-opt=-C", "box"], ("TERM", "xterm"), "", " -l100 -C"),
        (vec!["box"], ("TERM", "dumb"), "", ""),
        (vec!["box"], ("LC_ALL", "zh_TW.Big5"), "", ""),
        (vec!["box"], ("TERM", "xterm"), "< /dev/null", ""),
        (vec!["box"], ("TERM", "xterm"), "> out", ""),
        (vec!["box"], ("TERM", "xterm"), "2> out", ""),
    ] {
        let rig = set_up();
        script(&rig.at("bin/sftp"), "#!/bin/sh\necho \"sftp $*\" >> \"$RIG/log\"\nexit 7\n");
        let (code, said) = rig.telepy_on(&args, &[more], to, window(100, 24)).end();
        let conf = std::fs::read_dir(rig.at("home/ssh")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".conf")).unwrap().path();
        assert_eq!((code, rig.log().trim(), unwiped(&said).trim()), (7, format!("sftp -F {}{extra} box-pi", conf.display()).as_str(), ""), "{args:?} {more:?} {to}");
    }
    // 指令從管線來：系統的那一個照做。/ Commands from a pipe: the system's does them.
    let rig = set_up();
    std::fs::write(rig.at("dev/a"), "a").unwrap();
    let mut c = Command::new("/bin/sh");
    rig.env(&mut c);
    let sftp = Command::new("/bin/sh").args(["-c", "command -v sftp"]).output().unwrap();
    script(&rig.at("bin/sftp"), &format!("#!/bin/sh\nshift 2\nexec {} -F /dev/null -S \"$RIG/bin/ssh\" \"$@\"\n", String::from_utf8_lossy(&sftp.stdout).trim()));
    c.args(["-c", "printf 'get a b\\n' | exec \"$@\"", "sh", env!("CARGO_BIN_EXE_telepy"), "sftp", "--no-check", "box"]).stdin(Stdio::null());
    let out = c.output().unwrap();
    assert!(out.status.success() && rig.read("here/b") == "a", "{out:?}");
}
