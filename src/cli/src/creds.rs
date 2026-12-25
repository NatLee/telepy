//! 登入狀態：`config.json`（伺服器網址、登入方式——不含祕密）與祕密（API token 或 OAuth 的 access / refresh token）。
//! 祕密放系統金鑰圈（macOS Keychain、Windows 認證管理員）；Linux、`TELEPY_NO_KEYRING=1` 或金鑰圈不能用時放
//! `credentials.json`（權限 0600）。設定目錄：`TELEPY_CONFIG_DIR`，否則 `~/.config/telepy`（Windows：`%APPDATA%\telepy`）。
//! macOS 的 Keychain 一律經 Apple 的 `/usr/bin/security` 讀寫：項目信任的是那支（有 Apple 簽章、不會變的）程式，
//! 不是 telepy。telepy 自己只有 ad-hoc 簽章，每次更新雜湊都變，Keychain 就不認得它，每讀一次跳一個要登入密碼的視窗
//! （一次 `telepy vpn` 連跳三個）。舊版直接存的項目（服務名 `telepy`）第一次讀到時搬過來。
//! Sign-in state: `config.json` (server URL, how you signed in — no secrets) and the secret (an API token or the
//! OAuth access / refresh tokens). Secrets go to the OS keyring on macOS / Windows; on Linux, with
//! `TELEPY_NO_KEYRING=1` or when the keyring fails, to `credentials.json` (mode 0600).
//! macOS's Keychain is always used through Apple's `/usr/bin/security`: the item trusts that (Apple-signed, unchanging)
//! program, not telepy. telepy is only ad-hoc signed, so every update changes its hash, the Keychain no longer knows
//! it, and each read popped a dialog asking for the login password (three in a row for one `telepy vpn`). An item an
//! older telepy stored directly (service `telepy`) is moved over the first time it is read.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read as _, Seek as _, Write as _};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// 舊版（keyring crate 直接存）的服務名；Windows 仍然用它。/ The service name older versions stored under directly (the keyring crate); Windows still uses it.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const SERVICE: &str = "telepy";
/// macOS：經 `/usr/bin/security` 存的項目的服務名。/ macOS: the service name of the items stored through `/usr/bin/security`.
const MAC_SERVICE: &str = "telepy-cli";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 個人 API token（`tpt_…`）。/ A personal API token.
    Token,
    /// 瀏覽器的 OAuth 登入（access + refresh token）。/ The browser OAuth sign-in.
    Oauth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub server: String,
    pub kind: Kind,
    /// OAuth：動態註冊拿到的 client id。/ OAuth: the dynamically registered client id.
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    /// 登入時祕密放在哪裡（`keyring` / `file`），換新的也留在那裡（[`Alone::save`]）。/ Where signing in put the secret; a renewed one stays there ([`Alone::save`]).
    #[serde(default)]
    pub store: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Secret {
    pub access: String,
    #[serde(default)]
    pub refresh: Option<String>,
    /// access token 到期（Unix 秒）。/ When the access token expires (Unix seconds).
    #[serde(default)]
    pub expires_at: Option<i64>,
}

pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("TELEPY_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            return PathBuf::from(a).join("telepy");
        }
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(x).join("telepy");
    }
    home_dir().join(".config").join("telepy")
}

/// 家目錄（`~/.ssh` 就在這裡）。Windows 上先看 `USERPROFILE`：Windows 的 OpenSSH 讀的是 `%USERPROFILE%\.ssh`，不管 `HOME`
/// 是什麼（Git Bash 會設 `HOME`，有時還是 `/c/Users/…` 這種 MSYS 的寫法）。其他系統照舊看 `HOME`。
/// The home folder (where `~/.ssh` is). On Windows `USERPROFILE` comes first: Windows' OpenSSH reads
/// `%USERPROFILE%\.ssh` whatever `HOME` says (Git Bash sets `HOME`, sometimes as an MSYS path like `/c/Users/…`).
/// Elsewhere `HOME`, as before.
pub fn home_dir() -> PathBuf {
    let order: [&str; 2] = if cfg!(windows) { ["USERPROFILE", "HOME"] } else { ["HOME", "USERPROFILE"] };
    order.iter().find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty())).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Windows 上 `HOME` 指到 `USERPROFILE` 以外的資料夾（Git Bash / MSYS2 有時這樣設）：舊版 telepy 把 ssh 的檔寫在
/// 那裡，Windows 的 ssh 卻只讀 `USERPROFILE`。其他系統、或兩個一樣 = `None`。
/// On Windows, `HOME` naming a folder other than `USERPROFILE` (Git Bash / MSYS2 sometimes set it so): older telepy
/// versions wrote their ssh files there, while Windows' ssh reads only `USERPROFILE`. Other systems, or the same
/// folder = `None`.
pub fn old_home() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    other_home(std::env::var_os("USERPROFILE"), std::env::var_os("HOME"))
}

/// `HOME` 跟 `USERPROFILE` 是不同的資料夾時給 `HOME`（不分大小寫、`/` 與 `\` 一樣、結尾的斜線不算）。
/// `HOME` when it is another folder than `USERPROFILE` (case, `/` vs `\` and trailing slashes don't count).
pub fn other_home(profile: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let norm = |v: &std::ffi::OsString| v.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let (profile, home) = (profile.filter(|v| !v.is_empty())?, home.filter(|v| !v.is_empty())?);
    (norm(&profile) != norm(&home)).then(|| PathBuf::from(home))
}

/// 舊版留在 `<HOME>\.ssh` 的 Telepy 東西（[`old_home`]），一句一個：整個檔（Telepy 的）或 `config` 裡 Telepy 的
/// Include 那一行（檔裡別的主機不是 Telepy 的，不能叫人整個刪）。
/// What older versions left in `<HOME>\.ssh` ([`old_home`]), one phrase each: a whole file (Telepy's) or Telepy's
/// Include line in `config` (the other hosts in that file are not Telepy's, so it must not be deleted whole).
pub fn old_home_files(old: &std::path::Path) -> Vec<String> {
    let ssh = old.join(".ssh");
    let mut out: Vec<String> = [crate::sshcfg::INCLUDED_FILE, crate::managed::DIR, "telepy", "telepy_known_hosts"].iter().map(|n| ssh.join(n)).filter(|p| p.exists()).map(|p| p.display().to_string()).collect();
    let config = ssh.join("config");
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    if crate::sshcfg::has_include(&text) || crate::managed::has_dir_include(&text, &old.display().to_string()) {
        out.push(tr!("Telepy's entry (telepy.conf / telepy.d) in the Include line of {} (the whole line when nothing else is on it)", config.display()));
    }
    out
}

/// `sudo telepy …` 讀寫的是用 sudo 的那個人的設定資料夾時（macOS 的 sudo 不換 HOME；Linux 上是 `sudo -E`、
/// `TELEPY_CONFIG_DIR`），在裡面建的檔案與資料夾要交還給他（[`hand_back`]）：不然留下的是 root 的，那個人自己之後讀不到、
/// 也改不了，換新過的登入就這樣不見（「存著的登入不見了」）。回那個人（uid、gid）：這個位置上面最近存在的那一層資料夾
/// 是他的、而執行的不是他，才有。**只交還給用 sudo 的那個人**（`SUDO_UID`）：root 用到別人的資料夾時（服務的設定指到
/// 別的帳號底下、資料夾是別人先建好的）照舊是 root 的，不然資料夾的主人就能讓 root 把檔案（連 root 的登入）交給他。
/// When `sudo telepy …` reads and writes the settings folder of the person who ran sudo (macOS's sudo keeps HOME; on
/// Linux it is `sudo -E` or `TELEPY_CONFIG_DIR`), the files and folders made in it are handed back to them
/// ([`hand_back`]): otherwise root's files stay behind, which the person can neither read nor change afterwards, and a
/// renewed sign-in is gone that way ("the stored sign-in is gone"). Returns that person (uid, gid): only when the
/// nearest folder above this place that exists is theirs and they are not who runs this. **Handed back to the person
/// who ran sudo only** (`SUDO_UID`): where root uses anybody else's folder (a service's settings under another
/// account, a folder somebody made beforehand) what it makes stays root's, or the folder's owner could have root hand
/// files, root's sign-in among them, over to them.
pub(crate) fn sudoer_owning(place: &std::path::Path) -> Option<(u32, u32)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // 相對路徑走到最上面是空的那一層：就是現在這個資料夾。/ A relative path ends in an empty one at the top: that is the current folder.
        let mut above = place.ancestors().skip(1).map(|dir| if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir });
        let there = above.find_map(|dir| std::fs::metadata(dir).ok())?;
        let sudoer = std::env::var("SUDO_UID").ok().and_then(|uid| uid.parse().ok());
        // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
        the_sudoer(there.uid(), there.gid(), unsafe { libc::geteuid() }, sudoer)
    }
    #[cfg(not(unix))]
    {
        let _ = place;
        None
    }
}

/// 資料夾的主人（`uid`、`gid`）是不是用 sudo 的那個人，而執行的（`me`）是 root。純函式。/ Whether the folder's owner
/// (`uid`, `gid`) is the person who ran sudo, and whoever runs this (`me`) is root. Pure.
#[cfg(unix)]
fn the_sudoer(uid: u32, gid: u32, me: u32, sudoer: Option<u32>) -> Option<(u32, u32)> {
    (me == 0 && uid != me && sudoer == Some(uid)).then_some((uid, gid))
}

/// 把剛建的檔案交還（[`sudoer_owning`] 的答案；None = 什麼都不做）。交的是這個開著的檔本身，不再經過它的名字：名字在
/// 建好之後被換成別的東西（一個連結、另一個檔的硬連結），動到的也不會是那個東西。做不到就跟以前一樣。
/// Hand back a file that was just made (the answer of [`sudoer_owning`]; None = nothing to do). It is this open file
/// that changes hands, not whatever its name leads to: a name swapped after the file was made, for a link or for a
/// hard link to another file, never has that other thing handed over. Where it can't be done things are as before.
pub(crate) fn hand_back(made: &File, owner: Option<(u32, u32)>) {
    #[cfg(unix)]
    if let Some((uid, gid)) = owner {
        let _ = std::os::unix::fs::fchown(made, Some(uid), Some(gid));
    }
    #[cfg(not(unix))]
    let _ = (made, owner);
}

/// 建資料夾（連上面還不在的幾層）；建在用 sudo 的那個人的資料夾底下的，交還給他：打開它（不是資料夾、或是個連結就
/// 打不開），是執行的這個人的（剛建的；別人搶先建在那裡的不是）才交，交的是打開的那一個。建到一半失敗，建好的那幾層
/// 照樣交還。
/// Make a folder (and those above it that are not there yet); what is made under a folder of the person who ran sudo
/// is handed back to them: it is opened (which fails for anything that is no folder, and for a link), handed over only
/// when it is whoever's runs this (just made; one that somebody else put there first is not), and what was opened is
/// what changes hands. When the making fails half-way, the levels that were made are handed back all the same.
pub(crate) fn make_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let new: Vec<&std::path::Path> = dir.ancestors().take_while(|d| !d.as_os_str().is_empty() && !d.exists()).collect();
    let owner = new.last().and_then(|top| sudoer_owning(top));
    let made = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    if owner.is_some() {
        for level in &new {
            let mut open = OpenOptions::new();
            std::os::unix::fs::OpenOptionsExt::custom_flags(open.read(true), libc::O_DIRECTORY | libc::O_NOFOLLOW);
            if let Ok(level) = open.open(level) {
                // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
                if level.metadata().is_ok_and(|made| std::os::unix::fs::MetadataExt::uid(&made) == unsafe { libc::geteuid() }) {
                    hand_back(&level, owner);
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (&new, owner);
    made
}

/// 直接寫進這個檔，不換成新的：連結照舊寫進它指的檔，原本在的檔還是原本主人的、權限也照舊。這個名字底下本來什麼都
/// 沒有時才是新建的，那一個在 `sudo telepy …` 時交還給用 sudo 的人（[`hand_back`]）。給不必一次換上整份的檔（偏好設定、
/// 更新檢查的紀錄）；登入用 [`write_private`]。
/// Write into this file in place, not a new one moved in: a link is written through as before, and a file that was
/// there keeps its owner and its permissions. Only when nothing was there under this name is a new one made, and that
/// one is handed back to the person who ran sudo under `sudo telepy …` ([`hand_back`]). For files that need not be
/// replaced as a whole (the settings, the update check's note); the sign-in uses [`write_private`].
pub(crate) fn write_in_place(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        make_dir(dir)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            hand_back(&file, sudoer_owning(path));
            file.write_all(data)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::write(path, data),
        Err(e) => Err(e),
    }
}

pub(crate) fn write_private(path: &std::path::Path, data: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        make_dir(dir).with_context(|| tr!("create {}", dir.display()))?;
    }
    let owner = sudoer_owning(path);
    // 暫存檔每次一個新名字：兩個 telepy 同時寫，才不會寫進同一個。/ A new name every time: two telepys writing at once must not write into the same temporary file.
    let tmp = path.with_file_name(crate::landing::part_name());
    // 交還在改名之前：換上去的那一刻就已經是主人的檔。/ Handed back before the rename: the file is its owner's from the moment it is in place.
    let whole = crate::landing::make(&tmp, None, Some(0o600))
        .and_then(|mut file| {
            hand_back(&file, owner);
            file.write_all(data.as_bytes())
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if whole.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    whole.with_context(|| tr!("write {}", path.display()))
}

/// 這台電腦的登入只有一份，同時在跑的 telepy 都用它：換新的、登入、登出一次只有一個在做，就是拿著這個的那一個（用
/// [`alone`] 拿）。程式結束，不管怎麼結束的，系統就會放開。
/// The sign-in on this computer is one, used by every telepy that runs: renewing it, signing in and signing out are for
/// one at a time, the one holding this (from [`alone`]). The system lets go of it when a program ends, however it ends.
#[derive(Default)]
pub struct Alone(Option<File>);

impl Alone {
    /// 存祕密；回存在哪裡（`keyring` / `file`）。登入時放在哪裡，換新的就留在那裡（還沒放過 = 金鑰圈能用就放金鑰圈）：從 SSH 連進這台
    /// 電腦時打不開金鑰圈，登入才放在檔案；別的 telepy 換新時搬進金鑰圈的話，那邊就再也讀不到了。
    /// Store the secret; returns where it went. A renewed one stays where signing in put it (nowhere yet: in the keyring
    /// when that works). Over SSH into this computer the keyring doesn't open, which is why signing in there uses the
    /// file; moved into the keyring by whoever renews it next, the telepys over there could not read it any more.
    pub fn save(&self, p: &Profile, s: &Secret) -> Result<&'static str> {
        let went = save_to(&file_path(), p.store.as_deref(), &p.server, s, |data| use_keyring() && keyring_set(&p.server, data).is_ok())?;
        let _ = self.note(&s.access);
        Ok(went)
    }

    /// 在鎖的那個檔裡記下最後存的是哪一把：只有指紋，不是 token。/ Which one was stored last, noted in the file that is locked: a fingerprint, not the token.
    fn note(&self, access: &str) -> std::io::Result<()> {
        let Some(mut file) = self.0.as_ref() else { return Ok(()) };
        file.rewind()?;
        file.write_all(fingerprint(access).as_bytes())
    }

    /// 最後存的不是這一把（給存取權杖）。存著的這裡讀不到時（金鑰圈鎖著），從這裡還看得出別人換過沒有。沒有記的（舊版存的、這裡沒辦法鎖）
    /// 不算。/ The one stored last is another than this (an access token). When the stored one can't be read here (a locked
    /// keyring), this still tells whether somebody has renewed it. Nothing noted (stored by an older version, or nothing
    /// can be locked here) counts as no.
    pub fn stored_another_than(&self, access: &str) -> bool {
        let last = self.0.as_ref().and_then(|mut file| {
            let mut last = String::new();
            file.rewind().and_then(|()| file.read_to_string(&mut last)).ok().map(|_| last)
        });
        last.is_some_and(|last| !last.is_empty() && last != fingerprint(access))
    }
}

fn fingerprint(access: &str) -> String {
    crate::update::sha256_hex(access.as_bytes())
}

impl Drop for Alone {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = file.unlock();
        }
    }
}

/// 比一個請求的時限（30 秒）再長一點：換得順利的話早就換好了。/ A little longer than the time limit of one request (30 seconds): a renewal that goes well is long over by then.
const MY_TURN: Duration = Duration::from_secs(40);

/// 等輪到自己；`within` = 最多肯等多久。這裡沒辦法鎖（唯讀的資料夾、某些網路磁碟）就當作輪到了，跟以前一樣；一直輪不到是錯誤：
/// 前一個可能換到一半（網路卡住、被暫停、鑰匙圈在等人輸入密碼），這時拿存著的那一把再去換，伺服器會當作外流，整個登入就沒了。
/// Wait for one's turn, `within` at most. Where nothing can be locked (a read-only folder, some network disks) it counts
/// as come, as before. A turn that never comes is an error: the one before may be half-way through renewing (a stuck
/// network, a suspended program, a keychain waiting for somebody's password), and renewing once more with what is
/// stored then counts as leaked, which ends the whole sign-in.
pub fn alone(within: Option<Duration>) -> Result<Alone> {
    alone_in(&config_dir(), within.map_or(MY_TURN, |most| most.min(MY_TURN)))
}

fn alone_in(dir: &std::path::Path, limit: Duration) -> Result<Alone> {
    let since = Instant::now();
    let Ok(file) = lock_file(dir) else { return Ok(Alone(None)) };
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Alone(Some(file))),
            Err(TryLockError::Error(_)) => return Ok(Alone(None)),
            Err(TryLockError::WouldBlock) if since.elapsed() >= limit => bail!(ts!("another telepy has not finished with it")),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// 鎖的是另外一個檔：存登入的那兩個每次都換成新的檔案。設定資料夾不在（解除安裝了）就不建；別人的資料夾也不在裡面建，root 建的
/// 那個人自己打不開。
/// A file of its own is locked: the two that hold the sign-in are replaced by new files every time. A settings folder that
/// is gone (uninstalled) isn't made again, and nothing is made in somebody else's: the person couldn't open root's.
fn lock_file(dir: &std::path::Path) -> std::io::Result<File> {
    let mut open = OpenOptions::new();
    open.read(true).write(true).create(ours(dir)).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(dir.join("sign-in.lock"))
}

/// 這個資料夾是執行的這個人的。`sudo telepy …` 在 macOS 讀的是使用者的設定：那時在裡面建的檔會是 root 的，之後使用者自己就改不了。
/// The folder belongs to whoever runs this. On macOS `sudo telepy …` reads the person's settings: a file made there then
/// would be root's, and the person could not change it any more.
pub fn ours(dir: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
        std::fs::metadata(dir).is_ok_and(|dir| dir.uid() == unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    dir.is_dir()
}

pub fn load_profile() -> Option<Profile> {
    let raw = std::fs::read_to_string(config_dir().join("config.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_profile(p: &Profile) -> Result<()> {
    write_private(&config_dir().join("config.json"), &serde_json::to_string_pretty(p)?)
}

fn use_keyring() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows")) && std::env::var_os("TELEPY_NO_KEYRING").is_none()
}

fn file_path() -> PathBuf {
    config_dir().join("credentials.json")
}

fn read_file(file: &std::path::Path) -> BTreeMap<String, Secret> {
    std::fs::read_to_string(file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn keyring_set(server: &str, data: &str) -> Result<()> {
    keyring::Entry::new(SERVICE, server)?.set_password(data)?;
    Ok(())
}
#[cfg(target_os = "macos")]
fn keyring_set(server: &str, data: &str) -> Result<()> {
    mac::set(server, data)
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn keyring_set(_server: &str, _data: &str) -> Result<()> {
    anyhow::bail!("no keyring on this platform")
}

/// 舊版直接存的項目（Windows 一直是這個）。/ The item stored directly, as older versions did (always the one on Windows).
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn legacy_get(server: &str) -> Option<String> {
    keyring::Entry::new(SERVICE, server).ok()?.get_password().ok()
}

#[cfg(target_os = "windows")]
fn keyring_get(server: &str) -> Option<String> {
    legacy_get(server)
}
/// macOS：先讀經 `security` 存的；沒有就讀舊版的（這一次 Keychain 可能還會問），搬過來後刪掉舊的。
/// macOS: the item stored through `security` first; else an older version's (the Keychain may ask this one time),
/// moved over and the old one deleted.
#[cfg(target_os = "macos")]
fn keyring_get(server: &str) -> Option<String> {
    if let Some(raw) = mac::get(server) {
        return Some(raw);
    }
    let raw = legacy_get(server)?;
    if mac::set(server, &raw).is_ok() {
        legacy_delete(server);
    }
    Some(raw)
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn keyring_get(_server: &str) -> Option<String> {
    None
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn legacy_delete(server: &str) {
    if let Ok(e) = keyring::Entry::new(SERVICE, server) {
        let _ = e.delete_credential();
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn keyring_delete(server: &str) {
    #[cfg(target_os = "macos")]
    mac::delete(server);
    legacy_delete(server);
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn keyring_delete(_server: &str) {}

/// `security -i` 的一行：新增或更新項目，祕密寫成十六進位（`-X`），所以引號、反斜線都不必跳脫；這行從標準輸入送，
/// 不會出現在指令列（`ps` 看得到的地方）。伺服器網址含空白、引號或反斜線就不做（None）。
/// One `security -i` line adding or updating the item; the secret goes as hex (`-X`), so quotes and backslashes need no
/// escaping, and the line travels on standard input, never on a command line (`ps` would show it). None when the server
/// URL holds whitespace, a quote or a backslash.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn security_add_line(server: &str, data: &str) -> Option<String> {
    if server.is_empty() || server.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\' || c == '\'') {
        return None;
    }
    let hex: String = data.bytes().map(|b| format!("{b:02x}")).collect();
    Some(format!("add-generic-password -U -s {MAC_SERVICE} -a \"{server}\" -l \"Telepy CLI sign-in\" -X {hex}\n"))
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{security_add_line, MAC_SERVICE};
    use anyhow::{bail, Result};
    use std::io::Write;
    use std::process::{Command, Stdio};

    const SECURITY: &str = "/usr/bin/security";

    pub fn set(server: &str, data: &str) -> Result<()> {
        set_in(None, server, data)
    }

    pub fn get(server: &str) -> Option<String> {
        get_in(None, server)
    }

    pub fn delete(server: &str) {
        delete_in(None, server)
    }

    /// `keychain` = 某個 keychain 檔（測試用）；None = 使用者預設的那些。/ `keychain` = one keychain file (tests); None = the user's default ones.
    pub(super) fn set_in(keychain: Option<&str>, server: &str, data: &str) -> Result<()> {
        let Some(mut line) = security_add_line(server, data) else { bail!("this server URL can't be stored in the Keychain") };
        if let Some(k) = keychain {
            line = format!("{} \"{k}\"\n", line.trim_end());
        }
        let mut child = Command::new(SECURITY).arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        child.stdin.take().map(|mut i| i.write_all(line.as_bytes())).transpose()?;
        child.wait()?;
        // `security -i` 一行失敗也回 0：讀回來確認。/ `security -i` exits 0 even when the line failed: read it back.
        if get_in(keychain, server).as_deref() != Some(data) {
            bail!("the Keychain did not take the sign-in");
        }
        Ok(())
    }

    pub(super) fn get_in(keychain: Option<&str>, server: &str) -> Option<String> {
        let out = Command::new(SECURITY).args(["find-generic-password", "-s", MAC_SERVICE, "-a", server, "-w"]).args(keychain).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8(out.stdout).ok()?;
        Some(text.strip_suffix('\n').unwrap_or(&text).to_string())
    }

    pub(super) fn delete_in(keychain: Option<&str>, server: &str) {
        let _ = Command::new(SECURITY).args(["delete-generic-password", "-s", MAC_SERVICE, "-a", server]).args(keychain).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// [`Alone::save`]，檔案與金鑰圈由呼叫的人給。/ [`Alone::save`], with the file and the keyring from the caller.
fn save_to(file: &std::path::Path, kept: Option<&str>, server: &str, s: &Secret, keyring: impl FnOnce(&str) -> bool) -> Result<&'static str> {
    let mut all = read_file(file);
    if kept != Some("file") && keyring(&serde_json::to_string(s)?) {
        // 檔案裡的舊值清掉（之前可能退回過檔案）。/ Drop an older file copy.
        if all.remove(server).is_some() {
            write_private(file, &serde_json::to_string_pretty(&all)?)?;
        }
        return Ok("keyring");
    }
    all.insert(server.to_string(), s.clone());
    write_private(file, &serde_json::to_string_pretty(&all)?)?;
    Ok("file")
}

pub fn load_secret(p: &Profile) -> Option<Secret> {
    latest(read_file(&file_path()).remove(&p.server), p.store.as_deref(), || use_keyring().then(|| keyring_get(&p.server)).flatten())
}

/// 平常只有一邊有。金鑰圈不收（鎖著）就存到檔案，金鑰圈裡那把用過的還在；存進金鑰圈之後，檔案也可能清不掉（磁碟滿了）。兩邊都有時，
/// 後來存的才算數，它比較晚到期；看不出來就用檔案的。放在檔案裡的不去問金鑰圈（鎖著的會跳出視窗要密碼）。
/// Usually one of them holds it. Refused by the keyring (locked) it goes to the file, and the used one stays in the
/// keyring; or it is in the keyring and the file could not be cleared (a full disk). Of two, the one stored later counts,
/// which runs out later; the file's when that can't be told. For one that is kept in the file the keyring isn't asked (a
/// locked one would pop up a window for the password).
fn latest(file: Option<Secret>, kept: Option<&str>, keyring: impl FnOnce() -> Option<String>) -> Option<Secret> {
    if kept == Some("file") && file.is_some() {
        return file;
    }
    let keyring = keyring().and_then(|s| serde_json::from_str::<Secret>(&s).ok());
    match (file, keyring) {
        (Some(file), Some(keyring)) if file.expires_at.is_none() || keyring.expires_at <= file.expires_at => Some(file),
        (file, keyring) => keyring.or(file),
    }
}

pub fn forget(server: &str) -> Result<()> {
    keyring_delete(server);
    let mut all = read_file(&file_path());
    if all.remove(server).is_some() {
        write_private(&file_path(), &serde_json::to_string_pretty(&all)?)?;
    }
    let _ = std::fs::remove_file(config_dir().join("config.json"));
    Ok(())
}

/// `https://t.example/` → `https://t.example`（沒寫 scheme 當 https）。/ Normalise a server URL.
pub fn normalize_server(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches('/');
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    }
}

#[cfg(test)]
mod tests {
    /// 在自己的資料夾裡建的檔案與資料夾照舊是自己的。只有 `sudo telepy …` 在用 sudo 的那個人的資料夾裡建的才交還給他；那要
    /// 真的 sudo 才看得到，這裡看的是判斷本身。
    /// What is made in one's own folder stays one's own. Only what `sudo telepy …` makes in a folder of the person who
    /// ran sudo is handed back to them; seeing that takes a real sudo, and what is looked at here is the decision.
    #[test]
    fn only_what_is_made_in_the_sudoers_folder_is_handed_back() {
        #[cfg(unix)]
        // (資料夾的主人、群組、執行的人、用 sudo 的人) / (the folder's owner, its group, who runs this, who ran sudo)
        for (uid, gid, me, sudoer, want) in [
            (501, 20, 0, Some(501), Some((501, 20))),
            // 自己的資料夾（不管有沒有 sudo）。/ One's own folder (sudo or not).
            (501, 20, 501, None, None),
            (501, 20, 501, Some(501), None),
            (0, 0, 0, Some(501), None),
            // root 用到別人的資料夾：不是用 sudo 的那個人的就不交還。/ Root in somebody's folder: not handed back unless they ran sudo.
            (502, 20, 0, Some(501), None),
            (502, 20, 0, None, None),
            // 不是 root：交還不了，所以也不試（主人是 root 的 /tmp；`sudo -u alice` 是 bob 下的，在 bob 的資料夾裡）。
            // Not root: nothing can be handed back, and nothing is tried (a /tmp that is root's; `sudo -u alice` run by bob, in bob's folder).
            (0, 0, 501, None, None),
            (501, 20, 502, Some(501), None),
        ] {
            assert_eq!(super::the_sudoer(uid, gid, me, sudoer), want, "owner {uid}, run by {me}, sudo by {sudoer:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not/there/yet/config.json");
        assert_eq!(super::sudoer_owning(&file), None);
        super::write_private(&file, "{}").unwrap();
        assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), super::sudoer_owning(&file)), ("{}", None));
        // 直接寫進去的那一種：新的建出來，再寫一次是寫進同一個檔；連結寫進它指的檔，連結還在。
        // The kind written in place: a new one is made, a second write goes into the same file; a link is written through and stays a link.
        let plain = dir.path().join("deeper/prefs.json");
        super::write_in_place(&plain, b"one").unwrap();
        super::write_in_place(&plain, b"2").unwrap();
        assert_eq!(std::fs::read_to_string(&plain).unwrap(), "2");
        #[cfg(unix)]
        {
            let link = dir.path().join("link.json");
            std::os::unix::fs::symlink(&plain, &link).unwrap();
            super::write_in_place(&link, b"three").unwrap();
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink() && std::fs::read_to_string(&plain).unwrap() == "three");
        }
    }

    /// 好幾個 telepy 同時寫（一次開幾個視窗）：讀到的永遠是其中一個寫的整份，只有自己讀得到，暫存檔一個都不留。
    /// Several telepys writing at once (a few windows opened together): what is read is always the whole of what one of them wrote, only we can read it, and no temporary file stays.
    #[test]
    fn a_private_file_is_always_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("completion.json");
        let texts: Vec<String> = (1..=8).map(|n: usize| n.to_string().repeat(n * 3000)).collect();
        std::thread::scope(|scope| {
            for text in &texts {
                scope.spawn(|| {
                    for _ in 0..40 {
                        super::write_private(&path, text).unwrap();
                        let now = std::fs::read_to_string(&path).unwrap();
                        assert!(texts.contains(&now), "{} characters of nobody's", now.len());
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
    }

    /// 一次一個：前一個放開才輪到下一個，一直不放是錯誤；沒辦法鎖的地方（這裡是一個檔案擋在那裡）不等。
    /// One at a time: the next one's turn comes when the last lets go, and one that never does is an error; where nothing can be locked (a file is in the way here) there is no waiting.
    #[test]
    fn the_sign_in_is_for_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let first = alone_in(dir.path(), Duration::ZERO).unwrap();
        assert!(first.0.is_some());
        assert!(alone_in(dir.path(), Duration::from_millis(50)).is_err());
        let (waits, waiting) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let next = s.spawn(|| {
                waits.send(()).unwrap();
                alone_in(dir.path(), Duration::from_secs(20)).is_ok_and(|a| a.0.is_some())
            });
            waiting.recv().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            drop(first);
            assert!(next.join().unwrap());
        });
        let anywhere = alone_in(&dir.path().join("sign-in.lock"), Duration::ZERO).unwrap();
        assert!(anywhere.0.is_none() && !anywhere.stored_another_than("a1"));
        let gone = dir.path().join("gone");
        assert!(alone_in(&gone, Duration::ZERO).unwrap().0.is_none() && !gone.exists(), "a folder that isn't there stays away");
    }

    /// 記下的是最後存的那一把，下一個輪到的看得到；沒記過的不算換過。/ What is noted is the one stored last, for the next one to see; nothing noted doesn't count as renewed.
    #[test]
    fn the_next_one_sees_which_was_stored_last() {
        let dir = tempfile::tempdir().unwrap();
        let turn = || alone_in(dir.path(), Duration::ZERO).unwrap();
        assert!(!turn().stored_another_than("a0"));
        for (last, before) in [("a1", "a0"), ("a2", "a1")] {
            turn().note(last).unwrap();
            let next = turn();
            assert_eq!((next.stored_another_than(last), next.stored_another_than(before)), (false, true));
        }
        assert!(!std::fs::read_to_string(dir.path().join("sign-in.lock")).unwrap().contains("a2"));
    }

    /// 登入時放在哪裡，換新的就留在哪裡；金鑰圈不收時放檔案，之後收了，檔案裡的就清掉。金鑰圈是假的，不碰跑測試的人自己的。
    /// A renewed one stays where signing in put it; refused by the keyring it goes to the file, which is cleared once the keyring takes one again. The keyring is a stand-in, never the one of whoever runs the tests.
    #[test]
    fn a_renewed_one_stays_where_signing_in_put_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("credentials.json");
        for (n, (kept, takes, went, asked)) in [(None, false, "file", true), (None, true, "keyring", true), (Some("keyring"), false, "file", true), (Some("keyring"), true, "keyring", true), (Some("file"), true, "file", false)].into_iter().enumerate() {
            let mut given = None;
            let secret = Secret { access: format!("a{n}"), ..Default::default() };
            let keyring = |data: &str| {
                given = Some(data.to_string());
                takes
            };
            assert_eq!(save_to(&file, kept, "https://t.example", &secret, keyring).unwrap(), went, "{n}");
            assert_eq!(given.is_some(), asked, "{n}");
            assert_eq!(read_file(&file).remove("https://t.example").map(|s| s.access), (went == "file").then_some(secret.access), "{n}");
        }
    }

    /// 兩邊都有：後來存的那一份算數，它比較晚到期（清檔案時磁碟滿了、金鑰圈鎖著時存到檔案）。看不出來就是檔案的。放在檔案裡的不問金鑰圈。
    /// One in each: the one stored later counts, which runs out later (the disk was full when the file was to be cleared, or the keyring was locked and it went to the file). When that can't be told, the file's. For one that is kept in the file the keyring isn't asked.
    #[test]
    fn of_two_the_later_one_counts() {
        let one = |access: &str, expires_at: Option<i64>| Secret { access: access.into(), expires_at, ..Default::default() };
        let file = |expires_at| Some(one("file", expires_at));
        let keyring = |expires_at| Some(serde_json::to_string(&one("keyring", expires_at)).unwrap());
        for (n, (in_file, in_keyring, want)) in [
            (file(Some(9)), keyring(Some(5)), Some("file")),
            (file(Some(5)), keyring(Some(9)), Some("keyring")),
            (file(Some(5)), keyring(Some(5)), Some("file")),
            (file(None), keyring(Some(9)), Some("file")),
            (file(Some(5)), keyring(None), Some("file")),
            (file(Some(5)), None, Some("file")),
            (file(Some(5)), Some("not ours".to_string()), Some("file")),
            (None, keyring(None), Some("keyring")),
            (None, Some("not ours".to_string()), None),
            (None, None, None),
        ]
        .into_iter()
        .enumerate()
        {
            for kept in [None, Some("keyring")] {
                assert_eq!(latest(in_file.clone(), kept, || in_keyring.clone()).map(|s| s.access).as_deref(), want, "{n}");
            }
        }
        assert_eq!(latest(file(Some(5)), Some("file"), || panic!("it isn't kept there")).unwrap().access, "file");
        assert_eq!(latest(None, Some("file"), || keyring(None)).unwrap().access, "keyring", "an older telepy moved it");
    }

    #[test]
    fn another_home_only_when_it_is_another_folder() {
        let s = |v: &str| Some(std::ffi::OsString::from(v));
        for (profile, home, want) in [
            (s(r"C:\Users\Ann"), s(r"C:\Users\Ann"), None),
            (s(r"C:\Users\Ann"), s("c:/users/ann/"), None),
            (s(r"C:\Users\Ann"), s(r"C:\msys64\home\ann"), Some(r"C:\msys64\home\ann")),
            (s(r"C:\Users\Ann"), s(r"D:\home"), Some(r"D:\home")),
            (s(r"C:\Users\Ann"), None, None),
            (None, s(r"D:\home"), None),
            (s(r"C:\Users\Ann"), s(""), None),
        ] {
            assert_eq!(super::other_home(profile.clone(), home.clone()), want.map(std::path::PathBuf::from), "{profile:?} {home:?}");
        }
    }

    use super::*;

    #[test]
    fn server_urls() {
        assert_eq!(normalize_server("t.example/"), "https://t.example");
        assert_eq!(normalize_server("http://127.0.0.1:8787/"), "http://127.0.0.1:8787");
    }

    /// 真的 `security`，對一個暫時的 keychain 檔（登入鑰匙圈在沒有畫面的 session 裡是鎖著的）：新增、讀回、更新、刪除。
    /// The real `security` against a temporary keychain file (the login keychain is locked in a session without a
    /// screen): add, read back, update, delete.
    #[cfg(target_os = "macos")]
    #[test]
    fn keychain_through_security() {
        let dir = tempfile::tempdir().unwrap();
        let kc = dir.path().join("t.keychain-db").display().to_string();
        let ok = |args: &[&str]| std::process::Command::new("/usr/bin/security").args(args).output().is_ok_and(|o| o.status.success());
        if !ok(&["create-keychain", "-p", "pw", &kc]) || !ok(&["unlock-keychain", "-p", "pw", &kc]) {
            eoutln!("no keychain could be created here; skipped");
            return;
        }
        let server = "https://t.example";
        assert_eq!(mac::get_in(Some(&kc), server), None);
        let first = "{\"access\":\"tpt_a\\\"b c\",\"refresh\":null}";
        mac::set_in(Some(&kc), server, first).unwrap();
        assert_eq!(mac::get_in(Some(&kc), server).as_deref(), Some(first));
        mac::set_in(Some(&kc), server, "{\"access\":\"new\"}").unwrap();
        assert_eq!(mac::get_in(Some(&kc), server).as_deref(), Some("{\"access\":\"new\"}"));
        assert!(mac::set_in(Some(&kc), "https://a b", "{}").is_err());
        mac::delete_in(Some(&kc), server);
        assert_eq!(mac::get_in(Some(&kc), server), None);
        ok(&["delete-keychain", &kc]);
    }

    #[test]
    fn keychain_line_carries_the_secret_as_hex() {
        let line = security_add_line("https://t.example", "{\"a\":\"x y\\\"\"}").unwrap();
        assert_eq!(line, "add-generic-password -U -s telepy-cli -a \"https://t.example\" -l \"Telepy CLI sign-in\" -X 7b2261223a227820795c22227d\n");
        assert!(!line.contains("x y"));
        for bad in ["", "https://a b", "https://a\"b", "https://a\\b", "https://a'b", "https://a\nb"] {
            assert_eq!(security_add_line(bad, "{}"), None, "{bad:?}");
        }
    }
}
