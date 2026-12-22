//! 交給系統 OpenSSH 的指令：寫好 `ssh -F` 檔與 known_hosts、carrier 的 ProxyCommand，然後 `ssh` / `scp` / `rsync` /
//! `forward` / `sftp`。
//! The commands handed to the system's OpenSSH: the `ssh -F` file and known_hosts, the carrier's ProxyCommand, then
//! `ssh` / `scp` / `rsync` / `forward` / `sftp`.

use super::*;

// ---------------------------------------------------------------- ssh / scp / sftp / config

pub(super) fn ssh_dir() -> PathBuf {
    std::env::var_os("TELEPY_SSH_DIR").map(PathBuf::from).unwrap_or_else(|| creds::home_dir().join(".ssh").join("telepy"))
}

pub(crate) fn server_slug(server: &str) -> String {
    server.split("://").nth(1).unwrap_or(server).chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

/// 寫好的 `ssh -F` 檔與它是給哪條隧道、哪個帳號的。/ A written `ssh -F` file and the tunnel + account it is for.
pub(super) struct Prepared {
    pub(super) file: PathBuf,
    pub(super) alias: String,
    pub(super) tunnel_id: i64,
    pub(super) tunnel: String,
    pub(super) account: String,
}

/// 寫好這條隧道 + 帳號的 `ssh -F` 檔，再檢查這台電腦的金鑰進不進得去（`--no-check` 不檢查），回 (檔案, 別名)。
/// Write the `ssh -F` file for a tunnel + account, check that this computer's key gets in (unless `--no-check`).
pub(super) fn prepare_ssh(api: &Api, tunnels: &[Value], raw: &str, opts: &SshOpts) -> Result<(PathBuf, String)> {
    let p = write_ssh_config(api, tunnels, raw, opts)?;
    // 交給 OpenSSH 之前先問 Telepy 這台電腦的金鑰進不進得去（被擋就說哪一關、為什麼、怎麼修）。
    // Before OpenSSH: ask Telepy whether this computer's key gets in (a refusal says which hop, why and the fix).
    if !opts.no_check {
        keycheck::before_ssh(api, &keycheck::Target { tunnel_id: p.tunnel_id, tunnel: &p.tunnel, account: &p.account }, &p.file, &p.alias, &extra_opts(opts))?;
    }
    Ok((p.file, p.alias))
}

/// `tunnels` = 這個指令已經讀到的通道清單（[`dashboard`]）：一個指令只讀一次。
/// `tunnels` = the tunnel list this command has read ([`dashboard`]): a command reads it once.
pub(super) fn write_ssh_config(api: &Api, tunnels: &[Value], raw: &str, opts: &SshOpts) -> Result<Prepared> {
    let (t, wanted) = resolve(tunnels, raw)?;
    let (uid, account_name) = account(api, &t, wanted.as_deref())?;
    let id = t.at("id").as_i64().unwrap_or_default();
    let cfg = api.get(&format!("/tunnels/server/config/{id}?username_id={uid}"))?;
    let stanzas = sshcfg::server_stanzas(&cfg);
    let alias = sshcfg::device_alias(&stanzas, sshcfg::server_alias(&cfg)).ok_or_else(|| anyhow!("the server sent no device stanza"))?.to_string();
    let dir = ssh_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let kh = dir.join(format!("known_hosts-{}", server_slug(&api.server)));
    std::fs::write(&kh, s(&cfg, "known_hosts"))?;
    let file = dir.join(format!("{}.conf", alias));
    let identity = opts.identity.as_ref().map(|p| sshcfg::config_path(p));
    let proxy = if opts.via == "ssh" { None } else { carrier_command(api, &cfg, opts)? };
    let server_alias = sshcfg::server_alias(&cfg).to_string();
    let text = sshcfg::standalone(&stanzas, &sshcfg::config_path(&file), &sshcfg::config_path(&kh), identity.as_deref(), proxy.as_deref().map(|c| (server_alias.as_str(), c)));
    std::fs::write(&file, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    Ok(Prepared { file, alias, tunnel_id: id, tunnel: name_of(&t).to_string(), account: account_name })
}

/// 連 Telepy 那一跳的 ProxyCommand：`--via auto` = `telepy _carrier --url <ws> --tcp <SSH 主機:port> --prefer ssh --server …`
/// （SSH 的 port 先、不通走網頁 port），`--via web` = 只有網址（只走網頁 port）。伺服器太舊、沒給 `ws_url` 就回 None
/// （照舊走 SSH 的 port）。`TELEPY_WS_URL` 可以換掉網址（鏡像 / 測試）。
/// The ProxyCommand of the hop to Telepy: `--via auto` = the SSH port first, then the web port; `--via web` = the URL
/// only (the web port only). None when the server sends no `ws_url` (too old: the SSH port as before).
/// `TELEPY_WS_URL` replaces the URL (mirrors / tests).
fn carrier_command(api: &Api, cfg: &Value, opts: &SshOpts) -> Result<Option<String>> {
    fallback_gone(opts.fallback.as_deref());
    let Some((url, tcp)) = carrier_target(cfg) else { return Ok(None) };
    let exe = std::env::current_exe().context("where is telepy?")?;
    Ok(Some(proxy_for(&sshcfg::config_path(&exe), &url, tcp.as_deref(), &opts.via, &api.server)))
}

/// `--via` 換成 `_carrier` 的那一行：auto 帶 SSH 的 port 與 `--prefer ssh`，web 只帶網址。
/// The `_carrier` line for a `--via`: auto carries the SSH port and `--prefer ssh`, web only the URL.
pub(crate) fn proxy_for(exe: &str, url: &str, tcp: Option<&str>, via: &str, server: &str) -> String {
    let auto = via == "auto";
    sshcfg::carrier_command(exe, url, tcp.filter(|_| auto), server)
}

/// 還有人給 `--fallback`（舊腳本、`TELEPY_SSH_FALLBACK`）：照跑，說一聲已經用不到了。
/// Someone still passes `--fallback` (an older script, `TELEPY_SSH_FALLBACK`): carry on, and say it does nothing now.
pub(super) fn fallback_gone(value: Option<&str>) {
    if value.is_some_and(|v| !v.trim().is_empty()) {
        eoutln!("telepy: --fallback (TELEPY_SSH_FALLBACK) does nothing now: Telepy's SSH port is tried first and its web port when that doesn't answer (--via auto); --via ssh or --via web keeps to one.");
    }
}

/// carrier 要連的地方：(網頁 port 的 WebSocket 網址, SSH 的 port `主機:port`)。伺服器太舊、沒給 `ws_url` 就是 None。
/// `TELEPY_WS_URL` 可以換掉網址（鏡像 / 測試）。/ Where the carrier goes: (the web port's WebSocket URL, the SSH port
/// as `host:port`); None when the server sends no `ws_url` (too old). `TELEPY_WS_URL` replaces the URL (mirrors / tests).
pub(crate) fn carrier_target(cfg: &Value) -> Option<(String, Option<String>)> {
    let url = std::env::var("TELEPY_WS_URL").ok().filter(|u| !u.is_empty()).or_else(|| cfg["ws_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string))?;
    let host = cfg.at("server").at("host").as_str().unwrap_or("");
    let port = cfg.at("server").at("port").as_str().map(str::to_string).or_else(|| cfg.at("server").at("port").as_i64().map(|p| p.to_string())).unwrap_or_default();
    let tcp = (!host.is_empty() && !port.is_empty()).then(|| format!("{host}:{port}"));
    Some((url, tcp))
}

/// `~/.ssh/config` 裡怎麼叫 telepy：PATH 上的 `telepy` 就是正在跑的這個 → 只寫 `telepy`（同一份 config 拿到別台電腦、
/// 或 telepy 更新換了位置都還能用，像產生的區塊只寫 `ssh`）；不是的話寫完整路徑。
/// How `~/.ssh/config` names telepy: just `telepy` when the one on PATH is this very binary (the config then survives
/// another computer or an update that moves the file, as the generated blocks name plain `ssh`); else the full path.
pub(crate) fn exe_for_config() -> Result<String> {
    let exe = std::env::current_exe().context("where is telepy?")?;
    let name = if cfg!(windows) { "telepy.exe" } else { "telepy" };
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    let on_path = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|c| c.is_file()));
    Ok(match on_path.and_then(|p| canon(&p)) {
        Some(found) if canon(&exe).as_ref() == Some(&found) => "telepy".to_string(),
        _ => sshcfg::config_path(&exe),
    })
}

pub(super) fn extra_opts(opts: &SshOpts) -> Vec<String> {
    opts.ssh_opt.iter().flat_map(|o| o.split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect()
}

/// 交給 OpenSSH：Unix 直接換成那個 process，Windows 等它結束。/ Hand over to OpenSSH (exec on Unix, wait on Windows).
fn hand_over(mut cmd: Command) -> Result<i32> {
    #[cfg(unix)]
    {
        if std::env::var_os("TELEPY_NO_EXEC").is_none() {
            use std::os::unix::process::CommandExt;
            let err = cmd.exec();
            bail!("cannot run {:?}: {err} (is OpenSSH installed?)", cmd.get_program());
        }
    }
    let status = cmd.status().with_context(|| format!("cannot run {:?} (is OpenSSH installed?)", cmd.get_program()))?;
    Ok(status.code().unwrap_or(1))
}

/// `ssh` / `sftp` 的通道：填了就用；沒填就讓人選（`parse` 只在能問的時候才讓它空著）。
/// The tunnel of `ssh` / `sftp`: the one named, else picked (`parse` lets it be missing only where asking is possible).
fn ready(api: &Api, word: &str, target: Option<&str>, opts: &SshOpts) -> Result<(PathBuf, String)> {
    let d = dashboard(api)?;
    match target {
        Some(named) => choose::prepare_or_ask(api, word, &d.tunnels, named, opts).map(|(file, alias, _)| (file, alias)),
        None => prepare_ssh(api, &d.tunnels, &choose::device(api, &d, word, choose::For::Connect, true)?, opts),
    }
}

pub(crate) fn ssh(api: &Api, a: &SshArgs) -> Result<i32> {
    let (file, alias) = ready(api, "ssh", a.target.as_deref(), &a.opts)?;
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(&file).args(forward_args(a)).args(extra_opts(&a.opts)).arg(&alias).args(&a.command);
    hand_over(cmd)
}

/// `telepy ssh` 的轉發旗標，照 ssh 的寫法傳下去。/ `telepy ssh`'s forwarding flags, passed on as ssh spells them.
pub fn forward_args(a: &SshArgs) -> Vec<String> {
    let mut out = Vec::new();
    if a.no_shell {
        out.push("-N".to_string());
    }
    for l in &a.local {
        out.extend(["-L".to_string(), l.clone()]);
    }
    for r in &a.remote {
        out.extend(["-R".to_string(), r.clone()]);
    }
    if let Some(d) = &a.dynamic {
        out.extend(["-D".to_string(), d.clone()]);
    }
    out
}

/// `telepy forward`：寫好 ssh config，`ssh -N -L 127.0.0.1:<本機>:<主機>:<port>` 經裝置，等本機 port 接得通再印網址
/// （`--open` 打開瀏覽器），然後一直轉到 Ctrl+C。主機可以是區網主機表裡的位址、標籤或 id。
/// `telepy forward`: the ssh config, then `ssh -N -L 127.0.0.1:<local>:<host>:<port>` through the device; once the
/// local port answers, print the address (`--open` opens the browser) and keep forwarding until Ctrl+C. The host may
/// be an address, label or id from the device's LAN host list.
pub(crate) fn forward_cmd(api: &Api, a: &ForwardArgs) -> Result<i32> {
    let (raw_host, raw_port) = forward::parse_to(&a.to).map_err(|e| anyhow!(e))?;
    let d = dashboard(api)?;
    let (t, _) = resolve(&d.tunnels, &a.target)?;
    // 區網主機表裡的名字 → 位址；沒給 port 就用它第一個網頁 port。/ A LAN host's name → its address; its first web port by default.
    let (host, known_web) = if forward::is_device_itself(&raw_host) {
        (raw_host.clone(), None)
    } else {
        let hosts = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id"))).ok().and_then(|v| v.at("hosts").as_array().cloned()).unwrap_or_default();
        match find_host(&hosts, &raw_host) {
            Some(h) => {
                let web = h["web"].as_array().and_then(|w| w.first()).and_then(|w| w["port"].as_u64()).and_then(|p| u16::try_from(p).ok());
                (s(h, "address").to_string(), web)
            }
            None => (raw_host.clone(), None),
        }
    };
    let port = raw_port.or(known_web).ok_or_else(|| anyhow!("No port given and no web port known for '{raw_host}' behind {}. Write it as {raw_host}:<port>.", name_of(&t)))?;
    let local = match a.local {
        Some(p) => {
            if std::net::TcpListener::bind(("127.0.0.1", p)).is_err() {
                bail!("Port {p} on this computer is in use. Pick another with --local, or leave it out.");
            }
            p
        }
        None => forward::local_candidates(port)
            .into_iter()
            .find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
            .or_else(|| std::net::TcpListener::bind(("127.0.0.1", 0)).ok().and_then(|l| l.local_addr().ok()).map(|a| a.port()))
            .ok_or_else(|| anyhow!("No free local port found."))?,
    };
    let (file, alias) = prepare_ssh(api, &d.tunnels, &a.target, &a.opts)?;
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-L"]).arg(forward::local_spec(local, &host, port));
    cmd.args(extra_opts(&a.opts)).arg(&alias);
    let mut child = cmd.spawn().with_context(|| "cannot run ssh (is OpenSSH installed?)")?;
    // 本機 port 接得通 = 轉好了（ssh 起不來就說它怎麼結束的）。/ The local port answering = forwarding (or say how ssh ended).
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            bail!("ssh ended before the forward was up ({status}). Run with --ssh-opt -v to see why.");
        }
        if std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], local)), std::time::Duration::from_millis(300)).is_ok() {
            break;
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            bail!("The forward did not come up within 30 seconds.");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let shown = forward::local_url(port, local, a.https).unwrap_or_else(|| format!("localhost:{local}"));
    let target_text = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    outln!("{shown}");
    if ui::human_err() {
        ui::say(ui::Mark::Ok, &format!("Forwarding {shown} → {target_text} behind {}", name_of(&t)));
        ui::hint("Press Ctrl+C to stop.");
    } else {
        eoutln!("Forwarding {shown} → {target_text} behind {}. Press Ctrl+C to stop.", name_of(&t));
    }
    if a.open {
        match forward::local_url(port, local, a.https) {
            Some(url) => {
                if let Err(e) = open_in_browser(&url) {
                    ui::say(ui::Mark::Warn, &format!("Could not open a browser ({e}); open {url} yourself."));
                }
            }
            None => ui::say(ui::Mark::Off, &format!("Port {port} is not a known web port, so nothing was opened (add --https or open it yourself).")),
        }
    }
    let status = child.wait()?;
    Ok(status.code().unwrap_or(0))
}

/// 打開瀏覽器；`TELEPY_NO_BROWSER` = 不開（測試）。/ Open the browser; `TELEPY_NO_BROWSER` = don't (tests).
pub(crate) fn open_in_browser(url: &str) -> std::io::Result<()> {
    if std::env::var_os("TELEPY_NO_BROWSER").is_some() || oauth::open_browser(url) {
        Ok(())
    } else {
        Err(std::io::Error::other("no browser opener worked"))
    }
}

pub(crate) fn scp(api: &Api, a: &ScpArgs) -> Result<i32> {
    let remote: Vec<(usize, String, String)> = a.paths.iter().enumerate().filter_map(|(i, p)| target::parse_remote(p).map(|(t, path)| (i, t, path))).collect();
    let Some((_, tgt, _)) = remote.first() else { bail!("Write the remote side as <tunnel>[@account]:<path>.") };
    if remote.iter().any(|(_, t, _)| t != tgt) {
        bail!("All remote paths must be on the same tunnel and account.");
    }
    let (file, alias) = prepare_ssh(api, &dashboard(api)?.tunnels, tgt, &a.opts)?;
    let mut cmd = Command::new("scp");
    cmd.arg("-F").arg(&file).args(extra_opts(&a.opts));
    if a.recursive {
        cmd.arg("-r");
    }
    for (i, p) in a.paths.iter().enumerate() {
        match remote.iter().find(|(j, _, _)| *j == i) {
            Some((_, _, path)) => cmd.arg(format!("{alias}:{path}")),
            None => cmd.arg(p),
        };
    }
    hand_over(cmd)
}

/// rsync 的選項裡另外吃一個值的（`--exclude node_modules`、`-f '- *.log'`）：那個值不是路徑，不能當成遠端那一側。
/// 寫成 `--exclude=x` 的本來就是一個字。/ rsync options taking their value as the next word; that word is no path.
const RSYNC_VALUE_OPTS: &[&str] = &[
    "--exclude", "--include", "--filter", "--exclude-from", "--include-from", "--files-from", "--rsync-path", "--chmod", "--chown",
    "--log-file", "--log-file-format", "--temp-dir", "--compare-dest", "--copy-dest", "--link-dest", "--partial-dir", "--backup-dir",
    "--suffix", "--max-size", "--min-size", "--max-delete", "--timeout", "--contimeout", "--block-size", "--port", "--remote-option",
    "--usermap", "--groupmap", "--out-format", "--bwlimit", "--modify-window", "--info", "--debug", "--skip-compress",
    "--compress-choice", "--zc", "--compress-level", "--checksum-choice", "--cc", "--sockopts", "--outbuf", "--iconv",
    "--password-file", "--write-batch", "--only-write-batch", "--read-batch", "--protocol", "--address", "--max-alloc", "--copy-as",
];
/// 短選項裡吃值的（放在一串短選項最後時，下一個字是它的值）。/ Short options taking a value (the next word, when last in a cluster).
const RSYNC_VALUE_SHORTS: &[char] = &['f', 'T', 'B', 'M'];

/// rsync 的 `-e` 解析：空白分開，單引號保留空白，裡面的單引號寫兩次。/ rsync's `-e` parsing: spaces split, single quotes keep them.
fn rsync_quote(word: &str) -> String {
    if !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', "''"))
}

/// `telepy rsync` 的參數：檢查並找出遠端那一側（全部要在同一條隧道與帳號），回傳 (目標, 每個遠端參數的位置與路徑)。
/// `-e` 由 Telepy 給（使用者給的要拒絕），`host::module` 與 `rsync://` 是 rsync daemon 不是 ssh，也拒絕。
/// telepy rsync's arguments: checked, with the remote side found (all on one tunnel and account) → (target, the
/// position and path of each remote argument). Telepy supplies `-e` (a user's is refused); `host::module` and
/// `rsync://` are the rsync daemon, not ssh, and are refused too.
pub fn rsync_remotes(args: &[String]) -> Result<(String, Vec<(usize, String)>)> {
    let mut remotes: Vec<(usize, String, String)> = Vec::new();
    let mut value_next = false;
    let mut after_dashes = false;
    for (i, a) in args.iter().enumerate() {
        if value_next {
            value_next = false;
            continue;
        }
        if !after_dashes && a == "--" {
            after_dashes = true;
            continue;
        }
        if !after_dashes && a.starts_with("--") {
            let name = a.split('=').next().unwrap_or(a);
            if name == "--rsh" {
                bail!("telepy rsync sets rsync's -e itself (its ssh through Telepy); put extra ssh options in --ssh-opt before rsync's options.");
            }
            value_next = !a.contains('=') && RSYNC_VALUE_OPTS.contains(&name);
            continue;
        }
        if let Some(shorts) = a.strip_prefix('-').filter(|s| !after_dashes && !s.is_empty()) {
            if shorts.contains('e') {
                bail!("telepy rsync sets rsync's -e itself (its ssh through Telepy); put extra ssh options in --ssh-opt before rsync's options.");
            }
            value_next = shorts.ends_with(RSYNC_VALUE_SHORTS);
            continue;
        }
        if a.starts_with("rsync://") {
            bail!("{a} is an rsync daemon address; telepy rsync goes over ssh: write <tunnel>[@account]:<path>.");
        }
        if let Some((t, path)) = target::parse_remote(a) {
            if path.starts_with(':') {
                bail!("{a} is an rsync daemon module; telepy rsync goes over ssh: write <tunnel>[@account]:<path>.");
            }
            remotes.push((i, t, path));
        }
    }
    let Some((_, tgt, _)) = remotes.first() else { bail!("Write the remote side as <tunnel>[@account]:<path>.") };
    let tgt = tgt.clone();
    if remotes.iter().any(|(_, t, _)| *t != tgt) {
        bail!("All remote paths must be on the same tunnel and account.");
    }
    Ok((tgt, remotes.into_iter().map(|(i, _, p)| (i, p)).collect()))
}

/// rsync 的完整參數：先 `-e '<ssh 與產生的 config>'`，再照原樣，遠端那一側換成產生的別名。
/// rsync's whole argument list: `-e '<ssh with the generated config>'` first, then as given, the remote side
/// rewritten to the generated alias.
pub fn rsync_argv(args: &[String], remotes: &[(usize, String)], file: &std::path::Path, alias: &str, extra_ssh: &[String]) -> Vec<String> {
    let mut rsh = vec!["ssh".to_string(), "-F".to_string(), rsync_quote(&file.to_string_lossy())];
    rsh.extend(extra_ssh.iter().map(|w| rsync_quote(w)));
    let mut out = vec!["-e".to_string(), rsh.join(" ")];
    for (i, a) in args.iter().enumerate() {
        match remotes.iter().find(|(j, _)| *j == i) {
            Some((_, path)) => out.push(format!("{alias}:{path}")),
            None => out.push(a.clone()),
        }
    }
    out
}

pub(crate) fn rsync(api: &Api, a: &RsyncArgs) -> Result<i32> {
    let (tgt, remotes) = rsync_remotes(&a.args)?;
    let opts = SshOpts { identity: a.identity.clone(), ssh_opt: a.ssh_opt.clone(), via: a.via.clone(), fallback: a.fallback.clone(), no_check: a.no_check };
    let (file, alias) = prepare_ssh(api, &dashboard(api)?.tunnels, &tgt, &opts)?;
    let mut cmd = Command::new("rsync");
    cmd.args(rsync_argv(&a.args, &remotes, &file, &alias, &extra_opts(&opts)));
    hand_over(cmd).map_err(|e| if e.to_string().contains("is OpenSSH installed") { anyhow!("cannot run rsync: is it installed on this computer?") } else { e })
}

pub(crate) fn sftp(api: &Api, a: &SftpArgs) -> Result<i32> {
    let (file, alias) = ready(api, "sftp", a.target.as_deref(), &a.opts)?;
    let mut cmd = Command::new("sftp");
    cmd.arg("-F").arg(&file).args(extra_opts(&a.opts)).arg(&alias);
    hand_over(cmd)
}
