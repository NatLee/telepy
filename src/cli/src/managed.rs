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
    let server = field("server").ok_or(Unreadable::Broken("no server line"))?.to_string();
    let user = field("user").ok_or(Unreadable::Broken("no user line"))?;
    let (uid, uname) = user.split_once(' ').unwrap_or((user, ""));
    let user_id = uid.parse::<i64>().map_err(|_| Unreadable::Broken("the user line has no id"))?;
    let via = field("via").ok_or(Unreadable::Broken("no via line"))?.to_string();
    let alias = field("alias").unwrap_or_default().to_string();
    let endpoint = field("endpoint").and_then(|e| e.split_once(' ')).map(|(h, p)| (h.to_string(), p.to_string()));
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
    Ok(Parsed { header: Header { server, alias, endpoint, user_id, username: uname.to_string(), via, all, tunnels, excluded }, body, intact })
}

// ── 模型：身分、現況、規劃 / The model: identity, the current state, the plan ─────────────────────────────────────
//
// 身分不從名字猜。S = 伺服器自己的別名（`server.alias`，記在檔頭）。
// - S 的伺服器區塊：同一個檔裡的 Telepy 標記區塊，`HostName` / `Port` 正是這台伺服器的 SSH 端點（別名可以是舊版的共用名字）。
// - S 的裝置：只有一個 `Host` 的 Telepy 標記區塊，`HostKeyAlias S-device-<id>`，而且跳過去（`ProxyCommand ssh -W` /
//   `ProxyJump`）的正是同一個檔裡 S 的伺服器區塊；身分 = (通道 id, 區塊自己的 `User`；網頁精簡格式搬進 `shared` 區塊的
//   也算)。使用者自己複製、改過、塞了別的 Host 的區塊，都不算。
// - 其他：手寫的、別台伺服器的、別人的檔、證明不了身分的——永遠不碰，只佔名字。
// 現況 = ssh 可能讀到的每個檔裡的每個主機（`hosts_in`；呼叫的一方沿著每個 `Include` 讀）。規劃（`plan`）只有一套規則：
// 1. 只拿掉證明是 S 的；2. 之後一個名字在 ssh 讀的所有檔裡只有一個主機；3. 舊主機只在「全部刪掉」，或「換掉」且同一個
// 身分真的寫進新檔時才走；4. 新主機的名字沒被其他、或留著的舊主機佔住才寫，同名的以原本持有它的身分優先。
// 3 與 4 互相依賴：從「能換的都換」開始，寫不進去的就不換，一直縮到不再變（最大的那個不動點）。
//
// Identity is never guessed from a name. S = the server's own alias (`server.alias`, kept in the header).
// - S's server block: a Telepy-marked block in the same file whose `HostName` / `Port` are this server's SSH endpoint
//   (its alias may be the old shared name).
// - S's device: a Telepy-marked block with exactly one `Host`, `HostKeyAlias S-device-<id>`, jumping (`ProxyCommand
//   ssh -W` / `ProxyJump`) through S's server block in the same file; identity = (tunnel id, the block's own `User`,
//   the web compact form's `shared` block included). A block the user copied, edited or filled with another Host
//   doesn't count.
// - Other: hand-written, another server's, another person's file, anything unproven — never touched, it only holds
//   its names.
// The current state = every host in every file ssh may read (`hosts_in`; the caller follows every `Include`). The plan (`plan`) has one set of rules:
// 1. only what is proven S's leaves; 2. afterwards a name is defined by one host across everything ssh reads; 3. an
// older host goes only on "delete all", or on "replace" once its identity is really written to the new file; 4. a
// wanted host is written when its name isn't held by an other or a kept older host; among wanted hosts the identity
// that held the name before wins. 3 and 4 depend on each other: start from "replace all that can be", stop replacing
// what can't be written, and shrink until nothing changes (the greatest fixed point).

/// 一個主機在 ssh 眼中是誰的。/ Whose a host is, as ssh sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// S 的裝置。/ One of S's devices.
    Device { tunnel: i64, user: Option<String> },
    /// S 的伺服器區塊。/ S's server block.
    Gateway,
    /// 其他（不碰）。/ Other (never touched).
    Other,
}

/// 現況裡的一個主機。`block` = 它所在的 Telepy 標記區塊的行範圍（`split_inclusive` 的行；只有它拿得掉）；`via` = 裝置
/// 跳過去的伺服器區塊。/ A host in the current state. `block` = the lines of the Telepy-marked block it sits in
/// (`split_inclusive` lines; only those can go); `via` = the server block a device jumps through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub file: usize,
    pub alias: String,
    pub role: Role,
    pub block: Option<(usize, usize)>,
    pub via: Option<String>,
    /// 證明不了的標記區塊跳過去的名字：新檔的伺服器區塊不能取這個名字，不然它下次就「證明得了」而被換掉。/ The name an
    /// unproven marked block jumps through: the new server block must not take it, or that block would become
    /// "proven" next time and be replaced.
    pub jump: Option<String>,
}

/// 區塊屬於 S 的哪條通道（`HostKeyAlias S-device-<id>`）。/ Which of S's tunnels a block is (`HostKeyAlias S-device-<id>`).
pub fn tunnel_in(options: &[(String, String)], server: &str) -> Option<i64> {
    let prefix = format!("{server}-device-");
    options.iter().find(|(k, _)| k.eq_ignore_ascii_case("HostKeyAlias")).and_then(|(_, v)| v.strip_prefix(prefix.as_str())).and_then(|id| id.parse().ok())
}

fn option<'a>(options: &'a [(String, String)], key: &str) -> Option<&'a str> {
    options.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

fn unquote(v: &str) -> String {
    v.trim().trim_matches(['"', '\'']).to_string()
}

// ── 讀檔：一套讀法（`tidy::lex_line`，照 OpenSSH）/ Reading: one tokeniser (`tidy::lex_line`, as OpenSSH) ──────────

/// 一個 `Host`（或 `Match`）段：名字與選項（照 ssh，同一個選項第一個值算數；值是參數用空白接起來）。
/// One `Host` (or `Match`) section: its names and options (as ssh: the first value of an option counts; a value is its
/// arguments joined by spaces).
#[derive(Debug, Clone, Default)]
struct Section {
    names: Vec<String>,
    options: Vec<(String, String)>,
    /// 跳板：第一個 `ProxyJump` / `ProxyCommand`（ssh 只認先出現的那個）指到的 (host, 指定的 port)；`ProxyCommand` 不是
    /// `ssh -W … <host>` 就沒有。/ The jump: (host, an explicit port) of the first `ProxyJump` / `ProxyCommand` (ssh honours
    /// whichever comes first); none when that `ProxyCommand` isn't `ssh -W … <host>`.
    jump: Option<(String, Option<String>)>,
    proxy_seen: bool,
    /// 段落裡有 `Include`（Telepy 從不寫）：裡面的東西也會算進這個主機，證明不了。/ The section holds an `Include`
    /// (Telepy never writes one): what it brings in counts for this host too, so it can't be proven.
    includes: bool,
    /// 每一行的關鍵字（小寫、照順序、重複的也在）。/ Every line's keyword (lowercase, in order, repeats included).
    keys: Vec<String>,
    /// 每個選項（第一次出現的那行）有幾個參數：引號裡的空白不算分隔（`User "John Doe"` 是一個）。/ How many arguments
    /// each option (its first line) has: a space inside quotes doesn't split (`User "John Doe"` is one).
    arity: Vec<(String, usize)>,
}

/// 一個完整的 Telepy 標記區塊。/ A complete Telepy-marked block.
#[derive(Debug, Clone)]
struct Block {
    name: String,
    start: usize,
    end: usize,
    sections: Vec<Section>,
    /// 第一個 `Host` 之前就有選項（ssh 會把它們算進前一段）：Telepy 從不這樣寫。/ Options before the first `Host`
    /// (ssh counts them in the section before): Telepy never writes that.
    stray: bool,
}

/// 一個檔在 ssh 眼中的樣子：完整的標記區塊、區塊外手寫的 `Host` 名字。沒有結尾標記的區塊照手寫的算。
/// A file as ssh sees it: the complete marked blocks and the hand-written `Host` names outside them. A block without
/// its closing marker counts as hand-written.
struct View {
    blocks: Vec<Block>,
    hand: Vec<String>,
}

/// `ProxyJump` 的一跳：`[ssh://][user@]host[:port]`（`[v6]:port` 也行）→ (host, port)。/ One `ProxyJump` hop:
/// `[ssh://][user@]host[:port]` (`[v6]:port` too) → (host, port).
fn hop(hop: &str) -> (String, Option<String>) {
    // `ssh://user@host:port/`：網址的路徑不算 host。/ `ssh://user@host:port/`: a URL's path is not the host.
    let h = hop.strip_prefix("ssh://").map_or(hop, |r| r.split('/').next().unwrap_or(r));
    let h = h.rsplit_once('@').map_or(h, |(_, h)| h);
    if let Some(rest) = h.strip_prefix('[') {
        let (host, after) = rest.split_once(']').unwrap_or((rest, ""));
        return (host.to_string(), after.strip_prefix(':').map(str::to_string));
    }
    match h.split_once(':') {
        Some((host, port)) => (host.to_string(), Some(port.to_string())),
        None => (h.to_string(), None),
    }
}

/// 一行用到的主機（引用）。/ The hosts a line uses (references).
fn refs_of(key: &str, args: &[String]) -> Vec<String> {
    // 只有跳板會「用到」另一個 Host：ProxyJump 的每一跳、ProxyCommand 的每個參數（腳本也算）。HostKeyAlias 之類只是
    // 名字一樣的值，不是引用。/ Only proxies use another Host: each ProxyJump hop, every ProxyCommand argument (scripts
    // too). A HostKeyAlias and the like merely holds the same text; it is no reference.
    match key {
        "proxyjump" => args.join(",").split(',').filter(|h| !h.is_empty()).map(|h| hop(h).0).collect(),
        "proxycommand" => args.iter().flat_map(|a| [a.clone(), a.rsplit_once('@').map(|(_, h)| h.to_string()).unwrap_or_default()]).filter(|a| !a.is_empty()).collect(),
        _ => Vec::new(),
    }
}

/// 一段是不是 Telepy 寫的樣子：只有後端會產生的那幾個關鍵字（`sshcfg::CLIENT_CONFIG_KEYWORDS`，伺服器那一跳再加
/// `ServerAliveInterval`），每個一次。多一行你自己的設定（`IdentityFile`、`LocalForward`…）就是改過了：證明不了，整塊
/// 不碰，你加的不會被換掉。/ Whether a section looks like Telepy's: only the keywords the backend generates
/// (`sshcfg::CLIENT_CONFIG_KEYWORDS`, plus `ServerAliveInterval` on the server hop), each once. One line of your own
/// (`IdentityFile`, `LocalForward`…) means it was edited: unproven, the block is left alone and what you added stays.
/// 伺服器那一跳的 `ProxyCommand` 是不是 Telepy 寫的那三種之一（逐個參數比，不是找字串）：
/// - CLI：`<telepy> _carrier --url <u> [--tcp <t> --prefer ssh] --server <s>`（舊版的 `--fallback <x>` 也算）；
/// - 網頁：`<…/telepy-carrier[.exe]> [--tcp <t>] <ws(s)://…>`；
/// - 更舊的：`python3 <…/telepy-ws.py> [--tcp <t>] <ws(s)://…>`。
///
/// 包了一層自己的腳本就不是。/ Whether the server hop's `ProxyCommand` is one of the three Telepy writes (compared
/// argument by argument, not by searching text): the CLI's `_carrier`, the web's `telepy-carrier`, the older
/// `telepy-ws.py`. A wrapper script of your own is not.
fn carrier_form(args: &[&str]) -> bool {
    let base = |a: &str| a.rsplit(['/', '\\']).next().unwrap_or(a).to_string();
    let ws = |a: &str| a.starts_with("ws://") || a.starts_with("wss://");
    let flags_ok = |rest: &[&str], allowed: &[&str]| rest.chunks(2).all(|c| matches!(c, [k, _] if allowed.contains(k)));
    match args {
        [exe, "_carrier", rest @ ..] if matches!(base(exe).as_str(), "telepy" | "telepy.exe") => {
            rest.len() % 2 == 0 && flags_ok(rest, &["--url", "--tcp", "--prefer", "--server", "--fallback"]) && rest.contains(&"--url")
        }
        [exe, rest @ ..] if matches!(base(exe).as_str(), "telepy-carrier" | "telepy-carrier.exe") => match rest {
            [url] => ws(url),
            ["--tcp", _, url] => ws(url),
            _ => false,
        },
        [py, script, rest @ ..] if matches!(*py, "python3" | "python") && base(script) == "telepy-ws.py" => match rest {
            [url] => ws(url),
            ["--tcp", _, url] => ws(url),
            _ => false,
        },
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Device,
    Shared,
    Gateway,
}

fn telepy_form(x: &Section, part: Part) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let keys_ok = x.keys.iter().all(|k| {
        let listed = sshcfg::CLIENT_CONFIG_KEYWORDS.iter().any(|w| w.eq_ignore_ascii_case(k)) || (part == Part::Gateway && k == "serveraliveinterval");
        let ok = listed && !seen.contains(&k.as_str());
        seen.push(k);
        ok
    });
    // ProxyCommand：裝置與 shared 只會是 `ssh -W %h:%p <host>`（`jump` 已經讀出來了），伺服器那一跳只會是 telepy 的
    // 載具。/ ProxyCommand: devices and shared blocks only ever have `ssh -W %h:%p <host>` (already read as `jump`), the
    // server hop only telepy's carrier.
    let proxy = option(&x.options, "ProxyCommand");
    let proxy_ok = match (part, proxy) {
        (_, None) => true,
        (Part::Gateway, Some(p)) => carrier_form(&p.split_whitespace().collect::<Vec<_>>()),
        (_, Some(_)) => x.jump.is_some(),
    };
    // 值也要是 Telepy 寫的樣子：除了 ProxyCommand，每個值都是一個字；固定的那幾個就是那個值。/ The values must look
    // like Telepy's too: apart from ProxyCommand every value is one word, and the fixed ones hold exactly that value.
    let one = |k: &str| x.arity.iter().find(|(a, _)| a == k).is_some_and(|(_, n)| *n == 1);
    let values_ok = x.options.iter().filter(|(k, _)| k != "proxycommand").all(|(k, v)| {
        one(k)
            && match k.as_str() {
                "compression" => v == "yes",
                "userknownhostsfile" => v == LAPTOP_KNOWN_HOSTS,
                // 裝置只會是 yes / accept-new，伺服器那一跳只會是 yes / no。/ A device only ever has yes / accept-new, the
                // server hop yes / no.
                "stricthostkeychecking" => matches!((part, v.as_str()), (Part::Gateway, "yes" | "no") | (Part::Device | Part::Shared, "yes" | "accept-new")),
                "port" => v.chars().all(|c| c.is_ascii_digit()),
                "serveraliveinterval" => v == "30",
                "user" if part == Part::Gateway => v == "telepy",
                _ => true,
            }
    });
    !x.includes && keys_ok && proxy_ok && values_ok
}

/// 產生的區塊裡 known_hosts 的路徑（後端的 `LAPTOP_KNOWN_HOSTS`）。/ The known_hosts path the generated blocks use
/// (the backend's `LAPTOP_KNOWN_HOSTS`).
const LAPTOP_KNOWN_HOSTS: &str = "~/.ssh/telepy_known_hosts";

fn sections(lines: &[&str]) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for raw in lines {
        let Some(Some((key, args))) = crate::tidy::lex_line(raw) else { continue };
        if key == "host" || key == "match" {
            out.push(Section { names: if key == "host" { args } else { Vec::new() }, ..Default::default() });
            continue;
        }
        let Some(cur) = out.last_mut() else { continue };
        cur.keys.push(key.clone());
        if key == "include" {
            cur.includes = true;
        }
        if (key == "proxyjump" || key == "proxycommand") && !cur.proxy_seen {
            cur.proxy_seen = true;
            // 只認 Telepy 自己寫的那兩種：一跳的 `ProxyJump`，或一字不差的 `ProxyCommand ssh -W %h:%p <host>`。多跳、
            // 多了選項的 ssh（`-p`、`-J`…）實際走哪裡就不一定是那個區塊——證明不了。/ Only the two forms Telepy writes: a
            // one-hop `ProxyJump`, or exactly `ProxyCommand ssh -W %h:%p <host>`. Several hops, or ssh with more options
            // (`-p`, `-J`…), may really go elsewhere — unproven.
            cur.jump = if key == "proxyjump" {
                let hops: Vec<&str> = args.iter().flat_map(|a| a.split(',')).filter(|h| !h.is_empty()).collect();
                match hops.as_slice() {
                    [one] if !one.eq_ignore_ascii_case("none") => Some(hop(one)),
                    _ => None,
                }
            } else {
                match args.as_slice() {
                    [ssh, w, target, host] if ssh == "ssh" && w == "-W" && target == "%h:%p" => Some((host.clone(), None)),
                    _ => None,
                }
            };
        }
        if !cur.options.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) {
            cur.arity.push((key.clone(), args.len()));
            cur.options.push((key, args.join(" ")));
        }
    }
    out
}

fn view(text: &str) -> View {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare = |i: usize| lines.get(i).map(|l| l.trim_end_matches(['\n', '\r'])).unwrap_or_default();
    let mut blocks = Vec::new();
    let mut inside = vec![false; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if let Some(name) = bare(i).strip_prefix("# >>> telepy ").and_then(|r| r.strip_suffix(" >>>")) {
            let close = format!("# <<< telepy {name} <<<");
            let end = (i.saturating_add(1)..lines.len()).take_while(|j| !bare(*j).starts_with("# >>> telepy ")).find(|j| bare(*j) == close);
            if let Some(end) = end {
                let body: Vec<&str> = lines.get(i.saturating_add(1)..end).unwrap_or_default().to_vec();
                let stray = body.iter().map(|l| crate::tidy::lex_line(l)).take_while(|l| !matches!(l, Some(Some((k, _))) if k == "host" || k == "match")).any(|l| !matches!(l, Some(None)));
                blocks.push(Block { name: name.to_string(), start: i, end, sections: sections(&body), stray });
                for slot in inside.iter_mut().take(end.saturating_add(1)).skip(i) {
                    *slot = true;
                }
                i = end.saturating_add(1);
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    let outside: Vec<&str> = lines.iter().zip(&inside).filter(|(_, x)| !**x).map(|(l, _)| *l).collect();
    let mut hand: Vec<String> = Vec::new();
    for n in sections(&outside).into_iter().flat_map(|s| s.names) {
        if !hand.contains(&n) {
            hand.push(n);
        }
    }
    View { blocks, hand }
}

/// 一段文字裡（`skip` 那些行以外）提到的主機。/ The hosts a text names, outside the `skip` line ranges.
fn named_in(text: &str, skip: &[(usize, usize)]) -> Vec<String> {
    text.split_inclusive('\n')
        .enumerate()
        .filter(|(i, _)| !skip.iter().any(|(a, z)| i >= a && i <= z))
        .filter_map(|(_, l)| crate::tidy::lex_line(l).flatten())
        .flat_map(|(k, a)| if k == "host" || k == "match" { Vec::new() } else { refs_of(&k, &a) })
        .collect()
}

/// 一段文字用到（引用）的每個主機名字：`ProxyJump` / `ProxyCommand` 的參數。被引用的名字不能拿去用——引用它的人會改走
/// 那個新區塊。/ Every host name a text uses (references): `ProxyJump` / `ProxyCommand` arguments. A referenced name is
/// not free — whoever references it would start using the new block.
pub fn references(text: &str) -> Vec<String> {
    named_in(text, &[])
}

fn endpoint_of(options: &[(String, String)]) -> (String, String) {
    (option(options, "HostName").unwrap_or_default().to_string(), option(options, "Port").unwrap_or("22").to_string())
}

/// 這台伺服器的 SSH 端點：伺服器區塊的 `HostName` 與 `Port`。/ This server's SSH endpoint: the server block's
/// `HostName` and `Port`.
pub fn endpoint(gateway: &Stanza) -> (String, String) {
    endpoint_of(&gateway.options)
}

/// 一個檔裡的主機與它們的身分（見上面）。`endpoint` = 這台伺服器的 SSH 端點；不知道就什麼都證明不了（全部算其他）。
/// `foreign` = 別人的檔（另一個人的 telepy.d 檔、你自己 Include 的檔）：全部算其他。
/// The hosts of one file and their identities (see above). `endpoint` = this server's SSH endpoint; unknown, nothing
/// can be proven (all other). `foreign` = someone else's file (another person's telepy.d file, a file you include
/// yourself): all other.
pub fn hosts_in(file: usize, text: &str, server: &str, endpoint: Option<&(String, String)>, foreign: bool) -> Vec<Host> {
    let v = view(text);
    let single = |b: &Block, part: Part| !b.stray && matches!(b.sections.as_slice(), [s] if s.names == [b.name.clone()] && telepy_form(s, part));
    let gateway_ok = |name: &str| {
        v.blocks.iter().filter(|b| b.name == name && single(b, Part::Gateway)).any(|b| endpoint.is_some_and(|e| b.sections.first().is_some_and(|s| endpoint_of(&s.options) == *e)))
    };
    let mut out: Vec<Host> = Vec::new();
    let mut gateways: Vec<String> = Vec::new();
    for b in v.blocks.iter().filter(|b| !b.name.contains(' ')) {
        let proven = if foreign || server.is_empty() || !single(b, Part::Device) {
            None
        } else {
            // 裝置的選項：自己的，再加上列了它的 `shared` 區塊的（網頁的精簡格式）。/ A device's options: its own, then
            // those of a `shared` block listing it (the web's compact form).
            let mut own = b.sections.first().cloned().unwrap_or_default();
            // 只借它自己那台伺服器的 `shared` 區塊：自己有跳板就是 `shared <跳板>`；自己沒有，列了它的 shared 只能有
            // 一個，多於一個就證明不了。/ Borrow only from its own server's `shared` block: with a jump of its own that is
            // `shared <jump>`; without one, exactly one shared block may list it, more = unproven.
            let listing: Vec<&Block> = v.blocks.iter().filter(|s| s.name.starts_with("shared ") && s.sections.iter().any(|x| x.names.contains(&b.name))).collect();
            let chosen: Option<&Block> = match &own.jump {
                Some((j, _)) => listing.iter().copied().find(|s| s.name == format!("shared {j}")),
                None if listing.len() == 1 => listing.first().copied(),
                None => None,
            };
            // 借來的 shared 區塊也要是 Telepy 寫的樣子（沒有 Include、沒有多出來的行）。/ A borrowed shared block must
            // look like Telepy's too (no Include, no stray lines).
            // 列了它的每一個 shared 區塊都要是 Telepy 的樣子（移除時每一個都會動到）。/ Every shared block listing it must
            // look like Telepy's (removal touches each of them).
            let clean = listing.iter().all(|sh| !sh.stray && sh.sections.iter().all(|x| telepy_form(x, Part::Shared)));
            if let Some(sh) = chosen.filter(|_| clean) {
                for x in sh.sections.iter().filter(|x| x.names.contains(&b.name)) {
                    for (k, val) in &x.options {
                        if !own.options.iter().any(|(y, _)| y == k) {
                            own.options.push((k.clone(), val.clone()));
                        }
                    }
                    if !own.proxy_seen {
                        own.proxy_seen = x.proxy_seen;
                        own.jump = x.jump.clone();
                    }
                }
            }
            let port_ok = |p: &Option<String>| p.as_ref().is_none_or(|p| endpoint.is_some_and(|e| e.1 == *p));
            match (tunnel_in(&own.options, server), &own.jump) {
                (Some(tunnel), Some((j, port))) if clean && gateway_ok(j) && port_ok(port) => Some((tunnel, option(&own.options, "User").map(unquote), j.clone())),
                _ => None,
            }
        };
        match proven {
            Some((tunnel, user, via)) => {
                if !gateways.contains(&via) {
                    gateways.push(via.clone());
                }
                out.push(Host { file, alias: b.name.clone(), role: Role::Device { tunnel, user }, block: Some((b.start, b.end)), via: Some(via), jump: None });
            }
            // 證明不了：區塊裡每個名字都算其他（塞了別的 Host 的也一樣佔著那些名字）。/ Unproven: every name in the
            // block is other (a block stuffed with another Host holds those names too).
            None => {
                // 跳板：自己的，或列了它的 shared 區塊的。/ The jump: its own, or a listing shared block's.
                let shared_jump = v.blocks.iter().filter(|s| s.name.starts_with("shared ")).flat_map(|s| s.sections.iter()).filter(|s| s.names.contains(&b.name)).find_map(|s| s.jump.clone());
                for x in &b.sections {
                    for n in &x.names {
                        let jump = x.jump.clone().or_else(|| shared_jump.clone()).map(|(j, _)| j);
                        out.push(Host { file, alias: n.clone(), role: Role::Other, block: Some((b.start, b.end)), via: None, jump });
                    }
                }
            }
        }
    }
    for h in out.iter_mut().filter(|h| h.role == Role::Other && gateways.contains(&h.alias)) {
        h.role = Role::Gateway;
    }
    // `shared` 區塊列的名字：不是這個區塊自己那台伺服器的裝置的（沒有自己的區塊、或屬於別台），ssh 一樣讀得到，
    // 佔著名字。/ Names a `shared` block lists that aren't devices of that block's own server (no block of their own,
    // or another server's): ssh reads them all the same, so they hold their names.
    for b in v.blocks.iter().filter(|b| b.name.starts_with("shared ")) {
        let owner = b.name.trim_start_matches("shared ");
        for n in b.sections.iter().flat_map(|x| x.names.iter()) {
            let its_own = out.iter().any(|h| h.alias == *n && h.via.as_deref() == Some(owner));
            if !its_own {
                out.push(Host { file, alias: n.clone(), role: Role::Other, block: None, via: None, jump: None });
            }
        }
    }
    // 其他標記區塊（`include …` 之類）裡被塞進去的 Host 一樣佔名。/ A Host slipped into any other marked block
    // (`include …` and the like) holds its name all the same.
    for n in v.blocks.iter().filter(|b| b.name.contains(' ') && !b.name.starts_with("shared ")).flat_map(|b| b.sections.iter()).flat_map(|x| x.names.iter()) {
        out.push(Host { file, alias: n.clone(), role: Role::Other, block: None, via: None, jump: None });
    }
    for n in v.hand {
        out.push(Host { file, alias: n, role: Role::Other, block: None, via: None, jump: None });
    }
    out
}

/// 想寫進新檔的一個裝置。/ A device wanted in the new file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub alias: String,
    pub tunnel: i64,
    pub user: Option<String>,
}

/// 舊主機怎麼辦。/ What to do with older hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Older {
    Replace,
    Delete,
    Keep,
}

/// 一個想要的裝置為什麼沒寫。/ Why a wanted device wasn't written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// 名字是其他的（手寫、別台伺服器、別人的檔）。/ The name is an other's.
    Taken,
    /// 名字被留著的舊主機佔住。/ The name is held by an older host that stays.
    Older,
    /// 另一條通道也要這個名字，而它拿到了。/ Another tunnel wants the name too and got it.
    Clash(usize),
}

/// 規劃的結果：每個想要的裝置寫不寫（`None` = 寫），要拿掉哪些舊主機（`hosts` 的索引）。
/// The plan: for each wanted device whether it is written (`None` = written), and which older hosts go (indices
/// into `hosts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub skip: Vec<Option<Skip>>,
    pub remove: Vec<usize>,
}

fn same(h: &Host, w: &Want) -> bool {
    matches!(&h.role, Role::Device { tunnel, user: Some(u) } if *tunnel == w.tunnel && w.user.as_deref().map(unquote).as_deref() == Some(u.as_str()))
}

/// 規劃（見上面的規則）。`ours` = 新檔是哪個檔：它整份重寫，只拿來決定同名時誰優先。
/// Plan it (the rules above). `ours` = which file the new one is: rewritten whole, it only decides who keeps a name.
pub fn plan(hosts: &[Host], ours: usize, wants: &[Want], policy: Older) -> Plan {
    let older: Vec<usize> = hosts.iter().enumerate().filter(|(_, h)| h.file != ours && matches!(h.role, Role::Device { .. })).map(|(i, _)| i).collect();
    let others: Vec<&str> = hosts.iter().filter(|h| h.file != ours && !matches!(h.role, Role::Device { .. })).map(|h| h.alias.as_str()).collect();
    // 原本持有名字的：新檔裡的，以及別的檔裡 S 的舊主機。/ Who held a name before: the new file's hosts, and S's
    // older hosts in other files.
    let previous: Vec<&Host> = hosts.iter().filter(|h| h.file == ours || matches!(h.role, Role::Device { .. })).collect();
    let mut remove: Vec<usize> = match policy {
        Older::Keep => Vec::new(),
        Older::Delete => older.clone(),
        Older::Replace => older.iter().copied().filter(|i| hosts.get(*i).is_some_and(|h| wants.iter().any(|w| same(h, w)))).collect(),
    };
    loop {
        let mut skip: Vec<Option<Skip>> = vec![None; wants.len()];
        let mut owner: Vec<(&str, usize)> = Vec::new();
        for (i, w) in wants.iter().enumerate() {
            let held_by_older = older.iter().any(|o| !remove.contains(o) && hosts.get(*o).is_some_and(|h| h.alias == w.alias));
            let reason = if others.contains(&w.alias.as_str()) {
                Some(Skip::Taken)
            } else if held_by_older {
                Some(Skip::Older)
            } else {
                None
            };
            if let Some(r) = reason {
                if let Some(slot) = skip.get_mut(i) {
                    *slot = Some(r);
                }
                continue;
            }
            // 名字的主人：先看留在別的檔、佔著這個名字的 S 舊主機（只有它的身分能取代它），再看新檔原本的。
            // Who owns the name: first an older S host holding it in another file (only its identity can replace it),
            // then the new file's.
            let held_by = |h: &&Host| h.alias == w.alias && h.file != ours && matches!(h.role, Role::Device { .. });
            let older_holds = previous.iter().any(held_by);
            let had = if older_holds { previous.iter().any(|h| held_by(h) && same(h, w)) } else { previous.iter().any(|h| h.alias == w.alias && same(h, w)) };
            match owner.iter_mut().find(|(a, _)| *a == w.alias) {
                None => owner.push((&w.alias, i)),
                Some(slot) if had => {
                    let lost = slot.1;
                    slot.1 = i;
                    if let Some(s) = skip.get_mut(lost) {
                        *s = Some(Skip::Clash(i));
                    }
                }
                Some(slot) => {
                    let won = slot.1;
                    if let Some(s) = skip.get_mut(i) {
                        *s = Some(Skip::Clash(won));
                    }
                }
            }
        }
        if policy != Older::Replace {
            return Plan { skip, remove };
        }
        // 換掉的舊主機，它的身分要真的寫進去了；沒寫進去的就留著，再算一次。/ A replaced older host's identity must
        // really be written; one that isn't stays, and it is worked out again.
        let keep: Vec<usize> = remove
            .iter()
            .copied()
            .filter(|i| hosts.get(*i).is_some_and(|h| wants.iter().zip(&skip).any(|(w, s)| s.is_none() && same(h, w))))
            .collect();
        if keep.len() == remove.len() {
            return Plan { skip, remove };
        }
        remove = keep;
    }
}

/// 照規劃改 ssh 讀的那些檔（`texts[i]` = 檔 i），照身分動手：
/// 1. 拿掉要走的裝置的標記區塊，以及它所屬伺服器的 `shared` 區塊裡它的名字（同一個檔）；
/// 2. S 的伺服器區塊（同一個檔、同一個 SSH 端點才算）在其他讀得到的檔裡都沒有一行再提到時也走。新檔（`ours`）整份
///    重寫、有自己的伺服器區塊，它的行不算「提到」，也不在這裡改。
///
/// 回傳每個檔的新內容；呼叫的一方只寫它管的那幾個。
///
/// Apply the plan to the files ssh reads (`texts[i]` = file i), acting on identities:
/// 1. the marked blocks of the devices that go, and their names in their own server's `shared` block (same file);
/// 2. an S server block (same file, same SSH endpoint) goes too once no line in the other files read names it. The
///    new file (`ours`) is rewritten whole with a server block of its own: its lines don't count, and it isn't changed
///    here.
///
/// Returns every file's new text; the caller writes only the ones it manages.
pub fn apply(texts: &[String], ours: usize, hosts: &[Host], remove: &[usize], endpoint: Option<&(String, String)>) -> Vec<String> {
    let cut = |text: &str, ranges: &[(usize, usize)]| -> String {
        text.split_inclusive('\n').enumerate().filter(|(i, _)| !ranges.iter().any(|(a, z)| i >= a && i <= z)).map(|(_, l)| l).collect()
    };
    if remove.is_empty() {
        return texts.to_vec();
    }
    let gone: Vec<&Host> = remove.iter().filter_map(|i| hosts.get(*i)).collect();
    let mut out: Vec<String> = texts
        .iter()
        .enumerate()
        .map(|(f, t)| {
            let here: Vec<&&Host> = gone.iter().filter(|h| h.file == f).collect();
            let ranges: Vec<(usize, usize)> = here.iter().filter_map(|h| h.block).collect();
            let mut t = cut(t, &ranges);
            let mut vias: Vec<&str> = here.iter().filter_map(|h| h.via.as_deref()).collect();
            vias.dedup();
            for via in vias {
                let names: Vec<String> = here.iter().filter(|h| h.via.as_deref() == Some(via)).map(|h| h.alias.clone()).collect();
                t = sshcfg::release_shared(&t, &names, via);
            }
            t
        })
        .collect();
    let Some(ep) = endpoint else { return out };
    let gateways: Vec<(usize, String)> = hosts.iter().filter(|h| h.role == Role::Gateway && h.file != ours).map(|h| (h.file, h.alias.clone())).collect();
    for (f, g) in gateways {
        let Some(text) = out.get(f) else { continue };
        let v = view(text);
        let Some(b) = v.blocks.iter().find(|b| b.name == g && !b.stray && matches!(b.sections.as_slice(), [s] if s.names == [g.clone()] && telepy_form(s, Part::Gateway) && endpoint_of(&s.options) == *ep)) else { continue };
        let range = (b.start, b.end);
        let used = out.iter().enumerate().filter(|(i, _)| *i != ours).any(|(i, t)| named_in(t, if i == f { std::slice::from_ref(&range) } else { &[] }).contains(&g));
        if !used {
            if let Some(t) = out.get_mut(f) {
                *t = cut(t, &[range]);
            }
        }
    }
    out
}

/// 別的區塊跳過去的那些別名（`ProxyCommand ssh -W … <別名>`、`ProxyJump <別名>`）：它們是伺服器區塊。這比看
/// `HostKeyAlias` 可靠——伺服器的網域本身可能就含 `-device-`。/ The aliases other blocks jump through (`ProxyCommand
/// ssh -W … <alias>`, `ProxyJump <alias>`): those are server blocks. More reliable than the `HostKeyAlias`, as a
/// server's domain may itself hold `-device-`.
pub fn jump_targets(stanzas: &[Stanza]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in stanzas {
        for (k, v) in &s.options {
            let target = if k.eq_ignore_ascii_case("ProxyCommand") && v.starts_with("ssh ") {
                v.split_whitespace().last()
            } else if k.eq_ignore_ascii_case("ProxyJump") {
                v.split_whitespace().next()
            } else {
                None
            };
            if let Some(t) = target.filter(|t| !out.iter().any(|o| o == t)) {
                out.push(t.to_string());
            }
        }
    }
    out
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

/// 裝置的身分：(通道 id, 帳號)。/ A device's identity: (tunnel id, account).
type Identity = (i64, Option<String>);

/// 比對兩份區塊，用身分（通道、帳號）而不是名字：同一個身分換了名字 = 改名。
/// Compare two sets of blocks by identity (tunnel, account), not by name: the same identity under another name = a rename.
pub fn changes(old_body: &str, new_body: &str, server: &str) -> Vec<Change> {
    let split = |body: &str| -> (Vec<Stanza>, Vec<(Stanza, Identity)>) {
        let mut servers = Vec::new();
        let mut devices = Vec::new();
        for s in sshcfg::parse_stanzas(body) {
            match tunnel_in(&s.options, server) {
                Some(t) => {
                    let user = option(&s.options, "User").map(unquote);
                    devices.push((s, (t, user)));
                }
                None => servers.push(s),
            }
        }
        (servers, devices)
    };
    let (old_srv, old_dev) = split(old_body);
    let (new_srv, new_dev) = split(new_body);
    let mut out = Vec::new();
    if old_srv.first().map(|s| &s.options) != new_srv.first().map(|s| &s.options) {
        out.push(Change::Server);
    }
    // 用身分配對：同一個身分、同一個名字 = 可能改了內容；換了名字 = 改名。名字互換也一樣正確。/ Paired by identity:
    // the same identity under the same name = maybe changed; under another name = renamed. Swapped names come out right too.
    let mut matched: Vec<usize> = Vec::new();
    for (n, id) in &new_dev {
        match old_dev.iter().position(|(_, oid)| oid == id) {
            Some(i) => {
                matched.push(i);
                match old_dev.get(i) {
                    Some((o, _)) if o.alias != n.alias => out.push(Change::Renamed(o.alias.clone(), n.alias.clone())),
                    Some((o, _)) if o.options != n.options => out.push(Change::Changed(n.alias.clone())),
                    _ => {}
                }
            }
            None => out.push(Change::Added(n.alias.clone())),
        }
    }
    for (i, (o, (t, _))) in old_dev.iter().enumerate() {
        if !matched.contains(&i) {
            out.push(Change::Removed(o.alias.clone(), Some(*t)));
        }
    }
    out
}

/// 從檔案的內容推回 S（`# alias` 那一行之前寫的檔）：裝置的 `HostKeyAlias` 去掉 `-device-<id>`，全部一樣才算。
/// S from a file's blocks (files written before the `# alias` line): the devices' `HostKeyAlias` without
/// `-device-<id>`, only when all agree.
pub fn infer_alias(body: &str) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    // 只看會跳的（裝置）：伺服器區塊自己的 HostKeyAlias 可能也含 `-device-`。/ Only blocks that jump (devices): a server
    // block's own HostKeyAlias may hold `-device-` too.
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    for s in sections(&lines).iter().filter(|s| s.jump.is_some()) {
        if let Some((prefix, id)) = option(&s.options, "HostKeyAlias").and_then(|v| v.rsplit_once("-device-")) {
            if id.parse::<i64>().is_ok() && !found.iter().any(|f| f == prefix) {
                found.push(prefix.to_string());
            }
        }
    }
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// 拿掉一條通道的區塊（看 `HostKeyAlias S-device-<id>`）。伺服器區塊留著。/ Drop a tunnel's blocks (by
/// `HostKeyAlias S-device-<id>`); the server block stays.
pub fn without_tunnel(body: &str, id: i64, server: &str) -> (String, Vec<String>) {
    let aliases: Vec<String> = sshcfg::parse_stanzas(body).into_iter().filter(|s| tunnel_in(&s.options, server) == Some(id)).map(|s| s.alias).collect();
    (sshcfg::strip_blocks(body, &aliases), aliases)
}

/// `Host` 行上的名字，照 ssh 的讀法（`tidy::lex_line`：`Host a b`、`Host=a`、引號）。`marked` = 也算 Telepy 標記區塊
/// 裡的（沒有結尾標記的區塊本來就算手寫的）。/ The names on `Host` lines the way ssh reads them (`tidy::lex_line`:
/// `Host a b`, `Host=a`, quotes). `marked` = count those inside Telepy's marked blocks too (a block without its
/// closing marker counts as hand-written anyway).
pub fn host_names(text: &str, marked: bool) -> Vec<String> {
    let v = view(text);
    let mut out = v.hand;
    if marked {
        for n in v.blocks.iter().flat_map(|b| b.sections.iter()).flat_map(|s| s.names.iter()) {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
    }
    out
}

/// `~/.ssh/config` 已經會讀 `telepy.d/*.conf` 了嗎（第一個 `Host` / `Match` 之前有那一行 `Include`）。
/// Whether `~/.ssh/config` already reads `telepy.d/*.conf` (that `Include` before the first `Host` / `Match`).
pub fn has_dir_include(config: &str, home: &str) -> bool {
    let home = home.replace('\\', "/");
    let ours = |p: &str| p == "telepy.d/*.conf" || p == "~/.ssh/telepy.d/*.conf" || p == format!("{}/.ssh/telepy.d/*.conf", home.trim_end_matches('/'));
    for raw in config.lines() {
        let Some(Some((key, args))) = crate::tidy::lex_line(raw) else { continue };
        if key == "host" || key == "match" {
            return false;
        }
        if key == "include" && args.iter().any(|w| ours(&w.replace('\\', "/"))) {
            return true;
        }
    }
    false
}

/// 最簡單的 glob（`*`、`?`），跟 ssh 的 Include 一樣比對檔名。/ The simplest glob (`*`, `?`), matched against a
/// file name as ssh's Include does.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    // 回溯比對：`*` 任意長度、`?` 一個字、`[abc]` / `[a-z]` / `[!a]` 一個字集。/ Backtracking: `*` any run, `?` one
    // character, `[abc]` / `[a-z]` / `[!a]` a character class.
    fn class(p: &[char], at: usize, c: char) -> Option<(bool, usize)> {
        let mut i = at.checked_add(1)?;
        let negate = matches!(p.get(i), Some('!') | Some('^'));
        if negate {
            i = i.checked_add(1)?;
        }
        let mut hit = false;
        let mut first = true;
        while let Some(&ch) = p.get(i) {
            if ch == ']' && !first {
                return Some((hit != negate, i.checked_add(1)?));
            }
            first = false;
            // POSIX 的字元類別：`[[:digit:]]` 之類。/ POSIX classes such as `[[:digit:]]`.
            if ch == '[' && p.get(i.checked_add(1)?) == Some(&':') {
                let rest: String = p.get(i.checked_add(2)?..).unwrap_or_default().iter().collect();
                if let Some((name, _)) = rest.split_once(":]") {
                    hit |= match name {
                        "alpha" => c.is_alphabetic(),
                        "digit" => c.is_ascii_digit(),
                        "alnum" => c.is_alphanumeric(),
                        "upper" => c.is_uppercase(),
                        "lower" => c.is_lowercase(),
                        "space" => c.is_whitespace(),
                        "punct" => c.is_ascii_punctuation(),
                        "xdigit" => c.is_ascii_hexdigit(),
                        "graph" => !c.is_whitespace() && !c.is_control(),
                        "print" => !c.is_control(),
                        "blank" => c == ' ' || c == '\t',
                        "cntrl" => c.is_control(),
                        _ => false,
                    };
                    i = i.checked_add(name.chars().count().checked_add(4)?)?;
                    continue;
                }
            }
            if p.get(i.checked_add(1)?) == Some(&'-') && p.get(i.checked_add(2)?).is_some_and(|e| *e != ']') {
                let hi = *p.get(i.checked_add(2)?)?;
                hit |= ch <= c && c <= hi;
                i = i.checked_add(3)?;
            } else {
                hit |= ch == c;
                i = i.checked_add(1)?;
            }
        }
        None
    }
    fn go(p: &[char], n: &[char], pi: usize, ni: usize, budget: &mut u32) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget = budget.saturating_sub(1);
        match p.get(pi) {
            None => ni == n.len(),
            Some('*') => (ni..=n.len()).any(|k| go(p, n, pi.saturating_add(1), k, budget)),
            Some('?') => ni < n.len() && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
            Some('[') => match (n.get(ni), n.get(ni).and_then(|c| class(p, pi, *c))) {
                (Some(_), Some((true, next))) => go(p, n, next, ni.saturating_add(1), budget),
                (Some(c), None) => *c == '[' && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
                _ => false,
            },
            Some(c) => n.get(ni) == Some(c) && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
        }
    }
    // 跟 ssh 的 glob 一樣：`.` 開頭的名字只有樣式也以 `.` 開頭才比得到。/ As ssh's glob: a name starting with `.`
    // matches only a pattern that starts with `.` too.
    if n.first() == Some(&'.') && p.first() != Some(&'.') {
        return false;
    }
    let mut budget = 100_000;
    go(&p, &n, 0, 0, &mut budget)
}

/// ssh 讀 `~/.ssh/config` 時可能讀到 `~/.ssh/telepy.conf` 嗎：任何一行 `Include`（`Host` / `Match` 底下的也算），引號（單、雙）
/// 拿掉、`#` 之後不算，`telepy.conf`、`~/.ssh/telepy.conf`、自己的家目錄的完整路徑，或比對得到它的 glob（`*.conf`）。
/// 跟網頁一致的 `sshcfg::has_include` 只決定要不要「加」那一行；這裡回答 ssh 實際讀不讀。
/// Whether ssh reading `~/.ssh/config` may reach `~/.ssh/telepy.conf`: any `Include` line (one under `Host` / `Match` too),
/// quotes (single or double) removed, nothing after a `#`, naming `telepy.conf`, `~/.ssh/telepy.conf`, the full path
/// in this home, or a glob that matches it (`*.conf`). `sshcfg::has_include`, kept in step with the web, only decides
/// whether to add that line; this answers whether ssh actually reads the file.
pub fn reads_telepy_conf(config: &str, home: &str) -> bool {
    let home = home.replace('\\', "/");
    let full = format!("{}/.ssh/{}", home.trim_end_matches('/'), sshcfg::INCLUDED_FILE);
    let prefix = format!("{}/.ssh/", home.trim_end_matches('/'));
    config.lines().filter_map(|raw| crate::tidy::lex_line(raw).flatten()).filter(|(k, _)| k == "include").flat_map(|(_, args)| args).any(|w| {
        let p = w.replace('\\', "/");
        let p = p.strip_prefix("~/.ssh/").or_else(|| p.strip_prefix(prefix.as_str())).map(str::to_string).unwrap_or(p);
        p == full || (!p.contains('/') && glob(&p, sshcfg::INCLUDED_FILE))
    })
}

/// 還沒引進來就把 [`INCLUDE_DIR_BLOCK`] 放在最上面。/ Put [`INCLUDE_DIR_BLOCK`] at the very top unless it is there.
pub fn add_dir_include(config: &str, home: &str) -> String {
    if has_dir_include(config, home) {
        return config.to_string();
    }
    // 檔案開頭的 BOM 留在最前面，換行照檔案原本的（Windows 的 CRLF）。/ A BOM stays first, and line ends follow the
    // file's own (Windows' CRLF).
    let (bom, rest) = config.strip_prefix('\u{feff}').map_or(("", config), |r| ("\u{feff}", r));
    let nl = if rest.contains("\r\n") { "\r\n" } else { "\n" };
    let block = INCLUDE_DIR_BLOCK.replace('\n', nl);
    if rest.is_empty() {
        format!("{bom}{block}")
    } else if rest.starts_with("# >>> telepy include ") {
        format!("{bom}{block}{rest}")
    } else {
        format!("{bom}{block}{nl}{rest}")
    }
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
        h.alias = "srv".into();
        h.all = true;
        h.tunnels = vec![
            Entry { id: 42, name: "office-pi".into(), accounts: Accounts::All },
            Entry { id: 43, name: "old box\twith\nlines".into(), accounts: Accounts::Ids(vec![7, 8]) },
        ];
        h.excluded = vec![(44, "lab".into())];
        h
    }

    /// 一個標記的裝置區塊。/ A marked device block.
    fn dev(alias: &str, via: &str, key: &str, user: &str) -> String {
        format!("# >>> telepy {alias} >>>\nHost {alias}\n    User {user}\n    HostKeyAlias {key}\n    ProxyCommand ssh -W %h:%p {via}\n# <<< telepy {alias} <<<\n")
    }

    fn gw(alias: &str) -> String {
        format!("# >>> telepy {alias} >>>\nHost {alias}\n    HostName h\n    HostKeyAlias telepy-h-22\n# <<< telepy {alias} <<<\n")
    }

    fn want(alias: &str, tunnel: i64, user: &str) -> Want {
        Want { alias: alias.into(), tunnel, user: Some(user.into()) }
    }

    /// 檔 0 = 新檔，1 = ~/.ssh/config，2 = telepy.conf，3 = 別人的 telepy.d 檔。/ File 0 = the new one, 1 =
    /// ~/.ssh/config, 2 = telepy.conf, 3 = another person's telepy.d file.
    fn ep() -> (String, String) {
        ("h".into(), "22".into())
    }

    fn state(files: &[&str]) -> Vec<Host> {
        files.iter().enumerate().flat_map(|(i, t)| hosts_in(i, t, "srv", Some(&ep()), i == 3)).collect()
    }

    /// 套用之後檔 `file` 的內容。/ File `file` after applying.
    fn applied(files: &[&str], hosts: &[Host], remove: &[usize], file: usize) -> String {
        let texts: Vec<String> = files.iter().map(|t| t.to_string()).collect();
        apply(&texts, 0, hosts, remove, Some(&ep())).get(file).cloned().unwrap_or_default()
    }

    fn removed(hosts: &[Host], p: &Plan) -> Vec<(usize, String)> {
        p.remove.iter().filter_map(|i| hosts.get(*i)).map(|h| (h.file, h.alias.clone())).collect()
    }

    #[test]
    fn a_file_reads_back_as_written_and_an_edit_is_seen() {
        let text = render(&header(), "# >>> telepy x >>>\nHost x\n    User pi\n# <<< telepy x <<<\n");
        let p = parse(&text).unwrap();
        assert!(p.intact, "{text}");
        assert_eq!(p.header.alias, "srv");
        assert_eq!(p.header.tunnels[1].name, "old box with lines", "a name is one line in the header");
        assert_eq!(p.header.tunnels[1].accounts, Accounts::Ids(vec![7, 8]));
        assert_eq!(p.header.excluded, vec![(44, "lab".to_string())]);
        assert_eq!((p.header.user_id, p.header.username.as_str(), p.header.via.as_str(), p.header.all), (3, "alice", "auto", true));
        assert!(p.body.starts_with("# >>> telepy x >>>"));
        assert_eq!(render(&p.header, &p.body), text, "render ∘ parse is stable");
        assert!(!parse(&text.replace("User pi", "User root")).unwrap().intact);
        assert!(!parse(&text.replace("scope all", "scope tunnels")).unwrap().intact);
        assert!(parse(&text.replace('\n', "\r\n")).unwrap().intact, "CRLF line ends don't count as an edit");
        assert!(!parse(&without_digest(&text).0).unwrap().intact);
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
    fn identities_come_from_the_host_key_alias_and_the_marker() {
        let text = format!(
            "{}{}{}{}Host hand\n    HostKeyAlias srv-device-9\n",
            gw("srv"),
            dev("pi", "srv", "srv-device-1", "pi"),
            dev("far", "other", "other-device-1", "pi"),
            dev("old", "srv", "", "pi").replace("    HostKeyAlias \n", "")
        );
        let roles: Vec<(String, Role)> = hosts_in(1, &text, "srv", Some(&ep()), false).into_iter().map(|h| (h.alias, h.role)).collect();
        assert_eq!(
            roles,
            vec![
                ("srv".into(), Role::Gateway),
                ("pi".into(), Role::Device { tunnel: 1, user: Some("pi".into()) }),
                ("far".into(), Role::Other),
                ("old".into(), Role::Other),
                ("hand".into(), Role::Other),
            ],
            "a copied block without the marker, another server's and an unproven one are all other"
        );
        // 網域本身含 -device-：伺服器 telepy-lab-device-22 的裝置 telepy-lab-device-22-device-5。/ A domain holding
        // -device-: server telepy-lab-device-22, its device telepy-lab-device-22-device-5.
        let s = "telepy-lab-device-22";
        let lab = format!("{}{}", gw(s).replace("telepy-h-22", s), dev("box", s, &format!("{s}-device-5"), "pi"));
        let roles: Vec<Role> = hosts_in(1, &lab, s, Some(&ep()), false).into_iter().map(|h| h.role).collect();
        assert_eq!(roles, vec![Role::Gateway, Role::Device { tunnel: 5, user: Some("pi".into()) }]);
        // 網頁的精簡格式：User 與 ProxyCommand 在 shared 區塊。/ The web's compact form: User and ProxyCommand in the shared block.
        let compact = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy shared srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n# <<< telepy pi <<<\n";
        let roles: Vec<Role> = hosts_in(1, &format!("{}{compact}", gw("srv")), "srv", Some(&ep()), false).into_iter().map(|h| h.role).collect();
        assert_eq!(roles, vec![Role::Gateway, Role::Device { tunnel: 1, user: Some("pi".into()) }, Role::Other], "nas, listed only by the shared block, holds its name");
        // 別人的檔：全部是其他。/ Another person's file: all other.
        assert!(hosts_in(3, &text, "srv", Some(&ep()), true).iter().all(|h| h.role == Role::Other));
        // 另一個 SSH 端點的伺服器（同一個 S）：它的裝置不是我們的。/ A server on another SSH endpoint (the same S): its
        // devices are not ours.
        let elsewhere = format!("{}{pi}", gw("srv").replace("HostName h", "HostName other-host"), pi = dev("pi", "srv", "srv-device-1", "pi"));
        assert!(hosts_in(1, &elsewhere, "srv", Some(&ep()), false).iter().all(|h| h.role == Role::Other));
        // 標記區塊裡多塞了一個手寫的 Host：整塊算其他。/ A marked block with a hand-written Host added: all of it is other.
        let stuffed = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi").replace("# <<< telepy pi <<<", "Host work\n    User me\n# <<< telepy pi <<<"));
        assert_eq!(hosts_in(1, &stuffed, "srv", Some(&ep()), false).iter().find(|h| h.alias == "pi").map(|h| h.role.clone()), Some(Role::Other));
        // 別台伺服器的伺服器區塊，HostKeyAlias 剛好像 S-device-2222：它不跳，不是裝置。/ Another server's server block
        // whose HostKeyAlias happens to read S-device-2222: it doesn't jump, so it is no device.
        let lookalike = "# >>> telepy x >>>\nHost x\n    HostName h\n    HostKeyAlias srv-device-2222\n# <<< telepy x <<<\n";
        assert_eq!(hosts_in(1, lookalike, "srv", Some(&ep()), false).first().map(|h| h.role.clone()), Some(Role::Other));
    }

    /// 每一列：(說明, 檔案, 想要的, 選擇, 預期的 skip, 預期拿掉的)。前幾輪審查找到的情況都在這裡。
    /// Each row: (what, files, wanted, choice, expected skips, expected removals). The cases earlier reviews found are here.
    #[test]
    fn the_plan_follows_one_set_of_rules() {
        let g = gw("srv");
        let pi1 = dev("pi", "srv", "srv-device-1", "pi");
        type Row<'a> = (&'a str, Vec<String>, Vec<Want>, Older, Vec<Option<Skip>>, Vec<(usize, &'a str)>);
        let rows: Vec<Row> = vec![
            ("replace: the same identity goes", vec![String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Replace, vec![None], vec![(1, "pi")]),
            ("keep: the older host keeps its name", vec![String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Keep, vec![Some(Skip::Older)], vec![]),
            ("delete: every older host of S goes", vec![String::new(), format!("{g}{pi1}{}", dev("vm", "srv", "srv-device-7", "x"))], vec![want("pi", 1, "pi")], Older::Delete, vec![None], vec![(1, "pi"), (1, "vm")]),
            (
                "same name, another tunnel: not a replacement",
                vec![String::new(), format!("{g}{}", dev("nas-root", "srv", "srv-device-2", "root"))],
                vec![want("nas-root", 1, "root")],
                Older::Replace,
                vec![Some(Skip::Older)],
                vec![],
            ),
            (
                "one name in two files for two tunnels: nothing is lost",
                vec![String::new(), format!("{g}{}", dev("box", "srv", "srv-device-2", "pi")), format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"))],
                vec![want("box", 1, "pi")],
                Older::Replace,
                vec![Some(Skip::Older)],
                vec![],
            ),
            (
                "a replacement whose name stays held: the older one stays too",
                vec![String::new(), format!("{g}{}{}", dev("box", "srv", "srv-device-1", "pi"), dev("box-pi", "srv", "srv-device-2", "pi"))],
                vec![want("box-pi", 1, "pi")],
                Older::Replace,
                vec![Some(Skip::Older)],
                vec![],
            ),
            (
                "a rename: the older name goes once the new one is written",
                vec![String::new(), format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"))],
                vec![want("box-pi", 1, "pi")],
                Older::Replace,
                vec![None],
                vec![(1, "box")],
            ),
            ("a hand-written Host takes the name", vec![String::new(), "Host='pi'\n    User me\n".into()], vec![want("pi", 1, "pi")], Older::Replace, vec![Some(Skip::Taken)], vec![]),
            (
                "another server's block of the same name: taken, never removed",
                vec![String::new(), format!("{g}{}", dev("pi", "other", "other-device-9", "pi"))],
                vec![want("pi", 1, "pi")],
                Older::Delete,
                vec![Some(Skip::Taken)],
                vec![],
            ),
            ("another person's telepy.d file: taken", vec![String::new(), String::new(), String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Delete, vec![Some(Skip::Taken)], vec![]),
            (
                "the older file's owner keeps its name and moves over",
                vec![String::new(), format!("{g}{}", dev("nas-root", "srv", "srv-device-2", "admin"))],
                vec![want("nas-root", 1, "root"), want("nas-root", 2, "admin")],
                Older::Replace,
                vec![Some(Skip::Clash(1)), None],
                vec![(1, "nas-root")],
            ),
            (
                "an older host with no User can't be proven the same: it stays",
                vec![String::new(), format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", ""))],
                vec![want("pi", 1, "pi")],
                Older::Replace,
                vec![Some(Skip::Older)],
                vec![],
            ),
        ];
        for (what, files, wants, policy, skip, remove) in rows {
            let refs: Vec<&str> = files.iter().map(String::as_str).collect();
            let hosts = state(&refs);
            let p = plan(&hosts, 0, &wants, policy);
            assert_eq!(p.skip, skip, "{what}");
            let want_removed: Vec<(usize, String)> = remove.iter().map(|(f, a)| (*f, a.to_string())).collect();
            assert_eq!(removed(&hosts, &p), want_removed, "{what}");
        }
    }

    #[test]
    fn files_are_read_the_way_ssh_reads_them() {
        // `Host=work` 塞進標記區塊：兩個 Host，整塊是其他，兩個名字都佔著。/ `Host=work` slipped into a marked block:
        // two Hosts, the whole block is other, holding both names.
        let stuffed = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi").replace("# <<< telepy pi <<<", "Host=work\n    User=me\n# <<< telepy pi <<<"));
        let hosts = hosts_in(1, &stuffed, "srv", Some(&ep()), false);
        let others: Vec<&str> = hosts.iter().filter(|h| h.role == Role::Other).map(|h| h.alias.as_str()).collect();
        assert!(others.contains(&"pi") && others.contains(&"work"), "{hosts:?}");
        // `Port=2222` 照樣讀得到：端點不同就不是這台。/ `Port=2222` is read too: another endpoint is not this server.
        let other_port = format!("{}{}", gw("srv").replace("    HostName h\n", "    HostName h\n    Port=2222\n"), dev("pi", "srv", "srv-device-1", "pi"));
        assert!(hosts_in(1, &other_port, "srv", Some(&ep()), false).iter().all(|h| h.role == Role::Other));
        // 沒有結尾的標記：後面手寫的 Host 照樣算名字。/ An unclosed marker: the hand-written Hosts after it still count.
        let open = "# >>> telepy x >>>\nHost x\nHost later\n    User me\n";
        assert_eq!(host_names(open, false), ["x", "later"]);
        // 不知道端點：什麼都證明不了。/ No endpoint known: nothing can be proven.
        let plain = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi"));
        assert!(hosts_in(1, &plain, "srv", None, false).iter().all(|h| h.role == Role::Other));
    }

    #[test]
    fn ssh_options_count_the_way_ssh_counts_them() {
        let g = gw("srv");
        let ep = ep();
        let role = |text: String| hosts_in(1, &format!("{g}{text}"), "srv", Some(&ep), false).into_iter().find(|h| h.alias == "pi").map(|h| h.role);
        // 第一個 ProxyCommand 算數：前面有 nc 就沒經過 S。/ The first ProxyCommand counts: an nc before it means no S.
        let nc = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh", "    ProxyCommand nc %h %p\n    ProxyCommand ssh");
        assert_eq!(role(nc), Some(Role::Other));
        // ProxyJump 指定了另一個 port：不是這個端點。/ A ProxyJump with another port: not this endpoint.
        let other_port = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump srv:2222");
        assert_eq!(role(other_port), Some(Role::Other));
        // Telepy 從不寫 ProxyJump：用它的區塊是改過的。/ Telepy never writes ProxyJump: a block using it was edited.
        let same_port = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump me@srv:22");
        assert_eq!(role(same_port), Some(Role::Other));
        // 多一行你自己的設定：改過了，整塊不碰（你加的 IdentityFile 不會被換掉）。/ One line of your own: edited, left
        // alone (the IdentityFile you added is never replaced).
        let mine = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    IdentityFile ~/.ssh/work\n");
        assert_eq!(role(mine), Some(Role::Other));
        // 值改過也一樣：多一個 known_hosts 路徑、Compression no。/ Edited values too: an extra known_hosts path,
        // Compression no.
        let two_files = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    UserKnownHostsFile ~/.ssh/telepy_known_hosts ~/.ssh/known_hosts\n");
        assert_eq!(role(two_files), Some(Role::Other));
        let no_compression = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Compression no\n");
        assert_eq!(role(no_compression), Some(Role::Other));
        let as_written = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Compression yes\n    UserKnownHostsFile ~/.ssh/telepy_known_hosts\n    StrictHostKeyChecking accept-new\n    Port 22\n");
        assert!(matches!(role(as_written), Some(Role::Device { .. })));
        let checking_off = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    StrictHostKeyChecking no\n");
        assert_eq!(role(checking_off), Some(Role::Other), "Telepy never writes `no` for a device");
        // 後端寫出帶引號的帳號（Windows 的 "John Doe"）：一個值，照樣是 Telepy 的。/ The backend writes a quoted account
        // (Windows' "John Doe"): one value, still Telepy's.
        let quoted = dev("pi", "srv", "srv-device-1", "\"John Doe\"");
        assert_eq!(role(quoted), Some(Role::Device { tunnel: 1, user: Some("John Doe".into()) }));
        // 不借別台伺服器的 shared：User 從自己那台的 shared 來。/ Never another server's shared: User comes from its own.
        let two = "# >>> telepy shared other >>>\nHost pi\n    User root\n# <<< telepy shared other <<<\n# >>> telepy shared srv >>>\nHost pi\n    User pi\n# <<< telepy shared srv <<<\n# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy pi <<<\n";
        assert_eq!(role(two.to_string()), Some(Role::Device { tunnel: 1, user: Some("pi".into()) }));
        // 而別台伺服器的 shared 列著 pi：這個名字也被它佔著，新檔不能再寫一個 pi。/ And another server's shared block
        // lists pi: the name is held by it too, so the new file may not write another pi.
        let hosts = hosts_in(1, &format!("{g}{two}"), "srv", Some(&ep), false);
        assert!(hosts.iter().any(|h| h.alias == "pi" && h.role == Role::Other));
        // `ProxyJump ssh://srv:22` 也是在用伺服器區塊。/ `ProxyJump ssh://srv:22` uses the server block too.
        assert!(named_in("Host db\n    ProxyJump ssh://me@srv:22\n", &[]).contains(&"srv".to_string()));
        // shared 區塊的 `Host=pi nas`：拿掉 pi 之後留下 nas。/ A shared block's `Host=pi nas`: nas stays once pi goes.
        let shared = "# >>> telepy shared srv >>>\nHost=\"pi\" nas\n    User pi\n# <<< telepy shared srv <<<\n";
        assert_eq!(sshcfg::release_shared(shared, &["pi".into()], "srv"), "# >>> telepy shared srv >>>\nHost nas\n    User pi\n# <<< telepy shared srv <<<\n");
        // 引號裡的空格是路徑的一部分。/ A space inside quotes is part of the path.
        assert!(!has_dir_include("Include \"work telepy.d/*.conf\"\n", "/home/a"));
        assert!(!reads_telepy_conf("Include \"work telepy.conf\"\n", "/home/a"));
        // 只認 Telepy 寫的格式：多了 -p、或多跳，就證明不了。/ Only the forms Telepy writes: an extra -p, or several hops, is unproven.
        let p2222 = dev("pi", "srv", "srv-device-1", "pi").replace("ssh -W %h:%p srv", "ssh -p 2222 -W %h:%p srv");
        assert_eq!(role(p2222), Some(Role::Other));
        let hops = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump srv,other:2222");
        assert_eq!(role(hops), Some(Role::Other));
        assert!(named_in("Host db\n    ProxyJump ssh://srv/\n", &[]).contains(&"srv".to_string()));
        // shared 裡列了、卻沒有自己區塊的名字也佔名。/ A name only a shared block lists holds it too.
        let only_shared = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n# <<< telepy shared srv <<<\n";
        assert!(hosts_in(1, only_shared, "srv", Some(&ep), false).iter().any(|h| h.alias == "nas" && h.role == Role::Other));
        // glob：字集與逐層。/ Globs: classes, and one path part at a time.
        assert!(glob("work[0-9].conf", "work7.conf") && !glob("work[!0-9].conf", "work7.conf") && glob("*.conf", "a.conf") && !glob("*.conf", "a.cfg"));
        assert!(glob("[[:digit:]]*.conf", "10-work.conf") && !glob("[[:digit:]]*.conf", "work.conf"));
        assert!(!glob("*.conf", ".old.conf") && glob(".*.conf", ".old.conf"), "a hidden file needs a pattern starting with a dot");
        // 區塊裡有 Include：不是 Telepy 寫的樣子。/ An Include inside the block: not how Telepy writes it.
        let included = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Include other.conf\n");
        assert_eq!(role(included), Some(Role::Other));
        // 第一個 Host 之前就有選項，或 shared 區塊裡有 Include：證明不了。/ Options before the first Host, or an Include
        // in the shared block: unproven.
        let stray = dev("pi", "srv", "srv-device-1", "pi").replace("# >>> telepy pi >>>\n", "# >>> telepy pi >>>\nInclude keys.conf\n");
        assert_eq!(role(stray), Some(Role::Other));
        let shared_inc = two.replace("    User pi\n# <<< telepy shared srv <<<", "    User pi\n    Include keys.conf\n# <<< telepy shared srv <<<");
        assert_eq!(role(shared_inc), Some(Role::Other));
        assert!(glob("[[:graph:]]*.conf", "10.conf") && glob("a[[:blank:]]b", "a b"));
        // 依角色檢查：裝置不會有 ServerAliveInterval；伺服器那一跳的 ProxyCommand 只會是 telepy 的載具。/ Checked per
        // part: a device never has ServerAliveInterval; the server hop's ProxyCommand is only ever telepy's carrier.
        let alive = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    ServerAliveInterval 60\n");
        assert_eq!(role(alive), Some(Role::Other));
        let nc_gw = format!("{}{}", gw("srv").replace("    HostName h\n", "    HostName h\n    ProxyCommand nc -X 5 -x corp:1080 %h %p\n"), dev("pi", "srv", "srv-device-1", "pi"));
        assert!(hosts_in(1, &nc_gw, "srv", Some(&ep), false).iter().all(|h| h.role == Role::Other));
        // 兩個 shared 都列了 pi、其中一個被改過：證明不了。/ Two shared blocks list pi, one of them edited: unproven.
        let overlap = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n# <<< telepy shared srv <<<\n# >>> telepy shared srv >>>\nHost pi box\n    IdentityFile ~/.ssh/work\n# <<< telepy shared srv <<<\n# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy pi <<<\n";
        assert_eq!(role(overlap.to_string()), Some(Role::Other));
        // HostKeyAlias 只是一樣的字，不是引用。/ A HostKeyAlias merely holds the same text; it is no reference.
        assert!(named_in("Host old\n    HostKeyAlias srv\n", &[]).is_empty());
        // 伺服器那一跳：只認 Telepy 寫的三種載具，自己的包裝腳本不算。/ The server hop: only Telepy's three carriers; a
        // wrapper of your own is not one.
        for (cmd, telepy) in [
            ("telepy _carrier --url wss://h/ws/gateway/ --tcp h:22 --prefer ssh --server https://h", true),
            ("/usr/local/bin/telepy _carrier --url wss://h/ws/gateway/ --server https://h", true),
            ("~/.ssh/telepy-carrier --tcp h:22 wss://h/ws/gateway/", true),
            ("python3 ~/.ssh/telepy-ws.py wss://h/ws/gateway/", true),
            ("~/.ssh/telepy-carrier-wrapper %h %p", false),
            ("telepy _carrier --url wss://h/ws/gateway/ --server https://h --then evil", false),
            ("sh -c 'telepy _carrier --url wss://h'", false),
        ] {
            assert_eq!(carrier_form(&cmd.split_whitespace().collect::<Vec<_>>()), telepy, "{cmd}");
        }
    }

    #[test]
    fn apply_acts_on_identities_not_names() {
        let g = gw("srv");
        // 兩個檔各有一個 box：一個是 S 的（要走），另一個經過別的伺服器、在 shared 區塊裡。後者的 shared 不能動。
        // Two files each hold a box: one is S's (going), the other goes through another server and sits in a shared
        // block. That shared block must stay as it is.
        let mine = format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"));
        let theirs = "# >>> telepy shared other >>>\nHost box\n    User root\n    ProxyCommand ssh -W %h:%p other\n# <<< telepy shared other <<<\n# >>> telepy box >>>\nHost box\n    HostKeyAlias other-device-2\n# <<< telepy box <<<\n".to_string();
        let hosts = state(&["", &mine, &theirs]);
        let p = plan(&hosts, 0, &[], Older::Delete);
        assert_eq!(removed(&hosts, &p), vec![(1, "box".to_string())]);
        assert_eq!(applied(&["", &mine, &theirs], &hosts, &p.remove, 2), theirs, "the other server's shared block is untouched");
        // 同名、但端點不同的標記區塊不是 S 的伺服器區塊：不拿。/ A marked block of the same name on another endpoint is
        // not S's server block: it stays.
        let lookalike = gw("srv").replace("HostName h", "HostName elsewhere");
        let hosts = state(&["", &mine, &lookalike]);
        let p = plan(&hosts, 0, &[], Older::Delete);
        let after = applied(&["", &mine, &lookalike], &hosts, &p.remove, 2);
        assert_eq!(after, lookalike);
        // `ProxyJump me@srv` 或多跳 `ProxyJump srv,bastion` 還在用：伺服器區塊留著。/ Still used through `ProxyJump me@srv`
        // or a hop list: the server block stays.
        for hand in ["Host db\n    ProxyJump me@srv\n", "Host db\n    ProxyJump=srv,bastion\n", "Host db\n    ProxyJump bastion,srv:22\n"] {
            let files = vec![String::new(), mine.clone(), hand.to_string()];
            let refs: Vec<&str> = files.iter().map(String::as_str).collect();
            let hosts = state(&refs);
            let p = plan(&hosts, 0, &[], Older::Delete);
            assert!(applied(&refs, &hosts, &p.remove, 1).contains("Host srv"), "{hand}");
        }
    }

    #[test]
    fn a_name_stays_with_the_identity_that_had_it() {
        // 新檔原本 nas-root = 通道 2；通道 1 多了 root 帳號也想要這個名字。/ The file had nas-root = tunnel 2; tunnel 1
        // gained a root account and wants the name too.
        let ours = format!("{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-2", "admin"));
        let hosts = state(&[&ours]);
        let wants = vec![want("nas-pi", 1, "pi"), want("nas-root", 1, "root"), want("nas-root", 2, "admin")];
        let p = plan(&hosts, 0, &wants, Older::Replace);
        assert_eq!(p.skip, vec![None, Some(Skip::Clash(2)), None]);
        // 新檔原本的主人（通道 2）與舊檔佔著名字的（通道 1）都要 nas-root：舊檔的那個只能由自己的身分取代，所以通道 1
        // 拿到；一次就收斂。/ The new file's owner (tunnel 2) and the older file's holder (tunnel 1) both want nas-root:
        // the older one can only be replaced by its own identity, so tunnel 1 gets it; settled in one run.
        let older = format!("{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-1", "root"));
        let hosts = state(&[&ours, &older]);
        let p = plan(&hosts, 0, &[want("nas-root", 1, "root"), want("nas-root", 2, "admin")], Older::Replace);
        assert_eq!((p.skip.clone(), removed(&hosts, &p)), (vec![None, Some(Skip::Clash(0))], vec![(1, "nas-root".to_string())]));
        // 沒有記錄：先來的。/ No record: the first.
        let p = plan(&[], 0, &wants, Older::Replace);
        assert_eq!(p.skip, vec![None, None, Some(Skip::Clash(1))]);
    }

    #[test]
    fn applying_removes_only_what_the_plan_says_and_a_second_plan_is_empty() {
        let g = gw("srv");
        let config = format!("# mine\nHost work\n    User me\n{g}{}{}{}", dev("pi", "srv", "srv-device-1", "pi"), dev("vm", "srv", "srv-device-7", "x"), dev("pi2", "other", "other-device-1", "pi"));
        let files = vec![String::new(), config.clone()];
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        let hosts = state(&refs);
        let wants = vec![want("pi", 1, "pi")];
        let p = plan(&hosts, 0, &wants, Older::Replace);
        let after = applied(&["", &config], &hosts, &p.remove, 1);
        assert!(!after.contains("Host pi\n") && after.contains("Host vm") && after.contains("Host srv") && after.contains("Host pi2") && after.contains("Host work"), "{after}");
        // 新檔寫好、舊的拿掉之後再規劃一次：什麼都不用做（中斷後重跑也一樣收斂）。/ Planned again once the new file is
        // written and the older one gone: nothing to do (a rerun after an interruption converges the same way).
        let ours = format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi"));
        let refs2 = vec![ours.as_str(), after.as_str()];
        let hosts2 = state(&refs2);
        let p2 = plan(&hosts2, 0, &wants, Older::Replace);
        assert_eq!((p2.skip, p2.remove), (vec![None], vec![]));
        // 只做了一半（舊的還在、新檔已寫）：同一個答案。/ Half done (older still there, new file written): the same answer.
        let refs3 = vec![ours.as_str(), config.as_str()];
        let hosts3 = state(&refs3);
        let p3 = plan(&hosts3, 0, &wants, Older::Replace);
        assert_eq!(removed(&hosts3, &p3), vec![(1, "pi".to_string())]);
        // 全部刪掉：伺服器區塊沒人用了也走；別台的留著。/ Delete all: the server block goes once unused; another server's stays.
        let all = plan(&hosts, 0, &wants, Older::Delete);
        let gone = applied(&["", &config], &hosts, &all.remove, 1);
        assert!(!gone.contains("Host srv\n") && !gone.contains("Host vm") && gone.contains("Host pi2") && gone.contains("Host work"), "{gone}");
        // 新檔自己也經過同名的伺服器區塊：它的行不算「提到」，舊的照樣走。/ The new file goes through a server block of
        // the same name too: its lines don't count, the older one still goes.
        let ours = format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi"));
        let hosts = state(&[&ours, &config]);
        let all = plan(&hosts, 0, &wants, Older::Delete);
        let gone = applied(&[&ours, &config], &hosts, &all.remove, 1);
        assert!(!gone.contains("Host srv\n") && gone.contains("Host pi2"), "{gone}");
    }

    #[test]
    fn the_compact_form_and_the_legacy_alias_are_handled_alike() {
        let compact = "# >>> telepy shared srv >>>\nHost pi nas\n    ProxyCommand ssh -W %h:%p srv\n    User pi\n# <<< telepy shared srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n# <<< telepy pi <<<\n\
# >>> telepy nas >>>\nHost nas\n    HostKeyAlias srv-device-2\n# <<< telepy nas <<<\n";
        let text = format!("{}{compact}", gw("srv"));
        let hosts = state(&["", &text]);
        let p = plan(&hosts, 0, &[want("pi", 1, "pi")], Older::Replace);
        let after = applied(&["", &text], &hosts, &p.remove, 1);
        assert!(!after.contains("Host pi\n") && after.contains("Host nas\n") && after.contains("Host srv"), "{after}");
        // 舊版的共用伺服器別名：一樣是 S 的伺服器區塊。/ The old shared server alias: S's server block all the same.
        let legacy = format!("{}{}", gw("telepy-ssh-server"), dev("pi", "telepy-ssh-server", "srv-device-1", "pi"));
        let hosts = state(&["", &legacy]);
        assert_eq!(hosts.first().map(|h| h.role.clone()), Some(Role::Gateway));
        let p = plan(&hosts, 0, &[], Older::Delete);
        assert!(applied(&["", &legacy], &hosts, &p.remove, 1).trim().is_empty());
        // 另一個檔裡手寫的一行還經過舊的伺服器區塊：它留著。/ A hand-written line in another file still goes through
        // the old server block: it stays.
        let mine = "Host db\n    ProxyJump telepy-ssh-server\n".to_string();
        let hosts = state(&["", &mine, &legacy]);
        let p = plan(&hosts, 0, &[], Older::Delete);
        let after = applied(&["", &mine, &legacy], &hosts, &p.remove, 2);
        assert!(after.contains("Host telepy-ssh-server") && !after.contains("Host pi"), "{after}");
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

    #[test]
    fn changes_are_told_by_identity() {
        let old = "Host srv\n    HostKeyAlias telepy-h\n    Port 22\nHost pi\n    HostKeyAlias srv-device-42\n    User pi\nHost nas\n    HostKeyAlias srv-device-43\n    User a\nHost vm\n    HostKeyAlias srv-device-44\n";
        let new = "Host srv\n    HostKeyAlias telepy-h\n    Port 2222\nHost pi\n    HostKeyAlias srv-device-42\n    User pi\n    Port 2\nHost nas-box\n    HostKeyAlias srv-device-43\n    User a\nHost cam\n    HostKeyAlias srv-device-45\n";
        assert_eq!(
            changes(old, new, "srv"),
            vec![Change::Server, Change::Changed("pi".into()), Change::Renamed("nas".into(), "nas-box".into()), Change::Added("cam".into()), Change::Removed("vm".into(), Some(44))]
        );
        assert!(changes(new, new, "srv").is_empty());
        // 兩條通道互換名字：兩筆改名。/ Two tunnels swap names: two renames.
        let a = "Host x\n    HostKeyAlias srv-device-1\nHost y\n    HostKeyAlias srv-device-2\n";
        let b = "Host y\n    HostKeyAlias srv-device-1\nHost x\n    HostKeyAlias srv-device-2\n";
        assert_eq!(changes(a, b, "srv"), vec![Change::Renamed("x".into(), "y".into()), Change::Renamed("y".into(), "x".into())]);
        let jumping = "Host srv\n    HostKeyAlias telepy-lab-device-22\nHost x\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n";
        assert_eq!(infer_alias(jumping), Some("srv".into()), "the server block's own -device- alias is not a device");
        assert_eq!(infer_alias("Host x\n    HostKeyAlias a-device-1\n    ProxyJump a\nHost y\n    HostKeyAlias b-device-2\n    ProxyJump b\n"), None, "two servers: no guess");
    }

    #[test]
    fn the_include_goes_on_top_once_and_keeps_the_file_as_it_was() {
        let home = "/home/a";
        assert_eq!(add_dir_include("", home), INCLUDE_DIR_BLOCK);
        let with_conf = format!("{}\nHost work\n", sshcfg::INCLUDE_BLOCK);
        let added = add_dir_include(&with_conf, home);
        assert!(added.starts_with(&format!("{INCLUDE_DIR_BLOCK}{}", sshcfg::INCLUDE_BLOCK)), "{added}");
        assert_eq!(add_dir_include(&added, home), added);
        assert_eq!(add_dir_include("Host a\n", home), format!("{INCLUDE_DIR_BLOCK}\nHost a\n"));
        // BOM 留在最前面，CRLF 的檔加的也是 CRLF。/ A BOM stays first; a CRLF file gets CRLF.
        let win = add_dir_include("\u{feff}Host a\r\n", home);
        assert!(win.starts_with("\u{feff}# >>> telepy include telepy.d >>>\r\nInclude telepy.d/*.conf\r\n") && win.ends_with("\r\nHost a\r\n"), "{win:?}");
        assert!(has_dir_include("Include ~/.ssh/telepy.d/*.conf\nHost a\n", home));
        assert!(has_dir_include("Include \"/home/a/.ssh/telepy.d/*.conf\"\n", home));
        assert!(!has_dir_include("Include /home/b/.ssh/telepy.d/*.conf\n", home), "another person's folder");
        assert!(!has_dir_include("Include other.conf # telepy.d/*.conf\n", home), "a comment");
        assert!(!has_dir_include("Host a\n    Include telepy.d/*.conf\n", home), "under a Host it only applies there");
        assert!(!sshcfg::has_include(INCLUDE_DIR_BLOCK), "telepy.conf's own check is not fooled by this one");
    }

    #[test]
    fn telepy_conf_counts_when_an_include_may_reach_it() {
        let home = "/home/a";
        for yes in ["Include telepy.conf\n", "Include 'telepy.conf'\n", "Include *.conf\n", "Include ~/.ssh/telepy.*\n", "Include /home/a/.ssh/telepy.conf\n", "include=\"t?lepy.conf\"\n", "Match host x\n    Include telepy.conf\n"] {
            assert!(reads_telepy_conf(yes, home), "{yes:?}");
        }
        for no in ["Include other.conf # telepy.conf\n", "Include /home/b/.ssh/telepy.conf\n", "Include telepy.d/*.conf\n", ""] {
            assert!(!reads_telepy_conf(no, home), "{no:?}");
        }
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
    fn host_names_read_like_ssh() {
        let text = "Host=a\nHost \"b\" c # not d\n  host e\n# Host f\nHost 'g'\n# >>> telepy h >>>\nHost h\n# <<< telepy h <<<\n";
        assert_eq!(host_names(text, false), ["a", "b", "c", "e", "g"]);
        assert_eq!(host_names(text, true), ["a", "b", "c", "e", "g", "h"]);
    }

    #[test]
    fn known_hosts_already_right_stay_as_they_are() {
        let file = "a k1\nother x\nb k2\n";
        assert_eq!(sshcfg::merge_known_hosts(file, &["b k2".into(), "a k1".into()]), file, "same lines: untouched, order kept");
        assert_eq!(sshcfg::merge_known_hosts(file, &["a k3".into()]), "other x\nb k2\na k3\n");
    }

    #[test]
    fn a_tunnel_leaves_with_all_its_accounts() {
        let body = format!("{}{}{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-43", "root"), dev("nas-pi", "srv", "srv-device-43", "pi"), dev("pi", "srv", "srv-device-42", "pi"));
        let (left, gone) = without_tunnel(&body, 43, "srv");
        assert_eq!(gone, ["nas-root", "nas-pi"]);
        assert!(left.contains("Host srv") && left.contains("Host pi") && !left.contains("nas"), "{left}");
        // 網域含 -device-：伺服器區塊不是通道 22。/ A domain holding -device-: the server block is not tunnel 22.
        let s = "telepy-lab-device-22";
        let lab = format!("{}{}", gw(s).replace("telepy-h-22", s), dev("box", s, &format!("{s}-device-22"), "pi"));
        let (left, gone) = without_tunnel(&lab, 22, s);
        assert_eq!(gone, ["box"]);
        assert!(left.contains(&format!("Host {s}")), "{left}");
    }
}
