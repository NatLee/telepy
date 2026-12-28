//! 交給系統 OpenSSH 的指令：寫好 `ssh -F` 檔與 known_hosts、carrier 的 ProxyCommand，然後 `ssh` / `scp` / `rsync` /
//! `forward` / `sftp`。
//! The commands handed to the system's OpenSSH: the `ssh -F` file and known_hosts, the carrier's ProxyCommand, then
//! `ssh` / `scp` / `rsync` / `forward` / `sftp`.

use std::io::IsTerminal;
use std::time::Duration;

#[cfg(unix)]
use super::ssh_keep;
use super::*;
use crate::xfer::{self, route};

// ---------------------------------------------------------------- ssh / scp / sftp / config

pub(super) fn ssh_dir() -> PathBuf {
    std::env::var_os("TELEPY_SSH_DIR").map(PathBuf::from).unwrap_or_else(|| creds::home_dir().join(".ssh").join("telepy"))
}

pub(crate) fn server_slug(server: &str) -> String {
    server.split("://").nth(1).unwrap_or(server).chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

/// 走 SSH 的指令都從這裡開始。`typed` 上次連過的話，要問 Telepy 的事現在就一起問（[`ask_ahead`]），再看這個登入能不能用 SSH
/// （[`refuse_machine`]）。`after` 之後還沒好就說正在連到哪裡，說到 [`prepared`] 好了或回傳值放掉為止。
/// Every command that goes over SSH begins here. When `typed` was connected to before, what has to be asked of Telepy is
/// asked now, all at once ([`ask_ahead`]); then whether this sign-in may use SSH at all ([`refuse_machine`]). Not done
/// after `after`, a line says where it is connecting, until [`prepared`] is done or what this returns is dropped.
/// `listed` = 通道清單已經讀過了。/ `listed` = the tunnel list was read already.
fn begin(api: &Api, command: &str, typed: Option<&str>, opts: &SshOpts, after: Duration, listed: bool) -> Result<Option<ui::Busy>> {
    let busy = typed.map(|to| ui::busy(&tr!("Connecting to {to}"), after));
    if let Some(way) = typed.and_then(|typed| last_way(api, |w| w.typed == typed)) {
        // 接下來自己要問的那一件不必搶先：用 token 的是「我是誰」，不然就是通道清單。
        // What is asked next anyway needs no head start: with a token that is whose it is, else the tunnel list.
        if api.uses_token() && !listed {
            api.ask_early(Method::GET, DASHBOARD, None, || None)?;
        }
        ask_ahead(api, &way, opts)?;
    }
    refuse_machine(api, command)?;
    Ok(busy)
}

/// 這個登入上次連到了哪裡。只給這次用的 token 不看：記得的是電腦上那個登入的編號。
/// Where this sign-in got to last time. Not looked at for a token given for this run: the numbers kept are those of the sign-in on this computer.
pub(super) fn last_way(api: &Api, which: impl Fn(&complete::Way) -> bool) -> Option<complete::Way> {
    if api.is_stored() { complete::way(&api.server, which) } else { None }
}

/// 上次連到那裡問的事，現在一起問（[`Api::ask_early`]）：一件一件問的話，每件都要等一趟來回。這次還是連到同一個地方，回答就用
/// 上了；不是的話沒有人會問同一件事，照平常問。
/// What getting there took last time, all asked now ([`Api::ask_early`]): one after another, each is a round trip to wait
/// for. When this time leads to the same place the answers are used; when it doesn't, nobody asks the same, and the
/// questions are asked as usual.
fn ask_ahead(api: &Api, way: &complete::Way, opts: &SshOpts) -> Result<()> {
    api.ask_early(Method::GET, &usernames_of(way.tunnel), None, || None)?;
    api.ask_early(Method::GET, &config_of(way.tunnel, way.account_id), None, || None)?;
    if opts.no_check {
        return Ok(());
    }
    let (config, _) = files_for(&api.server, way.tunnel, &way.alias, &way.account, opts);
    keycheck::ask_early(api, way.tunnel, &way.account, &config, &way.alias, &extra_opts(opts))
}

/// 問這條通道、這個帳號的 ssh 設定的路徑。/ The path of the ssh config for this tunnel and account.
fn config_of(tunnel: i64, account: i64) -> String {
    format!("/tunnels/server/config/{tunnel}?username_id={account}")
}

/// 這次交給 ssh 的兩個檔：設定、主機金鑰。好幾個 `telepy` 會同時開著，ssh 又晚一點才讀（問完金鑰才開始，連裝置那一段更晚；VPN
/// 重新連線時再讀一次），所以決定裡面寫什麼的，檔名都算進去，誰都不會蓋掉別人的。設定：哪台 Telepy、哪條通道、哪個帳號、哪把金鑰、
/// 走哪個 port，還有載具那一行寫的（是哪一個 telepy、[`url_given`]）；主機金鑰：哪台 Telepy、哪條通道。
/// The two files ssh is handed: the config and the host keys. Several `telepy`s are open at once, and ssh reads them
/// late (after the question about the keys, for the hop to the device later still, and again when a VPN reconnects), so
/// all that decides what is in a file goes into its name, and none overwrites another's. The config: which Telepy,
/// tunnel, account, key and port, and what the carrier's line says (which telepy, [`url_given`]). The host keys: which
/// Telepy and tunnel.
pub(super) fn files_for(server: &str, tunnel: i64, alias: &str, account: &str, opts: &SshOpts) -> (PathBuf, PathBuf) {
    let path = |p: Option<&Path>| p.map(sshcfg::config_path).unwrap_or_default();
    let all = [server, &tunnel.to_string(), account, &path(opts.identity.as_deref()), &opts.via, &path(std::env::current_exe().ok().as_deref()), &url_given().unwrap_or_default()].join("\n");
    let tag: String = update::sha256_hex(all.as_bytes()).chars().take(8).collect();
    (ssh_dir().join(format!("{alias}-{tag}.conf")), ssh_dir().join(format!("known_hosts-{}-{tunnel}", server_slug(server))))
}

/// 內容不一樣才寫，寫好才換上：可能正有人在讀（同一種連法的另一個 `telepy`，搶先算金鑰的那條執行緒）。
/// Written only when it says something else, and put in place whole: somebody may be reading it (another `telepy` going the same way, the thread that works out the keys early).
fn write_if_changed(path: &Path, text: &str) -> Result<()> {
    if std::fs::read(path).is_ok_and(|now| now == text.as_bytes()) { Ok(()) } else { creds::write_private(path, text) }
}

/// 寫好的 `ssh -F` 檔與它是給哪條隧道、哪個帳號的。/ A written `ssh -F` file and the tunnel + account it is for.
pub(super) struct Prepared {
    pub(super) file: PathBuf,
    pub(super) alias: String,
    pub(super) tunnel_id: i64,
    pub(super) tunnel: String,
    pub(super) account: String,
    /// 主機金鑰的檔。/ The host keys' file.
    #[cfg(unix)]
    pub(super) known_hosts: PathBuf,
    /// 這條通道每次都要再驗證一次。/ This tunnel asks for verification every time.
    #[cfg(unix)]
    pub(super) step_up: bool,
}

/// 寫好這條隧道 + 帳號的 `ssh -F` 檔，再檢查這台電腦的金鑰進不進得去（`--no-check` 不檢查），回 (檔案, 別名)。
/// Write the `ssh -F` file for a tunnel + account, check that this computer's key gets in (unless `--no-check`).
pub(super) fn prepare_ssh(api: &Api, device: &Device, opts: &SshOpts) -> Result<(PathBuf, String)> {
    prepared(api, device, opts).map(|p| (p.file, p.alias))
}

/// 同 [`prepare_ssh`]，也說是哪條通道、哪個帳號。/ As [`prepare_ssh`], naming the tunnel and the account as well.
fn prepared(api: &Api, device: &Device, opts: &SshOpts) -> Result<Prepared> {
    let _busy = ui::busy(&tr!("Connecting to {to}", to = name_of(&device.tunnel)), ui::SPIN_AFTER);
    let p = write_ssh_config(api, device, opts)?;
    // 交給 OpenSSH 之前先問 Telepy 這台電腦的金鑰進不進得去（被擋就說哪一關、為什麼、怎麼修）。
    // Before OpenSSH: ask Telepy whether this computer's key gets in (a refusal says which hop, why and the fix).
    if !opts.no_check {
        keycheck::before_ssh(api, &keycheck::Target { tunnel_id: p.tunnel_id, tunnel: &p.tunnel, account: &p.account }, &p.file, &p.alias, &extra_opts(opts), names_a_key(opts))?;
    }
    Ok(p)
}

/// `device` = 這個指令已經定下來的那一台（選的，或打的字讀一次：[`Device::typed`]）：不再讀通道清單，帳號清單讀過就不再讀。
/// `device` = the device this command has settled on (picked, or typed text read once: [`Device::typed`]): the tunnel
/// list is not read again, nor the account list once it was read.
pub(super) fn write_ssh_config(api: &Api, device: &Device, opts: &SshOpts) -> Result<Prepared> {
    let t = &device.tunnel;
    let (uid, account_name) = device.settled(api)?;
    let id = t.at("id").as_i64().unwrap_or_default();
    let cfg = api.get(&config_of(id, uid))?;
    let stanzas = sshcfg::server_stanzas(&cfg);
    let alias = sshcfg::device_alias(&stanzas, sshcfg::server_alias(&cfg)).ok_or_else(|| anyhow!("the server sent no device stanza"))?.to_string();
    let dir = ssh_dir();
    // 這裡的檔（`write_if_changed`）跟設定資料夾的一樣寫，所以資料夾也一樣建：`sudo telepy ssh` 建的交還給用 sudo 的人。
    // The files here (`write_if_changed`) are written like the settings folder's, so the folder is made like it too:
    // one that `sudo telepy ssh` makes is handed back to the person who ran sudo.
    creds::make_dir(&dir).with_context(|| tr!("create {}", dir.display()))?;
    let (file, kh) = files_for(&api.server, id, &alias, &account_name, opts);
    write_if_changed(&kh, s(&cfg, "known_hosts"))?;
    let identity = opts.identity.as_ref().map(|p| sshcfg::config_path(p));
    let proxy = if opts.via == "ssh" { None } else { carrier_command(api, &cfg, opts)? };
    let server_alias = sshcfg::server_alias(&cfg).to_string();
    let text = sshcfg::standalone(&stanzas, &sshcfg::config_path(&file), &sshcfg::config_path(&kh), identity.as_deref(), proxy.as_deref().map(|c| (server_alias.as_str(), c)));
    write_if_changed(&file, &text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    if api.is_stored() {
        let typed = device.typed.clone().unwrap_or_else(|| format!("{}@{account_name}", name_of(t)));
        complete::remember_way(&api.server, complete::Way { typed, tunnel: id, account_id: uid, account: account_name.clone(), alias: alias.clone() });
    }
    Ok(Prepared {
        file,
        alias,
        tunnel_id: id,
        tunnel: name_of(t).to_string(),
        account: account_name,
        #[cfg(unix)]
        known_hosts: kh,
        #[cfg(unix)]
        step_up: t.at("require_step_up").as_bool() == Some(true),
    })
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
        ui::over_spinner(|| eoutln!("{}", ts!("telepy: --fallback (TELEPY_SSH_FALLBACK) does nothing now: Telepy's SSH port is tried first and its web port when that doesn't answer (--via auto); --via ssh or --via web keeps to one.")));
    }
}

/// `TELEPY_WS_URL`：換掉網頁 port 的網址（鏡像 / 測試）。/ `TELEPY_WS_URL` replaces the web port's URL (mirrors / tests).
fn url_given() -> Option<String> {
    std::env::var("TELEPY_WS_URL").ok().filter(|u| !u.is_empty())
}

/// carrier 要連的地方：(網頁 port 的 WebSocket 網址, SSH 的 port `主機:port`)。伺服器太舊、沒給 `ws_url` 就是 None。
/// Where the carrier goes: (the web port's WebSocket URL, the SSH port as `host:port`); None when the server sends no
/// `ws_url` (too old).
pub(crate) fn carrier_target(cfg: &Value) -> Option<(String, Option<String>)> {
    let url = url_given().or_else(|| cfg["ws_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string))?;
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

/// 這次連線自己指定了金鑰：`-i`，或 `--ssh-opt` 裡的 `-i`、`IdentityFile`。純函式。
/// Whether this connection names its key: `-i`, or an `-i` or `IdentityFile` in `--ssh-opt`. Pure.
fn names_a_key(opts: &SshOpts) -> bool {
    opts.identity.is_some() || extra_opts(opts).iter().any(|o| o.starts_with("-i") || o.to_ascii_lowercase().contains("identityfile="))
}

/// 交出去的是哪個程式：跑不起來時說要裝什麼。/ Which program is handed over to: what to install when it won't start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    OpenSsh,
    Rsync,
}

/// 交給 OpenSSH：Unix 直接換成那個 process，Windows 等它結束。/ Hand over to OpenSSH (exec on Unix, wait on Windows).
fn hand_over(cmd: Command) -> Result<i32> {
    hand_over_to(cmd, Tool::OpenSsh)
}

/// 同 [`hand_over`]，`tool` 決定跑不起來時說什麼。/ Like [`hand_over`]; `tool` decides what is said when it won't start.
fn hand_over_to(mut cmd: Command, tool: Tool) -> Result<i32> {
    let program = format!("{:?}", cmd.get_program());
    #[cfg(unix)]
    {
        if std::env::var_os("TELEPY_NO_EXEC").is_none() {
            use std::os::unix::process::CommandExt;
            let err = cmd.exec();
            match tool {
                Tool::OpenSsh => bail!(tr!("cannot run {program}: {err} (is OpenSSH installed?)")),
                Tool::Rsync => bail!(ts!("cannot run rsync: is it installed on this computer?")),
            }
        }
    }
    let status = match (cmd.status(), tool) {
        (Ok(status), _) => status,
        (Err(e), Tool::OpenSsh) => return Err(anyhow::Error::new(e).context(tr!("cannot run {program} (is OpenSSH installed?)"))),
        (Err(_), Tool::Rsync) => bail!(ts!("cannot run rsync: is it installed on this computer?")),
    };
    Ok(status.code().unwrap_or(1))
}

/// `ssh` / `sftp` 的通道：填了就用；沒填就讓人選（`parse` 只在能問的時候才讓它空著）。
/// The tunnel of `ssh` / `sftp`: the one named, else picked (`parse` lets it be missing only where asking is possible).
fn ready(api: &Api, word: &str, target: Option<&str>, opts: &SshOpts) -> Result<Prepared> {
    let d = dashboard(api)?;
    let device = match target {
        Some(named) => choose::settle_or_ask(api, word, &d.tunnels, Device::typed(&d.tunnels, named)?, Some(named))?,
        None => {
            let picked = choose::device_unsaid(api, &d, &[word], choose::For::Connect, false)?;
            if let Some(way) = last_way(api, |w| picked.tunnel.at("id") == w.tunnel) {
                ask_ahead(api, &way, opts)?;
            }
            let device = choose::its_account(api, picked)?;
            choose::say_line(&d.tunnels, &[word], None, &[choose::Said::Device(&device, None)]);
            device
        }
    };
    prepared(api, &device, opts)
}

/// 區網主機的主機金鑰放哪：`<telepy 的 ssh 資料夾>/lan/<伺服器網址的摘要>/<通道 id>.known_hosts`。私有位址到處重複
/// （家裡與公司的 192.168.1.9 是兩台機器），所以不進 `~/.ssh/known_hosts`，照伺服器與通道分開；也不跟裝置的那個檔同一個
/// 名稱空間（那個檔每次照伺服器的回答重寫）。這個檔 telepy 從不寫：裡面是人答應過的信任，伺服器重建不出來。
/// Where a LAN host's host key is kept: `<telepy's ssh folder>/lan/<digest of the server's address>/<tunnel id>.known_hosts`.
/// Private addresses repeat everywhere (192.168.1.9 at home and at work are two machines), so they stay out of
/// `~/.ssh/known_hosts` and apart by server and tunnel; nor do they share a name space with the device's own file
/// (rewritten from the server's answer each time). telepy never writes this file: it holds trust a person gave, which
/// no server answer can rebuild.
fn lan_known_hosts(server: &str, tunnel: i64) -> PathBuf {
    let digest: String = update::sha256_hex(server.as_bytes()).chars().take(8).collect();
    ssh_dir().join("lan").join(digest).join(format!("{tunnel}.known_hosts"))
}

/// 最後一跳要去的地方。/ Where the last hop goes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LanHop {
    address: String,
    port: u16,
    login: Option<String>,
}

/// 經裝置連到區網主機的 `ssh` 參數（純函式）。最外面這個 ssh **不讀任何設定檔**（`-F none`），裝置那一段交給裡面的
/// `ssh -F <裝置的設定檔> -W`，也就是 `telepy ssh <通道>` 自己會跑的那一個。這樣裝置設定檔裡的東西碰不到最後一跳：
/// `Host *` 的金鑰（`-i` 是給 Telepy 那幾跳的）、跟主機同名的裝置（會繞成一圈）、叫 `none` 的裝置（`-J none` 是「不要
/// 跳板」，會直接連你電腦所在的網路）。
/// 順序有意義：ssh 對 `-o`、`-p`、`-l` 都留**第一個**值（量過：`ssh -G`），所以去哪裡、哪個 port、誰登入、怎麼過去，
/// Telepy 全部寫在最前面（`-o HostName=` / `Port=` / `ProxyCommand=`、`-l`），`--ssh-opt` 加得了選項、改不了路（它寫的
/// `-J` 會讓 ssh 直接報錯，不會改道）；`-F` 與 `-S` 是留最後一個，所以 `-F none -S none` 在後。共用連線也關掉：`ControlPath` 常用的 `%C` 不含 ProxyCommand，家裡與公司的同
/// 一個位址會算出同一條，第二次就接到第一台去了。`"[%h]:%p"` 用雙引號：sh、zsh（中括號是萬用字元，對不到會報錯）、
/// Windows 都認。
/// The `ssh` arguments to a LAN host through the device (pure). The outer ssh **reads no config at all** (`-F none`);
/// the hop to the device is the inner `ssh -F <the device's file> -W`, the very one `telepy ssh <tunnel>` runs. So
/// nothing of the device's file reaches the last hop: the identity of its `Host *` (`-i` belongs to Telepy's hops), a
/// device called like the host (a loop), a device called `none` (`-J none` means "no jump" and would go straight to
/// the network your computer is on).
/// The order matters: ssh keeps the **first** value of `-o`, `-p` and `-l` alike (measured with `ssh -G`), so where
/// to, which port, who signs in and how to get there are all written by Telepy at the very front (`-o HostName=` /
/// `Port=` / `ProxyCommand=`, `-l`): `--ssh-opt` can add options and cannot reroute (a `-J` of its own makes ssh stop
/// with an error, not take another way). `-F` and `-S` keep the last one, so `-F none -S none` come after. Connection sharing is off too: the usual `%C` of a
/// `ControlPath` does not include the ProxyCommand, so one address at home and at work would work out to the same
/// socket and the second shell would land on the first machine. `"[%h]:%p"` is in double quotes: sh, zsh (where
/// brackets are a pattern, and one that matches nothing is an error) and Windows all take them.
fn lan_ssh_args(device_config: &str, alias: &str, known_hosts: &str, extra: &[String], forwards: &[String], to: &LanHop, command: &[String]) -> Vec<String> {
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut out = vec![
        "-o".to_string(),
        format!("ProxyCommand=ssh -F {device_config} -W \"[%h]:%p\" -- {alias}"),
        "-o".to_string(),
        format!("UserKnownHostsFile={known_hosts}"),
        "-o".to_string(),
        format!("GlobalKnownHostsFile={nowhere}"),
        "-o".to_string(),
        "ControlMaster=no".to_string(),
        "-o".to_string(),
        "ControlPath=none".to_string(),
        "-o".to_string(),
        format!("HostName={}", to.address),
        "-o".to_string(),
        format!("Port={}", to.port),
    ];
    // 登入帳號用 `-l`，不用 `-o User=`：`-o` 的值會再被當成設定行讀一次，`Alice Smith` 會多出一個字、`alice #x` 會被當成
    // 註解切掉。`-l` 一樣是第一個算數。/ The login goes in `-l`, not `-o User=`: an `-o` value is read once more as a config
    // line, where `Alice Smith` has a word too many and `alice #x` is cut at a comment. `-l` keeps the first one too.
    if let Some(login) = &to.login {
        out.extend(["-l".to_string(), login.clone()]);
    }
    out.extend(extra.iter().cloned());
    out.extend(forwards.iter().cloned());
    // `-F` 與 `-S` 留最後一個：放在使用者的後面。/ `-F` and `-S` keep the last one: after the user's.
    out.extend(["-F".to_string(), "none".to_string(), "-S".to_string(), "none".to_string()]);
    out.push("--".to_string());
    out.push(to.address.clone());
    out.extend(command.iter().cloned());
    out
}

/// 交給 ssh 當目的地的字：IP 位址，或只有主機名稱會有的字元。它會被放進 ProxyCommand 那一行（`%h`），而那一行是 shell
/// 在讀的，所以清單裡來的值也一樣檢查。
/// A word that may be handed to ssh as the destination: an IP address, or only what a host name is made of. It goes into
/// the ProxyCommand line (`%h`), which a shell reads, so a value from the host list is checked like any other.
fn plain_destination(address: &str) -> bool {
    if address.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    // 不是完整位址、卻只有數字與點（`1.2`、`42`）或 `0x` 開頭的：ssh 會把它讀成另一個位址（1.0.0.2）。
    // Not a full address, yet digits and dots alone (`1.2`, `42`) or beginning with `0x`: ssh would read it as another address (1.0.0.2).
    // 每一段都是 C 寫法的數字（十進位，或 `0x` 加十六進位）：`1.2`、`42`、`1.0x2`。`0xnas.lan` 不是。
    // Every dot-separated part is a number as C writes one (decimal, or `0x` and hex digits): `1.2`, `42`, `1.0x2`. `0xnas.lan` is not.
    let number = |part: &str| !part.is_empty() && (part.chars().all(|c| c.is_ascii_digit()) || part.to_ascii_lowercase().strip_prefix("0x").is_some_and(|hex| !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())));
    let reads_as_a_number = address.split('.').all(number);
    !address.is_empty() && !address.starts_with('-') && !reads_as_a_number && address.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// `telepy ssh <通道>/[…]`：經裝置到它後面的一台主機。`tunnels` = [`ssh`] 讀到的通道清單；`named` = 打的 (登入, 主機, port)，沒打（`<通道>/`）就選。
/// 登入那台主機用的是你自己的金鑰或密碼（ssh 在你的終端機上問）：Telepy 的金鑰不離開伺服器，這裡不經手。
/// `telepy ssh <tunnel>/[…]`: through the device to a host behind it. `tunnels` = the tunnel list [`ssh`] read; `named` =
/// the (login, host, port) typed, or picked when nothing was (`<tunnel>/`). You sign in to that host with your own key or password (ssh asks on your terminal):
/// Telepy's key never leaves the server and has no part in this.
fn ssh_lan(api: &Api, a: &SshArgs, tunnels: &[Value], device_part: &str, behind: &str, named: Option<(Option<String>, String, Option<u16>)>) -> Result<i32> {
    let typed_device = Device::typed(tunnels, device_part)?;
    if named.is_none() && !pick::may_ask(false) {
        bail!(tr!("Name the host after the /: telepy ssh {device_part}/<host>.\n  telepy lan ls {} lists them.", name_of(&typed_device.tunnel)));
    }
    let shell = a.command.is_empty() && !a.no_shell && std::io::stdin().is_terminal();
    // `--ssh-opt` 是給最後一跳的：裝置那幾跳的金鑰檢查不看它（那個檢查會把要試的金鑰指紋送給 Telepy）。
    // `--ssh-opt` belongs to the last hop: the key check of the hops to the device does not see it (that check sends
    // the fingerprints of the keys to be tried to Telepy).
    let device_opts = SshOpts { ssh_opt: Vec::new(), ..a.opts.clone() };
    let _busy = begin(api, "ssh", Some(device_part), &device_opts, if shell && named.is_some() { Duration::ZERO } else { ui::SPIN_AFTER }, true)?;
    // 還要選主機的話，先把帳號定下來（好幾個、沒有預設就問）：不然選完才發現連不進去。指令等主機也定了才印一次。
    // With a host still to pick, the account is settled first (asked when there are several and no default), or the
    // pick would come before finding out there is no way in. The command is printed once, when the host is settled too.
    // 說好的主機也一樣：好幾個帳號、沒有預設時問一次（問不了的地方照舊報錯），然後連主機那一段一起印。
    // The same for a named host: with several accounts and no default it is asked once (where asking is not possible the
    // error is as before), and the line is then printed with the host's part.
    let said_account = typed_device.account.is_some();
    let device = choose::with_account_unsaid(api, typed_device)?;
    // 裝置那一段在指令上怎麼寫。名稱或帳號裡有 `/` 的寫不出來：斜線後面會被讀成主機。
    // How the device's part is written on a command line. One with a `/` in its name or its account can't be: what
    // follows a slash is read as the host.
    let device_word = choose::written(tunnels, &device, Some(device_part));
    let say = |rest: &str| -> Result<()> {
        // 寫出來的字若整段剛好說的是一台裝置（名稱或帳號裡有 `/` 的），照抄會連到那一台：也不印。
        // A word that as a whole happens to name a device (one with a `/` in its name or its account) would, copied,
        // open that one: not printed either.
        let whole = format!("{device_word}/{rest}");
        let another = keeps_its_slash(tunnels, &whole, |t, account| has_account(api, t, account))?;
        let word = if device_word.contains('/') || another { choose::Said::Unwritable(tr!("'{whole}' can't be written as one command (a / in the device's part, or a device of that very name); the one you picked is used.")) } else { choose::Said::Word(whole) };
        choose::say_line(tunnels, &["ssh"], a.target.as_deref(), &[word]);
        Ok(())
    };
    if named.is_some() && !said_account && device.account.is_some() {
        say(behind)?;
    }
    let t = &device.tunnel;
    let name = name_of(t);
    // 主機清單一定要讀得到：讀不到時不能把打的標籤當成位址去連（那會是另一台機器）。
    // The host list has to be read: when it can't be, a typed label must not be taken for an address (another machine).
    let hosts = ui::wait(ts!("Reading its LAN hosts"), || api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id"))))?.at("hosts").as_array().cloned().ok_or_else(|| anyhow!(ts!("Telepy's answer has no host list; try again, or update telepy (`telepy update`).")))?;
    let saved_login = |h: &Value| Some(s(h, "username").to_string()).filter(|login| !login.is_empty());
    let to = match named {
        Some((login, host, port)) => match host_for_ssh(&hosts, &host, name).map_err(|e| anyhow!(e))? {
            SshHost::Known(h) => LanHop { address: s(h, "address").to_string(), port: port.unwrap_or_else(|| saved_ssh_port(h)), login: login.or_else(|| saved_login(h)) },
            SshHost::Address(address) => LanHop { address, port: port.unwrap_or(22), login },
        },
        None => {
            let (h, port) = pick_ssh_host(&hosts, t)?;
            // 印出來的寫位址（一定讀得回同一台）；port 跟存的不一樣才寫。/ The printed command writes the address
            // (it always reads back as this host), and the port only when it is not the saved one.
            let text = target::ssh_target_text("", s(&h, "address"), Some(port).filter(|p| *p != saved_ssh_port(&h)));
            say(text.trim_start_matches('/'))?;
            LanHop { address: s(&h, "address").to_string(), port, login: saved_login(&h) }
        }
    };
    if !plain_destination(&to.address) {
        bail!(tr!("'{}' can't be handed to ssh as a host: give the host an address or a plain name (telepy lan ls {name}).", to.address));
    }
    if to.login.as_deref().is_some_and(|login| login.starts_with('-') || login.chars().any(char::is_control)) {
        bail!(tr!("'{}' is not a login ssh can take.", to.login.as_deref().unwrap_or_default()));
    }
    // Apple 的 sshd 收到「轉送到一個名稱」會整條斷線：Mac 裝置後面的主機要用位址。
    // Apple's sshd ends the whole connection when asked to forward to a name: a host behind a Mac needs its address.
    if to.address.parse::<std::net::IpAddr>().is_err() && crate::vpn::device_is_mac(t.at("endpoint").at("facts")) {
        bail!(tr!("{name} is a Mac: Apple's sshd ends the connection when asked to reach a name, so {} has to be written as an address.\n  telepy lan ls {name} shows the addresses.", to.address));
    }
    let p = prepared(api, &device, &device_opts)?;
    let known_hosts = lan_known_hosts(&api.server, p.tunnel_id);
    if let Some(dir) = known_hosts.parent() {
        creds::make_dir(dir).with_context(|| tr!("create {}", dir.display()))?;
    }
    let dest = to.login.as_ref().map_or_else(|| to.address.clone(), |login| format!("{login}@{}", to.address));
    if shell {
        ui::still(&tr!("Connecting to {dest} through {} as {}", p.tunnel, p.account));
    }
    let mut cmd = Command::new("ssh");
    cmd.args(lan_ssh_args(&sshcfg::config_path(&p.file), &p.alias, &sshcfg::config_path(&known_hosts), &extra_opts(&a.opts), &forward_args(a), &to, &a.command));
    hand_over(cmd)
}

pub(crate) fn ssh(api: &Api, a: &SshArgs) -> Result<i32> {
    // 斜線後面是裝置後面的主機：寫得對不對先看（不必問伺服器），然後走自己的路（不用留著的連線）。
    // What follows a slash is a host behind the device: its form is checked first (no server needed), and it goes its
    // own way (without the connection kept between shells).
    // 本來就說得通的字（通道的名稱或帳號裡有 `/`）照舊是那台裝置：後來才有的寫法不能把原本連得到的地方換成別台。其他有 `/`
    // 的字是「裝置後面的主機」（[`keeps_its_slash`]，印指令、Tab、提示問的也是它）。通道、帳號問不到就是
    // 錯誤：「不知道」不能當成「不是」。
    // A word that made sense before (a `/` in the tunnel's name or in the account) stays that device: the spelling that
    // came later must not turn a place that was reached before into another machine. Any other word with a `/` is "a
    // host behind the device" ([`keeps_its_slash`], which printing, Tab and the hint ask as well). Tunnels or accounts
    // that cannot be read are an error: "not known" does not count as "is not".
    if let Some(raw) = a.target.as_deref().filter(|raw| raw.contains('/')) {
        let d = dashboard_with_accounts(api)?;
        if !keeps_its_slash(&d.tunnels, raw, |t, account| has_account(api, t, account))? {
            let behind = raw.split_once('/').map_or("", |(_, rest)| rest);
            match target::ssh_target(raw).map_err(|e| anyhow!(e))? {
                target::SshTarget::Lan { device, login, host, port } => return ssh_lan(api, a, &d.tunnels, &device, behind, Some((login, host, port))),
                target::SshTarget::LanPick(device) => return ssh_lan(api, a, &d.tunnels, &device, behind, None),
                target::SshTarget::Device(_) => {}
            }
        }
    }
    // 要進去打字的（ssh 也這樣分）：一按下去就說正在連到哪裡，ssh 接手之後那句話也還在。
    // For a shell (told apart as ssh does it): where it is going is said at once, and the words stay when ssh takes over.
    let shell = a.command.is_empty() && !a.no_shell && std::io::stdin().is_terminal();
    // 上次留著的那條連線，現在就問它還能不能用：跟問 Telepy 的事同時進行。/ The connection kept from last time is asked now whether it will still do, while Telepy is being asked.
    #[cfg(unix)]
    let kept = if shell { ssh_keep::ahead(api, a) } else { None };
    let _busy = begin(api, "ssh", a.target.as_deref(), &a.opts, if shell { Duration::ZERO } else { ui::SPIN_AFTER }, false)?;
    let prepared = ready(api, "ssh", a.target.as_deref(), &a.opts)?;
    #[cfg(unix)]
    if shell {
        if let Some(cmd) = ssh_keep::shell(api, a, &prepared, kept) {
            return hand_over(cmd);
        }
    }
    let Prepared { file, alias, tunnel, account, .. } = prepared;
    if shell {
        ui::still(&tr!("Connecting to {tunnel} as {account}"));
    }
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
/// 位址與 port 在指令列上怎麼寫（IPv6 加中括號），[`forward::parse_to`] 讀得回來。
/// An address and a port as written on a command line (an IPv6 address in brackets), which [`forward::parse_to`] reads back.
fn destination_text(address: &str, port: u16) -> String {
    if address.contains(':') { format!("[{address}]:{port}") } else { format!("{address}:{port}") }
}

/// 只寫了主機、沒寫 port 的時候轉到哪裡：它的第一個網頁。/ Where it goes when a host is written without a port: its first web page.
fn usual_port(h: &Value) -> Option<u16> {
    h["web"].as_array().and_then(|w| w.first()).and_then(|w| w["port"].as_u64()).and_then(|p| u16::try_from(p).ok())
}

/// `forward` 的選單：Telepy 知道的每一個開著的 port。回傳每一列要轉到哪裡（位址與 port：位址一定讀得回來，標籤不一定）。
/// The menu of `forward`: every open port Telepy knows. Also returns where each row forwards to (address and port: an address always reads back, a label may not).
fn destination_menu(hosts: &[Value], title: String) -> (Vec<(String, u16)>, pick::List) {
    let (to, rows) = destination_rows(hosts);
    let words = pick::Words { title, hint: ts!("type a name, an address or a port"), enter: ts!("forward"), noun: noun::PORT, none_enabled: "" };
    let (hosts, there) = (hosts.to_vec(), to.clone());
    let list = pick::List::new(words, rows).columns(&[ts!("HOST:PORT"), ts!("ADDRESS"), ts!("WHAT")]).read_as(move |typed| destination_named(&hosts, &there, typed));
    (to, list)
}

/// 打在 `forward` 選單上的字說的是哪一列（`to` 的第幾個），跟寫在指令上一樣讀：`<主機>[:port]`；寫了的 port 沒列出來就是不在這裡，不換成它別的 port。沒寫 port 就是指令會去的那一個，指令也不知道的，是它的第一列。
/// 好幾台掃描到同一個名稱的，是第一台有那個 port 的。指令讀不出是哪一台的（名稱裡有冒號），整段當成列上寫的名稱。
/// Which row (its place in `to`) a text typed in the menu of `forward` means, read as in the command: `<host>[:port]`; a port that is written and isn't listed isn't here, and no other port of that host is taken instead. Without a port it is the one a command goes to, or, where a command knows none either, the host's first row.
/// Of several hosts a scan found by one name it is the first that has that port. Where a command can't tell the host (a colon in its name), the whole text is the name a row shows.
fn destination_named(hosts: &[Value], to: &[(String, u16)], typed: &str) -> pick::Read {
    let row = |h: &Value, port: Option<u16>| {
        let of_it = |(address, _): &(String, u16)| address == s(h, "address");
        let at = |port: u16| to.iter().position(|one| of_it(one) && one.1 == port);
        port.map_or_else(|| usual_port(h).and_then(at).or_else(|| to.iter().position(of_it)), at)
    };
    let read = |host: &str, port: Option<u16>| {
        let those = hosts_in_menu(hosts, host);
        (!those.is_empty()).then(|| pick::Read::at(those.iter().find_map(|h| row(h, port))))
    };
    forward::parse_to(typed).ok().and_then(|(host, port)| read(&host, port)).or_else(|| read(typed, None)).unwrap_or(pick::Read::Unknown)
}

/// 選單的列：裝置自己的在最前面，網頁的寫出標題。/ The rows of that menu: the device's own first, a web page with its title.
fn destination_rows(hosts: &[Value]) -> (Vec<(String, u16)>, Vec<pick::Row>) {
    let rank = |h: &Value| if h["own"] == true { 0 } else if h["gateway"] == true { 1 } else if h["missing"] == true { 3 } else { 2 };
    let mut order: Vec<&Value> = hosts.iter().collect();
    order.sort_by_key(|h| rank(h));
    let cell = |text: String| pick::Cell { text, style: color::DIM, right: false };
    let mut out = (Vec::new(), Vec::new());
    for h in order {
        let (address, name) = (s(h, "address"), name_in_menu(h));
        // 沒有位址的主機轉不過去，不列。/ A host without an address can't be forwarded to and isn't listed.
        let ports: Vec<u16> = h["open_ports"].as_array().into_iter().flatten().filter_map(|p| p.as_u64().and_then(|p| u16::try_from(p).ok())).filter(|p| *p > 0 && !address.is_empty()).collect();
        for port in ports {
            let web = h["web"].as_array().into_iter().flatten().find(|w| w["port"].as_u64() == Some(u64::from(port)));
            let what = web.and_then(|w| ["title", "server"].into_iter().map(|k| s(w, k)).find(|x| !x.is_empty())).unwrap_or(if h["own"] == true { ts!("this device") } else { "" });
            let cells = vec![cell(if name == address { String::new() } else { address.to_string() }), cell(what.to_string())];
            out.0.push((address.to_string(), port));
            // 沒有名稱的寫它的位址，照指令的寫法；整個打出來的 port，是真的開著它的那幾列。/ One without a name goes by its address, as a command writes it; a port typed in full is one of the rows that have exactly that.
            let shown = if name == address { destination_text(address, port) } else { format!("{name}:{port}") };
            out.1.push(pick::Row { name: shown, cells, also: vec![destination_text(address, port), port.to_string()], words: vec![what.to_string()], enabled: true, ..pick::Row::default() });
        }
    }
    out
}

/// 沒說要連到哪裡：從 Telepy 知道的 port 裡選；回傳位址與 port。/ Nothing named to reach: one of the ports Telepy knows is picked; returns the address and the port.
fn pick_destination(api: &Api, tunnel: &Value) -> Result<(String, u16)> {
    let hosts = ui::wait(ts!("Reading its LAN hosts"), || api.get(&format!("/api/reverse/server/{}/lan/hosts", tunnel.at("id"))))?.at("hosts").as_array().cloned().unwrap_or_default();
    let (to, list) = destination_menu(&hosts, tr!("Choose what to reach behind {}", name_of(tunnel)));
    if to.is_empty() {
        bail!(tr!("Telepy knows no open port behind {name} yet.\n  Name what to reach (telepy forward {name} localhost:8080), or scan first: telepy lan scan {name}", name = name_of(tunnel)));
    }
    let at = pick::pick_from(list)?;
    to.get(at).cloned().ok_or_else(|| pick::Cancelled.into())
}

pub(crate) fn forward_cmd(api: &Api, a: &ForwardArgs) -> Result<i32> {
    // 從選單選來的：設定頁定下來的參數。/ Come here through a menu: the arguments the settings page settled.
    let chosen;
    let mut a = a;
    // 打的目的地先看寫得對不對：這不必問伺服器。/ A destination that was typed is checked for its form first: that takes no server.
    let typed_to = a.to.as_deref().map(forward::parse_to).transpose().map_err(|e| anyhow!(e))?;
    let _busy = begin(api, "forward", a.target.as_deref(), &a.opts, ui::SPIN_AFTER, false)?;
    let d = dashboard(api)?;
    // 沒說哪一台、沒說要連到哪裡：選（`parse` 只在能問的時候才讓它們空著），都定了才印一次完整的指令。
    // No device named, nothing named to reach: picked (`parse` lets them be missing only where asking is possible), and
    // the full command is printed once, when both are settled.
    let device = match &a.target {
        // 還要選連到哪裡的話，先把帳號定下來（好幾個、沒有預設就問）：不然選完才發現連不進去。
        // When what to reach is still to be picked, the account is settled first (asked when there are several and no
        // default): otherwise the pick would be made before finding out there is no way in.
        Some(named) if typed_to.is_none() => choose::with_account_unsaid(api, Device::typed(&d.tunnels, named)?)?,
        Some(named) => Device::typed(&d.tunnels, named)?,
        None => choose::device_unsaid(api, &d, &["forward"], choose::For::Connect, true)?,
    };
    let t = &device.tunnel;
    let (host, port) = match typed_to {
        Some((raw_host, raw_port)) => {
            // 區網主機表裡的名字 → 位址；沒給 port 就用它第一個網頁 port。/ A LAN host's name → its address; its first web port by default.
            let (host, known_web) = if forward::is_device_itself(&raw_host) {
                (raw_host.clone(), None)
            } else {
                let hosts = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id"))).ok().and_then(|v| v.at("hosts").as_array().cloned()).unwrap_or_default();
                match find_host(&hosts, &raw_host) {
                    Some(h) => (s(h, "address").to_string(), usual_port(h)),
                    None => (raw_host.clone(), None),
                }
            };
            let port = raw_port.or(known_web).ok_or_else(|| anyhow!(tr!("No port given and no web port known for '{raw_host}' behind {}. Write it as {raw_host}:<port>.", name_of(t))))?;
            (host, port)
        }
        // 選出來的：位址與 port 都定了，不必再查一次主機表。/ Picked: the address and the port are settled, with no second look at the host list.
        None => loop {
            let (address, port) = pick_destination(api, t)?;
            let typed = a.target.as_deref();
            let first = [choose::Said::Device(&device, typed), choose::Said::Word(destination_text(&address, port))];
            // Esc 回來再選一次要連到哪裡。/ Esc comes back to picking what to reach.
            if let Some(cmd) = ready::settle(&d.tunnels, &["forward"], typed, &first, &format!("{} › {}", name_of(t), destination_text(&address, port)), ready::forward(a, port))? {
                if let Cmd::Forward(settled) = cmd {
                    chosen = settled;
                    a = &chosen;
                }
                break (address, port);
            }
        },
    };
    let local = match a.local {
        Some(p) => {
            if std::net::TcpListener::bind(("127.0.0.1", p)).is_err() {
                bail!(tr!("Port {p} on this computer is in use. Pick another with --local, or leave it out."));
            }
            p
        }
        None => forward::local_candidates(port)
            .into_iter()
            .find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
            .or_else(|| std::net::TcpListener::bind(("127.0.0.1", 0)).ok().and_then(|l| l.local_addr().ok()).map(|a| a.port()))
            .ok_or_else(|| anyhow!(ts!("No free local port found.")))?,
    };
    let (file, alias) = prepare_ssh(api, &device, &a.opts)?;
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-L"]).arg(forward::local_spec(local, &host, port));
    cmd.args(extra_opts(&a.opts)).arg(&alias);
    let mut child = cmd.spawn().with_context(|| ts!("cannot run ssh (is OpenSSH installed?)"))?;
    // 本機 port 接得通 = 轉好了（ssh 起不來就說它怎麼結束的）。/ The local port answering = forwarding (or say how ssh ended).
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            bail!(tr!("ssh ended before the forward was up ({status}). Run with --ssh-opt -v to see why."));
        }
        if std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], local)), std::time::Duration::from_millis(300)).is_ok() {
            break;
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            bail!(ts!("The forward did not come up within 30 seconds."));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let shown = forward::local_url(port, local, a.https).unwrap_or_else(|| format!("localhost:{local}"));
    let target_text = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    outln!("{shown}");
    if ui::human_err() {
        ui::say(ui::Mark::Ok, &tr!("Forwarding {shown} → {target_text} behind {}", name_of(t)));
        ui::hint(ts!("Press Ctrl+C to stop."));
    } else {
        eoutln!("Forwarding {shown} → {target_text} behind {}. Press Ctrl+C to stop.", name_of(t));
    }
    if a.open {
        match forward::local_url(port, local, a.https) {
            Some(url) => {
                if let Err(e) = open_in_browser(&url) {
                    ui::say(ui::Mark::Warn, &tr!("Could not open a browser ({e}); open {url} yourself."));
                }
            }
            None => ui::say(ui::Mark::Off, &tr!("Port {port} is not a known web port, so nothing was opened (add --https or open it yourself).")),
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
        Err(std::io::Error::other(ts!("no browser opener worked")))
    }
}

pub(crate) fn scp(api: &Api, a: &ScpArgs) -> Result<i32> {
    let remote: Vec<(usize, String, String)> = a.paths.iter().enumerate().filter_map(|(i, p)| target::parse_remote(p).map(|(t, path)| (i, t, path))).collect();
    let Some((_, tgt, _)) = remote.first() else { bail!(ts!("Write the remote side as <tunnel>[@account]:<path>.")) };
    if remote.iter().any(|(_, t, _)| t != tgt) {
        bail!(ts!("All remote paths must be on the same tunnel and account."));
    }
    let _busy = begin(api, "scp", Some(tgt), &a.opts, ui::SPIN_AFTER, false)?;
    let (file, alias) = prepare_ssh(api, &Device::typed(&dashboard(api)?.tunnels, tgt)?, &a.opts)?;
    let extra = extra_opts(&a.opts);
    let mut cmd = Command::new("scp");
    // 在終端機上、單純的上傳或下載：telepy 自己傳，畫一個總進度。其他的照舊換成系統的 `scp`。
    // On a terminal, a plain upload or download: telepy copies by itself with one overall progress. Everything else goes to the system's `scp` as before.
    let on_device: Vec<bool> = (0..a.paths.len()).map(|i| remote.iter().any(|(j, _, _)| *j == i)).collect();
    if let Some(way) = route::way(&on_device).filter(|_| scp_shows_progress(&extra)) {
        let bare = |i: usize, typed: &String| remote.iter().find(|(j, _, _)| *j == i).map_or_else(|| typed.clone(), |(_, _, path)| path.clone());
        let mut froms: Vec<String> = a.paths.iter().enumerate().map(|(i, typed)| bare(i, typed)).collect();
        let to = froms.pop().unwrap_or_default();
        let folders = if a.recursive { xfer::list::Folders::Followed } else { xfer::list::Folders::No };
        let job = xfer::Job { tool: xfer::Tool::Scp, way, folders, keep: false, device: tgt.clone(), place: Default::default(), froms, to };
        match xfer::run(&job, sftp_over_ssh(&file, &alias, &extra))? {
            xfer::End::Code(code) => return Ok(code),
            xfer::End::NoSftp => {
                without_sftp(remote.iter().map(|(_, _, path)| path.as_str()))?;
                cmd.arg("-O");
            }
        }
    }
    cmd.arg("-F").arg(&file).args(extra);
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

/// 有人在看，那個終端機也畫得出來：兩條輸出都接著它、吃控制碼、是 UTF-8。/ Somebody is watching, on a terminal that can show it: both outputs go to it, it takes control codes, it is UTF-8.
fn shows_progress() -> bool {
    ui::human_err() && std::io::stdout().is_terminal() && std::io::stderr().is_terminal() && color::escapes(color::Stream::Err) && !crate::lang::Terminal::here().other_charset()
}

/// 再加上：`--ssh-opt` 的意思 `ssh` 跟 `scp` 一樣，`ssh` 也問得到密碼。/ And besides: `--ssh-opt` means the same to `ssh` and `scp`, and `ssh` can ask for a password.
fn scp_shows_progress(extra: &[String]) -> bool {
    shows_progress() && route::same_for_both(extra) && xfer::link::may_ask()
}

/// 系統的 ssh，登入後打開裝置的 SFTP。前面那幾個是系統的 `scp` 自己也會加的：不轉發 agent、不開轉發、不要 tty；再加上不當
/// 共用連線的主人，那樣它傳完也不會走。ssh 用先看到的那個值，所以斷線多久才算的那個放在使用者的後面。
/// The system's ssh, opening the device's SFTP once signed in. The first few are what the system's `scp` adds as well: no
/// agent, no forwards, no tty; and it never becomes the master of a shared connection, which would stay after the copy.
/// ssh takes the first value it sees, so how soon a dead connection is noticed comes after the user's own.
fn sftp_over_ssh(file: &Path, alias: &str, extra: &[String]) -> Command {
    let mut ssh = Command::new("ssh");
    ssh.args(["-x", "-oPermitLocalCommand=no", "-oClearAllForwardings=yes", "-oRequestTTY=no", "-oForwardAgent=no", "-oControlMaster=no"]);
    ssh.args(extra).args(["-o", "ServerAliveInterval=15"]).arg("-F").arg(file).args(["-s", alias, "sftp"]);
    ssh
}

/// 裝置沒有 SFTP：能不能改用 `scp` 的舊協定。那個協定讓裝置的 shell 讀路徑，所以只有普通字元的路徑才自動換。
/// The device has no SFTP: whether `scp`'s older protocol may take over. That one lets the device's shell read the path, so only paths of plain characters are handed to it.
fn without_sftp<'a>(mut paths: impl Iterator<Item = &'a str>) -> Result<()> {
    if !paths.all(route::plain_for_a_shell) {
        bail!(ts!("This device has no SFTP, which telepy scp copies with.\n  scp's older protocol would let the device's shell read the path, and this one has characters a shell takes differently. Rename it, or copy it with telepy ssh and tar."));
    }
    // 舊的 `scp` 不認得 `-O`（也用不著：它本來就只會那個協定）。/ An old `scp` doesn't know `-O` (nor needs it: that protocol is all it speaks).
    let knows = Command::new("scp").arg("-O").stdin(std::process::Stdio::null()).output().is_ok_and(|out| !String::from_utf8_lossy(&out.stderr).contains("option -- "));
    if !knows {
        bail!(ts!("This device has no SFTP, which telepy scp copies with.\n  Run it again with --plain: this computer's scp speaks the older protocol by itself."));
    }
    ui::say(ui::Mark::Warn, ts!("This device has no SFTP, so the system's scp copies with its older protocol. You may be asked for the password again."));
    Ok(())
}

pub(crate) fn rsync(api: &Api, a: &RsyncArgs) -> Result<i32> {
    let (tgt, remotes) = rsync::remotes(&a.args)?;
    let opts = SshOpts { identity: a.identity.clone(), ssh_opt: a.ssh_opt.clone(), via: a.via.clone(), fallback: a.fallback.clone(), no_check: a.no_check };
    let _busy = begin(api, "rsync", Some(&tgt), &opts, ui::SPIN_AFTER, false)?;
    let (file, alias) = prepare_ssh(api, &Device::typed(&dashboard(api)?.tunnels, &tgt)?, &opts)?;
    let argv = rsync::argv(&a.args, &remotes, &file, &alias, &extra_opts(&opts));
    // 在終端機上、沒有要自己看 rsync 的進度：讀它說的數字，畫一個總進度。其他的照舊直接變成 rsync。
    // On a terminal, without rsync's own progress asked for: its numbers are read and one overall progress is drawn. Everything else becomes rsync as before.
    if let Some(asked) = rsync::asked(&a.args).filter(|_| cfg!(unix) && shows_progress() && ui::in_front()) {
        if let Some(kind) = rsync::installed() {
            return rsync::run(kind, asked, &argv);
        }
    }
    let mut cmd = Command::new("rsync");
    cmd.args(argv);
    hand_over_to(cmd, Tool::Rsync)
}

pub(crate) fn sftp(api: &Api, a: &SftpArgs) -> Result<i32> {
    let extra = extra_opts(&a.opts);
    // 有人在終端機上打字：telepy 自己的提示。指令從管線或檔案來的照舊是系統的 `sftp`。/ Somebody types on a terminal: telepy's own prompt. Commands from a pipe or a file go to the system's `sftp` as before.
    let prompt = std::io::stdin().is_terminal() && scp_shows_progress(&extra);
    // 跟 `ssh` 開 shell 一樣：一按下去就說正在連到哪裡，登入的時候那句話也還在。/ As for a shell with `ssh`: where it is going is said at once, and the words stay during the sign-in.
    let _busy = begin(api, "sftp", a.target.as_deref(), &a.opts, if prompt { Duration::ZERO } else { ui::SPIN_AFTER }, false)?;
    let Prepared { file, alias, tunnel, account, .. } = ready(api, "sftp", a.target.as_deref(), &a.opts)?;
    // 連線的時候被 `Ctrl+Z` 停住、`bg` 放到背景的不算：那裡沒辦法把終端機借給 ssh 問密碼，`fg` 之後也沒有人會再問。系統的 `sftp` 自己會等到 `fg`。
    // Not one that was stopped with `Ctrl+Z` while connecting and sent to the background: ssh could not be lent the terminal there to ask for a password on, and nobody would ask again after the `fg`. The system's `sftp` waits for that by itself.
    if prompt && ui::in_front() {
        ui::still(&tr!("Connecting to {tunnel} as {account}"));
        // 從清單選的：連帳號一起寫，跟選完印的那行指令一樣。/ Picked from the list: with the account, as in the command that is printed after a pick.
        let typed = choose::shell_word(&a.target.clone().unwrap_or_else(|| format!("{tunnel}@{account}")));
        return crate::sftp::run(&crate::sftp::To { device: tunnel, account, typed }, sftp_over_ssh(&file, &alias, &extra));
    }
    let mut cmd = Command::new("sftp");
    cmd.arg("-F").arg(&file).args(extra).arg(&alias);
    hand_over(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `keys check` 看不到連線自己指定的那一把，所以這時候的說明要說是哪個檔（[`keys::Ran::Connect`]）。
    /// `keys check` doesn't see a key the connection named, so what is said then names its file ([`keys::Ran::Connect`]).
    #[test]
    fn a_connection_that_names_its_key_is_told_from_the_others() {
        let with = |ssh_opt: &[&str]| SshOpts { ssh_opt: ssh_opt.iter().map(|o| o.to_string()).collect(), ..Default::default() };
        assert!(names_a_key(&SshOpts { identity: Some("/keys/work".into()), ..Default::default() }));
        for (opts, named) in [
            (&[][..], false),
            (&["-o ServerAliveInterval=30", "-p 2222"], false),
            (&["-o IdentitiesOnly=yes"], false),
            (&["-i /keys/work"], true),
            (&["-o BatchMode=yes", "-i/keys/work"], true),
            (&["-o IdentityFile=/keys/work"], true),
            (&["-oidentityfile=/keys/work"], true),
        ] {
            assert_eq!(names_a_key(&with(opts)), named, "{opts:?}");
        }
    }

    /// 經裝置到區網主機的參數：最外面不讀設定檔，裝置那一段在 ProxyCommand 裡；去哪裡、port、登入、怎麼過去都是 Telepy
    /// 的 `-o`、排在使用者的前面（ssh 留第一個），`-F none` 在最後（`-F` 留最後一個）。真的改不了路，是實驗室測試
    /// `ssh_reaches_a_host_behind_the_device` 用真的 ssh 驗的；這裡只看順序。
    /// The arguments to a LAN host through the device: the outer ssh reads no config and the device's hop is in the
    /// ProxyCommand; where to, the port, the login and the way there are Telepy's `-o`, ahead of the user's (ssh keeps
    /// the first), with `-F none` last (the last `-F` counts). That it really cannot be rerouted is what the lab test
    /// `ssh_reaches_a_host_behind_the_device` checks with a real ssh; this one looks at the order only.
    #[test]
    fn the_last_hop_reads_no_config_and_cannot_be_rerouted() {
        let words = |v: &[&str]| v.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let to = LanHop { address: "192.168.1.9".into(), port: 2222, login: Some("admin".into()) };
        let extra = words(&["-o", "ProxyCommand=nc evil 22", "-F", "/tmp/mine", "-i", "/keys/nas"]);
        let got = lan_ssh_args("\"/home/a b/.ssh/telepy/box-1a2b.conf\"", "none", "/home/a/.ssh/telepy/lan/0f/7.known_hosts", &extra, &words(&["-L", "8080:localhost:80"]), &to, &words(&["uptime"]));
        let want = [
            "-o",
            "ProxyCommand=ssh -F \"/home/a b/.ssh/telepy/box-1a2b.conf\" -W \"[%h]:%p\" -- none",
            "-o",
            "UserKnownHostsFile=/home/a/.ssh/telepy/lan/0f/7.known_hosts",
            "-o",
            &format!("GlobalKnownHostsFile={nowhere}"),
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "HostName=192.168.1.9",
            "-o",
            "Port=2222",
            "-l",
            "admin",
            "-o",
            "ProxyCommand=nc evil 22",
            "-F",
            "/tmp/mine",
            "-i",
            "/keys/nas",
            "-L",
            "8080:localhost:80",
            "-F",
            "none",
            "-S",
            "none",
            "--",
            "192.168.1.9",
            "uptime",
        ];
        assert_eq!(got, want);
        // 沒有登入帳號就不寫 `-l`（ssh 自己的預設，或使用者在 `--ssh-opt` 寫的）。/ Without a login no `-l` is written (ssh's own default, or the user's in `--ssh-opt`).
        let plain = lan_ssh_args("c", "box", "k", &[], &[], &LanHop { address: "fd00::1".into(), port: 22, login: None }, &[]);
        assert_eq!(plain[10..], words(&["-o", "HostName=fd00::1", "-o", "Port=22", "-F", "none", "-S", "none", "--", "fd00::1"])[..]);
        // 有空白或 `#` 的登入帳號原封不動交給 ssh（一個參數）。/ A login with a blank or a `#` reaches ssh as it is (one argument).
        let odd = lan_ssh_args("c", "box", "k", &[], &[], &LanHop { address: "10.0.0.9".into(), port: 22, login: Some("Alice Smith #1".into()) }, &[]);
        assert_eq!(odd[14..16], words(&["-l", "Alice Smith #1"])[..]);
    }

    /// 原本就說得通的字照舊是那台裝置：名稱裡有 `/` 的通道，帳號裡有 `/` 的帳號。答案就是指令解析通道的答案；帳號只在
    /// 要靠它才分得出來時才問，問不到是錯誤，不是「沒有」。
    /// A word that already named a device stays that device: a tunnel with a `/` in its name, an account with one. The
    /// answer is the one the commands' own resolver gives. The accounts are asked about only where that decides it, and
    /// when they can't be read that is an error, not a no.
    #[test]
    fn a_word_that_already_names_a_device_keeps_its_slash() {
        let tunnel = |id: i64, name: &str| json!({ "id": id, "host_friendly_name": name });
        let tunnels = [tunnel(1, "box"), tunnel(2, "lab/nas"), tunnel(3, "pi/nas"), tunnel(4, "box/192.168.1.20")];
        for (word, is, asks) in [
            ("lab/nas", true, None),
            ("lab/nas@pi", true, None),
            ("pi@lab/nas", true, None),
            ("lab/nas@team/user", true, None),
            ("box/192.168.1.20", true, None),
            ("box@team/user", true, Some("team/user")),
            ("team/user@box", true, Some("team/user")),
            ("box@team/other", false, Some("team/other")),
            // 兩條都對得上時，指令選左邊那條（box），所以這是「box 的帳號 pi、後面的主機 nas」。
            // Where two fit the commands take the left one (box), so this is "the host nas behind box as pi".
            ("box@pi/nas", false, Some("pi/nas")),
            ("box@pi/192.168.1.9", false, Some("pi/192.168.1.9")),
            ("box/nas", false, None),
            ("lab/nas2", false, None),
            ("box", false, None),
            ("nosuch/x", false, None),
        ] {
            let mut asked = None;
            let known = |t: &Value, account: &str| -> Result<bool> {
                asked = Some(account.to_string());
                Ok(name_of(t) == "box" && account == "team/user")
            };
            assert_eq!(keeps_its_slash(&tunnels, word, known).unwrap(), is, "{word}");
            assert_eq!(asked.as_deref(), asks, "{word}: asked about an account only where that decides it");
            assert_eq!(keeps_its_slash(&tunnels, word, |_, _| bail!("no answer")).is_err(), asks.is_some(), "{word}: not known is not a no");
        }
        assert!(!keeps_its_slash(&[tunnel(1, "box"), tunnel(2, "nas")], "box/nas", |_, _| Ok(true)).unwrap(), "names without a slash never take one");
        assert!(keeps_its_slash(&[tunnel(1, "box")], "@team/user", |_, account| Ok(account == "team/user")).unwrap(), "the only tunnel in sight needs no name");
    }

    #[test]
    fn a_destination_is_an_address_or_a_plain_name_and_lan_keys_have_their_own_place() {
        for (address, ok) in [("192.168.1.9", true), ("fd00::1", true), ("nas.lan", true), ("my_nas-2", true), ("", false), ("-oProxyCommand=x", false), ("nas;id", false), ("$(id)", false), ("nas lan", false), ("a\"b", false), ("ü.lan", false), ("1.2", false), ("42", false), ("0x1F", false), ("10.0.0.300", false), ("1.0x2", false), ("n1.lan", true), ("0xnas.lan", true), ("10.lan", true)] {
            assert_eq!(plain_destination(address), ok, "{address:?}");
        }
        // 照伺服器與通道分開，而且不在裝置那個檔的名稱空間裡（那個檔每次重寫）。
        // Apart by server and by tunnel, and outside the name space of the device's own file (rewritten each time).
        let (a, b, c) = (lan_known_hosts("https://telepy.example", 7), lan_known_hosts("https://lan-telepy.example", 7), lan_known_hosts("https://telepy.example", 8));
        assert!(a != b && a != c && a.parent() != b.parent() && a.parent() == c.parent(), "{a:?} {b:?} {c:?}");
        let (_, device_file) = files_for("https://lan-telepy.example", 7, "box", "pi", &SshOpts { identity: None, ssh_opt: Vec::new(), via: "auto".into(), fallback: None, no_check: false });
        assert!(a.parent().and_then(|d| d.parent()) != device_file.parent() && a.file_name() == Some(std::ffi::OsStr::new("7.known_hosts")), "{a:?} {device_file:?}");
    }

    #[test]
    fn the_forward_menu_lists_every_known_port_and_forwards_to_its_address() {
        let hosts = [
            json!({ "id": 3, "address": "192.168.1.20", "label": "nas", "open_ports": [22, 5000], "web": [{ "port": 5000, "title": "Synology DSM" }] }),
            json!({ "id": 2, "address": "192.168.1.5", "label": "", "hostname": "", "open_ports": [8080, 9090], "own": true, "web": [{ "port": 8080, "title": "", "server": "nginx" }, { "port": 9090, "title": "Grafana" }] }),
            json!({ "id": 4, "address": "192.168.1.30", "label": "quiet", "open_ports": [] }),
            json!({ "id": 5, "address": "", "label": "nowhere", "open_ports": [80] }),
            json!({ "id": 6, "address": "fd00::9", "label": "six", "open_ports": [443, 70000, 0] }),
        ];
        let (to, rows) = destination_rows(&hosts);
        let to: Vec<String> = to.iter().map(|(address, port)| destination_text(address, *port)).collect();
        // 裝置自己的在最前面；沒有開著的 port、沒有位址的主機不列；不是 port 的數字不列；IPv6 加中括號。
        // The device's own first; a host with no open port or no address isn't listed, nor a number that is no port; IPv6 goes in brackets.
        assert_eq!(to, ["192.168.1.5:8080", "192.168.1.5:9090", "192.168.1.20:22", "192.168.1.20:5000", "[fd00::9]:443"]);
        let seen: Vec<(&str, &str, &str)> = rows.iter().map(|r| (r.name.as_str(), r.cells[0].text.as_str(), r.cells[1].text.as_str())).collect();
        assert_eq!(seen[..4], [("192.168.1.5:8080", "", "nginx"), ("192.168.1.5:9090", "", "Grafana"), ("nas:22", "192.168.1.20", ""), ("nas:5000", "192.168.1.20", "Synology DSM")]);
        assert_eq!(rows.iter().map(|r| r.also[0].clone()).collect::<Vec<_>>(), to, "the address finds it too where the row is called by its label");
        assert_eq!(rows[3].words, ["Synology DSM"]);
        // 印出來的寫法 `forward` 自己讀得回同一個位址與 port。/ What is printed reads back in `forward` itself as the same address and port.
        for ((address, port), text) in destination_rows(&hosts).0.iter().zip(&to) {
            assert_eq!(forward::parse_to(text), Ok((address.clone(), Some(*port))), "{text}");
        }
        assert!(destination_rows(&[]).1.is_empty());
    }

    /// 一列寫的就是打得出來的：整個打出來就是那一列。沒有名稱的 IPv6 主機照指令的寫法加中括號，不然 `fd00::1:22` 會讀成另一台的位址；名稱裡有冒號的、大小寫不同的，也是它平常那個 port。
    /// 整個打出來的 port，是真的開著它的那一列。/ What a row says can be typed: in full it is that row. An IPv6 host without a name has its brackets, as in a command, since `fd00::1:22` would read as another host's address; a name with a colon in it, or in another case, goes to its usual port as well.
    /// A port typed in full is a row that has exactly that one.
    #[test]
    fn a_row_of_the_forward_menu_can_be_typed_as_it_is_shown() {
        let hosts = [
            json!({ "id": 1, "address": "fd00::1", "label": "", "open_ports": [22, 8443], "web": [] }),
            json!({ "id": 2, "address": "fd00::1:22", "label": "", "open_ports": [443], "web": [{ "port": 443 }] }),
            json!({ "id": 3, "address": "192.168.1.3", "label": "Café", "open_ports": [22, 443], "web": [{ "port": 443 }] }),
            json!({ "id": 4, "address": "192.168.1.4", "label": "Office: NAS", "open_ports": [22, 5000], "web": [{ "port": 5000 }] }),
            json!({ "id": 5, "address": "192.168.1.5", "label": "", "hostname": "tv", "open_ports": [80, 8080], "web": [] }),
        ];
        let took = |typed: &str| {
            let (to, list) = destination_menu(&hosts, String::new());
            pick::taken(list, typed).map_or("-".to_string(), |at| destination_text(&to[at].0, to[at].1))
        };
        let (to, rows) = destination_rows(&hosts);
        for ((address, port), row) in to.iter().zip(&rows) {
            assert_eq!(took(&row.name), destination_text(address, *port), "{}", row.name);
        }
        assert_eq!([&rows[0].name, &rows[2].name, &rows[3].name], ["[fd00::1]:22", "[fd00::1:22]:443", "Café:22"]);
        for (typed, want) in [("CAFÉ", "192.168.1.3:443"), ("office: nas", "192.168.1.4:5000"), ("80", "192.168.1.5:80"), ("443", "[fd00::1:22]:443"), ("8443", "[fd00::1]:8443"), ("fd00::1:22", "[fd00::1:22]:443")] {
            assert_eq!(took(typed), want, "{typed}");
        }
    }

    /// 打得出來的每一段字都打一次：`<主機>[:port]` 裡的主機是指令認得的（編號不算），選單上就去同一台、寫了的那個 port，沒有那一列就什麼都不拿。
    /// 指令不認得、但選單上叫那個名稱的（掃描到的），就是其中有那個 port 的第一台，一字不差的先。
    /// Every text that can be typed is typed once: when the host in `<host>[:port]` is one the command knows (not by its id), the menu goes to that host and the port that was written, and takes nothing when there is no such row.
    /// When the command doesn't know it, but the menu calls some hosts that (a name a scan found), it is the first of those that has the port, one called that to the letter before the rest.
    #[test]
    fn no_destination_is_taken_for_another() {
        let hosts = [
            json!({ "id": 80, "address": "192.168.1.2", "label": "nas", "hostname": "tower", "open_ports": [22, 8022], "web": [] }),
            json!({ "id": 2, "address": "192.168.1.20", "label": "nas-old", "open_ports": [22, 80], "web": [{ "port": 80 }] }),
            json!({ "id": 3, "address": "192.168.1.3", "label": "TV", "open_ports": [443], "web": [{ "port": 443 }] }),
            json!({ "id": 4, "address": "192.168.1.4", "label": "", "hostname": "tv", "open_ports": [22] }),
            json!({ "id": 5, "address": "192.168.1.5", "label": "quiet", "open_ports": [] }),
            json!({ "id": 6, "address": "192.168.1.6", "label": "quiet-2", "open_ports": [22] }),
            json!({ "id": 7, "address": "fd00::1", "label": "six", "open_ports": [22, 443], "web": [{ "port": 443 }] }),
            json!({ "id": 22, "address": "192.168.1.8", "label": "443", "open_ports": [53] }),
            json!({ "id": 9, "address": "192.168.1.9", "label": "", "hostname": "Pi", "open_ports": [] }),
            json!({ "id": 10, "address": "192.168.1.10", "label": "", "hostname": "pi-4", "open_ports": [22, 80], "web": [{ "port": 80 }] }),
            json!({ "id": 11, "address": "192.168.1.11", "label": "", "hostname": "Pi", "open_ports": [22, 80], "web": [{ "port": 80 }] }),
            json!({ "id": 12, "address": "192.168.1.12", "label": "", "hostname": "pi", "open_ports": [22, 443], "web": [{ "port": 443 }] }),
        ];
        let text = |h: &Value, key: &str| h[key].as_str().unwrap_or_default().to_string();
        let each = |h: &Value| {
            let hosts = [text(h, "address"), format!("[{}]", text(h, "address")), text(h, "label"), text(h, "hostname")].into_iter().filter(|n| !n.is_empty() && n != "[]");
            hosts.flat_map(|host| ["", ":22", ":80", ":8022", ":443", ":9"].map(|port| format!("{host}{port}"))).collect::<Vec<_>>()
        };
        let names: Vec<String> = hosts.iter().flat_map(each).collect();
        for typed in pick::every_text(&names) {
            let Ok((name, port)) = forward::parse_to(&typed) else { continue };
            let goes = |h: &Value| {
                let open: Vec<u64> = h["open_ports"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
                let at = match port {
                    Some(port) => Some(u64::from(port)).filter(|port| open.contains(port)),
                    None => h["web"][0]["port"].as_u64().or(open.first().copied()),
                };
                at.map(|port| destination_text(&text(h, "address"), u16::try_from(port).unwrap()))
            };
            let known: Vec<&Value> = find_host(&hosts, &name).filter(|h| h["id"].to_string() != name || text(h, "label") == name).into_iter().collect();
            let shown = |same: &dyn Fn(&str) -> bool| hosts.iter().filter(|h| same(name_in_menu(h))).collect::<Vec<_>>();
            let called = [shown(&|n| n == name), shown(&|n| n != name && n.to_lowercase() == name.to_lowercase())].concat();
            let those = if known.is_empty() { called } else { known };
            if those.is_empty() {
                continue;
            }
            let want = those.into_iter().find_map(goes).unwrap_or("-".to_string());
            let (to, list) = destination_menu(&hosts, String::new());
            let took = pick::taken(list, &typed).map_or("-".to_string(), |at| destination_text(&to[at].0, to[at].1));
            assert_eq!(took, want, "{typed:?}");
        }
    }

    /// 打的字照指令的讀法：位址或標籤，加不加 port 都行，不會是長得像的另一台。沒寫 port 就是指令會去的那一個；沒有網頁的，是它的第一個 port。
    /// 列上寫著的掃描到的名稱也叫得到它，但標籤先；好幾台掃描到同一個名稱的，是有那個 port 的那一台。數字說的是 port，不是主機的編號。
    /// What is typed is read as the command reads it: an address or a label, with a port or without, and never another host that looks like it. Without a port it is the one a command goes to, or, where there is no web page, the host's first port.
    /// The name a scan found means its host too where the row shows it, but a label goes first, and of several hosts found by one name it is the one that has the port; a number means a port, not a host's id.
    #[test]
    fn what_is_typed_in_the_forward_menu_is_that_host() {
        let hosts = [
            json!({ "id": 1, "address": "192.168.1.20", "label": "nas-old", "open_ports": [22, 5000], "web": [{ "port": 5000 }] }),
            json!({ "id": 2, "address": "192.168.1.2", "label": "nas", "open_ports": [22, 8022], "web": [] }),
            json!({ "id": 3, "address": "192.168.1.30", "label": "", "open_ports": [443], "web": [{ "port": 443 }] }),
            json!({ "id": 4, "address": "192.168.1.3", "label": "", "open_ports": [22, 23], "web": [] }),
            json!({ "id": 5, "address": "192.168.1.41", "label": "", "hostname": "pi-old", "open_ports": [22] }),
            json!({ "id": 6, "address": "192.168.1.42", "label": "", "hostname": "pi", "open_ports": [22, 8080], "web": [{ "port": 8080 }] }),
            json!({ "id": 7, "address": "192.168.1.50", "label": "", "hostname": "tv", "open_ports": [22] }),
            json!({ "id": 8, "address": "192.168.1.51", "label": "TV", "hostname": "lounge", "open_ports": [22, 443], "web": [{ "port": 443 }] }),
            json!({ "id": 9, "address": "fd00::1", "label": "", "open_ports": [22, 443], "web": [{ "port": 443 }] }),
            json!({ "id": 443, "address": "192.168.1.60", "label": "cam", "open_ports": [554] }),
            json!({ "id": 11, "address": "192.168.1.61", "label": "", "hostname": "Hub", "open_ports": [81] }),
            json!({ "id": 12, "address": "192.168.1.62", "label": "", "hostname": "hub", "open_ports": [82] }),
            json!({ "id": 13, "address": "192.168.1.70", "label": "", "hostname": "raspberrypi", "open_ports": [] }),
            json!({ "id": 14, "address": "192.168.1.71", "label": "", "hostname": "raspberrypi", "open_ports": [22], "web": [] }),
            json!({ "id": 15, "address": "192.168.1.72", "label": "", "hostname": "raspberrypi", "open_ports": [22, 8080], "web": [{ "port": 8080 }] }),
            json!({ "id": 10, "address": "", "label": "nowhere", "open_ports": [80] }),
        ];
        for (typed, want) in [
            ("192.168.1.20", "192.168.1.20:5000"),
            ("nas-old", "192.168.1.20:5000"),
            ("192.168.1.20:22", "192.168.1.20:22"),
            ("192.168.1.2", "192.168.1.2:22"),
            ("nas", "192.168.1.2:22"),
            ("nas:8022", "192.168.1.2:8022"),
            ("192.168.1.3", "192.168.1.3:22"),
            ("pi", "192.168.1.42:8080"),
            ("PI:22", "192.168.1.42:22"),
            ("pi-old", "192.168.1.41:22"),
            ("tv", "192.168.1.51:443"),
            ("tv:22", "192.168.1.51:22"),
            ("192.168.1.50", "192.168.1.50:22"),
            ("fd00::1", "[fd00::1]:443"),
            ("[fd00::1]", "[fd00::1]:443"),
            ("[fd00::1]:22", "[fd00::1]:22"),
            ("443", "192.168.1.30:443"),
            ("cam", "192.168.1.60:554"),
            ("Hub", "192.168.1.61:81"),
            ("hub", "192.168.1.62:82"),
            ("HUB", "192.168.1.61:81"),
            ("hub:81", "192.168.1.61:81"),
            ("raspberrypi", "192.168.1.71:22"),
            ("raspberrypi:22", "192.168.1.71:22"),
            ("raspberrypi:8080", "192.168.1.72:8080"),
            ("raspberrypi:9", "-"),
            ("lounge", "-"),
            ("nowhere", "-"),
            // 認得的主機，寫了的 port 不在清單上：不拿它別的 port，也不拿名稱更像的另一台。/ A host that is known, with a port that isn't listed: not another port of it, nor another host whose name is closer.
            ("nas:80", "-"),
            ("tv:80", "-"),
            ("tv:4", "-"),
        ] {
            let (to, list) = destination_menu(&hosts, String::new());
            let took = pick::taken(list, typed).map_or("-".to_string(), |at| destination_text(&to[at].0, to[at].1));
            assert_eq!(took, want, "{typed}");
        }
    }
}
