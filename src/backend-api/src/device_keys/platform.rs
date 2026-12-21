//! 裝置是不是 Windows、哪些帳號是本機 Administrators：Windows 的 OpenSSH 對管理員**不看** `~/.ssh/authorized_keys`，
//! 只讀 `%ProgramData%\ssh\administrators_authorized_keys`（所有管理員共用一個檔案），所以 Telepy 得知道把金鑰寫去哪。
//! 每台裝置探測一次（`uname -s` 失敗 → 跑一段 PowerShell 印 `$env:ProgramData` 與 Administrators 的成員），
//! 結果快取 `TTL`；「立即同步」會重新探測。解析是純函式。
//! Is the device Windows, and which accounts are local Administrators? Win32-OpenSSH ignores an administrator's
//! `~/.ssh/authorized_keys` and reads `%ProgramData%\ssh\administrators_authorized_keys` (shared by every admin)
//! instead, so Telepy must know where a key goes. Probed once per device (`uname -s` fails → one PowerShell
//! command prints `$env:ProgramData` and the group's members), cached for `TTL`; "sync now" re-probes. Pure parsers.
//!
//! 真 Windows 的注意事項 / Caveats on a real Windows box:
//! - 需要 PowerShell 5.1+ 的 `Microsoft.PowerShell.LocalAccounts`（Windows 10 / Server 2016 起都有）；
//!   探測失敗就當成不是 Windows（金鑰寫到 `~/.ssh/authorized_keys`，非管理員帳號照常可用），錯誤顯示在面板。
//! - 群組用 SID `S-1-5-32-544` 查，不受語系影響；網域帳號以 `DOMAIN\name` 回來，只比對最後一段。
//! - 這個檔案的 ACL 必須只有 Administrators 與 SYSTEM，所以它**就地改寫**而不是「暫存檔 + rename」（見 `remote.rs`）。

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::ssh::exec;
use crate::state::AppState;

/// 探測結果的快取時間。/ How long a probe result is trusted.
pub const TTL: Duration = Duration::from_secs(3600);
/// 探測失敗（channel 開不起來、逾時）多久後再試。/ Retry a failed probe after this long.
pub const RETRY: Duration = Duration::from_secs(300);
const EXEC_TIMEOUT: Duration = Duration::from_secs(20);
const OUTPUT_LIMIT: usize = 64 * 1024;
/// 管理員金鑰檔的目錄與檔名（相對 `%ProgramData%`）。/ The admin key file under `%ProgramData%`.
pub const ADMIN_FILE: &str = "ssh/administrators_authorized_keys";
/// 面板上顯示的檔名。/ The file names shown in the panel.
pub const USER_FILE_LABEL: &str = "~/.ssh/authorized_keys";
pub const ADMIN_FILE_LABEL: &str = "%ProgramData%\\ssh\\administrators_authorized_keys";

const MARK: &str = "---telepy---";

/// 在 Windows 上跑的探測指令：第一行 `%ProgramData%`，分隔行之後每行一個 Administrators 成員。
/// The probe command on Windows: `%ProgramData%` first, then one Administrators member per line after the marker.
/// 編碼送出：OpenSSH 的 DefaultShell 改成 PowerShell 時，外層會先展開雙引號裡的 `$`。 / Sent encoded: with OpenSSH's DefaultShell set to PowerShell, the outer shell would expand `$` inside double quotes first.
pub fn probe_command() -> String {
    crate::tunnel_service::powershell_command(&format!("$env:ProgramData; '{MARK}'; Get-LocalGroupMember -SID S-1-5-32-544 | ForEach-Object {{ $_.Name }}"))
}

/// 一台裝置的平台資訊。/ What we know about a device's platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub windows: bool,
    /// `%ProgramData%` 的 SFTP 路徑（例如 `/C:/ProgramData`）。/ `%ProgramData%` as an SFTP path (e.g. `/C:/ProgramData`).
    pub program_data: Option<String>,
    /// 本機 Administrators 的成員（小寫，不含網域）。/ Local Administrators (lower-cased, domain stripped).
    pub admins: BTreeSet<String>,
    /// 探測失敗的原因（當成不是 Windows）。/ Why the probe failed (treated as not Windows).
    pub error: Option<String>,
}

impl Platform {
    pub fn not_windows() -> Self {
        Self { windows: false, program_data: None, admins: BTreeSet::new(), error: None }
    }

    /// 這個帳號是 Windows 管理員（金鑰要寫到共用的管理員檔）。/ The account is a Windows administrator.
    pub fn is_admin(&self, account: &str) -> bool {
        self.windows && self.admins.contains(&short_name(account))
    }

    /// 跟 `account` 共用同一個金鑰檔的別的帳號（從 `names` 裡挑）：Windows 上本機 Administrators 的成員都讀同一個
    /// `administrators_authorized_keys`；其他情況每個帳號有自己的檔，沒有同伴。動這個檔時，同伴還要的金鑰得留著（`device_keys::mates_keys`）。
    /// The other accounts (among `names`) that share `account`'s key file: on Windows every member of the local
    /// Administrators group reads the one `administrators_authorized_keys`; anywhere else each account has its own
    /// file and no mates. Whatever touches the file must leave what its mates still want (`device_keys::mates_keys`).
    pub fn file_mates<'a>(&self, account: &str, names: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
        if !self.is_admin(account) {
            return BTreeSet::new();
        }
        names.into_iter().filter(|n| n.as_str() != account && self.is_admin(n)).cloned().collect()
    }

    /// 這個帳號的 authorized_keys 在哪：(SFTP 路徑；None = 帳號自己的 `~/.ssh`, 顯示用檔名, 是不是管理員檔)。
    /// Where the account's keys live: (SFTP path; None = its own `~/.ssh`, display label, admin file?).
    pub fn file_for(&self, account: &str) -> (Option<String>, &'static str, bool) {
        match (&self.program_data, self.is_admin(account)) {
            (Some(pd), true) => (Some(format!("{pd}/{ADMIN_FILE}")), ADMIN_FILE_LABEL, true),
            _ => (None, USER_FILE_LABEL, false),
        }
    }
}

/// 這個路徑是 Windows 的共用管理員金鑰檔（`<ProgramData>/ssh/administrators_authorized_keys`，不分大小寫）。
/// Whether a path is Windows' shared administrators key file (case-insensitive).
pub fn is_admin_file(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(&ADMIN_FILE.to_ascii_lowercase())
}

/// 兩個路徑是不是同一個檔：Windows 的共用管理員檔不分大小寫（檔案系統就是這樣），其他照字面。/ Whether two paths name
/// the same file: Windows' shared administrators file ignores case (as its file system does); anything else is literal.
pub fn same_file(a: &str, b: &str) -> bool {
    if is_admin_file(a) && is_admin_file(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// 帳號名的最後一段、小寫（`DESKTOP\\Nat` → `nat`）。/ The last segment, lower-cased.
pub fn short_name(name: &str) -> String {
    name.rsplit(['\\', '/']).next().unwrap_or(name).trim().to_ascii_lowercase()
}

/// 探測輸出 → (`%ProgramData%` 原文, 成員)。沒有分隔行或沒有 ProgramData 就是 None。
/// Probe output → (`%ProgramData%` as printed, members). None without the marker or the path.
pub fn parse_probe(out: &str) -> Option<(String, BTreeSet<String>)> {
    let mut lines = out.lines().map(str::trim);
    let mut program_data = None;
    // 一定要真的讀到分隔行（只是含有那串字不算）：不然成員名單可能是空的或半截。/ The marker must be a line of its own
    // (merely containing the text does not count): otherwise the member list may be empty or cut.
    let mut marked = false;
    for l in lines.by_ref() {
        if l == MARK {
            marked = true;
            break;
        }
        if !l.is_empty() && program_data.is_none() {
            program_data = Some(l.to_string());
        }
    }
    if !marked {
        return None;
    }
    let admins = lines.filter(|l| !l.is_empty()).map(short_name).collect();
    Some((program_data?, admins))
}

/// `C:\ProgramData` → `/C:/ProgramData`（Win32-OpenSSH 的 sftp-server 路徑）；已是 POSIX 路徑就原樣（去掉結尾的 `/`）。
/// Windows path → the SFTP form; a POSIX path (the lab) is kept.
pub fn sftp_path(program_data: &str) -> String {
    let p = program_data.trim();
    let bytes = p.as_bytes();
    if matches!(bytes, [drive, b':', ..] if drive.is_ascii_alphabetic()) {
        let rest = p.get(2..).unwrap_or_default().replace('\\', "/");
        format!("/{}:{}", p.get(..1).unwrap_or_default().to_ascii_uppercase(), rest.trim_end_matches('/'))
    } else {
        p.trim_end_matches('/').to_string()
    }
}

/// 探測一台裝置（用 `username` 登入，連線向池借）。/ Probe one device, logged in as `username`.
pub async fn probe(state: &AppState, reverse_port: i64, username: &str) -> Platform {
    let run = |cmd: String| async move {
        let (_lease, ch) = state.pool.session_channel(state, reverse_port, username).await?;
        let r = exec::run_on(ch, &cmd, EXEC_TIMEOUT, OUTPUT_LIMIT).await?;
        // 被截斷的答案說不了完整的管理員名單（少一個就會被當成降級）：當成探測失敗。/ A truncated answer cannot give the
        // whole administrator list (one missing would read as a demotion): a failed probe.
        anyhow::ensure!(!r.stdout.truncated, "the probe's answer was longer than {OUTPUT_LIMIT} bytes and was cut");
        anyhow::Ok((r.exit_code, r.stdout.text))
    };
    probe_with(run).await
}

/// `probe` 的本體（可注入 exec）。/ `probe` over an injectable exec.
pub async fn probe_with<F, Fut>(run: F) -> Platform
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<(Option<u32>, String)>>,
{
    // uname 跑得起來（exit 0）而且不是 Windows 的 uname（Git / MSYS2 / Cygwin）就不是 Windows；其他（cmd.exe 的 9009、
    // PowerShell 的 1、MSYS_NT-…）才問 PowerShell。
    // A working `uname` that is not a Windows one (Git / MSYS2 / Cygwin) means not Windows; anything else (9009 under
    // cmd.exe, 1 under PowerShell, MSYS_NT-…) asks PowerShell.
    match run("uname -s".to_string()).await {
        // 空白的回答說不了什麼：照樣問 PowerShell，不能當成「確定不是 Windows」。/ An empty answer says nothing: PowerShell
        // is asked anyway; it must not count as "certainly not Windows".
        Ok((Some(0), out)) if !out.trim().is_empty() && !crate::util::uname_says_windows(&out) => return Platform::not_windows(),
        Ok(_) => {}
        Err(e) => return Platform { error: Some(format!("{e:#}")), ..Platform::not_windows() },
    }
    match run(probe_command()).await {
        Ok((Some(0), out)) => match parse_probe(&out) {
            Some((pd, admins)) => Platform { windows: true, program_data: Some(sftp_path(&pd)), admins, error: None },
            // 跑成功卻讀不出答案：說不了是不是 Windows、誰是管理員，當成探測失敗（當成「不是 Windows」會把管理員的金鑰寫進
            // sshd 不讀的檔）。/ It ran but gave no readable answer: that says neither "Windows" nor who the administrators
            // are, so it is a failed probe (taking it for "not Windows" would write administrators' keys where sshd never
            // reads them).
            None => Platform { error: Some("the PowerShell probe gave no readable answer".to_string()), ..Platform::not_windows() },
        },
        Ok((code, _)) => Platform { error: Some(format!("the device has neither uname nor PowerShell's local-accounts module (exit {code:?})")), ..Platform::not_windows() },
        Err(e) => Platform { error: Some(format!("{e:#}")), ..Platform::not_windows() },
    }
}

/// 快取的一筆。/ One cache entry.
#[derive(Debug, Clone)]
pub struct Cached {
    pub platform: Platform,
    pub at: Instant,
}

impl Cached {
    pub fn fresh(&self, now: Instant) -> bool {
        let ttl = if self.platform.error.is_some() { RETRY } else { TTL };
        now.duration_since(self.at) < ttl
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn administrators_share_one_file_and_everyone_else_is_alone() {
        let names = ["Nat".to_string(), "ops".to_string(), "guest".to_string(), "DESKTOP\\nat".to_string()];
        let win = Platform { windows: true, program_data: Some("/C:/ProgramData".into()), admins: BTreeSet::from(["nat".to_string(), "ops".to_string()]), error: None };
        // 管理員之間互為同伴；同一個帳號的另一種寫法（大小寫、網域）是另一個登入名稱，一樣讀那個檔，也算。
        // Administrators are each other's mates; another spelling of the same account (case, domain) is another login
        // name reading that same file, so it counts too.
        assert_eq!(win.file_mates("nat", names.iter()), BTreeSet::from(["Nat".to_string(), "ops".to_string(), "DESKTOP\\nat".to_string()]));
        assert_eq!(win.file_mates("ops", &names), BTreeSet::from(["Nat".to_string(), "DESKTOP\\nat".to_string()]));
        // 不是管理員、或不是 Windows：自己一個檔。/ Not an administrator, or not Windows: a file of its own.
        assert!(win.file_mates("guest", &names).is_empty());
        assert!(Platform::not_windows().file_mates("nat", &names).is_empty());
    }
    use std::sync::Mutex;

    #[test]
    fn parses_program_data_and_members() {
        let out = format!("C:\\ProgramData\r\n{MARK}\r\nDESKTOP-1\\Administrator\r\nDESKTOP-1\\Nat\r\nCORP\\ops team\r\n");
        let (pd, admins) = parse_probe(&out).unwrap();
        assert_eq!(pd, "C:\\ProgramData");
        assert_eq!(admins, BTreeSet::from(["administrator".to_string(), "nat".to_string(), "ops team".to_string()]));
        assert!(parse_probe("no marker here").is_none());
        assert!(parse_probe(&format!("{MARK}\nAdmin\n")).is_none(), "ProgramData is required");
    }

    #[test]
    fn windows_paths_become_sftp_paths() {
        assert_eq!(sftp_path("C:\\ProgramData"), "/C:/ProgramData");
        assert_eq!(sftp_path("d:\\Data\\"), "/D:/Data");
        assert_eq!(sftp_path("/tmp/lab/ProgramData/"), "/tmp/lab/ProgramData");
    }

    #[test]
    fn admin_file_only_for_windows_admins() {
        let mut p = Platform { windows: true, program_data: Some("/C:/ProgramData".into()), admins: BTreeSet::from(["nat".to_string()]), error: None };
        assert!(p.is_admin("NAT") && p.is_admin("desktop\\nat") && !p.is_admin("guest"));
        assert_eq!(p.file_for("nat"), (Some("/C:/ProgramData/ssh/administrators_authorized_keys".into()), ADMIN_FILE_LABEL, true));
        assert_eq!(p.file_for("guest"), (None, USER_FILE_LABEL, false));
        p.windows = false;
        assert!(!p.is_admin("nat"));
    }

    struct Fake {
        answers: Mutex<Vec<(Option<u32>, String)>>,
        commands: Mutex<Vec<String>>,
    }

    impl Fake {
        async fn run(&self, cmd: String) -> anyhow::Result<(Option<u32>, String)> {
            self.commands.lock().unwrap().push(cmd);
            let mut a = self.answers.lock().unwrap();
            if a.is_empty() {
                anyhow::bail!("no channel");
            }
            Ok(a.remove(0))
        }
    }

    #[tokio::test]
    async fn probe_stops_at_a_working_uname() {
        let f = Fake { answers: Mutex::new(vec![(Some(0), "Linux\n".into())]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert_eq!(p, Platform::not_windows());
        assert_eq!(f.commands.lock().unwrap().as_slice(), ["uname -s"]);
    }

    #[tokio::test]
    async fn probe_asks_powershell_when_uname_is_gits() {
        // Git for Windows 的 usr\bin 在 PATH 上：cmd.exe 也跑得出 uname，答 MSYS_NT-…。/ Git's uname, found from cmd.exe.
        let out = format!("C:\\ProgramData\n{MARK}\nBOX\\Administrator\n");
        let f = Fake { answers: Mutex::new(vec![(Some(0), "MSYS_NT-10.0-26100\n".into()), (Some(0), out)]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(p.windows && p.is_admin("administrator"));
        assert_eq!(f.commands.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn probe_asks_powershell_when_uname_fails() {
        let out = format!("C:\\ProgramData\n{MARK}\nBOX\\Administrator\nBOX\\nat\n");
        let f = Fake { answers: Mutex::new(vec![(Some(9009), String::new()), (Some(0), out)]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(p.windows && p.is_admin("nat") && !p.is_admin("bob"));
        assert_eq!(p.program_data.as_deref(), Some("/C:/ProgramData"));
        assert_eq!(f.commands.lock().unwrap().len(), 2);
        // 兩個都失敗：不是 Windows，但記下原因。/ Both failing: not Windows, with the reason kept.
        let f = Fake { answers: Mutex::new(vec![(Some(127), String::new()), (Some(127), String::new())]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(!p.windows && p.error.is_some());
        // 連 channel 都開不起來：記錯誤、短時間後重試。/ No channel at all: error, retried sooner.
        let f = Fake { answers: Mutex::new(vec![]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(p.error.is_some());
        let c = Cached { platform: p, at: Instant::now() - RETRY };
        assert!(!c.fresh(Instant::now()));
    }

    #[tokio::test]
    async fn an_unreadable_powershell_answer_is_a_failed_probe() {
        // PowerShell 跑成功卻沒有分隔行（被別的輸出蓋掉、模組回了別的東西）：不能當成「不是 Windows」。/ PowerShell ran
        // but printed no marker: that must not count as "not Windows".
        let f = Fake { answers: Mutex::new(vec![(Some(9009), String::new()), (Some(0), "C:\\ProgramData\n".into())]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(!p.windows && p.error.is_some(), "{p:?}");
        // 沒有獨立的分隔行（只是夾在別的字裡）也一樣。/ The same without the marker on a line of its own.
        let f = Fake { answers: Mutex::new(vec![(Some(9009), String::new()), (Some(0), format!("C:\\ProgramData\nnoise{MARK}noise\n"))]), commands: Mutex::new(vec![]) };
        assert!(probe_with(|c| f.run(c)).await.error.is_some());
    }

    #[test]
    fn the_shared_file_ignores_case_and_nothing_else_does() {
        assert!(same_file("/C:/ProgramData/ssh/administrators_authorized_keys", "/c:/programdata/SSH/administrators_authorized_keys"));
        assert!(!same_file("/home/pi/.ssh/authorized_keys", "/home/PI/.ssh/authorized_keys"), "POSIX paths are literal");
        assert!(!same_file("/C:/ProgramData/ssh/administrators_authorized_keys", "/C:/Users/nat/.ssh/authorized_keys"));
    }

    #[tokio::test]
    async fn an_empty_uname_answer_asks_powershell() {
        // uname 成功卻什麼都沒印：說不了是什麼平台，要問 PowerShell（這裡它答得出 Windows）。/ uname printed nothing:
        // that says no platform, so PowerShell is asked (and here says Windows).
        let out = format!("C:\\ProgramData\n{MARK}\nBOX\\nat\n");
        let f = Fake { answers: Mutex::new(vec![(Some(0), "\n".into()), (Some(0), out)]), commands: Mutex::new(vec![]) };
        let p = probe_with(|c| f.run(c)).await;
        assert!(p.windows && p.is_admin("nat"), "{p:?}");
    }
}
