//! `telepy vpn` 的開頭（通道、網段、走 SSH 還是裝置代理、這次的計畫）與 `telepy proxy`。
//! The start of `telepy vpn` (tunnel, networks, SSH or the device proxy, this run's plan) and `telepy proxy`.

use super::*;

/// `telepy vpn <通道> [網段…]`：裝置後面整個網段像在現場一樣用（TCP，加上指定網域的名稱）。`ssh -D` 開 SOCKS
/// （裝置的 sshd 開 direct-tcpip），再用 root 開虛擬網卡把網段導過去（`sudo telepy _vpn`）。裝置上有 carrier 就用它
/// （ping、UDP、名稱；只在 VPN 開著時執行）；沒有、或 `--no-carrier` 時裝置上不跑任何東西，名稱也交給 sshd 用裝置自己的
/// 方式解析（假 IP，見 `vpn_engine/`）。SSH 斷了會自己重連。
/// `telepy vpn <tunnel> [networks…]`: whole networks behind a device as if you were there. `ssh -D` gives SOCKS (the
/// device's sshd opens direct-tcpip), then root brings up a TUN device routing the networks there (`sudo telepy _vpn`; on Windows the whole command
/// runs in an administrator terminal and the device is a Wintun adapter, see `wintun.rs`).
/// The device's carrier is used when it has one (ping, UDP, names; it runs only while the VPN does). Without one, or with
/// `--no-carrier`, nothing runs on the device: names are handed to sshd too, which resolves them the device's way (fake
/// IPs, see `vpn_engine/`). A dropped SSH connection is reconnected.
pub(crate) fn vpn_cmd(api: Api, a: &VpnArgs) -> Result<i32> {
    // 之後啟動的 ssh 繼承這個上限：每條經 VPN 的連線在 `ssh -D` 裡是一個檔案代號（macOS 預設只給 256 個）。
    // The ssh started later inherits this limit: every connection through the VPN is one file descriptor in `ssh -D` (macOS gives 256 by default).
    vpn_engine::raise_open_files();
    let d = dashboard(&api)?;
    // 通道名稱可以省略：第一個字是網段而不是通道時，它是網段。/ The tunnel may be left out: a first word that is a network and not a tunnel is a network.
    let names: Vec<String> = d.tunnels.iter().flat_map(|t| [name_of(t).to_string(), t["id"].to_string()]).collect();
    let (target, mut given_nets) = vpn::split_target(a.target.as_deref(), &a.nets, &names);
    // 裝置沒寫、第一個字是網段時，clap 看不出來它們互相矛盾。/ With the device left out and a network as the first word, clap can't see that these contradict each other.
    if (a.all || a.lan_only) && !given_nets.is_empty() {
        bail!(ts!("Name networks, or use --all or --lan-only: not both."));
    }
    // 沒填、而且看得到好幾條：在終端機上就讓人選。/ Left out with several in sight: on a terminal, pick.
    let left_out = target.is_empty() && a.target.as_deref() != Some("");
    // 選的與打的（空的也是：看得到的只有一條時就是它）都是一個 `Device`，之後同一條路：名稱不當成打的字再讀一次
    // （只有一條叫 `@box` 的通道時，讀回來會是「帳號 box」）。/ Picked or typed (empty too: the only tunnel in sight),
    // it is one `Device`, and the same path after: its name is not read again as if typed (with a single tunnel called
    // `@box` that would read as "the account box").
    let typed = Some(target.as_str()).filter(|t| !t.is_empty());
    // 走哪條路：人預設用自己的 SSH 金鑰；通道 token 沒有，只能經 Telepy 的裝置代理。
    // Which path: people use their own SSH key by default; a tunnel token has none, so only the device proxy.
    let machine = if api.uses_token() { api.get("/api/auth/user/profile").ok().and_then(|me| machine_of(&me)) } else { None };
    let over_proxy = match (a.over.as_deref(), &machine) {
        (Some("ssh"), Some((tunnel, _))) => bail!(tr!("A tunnel token has no SSH key: it belongs to the tunnel \"{tunnel}\", not to a person. Leave out --over ssh and the VPN goes through Telepy's device proxy instead.")),
        (Some("proxy"), _) | (None, Some(_)) => true,
        _ => false,
    };
    let settled;
    // 只有一條的不必選，但一樣先給它看會怎麼做（沒連線的照舊直接說）。用 token 的多半不是人在用：就算容器有配終端機也
    // 照舊直接開始，不等誰按 Enter。/ A single one needs no picking, and how it is about to work is shown all the same (one
    // that is offline is said at once, as before). With a token it is likely no person: it starts at once as before, even
    // in a container that was given a terminal, and waits for nobody's Enter.
    let several = d.tunnels.len() > 1;
    let (device, a) = if left_out && pick::may_ask(false) && (several || (!api.uses_token() && d.tunnels.iter().any(choose::online))) {
        let own: Vec<vpn::Net> = local_addrs().iter().map(|(ip, prefix)| vpn::Net::new(*ip, *prefix)).collect();
        loop {
            let device = if several { choose::device_unsaid(&api, &d, &["vpn"], choose::For::Connect, true)? } else { choose::with_account_unsaid(&api, Device::typed(&d.tunnels, &target)?)? };
            let nets = vpn::default_nets(device.tunnel.at("endpoint").at("lan"));
            let settings = ready::vpn(a, !given_nets.is_empty(), over_proxy, &nets, &vpn::split_own(&nets, &own).1);
            // Esc 從設定頁回來就再選一次裝置（只有一條的：再選一次帳號）；前面沒有選單就是不做了。
            // Esc on the settings page comes back to picking a device (with a single one, its account); with no menu before it, it is a no.
            match ready::settle(&d.tunnels, &["vpn"], None, &[choose::Said::Device(&device, None)], name_of(&device.tunnel), settings)? {
                Some(Cmd::Vpn(args)) => {
                    // 選的是單獨幾個網段：它們跟裝置一樣是位置參數。/ Networks picked one by one are positional, like the device.
                    if given_nets.is_empty() {
                        given_nets.clone_from(&args.nets);
                    }
                    settled = args;
                    break (device, &settled);
                }
                Some(_) => break (device, a),
                None if several || device.account.is_some() => {}
                None => return Err(pick::Cancelled.into()),
            }
        }
    } else {
        (Device::typed(&d.tunnels, &target)?, a)
    };
    let t = device.tunnel.clone();
    let name = name_of(&t);
    // 之後的訊息（「開始：telepy vpn …」）要寫得出通道：打的照打的；選的、沒打的、剛選了帳號的照 `choose::written` 寫。
    // Later messages ("Start it: telepy vpn …") name the tunnel: as typed; else (picked, left out, an account just
    // picked) as `choose::written` writes it.
    let said = device.account.clone();
    let shown = |device: &Device| match typed {
        Some(raw) if device.account == said => raw.to_string(),
        _ => choose::written(&d.tunnels, device, typed),
    };
    let target = shown(&device);
    if over_proxy && a.carrier {
        if machine.is_some() {
            bail!(ts!("--carrier starts the device's carrier over SSH, and the proxy path has no SSH session on the device. Leave it out."));
        }
        bail!(ts!("--carrier starts the device's carrier over SSH, and the proxy path has no SSH session on the device. Leave it out, or use --over ssh."));
    }
    // 經代理也要知道是哪個帳號：有好幾個、沒有預設、也沒說的，能問就問。/ The proxy needs the account too: with several, no default and none named, ask if that is possible.
    // 帳號是 `Device` 說的那個（跟 ssh 那條路同一個）；剛選的也記在它裡面。/ The account is the one the `Device` says
    // (the same as on the ssh path); one picked just now is kept in it too.
    let (device, target) = if over_proxy && machine.is_none() && pick::may_ask(false) {
        let device = choose::with_account(&api, "vpn", &d.tunnels, device, typed)?;
        let target = shown(&device);
        (device, target)
    } else {
        (device, target)
    };
    let proxy_account = if over_proxy { Some(vpn_proxy_account(&api, &t, device.account.clone(), machine.is_some())?) } else { None };
    let device_nets = vpn::default_nets(t.at("endpoint").at("lan"));
    let mut nets: Vec<vpn::Net> = given_nets.iter().map(|n| vpn::parse_net(n)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    // 沒說要哪些就是全部流量，跟 `--all` 一樣（跟多數 VPN 一樣）；沒打 `--all` 的說一聲，也說怎麼只走裝置的網段。
    // Nothing said means everything, the same as `--all` (as most VPNs do); without `--all` typed it is said once, with
    // how to have only the device's networks.
    let named = !nets.is_empty();
    let everything = !named && !a.lan_only;
    if everything {
        nets = vec![vpn::EVERYTHING];
        if !a.all && !a.check {
            ui::tell(color::PLAIN, &tr!("Everything goes through {name}: websites see its address."));
        }
        if !a.all {
            ui::tell(
                color::DIM,
                &if device_nets.is_empty() {
                    tr!("  Only some networks? Name them: telepy vpn {} 192.168.1.0/24", target)
                } else {
                    tr!("  Only its own networks ({})? Add --lan-only.", device_nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(ts!(", ")))
                },
            );
        }
    } else if !named {
        nets = device_nets.clone();
        if nets.is_empty() {
            bail!(tr!("Telepy doesn't know {name}'s networks yet. Name them: telepy vpn {} 192.168.1.0/24 (or leave out --lan-only and everything goes through it)", target));
        }
        ui::tell(color::PLAIN, &tr!("Networks behind {name}: {}", nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(ts!(", "))));
        ui::tell(color::DIM, ts!("  The ones its own interfaces are on. Other networks it can reach (another subnet, the internet) aren't included: name networks instead of --lan-only, or leave it out for everything."));
    }
    // 這台電腦自己的網段。自己指定的只提醒；`--lan-only` 的（與全部流量時裝置的內網）整段導過去會切斷自己的網路，改成把 Telepy
    // 知道的那幾台主機一台一台導過去。
    // This computer's own networks. Named ones only get a note; one of --lan-only (and, with everything, the device's own LAN)
    // would cut this computer's network if routed whole, so the hosts Telepy knows there are routed one by one instead.
    let own = local_addrs();
    let own_nets: Vec<vpn::Net> = own.iter().map(|(ip, prefix)| vpn::Net::new(*ip, *prefix)).collect();
    let candidates = if named { nets.clone() } else { device_nets.clone() };
    let (keep, mine) = vpn::split_own(&candidates, &own_nets);
    let mut lan_hosts: Option<Vec<Value>> = None;
    let mut hosts_of = |api: &Api| -> Vec<Value> {
        lan_hosts.get_or_insert_with(|| api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id"))).ok().and_then(|v| v.at("hosts").as_array().cloned()).unwrap_or_default()).clone()
    };
    if named {
        if !mine.is_empty() {
            let list = mine.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(ts!(", "));
            ui::tell(color::PLAIN, &tr!("Note: this computer is on {list} too; while the VPN runs, those addresses go to the device instead."));
        }
    } else if !mine.is_empty() || everything {
        // 被這台電腦自己的網段蓋住的位址：`--lan-only` 是裝置那幾段裡重疊的；全部流量是任何落在自己網段裡的已知主機。
        // Addresses shadowed by this computer's own networks: the device's overlapping ones with --lan-only; with everything any
        // known host that falls inside a network this computer is on.
        let shadow: Vec<vpn::Net> = if everything { own_nets.clone() } else { mine.clone() };
        // 那邊已知的主機：掃描看過 / 手動加的，加上裝置自己的位址。/ The hosts known there: scanned or added by hand, plus the device's own addresses.
        let mut known: Vec<std::net::Ipv4Addr> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|n| n.at("ip").as_str()?.parse().ok()).collect();
        known.extend(hosts_of(&api).iter().filter_map(|h| h["address"].as_str()?.parse::<std::net::Ipv4Addr>().ok()));
        // 這邊另有其人的位址：自己的、閘道、DNS。/ Addresses that are someone else here: this computer's, its gateway, its DNS.
        let mut avoid: Vec<std::net::Ipv4Addr> = own.iter().map(|(ip, _)| *ip).collect();
        avoid.extend(own_default_route().and_then(|r| r.gateway));
        avoid.extend(own_nameservers());
        let (routes, skipped) = vpn::host_routes(&known, &shadow, &avoid);
        if !mine.is_empty() {
            let list = mine.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(ts!(", "));
            ui::tell(color::PLAIN, &tr!("Left out {list}: this computer is on it too, so routing all of it away would cut your own network."));
        } else if !routes.is_empty() || !skipped.is_empty() {
            ui::tell(color::PLAIN, &tr!("Some hosts behind {name} have addresses on a network this computer is on too; that network stays local."));
        }
        if !routes.is_empty() {
            ui::tell(color::PLAIN, &tr!("  Routing {} Telepy knows there one by one instead: {}", ui::count(routes.len(), noun::HOST), routes.iter().map(|n| n.addr.to_string()).collect::<Vec<_>>().join(ts!(", "))));
        }
        if !skipped.is_empty() {
            ui::tell(color::PLAIN, &tr!("  Not routed: {} (here that is this computer, its gateway or its DNS server).", skipped.iter().map(|ip| ip.to_string()).collect::<Vec<_>>().join(ts!(", "))));
        }
        if !mine.is_empty() {
            ui::tell(color::PLAIN, &tr!("  A host that isn't listed? Name it: telepy vpn {} 192.168.1.50   (telepy lan scan {} finds them)", target, name));
        }
        if !everything {
            nets = keep;
        }
        nets.extend(routes);
        if nets.is_empty() {
            bail!(tr!("Every network behind {name} is one this computer is on too, and Telepy knows no host there yet. Name the hosts you want, e.g. telepy vpn {} 192.168.1.50", target));
        }
    }
    let domains: Vec<String> = a.dns_domain.iter().map(|d| vpn::check_domain(d)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    // Apple 的 sshd 收到「用名稱轉送」會整條斷線（見 docs/device-connections-identity.md），Mac 上名稱不轉。
    // Apple's sshd drops the whole connection on a forward to a name, so names are not carried to a Mac.
    if a.dns_server.is_some() && domains.is_empty() {
        bail!(ts!("--dns-server answers the names under --dns-domain; add the domain too, e.g. --dns-domain corp.lan"));
    }
    // 名稱：有 DNS 伺服器就問它；有 carrier 就請裝置查；否則交給裝置的 sshd（SOCKS 帶名稱），Mac 的 sshd 不行。
    // Names: asked of the DNS server when given; looked up by the carrier with --carrier; else handed to the device's
    // sshd (SOCKS with a name), which a Mac's can't take.
    // 經代理時名稱由 Telepy 用裝置自己的方式查（Mac 也行），不交給 sshd。/ Over the proxy, Telepy looks names up the device's way (a Mac too).
    let mac = vpn::device_is_mac(t.at("endpoint").at("facts")) && !over_proxy;
    // carrier：預設就用（裝置上有的話）；`--no-carrier` 不用；經代理時沒有 SSH，用不了。
    // The carrier: used by default (when the device has one); not with `--no-carrier`; not over the proxy, which has no SSH.
    // Windows 裝置：找 carrier 的指令是 cmd 的寫法（`agent::remote_command_windows`）。/ A Windows device: the carrier
    // is looked for in cmd (`agent::remote_command_windows`).
    let windows = vpn::device_windows_known(t.at("endpoint").at("facts"));
    let use_carrier = !a.no_carrier && !over_proxy;
    if !domains.is_empty() && a.dns_server.is_none() && !use_carrier && mac {
        bail!(tr!(
            "{name} is a Mac: Apple's sshd ends the whole connection when asked to reach a name, so it can't find names for you. Use the device's carrier (leave out --no-carrier), name the network's DNS server (--dns-server 192.168.1.1), use addresses (telepy lan ls {name} lists the hosts), or put the names in this computer's /etc/hosts."
        ));
    }
    // 帳號可能是現在才選的：之後的訊息用選好的寫法。/ The account may be picked only now: later messages use the settled target.
    let (ssh, target) = if over_proxy {
        (None, target)
    } else {
        let device = choose::settle_or_ask(&api, "vpn", &d.tunnels, device, typed)?;
        (Some(prepare_ssh(&api, &device, &a.opts)?), shown(&device))
    };
    // 連 Telepy 的那條不能自己導進自己：路由範圍蓋到伺服器時，讓伺服器的位址照原本的路走（/32 例外）。
    // The connection to Telepy must not be routed into itself: when the routed networks cover the server, its addresses
    // keep their original path (a /32 exception each).
    let mut servers: Vec<String> = url::Url::parse(&api.server).ok().and_then(|u| u.host_str().map(str::to_string)).into_iter().collect();
    for h in ssh.as_ref().map(|(file, _)| vpn::config_hostnames(&std::fs::read_to_string(file).unwrap_or_default())).unwrap_or_default() {
        if !servers.contains(&h) {
            servers.push(h);
        }
    }
    // 網址裡直接寫 IPv6 位址的主機帶著方括號（`[2001:db8::1]`），查位址要拿掉。/ A host that is an IPv6 address written into the URL comes in brackets (`[2001:db8::1]`), which a lookup doesn't take.
    let bare = |h: &str| h.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(h).to_string();
    let resolved: Vec<(String, Vec<std::net::IpAddr>)> =
        servers.iter().map(|h| (h.clone(), std::net::ToSocketAddrs::to_socket_addrs(&(bare(h).as_str(), 443)).map(|found| found.map(|a| a.ip()).collect()).unwrap_or_default())).collect();
    let server_ips: Vec<std::net::Ipv4Addr> = resolved
        .iter()
        .flat_map(|(_, ips)| ips)
        .filter_map(|ip| match ip {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() => Some(*ip),
            _ => None,
        })
        .collect();
    let bypass = if vpn::swallows(&nets, &server_ips).is_some() { servers.clone() } else { Vec::new() };
    if !bypass.is_empty() && own_default_route().is_none() {
        bail!(ts!("These networks include the Telepy server itself, and this computer has no default route to keep it on. Pick narrower networks."));
    }
    // 全部流量 = IPv6 也收進來拒絕掉；`--keep-ipv6` 是這個人說「IPv6 照舊走我自己的網路」。/ Everything = IPv6 is taken in and
    // refused as well; `--keep-ipv6` is this person saying "IPv6 stays on my own network".
    let block_v6 = vpn::everything(&nets) && !a.keep_ipv6;
    // IPv6 全部收進來拒絕的時候，VPN 自己到 Telepy 的連線只能走 IPv4（例外路由是 IPv4 的）。只有 IPv6 位址的伺服器會被自己的 VPN 切斷：不啟動，說怎麼開。
    // With all of IPv6 taken in and refused, the VPN's own connection to Telepy can only go over IPv4 (the exception routes are IPv4 ones). A server
    // with IPv6 addresses alone would be cut off by its own VPN: not started, and told how to start it.
    if let Some(host) = block_v6.then(|| vpn::only_over_v6(&resolved)).flatten() {
        bail!(tr!("The Telepy server ({host}) is reached over IPv6 only. With everything going through the device, IPv6 is refused on this computer, so the VPN would cut its own connection. Add --keep-ipv6 to leave IPv6 on your own network, or use --lan-only in place of everything, for the device's own networks alone."));
    }
    let plan = VpnPlan { nets, domains, dns_server: a.dns_server, carrier: use_carrier, windows_device: windows, sshd_names: !mac, bypass, block_v6 };
    if a.check {
        let addrs: Vec<String> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|n| n.at("ip").as_str().map(str::to_string)).collect();
        if !addrs.is_empty() {
            ui::tell_out(color::PLAIN, &tr!("{name} itself is {} on its network.", addrs.join(ts!(", "))));
        }
        // 留在自己網路上的位址不拿來試：經裝置連得到也不代表 VPN 會走那裡。/ Addresses that stay on this computer's own network are not tried: reached through the device says nothing about them.
        let mut hosts = hosts_of(&api);
        hosts.retain(|h| h["address"].as_str().and_then(|ip| ip.parse().ok()).is_some_and(|ip| vpn::goes_through(&plan.nets, &own_nets, ip)));
        let path = vpn_path(api, ssh, &t, proxy_account, &a.opts);
        return vpn_check(path, &plan, name, &target, &hosts, &a.probe);
    }
    let path = vpn_path(api, ssh, &t, proxy_account, &a.opts);
    vpn_run(path, &plan, name)
}

/// VPN 的本機 SOCKS 從哪裡來：自己的 `ssh -D`，或 Telepy 的裝置代理（`/ws/proxy/`，用 token、不需 SSH 金鑰）。
/// Where the VPN's local SOCKS comes from: one's own `ssh -D`, or Telepy's device proxy (`/ws/proxy/`, a token, no SSH key).
pub(super) enum VpnPath {
    /// `api` + `tunnel`：斷線時問 Telepy 是不是被結束的。/ `api` + `tunnel`: on a drop, ask Telepy whether it was ended.
    Ssh { file: PathBuf, alias: String, extra: Vec<String>, api: Api, tunnel: i64 },
    Proxy { api: Api, tunnel: String, account: Option<String> },
}

fn vpn_path(api: Api, ssh: Option<(PathBuf, String)>, t: &Value, proxy_account: Option<Option<String>>, opts: &SshOpts) -> VpnPath {
    match ssh {
        Some((file, alias)) => VpnPath::Ssh { file, alias, extra: extra_opts(opts), tunnel: t["id"].as_i64().unwrap_or(0), api },
        None => VpnPath::Proxy { api, tunnel: t["id"].to_string(), account: proxy_account.flatten() },
    }
}

/// 開著的 SOCKS 來源；丟掉 = 收掉。/ A running SOCKS source; dropping it stops it.
pub(super) enum SocksSource {
    Ssh(std::process::Child),
    Proxy(proxy::Background),
}

impl SocksSource {
    pub(super) fn end(self) {
        match self {
            SocksSource::Ssh(mut c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            SocksSource::Proxy(mut b) => b.stop(),
        }
    }
}

/// 經代理走之前先問 Telepy：代理開著、這個憑證有 `proxy:use`、通道能走、用哪個帳號。回傳帳號（None = 交給 Telepy 選）。
/// Before going over the proxy, ask Telepy: the proxy is on, this credential has `proxy:use`, the tunnel may be used,
/// and with which account. Returns the account (None = Telepy picks).
fn vpn_proxy_account(api: &Api, t: &Value, asked: Option<String>, machine: bool) -> Result<Option<String>> {
    let info = match api.get("/api/proxy/tunnels") {
        Ok(v) => v,
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            if machine && code == "token_scope" {
                bail!(ts!("This tunnel token can't carry a VPN: it lacks proxy:use (\"Use your devices as a network proxy\"). Make one with it ticked on the tunnel's page: Access → Tunnel tokens."));
            }
            return match proxy::advice(&code, &api.server) {
                Some(advice) => Err(anyhow!("{e:#}\n  {advice}")),
                None => Err(e),
            };
        }
    };
    let name = name_of(t);
    let tunnels = info.at("tunnels").as_array().cloned().unwrap_or_default();
    let Some(p) = tunnels.iter().find(|x| x["id"] == t["id"]) else {
        bail!(tr!("{name} can't be used through the device proxy with this sign-in.\n  See the tunnels you may proxy through: telepy proxy"));
    };
    match p["blocked"].as_str() {
        Some("step_up") => bail!(tr!("{name} asks for verification before every session, so it can't carry a VPN over the device proxy.")),
        Some("no_account") => bail!(tr!("{name}: no device account you may use.")),
        Some("offline") => bail!(tr!("{name} is offline.\n  The VPN needs the device connected; telepy status {name} says when it was last seen.")),
        _ => {}
    }
    Ok(asked.or_else(|| p["default_account"].as_str().map(str::to_string)))
}

/// `telepy proxy [<tunnel>[@account]]`：沒給通道 = 列出能代理的通道；給了 = 在這台電腦開代理（見 `proxy.rs`）。
/// `telepy proxy [<tunnel>[@account]]`: without a tunnel, the tunnels you may proxy through; with one, the proxy on this
/// computer (see `proxy.rs`).
/// 為什麼這條通道不能當 proxy 的出口；可以就是空的。/ Why this tunnel can't be left through by the proxy; empty when it can.
fn proxy_blocked(t: &Value) -> &'static str {
    match t["blocked"].as_str() {
        Some("step_up") => ts!("asks for verification before every session: not through the proxy"),
        Some("no_account") => ts!("no device account you may use"),
        Some("offline") => ts!("offline"),
        _ => "",
    }
}

/// 同 [`proxy_blocked`]，寫短一點（選單的一列放得下才讀得到）。/ Like [`proxy_blocked`], shorter (a menu row is read only when it fits).
fn proxy_blocked_short(t: &Value) -> &'static str {
    match t["blocked"].as_str() {
        Some("step_up") => ts!("asks for verification each time"),
        _ => proxy_blocked(t),
    }
}

/// `telepy proxy <目標>` 指的是清單裡的哪一條，與帳號。/ Which tunnel of the list `telepy proxy <target>` names, and the account.
fn proxy_tunnel<'a>(tunnels: &'a [Value], target: &str) -> Option<(&'a Value, Option<String>)> {
    target::candidates(target).into_iter().find_map(|c| tunnels.iter().find(|t| s(t, "name") == c.tunnel || id_text(t) == c.tunnel).map(|t| (t, c.account)))
}

/// `telepy proxy` 選單的列：能用的在前，不能用的寫著原因、選不了。回傳每一列是 `tunnels` 的第幾條。
/// The rows of the menu of `telepy proxy`: the usable ones first, the others with the reason and out of reach. Also
/// returns which of `tunnels` each row is.
fn proxy_rows(tunnels: &[Value]) -> (Vec<usize>, Vec<pick::Row>) {
    let mut order: Vec<(usize, &Value)> = tunnels.iter().enumerate().collect();
    order.sort_by_key(|(_, t)| !proxy_blocked(t).is_empty());
    order
        .into_iter()
        .map(|(i, t)| {
            let accounts: Vec<String> = t["accounts"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let cell = |text: String| pick::Cell { text, style: color::DIM, right: false };
            // 選單裡的原因寫短一點：一列放得下才讀得到。/ The reason is shorter in the menu: it is read only when it fits the row.
            let why = proxy_blocked_short(t);
            (i, pick::Row { name: s(t, "name").to_string(), cells: vec![cell(accounts.join(",")), cell(why.to_string())], words: accounts, enabled: proxy_blocked(t).is_empty(), ..pick::Row::default() })
        })
        .unzip()
}

/// `telepy proxy` 沒說從哪一台出去：選一條，帳號沒有預設、又有好幾個時再選帳號。回傳選的那一條與帳號（None = 沒選，用
/// 預設的），並印出完整的指令；指令列上寫不出它就說為什麼，照樣從選的那一條出去。
/// `telepy proxy` without a tunnel: one is picked, then its account when it has several and no default. Returns the
/// tunnel picked and the account (None = none picked, the default one), and prints the full command; when it can't be
/// written on a command line that is said, and the proxy still leaves through the one picked.
fn proxy_target(tunnels: &[Value], a: &ProxyArgs) -> Result<Option<(Value, Option<String>, ProxyArgs)>> {
    let (order, rows) = proxy_rows(tunnels);
    let words = pick::Words { title: ts!("Choose a device to leave through").to_string(), hint: ts!("type a name or an account"), enter: ts!("start"), noun: noun::DEVICE, none_enabled: ts!("None of these can be left through") };
    let at = pick::pick_from(pick::List::new(words, rows).columns(&[ts!("DEVICE"), ts!("ACCOUNTS"), ts!("NOTE")]))?;
    let t = order.get(at).and_then(|i| tunnels.get(*i)).ok_or(pick::Cancelled)?;
    let accounts: Vec<String> = t["accounts"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let account = match (t.at("default_account").as_str(), accounts.as_slice()) {
        (Some(_), _) | (None, [] | [_]) => None,
        (None, _) => Some(choose::account_of(s(t, "name"), accounts)?),
    };
    // 名稱讀不回這一條（重複、有 `@`、`-` 開頭會被當成選項）就用編號。/ The id when the name doesn't read back as this one
    // (taken twice, an `@` in it, a leading `-` that reads as an option).
    let with = |who: &str| account.as_ref().map_or_else(|| who.to_string(), |a| format!("{who}@{a}"));
    let same = |text: &String| !text.starts_with('-') && proxy_tunnel(tunnels, text).is_some_and(|(found, acc)| found.at("id") == t.at("id") && acc == account);
    let target = [with(s(t, "name")), with(&id_text(t))].into_iter().find(same).map_or_else(|| choose::Said::Unwritable(tr!("'{}' can't be written on a command line without reading as another tunnel. Rename one of them.", s(t, "name"))), choose::Said::Word);
    let settings = ready::proxy(a, ready::said(&["--port", "-p"]));
    Ok(match ready::settle(&[], &["proxy"], None, &[target], s(t, "name"), settings)? {
        Some(Cmd::Proxy(settled)) => Some((t.clone(), account, settled)),
        Some(_) => Some((t.clone(), account, a.clone())),
        None => None,
    })
}

pub(super) const PROXY: allowed::Needs = allowed::Needs { scopes: &["proxy:use"], asking: || ts!("This sign-in doesn't include the proxy permission. Signing in again to add it…").to_string() };

pub(crate) fn proxy_cmd(mut api: Api, a: ProxyArgs) -> Result<i32> {
    let mut first = api.get("/api/proxy/tunnels");
    // 這次登入沒有代理的權限（比它早，或核可時拿掉了）：在終端機上就直接重新登入一次補上，不用人自己查要加什麼。
    // This sign-in has no proxy permission (it is older, or the box was unticked): on a terminal, sign in again right
    // here to add it, instead of leaving the person to work out what to ask for.
    let scope_missing = |e: &anyhow::Error| e.downcast_ref::<api::HttpError>().is_some_and(|h| h.body.at("code") == "token_scope");
    if first.as_ref().is_err_and(scope_missing) && allowed::may_ask(&api) {
        api = allowed::again(&api, &PROXY)?;
        first = api.get("/api/proxy/tunnels");
    }
    let info = match first {
        Ok(v) => v,
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            return match proxy::advice(&code, &api.server) {
                Some(advice) => Err(anyhow!("{e:#}\n  {advice}")),
                None => Err(e),
            };
        }
    };
    let tunnels = info.at("tunnels").as_array().cloned().unwrap_or_default();
    // 通道 token 沒給通道：就是它那一條（不必先列出來）。/ A tunnel token without a tunnel: its own one (no list first).
    let own = if a.target.is_none() && api.uses_token() { api.get("/api/auth/user/profile").ok().and_then(|me| machine_of(&me)).map(|(tunnel, _)| tunnel) } else { None };
    let a = ProxyArgs { target: a.target.clone().or(own), ..a };
    let blocked = proxy_blocked;
    // 沒說哪一台、有人可以問、也有能用的：選，不必看完清單再打一次。/ No tunnel named, someone to ask and at least one that can be used: it is picked, with no list to read and type from.
    // 選的那一條就是出去的那一條：不寫成字再讀一次（`proxy_tunnel`）。/ The one picked is the one left through: not
    // written as text and read again (`proxy_tunnel`).
    let picked = if a.target.is_none() && pick::may_ask(a.json) && info.at("enabled") != false && tunnels.iter().any(|t| blocked(t).is_empty()) {
        // Esc 從設定頁回來就再選一次。/ Esc on the settings page comes back to picking.
        loop {
            if let Some(picked) = proxy_target(&tunnels, &a)? {
                break Some(picked);
            }
        }
    } else {
        None
    };
    let (picked, a) = match picked {
        Some((t, account, settled)) => (Some((t, account)), settled),
        None => (None, a),
    };
    let found = match (picked, a.target.as_deref()) {
        (Some(picked), _) => Some(picked),
        (None, Some(target)) => match proxy_tunnel(&tunnels, target) {
            Some((t, account)) => Some((t.clone(), account)),
            None => {
                let names: Vec<&str> = tunnels.iter().map(|t| s(t, "name")).collect();
                bail!("{}", crate::target::unknown(&tr!("No tunnel called '{target}' that you may proxy through"), target, &names));
            }
        },
        (None, None) => None,
    };
    let Some((t, account)) = found else {
        if a.json {
            outln!("{}", serde_json::to_string_pretty(&info)?);
            return Ok(0);
        }
        if info.at("enabled") == false {
            ui::say(ui::Mark::Warn, ts!("The device proxy is turned off on this server. An administrator can turn it back on in Site settings → Features → Device proxy."));
        }
        if tunnels.is_empty() {
            ui::say(ui::Mark::Off, ts!("No tunnels to proxy through."));
            return Ok(0);
        }
        let rows: Vec<Vec<String>> = tunnels
            .iter()
            .map(|t| {
                let accounts: Vec<&str> = t["accounts"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                vec![s(t, "name").to_string(), accounts.join(","), blocked(t).to_string()]
            })
            .collect();
        print_table(&[ts!("TUNNEL"), ts!("ACCOUNTS"), ts!("NOTE")], &rows, plain);
        ui::hint(&tr!("Start one: telepy proxy <tunnel>   (apps connect to {} with a token that has proxy:use)", s(info.at("endpoints"), "websocket")));
        return Ok(0);
    };
    let name = s(&t, "name").to_string();
    if !blocked(&t).is_empty() {
        bail!(tr!("{name}: {}.", blocked(&t)));
    }
    let account = account.or_else(|| t.at("default_account").as_str().map(str::to_string));
    if account.is_none() {
        let accounts: Vec<&str> = t.at("accounts").as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        bail!(tr!("{name} has several accounts and no default. Pick one: telepy proxy {name}@{}", accounts.first().copied().unwrap_or("<account>")));
    }
    let browser = a.browser.clone();
    let (shown_name, shown_account) = (name.clone(), account.clone());
    let only: Vec<String> = info.at("destinations").as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    proxy::run(api, t.at("id").to_string(), account, a.port, move |port| {
        if ui::human_err() {
            eout!("{}", proxy::banner_human(&shown_name, shown_account.as_deref(), port, &only, ui::prose_width(color::Stream::Err), color::enabled(color::Stream::Err)));
            if browser.is_some() {
                eoutln!();
            }
        } else {
            for line in proxy::banner(&shown_name, shown_account.as_deref(), port, &only) {
                eoutln!("{line}");
            }
        }
        if let Some(url) = browser {
            let profile = creds::config_dir().join(format!("proxy-browser-{port}"));
            let args = proxy::browser_args(port, &profile, Some(url.as_str()).filter(|u| !u.is_empty()));
            match proxy::browser_candidates().into_iter().find(|p| p.exists()) {
                Some(exe) => match Command::new(&exe).args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
                    Ok(_) => ui::say(ui::Mark::Ok, &match exe.file_name().and_then(|n| n.to_str()) {
                        Some(browser) => tr!("Opened {browser} with the proxy (its own profile: your everyday browser is untouched)."),
                        None => ts!("Opened a browser with the proxy (its own profile: your everyday browser is untouched).").to_string(),
                    }),
                    Err(e) => ui::say(ui::Mark::Warn, &tr!("Could not start the browser ({e}). Set your browser's proxy to http://127.0.0.1:{port} yourself.")),
                },
                None => ui::say(ui::Mark::Warn, &tr!("No Chrome, Chromium, Edge or Brave found. Set your browser's proxy to http://127.0.0.1:{port} yourself.")),
            }
        }
        // 開場說完了；之後跑著時說的每一句都帶時間。/ The opening is said; every sentence while it runs carries the time.
        ui::stamp_lines(true);
    })
}

/// 這台電腦原本的預設路由（不用 root 就讀得到）。/ This computer's own default route (readable without root).
fn own_default_route() -> Option<vpn::DefaultRoute> {
    let os = vpn::this_os();
    let cmd = vpn::default_route_command(os);
    let (program, args) = cmd.split_first()?;
    let out = Command::new(program).args(args).stderr(std::process::Stdio::null()).output().ok()?;
    vpn::parse_default_route(os, &String::from_utf8_lossy(&out.stdout))
}

/// 這台電腦用的 DNS 伺服器（IPv4）。/ The DNS servers this computer uses (IPv4).
fn own_nameservers() -> Vec<std::net::Ipv4Addr> {
    if cfg!(windows) {
        let cmd = vpn::windows_nameservers_command();
        let out = cmd.split_first().and_then(|(program, args)| Command::new(program).args(args).stderr(std::process::Stdio::null()).output().ok());
        out.map(|o| vpn::address_lines(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
    } else {
        vpn::resolv_nameservers(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default())
    }
}

/// 這次 VPN 要做的事。/ What this VPN does.
pub(super) struct VpnPlan {
    pub(super) nets: Vec<vpn::Net>,
    pub(super) domains: Vec<String>,
    pub(super) dns_server: Option<std::net::Ipv4Addr>,
    /// 用裝置上已有的 carrier（ping、UDP、查名稱）。/ Use the carrier already on the device (ping, UDP, names).
    pub(super) carrier: bool,
    /// 裝置是 Windows：找 carrier 用 cmd 的指令；`None` = 裝置資訊沒說，第一次找 carrier 前問裝置。/ The device is
    /// Windows: the carrier is looked for with a cmd command; `None` = the facts don't say, the device is asked first.
    pub(super) windows_device: Option<bool>,
    /// 名稱能不能交給裝置的 sshd（Mac 不行）。/ Whether names may go to the device's sshd (not on a Mac).
    pub(super) sshd_names: bool,
    /// 要留在原本路上的主機（路由範圍蓋到 Telepy 伺服器時）。/ Hosts kept on their own path (when the routes cover the Telepy server).
    pub(super) bypass: Vec<String>,
    /// IPv6 收進來拒絕掉（全部流量時）。/ Take IPv6 in and refuse it (when everything goes through).
    pub(super) block_v6: bool,
}

/// 這台電腦自己的 IPv4 位址與 prefix（不含回送）。/ This computer's own IPv4 addresses with their prefix (no loopback).
pub(crate) fn local_addrs() -> Vec<(std::net::Ipv4Addr, u8)> {
    getifaddrs::getifaddrs()
        .map(|it| {
            it.filter_map(|i| match (i.address.ip_addr(), i.address.netmask()) {
                (Some(std::net::IpAddr::V4(ip)), Some(std::net::IpAddr::V4(mask))) if !ip.is_loopback() => Some((ip, u32::from(mask).count_ones() as u8)),
                _ => None,
            })
            .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_menu_puts_what_cannot_be_used_last_with_the_reason() {
        let tunnels = [
            json!({ "id": 1, "name": "old", "accounts": ["pi"], "blocked": "offline" }),
            json!({ "id": 2, "name": "nas", "accounts": ["admin", "backup"], "blocked": null }),
            json!({ "id": 3, "name": "guarded", "accounts": ["pi"], "blocked": "step_up" }),
            json!({ "id": 4, "name": "box", "accounts": ["pi"], "default_account": "pi" }),
        ];
        let (order, rows) = proxy_rows(&tunnels);
        assert_eq!(order, [1, 3, 0, 2]);
        let seen: Vec<(&str, &str, bool)> = rows.iter().map(|r| (r.name.as_str(), r.cells[0].text.as_str(), r.enabled)).collect();
        assert_eq!(seen, [("nas", "admin,backup", true), ("box", "pi", true), ("old", "pi", false), ("guarded", "pi", false)]);
        assert_eq!(rows[2].cells[1].text, "offline");
        assert_eq!(rows[3].cells[1].text, "asks for verification each time");
        // 目標讀回哪一條：名稱在先，再來是編號；帳號兩種寫法都行。/ Which tunnel a target names: the name first, then the id; the account either way round.
        let named = |target: &str| proxy_tunnel(&tunnels, target).map(|(t, account)| (t["id"].as_i64().unwrap(), account));
        assert_eq!(named("nas@backup"), Some((2, Some("backup".to_string()))));
        assert_eq!(named("backup@nas"), Some((2, Some("backup".to_string()))));
        assert_eq!(named("4"), Some((4, None)));
        assert_eq!(named("nope"), None);
    }
}
