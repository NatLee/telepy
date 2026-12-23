//! `telepy doctor`：檢查設定、登入、伺服器、ssh 與連法。
//! `telepy doctor`: checks the settings, the sign-in, the server, ssh and the way in.

use super::*;

// ---------------------------------------------------------------- doctor

/// `doctor` 的一項檢查。/ One of `doctor`'s checks.
struct Check {
    group: &'static str,
    mark: ui::Mark,
    what: String,
    detail: String,
    /// 給腳本的格式裡是 `  (…)` 那幾行。/ The `  (…)` lines of the script format.
    notes: Vec<String>,
}

/// 給腳本的格式：一項一行 `✓ what: detail`（跟一直以來的一樣）。/ The script format: one line a check, `✓ what: detail` (as it always was).
fn doctor_plain(checks: &[Check], colour: bool) -> String {
    let mut out = String::new();
    for c in checks {
        out.push_str(&format!("{} {}{}\n", c.mark.paint(colour), c.what, if c.detail.is_empty() { String::new() } else { format!(": {}", c.detail) }));
        for n in &c.notes {
            out.push_str(&format!("  ({n})\n"));
        }
    }
    out
}

/// 給人看的樣子：照檢查的對象分組。/ For people: grouped by what is being checked.
fn doctor_groups(checks: &[Check]) -> Vec<ui::Group> {
    let mut groups: Vec<ui::Group> = Vec::new();
    for c in checks {
        if groups.last().is_none_or(|g| g.title != c.group) {
            groups.push(ui::Group::new(c.group));
        }
        // 組名已經是 telepy，那一列說的是版本。/ The group is already called telepy; that row is its version.
        let label = if c.what == "telepy" { "version" } else { c.what.as_str() };
        let Some(group) = groups.last_mut() else { continue };
        // 一長串 scope 四個一行；「結論; 怎麼辦」拆成值與底下的提示；到期時間寫成給人看的樣子。
        // A long run of scopes goes four a line; "finding; what to do" becomes the value and a hint under it; the expiry is written for people.
        let (value, advice) = match c.detail.split_once("; ") {
            Some((v, a)) => (v.to_string(), Some(a.to_string())),
            None => (c.detail.clone(), None),
        };
        let row = if c.what == "scopes" {
            let scopes: Vec<&str> = value.split_whitespace().collect();
            let mut chunks = scopes.chunks(4);
            let mut last = group.marked(c.mark, label, chunks.next().unwrap_or_default().join("  "));
            for more in chunks {
                last = group.row(label, more.join("  "));
            }
            last
        } else if c.what == "expiry" {
            let at = value.split(" (").next().unwrap_or(&value);
            group.marked(c.mark, label, ui::moment(at, now()))
        } else {
            group.marked(c.mark, label, value)
        };
        for n in advice.iter().chain(&c.notes) {
            row.hint(n.clone());
        }
    }
    groups
}

/// 錯誤的下一步接在同一行（`doctor` 一項一行，給人看時分號後面是提示）。/ An error with its advice on the same line (`doctor` has a line per check; for people what follows the semicolon is a hint).
fn in_one_line(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    text.lines().map(|l| l.trim().trim_end_matches('.')).collect::<Vec<_>>().join("; ")
}

/// `doctor --json`：每一項檢查一個物件；`ok` 是全部有沒有過（跟結束碼一樣，提醒不算）。
/// `doctor --json`: an object per check; `ok` says whether all passed (like the exit code; warnings don't count).
fn doctor_json(checks: &[Check]) -> Value {
    let state = |m: ui::Mark| match m {
        ui::Mark::Ok => "ok",
        ui::Mark::Bad => "failed",
        _ => "warning",
    };
    let list: Vec<Value> = checks.iter().map(|c| json!({ "group": c.group, "check": c.what, "state": state(c.mark), "detail": c.detail, "notes": c.notes })).collect();
    json!({ "ok": checks.iter().all(|c| c.mark != ui::Mark::Bad), "checks": list })
}

pub(crate) fn doctor(server: Option<&str>, token: Option<&str>, as_json: bool) -> Result<i32> {
    use ui::Mark::{Bad, Ok as Good, Warn};
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |group: &'static str, mark: ui::Mark, what: &str, detail: String| checks.push(Check { group, mark, what: what.to_string(), detail, notes: Vec::new() });
    let passed = |ok: bool| if ok { Good } else { Bad };
    const CLI: &str = "telepy";
    const SIGN_IN: &str = "Sign-in";
    const HERE: &str = "This computer";
    // 這個 telepy 的版本與有沒有新版（舊版不算錯，只提醒）。/ This telepy's version and whether a newer one is out (a warning, not a failure).
    if update::release_build() {
        match ui::wait("Looking for a newer telepy", || update::latest_tag(Duration::from_secs(5))) {
            Ok(tag) if update::newer(&tag, VERSION) => add(CLI, Warn, "telepy", format!("{VERSION} ({} is out: run `telepy update`)", update::plain(&tag))),
            Ok(_) => add(CLI, Good, "telepy", format!("{VERSION} (latest)")),
            Err(e) => add(CLI, Warn, "telepy", format!("{VERSION} (couldn't check for a newer release: {e:#})")),
        }
    } else {
        add(CLI, Good, "telepy", format!("{VERSION} (a local build, not checked for updates)"));
    }
    let profile = creds::load_profile();
    // Tapi 的顏色（帳號設定），最後全部通過時用。/ Tapi's colour from the account, for the all-good line.
    let mut tapi_color = String::new();
    let mut scope_notes: Vec<String> = Vec::new();
    let mut hosts_line: Option<(ui::Mark, String)> = None;
    let server_url = server.map(creds::normalize_server).or_else(|| profile.as_ref().map(|p| p.server.clone()));
    match &server_url {
        None => add(SIGN_IN, Bad, "server", "not signed in; run `telepy login <url>`".into()),
        Some(url) => {
            // 不行的時候說為什麼。/ When it fails, say why.
            let reached = ui::wait("Reaching the server", || match api::http_client()?.get(format!("{url}/api/auth/setup-status")).timeout(Duration::from_secs(10)).send() {
                Err(e) => Ok(Some(unreached::Unreached::new(url, &e).reason())),
                Ok(r) if r.status().is_success() => Ok::<_, anyhow::Error>(None),
                Ok(r) if (502..=504).contains(&r.status().as_u16()) => Ok(Some(format!("it answered HTTP {}; Telepy may be restarting, try again in a moment", r.status().as_u16()))),
                Ok(r) => Ok(Some(format!("it answered HTTP {}, not the way a Telepy server does", r.status().as_u16()))),
            });
            match reached.unwrap_or_else(|e| Some(e.to_string())) {
                None => add(SIGN_IN, Good, "server", url.clone()),
                Some(why) => add(SIGN_IN, Bad, "server", format!("{url} ({why})")),
            }
            match Api::open(server, token) {
                Err(e) => add(SIGN_IN, Bad, "sign-in", in_one_line(&e)),
                Ok(api) => match ui::wait("Checking the sign-in", || api.get("/api/auth/user/profile")) {
                    Err(e) => add(SIGN_IN, Bad, "sign-in", in_one_line(&e)),
                    Ok(me) => {
                        let how = if token.is_some() { "token from the environment".to_string() } else { profile.as_ref().map(|p| format!("{:?} in the {}", p.kind, p.store.clone().unwrap_or_default())).unwrap_or_default() };
                        add(SIGN_IN, Good, "sign-in", format!("{} ({how})", s(&me, "username")));
                        tapi_color = s(&me, "tapi_color").to_string();
                        // 這台電腦的金鑰在不在 Telepy（ssh / scp / sftp 要它）；伺服器太舊讀不到就不說。
                        // Whether this computer's key is in Telepy (ssh / scp / sftp need it); silent on an older server.
                        if let Ok(mine) = ui::wait("Looking at your SSH keys", || keycheck::my_keys(&api)) {
                            let offered = keys::offered_by_default(&ssh_dir(), &creds::home_dir());
                            let hit = mine.iter().find(|k| k["expired"] != true && k["fingerprint"].as_str().is_some_and(|fp| offered.find(fp).is_some()));
                            match (hit, offered.keys.is_empty()) {
                                (Some(k), _) => add(SIGN_IN, Good, "ssh key", format!("\"{}\" ({}) is in Telepy", s(k, "host_friendly_name"), s(k, "fingerprint"))),
                                // 只是提醒：只用 exec / cp 的人不需要金鑰。/ A warning only: exec / cp need no key.
                                (None, true) => add(SIGN_IN, Warn, "ssh key", "this computer has none; `telepy keys add` makes and adds one (ssh / scp / sftp need it)".into()),
                                (None, false) => add(SIGN_IN, Warn, "ssh key", "none of this computer's keys is in Telepy; `telepy keys add` adds it (ssh / scp / sftp need it)".into()),
                            }
                        }
                        // `config install` 寫的檔跟 Telepy 現在的通道清單一致嗎（印在「這台電腦」那一組）。
                        // Whether the file `config install` wrote matches Telepy's tunnels now (shown under "This computer").
                        let limited = me.at("credential").at("tunnel_ids").is_array();
                        hosts_line = me.at("id").as_i64().and_then(|id| ui::wait("Comparing your ssh hosts with Telepy", || config_cmd::doctor_line(&api, id, limited)));
                        if let Some(c) = me.get("credential").filter(|c| c.is_object()) {
                            let scopes: Vec<&str> = c["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                            add(SIGN_IN, passed(!scopes.is_empty()), "scopes", scopes.join(" "));
                            for (need, what) in [("tunnels:read", "ls / status / ssh"), ("ssh:exec", "exec / run / recordings"), ("ssh:files", "cp")] {
                                if !scopes.contains(&need) {
                                    scope_notes.push(format!("without {need}: {what} won't work"));
                                }
                            }
                            if let Some(e) = c["expires_at"].as_str() {
                                let left = table::parse_iso(e).map(|t| t.saturating_sub(now()) / 86_400).unwrap_or(0);
                                add(SIGN_IN, passed(left > 0), "expiry", format!("{e} ({left} day(s) left)"));
                            } else if c["never_expires"].as_bool() == Some(true) {
                                add(SIGN_IN, passed(true), "expiry", "never (only a revoke stops this token)".to_string());
                            }
                        }
                    }
                },
            }
        }
    }
    for bin in ["ssh", "scp", "sftp"] {
        let found = Command::new(bin).arg("-V").output().is_ok();
        add(HERE, passed(found), bin, if found { "found".into() } else { format!("not found on PATH (needed for `telepy {bin}`)") });
    }
    let dir = ssh_dir();
    let writable = std::fs::create_dir_all(&dir).is_ok();
    add(HERE, passed(writable), "ssh config dir", dir.display().to_string());
    // 舊版寫在另一個 HOME 底下的檔：Windows 的 ssh 不讀，說出來（Git Bash 的 ssh 也許還在用，所以不替人刪）。登出了
    // 也說。/ Files an older version wrote under another HOME: Windows' ssh doesn't read them; said here (Git Bash's ssh
    // may still use them, so they are not deleted for you), signed in or not.
    if let Some(old) = creds::old_home() {
        let left = creds::old_home_files(&old);
        if !left.is_empty() {
            add(HERE, Warn, "older ssh files", format!("{}: an older telepy wrote these under HOME ({}), which Windows' ssh doesn't read; telepy keeps them under {} now. Remove them unless another ssh (Git Bash's) uses them.", left.join("; "), old.display(), creds::home_dir().display()));
        }
    }
    if server_url.is_some() {
        // `telepy ssh` 與裝好的 ~/.ssh/telepy.conf 怎麼連 Telepy，以及現在實際走哪個 port。
        // How `telepy ssh` and the installed ~/.ssh/telepy.conf reach Telepy, and which port is in use right now.
        let env_via = std::env::var("TELEPY_SSH_VIA").ok().filter(|v| ["auto", "ssh", "web"].contains(&v.as_str()));
        let via = env_via.clone().unwrap_or_else(|| "auto".into());
        add(HERE, Good, "telepy ssh", format!("{}{}", way_in(&via), if env_via.is_some() { " (TELEPY_SSH_VIA)" } else { "" }));
        let conf = creds::home_dir().join(".ssh").join(sshcfg::INCLUDED_FILE);
        // telepy.conf（網頁或舊版裝的）與 telepy.d 裡 `config install` 寫的檔。/ telepy.conf (the web's or an older
        // install) and the files `config install` writes in telepy.d.
        // telepy.conf 只在 ~/.ssh/config 真的引它進來時才算。/ telepy.conf counts only when ~/.ssh/config really includes it.
        let home = creds::home_dir();
        let reads_conf = managed::reads_telepy_conf(&std::fs::read_to_string(home.join(".ssh").join("config")).unwrap_or_default(), &home.display().to_string());
        let mut sources: Vec<(PathBuf, String)> = if reads_conf { vec![(conf.clone(), std::fs::read_to_string(&conf).unwrap_or_default())] } else { Vec::new() };
        sources.extend(config_cmd::installed_files().unwrap_or_default().into_iter().map(|(p, t, _)| (p, t)));
        let ways: Vec<(PathBuf, sshcfg::ServerWay)> = sources.iter().flat_map(|(p, t)| sshcfg::server_ways(t).into_iter().map(move |w| (p.clone(), w))).collect();
        for (path, w) in &ways {
            let (mark, detail) = match w.via {
                "older" => (Warn, "its web port, then its SSH port (an older install: run `telepy config install` again)".to_string()),
                v => (Good, way_in(v).to_string()),
            };
            let whose = if ways.len() > 1 { format!("{}: ", w.alias) } else { String::new() };
            add(HERE, mark, "ssh config", format!("{whose}{detail} ({})", tilde(path)));
        }
        let installed: Vec<sshcfg::ServerWay> = ways.into_iter().map(|(_, w)| w).collect();
        if let Some((mark, line)) = hosts_line.take() {
            add(HERE, mark, "ssh hosts", line);
        }
        // 「現在」：auto 的連線改走網頁 port 時記 30 分鐘；沒記就是 SSH 的 port。/ "Right now": auto remembers the web port for 30 minutes.
        let mut routes: Vec<(String, String)> = Vec::new();
        let generated = std::fs::read_dir(ssh_dir()).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "conf")).filter_map(|e| std::fs::read_to_string(e.path()).ok());
        for w in installed.iter().cloned().chain(generated.flat_map(|t| sshcfg::server_ways(&t))) {
            if let (true, Some(tcp), Some(url)) = (matches!(w.via, "auto" | "older"), w.tcp, w.url) {
                if !routes.contains(&(tcp.clone(), url.clone())) {
                    routes.push((tcp, url));
                }
            }
        }
        for (tcp, url) in &routes {
            add(HERE, Good, "right now", right_now(tcp, url, now()));
        }
    }
    // `telepy vpn` 怎麼拿管理員權限，以及（有裝的話）VPN 服務的狀況。只在選過或裝過時列出。
    // How `telepy vpn` gets admin rights and, when installed, how the VPN service is. Listed only once chosen or installed.
    const VPN: &str = "VPN";
    let service = admin::service_state();
    if prefs::vpn_admin().is_some() || service.is_some() {
        add(VPN, Good, "vpn admin rights", format!("{} (telepy config vpn-admin)", admin::way()));
    }
    match service {
        Some((true, state)) => add(VPN, Good, "vpn service", state),
        Some((false, state)) => add(VPN, Warn, "vpn service", state),
        None => {}
    }
    if let Some(scopes) = checks.iter_mut().find(|c| c.what == "scopes") {
        scopes.notes = scope_notes;
    }
    let bad = checks.iter().filter(|c| c.mark == Bad).count();
    if as_json {
        print_json(&doctor_json(&checks))?;
        return Ok(if bad > 0 { 1 } else { 0 });
    }
    let colour = color::enabled(color::Stream::Out);
    if ui::human() {
        ui::print(&doctor_groups(&checks));
    } else {
        out!("{}", doctor_plain(&checks, colour));
    }
    if bad == 0 {
        // 全部通過、而且是終端機：Tapi 開心一下。/ All good in a terminal: a happy Tapi.
        if let Some(paint) = tapi::paint_for(color::Stream::Out) {
            outln!();
            let clip = mascot::clip_color(mascot::clip_name(&tapi_color, mascot::unix_day()));
            for line in tapi::beside(&mascot::render_with(mascot::HAPPY, paint, clip), &["Everything looks good."], tapi::columns(tapi::Out::Stdout)) {
                outln!("{line}");
            }
        }
    } else if ui::human() {
        outln!("\n{}", color::out(color::BAD, &format!("{} to fix (marked ✗).", ui::count(bad, noun::THING))));
    }
    Ok(if bad > 0 { 1 } else { 0 })
}
