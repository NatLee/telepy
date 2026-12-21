//! DNS：198.18.0.2 上的回答、問 VPN 後面的 DNS 伺服器（經裝置走 TCP）、問不到時的處理，以及這台電腦的名稱設定（`Dns`）。
//! DNS: the answers at 198.18.0.2, asking DNS servers behind the VPN (as TCP through the device), what happens when one can't be asked, and this computer's name settings (`Dns`).

use super::*;

/// 經裝置連一台 DNS 伺服器最多等多久（一般連線是 20 秒；解析程式自己幾秒就放棄了）。
/// How long a DNS server may take to accept the device's connection (20 s for ordinary connections; resolvers give up within seconds).
const DNS_CONNECT: Duration = Duration::from_secs(6);
/// 連上之後整個問答最多多久。/ How long the whole exchange may take once connected.
const DNS_ANSWER: Duration = Duration::from_secs(10);
/// 名稱改由裝置找之後，多久再試一次那台 DNS 伺服器。/ How long until a DNS server is tried again once names went to the device.
const DNS_RETRY: Duration = Duration::from_secs(300);

/// `DNS_RETRY`，或 `TELEPY_VPN_DNS_RETRY`（秒；給實驗室用，五分鐘太久）。/ `DNS_RETRY`, or `TELEPY_VPN_DNS_RETRY` (seconds; for the lab, where five minutes is too long).
fn dns_retry() -> Duration {
    std::env::var("TELEPY_VPN_DNS_RETRY").ok().and_then(|v| v.parse().ok()).map_or(DNS_RETRY, Duration::from_secs)
}

/// 一個 DNS 查詢經 SOCKS 用 TCP 問那台 DNS 伺服器。問不到時說是哪一種（`vpn::DnsFail`）。
/// One DNS query asked of a server over TCP through SOCKS. A failure says which kind (`vpn::DnsFail`).
async fn dns_over_tcp(ctx: &Ctx, server: Ipv4Addr, query: &[u8]) -> std::result::Result<Vec<u8>, vpn::DnsFail> {
    let mut s = match socks_connect_within(ctx, &vpn::socks5_connect(server, 53), DNS_CONNECT).await {
        Ok(s) => s,
        Err(Fail::Refused(why)) => return Err(vpn::DnsFail::Unreachable(why)),
        Err(Fail::Busy(why)) => {
            ctx.note("busy".to_string(), why.to_string());
            return Err(vpn::DnsFail::NotItsFault);
        }
        Err(Fail::Down) => return Err(vpn::DnsFail::NotItsFault),
    };
    // 整個問答一個期限：以前只有長度那兩個位元組有，伺服器送了長度就不動的話，這條連線會一直留著。
    // One limit for the whole exchange: only the two length bytes had one, so a server that sent a length and then
    // nothing kept this connection for good.
    let answer = tokio::time::timeout(DNS_ANSWER, async {
        s.write_all(&vpn::dns_tcp_frame(query)).await.ok()?;
        let mut len = [0u8; 2];
        s.read_exact(&mut len).await.ok()?;
        let mut answer = vec![0u8; usize::from(u16::from_be_bytes(len))];
        s.read_exact(&mut answer).await.ok()?;
        Some(answer)
    })
    .await;
    match answer {
        Ok(Some(answer)) => Ok(answer),
        _ => Err(vpn::DnsFail::Silent),
    }
}

/// 問某台 DNS 伺服器的一個查詢，連同問不到時的處理：已經知道它經裝置問不到的，名稱直接由裝置找（隔 `DNS_RETRY`
/// 在背景再試那台伺服器一次，通了就改回去）；這次才問不到的，照 `Ctx::dns_failed` 決定。回傳要回給程式的答案。
/// One query for a DNS server, with what happens when it can't be asked: for a server already known not to answer
/// through the device, the device finds the name at once (and every `DNS_RETRY` that server is tried again in the
/// background, going back to it when it answers); a failure now is decided by `Ctx::dns_failed`. Returns the answer
/// for the program.
async fn dns_ask(ctx: &Arc<Ctx>, server: Ipv4Addr, query: &[u8]) -> Option<Vec<u8>> {
    let by_device = |ctx: &Ctx| ctx.fake.lock().ok().and_then(|mut f| vpn::answer_any(query, &mut f));
    // Some(要不要現在重試) = 這台的名稱由裝置找。/ Some(whether to retry now) = the device finds this server's names.
    let known = ctx.dns_by_device.lock().ok().and_then(|mut m| {
        let (since, retrying) = m.get_mut(&server)?;
        let due = !*retrying && since.elapsed() >= dns_retry();
        *retrying |= due;
        Some(due)
    });
    match known {
        Some(due) => {
            if due {
                let (ctx, query) = (ctx.clone(), query.to_vec());
                tokio::spawn(async move {
                    let back = dns_over_tcp(&ctx, server, &query).await.is_ok();
                    if let Ok(mut m) = ctx.dns_by_device.lock() {
                        if back {
                            m.remove(&server);
                        } else {
                            m.insert(server, (Instant::now(), false));
                        }
                    }
                    if back {
                        ctx.note(format!("dns back {server}"), format!("DNS server {server} answers through the device again; lookups go to it."));
                    }
                });
            }
            by_device(ctx)
        }
        None => match dns_over_tcp(ctx, server, query).await {
            Ok(answer) => Some(answer),
            Err(fail) => match ctx.dns_failed(server, &fail).await {
                Some(vpn::DnsWay::ByDevice) => by_device(ctx),
                _ => None,
            },
        },
    }
}

/// 送到 198.18.0.2:53 的查詢：網域底下的名稱給假位址（或問 `--dns-server`），其他的拒絕。
/// Queries to 198.18.0.2:53: names under the domains get a fake address (or are asked of `--dns-server`), others are refused.
pub(super) async fn answer_here(ctx: Arc<Ctx>, mut udp: ipstack::IpStackUdpStream) {
    let mut q = vec![0u8; 4096];
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(30), udp.read(&mut q)).await {
        if n == 0 {
            break;
        }
        let query = q.get(..n).unwrap_or_default().to_vec();
        let ours = vpn::parse_query(&query).is_some_and(|parsed| vpn::in_domains(&parsed.name, &ctx.domains));
        let answer = match ctx.dns_server {
            // 使用者自己指定的那台：問不到就說原因，不改由裝置找（指定它就是要它的答案）。
            // The server the user chose: a failure is said, and the device is not asked instead (its answers were the point).
            Some(server) if ours => match dns_over_tcp(&ctx, server, &query).await {
                Ok(answer) => Some(answer),
                Err(vpn::DnsFail::NotItsFault) => None,
                Err(fail) => {
                    ctx.note(format!("dns {server}"), vpn::dns_note(server, &fail, vpn::DnsWay::Nothing, !ctx.sshd_names));
                    None
                }
            },
            _ => ctx.fake.lock().ok().and_then(|mut f| vpn::answer_query(&query, &ctx.domains, &mut f)),
        };
        if let Some(a) = answer {
            if udp.write_all(&a).await.is_err() {
                break;
            }
        }
    }
    let _ = udp.shutdown().await;
}

/// 問 VPN 後面某台 DNS 伺服器的 UDP 查詢：改走 TCP，經裝置送過去。
/// A UDP query to a DNS server behind the VPN: carried as TCP through the device.
pub(super) async fn dns_relay(ctx: Arc<Ctx>, mut udp: ipstack::IpStackUdpStream, server: Ipv4Addr) {
    let mut q = vec![0u8; 4096];
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(30), udp.read(&mut q)).await {
        if n == 0 {
            break;
        }
        let Some(query) = q.get(..n) else { break };
        if let Some(a) = dns_ask(&ctx, server, query).await {
            if udp.write_all(&a).await.is_err() {
                break;
            }
        }
    }
    let _ = udp.shutdown().await;
}

/// 設好的 DNS（結束時收回）。/ The DNS setup made (undone at the end).
pub(super) struct Dns {
    pub(super) domains: Vec<String>,
    files: Vec<String>,
    /// 收工時要跑的指令（Windows 的名稱規則）。/ Commands to run at the end (the Windows name rules).
    undo: Vec<Vec<String>>,
}

impl Dns {
    pub(super) fn set_up(dev: &str, domains: &[String]) -> Result<Dns> {
        let mut d = Dns { domains: vec![], files: vec![], undo: vec![] };
        if domains.is_empty() {
            return Ok(d);
        }
        match os() {
            Os::Macos => {
                std::fs::create_dir_all("/etc/resolver").context("creating /etc/resolver")?;
                for domain in domains {
                    let (path, text) = vpn::macos_resolver(domain);
                    if std::path::Path::new(&path).exists() && !std::fs::read_to_string(&path).unwrap_or_default().contains("telepy vpn") {
                        say!("  {path} already exists and isn't Telepy's; names under {domain} keep using it.");
                        continue;
                    }
                    // 先記下再寫：寫到一半被打斷，下次啟動也知道要清它。/ Recorded before it is written: cut short
                    // halfway, the next start still knows to clear it.
                    ledger_update(|l| {
                        if !l.files.contains(&path) {
                            l.files.push(path.clone());
                        }
                    });
                    std::fs::write(&path, text).with_context(|| format!("writing {path}"))?;
                    d.files.push(path);
                    d.domains.push(domain.clone());
                }
            }
            Os::Linux => {
                d.domains = domains.to_vec();
                if !vpn::linux_resolved_commands(dev, domains).iter().all(|c| run_cmd(c).is_ok()) {
                    say!("  This computer has no systemd-resolved (resolvectl), so lookups aren't sent here on their own. Ask {DNS_ADDR} directly, e.g. dig @{DNS_ADDR} <name>.");
                }
            }
            Os::Windows => {
                d.domains = domains.to_vec();
                // 先記下再加規則：加到一半被硬殺，下次啟動照記錄清掉。/ Recorded before the rules are added: a hard kill
                // halfway leaves a record the next start clears by.
                ledger_update(|l| {
                    for dom in domains {
                        if !l.nrpt.contains(dom) {
                            l.nrpt.push(dom.clone());
                        }
                    }
                });
                d.undo.push(vpn::windows_nrpt_remove(domains));
                // 第一條是清掉上次留下的（沒有也無妨），其餘才是加規則。/ The first clears leftovers (fine if there are none); the rest add the rules.
                let cmds = vpn::windows_nrpt_add(domains);
                if let Some(first) = cmds.first() {
                    let _ = run_cmd(first);
                }
                let failed = cmds.iter().skip(1).filter_map(|c| run_cmd(c).err()).collect::<Vec<_>>().pop();
                if let Some(e) = failed {
                    say!("  Windows did not take the name rule ({e:#}), so lookups aren't sent here on their own. Ask {DNS_ADDR} directly, e.g. nslookup <name> {DNS_ADDR}.");
                }
            }
        }
        ledger_update(|l| {
            for f in &d.files {
                if !l.files.contains(f) {
                    l.files.push(f.clone());
                }
            }
        });
        Ok(d)
    }

    pub(super) fn undo(&self) {
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
        let removed = self.undo.iter().all(|cmd| run_cmd(cmd).is_ok());
        // 只拿掉真的清掉的：還在的檔案、沒移除成功的規則留在記錄裡，下次啟動再清。/ Only what is really gone leaves
        // the record: a file still there, or rules that could not be removed, stay for the next start.
        ledger_update(|l| {
            l.files.retain(|f| std::path::Path::new(f).exists());
            if removed {
                l.nrpt.retain(|d| !self.domains.contains(d));
            }
        });
    }
}
