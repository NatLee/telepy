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
//!
//! 檔案：這裡放模型（身分 `Role` / `Host` 與下面那段規則）；`header.rs` 檔頭、摘要、寫出與讀回；`read.rs` 把一個檔讀成
//! 區塊與主機的身分；`plan.rs` 規劃；`blocks.rs` 照規劃改區塊；`include.rs` `~/.ssh/config` 的 `Include`；`tests.rs` 測試。
//! Files: the model lives here (identity `Role` / `Host` and the rules below); `header.rs` the header, digest,
//! writing and reading back; `read.rs` a file read into blocks and host identities; `plan.rs` the plan; `blocks.rs`
//! changing blocks by the plan; `include.rs` the `Include` in `~/.ssh/config`; `tests.rs` the tests.

mod blocks;
mod header;
mod include;
mod plan;
mod read;
#[cfg(test)]
mod tests;

pub use blocks::*;
pub use header::*;
pub use include::*;
pub use plan::*;
pub use read::*;

/// `~/.ssh` 底下放這些檔的資料夾。/ The folder under `~/.ssh` holding these files.
pub const DIR: &str = "telepy.d";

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
