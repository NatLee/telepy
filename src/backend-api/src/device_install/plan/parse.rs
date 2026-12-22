//! 讀正在跑的 ssh 指令（或內建 client 的 `telepy-carrier tunnel`）：金鑰、gateway、轉到哪裡、照舊帶走的設定。
//! Reading the running ssh command (or the built-in client's `telepy-carrier tunnel`): key, gateway, forward target
//! and the settings carried over.

use super::*;

/// 正在跑的 ssh 指令裡需要的部分。/ What we need from the running ssh command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshSpec {
    pub program: String,
    /// `-i`；沒有 = 帳號自己的預設金鑰。/ `-i`; none = the account's default keys.
    pub key: Option<String>,
    pub port: Option<u16>,
    /// `-R` 轉到哪裡（`localhost:22`）。/ Where the `-R` forward leads.
    pub target: String,
    /// `user@host`
    pub dest: String,
    pub proxy_command: Option<String>,
    /// `-J` / `ProxyJump`：經跳板機連到 Telepy。改名時照舊（路線不變），換連線方式時換成新的路線。
    /// `-J` / `ProxyJump`: a jump host on the way to Telepy. Kept by a rename (same route); a switch sets a new route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    /// 舊指令裡不歸 Telepy 管的設定，原樣帶進新服務（參數一個一個：`-o` `Key=Value`、`-4`、`-c` `aes128-ctr`…）。
    /// 現在跑得動的指令就是這台機器要什麼的證據：keepalive（一鍵加入在 ppoll 壞掉的機器上裝的 `ServerAliveInterval=0`）、
    /// 舊機器要的演算法、位址家族、設定檔都在這裡；Telepy 自己管的（路線、金鑰、主機金鑰鎖定、轉發）見 [`OWNED_OPTIONS`]。
    /// The old command's settings that Telepy does not own, carried into the new service as they are (argument by
    /// argument). The command that runs now is the evidence of what this machine needs: keepalive (the join's
    /// `ServerAliveInterval=0` on machines with a broken ppoll), algorithms an old peer needs, address family, a config
    /// file. What Telepy owns (route, key, host-key pinning, forwarding) is in [`OWNED_OPTIONS`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// 不是 ssh，是 `telepy-carrier tunnel`（內建的 SSH client）：它自己的連線設定。/ Not ssh but the built-in client
    /// (`telepy-carrier tunnel`): its own connection settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<Builtin>,
    /// 不是 OpenSSH，是 Dropbear 的 dbclient（一鍵加入在沒有 OpenSSH、也沒有內建 client 可用的路由器上裝的）。它的選項
    /// 不一樣（keepalive 是 `-K`，代理指令是 `-J`，沒有 `UserKnownHostsFile`），新安裝照它的寫法組指令。
    /// Not OpenSSH but Dropbear's dbclient (what the join installs on a router with neither OpenSSH nor a usable
    /// built-in client). Its options differ (`-K` is the keepalive, `-J` a proxy command, no `UserKnownHostsFile`),
    /// and the new install's command is built its way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dbclient: bool,
}

/// `telepy-carrier tunnel` 指令列裡的連線設定（`program` 是那個 binary；金鑰、目標、gateway 在 [`SshSpec`] 共用的欄位）。
/// The connection settings of a `telepy-carrier tunnel` command line (`program` is the binary; key, target and gateway
/// sit in the shared [`SshSpec`] fields).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Builtin {
    /// `--server host:port`：gateway 的 SSH port。/ The gateway's SSH port.
    pub server: Option<String>,
    /// `--ws <url>`：網頁 port 的 WebSocket。/ The web port's WebSocket.
    pub ws: Option<String>,
    pub proxy: Option<String>,
    pub known_hosts: Option<String>,
    pub keepalive: Option<String>,
    /// `--user-agent`（編過的）：改名 / 換連線方式時照舊帶著——跑著的那個 binary 認得它。新加的不會塞給舊 binary。
    /// `--user-agent` (encoded): kept on a rename / switch, since the running binary understood it. A new one is never
    /// given to a binary that may not know the option.
    pub user_agent: Option<String>,
}

/// 帶值的短選項（`man ssh`）。/ Short options that take a value.
const VALUE_FLAGS: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// 不帶值、照舊保留的短選項（位址家族、壓縮）。/ Value-less short options that are kept (address family, compression).
const KEPT_FLAGS: &str = "46C";

/// 帶值、照舊保留的短選項：加密、MAC、綁定的位址 / 介面、設定檔。/ Short options with a value that are kept: cipher,
/// MAC, bind address / interface, config file.
const KEPT_VALUE_FLAGS: &str = "cmbBF";

/// Telepy 自己決定的 `-o` 選項（小寫）：路線、金鑰、主機金鑰鎖定、轉發、服務該有的行為。其他的都是這台機器自己的設定，
/// 換服務時照舊（[`SshSpec::keep`]）。/ The `-o` options Telepy decides (lower case): route, key, host-key pinning,
/// forwarding, how a service must behave. Everything else is the machine's own and survives a replacement.
pub const OWNED_OPTIONS: &[&str] = &[
    "hostname", "port", "user", "proxycommand", "proxyjump", "identityfile", "identitiesonly", "certificatefile", "identityagent", "addkeystoagent",
    "hostkeyalias", "userknownhostsfile", "globalknownhostsfile", "stricthostkeychecking", "updatehostkeys", "batchmode", "exitonforwardfailure",
    "remoteforward", "localforward", "dynamicforward", "clearallforwardings", "gatewayports", "forwardagent", "forwardx11", "forwardx11trusted",
    "tunnel", "tunneldevice", "controlmaster", "controlpath", "controlpersist", "forkafterauthentication", "sessiontype", "stdinnull",
    "requesttty", "remotecommand", "localcommand", "permitlocalcommand",
];

/// `-R` 的值 → 目標 `host:port`（`*:0:localhost:22`、`0:[::1]:22`、`40001:127.0.0.1:2222`）。
fn forward_target(spec: &str) -> Option<String> {
    let (rest, port) = spec.rsplit_once(':')?;
    port.parse::<u16>().ok()?;
    let host = if let Some(stripped) = rest.strip_suffix(']') {
        let open = stripped.rfind('[')?;
        rest.get(open..).unwrap_or_default()
    } else {
        rest.rsplit(':').next()?
    };
    // 只有 port（`-R 2222`，動態 SOCKS）不是我們要的。/ A bare port (dynamic SOCKS) is not ours.
    if host.is_empty() || host.parse::<u16>().is_ok() || !rest.contains(':') {
        return None;
    }
    Some(format!("{host}:{port}"))
}

/// `ws://host[:port]/…` / `wss://…` 的主機。/ The host of a ws:// or wss:// URL.
fn ws_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("wss://").or_else(|| url.strip_prefix("ws://"))?;
    let authority = rest.split('/').next()?;
    let authority = authority.rsplit('@').next()?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?.to_string(),
        None => authority.split(':').next()?.to_string(),
    };
    (!host.is_empty()).then_some(host)
}

/// `telepy-carrier tunnel …`（內建的 SSH client）：跟 ssh 一樣讀出金鑰、gateway、轉到哪裡。`--probe` 不是隧道。
/// `telepy-carrier tunnel …` (the built-in client): key, gateway and target like an ssh line. A `--probe` is no tunnel.
fn parse_builtin(program: &str, args: &[&str]) -> Option<SshSpec> {
    let mut b = Builtin::default();
    let (mut key, mut target, mut user) = (None, None, "telepy".to_string());
    let mut i = 0;
    while let Some(&arg) = args.get(i) {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg, None),
        };
        let mut value = || -> Option<String> {
            match &inline {
                Some(v) => Some(v.clone()),
                None => {
                    i = i.saturating_add(1);
                    args.get(i).map(|s| s.to_string())
                }
            }
        };
        match name {
            "--identity" | "-i" => key = Some(value()?),
            "--server" | "--tcp" => b.server = Some(value()?),
            "--ws" => b.ws = Some(value()?),
            "--proxy" => b.proxy = Some(value()?),
            "--known-hosts" => b.known_hosts = Some(value()?),
            "--keepalive" => b.keepalive = Some(value()?),
            "--user-agent" => b.user_agent = Some(value()?),
            "--user" => user = value()?,
            "--forward" => {
                let v = value()?;
                // `0:host:port`，或省略遠端號碼的 `host:port`。/ `0:host:port`, or `host:port` without the remote number.
                target = Some(forward_target(&v).or_else(|| forward_target(&format!("0:{v}")))?);
            }
            // `--host-key` 的值在 /proc 裡是兩個字（`type base64`）。/ In /proc a host key is two words.
            "--host-key" => {
                let _ = value()?;
                if inline.is_none() && args.get(i.saturating_add(1)).is_some_and(|w| !w.starts_with('-')) {
                    i = i.saturating_add(1);
                }
            }
            // 這幾個不是在跑通道。/ None of these is a running tunnel.
            "--probe" | "--leave" | "--help" | "-h" => return None,
            _ => {}
        }
        i = i.saturating_add(1);
    }
    let host = match &b.server {
        Some(s) => s.rsplit_once(':').map(|(h, _)| h.trim_start_matches('[').trim_end_matches(']').to_string())?,
        None => ws_host(b.ws.as_deref()?)?,
    };
    let port = match &b.server {
        Some(s) => Some(s.rsplit_once(':')?.1.parse::<u16>().ok()?),
        None => None,
    };
    Some(SshSpec {
        program: program.to_string(),
        key: Some(key?),
        port,
        target: target.unwrap_or_else(|| "127.0.0.1:22".into()),
        dest: format!("{user}@{host}"),
        proxy_command: None,
        proxy_jump: None,
        keep: vec![],
        builtin: Some(b),
        dbclient: false,
    })
}

/// 讀 `<pid> <args>`（/proc 或 ps 的形式，引號已經沒了）：ssh，或內建 client 的 `telepy-carrier tunnel`。
/// Read a `<pid> <args>` line (quotes already gone): ssh, or the built-in client's `telepy-carrier tunnel`.
pub fn parse_ssh(line: &str) -> Option<SshSpec> {
    let mut words: Vec<&str> = line.split_whitespace().collect();
    if words.first().is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit())) {
        words.remove(0);
    }
    let program = (*words.first()?).to_string();
    if words.get(1) == Some(&"tunnel") {
        return parse_builtin(&program, words.get(2..).unwrap_or_default());
    }
    if base_name(&program) == "dbclient" {
        return parse_dbclient(&program, words.get(1..).unwrap_or_default());
    }
    if base_name(&program) != "ssh" {
        return None;
    }
    let (mut key, mut port, mut target, mut dest, mut proxy, mut login) = (None, None, None, None, None, None);
    let (mut jump, mut keep): (Option<String>, Vec<String>) = (None, vec![]);
    let mut i = 1;
    while let Some(&w) = words.get(i) {
        if dest.is_none() && !w.starts_with('-') {
            dest = Some(w.to_string());
            i = i.saturating_add(1);
            continue;
        }
        if !w.starts_with('-') || w == "-" {
            i = i.saturating_add(1);
            continue;
        }
        let flags = w.get(1..).unwrap_or_default();
        let mut handled = false;
        for (pos, c) in flags.char_indices() {
            if !VALUE_FLAGS.contains(c) {
                if KEPT_FLAGS.contains(c) {
                    keep.push(format!("-{c}"));
                }
                continue;
            }
            let inline = flags.get(pos.saturating_add(c.len_utf8())..).unwrap_or_default();
            let value = if inline.is_empty() {
                i = i.saturating_add(1);
                words.get(i).map(|s| s.to_string())?
            } else {
                inline.to_string()
            };
            match c {
                'i' => key = Some(value),
                'p' => port = Some(value.parse::<u16>().ok()?),
                'R' => target = forward_target(&value).or(target),
                'l' => login = Some(value),
                'J' => jump = Some(value),
                c if KEPT_VALUE_FLAGS.contains(c) => keep.extend([format!("-{c}"), value]),
                'o' => {
                    let (k, v) = match value.split_once(['=', ' ']) {
                        Some((k, v)) => (k.to_string(), v.to_string()),
                        // `-o "Key value"`：引號在 /proc 裡沒了，值是下一個字（最後一個字是目的地，不拿）。
                        // `-o "Key value"`: the quotes are gone in /proc, the value is the next word (never the last
                        // word, the destination).
                        None if i.saturating_add(2) < words.len() && words.get(i.saturating_add(1)).is_some_and(|w| !w.starts_with('-')) => {
                            i = i.saturating_add(1);
                            (value.clone(), words.get(i).map(|w| w.to_string()).unwrap_or_default())
                        }
                        None => (value.clone(), String::new()),
                    };
                    let (k, v) = (k.as_str(), v.as_str());
                    match k.to_ascii_lowercase().as_str() {
                        "port" => port = Some(v.parse::<u16>().ok()?),
                        "identityfile" => key = Some(v.to_string()),
                        "user" => login = Some(v.to_string()),
                        "proxycommand" => {
                            // 指令裡的空白在 /proc 裡分不出來：接著讀到下一個選項為止（最後一個字是目的地）。
                            // Spaces inside it are lost in /proc: read on until the next option (the last word is the destination).
                            let mut pc = v.to_string();
                            while i.saturating_add(2) < words.len() {
                                let Some(next) = words.get(i.saturating_add(1)).filter(|w| !w.starts_with('-')) else { break };
                                i = i.saturating_add(1);
                                pc.push(' ');
                                pc.push_str(next);
                            }
                            proxy = Some(pc);
                        }
                        "proxyjump" => jump = Some(v.to_string()),
                        owned if OWNED_OPTIONS.contains(&owned) => {}
                        // 沒有值的選項 ssh 本來就不接受。/ ssh refuses an option without a value anyway.
                        _ if v.is_empty() => {}
                        _ => keep.extend(["-o".to_string(), format!("{k}={v}")]),
                    }
                }
                _ => {}
            }
            handled = true;
            break;
        }
        let _ = handled;
        i = i.saturating_add(1);
    }
    let mut dest = dest?;
    if !dest.contains('@') {
        dest = format!("{}@{dest}", login?);
    }
    Some(SshSpec { program, key, port, target: target?, dest, proxy_command: proxy, proxy_jump: jump, keep, builtin: None, dbclient: false })
}

/// dbclient 帶值的短選項（`dbclient -h`）。/ dbclient's short options that take a value.
const DBCLIENT_VALUE_FLAGS: &str = "pliLRWKIBJcmbos";

/// `dbclient …`：金鑰（`-i`）、port、轉到哪裡（`-R`）、目的地、代理指令（`-J`，它的值是一道指令，/proc 裡的空白分不出
/// 邊界，所以讀到下一個選項為止）。`-K` 留在 `keep`（新安裝的 keepalive）；`-I` 與 `-o ExitOnForwardFailure` 是啟動腳本
/// 自己會加的，不帶；其他帶值的選項照舊。
/// A `dbclient …` line: the key (`-i`), the port, where the forward leads (`-R`), the destination and the proxy
/// command (`-J`: its value is a command, and /proc has lost where it ends, so it runs to the next option). `-K`
/// stays in `keep` (the new install's keepalive); `-I` and `-o ExitOnForwardFailure` are the launcher's own and are
/// not carried; other options with a value stay.
fn parse_dbclient(program: &str, args: &[&str]) -> Option<SshSpec> {
    let (mut key, mut port, mut target, mut dest, mut proxy, mut login) = (None, None, None, None, None, None);
    let mut keep: Vec<String> = vec![];
    let mut i: usize = 0;
    while let Some(&w) = args.get(i) {
        i = i.saturating_add(1);
        let Some(flags) = w.strip_prefix('-').filter(|f| !f.is_empty()) else {
            // 第二個不帶選項的字：分不出哪個才是目的地（多半是代理指令裡的），不猜。/ A second bare word: which one is
            // the destination cannot be told (most likely one belongs to a proxy command), so no guess.
            if dest.is_some() {
                return None;
            }
            dest = Some(w.to_string());
            continue;
        };
        // 一個字裡可以疊好幾個不帶值的選項，帶值的在最後（值黏在後面，或是下一個字）。
        // Value-less options may be clustered in one word, with one that takes a value last (the value glued on, or
        // the next word).
        let Some((at, flag)) = flags.char_indices().find(|(_, c)| DBCLIENT_VALUE_FLAGS.contains(*c)) else { continue };
        let glued = flags.get(at.saturating_add(flag.len_utf8())..).unwrap_or_default();
        let value = if glued.is_empty() {
            let v = args.get(i).map(|s| s.to_string());
            i = i.saturating_add(1);
            v?
        } else {
            glued.to_string()
        };
        match flag {
            // 金鑰、port、代理指令各只該有一個。出現第二個 = `-J` 的值（一道指令）自己帶了選項，/proc 裡分不出它在哪裡結束：
            // 讀錯會把代理指令的金鑰與 port 當成通道的，所以不讀。
            // One key, one port, one proxy command. A second one means the `-J` value (a command) has options of its
            // own, and /proc has lost where it ends: a wrong read would take the proxy command's key and port for the
            // tunnel's, so the line is not read at all.
            'i' | 'p' | 'J' if (flag == 'i' && key.is_some()) || (flag == 'p' && port.is_some()) || (flag == 'J' && proxy.is_some()) => return None,
            'i' => key = Some(value),
            'p' => port = value.parse::<u16>().ok(),
            'l' => login = Some(value),
            'R' => target = forward_target(&value).or(target),
            'J' => {
                let mut words = vec![value];
                while let Some(next) = args.get(i).filter(|n| !n.starts_with('-')) {
                    words.push((*next).to_string());
                    i = i.saturating_add(1);
                }
                // 讀到指令列的結尾：最後一個字是目的地，不是代理指令的一部分。/ Read to the end of the line: the last
                // word is the destination, not part of the proxy command.
                if args.get(i).is_none() && dest.is_none() && words.len() > 1 {
                    dest = words.pop();
                } else if words.len() > 1 && args.get(i).is_some() {
                    // 好幾個字的代理指令後面還有選項：分不出那些是它的還是通道的（dbclient 的選項可以寫在主機後面），不讀。
                    // Telepy 自己寫的是一個字（包裝腳本）。
                    // A proxy command of several words with options after it: whose they are cannot be told (dbclient
                    // takes options after the host), so the line is not read. Telepy's own is one word (the wrapper).
                    return None;
                }
                proxy = Some(words.join(" "));
            }
            'K' => keep.extend(["-K".to_string(), value]),
            'I' | 'L' | 'W' => {}
            'o' => {
                if !value.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case("ExitOnForwardFailure")) {
                    keep.extend(["-o".to_string(), value]);
                }
            }
            other => keep.extend([format!("-{other}"), value]),
        }
    }
    let mut dest = dest?;
    if !dest.contains('@') {
        dest = format!("{}@{dest}", login?);
    }
    Some(SshSpec { program: program.to_string(), key, port, target: target?, dest, proxy_command: proxy, proxy_jump: None, keep, builtin: None, dbclient: true })
}
