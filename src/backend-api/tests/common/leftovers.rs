//! 測試不管怎麼結束，都不留下程式。lab 的裝置會真的跑起重連迴圈與它們的 ssh，那些是自己一組的背景程式；`Drop` 收得掉
//! 正常結束與斷言失敗的，收不掉整個測試程式被停掉的（Ctrl+C、逾時、`kill -9`）：那時沒有人會再執行 `Drop`，迴圈就一直
//! 重連到重開機為止。所以收尾交給另一個程式：它只等測試程式不見，再收掉暫存資料夾底下的程式與那些資料夾。
//! However a test run ends, no program of its stays. The lab's devices really start reconnecting loops and their ssh, as
//! background programs of their own; `Drop` ends them after a normal end or a failed assertion, but not when the whole
//! test program is stopped (Ctrl+C, a timeout, `kill -9`): nobody runs `Drop` then, and the loops reconnect until the next
//! reboot. So the tidying is another program's: it only waits until the test program is gone, then ends what runs from
//! its temporary directories and removes them.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

/// `$OWNER` 不見之後，`$LIST` 每一行是一個資料夾（只認絕對路徑：空行會配到所有程式）：指令列或環境變數（`HOME`…）提到它的
/// 程式，連同它們開的一起收（替身 `ssh` 裡的 `sleep` 看不出是誰的）。收到再也找不到為止：迴圈可能剛好又開了一個。
/// `PWD` 不算：有人剛好進到資料夾裡看，他的 shell 不是測試開的。macOS 不給看系統程式的環境變數，它們得靠指令列，或開它們的
/// 那個程式。
/// Once `$OWNER` is gone, each line of `$LIST` is a directory (absolute paths only: an empty line would match every
/// program): the programs that name it on their command line or in their environment (`HOME`…) are ended together with
/// what they started (the `sleep` in a stand-in `ssh` does not say whose it is). Until none is found: a loop may just have
/// started another. `PWD` does not count: the shell of somebody who went in to have a look is not the test's. macOS does not
/// show the environment of its own programs: those are known by their command line, or by what started them.
const KEEPER: &str = r#"
while kill -0 "$OWNER" 2> /dev/null; do sleep 1; done
for again in 1 2 3 4 5; do
  pids=$(ps axewwo pid=,ppid=,command= | awk -v self=$$ '
    NR == FNR { if ($0 ~ /^\/./) dirs[$0 "/"]; next }
    $1 !~ /^[0-9]+$/ || $1 == 1 || $1 == self { next }
    { parent[$1] = $2; gsub(/ (OLD)?PWD=[^ ]*/, ""); for (d in dirs) if (index($0, d)) { ours[$1]; break } }
    END {
      do { more = 0; for (p in parent) if (!(p in ours) && parent[p] in ours) { ours[p]; more = 1 } } while (more)
      for (p in ours) print p
    }' "$LIST" -)
  [ -n "$pids" ] || break
  kill -KILL $pids 2> /dev/null
done
while IFS= read -r dir; do rm -rf "$dir"; done < "$LIST"
rm -f "$LIST"
"#;

/// 等 `owner` 不見再收拾的程式。/ The program that tidies up once `owner` is gone.
pub fn keeper(owner: u32, list: &Path) -> Child {
    let mut c = Command::new("/bin/sh");
    // 自己一組：在終端機按 Ctrl+C、整組被收掉，都不關它的事。輸出不接：不然 `cargo test | tail` 會等到它也結束。
    // A group of its own: a Ctrl+C in the terminal, or the whole group being ended, is not about it. No output of ours: `cargo test | tail` would wait for its end too.
    c.args(["-c", KEEPER]).env("OWNER", owner.to_string()).env("LIST", list).current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    // SAFETY: between fork and exec only `fcntl`, which is async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            // macOS 開管子與「不給別的程式」是兩步，別的測試剛好在中間：它活得比每個測試都久，那條管子就等不到盡頭。
            // On macOS opening a pipe and keeping it from other programs are two steps, and another test may be between them:
            // this program outlives every test, so the end of that pipe would never come.
            for fd in 3..1024 {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    c.spawn().expect("run /bin/sh")
}

/// 一個暫存資料夾：測試程式結束時，從它底下跑起來的程式都收掉。/ A temporary directory: when the test program ends, whatever runs from it is ended.
pub fn tempdir() -> tempfile::TempDir {
    tempdir_in(&std::env::temp_dir())
}

/// 同 [`tempdir`]，放在 `base` 裡。/ Like [`tempdir`], inside `base`.
pub fn tempdir_in(base: &Path) -> tempfile::TempDir {
    static LIST: OnceLock<PathBuf> = OnceLock::new();
    let list = LIST.get_or_init(|| {
        let (_, list) = tempfile::NamedTempFile::new().unwrap().keep().unwrap();
        // 不等它：它在我們之後才結束。/ Not waited for: it ends after us.
        drop(keeper(std::process::id(), &list));
        list
    });
    let dir = tempfile::tempdir_in(base).unwrap();
    // 一次一行寫完：幾項測試一起跑。/ One write per line: tests run side by side.
    std::fs::OpenOptions::new().append(true).open(list).unwrap().write_all(format!("{}\n", dir.path().display()).as_bytes()).unwrap();
    dir
}
