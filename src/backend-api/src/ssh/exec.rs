//! 在 SSH 連線上跑一個指令（exec channel、無 PTY）：逾時送 KILL 並關 channel，stdout / stderr 各自保留頭尾。
//! AI session（`ai/`）與區網探索（`lan/`）共用。
//! Run one command over an SSH connection (exec channel, no PTY) with a timeout and head/tail output capture.

use crate::util::TimeMath;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg, Sig};

use super::device::ClientHandler;

/// 收到 exit-status 後等 channel close 的時間。/ How long to wait for the close after the exit status.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// 保留開頭 1/4 與結尾 3/4 的輸出（log 的結尾通常最有用），中間丟掉並註明。
/// Keeps the first quarter and the last three quarters of a stream within the budget.
pub struct HeadTail {
    cap_head: usize,
    cap_tail: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub text: String,
    pub bytes: u64,
    pub truncated: bool,
}

impl HeadTail {
    pub fn new(budget: usize) -> Self {
        let cap_head = budget / 4;
        Self { cap_head, cap_tail: budget.saturating_sub(cap_head), head: Vec::new(), tail: VecDeque::new(), total: 0 }
    }
    pub fn push(&mut self, mut data: &[u8]) {
        self.total = self.total.saturating_add(data.len() as u64);
        if self.head.len() < self.cap_head {
            let n = self.cap_head.saturating_sub(self.head.len()).min(data.len());
            let (first, rest) = data.split_at_checked(n).unwrap_or((data, &[]));
            self.head.extend_from_slice(first);
            data = rest;
        }
        self.tail.extend(data);
        while self.tail.len() > self.cap_tail {
            let excess = self.tail.len().saturating_sub(self.cap_tail);
            self.tail.drain(..excess);
        }
    }
    pub fn finish(self) -> Captured {
        let kept = self.head.len().saturating_add(self.tail.len()) as u64;
        let truncated = self.total > kept;
        let mut bytes = self.head;
        if truncated {
            bytes.extend_from_slice(format!("\n[… {} bytes omitted …]\n", self.total.saturating_sub(kept)).as_bytes());
        }
        bytes.extend(self.tail);
        Captured { text: String::from_utf8_lossy(&bytes).into_owned(), bytes: self.total, truncated }
    }
}

#[derive(Debug, Clone)]
pub struct ExecResult {
    pub exit_code: Option<u32>,
    pub signal: Option<String>,
    pub timed_out: bool,
    pub duration: Duration,
    pub stdout: Captured,
    pub stderr: Captured,
}

/// 把 `content` 分段寫到裝置的 `path`（POSIX sh；`printf '%s'`，第一段 `>` 其餘 `>>`，`umask 077`），回傳要依序執行的指令，
/// 每道都在 [`MAX_COMMAND`] 以內。給不是「腳本」的檔案用（authorized_keys）；腳本用 [`script_invocation`]。
/// The commands that write `content` to `path` in pieces (first `>`, then `>>`, under `umask 077`), each within
/// [`MAX_COMMAND`]. For files that are not scripts (authorized_keys); scripts use [`script_invocation`].
pub fn upload_commands(path: &str, content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut piece = String::new();
    let mut first = true;
    let flush = |piece: &mut String, first: &mut bool, out: &mut Vec<String>| {
        out.push(format!("umask 077; printf '%s' {} {} {}", sh_quote(piece), if *first { ">" } else { ">>" }, sh_quote(path)));
        *first = false;
        piece.clear();
    };
    for ch in content.chars() {
        piece.push(ch);
        if piece.len().saturating_add(piece.matches('\'').count().saturating_mul(3)) >= MAX_COMMAND - 200 {
            flush(&mut piece, &mut first, &mut out);
        }
    }
    if !piece.is_empty() || first {
        flush(&mut piece, &mut first, &mut out);
    }
    out
}

/// 送不出去：期限內裝置那頭沒有收。/ Could not be sent: the device's side took nothing in time.
#[derive(Debug, thiserror::Error)]
#[error("timed out sending {0}")]
struct SendTimedOut(&'static str);

/// 裝置一直沒有回應（開不了 channel，或送不出去）：不是拒絕。/ The device never responded (no channel opened, or nothing
/// could be sent): not a refusal.
pub fn no_response(e: &anyhow::Error) -> bool {
    super::open::unanswered(e) || e.chain().any(|c| c.is::<SendTimedOut>())
}

/// 開一個 exec channel 跑指令。/ Open an exec channel and run the command.
pub async fn run(handle: &Handle<ClientHandler>, command: &str, timeout: Duration, max_output: usize) -> anyhow::Result<ExecResult> {
    let ch = open_channel(handle).await?;
    run_on(ch, command, timeout, max_output).await
}

/// 這條連線（不是連線池的；擁有者自己管它的生死）上開一條 session channel，有期限（`ssh::open`）。
/// A session channel on a connection outside the pool (its owner decides its fate), with a deadline (`ssh::open`).
async fn open_channel(handle: &Handle<ClientHandler>) -> anyhow::Result<Channel<Msg>> {
    super::open::session(handle, super::open::SESSION_OPEN).await.context("open a channel (is the device still connected?)")
}

/// 一個 exec 指令最多送這麼長（dropbear 的 `MAX_CMD_LEN` 是 9000，OpenWrt 路由器常用它；留餘量給引號）。
/// The longest exec command sent at once: dropbear (common on OpenWrt routers) refuses commands over 9000 bytes.
pub const MAX_COMMAND: usize = 6000;

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 送一個 POSIX 腳本要用的指令與 stdin（純函式，好測）。短的整段放進一個 `sh -c`；放不下的（見 [`MAX_COMMAND`]）從 stdin 送：
/// 一道指令寫進暫存檔、**對過長度**才跑、跑完刪掉。以前分段用 `printf` 寫，一個 80 KB 的腳本要 15 道指令，在路由器上每一道都是
/// 一個新的 channel、一個新的 shell。長度一定要對：連線在半路斷掉時 `cat` 收到的一樣是 EOF，沒有這一步就會跑一個被切掉一截的
/// 腳本（刪通道的那個會刪檔案）。
/// The command and stdin that run a POSIX script (pure, for tests). A short one goes in one `sh -c`; one that does not
/// fit ([`MAX_COMMAND`]) goes over stdin: a single command writes it to a temp file, **checks its length**, runs it and
/// deletes it. It used to be written in `printf` pieces: fifteen commands for an 80 KB script, each a new channel and a
/// new shell on a router. The length has to be checked: a connection that drops halfway gives `cat` the same
/// end-of-file, and without the check a script with its end cut off would run (the tunnel removal deletes files).
pub fn script_invocation(script: &str, tag: &str) -> (String, Option<Vec<u8>>) {
    let whole = format!("sh -c {}", sh_quote(script));
    if whole.len() <= MAX_COMMAND {
        return (whole, None);
    }
    let run = format!(
        "umask 077; f=\"${{TMPDIR:-/tmp}}/telepy-script-{tag}.sh\"; cat > \"$f\" || {{ rm -f \"$f\"; exit {NOT_WHOLE}; }}; \
         [ \"$(($(wc -c < \"$f\")))\" = {len} ] || {{ rm -f \"$f\"; echo 'the script did not arrive whole' >&2; exit {NOT_WHOLE}; }}; \
         sh \"$f\" </dev/null; s=$?; rm -f \"$f\"; exit $s",
        len = script.len()
    );
    (format!("sh -c {}", sh_quote(&run)), Some(script.as_bytes().to_vec()))
}

/// [`script_invocation`] 的腳本沒有完整到裝置上（寫不進去、或中途斷了）：什麼都沒跑。/ The script of [`script_invocation`]
/// did not reach the device whole (no room for it, or cut off on the way): nothing of it ran.
const NOT_WHOLE: u8 = 117;

/// 聽指令印的每一行（stdout），在它印的當下。/ Hears every line a command prints (stdout), as it prints it.
pub type Heard<'a> = &'a mut (dyn FnMut(&str) + Send);

/// 把一段一段來的位元組拼成一行一行：一行印完了才給 `line`；長得不像一行字的（超過 [`Self::MAX`]）不給。
/// Puts the bytes that come in pieces together into lines: each is given to `line` once it is whole. One too long to be a line of text ([`Self::MAX`]) is not.
#[derive(Default)]
struct Lines {
    part: Vec<u8>,
    too_long: bool,
}

impl Lines {
    const MAX: usize = 4096;

    fn push(&mut self, data: &[u8], line: Heard<'_>) {
        for piece in data.split_inclusive(|b| *b == b'\n') {
            let (text, whole) = piece.strip_suffix(b"\n").map_or((piece, false), |text| (text, true));
            if self.part.len().saturating_add(text.len()) > Self::MAX {
                self.too_long = true;
                self.part.clear();
            } else if !self.too_long {
                self.part.extend_from_slice(text);
            }
            if whole {
                if !std::mem::take(&mut self.too_long) {
                    line(&String::from_utf8_lossy(&self.part));
                }
                self.part.clear();
            }
        }
    }
}

/// 跑一個 POSIX 腳本（怎麼送見 [`script_invocation`]）。沒有完整送到就直接回報。
/// Run a POSIX script (how it is sent: [`script_invocation`]); one that did not arrive whole is reported as such.
pub async fn run_script(handle: &Handle<ClientHandler>, script: &str, timeout: Duration, max_output: usize) -> anyhow::Result<ExecResult> {
    run_script_heard(handle, script, timeout, max_output, None).await
}

/// [`run_script`]，一邊跑一邊聽它印的每一行。/ [`run_script`], hearing every line it prints while it runs.
pub async fn run_script_heard(handle: &Handle<ClientHandler>, script: &str, timeout: Duration, max_output: usize, heard: Option<Heard<'_>>) -> anyhow::Result<ExecResult> {
    let tag = crate::util::random_alnum(12).to_ascii_lowercase();
    let (cmd, input) = script_invocation(script, &tag);
    let r = run_heard(handle, &cmd, input.as_deref(), (timeout, max_output), heard).await?;
    if input.is_some() && r.exit_code == Some(u32::from(NOT_WHOLE)) {
        bail!("could not write the script to the device's temp folder: {}", r.stderr.text.trim());
    }
    Ok(r)
}

/// 跑指令，`input` 當它的 stdin（送完才送 EOF）：把檔案經目前的連線送到裝置上，不需要 SFTP（OpenWrt 的 dropbear
/// 常沒有 sftp-server），也不必把內容塞進指令（dropbear 只收 9000 bytes 以內的指令）。
/// Run a command with `input` as its stdin (EOF after it): hands a file to the device over the current connection
/// without SFTP (OpenWrt's dropbear often has no sftp-server) and without putting it in the command (dropbear takes
/// commands up to 9000 bytes).
pub async fn run_with_input(handle: &Handle<ClientHandler>, command: &str, input: &[u8], timeout: Duration, max_output: usize) -> anyhow::Result<ExecResult> {
    let ch = open_channel(handle).await?;
    run_on_with(ch, command, Some(input), timeout, max_output, None).await
}

/// 開一個 exec channel 跑指令（要餵 stdin 就給 `input`），一邊跑一邊聽它印的每一行。/ Open an exec channel and run a command (fed `input` when it reads any), hearing every line it prints while it runs.
pub async fn run_heard(handle: &Handle<ClientHandler>, command: &str, input: Option<&[u8]>, (timeout, max_output): (Duration, usize), heard: Option<Heard<'_>>) -> anyhow::Result<ExecResult> {
    run_on_with(open_channel(handle).await?, command, input, timeout, max_output, heard).await
}

/// 在已經開好的 session channel 上跑指令（連線池的 `session_channel`）。/ Run on an already opened session channel.
pub async fn run_on(ch: Channel<Msg>, command: &str, timeout: Duration, max_output: usize) -> anyhow::Result<ExecResult> {
    run_on_with(ch, command, None, timeout, max_output, None).await
}

async fn run_on_with(mut ch: Channel<Msg>, command: &str, input: Option<&[u8]>, timeout: Duration, max_output: usize, mut heard: Option<Heard<'_>>) -> anyhow::Result<ExecResult> {
    use super::open::cleanup;
    let started = Instant::now();
    // 送出也算在期限裡：卡住的佇列裡，送出本身就可能不回來（指令的計時要等送出之後才開始）。
    // Sending is bounded too: with a stuck queue the send itself may never return (the command's timer starts after it).
    let sent = match tokio::time::timeout(timeout, ch.exec(true, command.as_bytes())).await {
        Ok(r) => r.map_err(anyhow::Error::from),
        Err(_) => Err(anyhow::Error::new(SendTimedOut("the command"))),
    };
    if let Err(e) = sent {
        let _ = cleanup(ch.close()).await;
        return Err(e).context("send the command");
    }
    if let Some(data) = input {
        if let Err(e) = tokio::time::timeout(timeout, ch.data(data)).await.map_err(|_| anyhow::Error::new(SendTimedOut("the input"))).and_then(|r| r.map_err(anyhow::Error::from)) {
            let _ = cleanup(ch.close()).await;
            return Err(e).context("send the input");
        }
    }
    // 其餘的情況 Telepy 不寫 stdin：馬上送 EOF。不送的話，裝置上任何讀 stdin 的程式（某個 CLI 問問題、`cat -`、PowerShell
    // 結束前等輸入）會一直等到逾時。/ Telepy never writes to stdin: send EOF at once. Without it, anything on the device
    // that reads stdin (a CLI asking a question, `cat -`, PowerShell waiting for input before it exits) waited until the timeout.
    // EOF 是輸入的一部分（`cat` 這類指令要它才結束）：跟指令、輸入一樣用呼叫端的期限（安裝 carrier 給 180 秒），
    // 送不出去就是失敗，不是安靜放棄。/ EOF is part of the input (`cat` and the like end on it): the caller's limit, like
    // the command and the input (the carrier install allows 180 s); failing to send it fails the command.
    let eof = match tokio::time::timeout(timeout, ch.eof()).await {
        Ok(r) => r.map_err(anyhow::Error::from),
        Err(_) => Err(anyhow::Error::new(SendTimedOut("the end of the input"))),
    };
    if let Err(e) = eof {
        let _ = cleanup(ch.close()).await;
        return Err(e).context("send the end of the input");
    }
    let mut out = HeadTail::new(max_output);
    let mut err = HeadTail::new(max_output);
    let mut lines = Lines::default();
    let (mut exit_code, mut signal, mut timed_out) = (None, None, false);
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            msg = ch.wait() => match msg {
                Some(ChannelMsg::Data { data }) => {
                    if let Some(heard) = heard.as_deref_mut() {
                        lines.push(&data, heard);
                    }
                    out.push(&data);
                }
                Some(ChannelMsg::ExtendedData { data, ext: 1 }) => err.push(&data),
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    exit_code = Some(exit_status);
                    let grace = tokio::time::Instant::now().plus(EXIT_GRACE);
                    if grace < deadline.deadline() {
                        deadline.as_mut().reset(grace);
                    }
                }
                Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                    signal = Some(format!("{signal_name:?}"));
                    let grace = tokio::time::Instant::now().plus(EXIT_GRACE);
                    if grace < deadline.deadline() {
                        deadline.as_mut().reset(grace);
                    }
                }
                Some(ChannelMsg::Failure) => {
                    // 裝置拒絕 exec：把 channel 關掉，別留到 session 結束（會占掉裝置的 MaxSessions）。
                    // The device refused the exec request: close the channel instead of leaking it until the session ends.
                    let _ = cleanup(ch.close()).await;
                    bail!("the device refused to run the command");
                }
                Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
            _ = &mut deadline => {
                if exit_code.is_none() && signal.is_none() {
                    timed_out = true;
                    let _ = cleanup(ch.signal(Sig::KILL)).await;
                }
                let _ = cleanup(ch.close()).await;
                break;
            }
        }
    }
    Ok(ExecResult { exit_code, signal, timed_out, duration: started.elapsed(), stdout: out.finish(), stderr: err.finish() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uploads_are_chunked_under_dropbears_command_limit() {
        let content = format!("ssh-ed25519 AAAA it's\n{}", "k".repeat(MAX_COMMAND * 2));
        let cmds = upload_commands("/etc/dropbear/.tmp", &content);
        assert!(cmds.len() >= 3, "{}", cmds.len());
        assert!(cmds[0].starts_with("umask 077; printf '%s' 'ssh-ed25519 AAAA it'\\''s\n") && cmds[0].ends_with("> '/etc/dropbear/.tmp'"), "{}", cmds[0]);
        assert!(cmds[1].contains(">> '/etc/dropbear/.tmp'"));
        assert!(cmds.iter().all(|c| c.len() <= MAX_COMMAND), "every command fits Dropbear's MAX_CMD_LEN");
        let joined: String = cmds.iter().map(|c| {
            let q = c.strip_prefix("umask 077; printf '%s' ").unwrap().rsplit_once(" >").unwrap().0.trim_end_matches('>');
            q.trim()[1..q.trim().len() - 1].replace("'\\''", "'")
        }).collect();
        assert_eq!(joined, content, "the pieces, unquoted and joined, are the file");
        assert_eq!(upload_commands("/tmp/x", "").len(), 1, "an empty file is still created");
    }

    /// 位元組怎麼切都一樣：一行印完才算，沒有換行的最後一段不算；長得不像一行字的跳過，下一行照常。
    /// However the bytes are cut: a line counts once it is whole, a last piece without its newline doesn't; one too long to be a line of text is passed over, and the next is heard as ever.
    #[test]
    fn lines_are_heard_once_they_are_whole() {
        let long = "x".repeat(Lines::MAX + 1);
        let printed = format!("one\r\n二\n\n{long}\nafter\nnot yet");
        for size in [1, 2, 3, 7, 1000, printed.len()] {
            let (mut lines, mut heard) = (Lines::default(), Vec::new());
            for piece in printed.as_bytes().chunks(size) {
                lines.push(piece, &mut |line| heard.push(line.to_string()));
            }
            assert_eq!(heard, ["one\r", "二", "", "after"], "in pieces of {size}");
        }
    }

    /// 長腳本：一道指令、內容從 stdin 送；完整才跑（結束碼、輸出是腳本自己的），少一截就什麼都不跑，兩種都不留暫存檔。
    /// A long script: one command, its text over stdin. It runs only when whole (the exit code and output are its own);
    /// with its end missing nothing runs. Neither leaves the temp file behind.
    #[test]
    fn a_long_script_goes_over_stdin_and_runs_only_when_whole() {
        assert_eq!(script_invocation("echo hi", "t"), ("sh -c 'echo hi'".to_string(), None));
        let dir = tempfile::tempdir().unwrap();
        let script = format!("read x && echo \"read $x\"\necho 'it'\\''s é'\n{}exit 7\n", "# padding\n".repeat(MAX_COMMAND / 5));
        let (cmd, input) = script_invocation(&script, "abc");
        let input = input.expect("over stdin");
        assert!(cmd.len() < 1000 && input == script.as_bytes(), "{}", cmd.len());
        let run = |sent: &[u8]| {
            use std::io::Write;
            // 遠端 sshd 用登入 shell 跑指令；這裡用 sh。/ sshd runs the command with the login shell; sh here.
            let mut child = std::process::Command::new("sh")
                .args(["-c", &cmd])
                .env("TMPDIR", dir.path())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(sent).unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "no temp file left");
            (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
        };
        assert_eq!(run(&input), (Some(7), "it's é\n".to_string(), String::new()), "its own exit code, and nothing to read on stdin");
        for cut in [0, input.len() / 2, input.len() - 1] {
            assert_eq!(run(&input[..cut]), (Some(i32::from(NOT_WHOLE)), String::new(), "the script did not arrive whole\n".to_string()), "cut at {cut}");
        }
    }

    #[test]
    fn head_tail_truncation() {
        let mut h = HeadTail::new(8);
        h.push(b"abc");
        assert_eq!(h.finish(), Captured { text: "abc".into(), bytes: 3, truncated: false });
        let mut h = HeadTail::new(8); // head 2, tail 6
        h.push(b"0123456789");
        h.push(b"ABCDEFGHIJ");
        let c = h.finish();
        assert!(c.truncated);
        assert_eq!(c.bytes, 20);
        assert_eq!(c.text, "01\n[… 12 bytes omitted …]\nEFGHIJ");
        let mut h = HeadTail::new(8);
        h.push(b"01234567");
        assert!(!h.finish().truncated, "exactly the budget is not truncated");
    }
}
