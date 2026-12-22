//! Telepy 在 Windows 裝置上代跑重新加入時送過去的那幾段 PowerShell（純的部分；POSIX 的在 [`super::run`]，I/O 在
//! `api::rejoin_run`）。只換開機就啟動的安裝（工作排程 `\Telepy\telepy-<代號>`，見 `device_install::windows::plan_switch`）。
//!
//! 怎麼脫離 SSH 連線：建一個只能手動啟動、跑一次的工作排程，由排程服務啟動，登入結束它照樣跑。token 經 stdin 送進檔案，
//! 不在任何指令或腳本文字裡（Windows 會記錄指令列，也可能記錄執行過的腳本）。
//!
//! The PowerShell sent to a Windows device when Telepy runs a rejoin there (the pure part; POSIX is in [`super::run`], the
//! I/O in `api::rejoin_run`). Only an install that starts at boot (the task `\Telepy\telepy-<id>`, see
//! `device_install::windows::plan_switch`) is replaced.
//!
//! Detaching from the SSH login: a task that is started by hand, once; the Task Scheduler starts it, so it outlives the
//! login. The token goes into its file through stdin, never in a command or a script's text (Windows records command
//! lines, and may record the scripts it ran).

use base64::Engine;

use super::run::{Removed, LOG_MARK, LOG_READ};
use crate::tunnel_service::{powershell_command, ps_quote};

/// 登入後先看的：這個登入是不是系統管理員權限（經 SSH 的管理員是）、這個安裝的啟動腳本在不在、是不是開機啟動的那種。
/// Asked first after the login: whether it is elevated (an administrator's is, over SSH), and whether this install's
/// launcher is there and starts at boot.
pub fn probe(install_id: &str) -> String {
    powershell_command(&format!(
        "$p = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent()); \
         if ($p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {{ 'ELEVATED=1' }}; \
         $l = Join-Path $env:USERPROFILE {l}; \
         if ((Test-Path -LiteralPath $l -PathType Leaf) -and ([IO.File]::ReadAllText($l) -match '(?m)^# telepy-service: task\\s*$')) {{ 'TASK=1' }}",
        l = ps_quote(&format!(".ssh\\telepy-{install_id}.ps1")),
    ))
}

/// [`probe`] 的回答：(有系統管理員權限, 是開機啟動的安裝)。/ [`probe`]'s answer: (elevated, starts at boot).
pub fn parse_probe(out: &str) -> (bool, bool) {
    let has = |want: &str| out.lines().any(|l| l.trim() == want);
    (has("ELEVATED=1"), has("TASK=1"))
}

/// 建只有這個帳號、管理員與系統讀得到的暫存資料夾，印出路徑。/ Make a temporary folder only this account, the
/// administrators and the system can read, and print its path.
pub fn mkdir() -> String {
    powershell_command(
        "$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; \
         $d = Join-Path ([IO.Path]::GetTempPath()) ('telepy-rejoin-' + [guid]::NewGuid().ToString('N')); \
         [void](New-Item -ItemType Directory -Path $d); \
         $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
         & \"$env:WINDIR\\System32\\icacls.exe\" $d /inheritance:r /grant \"*${sid}:(OI)(CI)F\" '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' | Out-Null; \
         if ($LASTEXITCODE) { Remove-Item -LiteralPath $d -Recurse -Force; throw 'icacls could not make the folder private' }; \
         [Console]::Out.Write($d)",
    )
}

/// [`mkdir`] 印出來的路徑能不能用：磁碟機開頭、我們取的名字、沒有控制字元。/ Whether the path [`mkdir`] printed can be
/// used: a drive letter, the name we chose, no control characters.
pub fn valid_dir(d: &str) -> bool {
    let mut c = d.chars();
    let drive = c.next().is_some_and(|x| x.is_ascii_alphabetic()) && c.next() == Some(':') && c.next() == Some('\\');
    let ours = d.rsplit_once("\\telepy-rejoin-").is_some_and(|(_, id)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    drive && ours && !d.contains("..") && !d.chars().any(char::is_control)
}

/// 寫一個檔案到資料夾：內容經 stdin（一行長度，再來是 base64），不蓋掉已經在的檔案。
/// Write one file into the folder: the content on stdin (a length line, then base64), never over an existing file.
pub fn upload(d: &str, name: &str, content: &[u8]) -> (String, Vec<u8>) {
    let b64 = base64::engine::general_purpose::STANDARD.encode(content);
    let cmd = powershell_command(&format!(
        "$ErrorActionPreference = 'Stop'; $n = [int][Console]::In.ReadLine(); $b = New-Object char[] $n; $o = 0; \
         while ($o -lt $n) {{ $r = [Console]::In.Read($b, $o, $n - $o); if ($r -le 0) {{ throw 'the content was cut off' }}; $o += $r }}; \
         $bytes = [Convert]::FromBase64CharArray($b, 0, $n); \
         $f = [IO.File]::Open({path}, [IO.FileMode]::CreateNew); try {{ $f.Write($bytes, 0, $bytes.Length) }} finally {{ $f.Dispose() }}",
        path = ps_quote(&format!("{d}\\{name}")),
    ));
    (cmd, format!("{}\n{b64}\n", b64.len()).into_bytes())
}

/// `runner.ps1`：標記開始（標記已經在就不跑：絕不跑第二次）→ 跑一次加入腳本（沒有輸入、輸出進 `log`）→ 刪 token 與腳本 →
/// 寫結果 → 刪掉啟動它的那個工作排程。裝置自己的 SSH port 從現在的啟動腳本讀。
/// `runner.ps1`: mark the start (already marked = stop: never a second run) → run the join script once (no input, output to
/// `log`) → delete the token and the script → write the result → delete the task that started it. The device's own SSH
/// port is read from the current launcher.
pub fn runner_script(install_id: &str, task: &str) -> String {
    RUNNER.replace("@LAUNCHER@", &ps_quote(&format!(".ssh\\telepy-{install_id}.ps1"))).replace("@TASK@", &ps_quote(task))
}

const RUNNER: &str = r#"# Telepy: the rejoin of one tunnel, run once on this PC by Telepy (it removes this folder afterwards).
$ErrorActionPreference = 'Stop'
# Not written out here: Windows PowerShell 5.1 reads this file as ANSI, and the folder may be under a name that is not.
$d = $PSScriptRoot
try { [IO.File]::Open((Join-Path $d 'started'), [IO.FileMode]::CreateNew).Dispose() } catch { exit 1 }
$rc = 1
$log = Join-Path $d 'log'
try {
    $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $line = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $d 'install.ps1') + '" -TokenFile "' + (Join-Path $d 'token') + '"'
    $launcher = Join-Path $env:USERPROFILE @LAUNCHER@
    # The port the tunnel leads to now, 22 included: left out, the script would pick the first one sshd is set to.
    if ((Test-Path -LiteralPath $launcher) -and [IO.File]::ReadAllText($launcher) -match '-NR "?0:127\.0\.0\.1:([0-9]{1,5})\b') { $line += ' -SshPort ' + $Matches[1] }
    $none = Join-Path $d 'no-input'
    [IO.File]::WriteAllText($none, '')
    $p = Start-Process -FilePath $ps -ArgumentList $line -NoNewWindow -PassThru -RedirectStandardInput $none -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    # Without the handle taken now, Windows PowerShell 5.1 has no exit code afterwards.
    [void]$p.Handle
    $p.WaitForExit()
    $rc = $p.ExitCode
} catch {
    try { [IO.File]::AppendAllText("$log.err", [string]$_.Exception.Message) } catch { }
} finally {
    Remove-Item -LiteralPath (Join-Path $d 'token'), (Join-Path $d 'install.ps1') -Force -ErrorAction SilentlyContinue
}
[IO.File]::WriteAllText((Join-Path $d 'result.new'), "EXIT=$rc`n")
[IO.File]::Move((Join-Path $d 'result.new'), (Join-Path $d 'result'))
& "$env:WINDIR\System32\schtasks.exe" /Delete /TN @TASK@ /F 2>&1 | Out-Null
"#;

/// 建那個跑一次的工作排程並啟動它。最高權限（跟經 SSH 的管理員登入一樣）、不存密碼（S4U）、沒有任何觸發條件、不重試、
/// 不因為用電池而停。建不起來或啟動不了 = 結束碼 1，什麼都沒跑。
/// Create the one-shot task and start it: highest privileges (as an administrator's SSH login has), no stored password
/// (S4U), no trigger of any kind, no retry, not stopped on battery. Not created or not started = exit 1, nothing ran.
pub fn launch(d: &str, task: &str) -> String {
    powershell_command(&format!(
        "$d = {d}; $t = {t}; $x = Join-Path $d 'task.xml'; \
         $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
         $a = [Security.SecurityElement]::Escape('-NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"' + (Join-Path $d 'runner.ps1') + '\"'); \
         $c = Join-Path $env:WINDIR 'System32\\WindowsPowerShell\\v1.0\\powershell.exe'; \
         [IO.File]::WriteAllText($x, '<?xml version=\"1.0\" encoding=\"UTF-16\"?><Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
<RegistrationInfo><Description>Telepy: one rejoin, run once</Description></RegistrationInfo><Triggers/>\
<Principals><Principal id=\"Author\"><UserId>' + $sid + '</UserId><LogonType>S4U</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>\
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
<StartWhenAvailable>false</StartWhenAvailable><AllowStartOnDemand>true</AllowStartOnDemand><ExecutionTimeLimit>PT1H</ExecutionTimeLimit></Settings>\
<Actions Context=\"Author\"><Exec><Command>' + $c + '</Command><Arguments>' + $a + '</Arguments></Exec></Actions></Task>', [Text.Encoding]::Unicode); \
         $s = Join-Path $env:WINDIR 'System32\\schtasks.exe'; \
         $r = & $s /Create /TN $t /XML $x /F 2>&1; if ($LASTEXITCODE) {{ [Console]::Error.Write([string]$r); exit 1 }}; \
         $r = & $s /Run /TN $t 2>&1; if ($LASTEXITCODE) {{ [Console]::Error.Write([string]$r); & $s /Delete /TN $t /F 2>&1 | Out-Null; exit 1 }}; exit 0",
        d = ps_quote(d),
        t = ps_quote(task),
    ))
}

/// 開始了嗎（結束碼 0 = 是）。/ Has it started (exit 0 = yes).
pub fn started(d: &str) -> String {
    powershell_command(&format!("if (Test-Path -LiteralPath {}) {{ exit 0 }}; exit 1", ps_quote(&format!("{d}\\started"))))
}

/// 開始了沒、結束了沒（跟 POSIX 的同一種回答）。/ Has it started, has it ended (the same answer as the POSIX one).
pub fn result(d: &str) -> String {
    powershell_command(&format!(
        "$ErrorActionPreference = 'Stop'; if (Test-Path -LiteralPath {s}) {{ 'STARTED' }}; if (Test-Path -LiteralPath {r}) {{ [IO.File]::ReadAllText({r}) }}; exit 0",
        s = ps_quote(&format!("{d}\\started")),
        r = ps_quote(&format!("{d}\\result")),
    ))
}

/// 收結果：跟 POSIX 的 `collect_command` 同一種回答；結束了才刪工作排程與資料夾。
/// Collect: the same answer as the POSIX `collect_command`; the task and the folder go only once it ended.
pub fn collect(d: &str, task: &str) -> String {
    powershell_command(&format!(
        "[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; $o = [Console]::Out; $d = {d}; $r = Join-Path $d 'result'; $done = Test-Path -LiteralPath $r; \
         if ($done) {{ $o.Write([IO.File]::ReadAllText($r)) }}; $o.Write(\"{LOG_MARK}`n\"); \
         $l = ''; foreach ($n in 'log', 'log.err') {{ $f = Join-Path $d $n; if (Test-Path -LiteralPath $f) {{ \
         $i = New-Object IO.StreamReader ([IO.File]::Open($f, 'Open', 'Read', 'ReadWrite, Delete')); $l += $i.ReadToEnd(); $i.Dispose() }} }}; \
         if ($l.Length -gt {LOG_READ}) {{ $l = $l.Substring($l.Length - {LOG_READ}) }}; $o.Write($l); \
         if ($done) {{ {remove}; if ($gone) {{ $o.Write(\"`n{LOG_MARK}-REMOVED`n\") }} }}; exit 0",
        d = ps_quote(d),
        remove = remove_body(d, task),
    ))
}

fn remove_body(d: &str, task: &str) -> String {
    format!(
        "$s = Join-Path $env:WINDIR 'System32\\schtasks.exe'; & $s /End /TN {t} 2>&1 | Out-Null; & $s /Delete /TN {t} /F 2>&1 | Out-Null; Remove-Item -LiteralPath {d} -Recurse -Force -ErrorAction SilentlyContinue; & $s /Query /TN {t} 2>&1 | Out-Null; $gone = $LASTEXITCODE -ne 0 -and -not (Test-Path -LiteralPath {d})",
        t = ps_quote(task),
        d = ps_quote(d),
    )
}

/// 收掉工作排程與資料夾（沒啟動成的時候）。先搶下 `started` 標記：搶到了，runner 之後才開始也只會直接結束；搶不到 = 它
/// 已經開始了，什麼都不動。結果用字說（[`Removed`]），不用結束碼：裝置的預設 shell 是 PowerShell 時，結束碼會被改成 1。
/// Remove the task and the folder (when nothing was started). The `started` marker is claimed first: with it taken, a
/// runner that begins afterwards ends at once; when it can't be taken the runner has begun, and nothing is touched. The
/// outcome is said in words ([`Removed`]), not as an exit code: with PowerShell as the device's default shell the code
/// becomes 1.
pub fn remove(d: &str, task: &str) -> String {
    powershell_command(&format!(
        "if (Test-Path -LiteralPath {d}) {{ try {{ [IO.File]::Open({s}, [IO.FileMode]::CreateNew).Dispose() }} catch {{ '{BEGUN}'; exit 0 }} }}; {body}; if ($gone) {{ '{GONE}' }} else {{ '{LEFT}' }}",
        d = ps_quote(d),
        s = ps_quote(&format!("{d}\\started")),
        body = remove_body(d, task),
    ))
}

const BEGUN: &str = "TELEPY-REMOVE=begun";
const GONE: &str = "TELEPY-REMOVE=gone";
const LEFT: &str = "TELEPY-REMOVE=left";

/// [`remove`] 的回答；沒看到那句話（斷線、逾時）= None。/ [`remove`]'s answer; without the words (a dropped connection, a
/// timeout) None.
pub fn parse_removed(out: &str) -> Option<Removed> {
    out.lines().find_map(|l| match l.trim() {
        BEGUN => Some(Removed::Begun),
        GONE => Some(Removed::Gone),
        LEFT => Some(Removed::Left),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel_service::CMD_LINE_MAX;

    const DIR: &str = r"C:\Users\O'Brien Lab\AppData\Local\Temp\telepy-rejoin-0123456789abcdef0123456789abcdef";
    const TASK: &str = r"\Telepy\telepy-rejoin-ab12cd34";

    fn decoded(cmd: &str) -> String {
        let raw = base64::engine::general_purpose::STANDARD.decode(cmd.rsplit(' ').next().unwrap()).unwrap();
        String::from_utf16(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn only_the_folder_we_made_is_used() {
        for (d, ok) in [
            (DIR, true),
            (r"C:\WINDOWS\TEMP\telepy-rejoin-0123456789abcdef0123456789abcdef", true),
            (r"C:\Temp", false),
            (r"\\srv\share\telepy-rejoin-0123456789abcdef0123456789abcdef", false),
            (r"C:\a\..\telepy-rejoin-0123456789abcdef0123456789abcdef", false),
            ("C:\\a\n\\telepy-rejoin-0123456789abcdef0123456789abcdef", false),
            (r"C:\telepy-rejoin-0123456789abcdef0123456789abcdef\x", false),
            ("", false),
        ] {
            assert_eq!(valid_dir(d), ok, "{d:?}");
        }
        assert_eq!(parse_probe("ELEVATED=1\r\nTASK=1\r\n"), (true, true));
        assert_eq!(parse_probe("TASK=1\r\n"), (false, true));
        assert_eq!(parse_removed("TELEPY-REMOVE=begun\r\n"), Some(Removed::Begun));
        assert_eq!(parse_removed("TELEPY-REMOVE=gone\r\n"), Some(Removed::Gone));
        assert_eq!(parse_removed(""), None, "a cut-off answer is no answer");
    }

    /// 每個指令都放得進 cmd.exe 的一行；token 只在 stdin 裡。/ Every command fits on a cmd.exe line; the token is on stdin only.
    #[test]
    fn the_commands_fit_and_never_hold_the_token() {
        let long = format!(r"C:\Users\{}\AppData\Local\Temp\telepy-rejoin-0123456789abcdef0123456789abcdef", "u".repeat(60));
        let (cmd, input) = upload(&long, "token", b"tpj_secret\n");
        let b64 = base64::engine::general_purpose::STANDARD.encode("tpj_secret\n");
        assert!(!decoded(&cmd).contains("tpj_") && !decoded(&cmd).contains(&b64) && String::from_utf8(input).unwrap().contains(&b64));
        for (what, c) in [("probe", probe("k7m2q9xd")), ("mkdir", mkdir()), ("upload", cmd), ("launch", launch(&long, TASK)), ("started", started(&long)), ("result", result(&long)), ("collect", collect(&long, TASK)), ("remove", remove(&long, TASK))] {
            assert!(c.len() <= CMD_LINE_MAX, "{what}: {} characters", c.len());
        }
        let runner = runner_script("k7m2q9xd", TASK);
        assert!(runner.is_ascii() && !runner.contains('@') && runner.contains("telepy-k7m2q9xd.ps1") && runner.contains("telepy-rejoin-ab12cd34"), "ASCII: 5.1 reads it as ANSI");
    }

    /// 真的 PowerShell 讀得懂每一段；上傳寫得出一樣的內容、不蓋檔案；收結果的回答跟 POSIX 的解析對得上。
    /// A real PowerShell parses each piece; the upload writes the same bytes and never over a file; what collecting prints is
    /// what the POSIX parser reads.
    #[test]
    fn a_real_pwsh_runs_the_pieces() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        let dir = std::env::temp_dir().join(format!("telepy-win-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |script: &str, input: Option<&[u8]>| {
            use std::io::Write;
            let f = dir.join("piece.ps1");
            std::fs::write(&f, script).unwrap();
            let mut c = std::process::Command::new(&pwsh).args(["-NoProfile", "-File"]).arg(&f).env("HOME", &dir).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            c.stdin.take().unwrap().write_all(input.unwrap_or_default()).unwrap();
            c.wait_with_output().unwrap()
        };
        let all: Vec<String> = [probe("x"), mkdir(), launch(DIR, TASK), started(DIR), result(DIR), collect(DIR, TASK), remove(DIR, TASK)].iter().map(|c| decoded(c)).chain([runner_script("x", TASK)]).collect();
        for (i, text) in all.iter().enumerate() {
            let f = dir.join(format!("parse-{i}.ps1"));
            std::fs::write(&f, text).unwrap();
        }
        let o = run("Get-ChildItem $env:HOME -Filter parse-*.ps1 | ForEach-Object { $e = $null; [void][Management.Automation.Language.Parser]::ParseFile($_.FullName, [ref]$null, [ref]$e); if ($e) { $_.Name; $e | ForEach-Object Message } }; 'parsed'", None);
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "parsed", "{}", String::from_utf8_lossy(&o.stderr));

        // Linux 上的 pwsh 用 `\` 當檔名的一部分也行：照樣驗內容。/ pwsh on Linux takes `\` as part of a name; the content is what counts.
        let content: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
        let (cmd, input) = upload(dir.to_str().unwrap(), "blob", &content);
        let script = decoded(&cmd).replace("\\blob", "/blob");
        let o = run(&script, Some(&input));
        assert!(o.status.success() && std::fs::read(dir.join("blob")).unwrap() == content, "{}", String::from_utf8_lossy(&o.stderr));
        assert!(!run(&script, Some(&input)).status.success(), "never over an existing file");

        std::fs::write(dir.join("result"), "EXIT=3\n").unwrap();
        std::fs::write(dir.join("log"), "first\r\nlast line\r\n").unwrap();
        // 不真的刪（工作排程在 Linux 上沒有）。/ Nothing is really removed (no Task Scheduler on Linux).
        let script = decoded(&collect(dir.to_str().unwrap(), TASK)).replace(&remove_body(dir.to_str().unwrap(), TASK), "$gone = $false");
        let o = run(&script, None);
        let (exit, log, removed) = super::super::run::parse_collected(&String::from_utf8_lossy(&o.stdout));
        assert_eq!((exit, log.contains("last line"), removed), (Some(3), true, false), "{log:?} {}", String::from_utf8_lossy(&o.stderr));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
