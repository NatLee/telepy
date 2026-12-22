//! `telepy` 的指令列定義（clap）：`Cli`、`command()` 與子指令的列舉 `Cmd`。這些 doc comment 就是 `--help` 的文字，
//! 子指令照宣告的順序印。各子指令的參數在旁邊：`local.rs`（這台電腦上的：VPN、代理、carrier、補完、範例、移除、更新）、
//! `connect.rs`（登入、列表、ssh / scp / rsync / forward / sftp、config、exec、cp）、`manage.rs`（金鑰、session、錄影、
//! 片段、browse、lan、api）。`password`、`mfa`、`admin` 的參數在 `account.rs`、`admin_users.rs`。
//! telepy's command line (clap): `Cli`, `command()` and the `Cmd` enum of subcommands. Their doc comments are the
//! `--help` text, and subcommands print in declaration order. Each subcommand's arguments are next door: `local.rs`
//! (this computer: VPN, proxy, carrier, completions, examples, uninstall, update), `connect.rs` (sign-in, lists,
//! ssh / scp / rsync / forward / sftp, config, exec, cp), `manage.rs` (keys, sessions, recordings, snippets, browse,
//! lan, api). The arguments of `password`, `mfa` and `admin` are in `account.rs` and `admin_users.rs`.

use super::*;

mod connect;
mod local;
mod manage;
pub use connect::*;
pub use local::*;
pub use manage::*;

#[derive(Parser, Debug)]
#[command(name = "telepy", version = VERSION, about = "Telepy from the command line: tunnels, SSH, commands, files, sessions and recordings.", styles = color::styles())]
pub struct Cli {
    /// Telepy server URL (default: the one you signed in to)
    #[arg(long, global = true, env = "TELEPY_URL", hide_env_values = true, help_heading = help::GLOBAL)]
    pub server: Option<String>,
    /// Personal API token (tpt_…) instead of the stored sign-in; handy in CI
    #[arg(long, global = true, env = "TELEPY_TOKEN", hide_env_values = true, help_heading = help::GLOBAL)]
    pub token: Option<String>,
    /// Read the API token from this file instead (a Docker or Kubernetes secret, say); --token wins when both are given
    #[arg(long, global = true, env = "TELEPY_TOKEN_FILE", hide_env_values = true, value_name = "PATH", value_hint = clap::ValueHint::FilePath, help_heading = help::GLOBAL)]
    pub token_file: Option<PathBuf>,
    /// Colour the output: auto (a terminal that shows colour; NO_COLOR turns it off), always or never
    #[arg(long, global = true, value_enum, value_name = "WHEN", default_value_t = color::When::Auto, help_heading = help::GLOBAL)]
    pub color: color::When,
    /// Print the stable format scripts read, even in a terminal: no grouping, no wrapping, no cut columns, no spinner (a pipe or a file gets it anyway)
    #[arg(long, global = true, env = "TELEPY_PLAIN", hide_env_values = true, value_parser = clap::builder::FalseyValueParser::new(), help_heading = help::GLOBAL)]
    pub plain: bool,
    #[command(subcommand)]
    pub command: Cmd,
}

/// `telepy` 的 clap 指令（Tab 補完與 `main` 用），每個子指令的說明結尾帶著它的範例（`examples/`）。
/// telepy's clap command (for Tab completion and `main`), each subcommand's help ending with its examples.
pub fn command() -> clap::Command {
    let width = help::width();
    examples::attach(help::arrange(Cli::command(), width), width)
}

/// 解析指令列。`ssh` / `sftp` 的通道是必填，只有在能跳出選單的地方（`pick::may_ask`）才可以空著：先用放寬的定義解析，
/// 真的沒填又不能問，就用原本的定義再解析一次——印出來的說明、錯誤與結束碼就是沒有選單時的那些。
/// Parse the command line. `ssh` / `sftp` need their tunnel, except where a menu may come up (`pick::may_ask`): the relaxed
/// definition parses first, and when the tunnel is missing and asking is not possible the strict one parses again — so
/// the help, the errors and the exit codes are those of a telepy without a menu.
pub fn parse(args: Vec<std::ffi::OsString>, colour: clap::ColorChoice) -> Cli {
    let read = |cmd: clap::Command| Cli::from_arg_matches(&cmd.color(colour).get_matches_from(args.clone())).unwrap_or_else(|e| e.exit());
    // 一看就不能問（管線、CI）：直接用原本的定義，連 `--help` 都一樣。`--plain` 要解析完才知道。
    // Plainly nobody to ask (a pipe, CI): the strict definition at once, `--help` included. `--plain` is only known after parsing.
    if !pick::may_ask(false) {
        return read(command());
    }
    let cli = read(asking(command()));
    let missing = matches!(&cli.command, Cmd::Ssh(SshArgs { target: None, .. }) | Cmd::Sftp(SftpArgs { target: None, .. }));
    ui::set_plain(cli.plain);
    if missing && !pick::may_ask(false) {
        return read(command());
    }
    cli
}

/// `ssh` / `sftp` 可以不填通道的定義。`mut_arg` 會把參數移到最後，所以它們的位置參數寫明 `index`：不然 `ssh -- uptime`
/// 的 `uptime` 會被當成通道。/ The definition in which `ssh` / `sftp` may leave the tunnel out. `mut_arg` moves an argument
/// to the end, so their positionals carry an explicit `index`; else `uptime` in `ssh -- uptime` would be read as the tunnel.
fn asking(cmd: clap::Command) -> clap::Command {
    ["ssh", "sftp"].into_iter().fold(cmd, |cmd, name| cmd.mut_subcommand(name, |sub| sub.arg_required_else_help(false).mut_arg("target", |a| a.required(false))))
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Sign in: in a browser, with a code, or with an API token
    ///
    /// Without --with-token it opens Telepy's approval page in your browser. Over SSH, or on a computer without a desktop, it shows a code to approve on any device instead, when the server offers that (an admin turns it on in Site settings → Sign-in).
    Login(LoginArgs),
    /// Forget the sign-in stored on this computer
    ///
    /// A browser sign-in is also revoked on the server; an API token keeps working until you revoke it in Telepy.
    Logout,
    /// Who you are signed in as, and with what
    Whoami(JsonFlag),
    /// Change your Telepy password
    ///
    /// Asks for the current password and the new one twice, never showing them. Every browser signed in to your account is signed out, unless --keep-sign-ins; this telepy stays signed in.
    Password(account::PasswordArgs),
    /// Two-step sign-in: authenticator app, passkeys, recovery codes
    ///
    /// Without a subcommand it shows what is set up. Codes are typed as they are shown; passwords are never echoed, and nothing secret goes on the command line. Passkeys are added in your browser.
    Mfa(account::MfaArgs),
    /// Administrators: accounts, password resets, sign-ups
    ///
    /// telepy admin users lists accounts, creates them, resets passwords and approves sign-ups. It needs the browser sign-in of telepy login (not a sign-in with a code or an API token), and every change asks for a code from your authenticator app or a recovery code.
    Admin(admin_users::AdminArgs),
    /// List tunnels with health, latency, accounts and labels
    Ls(LsArgs),
    /// One tunnel in detail: health, addresses, uptime, warnings
    ///
    /// Health, latency, accounts and labels; the device's public and LAN addresses; device facts such as its hostname; uptime; and warnings.
    Status(StatusArgs),
    /// A shell or one command on a device, with your system's ssh
    ///
    /// SSH into a device through its tunnel: the system's ssh with a config Telepy generates, so nothing has to be set up in ~/.ssh first.
    Ssh(SshArgs),
    /// Copy files with your system's scp
    ///
    /// Write a remote side as <tunnel>[@account]:<path>.
    Scp(ScpArgs),
    /// Open sftp to a device
    Sftp(SftpArgs),
    /// Sync files with your system's rsync
    ///
    /// Through Telepy, with rsync on both ends: rsync's options as usual, the remote side as <tunnel>[@account]:<path>. Telepy's own options (--identity, --ssh-opt, --via) go first.
    Rsync(RsyncArgs),
    /// Bring a port behind a device to your computer
    ///
    /// An ssh -L through Telepy: `telepy forward <tunnel> <host>[:port] --open` opens a LAN web page in your own browser.
    Forward(ForwardArgs),
    /// Reach whole networks behind a device as if you were there
    ///
    /// TCP, plus names under chosen domains. Nothing runs on the device: only its sshd forwards. It needs admin rights on this computer, asked the way you chose: sudo, Touch ID, Windows' prompt or the Telepy VPN service.
    Vpn(VpnArgs),
    /// A proxy on this computer whose connections leave from a device
    ///
    /// An HTTP proxy and SOCKS5 on 127.0.0.1: your own browser, curl or any tool then reaches the device's network, and sites see its address. No SSH key and no admin rights. Without a tunnel it lists the ones you may use.
    Proxy(ProxyArgs),
    /// Your devices in ~/.ssh/config, and telepy's settings here
    ///
    /// install writes Telepy's ssh config blocks (~/.ssh/telepy.conf, included from ~/.ssh/config, like the web's SSH config dialog) and tidy simplifies your ~/.ssh/config; fallback and vpn-admin are settings kept on this computer.
    Config(ConfigArgs),
    /// Run a command on one or many devices through Telepy
    ///
    /// It goes through Telepy, so command rules apply and it is audited.
    Exec(ExecArgs),
    /// Copy a file to or from a device over SFTP
    ///
    /// Write the remote side as <tunnel>[@account]:<path>, or a LAN host behind it as <tunnel>/[login@]<host>:<path>.
    Cp(CpArgs),
    /// Live sessions on your tunnels; `sessions end <id>` ends one
    Sessions(SessionsArgs),
    /// Terminal recordings: list or play one in this terminal
    Recordings(RecordingsArgs),
    /// Your toolbox snippets
    Snippets(SnippetsArgs),
    /// Run a toolbox snippet on a device
    Run(RunArgs),
    /// A scripted browser that browses through a device
    ///
    /// `telepy browse <tunnel> [url]` opens one and prints its id; text / shot / click / type / go / close then work on that id.
    Browse(BrowseArgs),
    /// The LAN hosts behind a device: list, scan, watch, wake
    Lan(LanArgs),
    /// Your API tokens and the calls made with them
    ///
    /// `telepy api tokens` lists the tokens; `telepy api activity [--follow]` lists the calls.
    Api(ApiArgs),
    /// Add this computer, or another device, to Telepy
    ///
    /// telepy join adds the computer it runs on: it sets up a key and a tunnel that runs as a service, and is done once Telepy has logged in through it. Run it as yourself; it uses sudo where it has to. telepy join --print prints the one-time command for another device instead (it works once and expires after 30 minutes); status, wait and cancel follow one by its id. It only adds: a tunnel this account already has here is left alone (telepy rejoin sets it up again).
    Join(JoinArgs),
    /// Set a tunnel up again on its device, with its own key
    ///
    /// --now has Telepy do it through the tunnel, --here does it on this computer (which must be the device), --print prints the command to run there. It only accepts that tunnel's key: it never adds a tunnel or changes the key. Only the tunnel's owner can rejoin it.
    Rejoin(RejoinArgs),
    /// Delete a tunnel for good, cleaning its device first
    ///
    /// It lists what goes with the tunnel (who it is shared with, who is using it, the apps that reach it, what comes off the device), then asks you to type its name. While the device is connected, Telepy first takes the tunnel's service and the keys it installed off it. Deleting needs the tunnels:delete permission, which a sign-in gets only when you tick it on the approval page: telepy rm signs you in again for it when it is missing.
    Rm(RmArgs),
    /// Your SSH keys in Telepy, and why ssh won't get in
    ///
    /// ls lists them, add opens your browser to add this computer's key, and check finds out whether ssh gets into a device and fixes what Telepy can.
    Keys(KeysArgs),
    /// Check the server, the sign-in and the local ssh
    ///
    /// Checks the server, the sign-in, its scopes and the local ssh, and says whether a newer telepy is out.
    Doctor(JsonFlag),
    /// Update telepy to the latest release
    ///
    /// The download is checked against the release's SHA256SUMS. --check only reports.
    Update(UpdateArgs),
    /// Remove telepy from this computer
    ///
    /// It lists everything it put here first (ssh config, sign-in, settings, the VPN service, the completion line, telepy itself) and asks.
    Uninstall(UninstallArgs),
    /// Tab completion for your shell, tunnel names included
    ///
    /// `eval "$(telepy completions zsh)"` in your shell's startup file turns it on; without a shell it says what to add where.
    Completions(CompletionsArgs),
    /// Examples by topic or by command
    ///
    /// `telepy examples forward`, `telepy examples lan wake`, or any words: `telepy examples copy folder`. Without one, a terminal gets a list to pick from (typing searches it); a pipe gets the topics.
    Examples(ExamplesArgs),
    #[command(hide = true)]
    Dig,
    /// The ProxyCommand `telepy ssh` writes for the hop to Telepy (SSH inside a WebSocket on the web port)
    #[command(name = "_carrier")]
    #[command(hide = true)]
    Carrier(CarrierArgs),
    /// The privileged part of `telepy vpn` (the network device and routes), started with sudo
    #[command(name = "_vpn")]
    #[command(hide = true)]
    VpnHelper(VpnHelperArgs),
    /// Let telepy vpn start without asking for admin rights
    ///
    /// The optional service that gives telepy vpn its admin rights, so it doesn't ask each time: status, install or remove.
    #[command(name = "vpn-service")]
    VpnService(VpnServiceArgs),
    /// The Telepy VPN service itself and its elevated install / removal (Windows)
    #[command(name = "_vpn-service")]
    #[command(hide = true)]
    VpnServiceHelper(VpnServiceHelperArgs),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 放寬的定義只差在「可以沒有通道」：其他寫法解析出來要跟原本的一樣。/ The relaxed definition only lets the tunnel be missing: every other line reads the same.
    #[test]
    fn the_relaxed_definition_only_lets_the_tunnel_be_missing() {
        let read = |cmd: clap::Command, args: &[&str]| {
            let cli = Cli::from_arg_matches(&cmd.try_get_matches_from([&["telepy"], args].concat()).ok()?).ok()?;
            match cli.command {
                Cmd::Ssh(a) => Some((a.target, a.command)),
                Cmd::Sftp(a) => Some((a.target, Vec::new())),
                other => panic!("{other:?}"),
            }
        };
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        for (args, target, command) in [
            (&["ssh"][..], None, &[][..]),
            (&["sftp"], None, &[]),
            (&["ssh", "-N", "-L", "8080:localhost:80"], None, &[]),
            (&["ssh", "--", "uptime"], None, &["uptime"]),
            (&["ssh", "--", "echo", "a", "b"], None, &["echo", "a", "b"]),
            (&["ssh", "-N", "--", "uptime"], None, &["uptime"]),
            (&["ssh", "box"], Some("box"), &[]),
            (&["ssh", "box", "--", "uptime", "-p"], Some("box"), &["uptime", "-p"]),
            (&["sftp", "box@pi"], Some("box@pi"), &[]),
        ] {
            let want = (target.map(str::to_string), words(command));
            assert_eq!(read(asking(super::command()), args), Some(want.clone()), "{args:?}");
            assert_eq!(read(super::command(), args), target.map(|_| want), "{args:?}: the strict one needs the tunnel");
        }
    }
}
