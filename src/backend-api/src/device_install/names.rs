//! 裝置上的名稱：每條隧道一個隨機的安裝代號（`k7m2q9xd`），所有裝在裝置上的東西都從它取名。
//!
//! 代號不含使用者名稱、伺服器網域或隧道名稱（隧道可以改名，裝置上的名稱不必跟著改），而且記在隧道上
//! （`telepy_device_install`），所以清理時知道確切的名稱，不用猜。為什麼不用雜湊：沒有紀錄就算不出原本的
//! 名稱，`SECRET_KEY` 一換也全變了；隨機 + 紀錄一樣乾淨，裝置管理員在 Telepy 搜尋這個代號就找得到隧道。
//!
//! Names on the device: every tunnel gets a random install id and everything Telepy puts on a device is named
//! after it. The id carries no user name, server domain or tunnel name (renaming a tunnel never touches the
//! device), and it is recorded on the tunnel, so cleanup knows the exact names. A hash was rejected: without the
//! record nobody can recompute it either, and rotating `SECRET_KEY` would change every name.

use rand::seq::SliceRandom;

/// 不易看錯的字元（沒有 0 / 1 / l / o）。/ Unambiguous characters (no 0 / 1 / l / o).
const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
pub const ID_LEN: usize = 8;

pub fn new_id() -> String {
    let mut rng = rand::thread_rng();
    (0..ID_LEN).filter_map(|_| ALPHABET.choose(&mut rng)).map(|b| *b as char).collect()
}

/// 形狀對不對（腳本、路徑裡會用到，只收小寫英數）。/ Shape check: it goes into scripts and paths.
pub fn is_id(s: &str) -> bool {
    (6..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// 一條隧道在裝置上的所有名稱。/ Every name a tunnel uses on a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub id: String,
}

impl Names {
    pub fn new(id: &str) -> Self {
        Self { id: id.to_string() }
    }
    /// `telepy-k7m2q9xd`：systemd unit、迴圈腳本、容器、log 目錄的主幹。/ The stem of units, runners, containers, log dirs.
    pub fn base(&self) -> String {
        format!("telepy-{}", self.id)
    }
    pub fn unit(&self) -> String {
        format!("{}.service", self.base())
    }
    pub fn launchd_label(&self) -> String {
        format!("com.telepy.tunnel.{}", self.id)
    }
    pub fn known_hosts(&self) -> String {
        format!("{}.known_hosts", self.base())
    }
    pub fn runner(&self) -> String {
        format!("{}.sh", self.base())
    }
    /// 新迴圈沒連上來時，試跑一次的輸出暫放的地方（`plan::try_once_script`；讀完就刪）。
    /// Where the output of one trial run rests when a new loop does not connect (deleted after reading).
    pub fn try_log(&self) -> String {
        format!("{}.try", self.base())
    }
    /// 以前的迴圈寫的 log。現在裝置上不留 log，這個名字只用來清掉舊的。/ The log older loops wrote. No log is kept
    /// on the device now; the name is only used to clean an old one up.
    pub fn log(&self) -> String {
        format!("{}.log", self.base())
    }
    pub fn uninstall(&self) -> String {
        format!("{}-uninstall.sh", self.base())
    }
    pub fn ws_py(&self) -> String {
        format!("{}-ws.py", self.base())
    }
    pub fn ws_sh(&self) -> String {
        format!("{}-ws.sh", self.base())
    }
    /// 預編的載體（`telepy-carrier`）。/ The prebuilt carrier binary.
    pub fn ws_bin(&self) -> String {
        format!("{}-ws.bin", self.base())
    }
    /// unit / plist 的說明：只有代號。/ The unit's description: the id only.
    pub fn description(&self) -> String {
        format!("Telepy reverse tunnel {}", self.id)
    }
    /// Windows 加入時的「登入時啟動」值名稱（`HKCU\…\Run`；`join_install.ps1` 的 `$runName`，測試比對兩邊）。
    /// The Run value a Windows join writes (`$runName` in `join_install.ps1`; a test compares the two).
    pub fn run_value(&self) -> String {
        format!("Telepy tunnel {}", self.id)
    }
    /// 這個名稱（unit、label、路徑、指令列）是不是用這個代號取的。/ Was this name (unit, label, path, command) made from the id.
    pub fn owns(&self, name: &str) -> bool {
        // 登入名稱 `<gateway 使用者>-<代號>@`：GATEWAY_USER 不叫 telepy 時，沒有載體的 dbclient 指令列只剩這個帶著代號。
        // The login `<gateway user>-<id>@`: with a GATEWAY_USER other than telepy, it is all a carrier-less dbclient
        // line has of the id.
        // 一次加入裝上的服務在代號後面還帶著那次的標記：`<gateway 使用者>-<代號>.<標記>@`。/ A service a join installed
        // carries that join's tag after the id: `<gateway user>-<id>.<tag>@`.
        name.contains(&self.base())
            || name.contains(&self.launchd_label())
            || name.contains(&format!("-{}@", self.id))
            || self.tagged_login_in(name)
            || name.ends_with(&format!("\\{}", self.run_value()))
            // 網頁一次性指令下載的 PowerShell 腳本。/ The PowerShell script the web's one-time command downloads.
            || name.to_ascii_lowercase().contains(&format!("telepy-tunnel-{}.ps1", self.id))
    }

    /// `-<代號>.<加入標記>@` 在不在裡面（標記照 `join::is_login_tag`）。/ Whether `-<id>.<join tag>@` is in it.
    fn tagged_login_in(&self, name: &str) -> bool {
        let needle = format!("-{}.", self.id);
        name.match_indices(&needle).any(|(at, _)| {
            let rest = name.get(at.saturating_add(needle.len())..).unwrap_or_default();
            rest.split_once('@').is_some_and(|(tag, _)| crate::join::is_login_tag(tag))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_short_lowercase_and_unambiguous() {
        for _ in 0..200 {
            let id = new_id();
            assert_eq!(id.len(), ID_LEN);
            assert!(is_id(&id), "{id}");
            assert!(!id.contains(['0', '1', 'l', 'o']), "{id}");
        }
        assert_ne!(new_id(), new_id());
        for bad in ["", "abc", "ABCDEFGH", "abcd efg", "abc-defg", "abcdefgh/", "a".repeat(17).as_str()] {
            assert!(!is_id(bad), "{bad}");
        }
    }

    /// Windows 加入的 Run 值是這條隧道的（名稱與 `join_install.ps1` 同一個寫法）。/ A Windows join's Run value is the
    /// tunnel's own (the name written the same way as in `join_install.ps1`).
    #[test]
    fn a_windows_joins_run_value_is_its_own() {
        let n = Names::new("k7m2q9xd");
        assert!(n.owns(r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel k7m2q9xd"));
        assert!(!n.owns(r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel k7m2q9xd2"));
        assert!(!n.owns(r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel abcdefgh"));
        let join = include_str!("../../templates/join_install.ps1");
        assert!(join.contains(r#"$runName = "Telepy tunnel $installId""#), "join_install.ps1 names its Run value another way");
    }

    #[test]
    fn names_carry_only_the_id() {
        let n = Names::new("k7m2q9xd");
        assert_eq!(n.unit(), "telepy-k7m2q9xd.service");
        assert_eq!(n.launchd_label(), "com.telepy.tunnel.k7m2q9xd");
        assert_eq!(n.known_hosts(), "telepy-k7m2q9xd.known_hosts");
        assert_eq!(n.runner(), "telepy-k7m2q9xd.sh");
        assert_eq!(n.log(), "telepy-k7m2q9xd.log");
        assert_eq!(n.uninstall(), "telepy-k7m2q9xd-uninstall.sh");
        assert_eq!((n.ws_py(), n.ws_sh()), ("telepy-k7m2q9xd-ws.py".into(), "telepy-k7m2q9xd-ws.sh".into()));
        assert_eq!(n.description(), "Telepy reverse tunnel k7m2q9xd");
        assert!(n.owns("/etc/systemd/system/telepy-k7m2q9xd.service"));
        assert!(n.owns("dbclient -N -i k -p 22 -R 0:127.0.0.1:22 relay-k7m2q9xd.a1b2c3d4@gw.example"), "a join's tagged login");
        assert!(!n.owns("dbclient -R 0:127.0.0.1:22 relay-k7m2q9xd.notatag!@gw"), "only a real tag");
        assert!(n.owns("/Library/LaunchDaemons/com.telepy.tunnel.k7m2q9xd.plist"));
        assert!(n.owns("ssh -o UserKnownHostsFile=/root/.ssh/telepy-k7m2q9xd.known_hosts -R 0:localhost:22 x"));
        for other in ["telepy-natlee.service", "info.natlee.telepy", "telepy-tunnel-12.service", "com.telepy.tunnel.12", "telepy-k7m2q9xe.service"] {
            assert!(!n.owns(other), "{other}");
        }
    }
}
