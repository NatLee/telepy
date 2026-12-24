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
use std::io::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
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
    /// 祕密存在哪裡（`keyring` / `file`）。/ Where the secret is stored.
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

pub(crate) fn write_private(path: &std::path::Path, data: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| tr!("create {}", dir.display()))?;
    }
    // 暫存檔每次一個新名字：兩個 telepy 同時寫，才不會寫進同一個。/ A new name every time: two telepys writing at once must not write into the same temporary file.
    let tmp = path.with_file_name(crate::landing::part_name());
    let whole = crate::landing::make(&tmp, None, Some(0o600)).and_then(|mut file| file.write_all(data.as_bytes())).and_then(|()| std::fs::rename(&tmp, path));
    if whole.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    whole.with_context(|| tr!("write {}", path.display()))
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

fn read_file() -> BTreeMap<String, Secret> {
    std::fs::read_to_string(file_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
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

/// 存祕密；回存在哪裡（`keyring` / `file`）。/ Store the secret; returns where it went.
pub fn save_secret(server: &str, s: &Secret) -> Result<&'static str> {
    let data = serde_json::to_string(s)?;
    if use_keyring() && keyring_set(server, &data).is_ok() {
        // 檔案裡的舊值清掉（之前可能退回過檔案）。/ Drop an older file copy.
        let mut all = read_file();
        if all.remove(server).is_some() {
            write_private(&file_path(), &serde_json::to_string_pretty(&all)?)?;
        }
        return Ok("keyring");
    }
    let mut all = read_file();
    all.insert(server.to_string(), s.clone());
    write_private(&file_path(), &serde_json::to_string_pretty(&all)?)?;
    Ok("file")
}

pub fn load_secret(server: &str) -> Option<Secret> {
    if use_keyring() {
        if let Some(raw) = keyring_get(server) {
            if let Ok(s) = serde_json::from_str(&raw) {
                return Some(s);
            }
        }
    }
    read_file().remove(server)
}

pub fn forget(server: &str) -> Result<()> {
    keyring_delete(server);
    let mut all = read_file();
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
