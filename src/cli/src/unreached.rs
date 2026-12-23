//! 連不上伺服器時說的話：找不到名字、沒人在聽、等太久、憑證不對，各有一句人話和一句下一步；不印 HTTP 函式庫的整串原因。
//! What is said when a server can't be reached: no such name, nothing listening, no answer in time, a certificate that
//! isn't trusted. Each gets a sentence and a next step instead of the HTTP library's chain of causes.

use std::error::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// 名字查不到。/ The name doesn't resolve.
    NoSuchName,
    Refused,
    NoRoute,
    TimedOut,
    /// 憑證：哪裡不對。/ The certificate: what is wrong with it.
    Certificate(Cert),
    /// 那個 port 不是 https。/ That port doesn't speak https.
    NotTls,
    /// 講到一半斷了。/ The connection broke off.
    CutOff,
    Other(String),
}

/// 憑證哪裡不對。/ What is wrong with a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cert {
    SelfSigned,
    Expired,
    OtherName,
    /// 函式庫的原話。/ The library's own words.
    Said(String),
}

/// 從錯誤的一串原因看是哪一種。/ Tells the kind from an error's chain of causes.
fn why(e: &(dyn Error + 'static), timed_out: bool) -> Why {
    let mut chain = vec![e];
    let mut at = e;
    while let Some(inner) = at.source() {
        chain.push(inner);
        at = inner;
    }
    let said = |words: &[&str]| chain.iter().map(|c| c.to_string().to_lowercase()).any(|t| words.iter().any(|w| t.contains(w)));
    let kind = chain.iter().rev().find_map(|c| c.downcast_ref::<std::io::Error>()).map(std::io::Error::kind);
    let last = chain.last().map(ToString::to_string).unwrap_or_default();
    use std::io::ErrorKind as K;
    if timed_out || kind == Some(K::TimedOut) {
        Why::TimedOut
    } else if said(&["dns error", "failed to lookup address", "no such host"]) {
        Why::NoSuchName
    } else if said(&["certificate"]) {
        let last = last.trim_start_matches("invalid peer certificate: ");
        Why::Certificate(match last {
            "UnknownIssuer" => Cert::SelfSigned,
            t if t.starts_with("certificate expired") || t.starts_with("Expired") => Cert::Expired,
            t if t.starts_with("certificate not valid for name") || t.starts_with("NotValidForName") => Cert::OtherName,
            t => Cert::Said(t.to_string()),
        })
    } else if said(&["invalidcontenttype", "invalid content type"]) {
        Why::NotTls
    } else {
        match kind {
            Some(K::ConnectionRefused) => Why::Refused,
            Some(K::NetworkUnreachable | K::HostUnreachable | K::NetworkDown | K::AddrNotAvailable) => Why::NoRoute,
            Some(K::ConnectionReset | K::ConnectionAborted | K::UnexpectedEof | K::BrokenPipe) => Why::CutOff,
            _ if said(&["connection closed before message completed"]) => Why::CutOff,
            _ => Why::Other(last),
        }
    }
}

/// (發生什麼事, 怎麼辦)。/ (What happened, what to do.)
fn words(why: &Why) -> (String, &'static str) {
    let (what, todo) = match why {
        Why::NoSuchName => (ts!("there is no such name"), ts!("Check the address, and whether this computer is online.")),
        Why::Refused => (ts!("nothing is listening there (connection refused)"), ts!("Check the address and its port, and that the server is running.")),
        Why::NoRoute => (ts!("this computer has no way to it"), ts!("Check that it is online; a VPN or a firewall may be in the way.")),
        Why::TimedOut => (ts!("no answer in time"), ts!("Try again; if it keeps happening, a firewall may be in the way.")),
        Why::Certificate(reason) => {
            let todo = ts!("Check the address; telepy only talks to servers whose certificate it can check.");
            return match reason {
                Cert::SelfSigned => (ts!("its certificate isn't trusted: it is self-signed, or from an authority this computer doesn't know").to_string(), todo),
                Cert::Expired => (ts!("its certificate isn't trusted: it has expired (or this computer's clock is wrong)").to_string(), todo),
                Cert::OtherName => (ts!("its certificate isn't trusted: it is for another name").to_string(), todo),
                Cert::Said(said) => (tr!("its certificate isn't trusted: {said}"), todo),
            };
        }
        Why::NotTls => (ts!("that port doesn't speak https"), ts!("Check the address: its port, and http or https.")),
        Why::CutOff => (ts!("the connection broke off"), ts!("Try again.")),
        Why::Other(cause) => return (cause.clone(), ts!("Check the address and this computer's network.")),
    };
    (what.to_string(), todo)
}

/// 連不上 `server`（網址或主機）：`cannot reach <server>: <為什麼>`，下一行是怎麼辦。
/// `server` (a URL or a host) can't be reached: `cannot reach <server>: <why>`, with what to do on the next line.
#[derive(Debug)]
pub struct Unreached {
    server: String,
    why: Why,
}

impl std::fmt::Display for Unreached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (what, todo) = words(&self.why);
        f.write_str(&tr!("cannot reach {server}: {what}.\n  {todo}", server = self.server))
    }
}

impl Error for Unreached {}

impl Unreached {
    pub fn new(server: &str, e: &reqwest::Error) -> Self {
        Self { server: server.to_string(), why: why(e, e.is_timeout()) }
    }

    /// 請求可能已經送到伺服器了嗎：逾時或半途斷線 = 可能（伺服器也許正在做）；查不到名稱、被拒絕、沒有路、憑證不對 = 根本
    /// 沒送出去。/ May the request have reached the server: a timeout or a connection that broke off = maybe (the server
    /// may be at work on it); no such name, refused, no route, a certificate it does not trust = it never left.
    pub fn may_have_arrived(&self) -> bool {
        matches!(self.why, Why::TimedOut | Why::CutOff | Why::Other(_))
    }

    /// 只有「為什麼」那一句（`doctor` 的一欄）。/ Only the why (a value in `doctor`).
    pub fn reason(&self) -> String {
        words(&self.why).0
    }
}

/// 給 `map_err`。/ For `map_err`.
pub fn unreached(server: &str) -> impl Fn(reqwest::Error) -> anyhow::Error + '_ {
    move |e| Unreached::new(server, &e).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as Io, ErrorKind as K};
    use std::time::Duration;

    #[derive(Debug)]
    struct Layer(&'static str, Option<Box<dyn Error + 'static>>);
    impl std::fmt::Display for Layer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }
    impl Error for Layer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.1.as_deref()
        }
    }

    #[test]
    fn each_kind_of_failure_has_its_own_sentence() {
        let tls = |t: &str| Io::new(K::InvalidData, t.to_string());
        for (inner, timed_out, want) in [
            (Io::new(K::Other, "failed to lookup address information: nodename nor servname provided, or not known"), false, "there is no such name"),
            (Io::from(K::ConnectionRefused), false, "nothing is listening there"),
            (Io::from(K::HostUnreachable), false, "no way to it"),
            (Io::from(K::ConnectionReset), false, "broke off"),
            (Io::from(K::TimedOut), false, "no answer in time"),
            (Io::other("whatever"), true, "no answer in time"),
            (tls("invalid peer certificate: UnknownIssuer"), false, "isn't trusted: it is self-signed"),
            (tls("invalid peer certificate: certificate expired: verified at time 1 (UNIX)"), false, "isn't trusted: it has expired"),
            (tls("invalid peer certificate: certificate not valid for name \"x\"; certificate is only valid for y"), false, "isn't trusted: it is for another name"),
            (tls("received corrupt message of type InvalidContentType"), false, "doesn't speak https"),
            (Io::other("something new"), false, "something new"),
        ] {
            let text = format!("{inner} {timed_out}");
            let e = Layer("error sending request for url (https://x/)", Some(Box::new(Layer("client error (Connect)", Some(Box::new(inner))))));
            let said = Unreached { server: "https://x".into(), why: why(&e, timed_out) }.to_string();
            assert!(said.starts_with("cannot reach https://x: ") && said.contains(want) && said.contains("\n  "), "{text}: {said}");
            assert!(!said.contains("error sending request"), "{said}");
        }
    }

    /// 真的連一次：拒絕連線、不說話的伺服器、把 http 當 https。/ For real: a refused connection, a silent server, http taken for https.
    #[test]
    fn real_connections_are_told_apart() {
        let http = reqwest::blocking::Client::builder().timeout(Duration::from_millis(400)).build().unwrap();
        let ask = |url: &str| Unreached::new(url, &http.get(url).send().unwrap_err()).reason();
        let closed = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap() };
        assert!(ask(&format!("http://{closed}")).contains("refused"), "{}", ask(&format!("http://{closed}")));
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert_eq!(ask(&format!("http://{}", silent.local_addr().unwrap())), "no answer in time");
        let plain = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = plain.local_addr().unwrap();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for s in plain.incoming() {
                let Ok(mut s) = s else { return };
                let _ = s.read(&mut [0; 1024]);
                let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            }
        });
        assert_eq!(ask(&format!("https://{at}")), "that port doesn't speak https");
        assert_eq!(ask("http://no-such-name.invalid"), "there is no such name");
    }
}
