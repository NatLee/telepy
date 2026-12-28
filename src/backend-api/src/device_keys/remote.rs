//! 裝置上 `~/.ssh/authorized_keys` 的讀寫（以服務金鑰登入該 OS 帳號；連線向 `ssh::pool` 借）。
//! 有 SFTP 的裝置走 russh + SFTP，寫入一律「寫暫存檔 → `posix-rename@openssh.com` 原子取代」：檔案裡有服務金鑰，寫到一半斷線
//! 不能留下半個檔案，否則 Telepy 從此登不進這個帳號。伺服器不支援 posix-rename 時拒絕改寫既有檔案。
//! **沒有 sftp 子系統的裝置**（OpenWrt 的 Dropbear 沒裝 openssh-sftp-server、精簡的 sshd）改走 exec：`sh -c` 的 `cat` 讀、
//! 「暫存檔 + `mv -f`」寫（同一目錄下的 rename 一樣是原子的）；BusyBox 就夠（沒有 stat、沒有 GNU 選項）。root 在 OpenWrt 的
//! Dropbear 讀的是 `/etc/dropbear/authorized_keys`，跟一鍵加入腳本選的是同一個檔案。
//! Reads and atomically rewrites a device account's `authorized_keys` over SFTP — or, on a device without the sftp
//! subsystem (Dropbear without openssh-sftp-server, minimal sshd), over exec with `cat` and tmp file + `mv -f`
//! (BusyBox is enough). Root on OpenWrt + Dropbear uses `/etc/dropbear/authorized_keys`, the same file the join script picks.
//!
//! Windows 管理員（`platform`）的金鑰在共用的 `%ProgramData%\ssh\administrators_authorized_keys`：Win32-OpenSSH 要求
//! 那個檔案的 ACL 只有 Administrators 與 SYSTEM，而 SFTP 建的暫存檔會繼承目錄 ACL、擁有者是建立它的帳號，
//! rename 過去後 sshd 可能以 "Bad owner or permissions" 拒讀 —— 所以那個檔案**就地改寫**（open → write → 截短），
//! 檔案本身、擁有者與 ACL 都不變。代價是寫到一半斷線會留下混合內容；行是整行寫的，壞掉的最多是尾端一行。
//! A Windows administrator's keys live in the shared admin file, whose ACL must be exactly Administrators + SYSTEM;
//! a tmp-file + rename would hand it the tmp file's owner / inherited ACL, so that file is rewritten **in place**
//! (open → write → truncate), keeping identity, owner and ACL. A mid-write disconnect can leave mixed content there.
//!
//! Windows 上正被別的程式開著的檔換不掉、也打不開來寫，連 Telepy 自己正在看它時都算：隔一下再試（[`IN_USE`]）。
//! On Windows a file that some program has open, Telepy's own look at it included, can be neither replaced nor opened
//! for writing: it is tried again shortly after ([`IN_USE`]).

use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::RawSftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, Packet, StatusCode};

use crate::ssh::exec;
use crate::ports::Device;
use crate::ssh::pool::Lease;
use crate::state::AppState;

// 讀 / 寫成功後記下內容（`DeviceKeys::record`），裝置金鑰面板就能顯示「裝置上實際有什麼」。
// After every successful read / write the content is recorded so the panel can show what is on the device.

const POSIX_RENAME: &str = "posix-rename@openssh.com";
/// authorized_keys 再大也不該超過這個；超過就不碰。/ Refuse to handle absurdly large files.
const MAX_SIZE: u64 = 1024 * 1024;
const CHUNK: usize = 32 * 1024;
const EXEC_TIMEOUT: Duration = Duration::from_secs(20);
/// Windows 上的檔正被別的程式開著時，每次再試之前等多久（合計 2.5 秒）。開著多半只有一下子：sshd 在檢查別人的登入，或 Telepy
/// 自己正在看它。/ How long to wait before each new try while some program has the file open on Windows (2.5 s in all).
/// Mostly that is for a moment: sshd checking somebody's login, or Telepy itself looking at it.
const IN_USE: [Duration; 5] = [Duration::from_millis(100), Duration::from_millis(200), Duration::from_millis(400), Duration::from_millis(800), Duration::from_millis(1000)];

/// 怎麼碰到檔案：SFTP（連線池的 channel），或每次開一個 exec channel 跑 `sh -c`。
/// How the file is reached: SFTP on a pooled channel, or one exec channel per operation.
enum Backend {
    Sftp { sftp: RawSftpSession, _lease: Lease, posix_rename: bool },
    Exec,
}

/// 欄位順序 = drop 順序：先關 SFTP channel，再歸還 lease。/ Drop the channel before returning the lease.
pub struct AuthorizedKeysFile {
    backend: Backend,
    state: AppState,
    dev: super::Device,
    account: String,
    dir: String,
    path: String,
    /// 找到它時用的路徑：經過符號連結的，還沒換成實際位置（見 [`AuthorizedKeysFile::is_at`]）。/ The path it was found by, through any symlink and not yet its real place (see [`AuthorizedKeysFile::is_at`]).
    found_by: String,
    /// None = 檔案不存在。
    mode: Option<u32>,
    /// Windows 管理員檔：就地改寫，不用暫存檔 + rename。/ The Windows admin file: rewritten in place.
    in_place: bool,
    /// 裝置是 Windows：開著的檔換不掉（[`Self::once_free`]）。/ The device is Windows: a file that is open can't be replaced ([`Self::once_free`]).
    windows: bool,
    /// 不記快照：面板顯示的是這個帳號平常讀的那個檔，順手開的別的檔（管理員自己的 `authorized_keys`）不能蓋掉它。
    /// No snapshot: the panel shows the file the account normally reads, and another file opened on the side (an
    /// administrator's own `authorized_keys`) must not replace it.
    quiet: bool,
    /// 裝置只讀這個檔：什麼時候看到的（見 [`super::FileSnapshot::no_other`]）。/ The device reads no other file: when that was seen (see [`super::FileSnapshot::no_other`]).
    no_other: Option<Instant>,
    /// 什麼時候開始找它的：有哪些檔是那之後看的，所以 [`Self::look`] 從那時算起。/ When finding it began: which files there are was
    /// seen after that, so a [`Self::look`] counts from then.
    since: Instant,
    /// 讀到的檔是 UTF-16 或帶 BOM：內容不變也要寫回成不帶 BOM 的 UTF-8（sshd 才讀得懂）。/ The file read was UTF-16 or
    /// had a BOM: written back as UTF-8 without a BOM even when the keys are right (so sshd can read it).
    tidy: std::sync::atomic::AtomicBool,
}

fn is_status(e: &SftpError, code: StatusCode) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == code)
}

/// 這次被拒絕，會不會是有人正開著那個檔：換掉它時 Windows 說 Permission denied；打開來寫是「共用違規」，Win32-OpenSSH 沒有對應的
/// 說法，只回 Failure。真的沒有權限時也是同樣的回答，所以只再試幾次。/ Whether this refusal may be somebody having the file
/// open: replacing it is "Permission denied" on Windows; opening it for writing is a sharing violation, which
/// Win32-OpenSSH has no word for but "Failure". Having no rights to it reads the same, so it is tried only a few times more.
fn maybe_in_use(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref(), Some(SftpError::Status(s)) if matches!(s.status_code, StatusCode::PermissionDenied | StatusCode::Failure))
}

/// 這個路徑實際在哪裡（跟著符號連結走）；問不到就是 None。/ Where this path really is (symlinks followed); None when the
/// device doesn't say.
async fn real_path(sftp: &RawSftpSession, path: &str) -> Option<String> {
    sftp.realpath(path).await.ok()?.files.into_iter().next().map(|f| f.filename)
}

fn ssh_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

/// exec 模式、[`super::locate`] 決定不了時的退路：帳號的 `~/.ssh/authorized_keys`。印 `PATH=` 與 `EXISTS=`。
/// The exec-mode fallback when [`super::locate`] could not decide: the account's `~/.ssh/authorized_keys`.
pub const LOCATE_SCRIPT: &str = r#"d=${HOME:-}; [ -n "$d" ] || d=$(cd ~ 2>/dev/null && pwd); p="$d/.ssh/authorized_keys"
printf 'PATH=%s\n' "$p"; if [ -f "$p" ]; then echo EXISTS=1; else echo EXISTS=0; fi"#;

/// 一個已知路徑存不存在（exec 模式）。/ Whether a known path exists (exec mode).
fn exists_script(path: &str) -> String {
    let p = crate::tunnel_service::sh_quote(path);
    format!("p={p}; printf 'PATH=%s\\n' \"$p\"; if [ -f \"$p\" ]; then echo EXISTS=1; else echo EXISTS=0; fi")
}

/// `LOCATE_SCRIPT` 的輸出 → (path, exists)。/ Parse the locator's output.
pub fn parse_locate(out: &str) -> Option<(String, bool)> {
    let mut path = None;
    let mut exists = false;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("PATH=") {
            if p.starts_with('/') {
                path = Some(p.to_string());
            }
        } else if line.trim() == "EXISTS=1" {
            exists = true;
        }
    }
    path.map(|p| (p, exists))
}

/// exec 模式的寫入：先建目錄（0700）、分段把內容寫到暫存檔（`exec::upload_commands`，Dropbear 一道指令 ≤ 9000 bytes），
/// 最後 `chmod 600` + `mv -f` 原子取代。回傳要依序執行的指令。/ The exec-mode write: directory (0700), the content in pieces
/// into a tmp file (Dropbear caps a command at 9000 bytes), then `chmod 600` + `mv -f`. The commands to run in order.
pub fn write_commands(path: &str, tmp: &str, content: &str) -> anyhow::Result<Vec<String>> {
    if content.len() as u64 > MAX_SIZE {
        bail!("authorized_keys is larger than {MAX_SIZE} bytes");
    }
    let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("/");
    let q = crate::tunnel_service::sh_quote;
    let body = if content.is_empty() || content.ends_with('\n') { content.to_string() } else { format!("{content}\n") };
    let mut cmds = vec![format!("umask 077; mkdir -p {d} && chmod 700 {d} 2>/dev/null; true", d = q(dir))];
    cmds.extend(exec::upload_commands(tmp, &body));
    cmds.push(format!("chmod 600 {t} && mv -f {t} {p} || {{ rm -f {t}; exit 1; }}", t = q(tmp), p = q(path)));
    Ok(cmds)
}

impl AuthorizedKeysFile {
    /// 這次讀寫不記快照（見 `quiet`）。/ Keep this file's reads and writes out of the panel's snapshots.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    fn note(&self, content: Option<String>, path: Option<String>, since: Instant) -> super::FileSnapshot {
        // 打開時不存在的檔不算：讓 Telepy 進來的是放著它金鑰的那個檔，這時已經不在這裡了，裝置讀的可能是別的。
        // Not for a file that wasn't there when it was opened: what lets Telepy in is a file with its key, which is no longer here then, and
        // the device may well read another.
        let no_other = self.no_other.filter(|_| self.exists());
        let seen = super::FileSnapshot { since, content, at: chrono::Utc::now(), error: None, path, no_other };
        if !self.quiet {
            self.state.device_keys.record(self.dev, &self.account, seen.clone());
        }
        seen
    }

    /// 以服務金鑰登入 `username`，找出 `~/.ssh`（`for_write` 時不存在就建立，0700），記下 `authorized_keys` 的實際路徑與權限。
    /// Windows 管理員帳號改用 `%ProgramData%\ssh\administrators_authorized_keys`（平台探測一次，快取）。
    /// 稽核只讀，不建目錄。/ Read-only callers (the audit) never create `~/.ssh`.
    ///
    /// `locked` = 呼叫者拿著這台裝置的鎖（`DeviceKeys::lock_device`），所以找檔案時可以短暫寫檔、登入試（見 `locate`）。
    /// `locked` = the caller holds the device's lock (`DeviceKeys::lock_device`), so finding the file may write briefly
    /// and test a login (see `locate`).
    pub async fn open(state: &AppState, username: &str, dev: super::Device, for_write: bool, locked: bool) -> anyhow::Result<Self> {
        let platform = state.device_keys.platform(state, dev, username).await;
        Self::open_on(state, username, dev, for_write, locked, &platform).await
    }

    /// 同 [`Self::open`]，但平台由呼叫者給：先用平台決定「哪些帳號共用這個檔」的人（`device_keys::sync_tunnel`、手動移除）
    /// 要讓開檔用的是同一份答案——兩次各查一次的話，快取剛好在中間過期就會一邊當共用檔、一邊當各自的檔。
    /// As [`Self::open`], with the platform given by the caller: whoever first decides from the platform which accounts
    /// share this file (`device_keys::sync_tunnel`, the manual removal) must have the file opened by that same answer —
    /// two separate lookups could disagree when the cache expires in between.
    pub async fn open_on(state: &AppState, username: &str, dev: super::Device, for_write: bool, locked: bool, platform: &super::platform::Platform) -> anyhow::Result<Self> {
        let (reverse_port, since) = (dev.port, Instant::now());
        let (admin_file, _, _) = platform.file_for(username);
        // POSIX 裝置：伺服器讀哪個檔由 `locate` 依證據決定（SFTP 與 exec 一樣）；Windows 照平台的規則。
        // POSIX devices: `locate` decides from evidence which file the server reads (SFTP and exec alike); Windows
        // follows its platform rule.
        let located = if admin_file.is_none() && !platform.windows { state.device_keys.keys_file(state, dev, username, locked).await } else { None };
        let by_the_files = located.as_ref().and_then(|l| l.no_other);
        let no_other = if platform.windows { Some(since) } else { by_the_files }.filter(|_| platform.error.is_none());
        let located = located.map(|l| l.path);
        let (lease, channel) = state.pool.session_channel(state, dev, username).await?;
        let channel = match crate::ssh::device::open_sftp(channel).await {
            Ok(c) => c,
            Err(e) if e.to_string().contains("no sftp subsystem") => {
                drop(lease);
                if admin_file.is_some() {
                    bail!("the device has no sftp subsystem, and a Windows administrator's key file needs SFTP");
                }
                return Self::open_exec(state, username, dev, located, (no_other, since)).await;
            }
            Err(e) => return Err(e),
        };
        let sftp = RawSftpSession::new(channel.into_stream());
        sftp.set_timeout(20);
        let version = match sftp.init().await {
            Ok(v) => v,
            Err(e) => {
                // Dropbear 接受 sftp 子系統的要求後才去找 sftp-server（OpenWrt 沒裝 openssh-sftp-server）：channel 立刻關掉，
                // init 失敗。/ Dropbear accepts the subsystem request and only then fails to start sftp-server: init fails.
                drop(sftp);
                drop(lease);
                if admin_file.is_some() {
                    bail!("sftp init: {e} (a Windows administrator's key file needs SFTP)");
                }
                tracing::debug!(port = reverse_port, account = username, error = %e, "device keys: no working sftp, using exec");
                return Self::open_exec(state, username, dev, located, (no_other, since)).await;
            }
        };
        let posix_rename = version.extensions.get(POSIX_RENAME).is_some_and(|v| v == "1");

        let split = |p: &str| p.rsplit_once('/').map(|(d, f)| (d.to_string(), f.to_string())).unwrap_or_default();
        let (ssh_dir, file_name, in_place) = match (admin_file, located) {
            (Some(path), _) => (split(&path).0, "administrators_authorized_keys".to_string(), true),
            (None, Some(path)) => {
                let (dir, file) = split(&path);
                (dir, file, false)
            }
            (None, None) => {
                let home = sftp.realpath(".").await.context("resolve home directory")?.files.first().map(|f| f.filename.clone()).context("resolve home directory")?;
                (format!("{}/.ssh", home.trim_end_matches('/')), "authorized_keys".to_string(), false)
            }
        };
        match sftp.stat(ssh_dir.as_str()).await {
            Ok(a) if a.attrs.is_dir() => {}
            Ok(_) => bail!("{ssh_dir} exists but is not a directory"),
            Err(e) if is_status(&e, StatusCode::NoSuchFile) && for_write => {
                let attrs = FileAttributes { permissions: Some(0o700), ..FileAttributes::empty() };
                sftp.mkdir(ssh_dir.as_str(), attrs).await.with_context(|| format!("create {ssh_dir}"))?;
            }
            Err(e) if is_status(&e, StatusCode::NoSuchFile) => {
                let path = format!("{ssh_dir}/{file_name}");
                let backend = Backend::Sftp { sftp, _lease: lease, posix_rename };
                return Ok(Self { backend, state: state.clone(), dev, account: username.to_string(), dir: ssh_dir, found_by: path.clone(), path, mode: None, in_place, windows: platform.windows, quiet: false, no_other, since, tidy: Default::default() });
            }
            Err(e) => return Err(e).with_context(|| format!("stat {ssh_dir}")),
        }
        let link = format!("{ssh_dir}/{file_name}");
        // 符號連結：改它指向的檔案，不要把連結換成一般檔案。/ Follow a symlinked authorized_keys.
        let (path, mode) = match sftp.stat(link.as_str()).await {
            Ok(a) => {
                if a.attrs.size.unwrap_or(0) > MAX_SIZE {
                    bail!("{link} is larger than {MAX_SIZE} bytes");
                }
                (real_path(&sftp, &link).await.unwrap_or_else(|| link.clone()), Some(a.attrs.permissions.unwrap_or(0o600) & 0o7777))
            }
            // 還沒有這個檔：目錄的實際位置加上檔名，就是它建好之後會開到的路徑。紀錄認的是路徑，家目錄在連結後面時兩次要一樣。
            // Not there yet: its directory's real place and its name, the path it is opened at once it exists. Records go
            // by the path, so with a home behind a link both times have to give the same one.
            Err(e) if is_status(&e, StatusCode::NoSuchFile) => (real_path(&sftp, &ssh_dir).await.map_or_else(|| link.clone(), |dir| format!("{}/{file_name}", dir.trim_end_matches('/'))), None),
            Err(e) => return Err(e).with_context(|| format!("stat {link}")),
        };
        let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or(ssh_dir);
        let backend = Backend::Sftp { sftp, _lease: lease, posix_rename };
        Ok(Self { backend, state: state.clone(), dev, account: username.to_string(), dir, path, found_by: link, mode, in_place, windows: platform.windows, quiet: false, no_other, since, tidy: Default::default() })
    }

    /// 沒有 SFTP：`locate` 決定的檔案（決定不了 = [`LOCATE_SCRIPT`] 的預設）。/ No SFTP: the file `locate` chose
    /// (or [`LOCATE_SCRIPT`]'s default).
    async fn open_exec(state: &AppState, username: &str, dev: super::Device, located: Option<String>, (no_other, since): (Option<Instant>, Instant)) -> anyhow::Result<Self> {
        let script = located.as_deref().map_or_else(|| LOCATE_SCRIPT.to_string(), exists_script);
        let out = Self::exec_in(state, dev, username, &format!("sh -c {}", crate::tunnel_service::sh_quote(&script))).await.context("locate authorized_keys over exec (no sftp subsystem)")?;
        let (path, exists) = parse_locate(&out).context("locate authorized_keys over exec: unexpected answer")?;
        let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_else(|| "/".into());
        Ok(Self { backend: Backend::Exec, state: state.clone(), dev, account: username.to_string(), dir, found_by: path.clone(), path, mode: exists.then_some(0o600), in_place: false, windows: false, quiet: false, no_other, since, tidy: Default::default() })
    }

    /// 開一個 exec channel 跑指令；非 0 結束就報錯（帶 stderr）。/ Run one command on a fresh exec channel.
    async fn exec_in(state: &AppState, dev: Device, username: &str, command: &str) -> anyhow::Result<String> {
        let (_lease, channel) = state.pool.session_channel(state, dev, username).await?;
        let r = exec::run_on(channel, command, EXEC_TIMEOUT, (MAX_SIZE as usize).saturating_add(4096)).await?;
        if r.timed_out {
            bail!("the device did not answer in time");
        }
        if r.exit_code != Some(0) {
            bail!("{}", r.stderr.text.trim().lines().last().unwrap_or("the command failed on the device"));
        }
        Ok(r.stdout.text)
    }

    /// 讀到的檔要整理成不帶 BOM 的 UTF-8 嗎（見 `tidy`）。/ Whether the file read needs writing back as plain UTF-8.
    pub fn needs_tidy(&self) -> bool {
        self.tidy.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 實際讀 / 寫的檔案路徑。/ The path actually read and written.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// 說得出這個檔的每個路徑：實際的位置，和找到它時用的。/ Every path that means this file: where it really is, and the one it was found by.
    pub fn paths(&self) -> [&str; 2] {
        [&self.path, &self.found_by]
    }

    /// 記下的路徑說的是不是這個檔。兩種路徑都算：建檔那一刻問不到實際位置時，記下的是經過連結的那個（以前的版本建檔時都是）；
    /// 只認實際位置的話，那些金鑰就被當成別的檔的，再也沒有人拿掉。
    /// Whether a recorded path means this file. Both kinds do: where the real place couldn't be asked for as the file was
    /// created, the path through the link was recorded (earlier versions always did on creating one). Going by the real
    /// place alone those keys would count as another file's, and nobody would ever take them off.
    pub fn is_at(&self, recorded: &str) -> bool {
        self.paths().iter().any(|path| super::platform::same_file(recorded, path))
    }

    pub fn exists(&self) -> bool {
        self.mode.is_some()
    }

    /// 走 exec（裝置沒有 SFTP）。/ Reached over exec (the device has no SFTP).
    pub fn via_exec(&self) -> bool {
        matches!(self.backend, Backend::Exec)
    }

    /// 內容；沒有這個檔就是空的。/ The content; empty when there is no such file.
    pub async fn read(&self) -> anyhow::Result<String> {
        Ok(self.look().await?.content.unwrap_or_default())
    }

    /// 看一次：這次看到的，也記下來。寫的人照它改檔案，所以回的是自己讀到的，不是紀錄裡最新的（[`super::DeviceKeys::record`]）。
    /// One look: what it saw, which is kept as well. A writer changes the file by it, so it is what was read here and not the newest one
    /// on record ([`super::DeviceKeys::record`]).
    pub async fn look(&self) -> anyhow::Result<super::FileSnapshot> {
        if self.mode.is_none() {
            return Ok(self.note(None, self.reported_path(), self.since));
        }
        let text = match &self.backend {
            Backend::Exec => {
                let out = Self::exec_in(&self.state, self.dev, &self.account, &format!("cat {}", crate::tunnel_service::sh_quote(&self.path))).await.context("read authorized_keys")?;
                if out.len() as u64 > MAX_SIZE {
                    bail!("authorized_keys is larger than {MAX_SIZE} bytes");
                }
                // exec 只用在 POSIX 裝置（Windows 一律 SFTP）：只拿掉可能有的 UTF-8 BOM。/ Exec serves POSIX devices only
                // (Windows always has SFTP): only a UTF-8 BOM is dropped.
                // NUL 不會出現在 UTF-8 的金鑰檔裡：有就是混了編碼（UTF-16 接在後面），不讀也不寫。/ A UTF-8 key file has no
                // NUL: one means mixed encodings (UTF-16 appended), so it is neither read nor written.
                if out.contains('\0') {
                    bail!("{} cannot be read: it is in mixed encodings; save it as UTF-8 and try again", self.path);
                }
                if let Some(rest) = out.strip_prefix('\u{feff}') {
                    // exec 的輸出是 lossy 解碼的：有替代字元就不單為了整理寫回。/ Exec output is decoded lossily: with a
                    // replacement character it is not rewritten just to tidy.
                    self.tidy.store(!rest.contains('\u{fffd}'), std::sync::atomic::Ordering::Relaxed);
                    rest.to_string()
                } else {
                    out
                }
            }
            Backend::Sftp { sftp, .. } => {
                let handle = sftp.open(self.path.as_str(), OpenFlags::READ, FileAttributes::empty()).await.with_context(|| format!("open {}", self.path))?.handle;
                let mut buf = Vec::new();
                let result = async {
                    loop {
                        match sftp.read(handle.as_str(), buf.len() as u64, CHUNK as u32).await {
                            Ok(d) if d.data.is_empty() => break,
                            Ok(d) => buf.extend_from_slice(&d.data),
                            Err(e) if is_status(&e, StatusCode::Eof) => break,
                            Err(e) => return Err(anyhow::Error::from(e).context("read authorized_keys")),
                        }
                        if buf.len() as u64 > MAX_SIZE {
                            bail!("authorized_keys is larger than {MAX_SIZE} bytes");
                        }
                    }
                    Ok(())
                }
                .await;
                let _ = sftp.close(handle.as_str()).await;
                result?;
                let (text, tidy) = super::authorized_keys::decode_file(&buf).map_err(|why| anyhow::anyhow!("{} cannot be read: {why}; save it as UTF-8 and try again", self.path))?;
                self.tidy.store(tidy, std::sync::atomic::Ordering::Relaxed);
                text
            }
        };
        Ok(self.note(Some(text), self.reported_path(), self.since))
    }

    /// 面板上顯示的路徑：exec 模式，或伺服器讀的不是家目錄的 `~/.ssh/authorized_keys`（例如 `/etc/dropbear/authorized_keys`）
    /// 時回報實際路徑；否則維持平台的標籤，不把每台裝置的絕對家目錄攤出來。/ The path shown in the panel: the real one in
    /// exec mode or when the server reads something other than `~/.ssh/authorized_keys`; else the platform label.
    fn reported_path(&self) -> Option<String> {
        (!self.in_place && (self.via_exec() || !self.path.ends_with("/.ssh/authorized_keys"))).then(|| self.path.clone())
    }

    /// 原子取代整個檔案（保留原本的權限；新檔 0600）。Windows 管理員檔則就地改寫（見模組說明）。`read` = 用這個物件讀到、
    /// `content` 照著它改出來的內容：要等檔案有空時，先確定它還是那樣（[`Self::once_free`]）。
    /// Replaces the whole file atomically (its mode kept; a new one is 0600), the Windows admin file in place (see the
    /// module's notes). `read` = what was read through this object and `content` was made from: when it has to wait for
    /// the file to be free, that is what the file must still hold ([`Self::once_free`]).
    pub async fn write(&self, read: &str, content: &str) -> anyhow::Result<()> {
        if self.in_place {
            return self.write_in_place(read, content).await;
        }
        let tmp = format!("{}/.authorized_keys.telepy-{:016x}", self.dir, rand::random::<u64>());
        let (sftp, posix_rename) = match &self.backend {
            Backend::Exec => {
                for cmd in write_commands(&self.path, &tmp, content)? {
                    if let Err(e) = Self::exec_in(&self.state, self.dev, &self.account, &format!("sh -c {}", crate::tunnel_service::sh_quote(&cmd))).await {
                        let _ = Self::exec_in(&self.state, self.dev, &self.account, &format!("rm -f {}", crate::tunnel_service::sh_quote(&tmp))).await;
                        return Err(e.context("write authorized_keys over exec"));
                    }
                }
                self.note(Some(content.to_string()), Some(self.path.clone()), Instant::now());
                return Ok(());
            }
            Backend::Sftp { sftp, posix_rename, .. } => (sftp, *posix_rename),
        };
        if self.mode.is_some() && !posix_rename {
            bail!("the device's SFTP server does not support {POSIX_RENAME}, so authorized_keys cannot be replaced safely");
        }
        let mode = self.mode.unwrap_or(0o600);
        let attrs = FileAttributes { permissions: Some(mode), ..FileAttributes::empty() };
        let handle = sftp.open(tmp.as_str(), OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE, attrs).await.with_context(|| format!("create {tmp}"))?.handle;
        let written = async {
            for (i, chunk) in content.as_bytes().chunks(CHUNK).enumerate() {
                sftp.write(handle.as_str(), i.saturating_mul(CHUNK) as u64, chunk.to_vec()).await.context("write authorized_keys")?;
            }
            anyhow::Ok(())
        }
        .await;
        let closed = sftp.close(handle.as_str()).await;
        let renamed = match (written, closed) {
            (Err(e), _) => Err(e),
            (_, Err(e)) => Err(anyhow::Error::from(e).context("close authorized_keys")),
            _ => self.replace(sftp, posix_rename, &tmp, read).await,
        };
        match &renamed {
            Ok(()) => {
                self.note(Some(content.to_string()), self.reported_path(), Instant::now());
            }
            Err(_) => {
                let _ = sftp.remove(tmp.as_str()).await;
            }
        }
        renamed
    }

    /// 就地改寫：開檔（不截短）→ 從頭寫新內容 → 截短到新長度。擁有者與 ACL 不變。
    /// In place: open without truncating, write from offset 0, then truncate to the new length. Owner and ACL stay.
    async fn write_in_place(&self, read: &str, content: &str) -> anyhow::Result<()> {
        let Backend::Sftp { sftp, .. } = &self.backend else { bail!("the Windows administrator key file needs SFTP") };
        let open = || async { sftp.open(self.path.as_str(), OpenFlags::WRITE | OpenFlags::CREATE, FileAttributes::empty()).await.with_context(|| format!("open {} for writing", self.path)) };
        let handle = self.once_free(read, open).await?.handle;
        let written = async {
            for (i, chunk) in content.as_bytes().chunks(CHUNK).enumerate() {
                sftp.write(handle.as_str(), i.saturating_mul(CHUNK) as u64, chunk.to_vec()).await.context("write administrators_authorized_keys")?;
            }
            let attrs = FileAttributes { size: Some(content.len() as u64), ..FileAttributes::empty() };
            sftp.fsetstat(handle.as_str(), attrs).await.context("truncate administrators_authorized_keys")?;
            anyhow::Ok(())
        }
        .await;
        let closed = sftp.close(handle.as_str()).await;
        written?;
        closed.context("close administrators_authorized_keys")?;
        self.note(Some(content.to_string()), None, Instant::now());
        Ok(())
    }

    /// 換掉檔案、或打開來寫的那一步。Windows 上被拒絕、可能是有人正開著它，就等一下再試（[`IN_USE`]）；每次再試之前重讀一遍：
    /// 跟 `read` 不一樣，就是等的時候有人存了檔，不拿之前改好的蓋過去。別的系統上，被拒絕就是被拒絕。
    /// The step that replaces the file, or opens it for writing. Refused on Windows, perhaps because somebody has it
    /// open, it is tried again a little later ([`IN_USE`]), and read once more before each try: other than `read`, it was
    /// saved by somebody meanwhile and isn't overwritten with what was made from the old content. On any other system a
    /// refusal is a refusal.
    async fn once_free<T, F: std::future::Future<Output = anyhow::Result<T>>>(&self, read: &str, step: impl Fn() -> F) -> anyhow::Result<T> {
        let mut refused = match step().await {
            Err(e) if self.windows && self.exists() && maybe_in_use(&e) => e,
            done => return done,
        };
        let began = Instant::now();
        for wait in IN_USE {
            tokio::time::sleep(wait).await;
            match self.read().await {
                Ok(now) if now != read => bail!("{} changed while Telepy was waiting to write it, so nothing was written", self.path),
                Ok(_) => {}
                // 連讀都不行：還在用。/ It can't even be read: still in use.
                Err(_) => continue,
            }
            match step().await {
                Err(e) if maybe_in_use(&e) => refused = e,
                done => {
                    if done.is_ok() {
                        tracing::info!(tunnel_id = self.dev.tunnel_id, account = %self.account, waited_ms = began.elapsed().as_millis() as u64, "device keys: the key file was in use on the device; written once it was free");
                    }
                    return done;
                }
            }
        }
        Err(refused)
    }

    async fn replace(&self, sftp: &RawSftpSession, posix_rename: bool, tmp: &str, read: &str) -> anyhow::Result<()> {
        // 權限：umask 可能吃掉 open 時給的 mode，補一次。/ umask may have masked the requested mode.
        let attrs = FileAttributes { permissions: Some(self.mode.unwrap_or(0o600)), ..FileAttributes::empty() };
        let _ = sftp.setstat(tmp, attrs).await;
        if posix_rename {
            let mut data = Vec::new();
            ssh_string(&mut data, tmp);
            ssh_string(&mut data, &self.path);
            let rename = || async {
                match sftp.extended(POSIX_RENAME, data.clone()).await {
                    Ok(Packet::Status(s)) if s.status_code == StatusCode::Ok => Ok(()),
                    Ok(Packet::Status(s)) => Err(SftpError::Status(s)),
                    Ok(_) => Err(SftpError::UnexpectedPacket),
                    Err(e) => Err(e),
                }
                .context("posix-rename authorized_keys")
            };
            self.once_free(read, rename).await
        } else {
            // 只有在目標不存在時才會走到這裡（見 write）。/ Only reached when the target does not exist.
            sftp.rename(tmp, self.path.as_str()).await.context("rename authorized_keys")?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_output_is_parsed() {
        assert_eq!(parse_locate("PATH=/root/.ssh/authorized_keys\nEXISTS=0\n"), Some(("/root/.ssh/authorized_keys".into(), false)));
        assert_eq!(parse_locate("PATH=/etc/dropbear/authorized_keys\nEXISTS=1\n"), Some(("/etc/dropbear/authorized_keys".into(), true)));
        assert_eq!(parse_locate("PATH=relative\nEXISTS=1\n"), None, "a relative path is refused");
        assert_eq!(parse_locate("garbage"), None);
        assert!(!LOCATE_SCRIPT.contains("stat "), "BusyBox on OpenWrt has no stat");
    }

    #[test]
    fn write_commands_are_atomic_quoted_and_chunked() {
        let c = write_commands("/root/.ssh/authorized_keys", "/root/.ssh/.tmp", "ssh-ed25519 AAAA a\nssh-ed25519 BBBB b").unwrap();
        assert_eq!(c.len(), 3, "{c:?}");
        assert_eq!(c[0], "umask 077; mkdir -p '/root/.ssh' && chmod 700 '/root/.ssh' 2>/dev/null; true");
        assert_eq!(c[1], "umask 077; printf '%s' 'ssh-ed25519 AAAA a\nssh-ed25519 BBBB b\n' > '/root/.ssh/.tmp'", "a final newline is added");
        assert_eq!(c[2], "chmod 600 '/root/.ssh/.tmp' && mv -f '/root/.ssh/.tmp' '/root/.ssh/authorized_keys' || { rm -f '/root/.ssh/.tmp'; exit 1; }");
        // 長檔案分成好幾段（Dropbear 的 9000 bytes 上限）。/ A long file goes in several pieces.
        let long = "ssh-ed25519 AAAA k\n".repeat(1200);
        let c = write_commands("/a/k", "/a/t", &long).unwrap();
        assert!(c.len() > 4 && c.iter().all(|x| x.len() <= exec::MAX_COMMAND), "{} commands", c.len());
        assert!(write_commands("/a/k", "/a/t", &"k".repeat(MAX_SIZE as usize + 1)).is_err());
        let it = write_commands("/it's/k", "/it's/t", "").unwrap();
        assert!(it[0].contains("'/it'\\''s'"), "{}", it[0]);
    }
}
