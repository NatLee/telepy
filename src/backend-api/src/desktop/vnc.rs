//! VNC 的安全握手（RFB 3.8 §7.1–7.2 + VeNCrypt），在 guacd 和裝置通道之間先走一段。
//!
//! 為什麼需要：guacd（libvncclient）會 None、VNC 密碼、匿名 TLS 的 VeNCrypt；但 VeNCrypt 的 **X509** 子類型它會先向
//! guacd 要「X509 憑證資料」，guacd 只給得出帳號密碼，於是整條連線以 `Unsupported credential type requested.` 中止
//! （瀏覽器只看到 guacd 的 512）。Raspberry Pi OS 內建的 wayvnc 預設正是這樣：只給 VeNCrypt X509Plain 和 RSA-AES
//! （guacd 也不會）。所以這裡替 guacd 做掉那一段：
//!
//! - 伺服器給了 None 或 VNC 密碼（或根本沒有 VeNCrypt）→ **原樣透傳**，讀過的位元組照樣送給 guacd，行為和以前一樣。
//! - 只有 VeNCrypt 可走 → 後端自己和伺服器談 VeNCrypt：X509* 子類型由後端做 TLS（不驗證憑證，見 [`tls_config`]），
//!   Plain 類的帳密由後端送、驗證結果由後端讀（所以密碼錯說得出來）；對 guacd 則呈現 None（或 VNC 密碼，挑戰照轉）。
//!   之後 guacd 的明文 RFB ⇄ 伺服器的 TLS 由呼叫端對接。
//! - 子類型只有匿名 TLS 那幾種（guacd 自己會）→ 把 VeNCrypt 的協商重播給 guacd，讓它自己選。
//! - 只有 RSA-AES → [`VncError::Unsupported`]（說得出是哪幾種）。
//!
//! The RFB security handshake run between guacd and the device channel. guacd cannot do VeNCrypt's X509 subtypes
//! (it aborts with "Unsupported credential type requested."), which is all a stock Raspberry Pi OS wayvnc offers
//! besides RSA-AES. A server that offers None or VNC authentication is passed through untouched; otherwise Telepy
//! negotiates VeNCrypt itself (TLS + username / password) and shows guacd a server without authentication.

use std::sync::Arc;

use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

pub const SEC_NONE: u8 = 1;
pub const SEC_VNC_AUTH: u8 = 2;
pub const SEC_VENCRYPT: u8 = 19;
/// RSA-AES 家族（RealVNC 的 RA2 / RA2ne 與 256 位元版）：guacd 和這裡都不會。/ The RSA-AES family; nobody here speaks it.
const RSA_AES: &[u8] = &[5, 6, 129, 130];

/// 整段握手的時限（之後就是單純對接，沒有時限）。忙碌的小裝置上 PAM 驗證可以超過 30 秒（實測：剛開完桌面的 Raspberry Pi）。
/// Time limit for the handshake; the pipe after it has none. PAM on a busy small device can take over 30 s
/// (seen on a Raspberry Pi that had just started its desktop).
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// 伺服器給的失敗原因最多讀這麼多。/ Cap on a failure reason read from the server.
const MAX_REASON: usize = 1024;

/// 後端自己做得了的 VeNCrypt 子類型。/ The VeNCrypt subtypes Telepy handles itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Plain,
    X509None,
    X509Vnc,
    X509Plain,
}

impl Security {
    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            256 => Some(Self::Plain),
            260 => Some(Self::X509None),
            261 => Some(Self::X509Vnc),
            262 => Some(Self::X509Plain),
            _ => None,
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::Plain => 256,
            Self::X509None => 260,
            Self::X509Vnc => 261,
            Self::X509Plain => 262,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "VeNCrypt Plain",
            Self::X509None => "VeNCrypt X509None",
            Self::X509Vnc => "VeNCrypt X509Vnc",
            Self::X509Plain => "VeNCrypt X509Plain",
        }
    }

    fn tls(self) -> bool {
        self != Self::Plain
    }

    /// 要帳號 + 密碼的子類型。/ Subtypes that take a username and a password.
    fn wants_login(self) -> bool {
        matches!(self, Self::Plain | Self::X509Plain)
    }
}

/// 看到伺服器的安全類型清單後怎麼走。/ What to do with the server's security types.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Passthrough,
    VeNCrypt,
    Unsupported,
}

pub fn plan(types: &[u8]) -> Plan {
    if types.contains(&SEC_NONE) || types.contains(&SEC_VNC_AUTH) {
        Plan::Passthrough
    } else if types.contains(&SEC_VENCRYPT) {
        Plan::VeNCrypt
    } else if !types.is_empty() && types.iter().all(|t| RSA_AES.contains(t)) {
        Plan::Unsupported
    } else {
        Plan::Passthrough
    }
}

/// 看到 VeNCrypt 子類型後怎麼走。/ What to do with the VeNCrypt subtypes.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice {
    Bridge(Security),
    /// 做得了的只剩要帳號的，而使用者沒填。/ Only username subtypes are doable and no username was given.
    NeedsUsername,
    /// 沒有後端做得了的（匿名 TLS、SASL）：交給 guacd 自己選。/ Nothing Telepy handles: guacd chooses for itself.
    Replay,
}

/// 照伺服器的順序挑第一個做得了的；沒填帳號就跳過要帳號的。/ The server's first doable subtype; username ones need a username.
pub fn choose(subtypes: &[u32], has_login: bool) -> Choice {
    let ours: Vec<Security> = subtypes.iter().filter_map(|c| Security::from_code(*c)).collect();
    match ours.iter().find(|s| has_login || !s.wants_login()) {
        Some(s) => Choice::Bridge(*s),
        None if ours.is_empty() => Choice::Replay,
        None => Choice::NeedsUsername,
    }
}

fn type_name(t: u8) -> String {
    match t {
        5 => "RSA-AES".into(),
        6 => "RSA-AES (unencrypted)".into(),
        129 => "RSA-AES-256".into(),
        130 => "RSA-AES-256 (unencrypted)".into(),
        other => format!("type {other}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Passthrough,
    Bridged(Security),
}

#[derive(Debug, thiserror::Error)]
pub enum VncError {
    #[error("the VNC server asks for a username and a password, and no username was given")]
    NeedsUsername,
    #[error("the VNC server rejected the login: {0}")]
    AuthFailed(String),
    #[error("the VNC server only offers security types Telepy cannot use: {0}")]
    Unsupported(String),
    #[error("TLS with the VNC server failed: {0}")]
    Tls(String),
    #[error("unexpected answer from the VNC server: {0}")]
    Protocol(&'static str),
    #[error("the VNC handshake took too long")]
    Timeout,
    #[error("the connection closed during the VNC handshake: {0}")]
    Io(#[from] std::io::Error),
}

/// 連 VNC 伺服器用的 TLS 設定：**不驗證憑證**。VNC 伺服器的憑證幾乎都是安裝時自簽的（wayvnc、TigerVNC），沒有可信的
/// 簽發者可比對；到裝置本機的那一段本來就在裝置的 SSH 通道裡。和 RDP 的 `ignore-cert` 同一個取捨。
/// TLS towards the VNC server without certificate verification: such certificates are self-signed at install time,
/// and the hop to the device itself already runs inside its SSH tunnel. The same trade-off as RDP's `ignore-cert`.
fn tls_config() -> Result<Arc<rustls::ClientConfig>, VncError> {
    crate::lan::tls::any_cert_config().map_err(|e| VncError::Tls(e.to_string()))
}

async fn read_reason<S: Stream>(server: &mut S) -> Result<String, VncError> {
    let len = server.read_u32().await? as usize;
    let mut reason = vec![0u8; len.min(MAX_REASON)];
    server.read_exact(&mut reason).await?;
    Ok(String::from_utf8_lossy(&reason).trim().to_string())
}

/// `RFB 003.008\n` → 8。/ The minor version of a ProtocolVersion message.
fn minor(banner: &[u8; 12]) -> Option<u32> {
    if !banner.starts_with(b"RFB 003.") || banner[11] != b'\n' {
        return None;
    }
    std::str::from_utf8(&banner[8..11]).ok()?.parse().ok()
}

/// 走完安全握手。回傳之後要和 `client` 對接的伺服器端串流（明文或 TLS）。`client` = guacd，`server` = 裝置通道。
/// Runs the security handshake and returns the server-side stream (plain or TLS) to pipe `client` (guacd) into.
pub async fn negotiate<C: Stream, S: Stream + 'static>(client: &mut C, mut server: S, login: &str, password: &str) -> Result<(Box<dyn Stream>, Outcome), VncError> {
    // ProtocolVersion：兩邊原樣互轉。/ Both banners are relayed as they are.
    let mut theirs = [0u8; 12];
    server.read_exact(&mut theirs).await?;
    client.write_all(&theirs).await?;
    let mut ours = [0u8; 12];
    client.read_exact(&mut ours).await?;
    server.write_all(&ours).await?;
    // 3.8 以外（3.3 由伺服器指定類型、3.7 的 None 沒有 SecurityResult）不插手。/ Only 3.8 is handled; older versions pass through.
    if minor(&theirs).is_none() || minor(&ours) != Some(8) {
        return Ok((Box::new(server), Outcome::Passthrough));
    }
    let count = server.read_u8().await?;
    let mut types = vec![0u8; count as usize];
    server.read_exact(&mut types).await?;
    match plan(&types) {
        // 也包含 count = 0（伺服器拒絕，原因字串跟在後面，照轉）。/ Includes count 0: the refusal's reason follows and is piped.
        Plan::Passthrough => {
            client.write_u8(count).await?;
            client.write_all(&types).await?;
            return Ok((Box::new(server), Outcome::Passthrough));
        }
        Plan::Unsupported => return Err(VncError::Unsupported(types.iter().map(|t| type_name(*t)).collect::<Vec<_>>().join(", "))),
        Plan::VeNCrypt => {}
    }

    // VeNCrypt 0.2：版本 → 子類型清單。/ VeNCrypt 0.2: version, then the subtype list.
    server.write_u8(SEC_VENCRYPT).await?;
    let mut version = [0u8; 2];
    server.read_exact(&mut version).await?;
    if version != [0, 2] {
        return Err(VncError::Protocol("a VeNCrypt version other than 0.2"));
    }
    server.write_all(&[0, 2]).await?;
    if server.read_u8().await? != 0 {
        return Err(VncError::Protocol("VeNCrypt 0.2 was refused"));
    }
    let n = server.read_u8().await?;
    let mut subtypes = Vec::with_capacity(n as usize);
    for _ in 0..n {
        subtypes.push(server.read_u32().await?);
    }
    let security = match choose(&subtypes, !login.is_empty()) {
        Choice::Bridge(s) => s,
        Choice::NeedsUsername => return Err(VncError::NeedsUsername),
        Choice::Replay => {
            // 把同一段協商重播給 guacd，它選的子類型轉給伺服器；之後（含匿名 TLS）兩邊直接對接。
            // Replay the negotiation to guacd and forward its choice; the rest (its anonymous TLS included) is piped.
            client.write_all(&[1, SEC_VENCRYPT]).await?;
            if client.read_u8().await? != SEC_VENCRYPT {
                return Err(VncError::Protocol("the desktop engine chose a security type that was not offered"));
            }
            client.write_all(&[0, 2]).await?;
            let mut v = [0u8; 2];
            client.read_exact(&mut v).await?;
            if v != [0, 2] {
                return Err(VncError::Protocol("the desktop engine does not speak VeNCrypt 0.2"));
            }
            client.write_u8(0).await?;
            client.write_u8(n).await?;
            for s in &subtypes {
                client.write_u32(*s).await?;
            }
            let chosen = client.read_u32().await?;
            server.write_u32(chosen).await?;
            return Ok((Box::new(server), Outcome::Passthrough));
        }
    };
    server.write_u32(security.code()).await?;
    let mut server: Box<dyn Stream> = if security.tls() {
        if server.read_u8().await? != 1 {
            return Err(VncError::Protocol("the chosen VeNCrypt subtype was refused"));
        }
        // IP 當名字：不送 SNI。/ An IP as the name, so no SNI is sent.
        let name = ServerName::IpAddress(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST).into());
        let tls = tokio_rustls::TlsConnector::from(tls_config()?).connect(name, server).await.map_err(|e| VncError::Tls(e.to_string()))?;
        Box::new(tls)
    } else {
        Box::new(server)
    };
    let shown = if security.wants_login() {
        // Plain：長度 ×2、帳號、密碼；結果這裡讀（密碼錯才說得出來），再回 guacd 一個成功。
        // Plain: both lengths, username, password; the result is read here so a wrong password can be named.
        let mut msg = Vec::with_capacity(login.len().saturating_add(8).saturating_add(password.len()));
        msg.extend_from_slice(&(login.len() as u32).to_be_bytes());
        msg.extend_from_slice(&(password.len() as u32).to_be_bytes());
        msg.extend_from_slice(login.as_bytes());
        msg.extend_from_slice(password.as_bytes());
        server.write_all(&msg).await?;
        server.flush().await?;
        if server.read_u32().await? != 0 {
            let reason = read_reason(&mut server).await.unwrap_or_default();
            return Err(VncError::AuthFailed(if reason.is_empty() { "no reason given".into() } else { reason }));
        }
        SEC_NONE
    } else if security == Security::X509Vnc {
        SEC_VNC_AUTH
    } else {
        SEC_NONE
    };
    // 對 guacd：只有一種類型。None 的 SecurityResult — Plain 已經讀掉了所以這裡補一個；X509None 的由伺服器送。
    // Towards guacd: one type. After Plain the SecurityResult was consumed here, so one is sent in its place.
    client.write_all(&[1, shown]).await?;
    if client.read_u8().await? != shown {
        return Err(VncError::Protocol("the desktop engine chose a security type that was not offered"));
    }
    if security.wants_login() {
        client.write_all(&[0, 0, 0, 0]).await?;
    }
    Ok((server, Outcome::Bridged(security)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use tokio::io::{duplex, DuplexStream};

    // 測試用自簽憑證（P-256，CN=telepy-test-vnc）；這裡不驗證憑證，所以到期日無所謂。
    // A self-signed test certificate; nothing verifies it, so its expiry does not matter.
    const CERT: &str = include_str!("testdata/vnc-cert.pem");
    const KEY: &str = include_str!("testdata/vnc-key.pem");

    fn acceptor() -> tokio_rustls::TlsAcceptor {
        let certs = vec![CertificateDer::from_pem_slice(CERT.as_bytes()).unwrap()];
        let key = PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        tokio_rustls::TlsAcceptor::from(Arc::new(config))
    }

    #[test]
    fn plans_and_choices() {
        assert_eq!(plan(&[2]), Plan::Passthrough);
        assert_eq!(plan(&[19, 2]), Plan::Passthrough, "guacd handles a server that also takes a VNC password");
        assert_eq!(plan(&[1]), Plan::Passthrough);
        assert_eq!(plan(&[19, 129, 5]), Plan::VeNCrypt, "wayvnc on Raspberry Pi OS");
        assert_eq!(plan(&[129, 5]), Plan::Unsupported);
        assert_eq!(plan(&[30]), Plan::Passthrough, "Apple's type is guacd's business");
        assert_eq!(plan(&[]), Plan::Passthrough);

        assert_eq!(choose(&[262], true), Choice::Bridge(Security::X509Plain));
        assert_eq!(choose(&[262], false), Choice::NeedsUsername);
        assert_eq!(choose(&[262, 261], false), Choice::Bridge(Security::X509Vnc), "no username: the password-only subtype");
        assert_eq!(choose(&[261, 262], true), Choice::Bridge(Security::X509Vnc), "the server's order");
        assert_eq!(choose(&[258, 260], false), Choice::Bridge(Security::X509None));
        assert_eq!(choose(&[257, 258, 259], true), Choice::Replay, "anonymous TLS is left to guacd");
        assert_eq!(choose(&[256], true), Choice::Bridge(Security::Plain));
    }

    /// 假的 wayvnc：VeNCrypt X509Plain，帳密 pi / raspberry；通過後送 `HELLO`（代表 ServerInit）並回音。
    /// A fake wayvnc: VeNCrypt X509Plain with pi / raspberry; then `HELLO` (standing in for ServerInit) and an echo.
    async fn wayvnc(mut s: DuplexStream, types: &'static [u8], subtypes: &'static [u32]) {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        let mut banner = [0u8; 12];
        s.read_exact(&mut banner).await.unwrap();
        s.write_u8(types.len() as u8).await.unwrap();
        s.write_all(types).await.unwrap();
        let Ok(chosen) = s.read_u8().await else { return };
        assert_eq!(chosen, SEC_VENCRYPT);
        s.write_all(&[0, 2]).await.unwrap();
        let mut v = [0u8; 2];
        s.read_exact(&mut v).await.unwrap();
        s.write_u8(0).await.unwrap();
        s.write_u8(subtypes.len() as u8).await.unwrap();
        for t in subtypes {
            s.write_u32(*t).await.unwrap();
        }
        let Ok(sub) = s.read_u32().await else { return };
        assert_eq!(sub, 262);
        s.write_u8(1).await.unwrap();
        let mut tls = acceptor().accept(s).await.unwrap();
        let (ulen, plen) = (tls.read_u32().await.unwrap() as usize, tls.read_u32().await.unwrap() as usize);
        let mut both = vec![0u8; ulen + plen];
        tls.read_exact(&mut both).await.unwrap();
        if (&both[..ulen], &both[ulen..]) != (b"pi".as_slice(), b"raspberry".as_slice()) {
            let reason = b"Invalid username or password";
            tls.write_u32(1).await.unwrap();
            tls.write_u32(reason.len() as u32).await.unwrap();
            tls.write_all(reason).await.unwrap();
            let _ = tls.shutdown().await;
            return;
        }
        tls.write_u32(0).await.unwrap();
        tls.write_all(b"HELLO").await.unwrap();
        let mut buf = [0u8; 64];
        while let Ok(n) = tls.read(&mut buf).await {
            if n == 0 || tls.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    }

    /// guacd 那一側：送 3.8、挑第一個類型，回傳看到的類型清單。/ The guacd side: 3.8, first type; returns the offered types.
    async fn engine(c: &mut DuplexStream) -> Vec<u8> {
        let mut banner = [0u8; 12];
        c.read_exact(&mut banner).await.unwrap();
        c.write_all(b"RFB 003.008\n").await.unwrap();
        let n = c.read_u8().await.unwrap();
        let mut types = vec![0u8; n as usize];
        c.read_exact(&mut types).await.unwrap();
        c.write_u8(types[0]).await.unwrap();
        types
    }

    #[tokio::test]
    async fn x509plain_is_done_for_guacd() {
        let (server, far) = duplex(4096);
        tokio::spawn(wayvnc(far, &[19, 129, 5], &[262]));
        let (mut near, mut guacd) = duplex(4096);
        let side = tokio::spawn(async move {
            let types = engine(&mut guacd).await;
            assert_eq!(types, [SEC_NONE], "guacd sees a server without authentication");
            assert_eq!(guacd.read_u32().await.unwrap(), 0, "SecurityResult OK");
            guacd
        });
        let (mut stream, outcome) = negotiate(&mut near, server, "pi", "raspberry").await.unwrap();
        assert_eq!(outcome, Outcome::Bridged(Security::X509Plain));
        let mut guacd = side.await.unwrap();
        // 之後就是對接：guacd 的明文 ⇄ 伺服器的 TLS。/ Then the pipe: guacd's plaintext against the server's TLS.
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut near, &mut stream).await });
        let mut hello = [0u8; 5];
        guacd.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"HELLO");
        guacd.write_all(b"ping").await.unwrap();
        let mut echo = [0u8; 4];
        guacd.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"ping");
    }

    #[tokio::test]
    async fn wrong_password_missing_username_and_rsa_aes_are_named() {
        let run = |types: &'static [u8], login: &'static str, password: &'static str| async move {
            let (server, far) = duplex(4096);
            tokio::spawn(wayvnc(far, types, &[262]));
            let (mut near, mut guacd) = duplex(4096);
            tokio::spawn(async move {
                let mut banner = [0u8; 12];
                let _ = guacd.read_exact(&mut banner).await;
                let _ = guacd.write_all(b"RFB 003.008\n").await;
                let mut rest = Vec::new();
                let _ = guacd.read_to_end(&mut rest).await;
                assert!(rest.is_empty(), "guacd is shown nothing after a failure");
            });
            negotiate(&mut near, server, login, password).await.map(|(_, o)| o).unwrap_err()
        };
        match run(&[19, 129, 5], "pi", "wrong").await {
            VncError::AuthFailed(reason) => assert_eq!(reason, "Invalid username or password"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(run(&[19, 129, 5], "", "raspberry").await, VncError::NeedsUsername));
        match run(&[129, 5], "pi", "raspberry").await {
            VncError::Unsupported(names) => assert_eq!(names, "RSA-AES-256, RSA-AES"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn password_servers_and_old_versions_pass_through_untouched() {
        // VNC 密碼：guacd 看到的位元組和伺服器送的一模一樣。/ VNC authentication: byte for byte what the server sent.
        let (server, mut far) = duplex(4096);
        tokio::spawn(async move {
            far.write_all(b"RFB 003.008\n").await.unwrap();
            let mut banner = [0u8; 12];
            far.read_exact(&mut banner).await.unwrap();
            far.write_all(&[2, 19, 2]).await.unwrap();
            assert_eq!(far.read_u8().await.unwrap(), 19, "guacd's own choice reaches the server");
            far.write_all(b"CHALLENGE").await.unwrap();
        });
        let (mut near, mut guacd) = duplex(4096);
        let side = tokio::spawn(async move {
            assert_eq!(engine(&mut guacd).await, [19, 2]);
            guacd
        });
        let (mut stream, outcome) = negotiate(&mut near, server, "", "secret").await.unwrap();
        assert_eq!(outcome, Outcome::Passthrough);
        let mut guacd = side.await.unwrap();
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut near, &mut stream).await });
        let mut next = [0u8; 9];
        guacd.read_exact(&mut next).await.unwrap();
        assert_eq!(&next, b"CHALLENGE");

        // RFB 3.3：類型由伺服器指定，握手不碰。/ RFB 3.3: the server dictates the type; nothing is read past the banners.
        let (server, mut far) = duplex(4096);
        tokio::spawn(async move {
            far.write_all(b"RFB 003.003\n").await.unwrap();
            let mut banner = [0u8; 12];
            far.read_exact(&mut banner).await.unwrap();
            assert_eq!(&banner, b"RFB 003.003\n");
            far.write_all(&[0, 0, 0, 2]).await.unwrap();
        });
        let (mut near, mut guacd) = duplex(4096);
        let side = tokio::spawn(async move {
            let mut banner = [0u8; 12];
            guacd.read_exact(&mut banner).await.unwrap();
            guacd.write_all(b"RFB 003.003\n").await.unwrap();
            guacd
        });
        let (mut stream, outcome) = negotiate(&mut near, server, "", "secret").await.unwrap();
        assert_eq!(outcome, Outcome::Passthrough);
        let mut guacd = side.await.unwrap();
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut near, &mut stream).await });
        assert_eq!(guacd.read_u32().await.unwrap(), 2);
    }

    #[tokio::test]
    async fn anonymous_tls_subtypes_are_replayed_to_guacd() {
        let (server, mut far) = duplex(4096);
        tokio::spawn(async move {
            far.write_all(b"RFB 003.008\n").await.unwrap();
            let mut banner = [0u8; 12];
            far.read_exact(&mut banner).await.unwrap();
            far.write_all(&[1, 19]).await.unwrap();
            assert_eq!(far.read_u8().await.unwrap(), 19);
            far.write_all(&[0, 2]).await.unwrap();
            let mut v = [0u8; 2];
            far.read_exact(&mut v).await.unwrap();
            far.write_all(&[0, 2]).await.unwrap();
            far.write_u32(258).await.unwrap();
            far.write_u32(257).await.unwrap();
            assert_eq!(far.read_u32().await.unwrap(), 258, "guacd's subtype reaches the server");
            far.write_all(&[1]).await.unwrap();
        });
        let (mut near, mut guacd) = duplex(4096);
        let side = tokio::spawn(async move {
            assert_eq!(engine(&mut guacd).await, [19]);
            let mut v = [0u8; 2];
            guacd.read_exact(&mut v).await.unwrap();
            assert_eq!(v, [0, 2]);
            guacd.write_all(&[0, 2]).await.unwrap();
            assert_eq!(guacd.read_u8().await.unwrap(), 0);
            assert_eq!(guacd.read_u8().await.unwrap(), 2);
            assert_eq!((guacd.read_u32().await.unwrap(), guacd.read_u32().await.unwrap()), (258, 257));
            guacd.write_u32(258).await.unwrap();
            guacd
        });
        let (mut stream, outcome) = negotiate(&mut near, server, "pi", "x").await.unwrap();
        assert_eq!(outcome, Outcome::Passthrough);
        let mut guacd = side.await.unwrap();
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut near, &mut stream).await });
        assert_eq!(guacd.read_u8().await.unwrap(), 1, "the subtype's ack comes straight from the server");
    }
}
