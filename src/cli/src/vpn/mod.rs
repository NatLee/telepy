//! `telepy vpn` 的純邏輯：網段怎麼讀、預設走哪些網段、SOCKS5 請求、名稱的「假 IP」DNS（查詢怎麼讀、回覆怎麼組、
//! 位址怎麼發），以及加路由、設 DNS 的指令。真正開虛擬網卡、轉連線的在 `vpn_engine/`，接起來的在 `cmd/vpn_*.rs`。
//!
//! 原則：**不打擾目標機器**——裝置上不開 shell、不跑指令、不放檔案。每條連線都是裝置 sshd 原生的 TCP 轉送
//! （direct-tcpip，`ssh -D` 開的）；名稱也交給 sshd 用裝置自己的解析方式找（SOCKS5 帶名稱），不在裝置上查。
//!
//! The pure parts of `telepy vpn`: reading networks, the defaults, SOCKS5 requests, the fake-IP DNS for names (reading
//! queries, building answers, handing out addresses), and the route / DNS commands. The TUN device and the relaying live
//! in `vpn_engine/`, the wiring in `cmd/vpn_*.rs`.
//!
//! The rule: **leave the target machine alone** — no shell, no command, no file on the device. Every connection is a
//! TCP forward the device's sshd does natively (direct-tcpip via `ssh -D`); names are handed to sshd too (SOCKS5 with
//! a name), which resolves them the device's own way. Nothing is looked up by running something there.
//!
//! 檔案：`nets.rs` 網段與 `--all`（含 IPv6 的位址）；`relay.rs` SOCKS5、`ssh -D` 的輸出、連線上限、agent；`dns.rs` 假 IP 的 DNS；
//! `packets.rs` 封包；`commands.rs` 路由與名稱設定的系統指令；`touch_id.rs` sudo 的 Touch ID；`leftovers.rs` 被硬砍時
//! 留下的；`local.rs` 這台電腦這一頭（連進來的人、連線表）；`messages.rs` 輸出的語氣、結束碼與被結束時的說明；
//! `tests.rs` 單元測試。這裡留共用的 IPv4 位址、`Net` 與 `Os`。
//! Files: `nets.rs` networks and `--all` (with the IPv6 addresses); `relay.rs` SOCKS5, `ssh -D`'s output, connection limits, the agent; `dns.rs`
//! the fake-IP DNS; `packets.rs` packets; `commands.rs` system commands for routes and names; `touch_id.rs` Touch ID
//! for sudo; `leftovers.rs` what a killed run leaves; `local.rs` this computer's side (callers, sockets);
//! `messages.rs` output tones, exit codes and the note when ended; `tests.rs` unit tests. Shared here: the
//! IPv4 addresses, `Net` and `Os`.

use std::fmt;
use std::net::Ipv4Addr;

mod commands;
mod dns;
mod leftovers;
mod local;
mod messages;
mod nets;
mod packets;
mod relay;
mod touch_id;
#[cfg(test)]
mod tests;

pub use commands::*;
pub use dns::*;
pub use leftovers::*;
pub use local::*;
pub use messages::*;
pub use nets::*;
pub use packets::*;
pub use relay::*;
pub use touch_id::*;

/// 虛擬網卡位址與「DNS 伺服器」位址（RFC 2544 的測試網段，不會跟真的網路撞）。
/// The TUN address and its "DNS server" (RFC 2544 benchmark range: never a real network).
pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 1);
pub const DNS_ADDR: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 2);
/// 虛擬網卡那一小段（198.18.0.0/30）的廣播位址。/ The broadcast address of the TUN device's own little network (198.18.0.0/30).
pub const TUN_BROADCAST: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 3);
/// 那一小段的網路位址：有些程式（Steam 的區網探索）拿它當廣播位址用。/ That network's own address: some programs (Steam's LAN discovery) broadcast to it.
pub const TUN_NETWORK: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 0);
/// 發給名稱的假位址從這裡來（198.18.128.0/17，三萬多個）。/ Fake addresses for names come from here (198.18.128.0/17).
pub const FAKE_NET: Net = Net { addr: Ipv4Addr::new(198, 18, 128, 0), prefix: 17 };
/// 假位址的 TTL：短，換了機器很快就重問。/ A short TTL for fake answers.
pub const FAKE_TTL: u32 = 60;
pub const MTU: u16 = 1500;

/// 一個 IPv4 網段（位址已經對齊 prefix）。/ An IPv4 network (the address aligned to its prefix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Net {
    pub addr: Ipv4Addr,
    pub prefix: u8,
}

impl Net {
    pub fn new(addr: Ipv4Addr, prefix: u8) -> Net {
        let mask = if prefix == 0 { 0 } else { u32::MAX << 32u32.saturating_sub(prefix as u32) };
        Net { addr: Ipv4Addr::from(u32::from(addr) & mask), prefix }
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        Net::new(ip, self.prefix).addr == self.addr
    }
}

impl fmt::Display for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// 這台電腦是哪種系統（路由 / DNS 指令不同）。/ Which OS (route / DNS commands differ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    /// 虛擬網卡是 Wintun；指令裡的「網卡」是介面編號（名稱可能有空白或被系統改掉）。
    /// The device is a Wintun adapter; "the interface" in commands is its index (a name may hold blanks or be changed by the system).
    Windows,
}

/// 這個 binary 跑在哪種系統。/ The OS this binary runs on.
pub fn this_os() -> Os {
    if cfg!(target_os = "macos") {
        Os::Macos
    } else if cfg!(windows) {
        Os::Windows
    } else {
        Os::Linux
    }
}
