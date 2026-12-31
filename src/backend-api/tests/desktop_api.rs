//! 網頁內遠端桌面端到端：真的 gateway + 真的 OpenSSH 反向隧道 + 裝置 sshd（lab 的 Machine，接受 direct-tcpip），
//! 加一個假的 guacd（照 Guacamole 協定握手、連回後端的 rendezvous 埠）和一個 echo 服務當「桌面」。
//! 驗證：REST 開通道 → WS 票證（單次、`guacamole` 子協定）→ 後端做握手（帳密不經瀏覽器）→ guacd 回連 →
//! 經裝置 sshd 到目標 → 雙向中繼、opcode 白名單、presence、gateway 事件（含秒數），以及各種拒絕情況。
//! Remote desktop end to end with a fake guacd and an echo "desktop" behind the device.
use crate::common;

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use common::lab::{free_port, Device, Lab};
use common::wait::{self, LIMIT};
use telepy_server::desktop::guac::{encode, Instruction, Parser, Unit};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// 假 guacd 看到的東西。/ What the fake guacd observed.
#[derive(Default)]
struct Seen {
    /// `connect` 的參數（名稱 → 值）。/ The `connect` arguments by name.
    connect: Vec<(String, String)>,
    /// `ready` 之後從後端收到的指令（opcode）。/ Opcodes received after `ready`.
    after_ready: Vec<String>,
    /// 握手時 `audio` 指令帶的格式（空 = 不要聲音）。/ The formats in the handshake's `audio` instruction.
    audio: Vec<String>,
    /// 握手的 `size`（寬、高、dpi）。/ The handshake's `size` (width, height, dpi).
    handshake_size: Vec<String>,
    /// `ready` 之後收到的每個 `size` 的參數。/ The arguments of every `size` after `ready`.
    sizes: Vec<Vec<String>>,
    /// 密碼 `flood`：畫面一直送，送到沒人收為止。/ Password `flood`: the picture kept coming until nobody took it any more.
    stalled: bool,
}

const ARG_NAMES: [&str; 12] = ["VERSION_1_5_0", "hostname", "port", "username", "password", "disable-copy", "disable-paste", "disable-audio", "width", "height", "resize-method", "disable-display-resize"];

struct Conn {
    s: TcpStream,
    p: Parser,
}

impl Conn {
    async fn next(&mut self) -> Option<Instruction> {
        let mut buf = [0u8; 8192];
        loop {
            if let Some(i) = self.p.next_instruction().unwrap() {
                return Some(i);
            }
            let n = self.s.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            self.p.push(&buf[..n]);
        }
    }
}

/// 一個照協定走的假 guacd：握手 → 連回 hostname:port → 寫 PING、讀回 echo → `ready` → 把 echo 用 `sync` 送給瀏覽器。
/// A protocol-following fake guacd that proves the bridge reaches the target.
async fn fake_guacd() -> (String, Arc<Mutex<Seen>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = seen.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let seen = shared.clone();
            tokio::spawn(async move {
                let mut c = Conn { s, p: Parser::new(Unit::CodePoints) };
                let select = c.next().await.unwrap();
                assert_eq!(select.opcode(), "select");
                let vnc = select.args().next() == Some("vnc");
                c.s.write_all(encode(&[&["args"][..], &ARG_NAMES[..]].concat(), Unit::CodePoints).as_bytes()).await.unwrap();
                let mut opcodes = Vec::new();
                let mut audio: Vec<String> = Vec::new();
                let connect = loop {
                    let i = c.next().await.unwrap();
                    if i.opcode() == "connect" {
                        break i;
                    }
                    if i.opcode() == "audio" {
                        audio = i.args().map(str::to_string).collect();
                    }
                    if i.opcode() == "size" {
                        seen.lock().unwrap().handshake_size = i.args().map(str::to_string).collect();
                    }
                    opcodes.push(i.opcode().to_string());
                };
                seen.lock().unwrap().audio = audio.clone();
                assert_eq!(opcodes, ["size", "audio", "video", "image"], "handshake order");
                let values: Vec<String> = connect.args().map(str::to_string).collect();
                let pairs: Vec<(String, String)> = ARG_NAMES.iter().map(|n| n.to_string()).zip(values).collect();
                let host = pairs.iter().find(|(n, _)| n == "hostname").unwrap().1.clone();
                let port: u16 = pairs.iter().find(|(n, _)| n == "port").unwrap().1.parse().unwrap();
                // 登入名 `silent` = 扮演不轉送聲音的 RDP 伺服器（Windows 原則關掉、xrdp 沒裝聲音模組）。
                // Login `silent` plays an RDP server that does not redirect sound.
                let silent = pairs.iter().any(|(n, v)| n == "username" && v == "silent");
                let flood = pairs.iter().any(|(n, v)| n == "password" && v == "flood");
                seen.lock().unwrap().connect = pairs;
                let mut bridge = TcpStream::connect((host.as_str(), port)).await.expect("rendezvous");
                // VNC：像真的 guacd —— 先回 `ready`，再和伺服器走 RFB 的開頭（版本、安全類型、結果）；走不完就報 512 後斷線。
                // VNC: like the real guacd, `ready` first, then the RFB opening (version, security type, result); a
                // handshake that does not finish ends with its 512 and a closed connection.
                if vnc {
                    c.s.write_all(encode(&["ready", "$fake-1"], Unit::CodePoints).as_bytes()).await.unwrap();
                    if rfb_opening(&mut bridge).await.is_none() {
                        let _ = c.s.write_all(encode(&["error", "Aborted. See logs.", "512"], Unit::CodePoints).as_bytes()).await;
                        return;
                    }
                }
                bridge.write_all(b"PING").await.unwrap();
                let mut echo = [0u8; 4];
                bridge.read_exact(&mut echo).await.expect("echo through the device");
                if !vnc {
                    c.s.write_all(encode(&["ready", "$fake-1"], Unit::CodePoints).as_bytes()).await.unwrap();
                }
                c.s.write_all(encode(&["sync", std::str::from_utf8(&echo).unwrap()], Unit::CodePoints).as_bytes()).await.unwrap();
                // 一個真的幀結尾（數字時間戳、合併了 2 個邏輯幀），給串流統計量。可能和上一個指令併在同一次讀取裡：
                // 測試照指令讀，不靠封包邊界。/ A real frame end (numeric timestamp, two logical frames merged) for the
                // stats. It may share a TCP read with the one before: the test reads instructions, not packets.
                c.s.write_all(encode(&["sync", "1000", "2"], Unit::CodePoints).as_bytes()).await.unwrap();
                // 有要聲音：開一個 L16 音訊串流、送一塊、結束（RDP 的 rdpsnd 經 guacd 就是這樣到瀏覽器）。
                // Sound asked for: one L16 audio stream, one blob, end (how rdpsnd reaches the browser through guacd).
                if !audio.is_empty() && !silent {
                    let mut out = encode(&["audio", "1", "audio/L16;rate=44100,channels=2"], Unit::CodePoints);
                    out.push_str(&encode(&["blob", "1", "AAAAAA=="], Unit::CodePoints));
                    out.push_str(&encode(&["end", "1"], Unit::CodePoints));
                    c.s.write_all(out.as_bytes()).await.unwrap();
                }
                if flood {
                    let blob = encode(&["blob", "1", &"A".repeat(6000)], Unit::CodePoints).repeat(20);
                    while let Ok(Ok(())) = tokio::time::timeout(Duration::from_millis(700), c.s.write_all(blob.as_bytes())).await {}
                    seen.lock().unwrap().stalled = true;
                }
                while let Some(i) = c.next().await {
                    let op = i.opcode().to_string();
                    if op == "size" {
                        seen.lock().unwrap().sizes.push(i.args().map(str::to_string).collect());
                    }
                    seen.lock().unwrap().after_ready.push(op.clone());
                    if op == "disconnect" {
                        break;
                    }
                }
                drop(bridge);
            });
        }
    });
    (addr, seen)
}

/// VNC 用戶端的開頭（libvncclient 會的那些）：3.8、只挑 None 或 VNC 密碼；None 之後讀 SecurityResult。
/// A VNC client's opening as libvncclient does it: 3.8, None or VNC authentication only; the result after None.
async fn rfb_opening(s: &mut TcpStream) -> Option<()> {
    let mut banner = [0u8; 12];
    s.read_exact(&mut banner).await.ok()?;
    s.write_all(b"RFB 003.008\n").await.ok()?;
    let n = s.read_u8().await.ok()?;
    let mut types = vec![0u8; n as usize];
    s.read_exact(&mut types).await.ok()?;
    let chosen = *types.iter().find(|t| **t == 1 || **t == 2)?;
    s.write_u8(chosen).await.ok()?;
    (s.read_u32().await.ok()? == 0).then_some(())
}

/// VNC「桌面」：RFB 3.8、不用驗證，之後回音。/ A VNC "desktop": RFB 3.8 without authentication, then an echo.
async fn vnc_service() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut banner = [0u8; 12];
                if s.write_all(b"RFB 003.008\n").await.is_err() || s.read_exact(&mut banner).await.is_err() {
                    return;
                }
                if s.write_all(&[1, 1]).await.is_err() || s.read_u8().await.is_err() || s.write_all(&[0, 0, 0, 0]).await.is_err() {
                    return;
                }
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// Raspberry Pi OS 的 wayvnc 那樣的 VNC「桌面」：只給 VeNCrypt X509Plain 和 RSA-AES；帳密 pi / raspberry，之後在 TLS 裡回音。
/// A VNC "desktop" like Raspberry Pi OS's wayvnc: VeNCrypt X509Plain and RSA-AES only; pi / raspberry, then an echo inside TLS.
async fn wayvnc_service() -> u16 {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = vec![CertificateDer::from_pem_slice(include_bytes!("../src/desktop/testdata/vnc-cert.pem")).unwrap()];
    let key = PrivateKeyDer::from_pem_slice(include_bytes!("../src/desktop/testdata/vnc-key.pem")).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(certs, key).unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let serve = async {
                    let mut two = [0u8; 2];
                    let mut banner = [0u8; 12];
                    s.write_all(b"RFB 003.008\n").await.ok()?;
                    s.read_exact(&mut banner).await.ok()?;
                    s.write_all(&[3, 19, 129, 5]).await.ok()?;
                    (s.read_u8().await.ok()? == 19).then_some(())?;
                    s.write_all(&[0, 2]).await.ok()?;
                    s.read_exact(&mut two).await.ok()?;
                    s.write_all(&[0, 1, 0, 0, 1, 6]).await.ok()?;
                    (s.read_u32().await.ok()? == 262).then_some(())?;
                    s.write_u8(1).await.ok()?;
                    let mut tls = acceptor.accept(s).await.ok()?;
                    let (ulen, plen) = (tls.read_u32().await.ok()? as usize, tls.read_u32().await.ok()? as usize);
                    let mut both = vec![0u8; ulen + plen];
                    tls.read_exact(&mut both).await.ok()?;
                    if (&both[..ulen], &both[ulen..]) != (b"pi".as_slice(), b"raspberry".as_slice()) {
                        let reason = b"Invalid username or password";
                        tls.write_u32(1).await.ok()?;
                        tls.write_u32(reason.len() as u32).await.ok()?;
                        tls.write_all(reason).await.ok()?;
                        let _ = tls.shutdown().await;
                        return None;
                    }
                    tls.write_u32(0).await.ok()?;
                    let (mut r, mut w) = tokio::io::split(tls);
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                    Some(())
                };
                let _ = serve.await;
            });
        }
    });
    port
}

/// RDP 伺服器回的連線確認（協商回應：CredSSP + early user auth，Windows 的預設）。/ An RDP Connection Confirm (NLA, Windows' default).
const RDP_CONFIRM: [u8; 19] = [0x03, 0x00, 0x00, 0x13, 0x0e, 0xd0, 0x00, 0x00, 0x12, 0x34, 0x00, 0x02, 0x00, 0x08, 0x00, 0x08, 0x00, 0x00, 0x00];

/// 「桌面」：把收到的 bytes 原樣送回；連線一開始是 RDP 的連線請求（Telepy 的 RDP 預檢）就先回連線確認，像 RDP 伺服器。
/// The "desktop": echoes what it gets; a connection opening with an RDP Connection Request (Telepy's RDP pre-flight)
/// first gets a Connection Confirm, like an RDP server.
async fn echo_service() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut first = [0u8; 19];
                let mut n = 0;
                while n < first.len() {
                    match s.read(&mut first[n..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(k) => n += k,
                    }
                    if first[0] != 0x03 {
                        break;
                    }
                }
                if n == first.len() && first[0] == 0x03 && first[5] == 0xe0 {
                    let _ = s.write_all(&RDP_CONFIRM).await;
                } else if s.write_all(&first[..n]).await.is_err() {
                    return;
                }
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// 3389 上不是 RDP 的東西：`close` 接了就關、`ssh` 先說 SSH 的招呼。/ Not RDP on the port: close at once, or an SSH greeting.
async fn not_rdp_service(kind: &'static str) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            if kind == "ssh" {
                let _ = s.write_all(b"SSH-2.0-OpenSSH_10.2p1 Ubuntu\r\n").await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            drop(s);
        }
    });
    port
}

async fn open_ws(lab: &Lab, start: &Value) -> Result<Desk, String> {
    open_ws_sized(lab, start, 1024, 768).await
}

async fn open_ws_sized(lab: &Lab, start: &Value, width: u32, height: u32) -> Result<Desk, String> {
    let url = format!("{}{}?ticket={}&width={width}&height={height}", lab.ws_base().await, start["ws_path"].as_str().unwrap(), start["ticket"].as_str().unwrap());
    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert("Sec-WebSocket-Protocol", "guacamole".parse().unwrap());
    let (ws, resp) = wait::within("the desktop socket", LIMIT, connect_async(req)).await.map_err(|e| e.to_string())?;
    assert_eq!(resp.headers().get("sec-websocket-protocol").and_then(|v| v.to_str().ok()), Some("guacamole"));
    Ok(Desk { ws, queue: VecDeque::new() })
}

/// 桌面 WebSocket + 已收到、還沒讀的 guacd 指令。中繼一次讀取送一個 frame，guacd 連著寫的兩個指令可能在同一個
/// frame 裡（TCP 會合併），所以照指令讀、不照 frame 讀。
/// The desktop socket plus guacd instructions received but not read yet. The relay sends one frame per read from
/// guacd, so two instructions written back to back may share a frame (TCP merges them): read instructions, not frames.
struct Desk {
    ws: Ws,
    queue: VecDeque<String>,
}

impl Deref for Desk {
    type Target = Ws;
    fn deref(&self) -> &Ws {
        &self.ws
    }
}

impl DerefMut for Desk {
    fn deref_mut(&mut self) -> &mut Ws {
        &mut self.ws
    }
}

/// 下一個文字 frame（任何一種），或關閉碼。沒有上限：呼叫的人給整段等待一個上限（每秒的統計 frame 會讓每次讀取的逾時一直重來）。
/// The next text frame of any kind, or the close code. Unbounded: callers bound their whole wait, since the
/// once-a-second stats frames would keep restarting a per-read timeout.
async fn recv_any(ws: &mut Ws) -> Result<String, u16> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(t))) => return Ok(t.to_string()),
            Some(Ok(Message::Close(Some(f)))) => return Err(u16::from(f.code)),
            Some(Ok(Message::Close(None))) | None => return Err(1000),
            Some(Ok(_)) => continue,
            Some(Err(e)) => panic!("desktop socket error: {e}"),
        }
    }
}

/// 每秒的統計 frame：`telepy-ping` + `telepy-stats` 在同一個訊息裡。/ The relay's own once-a-second frame.
fn is_stats_frame(t: &str) -> bool {
    t.starts_with("11.telepy-ping,")
}

/// 一個 frame 拆成指令（瀏覽器端的長度單位）。/ One frame split into instructions (the browser's length unit).
fn instructions(frame: &str) -> Vec<Instruction> {
    let mut p = Parser::new(Unit::Utf16);
    p.push(frame.as_bytes());
    let (list, err) = p.drain();
    assert!(err.is_none() && p.buffered() == 0, "a frame holds whole instructions: {frame:?} ({err:?})");
    list
}

/// 下一個來自 guacd 的指令（原文；跳過中繼自己的統計），或關閉碼。整段等待有一個上限。
/// The next instruction from guacd (as sent; the relay's stats skipped), or the close code. The whole wait is bounded.
async fn recv(ws: &mut Desk) -> Result<String, u16> {
    wait::within("an instruction from guacd", LIMIT, async {
        loop {
            if let Some(i) = ws.queue.pop_front() {
                return Ok(i);
            }
            let t = recv_any(&mut ws.ws).await?;
            if !is_stats_frame(&t) {
                ws.queue.extend(instructions(&t).iter().map(|i| i.raw().to_string()));
            }
        }
    })
    .await
}

/// 下一個統計 frame → (ping 編號, stats JSON)。途中來自 guacd 的指令留在佇列裡給 `recv`（和併在前一個 frame 裡的一樣）。
/// The next stats frame as (ping number, stats JSON). guacd instructions met on the way stay queued for `recv`, the
/// same as ones that arrived merged into an earlier frame.
async fn recv_stats(ws: &mut Desk) -> (u64, Value) {
    wait::within("a stats frame", LIMIT, async {
        loop {
            let t = recv_any(&mut ws.ws).await.expect("socket closed before a stats frame");
            if !is_stats_frame(&t) {
                ws.queue.extend(instructions(&t).iter().map(|i| i.raw().to_string()));
                continue;
            }
            let list = instructions(&t);
            let ping = list.iter().find(|i| i.opcode() == "telepy-ping").and_then(|i| i.element(1)).and_then(|n| n.parse::<u64>().ok()).expect("ping number");
            let stats = list.iter().find(|i| i.opcode() == "telepy-stats").and_then(|i| i.element(1)).expect("stats element");
            return (ping, serde_json::from_str(stats).expect("stats JSON"));
        }
    })
    .await
}

async fn events(lab: &Lab, token: &str, tunnel_id: i64) -> Vec<Value> {
    let r = lab.app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(token)).await;
    r.json.as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn desktop_session_through_the_device() {
    let (guacd, seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let desktop = echo_service().await;
    let vnc_desktop = vnc_service().await;
    let id = dev.tunnel_id;

    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "password": "s3cret"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let start = r.json.clone();
    assert_eq!(start["target"]["host"], "127.0.0.1");
    assert_eq!(start["target"]["port"], vnc_desktop);
    assert_eq!(start["clipboard"], "both");
    assert!(start.get("password").is_none(), "the password is never echoed");
    let sid = start["session_id"].as_str().unwrap().to_string();

    let mut ws = open_ws(&lab, &start).await.unwrap();
    // 第一個指令 = tunnel UUID（空 opcode）；接著是 guacd 經裝置讀回的 echo。
    // First the tunnel UUID (empty opcode), then the echo guacd read through the device.
    assert_eq!(recv(&mut ws).await.unwrap(), encode(&["", &sid], Unit::Utf16));
    assert_eq!(recv(&mut ws).await.unwrap(), "4.sync,4.PING;");
    assert_eq!(recv(&mut ws).await.unwrap(), "4.sync,4.1000,1.2;");

    // 串流統計：回 sync 的回音與 pong，下一份統計就有畫面往返與網路往返；pong 不會到 guacd。
    // Stream stats: after the sync echo and a pong, the next stats carry both round trips; pongs stop at the relay.
    let (ping, first) = recv_stats(&mut ws).await;
    assert!(first["ms"].as_u64().is_some() && first["behind"].as_u64().is_some(), "{first}");
    ws.send(Message::Text(format!("4.sync,4.1000;11.telepy-pong,{}.{ping};", ping.to_string().len()).into())).await.unwrap();
    let mut measured = None;
    for _ in 0..5 {
        let (_, s) = recv_stats(&mut ws).await;
        if s["frame_ms"].is_number() && s["net_ms"].is_number() {
            measured = Some(s);
            break;
        }
    }
    let s = measured.expect("a stats frame with both round trips");
    assert!(s["frame_ms"].as_u64().unwrap() < 10_000 && s["net_ms"].as_u64().unwrap() < 10_000, "{s}");
    assert_eq!(s["behind"], 0, "{s}");
    wait::until("the sync echo at guacd", LIMIT, || seen.lock().unwrap().after_ready.contains(&"sync".to_string())).await;
    assert!(!seen.lock().unwrap().after_ready.iter().any(|o| o == "telepy-pong"), "{:?}", seen.lock().unwrap().after_ready);

    // 握手由後端做：guacd 連回 rendezvous，帳密在 connect 裡、不經瀏覽器。
    // The backend did the handshake: rendezvous address and the password are in `connect`.
    {
        let s = seen.lock().unwrap();
        let get = |n: &str| s.connect.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("hostname"), "127.0.0.1");
        assert_ne!(get("port"), "0");
        assert_eq!(get("password"), "s3cret");
        assert_eq!(get("username"), "");
        assert_eq!(get("VERSION_1_5_0"), "VERSION_1_5_0");
    }

    // 白名單：put / argv 被丟掉，key 轉給 guacd；VNC 預設不改遠端解析度，所以 size 也停在中繼（guacd 拿到
    // disable-display-resize）。/ Allowlist: put/argv dropped, key forwarded; a VNC session keeps the server's size
    // by default, so size stops at the relay too (and guacd got disable-display-resize).
    ws.send(Message::Text("3.put,1.0,10.text/plain;4.argv,1.1,10.text/plain,8.password;4.size,4.1024,3.768;3.key,5.65307,1.1;".into())).await.unwrap();
    wait::until("key at guacd", LIMIT, || seen.lock().unwrap().after_ready.contains(&"key".to_string())).await;
    assert!(!seen.lock().unwrap().after_ready.iter().any(|o| o == "put" || o == "argv" || o == "size"), "{:?}", seen.lock().unwrap().after_ready);
    assert_eq!(start["resize"], false);
    assert!(seen.lock().unwrap().connect.iter().any(|(k, v)| k == "disable-display-resize" && v == "true"));

    // 票證只能用一次。/ The ticket is single use.
    let mut again = open_ws(&lab, &start).await.unwrap();
    assert_eq!(recv(&mut again).await.err(), Some(4404));

    // presence + 開始事件。/ Presence and the open event.
    let present = app.state.presence.for_tunnel(id);
    assert!(present.iter().any(|e| e.kind.as_str() == "desktop" && e.username == "alice"), "{present:?}");
    let ev = events(&lab, &alice.token, id).await;
    assert!(ev.iter().any(|e| e["event"] == "desktop_open" && e["message"].as_str().unwrap().contains("Remote desktop (VNC) by alice to device:")), "{ev:?}");

    // 埠探測（RustDesk 這類不經 guacd 的桌面）：開著的埠 → reachable，關著的 → 502 target_unreachable；同一道門。
    // Port probe: an open port is reachable, a closed one answers 502; the gate is the same as start.
    let r = app.get(&format!("/api/reverse/server/{id}/desktop/probe?port={desktop}&username=ubuntu"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["reachable"], true);
    assert_eq!(r.json["target"]["port"], desktop);
    assert_eq!(r.json["username"], "ubuntu");
    let closed = free_port();
    let r = app.get(&format!("/api/reverse/server/{id}/desktop/probe?port={closed}"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY, "{}", r.text);
    assert_eq!(r.json["code"], "target_unreachable");
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/desktop/probe?port={desktop}"), None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/desktop/probe?port=0"), Some(&alice.token)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/desktop/probe?port={desktop}&lan_host_id=999999"), Some(&alice.token)).await.status, StatusCode::NOT_FOUND);

    // 憑證庫：用存好的登入開桌面，guacd 拿到的是存的密碼；綁定不同的桌面就拒絕。
    // Vault: a saved login reaches guacd; a login saved for another desktop is refused.
    let r = app.post("/api/credentials", Some(&alice.token), json!({"label": "pc vnc", "protocol": "vnc", "tunnel_id": id, "password": "from-the-vault"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let cred = r.json["id"].as_i64().unwrap();
    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "credential_id": cred})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "an RDP start cannot use a VNC login: {}", r.text);
    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "credential_id": cred})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let mut ws2 = open_ws(&lab, &r.json).await.unwrap();
    assert!(recv(&mut ws2).await.is_ok());
    wait::until("the vault password at guacd", LIMIT, || seen.lock().unwrap().connect.iter().any(|(k, v)| k == "password" && v == "from-the-vault")).await;
    let mut found = false;
    for _ in 0..50 {
        let ev = events(&lab, &alice.token, id).await;
        if ev.iter().any(|e| e["event"] == "desktop_open" && e["message"].as_str().unwrap_or("").contains("with saved login \"pc vnc\"")) {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(found, "the open event names the saved login");
    drop(ws2);

    // 別人不能停；自己可以（連線中 → 伺服器送 disconnect、關閉碼 4014）。
    // Others can't stop it; the owner can (connected → disconnect + close 4014).
    let bob = lab.user("bob").await;
    assert_eq!(app.post(&format!("/api/reverse/server/desktop/{sid}/stop"), Some(&bob.token), json!({})).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.post(&format!("/api/reverse/server/desktop/{sid}/stop"), Some(&alice.token), json!({})).await.status, StatusCode::OK);
    // 整段一個上限（每個 `recv` 各自的上限會被一直來的指令重來）。/ One limit for the whole close, not one per instruction.
    wait::within("the stopped session to close", LIMIT, async {
        loop {
            match recv(&mut ws).await {
                Ok(t) if t == "10.disconnect;" => continue,
                Ok(other) => panic!("unexpected frame {other}"),
                Err(code) => {
                    assert_eq!(code, 4014);
                    break;
                }
            }
        }
    })
    .await;
    wait::until("desktop_close event", LIMIT, || app.state.desktop.get(&sid).is_none()).await;
    let ev = events(&lab, &alice.token, id).await;
    let close = ev.iter().find(|e| e["event"] == "desktop_close" && e["message"].as_str().unwrap_or("").contains(&sid[..8])).expect("close event");
    let msg = close["message"].as_str().unwrap();
    assert!(msg.contains("closed after") && msg.contains("(stopped,") && msg.contains("to the browser") && msg.contains("frame latency avg"), "{msg}");
    wait::until("presence cleared", LIMIT, || app.state.presence.for_tunnel(id).iter().all(|e| e.kind.as_str() != "desktop")).await;
    // 自己停的，關掉的那一行就說完了；管理員停了別人的，日誌說是誰停的。/ One's own is told by its closing line; when an administrator stops somebody else's, the log says who did.
    assert!(!ev.iter().any(|e| e["event"] == "session_ended"), "{ev:?}");
    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop})).await;
    let stop = format!("/api/reverse/server/desktop/{}/stop", r.json["session_id"].as_str().unwrap());
    assert_eq!(common::log::said_of(app, &lab.admin_token, "session_ended", Method::POST, &stop, json!({})).await, ["admin ended alice's desktop session on pc"]);
    let about = common::log::about(app, &["desktop_open", "desktop_close", "session_ended"]).await;
    assert_eq!(about, ["desktop_close alice", "desktop_open alice", "session_ended alice"]);
    // 連著的停兩次：結束它的只有先到的那一次，所以日誌只有一行。後到的那一次，它還在收就也算停了，收完了就是沒有這個 session。
    // One that is connected, stopped twice: only the first ended it, so the log has one line. The other is told that it stopped while it is still winding up, and that there
    // is no such session once it is gone.
    let connected = async || {
        let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop})).await;
        let mut ws = open_ws(&lab, &r.json).await.unwrap();
        assert!(recv(&mut ws).await.is_ok());
        (r.json["session_id"].as_str().unwrap().to_string(), ws)
    };
    let (sid, _ws) = connected().await;
    let ended = [(); 2].map(|()| app.state.desktop.stop(&sid, alice.id, false).unwrap().unwrap().1);
    assert_eq!(ended, [true, false]);
    let (sid, _ws) = connected().await;
    let stop = format!("/api/reverse/server/desktop/{sid}/stop");
    let ask = || app.post(&stop, Some(&lab.admin_token), json!({}));
    let ((one, other), mut lines) = common::lines_of(app, async { tokio::join!(ask(), ask()) }).await;
    assert!(matches!([one.status.min(other.status), one.status.max(other.status)], [StatusCode::OK, StatusCode::OK | StatusCode::NOT_FOUND]), "{} {}", one.text, other.text);
    lines.retain(|(kind, _)| kind == "session_ended");
    assert_eq!(lines, common::line("session_ended", "admin ended alice's desktop session on pc"));
}

/// 瀏覽器那端先結束：按了中斷、關了頁面、連線沒打招呼就沒了（手機鎖定），`desktop_close` 各有各的說法，還有最後一次輸入是多久以前。
/// The browser's side ended first: Disconnect, a closed page and a connection that went without a word (a phone that locked)
/// each read differently in `desktop_close`, with how long ago the last input was.
#[tokio::test]
async fn desktop_close_tells_a_lost_browser_from_a_disconnect() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let desktop = vnc_service().await;
    let id = dev.tunnel_id;
    for (how, want, input) in [("disconnect", "(user,", "; last input 0s before the end"), ("page closed", "(the page closed it,", "; no input"), ("cut", "(the connection to the browser was lost,", "; no input")] {
        let r = lab.app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": desktop, "password": "s3cret"})).await;
        assert_eq!(r.status, StatusCode::OK, "{how}: {}", r.text);
        let sid = r.json["session_id"].as_str().unwrap().to_string();
        let mut ws = open_ws(&lab, &r.json).await.unwrap();
        assert!(recv(&mut ws).await.is_ok(), "{how}");
        match how {
            "disconnect" => ws.send(Message::Text("5.mouse,1.1,1.1,1.0;10.disconnect;".into())).await.unwrap(),
            "page closed" => ws.ws.close(None).await.unwrap(),
            _ => drop(ws),
        }
        let msg = wait::some("the desktop_close event", LIMIT, async || {
            events(&lab, &alice.token, id).await.iter().filter(|e| e["event"] == "desktop_close").filter_map(|e| e["message"].as_str()).find(|m| m.contains(&sid[..8])).map(str::to_string)
        })
        .await;
        assert!(msg.contains(want) && msg.contains(input), "{how}: {msg}");
    }
}

/// 睡著的手機不收也不關：中繼卡在傳送時，REST stop 還是馬上把名額還回來，下一個人（或同一個人回來時）連得上。
/// A sleeping phone neither reads nor closes: with the relay stuck in a send, a REST stop still gives the slot back at once.
#[tokio::test]
async fn a_sleeping_browser_gives_its_slot_back_when_stopped() {
    let (guacd, seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let desktop = vnc_service().await;
    sqlx::query("UPDATE site_settings_sitesettings SET desktop_max_sessions = 1 WHERE id = 1").execute(&app.state.db.write).await.unwrap();
    let path = format!("/api/reverse/server/{}/desktop/start", dev.tunnel_id);
    let body = json!({"protocol": "vnc", "username": "ubuntu", "port": desktop, "password": "flood"});
    let r = app.post(&path, Some(&alice.token), body.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let _asleep = open_ws(&lab, &r.json).await.unwrap();
    wait::until("nobody takes the picture any more", LIMIT, || seen.lock().unwrap().stalled).await;
    let stopped = std::time::Instant::now();
    let r = app.post(&format!("/api/reverse/server/desktop/{}/stop", r.json["session_id"].as_str().unwrap()), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    wait::until("the slot is free", LIMIT, || app.state.desktop.count() == 0).await;
    assert!(stopped.elapsed() < Duration::from_secs(3), "the slot came back after {:?}", stopped.elapsed());
    assert_eq!(app.post(&path, Some(&alice.token), body).await.status, StatusCode::OK);
}

/// 剪貼簿：每個人自己選方向（個人設定，或這次連線帶的值），站台設定是上限；guacd 拿到對應的 disable-copy / disable-paste。
/// Clipboard: each user's own direction (saved, or sent with the start) under the site's limit, enforced through guacd.
#[tokio::test]
async fn desktop_clipboard_is_the_users_choice_within_the_site_limit() {
    let (guacd, seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let vnc_desktop = vnc_service().await;
    let id = dev.tunnel_id;
    let start = |body: Value| {
        let token = alice.token.clone();
        async move { app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&token), body).await }
    };
    // 開 WS 讓 guacd 握手，回 guacd 拿到的兩個剪貼簿參數。/ Open the socket and return guacd's two clipboard arguments.
    let guacd_clipboard = |start: Value| {
        let lab = &lab;
        let seen = seen.clone();
        async move {
            seen.lock().unwrap().connect.clear();
            let mut ws = open_ws(lab, &start).await.unwrap();
            assert!(recv(&mut ws).await.is_ok());
            wait::until("connect at guacd", LIMIT, || !seen.lock().unwrap().connect.is_empty()).await;
            let s = seen.lock().unwrap();
            let get = |n: &str| s.connect.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap_or_default();
            (get("disable-copy"), get("disable-paste"))
        }
    };

    // 個人設定：預設 both，上限跟著回來；壞值 400。/ The user setting: both by default, the limit alongside; bad values are 400s.
    let r = app.get("/api/user/settings", Some(&alice.token)).await;
    assert_eq!((r.json["desktop_clipboard"].as_str(), r.json["desktop_clipboard_limit"].as_str()), (Some("both"), Some("both")), "{}", r.text);
    for bad in [json!("sideways"), json!(1)] {
        let r = app.post("/api/user/settings", Some(&alice.token), json!({"desktop_clipboard": bad})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad} → {}", r.text);
        assert!(r.json["desktop_clipboard"].is_array(), "{}", r.text);
    }
    let r = app.post("/api/user/settings", Some(&alice.token), json!({"desktop_clipboard": "off"})).await;
    assert_eq!((r.status, r.json["desktop_clipboard"].as_str()), (StatusCode::OK, Some("off")), "{}", r.text);

    // 沒帶 clipboard = 用個人設定（off）：兩個方向都關。/ No clipboard in the start = the saved choice (off).
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["clipboard"].as_str(), r.json["clipboard_limit"].as_str()), (Some("off"), Some("both")));
    assert_eq!(guacd_clipboard(r.json.clone()).await, ("true".into(), "true".into()));

    // 這次帶的值優先於個人設定。/ The value sent with the start wins over the saved one.
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "clipboard": "both"})).await;
    assert_eq!(r.json["clipboard"], "both", "{}", r.text);
    assert_eq!(guacd_clipboard(r.json.clone()).await, (String::new(), String::new()));

    // 站台上限 to_remote：要 both 只拿到 to_remote，複製出來的方向由 guacd 關掉。
    // A to_remote site limit: asking for both gets to_remote, and guacd blocks copying out.
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"desktop_clipboard": "to_remote"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/user/settings", Some(&alice.token)).await.json["desktop_clipboard_limit"], "to_remote");
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "clipboard": "both"})).await;
    assert_eq!((r.json["clipboard"].as_str(), r.json["clipboard_limit"].as_str()), (Some("to_remote"), Some("to_remote")), "{}", r.text);
    assert_eq!(guacd_clipboard(r.json.clone()).await, ("true".into(), String::new()));

    // 壞的 clipboard → 欄位錯誤，不開通道。/ A bad clipboard value is a field error.
    for bad in [json!("sideways"), json!(true)] {
        let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "clipboard": bad})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad} → {}", r.text);
        assert!(r.json["clipboard"].is_array(), "{}", r.text);
    }
}

#[tokio::test]
async fn desktop_screens_are_asked_over_the_device_connection() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| c.guacd_addr = guacd.clone());
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    // 假 macOS：`uname -s` 回 Darwin，`system_profiler` 不存在 → os 知道、清單空。
    // Pretend macOS: uname answers Darwin, system_profiler is missing: the OS is known, the list empty.
    let mac = lab.machine_with("mac", &[("nat", &[&lab.service])], common::lab::MachineOpts { pretend_darwin: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "mac", &mac).await;
    lab.username(&alice, &dev, "nat").await;
    let id = dev.tunnel_id;

    let r = app.get(&format!("/api/reverse/server/{id}/desktop/screens?username=nat"), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["os"], "darwin");
    assert!(r.json["source"].is_null());
    assert_eq!(r.json["screens"].as_array().map(Vec::len), Some(0));
    assert_eq!(r.json["username"], "nat");

    // 沒有 uname 也沒有 PowerShell 的裝置：unknown。/ Neither uname nor PowerShell: unknown.
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], false).await;
    let dev2 = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev2, "ubuntu").await;
    let r = app.get(&format!("/api/reverse/server/{}/desktop/screens", dev2.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["os"], "unknown");
    assert_eq!(r.json["screens"].as_array().map(Vec::len), Some(0));

    // 和 start 同一道門：沒有分享給 bob → 403；不在允許清單的帳號 → 403。/ Same gate as start.
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/desktop/screens?username=nat"), Some(&bob.token)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(&format!("/api/reverse/server/{id}/desktop/screens?username=root"), Some(&alice.token)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get("/api/reverse/server/999999/desktop/screens", Some(&alice.token)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn desktop_refusals() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service]), ("admin", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.username(&alice, &dev, "admin").await;
    let desktop = echo_service().await;
    let id = dev.tunnel_id;
    let start = |token: String, body: Value| async move { app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&token), body).await };

    // 沒權限 / 不允許的帳號。/ No access, or an account outside the allow-list.
    let r = start(bob.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    lab.share(&alice, &dev, &carol, "view", &[ubuntu]).await;
    let r = start(carol.token.clone(), json!({"protocol": "rdp", "username": "admin", "port": desktop})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = start(carol.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.post(&format!("/api/reverse/server/desktop/{}/stop", r.json["session_id"].as_str().unwrap()), Some(&carol.token), json!({})).await.status, StatusCode::OK);

    // 欄位驗證。/ Field validation.
    for body in [json!({"username": "ubuntu"}), json!({"protocol": "ssh", "username": "ubuntu"}), json!({"protocol": "rdp", "username": "ubuntu", "port": 0})] {
        let r = start(alice.token.clone(), body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body} → {}", r.text);
    }

    // 目標沒在聽 → 502 target_unreachable。/ Nothing listening → 502.
    let r = start(alice.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "port": free_port()})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("target_unreachable")), "{}", r.text);

    // 裝置的 sshd 不允許轉發 → 502 forwarding_disabled。/ The device's sshd forbids forwarding → 502.
    let locked = lab.machine("locked", &[("ubuntu", &[&lab.service])], false).await;
    let locked_dev = lab.device(&alice, "locked", &locked).await;
    lab.username(&alice, &locked_dev, "ubuntu").await;
    let r = app.post(&format!("/api/reverse/server/{}/desktop/start", locked_dev.tunnel_id), Some(&alice.token), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("forwarding_disabled")), "{}", r.text);

    // 別條隧道的區網主機 → 404。/ A LAN host of another tunnel → 404.
    let other_pc = lab.machine("other-pc", &[("ubuntu", &[&lab.service])], true).await;
    let other = lab.device(&bob, "other", &other_pc).await;
    let r = app.post(&format!("/api/reverse/server/{}/lan/hosts", other.tunnel_id), Some(&bob.token), json!({"address": "127.0.0.1"})).await;
    let foreign = r.json["id"].as_i64().unwrap();
    let r = start(alice.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "lan_host_id": foreign, "port": desktop})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    // 自己這條的區網主機可以。/ This tunnel's own LAN host works.
    let r = app.post(&format!("/api/reverse/server/{id}/lan/hosts"), Some(&alice.token), json!({"address": "localhost", "label": "nas"})).await;
    let mine = r.json["id"].as_i64().unwrap();
    let r = start(alice.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "lan_host_id": mine, "port": desktop})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["target"]["host"].as_str(), r.json["target"]["label"].as_str()), (Some("localhost"), Some("nas")));
    let unclaimed = r.json.clone();

    // 上限：一個還沒認領的 session 也算。/ The cap counts unclaimed sessions too.
    sqlx::query("UPDATE site_settings_sitesettings SET desktop_max_sessions = 1 WHERE id = 1").execute(&app.state.db.write).await.unwrap();
    let r = start(alice.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("desktop_busy")), "{}", r.text);
    // 停掉沒認領的 → 它的票證失效。/ Stopping an unclaimed session voids its ticket.
    assert_eq!(app.post(&format!("/api/reverse/server/desktop/{}/stop", unclaimed["session_id"].as_str().unwrap()), Some(&alice.token), json!({})).await.status, StatusCode::OK);
    let mut ws = open_ws(&lab, &unclaimed).await.unwrap();
    assert_eq!(recv(&mut ws).await.err(), Some(4404));

    // 站台關閉 → 503 desktop_disabled。/ Switched off → 503.
    sqlx::query("UPDATE site_settings_sitesettings SET desktop_enabled = 0 WHERE id = 1").execute(&app.state.db.write).await.unwrap();
    let r = start(alice.token.clone(), json!({"protocol": "rdp", "username": "ubuntu", "port": desktop})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("desktop_disabled")), "{}", r.text);
    sqlx::query("UPDATE site_settings_sitesettings SET desktop_enabled = 1, desktop_max_sessions = 4 WHERE id = 1").execute(&app.state.db.write).await.unwrap();

    // 裝置離線（隧道存在但沒有 forward）→ 502 device_offline。/ No tunnel up → 502 device_offline.
    let key = lab.keygen("ghost-tunnel");
    let ghost = telepy_server::db::tunnels::create(
        &app.state.db,
        telepy_server::db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "ghost", key: &key.public, reverse_port: free_port() as i64, description: None },
    )
    .await
    .unwrap();
    let ghost_dev = Device { tunnel_id: ghost.id, name: "ghost".into(), reverse_port: ghost.reverse_port as u16, target: pc.clone(), key };
    lab.username(&alice, &ghost_dev, "ubuntu").await;
    let r = app.post(&format!("/api/reverse/server/{}/desktop/start", ghost.id), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("device_offline")), "{}", r.text);

    // 站台設定的值域。/ Site-setting validation.
    for (k, v) in [("desktop_clipboard", json!("sideways")), ("desktop_max_resolution", json!(100)), ("desktop_session_idle_timeout", json!(-1))] {
        let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({ k: v })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{k}={v} → {}", r.text);
    }
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"desktop_clipboard": "to_remote"})).await;
    assert_eq!(r.json["values"]["desktop_clipboard"], "to_remote", "{}", r.text);
}

/// RDP 預檢：交給 guacd 之前先確定那裡是 RDP 伺服器。接了就關、別的服務都在 REST 擋下並說是哪一種；裝置是 WSL 時說；
/// 真的 RDP 伺服器照常開始，回應與 desktop_open 寫出它要的安全層。
/// RDP pre-flight: before guacd gets the target, make sure an RDP server is there. A port that closes at once or
/// another service is stopped at the REST call with which one it is, WSL devices are named as such, and a real RDP
/// server starts as before with its security layer in the answer and in desktop_open.
#[tokio::test]
async fn desktop_rdp_preflight_says_what_answered() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    let start = |body: Value| {
        let token = alice.token.clone();
        async move { app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&token), body).await }
    };
    let closer = not_rdp_service("close").await;
    let ssh = not_rdp_service("ssh").await;
    let rdp = echo_service().await;

    // 接了就關：沒有 RDP 伺服器。/ Closed at once: no RDP server.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": closer})).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["wsl"].as_bool()), (StatusCode::BAD_GATEWAY, Some("rdp_no_answer"), Some(false)), "{}", r.text);
    assert!(r.json["error"].as_str().unwrap().contains(&format!("pc:{closer}")), "{}", r.text);
    // 別的服務：說是 SSH。/ Another service: said to be SSH.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": ssh})).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["seen"].as_str()), (StatusCode::BAD_GATEWAY, Some("rdp_not_rdp"), Some("ssh")), "{}", r.text);
    // VNC 不做 RDP 預檢。/ VNC skips the RDP pre-flight.
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": ssh, "password": "x"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["rdp"].is_null());
    assert_eq!(app.post(&format!("/api/reverse/server/desktop/{}/stop", r.json["session_id"].as_str().unwrap()), Some(&alice.token), json!({})).await.status, StatusCode::OK);

    // 裝置回報的核心是 WSL：目標是裝置本身時說；區網主機不算。/ A WSL kernel: said for the device itself, not for a LAN host.
    let period = app.state.gateway.period(dev.at()).expect("connected");
    let wsl = telepy_server::db::periods::Probed { hostname: Some("NATLEE".into()), facts: Some(r#"{"kernel":"Linux 6.18.33.2-microsoft-standard-WSL2"}"#.into()), ..Default::default() };
    assert_eq!(app.state.gateway.store_probe(&period, wsl).await, telepy_server::gateway::Stored::Yes);
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": closer})).await;
    assert_eq!((r.json["code"].as_str(), r.json["wsl"].as_bool()), (Some("rdp_no_answer"), Some(true)), "{}", r.text);
    let host = app.post(&format!("/api/reverse/server/{id}/lan/hosts"), Some(&alice.token), json!({"address": "localhost", "label": "nas"})).await.json["id"].as_i64().unwrap();
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": closer, "lan_host_id": host})).await;
    assert_eq!((r.json["code"].as_str(), r.json["wsl"].as_bool()), (Some("rdp_no_answer"), Some(false)), "{}", r.text);
    assert!(r.json["error"].as_str().unwrap().contains(&format!("localhost:{closer}")), "{}", r.text);

    // 真的 RDP 伺服器：照常開始，回應帶它要的安全層，desktop_open 也寫。/ A real RDP server: starts, with its security layer.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": rdp, "login": "a", "password": "b"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["rdp"], json!({"security": "nla_ex", "failure": null}));
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    let _ = recv(&mut ws).await;
    let token = alice.token.clone();
    let mut opened = String::new();
    for _ in 0..50 {
        if let Some(e) = events(&lab, &token, id).await.into_iter().rev().find(|e| e["event"] == "desktop_open") {
            opened = e["message"].as_str().unwrap_or_default().to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(opened.contains("(RDP, NLA)"), "{opened}");
}

/// RDP 的聲音：開了 → 握手給 audio/L8 + audio/L16、不帶 disable-audio，guacd 的音訊串流（audio / blob / end）
/// 原樣到瀏覽器，瀏覽器的 ack 回到 guacd，但瀏覽器自己送的 audio（麥克風）被擋。沒開 → disable-audio、握手不給格式；
/// VNC 帶 audio 也當沒開。
/// RDP sound: offered in the handshake when asked, the audio stream reaches the browser, the browser's ack reaches
/// guacd and a browser `audio` (a microphone) is dropped. Off = `disable-audio`; VNC never has sound.
#[tokio::test]
async fn desktop_rdp_sound_is_offered_and_relayed() {
    let (guacd, seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let desktop = echo_service().await;
    let vnc_desktop = vnc_service().await;
    let id = dev.tunnel_id;
    let token = alice.token.clone();
    let start = |body: Value| {
        let token = token.clone();
        async move { app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&token), body).await }
    };

    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "login": "a", "password": "b", "audio": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["audio"], true);
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    let mut got = String::new();
    wait::within("the end of the audio stream", LIMIT, async {
        while !got.contains("3.end,1.1;") {
            got.push_str(&recv(&mut ws).await.expect("the audio stream"));
        }
    })
    .await;
    assert!(got.contains("5.audio,1.1,31.audio/L16;rate=44100,channels=2;") && got.contains("4.blob,1.1,8.AAAAAA==;"), "{got}");
    {
        let s = seen.lock().unwrap();
        assert_eq!(s.audio, ["audio/L8", "audio/L16"]);
        assert_eq!(s.connect.iter().find(|(k, _)| k == "disable-audio").map(|(_, v)| v.as_str()), Some(""), "sound on = no disable-audio");
    }
    // 瀏覽器回 ack（接受串流）→ 到 guacd；瀏覽器送 audio（麥克風）→ 擋下。/ The ack passes, a microphone stream does not.
    ws.send(Message::Text("3.ack,1.1,2.OK,1.0;5.audio,1.2,9.audio/L16;4.blob,1.2,4.AAAA;3.key,5.65307,1.1;".into())).await.unwrap();
    wait::until("ack and key at guacd", LIMIT, || {
        let s = seen.lock().unwrap();
        s.after_ready.contains(&"ack".to_string()) && s.after_ready.contains(&"key".to_string())
    })
    .await;
    assert!(!seen.lock().unwrap().after_ready.iter().any(|o| o == "audio"), "{:?}", seen.lock().unwrap().after_ready);
    let ev = events(&lab, &alice.token, id).await;
    assert!(ev.iter().any(|e| e["event"] == "desktop_open" && e["message"].as_str().unwrap().contains("Remote desktop (RDP, NLA, sound) by alice")), "{ev:?}");
    drop(ws);
    // 結束那句帶聲音的量（中繼數 guacd 聲音串流上的 blob）。/ The close line carries the sound byte count.
    let closed = |needle: &'static str| {
        let lab = &lab;
        let token = alice.token.clone();
        async move {
            for _ in 0..50 {
                let ev = events(lab, &token, id).await;
                if let Some(m) = ev.iter().filter(|e| e["event"] == "desktop_close").filter_map(|e| e["message"].as_str()).find(|m| m.contains(needle)) {
                    return m.to_string();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("no desktop_close containing {needle:?}: {:?}", events(lab, &token, id).await);
        }
    };
    let m = closed(", sound 8 B").await;
    assert!(!m.contains("no sound channel"), "{m}");

    // 要了聲音、RDP 伺服器卻沒開聲音通道：日誌講清楚。/ Sound asked for but the server opened no sound channel.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "login": "silent", "password": "b", "audio": true})).await;
    assert_eq!(r.json["audio"], true);
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    assert!(recv(&mut ws).await.is_ok());
    wait::until("the silent server's handshake", LIMIT, || seen.lock().unwrap().connect.iter().any(|(k, v)| k == "username" && v == "silent")).await;
    drop(ws);
    closed("no sound channel from the RDP server").await;

    // 沒開聲音（預設）→ disable-audio、握手不給格式。/ Sound off (the default): disable-audio, no formats.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "login": "a", "password": "b"})).await;
    assert_eq!(r.json["audio"], false);
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    assert!(recv(&mut ws).await.is_ok());
    wait::until("the second handshake", LIMIT, || seen.lock().unwrap().connect.iter().any(|(k, v)| k == "disable-audio" && v == "true")).await;
    assert!(seen.lock().unwrap().audio.is_empty());
    drop(ws);

    // VNC 沒有聲音：帶 true 也回 false；型別錯 → 400。/ VNC never has sound; a non-boolean is a field error.
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "audio": true})).await;
    assert_eq!(r.json["audio"], false, "{}", r.text);
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "audio": "loud"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json["audio"][0].is_string(), "{}", r.text);
}

/// 失去權限（允許帳號被拿掉）：連線中的桌面馬上以 4009 結束（原因 = 存取變了），`desktop_close` 說為什麼。
/// Losing access (the hop account removed): a connected desktop ends at once with 4009, and `desktop_close` says why.
#[tokio::test]
async fn desktop_ends_when_access_is_lost() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let vnc_desktop = vnc_service().await;
    let id = dev.tunnel_id;

    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&bob.token), json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "password": "x"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    assert!(recv(&mut ws).await.is_ok(), "the tunnel UUID");
    wait::until("desktop presence", LIMIT, || app.state.presence.for_tunnel(id).iter().any(|e| e.kind.as_str() == "desktop")).await;
    let started = std::time::Instant::now();
    let r = app.patch(&format!("/tunnels/share/{id}/{}/allowed-usernames", bob.id), Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 整段等待一個上限：每秒的統計 frame 會讓每次讀取的逾時一直重來。/ One limit for the whole wait: stats frames arrive every second.
    let reason = wait::within("the desktop socket to close", LIMIT, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(f)))) => break (u16::from(f.code), f.reason.to_string()),
                Some(Ok(_)) => continue,
                other => panic!("unexpected {other:?}"),
            }
        }
    })
    .await;
    assert_eq!(reason, (4009, format!("4009 {}", telepy_server::access_recheck::ENDED_BY)));
    assert!(started.elapsed() < Duration::from_secs(5), "ended right after the change, not by a later sweep");
    wait::until("presence cleared", LIMIT, || app.state.presence.for_tunnel(id).iter().all(|e| e.kind.as_str() != "desktop")).await;
    let mut found = None;
    for _ in 0..50 {
        found = events(&lab, &alice.token, id).await.into_iter().find(|e| e["event"] == "desktop_close");
        if found.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let msg = found.expect("desktop_close")["message"].as_str().unwrap().to_string();
    assert!(msg.contains("(ended,") && msg.contains("the login account is no longer allowed"), "{msg}");
}

/// 開著的時候通道換了裝置金鑰：4024，`desktop_close` 也這樣說；只改名不斷線。/ The tunnel gets another device key while it is open: 4024,
/// and `desktop_close` says so; a rename alone does not end it.
#[tokio::test]
async fn desktop_says_the_tunnels_device_changed() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    let port = vnc_service().await;
    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": port, "password": "x"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    assert!(recv(&mut ws).await.is_ok(), "the tunnel UUID");
    let one = format!("/api/reverse/server/keys/{id}");
    let r = app.patch(&one, Some(&alice.token), json!({"host_friendly_name": "renamed"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.patch(&one, Some(&alice.token), json!({"key": lab.keygen("another-machine").public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let code = wait::within("the socket to close", Duration::from_secs(5), async {
        loop {
            if let Err(code) = recv(&mut ws).await {
                break code;
            }
        }
    })
    .await;
    assert_eq!(code, 4024);
    let found = wait::some("the desktop_close event", Duration::from_secs(5), async || events(&lab, &alice.token, id).await.into_iter().find(|e| e["event"] == "desktop_close")).await;
    let msg = found["message"].as_str().unwrap();
    assert!(msg.contains("(the tunnel's device changed,"), "{msg}");
}

/// 解析度：RDP 預設跟著瀏覽器的框（resize-method display-update），站台上限等比夾住握手的大小與之後的每個
/// `size`；固定解析度的 RDP 不帶 resize-method、`size` 停在中繼；VNC 要求跟著時不帶 disable-display-resize。
/// Resolution: RDP follows the frame by default, the site ceiling scales the handshake and every later `size`
/// keeping the shape; a fixed RDP size drops `size` at the relay; a VNC session asked to follow omits disable-display-resize.
#[tokio::test]
async fn desktop_resolution_follows_the_window_within_the_site_limit() {
    let (guacd, seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pc = lab.machine("pc", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pc", &pc).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let desktop = echo_service().await;
    let vnc_desktop = vnc_service().await;
    let id = dev.tunnel_id;
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"desktop_max_resolution": 1600})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let token = alice.token.clone();
    let start = |body: Value| {
        let token = token.clone();
        async move { app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&token), body).await }
    };
    let get = |n: &str| seen.lock().unwrap().connect.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());

    // RDP、跟著視窗（預設）：2880×1800 的框（HiDPI）→ 等比夾成 1600×1000。/ RDP following the window (the default).
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "login": "a", "password": "b"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["resize"], true);
    assert_eq!(r.json["max_resolution"], 1600);
    let mut ws = open_ws_sized(&lab, &r.json, 2880, 1800).await.unwrap();
    recv(&mut ws).await.unwrap();
    wait::until("the RDP handshake", LIMIT, || get("resize-method").is_some()).await;
    assert_eq!(get("resize-method").as_deref(), Some("display-update"));
    assert_eq!((get("width").as_deref(), get("height").as_deref()), (Some("1600"), Some("1000")));
    assert_eq!(seen.lock().unwrap().handshake_size[..2], ["1600".to_string(), "1000".to_string()]);
    // 視窗變大：瀏覽器送 3840×2160，guacd 拿到 1600×900；變小的 1280×720 原樣過。
    // The window grows: 3840×2160 reaches guacd as 1600×900; a smaller 1280×720 passes unchanged.
    ws.send(Message::Text("4.size,4.3840,4.2160;4.size,4.1280,3.720;".into())).await.unwrap();
    wait::until("both sizes at guacd", LIMIT, || seen.lock().unwrap().sizes.len() >= 2).await;
    assert_eq!(seen.lock().unwrap().sizes[..2], [vec!["1600".to_string(), "900".to_string()], vec!["1280".to_string(), "720".to_string()]]);
    drop(ws);
    wait::until("the session to end", LIMIT, || app.state.desktop.count() == 0).await;
    seen.lock().unwrap().sizes.clear();
    seen.lock().unwrap().connect.clear();

    // RDP、固定解析度：不帶 resize-method，`size` 停在中繼。/ A fixed RDP size: no resize-method, `size` dropped.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "login": "a", "password": "b", "resize": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["resize"], false);
    let mut ws = open_ws_sized(&lab, &r.json, 1280, 720).await.unwrap();
    recv(&mut ws).await.unwrap();
    // 第一幀之後鍵盤才會轉給 guacd。/ Keys reach guacd only after its first frame.
    assert_eq!(recv(&mut ws).await.unwrap(), "4.sync,4.PING;");
    wait::until("the fixed handshake", LIMIT, || get("width").is_some()).await;
    assert_eq!(get("resize-method").as_deref(), Some(""), "guacd sees no resize method");
    assert_eq!((get("width").as_deref(), get("height").as_deref()), (Some("1280"), Some("720")));
    ws.send(Message::Text("4.size,4.1920,4.1080;3.key,5.65307,1.1;".into())).await.unwrap();
    wait::until("key at guacd", LIMIT, || seen.lock().unwrap().after_ready.iter().filter(|o| *o == "key").count() >= 1).await;
    assert!(seen.lock().unwrap().sizes.is_empty(), "{:?}", seen.lock().unwrap().sizes);
    let ev = events(&lab, &alice.token, id).await;
    assert!(ev.iter().any(|e| e["event"] == "desktop_open" && e["message"].as_str().unwrap().contains("(RDP, NLA, fixed size)")), "{ev:?}");
    drop(ws);
    wait::until("the session to end", LIMIT, || app.state.desktop.count() == 0).await;
    seen.lock().unwrap().connect.clear();

    // VNC、要求跟著視窗：guacd 不帶 disable-display-resize，`size` 夾過後轉送。/ VNC asked to follow the window.
    let r = start(json!({"protocol": "vnc", "username": "ubuntu", "port": vnc_desktop, "password": "b", "resize": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["resize"], true);
    let mut ws = open_ws_sized(&lab, &r.json, 1024, 768).await.unwrap();
    recv(&mut ws).await.unwrap();
    wait::until("the VNC handshake", LIMIT, || get("disable-display-resize").is_some()).await;
    assert_eq!(get("disable-display-resize").as_deref(), Some(""));
    ws.send(Message::Text("4.size,4.2400,4.1200;".into())).await.unwrap();
    wait::until("the VNC size at guacd", LIMIT, || !seen.lock().unwrap().sizes.is_empty()).await;
    assert_eq!(seen.lock().unwrap().sizes[0], ["1600".to_string(), "800".to_string()]);

    // 壞的值：400。/ A bad value is a field error.
    let r = start(json!({"protocol": "rdp", "username": "ubuntu", "port": desktop, "resize": "yes"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
}

/// VNC 伺服器只給 VeNCrypt X509Plain（Raspberry Pi OS 的 wayvnc）：guacd 做不了，後端替它做 TLS 和帳密，guacd 看到的是
/// 不用驗證的伺服器；密碼錯、沒填帳號各有自己的關閉碼，原因寫進 `desktop_close`。
/// A VNC server that only offers VeNCrypt X509Plain (Raspberry Pi OS's wayvnc): Telepy does the TLS and the login guacd
/// cannot, and guacd sees a server without authentication; a wrong password and a missing username have their own
/// close codes, with the reason in `desktop_close`.
#[tokio::test]
async fn desktop_vnc_vencrypt_is_handled_for_guacd() {
    let (guacd, _seen) = fake_guacd().await;
    let Some(mut lab) = Lab::start().await else { return };
    lab.reconfigure(|c| {
        c.guacd_addr = guacd.clone();
        c.desktop_callback_host = "127.0.0.1".into();
    });
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let pi = lab.machine("pi", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "pi", &pi).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let wayvnc = wayvnc_service().await;
    let id = dev.tunnel_id;
    let close_message = |needle: &'static str| {
        let (lab, token) = (&lab, alice.token.clone());
        async move {
            for _ in 0..50 {
                if let Some(e) = events(lab, &token, id).await.into_iter().find(|e| e["event"] == "desktop_close" && e["message"].as_str().unwrap_or_default().contains(needle)) {
                    return e["message"].as_str().unwrap().to_string();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("no desktop_close with {needle:?}");
        }
    };

    let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": wayvnc, "login": "pi", "password": "raspberry"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sid = r.json["session_id"].as_str().unwrap().to_string();
    let mut ws = open_ws(&lab, &r.json).await.unwrap();
    assert_eq!(recv(&mut ws).await.unwrap(), encode(&["", &sid], Unit::Utf16));
    assert_eq!(recv(&mut ws).await.unwrap(), "4.sync,4.PING;", "guacd's bytes went through Telepy's TLS to the desktop and back");
    ws.send(Message::Text("10.disconnect;".into())).await.unwrap();
    let msg = close_message("VeNCrypt").await;
    assert!(msg.contains("; VNC: VeNCrypt X509Plain by Telepy"), "{msg}");

    for (login, password, code, why) in [("pi", "wrong", 4022, "rejected the login: Invalid username or password"), ("", "raspberry", 4020, "no username was given")] {
        let r = app.post(&format!("/api/reverse/server/{id}/desktop/start"), Some(&alice.token), json!({"protocol": "vnc", "username": "ubuntu", "port": wayvnc, "login": login, "password": password})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let mut ws = open_ws(&lab, &r.json).await.unwrap();
        let closed = wait::within("the desktop socket to close", LIMIT, async {
            loop {
                match ws.next().await {
                    Some(Ok(Message::Close(Some(f)))) => break (u16::from(f.code), f.reason.to_string()),
                    Some(Ok(Message::Text(t))) => assert!(!t.contains("5.error"), "the reason arrives before guacd's generic error: {t}"),
                    Some(Ok(_)) => continue,
                    other => panic!("unexpected {other:?}"),
                }
            }
        })
        .await;
        assert_eq!(closed, (code, code.to_string()), "{why}");
        let msg = close_message(why).await;
        assert!(msg.contains("(vnc security,"), "{msg}");
    }
}
