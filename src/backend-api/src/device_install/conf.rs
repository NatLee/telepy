//! 裝置上的設定檔（`telepy-<代號>.install`）：一個安裝的所有值都在這裡，一行一個 `KEY=VALUE`。服務實際讀它
//! （`templates/telepy_launcher.sh`），不是副本。這個模組是鍵的清單與讀寫，純函式。
//!
//! 值照寫的樣子讀：沒有引號、不展開任何東西、絕不當成程式執行（啟動腳本逐行 `read`，不 `source`）。所以一個值
//! 不能有換行；要好幾個值的鍵（`ARG`、`KNOWN_HOSTS_LINE`…）就寫好幾行，順序有意義。
//!
//! The settings file on a device (`telepy-<id>.install`): every value of one install, one `KEY=VALUE` per line. The
//! service reads it (`templates/telepy_launcher.sh`); it is not a copy. This module is the list of keys and the
//! reading and writing, all pure.
//!
//! A value is read as written: no quoting, nothing expanded, never executed (the launcher `read`s line by line, it
//! never sources). So a value cannot hold a newline; a key with several values (`ARG`, `KNOWN_HOSTS_LINE`…) is
//! written on several lines, in order.

/// 啟動腳本認得的格式。/ The format the launcher knows.
pub const FORMAT: u32 = 1;

/// 啟動腳本：每台機器逐位元組相同。/ The launcher: byte for byte the same on every machine.
pub const LAUNCHER: &str = include_str!("../../templates/telepy_launcher.sh");
const INSTALL_LIB: &str = include_str!("../../templates/telepy_install_lib.sh");
const LAUNCHER_MARK: &str = "# @@telepy_launcher@@\n";
/// 加入腳本裡放共用安裝程式的那一行。/ The line of the join script where the shared installer goes.
pub const INSTALL_LIB_MARK: &str = "# @@telepy_install_lib@@\n";
/// 讀指令文字的唯一一份（切字，再讀出金鑰、port、known_hosts、轉發）：刪除腳本與加入腳本都帶它。
/// The one reader of command text (words, then the key, port, known_hosts and forward they name): the clean-up
/// script and the join script both carry it.
pub const SSH_WORDS: &str = include_str!("../../templates/ssh_words.sh");
/// 腳本裡放它的那一行。/ The line of a script where it goes.
pub const SSH_WORDS_MARK: &str = "# @@telepy_ssh_words@@\n";

/// 放 [`forget_pins`] 的地方（`remove_tunnel.sh`）。/ Where [`forget_pins`] goes (`remove_tunnel.sh`).
pub const FORGET_PINS_MARK: &str = "# @@telepy_forget_pins@@\n";

/// 啟動腳本裡的 `forget_pins`。從 Telepy 刪通道的腳本用同一支：在裝置上移除、或從這裡刪，動到的是同樣那幾行。
/// The launcher's `forget_pins`. The script that deletes a tunnel from Telepy has the same one: whether it is uninstalled on the device or deleted here, the same lines are touched.
pub fn forget_pins() -> &'static str {
    const END: &str = "\n}\n";
    let from = LAUNCHER.find("\nforget_pins() {\n").and_then(|at| LAUNCHER.get(at..)).unwrap_or_default();
    from.find(END).and_then(|end| from.get(..end.saturating_add(END.len()))).unwrap_or_default()
}
/// 同一件事在 Windows 上（引號規則不同，讀出來的事實一樣）。/ The same for Windows: other quoting, the same facts.
pub const SSH_WORDS_PS: &str = include_str!("../../templates/ssh_words.ps1");

/// 共用的安裝程式（啟動腳本在它裡面）：唯一寫設定檔、啟動腳本與服務檔的程式。加入腳本與 Telepy 送去重裝的腳本都帶
/// 這一份，所以兩邊留下的檔案一樣。
/// The shared installer, with the launcher inside it: the one place that writes the settings file, the launcher and
/// the service file. The join script and the script Telepy sends for a reinstall both carry this text, so the files
/// they leave are the same.
pub fn install_lib() -> String {
    INSTALL_LIB.replace(LAUNCHER_MARK, LAUNCHER).replace(ORDER_MARK, &order_function())
}

const ORDER_MARK: &str = "# @@telepy_key_order@@\n";
const ORDER_END: &str = "TELEPY_KEY_ORDER";

/// 安裝程式排檔案用的 `ti_order`：第一行是檔頭，再來每組一行註解（`#` 開頭）接著它的鍵，照 [`KEYS`] 的順序，最後是
/// 不認得的鍵那一組的註解。由這裡產生，
/// 所以加入腳本、Telepy 送去的重裝腳本與 [`Conf::render`] 排出來的一樣，不必各抄一份。
/// The installer's `ti_order`: the file's head line, then each group's comment line (starting with `#`) followed by
/// its keys, in the order of [`KEYS`], and last the comment for keys it does not know. Made here, so the join, a reinstall from Telepy and [`Conf::render`] lay the
/// file out the same way without a copy of the list.
fn order_function() -> String {
    let mut s = format!("ti_order() {{\ncat <<'{ORDER_END}'\n{HEADER}\n");
    let mut group = None;
    for k in KEYS {
        if group != Some(k.group) {
            group = Some(k.group);
            s.push_str(k.group.note());
            s.push('\n');
        }
        s.push_str(k.name);
        s.push('\n');
    }
    s.push_str(UNKNOWN_NOTE);
    s.push('\n');
    s.push_str(ORDER_END);
    s.push_str("\n}\n");
    s
}

/// 檔案的第一行。/ The file's first line.
pub const HEADER: &str = "# Telepy tunnel settings. The service reads this file: edit a line, then restart the service.";
/// 不在 [`KEYS`] 上的鍵放在這行下面。/ Keys that are not in [`KEYS`] go under this line.
pub const UNKNOWN_NOTE: &str = "# Not Telepy's.";

/// 一個鍵屬於誰。/ Who a key belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Telepy 管的：下次重裝由 Telepy 決定，手改的會被蓋掉。/ Telepy's: decided by Telepy on the next reinstall.
    Telepy,
    /// 這台機器的：重裝時原樣帶到新檔。/ The machine's own: carried to the new file on a reinstall.
    Machine,
    /// 紀錄用：沒有東西讀它來連線。/ A record: nothing reads it to connect.
    Record,
    /// 這個安裝在共用檔案裡加過的東西。/ What this install added to files it shares.
    Shared,
}

impl Group {
    /// 檔案裡這一組前面那行註解。/ The comment line before this group in the file.
    pub fn note(self) -> &'static str {
        match self {
            Group::Telepy => "# Telepy's: rewritten on the next reinstall from Telepy.",
            Group::Machine => "# This machine's: kept on a reinstall.",
            Group::Record => "# A record of the install; nothing reads these to connect.",
            Group::Shared => "# What this install added to files it shares with others.",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeyDef {
    pub name: &'static str,
    pub group: Group,
    /// 沒有它啟動腳本就不跑。/ The launcher refuses to run without it.
    pub required: bool,
    /// 可以有好幾行。/ May be written on several lines.
    pub repeat: bool,
    /// 值可能帶帳密（代理的網址）：不回報給伺服器、顯示時遮掉、只在裝置上從舊檔搬到新檔。
    /// The value may carry credentials (a proxy URL): never reported to the server, masked when shown, and only ever
    /// copied from the old file to the new one on the device itself.
    pub secret: bool,
}

const fn key(name: &'static str, group: Group) -> KeyDef {
    KeyDef { name, group, required: false, repeat: false, secret: false }
}
const fn required(name: &'static str, group: Group) -> KeyDef {
    KeyDef { name, group, required: true, repeat: false, secret: false }
}
const fn repeated(name: &'static str, group: Group) -> KeyDef {
    KeyDef { name, group, required: false, repeat: true, secret: false }
}

/// 所有的鍵，照檔案裡的順序。三支 shell（啟動腳本、共用的安裝程式、加入腳本）只能用這張表上的鍵
/// （`every_script_uses_only_listed_keys`）。
/// Every key, in the file's order. The three shell scripts (launcher, shared installer, join) may only use keys of
/// this list (`every_script_uses_only_listed_keys`).
pub const KEYS: &[KeyDef] = &[
    required("FORMAT", Group::Telepy),
    required("INSTALL_ID", Group::Telepy),
    key("TUNNEL_ID", Group::Telepy),
    key("SERVER", Group::Telepy),
    required("CLIENT", Group::Telepy),
    required("CLIENT_BIN", Group::Telepy),
    required("GATEWAY_USER", Group::Telepy),
    // 一次加入給新服務的標記：登入名稱是 `GATEWAY_USER-INSTALL_ID.LOGIN_TAG`（`gateway::parse_login`）。/ The tag a join gave
    // the new service: the login name is `GATEWAY_USER-INSTALL_ID.LOGIN_TAG` (`gateway::parse_login`).
    key("LOGIN_TAG", Group::Telepy),
    required("GATEWAY_HOST", Group::Telepy),
    key("GATEWAY_PORT", Group::Telepy),
    key("HOST_KEY_ALIAS", Group::Telepy),
    key("HOST_KEY_CHECK", Group::Telepy),
    key("KNOWN_HOSTS", Group::Telepy),
    key("WAY", Group::Telepy),
    key("WS_URL", Group::Telepy),
    key("CARRIER", Group::Telepy),
    repeated("CARRIER_ARG", Group::Telepy),
    key("USER_AGENT", Group::Telepy),
    required("FORWARD", Group::Telepy),
    key("SERVICE", Group::Telepy),
    key("SERVICE_NAME", Group::Telepy),
    key("SERVICE_FILE", Group::Telepy),
    // 容器在哪個 Docker 引擎裡（一台機器可能有兩個）。/ The Docker engine a container is in (a machine may have two).
    key("DOCKER_HOST", Group::Telepy),
    key("RUN_USER", Group::Telepy),
    key("KEY", Group::Machine),
    key("KEEPALIVE", Group::Machine),
    key("KEEPALIVE_COUNT", Group::Machine),
    key("TCP_KEEPALIVE", Group::Machine),
    repeated("ARG", Group::Machine),
    key("PROXY_COMMAND", Group::Machine),
    key("PROXY_JUMP", Group::Machine),
    KeyDef { name: "HTTP_PROXY", group: Group::Machine, required: false, repeat: false, secret: true },
    key("INSTALLED_AT", Group::Record),
    key("INSTALLER", Group::Record),
    key("SYSTEM", Group::Record),
    key("SHELL", Group::Record),
    key("SSH_SERVER", Group::Record),
    key("SSH_ENDPOINT", Group::Record),
    key("HOST_KEY_SOURCE", Group::Record),
    key("AUTHORIZED_KEYS", Group::Record),
    key("KEY_FORMAT", Group::Record),
    key("COMPAT", Group::Record),
    // Telepy 的登入金鑰在 `AUTHORIZED_KEYS` 裡的那一行，照寫進去的樣子：`uninstall` 靠它認出該刪哪一行（註解
    // `telepy-tunnel-<編號>` 在接兩台伺服器的機器上會撞號）。/ Telepy's login key as it was written into
    // `AUTHORIZED_KEYS`: how `uninstall` knows which line to take out (the comment `telepy-tunnel-<n>` can be the
    // same for two servers' tunnels on one machine).
    key("AUTHORIZED_KEYS_LINE", Group::Shared),
    key("DBCLIENT_KNOWN_HOSTS", Group::Shared),
    repeated("KNOWN_HOSTS_LINE", Group::Shared),
];

pub fn def(name: &str) -> Option<&'static KeyDef> {
    KEYS.iter().find(|k| k.name == name)
}

/// 一行能不能當一個值：沒有換行、沒有 NUL。/ Whether a string can be one value: no newline, no NUL.
pub fn valid_value(v: &str) -> bool {
    !v.contains(['\n', '\r', '\0'])
}

/// 網址裡的帳密換成 `***`（顯示與回報用）。/ A URL with its user:password part replaced (for anything shown).
pub fn masked(url: &str) -> String {
    // 有沒有 scheme 都一樣：`://` 之後（或開頭）到第一個 `/` 之前是 authority，裡面最後一個 `@` 之前的都遮掉（密碼裡
    // 可以有沒編碼的 `@`）。/ With or without a scheme: the authority runs from after `://` (or the start) to the
    // first `/`, and everything before its last `@` goes (a password may hold an unencoded `@`).
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), url),
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    match rest.get(..authority_end).and_then(|a| a.rfind('@')) {
        Some(at) => format!("{scheme}***@{}", rest.get(at.saturating_add(1)..).unwrap_or_default()),
        None => url.to_string(),
    }
}

/// 讀進來的設定檔：照順序的 (鍵, 值)。不認得的鍵留著（較新的格式、手加的），寫回去時放在最後。
/// A settings file as read: (key, value) pairs in order. Unknown keys are kept (a newer format, hand-added) and
/// written back last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conf {
    pairs: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// 必要的鍵沒有。/ A required key is missing.
    Missing(&'static str),
    /// 不能重複的鍵寫了好幾次。/ A key that may appear once appears several times.
    Repeated(&'static str),
    /// 格式比這個版本認得的新。/ The format is newer than this version knows.
    Newer(u32),
    /// `FORMAT` 不是數字。/ `FORMAT` is not a number.
    BadFormat,
}

impl Conf {
    /// 讀：`#` 開頭與空行略過；沒有 `=` 的行略過；值是第一個 `=` 之後的全部（值裡可以有 `=`）。跟啟動腳本的讀法一樣。
    /// Read: comment and empty lines are skipped, so are lines without `=`; a value is everything after the first
    /// `=`. The same reading as the launcher's.
    pub fn parse(text: &str) -> Self {
        let pairs = text
            .lines()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .filter(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Self { pairs }
    }

    /// 一個鍵的值（重複的取最後一個，跟啟動腳本一樣）。/ A key's value (the last one when repeated, as the launcher reads).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// 一個可重複的鍵的所有值，照順序。/ Every value of a repeatable key, in order.
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.pairs.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    /// 設成一個值（原有的都換掉）；空字串 = 拿掉。不能當值的字串回 false、什麼都不改。
    /// Set to one value (replacing every earlier one); empty = remove. False, and nothing changes, for a string that
    /// cannot be a value.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        if !valid_value(value) {
            return false;
        }
        self.pairs.retain(|(k, _)| k != key);
        if !value.is_empty() {
            self.pairs.push((key.to_string(), value.to_string()));
        }
        true
    }

    /// 加一行（可重複的鍵用）。/ Add one line (for a repeatable key).
    pub fn push(&mut self, key: &str, value: &str) -> bool {
        if !valid_value(value) || value.is_empty() {
            return false;
        }
        self.pairs.push((key.to_string(), value.to_string()));
        true
    }

    /// 啟動腳本會不會接受這份設定。/ Whether the launcher would accept these settings.
    pub fn check(&self) -> Result<(), Problem> {
        match self.get("FORMAT").map(str::parse::<u32>) {
            None => return Err(Problem::Missing("FORMAT")),
            Some(Err(_)) => return Err(Problem::BadFormat),
            Some(Ok(f)) if f > FORMAT => return Err(Problem::Newer(f)),
            Some(Ok(_)) => {}
        }
        for k in KEYS {
            let n = self.pairs.iter().filter(|(name, _)| name == k.name).count();
            if k.required && n == 0 {
                return Err(Problem::Missing(k.name));
            }
            if !k.repeat && n > 1 {
                return Err(Problem::Repeated(k.name));
            }
        }
        Ok(())
    }

    /// 寫成檔案內容：照 [`KEYS`] 的順序分組，每組前面一行註解；不認得的鍵放最後。
    /// The file's text: grouped in the order of [`KEYS`], a comment line before each group; unknown keys go last.
    pub fn render(&self) -> String {
        let mut out = format!("{HEADER}\n");
        let mut group = None;
        for k in KEYS {
            let values = if k.repeat { self.all(k.name) } else { self.get(k.name).into_iter().collect() };
            if values.is_empty() {
                continue;
            }
            if group != Some(k.group) {
                group = Some(k.group);
                out.push_str(k.group.note());
                out.push('\n');
            }
            for v in values {
                out.push_str(&format!("{}={v}\n", k.name));
            }
        }
        let unknown: Vec<&(String, String)> = self.pairs.iter().filter(|(k, _)| def(k).is_none()).collect();
        if !unknown.is_empty() {
            out.push_str(UNKNOWN_NOTE);
            out.push('\n');
            for (k, v) in unknown {
                out.push_str(&format!("{k}={v}\n"));
            }
        }
        out
    }

    /// 可以回報給伺服器的樣子：帶帳密的鍵遮掉。/ What may be reported to the server: credential-bearing keys masked.
    pub fn reported(&self) -> Self {
        Self { pairs: self.pairs.iter().map(|(k, v)| (k.clone(), if def(k).is_some_and(|d| d.secret) { masked(v) } else { v.clone() })).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Conf {
        Conf::parse(
            "# comment\nFORMAT=1\nINSTALL_ID=k7m2q9xd\nCLIENT=openssh\nCLIENT_BIN=/usr/bin/ssh\nGATEWAY_USER=telepy\nGATEWAY_HOST=ssh.example\nFORWARD=localhost:22\n\nKEY=/home/pi/.ssh/my key\nARG=-o\nARG=ProxyCommand=ssh -W %h:%p a=b@jump\nHTTP_PROXY=http://bob:s3cret@proxy:3128\nMINE=kept\r\nnot a pair\n=x\n",
        )
    }

    #[test]
    fn values_are_read_as_written() {
        let c = sample();
        assert_eq!(c.get("KEY"), Some("/home/pi/.ssh/my key"), "spaces stay");
        assert_eq!(c.all("ARG"), vec!["-o", "ProxyCommand=ssh -W %h:%p a=b@jump"], "repeated lines in order, a value may hold =");
        assert_eq!(c.get("MINE"), Some("kept"), "an unknown key is kept, and a CR at the end of a line is not part of it");
        assert_eq!(c.get("WAY"), None);
        assert_eq!(c.check(), Ok(()));
    }

    #[test]
    fn a_file_the_launcher_would_refuse_is_refused_here_too() {
        let mut c = sample();
        c.set("FORWARD", "");
        assert_eq!(c.check(), Err(Problem::Missing("FORWARD")));
        let mut c = sample();
        c.set("FORMAT", "2");
        assert_eq!(c.check(), Err(Problem::Newer(2)));
        c.set("FORMAT", "one");
        assert_eq!(c.check(), Err(Problem::BadFormat));
        let mut c = sample();
        c.push("CLIENT", "dbclient");
        assert_eq!(c.check(), Err(Problem::Repeated("CLIENT")));
        assert!(!c.set("KEY", "a\nINSTALL_ID=other"), "a value cannot smuggle in another line");
        assert_eq!(c.get("KEY"), Some("/home/pi/.ssh/my key"));
    }

    #[test]
    fn rendering_groups_the_keys_and_reads_back_the_same() {
        let c = sample();
        let text = c.render();
        let telepy = text.find("# Telepy's").unwrap();
        let machine = text.find("# This machine's").unwrap();
        let unknown = text.find("# Not Telepy's").unwrap();
        assert!(telepy < text.find("FORMAT=1").unwrap() && text.find("FORWARD=").unwrap() < machine, "{text}");
        assert!(machine < text.find("KEY=").unwrap() && text.find("HTTP_PROXY=").unwrap() < unknown && unknown < text.find("MINE=kept").unwrap(), "{text}");
        let again = Conf::parse(&text);
        for k in ["FORMAT", "INSTALL_ID", "KEY", "HTTP_PROXY", "MINE"] {
            assert_eq!(again.get(k), c.get(k), "{k}");
        }
        assert_eq!(again.all("ARG"), c.all("ARG"));
        assert_eq!(Conf::parse(&again.render()), again, "stable from the second writing on");
    }

    #[test]
    fn credentials_never_leave_in_a_report() {
        assert_eq!(masked("http://bob:s3cret@proxy:3128"), "http://***@proxy:3128");
        assert_eq!(masked("http://proxy:3128/a@b"), "http://proxy:3128/a@b", "an @ in the path is not a login");
        assert_eq!(masked("socks5://u@h"), "socks5://***@h");
        assert_eq!(masked("proxy:3128"), "proxy:3128");
        assert_eq!(masked("alice:pw@proxy:3128"), "***@proxy:3128", "no scheme in front");
        assert_eq!(masked("http://u:p@ss@proxy:3128/x"), "http://***@proxy:3128/x", "an unencoded @ in the password");
        let r = sample().reported();
        assert_eq!(r.get("HTTP_PROXY"), Some("http://***@proxy:3128"));
        assert!(!r.render().contains("s3cret"));
        assert_eq!(r.get("KEY"), sample().get("KEY"));
    }

    /// Windows 那一份（`ssh_words.ps1`）讀出來的事實，`PWSH=<pwsh>` 才跑：指令列、PowerShell、cmd、compose 的引號各不相同。
    /// The facts the Windows reader gives (only with `PWSH=<pwsh>`): a command line, PowerShell, cmd and compose each
    /// quote their own way.
    #[test]
    fn ssh_facts_on_windows() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        let cases: &[(&str, &str, &[&str])] = &[
            ("blanks are spaces or tabs", "ssh.exe -i\tC:\\k -NR\t0:localhost:22 -p\t24242 telepy@b.example", &["identity C:\\k", "forward 0:localhost:22", "port 24242", "dest telepy@b.example"]),
            ("getopt: glued values and clusters", "ssh -iC:\\k -p24242 -fNTR 0:localhost:22 -oPort=2222 x@h", &["identity C:\\k", "port 24242", "forward 0:localhost:22", "port 2222", "dest x@h"]),
            ("a command line: a path with a space, an escaped quote", "\"C:\\Program Files\\OpenSSH\\ssh.exe\" -i \"C:\\My Keys\\k\" -o \"UserKnownHostsFile=\\\"C:/Users/John Smith/kh\\\"\" -p 1 x@h", &["identity C:\\My Keys\\k", "known_hosts C:/Users/John Smith/kh", "port 1", "dest x@h"]),
            ("a quoted folder that ends in a backslash", "x \"C:\\My Keys\\\\\" -i \"C:\\k\\\\\" -p 2", &["identity C:\\k\\", "port 2"]),
            ("a space in a Windows path, and two files", "ssh -o \"UserKnownHostsFile=C:\\Users\\John Smith\\kh C:\\b\\kh ~/.ssh/c\" x@h", &["known_hosts C:\\Users\\John Smith\\kh", "known_hosts C:\\b\\kh", "known_hosts ~/.ssh/c", "dest x@h"]),
            ("the value quoted", "ssh -o UserKnownHostsFile=\"C:\\A B\\kh\" -o HostKeyAlias='al' -o Port=\"3\"", &["known_hosts C:\\A B\\kh", "alias al", "port 3"]),
            ("a list, a doubled quote, a variable", "$port = \"24242\"\n$sshArgs = @('-i', 'C:\\O''Brien\\id') + $keep + @('-p', $port, '-NR', \"*:0:localhost:22\", 'telepy@h')", &["identity C:\\O'Brien\\id", "port 24242", "forward *:0:localhost:22", "dest telepy@h"]),
            ("a list without a blank after the comma", "@('-p',2222,'-i','C:\\k')", &["port 2222", "identity C:\\k"]),
            ("PowerShell's escaped quotes, $env: left as it is", "$kh = \"$env:USERPROFILE\\.ssh\\kh\"\nssh -o \"UserKnownHostsFile=`\"$kh`\"\" -p 4", &["known_hosts $env:USERPROFILE\\.ssh\\kh", "port 4"]),
            ("a path the script expands", "@('-i', [Environment]::ExpandEnvironmentVariables('%USERPROFILE%\\A B\\k')) + @('-p', '5')", &["identity %USERPROFILE%\\A B\\k", "port 5"]),
            ("PowerShell's own parameters are none of ssh's", "Wait-Job $job -Timeout 30 -ItemType x; Get-ChildItem -Recurse -Path C:\\x -notmatch 'a|b'", &["forward ecurse"]),
            ("an apostrophe in a name", "ssh -i C:\\O'Brien\\id -F C:\\O'Brien\\c -p 6 x@h", &["identity C:\\O'Brien\\id", "port 6", "dest x@h"]),
            ("a command in quotes", "cmd /c \"ssh -i C:\\k -p 2200 x@h\"\nStart-Process ssh '-R 0:localhost:22 -i ~/.ssh/k'\npowershell -Command \"& ssh -p 7 y@h\"", &["identity C:\\k", "port 2200", "dest x@h", "forward 0:localhost:22", "identity ~/.ssh/k", "port 7", "dest y@h"]),
            ("cmd: ^ joins lines, set, %NAME%, a redirection", "set PORT=8\nset \"K=C:\\A B\\k\"\nssh -p %PORT% ^\n  -i \"%K%\" x@h>>C:\\t.log 2>&1", &["port 8", "identity C:\\A B\\k", "dest x@h"]),
            ("a backtick joins lines", "ssh -p 9 `\n  -i C:\\k `\n  x@h", &["port 9", "identity C:\\k", "dest x@h"]),
            ("a folder at the end of a line joins nothing", "cd C:\\x\\\nssh -p 10 x@h", &["port 10", "dest x@h"]),
            ("VBScript doubles its quotes", "sh.Run \"ssh -i \"\"C:\\A B\\k\"\" -p 11 x@h\", 0", &["identity C:\\A B\\k", "port 11", "dest x@h"]),
            ("a jump host's port is not this one", "ssh -J u@j:1 -o ProxyJump=ssh://u@j:2 -o ProxyCommand=\"C:\\w.exe --server gw:12 wss://x\" -p 13 x@h -o \"ProxyCommand=ssh -qp 22 -W %h:%p jump\"", &["server gw:12", "port 13", "dest x@h", "proxy_port 22"]),
            ("a name that ends in Port is a variable, not a port dialled", "set localPort=22\nssh -p 2222 -NR 0:localhost:%localPort% x@h", &["port 2222", "forward 0:localhost:22", "dest x@h"]),
            ("a key named without a folder, a variable in $( )", "$f = 'C:\\o.kh'\nssh -ibackup -o \"UserKnownHostsFile $($f)\"", &["identity backup", "known_hosts C:\\o.kh"]),
            ("a sum is no value, delayed expansion is a variable", "$slot = 2\n$r = 41000 + $slot\nssh -R \"$($r):localhost:80\" x@h\nset \"P=2222\"\nssh -p !P!", &["forward $($r):localhost:80", "dest x@h", "port 2222"]),
            ("a bind address set elsewhere, a published port", "$o = @('-R', \"${B}:41000:localhost:80\")\n$w = @(\n  '-p'\n  '8080:80'\n)", &["forward ${B}:41000:localhost:80"]),
            ("set /a does sums, a param block's defaults are values", "set /a R=41000 + S\nssh -R !R!:localhost:80 x@h\nparam(\n  $Key = 'C:\\k',\n  $L = 8080\n)\nssh -i $Key -R \"0:localhost:$L\"", &["forward !R!:localhost:80", "dest x@h", "identity C:\\k", "forward 0:localhost:8080"]),
            ("comments say nothing", "# $o = @('-R', '41000:localhost:22')\nREM ssh -p 1\n:: ssh -p 2\nssh -p 3", &["port 3"]),
            ("a list over several lines", "$a = @(\n    '-i',\n    'C:\\A B\\k'\n    # the port\n    '-p'\n    '22'\n)\nssh @a -NR 0:localhost:22", &["identity C:\\A B\\k", "port 22", "forward 0:localhost:22"]),
            ("an IPv6 bind, a forward set elsewhere", "ssh -NR [::1]:0:localhost:22 x@h\nssh -NR %FORWARD% x@h\nGet-ChildItem -R $dir\nssh x@h ls -R $dir\nssh y@h -o \"ExitOnForwardFailure yes\" -R $f", &["forward [::1]:0:localhost:22", "dest x@h", "forward %FORWARD%", "dest x@h", "dest x@h", "dest y@h", "forward $f"]),
            ("a config file", "Host gw\n  Port 14\n  IdentityFile \"C:\\A B\\k\"\n  RemoteForward 1024 localhost:22\n  RemoteForward 1025:localhost:22", &["port 14", "identity C:\\A B\\k", "forward 1024:localhost:22", "forward 1025:localhost:22"]),
            ("compose and docker run", "    environment:\n      SSH_REMOTE_PORT: \"15\"\n      PORT: 8080\n    volumes: [\"C:\\A B\\kh:/known_hosts:ro\"]\ndocker run -v \"C:\\k:/id_rsa:ro\" -e SSH_REMOTE_PORT=16 img", &["port 15", "known_hosts_mount C:\\A B\\kh", "identity C:\\k", "port 16"]),
            ("an environment entry is no mount", "DESC=C:\\x:/known_hosts\nKEY_FILE='C:\\A B\\k'\nUserKnownHostsFile='C:\\A B\\kh'", &["identity C:\\A B\\k", "known_hosts C:\\A B\\kh"]),
            ("the first value counts, an unknown alias says nothing", "$kh = 'C:\\a'\nif (-not (Test-Path $kh)) { $kh = 'NUL' }\nssh -o \"UserKnownHostsFile=$kh\" -o \"HostKeyAlias=$alias\" -p 17", &["known_hosts C:\\a", "port 17"]),
        ];
        let dir = std::env::temp_dir().join(format!("telepy-win-facts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 土耳其文的 I 不是 i 的大寫；一行很多跳脫的字串也不能卡住。/ In Turkish "I" is no capital of "i"; and a line
        // with many escapes in a string that never closes must not hang.
        let mut script = format!(
            "$ErrorActionPreference = 'Stop'\n[Threading.Thread]::CurrentThread.CurrentCulture = 'tr-TR'\n{SSH_WORDS_PS}\n\
             $n = @(Get-SshFacts ('\"' + ('`$x' * 400) + \"`nssh -p 5\")).Count; if ($n -ne 1) {{ throw \"$n facts\" }}\n"
        );
        for (_, text, _) in cases {
            use base64::Engine;
            let b64 = base64::engine::general_purpose::STANDARD.encode(text);
            script.push_str(&format!("Get-SshFacts ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}'))) | ForEach-Object {{ '{{0}} {{1}}' -f $_.Kind, $_.Value }}; '--'\n"));
        }
        let file = dir.join("facts.ps1");
        std::fs::write(&file, script).unwrap();
        // HOME = 這個暫存資料夾：測試用的 pwsh 可能是個只看得到 HOME 的容器（`join::run_windows` 的測試也這樣跑）。
        // HOME is this scratch folder: the test's pwsh may be a container that sees only HOME (as the tests of
        // `join::run_windows` run it).
        let out = std::process::Command::new(pwsh).args(["-NoProfile", "-File"]).arg(&file).env("HOME", &dir).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        let got: Vec<&str> = text.split("--\n").collect();
        assert_eq!(got.len(), cases.len() + 1, "{text}{}", String::from_utf8_lossy(&out.stderr));
        let wrong: Vec<String> = cases.iter().zip(&got).filter(|((_, _, want), got)| got.lines().collect::<Vec<_>>() != *want).map(|((why, input, want), got)| format!("{why}:\n{input}\n  got  {:?}\n  want {want:?}", got.lines().collect::<Vec<_>>())).collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// root 以通道帳號的身分執行指令：Linux 的 `su` 收 `-s`；macOS / BSD 的把參數全交給登入 shell，`-s` 變成「從標準輸入
    /// 讀指令」——在終端機前會永遠等下去（Mac 上的加入就卡在那裡），從 /dev/null 則什麼都沒跑就回報成功。
    /// Root running a command as the tunnel's account: Linux's `su` takes `-s`; macOS's and the BSDs' hand every argument
    /// to the login shell, where `-s` reads commands from standard input: at a terminal it waits for ever (a join on a
    /// Mac hung there), from /dev/null it reports success having run nothing.
    #[test]
    fn root_finds_the_su_this_system_has() {
        use std::os::unix::fs::PermissionsExt;
        let bsd = "shift; printf banner; exec /bin/sh \"$@\"";
        let linux = "shift; [ \"$1 $2\" = '-s /bin/sh' ] && shift 2; exec /bin/sh \"$@\"";
        for (name, su, want) in [("Linux", linux, "shell ran:it's me"), ("macOS and BSD", bsd, "login bannerran:it's me"), ("an account that may not log in", "echo 'This account is currently not available.'; exit 1", "none")] {
            for sh in shells() {
                let dir = tempfile::tempdir().unwrap();
                let bin = dir.path().join("su");
                std::fs::write(&bin, format!("#!/bin/sh\n{su}\n")).unwrap();
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
                let script = format!("set -u\nPATH=\"$STUB:$PATH\"\nTI_USER=pi\n{}\nif ti_find_su; then echo \"$TI_SU_HOW $(ti_su \"printf 'ran:%s' \\\"it's me\\\"\")\"; else echo none; fi\n", install_lib());
                // 標準輸入一直開著、什麼都不來，像人坐在終端機前。/ Standard input stays open and silent, like a person at a terminal.
                let mut child = std::process::Command::new(sh).arg("-c").arg(&script).env("STUB", dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
                let _open = child.stdin.take();
                let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while child.try_wait().unwrap().is_none() {
                    if std::time::Instant::now() > end {
                        let _ = child.kill();
                        panic!("{name}, {sh}: still waiting for a command from standard input");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let out = child.wait_with_output().unwrap();
                assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want, "{name}, {sh}");
            }
        }
        // 只有這兩個函式叫 su：別處再寫一次，就會再卡一次。/ Only these two call su: written once more elsewhere, it hangs once more.
        let calls = install_lib().lines().chain(include_str!("../../templates/join_install.sh").lines()).filter(|l| !l.trim_start().starts_with('#') && (l.contains("su \"$TI_USER\"") || l.contains("su \"$TARGET_USER\""))).count();
        assert_eq!(calls, 2, "su is called from ti_su alone");
    }

    /// 讀指令文字的唯一一份：每種寫法（空白或 tab、引號、process 列丟了引號、plist、docker、compose）讀出來的事實。
    /// 以前十幾條各自切字的 regex 只認空白，審查一輪找出一種新的 tab 寫法；這張表就是那些案例。
    /// The one reader of command text: the facts every way of writing reads to (blanks or tabs, quotes, a process line
    /// that lost its quotes, a plist, docker, compose). The dozen regexes before each split at spaces only, and each
    /// review round found another tab; this table holds those cases.
    #[test]
    fn ssh_facts_reads_what_ssh_reads() {
        // 安裝檔把內容全擠在一行：那一行不是指令，前後的照讀。/ An installer carries its files on one line: that line is no
        // command, those around it are read as ever.
        let payload = format!("ssh -p 1 x@h\nssh -p 2 {} y@h\nssh -p 3 z@h", "A".repeat(66_000));
        let cases: &[(&str, &str, &[&str])] = &[
            ("blanks are spaces or tabs", "4242 ssh -i\t/k -NR\t0:localhost:22 -p\t24242 telepy@b.example", &["identity /k", "forward 0:localhost:22", "port 24242", "dest telepy@b.example"]),
            ("getopt: glued values and clusters", "ssh -i/k -p24242 -fNTR 0:localhost:22 -oPort=2222 x@h", &["identity /k", "port 24242", "forward 0:localhost:22", "port 2222", "dest x@h"]),
            ("-o with the value as its own word, = or a blank", "ssh -o Port=1 -o 'Port 2' -o \"Port\t3\" x@h", &["port 1", "port 2", "port 3", "dest x@h"]),
            ("the next option after a tab is not a file", "ssh -o UserKnownHostsFile=/a/x.kh\t-o BatchMode=yes x@h", &["known_hosts /a/x.kh", "dest x@h"]),
            ("a quoted value holds several files, a relative one too", "ssh -o \"UserKnownHostsFile=/dev/null\t./y.kh\" x@h", &["known_hosts /dev/null", "known_hosts ./y.kh", "dest x@h"]),
            ("a tab before a quoted value", "ssh -o 'UserKnownHostsFile=\t\"/My Tunnels/z.kh\" ~/w.kh' x@h", &["known_hosts /My Tunnels/z.kh", "known_hosts ~/w.kh", "dest x@h"]),
            ("quotes inside the value are ssh's own", "ssh -o 'UserKnownHostsFile=~/a \"~/My Tunnels/b\"' x@h", &["known_hosts ~/a", "known_hosts ~/My Tunnels/b", "dest x@h"]),
            ("a process line lost its quotes: words that look like paths are files too", "77 ssh -o UserKnownHostsFile=/a /b\t/c ./d -p 24242 x@h", &["known_hosts /a", "known_hosts /b", "known_hosts /c", "port 24242", "dest x@h"]),
            ("the alias after a tab, and before one", "ssh -o \"HostKeyAlias=\tedge.b\" -o HostKeyAlias=other\t-o BatchMode=yes x@h", &["alias edge.b", "alias other", "dest x@h"]),
            ("the built-in client, blanks before values", "77 /x/telepy-ws.bin tunnel --identity /k --known-hosts \t/k.kh --host-key ssh-ed25519 AAAAC3there --server gw.example:24242 --forward 0:localhost:22", &["identity /k", "known_hosts_flag /k.kh", "host_key ssh-ed25519 AAAAC3there", "server gw.example:24242", "carrier_forward 0:localhost:22"]),
            ("--host-key with a host, and glued", "t --host-key 'gw ssh-ed25519 AAAAC3a' --host-key=ssh-ed25519\tAAAAC3b", &["host_key gw ssh-ed25519 AAAAC3a", "host_key ssh-ed25519 AAAAC3b"]),
            ("a stray quote is a character (O'Brien)", "1 3 * * * ssh -i /Users/O'Brien/k -p 24242 -R 24242:localhost:22 telepy@h", &["identity /Users/O'Brien/k", "port 24242", "forward 24242:localhost:22", "dest telepy@h"]),
            ("a quote never reaches past its line", "# don't\nssh -p 24242 -R 0:localhost:22 x@h\n# it's", &["port 24242", "forward 0:localhost:22", "dest x@h"]),
            ("a backslash at the end of a line joins the next", "ssh \\\n  -o \"UserKnownHostsFile=$KNOWN_HOSTS\" \\\n  -p 24242 -NR '*:0:localhost:22' telepy@x", &["known_hosts $KNOWN_HOSTS", "port 24242", "forward *:0:localhost:22", "dest telepy@x"]),
            ("a value never comes from the next line", "ssh -p\n24242", &[]),
            ("a docker script's mounts, quoted", "docker run -v \"$KEY_FILE\":/id_rsa:ro -v \"$KNOWN_HOSTS\":/known_hosts:ro -e SSH_REMOTE_PORT=24242 -p 8080:80 img", &["identity $KEY_FILE", "known_hosts_mount $KNOWN_HOSTS", "port 24242"]),
            ("docker inspect: an environment entry is one word and never a mount", "\"PATH=/usr/bin\"\n\"DESC=x\\n/etc/f:/known_hosts\"\n\"SSH_REMOTE_PORT=24242\"\n\"/My Tunnels/m.kh\":/known_hosts", &["port 24242", "known_hosts_mount /My Tunnels/m.kh"]),
            ("compose: a volume with a space, SSH_REMOTE_PORT: and not PORT", "    volumes:\n      - \"./My Tunnels/kh:/known_hosts:ro\"\n    environment:\n      SSH_REMOTE_PORT: \"24242\"\n      PORT: 8080\n      KEY_FILE=/k", &["known_hosts_mount ./My Tunnels/kh", "port 24242", "identity /k"]),
            // 審查找到的：以前的 regex 讀得到、第一版切字器讀不到的。/ Found in review: what the regexes read and the first reader did not.
            ("a command in quotes is read as a command", "ExecStart=/bin/sh -c \"exec ssh -p 2200 -i '/A B/k' telepy@other\"\nSSH_ARGS=\"-i /k -p 1\"\nARGS=-p 2 -i /k2", &["port 2200", "identity /A B/k", "dest telepy@other", "identity /k", "port 1", "port 2", "identity /k2"]),
            ("a ProxyCommand too", "ssh -i /k -o ProxyCommand='python3 telepy-ws.py --tcp b:2222 wss://b/' x@h", &["identity /k", "server b:2222", "dest x@h"]),
            ("a process line cut -o's value in two", "77 ssh -o Port 2222 -o IdentityFile /k -o HostKeyAlias b -o UserKnownHostsFile /kh x@h", &["port 2222", "identity /k", "alias b", "known_hosts /kh", "dest x@h"]),
            ("ssh's own quotes around any value", "ssh -o 'Port=\"2222\"' -o 'IdentityFile=\"/A B/k\"' x@h", &["port 2222", "identity /A B/k", "dest x@h"]),
            ("a quoted word after a quoted file is no file", "ssh -o UserKnownHostsFile=\"/b.kh\" \"$user@$host\"", &["known_hosts /b.kh"]),
            ("two names with an apostrophe are no pair", "1 ssh -i /k -F /Users/O'Brien/c -p 2222 -S /Users/O'Brien/s x@h", &["identity /k", "port 2222", "dest x@h"]),
            ("quotes glued to an option, and a quote in a quoted word", "ssh -i'/A B/k' -i '/O'\\''B/k' x@h", &["identity /A B/k", "identity /O'B/k", "dest x@h"]),
            ("; & ) > are not part of a value", "(ssh -i /k x@h -p 2222; sleep 3)&\nssh -o UserKnownHostsFile=/kh >>/var/log/x 2>&1", &["identity /k", "dest x@h", "port 2222", "known_hosts /kh"]),
            ("a compose file in flow style", "environment: [SSH_REMOTE_PORT=2222, SSH_TUNNEL_PORT=0]\nenvironment: { SSH_REMOTE_PORT: 2223, A: 0 }", &["port 2222", "port 2223"]),
            ("a mount whose path has = in it", "\"/srv/site=b/kh\":/known_hosts", &["known_hosts_mount /srv/site=b/kh"]),
            ("an ssh:// address", "ssh -i /k ssh://telepy@gw.example:24242", &["identity /k", "port 24242", "dest telepy@gw.example"]),
            ("an assignment's value, --env=, glued to -e", "DEST=telepy@other.example\nEnvironment=\"KEY_FILE=/k\"\ndocker run --env=SSH_REMOTE_PORT=1 -eSSH_REMOTE_PORT=2 --volume=/k2:/id_rsa -v/k3:/id_rsa", &["dest telepy@other.example", "identity /k", "port 1", "port 2", "identity /k2", "identity /k3"]),
            ("a docker command in quotes is not one mount", "ExecStart=/bin/sh -c 'exec docker run -e SSH_REMOTE_PORT=2222 -v /k:/id_rsa:ro img'", &["port 2222", "identity /k"]),
            ("port in any case after -o, not in an environment", "ssh -NTi /k -o port=2222 -oPORT=2223 x@h\nPORT=8080", &["identity /k", "port 2222", "port 2223", "dest x@h"]),
            ("a redirection glued to a value", "t --server b.example:2222>>/tmp/x.log 2>&1", &["server b.example:2222"]),
            ("a plist string over two lines", "<array><string>-c</string>\n<string>exec ssh -p 2222 \\\n  -i /k -NR 0:localhost:22 x@h</string>\n</array>", &["port 2222", "identity /k", "forward 0:localhost:22", "dest x@h"]),
            ("a bash array", "args=(\"-p\" \"2222\" \"-i\" \"/A B/k\")\nargs=(-p 2223 -N)", &["port 2222", "identity /A B/k", "port 2223"]),
            ("lists in flow style and a command array", "volumes: [\"./o.kh:/known_hosts:ro\", \"/k:/id_rsa:ro\"]\nenvironment: [\"SSH_MODE=-R\",\"SSH_REMOTE_PORT=2222\"]\ncommand: [\"ssh\", \"-p\", \"2223\", \"x@h\"]", &["known_hosts_mount ./o.kh", "identity /k", "forward SSH_REMOTE_PORT=2222", "port 2222", "port 2223", "dest x@h"]),
            ("a glued option with = in it hides nothing", "SSH_OPTS=\"-oIdentityFile=/k -p 2222\"\nsh -c \"exec env A=1 docker run -p 2223 -v /k2:/id_rsa:ro img\"", &["identity /k", "port 2222", "port 2223", "identity /k2"]),
            ("a login in a variable", "dbclient -i /k \"$LOGIN@other.example\" ${U}@b.example", &["dbclient yes", "identity /k", "dest $LOGIN@other.example", "dest ${U}@b.example"]),
            ("an IPv6 bind and a glob keep their brackets", "ssh -i /k_[12] -R [::1]:0:localhost:22 -p ${PORT} x@h", &["identity /k_[12]", "forward [::1]:0:localhost:22", "dest x@h"]),
            ("a variable the text sets is filled in", "SSH_KEY_FILE=\"$HOME/.ssh/k\"\nsshPort=2222\nH=/A\\ B\nssh -i \"$SSH_KEY_FILE\" -p \"${sshPort}\" -o UserKnownHostsFile=\"$H/kh\" -o HostKeyAlias=\"$ALIAS\" x@h", &["identity $HOME/.ssh/k", "port 2222", "identity $HOME/.ssh/k", "port 2222", "known_hosts /A", "known_hosts B/kh", "dest x@h"]),
            ("the first value of a variable counts, and none in a ProxyCommand", "KH=/a\n[ -f \"$KH\" ] || KH=/dev/null\nJ=22\nssh -o UserKnownHostsFile=\"$KH\" -o ProxyCommand=\"ssh -p $J -W %h:%p jump\" \"-oProxyCommand=ssh -p $J h\" -p 2222 x@h", &["known_hosts /a", "port 2222", "dest x@h"]),
            ("a port in a ProxyCommand is a fact of its own", "ssh -o ProxyCommand='ssh -qp 22 -W %h:%p jump' -p 2222 x@h", &["proxy_port 22", "port 2222", "dest x@h"]),
            ("a forward that is only a variable counts after ssh", "ssh -NR $FORWARD x@h\nrsync -e ssh -aR $src /b\n\"${SSH_BIN:-ssh}\" -NR \"$1\" y@h\nssh x@h chmod -R \"$1\" /srv; ssh y@h -o \"ExitOnForwardFailure yes\" -L 1:b:2 -NR $F", &["forward $FORWARD", "dest x@h", "forward $1", "dest y@h", "dest x@h", "dest y@h", "forward $F"]),
            ("a jump host's port is not this one", "ssh -J ssh://u@jump:24242 -o ProxyJump=ssh://u@j:1 -oProxyJump=u@j:2 -p 2222 u@h", &["port 2222", "dest u@h"]),
            ("a line that starts with a redirection is no tag", "</dev/null ssh -p 2222 x@h >>/tmp/o.log 2>&1 &\n<in ssh -p 2223 y@h", &["port 2222", "dest x@h", "port 2223", "dest y@h"]),
            ("a config file", "Host gw\n    Port 24242\n    IdentityFile ~/.ssh/k\n    UserKnownHostsFile ~/.ssh/kh", &["port 24242", "identity ~/.ssh/k", "known_hosts ~/.ssh/kh"]),
            ("dropbear's dbclient in a unit", "ExecStart=/usr/bin/dbclient -y -i /k -p 22 -R 0:localhost:22 telepy-k7m2q9xd@gw.example", &["dbclient yes", "identity /k", "port 22", "forward 0:localhost:22", "dest telepy-k7m2q9xd@gw.example"]),
            ("a line longer than any command is skipped", &payload, &["port 1", "dest x@h", "port 3", "dest z@h"]),
            ("a plist: each string is one argument", "<array>\n<string>/usr/bin/ssh</string>\n<string>-i</string>\n<string>/Users/A B/k</string>\n<string>-p</string><string>24242</string>\n<string>-o</string><string>UserKnownHostsFile=/Users/A&amp;B/kh</string>\n</array>", &["identity /Users/A B/k", "port 24242", "known_hosts /Users/A&B/kh"]),
        ];
        // BusyBox 的 sh 找得到系統的 awk：指明用它自己的。/ BusyBox's sh would find the system's awk: name its own.
        // 加入腳本開著 `set -u`。/ The join script runs with `set -u`.
        let mut script = format!("set -u\n{SSH_WORDS}\n[ -z \"$BB\" ] || awk() {{ busybox awk \"$@\"; }}\n");
        for (_, text, _) in cases {
            script.push_str(&format!("ssh_facts {}\necho '--'\n", crate::tunnel_service::sh_quote(text)));
        }
        // 裝置上的 sh 不只一種：有的就每一種都跑（dash = Debian 的 sh，BusyBox = OpenWrt 的）。
        // Devices have more than one sh: each one this machine has (dash = Debian's sh, BusyBox = OpenWrt's).
        for shell in [&["/bin/sh"][..], &["dash"], &["busybox", "sh"]] {
            let Ok(out) = std::process::Command::new(shell[0]).args(&shell[1..]).arg("-c").arg(&script).env("BB", if shell[0] == "busybox" { "1" } else { "" }).output() else { continue };
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let got: Vec<&str> = text.split("--\n").collect();
            assert_eq!(got.len(), cases.len() + 1, "{shell:?}: {text}{}", String::from_utf8_lossy(&out.stderr));
            for ((why, input, want), got) in cases.iter().zip(&got) {
                let got: Vec<&str> = got.lines().collect();
                assert_eq!(&got, want, "{shell:?}, {why}:\n{input}");
            }
        }
    }

    /// 啟動腳本讀的每個鍵都在清單上，清單上必要的鍵它都會檢查。/ Every key the launcher reads is listed, and it checks
    /// every required one.
    #[test]
    fn the_launcher_uses_only_listed_keys() {
        let mut read = Vec::new();
        for line in LAUNCHER.lines() {
            let l = line.trim();
            if let Some((name, rest)) = l.split_once(") ") {
                if rest.contains("=$val ;;") && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
                    read.push(name.to_string());
                }
            }
            for part in l.split("values ").skip(1) {
                let name: String = part.chars().take_while(|c| c.is_ascii_uppercase() || *c == '_').collect();
                if !name.is_empty() {
                    read.push(name);
                }
            }
        }
        assert!(read.len() > 20, "the launcher's reading loop was found: {read:?}");
        for name in &read {
            assert!(def(name).is_some(), "{name} is read by the launcher but is not in KEYS");
        }
        for k in KEYS.iter().filter(|k| k.required && k.name != "FORMAT") {
            assert!(LAUNCHER.contains(&format!("need {}", k.name)), "the launcher does not refuse a file without {}", k.name);
        }
        assert!(LAUNCHER.contains(&format!("FORMAT_KNOWN={FORMAT}\n")), "the launcher and this module know the same format");
        assert!(!LAUNCHER.lines().any(|l| l.trim_start().starts_with(". ") || l.contains("source ")), "the settings are read, never sourced");
    }

    /// 共用安裝程式與加入腳本只寫清單上的鍵；啟動腳本真的在安裝程式裡面，而且沒有東西會提早結束那段 heredoc。
    /// The shared installer and the join script only write listed keys; the launcher really is inside the installer and
    /// nothing in it ends the heredoc early.
    #[test]
    fn every_script_writes_only_listed_keys() {
        let lib = install_lib();
        assert!(lib.contains(LAUNCHER) && !lib.contains("@@telepy_launcher@@"));
        assert_eq!(LAUNCHER.matches("TELEPY_LAUNCHER_TEXT").count(), 0, "the launcher must not hold the heredoc's own delimiter");
        assert!(LAUNCHER.ends_with('\n') && INSTALL_LIB.contains(LAUNCHER_MARK));
        let join = include_str!("../../templates/join_install.sh");
        assert_eq!(join.matches(INSTALL_LIB_MARK).count(), 1, "the join script has one place for the installer");
        let mut written = Vec::new();
        for text in [INSTALL_LIB, join] {
            for line in text.lines() {
                for call in ["ti_set ", "ti_add "] {
                    for part in line.split(call).skip(1) {
                        let name: String = part.chars().take_while(|c| c.is_ascii_uppercase() || *c == '_').collect();
                        if !name.is_empty() {
                            written.push(name);
                        }
                    }
                }
            }
        }
        assert!(written.len() > 25, "{written:?}");
        for name in &written {
            assert!(def(name).is_some(), "{name} is written by a script but is not in KEYS");
        }
        // 檔案開頭那兩行由 ti_begin 直接寫。/ The file's first two lines are written by ti_begin itself.
        assert!(INSTALL_LIB.contains(&format!("printf 'FORMAT={FORMAT}\\nINSTALL_ID=%s\\n' \"$TI_ID\"")), "ti_begin starts the file with its format and id");
        for k in KEYS.iter().filter(|k| k.required && !["FORMAT", "INSTALL_ID"].contains(&k.name)) {
            assert!(written.iter().any(|w| w == k.name), "no script writes the required key {}", k.name);
        }
    }

    /// 寫檔的人用什麼順序設值都可以：安裝程式寫進去之前照 [`Conf::render`] 的版面排（同一份清單產生的 `ti_order`），
    /// 值一個字都不變，重複的鍵保持原來的先後，不認得的鍵放最後；暫存檔在只有自己進得去的資料夾。任何一行變了、少了或多了就不寫。
    /// Writers may set values in any order: before the file is written the installer lays it out as [`Conf::render`]
    /// does (`ti_order`, made from the same list), with every value as it was, a repeated key's lines in their order
    /// and unknown keys last, in a private temporary folder. A changed, lost or doubled line means nothing is written.
    #[test]
    fn the_installer_lays_the_settings_out_as_render_does() {
        let lib = install_lib();
        assert!(lib.contains(&order_function()) && !lib.contains("@@telepy_key_order@@"));
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("arrange.sh");
        // 跟一鍵加入、伺服器端重裝一樣，值的順序是亂的：ti_install 最後才補服務那幾行，載體與紀錄也是後來才補。
        // Values out of order, as the join and a reinstall from Telepy set them: ti_install adds the service lines last,
        // the carrier and the record come late too.
        std::fs::write(
            &script,
            format!(
                "set -eu\nTI_ID=k7m2q9xd\n{lib}\nti_begin || exit 3\n\
                 ti_set INSTALLED_AT 2026-12-18T00:00:00Z\nti_set KEY '/home/pi/.ssh/my key'\nti_add ARG -o\n\
                 ti_add ARG 'ProxyCommand=ssh -W %h:%p a=b@jump \\x $HOME'\nti_set CLIENT openssh\nti_set FORWARD localhost:22\n\
                 ti_set CLIENT_BIN /usr/bin/ssh\nti_set GATEWAY_USER telepy\nti_set GATEWAY_HOST gw.example\nti_set KEEPALIVE 30\n\
                 ti_add KNOWN_HOSTS_LINE 'gw ssh-ed25519 AAAA1'\nti_set DBCLIENT_KNOWN_HOSTS /root/.ssh/known_hosts\n\
                 ti_add KNOWN_HOSTS_LINE 'gw ssh-rsa AAAA2'\nti_set WAY auto\nti_set TUNNEL_ID 7\nti_set KEEPALIVE 0\n\
                 printf 'MINE=kept \\n' >> \"$TI_NEW\"\nti_set SERVICE systemd\nti_set RUN_USER pi\n\
                 cp \"$TI_NEW\" \"$TI_NEW.before\"; cat \"$TI_NEW\"; echo @@\n\
                 ti_arrange || {{ echo \"failed: $TI_ERROR\"; exit 4; }}\ncat \"$TI_NEW\"; echo @@\n\
                 ls -ld \"$TI_TMP\" | cut -c1-10; case \"$TI_NEW\" in \"$TI_TMP\"/*) echo private ;; esac; echo @@\n\
                 ti_order() {{ :; }}\ncp \"$TI_NEW.before\" \"$TI_NEW\"\n\
                 if ti_arrange; then echo kept; else echo \"refused: $TI_ERROR\"; fi\ncat \"$TI_NEW\"; echo @@\n\
                 ti_order() {{ printf '# h\\n# g\\nKEY\\nKEY\\n# n\\n'; }}\ncp \"$TI_NEW.before\" \"$TI_NEW\"\n\
                 if ti_arrange; then echo kept; else echo \"refused: $TI_ERROR\"; fi\ncat \"$TI_NEW\"; echo @@\n\
                 unset -f ti_order; ti_order() {{ printf '%s\\n' '# h' '# g' FORMAT INSTALL_ID KEY '# n'; }}\n\
                 sort() {{ return 127; }}\ncp \"$TI_NEW.before\" \"$TI_NEW\"\n\
                 if ti_arrange; then echo kept; else echo \"refused: $TI_ERROR\"; fi\nunset -f sort; echo @@\n\
                 mv() {{ return 1; }}\nti_set KEY /elsewhere; r=$?\nunset -f mv\n\
                 echo \"broken=[$TI_BROKEN] status=$r\"; grep -c '^KEY=/home/pi' \"$TI_NEW\"; echo @@\n\
                 d=$TI_TMP; rm -f \"$TI_NEW.before\"; ti_drop_new; if [ -d \"$d\" ]; then echo left-a-folder; fi; echo \"[$TI_NEW][$TI_TMP]\"\n"
            ),
        )
        .unwrap();
        // mktemp -d in TMPDIR, or (TMPDIR unusable) mkdir under HOME; a grep option from the caller's environment
        // (BSD grep honours it) must change nothing.
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        for (sh, tmpdir) in shells().into_iter().flat_map(|sh| [(sh, dir.path().to_path_buf()), (sh, dir.path().join("missing"))]) {
            let o = std::process::Command::new(sh)
                .arg(&script)
                .env("TMPDIR", &tmpdir)
                .env("HOME", &home)
                .env("GREP_OPTIONS", "-m1 --color=always")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            let parts: Vec<&str> = out.split("@@\n").collect();
            assert!(o.status.success() && parts.len() == 8, "{sh}: {out}{}", String::from_utf8_lossy(&o.stderr));
            assert_eq!(parts[2], "drwx------\nprivate\n", "{sh} {tmpdir:?}: the settings are in a folder only this account can enter");
            let (before, after) = (parts[0], parts[1]);
            assert_eq!(after, Conf::parse(before).render(), "{sh}: laid out as render lays it out");
            assert_eq!(Conf::parse(after).render(), after, "{sh}: already in order");
            assert!(after.starts_with(&format!("{HEADER}\n{}\nFORMAT=1\nINSTALL_ID=k7m2q9xd\nTUNNEL_ID=7\n", Group::Telepy.note())), "{sh}:\n{after}");
            assert!(after.contains("SERVICE=systemd\nRUN_USER=pi\n# This machine's") && after.contains("KEEPALIVE=0\n"), "{sh}: the service lines are Telepy's, the last value of a key wins:\n{after}");
            assert!(after.contains("ARG=-o\nARG=ProxyCommand=ssh -W %h:%p a=b@jump \\x $HOME\n"), "{sh}: values as written, repeated lines in order:\n{after}");
            assert!(after.contains("KNOWN_HOSTS_LINE=gw ssh-ed25519 AAAA1\nKNOWN_HOSTS_LINE=gw ssh-rsa AAAA2\n"), "{sh}:\n{after}");
            assert!(after.ends_with(&format!("{UNKNOWN_NOTE}\nMINE=kept \n")), "{sh}: an unknown key last, its trailing space kept:\n{after}");
            assert!(parts[3].starts_with("refused: the settings could not be put in order") && parts[3].contains("MINE=kept"), "{sh}: no list (an installer without its order) refuses and leaves the file as it was: {}", parts[3]);
            assert!(parts[4].starts_with("refused: the settings could not be put in order\n") && parts[4].contains("MINE=kept"), "{sh}: a value line twice refuses: {}", parts[4]);
            assert_eq!(parts[5], "refused: the settings could not be put in order\n", "{sh}: a sort that fails cannot make both sides empty and equal");
            assert_eq!(parts[6], "broken=[cannot rewrite KEY in the settings] status=0\n1\n", "{sh}: a failed rewrite marks the settings broken and leaves the file whole");
            assert_eq!(out.rsplit("@@\n").next(), Some("[][]\n"), "{sh}: the temporary folder goes, and with it the names: {out}");
            assert!(std::fs::read_dir(&home).unwrap().next().is_none(), "{sh}: nothing left in HOME");
        }
    }

    const GOOD: &str = "FORMAT=1\nINSTALL_ID=k7m2q9xd\nCLIENT=openssh\nCLIENT_BIN=/usr/bin/ssh\nGATEWAY_USER=telepy\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nFORWARD=localhost:22\nSERVICE=systemd\n";

    /// 一個暫存目錄裡的啟動腳本與設定檔。/ A launcher and its settings in a temporary folder.
    fn install(conf: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join("telepy-k7m2q9xd.sh");
        std::fs::write(&launcher, LAUNCHER).unwrap();
        std::fs::write(dir.path().join("telepy-k7m2q9xd.install"), conf).unwrap();
        (dir, launcher)
    }

    fn shells() -> Vec<&'static str> {
        ["/bin/sh", "/bin/dash", "/bin/bash"].into_iter().filter(|s| std::path::Path::new(s).exists()).collect()
    }

    /// 啟動腳本不猜：設定不完整、格式比它新、檔案不是它的，都說原因並結束，什麼都不執行。
    /// The launcher does not guess: incomplete settings, a newer format, a file that is not its own all end with the
    /// reason and nothing is run.
    #[test]
    fn the_launcher_refuses_settings_it_cannot_run() {
        let builtin = GOOD.replace("CLIENT=openssh", "CLIENT=builtin");
        let cases: Vec<(String, &str)> = vec![
            (GOOD.replace("FORWARD=localhost:22\n", ""), "has no FORWARD line"),
            (GOOD.replace("GATEWAY_HOST=gw.example\n", ""), "has no GATEWAY_HOST line"),
            (GOOD.replace("FORMAT=1", "FORMAT=2"), "is format 2; this launcher knows format 1"),
            (GOOD.replace("FORMAT=1", "FORMAT=new"), "FORMAT is not a number"),
            (GOOD.replace("FORMAT=1\n", ""), "has no FORMAT line"),
            (GOOD.replace("INSTALL_ID=k7m2q9xd", "INSTALL_ID=xa6r6xpj"), "belongs to install xa6r6xpj"),
            (GOOD.replace("INSTALL_ID=k7m2q9xd", "INSTALL_ID=../x"), "INSTALL_ID is not an install id"),
            (GOOD.replace("CLIENT=openssh", "CLIENT=telnet"), "CLIENT is telnet"),
            (format!("{GOOD}WAY=carrier-pigeon\n"), "WAY is carrier-pigeon"),
            (format!("{builtin}KEY=/k\nWAY=auto\n"), "has no WS_URL line"),
            (builtin.clone(), "has no KEY line"),
            (format!("{GOOD}WAY=websocket\nWS_URL=wss://t/ws/gateway/\n"), "has no CARRIER line"),
        ];
        for sh in shells() {
            let (_dir, launcher) = install(GOOD);
            let ok = std::process::Command::new(sh).arg(&launcher).arg("show").output().unwrap();
            assert!(ok.status.success(), "{sh}: {}", String::from_utf8_lossy(&ok.stderr));
            assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "/usr/bin/ssh -NT -o ExitOnForwardFailure=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=".to_string() + &format!("{}/telepy-k7m2q9xd.known_hosts -p 24242 -R 0:localhost:22 telepy-k7m2q9xd@gw.example", launcher.parent().unwrap().display()), "{sh}");
            for (conf, why) in &cases {
                let (_dir, launcher) = install(conf);
                let out = std::process::Command::new(sh).arg(&launcher).arg("show").output().unwrap();
                let err = String::from_utf8_lossy(&out.stderr);
                assert!(!out.status.success() && err.contains(why), "{sh} / {why}: {err}{}", String::from_utf8_lossy(&out.stdout));
                assert!(err.starts_with("telepy: ") && err.lines().count() == 1, "one line saying why: {err}");
            }
            let out = std::process::Command::new(sh).arg(&launcher).arg("format-disk").output().unwrap();
            assert_eq!(out.status.code(), Some(64), "{sh}");
            // 代理：只有走網頁 port 才用；顯示時密碼遮掉，有沒有 scheme、密碼裡有沒有 @ 都一樣。
            // A proxy: used for the web port only; shown without its password, with or without a scheme, with or
            // without an @ in the password.
            for (proxy, shown) in [("alice:pw@proxy:3128", "--proxy ***@proxy:3128"), ("http://u:p@ss@proxy:3128", "--proxy http://***@proxy:3128")] {
                let (_dir, launcher) = install(&format!("{builtin}KEY=/k\nWAY=websocket\nWS_URL=wss://t/ws/gateway/\nHTTP_PROXY={proxy}\n"));
                let out = std::process::Command::new(sh).arg(&launcher).arg("show").output().unwrap();
                let text = String::from_utf8_lossy(&out.stdout);
                assert!(text.contains(shown) && !text.contains("pw@") && !text.contains("p@ss"), "{sh}: {text}");
                let (_dir, launcher) = install(&format!("{builtin}KEY=/k\nWAY=ssh\nHTTP_PROXY={proxy}\n"));
                let text = String::from_utf8_lossy(&std::process::Command::new(sh).arg(&launcher).arg("show").output().unwrap().stdout).into_owned();
                assert!(text.contains("--no-proxy") && !text.contains("--proxy "), "straight to the SSH port there is no proxy: {sh}: {text}");
            }
            // 沒有設定檔。/ No settings file at all.
            let (dir, launcher) = install(GOOD);
            std::fs::remove_file(dir.path().join("telepy-k7m2q9xd.install")).unwrap();
            let out = std::process::Command::new(sh).arg(&launcher).output().unwrap();
            assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("no settings file"), "{sh}");
        }
    }

    /// 值照寫的樣子進指令：空白、引號、`$`、`*` 都不會被 shell 再解讀一次；設定檔裡的東西不會被執行。
    /// Values reach the command as written: spaces, quotes, `$`, `*` are not read by the shell a second time, and
    /// nothing in the settings file is executed.
    #[test]
    fn values_are_passed_as_written_and_never_executed() {
        for sh in shells() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("ran");
            let conf = format!("{GOOD}KEY=/home/pi/my key $(touch {m}) `touch {m}`\nARG=-o\nARG=SetEnv=A='b c' * ; touch {m}\nPROXY_COMMAND=ssh -W %h:%p \"jump host\"\n", m = marker.display()).replace("CLIENT_BIN=/usr/bin/ssh", &format!("CLIENT_BIN={}/args", dir.path().display()));
            std::fs::write(dir.path().join("args"), "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path().join("args"), std::fs::Permissions::from_mode(0o755)).unwrap();
            let launcher = dir.path().join("telepy-k7m2q9xd.sh");
            std::fs::write(&launcher, LAUNCHER).unwrap();
            std::fs::write(dir.path().join("telepy-k7m2q9xd.install"), &conf).unwrap();
            let out = std::process::Command::new(sh).arg(&launcher).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{sh}: {}", String::from_utf8_lossy(&out.stderr));
            assert!(text.contains(&format!("[/home/pi/my key $(touch {m}) `touch {m}`]\n", m = marker.display())), "{sh}: {text}");
            assert!(text.contains(&format!("[SetEnv=A='b c' * ; touch {}]\n", marker.display())) && text.contains("[ProxyCommand=ssh -W %h:%p \"jump host\"]\n"), "{sh}: {text}");
            assert!(!marker.exists(), "{sh}: something in the settings was executed");
        }
    }

    /// 迴圈（沒有服務管理器的機器）：一個安裝只有一個迴圈；收到停止就把 client 一起停掉；設定檔不見了（卸載了）就自己結束。
    /// The loop (a machine with no service manager): one loop per install; a stop takes the client with it; and when
    /// the settings are gone (uninstalled) it ends by itself.
    #[test]
    fn the_loop_supervises_one_client_and_ends_with_its_settings() {
        use std::os::unix::fs::PermissionsExt;
        let sh = "/bin/sh";
        if !std::path::Path::new(sh).exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let client = d.join("client");
        // （uninstall 會用同一個 client 跟 Telepy 說一聲：那一次馬上結束。）/ (The uninstall says a word to Telepy with
        // the same client: that run ends at once.)
        std::fs::write(&client, format!("#!/bin/sh\ncase \" $* \" in *\" telepy-leave \"*) exit 1 ;; esac\necho started >> {}/ran\nexec sleep 300\n", d.display())).unwrap();
        std::fs::set_permissions(&client, std::fs::Permissions::from_mode(0o755)).unwrap();
        let conf = GOOD.replace("SERVICE=systemd", "SERVICE=loop").replace("CLIENT_BIN=/usr/bin/ssh", &format!("CLIENT_BIN={}", client.display()));
        let launcher = d.join("telepy-k7m2q9xd.sh");
        std::fs::write(&launcher, LAUNCHER).unwrap();
        std::fs::write(d.join("telepy-k7m2q9xd.install"), &conf).unwrap();
        let pid_file = d.join("telepy-k7m2q9xd.pid");
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            for _ in 0..100 {
                if ok() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            panic!("{what}");
        };
        let lines = || std::fs::read_to_string(d.join("ran")).map(|t| t.lines().count()).unwrap_or(0);
        let alive = |pid: &str| std::process::Command::new("kill").args(["-0", pid]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        let start = || std::process::Command::new(sh).arg(&launcher).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();

        // 斷電後留下的 pid 檔，號碼現在是別的行程的：不能因此就不啟動（那是開機時唯一的一次機會）。
        // A pid file left by a power cut, whose number now belongs to some other process: that must not keep the
        // loop from starting (at boot this is its only chance).
        let mut stranger = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        std::fs::write(&pid_file, format!("{}\n", stranger.id())).unwrap();
        let mut first = start();
        wait("the loop starts although the pid file names a live stranger", &|| lines() == 1 && std::fs::read_to_string(&pid_file).is_ok_and(|t| t.trim() != stranger.id().to_string()));
        assert!(stranger.try_wait().unwrap().is_none(), "the stranger is left alone");
        let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_string();
        assert!(pid.bytes().all(|b| b.is_ascii_digit()) && !pid.is_empty() && alive(&pid), "the pid file holds the loop's pid: {pid:?}");
        // 同一個安裝再起一個：它發現已經有一個在跑就離開，client 沒有被多開。/ A second one of the same install leaves
        // when it finds the first; no second client is started.
        let mut second = start();
        assert!(second.wait().unwrap().success());
        assert_eq!(lines(), 1);
        // 停止：client 也跟著停，pid 檔拿掉。/ A stop takes the client with it and removes the pid file.
        assert!(std::process::Command::new("kill").arg(&pid).status().unwrap().success());
        assert!(first.wait().unwrap().success(), "a stopped loop ends cleanly");
        // 卸載時也一樣：pid 檔指到別人的行程，不去動它。/ An uninstall too leaves a stranger a pid file names alone.
        std::fs::write(&pid_file, format!("{}\n", stranger.id())).unwrap();
        let gone = std::process::Command::new(sh).arg(&launcher).arg("uninstall").output().unwrap();
        assert!(gone.status.success(), "{}", String::from_utf8_lossy(&gone.stderr));
        assert!(stranger.try_wait().unwrap().is_none() && !launcher.exists(), "the uninstall removed the install and did not signal the stranger");
        let _ = stranger.kill();
        let _ = stranger.wait();
        std::fs::write(&launcher, LAUNCHER).unwrap();
        std::fs::write(d.join("telepy-k7m2q9xd.install"), &conf).unwrap();
        wait("the pid file goes", &|| !pid_file.exists());
        let child = std::process::Command::new("pgrep").args(["-P", &pid]).output().unwrap();
        assert!(child.stdout.is_empty(), "the client went with its loop");

        // 設定檔不見了：下一輪就自己結束，不會對著一條不存在的通道一直重試。/ The settings are gone: the next turn
        // ends it instead of retrying a tunnel that no longer exists.
        std::fs::remove_file(d.join("ran")).unwrap();
        std::fs::write(&client, format!("#!/bin/sh\necho started >> {}/ran\nexit 1\n", d.display())).unwrap();
        std::fs::write(d.join("telepy-k7m2q9xd.install"), &conf).unwrap();
        let mut third = start();
        wait("it runs again", &|| lines() >= 1 && pid_file.exists());
        std::fs::remove_file(d.join("telepy-k7m2q9xd.install")).unwrap();
        let ended = (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            third.try_wait().unwrap().is_some()
        });
        assert!(ended, "the loop went on without its settings");
        assert!(lines() <= 2 && !pid_file.exists(), "no more tries after the settings went: {}", lines());
    }
    /// `uninstall` 之後還留在機器上的兩樣東西（authorized_keys 裡 Telepy 的登入金鑰、通道自己的金鑰）要有人說了才動：
    /// 沒說就留著；說了也只拿這個安裝的。這台機器上還有別的東西在用通道的金鑰，金鑰就留著；那個東西連的又是同一個 gateway
    /// （同一條通道裝了兩次），登入金鑰那一行也留著。不是 Telepy 產生的金鑰一律不碰，檔案其他位元組一個都不變。
    /// The two things an uninstall leaves on the machine (Telepy's login key in authorized_keys, the tunnel's own key)
    /// go only when the person says so. Told to, it still takes only this install's: while something else here uses
    /// the tunnel's key the key stays, and when that something dials the same gateway (the same tunnel installed
    /// twice) the login key's line stays too. A key Telepy did not make is never touched, and every other byte of
    /// the file is left as it was.
    #[test]
    fn the_uninstall_takes_the_keys_only_when_told_and_only_this_installs() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // 檔案裡有：註解、別人的金鑰、帶選項的、註解提到 Telepy 那把的別人金鑰、Telepy 的（三種寫法：原樣、註解被改過又有選項、
        // 沒註解又是 CRLF）、只差一個字的、最後一行沒有換行。/ In the file: a note, others' keys, one with options, another
        // key whose comment mentions Telepy's, Telepy's (as written; with options and a rewritten comment; without a
        // comment and ending in CR), one that differs by a letter, and a last line with no newline.
        const KEYS_BEFORE: &str = "# a note: ssh-ed25519 AAAAC3TELEPY\nssh-rsa AAAAB3MINE me@laptop\ncommand=\"uptime\",no-pty ssh-ed25519 AAAAC3OTHER other\nssh-ed25519 AAAAC3SECOND replaces ssh-ed25519 AAAAC3TELEPY\nssh-ed25519 AAAAC3TELEPY telepy-tunnel-7\nssh-ed25519 AAAAC3TELEPYX telepy-tunnel-7\nno-pty ssh-ed25519 AAAAC3TELEPY renamed-since\nssh-ed25519 AAAAC3TELEPY\r\nssh-ed25519 AAAAC3LAST last";
        const KEYS_AFTER: &str = "# a note: ssh-ed25519 AAAAC3TELEPY\nssh-rsa AAAAB3MINE me@laptop\ncommand=\"uptime\",no-pty ssh-ed25519 AAAAC3OTHER other\nssh-ed25519 AAAAC3SECOND replaces ssh-ed25519 AAAAC3TELEPY\nssh-ed25519 AAAAC3TELEPYX telepy-tunnel-7\nssh-ed25519 AAAAC3LAST last";
        // sudo 的替身：預設什麼都不准。/ Stand-ins for sudo; by default it allows nothing.
        const NO_SUDO: &str = "#!/bin/sh\nexit 1\n";
        // 讀得到、但寫只寫進前 10 個位元組（磁碟滿了那種）。/ It reads, and a write stores only the first 10 bytes.
        const SHORT_WRITES: &str = "#!/bin/sh\ncase \"$1\" in true) exit 0 ;; cat) exec cat \"$2\" ;; tee) chmod u+w \"$2\"; head -c 10 > \"$2\"; chmod u-w \"$2\"; exit 0 ;; esac\nexit 1\n";
        #[derive(Clone, Copy)]
        struct Case {
            name: &'static str,
            args: &'static [&'static str],
            /// 設定檔裡的金鑰檔名。/ The key's file name in the settings.
            key: &'static str,
            /// 設定檔有沒有記下那一行（`None` = 舊安裝，沒記）。/ The recorded line (`None`: an install from before).
            line: Option<&'static str>,
            /// 機器上還有什麼：(路徑, 內容)；`{d}` 是安裝的資料夾，`{key}` 是金鑰的路徑。/ What else is on the machine.
            others: &'static [(&'static str, &'static str)],
            crontab: &'static str,
            holder: bool,
            /// `ps` 壞掉（只有沒有 /proc 的系統會用到它）。/ A `ps` that fails (only systems without /proc use it).
            no_ps: bool,
            read_only: bool,
            sudo: &'static str,
            /// Telepy 對「這條通道在這邊被移除了」的回答（空的 = 沒回答）。/ Telepy's answer to "the tunnel was removed
            /// here" (empty: none).
            telepy: &'static str,
            status: i32,
            line_goes: bool,
            key_goes: bool,
            says: &'static [&'static str],
        }
        const OURS: Option<&str> = Some("ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7");
        let base = Case { name: "", args: &["--keys"], key: "telepy_tunnel_ed25519", line: OURS, others: &[], crontab: "", holder: false, no_ps: false, read_only: false, sudo: NO_SUDO, telepy: "", status: 0, line_goes: true, key_goes: true, says: &[] };
        let kept_both = Case { line_goes: false, key_goes: false, ..base };
        let key_kept = Case { key_goes: false, ..base };
        let cases = [
            Case { name: "not told, not at a terminal", args: &[], says: &["Kept Telepy's login key in", "delete this line: ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7", "Kept the key", "Telepy could not be told. If the tunnel is still listed there, it shows as offline", "(https://telepy.example)"], ..kept_both },
            // Telepy 的回答決定最後那一句。/ Telepy's answer decides the last line.
            Case { name: "Telepy notes it", telepy: "TELEPY|left|noted", says: &["Telepy was told that the tunnel was removed here", "(https://telepy.example)", "Deleted the key"], ..base },
            Case { name: "Telepy knew", telepy: "TELEPY|left|known\r", says: &["Telepy was told that the tunnel was removed here"], ..base },
            Case { name: "Telepy still sees it connected", telepy: "TELEPY|left|connected", says: &["Telepy still sees this tunnel connected"], ..base },
            Case { name: "not the install Telepy has on record", telepy: "TELEPY|left|other", says: &["This was not the install Telepy has on record"], ..base },
            Case { name: "an answer that is not Telepy's", telepy: "Welcome to some other server; TELEPY|left|noted", says: &["Telepy could not be told"], ..base },
            Case { name: "told to keep", args: &["--keep-keys"], says: &["Kept Telepy's login key in", "Kept the key"], ..kept_both },
            Case { name: "told to remove", says: &["Removed Telepy's login key from", "Deleted the key"], ..base },
            // 同一條通道裝了兩次（同一個 gateway）：兩樣都留。/ The same tunnel installed twice (the same gateway): both stay.
            Case {
                name: "the same tunnel is installed twice",
                others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nKEY={key}\nAUTHORIZED_KEYS_LINE=ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7\n")],
                says: &["it is the same tunnel, and the install ", "telepy-xa6r6xpj.install still uses it"],
                ..kept_both
            },
            Case {
                name: "an older install of the same tunnel, its folder spelled another way and no line on record",
                others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nKEY={d}//telepy_tunnel_ed25519\n")],
                says: &["it is the same tunnel, and the install ", "Kept the key"],
                ..kept_both
            },
            Case {
                name: "the same login key on record under another comment and another key file",
                others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nKEY={d}/another_key\nAUTHORIZED_KEYS_LINE=ssh-ed25519 AAAAC3TELEPY renamed\n")],
                line_goes: false,
                says: &["it is the same tunnel", "Deleted the key"],
                ..base
            },
            // 另一台伺服器共用這把金鑰：金鑰留著，這台伺服器的登入金鑰可以走。/ Another server shares the key: the key
            // stays, this server's login key may go.
            Case { name: "another server's install shares the key", others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=other.example\nGATEWAY_PORT=24242\nKEY={key}\n")], says: &["Removed Telepy's login key from", "telepy-xa6r6xpj.install still uses it"], ..key_kept },
            Case { name: "the same host on another port is another server", others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nKEY={key}\n")], says: &["Removed Telepy's login key from", "still uses it"], ..key_kept },
            Case { name: "another install names the key as an argument of its own", others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=other.example\nARG=-i\nARG={key}\n")], says: &["telepy-xa6r6xpj.install still uses it"], ..key_kept },
            Case { name: "an older script of another server names the key", others: &[("telepy-tunnel-9.sh", "#!/bin/sh\nexec ssh -i \"$HOME/.ssh/telepy_tunnel_ed25519\" -NR 0:localhost:22 telepy@other.example\n")], says: &["telepy-tunnel-9.sh still uses it", "Removed Telepy's login key from"], ..key_kept },
            Case { name: "an older script of this tunnel names the key", others: &[("telepy-tunnel-9.sh", "#!/bin/sh\nexec ssh -i '{key}' -NR 0:localhost:22 telepy@gw.example\n")], says: &["it is the same tunnel, and ", "telepy-tunnel-9.sh still uses it"], ..kept_both },
            Case {
                name: "a service file names the launcher of an install in another folder",
                others: &[("telepy-old.service", "[Service]\nExecStart=/bin/sh {d}/elsewhere/telepy-xa6r6xpj.sh\n"), ("elsewhere/telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=other.example\nKEY={key}\n")],
                says: &["elsewhere/telepy-xa6r6xpj.install still uses it"],
                ..key_kept
            },
            // 別的帳號也有一把同名的金鑰（另一個檔案）：那不是這一把。/ Another account's key has the same name (another
            // file): it is not this one.
            Case {
                name: "another account's key of the same name is another key",
                others: &[("telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nKEY={d}/home/.ssh/telepy_tunnel_ed25519\n"), ("home/.ssh/telepy_tunnel_ed25519", "another private key\n")],
                says: &["Removed Telepy's login key from", "Deleted the key"],
                ..base
            },
            Case { name: "a crontab line names the key by another spelling", crontab: "@reboot ssh -i \"$HOME/.ssh/telepy_tunnel_ed25519\" -NR 0:localhost:22 telepy@other.example", says: &["a crontab line still uses it", "Removed Telepy's login key from"], ..key_kept },
            Case { name: "a crontab line starts an install in another folder", crontab: "@reboot /bin/sh {d}/elsewhere/telepy-xa6r6xpj.sh >/dev/null 2>&1", others: &[("elsewhere/telepy-xa6r6xpj.install", "FORMAT=1\nGATEWAY_HOST=gw.example\nGATEWAY_PORT=24242\nKEY={key}\n")], says: &["it is the same tunnel", "elsewhere/telepy-xa6r6xpj.install still uses it"], ..kept_both },
            Case { name: "a running program names the key", holder: true, says: &["the running process ", "still uses it", "Removed Telepy's login key from"], ..key_kept },
            Case { name: "what is running cannot be listed", no_ps: true, says: &["what is running here could not be listed"], ..kept_both },
            // 換過 SSH client 的機器，同一把金鑰還有另一種格式的檔案：說出來，不然「刪了就會是新通道」不成立。
            // A machine that changed its SSH client holds the key in the other format too: it is named, or "a join
            // then makes a new tunnel" would not hold.
            Case { name: "the key in another client's format is beside it", others: &[("telepy_tunnel_dropbear", "DROPBEAR-FORMAT\n")], says: &["Deleted the key", "Another key file of Telepy is still there: ", "telepy_tunnel_dropbear. A join would use it"], ..base },
            // 字之間是 tab：照樣讀得出路徑。/ Words set apart by tabs: the path is still read.
            Case { name: "an older script that writes tabs between its words", others: &[("telepy-tunnel-9.sh", "#!/bin/sh\nexec ssh\t-i\t/another/account/telepy_tunnel_ed25519\ttelepy@other.example\n")], says: &["Deleted the key"], ..base },
            Case { name: "the person's own key", key: "id_ed25519", says: &["Removed Telepy's login key from", "Telepy did not make it"], ..key_kept },
            Case { name: "an install with no record of the line", line: None, line_goes: false, says: &["has no record of which line it is (its comment is telepy-tunnel-7)", "Deleted the key"], ..base },
            Case { name: "a recorded line that is no key", line: Some("ssh-ed25519 AAAA\";system(\"touch\\040{ran}\");\" x"), line_goes: false, says: &["has no record of which line it is"], ..base },
            Case { name: "a file this account may not change", read_only: true, status: 1, line_goes: false, says: &["Could not change", "Remove this line yourself: ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7", "Deleted the key"], ..base },
            Case { name: "a write that stores only part of the file", read_only: true, sudo: SHORT_WRITES, status: 1, line_goes: false, says: &["could not be rewritten and is not what it was: its text from before is in ", "telepy-k7m2q9xd.authorized.old", "Deleted the key"], ..base },
            Case { name: "an option it does not know", args: &["--keys", "--now"], status: 64, says: &[], ..kept_both },
        ];
        // root 什麼檔都改得動，「改不動的檔」那幾列對它不成立。/ Root can change any file, so those rows do not hold for it.
        let root = std::process::Command::new("id").arg("-u").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0");
        let has_proc = std::path::Path::new("/proc/self/cmdline").exists();
        for sh in shells() {
            for c in &cases {
                if (c.read_only && root) || (c.no_ps && has_proc) {
                    continue;
                }
                let dir = tempfile::tempdir().unwrap();
                // 路徑解開符號連結（macOS 的 /var → /private/var），跟行程清單裡看到的一樣。/ The path with links
                // resolved (macOS's /var), as the process list shows it.
                let d = &dir.path().canonicalize().unwrap();
                let home = d.join("home");
                std::fs::create_dir_all(home.join(".ssh")).unwrap();
                let key = d.join(c.key);
                let fill = |t: &str| t.replace("{key}", &key.display().to_string()).replace("{d}", &d.display().to_string()).replace("{ran}", &d.join("ran").display().to_string());
                std::fs::write(&key, "private\n").unwrap();
                std::fs::write(d.join(format!("{}.pub", c.key)), "public\n").unwrap();
                let auth = d.join("authorized_keys");
                std::fs::write(&auth, KEYS_BEFORE).unwrap();
                let mode = if c.read_only { 0o440 } else { 0o640 };
                std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(mode)).unwrap();
                let inode = std::fs::metadata(&auth).unwrap().ino();
                for (name, text) in c.others {
                    let path = d.join(name);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, fill(text)).unwrap();
                }
                // crontab、sudo（與 ps）用替身：真的那幾個是這台機器的。/ Stand-ins for crontab, sudo (and ps): the real
                // ones are this machine's.
                let bin = d.join("bin");
                std::fs::create_dir(&bin).unwrap();
                // client 的替身：記下它拿到的參數、那時金鑰還在不在，印出 Telepy 的回答。/ The client's stand-in notes its
                // arguments and whether the key was still there, and prints Telepy's answer.
                let client = format!("#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\"; done > '{d}/client-args'\n[ ! -f '{k}' ] || : > '{d}/client-had-key'\nprintf '%s\\n' '{answer}'\n[ -n '{answer}' ]\n", d = d.display(), k = key.display(), answer = c.telepy);
                let mut stubs = vec![("crontab", format!("#!/bin/sh\n[ \"$1\" = -l ] || exit 1\ncat <<'CRON'\n{}\nCRON\n", fill(c.crontab))), ("sudo", c.sudo.to_string()), ("client", client)];
                if c.no_ps {
                    stubs.push(("ps", "#!/bin/sh\nexit 1\n".to_string()));
                }
                for (name, body) in stubs {
                    std::fs::write(bin.join(name), body).unwrap();
                    std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
                }
                let mut conf = format!("{}TUNNEL_ID=7\nSERVER=https://telepy.example\nKEY={}\nAUTHORIZED_KEYS={}\n", GOOD.replace("SERVICE=systemd", "SERVICE=loop").replace("CLIENT_BIN=/usr/bin/ssh", &format!("CLIENT_BIN={}/bin/client", d.display())), key.display(), auth.display());
                if let Some(line) = c.line {
                    conf.push_str(&format!("AUTHORIZED_KEYS_LINE={}\n", fill(line)));
                }
                let launcher = d.join("telepy-k7m2q9xd.sh");
                std::fs::write(&launcher, LAUNCHER).unwrap();
                std::fs::write(d.join("telepy-k7m2q9xd.install"), &conf).unwrap();
                // 金鑰的路徑是它的 `$0`；`; :` 讓 sh 留著，不被 sleep 取代。/ The key's path is its `$0`; the `; :` keeps
                // the sh there instead of it becoming the sleep.
                let mut holder = c.holder.then(|| std::process::Command::new("/bin/sh").arg("-c").arg("sleep 60; :").arg(&key).spawn().unwrap());
                if holder.is_some() {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                let o = std::process::Command::new(sh)
                    .arg(&launcher)
                    .arg("uninstall")
                    .args(c.args)
                    .env("HOME", &home)
                    .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
                    .env("GREP_OPTIONS", "-m1 --color=always")
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
                if let Some(h) = holder.as_mut() {
                    let _ = h.kill();
                    let _ = h.wait();
                }
                let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                let what = format!("{sh} / {}: {out}", c.name);
                assert_eq!(o.status.code(), Some(c.status), "{what}");
                assert_eq!(launcher.exists(), c.status == 64, "an option it does not know stops it before anything is removed: {what}");
                let backup = d.join("telepy-k7m2q9xd.authorized.old");
                if c.sudo == SHORT_WRITES {
                    // 檔案寫壞了也還原不回去：原本的內容留在備份裡，一個位元組都沒少。/ The file is broken and could not be
                    // put back: what it held is in the copy, to the byte.
                    assert_eq!(std::fs::read_to_string(&backup).unwrap(), KEYS_BEFORE, "{what}");
                } else {
                    assert_eq!(std::fs::read_to_string(&auth).unwrap(), if c.line_goes { KEYS_AFTER } else { KEYS_BEFORE }, "{what}");
                    assert!(!backup.exists(), "no copy is left when the file is whole: {what}");
                }
                let meta = std::fs::metadata(&auth).unwrap();
                assert!(meta.ino() == inode && meta.permissions().mode() & 0o777 == mode, "the file is rewritten in place, with its mode: {what}");
                assert_eq!(key.exists(), !c.key_goes, "{what}");
                assert_eq!(d.join(format!("{}.pub", c.key)).exists(), !c.key_goes, "the public half goes with the key: {what}");
                for say in c.says {
                    assert!(out.contains(say), "missing {say:?}: {what}");
                }
                assert!(!d.join("ran").exists(), "nothing in the settings is executed: {what}");
                // 跟 Telepy 說的那一次：登入、不開通道、只說那個字，而且是在金鑰還在的時候。/ The word to Telepy: a login
                // with no tunnel and only that word, said while the key was still there.
                if c.status != 64 {
                    let said = std::fs::read_to_string(d.join("client-args")).unwrap_or_default();
                    assert!(said.starts_with("[-T][-o][ConnectTimeout=15]") && said.ends_with("[telepy-k7m2q9xd@gw.example][telepy-leave]") && !said.contains("[-R]") && !said.contains("[-NT]"), "{said}: {what}");
                    assert!(d.join("client-had-key").exists(), "Telepy is told before the key goes: {what}");
                }
                let left: Vec<String> = std::fs::read_dir(d).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("telepy-k7m2q9xd") && *n != "telepy-k7m2q9xd.authorized.old" && c.status != 64).collect();
                assert!(left.is_empty(), "no working file is left behind: {left:?}: {what}");
            }
        }
    }

    /// 同一個帳號的兩條通道都用 dbclient 連同一個 gateway：認得它的那幾行 known_hosts 只有一份，只有先裝的那條記著。先裝的走了，還要用的那條接手記下，它走的時候才拿掉。
    /// 主人自己的行一個字都不變；另一條用不到的（別的 gateway、別的 client、別的 known_hosts），那幾行就照樣跟著走。
    /// Two tunnels of one account dial one gateway with dbclient: the known_hosts lines it is known by are there once, and only the one that joined first lists them. When
    /// that one goes, the other, which still needs them, lists them from then on, and they go with it. The owner's own lines don't change by a letter; and when the other
    /// one has no use for them (another gateway, another client, another known_hosts) they go as ever.
    #[test]
    fn a_host_key_line_two_tunnels_read_goes_with_the_last_of_them() {
        use std::os::unix::fs::PermissionsExt;
        const BEFORE: &str = "# my own\nnas.lan ssh-ed25519 AAAAC3NAS\ngw.example ssh-ed25519 AAAAC3GATEWAY\ngw.example ssh-rsa AAAAB3GATEWAY\ngw.example.org ssh-rsa AAAAB3OTHER\n";
        const MINE: &str = "# my own\nnas.lan ssh-ed25519 AAAAC3NAS\ngw.example.org ssh-rsa AAAAB3OTHER\n";
        const LINES: [&str; 2] = ["KNOWN_HOSTS_LINE=gw.example ssh-ed25519 AAAAC3GATEWAY\n", "KNOWN_HOSTS_LINE=gw.example ssh-rsa AAAAB3GATEWAY\n"];
        // 兩條各在哪裡：同一個資料夾；要走的那條在別處，而且是另一個帳號（root）來移除；或另一條在別處（`--ssh-dir`），從 crontab 或正在跑的迴圈看得出來。
        // Where the two are: in one folder; the one that goes elsewhere, and removed by another account (root); or the other one elsewhere (`--ssh-dir`), told by the crontab or by its running loop.
        #[derive(Clone, Copy, PartialEq)]
        enum Where {
            Together,
            GoesElsewhere,
            InTheCrontab,
            Running,
        }
        use Where::*;
        // 另一條的設定檔（`{kh}` = 那個 known_hosts）；接手的話，檔案後面多了什麼。
        // The other one's settings (`{kh}`: that known_hosts); what is added to the file when it takes over.
        struct Case {
            name: &'static str,
            other: &'static str,
            added: Option<String>,
            at: Where,
        }
        const DBCLIENT: &str = "FORMAT=1\nINSTALL_ID=xa6r6xpj\nCLIENT=dbclient\nCLIENT_BIN={bin}\nGATEWAY_USER=telepy\nGATEWAY_HOST=gw.example\nFORWARD=localhost:22\nSERVICE=loop\nDBCLIENT_KNOWN_HOSTS={kh}\n";
        let both = || Some(LINES.concat());
        let cases = [
            Case { name: "the same gateway with dbclient", other: DBCLIENT, added: both(), at: Together },
            Case { name: "in the folder of that known_hosts, which is not where whoever removes the first one lives", other: DBCLIENT, added: both(), at: GoesElsewhere },
            Case { name: "in a folder of its own that the crontab names", other: DBCLIENT, added: both(), at: InTheCrontab },
            Case { name: "in a folder of its own, running", other: DBCLIENT, added: both(), at: Running },
            Case { name: "settings of a join up to 2.40, no newline at the end", other: "INSTALL_ID=xa6r6xpj\nGATEWAY=telepy@gw.example:24242\nCLIENT=dbclient 2022.82\nDBCLIENT_KNOWN_HOSTS={kh}", added: Some(format!("\n{}", LINES.concat())), at: Together },
            Case { name: "one of the two lines is on its list already", other: "KNOWN_HOSTS_LINE=gw.example ssh-ed25519 AAAAC3GATEWAY\n{dbclient}", added: Some(LINES[1].into()), at: Together },
            Case { name: "a service of the person's own, which names no known_hosts", other: "CLIENT=dbclient\nGATEWAY_HOST=gw.example\n", added: Some(format!("DBCLIENT_KNOWN_HOSTS={{kh}}\n{}", LINES.concat())), at: Together },
            Case { name: "that known_hosts under another name", other: "CLIENT=dbclient\nGATEWAY_HOST=gw.example\nDBCLIENT_KNOWN_HOSTS={kh}.link\n", added: both(), at: Together },
            Case { name: "another gateway", other: "CLIENT=dbclient\nGATEWAY_HOST=gw.example.org\nDBCLIENT_KNOWN_HOSTS={kh}\n", added: None, at: Together },
            Case { name: "another gateway since its settings were changed", other: "GATEWAY_HOST=gw.example\n{dbclient}GATEWAY_HOST=gw.example.org\n", added: None, at: Together },
            Case { name: "another client, which has a known_hosts of its own", other: "CLIENT=openssh\nGATEWAY_HOST=gw.example\nDBCLIENT_KNOWN_HOSTS={kh}\n", added: None, at: Together },
            Case { name: "another account's known_hosts", other: "CLIENT=dbclient\nGATEWAY_HOST=gw.example\nDBCLIENT_KNOWN_HOSTS={kh}.pi\n", added: None, at: Together },
        ];
        for (sh, c) in shells().into_iter().flat_map(|sh| cases.iter().map(move |c| (sh, c))) {
            let dir = tempfile::tempdir().unwrap();
            let (ssh, bin) = (dir.path().join(".ssh"), dir.path().join("bin"));
            let own = if c.at == GoesElsewhere { dir.path().join("tunnel files") } else { ssh.clone() };
            let theirs_in = if matches!(c.at, InTheCrontab | Running) { dir.path().join("my tunnels/of box") } else { ssh.clone() };
            let home = if c.at == GoesElsewhere { dir.path().join("root") } else { dir.path().to_path_buf() };
            for d in [&ssh, &bin, &own, &theirs_in, &home] {
                std::fs::create_dir_all(d).unwrap();
            }
            let job = format!("@reboot /bin/sh '{}/telepy-xa6r6xpj.sh' run >/dev/null 2>&1", theirs_in.display());
            let crontab = if c.at == InTheCrontab { format!("#!/bin/sh\n[ \"$1\" != -l ] || echo \"{job}\"\n") } else { "#!/bin/sh\nexit 1\n".into() };
            for (name, body) in [("client", "#!/bin/sh\nexit 1\n"), ("crontab", crontab.as_str())] {
                std::fs::write(bin.join(name), body).unwrap();
                std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let kh = ssh.join("known_hosts");
            std::fs::write(&kh, BEFORE).unwrap();
            std::os::unix::fs::symlink("known_hosts", ssh.join("known_hosts.link")).unwrap();
            std::fs::write(ssh.join("known_hosts.pi"), BEFORE).unwrap();
            let fill = |text: &str| text.replace("{dbclient}", DBCLIENT).replace("{kh}", &kh.display().to_string()).replace("{bin}", &bin.join("client").display().to_string());
            let settings = |folder: &std::path::Path, id: &str, text: &str| {
                std::fs::write(folder.join(format!("telepy-{id}.sh")), LAUNCHER).unwrap();
                std::fs::write(folder.join(format!("telepy-{id}.install")), text).unwrap();
            };
            let other = fill(c.other);
            settings(&own, "k7m2q9xd", &fill(&format!("{}{}", DBCLIENT.replace("xa6r6xpj", "k7m2q9xd"), LINES.concat())));
            settings(&theirs_in, "xa6r6xpj", &other);
            let running = (c.at == Running).then(|| std::process::Command::new(sh).arg(theirs_in.join("telepy-xa6r6xpj.sh")).arg("run").env("HOME", dir.path()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
            let uninstall = |folder: &std::path::Path, id: &str| {
                let o = std::process::Command::new(sh)
                    .arg(folder.join(format!("telepy-{id}.sh")))
                    .args(["uninstall", "--keep-keys"])
                    .env("HOME", &home)
                    .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
                    .env("GREP_OPTIONS", "-m1 --color=always")
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
                let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                assert_eq!((o.status.code(), folder.join(format!("telepy-{id}.install")).exists()), (Some(0), false), "{sh} / {}: {out}", c.name);
                out
            };
            let what = format!("{sh} / {}", c.name);
            let out = uninstall(&own, "k7m2q9xd");
            let theirs = std::fs::read_to_string(theirs_in.join("telepy-xa6r6xpj.install")).unwrap();
            assert_eq!(theirs, format!("{other}{}", fill(c.added.as_deref().unwrap_or_default())), "{what}");
            assert_eq!(std::fs::read_to_string(&kh).unwrap(), if c.added.is_some() { BEFORE } else { MINE }, "{what}");
            assert_eq!(out.contains("Kept the gateway's host key in") && out.contains("telepy-xa6r6xpj.install still uses it"), c.added.is_some(), "{what}: {out}");
            // 舊格式的那份沒有這支啟動腳本可跑。/ Settings of the older form have no such launcher to run.
            if c.added.is_some() && theirs.contains("FORMAT=1\n") {
                uninstall(&theirs_in, "xa6r6xpj");
                assert_eq!(std::fs::read_to_string(&kh).unwrap(), MINE, "{what}: they go with the last one");
            }
            if let Some(mut loop_) = running {
                let _ = (loop_.kill(), loop_.wait());
            }
            let left: Vec<String> = std::fs::read_dir(&ssh).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("known_hosts.telepy")).collect();
            assert!(left.is_empty(), "{what}: working files left behind: {left:?}");
        }
    }

    /// known_hosts 寫不進去（唯讀，或磁碟滿了）：主人的檔案一個字都不少，並且說出來。
    /// A known_hosts that can't be written (read-only, or a full disk): nothing of the owner's file is lost, and it is said.
    #[test]
    fn a_known_hosts_that_cannot_be_written_stays_whole() {
        use std::os::unix::fs::PermissionsExt;
        const LINE: &str = "gw.example ssh-ed25519 AAAAC3GATEWAY\n";
        const NAS: &str = "nas.lan ssh-ed25519 AAAAC3NAS\n";
        let both = format!("{NAS}{LINE}");
        // 原本的檔案、檔案的權限、在 `forget_pins` 之前先做的事，之後的檔案與 `PINS`；最後：有沒有留下一份原本的。那些事：新內容（`printf '%s'`）只寫得進一部分；檔案一清空就什麼都寫不進去了（`ulimit -f 0`，跟磁碟滿了一樣）；
        // 有人在算新內容的時候加了一行。
        // The file, its mode, what is done before `forget_pins`, and the file and `PINS` afterwards; last, whether a copy of what it was is kept. What is done: only part of the new text (`printf '%s'`) gets in; once the
        // file was emptied nothing gets in any more (`ulimit -f 0`, as with a full disk); somebody adds a line while the new text is being made.
        const SHORT: &str = r#"printf() { case "$1" in '%s') command printf '%.9s' "$2" ;; *) command printf "$@" ;; esac; }"#;
        const FULL: &str = r#"trap '' XFSZ; cat() { [ -s "$PINS_AT" ] || ulimit -S -f 0; command cat "$@"; }"#;
        const ADDED: &str = r#"awk() { command awk "$@"; [ -z "$FP_GO" ] || echo 'new.lan ssh-rsa AAAAB3NEW' >> "$PINS_AT"; }"#;
        let cases: [(&str, String, u32, &str, String, &str, bool); 8] = [
            ("it works", both.clone(), 0o600, "", NAS.into(), "gone", false),
            ("nothing else is in it", LINE.into(), 0o600, "", String::new(), "gone", false),
            ("the owner has the same line a second time", format!("{both}{LINE}"), 0o600, "", both.clone(), "gone", false),
            ("the lines are gone already", NAS.into(), 0o600, "", NAS.into(), "", false),
            ("it may not be written", both.clone(), 0o400, "", both.clone(), "failed", false),
            ("only part of it gets in", both.clone(), 0o600, SHORT, both.clone(), "failed", false),
            ("nothing gets in any more", both.clone(), 0o600, FULL, String::new(), "failed", true),
            ("somebody adds a host meanwhile", both.clone(), 0o600, ADDED, format!("{both}new.lan ssh-rsa AAAAB3NEW\n"), "failed", false),
        ];
        for (sh, (name, text, mode, first, after, pins, kept)) in shells().into_iter().flat_map(|sh| cases.iter().map(move |c| (sh, c))) {
            let what = format!("{sh} / {name}");
            let dir = tempfile::tempdir().unwrap();
            let (kh, settings) = (dir.path().join("known_hosts"), dir.path().join("telepy-k7m2q9xd.install"));
            std::fs::write(&kh, text).unwrap();
            std::fs::set_permissions(&kh, std::fs::Permissions::from_mode(*mode)).unwrap();
            if *mode == 0o400 && std::fs::OpenOptions::new().append(true).open(&kh).is_ok() {
                // root 什麼都寫得進去。/ Root can write anything.
                continue;
            }
            std::fs::write(&settings, format!("DBCLIENT_KNOWN_HOSTS={}\nKNOWN_HOSTS_LINE={LINE}", kh.display())).unwrap();
            let script = format!("{}\n{first}\nforget_pins \"$1\" ''\necho \"$PINS|$PINS_OLD\"\n", forget_pins());
            let o = std::process::Command::new(sh).args(["-c", &script, "sh"]).arg(&settings).env("HOME", dir.path()).stdin(std::process::Stdio::null()).output().unwrap();
            let out = String::from_utf8_lossy(&o.stdout);
            let (did, copy) = out.trim_end().split_once('|').unwrap_or_else(|| panic!("{what}: {out}{}", String::from_utf8_lossy(&o.stderr)));
            assert_eq!((std::fs::read_to_string(&kh).unwrap().as_str(), did), (after.as_str(), *pins), "{what}");
            assert_eq!(if copy.is_empty() { None } else { Some(std::fs::read_to_string(copy).unwrap()) }, kept.then(|| text.clone()), "{what}: the copy of what it was");
            let files = std::fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(files, if *kept { 3 } else { 2 }, "{what}: working files left behind");
        }
    }

    /// 拿不掉的時候，移除的人要知道是哪個檔案。/ When they can't be taken out, whoever uninstalls is told which file it is.
    #[test]
    fn an_uninstall_says_which_known_hosts_it_could_not_change() {
        use std::os::unix::fs::PermissionsExt;
        for sh in shells() {
            let dir = tempfile::tempdir().unwrap();
            let kh = dir.path().join("known_hosts");
            std::fs::write(&kh, "gw.example ssh-ed25519 AAAAC3GATEWAY\n").unwrap();
            std::fs::set_permissions(&kh, std::fs::Permissions::from_mode(0o400)).unwrap();
            if std::fs::OpenOptions::new().append(true).open(&kh).is_ok() {
                // root 什麼都寫得進去。/ Root can write anything.
                return;
            }
            std::fs::write(dir.path().join("telepy-k7m2q9xd.sh"), LAUNCHER).unwrap();
            let text = format!("FORMAT=1\nINSTALL_ID=k7m2q9xd\nCLIENT=dbclient\nCLIENT_BIN=/usr/bin/false\nGATEWAY_USER=telepy\nGATEWAY_HOST=gw.example\nFORWARD=localhost:22\nSERVICE=loop\nDBCLIENT_KNOWN_HOSTS={}\nKNOWN_HOSTS_LINE=gw.example ssh-ed25519 AAAAC3GATEWAY\n", kh.display());
            std::fs::write(dir.path().join("telepy-k7m2q9xd.install"), text).unwrap();
            let o = std::process::Command::new(sh).arg(dir.path().join("telepy-k7m2q9xd.sh")).args(["uninstall", "--keep-keys"]).env("HOME", dir.path()).stdin(std::process::Stdio::null()).output().unwrap();
            let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            assert_eq!(o.status.code(), Some(1), "{sh}: {out}");
            assert!(out.contains(&format!("Could not take the gateway's host key out of {}.\n", kh.display())), "{sh}: {out}");
        }
    }

    /// 在終端機前會一樣一樣問，預設是不動；輸入結束（Ctrl+D）等於沒答應。
    /// At a terminal each of the two is asked about, and the default is to keep; the end of the input is a no.
    #[test]
    fn the_uninstall_asks_at_a_terminal_and_a_bare_enter_keeps() {
        use std::io::{Read, Write};
        for (typed, line_goes, key_goes) in [("y\nn\n", true, false), ("\nyes\n", false, true), ("n\n\u{4}", false, false)] {
            let dir = tempfile::tempdir().unwrap();
            let d = dir.path();
            std::fs::create_dir_all(d.join("home/.ssh")).unwrap();
            let key = d.join("telepy_tunnel_ed25519");
            std::fs::write(&key, "private\n").unwrap();
            let auth = d.join("authorized_keys");
            std::fs::write(&auth, "ssh-rsa AAAAB3MINE me@laptop\nssh-ed25519 AAAAC3TELEPY telepy-tunnel-7\n").unwrap();
            let bin = d.join("bin");
            std::fs::create_dir(&bin).unwrap();
            std::fs::write(bin.join("crontab"), "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(bin.join("crontab"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            let launcher = d.join("telepy-k7m2q9xd.sh");
            std::fs::write(&launcher, LAUNCHER).unwrap();
            std::fs::write(bin.join("client"), "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(bin.join("client"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            let conf = format!("{}KEY={}\nAUTHORIZED_KEYS={}\nAUTHORIZED_KEYS_LINE=ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7\n", GOOD.replace("SERVICE=systemd", "SERVICE=loop").replace("CLIENT_BIN=/usr/bin/ssh", &format!("CLIENT_BIN={}/bin/client", d.display())), key.display(), auth.display());
            std::fs::write(d.join("telepy-k7m2q9xd.install"), conf).unwrap();
            let pty = nix::pty::openpty(None, None).unwrap();
            let slave: std::fs::File = pty.slave.into();
            let mut master: std::fs::File = pty.master.into();
            let mut child = std::process::Command::new("/bin/sh")
                .arg(&launcher)
                .arg("uninstall")
                .env("HOME", d.join("home"))
                .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
                .stdin(slave.try_clone().unwrap())
                .stdout(slave.try_clone().unwrap())
                .stderr(slave)
                .spawn()
                .unwrap();
            master.write_all(typed.as_bytes()).unwrap();
            // 子行程結束、slave 都關了之後，master 讀到結尾（Linux 上是 EIO）。/ Once the child has ended and every
            // slave is closed, the master reads its end (EIO on Linux).
            let mut reader = master.try_clone().unwrap();
            let seen = std::thread::spawn(move || {
                let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    all.extend_from_slice(buf.get(..n).unwrap_or_default());
                }
                String::from_utf8_lossy(&all).into_owned()
            });
            let status = child.wait().unwrap();
            drop(master);
            let out = seen.join().unwrap();
            assert!(status.success(), "{typed:?}: {out}");
            assert!(out.contains("with it this Telepy server can log in to this account. Remove it? [y/N]") && out.contains("Delete it? [y/N]"), "{typed:?}: both are asked about: {out}");
            assert_eq!(!std::fs::read_to_string(&auth).unwrap().contains("AAAAC3TELEPY"), line_goes, "{typed:?}: {out}");
            assert_eq!(!key.exists(), key_goes, "{typed:?}: {out}");
        }
    }

    /// 一個安裝代號只有一個服務。同一個安裝在裝置上重跑、卻換了服務管理方式（迴圈換成 unit、unit 換回迴圈、這次有
    /// sudo 上次沒有）：新的先啟動，裝置上同代號的其他服務再用同一份「怎麼停」收掉；不靠任何紀錄，所以上一次失敗、
    /// 這次重跑也收得到。收不掉的不擋新服務，但會講出來。
    /// An install id has one service. A re-run of the same install on the device that picks another service manager:
    /// the new one is started first, then every other service of that id found on the device goes, by the one place
    /// that knows how each kind is stopped. Nothing is remembered, so a run after a failed one still finds it. What
    /// cannot be removed does not stop the new service, and is said.
    #[test]
    fn a_rerun_that_changes_the_service_manager_retires_the_one_before() {
        use std::os::unix::fs::PermissionsExt;
        let exec = |path: &std::path::Path, body: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        // 已經結束但還沒被回收的行程不算活著。/ A process that ended but was not reaped yet does not count as alive.
        let alive = |pid: &str| {
            !pid.is_empty() && std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().is_ok_and(|o| {
                let st = String::from_utf8_lossy(&o.stdout);
                !st.trim().is_empty() && !st.trim().starts_with('Z')
            })
        };
        for sh in shells() {
            let dir = tempfile::tempdir().unwrap();
            let d = dir.path().canonicalize().unwrap();
            let bin = d.join("bin");
            let pid_file = d.join(".ssh/telepy-k7m2q9xd.pid");
            // 替身：systemctl 記下被怎麼叫、當時迴圈還在不在（順序的證據），而且 is-active 永遠說沒在跑——舊的還佔著
            // 通道時 gateway 不讓新的轉發，systemd 正在重試，就是這樣；crontab 存在一個檔裡；client 只是睡著。
            // Stand-ins: systemctl records each call and whether the loop was alive then (the evidence of the order), and
            // is-active always says not running — what systemd reports while the old one holds the tunnel and the
            // gateway refuses the new forward; crontab keeps its lines in a file; the client just sleeps.
            exec(
                &bin.join("systemctl"),
                &format!(
                    "#!/bin/sh\nL=gone; P=$(cat {pid} 2>/dev/null); if [ -n \"$P\" ] && kill -0 \"$P\" 2>/dev/null; then L=alive; fi\necho \"$* loop=$L\" >> {d}/systemctl.log\ncase \"$1 $2\" in *is-active*) exit 3 ;; esac\nexit 0\n",
                    pid = pid_file.display(),
                    d = d.display()
                ),
            );
            exec(&bin.join("crontab"), &format!("#!/bin/sh\nF={}/crontab.txt\ncase \"$1\" in -l) cat \"$F\" 2>/dev/null ;; -) cat > \"$F\" ;; esac\n", d.display()));
            exec(&bin.join("client"), "#!/bin/sh\nexec sleep 300\n");
            let script = d.join("run.sh");
            std::fs::write(
                &script,
                format!(
                    "PATH={bin}:$PATH\nTI_ID=k7m2q9xd; TI_DIR={d}/.ssh; TI_USER=$(id -un); TI_HOME={d}; TI_SUDO=''; TI_SERVICE=$1; TI_RETIRE_OTHERS=${{RETIRE:-1}}\nmkdir -p \"$TI_DIR\"\n{lib}\nti_begin && ti_set CLIENT openssh && ti_set CLIENT_BIN {bin}/client && ti_set GATEWAY_USER telepy && ti_set GATEWAY_HOST gw.example && ti_set GATEWAY_PORT 24242 && ti_set FORWARD localhost:22 || exit 3\nif ti_install; then echo \"ok replaced=[$TI_REPLACED] left=[$TI_LEFT]\"; else echo \"failed: $TI_ERROR\"; fi\n",
                    bin = bin.display(),
                    d = d.display(),
                    lib = install_lib()
                ),
            )
            .unwrap();
            let run = |service: &str| {
                let o = std::process::Command::new(sh).arg(&script).arg(service).stdin(std::process::Stdio::null()).output().unwrap();
                String::from_utf8_lossy(&o.stdout).trim().to_string() + &String::from_utf8_lossy(&o.stderr)
            };
            let unit = d.join(".config/systemd/user/telepy-k7m2q9xd.service");
            let pid = || std::fs::read_to_string(&pid_file).map(|t| t.trim().to_string()).unwrap_or_default();
            let cron = || std::fs::read_to_string(d.join("crontab.txt")).unwrap_or_default();
            let calls = || std::fs::read_to_string(d.join("systemctl.log")).unwrap_or_default();

            // 1. 迴圈；同一種再跑一次不算換。/ A loop; the same kind again is no change.
            assert_eq!(run("loop"), "ok replaced=[] left=[]", "{sh}");
            assert_eq!(run("loop"), "ok replaced=[] left=[]", "{sh}");
            let loop_pid = pid();
            assert!(alive(&loop_pid) && cron().contains("telepy-k7m2q9xd.sh"), "{sh}: the loop runs and has its @reboot line: {loop_pid:?} {}", cron());

            // 2. 換成 systemd --user：unit 先啟動（那時迴圈還在），迴圈、pid 檔、@reboot 那一行才走。
            // Now systemd --user: the unit is started first (the loop still alive then), and only then do the loop, its
            // pid file and its @reboot line go.
            assert_eq!(run("systemd-user"), "ok replaced=[loop] left=[]", "{sh}");
            assert!(calls().contains("--user restart telepy-k7m2q9xd.service loop=alive"), "{sh}: the new one first: {}", calls());
            assert!(!alive(&loop_pid) && !pid_file.exists() && !cron().contains("telepy-k7m2q9xd.sh"), "{sh}: the loop was left: {}", cron());
            assert!(unit.exists() && !calls().contains("disable"), "{sh}: {}", calls());

            // 新的沒跑起來（這裡是 setsid 什麼都沒做）：舊的 unit 一點都不動。
            // The new one did not start (here setsid does nothing): the unit before is not touched at all.
            exec(&bin.join("setsid"), "#!/bin/sh\nexit 0\n");
            let before = calls();
            let out = run("loop");
            assert!(out.starts_with("ok replaced=[] left=[]") && unit.exists() && calls() == before, "{sh}: {out} {}", calls());
            std::fs::remove_file(bin.join("setsid")).unwrap();
            // 不要求的呼叫者（Telepy 送來的改名 / 切換）也不動。/ Nor does a caller that does not ask (a rename / switch from Telepy).
            let o = std::process::Command::new(sh).arg(&script).arg("loop").env("RETIRE", "0").stdin(std::process::Stdio::null()).output().unwrap();
            assert!(String::from_utf8_lossy(&o.stdout).starts_with("ok replaced=[] left=[]") && unit.exists() && calls() == before, "{sh}: {o:?}");
            let _ = std::process::Command::new("kill").arg(pid()).status();
            std::thread::sleep(std::time::Duration::from_millis(500));

            // 3. 換回迴圈：迴圈先起來，unit 才用它那一種的方式停掉、檔案拿走。
            // Back to a loop: the loop starts first, then the unit is stopped the way its kind is and its file goes.
            assert_eq!(run("loop"), "ok replaced=[systemd-user] left=[]", "{sh}");
            assert!(calls().contains("--user disable --now telepy-k7m2q9xd.service loop=alive") && !unit.exists() && alive(&pid()), "{sh}: {}", calls());

            // 4. 收不掉的（服務檔在這個帳號刪不了的地方，也沒有 sudo）：新的照樣裝好，剩下的講出來；不靠紀錄，所以
            //    之後能刪了再跑一次就收掉。
            // One that cannot be removed (its file is where this account cannot delete, and there is no sudo): the new
            // one is installed all the same and what is left is said; nothing is remembered, so a later run that may
            // delete it retires it.
            std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
            std::fs::write(&unit, "[Service]\n").unwrap();
            let lock = |mode: u32| std::fs::set_permissions(unit.parent().unwrap(), std::fs::Permissions::from_mode(mode)).unwrap();
            lock(0o555);
            let removable = std::fs::remove_file(&unit).is_ok(); // root（容器裡的 CI）什麼都刪得掉。/ root deletes anything.
            if removable {
                std::fs::write(&unit, "[Service]\n").unwrap_or(());
            }
            let out = run("loop");
            lock(0o755);
            if !removable {
                assert_eq!(out, format!("ok replaced=[] left=[systemd-user ({})]", unit.display()), "{sh}");
                assert!(unit.exists() && alive(&pid()), "{sh}");
                assert_eq!(run("loop"), "ok replaced=[systemd-user] left=[]", "{sh}: found again and retired once it may be removed");
            }
            assert!(!unit.exists() || removable, "{sh}");

            // 收尾：停掉迴圈。/ Clean up: stop the loop.
            let last = pid();
            let _ = std::process::Command::new("kill").arg(&last).status();
            for _ in 0..50 {
                if !alive(&last) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}
