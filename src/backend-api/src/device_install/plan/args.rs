//! 新服務的參數：ssh 的（照舊的設定、Telepy 自己管的部分、路線）或內建 client 的，以及要跑的程式與載體。
//! The new service's arguments: ssh's (kept settings, what Telepy owns, the route) or the built-in client's, plus the
//! program it runs and the carrier.

use super::*;

/// `keep` 裡有沒有設這個 `-o` 選項（不分大小寫）。/ Whether `keep` sets this `-o` option (case-insensitive).
fn sets_option(keep: &[String], option: &str) -> bool {
    keep.windows(2).any(|w| matches!(w, [flag, value] if flag == "-o" && value.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case(option))))
}

/// 新服務的 ssh 參數（不含程式本身）。/ The new service's ssh arguments (without the program).
pub fn ssh_args(plan: &Plan, names: &Names, alias: &str, pinned: bool) -> Vec<String> {
    if let Some(b) = &plan.spec.builtin {
        return builtin_args(plan, b, names, pinned);
    }
    let ssh_dir = format!("{}/.ssh", plan.home);
    // 這台機器自己的設定照舊（[`SshSpec::keep`]）；keepalive 只有舊指令沒寫時才用預設。/ The machine's own settings
    // stay ([`SshSpec::keep`]); keepalive defaults only apply when the old command did not set them.
    let mut a: Vec<String> = vec!["-NT".into(), "-o".into(), "ExitOnForwardFailure=yes".into()];
    for (option, default) in [("ServerAliveInterval", "30"), ("ServerAliveCountMax", "3")] {
        if !sets_option(&plan.spec.keep, option) {
            a.extend(["-o".into(), format!("{option}={default}")]);
        }
    }
    a.extend(plan.spec.keep.iter().cloned());
    a.extend(["-o".into(), "BatchMode=yes".into()]);
    if pinned {
        a.extend(["-o".into(), "StrictHostKeyChecking=yes".into(), "-o".into(), format!("UserKnownHostsFile={ssh_dir}/{}", names.known_hosts()), "-o".into(), format!("HostKeyAlias={alias}")]);
    } else {
        a.extend(["-o".into(), "StrictHostKeyChecking=no".into(), "-o".into(), "UserKnownHostsFile=/dev/null".into()]);
    }
    match &plan.route {
        // 換連線方式：只用新的小程式（舊的 ProxyCommand 屬於舊的安裝代號，會被拆掉）。
        // Switching: only the new carrier (the old ProxyCommand belongs to the old install id and goes away).
        Some(r) => {
            if r.carrier.is_some() {
                a.extend(["-o".into(), format!("ProxyCommand={ssh_dir}/{}", names.ws_sh())]);
            }
        }
        None => {
            if let Some(pc) = proxy_for(plan, names) {
                a.extend(["-o".into(), format!("ProxyCommand={pc}")]);
            } else if let Some(j) = &plan.spec.proxy_jump {
                a.extend(["-J".into(), j.clone()]);
            }
        }
    }
    if let Some(k) = &plan.spec.key {
        let k = match k.strip_prefix("~/") {
            Some(rest) => format!("{}/{rest}", plan.home),
            None => k.clone(),
        };
        a.extend(["-o".into(), "IdentitiesOnly=yes".into(), "-i".into(), k]);
    }
    if let Some(p) = plan.route.as_ref().map(|r| r.port).or(plan.spec.port) {
        a.extend(["-p".into(), p.to_string()]);
    }
    let dest = plan.route.as_ref().map_or_else(|| plan.spec.dest.clone(), |r| r.dest.clone());
    a.extend(["-R".into(), format!("0:{}", plan.spec.target), dest]);
    a
}

/// 內建 client 的新參數（`tunnel …`，程式本身是新名稱的那個 binary）：同一把金鑰、同一個目標；換連線方式時照新的
/// 路線（只有 SSH 的 port / 只有網頁 port / 兩者都給 = 自動），否則照舊。
/// The built-in client's new arguments (`tunnel …`; the program is the binary under the new name): the same key and
/// target; when switching, the new route (the SSH port / the web port / both = automatic), else as before.
fn builtin_args(plan: &Plan, b: &Builtin, names: &Names, pinned: bool) -> Vec<String> {
    let ssh_dir = format!("{}/.ssh", plan.home);
    let key = plan.spec.key.as_deref().unwrap_or_default();
    let key = match key.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", plan.home),
        None => key.to_string(),
    };
    let known = if pinned || b.known_hosts.is_none() { format!("{ssh_dir}/{}", names.known_hosts()) } else { b.known_hosts.clone().unwrap_or_default() };
    let dest = plan.route.as_ref().map_or(plan.spec.dest.as_str(), |r| r.dest.as_str());
    let (user, host) = dest.split_once('@').unwrap_or(("telepy", dest));
    let mut a: Vec<String> = ["tunnel", "--identity", &key, "--known-hosts", &known, "--user", user].map(String::from).to_vec();
    match &plan.route {
        Some(r) => {
            let server = format!("{host}:{}", r.port);
            match &r.carrier {
                None => a.extend(["--server".into(), server]),
                Some(c) => {
                    if c.args.contains("--tcp") {
                        a.extend(["--server".into(), server]);
                    }
                    a.extend(["--ws".into(), c.args.split_whitespace().last().unwrap_or_default().to_string()]);
                }
            }
        }
        None => {
            if let Some(s) = &b.server {
                a.extend(["--server".into(), s.clone()]);
            }
            if let Some(w) = &b.ws {
                a.extend(["--ws".into(), w.clone()]);
            }
        }
    }
    match &b.proxy {
        Some(p) => a.extend(["--proxy".into(), p.clone()]),
        None => a.push("--no-proxy".into()),
    }
    if let Some(ua) = &b.user_agent {
        a.extend(["--user-agent".into(), ua.clone()]);
    }
    a.extend(["--forward".into(), format!("0:{}", plan.spec.target), "--keepalive".into(), b.keepalive.clone().unwrap_or_else(|| "30".into())]);
    a
}

/// 新服務跑的程式：ssh（絕對路徑；`ps` 只顯示 `ssh` 時用系統的），或內建 client 新名稱的 binary。
/// The program the new service runs: ssh (absolute; the system's when `ps` only showed `ssh`), or the built-in
/// client's binary under the new name.
pub(super) fn service_program(plan: &Plan, names: &Names) -> String {
    if plan.spec.builtin.is_some() {
        return format!("{}/.ssh/{}", plan.home, names.ws_bin());
    }
    if plan.spec.program.starts_with('/') {
        plan.spec.program.clone()
    } else {
        "/usr/bin/ssh".to_string()
    }
}

/// 一鍵加入的 WebSocket 載具（`telepy-ws-<id>.sh`）換成新名稱；其他 ProxyCommand 原樣保留。
/// The join's WebSocket carrier gets the new name; any other ProxyCommand stays as it is.
pub(super) fn carrier(plan: &Plan) -> Option<(String, String)> {
    let pc = plan.spec.proxy_command.as_deref()?;
    let file = base_name(pc);
    let n = file.strip_prefix("telepy-ws-")?.strip_suffix(".sh")?;
    (!pc.contains(' ') && n.bytes().all(|b| b.is_ascii_digit())).then(|| (pc.to_string(), pc.replace(&format!("telepy-ws-{n}.sh"), &format!("telepy-ws-{n}.py"))))
}

fn proxy_for(plan: &Plan, names: &Names) -> Option<String> {
    match carrier(plan) {
        Some(_) => Some(format!("{}/.ssh/{}", plan.home, names.ws_sh())),
        None => plan.spec.proxy_command.clone(),
    }
}
