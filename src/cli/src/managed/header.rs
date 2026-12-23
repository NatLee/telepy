//! 檔頭：這個檔是誰的、裝了什麼、摘要；檔名與標記；寫出與讀回整個檔，以及 `doctor` 比對的差距。
//! The header: whose file it is, what it holds, its digest; the file name and tag; writing and reading the
//! whole file, and the drift `doctor` compares.

use sha2::{Digest, Sha256};

/// 檔頭格式的版本：讀到別的版本（新版 telepy 寫的）就不碰。/ The header format; another version (a newer telepy's) is left alone.
pub const FORMAT: &str = "v1";

const MARK: &str = "# telepy-managed ";
const DIGEST: &str = "# digest sha256:";

/// 一條通道裝哪些帳號：全部（之後多了帳號也裝），或固定這幾個（`telepy config install nas@root`）。
/// Which accounts of a tunnel: all (a later one is added too) or exactly these (`telepy config install nas@root`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accounts {
    All,
    Ids(Vec<i64>),
}

impl Accounts {
    fn text(&self) -> String {
        match self {
            Accounts::All => "all".into(),
            Accounts::Ids(ids) => ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","),
        }
    }

    fn parse(s: &str) -> Option<Accounts> {
        if s == "all" {
            return Some(Accounts::All);
        }
        let ids: Option<Vec<i64>> = s.split(',').map(|p| p.parse::<i64>().ok()).collect();
        ids.filter(|v| !v.is_empty()).map(Accounts::Ids)
    }

    /// `/tunnels/server/config/{id}` 要加的查詢字串（全部 = 不加；空的清單絕不送：伺服器把空的當成全部）。
    /// The query for `/tunnels/server/config/{id}` (all = none; an empty list is never sent: the server reads it as all).
    pub fn query(&self) -> String {
        match self {
            Accounts::Ids(ids) if !ids.is_empty() => format!("?username_ids={}", self.text()),
            _ => String::new(),
        }
    }
}

/// 檔頭的一條通道：id 是身分（不會重複使用），名稱只給人看、給 `remove` 用。/ One tunnel in the header: the id is
/// its identity (never reused); the name is for people and for `remove`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub name: String,
    pub accounts: Accounts,
}

/// 檔頭。`all` = 範圍是「每條我能用的通道」（`tunnels` 記著上次裝了哪些，`doctor` 用它比對；`excluded` 是
/// `remove` 拿掉的）；不是 `all` = 範圍就是 `tunnels`。
/// The header. `all` = the scope is "every tunnel I can use" (`tunnels` records what the last run put in, for
/// `doctor`; `excluded` is what `remove` took out); otherwise the scope is exactly `tunnels`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub server: String,
    /// 伺服器自己的別名 S（裝置的 `HostKeyAlias S-device-<id>` 靠它認）；伺服器沒給就是空的。/ The server's own alias S
    /// (devices are told by `HostKeyAlias S-device-<id>`); empty when the server didn't give one.
    pub alias: String,
    /// 伺服器的 SSH 端點（伺服器區塊的 HostName、Port）：這次沒問伺服器時，舊區塊靠它證明是誰的。/ The server's SSH
    /// endpoint (the server block's HostName, Port): what proves older blocks' owner when the server isn't asked.
    pub endpoint: Option<(String, String)>,
    pub user_id: i64,
    pub username: String,
    pub via: String,
    pub all: bool,
    pub tunnels: Vec<Entry>,
    pub excluded: Vec<(i64, String)>,
}

impl Header {
    pub fn new(server: &str, user_id: i64, username: &str, via: &str) -> Header {
        Header { server: server.to_string(), alias: String::new(), endpoint: None, user_id, username: username.to_string(), via: via.to_string(), all: false, tunnels: Vec::new(), excluded: Vec::new() }
    }

    /// 這條通道在檔頭裡記的帳號（沒記 = 全部）。/ The accounts the header records for a tunnel (none = all).
    pub fn accounts_of(&self, id: i64) -> Accounts {
        self.tunnels.iter().find(|e| e.id == id).map(|e| e.accounts.clone()).unwrap_or(Accounts::All)
    }
}

/// 讀進來的檔。`intact` = 摘要對得上（沒人改過）。/ A file read back; `intact` = the digest matches (nobody edited it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub header: Header,
    pub body: String,
    pub intact: bool,
}

/// 讀不懂的檔：不是這種檔、新版 telepy 寫的、或檔頭壞了。三種都不碰。/ A file this can't take: not one of these,
/// written by a newer telepy, or a broken header. None of them is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    NotManaged,
    Newer(String),
    Broken(&'static str),
}

/// 放進檔頭的字：控制字元（換行、tab）換成空白，頭尾的空白拿掉；中間的空白照舊（舊的通道名稱可以有兩個空白，
/// `remove` 要比得到）。/ Text for the header: control characters (line breaks, tabs) become spaces and the ends are
/// trimmed; spaces inside stay (an old tunnel name may hold two, and `remove` must still match it).
pub fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 伺服器 + 人的短標記（檔名與伺服器區塊的別名用）。/ A short tag for the server and person (file name, server alias).
pub fn tag(server: &str, user_id: i64) -> String {
    hex(&Sha256::digest(format!("{server}\n{user_id}").as_bytes())).chars().take(8).collect()
}

/// 檔名：`<主機>-<標記>.conf`。主機只是讓人認得出來；標記分開同一台的不同人、不同 port。
/// The file name: `<host>-<tag>.conf`. The host is there to be recognised; the tag tells people and ports apart.
pub fn file_name(server: &str, user_id: i64) -> String {
    let rest = server.split_once("://").map_or(server, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let cleaned: String = host.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect();
    let cleaned = cleaned.trim_matches(['-', '.']);
    let host = if cleaned.is_empty() { "telepy" } else { cleaned };
    format!("{host}-{}.conf", tag(server, user_id))
}

/// 別的檔已經有同名的伺服器區塊時（`telepy.conf` 裡網頁或舊版裝的、別人的檔），這個檔的伺服器區塊用這個別名：
/// 伺服器的別名加上標記——同名會被 ssh 一個選項一個選項合起來。/ The server block's alias in this file when another
/// file already has a server block of that name (the web's or an older version's in `telepy.conf`, another
/// person's file): the server's alias plus the tag, as ssh would merge same-name blocks option by option.
pub fn gateway_alias(server_alias: &str, server: &str, user_id: i64) -> String {
    format!("{server_alias}-{}", tag(server, user_id))
}

fn digest_of(text: &str) -> String {
    hex(&Sha256::digest(text.replace("\r\n", "\n").as_bytes()))
}

/// 拿掉摘要那一行（只看檔頭裡的）。/ The text without its digest line (looked for in the header only).
pub(super) fn without_digest(text: &str) -> (String, Option<String>) {
    let mut out = String::new();
    let mut found = None;
    let mut in_header = true;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if in_header && bare.is_empty() {
            in_header = false;
        }
        if in_header && found.is_none() {
            if let Some(d) = bare.strip_prefix(DIGEST) {
                found = Some(d.to_string());
                continue;
            }
        }
        out.push_str(line);
    }
    (out, found)
}

/// 在格式那一行後面加上摘要。/ Put the digest after the format line.
fn seal(unsealed: &str) -> String {
    let d = digest_of(unsealed);
    let mut out = String::new();
    let mut done = false;
    for line in unsealed.split_inclusive('\n') {
        out.push_str(line);
        if !done && line.starts_with(MARK) {
            out.push_str(&format!("{DIGEST}{d}\n"));
            done = true;
        }
    }
    out
}

/// 內容改過之後（`uninstall` 拿掉 `telepy _carrier` 那一跳）重算摘要。/ Recompute the digest after a change of ours
/// (`uninstall` dropping the `telepy _carrier` hop).
pub fn reseal(text: &str) -> String {
    seal(&without_digest(text).0)
}

/// 整個檔：檔頭（說明、格式、身分、範圍、摘要）、空一行、區塊。/ The whole file: header (a note, the format, whose,
/// the scope, the digest), a blank line, the blocks.
pub fn render(h: &Header, body: &str) -> String {
    let mut head = String::new();
    head.push_str(&format!("# Telepy's ssh hosts for {} on {}.\n", one_line(&h.username), one_line(&h.server)));
    head.push_str("# Written by `telepy config install`, kept current by `telepy config update`. Don't edit it:\n");
    head.push_str("# an edited file is left as it is. Your own settings go in ~/.ssh/config.\n");
    head.push_str(&format!("{MARK}{FORMAT}\n"));
    head.push_str(&format!("# server {}\n", one_line(&h.server)));
    head.push_str(&format!("# user {} {}\n", h.user_id, one_line(&h.username)));
    head.push_str(&format!("# alias {}\n", one_line(&h.alias)));
    if let Some((host, port)) = &h.endpoint {
        head.push_str(&format!("# endpoint {} {}\n", one_line(host), one_line(port)));
    }
    head.push_str(&format!("# via {}\n", one_line(&h.via)));
    head.push_str(&format!("# scope {}\n", if h.all { "all" } else { "tunnels" }));
    for e in &h.tunnels {
        head.push_str(&format!("# tunnel {} {} {}\n", e.id, e.accounts.text(), one_line(&e.name)));
    }
    for (id, name) in &h.excluded {
        head.push_str(&format!("# exclude {id} {}\n", one_line(name)));
    }
    seal(&format!("{head}\n{body}"))
}

/// 讀一個檔。/ Read a file back.
pub fn parse(text: &str) -> Result<Parsed, Unreadable> {
    let mut head: Vec<&str> = Vec::new();
    let mut body = String::new();
    let mut in_header = true;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if in_header {
            if bare.is_empty() {
                in_header = false;
            } else {
                head.push(bare);
            }
            continue;
        }
        body.push_str(line);
    }
    let Some(format) = head.iter().find_map(|l| l.strip_prefix(MARK)) else { return Err(Unreadable::NotManaged) };
    if format.trim() != FORMAT {
        return Err(Unreadable::Newer(format.trim().to_string()));
    }
    let field = |key: &str| head.iter().find_map(|l| l.strip_prefix("# ").and_then(|r| r.strip_prefix(key)).and_then(|r| r.strip_prefix(' ')));
    let server = field("server").ok_or(Unreadable::Broken(ts!("no server line")))?.to_string();
    let user = field("user").ok_or(Unreadable::Broken(ts!("no user line")))?;
    let (uid, uname) = user.split_once(' ').unwrap_or((user, ""));
    let user_id = uid.parse::<i64>().map_err(|_| Unreadable::Broken(ts!("the user line has no id")))?;
    let via = field("via").ok_or(Unreadable::Broken(ts!("no via line")))?.to_string();
    let alias = field("alias").unwrap_or_default().to_string();
    let endpoint = field("endpoint").and_then(|e| e.split_once(' ')).map(|(h, p)| (h.to_string(), p.to_string()));
    let all = match field("scope") {
        Some("all") => true,
        Some("tunnels") => false,
        _ => return Err(Unreadable::Broken(ts!("no scope line"))),
    };
    let mut tunnels = Vec::new();
    let mut excluded = Vec::new();
    for l in &head {
        if let Some(rest) = l.strip_prefix("# tunnel ") {
            let mut w = rest.splitn(3, ' ');
            let id = w.next().and_then(|s| s.parse::<i64>().ok()).ok_or(Unreadable::Broken(ts!("a tunnel line has no id")))?;
            let accounts = w.next().and_then(Accounts::parse).ok_or(Unreadable::Broken(ts!("a tunnel line has no accounts")))?;
            tunnels.push(Entry { id, name: w.next().unwrap_or_default().to_string(), accounts });
        } else if let Some(rest) = l.strip_prefix("# exclude ") {
            let (id, name) = rest.split_once(' ').unwrap_or((rest, ""));
            excluded.push((id.parse::<i64>().map_err(|_| Unreadable::Broken(ts!("an exclude line has no id")))?, name.to_string()));
        }
    }
    let (plain, digest) = without_digest(text);
    let intact = digest.is_some_and(|d| d == digest_of(&plain));
    Ok(Parsed { header: Header { server, alias, endpoint, user_id, username: uname.to_string(), via, all, tunnels, excluded }, body, intact })
}

/// 檔頭記的通道跟 Telepy 現在的清單差多少（`doctor` 用：只比清單，不比每個區塊的內容——那要問每條通道）。
/// How far the header's tunnels are from Telepy's list now (for `doctor`: the list only, not each block's content,
/// which would need a request per tunnel).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Drift {
    pub added: Vec<String>,
    pub gone: Vec<String>,
    pub renamed: Vec<(String, String)>,
}

impl Drift {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.gone.is_empty() && self.renamed.is_empty()
    }
}

pub fn drift(h: &Header, visible: &[(i64, String)]) -> Drift {
    let mut d = Drift::default();
    for e in &h.tunnels {
        match visible.iter().find(|(id, _)| *id == e.id) {
            None => d.gone.push(e.name.clone()),
            Some((_, name)) if one_line(name) != one_line(&e.name) => d.renamed.push((e.name.clone(), name.clone())),
            Some(_) => {}
        }
    }
    if h.all {
        for (id, name) in visible {
            if !h.tunnels.iter().any(|e| e.id == *id) && !h.excluded.iter().any(|(x, _)| x == id) {
                d.added.push(name.clone());
            }
        }
    }
    d
}
