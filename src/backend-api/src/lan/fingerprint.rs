//! 區網主機的服務指紋（純函式）：掃描時對網頁 port 送一個 `GET /`（TLS 的先握手讀憑證）、其他 port 只聽它自己先說的
//! 那一行（SSH / FTP / SMTP / VNC / MySQL…）。這裡只負責「送什麼」與「讀回來的怎麼解析」；連線在 `scan.rs`，
//! 「所以這是什麼機器」在 `identify.rs`。**從不對其他 port 送東西**：像 9100（原始列印）收到什麼就印什麼。
//! Service fingerprints for LAN hosts (pure): web ports get one `GET /` (TLS ones a handshake first, to read the
//! certificate); every other port is only listened to for the line it sends by itself (SSH / FTP / SMTP / VNC /
//! MySQL…). This file builds the request and parses what comes back; connections live in `scan.rs`, "so what is this
//! machine" in `identify.rs`. **Nothing is ever sent to other ports**: a raw print port like 9100 prints whatever it gets.

use serde::{Deserialize, Serialize};

/// 一個 port 上認出來的東西。/ What was recognised on one port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub port: u16,
    /// `http` / `https` / `ssh` / `ftp` / `smtp` / `vnc` / `mysql` / `rtsp` / `raw`（只讀到一行字）。
    pub proto: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// `WWW-Authenticate` 的 realm（路由器、印表機常在這裡寫型號）。/ The Basic-auth realm (often the model name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert: Option<CertInfo>,
    /// 伺服器自己先說的那一行（SSH 版本、FTP 歡迎詞…）。/ The line the server sent by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    /// 到期（Unix 秒）。/ Expiry, Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<i64>,
    pub self_signed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

/// 從不送任何東西的 port：原始列印（9100–9102、515 LPD 收到什麼就印什麼）與會把它當指令的文字協定。
/// Ports that never get anything sent: raw printing (9100–9102 and LPD 515 print whatever arrives) and text protocols
/// that would take it as commands.
pub const NEVER_SEND: &[u16] = &[9100, 9101, 9102, 515, 21, 22, 23, 25, 110, 143, 587, 1883, 3306, 5432, 6379, 27017];

/// 要不要對這個開著的 port 送一個 `GET /`：網頁表裡的 port 一定送；使用者自己列的 port 若沒先說話（不是 SSH / FTP…）、
/// 又不在 [`NEVER_SEND`]，也試一次（自己架的網頁常在奇怪的 port 上）。
/// Whether an open port gets one `GET /`: ports in the web table always; a port the person listed themselves too when
/// it said nothing first and isn't in [`NEVER_SEND`] (self-hosted pages live on odd ports).
pub fn worth_a_get(port: u16, listed: bool, spoke: bool) -> bool {
    if NEVER_SEND.contains(&port) || spoke {
        return false;
    }
    super::web::web_scheme(port).is_some() || listed
}

/// 辨識網頁時預設的 User-Agent：一般的桌面 Chrome（Windows），主機的紀錄裡看起來就是一次普通的瀏覽。站台設定
/// `lan_scan_user_agent` 可以換成別的；舊了也無妨，常見的版本一樣常見。
/// The default User-Agent of the identify request: an ordinary desktop Chrome on Windows, so the host's log shows an
/// ordinary visit. The site setting `lan_scan_user_agent` replaces it; an older version is still a common one.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36";

/// User-Agent 最長幾個字元（站台設定的上限）。/ The longest User-Agent the site setting takes.
pub const USER_AGENT_MAX: usize = 256;

/// 站台設定的 User-Agent：去頭尾空白，留空 = 用預設；只能是看得見的 ASCII 與空白——它會原封不動放進 HTTP 請求，
/// 換行就能多塞一個標頭。
/// The site setting's User-Agent: trimmed, blank = the default; visible ASCII and spaces only — it goes into the HTTP
/// request as is, and a line break would add a header of its own.
pub fn check_user_agent(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.chars().count() > USER_AGENT_MAX {
        return Err(format!("Ensure this field has no more than {USER_AGENT_MAX} characters."));
    }
    if !s.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err("Use letters, digits, spaces and printable ASCII symbols only, on one line.".into());
    }
    Ok(s.to_string())
}

/// 實際送出的 User-Agent：設定留空或不合規（沒經過存檔檢查的值）= 預設。
/// The User-Agent actually sent: the default when the setting is blank or invalid (a value that skipped the save check).
pub fn user_agent(setting: &str) -> String {
    match check_user_agent(setting) {
        Ok(s) if !s.is_empty() => s,
        _ => DEFAULT_USER_AGENT.to_string(),
    }
}

/// 送給網頁 port 的請求：最小的 GET，帶瀏覽器一般會送的 Accept 與給定的 User-Agent（[`user_agent`] 決定）。
/// The request for a web port: a minimal GET with a browser's usual Accept and the given User-Agent (see [`user_agent`]).
pub fn http_request(host: &str, port: u16, default_port: bool, user_agent: &str) -> Vec<u8> {
    let h = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let host_header = if default_port { h } else { format!("{h}:{port}") };
    format!("GET / HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {user_agent}\r\nAccept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8\r\nConnection: close\r\n\r\n").into_bytes()
}

/// 讀回來的 HTTP 回應 → 狀態、Server、Location、realm、`<title>`。不是 HTTP 回 None。
/// An HTTP response → status, Server, Location, realm, `<title>`. None when it isn't HTTP.
pub fn parse_http(buf: &[u8], tls: bool, port: u16) -> Option<Service> {
    let text = String::from_utf8_lossy(buf);
    let mut lines = text.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.splitn(3, ' ');
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    let status: u16 = parts.next()?.parse().ok()?;
    let mut s = Service { port, proto: if tls { "https" } else { "http" }.into(), status: Some(status), ..Default::default() };
    for line in lines.by_ref() {
        if line.is_empty() {
            break;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = clean(v);
        match k.trim().to_ascii_lowercase().as_str() {
            "server" if !v.is_empty() => s.server = Some(v),
            "location" if !v.is_empty() => s.location = Some(v),
            "www-authenticate" => s.realm = realm_of(&v),
            _ => {}
        }
    }
    let body_at = text.find("\r\n\r\n").map(|i| i.saturating_add(4)).unwrap_or(text.len());
    s.title = title_of(text.get(body_at..).unwrap_or_default());
    Some(s)
}

fn realm_of(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    let i = lower.find("realm=")?.saturating_add(6);
    let rest = header.get(i..).unwrap_or_default().trim_start_matches('"');
    let end = rest.find('"').unwrap_or(rest.len());
    let r = clean(rest.get(..end).unwrap_or_default());
    (!r.is_empty()).then_some(r)
}

/// `<title>…</title>`：大小寫不分、解開常見的 HTML 實體、空白收成一個、最多 120 字。
/// The `<title>`: case-insensitive, common HTML entities decoded, whitespace collapsed, 120 characters at most.
pub fn title_of(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open.saturating_add(lower.get(open..).unwrap_or_default().find('>')?).saturating_add(1);
    let end = start.saturating_add(lower.get(start..).unwrap_or_default().find("</title")?);
    let t = clean(&decode_entities(html.get(start..end).unwrap_or_default()));
    (!t.is_empty()).then_some(t)
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, tail)) = rest.find('&').and_then(|i| rest.split_at_checked(i)) {
        out.push_str(before);
        // `&` 之後 10 個位元組內的 `;`。以前切 `tail[..10]`，第 10 個位元組落在中文字中間就 panic（`&abc 東京`）。
        // A `;` within 10 bytes of the `&`. This used to slice `tail[..10]`, which panicked when byte 10 fell inside a
        // multi-byte character (`&abc 東京`).
        let after_amp = tail.strip_prefix('&').unwrap_or(tail);
        let Some(semi) = tail.bytes().take(10).position(|b| b == b';') else {
            out.push('&');
            rest = after_amp;
            continue;
        };
        let name = tail.get(1..semi).unwrap_or_default();
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            n if n.starts_with("#x") || n.starts_with("#X") => n.get(2..).and_then(|hex| u32::from_str_radix(hex, 16).ok()).and_then(char::from_u32),
            n if n.starts_with('#') => n.strip_prefix('#').and_then(|dec| dec.parse().ok()).and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = tail.get(semi.saturating_add(1)..).unwrap_or_default();
            }
            None => {
                out.push('&');
                rest = after_amp;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 收空白、去控制字元、最多 120 個字。/ Collapse whitespace, drop control characters, 120 characters at most.
fn clean(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let printable: String = joined.chars().filter(|c| !c.is_control()).collect();
    printable.chars().take(120).collect()
}

/// 伺服器先說的那一行 → (協定, 文字)。SSH、FTP / SMTP 的 220、VNC 的 `RFB 003.008`、MySQL 的握手（二進位，取版本字串）、
/// 其他看得懂的文字就當 `raw`。什麼都沒有 / 看不懂回 None。
/// The line a server sends first → (protocol, text): SSH, FTP / SMTP `220`, VNC `RFB 003.008`, the MySQL handshake
/// (binary; its version string), other readable text as `raw`. None for nothing or noise.
pub fn parse_banner(buf: &[u8]) -> Option<(&'static str, String)> {
    if buf.is_empty() {
        return None;
    }
    // MySQL：4 位元組封包頭 + 協定版本 10 + 以 NUL 結尾的版本字串。/ MySQL: 4-byte header, protocol 10, NUL-terminated version.
    if buf.len() > 6 && buf.get(4) == Some(&10) {
        let version = buf.get(5..).unwrap_or_default();
        if let Some(end) = version.iter().position(|b| *b == 0) {
            let v = String::from_utf8_lossy(version.get(..end).unwrap_or_default()).to_string();
            if !v.is_empty() && v.chars().all(|c| c.is_ascii_graphic()) {
                let name = if v.to_ascii_lowercase().contains("mariadb") { "MariaDB" } else { "MySQL" };
                return Some(("mysql", format!("{name} {}", v.trim_end_matches("-log"))));
            }
        }
    }
    let line = String::from_utf8_lossy(buf);
    let line = clean(line.lines().next().unwrap_or(""));
    if line.len() < 3 || line.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
        return None;
    }
    let proto = if line.starts_with("SSH-") {
        "ssh"
    } else if line.starts_with("RFB ") {
        "vnc"
    } else if line.starts_with("220") && line.to_ascii_lowercase().contains("ftp") {
        "ftp"
    } else if line.starts_with("220") && (line.contains("SMTP") || line.contains("ESMTP")) {
        "smtp"
    } else if line.starts_with("RTSP/") {
        "rtsp"
    } else {
        "raw"
    };
    Some((proto, line))
}

/// DER 憑證 → 主體、簽發者、組織、到期、自簽、名稱（最多 5 個）。/ A DER certificate → its parts.
pub fn cert_info(der: &[u8]) -> Option<CertInfo> {
    use x509_parser::prelude::*;
    let (_, cert) = X509Certificate::from_der(der).ok()?;
    let cn = |name: &X509Name| name.iter_common_name().next().and_then(|a| a.as_str().ok()).map(clean);
    let org = cert.subject().iter_organization().next().and_then(|a| a.as_str().ok()).map(clean);
    let mut names: Vec<String> = Vec::new();
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for n in &san.value.general_names {
            if let GeneralName::DNSName(d) = n {
                if names.len() < 5 {
                    names.push(clean(d));
                }
            }
        }
    }
    Some(CertInfo {
        subject: cn(cert.subject()),
        issuer: cn(cert.issuer()),
        org,
        not_after: Some(cert.validity().not_after.timestamp()),
        self_signed: cert.subject() == cert.issuer(),
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 以前在這裡 panic：`&` 之後第 10 個位元組落在多位元組字元中間。/ Used to panic: byte 10 after the `&` inside a multi-byte character.
    #[test]
    fn entities_next_to_wide_characters() {
        assert_eq!(decode_entities("Tom &abc 東京"), "Tom &abc 東京");
        assert_eq!(decode_entities("東京 &amp; 大阪 &#x6771; &#20140;"), "東京 & 大阪 東 京");
        assert_eq!(title_of("<TITLE>&abc 東京 &lt;b&gt;</title>").as_deref(), Some("&abc 東京 <b>"));
        // 一長串 `&`：每個只看後面 10 個位元組，不會越來越慢。/ A long run of `&`: each looks at 10 bytes only.
        let many = "&".repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(decode_entities(&many), many);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn reads_an_http_answer() {
        let r = b"HTTP/1.1 401 Unauthorized\r\nServer: lighttpd/1.4\r\nWWW-Authenticate: Basic realm=\"TL-WR841N\"\r\n\r\n<html><HEAD><Title>  Router &amp; Admin\n</title></head>";
        let s = parse_http(r, false, 80).unwrap();
        assert_eq!(s.status, Some(401));
        assert_eq!(s.server.as_deref(), Some("lighttpd/1.4"));
        assert_eq!(s.realm.as_deref(), Some("TL-WR841N"));
        assert_eq!(s.title.as_deref(), Some("Router & Admin"));
        assert_eq!(s.proto, "http");
        let r = b"HTTP/1.1 301 Moved\r\nLocation: https://nas.lan:5001/\r\n\r\n";
        assert_eq!(parse_http(r, true, 5000).unwrap().location.as_deref(), Some("https://nas.lan:5001/"));
        assert!(parse_http(b"SSH-2.0-OpenSSH_9.6\r\n", false, 22).is_none());
    }

    #[test]
    fn titles_and_entities() {
        assert_eq!(title_of("<title>Proxmox Virtual Environment</title>").as_deref(), Some("Proxmox Virtual Environment"));
        assert_eq!(title_of("<title lang=\"en\">A&#x26;B &#169; &lt;x&gt;</title>").as_deref(), Some("A&B © <x>"));
        assert_eq!(title_of("<title></title>"), None);
        assert_eq!(title_of("no title here"), None);
        assert_eq!(title_of(&format!("<title>{}</title>", "x".repeat(300))).unwrap().len(), 120);
    }

    #[test]
    fn banners() {
        assert_eq!(parse_banner(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13\r\n"), Some(("ssh", "SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13".into())));
        assert_eq!(parse_banner(b"220 (vsFTPd 3.0.5)\r\n").unwrap().0, "ftp");
        assert_eq!(parse_banner(b"220 ProFTPD Server (ftp.lan)\r\n").unwrap().0, "ftp");
        assert_eq!(parse_banner(b"220 mail.lan ESMTP Postfix\r\n").unwrap().0, "smtp");
        assert_eq!(parse_banner(b"RFB 003.008\n").unwrap(), ("vnc", "RFB 003.008".into()));
        let mut mysql = vec![0x4a, 0, 0, 0, 10];
        mysql.extend_from_slice(b"8.0.36\0rest");
        assert_eq!(parse_banner(&mysql).unwrap(), ("mysql", "MySQL 8.0.36".into()));
        let mut maria = vec![0x4a, 0, 0, 0, 10];
        maria.extend_from_slice(b"5.5.5-10.11.6-MariaDB-log\0");
        assert_eq!(parse_banner(&maria).unwrap().1, "MariaDB 5.5.5-10.11.6-MariaDB");
        assert_eq!(parse_banner(b""), None);
        assert_eq!(parse_banner(&[0x00, 0xff, 0x13, 0x10]), None);
    }

    #[test]
    fn which_ports_get_a_request() {
        assert!(worth_a_get(8080, false, false));
        assert!(!worth_a_get(8088, false, false), "not in the table and not listed");
        assert!(worth_a_get(8088, true, false), "listed and silent");
        assert!(!worth_a_get(8088, true, true), "it spoke first (SSH, FTP…)");
        assert!(!worth_a_get(9100, true, false), "raw print ports never get anything");
    }

    #[test]
    fn the_request_carries_the_chosen_user_agent() {
        let r = String::from_utf8(http_request("192.168.1.10", 8080, false, DEFAULT_USER_AGENT)).unwrap();
        assert!(r.starts_with(&format!("GET / HTTP/1.1\r\nHost: 192.168.1.10:8080\r\nUser-Agent: {DEFAULT_USER_AGENT}\r\n")));
        assert!(!r.contains("Telepy"), "an ordinary browser visit by default");
        assert!(r.ends_with("\r\n\r\n"));
        assert!(String::from_utf8(http_request("10.0.0.1", 80, true, "x")).unwrap().contains("Host: 10.0.0.1\r\nUser-Agent: x\r\n"));
    }

    #[test]
    fn the_user_agent_setting_is_one_printable_line() {
        assert_eq!(check_user_agent("  curl/8.7.1 ").unwrap(), "curl/8.7.1");
        assert_eq!(check_user_agent("").unwrap(), "", "blank = the default");
        assert!(check_user_agent("a\r\nX-Evil: 1").is_err(), "no line breaks: they would add a header");
        assert!(check_user_agent("a\tb").is_err());
        assert!(check_user_agent("瀏覽器").is_err(), "HTTP header values are ASCII");
        assert!(check_user_agent(&"a".repeat(USER_AGENT_MAX)).is_ok());
        assert!(check_user_agent(&"a".repeat(USER_AGENT_MAX + 1)).is_err());
        assert_eq!(user_agent(""), DEFAULT_USER_AGENT);
        assert_eq!(user_agent("Mozilla/5.0 Mine"), "Mozilla/5.0 Mine");
        assert_eq!(user_agent("bad\nvalue"), DEFAULT_USER_AGENT, "a value that skipped the save check is not sent");
        assert!(DEFAULT_USER_AGENT.len() <= USER_AGENT_MAX && check_user_agent(DEFAULT_USER_AGENT).is_ok());
    }
}
