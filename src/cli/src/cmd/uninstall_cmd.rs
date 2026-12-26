//! `telepy uninstall`：找出 telepy 在這台電腦留下的東西、列出來、問過再移除（純函式在 `uninstall.rs`）。
//! `telepy uninstall`: find what telepy left on this computer, list it, and remove it once asked (the pure
//! functions are in `uninstall.rs`).

use super::*;

// ---------------------------------------------------------------- uninstall

/// ssh 設定的兩種收法。/ The two ways the ssh config can go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SshWay {
    /// 留著，但不再需要 telepy。/ Kept, no longer needing telepy.
    Keep,
    /// Telepy 的主機整個拿掉。/ Telepy's hosts removed.
    Remove,
}

/// 這台電腦上 telepy 的東西（`telepy uninstall` 要列出來的）。/ What telepy has on this computer.
struct Footprint {
    ssh_home: PathBuf,
    config: String,
    conf: String,
    conf_exists: bool,
    known_hosts: bool,
    /// 這台電腦上還在用那份 known_hosts 的通道（它們的檔）；有就不刪。/ The tunnels on this computer that still read that known_hosts (their files); with any, it stays.
    known_hosts_users: Vec<PathBuf>,
    carrier: Vec<String>,
    devices: Vec<String>,
    signed_in: Option<(String, bool)>,
    config_dir: Option<PathBuf>,
    ssh_dir: Option<PathBuf>,
    service: bool,
    rc: Vec<(PathBuf, Vec<(usize, String)>)>,
    exe: PathBuf,
    managed: Option<&'static str>,
    /// `config install` 寫的檔（`~/.ssh/telepy.d/*.conf`）與它們有沒有被手改過。/ The files `config install` wrote,
    /// and whether each is untouched.
    files: Vec<(PathBuf, String, bool)>,
    /// 舊版寫在另一個 HOME 底下的檔（Windows，[`creds::old_home`]）：列出來，不刪。/ Files an older version wrote under
    /// another HOME (Windows): listed, not deleted.
    old_home_files: Vec<String>,
}

fn completion_known() -> Vec<&'static str> {
    complete::SETUP.iter().map(|s| s.line).collect()
}

/// shell 的設定檔（有補全那一行的才算）。/ Shell startup files holding the completion line.
fn rc_files(home: &std::path::Path) -> Vec<(PathBuf, Vec<(usize, String)>)> {
    let mut files: Vec<PathBuf> = [".zshrc", ".bashrc", ".bash_profile", ".profile", ".config/fish/config.fish", ".config/elvish/rc.elv", ".config/powershell/Microsoft.PowerShell_profile.ps1"].iter().map(|f| home.join(f)).collect();
    if cfg!(windows) {
        for d in ["Documents/PowerShell", "Documents/WindowsPowerShell"] {
            files.push(home.join(d).join("Microsoft.PowerShell_profile.ps1"));
        }
    }
    let known = completion_known();
    files
        .into_iter()
        .filter_map(|f| {
            let lines = uninstall::completion_lines(&std::fs::read_to_string(&f).ok()?, &known);
            (!lines.is_empty()).then_some((f, lines))
        })
        .collect()
}

/// 通道的啟動腳本與服務檔都只有幾 KB；再大的不是。/ A tunnel's launcher or service file is a few KB; anything larger is not one.
const TUNNEL_FILE_MAX: u64 = 1 << 20;

/// 這台電腦上還在用共用那份 known_hosts 的通道：`~/.ssh` 裡的啟動腳本，以及使用者與系統的服務檔
/// （[`uninstall::may_run_a_tunnel`]、[`uninstall::reads_known_hosts`]）。讀不到的就當沒有。
/// The tunnels on this computer that still use the shared known_hosts: the launchers in `~/.ssh`, and the user's and the
/// system's service files ([`uninstall::may_run_a_tunnel`], [`uninstall::reads_known_hosts`]). What cannot be read
/// counts as none.
fn known_hosts_users(home: &std::path::Path) -> Vec<PathBuf> {
    let mut dirs: Vec<(PathBuf, bool)> = [(".ssh", true), (".config/systemd/user", false), ("Library/LaunchAgents", false)].iter().map(|(d, ssh)| (home.join(d), *ssh)).collect();
    // 測試時不看真的系統。/ Tests never look at the real system.
    if cfg!(unix) && std::env::var_os("TELEPY_UNINSTALL_SKIP_SERVICE").is_none() {
        dirs.extend(["/etc/systemd/system", "/Library/LaunchDaemons", "/etc/init.d"].map(|d| (PathBuf::from(d), false)));
    }
    let files = dirs.iter().filter_map(|(d, ssh)| Some((std::fs::read_dir(d).ok()?, *ssh))).flat_map(|(d, ssh)| d.flatten().map(move |e| (e.path(), ssh)));
    let mut found: Vec<PathBuf> = files
        .filter(|(p, ssh)| p.file_name().is_some_and(|n| uninstall::may_run_a_tunnel(&n.to_string_lossy(), *ssh)))
        .map(|(p, _)| p)
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= TUNNEL_FILE_MAX))
        .filter(|p| std::fs::read(p).is_ok_and(|text| uninstall::reads_known_hosts(&String::from_utf8_lossy(&text))))
        .collect();
    found.sort();
    found
}

fn footprint() -> Result<Footprint> {
    let home = creds::home_dir();
    let ssh_home = home.join(".ssh");
    let config = std::fs::read_to_string(ssh_home.join("config")).unwrap_or_default();
    let conf_path = ssh_home.join(sshcfg::INCLUDED_FILE);
    let conf = std::fs::read_to_string(&conf_path).unwrap_or_default();
    let (mut carrier, mut devices) = uninstall::hosts(&conf);
    let (c2, d2) = uninstall::hosts(&config);
    carrier.extend(c2);
    devices.extend(d2);
    // 列不出 telepy.d 就停：不知道哪些主機還要經 telepy，不能把 telepy 拿掉。/ An unlistable telepy.d stops this:
    // without knowing which hosts still go through telepy, telepy can't be removed.
    let files = config_cmd::installed_files()?;
    for (_, text, _) in &files {
        let (c, d) = uninstall::hosts(text);
        carrier.extend(c);
        devices.extend(d);
    }
    let signed_in = creds::load_profile().map(|p| (p.server.clone(), p.kind == Kind::Oauth));
    let config_dir = Some(creds::config_dir()).filter(|d| d.exists());
    let ssh_dir = Some(ssh_dir()).filter(|d| d.exists());
    // 測試時不碰真的系統服務。/ Tests never touch the real system service.
    let service = std::env::var_os("TELEPY_UNINSTALL_SKIP_SERVICE").is_none() && (vpn_service::registered() || vpn_service::user_key_path().exists());
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).context(ts!("find this telepy"))?;
    Ok(Footprint {
        known_hosts: ssh_home.join(uninstall::KNOWN_HOSTS).exists(),
        known_hosts_users: known_hosts_users(&home),
        conf_exists: conf_path.exists(),
        ssh_home,
        config,
        conf,
        carrier,
        devices,
        signed_in,
        config_dir,
        ssh_dir,
        service,
        rc: rc_files(&home),
        managed: update::managed_by(&exe),
        exe,
        files,
        old_home_files: creds::old_home().map(|h| creds::old_home_files(&h)).unwrap_or_default(),
    })
}

/// 主機一台一列，最多這麼多列。/ Hosts get a row each, up to this many.
const HOST_ROWS: usize = 40;

/// 動手之前給人看的列表。/ The list shown before anything is done.
fn uninstall_plan(f: &Footprint, way: SshWay) -> Vec<ui::Group> {
    use ui::Mark::{Off, Ok as Stay, Warn};
    let mut ssh = ui::Group::new(ts!("SSH config"));
    if !f.old_home_files.is_empty() {
        ssh.marked(Warn, ts!("under HOME"), tr!("kept: {} (an older telepy's, in a folder Windows' ssh doesn't read; remove them by hand unless Git Bash's ssh uses them)", f.old_home_files.join(ts!("; "))));
    }
    let has_ssh = f.conf_exists || !f.files.is_empty() || !f.carrier.is_empty() || !f.devices.is_empty() || sshcfg::has_include(&f.config) || managed::has_dir_include(&f.config, &creds::home_dir().display().to_string());
    if has_ssh {
        match way {
            // 一台一列（太多才收成一列）：每台主機會怎樣都看得到。/ One row per host (folded only when there are many), so
            // what happens to each is visible.
            SshWay::Keep => {
                for a in &f.carrier {
                    ssh.marked(Warn, a, ts!("kept; reaches Telepy on its SSH port directly (the `telepy _carrier` hop goes)"));
                }
                if f.devices.len() <= HOST_ROWS {
                    for d in &f.devices {
                        ssh.marked(Stay, d, ts!("kept, works without the CLI"));
                    }
                } else {
                    ssh.marked(Stay, &ui::count(f.devices.len(), noun::HOST), tr!("kept, work without the CLI: {}", uninstall::name_list(&f.devices, HOST_ROWS)));
                }
            }
            SshWay::Remove => {
                let all: Vec<String> = f.carrier.iter().chain(&f.devices).cloned().collect();
                if all.len() <= HOST_ROWS {
                    for h in &all {
                        ssh.marked(Off, h, ts!("removed"));
                    }
                } else {
                    ssh.marked(Off, &ui::count(all.len(), noun::HOST), tr!("removed: {}", uninstall::name_list(&all, HOST_ROWS)));
                }
                if f.conf_exists {
                    ssh.marked(Off, "telepy.conf", tilde(&f.ssh_home.join(sshcfg::INCLUDED_FILE)));
                }
                for (path, _, _) in &f.files {
                    ssh.marked(Off, managed::DIR, tilde(path));
                }
                if sshcfg::has_include(&f.config) || f.config.contains("# >>> telepy ") {
                    ssh.marked(Off, "config", tr!("Telepy's Include and blocks leave {} (the rest stays; config.bak first)", tilde(&f.ssh_home.join("config"))));
                }
                if f.known_hosts {
                    let file = tilde(&f.ssh_home.join(uninstall::KNOWN_HOSTS));
                    match f.known_hosts_users.first() {
                        Some(by) => ssh.marked(Stay, ts!("host keys"), tr!("{file} is kept: a tunnel on this computer checks Telepy with it ({})", tilde(by))),
                        None => ssh.marked(Off, ts!("host keys"), file),
                    };
                }
            }
        }
    }
    let mut here = ui::Group::new(ts!("This computer"));
    if let Some((server, oauth)) = &f.signed_in {
        here.marked(Off, ts!("sign-in"), if *oauth { tr!("{server} (the CLI's grant is revoked on the server)") } else { tr!("{server} (the API token keeps working until you revoke it on the API page)") });
    }
    if let Some(d) = &f.config_dir {
        here.marked(Off, ts!("settings"), tilde(d));
    }
    if let Some(d) = &f.ssh_dir {
        here.marked(Off, ts!("working files"), tilde(d));
    }
    if f.service {
        here.marked(Off, ts!("VPN service"), ts!("the Telepy VPN service (needs admin rights)"));
    }
    for (file, lines) in &f.rc {
        for (n, l) in lines {
            here.marked(Off, ts!("shell"), tr!("{} line {n}: {} (backed up first)", tilde(file), l.trim()));
        }
    }
    match f.managed {
        Some(how) => here.marked(Warn, "telepy", tr!("{} stays: it was installed with {how}", tilde(&f.exe))),
        None => {
            let admin = f.exe.parent().is_some_and(|d| !dir_writable(d));
            here.marked(Off, "telepy", if admin { tr!("{} (needs admin rights)", tilde(&f.exe)) } else { tilde(&f.exe) })
        }
    };
    vec![ssh, here]
}

fn dir_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(format!(".telepy-write-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// 把終端機上已經按了、還沒人讀的鍵丟掉（stdin 是終端機時才叫）。/ Throw away the keys pressed on the terminal and not read yet (called only when stdin is one).
pub(crate) fn forget_typed() {
    #[cfg(unix)]
    // SAFETY: a plain call on this process's own stdin.
    unsafe {
        libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
    }
    #[cfg(windows)]
    // SAFETY: plain calls on this process's own standard input handle.
    unsafe {
        use windows_sys::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
        FlushConsoleInputBuffer(GetStdHandle(STD_INPUT_HANDLE));
    }
}

/// 在終端機上問一個問題，回答案（去掉空白、小寫）。沒有終端機 = None。/ Ask on the terminal; None without one.
pub(crate) fn ask(question: &str) -> Option<String> {
    ask_as_typed(question).map(|answer| answer.to_ascii_lowercase())
}

/// 同上，答案照打的大小寫（只去掉前後空白）：要拿來用的字，不是 y / n。/ The same, with the answer as it was typed
/// (only trimmed): for text that is used, not a y / n.
pub(crate) fn ask_as_typed(question: &str) -> Option<String> {
    asked(question, false)
}

/// 同上，但問題出現之前按的鍵一律不算：再問一次的時候用（上一個回答不對），多按的那一下 Enter 不能替人選預設值。
/// The same, but no key pressed before the question appeared counts: for asking again (the last answer was no good),
/// where one more Enter must not pick the default for the person.
pub(crate) fn ask_afresh(question: &str) -> Option<String> {
    asked(question, true)
}

fn asked(question: &str, afresh: bool) -> Option<String> {
    use std::io::{BufRead, Write};
    // 只在真的有人看得到、也能回答的時候問：stdin 與 stderr 都是終端機。/ Ask only when someone can see and answer:
    // both stdin and stderr are terminals.
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return None;
    }
    // 前面出現過選單（從指令清單選進來的 `join`），或這是再問一次：問題出現之前按的鍵不算回答，連按兩下 Enter 的第二下
    // 不能替人答「好」。先丟掉再印問題：反過來的話，一看到問題就回答的人（或腳本）的答案也會被丟掉，然後就一直等下去。
    // 直接打的指令第一次問時照舊：先打好的答案（`script`、expect 寫的腳本）還是算數。
    // After a menu (a `join` picked from the command list), or when asking again: keys pressed before the question was
    // there are no answer to it, so the second Enter of a double one doesn't say "yes" for the person. Thrown away
    // before the question is printed: the other way round, the answer of whoever (a person or a script) replies the
    // moment the question shows would be thrown away too, and the wait would never end. A command that was typed is as
    // before the first time it asks: an answer typed ahead (`script`, an expect script) still counts.
    if afresh || crate::pick::came_up() {
        forget_typed();
    }
    // 問題沒印出去（stderr 被關掉了）：沒人看到的問題，它的回答不算數。/ The question never got out (stderr was
    // closed): an answer to a question nobody saw doesn't count.
    let mut err = std::io::stderr();
    if err.write_all(question.as_bytes()).and_then(|_| err.flush()).is_err() {
        return None;
    }
    let mut line = String::new();
    // 輸入結束（Ctrl-D）不是「按了 Enter」：當成沒有回答；接著印的從新的一行開始。/ The end of input (Ctrl-D) is not "pressed Enter": no answer, and what is printed next starts on a line of its own.
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => {
            eoutln!();
            None
        }
        Ok(_) => Some(line.trim().to_string()),
    }
}

pub(crate) fn uninstall_cmd(a: UninstallArgs) -> Result<i32> {
    let f = footprint()?;
    let has_ssh = f.conf_exists || !f.files.is_empty() || !f.carrier.is_empty() || !f.devices.is_empty() || sshcfg::has_include(&f.config) || managed::has_dir_include(&f.config, &creds::home_dir().display().to_string());
    let mut way = if a.purge { SshWay::Remove } else { SshWay::Keep };
    // 裝置上那支腳本的 `uninstall` 移除的是通道，這裡移除的是 CLI：先講清楚是哪一個（使用者 2026-12-24 說會誤會）。
    // The `uninstall` of the script on a device removes a tunnel, this one the CLI: which of the two is said first (the owner, 2026-12-24: it reads as the tunnel).
    ui::tell(color::PLAIN, ts!("This removes the telepy CLI from this computer. Your tunnels stay, and one that runs here keeps running; `telepy rm <tunnel>` is what deletes a tunnel."));
    eoutln!();
    ui::eprint(&uninstall_plan(&f, way));
    if a.dry_run {
        eoutln!();
        ui::tell(color::PLAIN, if has_ssh && !a.purge { ts!("Nothing was changed (--dry-run). With --purge Telepy's hosts would leave your ssh config instead.") } else { ts!("Nothing was changed (--dry-run).") });
        return Ok(0);
    }
    if !a.yes {
        if has_ssh && !a.purge {
            match ask(ts!("\nSSH config: [k] keep it working without the CLI  [r] remove Telepy's hosts  (k): ")).as_deref() {
                None => bail!(ts!("No terminal to ask in: run `telepy uninstall --yes` (keeps the ssh config working without the CLI) or add --purge.")),
                Some("r") => {
                    way = SshWay::Remove;
                    eoutln!();
                    ui::eprint(&uninstall_plan(&f, way));
                }
                _ => {}
            }
        }
        match ask(ts!("\nRemove the telepy CLI and what is marked - above? Your tunnels stay. [y/N] ")).as_deref() {
            None => bail!(ts!("No terminal to ask in: run `telepy uninstall --yes` to go ahead.")),
            Some("y") | Some("yes") => {}
            _ => {
                eoutln!("{}", ts!("Nothing was changed."));
                return Ok(1);
            }
        }
    }
    // 1. ssh 設定（先備份）。/ The ssh config (backed up first).
    if has_ssh {
        let cfg_path = f.ssh_home.join("config");
        let conf_path = f.ssh_home.join(sshcfg::INCLUDED_FILE);
        match way {
            SshWay::Keep => {
                if f.conf_exists {
                    let kept = uninstall::keep_without_telepy(&f.conf);
                    if kept != f.conf {
                        write_backup(&conf_path, &f.conf)?;
                        write_owner_only(&conf_path, &kept)?;
                    }
                }
                let kept = uninstall::keep_without_telepy(&f.config);
                if kept != f.config {
                    write_backup(&cfg_path, &f.config)?;
                    write_owner_only(&cfg_path, &kept)?;
                }
                // config install 寫的檔：拿掉 `telepy _carrier` 那一跳，摘要重算（之後 `config update` 還認得它）。
                // The files config install wrote: the `telepy _carrier` hop goes and the digest is recomputed (a later
                // `config update` still takes the file as its own).
                for (path, text, intact) in &f.files {
                    let kept = uninstall::keep_without_telepy(text);
                    if kept != *text {
                        // 手改過的檔不重算摘要：它要一直被認成「改過」，之後的 update 才不會蓋掉它。
                        // An edited file keeps its stale digest: it must still read as edited, so a later update won't overwrite it.
                        write_owner_only(path, &if *intact { managed::reseal(&kept) } else { kept })?;
                    }
                }
                ui::say(ui::Mark::Ok, &tr!("Your ssh config keeps {}, reaching Telepy on its SSH port now.", ui::count(f.devices.len(), noun::HOST)));
            }
            SshWay::Remove => {
                let rest = uninstall::remove_telepy_blocks(&f.config);
                if rest != f.config {
                    write_backup(&cfg_path, &f.config)?;
                    write_owner_only(&cfg_path, &rest)?;
                }
                let _ = std::fs::remove_file(conf_path);
                if f.known_hosts_users.is_empty() {
                    let _ = std::fs::remove_file(f.ssh_home.join(uninstall::KNOWN_HOSTS));
                }
                for (path, _, intact) in &f.files {
                    if *intact {
                        let _ = std::fs::remove_file(path);
                    } else {
                        // 手改過的留成 .bak（不再被 Include 讀到）。/ An edited one is kept as .bak (no longer read by the Include).
                        let _ = std::fs::rename(path, path.with_extension("conf.bak"));
                    }
                }
                // 空了才拿掉資料夾（別的東西留著）。/ The folder goes only when empty (anything else stays).
                let _ = std::fs::remove_dir(f.ssh_home.join(managed::DIR));
                ui::say(ui::Mark::Ok, ts!("Telepy's hosts left your ssh config (the old file is kept as config.bak)."));
            }
        }
    }
    // 2. 登出（伺服器連不上也照樣忘掉本機的）。/ Sign out (local state is forgotten even when the server can't be reached).
    if f.signed_in.is_some() {
        if let Err(e) = logout() {
            let why = format!("{e:#}");
            ui::say(ui::Mark::Warn, &tr!("Signing out: {why}"));
        }
    }
    // 3. VPN 服務（要管理員權限；不成就停在這裡，telepy 還在，之後可以再跑一次）。
    // The VPN service (admin rights; on failure stop here with telepy still in place, so this can run again).
    if f.service {
        admin::remove().context(ts!("the Telepy VPN service is still installed, so the telepy CLI stays too; run telepy uninstall again"))?;
    }
    // 4. shell 的補全那一行（先備份）。/ The completion line (backed up first).
    let known = completion_known();
    for (file, _) in &f.rc {
        let text = std::fs::read_to_string(file)?;
        backup_to(&PathBuf::from(format!("{}.telepy.bak", file.display())), &text)?;
        std::fs::write(file, uninstall::without_completion_lines(&text, &known))?;
        ui::say(ui::Mark::Ok, &tr!("Removed the completion line from {file} (the old file is {file}.telepy.bak).", file = tilde(file)));
    }
    // 5. 設定與工作檔；留著的連線先收掉，不然它們會留到時間到。/ Settings and working files; kept connections are ended first, or they would stay until their time is up.
    #[cfg(unix)]
    super::ssh_keep::stop_all();
    for d in [&f.ssh_dir, &f.config_dir].into_iter().flatten() {
        std::fs::remove_dir_all(d).with_context(|| tr!("remove {}", d.display()))?;
    }
    // 6. telepy 自己，最後。/ telepy itself, last.
    if let Some(how) = f.managed {
        ui::say(ui::Mark::Warn, &tr!("The telepy CLI itself stays: it was installed with {how}."));
        return Ok(0);
    }
    update::clean_leftovers(&f.exe);
    remove_self(&f.exe)?;
    ui::say_out(ui::Mark::Ok, &tr!("Removed the telepy CLI ({}). Your tunnels stay as they are.", tilde(&f.exe)));
    Ok(0)
}

/// 拿掉正在跑的這個 telepy。Unix 直接刪（資料夾寫不進去就用 sudo）；Windows 不能刪正在跑的檔：結束後由 cmd 刪，
/// 一起刪 wintun.dll，資料夾是安裝指令放的（`%LOCALAPPDATA%\telepy`）就連資料夾和使用者 PATH 那一項一起拿掉。
/// Remove the running telepy. Unix deletes it at once (with sudo when the folder isn't writable); Windows can't delete
/// a running file, so cmd deletes it after exit, with wintun.dll, and when the folder is the install command's
/// (`%LOCALAPPDATA%\telepy`) the folder and its user PATH entry go too.
fn remove_self(exe: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        if std::fs::remove_file(exe).is_ok() {
            return Ok(());
        }
        eoutln!("{}", tr!("{} is in a folder only an admin can change: sudo may ask for your password.", exe.display()));
        let ok = Command::new("sudo").arg("rm").arg("-f").arg(exe).status().map(|s| s.success()).unwrap_or(false);
        if !ok || exe.exists() {
            bail!(tr!("telepy is still at {exe}; remove it with: sudo rm {exe}", exe = exe.display()));
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let dir = exe.parent().unwrap_or(std::path::Path::new("."));
        // `canonicalize` 給的是 `\\?\C:\…`：比較與寫進 PATH 都用一般的寫法（不分大小寫）。/ `canonicalize` gives
        // `\\?\C:\…`: compare and edit PATH with the ordinary form (case-insensitively).
        let plain = |p: &std::path::Path| p.to_string_lossy().trim_start_matches(r"\\?\").trim_end_matches('\\').to_ascii_lowercase();
        let ours = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("telepy")).is_some_and(|d| plain(&d) == plain(dir));
        let dir_plain = dir.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let mut script = format!("ping -n 3 127.0.0.1 >nul & del /f /q \"{}\"", exe.display());
        // wintun.dll 只刪 Telepy 附的那份：旁邊放的是別的程式的就留著。/ Only the wintun.dll Telepy ships is deleted: one
        // another program put there stays.
        if wintun::ours_beside(exe, ours) {
            script.push_str(&format!(" & del /f /q \"{}\" \"{}\"", dir.join(wintun::DLL).display(), dir.join(wintun::MARKER).display()));
        }
        // 網頁的 SSH 設定也把 telepy-carrier.exe 放在這裡（手動貼上的區塊靠 PATH 找它）：它還在就留著資料夾和 PATH。
        // The web's SSH config keeps telepy-carrier.exe here too (hand-pasted blocks find it through PATH): while it is
        // there, the folder and the PATH entry stay.
        if ours && !dir.join("telepy-carrier.exe").exists() {
            script.push_str(&format!(" & rmdir \"{}\"", dir.display()));
            // PATH 照登錄原樣改（REG_EXPAND_SZ，別人的 %VAR% 不展開），再讓 Windows 廣播「環境變了」。/ PATH changed raw in
            // the registry (REG_EXPAND_SZ, others' %VAR% kept), then Windows is made to announce the change.
            let ps = format!(
                "$ErrorActionPreference = 'Stop'; $d = '{}'; $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $raw = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); \
                 $k.SetValue('Path', ((@($raw -split ';') | Where-Object {{ $_ -and [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\\') -ne $d.TrimEnd('\\') }}) -join ';'), 'ExpandString'); \
                 [Environment]::SetEnvironmentVariable('TelepyPathRefresh', '1', 'User'); [Environment]::SetEnvironmentVariable('TelepyPathRefresh', $null, 'User')",
                dir_plain.replace('\'', "''")
            );
            if !Command::new("powershell").args(["-NoProfile", "-Command", &ps]).status().is_ok_and(|st| st.success()) {
                ui::say(ui::Mark::Warn, &tr!("Could not take {dir_plain} off your PATH; remove it in Settings > Environment variables."));
            }
        }
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        // `raw_arg`：`args` 會把引號轉成 `\"`，cmd 不認得。/ `raw_arg`: `args` would escape the quotes as `\"`, which cmd
        // does not understand.
        Command::new("cmd").arg("/c").raw_arg(&script).creation_flags(DETACHED_PROCESS).spawn().context(ts!("schedule the removal of telepy.exe"))?;
        Ok(())
    }
}
