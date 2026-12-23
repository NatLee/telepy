//! 連線怎麼帶過去：SOCKS5 請求與回覆、`ssh -D` 的 stderr 與帶滿了的說明、同時能帶幾條、裝置上 carrier agent 的 TCP 結果。
//! How connections are carried: SOCKS5 requests and replies, `ssh -D`'s stderr and its "full" notes, how many at
//! once, and the TCP results of the device carrier's agent.

use super::*;

/// SOCKS5 的 CONNECT 請求（沒有認證）：位址。/ A SOCKS5 CONNECT request (no auth) to an address.
pub fn socks5_connect(ip: Ipv4Addr, port: u16) -> Vec<u8> {
    let mut out = vec![5, 1, 0, 1];
    out.extend_from_slice(&ip.octets());
    out.extend_from_slice(&port.to_be_bytes());
    out
}

/// SOCKS5 的 CONNECT 請求：名稱（裝置的 sshd 用它自己的方式解析）。/ To a name (the device's sshd resolves it its own way).
pub fn socks5_connect_name(name: &str, port: u16) -> Option<Vec<u8>> {
    let len = u8::try_from(name.len()).ok().filter(|l| *l > 0)?;
    let mut out = vec![5, 1, 0, 3, len];
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&port.to_be_bytes());
    Some(out)
}

/// SOCKS5 回覆的第一段（4 個位元組）之後還要讀幾個位元組；連線被拒時回 Err。
/// After a SOCKS5 reply's first 4 bytes: how many more to read; Err when the connection was refused.
pub fn socks5_reply_rest(head: [u8; 4]) -> Result<usize, String> {
    if head[0] != 5 {
        return Err(wire_str!("not a SOCKS5 reply").into());
    }
    if head[1] != 0 {
        let why = match head[1] {
            // `ssh -D` 連不上時直接關掉、不回這個；回 2 的是裝置代理（沒權限、到了站台的上限、裝置的 sshd 不准）。
            // `ssh -D` just closes when it can't connect; 2 comes from the device proxy (no permission, the site's limit reached, or the device's sshd forbids it).
            2 => wire_str!("not allowed (by Telepy, or by the device's sshd)"),
            3 => wire_str!("network unreachable"),
            4 => wire_str!("host unreachable (or the device couldn't find that name)"),
            5 => wire_str!("connection refused"),
            6 => wire_str!("timed out"),
            _ => wire_str!("the device couldn't open it"),
        };
        return Err(why.into());
    }
    match head[3] {
        1 => Ok(4 + 2),
        4 => Ok(16 + 2),
        3 => Err(wire_str!("domain replies need one more byte").into()),
        _ => Err(wire_str!("odd SOCKS5 address type").into()),
    }
}

/// `ssh -D` 的 stderr 一行怎麼處理：每條連不上的轉送它都會印一行，我們已經回了 RST、也會自己說；
/// 裝置不准轉送則要說清楚，因為那樣什麼都過不去。
/// What to do with a line of `ssh -D`'s stderr: it prints one per refused forward, which the RST and our own line
/// already cover; a device that forbids forwarding is spelled out, because then nothing goes through.
#[derive(Debug, PartialEq, Eq)]
pub enum SshLine {
    Keep,
    Drop,
    NoForwarding,
    /// OpenSSH 10.1 起的三行警告的第一行：協商到的金鑰交換不是後量子的。/ The first of the three lines OpenSSH 10.1+
    /// prints when the negotiated key exchange is not a post-quantum one.
    NoPostQuantum,
    /// ssh 自己開不出更多連線了（Windows 的 ssh 最多 256 個）。/ ssh itself can't open another connection (ssh on Windows holds 256 at most).
    TooManyOpen,
    /// 裝置的 sshd 開不出更多連線了（它那邊的檔案上限）。/ The device's sshd can't open another connection (its own limit on open files).
    DeviceFull,
}

pub fn ssh_stderr_line(line: &str) -> SshLine {
    if line.contains("open failed: administratively prohibited") {
        SshLine::NoForwarding
    } else if line.contains("open failed:") && line.contains("Too many open files") {
        // 這句是裝置的 sshd 回的（`channel N: open failed: connect failed: …`），不是這台電腦的 ssh。
        // The device's sshd answered this (`channel N: open failed: connect failed: …`), not this computer's ssh.
        SshLine::DeviceFull
    } else if line.contains("open failed: connect failed:") || line.contains("open failed: unknown channel type") {
        SshLine::Drop
    } else if line.contains("not using a post-quantum key exchange") {
        SshLine::NoPostQuantum
    } else if line.starts_with("** ") && (line.contains("store now, decrypt later") || line.contains("openssh.com/pq.html")) {
        // 同一則警告的後兩行：第一行已經換成我們自己的說明。/ The same warning's other two lines: our own note replaced the first.
        SshLine::Drop
    } else if line.contains("Too many open files") {
        SshLine::TooManyOpen
    } else {
        SshLine::Keep
    }
}

/// ssh 警告「沒有後量子金鑰交換」時說的話。警告講的是**裝置自己的 sshd**：Telepy 的 SSH port 一直都提供
/// `mlkem768x25519-sha256`，會印這則警告的 ssh（10.1 起）也一定會選它；OpenSSH 原文只說「the server」，看起來像在說
/// Telepy 伺服器。
/// What to say when ssh warns about no post-quantum key exchange. The warning is about **the device's own sshd**:
/// Telepy's SSH port has always offered `mlkem768x25519-sha256`, and any ssh that prints this warning (10.1 on) picks
/// it; OpenSSH's own text only says "the server", which reads as if it meant the Telepy server.
pub const NO_POST_QUANTUM_NOTE: &str = wire_str!("ssh warns that the device's own SSH server has no post-quantum key exchange (OpenSSH 9.0 and newer have one): traffic recorded today could be decrypted one day. Updating OpenSSH on the device ends the warning. Telepy's own port already uses one.");

/// 這台電腦的 ssh 帶滿了。/ This computer's ssh holds all it can.
pub const SSH_FULL_NOTE: &str = wire_str!("ssh on this computer holds all the connections it can (too many open files); new ones wait until others close.");

/// 裝置的 sshd 帶滿了：ssh 對每條被拒的連線只說「連不上」，這一種值得另外說，因為換個目的地也一樣連不上。
/// The device's sshd holds all it can: ssh reports each refused connection alike, and this kind is worth its own line
/// because another destination would be refused just the same.
pub const DEVICE_FULL_NOTE: &str = wire_str!("The device's SSH server holds all the connections it can (too many open files on the device); new ones are refused until others close.");

/// ssh 帶滿了一直沒好，重開它時說的話。/ Said when ssh stayed full and is started again.
pub const SSH_RESTART_NOTE: &str = wire_str!("ssh has been full for 30 seconds: it still holds connections whose other end never closed. Starting it again; connections open through the VPN are cut, and programs reconnect.");

/// ssh 連續說了多久「帶滿了」。它滿的時候只要還有連線在等，就每秒印一行；中間停了 `FULL_GAP` 以上就是好了、重新算。
/// 連續滿 `FULL_FOR`：不會自己好了（它留著的是對方一直不關的連線，OpenSSH 要兩邊都結束才放），重開它是唯一放得掉的辦法。
/// For how long ssh has kept saying it is full. While full it prints a line a second as long as a connection is
/// waiting; a pause longer than `FULL_GAP` means it recovered and the count starts over. Full for `FULL_FOR` on end:
/// it won't recover by itself (what it holds are connections whose other end never closes, and OpenSSH lets a
/// channel go only when both sides are done), and starting it again is the only way to let them go.
#[derive(Debug, Default, Clone, Copy)]
pub struct FullSpell {
    since: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
}

pub const FULL_GAP: std::time::Duration = std::time::Duration::from_secs(5);
pub const FULL_FOR: std::time::Duration = std::time::Duration::from_secs(30);

impl FullSpell {
    pub const fn new() -> FullSpell {
        FullSpell { since: None, last: None }
    }

    /// ssh 剛又說了一次。/ ssh just said it again.
    pub fn said(&mut self, now: std::time::Instant) {
        if self.last.is_none_or(|last| now.duration_since(last) > FULL_GAP) {
            self.since = Some(now);
        }
        self.last = Some(now);
    }

    /// 該重開 ssh 了嗎。/ Whether ssh should be started again now.
    pub fn restart_due(&self, now: std::time::Instant) -> bool {
        matches!((self.since, self.last), (Some(since), Some(last)) if now.duration_since(last) <= FULL_GAP && now.duration_since(since) >= FULL_FOR)
    }

    pub fn clear(&mut self) {
        *self = FullSpell::new();
    }
}

/// Windows 的 OpenSSH 把檔案代號表寫死成 256 個（`MAX_FDS`，win32compat/inc/sys/select.h），每條轉送的連線用一個；
/// 留一些給它自己的連線、聽的埠、標準輸出入。
/// OpenSSH on Windows has a fixed table of 256 file descriptors (`MAX_FDS` in win32compat/inc/sys/select.h) and every
/// forwarded connection takes one; some are left for its own connection, its listening port and standard streams.
pub const WINDOWS_SSH_HOLDS: usize = 256 - 26;

/// 引擎自己最多帶幾條（沒有別的上限更低時）。/ The most the engine carries by itself (when nothing else sets a lower limit).
pub const MOST_CONNECTIONS: usize = 4096;

/// 同時能帶幾條，是誰定的。/ What sets how many connections are carried at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ceiling {
    /// Windows 上 ssh 的固定上限。/ ssh's fixed table on Windows.
    WindowsSsh,
    /// 這個程序能開幾個檔案。/ How many files this process may open.
    OpenFiles,
    /// 引擎自己的上限。/ The engine's own limit.
    BuiltIn,
}

/// 本機 SOCKS 是不是 `ssh -D`。`owner` = 在那個 port 上聽的程式名稱（查不到時當作是 ssh：寧可照比較低的上限走）。
/// 經裝置代理（`--over proxy`）時在聽的是 telepy 自己，沒有 ssh 的上限。
/// Whether the local SOCKS is `ssh -D`. `owner` = the name of the program listening on that port (unknown counts as
/// ssh: the lower limit is the careful one). Through the device proxy (`--over proxy`) telepy itself listens, and
/// ssh's limit does not apply.
pub fn socks_is_ssh(owner: Option<&str>) -> bool {
    owner.is_none_or(|name| name.trim_end_matches(".exe").eq_ignore_ascii_case("ssh"))
}

/// 這條 VPN 同時最多帶幾條 TCP 連線，以及是誰定的。每條連線在引擎裡是一個檔案代號，在 `ssh -D` 裡也是一個：Windows 上
/// 走 ssh 時是 ssh 的固定上限；其他情況跟著「這個程序能開幾個檔案」（`open_files`，調高之後的值；`telepy vpn` 啟動 ssh
/// 前也調成一樣），再留一些給引擎自己，最多 `MOST_CONNECTIONS`。到了上限由引擎自己乾淨地拒絕新連線，不讓 ssh 卡住、印錯誤。
/// How many TCP connections this VPN carries at once, and what sets that. Each is one file descriptor in the engine
/// and one in `ssh -D`: on Windows over ssh that is ssh's fixed table; otherwise it follows how many files this
/// process may open (`open_files`, after raising it; `telepy vpn` raises it the same way before starting ssh), less
/// some for the engine itself, `MOST_CONNECTIONS` at most. At the limit the engine refuses new connections cleanly
/// itself, instead of ssh stalling and printing errors.
pub fn max_connections(os: Os, open_files: Option<u64>, over_ssh: bool) -> (usize, Ceiling) {
    if os == Os::Windows && over_ssh {
        return (WINDOWS_SSH_HOLDS, Ceiling::WindowsSsh);
    }
    match open_files.map(|n| usize::try_from(n.saturating_sub(64)).unwrap_or(usize::MAX)) {
        Some(n) if n < MOST_CONNECTIONS => (n.max(64), Ceiling::OpenFiles),
        _ => (MOST_CONNECTIONS, Ceiling::BuiltIn),
    }
}

/// agent 沒把一條 TCP 連線開起來：是那個目的地連不上，還是 agent 自己帶滿了。
/// The agent did not open a TCP connection: the destination could not be reached, or the agent itself is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTcpFail {
    Refused(&'static str),
    Full(&'static str),
}

/// 讀 agent 的 `TcpOpened`。經 agent 走時，連不上的原因是裝置自己說的（`ssh -D` 連不上只會把連線關掉，分不出來）。
/// Reads the agent's `TcpOpened`. Through the agent the reason a connection failed is the device's own (`ssh -D` just
/// closes the connection, so its reasons can't be told apart).
pub fn agent_tcp_result(status: u8) -> Result<(), AgentTcpFail> {
    use telepy_carrier::agent as a;
    match status {
        a::TCP_OK => Ok(()),
        a::TCP_REFUSED => Err(AgentTcpFail::Refused(wire_str!("connection refused"))),
        a::TCP_UNREACHABLE => Err(AgentTcpFail::Refused(wire_str!("no route to it from the device"))),
        a::TCP_TIMED_OUT => Err(AgentTcpFail::Refused(wire_str!("no answer from it (timed out)"))),
        a::TCP_FULL => Err(AgentTcpFail::Full(wire_str!("The device's carrier holds all the connections it can (the device's limit on open files); new ones are refused until others close."))),
        _ => Err(AgentTcpFail::Refused(wire_str!("the device couldn't open it"))),
    }
}

/// agent 接上時說的那一句。`tcp` = TCP 連線也經它走。/ The line said when the agent connects. `tcp` = TCP connections go through it too.
pub fn agent_up_note(version: &str, ping: bool, tcp: bool) -> String {
    let what = match (ping, tcp) {
        (true, true) => wire_str!("TCP connections, ping, UDP and names go through it"),
        (false, true) => wire_str!("TCP connections, UDP and names go through it (this account may not ping there)"),
        (true, false) => wire_str!("ping, UDP and names go through too"),
        (false, false) => wire_str!("UDP and names go through too (this account may not ping there)"),
    };
    wire!("The device's carrier ({version}) is helping: {what}.")
}

/// 滿了的時候先放掉哪一條：只在「有一頭已經講完」的連線裡挑最久沒動靜的（`(連線, 一頭講完了, 最後有動靜的時刻)`）。
/// 兩頭都還開著的不動——跟 Linux 的連線追蹤表滿了時一樣：先丟快結束的，不然拒絕新的。
/// Which connection goes first when the VPN is full: only among those with one side already finished, the one quiet
/// the longest (`(connection, one side finished, when it last moved)`). Connections open both ways are never touched
/// — what Linux's connection tracking does when its table is full: drop the ones that are ending, else refuse new ones.
pub fn quietest_closing<K>(conns: impl Iterator<Item = (K, bool, u64)>) -> Option<K> {
    conns.filter(|(_, closing, _)| *closing).min_by_key(|(_, _, seen)| *seen).map(|(k, _, _)| k)
}

/// 滿了、也沒有快結束的可以放：拒絕新連線時說的話。/ Full, and nothing that is ending to let go: said when a new connection is refused.
pub fn full_note(why: Ceiling, max: usize) -> String {
    let why = match why {
        Ceiling::WindowsSsh => wire_str!("ssh on Windows holds no more"),
        Ceiling::OpenFiles => wire_str!("this computer's limit on open files"),
        Ceiling::BuiltIn => wire_str!("its own limit"),
    };
    wire!("{max} connections at once is the most this VPN carries here ({why}); new ones are refused until others close.")
}
