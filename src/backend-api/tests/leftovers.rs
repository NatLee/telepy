//! 測試自己不留下程式（`common/leftovers.rs`）。/ The tests leave no program of their own behind (`common/leftovers.rs`).

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};

use crate::common::{leftovers::keeper, wait};

/// 測試程式被 `kill -9` 時：它起的迴圈、迴圈開的程式（指令列上看不出是誰的）與資料夾一起不見，別人的照跑。
/// The test program is `kill -9`ed: the loop it started goes, with what that loop runs (whose command line does not say whose it is) and its directory; somebody else's goes on.
#[tokio::test]
async fn nothing_is_left_when_the_test_program_is_killed() {
    let top = tempfile::tempdir().unwrap();
    let list = top.path().join("list");
    let looping = |name: &str| {
        let dir = top.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("loop.sh"), "cd \"$(dirname \"$0\")\"\nsleep 600 &\necho $! > child.new; mv child.new child\nwait\n").unwrap();
        (Command::new("/bin/sh").arg(dir.join("loop.sh")).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap(), dir)
    };
    let ((mut ours, dir), (mut others, theirs)) = (looping("ours"), looping("theirs"));
    // 空行不能變成「所有程式」。/ An empty line must not come to mean every program.
    std::fs::write(&list, format!("\n{}\n", dir.display())).unwrap();
    let mut owner = Command::new("sleep").arg("600").spawn().unwrap();
    let mut keeper = keeper(owner.id(), &list);
    let mut children = Vec::new();
    for of in [&dir, &theirs] {
        let child = wait::some("the loop's program", wait::LIMIT, async || std::fs::read_to_string(of.join("child")).ok()).await;
        children.push(child.trim().parse::<i32>().unwrap());
    }
    let (our_child, their_child) = (children[0], children[1]);
    // SAFETY: signal 0 only asks whether the program is there.
    let runs = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let early = ours.try_wait().unwrap();
    owner.kill().unwrap();
    owner.wait().unwrap();
    wait::until("the keeper has tidied up", wait::LIMIT, || keeper.try_wait().unwrap().is_some()).await;
    let gone = wait::some("the loop is ended", wait::LIMIT, async || ours.try_wait().unwrap()).await;
    let stays = others.try_wait().unwrap();
    let their_child_stays = runs(their_child);
    // SAFETY: the program this test's own loop started.
    unsafe { libc::kill(their_child, libc::SIGKILL) };
    others.kill().unwrap();
    others.wait().unwrap();
    assert!(early.is_none(), "nothing is ended while the test program runs: {early:?}");
    assert_eq!(gone.signal(), Some(libc::SIGKILL));
    wait::until("what the loop ran is gone too", wait::LIMIT, || !runs(our_child)).await;
    assert!(!dir.exists() && !list.exists(), "the directory and the list are gone");
    assert!(stays.is_none() && their_child_stays && theirs.exists(), "another program's loop is left alone: {stays:?}");
}
