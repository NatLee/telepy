//! 新安裝的設定（設定檔裡的每一行）：這台機器照舊的設定、Telepy 自己管的部分、路線，以及要跑的程式與載體。指令本身
//! 由裝置上的啟動腳本從設定檔組出來（`templates/telepy_launcher.sh`），這裡不組。
//! The new install's settings (every line of its settings file): what the machine keeps, what Telepy owns, the route,
//! the program it runs and the carrier. The command itself is built on the device by the launcher from that file
//! (`templates/telepy_launcher.sh`), not here.

use super::*;

/// 登入 gateway 的名稱帶上安裝代號（`telepy-<代號>`；舊指令已經帶別的代號的換掉）：gateway 靠它認出一條連線是這個安裝
/// 開的，交接時只收新裝的那個（`Gateway::arm_handover`）。分隔用 `-`：已經裝在裝置上的內建 client 只收英數與 `._-`
/// 的登入名稱，而且指令列裡因此有 `telepy-<代號>`，認名稱的地方（`Names::owns`、移除腳本的 `kept_new`）就認得這個程序。
/// 不是 gateway 的登入名稱（也不是它帶代號的樣子）的原樣不動。
/// The gateway login name with the install id (`telepy-<id>`, replacing an id the old command carried): how the
/// gateway knows which install opened a connection, so a handover only accepts the one just installed. The separator
/// is `-`: built-in clients already on devices only take alphanumerics and `._-` in a login name, and the command line
/// then contains `telepy-<id>`, so whatever matches names (`Names::owns`, the removal script's `kept_new`) knows the
/// process. A name that is not the gateway's (nor its tagged form) is left alone.
pub fn tagged_user(user: &str, gateway_user: &str, names: &Names) -> String {
    // gateway 的名稱（帶或不帶代號、加入標記，`gateway::parse_login`）都換成新代號；加入標記不留（新的服務不是那次加入裝的）。
    // Any form of the gateway's name (with or without an id and a join tag, `gateway::parse_login`) gets the new id; a
    // join tag is not kept (the new service is not that join's).
    match crate::gateway::parse_login(gateway_user, user) {
        Some(_) => format!("{gateway_user}-{}", names.id),
        None => user.to_string(),
    }
}

/// 新安裝的設定檔裡的一行。/ One line of the new install's settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub value: String,
}

/// 新安裝怎麼經網頁的 port 連（OpenSSH 才有：內建 client 自己會）。載體程式本身是裝置上才決定的。
/// How the new install reaches the web port (OpenSSH only: the built-in client does it itself). The carrier
/// program itself is decided on the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarrierPlan {
    /// 不經載體。/ No carrier.
    None,
    /// 換連線方式：下載這台機器的 telepy-carrier（沒有就 python3）。/ A switch: the device fetches telepy-carrier (else python3).
    Fetch { way: &'static str, ws_url: String },
    /// 改名：沿用舊服務的載體與它的包裝腳本裡寫的網址、代理、User-Agent（那些值只在裝置上）。
    /// A rename: the old service's carrier, and the URL, proxy and User-Agent its wrapper holds (those values are only
    /// on the device).
    Reuse { wrapper: String },
    /// 舊服務已經是新格式（它的 ProxyCommand 是它自己的啟動腳本）：載體與怎麼連都照它的設定檔。`base` =
    /// `<目錄>/telepy-<舊代號>`。
    /// The old service is already in the new layout (its ProxyCommand is its own launcher): the carrier and how it
    /// connects come from its settings file. `base` = `<folder>/telepy-<old id>`.
    Carry { base: String },
}

/// ProxyCommand 是不是一個新格式安裝的啟動腳本（`/bin/sh '<目錄>/telepy-<代號>.sh' carrier`）：是 = `<目錄>/telepy-<代號>`。
/// 那是 Telepy 自己的，不是擁有者的 ProxyCommand。
/// Whether a ProxyCommand is a new-layout install's launcher (`/bin/sh '<folder>/telepy-<id>.sh' carrier`): its
/// `<folder>/telepy-<id>`. That one is Telepy's own, not the owner's ProxyCommand.
pub fn launcher_carrier(proxy: &str) -> Option<String> {
    let mut words = proxy.split_whitespace();
    let launcher = words.find(|w| w.trim_matches('\'').ends_with(".sh"))?.trim_matches('\'');
    if words.next() != Some("carrier") {
        return None;
    }
    let base = launcher.strip_suffix(".sh")?;
    let id = base_name(base).strip_prefix("telepy-")?;
    (launcher.starts_with('/') && crate::device_install::names::is_id(id)).then(|| base.to_string())
}

/// `keep` 裡某個 `-o Key=Value` 的值（不分大小寫）。/ The value of an `-o Key=Value` in `keep` (case-insensitive).
fn option_value<'a>(keep: &'a [String], option: &str) -> Option<&'a str> {
    keep.windows(2).find_map(|w| match w {
        [flag, value] if flag == "-o" => value.split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case(option)).map(|(_, v)| v),
        _ => None,
    })
}

/// `keep` 拿掉幾個 `-o` 選項（它們在設定檔裡有自己的鍵）。/ `keep` without a few `-o` options (they have keys of their own).
fn keep_without(keep: &[String], options: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = keep.iter().peekable();
    while let Some(word) = it.next() {
        if word == "-o" {
            if let Some(value) = it.peek() {
                if options.iter().any(|o| value.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case(o))) {
                    it.next();
                    continue;
                }
            }
        }
        out.push(word.clone());
    }
    out
}

/// gateway 的登入名稱去掉代號（啟動腳本自己會接上這個安裝的代號）。/ The gateway login name without an install id
/// (the launcher appends this install's own).
fn base_user(user: &str, gateway_user: &str) -> String {
    match crate::gateway::parse_login(gateway_user, user) {
        Some(_) => gateway_user.to_string(),
        None => user.to_string(),
    }
}

/// `~/x` 換成家目錄底下的絕對路徑（服務檔與設定檔都不展開 `~`）。/ `~/x` as an absolute path under the home.
fn absolute(path: &str, home: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("{home}/{rest}"),
        None => path.to_string(),
    }
}

/// 新安裝的設定（伺服器決定的那些；載體見 [`carrier_plan`]）。順序就是檔案裡的順序。
/// - 這台機器自己的設定照舊（[`SshSpec::keep`]，一個參數一行 `ARG`）；keepalive 有自己的鍵，舊指令沒寫時才用預設。
/// - 路線：換連線方式用新的（`plan.route`），不然跟舊的一樣；舊的 ProxyCommand / `-J` 只在路線不變時留著。
/// - 登入名稱不帶代號：啟動腳本用 `GATEWAY_USER-INSTALL_ID` 登入（[`tagged_user`]）。
///
/// The new install's settings (the ones the server decides; the carrier is [`carrier_plan`]), in the file's order.
/// - The machine's own settings stay ([`SshSpec::keep`], one argument per `ARG` line); keepalive has keys of its own
///   and defaults only fill what the old command did not set.
/// - The route: a switch's new one (`plan.route`), else the old one; an old ProxyCommand / `-J` stays only when the
///   route does.
/// - The login name carries no id: the launcher logs in as `GATEWAY_USER-INSTALL_ID` ([`tagged_user`]).
pub fn settings(plan: &Plan, names: &Names, alias: &str, pinned: bool) -> Vec<Setting> {
    let ssh_dir = plan.dir();
    let mut out: Vec<Setting> = Vec::new();
    let mut put = |key: &'static str, value: String| {
        if !value.is_empty() {
            out.push(Setting { key, value });
        }
    };
    let dest = plan.route.as_ref().map_or(plan.spec.dest.as_str(), |r| r.dest.as_str());
    // `ssh://user@host[:port]` 也是 ssh 收的寫法：port 在網址裡。/ `ssh://user@host[:port]` is a destination ssh takes
    // too, with the port inside it.
    let uri = dest.strip_prefix("ssh://");
    let dest = uri.unwrap_or(dest);
    let (user, host) = dest.split_once('@').unwrap_or((plan.gateway_user.as_str(), dest));
    let (host, uri_port) = match uri.and(host.rsplit_once(':')) {
        Some((h, p)) if !h.is_empty() && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p.parse::<u16>().ok()),
        _ => (host, None),
    };
    let port = plan.route.as_ref().map(|r| r.port).or(plan.spec.port).or(uri_port).unwrap_or(22);
    let builtin = plan.spec.builtin.as_ref();
    let dbclient = plan.spec.dbclient;
    put("CLIENT", if builtin.is_some() { "builtin" } else if dbclient { "dbclient" } else { "openssh" }.to_string());
    // 迴圈照舊指令寫的程式名稱跑（只寫 `ssh` 的就照那個帳號的 PATH 找）；服務管理器要絕對路徑。
    // A loop runs the program as the old command names it (a bare `ssh` is looked up on that account's PATH); a
    // service manager needs an absolute path.
    put("CLIENT_BIN", if plan.method == Method::Loop && builtin.is_none() { plan.spec.program.clone() } else { service_program(plan, names) });
    put("GATEWAY_USER", base_user(user, &plan.gateway_user));
    put("GATEWAY_HOST", host.to_string());
    put("GATEWAY_PORT", port.to_string());
    let own_known_hosts = format!("{ssh_dir}/{}", names.known_hosts());
    match builtin {
        Some(b) => put("KNOWN_HOSTS", if pinned || b.known_hosts.is_none() { own_known_hosts } else { b.known_hosts.clone().unwrap_or_default() }),
        // dbclient 沒有自己的 known_hosts 檔：它把主機釘在帳號的 ~/.ssh/known_hosts 裡（照主機名稱），路線不變就照舊有效。
        // dbclient has no known_hosts file of its own: it pins the host by name in the account's ~/.ssh/known_hosts,
        // which stays valid as long as the route does.
        None if dbclient => {}
        None => {
            if pinned {
                put("HOST_KEY_ALIAS", alias.to_string());
            }
            put("HOST_KEY_CHECK", if pinned { "yes" } else { "no" }.to_string());
            // 不檢查主機金鑰時也用這個安裝自己的檔（不是 /dev/null）：指令列裡因此一定有這個安裝的名字。
            // Its own file also when host keys are not checked (never /dev/null): the command line then always names the install.
            put("KNOWN_HOSTS", own_known_hosts);
        }
    }
    // 內建 client 自己走兩個 port；OpenSSH 的在 [`carrier_plan`]（這裡先寫 ssh，安裝腳本有載體時再改）。
    // The built-in client handles both ports itself; OpenSSH's is in [`carrier_plan`] (`ssh` here, which the install
    // script replaces when it has a carrier).
    let (way, ws_url) = match (builtin, &plan.route) {
        (Some(_), Some(r)) => match &r.carrier {
            None => ("ssh", String::new()),
            Some(c) => (if c.args.contains("--tcp") { "auto" } else { "websocket" }, c.args.split_whitespace().last().unwrap_or_default().to_string()),
        },
        (Some(b), None) => match (&b.server, &b.ws) {
            (Some(_), Some(w)) => ("auto", w.clone()),
            (None, Some(w)) => ("websocket", w.clone()),
            _ => ("ssh", String::new()),
        },
        (None, _) => ("ssh", String::new()),
    };
    put("WAY", way.to_string());
    put("WS_URL", ws_url);
    if let Some(b) = builtin {
        put("USER_AGENT", b.user_agent.clone().unwrap_or_default());
    }
    put("FORWARD", plan.spec.target.clone());
    put("KEY", plan.spec.key.as_deref().map(|k| absolute(k, &plan.home)).unwrap_or_default());
    match builtin {
        Some(b) => {
            put("KEEPALIVE", b.keepalive.clone().unwrap_or_else(|| "30".into()));
            // 代理的位址可能帶密碼：盤點回報時已經遮掉了（`***@`），那種值不能寫回去；真的值由安裝腳本在裝置上從正在跑的
            // 指令讀（`install_script`）。/ A proxy address may carry a password: a survey reports it masked (`***@`),
            // and such a value must not be written back; the install script reads the real one on the device from
            // the running command.
            put("HTTP_PROXY", b.proxy.clone().filter(|p| !p.contains("***@")).unwrap_or_default());
        }
        None if dbclient => {
            // `-K <秒>` 是它的 keepalive；其他照舊的選項一個字一行。/ `-K <seconds>` is its keepalive; the other kept
            // options go one word per line.
            let keep = &plan.spec.keep;
            let at = keep.iter().position(|w| w == "-K");
            put("KEEPALIVE", at.and_then(|i| keep.get(i.saturating_add(1))).cloned().unwrap_or_else(|| "30".into()));
            for (i, word) in keep.iter().enumerate() {
                if at.is_some_and(|k| i == k || i == k.saturating_add(1)) {
                    continue;
                }
                put("ARG", word.clone());
            }
            let own_launcher = plan.spec.proxy_command.as_deref().and_then(launcher_carrier).is_some();
            if plan.route.is_none() && carrier(plan).is_none() && !own_launcher {
                if let Some(pc) = &plan.spec.proxy_command {
                    put("PROXY_COMMAND", pc.clone());
                }
            }
        }
        None => {
            let keep = &plan.spec.keep;
            put("KEEPALIVE", option_value(keep, "ServerAliveInterval").unwrap_or("30").to_string());
            put("KEEPALIVE_COUNT", option_value(keep, "ServerAliveCountMax").unwrap_or("3").to_string());
            let tcp = option_value(keep, "TCPKeepAlive").is_some_and(|v| v.eq_ignore_ascii_case("yes"));
            if tcp {
                put("TCP_KEEPALIVE", "yes".to_string());
            }
            let own: &[&str] = if tcp { &["ServerAliveInterval", "ServerAliveCountMax", "TCPKeepAlive"] } else { &["ServerAliveInterval", "ServerAliveCountMax"] };
            for word in keep_without(keep, own) {
                put("ARG", word);
            }
            // 路線不變（改名）：擁有者自己的 ProxyCommand / 跳板機照舊。/ The same route (a rename): the owner's own
            // ProxyCommand / jump host stays.
            let own_launcher = plan.spec.proxy_command.as_deref().and_then(launcher_carrier).is_some();
            if plan.route.is_none() && carrier(plan).is_none() && !own_launcher {
                match (&plan.spec.proxy_command, &plan.spec.proxy_jump) {
                    (Some(pc), _) => put("PROXY_COMMAND", pc.clone()),
                    (None, Some(j)) => put("PROXY_JUMP", j.clone()),
                    _ => {}
                }
            }
        }
    }
    out
}

/// OpenSSH 的新安裝經不經載體、載體哪裡來。/ Whether an OpenSSH install goes through a carrier, and where that comes from.
pub fn carrier_plan(plan: &Plan) -> CarrierPlan {
    if plan.spec.builtin.is_some() {
        return CarrierPlan::None;
    }
    match &plan.route {
        Some(r) => match &r.carrier {
            Some(c) => CarrierPlan::Fetch { way: if c.args.contains("--tcp") { "auto" } else { "websocket" }, ws_url: c.args.split_whitespace().last().unwrap_or_default().to_string() },
            None => CarrierPlan::None,
        },
        None => match (carrier(plan), plan.spec.proxy_command.as_deref().and_then(launcher_carrier)) {
            (Some((wrapper, _)), _) => CarrierPlan::Reuse { wrapper },
            (None, Some(base)) => CarrierPlan::Carry { base },
            (None, None) => CarrierPlan::None,
        },
    }
}

/// 新服務跑的程式：ssh（絕對路徑；`ps` 只顯示 `ssh` 時用系統的），或內建 client 新名稱的 binary。
/// The program the new service runs: ssh (absolute; the system's when `ps` only showed `ssh`), or the built-in
/// client's binary under the new name.
pub(super) fn service_program(plan: &Plan, names: &Names) -> String {
    if plan.spec.builtin.is_some() {
        return format!("{}/{}", plan.dir(), names.ws_bin());
    }
    if plan.spec.program.starts_with('/') {
        plan.spec.program.clone()
    } else if plan.spec.dbclient {
        // 服務要寫 dbclient 自己，不寫 `ssh` 那個連結（之後裝了 OpenSSH，連結會改指過去）。
        // The service names dbclient itself, never the `ssh` link (installing OpenSSH later repoints it).
        "/usr/bin/dbclient".to_string()
    } else {
        "/usr/bin/ssh".to_string()
    }
}

/// 舊服務的 ProxyCommand 是不是一鍵加入裝的載體包裝腳本（最早的 `telepy-ws-<號碼>.sh`，或用安裝代號取名的
/// `telepy-<代號>-ws.sh`）：是 = (包裝腳本, 它旁邊的 python 載體)。它是 Telepy 自己的，新安裝改由啟動腳本呼叫載體；
/// 其他 ProxyCommand 是擁有者的，原樣保留。
/// Whether the old service's ProxyCommand is the join's carrier wrapper (the earliest `telepy-ws-<number>.sh`, or the
/// id-named `telepy-<id>-ws.sh`): (the wrapper, the python carrier beside it). That one is Telepy's own, and the new
/// install calls the carrier from its launcher; any other ProxyCommand is the owner's and stays as it is.
pub(super) fn carrier(plan: &Plan) -> Option<(String, String)> {
    let pc = plan.spec.proxy_command.as_deref()?;
    if pc.contains(' ') {
        return None;
    }
    let file = base_name(pc);
    if let Some(n) = file.strip_prefix("telepy-ws-").and_then(|r| r.strip_suffix(".sh")) {
        return n.bytes().all(|b| b.is_ascii_digit()).then(|| (pc.to_string(), pc.replace(&format!("telepy-ws-{n}.sh"), &format!("telepy-ws-{n}.py"))));
    }
    let id = file.strip_prefix("telepy-")?.strip_suffix("-ws.sh")?;
    crate::device_install::names::is_id(id).then(|| (pc.to_string(), pc.replace(&format!("telepy-{id}-ws.sh"), &format!("telepy-{id}-ws.py"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_name_carries_the_install_id() {
        let n = Names::new("k7m2q9xd");
        assert_eq!(tagged_user("telepy", "telepy", &n), "telepy-k7m2q9xd");
        assert_eq!(tagged_user("telepy-xa6r6xpj", "telepy", &n), "telepy-k7m2q9xd", "an older id is replaced, not stacked");
        assert_eq!(tagged_user("my-gateway", "my-gateway", &n), "my-gateway-k7m2q9xd", "a gateway name with a dash keeps all of it");
        assert_eq!(tagged_user("my-gateway-xa6r6xpj", "my-gateway", &n), "my-gateway-k7m2q9xd");
        assert_eq!(tagged_user("telepy-xa6r6xpj.a1b2c3d4", "telepy", &n), "telepy-k7m2q9xd", "a join tag is not carried over");
        assert_eq!(base_user("telepy-xa6r6xpj.a1b2c3d4", "telepy"), "telepy");
        for other in ["ops", "telepy-", "telepy-NOT_AN_ID", "telepyk7m2q9xd", "telepy-xa6r6xpj.", "telepy-xa6r6xpj.BAD!tag1"] {
            assert_eq!(tagged_user(other, "telepy", &n), other, "not the gateway's login name: left alone");
        }
    }
}
