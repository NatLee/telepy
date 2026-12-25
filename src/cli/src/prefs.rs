//! 每台伺服器的偏好設定（`<設定目錄>/prefs.json`）：「不用幫我把金鑰放上這台裝置的清單」的回答（金鑰可能是用別的
//! 方式加的；說過不用就不再問），以及以前 `telepy config fallback` 存的選擇——現在只有舊版寫的 `_carrier` 行還讀它
//! （`never` = 不改走 SSH 的 port，見 `carrier::may_fall_back`），沒有指令再寫它。
//! Per-server preferences (`<config dir>/prefs.json`): the "don't put my key on this device's list" answers (the key
//! may have been added another way; once declined, not asked again), and what `telepy config fallback` used to save —
//! now read only by `_carrier` lines older versions wrote (`never` = keep off the SSH port, see
//! `carrier::may_fall_back`); no command writes it any more.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// 網頁 port 連不到時怎麼辦。/ What to do when the web port can't be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fallback {
    /// 在終端機問（沒有終端機就不退回）。/ Ask in the terminal (no terminal = don't fall back).
    #[default]
    Ask,
    /// 一律退回 SSH 的 port。/ Always fall back to the SSH port.
    Always,
    /// 從不退回。/ Never fall back.
    Never,
}

impl Fallback {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ask" => Some(Self::Ask),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Prefs {
    #[serde(default)]
    servers: BTreeMap<String, ServerPrefs>,
    /// `telepy vpn` 怎麼拿管理員權限（`prompt` / `touchid` / `service`）；跟伺服器無關。
    /// How `telepy vpn` gets admin rights (`prompt` / `touchid` / `service`); not per server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vpn_admin: Option<String>,
    /// `telepy language`：`en` / `zh-TW` / `ja`，`auto` = 跟著這台電腦；沒有 = 從沒問過也沒提過。跟伺服器無關。
    /// `telepy language`: `en` / `zh-TW` / `ja`, `auto` = follow this computer; absent = never asked nor told. Not per server.
    #[serde(default, deserialize_with = "text", skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    /// 上次登入的伺服器：登出之後 `telepy login` 還拿它當預設值（網址不是祕密）。跟伺服器無關。
    /// The server last signed in to: after signing out, `telepy login` still offers it (an address is no secret). Not per server.
    #[serde(default, deserialize_with = "text", skip_serializing_if = "Option::is_none")]
    last_server: Option<String>,
    /// 這個版本不認得的設定（比較新的 telepy 寫的）：原樣留著。每次登入都會重寫這個檔，不留的話別的版本的設定就不見了。
    /// Settings this version doesn't know (written by a newer telepy), kept as they are: every sign-in rewrites this
    /// file, and without this another version's settings would go.
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// 不是文字就當沒有設：手改壞的這一項不該讓整個檔讀不出來。/ Anything but a text counts as unset: this one entry, edited by hand, must not make the whole file unreadable.
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_str().map(str::to_string))
}

/// 存過的語言。/ The saved language.
pub fn language() -> Option<String> {
    load().language
}

/// 記下語言（`en` / `zh-TW` / `ja` / `auto`）。/ Save the language.
pub fn set_language(code: &str) -> Result<()> {
    let mut p = load();
    p.language = Some(code.to_string());
    save(&p)
}

/// 上次登入的伺服器。/ The server last signed in to.
pub fn last_server() -> Option<String> {
    load().last_server.filter(|s| !s.is_empty())
}

/// 記下這次登入的伺服器。每次登入都會叫到，不是人自己要改設定，所以比別的設定小心：檔在那裡卻讀不懂（手改壞了，或別的
/// telepy 正寫到一半）就不寫，免得把語言、VPN 那些設定洗掉；資料夾不是自己的（`sudo telepy …`）也不寫。
/// Note the server just signed in to. Every sign-in comes here, unasked, so it is more careful than the other
/// settings: a file that is there but can't be read (edited into nonsense, or half written by another telepy) is left
/// alone, or the language and the VPN's settings would be wiped; and nothing is written into somebody else's folder
/// (`sudo telepy …`).
pub fn set_last_server(server: &str) -> Result<()> {
    if !crate::creds::ours(&crate::creds::config_dir()) {
        return Ok(());
    }
    let mut p: Prefs = match std::fs::read_to_string(path()) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(p) => p,
            Err(_) => return Ok(()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Prefs::default(),
        Err(_) => return Ok(()),
    };
    if p.last_server.as_deref() == Some(server) {
        return Ok(());
    }
    p.last_server = Some(server.to_string());
    // 先寫到旁邊再換上去：寫到一半被結束，或別的 telepy 剛好在讀，都不會看到半份。（別的設定是直接寫的，見 `save`。）
    // Written beside it and moved into place: ended half-way, or read by another telepy meanwhile, nobody sees half a
    // file. (The other settings are written in place, see `save`.)
    // 連結（放在 dotfiles 裡的設定）照舊寫進它指的那個檔：換上去的話連結就變成一個普通的檔了。
    // A link (settings kept among one's dotfiles) is written through as before: a file moved into its place would end the link.
    if std::fs::symlink_metadata(path()).is_ok_and(|m| m.file_type().is_symlink()) {
        return save(&p);
    }
    crate::creds::write_private(&path(), &(serde_json::to_string_pretty(&p)? + "\n"))
}

/// `telepy vpn` 怎麼拿管理員權限。/ How `telepy vpn` gets admin rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnAdmin {
    /// 每次問：sudo 的密碼，或 Windows 的「是否允許」提示。什麼都不裝。/ Asked each time: sudo's password, or Windows' "allow this app" prompt. Nothing installed.
    Prompt,
    /// macOS：sudo 用指紋（Touch ID）。/ macOS: sudo takes a fingerprint (Touch ID).
    TouchId,
    /// 裝好的 Telepy VPN 服務，不再問。/ The installed Telepy VPN service; never asked.
    Service,
}

impl VpnAdmin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::TouchId => "touchid",
            Self::Service => "service",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "prompt" | "password" => Some(Self::Prompt),
            "touchid" => Some(Self::TouchId),
            "service" => Some(Self::Service),
            _ => None,
        }
    }
}

/// 選過了嗎（沒選過 = 第一次，要問）。/ The saved choice (none = first time: ask).
pub fn vpn_admin() -> Option<VpnAdmin> {
    load().vpn_admin.as_deref().and_then(VpnAdmin::parse)
}

/// 記下選擇；`None` = 忘掉，下次再問。/ Save the choice; `None` = forget it, so the next run asks again.
pub fn set_vpn_admin(how: Option<VpnAdmin>) -> Result<()> {
    let mut p = load();
    p.vpn_admin = how.map(|h| h.as_str().to_string());
    save(&p)
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct ServerPrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh_fallback: Option<String>,
    /// `<隧道 id>:<帳號>:<指紋>`：說過不用放上清單的。/ Declined placements, as `<tunnel id>:<account>:<fingerprint>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    key_offer_declined: Vec<String>,
    /// 這個版本不認得的（見 [`Prefs::other`]）。/ What this version doesn't know (see [`Prefs::other`]).
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

impl ServerPrefs {
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.ssh_fallback.is_none() && self.key_offer_declined.is_empty() && self.other.is_empty()
    }
}

fn path() -> PathBuf {
    crate::creds::config_dir().join("prefs.json")
}

/// 伺服器網址當鍵：去掉結尾斜線、小寫主機。/ The server URL as the key: no trailing slash, lower-case.
fn key(server: &str) -> String {
    server.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn load() -> Prefs {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// 這台伺服器存的設定（沒存 = ask）。/ The saved setting for this server (none = ask).
pub fn fallback(server: &str) -> Fallback {
    load().servers.get(&key(server)).and_then(|p| p.ssh_fallback.as_deref()).and_then(Fallback::parse).unwrap_or_default()
}

/// 存下這台伺服器的設定（`ask` = 刪掉，回到預設）。只剩測試用：沒有指令再寫它。
/// Save it for this server (`ask` = remove, back to the default). Tests only: no command writes it any more.
#[cfg(test)]
pub fn set_fallback(server: &str, f: Fallback) -> Result<()> {
    let mut p = load();
    let k = key(server);
    if f == Fallback::Ask {
        if let Some(sp) = p.servers.get_mut(&k) {
            sp.ssh_fallback = None;
        }
        p.servers.retain(|_, sp| !sp.is_empty());
    } else {
        p.servers.entry(k).or_default().ssh_fallback = Some(f.as_str().to_string());
    }
    save(&p)
}

/// 說過「不用把金鑰放上這台裝置的清單」嗎。/ Whether placing this key on this device was declined before.
pub fn declined(server: &str, item: &str) -> bool {
    load().servers.get(&key(server)).is_some_and(|p| p.key_offer_declined.iter().any(|d| d == item))
}

/// 記下「不用放」（最多留 200 筆，舊的先丟）。/ Remember a declined placement (the newest 200 are kept).
pub fn decline(server: &str, item: &str) -> Result<()> {
    let mut p = load();
    let list = &mut p.servers.entry(key(server)).or_default().key_offer_declined;
    if !list.iter().any(|d| d == item) {
        list.push(item.to_string());
        let extra = list.len().saturating_sub(200);
        list.drain(..extra);
    }
    save(&p)
}

fn save(p: &Prefs) -> Result<()> {
    // 直接寫進去（連結照舊寫進它指的檔，原本的檔還是原本的主人的）；`sudo telepy …` 新建的那一份交還給用 sudo 的人。
    // Written in place (a link is written through as before, and a file that was there keeps its owner); one that
    // `sudo telepy …` has just made is handed back to the person who ran sudo.
    let file = path();
    if let Some(dir) = file.parent() {
        crate::creds::make_dir(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    crate::creds::write_in_place(&file, (serde_json::to_string_pretty(p)? + "\n").as_bytes()).with_context(|| format!("write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_keys() {
        assert_eq!(Fallback::parse(" Always "), Some(Fallback::Always));
        assert_eq!(Fallback::parse("nope"), None);
        assert_eq!(Fallback::default(), Fallback::Ask);
        for f in [Fallback::Ask, Fallback::Always, Fallback::Never] {
            assert_eq!(Fallback::parse(f.as_str()), Some(f));
        }
        assert_eq!(key("https://Telepy.Example.com/"), "https://telepy.example.com");
    }

    #[test]
    fn saved_per_server() {
        let dir = tempfile::tempdir().unwrap();
        // 只在這個測試裡改設定目錄。/ Point the config dir at a scratch folder for this test only.
        std::env::set_var("TELEPY_CONFIG_DIR", dir.path());
        assert_eq!(fallback("https://a.example"), Fallback::Ask);
        set_fallback("https://a.example/", Fallback::Always).unwrap();
        set_fallback("https://b.example", Fallback::Never).unwrap();
        assert_eq!((fallback("https://A.example"), fallback("https://b.example")), (Fallback::Always, Fallback::Never));
        set_fallback("https://a.example", Fallback::Ask).unwrap();
        assert_eq!(fallback("https://a.example"), Fallback::Ask);
        let text = std::fs::read_to_string(dir.path().join("prefs.json")).unwrap();
        assert!(!text.contains("a.example") && text.contains("b.example"), "{text}");
        // 「不用放上清單」的回答：每台伺服器各自記；fallback 回到預設時不會被一起丟掉。
        // Declined placements are per server and survive the fallback going back to the default.
        assert!(!declined("https://b.example", "4:pi:SHA256:x"));
        decline("https://B.example/", "4:pi:SHA256:x").unwrap();
        decline("https://b.example", "4:pi:SHA256:x").unwrap();
        assert!(declined("https://b.example", "4:pi:SHA256:x") && !declined("https://a.example", "4:pi:SHA256:x"));
        set_fallback("https://b.example", Fallback::Ask).unwrap();
        assert!(declined("https://b.example", "4:pi:SHA256:x"), "kept when the fallback goes back to ask");
        let text = std::fs::read_to_string(dir.path().join("prefs.json")).unwrap();
        assert_eq!(text.matches("4:pi:SHA256:x").count(), 1, "{text}");
        // 手改壞的語言只當沒選過，別的設定還在。/ A language edited into nonsense counts as unset; everything else is still there.
        std::fs::write(dir.path().join("prefs.json"), r#"{"language": ["ja"], "vpn_admin": "service"}"#).unwrap();
        assert_eq!((language(), vpn_admin()), (None, Some(VpnAdmin::Service)));
        set_language("ja").unwrap();
        assert_eq!((language().as_deref(), vpn_admin()), (Some("ja"), Some(VpnAdmin::Service)));
        // 上次登入的伺服器：記得住，別的設定還在；檔讀不懂的時候不寫，壞掉的檔原樣留著（每次登入都會來，不能把設定洗掉）。
        // The server last signed in to: kept, with the other settings still there; a file that can't be read is not
        // written, and stays as it is (every sign-in comes here: it must not wipe the settings).
        decline("https://b.example", "5:pi:SHA256:y").unwrap();
        let with_more = std::fs::read_to_string(dir.path().join("prefs.json")).unwrap().replacen('{', "{\n  \"of_a_newer_telepy\": {\"kept\": true},", 1).replacen("\"key_offer_declined\"", "\"newer_per_server\": 7, \"key_offer_declined\"", 1);
        assert!(with_more.contains("newer_per_server"), "{with_more}");
        std::fs::write(dir.path().join("prefs.json"), with_more).unwrap();
        set_last_server("https://t.example").unwrap();
        assert_eq!((last_server().as_deref(), language().as_deref(), vpn_admin()), (Some("https://t.example"), Some("ja"), Some(VpnAdmin::Service)));
        // 比較新的 telepy 寫的、這一版不認得的設定還在；旁邊沒有留下暫存檔。/ A setting a newer telepy wrote, unknown to this one, is still there; no temporary file is left beside it.
        let text = std::fs::read_to_string(dir.path().join("prefs.json")).unwrap();
        assert!(text.contains("\"of_a_newer_telepy\"") && text.contains("\"newer_per_server\": 7") && declined("https://b.example", "5:pi:SHA256:y"), "{text}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        // 設定檔是個連結（放在 dotfiles 裡）：寫進它指的那個檔，連結還在。/ The settings file is a link (kept among one's dotfiles): written through, and still a link.
        #[cfg(unix)]
        {
            let elsewhere = tempfile::tempdir().unwrap();
            std::fs::rename(dir.path().join("prefs.json"), elsewhere.path().join("prefs.json")).unwrap();
            std::os::unix::fs::symlink(elsewhere.path().join("prefs.json"), dir.path().join("prefs.json")).unwrap();
            set_last_server("https://linked.example").unwrap();
            assert!(std::fs::symlink_metadata(dir.path().join("prefs.json")).unwrap().file_type().is_symlink());
            assert!(std::fs::read_to_string(elsewhere.path().join("prefs.json")).unwrap().contains("https://linked.example"));
            std::fs::remove_file(dir.path().join("prefs.json")).unwrap();
        }
        let broken = r#"{"language": "ja", "vpn_admin": "service","#;
        std::fs::write(dir.path().join("prefs.json"), broken).unwrap();
        set_last_server("https://other.example").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("prefs.json")).unwrap(), broken);
        std::fs::remove_file(dir.path().join("prefs.json")).unwrap();
        set_last_server("https://other.example").unwrap();
        assert_eq!(last_server().as_deref(), Some("https://other.example"));
        std::env::remove_var("TELEPY_CONFIG_DIR");
    }

    /// 上次登入的伺服器：沒有就不寫進檔裡；手改成不是文字的也只是當作沒有，別的設定照讀。
    /// The server last signed in to: absent, it isn't written; edited by hand into something that is no text, it only
    /// counts as absent, and the other settings are still read.
    #[test]
    fn the_last_server_is_kept_as_text_or_not_at_all() {
        assert!(!serde_json::to_string(&Prefs::default()).unwrap().contains("last_server"));
        let p: Prefs = serde_json::from_str(r#"{"language":"ja","last_server":"https://t.example"}"#).unwrap();
        assert_eq!(p.last_server.as_deref(), Some("https://t.example"));
        assert!(serde_json::to_string(&p).unwrap().contains(r#""last_server":"https://t.example""#));
        let p: Prefs = serde_json::from_str(r#"{"language":"ja","last_server":5}"#).unwrap();
        assert!(p.last_server.is_none() && p.language.as_deref() == Some("ja"));
    }
}
