//! `telepy config install / update / remove` 的檔：每個（伺服器、登入的人）一個 `~/.ssh/telepy.d/<主機>-<標記>.conf`，
//! 整個檔由 CLI 產生，`~/.ssh/config` 最上面用 `Include telepy.d/*.conf` 引進來。更新就是整份重新產生再換上，
//! 所以刪掉的通道、改名、互換名稱都不用一塊一塊判斷。
//!
//! 檔頭記著這個檔是誰的、裝了什麼（伺服器、user id、範圍、每條通道的帳號、`--via`、格式版本）和整份的摘要：
//! 摘要對不上 = 有人改過，CLI 就不再自動覆寫。區塊本身照舊包在 `# >>> telepy <別名> >>>` 標記裡，所以
//! `uninstall`、`doctor` 讀它跟讀 `telepy.conf` 一樣。
//!
//! 兩件量過的事決定了寫法：ssh 對同名的 `Host` 是每個選項各取第一個讀到的值、再合起來（不是整塊誰先誰贏），所以
//! 別的檔已經有同名的伺服器區塊時，這個檔的伺服器區塊加上標記換個別名，裝置別名在別的檔已經有了就不寫；ssh 自己記下的裝置金鑰（`accept-new`）不在
//! 伺服器的回應裡，所以 known_hosts 不整份重寫（照舊 `sshcfg::merge_known_hosts`）。
//!
//! The file of `telepy config install / update / remove`: one `~/.ssh/telepy.d/<host>-<tag>.conf` per (server,
//! signed-in person), generated whole by the CLI and included at the top of `~/.ssh/config` with `Include
//! telepy.d/*.conf`. An update regenerates it and puts it in place, so deleted tunnels, renames and swapped names need
//! no block-by-block judgement.
//!
//! The header says whose file it is and what it holds (server, user id, scope, each tunnel's accounts, `--via`, the
//! format version) and a digest of the whole: a digest that doesn't match = someone edited it, and the CLI no longer
//! overwrites it by itself. The blocks keep the `# >>> telepy <alias> >>>` markers, so `uninstall` and `doctor` read
//! the file as they read `telepy.conf`.
//!
//! Two measured facts shape it: ssh merges same-name `Host` blocks option by option (the first value read for each
//! option wins; it is not one whole block or the other), so this file's server block takes a tagged alias when
//! another file already has a server block of that name, and a device alias another file has is not written; and the device keys ssh learns itself (`accept-new`) are not
//! in the server's answer, so known_hosts is never rewritten whole (`sshcfg::merge_known_hosts` as before).

use sha2::{Digest, Sha256};

use crate::sshcfg::{self, Stanza};

/// `~/.ssh` 底下放這些檔的資料夾。/ The folder under `~/.ssh` holding these files.
pub const DIR: &str = "telepy.d";

/// 檔頭格式的版本：讀到別的版本（新版 telepy 寫的）就不碰。/ The header format; another version (a newer telepy's) is left alone.
pub const FORMAT: &str = "v1";

const MARK: &str = "# telepy-managed ";
const DIGEST: &str = "# digest sha256:";

/// 加在 `~/.ssh/config` 最上面的那段（標記跟 `sshcfg::INCLUDE_BLOCK` 同一種，`uninstall` 一起收）。相對路徑從
/// `~/.ssh` 算；沒有任何檔時 ssh 直接略過，不會出錯。
/// The lines put at the very top of `~/.ssh/config` (the same kind of marker as `sshcfg::INCLUDE_BLOCK`, removed by
/// `uninstall` alike). The relative path counts from `~/.ssh`; with no file there ssh skips it without an error.
pub const INCLUDE_DIR_BLOCK: &str = "# >>> telepy include telepy.d >>>\nInclude telepy.d/*.conf\n# <<< telepy include telepy.d <<<\n";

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
    pub user_id: i64,
    pub username: String,
    pub via: String,
    pub all: bool,
    pub tunnels: Vec<Entry>,
    pub excluded: Vec<(i64, String)>,
}

impl Header {
    pub fn new(server: &str, user_id: i64, username: &str, via: &str) -> Header {
        Header { server: server.to_string(), user_id, username: username.to_string(), via: via.to_string(), all: false, tunnels: Vec::new(), excluded: Vec::new() }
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
fn without_digest(text: &str) -> (String, Option<String>) {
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
    let server = field("server").ok_or(Unreadable::Broken("no server line"))?.to_string();
    let user = field("user").ok_or(Unreadable::Broken("no user line"))?;
    let (uid, uname) = user.split_once(' ').unwrap_or((user, ""));
    let user_id = uid.parse::<i64>().map_err(|_| Unreadable::Broken("the user line has no id"))?;
    let via = field("via").ok_or(Unreadable::Broken("no via line"))?.to_string();
    let all = match field("scope") {
        Some("all") => true,
        Some("tunnels") => false,
        _ => return Err(Unreadable::Broken("no scope line")),
    };
    let mut tunnels = Vec::new();
    let mut excluded = Vec::new();
    for l in &head {
        if let Some(rest) = l.strip_prefix("# tunnel ") {
            let mut w = rest.splitn(3, ' ');
            let id = w.next().and_then(|s| s.parse::<i64>().ok()).ok_or(Unreadable::Broken("a tunnel line has no id"))?;
            let accounts = w.next().and_then(Accounts::parse).ok_or(Unreadable::Broken("a tunnel line has no accounts"))?;
            tunnels.push(Entry { id, name: w.next().unwrap_or_default().to_string(), accounts });
        } else if let Some(rest) = l.strip_prefix("# exclude ") {
            let (id, name) = rest.split_once(' ').unwrap_or((rest, ""));
            excluded.push((id.parse::<i64>().map_err(|_| Unreadable::Broken("an exclude line has no id"))?, name.to_string()));
        }
    }
    let (plain, digest) = without_digest(text);
    let intact = digest.is_some_and(|d| d == digest_of(&plain));
    Ok(Parsed { header: Header { server, user_id, username: uname.to_string(), via, all, tunnels, excluded }, body, intact })
}

/// 區塊的通道 id（`HostKeyAlias <伺服器>-device-<id>`）。/ A stanza's tunnel id, from its `HostKeyAlias`.
pub fn tunnel_of(options: &[(String, String)]) -> Option<i64> {
    options.iter().find(|(k, _)| k.eq_ignore_ascii_case("HostKeyAlias")).and_then(|(_, v)| v.rsplit_once("-device-")).and_then(|(_, id)| id.parse().ok())
}

/// 換成這個檔自己的伺服器別名：伺服器區塊改名，裝置區塊的 `ProxyCommand ssh -W %h:%p <伺服器>` / `ProxyJump` 跟著改。
/// Use this file's own server alias: the server block is renamed and the devices' `ProxyCommand ssh -W %h:%p
/// <server>` / `ProxyJump` follow.
pub fn rehome(stanzas: &[Stanza], server: &str, own: &str) -> Vec<Stanza> {
    stanzas
        .iter()
        .map(|s| {
            let alias = if s.alias == server { own.to_string() } else { s.alias.clone() };
            let options = s
                .options
                .iter()
                .map(|(k, v)| {
                    let points_at = |v: &str| v.split_whitespace().last() == Some(server);
                    if k.eq_ignore_ascii_case("ProxyCommand") && v.starts_with("ssh ") && points_at(v) {
                        let cut = v.len().saturating_sub(server.len());
                        (k.clone(), format!("{}{own}", v.get(..cut).unwrap_or(v)))
                    } else if k.eq_ignore_ascii_case("ProxyJump") && v == server {
                        (k.clone(), own.to_string())
                    } else {
                        (k.clone(), v.clone())
                    }
                })
                .collect();
            Stanza { alias, options }
        })
        .collect()
}

/// `telepy.conf` 或 `~/.ssh/config` 裡這台伺服器以前裝的主機。/ Hosts this server installed before, in `telepy.conf`
/// or `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldHost {
    pub alias: String,
    pub tunnel: Option<i64>,
    /// 區塊裡的 `User`（網頁的精簡格式可能把它搬進共用區塊了：None）。/ The block's `User` (None when the web's
    /// compact form moved it into the shared block).
    pub user: Option<String>,
}

/// 文字裡這台伺服器的舊區塊：完整的標記區塊，經這台的伺服器別名跳過去（或經舊版共用別名，而那個共用區塊的
/// `HostKeyAlias` 確實是這台），或列在這台的 `shared` 區塊裡（網頁的精簡格式把 ProxyCommand 搬進去了）。
/// 第二個值 = 有沒有這台的伺服器區塊。
/// This server's old blocks in a text: complete marked blocks that jump through this server's alias (or the old
/// shared alias, when that shared block's `HostKeyAlias` really is this server), or that are listed in this server's
/// `shared` block (the web's compact form moved the ProxyCommand there). The second value: whether this server's own
/// block is there.
pub fn old_hosts(text: &str, server: &str, legacy: &str) -> (Vec<OldHost>, bool) {
    let blocks = sshcfg::marked(text);
    let legacy_ours = blocks.iter().filter(|(a, _)| a == legacy).any(|(_, body)| {
        body.iter().any(|l| {
            let mut w = l.split_whitespace();
            w.next().is_some_and(|k| k.eq_ignore_ascii_case("HostKeyAlias")) && w.next() == Some(server)
        })
    });
    let shared_name = format!("shared {server}");
    let listed: Vec<String> = blocks
        .iter()
        .filter(|(a, _)| *a == shared_name)
        .flat_map(|(_, body)| {
            body.iter()
                .filter_map(|l| {
                    let mut w = l.split_whitespace();
                    w.next().filter(|k| k.eq_ignore_ascii_case("Host")).map(|_| w.map(str::to_string).collect::<Vec<_>>())
                })
                .flatten()
                .collect::<Vec<_>>()
        })
        .collect();
    let mut hosts = Vec::new();
    let mut has_server = false;
    for (alias, body) in &blocks {
        if alias == server {
            has_server = true;
            continue;
        }
        if alias.contains(' ') || alias == legacy {
            continue;
        }
        let ours = match sshcfg::jump_target(body) {
            Some(j) if j == server => true,
            Some(j) if j == legacy => legacy_ours,
            Some(_) => false,
            None => listed.contains(alias),
        };
        if ours && !hosts.iter().any(|h: &OldHost| &h.alias == alias) {
            let options: Vec<(String, String)> = body
                .iter()
                .filter_map(|l| {
                    let t = l.trim();
                    t.split_once(char::is_whitespace).map(|(k, v)| (k.to_string(), v.trim().to_string()))
                })
                .collect();
            let user = options.iter().find(|(k, _)| k.eq_ignore_ascii_case("User")).map(|(_, v)| v.clone());
            hosts.push(OldHost { alias: alias.clone(), tunnel: tunnel_of(&options), user });
        }
    }
    (hosts, has_server)
}

/// 拿掉這台伺服器的這些舊主機：它們的標記區塊、`shared` 區塊裡的名字；沒有主機再經過伺服器區塊（也沒有別的行
/// 提到它的名字）時，伺服器區塊也拿掉；舊版共用伺服器區塊照 `prune_legacy` 清。其他的一字不動。
/// Remove these old hosts of this server: their marked blocks and their names in the `shared` block; the server block
/// goes too once no host jumps through it (and no other line names it); the old shared server block goes by
/// `prune_legacy`. Nothing else changes.
pub fn drop_old(text: &str, aliases: &[String], server: &str, legacy: &str) -> String {
    // 只拿這段文字裡確實是這台伺服器的：別台伺服器同名的區塊（另一個檔、或同一個檔）不能跟著走。
    // Only what is this server's in this very text: another server's block of the same name must not go with it.
    let (mine, _) = old_hosts(text, server, legacy);
    let aliases: Vec<String> = aliases.iter().filter(|a| mine.iter().any(|h| &h.alias == *a)).cloned().collect();
    let aliases = aliases.as_slice();
    let t = sshcfg::strip_blocks(text, aliases);
    let t = sshcfg::release_shared(&t, aliases, server);
    let (left, has_server) = old_hosts(&t, server, legacy);
    let t = if left.is_empty() && has_server {
        let without = sshcfg::strip_blocks(&t, &[server.to_string()]);
        let named = without.lines().any(|l| !l.trim_start().starts_with('#') && l.split_whitespace().any(|w| w == server));
        if named {
            t
        } else {
            without
        }
    } else {
        t
    };
    sshcfg::prune_legacy(&t, legacy, server)
}

/// `Host` 行上的名字，照 ssh 的讀法：`Host a b`、`Host=a`、`Host "a"` 都算，`#` 開頭的不算。`marked` = 也算
/// Telepy 標記區塊裡的。/ The names on `Host` lines the way ssh reads them: `Host a b`, `Host=a` and `Host "a"` all
/// count, `#` lines don't. `marked` = count those inside Telepy's marked blocks too.
pub fn host_names(text: &str, marked: bool) -> Vec<String> {
    let mut inside: Option<String> = None;
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(a) = line.strip_prefix("# >>> telepy ").and_then(|r| r.strip_suffix(" >>>")) {
            inside = Some(a.to_string());
            continue;
        }
        if inside.as_deref().is_some_and(|a| line == format!("# <<< telepy {a} <<<")) {
            inside = None;
            continue;
        }
        if line.starts_with('#') || (inside.is_some() && !marked) {
            continue;
        }
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=').filter(|w| !w.is_empty());
        if words.next().is_some_and(|k| k.eq_ignore_ascii_case("host")) {
            for w in words {
                if w.starts_with('#') {
                    break;
                }
                let name = w.trim_matches('"').to_string();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// 幾條通道的區塊收在一起，同一個裝置別名有兩條通道要時，原本（檔案裡）用這個名字的那條留著它，沒有的話就是
/// 先來的那條——名字不會因為別的通道多了一個帳號就換人。其他的記在第二個值（「別名 (通道; 用了它的通道)」）。
/// Several tunnels' blocks gathered. When two tunnels want the same device alias, the one that had it (in the file)
/// keeps it, else the first — a name never moves to another tunnel because that one gained an account. The others
/// go in the second value ("alias (tunnel; the tunnel that has it)").
pub fn assign(server: &str, offers: &[(String, Vec<Stanza>)], previous: &[(String, i64)]) -> (Vec<Stanza>, Vec<String>) {
    let mut owner: Vec<(String, usize)> = Vec::new();
    for (i, (_, stanzas)) in offers.iter().enumerate() {
        for st in stanzas.iter().filter(|s| s.alias != server) {
            let had = previous.iter().any(|(a, id)| *a == st.alias && tunnel_of(&st.options) == Some(*id));
            match owner.iter_mut().find(|(a, _)| *a == st.alias) {
                None => owner.push((st.alias.clone(), i)),
                Some(slot) if had => slot.1 = i,
                Some(_) => {}
            }
        }
    }
    let mut out: Vec<Stanza> = Vec::new();
    let mut clashes = Vec::new();
    for (i, (name, stanzas)) in offers.iter().enumerate() {
        for st in stanzas {
            if st.alias == server {
                if !out.iter().any(|x| x.alias == st.alias) {
                    out.insert(0, st.clone());
                }
                continue;
            }
            match owner.iter().find(|(a, _)| *a == st.alias) {
                Some((_, o)) if *o == i => out.push(st.clone()),
                Some((_, o)) => clashes.push(format!("{} ({name}; {} has it)", st.alias, offers.get(*o).map(|(n, _)| n.as_str()).unwrap_or("?"))),
                None => {}
            }
        }
    }
    (out, clashes)
}

/// 新舊兩份區塊的差別（給人看）。/ What changed between two sets of blocks (for people).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Added(String),
    Changed(String),
    Renamed(String, String),
    Removed(String, Option<i64>),
    /// 伺服器區塊（連 Telepy 的方式、port、金鑰）變了。/ The server block (how Telepy is reached, port, keys) changed.
    Server,
}

fn is_server(s: &Stanza) -> bool {
    s.options.iter().any(|(k, v)| k.eq_ignore_ascii_case("HostKeyAlias") && !v.contains("-device-"))
}

/// 比對兩份區塊：同名比內容；名字不同但同一條通道（`HostKeyAlias` 的 id）各一個 = 改名。
/// Compare two sets of blocks: same names by content; a different name for the same tunnel (the `HostKeyAlias` id),
/// one on each side, is a rename.
pub fn changes(old_body: &str, new_body: &str) -> Vec<Change> {
    let old = sshcfg::parse_stanzas(old_body);
    let new = sshcfg::parse_stanzas(new_body);
    let mut out = Vec::new();
    let (old_srv, new_srv) = (old.iter().find(|s| is_server(s)), new.iter().find(|s| is_server(s)));
    if old_srv.map(|s| &s.options) != new_srv.map(|s| &s.options) {
        out.push(Change::Server);
    }
    let old_dev: Vec<&Stanza> = old.iter().filter(|s| !is_server(s)).collect();
    let new_dev: Vec<&Stanza> = new.iter().filter(|s| !is_server(s)).collect();
    let gone: Vec<&&Stanza> = old_dev.iter().filter(|o| !new_dev.iter().any(|n| n.alias == o.alias)).collect();
    let fresh: Vec<&&Stanza> = new_dev.iter().filter(|n| !old_dev.iter().any(|o| o.alias == n.alias)).collect();
    let mut renamed_from: Vec<String> = Vec::new();
    for n in &new_dev {
        match old_dev.iter().find(|o| o.alias == n.alias) {
            Some(o) if o.options != n.options => out.push(Change::Changed(n.alias.clone())),
            Some(_) => {}
            None => {
                let id = tunnel_of(&n.options);
                let olds: Vec<&&&Stanza> = gone.iter().filter(|o| id.is_some() && tunnel_of(&o.options) == id).collect();
                let news = fresh.iter().filter(|f| id.is_some() && tunnel_of(&f.options) == id).count();
                match olds.as_slice() {
                    [o] if news == 1 => {
                        renamed_from.push(o.alias.clone());
                        out.push(Change::Renamed(o.alias.clone(), n.alias.clone()));
                    }
                    _ => out.push(Change::Added(n.alias.clone())),
                }
            }
        }
    }
    for o in gone {
        if !renamed_from.contains(&o.alias) {
            out.push(Change::Removed(o.alias.clone(), tunnel_of(&o.options)));
        }
    }
    out
}

/// 已經被別人用掉的別名：`~/.ssh/config` 或 `telepy.conf` 裡手寫的 `Host`、別台伺服器的標記區塊、`telepy.d` 裡別的檔。
/// 這台伺服器以前裝的舊區塊不算（那是 [`old_hosts`] 的事）。
/// Aliases taken elsewhere: a hand-written `Host` in `~/.ssh/config` or `telepy.conf`, another server's marked block,
/// another file in `telepy.d`. This server's own old blocks don't count (they are [`old_hosts`]' business).
pub fn taken(config: &str, conf: &str, others: &[String], aliases: &[String], server: &str, legacy: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in [config, conf] {
        out.extend(host_names(text, false).into_iter().filter(|a| aliases.contains(a)));
        out.extend(sshcfg::foreign_aliases(text, aliases, server, legacy));
    }
    for text in others {
        out.extend(host_names(text, true).into_iter().filter(|a| aliases.contains(a)));
    }
    let mut seen: Vec<String> = Vec::new();
    for a in out {
        if !seen.contains(&a) {
            seen.push(a);
        }
    }
    seen
}

/// `~/.ssh/config` 已經會讀 `telepy.d/*.conf` 了嗎（第一個 `Host` / `Match` 之前有那一行 `Include`）。
/// Whether `~/.ssh/config` already reads `telepy.d/*.conf` (that `Include` before the first `Host` / `Match`).
pub fn has_dir_include(config: &str, home: &str) -> bool {
    let home = home.replace('\\', "/");
    let ours = |p: &str| p == "telepy.d/*.conf" || p == "~/.ssh/telepy.d/*.conf" || p == format!("{}/.ssh/telepy.d/*.conf", home.trim_end_matches('/'));
    for raw in config.lines() {
        let words: Vec<&str> = raw.trim().split(|c: char| c.is_whitespace() || c == '=').filter(|w| !w.is_empty()).collect();
        let Some(first) = words.first() else { continue };
        if first.starts_with('#') {
            continue;
        }
        if first.eq_ignore_ascii_case("host") || first.eq_ignore_ascii_case("match") {
            return false;
        }
        // `#` 之後是註解，別的人的家目錄不算。/ After a `#` it is a comment; another person's home doesn't count.
        if first.eq_ignore_ascii_case("include") && words.iter().skip(1).take_while(|w| !w.starts_with('#')).any(|w| ours(&w.replace('"', "").replace('\\', "/"))) {
            return true;
        }
    }
    false
}

/// 還沒引進來就把 [`INCLUDE_DIR_BLOCK`] 放在最上面。/ Put [`INCLUDE_DIR_BLOCK`] at the very top unless it is there.
pub fn add_dir_include(config: &str, home: &str) -> String {
    if has_dir_include(config, home) {
        config.to_string()
    } else if config.is_empty() {
        INCLUDE_DIR_BLOCK.to_string()
    } else if config.starts_with("# >>> telepy include ") {
        format!("{INCLUDE_DIR_BLOCK}{config}")
    } else {
        format!("{INCLUDE_DIR_BLOCK}\n{config}")
    }
}

/// 拿掉一條通道的區塊（看 `HostKeyAlias` 的 id）。伺服器區塊留著。/ Drop a tunnel's blocks (by the `HostKeyAlias` id);
/// the server block stays.
pub fn without_tunnel(body: &str, id: i64) -> (String, Vec<String>) {
    let aliases: Vec<String> = sshcfg::parse_stanzas(body).into_iter().filter(|s| tunnel_of(&s.options) == Some(id)).map(|s| s.alias).collect();
    (sshcfg::strip_blocks(body, &aliases), aliases)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn st(alias: &str, opts: &[(&str, &str)]) -> Stanza {
        Stanza { alias: alias.into(), options: opts.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    fn header() -> Header {
        let mut h = Header::new("https://telepy.example.com", 3, "alice", "auto");
        h.all = true;
        h.tunnels = vec![
            Entry { id: 42, name: "office-pi".into(), accounts: Accounts::All },
            Entry { id: 43, name: "old box\twith\nlines".into(), accounts: Accounts::Ids(vec![7, 8]) },
        ];
        h.excluded = vec![(44, "lab".into())];
        h
    }

    #[test]
    fn a_file_reads_back_as_written_and_an_edit_is_seen() {
        let text = render(&header(), "# >>> telepy x >>>\nHost x\n    User pi\n# <<< telepy x <<<\n");
        let p = parse(&text).unwrap();
        assert!(p.intact, "{text}");
        assert_eq!(p.header.tunnels[1].name, "old box with lines", "a name is one line in the header");
        assert_eq!(p.header.tunnels[1].accounts, Accounts::Ids(vec![7, 8]));
        assert_eq!(p.header.excluded, vec![(44, "lab".to_string())]);
        assert_eq!((p.header.user_id, p.header.username.as_str(), p.header.via.as_str(), p.header.all), (3, "alice", "auto", true));
        assert!(p.body.starts_with("# >>> telepy x >>>"));
        assert_eq!(render(&p.header, &p.body).replace("old box with lines", "x"), text.replace("old box with lines", "x"), "render ∘ parse is stable");
        // 改一個字 = 改過；換行換成 CRLF 不算。/ One character changed = edited; CRLF line ends don't count.
        assert!(!parse(&text.replace("User pi", "User root")).unwrap().intact);
        assert!(!parse(&text.replace("scope all", "scope tunnels")).unwrap().intact);
        assert!(parse(&text.replace('\n', "\r\n")).unwrap().intact);
        // 沒有摘要 = 不算完整。/ No digest = not intact.
        assert!(!parse(&without_digest(&text).0).unwrap().intact);
        // 重新封好。/ Resealed.
        assert!(parse(&reseal(&text.replace("User pi", "User root"))).unwrap().intact);
    }

    #[test]
    fn files_this_cannot_take_are_named() {
        assert_eq!(parse("Host x\n    User me\n"), Err(Unreadable::NotManaged));
        assert_eq!(parse("# telepy-managed v2\n# server s\n\nHost x\n"), Err(Unreadable::Newer("v2".into())));
        assert_eq!(parse("# telepy-managed v1\n# user 1 a\n\n"), Err(Unreadable::Broken("no server line")));
        assert!(matches!(parse("# telepy-managed v1\n# server s\n# user x a\n# via auto\n# scope all\n\n"), Err(Unreadable::Broken(_))));
    }

    #[test]
    fn names_and_tags() {
        let a = file_name("https://telepy.example.com", 3);
        assert!(a.starts_with("telepy.example.com-") && a.ends_with(".conf") && a.len() == "telepy.example.com-".len() + 8 + 5, "{a}");
        assert_ne!(a, file_name("https://telepy.example.com", 4), "another person, another file");
        assert_ne!(a, file_name("http://telepy.example.com", 3));
        assert!(file_name("http://127.0.0.1:8000/", 1).starts_with("127.0.0.1-8000-"));
        assert!(file_name("://", 1).starts_with("telepy-"));
        assert_eq!(gateway_alias("telepy-h-22", "https://h", 1), format!("telepy-h-22-{}", tag("https://h", 1)));
        assert_eq!(Accounts::Ids(vec![7, 8]).query(), "?username_ids=7,8");
        assert_eq!(Accounts::All.query(), "");
        assert_eq!(Accounts::Ids(vec![]).query(), "", "an empty list is never sent");
    }

    #[test]
    fn the_server_block_gets_its_own_alias() {
        let s = vec![
            st("srv", &[("HostName", "h"), ("HostKeyAlias", "telepy-h-22"), ("ProxyCommand", "/bin/telepy _carrier --url wss://h/ws/gateway/ srv")]),
            st("pi", &[("ProxyCommand", "ssh -W %h:%p srv"), ("HostKeyAlias", "srv-device-42")]),
            st("jump", &[("ProxyJump", "srv")]),
            st("other", &[("ProxyCommand", "ssh -W %h:%p srv-two")]),
        ];
        let r = rehome(&s, "srv", "srv-ab12");
        assert_eq!(r[0].alias, "srv-ab12");
        assert_eq!(r[0].options[2].1, "/bin/telepy _carrier --url wss://h/ws/gateway/ srv", "the carrier line is not a jump");
        assert_eq!(r[1].options[0].1, "ssh -W %h:%p srv-ab12");
        assert_eq!(r[1].options[1].1, "srv-device-42", "the device key alias stays");
        assert_eq!(r[2].options[0].1, "srv-ab12");
        assert_eq!(r[3].options[0].1, "ssh -W %h:%p srv-two");
    }

    const OLD: &str = "# mine\nHost work\n    User me\n\
# >>> telepy srv >>>\nHost srv\n    HostKeyAlias srv\n# <<< telepy srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    ProxyCommand ssh -W %h:%p srv\n    HostKeyAlias srv-device-42\n# <<< telepy pi <<<\n\
# >>> telepy nas >>>\nHost nas\n    ProxyCommand ssh -W %h:%p srv\n    HostKeyAlias srv-device-43\n# <<< telepy nas <<<\n\
# >>> telepy far >>>\nHost far\n    ProxyCommand ssh -W %h:%p other-server\n# <<< telepy far <<<\n";

    #[test]
    fn old_blocks_of_this_server_are_found_and_only_they_go() {
        let (hosts, server) = old_hosts(OLD, "srv", "telepy-ssh-server");
        assert!(server);
        assert_eq!(hosts, vec![OldHost { alias: "pi".into(), tunnel: Some(42), user: None }, OldHost { alias: "nas".into(), tunnel: Some(43), user: None }]);
        // 只拿掉 pi：伺服器區塊還有 nas 在用，留著。/ Only pi: the server block still serves nas and stays.
        let one = drop_old(OLD, &["pi".into()], "srv", "telepy-ssh-server");
        assert!(!one.contains("Host pi") && one.contains("Host nas") && one.contains("Host srv") && one.contains("Host far") && one.contains("Host work"), "{one}");
        // 兩個都拿掉：伺服器區塊也走。/ Both: the server block goes too.
        let both = drop_old(OLD, &["pi".into(), "nas".into()], "srv", "telepy-ssh-server");
        assert!(!both.contains("Host srv") && both.contains("Host far") && both.contains("Host work"), "{both}");
        // 別台伺服器同名的區塊：名字一樣也不跟著走。/ Another server's block of the same name stays, whatever its name.
        let mixed = format!("{OLD}# >>> telepy work2 >>>\nHost far2\n    ProxyCommand ssh -W %h:%p other-server\n# <<< telepy work2 <<<\n");
        assert!(drop_old(&mixed, &["far".into(), "pi".into()], "srv", "telepy-ssh-server").contains("Host far\n"), "far is other-server's");
        // 自己寫的行還提到伺服器別名：伺服器區塊留著。/ A line of the user's still names the server: it stays.
        let used = format!("{OLD}Host db\n    ProxyJump srv\n");
        assert!(drop_old(&used, &["pi".into(), "nas".into()], "srv", "telepy-ssh-server").contains("Host srv"));
    }

    #[test]
    fn the_webs_compact_form_counts_as_this_servers() {
        let text = "# >>> telepy shared srv >>>\nHost pi nas\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy shared srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-42\n# <<< telepy pi <<<\n\
# >>> telepy nas >>>\nHost nas\n    HostKeyAlias srv-device-43\n# <<< telepy nas <<<\n";
        let (hosts, _) = old_hosts(text, "srv", "telepy-ssh-server");
        assert_eq!(hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(), ["pi", "nas"]);
        let left = drop_old(text, &["pi".into()], "srv", "telepy-ssh-server");
        assert!(left.contains("Host nas\n    ProxyCommand") || left.contains("Host nas\n"), "{left}");
        assert!(!left.contains("Host pi"), "{left}");
        assert!(drop_old(text, &["pi".into(), "nas".into()], "srv", "telepy-ssh-server").trim().is_empty());
    }

    #[test]
    fn changes_are_told_by_name_and_a_rename_by_tunnel() {
        let old = "Host srv-t\n    HostKeyAlias telepy-h\n    Port 22\nHost pi\n    HostKeyAlias srv-device-42\n    User pi\nHost nas\n    HostKeyAlias srv-device-43\nHost vm\n    HostKeyAlias srv-device-44\n";
        let new = "Host srv-t\n    HostKeyAlias telepy-h\n    Port 2222\nHost pi\n    HostKeyAlias srv-device-42\n    User root\nHost nas-box\n    HostKeyAlias srv-device-43\nHost cam\n    HostKeyAlias srv-device-45\n";
        assert_eq!(
            changes(old, new),
            vec![Change::Server, Change::Changed("pi".into()), Change::Renamed("nas".into(), "nas-box".into()), Change::Added("cam".into()), Change::Removed("vm".into(), Some(44))]
        );
        assert!(changes(new, new).is_empty());
    }

    #[test]
    fn names_taken_elsewhere_are_found() {
        let config = "Host=\"nas\"\n    User me\n# >>> telepy far >>>\nHost far\n    ProxyCommand ssh -W %h:%p other\n# <<< telepy far <<<\n";
        let conf = "# >>> telepy pi >>>\nHost pi\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy pi <<<\n";
        let others = vec!["Host cam lab\n    User x\n".to_string()];
        let want: Vec<String> = ["nas", "far", "pi", "cam", "box"].iter().map(|s| s.to_string()).collect();
        assert_eq!(taken(config, conf, &others, &want, "srv", "telepy-ssh-server"), ["nas", "far", "cam"], "pi is this server's own old block");
    }

    #[test]
    fn the_include_goes_on_top_once() {
        let home = "/home/a";
        assert_eq!(add_dir_include("", home), INCLUDE_DIR_BLOCK);
        let with_conf = format!("{}\nHost work\n", sshcfg::INCLUDE_BLOCK);
        let added = add_dir_include(&with_conf, home);
        assert!(added.starts_with(&format!("{INCLUDE_DIR_BLOCK}{}", sshcfg::INCLUDE_BLOCK)), "{added}");
        assert_eq!(add_dir_include(&added, home), added);
        assert_eq!(add_dir_include("Host a\n", home), format!("{INCLUDE_DIR_BLOCK}\nHost a\n"));
        assert!(has_dir_include("Include ~/.ssh/telepy.d/*.conf\nHost a\n", home));
        assert!(has_dir_include("Include \"/home/a/.ssh/telepy.d/*.conf\"\n", home));
        assert!(!has_dir_include("Include /home/b/.ssh/telepy.d/*.conf\n", home), "another person's folder");
        assert!(!has_dir_include("Include other.conf # telepy.d/*.conf\n", home), "a comment");
        assert!(!has_dir_include("Host a\n    Include telepy.d/*.conf\n", home), "under a Host it only applies there");
        assert!(!sshcfg::has_include(INCLUDE_DIR_BLOCK), "telepy.conf's own check is not fooled by this one");
    }

    #[test]
    fn drift_is_told_from_the_list_alone() {
        let h = parse(&render(&header(), "")).unwrap().header;
        let now = vec![(42, "office-pi".to_string()), (43, "nas-box".to_string()), (44, "lab".to_string()), (45, "cam".to_string())];
        let d = drift(&h, &now);
        assert_eq!(d.renamed, vec![("old box with lines".to_string(), "nas-box".to_string())]);
        assert_eq!(d.added, ["cam"], "lab is excluded");
        assert!(d.gone.is_empty());
        let d = drift(&h, &[(43, "old box with lines".into())]);
        assert_eq!((d.gone.clone(), d.is_empty()), (vec!["office-pi".to_string()], false));
        let mut only = h.clone();
        only.all = false;
        assert!(drift(&only, &[(42, "office-pi".into()), (43, "old box\twith\nlines".into()), (99, "new".into())]).is_empty(), "a scope of tunnels doesn't grow");
    }

    #[test]
    fn a_name_stays_with_the_tunnel_that_had_it() {
        let dev = |alias: &str, id: i64| st(alias, &[("HostKeyAlias", &format!("srv-device-{id}"))]);
        // `nas` 多了 root 帳號，變成 nas-pi / nas-root；`nas-root` 這條通道原本就叫這個名字。
        // `nas` gained a root account (nas-pi / nas-root); the tunnel `nas-root` had that name already.
        let offers = vec![
            ("nas".to_string(), vec![st("srv", &[]), dev("nas-pi", 1), dev("nas-root", 1)]),
            ("nas-root".to_string(), vec![st("srv", &[]), dev("nas-root", 2)]),
        ];
        let (out, clashes) = assign("srv", &offers, &[("nas-root".into(), 2)]);
        let got: Vec<(String, Option<i64>)> = out.iter().map(|s| (s.alias.clone(), tunnel_of(&s.options))).collect();
        assert_eq!(got, vec![("srv".into(), None), ("nas-pi".into(), Some(1)), ("nas-root".into(), Some(2))]);
        assert_eq!(clashes, ["nas-root (nas; nas-root has it)"]);
        // 沒有記錄時：先來的。/ With no record: the first.
        let (out, _) = assign("srv", &offers, &[]);
        assert_eq!(out.iter().filter(|s| s.alias == "nas-root").map(|s| tunnel_of(&s.options)).collect::<Vec<_>>(), [Some(1)]);
    }

    #[test]
    fn host_names_read_like_ssh() {
        let text = "Host=a\nHost \"b\" c # not d\n  host e\n# Host f\n# >>> telepy g >>>\nHost g\n# <<< telepy g <<<\n";
        assert_eq!(host_names(text, false), ["a", "b", "c", "e"]);
        assert_eq!(host_names(text, true), ["a", "b", "c", "e", "g"]);
    }

    #[test]
    fn a_tunnel_leaves_with_all_its_accounts() {
        let body = "# >>> telepy srv-t >>>\nHost srv-t\n    HostKeyAlias telepy-h\n# <<< telepy srv-t <<<\n\
# >>> telepy nas-root >>>\nHost nas-root\n    HostKeyAlias srv-device-43\n# <<< telepy nas-root <<<\n\
# >>> telepy nas-pi >>>\nHost nas-pi\n    HostKeyAlias srv-device-43\n# <<< telepy nas-pi <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-42\n# <<< telepy pi <<<\n";
        let (left, gone) = without_tunnel(body, 43);
        assert_eq!(gone, ["nas-root", "nas-pi"]);
        assert!(left.contains("Host srv-t") && left.contains("Host pi") && !left.contains("nas"), "{left}");
    }
}
