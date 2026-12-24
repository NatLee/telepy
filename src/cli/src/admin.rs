//! 沒有管理員權限的 `telepy vpn` 怎麼拿到權限：每次問（sudo / Windows 的提示）、macOS 的 Touch ID、或裝好的服務；
//! 第一次問要哪一種，以及服務的安裝 / 移除 / 換版。
//! How an unprivileged `telepy vpn` gets its rights: asked each time (sudo / Windows' prompt), Touch ID on macOS, or the
//! installed service; the first-run question, and the service's install / removal / update.

use super::*;
use crate::prefs::VpnAdmin;

/// 提升權限跑這個 telepy 的一個指令；回它的結束碼（Windows 不等的話是 0 = 已經啟動）。`vpn_link::DECLINED` = 沒跑起來。
/// Run one command of this telepy with admin rights; returns its exit code (on Windows without `wait`, 0 = started).
/// `vpn_link::DECLINED` = it was not started.
fn elevated(args: &[String], wait: bool) -> Result<i32> {
    let exe = std::env::current_exe().context(ts!("where is telepy?"))?;
    #[cfg(windows)]
    {
        let cmd = vpn::powershell(&vpn_link::elevate_script(&exe.display().to_string(), args, wait));
        let (program, rest) = cmd.split_first().context(ts!("there is no command to ask Windows for permission with"))?;
        let status = Command::new(program).args(rest).stdin(std::process::Stdio::null()).status().context(ts!("cannot run PowerShell to ask Windows for permission"))?;
        Ok(status.code().unwrap_or(1))
    }
    #[cfg(unix)]
    {
        let _ = wait;
        let status = Command::new("sudo").arg("--").arg(exe).args(args).status().context(ts!("cannot run sudo"))?;
        Ok(status.code().unwrap_or(1))
    }
}

/// 提升權限被拒時說的話。/ What is said when the rights were refused.
fn declined() -> &'static str {
    if cfg!(windows) {
        ts!("Windows did not start it: the prompt was declined, or this account may not approve it. Nothing was changed.")
    } else {
        ts!("sudo did not let it run. Nothing was changed.")
    }
}

/// 這個系統上「每次問」是什麼。/ What "asked each time" is on this system.
fn asked() -> &'static str {
    if cfg!(windows) {
        ts!("Windows' prompt each time")
    } else {
        ts!("sudo (your password each time)")
    }
}

/// 這次用哪一種（第一次問）；選了服務但它不能用，這次改用每次問的那種。
/// Which way this time (asked the first time); when the service was chosen but can't be used, the asked-each-time way.
pub fn far_half() -> Result<Far> {
    let how = match prefs::vpn_admin() {
        Some(how) => how,
        None => first_choice()?,
    };
    if how == VpnAdmin::Service {
        match service_ready() {
            Ok(stream) => return Ok(Far::Service(stream)),
            Err(e) => {
                ui::flag(ui::Mark::Warn, &tr!("The Telepy VPN service can't be used right now ({e:#}), so this run asks for rights the usual way."));
                ui::tell(color::DIM, ts!("  Put the service back with: telepy vpn-service install"));
            }
        }
    }
    #[cfg(windows)]
    {
        Ok(Far::Uac)
    }
    #[cfg(unix)]
    {
        Ok(Far::Sudo)
    }
}

/// 接上服務；版本跟這個 telepy 不一樣就先讓它換成一樣的（只在發行版；換不成就照舊用，不擋 VPN）。
/// Connect to the service; when its version differs from this telepy's, bring it to the same one first (release
/// builds only; when that fails it is used as it is: the VPN is not held up).
fn service_ready() -> Result<std::net::TcpStream> {
    let (stream, version) = vpn_service::connect()?;
    if version == VERSION {
        return Ok(stream);
    }
    drop(stream);
    ui::tell(color::PLAIN, &tr!("The Telepy VPN service is telepy {version} and this is {VERSION}: bringing it to the same version…"));
    match sync_service(None) {
        Ok(()) => ui::flag(ui::Mark::Ok, &tr!("The Telepy VPN service is telepy {VERSION} now.")),
        Err(e) => ui::flag(ui::Mark::Warn, &tr!("It stays at {version} for now ({e:#}). To replace it by hand: telepy vpn-service install", e = lang::wire::said(&format!("{e:#}")))),
    }
    Ok(vpn_service::connect()?.0)
}

/// 讓服務換成跟這個 telepy 一樣的版本：`release` = 手上已經有的那份發行檔（`telepy update` 剛下載的）與它的版本，
/// 沒有就下載這個 telepy 自己那一版。服務驗過簽章、確認比較新才換，換完自己重啟；這裡等到它用新版回應。
/// Bring the service to this telepy's version: `release` = a release already at hand (what `telepy update` just
/// downloaded) and its version; without one this telepy's own release is downloaded. The service checks the
/// signature and that it is newer, swaps and restarts itself; this waits until it answers as the new version.
pub fn sync_service(release: Option<(&update::Release, &str)>) -> Result<()> {
    let fetched;
    let (release, version) = match release {
        Some(r) => r,
        None => {
            if !update::release_build() {
                bail!(ts!("this telepy is not a release build, so there is no signed release to hand over"));
            }
            let target = update::target().ok_or_else(|| anyhow!(ts!("there is no release for this platform")))?;
            fetched = update::fetch_release(&format!("v{VERSION}"), target)?;
            (&fetched, VERSION)
        }
    };
    let (mut stream, _) = vpn_service::connect()?;
    vpn_service::push_update(&mut stream, release)?;
    drop(stream);
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if vpn_service::connect().is_ok_and(|(_, v)| v == version) {
            return Ok(());
        }
    }
    bail!(ts!("it took the new version but has not come back yet"))
}

#[cfg(target_os = "macos")]
fn touch_id_available() -> bool {
    std::fs::read_to_string("/etc/pam.d/sudo").is_ok_and(|t| vpn::pam_reads_local(&t))
}

/// 這個帳號有登記指紋嗎（沒有感應器的 Mac，例如 Mac mini，就是沒有）。/ Whether this account has a fingerprint enrolled
/// (a Mac without a sensor, a Mac mini for one, has none).
#[cfg(target_os = "macos")]
fn fingerprint_enrolled() -> bool {
    Command::new("bioutil").arg("-c").stderr(std::process::Stdio::null()).output().is_ok_and(|o| vpn::enrolled_fingerprints(&String::from_utf8_lossy(&o.stdout)) > 0)
}

#[cfg(target_os = "macos")]
fn touch_id_on() -> bool {
    std::fs::read_to_string(vpn::PAM_SUDO_LOCAL).is_ok_and(|t| vpn::pam_tid_on(&t))
}

/// macOS：讓 sudo 接受 Touch ID（在 `/etc/pam.d/sudo_local` 加一行，做了記號）。已經開著就什麼都不做。
/// macOS: let sudo take Touch ID (one marked line in `/etc/pam.d/sudo_local`). Nothing is done when it is on already.
#[cfg(target_os = "macos")]
fn touch_id_enable() -> Result<()> {
    if !touch_id_available() {
        bail!(ts!("this macOS has no /etc/pam.d/sudo_local (it came with macOS 14), so Touch ID for sudo can't be turned on from here"));
    }
    if touch_id_on() {
        return Ok(());
    }
    if !fingerprint_enrolled() {
        ui::flag(ui::Mark::Warn, ts!("No fingerprint is enrolled on this Mac, so sudo will still ask for your password until one is (System Settings → Touch ID & Password)."));
    }
    ui::tell(color::PLAIN, &tr!("Turning on Touch ID for sudo on this Mac (one line in {}): sudo asks for your password this once.", vpn::PAM_SUDO_LOCAL));
    let script = format!("printf '%s\\n' '{}' >> {}", vpn::pam_tid_line(), vpn::PAM_SUDO_LOCAL);
    let ok = Command::new("sudo").args(["--", "/bin/sh", "-c", &script]).status().context(ts!("cannot run sudo"))?.success();
    if !ok || !touch_id_on() {
        bail!(ts!("Touch ID for sudo was not turned on"));
    }
    Ok(())
}

/// macOS：把我們加的那一行拿掉（別人自己加的不動）。/ macOS: take our line out again (one someone added themselves is left alone).
#[cfg(target_os = "macos")]
fn touch_id_disable() -> Result<()> {
    if !std::fs::read_to_string(vpn::PAM_SUDO_LOCAL).is_ok_and(|t| t.contains(vpn::PAM_MARK)) {
        return Ok(());
    }
    ui::tell(color::PLAIN, &tr!("Taking telepy's Touch ID line out of {}: sudo may ask for your password.", vpn::PAM_SUDO_LOCAL));
    let ok = Command::new("sudo").args(["--", "/usr/bin/sed", "-i", "", &format!("/{}/d", vpn::PAM_MARK), vpn::PAM_SUDO_LOCAL]).status().context(ts!("cannot run sudo"))?.success();
    if !ok {
        bail!(tr!("the line is still in {}", vpn::PAM_SUDO_LOCAL));
    }
    Ok(())
}

/// 選擇題的一個選項。/ One option of the question.
struct Choice {
    how: VpnAdmin,
    name: &'static str,
    /// 一行一句，不讓終端機自己折行。/ A sentence a line, so the terminal never wraps it.
    about: Vec<String>,
}

/// 這台電腦上有哪些選項，第一個是預設。Mac：有登記指紋才把 Touch ID 放第一個，否則不列（Mac mini 沒有感應器）。
/// The options on this computer, the default first. On a Mac Touch ID leads only when a fingerprint is enrolled, and
/// is not listed otherwise (a Mac mini has no sensor).
fn choices() -> Vec<Choice> {
    let service = Choice {
        how: VpnAdmin::Service,
        name: ts!("Service"),
        about: vec![
            ts!("The Telepy VPN service: asked once now, never again.").into(),
            ts!("It starts with the computer, only this account can use it, and it follows telepy update.").into(),
            ts!("Take it off any time: telepy vpn-service remove").into(),
        ],
    };
    #[cfg(windows)]
    let asked = Choice { how: VpnAdmin::Prompt, name: ts!("Prompt"), about: vec![ts!("Windows shows its \"allow this app\" prompt whenever a VPN starts.").into(), ts!("Nothing is installed.").into()] };
    #[cfg(unix)]
    let asked = Choice { how: VpnAdmin::Prompt, name: ts!("Password"), about: vec![ts!("sudo asks for your password whenever a VPN starts, as it does now.").into(), ts!("Nothing is installed or changed.").into()] };
    #[cfg(target_os = "macos")]
    if touch_id_available() && fingerprint_enrolled() {
        let state = if touch_id_on() { ts!("Touch ID is already on for sudo on this Mac.").to_string() } else { ts!("This turns on Touch ID for sudo on this whole Mac, not only for telepy (your password once, now).").to_string() };
        return vec![Choice { how: VpnAdmin::TouchId, name: ts!("Touch ID"), about: vec![ts!("sudo takes your fingerprint instead of your password.").into(), state] }, asked, service];
    }
    vec![asked, service]
}

/// 選擇題的文字：標題、對齊的選項、最後一行怎麼答。/ The question's text: a heading, aligned options, and how to answer.
fn question(choices: &[Choice]) -> String {
    let on = color::enabled(color::Stream::Err);
    // 名稱照格數對齊：中文一個字兩格。/ Names line up by cells: a Chinese character takes two.
    let width = choices.iter().map(|c| table::width(c.name)).max().unwrap_or(0);
    let mut out = String::from("\n");
    let needs = if cfg!(windows) { ts!("telepy vpn needs admin rights on this computer to add its network adapter and routes.") } else { ts!("telepy vpn needs admin rights on this computer to add its network device and routes.") };
    out += &color::paint(on, color::BOLD, needs);
    out += &format!("\n{}\n\n", ts!("How should it get them?"));
    for (i, c) in choices.iter().enumerate() {
        for (n, line) in c.about.iter().enumerate() {
            let head = if n == 0 { format!("  {}  {}", color::paint(on, color::CODE.bold(), &i.saturating_add(1).to_string()), color::paint(on, color::BOLD, &table::pad(c.name, width))) } else { format!("     {}", " ".repeat(width)) };
            out += &format!("{head}   {}\n", if n == 0 { line.clone() } else { color::paint(on, color::DIM, line) });
        }
        out += "\n";
    }
    let numbers = (1..=choices.len()).map(|n| n.to_string()).collect::<Vec<_>>();
    let pick = match numbers.split_last() {
        Some((last, rest)) if !rest.is_empty() => tr!("{} or {last}", rest.join(ts!(", "))),
        _ => "1".to_string(),
    };
    out += &format!("{}  {}\n> ", tr!("Choose {pick}, or press Enter for 1."), color::paint(on, color::DIM, ts!("Change it later: telepy config vpn-admin")));
    out
}

/// 第一次：問要哪一種，照做並記下來。沒有終端機、或答的不是選項 = 這次每次問的那種，下次再問。
/// The first run: ask which way, do it and remember it. No terminal, or an answer that is no option = the
/// asked-each-time way for this run, and the question comes again next time.
fn first_choice() -> Result<VpnAdmin> {
    let choices = choices();
    let Some(answer) = carrier::ask_terminal(&question(&choices)) else { return Ok(VpnAdmin::Prompt) };
    let picked = match answer.trim() {
        "" => choices.first(),
        n => n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| choices.get(i)),
    };
    let Some(how) = picked.map(|c| c.how) else {
        ui::tell(color::PLAIN, ts!("That is not one of the choices, so this run asks for rights the usual way; the question comes again next time."));
        return Ok(VpnAdmin::Prompt);
    };
    match set_way(how) {
        Ok(()) => Ok(how),
        Err(e) => {
            // 選的那種沒設成：說清楚，這次照舊問，下次再問一次。/ The chosen way could not be set up: say so, ask the usual way now, and ask again next time.
            ui::flag(ui::Mark::Warn, &format!("{e:#}\n  {}", ts!("This run asks for rights the usual way.")));
            Ok(VpnAdmin::Prompt)
        }
    }
}

/// 改用這一種（該裝的裝、該開的開），並記下來。/ Switch to this way (install or turn on what it needs) and remember it.
pub fn set_way(how: VpnAdmin) -> Result<()> {
    match how {
        VpnAdmin::Service => {
            install()?;
            // 之前替 sudo 開的 Touch ID 用不到了，收回去（收不回只提醒，服務已經裝好）。
            // Touch ID for sudo that we turned on is no longer needed: take it back (a failure is only a note; the service is in).
            #[cfg(target_os = "macos")]
            if let Err(e) = touch_id_disable() {
                ui::flag(ui::Mark::Warn, &format!("{e:#}"));
            }
            return Ok(());
        }
        VpnAdmin::TouchId => {
            #[cfg(target_os = "macos")]
            touch_id_enable()?;
            #[cfg(not(target_os = "macos"))]
            bail!(ts!("Touch ID is a Mac thing; here it is the password (sudo), Windows' prompt, or the service"));
        }
        VpnAdmin::Prompt => {
            // 我們替 sudo 開的 Touch ID（做了記號的那一行）收回去；別人自己開的不動。
            // Touch ID for sudo that we turned on (the marked line) is taken back; one someone turned on themselves stays.
            #[cfg(target_os = "macos")]
            touch_id_disable()?;
        }
    }
    prefs::set_vpn_admin(Some(how))
}

/// `telepy config vpn-admin [ask|touchid|password|service]`。
pub fn config(value: Option<&str>) -> Result<i32> {
    match value {
        None => return status(),
        Some("ask") => {
            prefs::set_vpn_admin(None)?;
            ui::tell_out(color::PLAIN, ts!("Forgotten: the next telepy vpn asks how it should get admin rights."));
        }
        Some(v) => {
            let how = VpnAdmin::parse(v).ok_or_else(|| anyhow!(tr!("'{v}' is not one of ask, touchid, password, service")))?;
            set_way(how)?;
            ui::tell_out(color::PLAIN, &tr!("telepy vpn gets admin rights through: {}.", describe(Some(how))));
            if how != VpnAdmin::Service && vpn_service::registered() {
                ui::tell_out(color::PLAIN, ts!("The Telepy VPN service is still installed (just not used). Take it off with: telepy vpn-service remove"));
            }
        }
    }
    Ok(0)
}

fn describe(how: Option<VpnAdmin>) -> &'static str {
    match how {
        Some(VpnAdmin::Service) => ts!("the Telepy VPN service"),
        Some(VpnAdmin::TouchId) => ts!("sudo with Touch ID"),
        Some(VpnAdmin::Prompt) => asked(),
        None => ts!("not chosen yet (telepy vpn asks the first time)"),
    }
}

/// `telepy vpn-service install`：問一次權限，裝好並等它回應，之後 `telepy vpn` 就用它。
/// `telepy vpn-service install`: rights asked once, installed and answering, and `telepy vpn` uses it from then on.
pub fn install() -> Result<()> {
    #[cfg(windows)]
    wintun::ensure()?;
    let dir = creds::config_dir();
    std::fs::create_dir_all(&dir)?;
    // 新金鑰先放旁邊：裝成功才換掉原本的，沒裝成不會弄壞已經裝好的服務。
    // The new key goes beside the old one first: it replaces it only after a successful install, so a failed or
    // declined install never breaks a service that was working.
    let (fresh, report) = (dir.join("vpn-service.new.json"), dir.join("vpn-service-report.txt"));
    write_private(&fresh, &serde_json::to_vec(&vpn_service::Key::new())?)?;
    let _ = std::fs::remove_file(&report);
    ui::tell(color::PLAIN, if cfg!(windows) { ts!("Installing the Telepy VPN service: Windows will ask once whether telepy may make changes.") } else { ts!("Installing the Telepy VPN service: sudo asks for your password this once.") });
    let code = elevated(&["_vpn-service".into(), "install".into(), "--key-file".into(), fresh.display().to_string(), "--report".into(), report.display().to_string()], true);
    let failed = match code {
        Ok(0) => None,
        Ok(vpn_link::DECLINED) => Some(declined().to_string()),
        // 報告是特權那一半寫的英文（`wire!`）。/ The report is the privileged half's English (`wire!`).
        Ok(_) => Some(std::fs::read_to_string(&report).map(|t| lang::wire::said(t.trim())).ok().filter(|t| !t.is_empty()).unwrap_or_else(|| declined().to_string())),
        Err(e) => Some(format!("{e:#}")),
    };
    let _ = std::fs::remove_file(&report);
    if let Some(why) = failed {
        let _ = std::fs::remove_file(&fresh);
        bail!(tr!("The Telepy VPN service was not installed. {why}"));
    }
    std::fs::rename(&fresh, vpn_service::user_key_path()).context(ts!("keeping this account's key for the service"))?;
    let mut last = vpn_service::connect();
    for _ in 0..50 {
        if last.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        last = vpn_service::connect();
    }
    last.map_err(|e| anyhow!(tr!("The Telepy VPN service was installed but is not answering ({e:#}). Look at it with: telepy vpn-service status")))?;
    prefs::set_vpn_admin(Some(VpnAdmin::Service))?;
    ui::flag(ui::Mark::Ok, ts!("The Telepy VPN service is installed; telepy vpn uses it from now on."));
    ui::tell(color::DIM, ts!("  Take it off again with: telepy vpn-service remove"));
    Ok(())
}

/// 只有這個帳號讀得到的檔（Windows 的設定目錄本來就是）。/ A file only this account can read (the Windows config directory already is).
fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(path).and_then(|mut f| f.write_all(bytes)).with_context(|| tr!("writing {}", path.display()))
}

/// `telepy vpn-service remove`：問一次權限，停掉並刪除服務與它的檔案；之後 `telepy vpn` 每次問。
/// `telepy vpn-service remove`: rights asked once, the service and its files are gone; `telepy vpn` then asks each time.
pub fn remove() -> Result<()> {
    if !vpn_service::registered() && !vpn_service::user_key_path().exists() {
        ui::tell(color::PLAIN, ts!("The Telepy VPN service is not installed."));
        return Ok(());
    }
    let report = creds::config_dir().join("vpn-service-report.txt");
    let _ = std::fs::remove_file(&report);
    ui::tell(color::PLAIN, if cfg!(windows) { ts!("Removing the Telepy VPN service: Windows will ask once whether telepy may make changes.") } else { ts!("Removing the Telepy VPN service: sudo may ask for your password.") });
    let code = elevated(&["_vpn-service".into(), "remove".into(), "--report".into(), report.display().to_string()], true)?;
    let why = std::fs::read_to_string(&report).map(|t| lang::wire::said(t.trim())).unwrap_or_default();
    let _ = std::fs::remove_file(&report);
    match code {
        0 => {}
        _ if why.is_empty() => bail!(tr!("The Telepy VPN service is still installed. {}", declined())),
        _ => bail!(tr!("The Telepy VPN service was not removed cleanly: {why}")),
    }
    let _ = std::fs::remove_file(vpn_service::user_key_path());
    if prefs::vpn_admin() == Some(VpnAdmin::Service) {
        prefs::set_vpn_admin(Some(VpnAdmin::Prompt))?;
    }
    ui::flag(ui::Mark::Ok, ts!("The Telepy VPN service is removed: the service, its folder and this account's key."));
    ui::tell(color::DIM, &tr!("  From now on telepy vpn asks for rights each time: {}.", asked()));
    Ok(())
}

/// 服務現在怎樣：(好不好, 一句話)。好不好：true = 在回應而且版本一樣；false = 該注意。沒裝 = None。
/// How the service is: (fine or not, one sentence). Fine = answering with the same version; not fine = worth a look.
/// Not installed = None.
pub fn service_state() -> Option<(bool, String)> {
    let registered = vpn_service::registered();
    match vpn_service::connect() {
        Ok((_, version)) if version == VERSION => Some((true, tr!("answering, telepy {version} like this one"))),
        Ok((_, version)) => Some((false, tr!("answering, but it is telepy {version} and this is {VERSION}; the next telepy vpn brings it to the same version (or: telepy vpn-service install)"))),
        Err(e) if registered || vpn_service::user_key_path().exists() => Some((false, tr!("installed, but this account can't use it: {e:#}. Put it back with: telepy vpn-service install"))),
        Err(_) => None,
    }
}

/// 現在用哪一種。/ Which way is in use.
pub fn way() -> &'static str {
    describe(prefs::vpn_admin())
}

pub fn status() -> Result<i32> {
    if ui::human() {
        let mut g = ui::Group::new("telepy vpn");
        g.marked(if prefs::vpn_admin().is_some() { ui::Mark::Ok } else { ui::Mark::Off }, ts!("admin rights"), way());
        let service = ts!("VPN service");
        match service_state() {
            Some((true, state)) => g.marked(ui::Mark::Ok, service, state),
            Some((false, state)) => g.marked(ui::Mark::Warn, service, state),
            None => g.marked(ui::Mark::Off, service, ts!("not installed")).hint(ts!("telepy vpn-service install adds it")),
        };
        #[cfg(target_os = "macos")]
        let touch = ts!("Touch ID for sudo");
        #[cfg(target_os = "macos")]
        match (touch_id_on(), touch_id_available(), fingerprint_enrolled()) {
            (true, _, _) => g.marked(ui::Mark::Ok, touch, ts!("on")),
            (false, true, true) => g.marked(ui::Mark::Off, touch, ts!("off")).hint(ts!("telepy config vpn-admin touchid turns it on")),
            (false, true, false) => g.marked(ui::Mark::Off, touch, ts!("off, and no fingerprint is enrolled on this Mac")),
            (false, false, _) => g.marked(ui::Mark::Off, touch, ts!("not available on this macOS")),
        };
        ui::print(&[g]);
        return Ok(0);
    }
    let (good, warn, dim) = (ui::Mark::Ok.paint(color::enabled(color::Stream::Out)), ui::Mark::Warn.paint(color::enabled(color::Stream::Out)), ui::Mark::Off.paint(color::enabled(color::Stream::Out)));
    let row = |label: &str, mark: &str, text: &str| outln!("{}  {mark} {text}", color::out(color::BOLD, &format!("{label:<17}")));
    row("VPN admin rights", if prefs::vpn_admin().is_some() { &good } else { &dim }, way());
    match service_state() {
        Some((true, state)) => row("VPN service", &good, &state),
        Some((false, state)) => row("VPN service", &warn, &state),
        None => row("VPN service", &dim, "not installed (telepy vpn-service install)"),
    }
    #[cfg(target_os = "macos")]
    match (touch_id_on(), touch_id_available(), fingerprint_enrolled()) {
        (true, _, _) => row("Touch ID for sudo", &good, "on"),
        (false, true, true) => row("Touch ID for sudo", &dim, "off (telepy config vpn-admin touchid turns it on)"),
        (false, true, false) => row("Touch ID for sudo", &dim, "off, and no fingerprint is enrolled on this Mac"),
        (false, false, _) => row("Touch ID for sudo", &dim, "not available on this macOS"),
    }
    Ok(0)
}

/// 收到 Ctrl-C 就記下「收工」（特權那一半不在這個主控台，收不到）。/ Note "stop" on Ctrl-C (the privileged half is not on this console and never sees it).
#[cfg(windows)]
fn stop_on_ctrl_c() {
    std::thread::spawn(|| {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        rt.block_on(async {
            let Ok(mut keys) = tokio::signal::windows::ctrl_c() else { return };
            // 一直聽著：沒有人聽的時候再按一次，Windows 就直接把程式結束。/ Listened to for good: a press nobody listens for ends the program on Windows.
            while keys.recv().await.is_some() {
                vpn_stop_now();
            }
        });
    });
}

/// Windows 的提示：這裡在 127.0.0.1 上等，提升權限後的 `telepy _vpn --control …` 連回來。
/// Windows' prompt: wait on 127.0.0.1 for the elevated `telepy _vpn --control …` to connect back.
#[cfg(windows)]
pub fn through_prompt(helper: &vpn::Helper) -> Result<i32> {
    use rand::RngCore;
    use std::io::Read;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let mut token = [0u8; vpn_link::KEY_LEN];
    rand::thread_rng().fill_bytes(&mut token);
    let dir = creds::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("vpn-control-{}.token", std::process::id()));
    std::fs::write(&path, token).context(ts!("writing the token for the privileged half"))?;
    let mut argv = vpn::helper_argv(helper);
    argv.extend(["--control".to_string(), addr.to_string(), "--control-token".to_string(), path.display().to_string()]);
    stop_on_ctrl_c();
    ui::tell(color::PLAIN, ts!("Windows will ask whether telepy may make changes: that is the network adapter and routes for this VPN. (No prompt each time: telepy vpn-service install)"));
    let started = elevated(&argv, false);
    let stream = match started {
        Ok(vpn_link::DECLINED) => Err(anyhow!(declined())),
        Err(e) => Err(e),
        Ok(_) => (|| {
            listener.set_nonblocking(true)?;
            let begun = std::time::Instant::now();
            loop {
                if let Ok((mut conn, _)) = listener.accept() {
                    conn.set_nonblocking(false)?;
                    conn.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
                    let mut got = [0u8; vpn_link::KEY_LEN];
                    if conn.read_exact(&mut got).is_ok() && got == token {
                        conn.set_read_timeout(None)?;
                        return Ok(Some(conn));
                    }
                    continue;
                }
                // 還沒接上就按了 Ctrl-C：什麼都還沒動，照樣是收工，不是錯誤。/ Ctrl-C before the two halves met: nothing was touched, and it is a stop, not an error.
                if vpn_stopping() {
                    return Ok(None);
                }
                if begun.elapsed() > std::time::Duration::from_secs(60) {
                    bail!(ts!("the privileged half of telepy vpn did not come up within a minute"));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        })(),
    };
    let _ = std::fs::remove_file(&path);
    let Some(stream) = stream? else {
        eoutln!("{}", vpn_line(vpn::DOWN));
        return Ok(0);
    };
    Ok(vpn_link::drive(stream, vpn_stopping))
}

/// 服務：把這次的參數交給它（carrier 的通行碼直接給，服務不替人讀檔）。
/// The service: hand it this run's arguments (the carrier token itself, since the service reads no file for a caller).
pub fn through_service(mut stream: std::net::TcpStream, helper: &vpn::Helper) -> Result<i32> {
    let mut inline = helper.clone();
    let agent = inline.agent.take();
    let mut argv = vpn::helper_argv(&inline);
    if let Some((port, token_file)) = agent {
        let token = std::fs::read(&token_file).context(ts!("reading the carrier bridge's token"))?;
        argv.extend(["--agent".to_string(), format!("127.0.0.1:{port}"), "--agent-token-hex".to_string(), vpn_service::hex(&token)]);
    }
    vpn_service::request(&mut stream, &argv)?;
    #[cfg(windows)]
    stop_on_ctrl_c();
    Ok(vpn_link::drive(stream, vpn_stopping))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_lines_up_and_offers_what_this_computer_has() {
        let choices = choices();
        let text = question(&choices);
        outln!("{text}");
        // 預設是第一個；服務永遠是最後一個。/ The default leads; the service is always last.
        assert_eq!(choices.last().unwrap().how, VpnAdmin::Service);
        assert!(choices.len() >= 2 && text.contains("press Enter for 1"));
        // 沒登記指紋的 Mac（Mac mini）不列 Touch ID，預設是密碼。/ A Mac with no fingerprint enrolled (a Mac mini) lists no Touch ID and defaults to the password.
        #[cfg(target_os = "macos")]
        if !fingerprint_enrolled() {
            assert_eq!(choices[0].how, VpnAdmin::Prompt);
            assert!(!text.contains("Touch ID"));
        }
        // 說明都從同一欄開始，而且沒有一行超過 110 欄（不靠終端機折行）。/ Every description starts in the same column and no line passes 110 columns (no reliance on the terminal wrapping).
        let starts: std::collections::HashSet<usize> = choices.iter().flat_map(|c| c.about.iter()).map(|about| text.lines().find_map(|l| l.find(about.as_str())).expect("every description is in the question")).collect();
        assert_eq!(starts.len(), 1, "{starts:?}");
        assert!(text.lines().all(|l| l.chars().count() <= 110), "a line is too long");
    }
}
