//! 每把 API token（個人或通道 token）可以有的代理目的地清單：`host:port` 或 `host:*`。有清單時，裝置代理只開往清單上的
//! 目的地，其餘在連到裝置之前就拒絕（403 `destination_not_allowed`）——裝置的 sshd 就算全開也一樣。比對的是程式要求的
//! 名稱（解析之前），不分大小寫、去掉結尾的點；不做萬用字元與網段。清單只管裝置代理：遠端瀏覽器（`browser:use`）與區網
//! 掃描不受它限制。存成 JSON 字串陣列；讀不懂的內容當成空清單（什麼都不准），不會變成「全部都准」。
//! A per-token (personal or tunnel token) list of proxy destinations: `host:port` or `host:*`. With a list, the device
//! proxy opens only those and refuses the rest before reaching the device (403 `destination_not_allowed`), however
//! open the device's sshd is. It matches the name the program asked for (before resolving), case-insensitively and
//! without a trailing dot; no wildcards or ranges. It governs the device proxy only: the remote browser
//! (`browser:use`) and LAN scans are not limited by it. Stored as a JSON array of strings; content that can't be read
//! counts as an empty list (nothing allowed), never as "anything goes".

use super::valid_host;

/// 一把 token 最多幾項。/ At most this many entries per token.
pub const MAX: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dest {
    /// 小寫、沒有方括號、沒有結尾的點。/ Lower case, no brackets, no trailing dot.
    pub host: String,
    /// None = 任何埠（`*`）。/ None = any port (`*`).
    pub port: Option<u16>,
}

fn norm(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

impl Dest {
    pub fn parse(raw: &str) -> Result<Dest, String> {
        let raw = raw.trim();
        let wrong = || format!("“{raw}” is not host:port (a port number, or * for any port).");
        let (host, port) = match raw.strip_prefix('[') {
            Some(rest) => rest.split_once("]:").ok_or_else(wrong)?,
            None => {
                let (h, p) = raw.rsplit_once(':').ok_or_else(wrong)?;
                if h.contains(':') {
                    return Err(format!("Write an IPv6 address in brackets, as in [{h}]:{p}."));
                }
                (h, p)
            }
        };
        let host = norm(host);
        if !valid_host(&host) {
            return Err(format!("“{raw}” has no plain host name or address."));
        }
        let port = match port.trim() {
            "*" => None,
            p => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(wrong)?),
        };
        Ok(Dest { host, port })
    }

    /// 給人看、也是存進資料庫的寫法。/ How it is shown, and stored.
    pub fn shown(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{host}:{}", self.port.map(|p| p.to_string()).unwrap_or_else(|| "*".into()))
    }

    pub fn allows(&self, host: &str, port: u16) -> bool {
        norm(host.trim_start_matches('[').trim_end_matches(']')) == self.host && self.port.is_none_or(|p| p == port)
    }
}

/// 建立 token 時送來的清單：至少一項、最多 `MAX` 項，重複的只留一個，順序照舊。
/// The list sent when a token is created: one to `MAX` entries, duplicates dropped, order kept.
pub fn parse_list(items: &[String]) -> Result<Vec<Dest>, String> {
    let items: Vec<&str> = items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if items.is_empty() {
        return Err("List at least one host:port, or allow any destination.".into());
    }
    let mut out: Vec<Dest> = Vec::new();
    for raw in items {
        let d = Dest::parse(raw)?;
        if !out.contains(&d) {
            out.push(d);
        }
    }
    if out.len() > MAX {
        return Err(format!("At most {MAX} destinations."));
    }
    Ok(out)
}

pub fn allows(list: &[Dest], host: &str, port: u16) -> bool {
    list.iter().any(|d| d.allows(host, port))
}

pub fn to_db(list: &[Dest]) -> String {
    serde_json::to_string(&list.iter().map(Dest::shown).collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into())
}

/// 資料庫裡的清單。讀不懂的整份當成空清單（什麼都不准）。/ The stored list; anything unreadable counts as empty (nothing allowed).
pub fn from_db(raw: &str) -> Vec<Dest> {
    let Ok(items) = serde_json::from_str::<Vec<String>>(raw) else { return Vec::new() };
    let parsed: Result<Vec<Dest>, String> = items.iter().map(|s| Dest::parse(s)).collect();
    parsed.unwrap_or_default()
}

pub fn shown_list(list: &[Dest]) -> Vec<String> {
    list.iter().map(Dest::shown).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<Dest> {
        parse_list(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn entries_are_host_and_port_or_any_port() {
        assert_eq!(Dest::parse("Postgres:5432").unwrap(), Dest { host: "postgres".into(), port: Some(5432) });
        assert_eq!(Dest::parse(" db.lan.:* ").unwrap(), Dest { host: "db.lan".into(), port: None });
        assert_eq!(Dest::parse("[FD00::5]:22").unwrap().shown(), "[fd00::5]:22");
        assert_eq!(Dest::parse("10.0.0.5:*").unwrap().shown(), "10.0.0.5:*");
        for bad in ["postgres", "postgres:", ":5432", "postgres:0", "postgres:70000", "postgres:abc", "-oProxyCommand=x:22", "a b:22", "[::1]22"] {
            assert!(Dest::parse(bad).is_err(), "{bad}");
        }
        assert!(Dest::parse("fd00::5:22").unwrap_err().contains("[fd00::5]:22"), "a bare IPv6 address is ambiguous");
    }

    #[test]
    fn a_list_needs_an_entry_drops_duplicates_and_has_a_ceiling() {
        assert!(parse_list(&[]).is_err());
        assert!(parse_list(&[" ".into()]).is_err());
        assert_eq!(shown_list(&list(&["db:5432", "DB:5432", "cache:*"])), ["db:5432", "cache:*"]);
        let many: Vec<String> = (1..=MAX as u16 + 1).map(|p| format!("db:{p}")).collect();
        assert!(parse_list(&many).is_err());
        assert!(parse_list(&many[..MAX]).is_ok());
    }

    #[test]
    fn only_listed_destinations_pass() {
        let l = list(&["postgres:5432", "cache.lan:*", "[fd00::5]:22"]);
        assert!(allows(&l, "postgres", 5432));
        assert!(allows(&l, "POSTGRES.", 5432), "case and a trailing dot don't matter");
        assert!(!allows(&l, "postgres", 5433));
        assert!(!allows(&l, "10.0.0.5", 5432), "the name the program asks for, not what it resolves to");
        assert!(allows(&l, "cache.lan", 6379) && allows(&l, "cache.lan", 1));
        assert!(!allows(&l, "www.google.com", 443));
        assert!(allows(&l, "fd00::5", 22) && allows(&l, "[fd00::5]", 22));
        assert!(!allows(&[], "postgres", 5432), "an empty list allows nothing");
    }

    #[test]
    fn stored_lists_round_trip_and_fail_closed() {
        let l = list(&["postgres:5432", "[fd00::5]:*"]);
        assert_eq!(from_db(&to_db(&l)), l);
        assert!(from_db("not json").is_empty());
        assert!(from_db(r#"["postgres:5432", "broken"]"#).is_empty(), "one unreadable entry voids the list rather than widening it");
    }
}
