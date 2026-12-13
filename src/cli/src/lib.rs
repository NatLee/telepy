//! `telepy`：Telepy 的命令列。給「在終端機裡」的那些事：看隧道（`ls` / `status`）、直接 `ssh` / `scp` / `sftp` 進裝置
//! （寫好 ssh config 與 Telepy 的 known_hosts 再交給系統的 OpenSSH）、在一台或一群裝置上跑指令（`exec`，經後端，
//! 指令規則與稽核照舊）、搬檔案（`cp`）、看 / 結束 session、播錄影、跑工具箱片段，以及 `doctor`。
//! 登入用瀏覽器的 OAuth（PKCE、loopback）或個人 API token（`--token tpt_…`、`TELEPY_TOKEN`，給 CI）。
//! `telepy`, Telepy's command line: list tunnels (`ls` / `status`), `ssh` / `scp` / `sftp` straight into devices
//! (the generated ssh config and Telepy's known_hosts, then the system OpenSSH), run commands on one device or a
//! group (`exec`, through the backend: command rules and audit apply), copy files (`cp`), see / end sessions, play
//! recordings, run toolbox snippets, and `doctor`. Sign in with the browser (OAuth + PKCE, loopback) or a personal
//! API token (`--token tpt_…`, `TELEPY_TOKEN` for CI).

/// 不會 panic 的輸出（`out!` / `outln!` / `eout!` / `eoutln!`，`telepy_carrier::out`）。/ Output that cannot panic.
#[macro_use]
extern crate telepy_carrier;

pub mod account;
pub mod activity;
pub mod admin_users;
pub mod api;
pub mod carrier;
pub mod clean;
pub mod cast;
pub mod color;
pub mod complete;
pub mod creds;
pub mod examples;
pub mod forward;
pub mod help;
pub mod json;
pub mod keycheck;
pub mod keys;
/// 區網主機的網頁 port 表：與伺服器共用同一個檔。/ LAN web ports, shared with the server.
#[path = "../../backend-api/src/lan/web.rs"]
pub mod lan_web;
pub mod managed;
mod config_cmd;
pub mod tapi;
/// Tapi 的像素格：與伺服器共用同一個檔（網頁的 `lib/mascot.ts` 是同一份）。/ Tapi's grids, shared with the server.
#[path = "../../backend-api/src/mascot.rs"]
pub mod mascot;
pub mod oauth;
/// 密碼規則：與伺服器、網頁同一份（`telepy password` 送出前先在這裡檢查）。/ Password rules, shared with the server and the web.
#[path = "../../backend-api/src/password_rules.rs"]
pub mod password_rules;
pub mod prefs;
pub mod proxy;
/// HTTP 代理請求的讀法：跟後端的代理入口同一個檔。/ Reading HTTP proxy requests: the same file as the backend's proxy endpoint.
#[path = "../../backend-api/src/proxy/request.rs"]
pub mod proxy_request;
#[path = "../../backend-api/src/release_key.rs"]
pub mod release_key;
pub mod signed_in;
pub mod snippets;
pub mod sshcfg;
pub mod table;
pub mod target;
pub mod tidy;
pub mod time_math;
pub mod ui;
pub mod uninstall;
pub mod update;
pub mod vpn;
pub mod vpn_engine;
pub mod vpn_link;
pub mod vpn_service;
pub mod wintun;

/// `release_key.rs` 跟後端共用，兩邊都以 `crate::ssh_key` 找到 ssh-key crate。/ Shared with the backend: both reach ssh-key as `crate::ssh_key`.
pub use ssh_key;

use crate::time_math::TimeMath;
use crate::json::JsonAt;
use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use clap_complete::engine::ArgValueCompleter;
use reqwest::Method;
use serde_json::{json, Value};

use api::Api;
use telepy_carrier::Locked;
use creds::Kind;

/// OAuth 登入預設要的 scope：CLI 的指令用得到的全部（`tunnels:manage` 只有 API token 有）。要哪些由人在同意頁上決定，
/// 所以指令與說明都不必叫人自己加 `--scope`；伺服器還不認得的（比較舊的伺服器）會自動拿掉，見 `oauth::fit_scope`。
/// Scopes the browser sign-in asks for by default: everything the CLI's commands use (`tunnels:manage` is for API
/// tokens only). The person decides on the approval page, so no command or hint has to tell them to add `--scope`;
/// the ones a server doesn't know yet (an older server) are dropped, see `oauth::fit_scope`.
pub const DEFAULT_SCOPE: &str = "tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use";
/// 預設裡伺服器不認得就拿掉的 scope。/ Default scopes dropped when the server doesn't know them.
pub const OPTIONAL_DEFAULT_SCOPES: &[&str] = &["network:scan", "browser:use", "proxy:use"];

/// 版本：發行版由 CI 帶 `TELEPY_VERSION`（Telepy 發行的 tag，去掉開頭的 `v`）編進來，跟伺服器同一個版號；
/// 自己編的就是 Cargo.toml 的版本（一直是 0.1.0）。
/// The version: release builds get `TELEPY_VERSION` (the Telepy release tag without its `v`) from CI, so the CLI
/// carries the server's version number; a local build reports Cargo.toml's (always 0.1.0).
pub const VERSION: &str = match option_env!("TELEPY_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser, Debug)]
#[command(name = "telepy", version = VERSION, about = "Telepy from the command line: tunnels, SSH, commands, files, sessions and recordings.", styles = color::styles())]
pub struct Cli {
    /// Telepy server URL (default: the one you signed in to)
    #[arg(long, global = true, env = "TELEPY_URL", help_heading = help::GLOBAL)]
    pub server: Option<String>,
    /// Personal API token (tpt_…) instead of the stored sign-in; handy in CI
    #[arg(long, global = true, env = "TELEPY_TOKEN", hide_env_values = true, help_heading = help::GLOBAL)]
    pub token: Option<String>,
    /// Read the API token from this file instead (a Docker or Kubernetes secret, say); --token wins when both are given
    #[arg(long, global = true, env = "TELEPY_TOKEN_FILE", value_name = "PATH", value_hint = clap::ValueHint::FilePath, help_heading = help::GLOBAL)]
    pub token_file: Option<PathBuf>,
    /// Colour the output: auto (a terminal that shows colour; NO_COLOR turns it off), always or never
    #[arg(long, global = true, value_enum, value_name = "WHEN", default_value_t = color::When::Auto, help_heading = help::GLOBAL)]
    pub color: color::When,
    /// Print the stable format scripts read, even in a terminal: no grouping, no wrapping, no cut columns, no spinner (a pipe or a file gets it anyway)
    #[arg(long, global = true, env = "TELEPY_PLAIN", value_parser = clap::builder::FalseyValueParser::new(), help_heading = help::GLOBAL)]
    pub plain: bool,
    #[command(subcommand)]
    pub command: Cmd,
}

/// `telepy` 的 clap 指令（Tab 補完與 `main` 用），每個子指令的說明結尾帶著它的範例（`examples.rs`）。
/// telepy's clap command (for Tab completion and `main`), each subcommand's help ending with its examples.
pub fn command() -> clap::Command {
    let width = help::width();
    examples::attach(help::arrange(Cli::command(), width), width)
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Sign in: the browser (OAuth) or a personal API token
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
    /// telepy admin users lists accounts, creates them, resets passwords and approves sign-ups. It needs the browser sign-in of telepy login (not an API token), and every change asks for a code from your authenticator app or a recovery code.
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
    /// Your SSH keys in Telepy, and why ssh won't get in
    ///
    /// ls lists them, add opens your browser to add this computer's key, and check finds out whether ssh gets into a device and fixes what Telepy can.
    Keys(KeysArgs),
    /// Check the server, the sign-in and the local ssh
    ///
    /// Checks the server, the sign-in, its scopes and the local ssh, and says whether a newer telepy is out.
    Doctor,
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
    /// `telepy examples forward`, `telepy examples lan wake`; without one it lists the topics.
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

#[derive(Args, Debug)]
pub struct VpnArgs {
    /// <tunnel>[@account] (account@tunnel works too); may be left out when you can use only one tunnel, as with a tunnel token
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Networks to reach through the device, e.g. 192.168.1.0/24 (default: the device's own networks Telepy knows)
    pub nets: Vec<String>,
    /// Send everything through the device, so sites see the device's address (the Telepy server itself stays on your own network; IPv6 is refused while it runs)
    #[arg(long, conflicts_with = "nets")]
    pub all: bool,
    /// Don't start the VPN: show what it would route and try the device's network through it (no admin rights needed)
    #[arg(long)]
    pub check: bool,
    /// With --check, also try this host:port through the device (repeatable)
    #[arg(long, value_name = "HOST:PORT", requires = "check")]
    pub probe: Vec<String>,
    /// Names under this domain are found by the device, e.g. corp.lan (repeatable)
    #[arg(long = "dns-domain")]
    pub dns_domain: Vec<String>,
    /// Ask this DNS server for the --dns-domain names instead (through the device, over TCP), e.g. 192.168.1.1
    #[arg(long = "dns-server")]
    pub dns_server: Option<std::net::Ipv4Addr>,
    /// Use the Telepy carrier already on the device (the default when there is one; only while the VPN runs): TCP, ping, UDP and names through it; nothing is installed or written there
    #[arg(long, conflicts_with = "no_carrier")]
    pub carrier: bool,
    /// Don't use the device's carrier: TCP and DNS only, through the device's sshd, and nothing runs on the device
    #[arg(long = "no-carrier")]
    pub no_carrier: bool,
    /// How the traffic reaches the device: ssh = your SSH key through the gateway (the default for people); proxy = Telepy's device proxy over the web port, no SSH key (needs proxy:use; the only way for a tunnel token)
    #[arg(long, value_parser = ["ssh", "proxy"])]
    pub over: Option<String>,
    #[command(flatten)]
    pub opts: SshOpts,
}

#[derive(Args, Debug)]
pub struct ProxyArgs {
    /// <tunnel>[@account] to leave through (account@tunnel works too); omit to list the tunnels you may use
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Port on this computer (0 = any free one)
    #[arg(short = 'p', long, default_value_t = 8118)]
    pub port: u16,
    /// Also open a Chromium-family browser that uses the proxy, with its own profile; optionally the page to open
    #[arg(long, num_args = 0..=1, default_missing_value = "", value_name = "URL")]
    pub browser: Option<String>,
    /// Machine-readable output (the list)
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct VpnServiceArgs {
    /// status (default), install or remove
    #[arg(value_parser = ["status", "install", "remove"], default_value = "status")]
    pub action: String,
}

#[derive(Args, Debug)]
pub struct VpnServiceHelperArgs {
    #[arg(value_parser = ["run", "install", "remove"])]
    pub action: String,
    /// The installing account's key file
    #[arg(long = "key-file")]
    pub key_file: Option<PathBuf>,
    /// Where to write what went wrong (the elevated process has no terminal)
    #[arg(long)]
    pub report: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct VpnHelperArgs {
    #[arg(long)]
    pub socks: std::net::SocketAddr,
    #[arg(long = "net")]
    pub nets: Vec<String>,
    #[arg(long = "dns-domain")]
    pub dns_domain: Vec<String>,
    #[arg(long = "dns-server")]
    pub dns_server: Option<std::net::Ipv4Addr>,
    /// telepy's local bridge to the device carrier's agent
    #[arg(long)]
    pub agent: Option<std::net::SocketAddr>,
    /// The file holding the bridge's token
    #[arg(long = "agent-token")]
    pub agent_token: Option<PathBuf>,
    /// The bridge's token itself, in hex (for the service, which reads no file for a caller)
    #[arg(long = "agent-token-hex")]
    pub agent_token_hex: Option<String>,
    /// The telepy vpn to connect back to: output goes there, and it says when to stop
    #[arg(long)]
    pub control: Option<std::net::SocketAddr>,
    /// The file holding the token for --control
    #[arg(long = "control-token")]
    pub control_token: Option<PathBuf>,
    /// Never hand names to the device's sshd (a Mac's drops the connection)
    #[arg(long = "no-sshd-names")]
    pub no_sshd_names: bool,
    /// Hosts that keep their own path outside the VPN (the Telepy server)
    #[arg(long)]
    pub bypass: Vec<String>,
    /// Take IPv6 in and refuse it
    #[arg(long = "block-v6")]
    pub block_v6: bool,
    /// The telepy that started it: stop once it is gone
    #[arg(long)]
    pub owner: Option<u32>,
    /// Stop once standard input closes (how the telepy vpn that started this through sudo says "stop")
    #[arg(long = "stop-stdin")]
    pub stop_stdin: bool,
}

#[derive(Args, Debug)]
pub struct CarrierArgs {
    /// wss://…/ws/gateway/
    #[arg(long)]
    pub url: String,
    /// The SSH port (host:port): with --prefer ssh tried first (`--via auto`); without it, as older versions wrote, used when the web port fails
    #[arg(long)]
    pub tcp: Option<String>,
    /// Only on lines older versions wrote: never keeps them off the SSH port (ask and always now fall back by themselves)
    #[arg(long, value_parser = ["ask", "always", "never"])]
    pub fallback: Option<String>,
    /// The Telepy server (whose saved choice older lines read)
    #[arg(long)]
    pub server: String,
    /// ssh = try the SSH port (--tcp) first and use the web port when it doesn't answer, without asking (`--via auto`)
    #[arg(long, value_parser = ["web", "ssh"], default_value = "web")]
    pub prefer: String,
}

#[derive(Args, Debug)]
pub struct ExamplesArgs {
    /// A topic (everyday, forward, vpn, many, files, sessions, toolbox, network, ci, setup) or a command (lan, lan wake…)
    pub query: Vec<String>,
    /// Also print what each example prints (sample output from a real run)
    #[arg(long, short = 'o')]
    pub output: bool,
}

#[derive(Args, Debug)]
pub struct CompletionsArgs {
    /// The shell; omit it to see the line for yours
    #[arg(value_parser = ["bash", "zsh", "fish", "powershell", "elvish"])]
    pub shell: Option<String>,
}

#[derive(Args, Debug)]
pub struct JsonFlag {
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct UninstallArgs {
    /// Only show the list; change nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Don't ask (the ssh config is kept working without telepy unless --purge)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Remove Telepy's hosts from your ssh config too (~/.ssh/telepy.conf, the Include, blocks in ~/.ssh/config, telepy_known_hosts) instead of keeping them working without telepy
    #[arg(long)]
    pub purge: bool,
}

#[derive(Args, Debug)]
pub struct UpdateArgs {
    /// Only say whether a newer release is out; change nothing
    #[arg(long)]
    pub check: bool,
    /// Install this release instead of the latest, e.g. v2.9.0 (also to go back)
    #[arg(long, value_name = "VERSION")]
    pub to: Option<String>,
}

#[derive(Args, Debug)]
pub struct LoginArgs {
    /// Telepy server URL, e.g. https://telepy.example.com
    pub url: String,
    /// Sign in with an API token (personal: the API page; machine: the tunnel's page) instead of the browser; - reads it from standard input
    #[arg(long = "with-token", alias = "api-token")]
    pub with_token: Option<String>,
    /// Scopes for the browser sign-in (space-separated)
    #[arg(long, default_value = DEFAULT_SCOPE)]
    pub scope: String,
    /// Print the sign-in URL instead of opening a browser
    #[arg(long)]
    pub no_browser: bool,
}

#[derive(Args, Debug)]
pub struct LsArgs {
    /// Only tunnels with this label (k or k=v; repeat to require several)
    #[arg(long, add = ArgValueCompleter::new(complete::label))]
    pub label: Vec<String>,
    /// Only tunnels in this group of yours
    #[arg(long, add = ArgValueCompleter::new(complete::group))]
    pub group: Option<String>,
    /// Only tunnels that are online
    #[arg(long)]
    pub online: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct StatusArgs {
    /// Tunnel name or id (may be left out when you can use only one tunnel, as with a tunnel token)
    #[arg(add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Clone, Default)]
pub struct SshOpts {
    /// Private key for both hops (adds IdentityFile + IdentitiesOnly)
    #[arg(short = 'i', long, value_hint = clap::ValueHint::FilePath)]
    pub identity: Option<PathBuf>,
    /// Extra option for ssh, e.g. --ssh-opt "-L 8080:localhost:80" (repeatable)
    #[arg(long = "ssh-opt", allow_hyphen_values = true)]
    pub ssh_opt: Vec<String>,
    /// How to reach Telepy: auto = its SSH port, and its web port when that doesn't answer (default); ssh = only the SSH port; web = only the web port
    #[arg(long, value_parser = ["auto", "ssh", "web"], default_value = "auto", env = "TELEPY_SSH_VIA")]
    pub via: String,
    /// No longer used: --via auto switches ports by itself (kept so older scripts still run)
    #[arg(long, hide = true, env = "TELEPY_SSH_FALLBACK")]
    pub fallback: Option<String>,
    /// Skip Telepy's check that your SSH key gets in before connecting (also TELEPY_NO_KEY_CHECK=1)
    #[arg(long)]
    pub no_check: bool,
}

#[derive(Args, Debug)]
pub struct SshArgs {
    /// <tunnel>[@account] (account@tunnel works too)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: String,
    #[command(flatten)]
    pub opts: SshOpts,
    /// Forward a local port to the device's side: -L 8080:localhost:80 (repeatable)
    #[arg(short = 'L')]
    pub local: Vec<String>,
    /// The other way round, a port on the device to this computer: -R 9000:localhost:3000 (repeatable)
    #[arg(short = 'R')]
    pub remote: Vec<String>,
    /// Dynamic SOCKS proxy: -D 1080
    #[arg(short = 'D')]
    pub dynamic: Option<String>,
    /// Only forward ports, no shell (like ssh -N); Ctrl+C stops it
    #[arg(short = 'N')]
    pub no_shell: bool,
    /// Command to run instead of a shell (after --)
    #[arg(last = true)]
    pub command: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ScpArgs {
    /// Copy directories recursively
    #[arg(short = 'r')]
    pub recursive: bool,
    #[command(flatten)]
    pub opts: SshOpts,
    /// Sources and destination; the remote one as <tunnel>[@account]:<path>
    #[arg(required = true, num_args = 2.., add = ArgValueCompleter::new(complete::remote_or_path))]
    pub paths: Vec<String>,
}

#[derive(Args, Debug)]
pub struct RsyncArgs {
    /// Private key for both hops (long form only: rsync's own -i is --itemize-changes)
    #[arg(long, value_hint = clap::ValueHint::FilePath)]
    pub identity: Option<PathBuf>,
    /// Extra option for ssh, e.g. --ssh-opt "-o ServerAliveInterval=30" (repeatable)
    #[arg(long = "ssh-opt", allow_hyphen_values = true)]
    pub ssh_opt: Vec<String>,
    /// How to reach Telepy: auto = its SSH port, and its web port when that doesn't answer (default); ssh = only the SSH port; web = only the web port
    #[arg(long, value_parser = ["auto", "ssh", "web"], default_value = "auto", env = "TELEPY_SSH_VIA")]
    pub via: String,
    /// No longer used: --via auto switches ports by itself (kept so older scripts still run)
    #[arg(long, hide = true, env = "TELEPY_SSH_FALLBACK")]
    pub fallback: Option<String>,
    /// Skip Telepy's check that your SSH key gets in before connecting
    #[arg(long)]
    pub no_check: bool,
    /// rsync's options, sources and destination, as you would give them to rsync; the remote side as <tunnel>[@account]:<path>
    #[arg(required = true, num_args = 1.., trailing_var_arg = true, allow_hyphen_values = true, add = ArgValueCompleter::new(complete::remote_or_path))]
    pub args: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ForwardArgs {
    /// <tunnel>[@account] (account@tunnel works too)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: String,
    /// What to reach, as the device sees it: <host>[:port]. A LAN host's address, label or id, or localhost for the device itself; without a port, the host's first web port
    pub to: String,
    /// Local port (default: the same port, +10000 below 1024, or the next free one)
    #[arg(short = 'l', long)]
    pub local: Option<u16>,
    /// Open the page in your browser once the forward is up
    #[arg(long)]
    pub open: bool,
    /// Use https:// in the printed address (default: by the port, like the web app)
    #[arg(long)]
    pub https: bool,
    #[command(flatten)]
    pub opts: SshOpts,
}

#[derive(Args, Debug)]
pub struct SftpArgs {
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: String,
    #[command(flatten)]
    pub opts: SshOpts,
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub action: ConfigAction,
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Add these tunnels to your ssh config
    ///
    /// They live in ~/.ssh/telepy.d/, a file per server written by telepy and included at the top of ~/.ssh/config; `telepy config update` keeps it current.
    Install {
        /// Tunnels (names or ids); omit with --all
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnels: Vec<String>,
        /// Every tunnel you can use
        #[arg(long)]
        all: bool,
        /// Print the blocks instead of writing them
        #[arg(long)]
        print: bool,
        /// Write the blocks into this file only (for example ~/.ssh/config itself, as before); `config update` doesn't keep it current
        #[arg(long, value_hint = clap::ValueHint::FilePath)]
        file: Option<PathBuf>,
        /// How these blocks reach Telepy: auto = its SSH port, and its web port when that doesn't answer (the default, carried by telepy itself); ssh = only the SSH port; web = only the web port. Kept for `config update`
        #[arg(long, value_parser = ["auto", "ssh", "web"])]
        via: Option<String>,
        /// Replace this server's older blocks in ~/.ssh/telepy.conf or ~/.ssh/config without asking
        #[arg(long)]
        take_over: bool,
        /// No longer used: --via auto switches ports by itself (kept so older scripts still run)
        #[arg(long, hide = true)]
        fallback: Option<String>,
    },
    /// Bring the installed hosts up to date with Telepy
    ///
    /// Added, renamed and removed tunnels, and changed accounts and keys, reach the file `config install` wrote; nothing else is touched.
    Update {
        /// Only report; exit 1 when something would change, 2 when it can't tell
        #[arg(long)]
        check: bool,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
        /// Replace this server's older blocks in ~/.ssh/telepy.conf or ~/.ssh/config without asking
        #[arg(long)]
        take_over: bool,
    },
    /// Take tunnels out of the installed hosts
    ///
    /// Only the file `config install` wrote changes; with --all it is deleted.
    Remove {
        /// Tunnels (names, host names or ids); omit with --all
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnels: Vec<String>,
        /// Remove this server's whole file
        #[arg(long)]
        all: bool,
    },
    /// No longer used: Telepy's SSH port and web port are tried by themselves (--via auto)
    #[command(hide = true)]
    Fallback {
        #[arg(hide = true)]
        value: Option<String>,
    },
    /// How telepy vpn gets admin rights on this computer
    ///
    /// ask (ask again next time), touchid (macOS), password or service.
    #[command(name = "vpn-admin")]
    VpnAdmin {
        /// ask | touchid | password | service; omit to show the current way
        #[arg(value_parser = ["ask", "touchid", "password", "prompt", "service"])]
        value: Option<String>,
    },
    /// Simplify ~/.ssh/config without changing what ssh reads
    ///
    /// Lines several hosts share are written once and repeats ssh never reads are dropped; every name is checked to read the same.
    Tidy {
        /// Simplify this file instead of ~/.ssh/config
        #[arg(long, value_hint = clap::ValueHint::FilePath)]
        file: Option<PathBuf>,
        /// Also use a wildcard where names share a start or an end (it then applies to other matching names too)
        #[arg(long)]
        wildcards: bool,
        /// Only report; exit 1 when the file could be simpler or has lines worth a look
        #[arg(long)]
        check: bool,
        /// Write without asking (a backup is still made)
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Args, Debug)]
pub struct ExecArgs {
    /// Targets: <tunnel>[@account] (several allowed)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub targets: Vec<String>,
    /// Every tunnel with this label (k or k=v)
    #[arg(long, add = ArgValueCompleter::new(complete::label))]
    pub label: Vec<String>,
    /// Every tunnel in this group of yours
    #[arg(long, add = ArgValueCompleter::new(complete::group))]
    pub group: Option<String>,
    /// Account on the device for --label / --group targets (default: each tunnel's default)
    #[arg(long, short = 'u')]
    pub user: Option<String>,
    /// Seconds before the command is killed (max 600)
    #[arg(long, default_value_t = 60)]
    pub timeout: u64,
    /// Keep waiting while a command rule holds the command for approval (up to 10 minutes)
    #[arg(long)]
    pub wait_approval: bool,
    /// Machine-readable output (one object per target)
    #[arg(long)]
    pub json: bool,
    /// The command (after --)
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

#[derive(Args, Debug)]
pub struct CpArgs {
    #[arg(add = ArgValueCompleter::new(complete::remote_or_path))]
    pub from: String,
    #[arg(add = ArgValueCompleter::new(complete::remote_or_path))]
    pub to: String,
}

#[derive(Args, Debug)]
pub struct KeysArgs {
    #[command(subcommand)]
    pub action: Option<KeysAction>,
    /// Machine-readable output (for the list)
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum KeysAction {
    /// Your keys in Telepy, and which of them this computer has
    ///
    /// What `telepy keys` does when no subcommand is given.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Add this computer's key to Telepy; you confirm in the browser
    ///
    /// The web app's add dialog opens prefilled and you confirm it there. No key yet? ssh-keygen makes one first.
    Add {
        /// The public key file (or a private key with a readable public half); default: the key ssh offers
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: Option<PathBuf>,
        /// The key's name in Telepy (default: this computer's name)
        #[arg(long)]
        name: Option<String>,
        /// Then also put it on this device's key list: <tunnel>[@account]
        #[arg(long, add = ArgValueCompleter::new(complete::target))]
        device: Option<String>,
    },
    /// Check hop by hop whether ssh gets into a device, and fix it
    ///
    /// Checks whether `telepy ssh <target>` gets in, and fixes what Telepy can.
    Check {
        /// <tunnel>[@account] (account@tunnel works too)
        #[arg(add = ArgValueCompleter::new(complete::target))]
        target: String,
        /// Fix without asking: put your key on the device's key list for this account
        #[arg(long, short = 'y')]
        yes: bool,
        /// Machine-readable output (the keys offered and the server's answer)
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug)]
pub struct SessionsArgs {
    #[command(subcommand)]
    pub action: Option<SessionsAction>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum SessionsAction {
    /// End one live session
    ///
    /// They can reconnect: this is not a revoke.
    End { id: u64 },
}

#[derive(Args, Debug)]
pub struct RecordingsArgs {
    #[command(subcommand)]
    pub action: RecordingsAction,
}

#[derive(Subcommand, Debug)]
pub enum RecordingsAction {
    /// List recordings (newest first)
    Ls {
        /// Only this tunnel
        #[arg(long, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Play a recording in this terminal, with its timing
    Play {
        id: i64,
        /// Playback speed (0.01 to 1000)
        #[arg(long, default_value_t = 1.0, value_parser = cast::parse_speed)]
        speed: f64,
        /// Longest pause in seconds (0 = keep every pause)
        #[arg(long, default_value_t = 2.0, value_parser = cast::parse_idle_limit)]
        idle_limit: f64,
    },
}

#[derive(Args, Debug)]
pub struct SnippetsArgs {
    #[command(subcommand)]
    pub action: Option<SnippetsAction>,
}

#[derive(Subcommand, Debug)]
pub enum SnippetsAction {
    /// List snippets: yours, the site's, a tunnel's with --tunnel
    Ls {
        #[arg(long, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug)]
pub struct RunArgs {
    /// Snippet name or id
    #[arg(add = ArgValueCompleter::new(complete::snippet))]
    pub snippet: String,
    /// <tunnel>[@account] (may be left out when you can use only one tunnel, as with a tunnel token)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Variable value: --var name=value (repeatable)
    #[arg(long = "var")]
    pub vars: Vec<String>,
    /// Skip the confirmation snippets marked "ask first" need
    #[arg(long, short = 'y')]
    pub yes: bool,
    #[arg(long, default_value_t = 60)]
    pub timeout: u64,
}

#[derive(Args, Debug)]
#[command(args_conflicts_with_subcommands = true)]
pub struct BrowseArgs {
    #[command(subcommand)]
    pub action: Option<BrowseAction>,
    /// <tunnel>[@account] to open a browser through (same as `browse open`)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// First page to load (http / https)
    pub url: Option<String>,
    /// Machine-readable output
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum BrowseAction {
    /// Open a browser through a device and print its id
    Open {
        /// <tunnel>[@account]
        #[arg(add = ArgValueCompleter::new(complete::target))]
        target: String,
        url: Option<String>,
    },
    /// The browsers this sign-in has open
    Ls,
    /// The ports the device itself serves, web pages first
    ///
    /// Its listening ports, each with the URL to open.
    Ports {
        /// <tunnel>[@account]
        #[arg(add = ArgValueCompleter::new(complete::target))]
        target: String,
    },
    /// Go to a URL
    Go { id: String, url: String },
    /// Print the page's text (of one element with --selector)
    Text {
        id: String,
        #[arg(long)]
        selector: Option<String>,
    },
    /// Save a PNG screenshot
    Shot {
        id: String,
        /// Output file (default: <id>.png)
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
    },
    /// Click an element by CSS selector, or by its text with --text
    Click {
        id: String,
        selector: Option<String>,
        #[arg(long)]
        text: Option<String>,
    },
    /// Type into a field (logged by length only unless --show)
    Type {
        id: String,
        selector: String,
        text: String,
        /// Press Enter afterwards (submits most forms)
        #[arg(long)]
        enter: bool,
        /// Let the audit log show the text (it only records the length otherwise)
        #[arg(long)]
        show: bool,
    },
    /// Close a browser
    Close { id: String },
}

#[derive(Args, Debug)]
pub struct LanArgs {
    #[command(subcommand)]
    pub action: LanAction,
}

#[derive(Subcommand, Debug)]
pub enum LanAction {
    /// List the LAN hosts Telepy knows behind a device
    Ls {
        /// Tunnel name or id
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        #[arg(long)]
        json: bool,
    },
    /// Scan the device's network and list what it found
    ///
    /// Needs network:scan. It waits, shows progress, then lists the hosts.
    Scan {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Private CIDR to scan instead of the device's own networks (repeatable), e.g. 192.168.1.0/24
        #[arg(long = "subnet")]
        subnets: Vec<String>,
        /// Ports to probe, comma-separated (default: the server's list)
        #[arg(long, value_delimiter = ',')]
        ports: Vec<u16>,
        /// Don't send a GET / to web ports (by default each open web port gets one, so the scan can tell what the machine is)
        #[arg(long)]
        no_identify: bool,
        /// Device account to scan as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check one host again now
    ///
    /// Needs network:scan. Every port it had open plus the defaults, on that address only.
    Check {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        /// Ports to probe, comma-separated (default: the ones it had open plus the server's list)
        #[arg(long, value_delimiter = ',')]
        ports: Vec<u16>,
        #[arg(long)]
        json: bool,
    },
    /// Show or set the scheduled rescan
    ///
    /// Setting it needs network:scan: --every 1h|6h|12h|1d|1w, or --every off.
    Schedule {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// How often: 1h, 6h, 12h, 1d or 1w; `off` stops it. Leave out to show the current one
        #[arg(long)]
        every: Option<String>,
        /// Private CIDR to scan instead of the device's own networks (repeatable)
        #[arg(long = "subnet")]
        subnets: Vec<String>,
        /// Ports to probe, comma-separated (default: the server's list)
        #[arg(long, value_delimiter = ',')]
        ports: Vec<u16>,
        /// Don't send a GET / to web ports
        #[arg(long)]
        no_identify: bool,
        /// Device account to scan as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Be told when a scan finds a host gone, back or changed
    ///
    /// Watch a host: you are told when a scan finds it gone, back or with other ports. --off stops.
    Watch {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        #[arg(long)]
        off: bool,
    },
    /// Send a Wake-on-LAN packet from the device to a host
    ///
    /// Needs ssh:exec and the host's MAC address from an earlier scan.
    Wake {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        /// Device account to run it as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
    },
    /// Find out which OS one host runs
    ///
    /// Needs network:scan. A ping from the device, the host's SSH greeting, its SMB's NTLM info, and nmap -O when the device has nmap and root.
    Os {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        /// Ask this port's SMB server too (default 445 when the last scan saw it open)
        #[arg(long)]
        smb_port: Option<u16>,
        /// Device account to run the ping / nmap as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Change a host's name, login, SSH port, labels or note
    ///
    /// Needs tunnels:manage.
    Edit {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        /// Display name (empty clears it)
        #[arg(long)]
        label: Option<String>,
        /// Default login on that machine (empty clears it)
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        /// Labels, comma-separated; replaces them (empty clears them)
        #[arg(long)]
        labels: Option<String>,
        /// A note (empty clears it)
        #[arg(long)]
        note: Option<String>,
    },
    /// Draw the device's networks as a map of addresses
    ///
    /// Hosts, the gateway, the device itself and the free addresses.
    Map {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
    },
    /// What Telepy saw on one host
    ///
    /// What it is, and each port's page title, server, certificate or banner.
    Show {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Id, address or label
        host: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a host by hand
    Add {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Private IPv4 address
        address: String,
        #[arg(long)]
        label: Option<String>,
        /// Login for the jump host terminal
        #[arg(long)]
        user: Option<String>,
        /// SSH port (default 22)
        #[arg(long)]
        port: Option<u16>,
    },
    /// Remove a host by id, address or label
    ///
    /// A later scan finds it again if it is still there.
    Rm {
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        host: String,
    },
}

#[derive(Args, Debug)]
pub struct ApiArgs {
    #[command(subcommand)]
    pub action: ApiAction,
}

#[derive(Subcommand, Debug)]
pub enum ApiAction {
    /// Your API tokens: scopes, expiry, last use and call counts
    ///
    /// Calls are counted over the last 24 hours and the last 7 days.
    Tokens {
        #[arg(long)]
        json: bool,
    },
    /// Calls made with your API tokens and CLI sign-ins
    ///
    /// Newest first: the web API page's Activity tab, in the terminal.
    Activity(ActivityArgs),
}

#[derive(Args, Debug)]
pub struct ActivityArgs {
    /// Only one token's calls: its name, id or prefix (`--token` is taken: it is the sign-in override)
    #[arg(long = "api-token", value_name = "NAME|ID")]
    pub api_token: Option<String>,
    /// ok, 4xx, 5xx or error (= 4xx + 5xx)
    #[arg(long, value_parser = |s: &str| activity::parse_status(s))]
    pub status: Option<String>,
    /// GET, POST, PUT, PATCH, DELETE, or MCP for tool calls
    #[arg(long, value_parser = |s: &str| activity::parse_method(s))]
    pub method: Option<String>,
    /// Only calls since then: 30m, 2h, 7d, or an RFC 3339 time
    #[arg(long)]
    pub since: Option<String>,
    /// How many calls (at most 1000)
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=1000))]
    pub limit: u16,
    /// Everyone's calls (admins only)
    #[arg(long)]
    pub all: bool,
    /// Only this person's calls, by username or id (admins only; implies --all)
    #[arg(long, value_name = "NAME|ID")]
    pub user: Option<String>,
    /// Keep watching and print new calls as they come (every 2 s); Ctrl+C stops
    #[arg(long, short = 'f')]
    pub follow: bool,
    /// Machine-readable output (with --follow: one JSON object per line)
    #[arg(long)]
    pub json: bool,
}

// ---------------------------------------------------------------- entry

/// 跑一次指令列；回 process 的結束碼。發行版一天最多一次在背景問有沒有新版，指令成功後才印提示
/// （`update` / `doctor` 自己會說、`dig` 是彩蛋，不問）。
/// Run one command line; returns the exit code. A release build asks for a newer version in the background at most
/// once a day and prints the notice only after a successful command (`update` / `doctor` say it themselves, `dig`
/// is the egg: no check).
pub fn run(cli: Cli) -> Result<i32> {
    // 要收尾的長時間指令（`main.rs` 把 SIGPIPE 改回預設，給列表類的指令用）：寫進一條關掉的管子（ssh 的 stdin、
    // 走掉的父程序的 stderr）只該得到一個錯誤，不能被 SIGPIPE 直接結束、來不及收回路由與 DNS。
    // Long-running commands that clean up after themselves (`main.rs` restores SIGPIPE's default for the listing
    // commands): a write into a closed pipe (ssh's stdin, the stderr of a parent that left) must only get an error, not
    // end the process by SIGPIPE before the routes and DNS are put back.
    #[cfg(unix)]
    if keeps_running_on_closed_pipes(&cli.command) {
        // SAFETY: SIG_IGN is a valid disposition; changing it is safe at any time.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
    }
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        // Windows 刪不掉正在跑的舊檔，上次更新的備份留到現在才清。/ Windows leaves the previous update's backup for now.
        update::clean_leftovers(&exe);
    }
    // `completions` 在每個 shell 開啟時跑（設定檔裡的那行），不該順便查新版。/ `completions` runs at every shell start; no update check there.
    let check = if matches!(cli.command, Cmd::Update(_) | Cmd::Doctor | Cmd::Dig | Cmd::Carrier(_) | Cmd::VpnHelper(_) | Cmd::VpnServiceHelper(_) | Cmd::Completions(_) | Cmd::Examples(_)) { None } else { update::start() };
    let result = run_command(cli);
    if matches!(result, Ok(0)) {
        update::finish(check);
    }
    // 金鑰檢查擋下、說明已經印過：結束碼 1，不再多一行 `telepy: …`。/ Stopped by the key check (explained): exit 1, no extra line.
    match result {
        Err(e) if e.is::<keycheck::Stopped>() => Ok(1),
        other => other,
    }
}

/// 錯誤的結束碼：Telepy 不收這個登入（401：token 過期、被撤銷、打錯）= 3；收了但不准（403：scope、功能、權限）= 4；
/// 其他 = 1。給 CI 分辨「該換 token」與「該改權限」。
/// The exit code of an error: Telepy refused the sign-in (401: the token expired, was revoked or is wrong) = 3; it
/// was accepted but not allowed (403: scope, feature, permission) = 4; anything else = 1. Lets CI tell "replace the
/// token" from "change its permissions".
/// 印一個錯誤（給人看時 ✗ + 照終端機寬度折行；給腳本時 `telepy: …`）。`main` 與自己決定結束碼的指令用。
/// Print an error (for people a ✗ and wrapped to the terminal; for scripts `telepy: …`). Used by `main` and by
/// commands that pick their own exit code.
pub fn print_error(e: &anyhow::Error) {
    let text = format!("{e:#}");
    let text = clean::text(&text).into_owned();
    if ui::human_err() {
        eout!("{}", ui::failed(&text, ui::prose_width(color::Stream::Err), color::enabled(color::Stream::Err)));
    } else {
        eoutln!("{} {text}", color::err(color::ERROR, "telepy:"));
    }
}

pub fn exit_code(e: &anyhow::Error) -> i32 {
    let status = e.downcast_ref::<api::HttpError>().map(|h| h.status).or_else(|| e.downcast_ref::<api::Explained>().map(|x| x.status));
    match status {
        Some(401) => 3,
        Some(403) => 4,
        _ => 1,
    }
}

/// 通道的 id 寫成文字（拿來跟人打的目標比）。/ A tunnel's id as text, to compare with a target someone typed.
fn id_text(t: &Value) -> String {
    t["id"].to_string()
}

fn run_command(cli: Cli) -> Result<i32> {
    ui::set_plain(cli.plain);
    let server = cli.server.as_deref();
    // `--token` 優先；沒有就讀 `--token-file` / `TELEPY_TOKEN_FILE`。/ `--token` first, else `--token-file` / `TELEPY_TOKEN_FILE`.
    let from_file = match (&cli.token, &cli.token_file) {
        (None, Some(path)) => Some(read_token_file(path)?),
        _ => None,
    };
    let token = cli.token.as_deref().or(from_file.as_deref());
    let open = || Api::open(server, token);
    match cli.command {
        Cmd::Login(a) => login(a, token).map(|_| 0),
        Cmd::Logout => logout().map(|_| 0),
        Cmd::Doctor => doctor(server, token),
        Cmd::Update(a) => update_cmd(a),
        // 只動這台電腦；登入著的話順便撤銷。/ This computer only; signs out on the way when signed in.
        Cmd::Uninstall(a) => uninstall_cmd(a),
        // 用通道 token 跑：Tapi 最後抱著這條通道的鑰匙。只在用 token 時多問一次自己是誰；問不到就照舊。
        // With a tunnel token Tapi ends holding this tunnel's key. Only a token run asks who it is; no answer = as before.
        Cmd::Dig => {
            let machine = Api::open(server, token).ok().filter(|api| api.uses_token()).and_then(|api| api.get("/api/auth/user/profile").ok()).and_then(|me| machine_of(&me)).map(|(tunnel, _)| tunnel);
            // 管線被關掉（`telepy dig | head`）是讀的那一方不要了，不是錯誤。/ A closed pipe is the reader having had enough, not an error.
            match tapi::dig(machine.as_deref()) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(0),
                done => done.map(|_| 0).map_err(Into::into),
            }
        }
        Cmd::Completions(a) => complete::run(a.shell.as_deref()),
        // 範例在 binary 裡，不用登入。/ The examples are built in: no sign-in needed.
        Cmd::Examples(a) => examples::run(&a.query, a.output, &command()),
        // ssh 執行的 ProxyCommand：不用登入（網址與退回的設定都在參數裡）。/ Run by ssh; everything it needs is in its arguments.
        Cmd::Carrier(a) => match (a.prefer.as_str(), a.tcp.as_deref()) {
            ("ssh", Some(tcp)) => carrier::run_ssh_first(&a.url, tcp),
            // 只有網址 = `--via web`；有 --tcp 沒有 --prefer = 舊版寫的行。/ A URL only = `--via web`; --tcp without --prefer = an older line.
            (_, tcp) => carrier::run(&a.url, tcp, tcp.is_some() && carrier::may_fall_back(a.fallback.as_deref(), prefs::fallback(&a.server))),
        },
        // sudo 跑的特權部分：不用登入（root 沒有你的登入資料，需要的都在參數裡）。/ Run under sudo: everything it needs is in its arguments.
        Cmd::VpnHelper(a) => vpn_helper(&a),
        Cmd::VpnService(a) => vpn_service_cmd(&a.action),
        Cmd::VpnServiceHelper(a) => vpn_service_helper(&a),
        // 只讀寫本機的檔，不用登入。/ Only touches a local file: no sign-in needed.
        Cmd::Config(ConfigArgs { action: ConfigAction::Tidy { file, wildcards, check, yes } }) => config_tidy(file, wildcards, check, yes),
        // 這台電腦自己的設定，不用登入。/ This computer's own setting; no sign-in needed.
        Cmd::Config(ConfigArgs { action: ConfigAction::VpnAdmin { value } }) => admin::config(value.as_deref()),
        // 其餘的都要登入：各自開 API。/ Everything else needs a sign-in and opens the API itself.
        Cmd::Whoami(a) => whoami(&open()?, a.json).map(|_| 0),
        Cmd::Ls(a) => ls(&open()?, &a).map(|_| 0),
        Cmd::Status(a) => status(&open()?, &a).map(|_| 0),
        Cmd::Ssh(a) => {
            let api = open()?;
            refuse_machine(&api, "ssh").and_then(|_| ssh(&api, &a))
        }
        Cmd::Scp(a) => {
            let api = open()?;
            refuse_machine(&api, "scp").and_then(|_| scp(&api, &a))
        }
        Cmd::Rsync(a) => {
            let api = open()?;
            refuse_machine(&api, "rsync").and_then(|_| rsync(&api, &a))
        }
        Cmd::Sftp(a) => {
            let api = open()?;
            refuse_machine(&api, "sftp").and_then(|_| sftp(&api, &a))
        }
        Cmd::Forward(a) => {
            let api = open()?;
            refuse_machine(&api, "forward").and_then(|_| forward_cmd(&api, &a))
        }
        Cmd::Vpn(a) => vpn_cmd(open()?, &a),
        Cmd::Proxy(a) => proxy_cmd(open()?, a),
        Cmd::Config(a) => config(&open()?, a),
        Cmd::Exec(a) => exec(&open()?, &a),
        Cmd::Cp(a) => cp(&open()?, &a).map(|_| 0),
        Cmd::Sessions(a) => sessions(&open()?, &a).map(|_| 0),
        Cmd::Recordings(a) => recordings(&open()?, a),
        Cmd::Snippets(a) => snippet_list(&open()?, a).map(|_| 0),
        Cmd::Run(a) => run_snippet(&open()?, &a),
        Cmd::Browse(a) => browse(&open()?, a).map(|_| 0),
        Cmd::Lan(a) => lan(&open()?, a).map(|_| 0),
        Cmd::Api(a) => api_cmd(&open()?, a).map(|_| 0),
        Cmd::Keys(a) => keys_cmd(&open()?, a),
        Cmd::Password(a) => account::password(&open()?, &a),
        Cmd::Mfa(a) => account::mfa(&open()?, a),
        Cmd::Admin(a) => admin_users::run(&open()?, a),
    }
}

/// 表格印到標準輸出：終端機上標題粗體、每格照 `style(欄, 字)` 上色。/ A table on stdout: in a terminal, bold headers and cells styled by `style(column, text)`.
/// 給人看時（終端機）表頭淡色、太寬的欄位縮到放得下；給腳本時（管線、`--plain`）是原本完整的格式。
/// For people (a terminal) the headers are dim and too-wide columns shrink to fit; scripts (a pipe, `--plain`) get the
/// full format as it always was.
fn print_table(headers: &[&str], rows: &[Vec<String>], style: impl Fn(usize, &str) -> anstyle::Style) {
    print_table_sparing(headers, rows, &[], style)
}

/// 同 [`print_table`]；`spare` = 視窗太窄時可以先不印的欄位（最不重要的在前，見 `table::render_human_sparing`）。
/// 給腳本的格式永遠是全部的欄位。
/// Like [`print_table`]; `spare` = the columns a narrow window may go without (the least important first, see
/// `table::render_human_sparing`). The script format always has every column.
fn print_table_sparing(headers: &[&str], rows: &[Vec<String>], spare: &[&str], style: impl Fn(usize, &str) -> anstyle::Style) {
    let colour = color::enabled(color::Stream::Out);
    if ui::human() {
        // 留最後一格不寫：寫滿一整列時有的終端機會先換行。/ The last column stays free: a full row makes some terminals wrap first.
        out!("{}", table::render_human_sparing(headers, rows, colour, style, ui::columns(color::Stream::Out).saturating_sub(1), spare));
    } else {
        out!("{}", table::render_styled(headers, rows, colour, style));
    }
}

fn plain(_: usize, _: &str) -> anstyle::Style {
    color::PLAIN
}

fn print_json(v: &Value) -> Result<()> {
    outln!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

// ---------------------------------------------------------------- login

/// 從檔案讀 token：去掉前後空白（檔案結尾常有換行）；空的或看起來不是 token 就說清楚。
/// Read a token from a file: surrounding whitespace dropped (files often end in a newline); empty or not a token is said plainly.
fn read_token_file(path: &Path) -> Result<String> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read the token file {}", path.display()))?;
    token_from_text(&text).map_err(|e| anyhow!("{} ({})", e, path.display()))
}

/// 一段文字裡的 token（純函式）。/ The token in a piece of text (pure).
pub fn token_from_text(text: &str) -> std::result::Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("the token file is empty".into());
    }
    if !t.starts_with("tpt_") || t.contains(char::is_whitespace) {
        return Err("that is not a Telepy API token (one line starting with tpt_)".into());
    }
    Ok(t.to_string())
}

fn login(a: LoginArgs, global_token: Option<&str>) -> Result<()> {
    let server = creds::normalize_server(&a.url);
    // `--with-token -`：從標準輸入讀（不會留在 shell 的歷史裡）。/ `--with-token -`: read from standard input (stays out of the shell history).
    let with_token = match a.with_token.as_deref() {
        Some("-") => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).context("reading the token from standard input")?;
            Some(token_from_text(&text).map_err(|e| anyhow!("{e} (standard input)"))?)
        }
        _ => a.with_token,
    };
    // `telepy login <url> --token tpt_…`（全域的 --token / TELEPY_TOKEN）或 `--with-token`。/ Either spelling.
    let token = with_token.or_else(|| global_token.map(str::to_string)).filter(|t| !t.is_empty());
    let (kind, secret, client_id) = match token {
        Some(t) => {
            if !t.starts_with("tpt_") {
                bail!("That does not look like a Telepy API token (they start with tpt_).");
            }
            (Kind::Token, creds::Secret { access: t, refresh: None, expires_at: None }, None)
        }
        None => {
            // 只有沒加 --scope 的預設才會被調整；自己指定的原樣送出（伺服器不認得就會說）。
            // Only the default (no --scope) is fitted; an explicit list goes as is, and the server says so if it doesn't know one.
            let optional: &[&str] = if a.scope == DEFAULT_SCOPE { OPTIONAL_DEFAULT_SCOPES } else { &[] };
            let l = oauth::login(&server, &a.scope, optional, a.no_browser)?;
            (Kind::Oauth, l.secret, Some(l.client_id))
        }
    };
    let probe = Api::with_token(&server, &secret.access)?;
    let me = ui::wait("Checking the sign-in", || probe.get("/api/auth/user/profile")).context("check the sign-in")?;
    let store = creds::save_secret(&server, &secret)?;
    creds::save_profile(&api::profile_of(kind, &server, client_id, Some(s(&me, "username").to_string()), store))?;
    let msg = format!("Signed in to {server} as {} (credentials in the {}).", s(&me, "username"), if store == "keyring" { "system keyring" } else { "config file" });
    match tapi::paint_for(color::Stream::Err) {
        // 終端機：Tapi 揮手，訊息在旁邊；不是終端機時輸出跟以前一樣。/ A terminal gets Tapi waving beside it; otherwise unchanged.
        Some(paint) => {
            // 十字髮夾用帳號選的顏色（「每天換一個」照 UTC 日期）。/ The clips wear the account's colour.
            let clip = mascot::clip_color(mascot::clip_name(s(&me, "tapi_color"), mascot::unix_day()));
            for line in tapi::beside(&mascot::render_with(mascot::WAVE, paint, clip), &[&msg], tapi::columns(tapi::Out::Stderr)) {
                eoutln!("{line}");
            }
        }
        None => ui::say(ui::Mark::Ok, &msg),
    }
    Ok(())
}

fn logout() -> Result<()> {
    let Some(p) = creds::load_profile() else {
        ui::say(ui::Mark::Off, "Not signed in.");
        return Ok(());
    };
    if p.kind == Kind::Oauth {
        if let (Some(sec), Some(cid)) = (creds::load_secret(&p.server), p.client_id.as_deref()) {
            if let Some(r) = sec.refresh.as_deref() {
                // 盡力撤銷（伺服器連不上也照樣忘掉本機的）。/ Best effort; local state is forgotten anyway.
                let _ = api::http_client()?.post(format!("{}/api/oauth/revoke", p.server)).form(&[("token", r), ("client_id", cid)]).send();
            }
        }
    }
    creds::forget(&p.server)?;
    complete::forget();
    ui::say(ui::Mark::Ok, &format!("Signed out of {}.", p.server));
    if p.kind == Kind::Token {
        ui::hint("The API token itself still works until you revoke it in Telepy (the API page → Your tokens).");
    }
    Ok(())
}

/// 通道 token（屬於一條通道、不屬於任何人）：profile 的 `credential.machine` → (通道名稱, 裝置上的帳號)。
/// A tunnel token (it belongs to one tunnel, not to a person): the profile's `credential.machine` → (tunnel, account).
pub fn machine_of(me: &Value) -> Option<(String, String)> {
    let m = me.get("credential")?.get("machine").filter(|m| m.is_object())?;
    let tunnel = m["tunnel_name"].as_str().map(str::to_string).unwrap_or_else(|| format!("#{}", m["tunnel_id"]));
    Some((tunnel, m["account"].as_str().unwrap_or("-").to_string()))
}

/// `telepy ssh` 那一類指令走的是 SSH，要一把屬於某個人的 SSH 金鑰；通道 token 沒有，所以先說清楚、指到能用的指令。
/// `telepy ssh` and its kind go over SSH and need a person's SSH key; a tunnel token has none, so this says so
/// first and points at the commands that work.
pub fn machine_refusal(command: &str, tunnel: &str) -> String {
    format!(
        "telepy {command} needs a personal SSH key, and a tunnel token has none: it belongs to the tunnel \"{tunnel}\", not to a person.\n\
         Use these with a tunnel token instead:\n  telepy exec {tunnel} -- <command>   run a command\n  telepy cp <from> <to>               copy files\n  telepy proxy {tunnel}                reach what the device can reach (needs proxy:use)\n  telepy vpn {tunnel}                  route networks through the device (needs proxy:use)"
    )
}

/// 用 token 時先問一次自己是誰：是通道 token 就拒絕 SSH 類的指令。瀏覽器登入不多打這一趟。
/// With a token, ask once who this is and refuse the SSH commands for a tunnel token. Browser sign-ins skip the call.
fn refuse_machine(api: &Api, command: &str) -> Result<()> {
    if !api.uses_token() {
        return Ok(());
    }
    // 問不到就照舊往下走，讓原本的錯誤說話。/ When the answer can't be had, carry on and let the usual error speak.
    let Ok(me) = api.get("/api/auth/user/profile") else { return Ok(()) };
    match machine_of(&me) {
        Some((tunnel, _)) => bail!("{}", machine_refusal(command, &tunnel)),
        None => Ok(()),
    }
}

/// 憑證的代理目的地清單，給人看的一行（沒有清單 = None）。/ A credential's proxy destinations as one line (None = no list).
fn destinations_of(c: &Value) -> Option<String> {
    let list: Vec<&str> = c["proxy_destinations"].as_array()?.iter().filter_map(Value::as_str).collect();
    Some(list.join(", "))
}

fn whoami(api: &Api, as_json: bool) -> Result<()> {
    let me = ui::wait("Asking Telepy who you are", || api.get("/api/auth/user/profile"))?;
    if as_json {
        return print_json(&json!({ "server": api.server, "user": me }));
    }
    if ui::human() {
        let mut g = ui::Group::new("");
        // 通道 token 不是誰的帳號：說它是哪條通道的機器、以哪個帳號登入裝置。/ A tunnel token is nobody's account: name its tunnel and its account on the device.
        match machine_of(&me) {
            Some((tunnel, account)) => {
                g.row("tunnel token", tunnel).styled(color::BOLD);
                g.row("logs in as", account);
            }
            None => {
                g.row("account", s(&me, "username")).styled(color::BOLD);
            }
        }
        g.row("server", api.server.clone());
        if let Some(c) = me.get("credential").filter(|c| c.is_object()) {
            g.row("signed in", format!("via {}", s(c, "name")));
            let scopes: Vec<&str> = c["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            // 一行放四個，不讓一長串 scope 被終端機折得亂七八糟。/ Four a line, so a long run of scopes is never wrapped at random.
            for chunk in scopes.chunks(4) {
                g.row("scopes", chunk.join("  "));
            }
            g.row("tunnels", c["tunnel_ids"].as_array().map(|a| format!("{} tunnel(s)", a.len())).unwrap_or_else(|| "every tunnel".into()));
            if let Some(only) = destinations_of(c) {
                g.row("proxy only to", only);
            }
            if let Some(e) = c["expires_at"].as_str() {
                let soon = table::parse_iso(e).is_some_and(|t| t.saturating_sub(now()) <= 3 * 86_400);
                let row = g.row("expires", ui::moment(e, now()));
                if soon {
                    row.styled(color::WARN);
                }
            } else if c["never_expires"].as_bool() == Some(true) {
                // 不會到期：只有撤銷才會停，所以標出來。/ Never expires: only a revoke stops it, so it is marked.
                g.row("expires", "never").styled(color::WARN);
            }
        }
        ui::print(&[g]);
        return Ok(());
    }
    match machine_of(&me) {
        Some((tunnel, account)) => outln!("tunnel token of {} (logs in as {account}) on {}", color::out(color::BOLD, &tunnel), api.server),
        None => outln!("{} on {}", color::out(color::BOLD, s(&me, "username")), api.server),
    }
    if let Some(c) = me.get("credential").filter(|c| c.is_object()) {
        let scopes: Vec<&str> = c["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        outln!("  via {} · {}", s(c, "name"), scopes.join(" "));
        let tunnels = c["tunnel_ids"].as_array().map(|a| format!("{} tunnel(s)", a.len())).unwrap_or_else(|| "every tunnel".into());
        outln!("  tunnels: {tunnels}");
        if let Some(only) = destinations_of(c) {
            outln!("  proxy only to: {only}");
        }
        if let Some(e) = c["expires_at"].as_str() {
            outln!("  expires: {e}");
        } else if c["never_expires"].as_bool() == Some(true) {
            outln!("  expires: never");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- tunnels

struct Dashboard {
    tunnels: Vec<Value>,
    latency: Value,
}

fn dashboard(api: &Api) -> Result<Dashboard> {
    let d = ui::wait("Reading your tunnels", || api.get("/api/reverse/server/dashboard"))?;
    // 少了清單不能當成「沒有通道」：之後的指令照這份清單做事。/ A missing list is not "no tunnels": what follows acts on it.
    let tunnels = d.at("tunnels").as_array().cloned().ok_or_else(|| anyhow!("Telepy's answer has no tunnel list; try again, or update telepy (`telepy update`)."))?;
    // Tab 補完的名字順手更新；CI 用環境變數的 token 時不留檔。/ Tab completion's names, refreshed on the way; none written for a token from the environment (CI).
    if api.is_stored() {
        complete::remember_tunnels(&api.server, &tunnels);
    }
    Ok(Dashboard { tunnels, latency: d.at("latency").clone() })
}

fn name_of(t: &Value) -> &str {
    s(t, "host_friendly_name")
}

fn find_tunnel<'a>(tunnels: &'a [Value], name: &str) -> Option<&'a Value> {
    tunnels.iter().find(|t| name_of(t) == name).or_else(|| name.parse::<i64>().ok().and_then(|id| tunnels.iter().find(|t| t["id"].as_i64() == Some(id))))
}

/// `<tunnel>[@account]`（或 `account@tunnel`）→ 隧道 + 帳號。/ A target → the tunnel and the account.
fn resolve(tunnels: &[Value], raw: &str) -> Result<(Value, Option<String>)> {
    // 沒給通道名稱（`""`、`@帳號`）：看得到的只有一條時就是它（通道 token 永遠如此）。
    // No tunnel name (`""`, `@account`): the only tunnel in sight, when there is just one (always so for a tunnel token).
    let bare = raw.trim();
    if bare.is_empty() || bare.starts_with('@') {
        let account = bare.strip_prefix('@').filter(|a| !a.is_empty()).map(str::to_string);
        return match tunnels {
            [only] => Ok((only.clone(), account)),
            [] => bail!("There are no tunnels you can use."),
            _ => bail!("Name a tunnel. You can use: {}", tunnels.iter().map(name_of).collect::<Vec<_>>().join(", ")),
        };
    }
    for c in target::candidates(raw) {
        if let Some(t) = find_tunnel(tunnels, &c.tunnel) {
            return Ok((t.clone(), c.account));
        }
    }
    let names: Vec<&str> = tunnels.iter().map(name_of).collect();
    bail!("No tunnel called '{raw}'. You can use: {}", if names.is_empty() { "(none)".to_string() } else { names.join(", ") })
}

/// 這條隧道上要用哪個帳號（給了就照給的、否則預設、否則唯一的那個）。/ Which device account to use.
fn account(api: &Api, tunnel: &Value, wanted: Option<&str>) -> Result<(i64, String)> {
    let id = tunnel["id"].as_i64().unwrap_or_default();
    let v = api.get(&format!("/api/reverse/server/{id}/usernames"))?;
    let list: Vec<(i64, String)> = v.at("usernames").as_array().map(|a| a.iter().map(|u| (u.at("id").as_i64().unwrap_or_default(), s(u, "username").to_string())).collect()).unwrap_or_default();
    let names = || list.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    if list.is_empty() {
        bail!("You have no accounts on '{}'. Ask its owner to allow one.", name_of(tunnel));
    }
    if let Some(w) = wanted {
        return list.iter().find(|(_, n)| n == w).cloned().ok_or_else(|| anyhow!("'{w}' is not an account you can use on '{}'. Allowed: {}", name_of(tunnel), names()));
    }
    if let Some(d) = v.at("default_username_id").as_i64() {
        if let Some(hit) = list.iter().find(|(i, _)| *i == d) {
            return Ok(hit.clone());
        }
    }
    if let (1, Some(only)) = (list.len(), list.first()) {
        return Ok(only.clone());
    }
    bail!("'{}' has several accounts; pick one with {}@<account>: {}", name_of(tunnel), name_of(tunnel), names())
}

fn label_list(t: &Value) -> Vec<String> {
    t["labels"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn group_ids(api: &Api, group: &str) -> Result<Option<i64>> {
    let v = api.get("/api/reverse/tunnel-groups")?;
    let groups = v.at("groups").as_array().cloned().unwrap_or_default();
    let hit = groups.iter().find(|g| s(g, "name").eq_ignore_ascii_case(group) || g["id"].as_i64().map(|i| i.to_string()) == Some(group.to_string()));
    match hit {
        Some(g) => Ok(g["id"].as_i64()),
        None => bail!("No tunnel group called '{group}'. Yours: {}", groups.iter().map(|g| s(g, "name")).collect::<Vec<_>>().join(", ")),
    }
}

fn group_names(api: &Api) -> HashMap<i64, String> {
    api.get("/api/reverse/tunnel-groups")
        .ok()
        .and_then(|v| v.at("groups").as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|g| Some((g["id"].as_i64()?, s(g, "name").to_string())))
        .collect()
}

fn latency_of(d: &Dashboard, t: &Value) -> Option<f64> {
    d.latency.get(t["reverse_port"].as_i64().unwrap_or_default().to_string()).and_then(Value::as_f64)
}

fn filter_tunnels(api: &Api, d: &Dashboard, labels: &[String], group: Option<&str>, online: bool) -> Result<Vec<Value>> {
    let gid = match group {
        Some(g) => group_ids(api, g)?,
        None => None,
    };
    Ok(d.tunnels
        .iter()
        .filter(|t| labels.iter().all(|l| target::label_matches(&label_list(t), l)))
        .filter(|t| gid.is_none() || t["group_id"].as_i64() == gid)
        .filter(|t| !online || matches!(s(t, "health"), "online" | "degraded"))
        .cloned()
        .collect())
}

/// 每條隧道我能用的帳號（並行查；也記給 Tab 補完）。/ The accounts I may use on each tunnel, fetched in parallel (and noted for Tab completion).
fn accounts_of(api: &Api, tunnels: &[Value]) -> Vec<Vec<String>> {
    let found = accounts_fetch(api, tunnels);
    if api.is_stored() {
        let ids = tunnels.iter().map(|t| t["id"].as_i64().unwrap_or_default());
        complete::remember_accounts(&api.server, &ids.zip(found.iter().cloned()).collect::<Vec<_>>());
    }
    found
}

fn accounts_fetch(api: &Api, tunnels: &[Value]) -> Vec<Vec<String>> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = tunnels
            .iter()
            .map(|t| {
                let id = t["id"].as_i64().unwrap_or_default();
                scope.spawn(move || {
                    api.get(&format!("/api/reverse/server/{id}/usernames"))
                        .ok()
                        .and_then(|v| v.at("usernames").as_array().map(|a| a.iter().map(|u| s(u, "username").to_string()).collect()))
                        .unwrap_or_default()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    })
}

fn ls(api: &Api, a: &LsArgs) -> Result<()> {
    let d = dashboard(api)?;
    let list = filter_tunnels(api, &d, &a.label, a.group.as_deref(), a.online)?;
    let accounts = accounts_of(api, &list);
    let groups = group_names(api);
    if a.json {
        let out: Vec<Value> = list
            .iter()
            .zip(&accounts)
            .map(|(t, acc)| {
                json!({
                    "id": t["id"], "name": name_of(t), "health": t["health"], "latency_ms": latency_of(&d, t),
                    "accounts": acc, "labels": t["labels"], "group": t["group_id"].as_i64().and_then(|g| groups.get(&g)),
                    "last_seen_at": t["last_seen_at"], "permission": t["user_permission"], "pinned": t["pinned"],
                })
            })
            .collect();
        return print_json(&Value::Array(out));
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, &format!("No tunnels{}.", if a.label.is_empty() && a.group.is_none() && !a.online { "" } else { " match" }));
        return Ok(());
    }
    let n = now();
    let rows: Vec<Vec<String>> = list
        .iter()
        .zip(&accounts)
        .map(|(t, acc)| {
            vec![
                name_of(t).to_string(),
                s(t, "health").to_string(),
                table::ms(latency_of(&d, t)),
                if acc.is_empty() { "-".into() } else { acc.join(",") },
                label_list(t).join(" "),
                t["group_id"].as_i64().and_then(|g| groups.get(&g).cloned()).unwrap_or_default(),
                if s(t, "health") == "online" || s(t, "health") == "degraded" { "now".into() } else { table::ago(t["last_seen_at"].as_str(), n) },
            ]
        })
        .collect();
    print_table_sparing(&["NAME", "HEALTH", "LATENCY", "ACCOUNTS", "LABELS", "GROUP", "SEEN"], &rows, &["GROUP"], |col, text| match col {
        1 => color::health(text),
        _ if text == "-" => color::DIM,
        _ => color::PLAIN,
    });
    let online = list.iter().filter(|t| s(t, "health") == "online").count();
    ui::footer(&format!("{} tunnel{}, {online} online", list.len(), if list.len() == 1 { "" } else { "s" }));
    Ok(())
}

/// 裝置的位址與連線（`status` 印的那幾行）：對外 IP（附國家 / 網路業者）、Telepy 看到的來源（跟對外 IP 不同時：
/// 中間有代理或 NAT）、每張內網網卡的位址、現在連了多久或最後一次看到是什麼時候。
/// The device's addresses and connection, as `status` prints them: the public IP (with country / network owner), the
/// source Telepy sees when it differs (a proxy or NAT in between), every LAN interface's address, and since when it is
/// connected or when it was last seen.
fn address_lines(e: &Value) -> Vec<(&'static str, String)> {
    let place = |g: &Value| {
        let parts: Vec<&str> = ["country", "org"].iter().filter_map(|k| g[*k].as_str()).filter(|v| !v.is_empty()).collect();
        if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
    };
    let mut out = Vec::new();
    let seen = e["ip"].as_str();
    let public = e["public_ip"].as_str();
    if let Some(ip) = public.or(seen) {
        out.push(("address", format!("{ip}{}", place(if public.is_some() { &e["public_geo"] } else { &e["geo"] }))));
    }
    if let (Some(p), Some(from)) = (public, seen) {
        if p != from {
            out.push(("seen from", from.to_string()));
        }
    }
    for l in e["lan"].as_array().into_iter().flatten() {
        if let Some(ip) = l["ip"].as_str() {
            let prefix = l["prefix"].as_u64().map(|p| format!("/{p}")).unwrap_or_default();
            let iface = l["iface"].as_str().filter(|v| !v.is_empty()).map(|v| format!(" ({v})")).unwrap_or_default();
            out.push(("lan", format!("{ip}{prefix}{iface}")));
        }
    }
    match (e["live"].as_bool(), e["connected_at"].as_str(), e["last_seen_at"].as_str()) {
        (Some(true), Some(at), _) => out.push(("connected", format!("since {at}"))),
        (Some(false), _, Some(at)) => out.push(("last seen", at.to_string())),
        _ => {}
    }
    out
}

/// `status` 給人看的樣子：同樣的資訊分成四組（通道、位址、裝置、上線率）。
/// `status` for people: the same facts in four groups (the tunnel, its addresses, the device, uptime).
fn status_groups(t: &Value, latency: Option<f64>, acc: &[String], conn: &Value, facts: &Value) -> Vec<ui::Group> {
    let mut tunnel = ui::Group::new("Tunnel");
    tunnel.row("name", name_of(t)).styled(color::BOLD);
    tunnel.row("health", s(t, "health")).styled(color::health(s(t, "health")));
    tunnel.row("latency", table::ms(latency));
    tunnel.row("accounts", if acc.is_empty() { "-".to_string() } else { acc.join(", ") });
    if !label_list(t).is_empty() {
        tunnel.row("labels", label_list(t).join("  "));
    }
    tunnel.row("permission", s(t, "user_permission"));
    if t["require_step_up"].as_bool() == Some(true) {
        tunnel.row("note", "this tunnel asks to confirm it's you").hint("tokens can't open sessions on it");
    }
    let mut addresses = ui::Group::new("Addresses");
    for (k, v) in address_lines(&t["endpoint"]) {
        // 時間寫成這台電腦的時區，附上多久了。/ Times in this computer's zone, with how long that is.
        let v = match k {
            "connected" => v.strip_prefix("since ").map(|at| format!("since {}", ui::moment(at, now()))).unwrap_or(v),
            "last seen" => ui::moment(&v, now()),
            _ => v,
        };
        addresses.row(k, v);
    }
    let mut device = ui::Group::new("Device");
    if let Some(h) = t.at("endpoint").at("hostname").as_str() {
        device.row("hostname", h);
    }
    if facts.is_object() {
        for k in ["os", "kernel", "uptime", "load", "disk", "memory"] {
            if let Some(v) = facts.get(k).filter(|v| !v.is_null()) {
                device.row(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        for w in facts["warnings"].as_array().cloned().unwrap_or_default() {
            device.row("warning", w.as_str().map(str::to_string).or_else(|| w.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| w.to_string())).styled(color::WARN);
        }
    }
    let mut uptime = ui::Group::new("Uptime");
    let pct = |v: &Value| v.as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into());
    if conn.is_object() {
        uptime.row("24 hours", pct(conn.at("uptime").at("h24")));
        uptime.row("7 days", pct(conn.at("uptime").at("d7")));
    }
    vec![tunnel, addresses, device, uptime]
}

fn status(api: &Api, a: &StatusArgs) -> Result<()> {
    let d = dashboard(api)?;
    let (t, _) = resolve(&d.tunnels, a.tunnel.as_deref().unwrap_or(""))?;
    let id = t.at("id").as_i64().unwrap_or_default();
    let conn = ui::wait("Reading its connections", || api.get(&format!("/api/reverse/server/{id}/connections"))).unwrap_or(Value::Null);
    let acc = accounts_of(api, std::slice::from_ref(&t)).pop().unwrap_or_default();
    let facts = t.at("endpoint").at("facts").clone();
    if a.json {
        return print_json(&json!({ "tunnel": t, "latency_ms": latency_of(&d, &t), "accounts": acc, "connections": conn, "facts": facts }));
    }
    if ui::human() {
        ui::print(&status_groups(&t, latency_of(&d, &t), &acc, &conn, &facts));
        return Ok(());
    }
    let line = |k: &str, v: String| outln!("{k:<12} {v}");
    line("name", color::out(color::BOLD, name_of(&t)));
    line("health", color::out(color::health(s(&t, "health")), s(&t, "health")));
    line("latency", table::ms(latency_of(&d, &t)));
    line("accounts", if acc.is_empty() { "-".into() } else { acc.join(", ") });
    line("labels", label_list(&t).join(" "));
    line("permission", s(&t, "user_permission").into());
    for (k, v) in address_lines(t.at("endpoint")) {
        line(k, v);
    }
    if let Some(h) = t.at("endpoint").at("hostname").as_str() {
        line("hostname", h.into());
    }
    let pct = |v: &Value| v.as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into());
    if conn.is_object() {
        line("uptime 24h", pct(conn.at("uptime").at("h24")));
        line("uptime 7d", pct(conn.at("uptime").at("d7")));
    }
    if facts.is_object() {
        for k in ["os", "kernel", "uptime", "load", "disk", "memory"] {
            if let Some(v) = facts.get(k).filter(|v| !v.is_null()) {
                line(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        for w in facts.at("warnings").as_array().cloned().unwrap_or_default() {
            outln!("{}      {}", color::out(color::WARN, "warning"), w.as_str().map(str::to_string).or_else(|| w.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| w.to_string()));
        }
    }
    if t.at("require_step_up").as_bool() == Some(true) {
        outln!("note         this tunnel asks to confirm it's you; tokens can't open sessions on it");
    }
    Ok(())
}

// ---------------------------------------------------------------- ssh / scp / sftp / config

fn ssh_dir() -> PathBuf {
    std::env::var_os("TELEPY_SSH_DIR").map(PathBuf::from).unwrap_or_else(|| creds::home_dir().join(".ssh").join("telepy"))
}

fn server_slug(server: &str) -> String {
    server.split("://").nth(1).unwrap_or(server).chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

/// 寫好的 `ssh -F` 檔與它是給哪條隧道、哪個帳號的。/ A written `ssh -F` file and the tunnel + account it is for.
struct Prepared {
    file: PathBuf,
    alias: String,
    tunnel_id: i64,
    tunnel: String,
    account: String,
}

/// 寫好這條隧道 + 帳號的 `ssh -F` 檔，再檢查這台電腦的金鑰進不進得去（`--no-check` 不檢查），回 (檔案, 別名)。
/// Write the `ssh -F` file for a tunnel + account, check that this computer's key gets in (unless `--no-check`).
fn prepare_ssh(api: &Api, raw: &str, opts: &SshOpts) -> Result<(PathBuf, String)> {
    let p = write_ssh_config(api, raw, opts)?;
    // 交給 OpenSSH 之前先問 Telepy 這台電腦的金鑰進不進得去（被擋就說哪一關、為什麼、怎麼修）。
    // Before OpenSSH: ask Telepy whether this computer's key gets in (a refusal says which hop, why and the fix).
    if !opts.no_check {
        keycheck::before_ssh(api, &keycheck::Target { tunnel_id: p.tunnel_id, tunnel: &p.tunnel, account: &p.account }, &p.file, &p.alias, &extra_opts(opts))?;
    }
    Ok((p.file, p.alias))
}

fn write_ssh_config(api: &Api, raw: &str, opts: &SshOpts) -> Result<Prepared> {
    let d = dashboard(api)?;
    let (t, wanted) = resolve(&d.tunnels, raw)?;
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
fn proxy_for(exe: &str, url: &str, tcp: Option<&str>, via: &str, server: &str) -> String {
    let auto = via == "auto";
    sshcfg::carrier_command(exe, url, tcp.filter(|_| auto), server)
}

/// 還有人給 `--fallback`（舊腳本、`TELEPY_SSH_FALLBACK`）：照跑，說一聲已經用不到了。
/// Someone still passes `--fallback` (an older script, `TELEPY_SSH_FALLBACK`): carry on, and say it does nothing now.
fn fallback_gone(value: Option<&str>) {
    if value.is_some_and(|v| !v.trim().is_empty()) {
        eoutln!("telepy: --fallback (TELEPY_SSH_FALLBACK) does nothing now: Telepy's SSH port is tried first and its web port when that doesn't answer (--via auto); --via ssh or --via web keeps to one.");
    }
}

/// carrier 要連的地方：(網頁 port 的 WebSocket 網址, SSH 的 port `主機:port`)。伺服器太舊、沒給 `ws_url` 就是 None。
/// `TELEPY_WS_URL` 可以換掉網址（鏡像 / 測試）。/ Where the carrier goes: (the web port's WebSocket URL, the SSH port
/// as `host:port`); None when the server sends no `ws_url` (too old). `TELEPY_WS_URL` replaces the URL (mirrors / tests).
fn carrier_target(cfg: &Value) -> Option<(String, Option<String>)> {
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
fn exe_for_config() -> Result<String> {
    let exe = std::env::current_exe().context("where is telepy?")?;
    let name = if cfg!(windows) { "telepy.exe" } else { "telepy" };
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    let on_path = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|c| c.is_file()));
    Ok(match on_path.and_then(|p| canon(&p)) {
        Some(found) if canon(&exe).as_ref() == Some(&found) => "telepy".to_string(),
        _ => sshcfg::config_path(&exe),
    })
}

fn extra_opts(opts: &SshOpts) -> Vec<String> {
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

fn ssh(api: &Api, a: &SshArgs) -> Result<i32> {
    let (file, alias) = prepare_ssh(api, &a.target, &a.opts)?;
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
fn forward_cmd(api: &Api, a: &ForwardArgs) -> Result<i32> {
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
    let (file, alias) = prepare_ssh(api, &a.target, &a.opts)?;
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
fn open_in_browser(url: &str) -> std::io::Result<()> {
    if std::env::var_os("TELEPY_NO_BROWSER").is_some() || oauth::open_browser(url) {
        Ok(())
    } else {
        Err(std::io::Error::other("no browser opener worked"))
    }
}

fn scp(api: &Api, a: &ScpArgs) -> Result<i32> {
    let remote: Vec<(usize, String, String)> = a.paths.iter().enumerate().filter_map(|(i, p)| target::parse_remote(p).map(|(t, path)| (i, t, path))).collect();
    let Some((_, tgt, _)) = remote.first() else { bail!("Write the remote side as <tunnel>[@account]:<path>.") };
    if remote.iter().any(|(_, t, _)| t != tgt) {
        bail!("All remote paths must be on the same tunnel and account.");
    }
    let (file, alias) = prepare_ssh(api, tgt, &a.opts)?;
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

fn rsync(api: &Api, a: &RsyncArgs) -> Result<i32> {
    let (tgt, remotes) = rsync_remotes(&a.args)?;
    let opts = SshOpts { identity: a.identity.clone(), ssh_opt: a.ssh_opt.clone(), via: a.via.clone(), fallback: a.fallback.clone(), no_check: a.no_check };
    let (file, alias) = prepare_ssh(api, &tgt, &opts)?;
    let mut cmd = Command::new("rsync");
    cmd.args(rsync_argv(&a.args, &remotes, &file, &alias, &extra_opts(&opts)));
    hand_over(cmd).map_err(|e| if e.to_string().contains("is OpenSSH installed") { anyhow!("cannot run rsync: is it installed on this computer?") } else { e })
}

/// `telepy vpn <通道> [網段…]`：裝置後面整個網段像在現場一樣用（TCP，加上指定網域的名稱）。`ssh -D` 開 SOCKS
/// （裝置的 sshd 開 direct-tcpip），再用 root 開虛擬網卡把網段導過去（`sudo telepy _vpn`）。裝置上不跑任何東西：
/// 名稱也交給 sshd 用裝置自己的方式解析（假 IP，見 `vpn_engine.rs`）。SSH 斷了會自己重連。
/// `telepy vpn <tunnel> [networks…]`: whole networks behind a device as if you were there. `ssh -D` gives SOCKS (the
/// device's sshd opens direct-tcpip), then root brings up a TUN device routing the networks there (`sudo telepy _vpn`; on Windows the whole command
/// runs in an administrator terminal and the device is a Wintun adapter, see `wintun.rs`).
/// Nothing runs on the device: names are handed to sshd too, which resolves them the device's way (fake IPs, see
/// `vpn_engine.rs`). A dropped SSH connection is reconnected.
fn vpn_cmd(api: Api, a: &VpnArgs) -> Result<i32> {
    // 之後啟動的 ssh 繼承這個上限：每條經 VPN 的連線在 `ssh -D` 裡是一個檔案代號（macOS 預設只給 256 個）。
    // The ssh started later inherits this limit: every connection through the VPN is one file descriptor in `ssh -D` (macOS gives 256 by default).
    vpn_engine::raise_open_files();
    let d = dashboard(&api)?;
    // 通道名稱可以省略：第一個字是網段而不是通道時，它是網段。/ The tunnel may be left out: a first word that is a network and not a tunnel is a network.
    let names: Vec<String> = d.tunnels.iter().flat_map(|t| [name_of(t).to_string(), t["id"].to_string()]).collect();
    let (target, given_nets) = vpn::split_target(a.target.as_deref(), &a.nets, &names);
    let (t, _) = resolve(&d.tunnels, &target)?;
    let name = name_of(&t);
    // 之後的訊息（「開始：telepy vpn …」）要寫得出通道。/ Later messages ("Start it: telepy vpn …") name the tunnel.
    let target = if target.is_empty() { name.to_string() } else { target };
    // 走哪條路：人預設用自己的 SSH 金鑰；通道 token 沒有，只能經 Telepy 的裝置代理。
    // Which path: people use their own SSH key by default; a tunnel token has none, so only the device proxy.
    let machine = if api.uses_token() { api.get("/api/auth/user/profile").ok().and_then(|me| machine_of(&me)) } else { None };
    let over_proxy = match (a.over.as_deref(), &machine) {
        (Some("ssh"), Some((tunnel, _))) => bail!("A tunnel token has no SSH key: it belongs to the tunnel \"{tunnel}\", not to a person. Leave out --over ssh and the VPN goes through Telepy's device proxy instead."),
        (Some("proxy"), _) | (None, Some(_)) => true,
        _ => false,
    };
    if over_proxy && a.carrier {
        bail!("--carrier starts the device's carrier over SSH, and the proxy path has no SSH session on the device. Leave it out{}.", if machine.is_some() { "" } else { ", or use --over ssh" });
    }
    let proxy_account = if over_proxy { Some(vpn_proxy_account(&api, &t, &target, machine.is_some())?) } else { None };
    let device_nets = vpn::default_nets(t.at("endpoint").at("lan"));
    let mut nets: Vec<vpn::Net> = given_nets.iter().map(|n| vpn::parse_net(n)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    let named = !nets.is_empty();
    if a.all {
        nets = vec![vpn::EVERYTHING];
    } else if !named {
        nets = device_nets.clone();
        if nets.is_empty() {
            bail!("Telepy doesn't know {name}'s networks yet. Name them: telepy vpn {} 192.168.1.0/24 (or send everything through it: --all)", target);
        }
        ui::tell(color::PLAIN, &format!("Networks behind {name}: {}", nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")));
        ui::tell(color::DIM, "  The ones its own interfaces are on. Other networks it can reach (another subnet, the internet) aren't included: name them, or use --all.");
    }
    // 這台電腦自己的網段。自己指定的只提醒；預設的（與 --all 時裝置的內網）整段導過去會切斷自己的網路，改成把 Telepy
    // 知道的那幾台主機一台一台導過去。
    // This computer's own networks. Named ones only get a note; a default one (and, with --all, the device's own LAN)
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
            let list = mine.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
            ui::tell(color::PLAIN, &format!("Note: this computer is on {list} too; while the VPN runs, those addresses go to the device instead."));
        }
    } else if !mine.is_empty() || a.all {
        // 被這台電腦自己的網段蓋住的位址：預設模式是裝置那幾段裡重疊的；--all 是任何落在自己網段裡的已知主機。
        // Addresses shadowed by this computer's own networks: the device's overlapping ones by default; with --all any
        // known host that falls inside a network this computer is on.
        let shadow: Vec<vpn::Net> = if a.all { own_nets.clone() } else { mine.clone() };
        // 那邊已知的主機：掃描看過 / 手動加的，加上裝置自己的位址。/ The hosts known there: scanned or added by hand, plus the device's own addresses.
        let mut known: Vec<std::net::Ipv4Addr> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|n| n.at("ip").as_str()?.parse().ok()).collect();
        known.extend(hosts_of(&api).iter().filter_map(|h| h["address"].as_str()?.parse::<std::net::Ipv4Addr>().ok()));
        // 這邊另有其人的位址：自己的、閘道、DNS。/ Addresses that are someone else here: this computer's, its gateway, its DNS.
        let mut avoid: Vec<std::net::Ipv4Addr> = own.iter().map(|(ip, _)| *ip).collect();
        avoid.extend(own_default_route().and_then(|r| r.gateway));
        avoid.extend(own_nameservers());
        let (routes, skipped) = vpn::host_routes(&known, &shadow, &avoid);
        if !mine.is_empty() {
            let list = mine.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
            ui::tell(color::PLAIN, &format!("Left out {list}: this computer is on it too, so routing all of it away would cut your own network."));
        } else if !routes.is_empty() || !skipped.is_empty() {
            ui::tell(color::PLAIN, &format!("Some hosts behind {name} have addresses on a network this computer is on too; that network stays local."));
        }
        if !routes.is_empty() {
            ui::tell(color::PLAIN, &format!("  Routing the {} host(s) Telepy knows there one by one instead: {}", routes.len(), routes.iter().map(|n| n.addr.to_string()).collect::<Vec<_>>().join(", ")));
        }
        if !skipped.is_empty() {
            ui::tell(color::PLAIN, &format!("  Not routed: {} (here that is this computer, its gateway or its DNS server).", skipped.iter().map(|ip| ip.to_string()).collect::<Vec<_>>().join(", ")));
        }
        if !mine.is_empty() {
            ui::tell(color::PLAIN, &format!("  A host that isn't listed? Name it: telepy vpn {} 192.168.1.50   (telepy lan scan {} finds them)", target, target));
        }
        if !a.all {
            nets = keep;
        }
        nets.extend(routes);
        if nets.is_empty() {
            bail!("Every network behind {name} is one this computer is on too, and Telepy knows no host there yet. Name the hosts you want, e.g. telepy vpn {} 192.168.1.50", target);
        }
    }
    let domains: Vec<String> = a.dns_domain.iter().map(|d| vpn::check_domain(d)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    // Apple 的 sshd 收到「用名稱轉送」會整條斷線（見 docs/device-connections.md），Mac 上名稱不轉。
    // Apple's sshd drops the whole connection on a forward to a name, so names are not carried to a Mac.
    if a.dns_server.is_some() && domains.is_empty() {
        bail!("--dns-server answers the names under --dns-domain; add the domain too, e.g. --dns-domain corp.lan");
    }
    // 名稱：有 DNS 伺服器就問它；有 carrier 就請裝置查；否則交給裝置的 sshd（SOCKS 帶名稱），Mac 的 sshd 不行。
    // Names: asked of the DNS server when given; looked up by the carrier with --carrier; else handed to the device's
    // sshd (SOCKS with a name), which a Mac's can't take.
    // 經代理時名稱由 Telepy 用裝置自己的方式查（Mac 也行），不交給 sshd。/ Over the proxy, Telepy looks names up the device's way (a Mac too).
    let mac = vpn::device_is_mac(t.at("endpoint").at("facts")) && !over_proxy;
    // carrier：預設就用（裝置上有的話）；`--no-carrier` 不用；經代理時沒有 SSH，用不了。
    // The carrier: used by default (when the device has one); not with `--no-carrier`; not over the proxy, which has no SSH.
    let use_carrier = !a.no_carrier && !over_proxy;
    if !domains.is_empty() && a.dns_server.is_none() && !use_carrier && mac {
        bail!(
            "{name} is a Mac: Apple's sshd ends the whole connection when asked to reach a name, so it can't find names for you. Use the device's carrier (leave out --no-carrier), name the network's DNS server (--dns-server 192.168.1.1), use addresses (telepy lan ls {} lists the hosts), or put the names in this computer's /etc/hosts.",
            target
        );
    }
    let ssh = if over_proxy { None } else { Some(prepare_ssh(&api, &target, &a.opts)?) };
    // 連 Telepy 的那條不能自己導進自己：路由範圍蓋到伺服器時，讓伺服器的位址照原本的路走（/32 例外）。
    // The connection to Telepy must not be routed into itself: when the routed networks cover the server, its addresses
    // keep their original path (a /32 exception each).
    let mut servers: Vec<String> = url::Url::parse(&api.server).ok().and_then(|u| u.host_str().map(str::to_string)).into_iter().collect();
    for h in ssh.as_ref().map(|(file, _)| vpn::config_hostnames(&std::fs::read_to_string(file).unwrap_or_default())).unwrap_or_default() {
        if !servers.contains(&h) {
            servers.push(h);
        }
    }
    let server_ips: Vec<std::net::Ipv4Addr> = servers
        .iter()
        .filter_map(|h| std::net::ToSocketAddrs::to_socket_addrs(&(h.as_str(), 443)).ok())
        .flatten()
        .filter_map(|a| match a.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
            _ => None,
        })
        .collect();
    let bypass = if vpn::swallows(&nets, &server_ips).is_some() { servers.clone() } else { Vec::new() };
    if !bypass.is_empty() && own_default_route().is_none() {
        bail!("These networks include the Telepy server itself, and this computer has no default route to keep it on. Pick narrower networks.");
    }
    let plan = VpnPlan { nets, domains, dns_server: a.dns_server, carrier: use_carrier, sshd_names: !mac, bypass, block_v6: a.all };
    if a.check {
        let addrs: Vec<String> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|n| n.at("ip").as_str().map(str::to_string)).collect();
        if !addrs.is_empty() {
            ui::tell_out(color::PLAIN, &format!("{name} itself is {} on its network.", addrs.join(", ")));
        }
        let hosts = hosts_of(&api);
        let path = vpn_path(api, ssh, &t, proxy_account, &a.opts);
        return vpn_check(path, &plan, name, &target, &hosts, &a.probe);
    }
    let path = vpn_path(api, ssh, &t, proxy_account, &a.opts);
    vpn_run(path, &plan, name)
}

/// VPN 的本機 SOCKS 從哪裡來：自己的 `ssh -D`，或 Telepy 的裝置代理（`/ws/proxy/`，用 token、不需 SSH 金鑰）。
/// Where the VPN's local SOCKS comes from: one's own `ssh -D`, or Telepy's device proxy (`/ws/proxy/`, a token, no SSH key).
enum VpnPath {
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
enum SocksSource {
    Ssh(std::process::Child),
    Proxy(proxy::Background),
}

impl SocksSource {
    fn end(self) {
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
fn vpn_proxy_account(api: &Api, t: &Value, target: &str, machine: bool) -> Result<Option<String>> {
    let info = match api.get("/api/proxy/tunnels") {
        Ok(v) => v,
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            if machine && code == "token_scope" {
                bail!("This tunnel token can't carry a VPN: it lacks proxy:use (\"Use your devices as a network proxy\"). Make one with it ticked on the tunnel's page: Access → Tunnel tokens.");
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
        bail!("{name} can't be used through the device proxy with this sign-in.");
    };
    match p["blocked"].as_str() {
        Some("step_up") => bail!("{name} asks for verification before every session, so it can't carry a VPN over the device proxy."),
        Some("no_account") => bail!("{name}: no device account you may use."),
        Some("offline") => bail!("{name} is offline."),
        _ => {}
    }
    let id = t["id"].to_string();
    let asked = target::candidates(target).into_iter().find(|c| c.tunnel == name || c.tunnel == id).and_then(|c| c.account);
    Ok(asked.or_else(|| p["default_account"].as_str().map(str::to_string)))
}

/// `telepy proxy [<tunnel>[@account]]`：沒給通道 = 列出能代理的通道；給了 = 在這台電腦開代理（見 `proxy.rs`）。
/// `telepy proxy [<tunnel>[@account]]`: without a tunnel, the tunnels you may proxy through; with one, the proxy on this
/// computer (see `proxy.rs`).
fn proxy_cmd(mut api: Api, a: ProxyArgs) -> Result<i32> {
    let mut first = api.get("/api/proxy/tunnels");
    // 這次登入是在有 proxy 權限之前做的（瀏覽器登入）：在終端機上就直接重新登入一次補上，不用人自己查要加什麼。
    // A browser sign-in from before the proxy permission existed: on a terminal, sign in again right here to add it,
    // instead of leaving the person to work out what to ask for.
    let scope_missing = |e: &anyhow::Error| e.downcast_ref::<api::HttpError>().is_some_and(|h| h.body.at("code") == "token_scope");
    if first.as_ref().is_err_and(scope_missing) && api.is_stored() && !api.is_token() && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        ui::tell(color::PLAIN, "This sign-in doesn't include the proxy permission yet (it was made before it existed). Signing in again to add it…");
        let server = api.server.clone();
        login(LoginArgs { url: server.clone(), with_token: None, scope: DEFAULT_SCOPE.to_string(), no_browser: false }, None)?;
        api = Api::open(Some(&server), None)?;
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
    let blocked = |t: &Value| match t["blocked"].as_str() {
        Some("step_up") => "asks for verification before every session: not through the proxy",
        Some("no_account") => "no device account you may use",
        Some("offline") => "offline",
        _ => "",
    };
    let Some(target) = a.target.as_deref() else {
        if a.json {
            outln!("{}", serde_json::to_string_pretty(&info)?);
            return Ok(0);
        }
        if info.at("enabled") == false {
            ui::say(ui::Mark::Warn, "The device proxy is turned off on this server. An administrator can turn it back on in Site settings → Features → Device proxy.");
        }
        if tunnels.is_empty() {
            ui::say(ui::Mark::Off, "No tunnels to proxy through.");
            return Ok(0);
        }
        let rows: Vec<Vec<String>> = tunnels
            .iter()
            .map(|t| {
                let accounts: Vec<&str> = t["accounts"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                vec![s(t, "name").to_string(), accounts.join(","), blocked(t).to_string()]
            })
            .collect();
        print_table(&["TUNNEL", "ACCOUNTS", "NOTE"], &rows, plain);
        ui::hint(&format!("Start one: telepy proxy <tunnel>   (apps connect to {} with a token that has proxy:use)", s(info.at("endpoints"), "websocket")));
        return Ok(0);
    };
    let found = target::candidates(target).into_iter().find_map(|c| tunnels.iter().find(|t| s(t, "name") == c.tunnel || id_text(t) == c.tunnel).map(|t| (t.clone(), c.account)));
    let Some((t, account)) = found else {
        let names: Vec<&str> = tunnels.iter().map(|t| s(t, "name")).collect();
        bail!("No tunnel called '{target}' that you may proxy through. You can use: {}", if names.is_empty() { "(none)".to_string() } else { names.join(", ") });
    };
    let name = s(&t, "name").to_string();
    if !blocked(&t).is_empty() {
        bail!("{name}: {}.", blocked(&t));
    }
    let account = account.or_else(|| t.at("default_account").as_str().map(str::to_string));
    if account.is_none() {
        let accounts: Vec<&str> = t.at("accounts").as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        bail!("{name} has several accounts and no default. Pick one: telepy proxy {name}@{}", accounts.first().copied().unwrap_or("<account>"));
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
                    Ok(_) => ui::say(ui::Mark::Ok, &format!("Opened {} with the proxy (its own profile: your everyday browser is untouched).", exe.file_name().and_then(|n| n.to_str()).unwrap_or("a browser"))),
                    Err(e) => ui::say(ui::Mark::Warn, &format!("Could not start the browser ({e}). Set your browser's proxy to http://127.0.0.1:{port} yourself.")),
                },
                None => ui::say(ui::Mark::Warn, &format!("No Chrome, Chromium, Edge or Brave found. Set your browser's proxy to http://127.0.0.1:{port} yourself.")),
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
struct VpnPlan {
    nets: Vec<vpn::Net>,
    domains: Vec<String>,
    dns_server: Option<std::net::Ipv4Addr>,
    /// 用裝置上已有的 carrier（ping、UDP、查名稱）。/ Use the carrier already on the device (ping, UDP, names).
    carrier: bool,
    /// 名稱能不能交給裝置的 sshd（Mac 不行）。/ Whether names may go to the device's sshd (not on a Mac).
    sshd_names: bool,
    /// 要留在原本路上的主機（路由範圍蓋到 Telepy 伺服器時）。/ Hosts kept on their own path (when the routes cover the Telepy server).
    bypass: Vec<String>,
    /// IPv6 收進來拒絕掉（--all）。/ Take IPv6 in and refuse it (--all).
    block_v6: bool,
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

/// Ctrl-C / SIGTERM 之後收工（不讓 telepy 先走，等引擎把設定收回）。/ Set by Ctrl-C / SIGTERM: stop after the engine undid its setup.
static VPN_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn vpn_on_stop(_: libc::c_int) {
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn vpn_stopping() -> bool {
    VPN_STOP.load(std::sync::atomic::Ordering::SeqCst)
}

/// 這條 VPN 的連線在 Telepy 被結束了（即時 session 頁的「結束」、失去權限）：停下來，不重連。只有 `telepy vpn` 自己
/// 的程序會設；特權那一半在另一個程序時，它經 `VPN_STOP` 的那幾條路（關掉的管子、`vpn_link`）知道。
/// This VPN's connection was ended in Telepy (End on the Live sessions page, access lost): stop, don't reconnect. Only
/// set in `telepy vpn`'s own process; a privileged half in another process learns it the way it learns `VPN_STOP` (the
/// closed pipe, `vpn_link`).
/// 0 = 沒有；不然是要用的結束碼（`vpn::EXIT_ENDED` / `vpn::EXIT_NOT_ALLOWED`）。/ 0 = not ended; otherwise the exit code to use.
static VPN_ENDED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub(crate) fn vpn_ended() -> bool {
    VPN_ENDED.load(std::sync::atomic::Ordering::SeqCst) != 0
}

/// 引擎要收工了：顧 SSH 的那一邊不要再重連。/ The engine is stopping: the side keeping SSH up must not reconnect.
pub(crate) fn vpn_stop_now() {
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Linux：telepy 被硬停（kill -9）時這個子程序跟著結束，不留一條連到裝置的線。
/// Linux: the child ends with a killed telepy, so no line to the device is left behind.
fn dies_with_us(c: &mut Command) {
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = c;
}

/// `--carrier` 的本機轉接：特權那一半連到 127.0.0.1 的這個 port、先送 32 位元組的通行碼（存在只有這個帳號讀得到的
/// 檔案），這裡再開一條 SSH 在裝置上找並啟動 carrier 的 agent，兩邊對接。引擎一次只用一條、斷了會再連；每條連線
/// 各有自己的 thread（[`agent_bridge_conn`]），所以一條卡住的 ssh 擋不住下一條。
/// The `--carrier` bridge: the privileged half connects to this 127.0.0.1 port and sends the 32-byte token first (kept
/// in a file only this account can read); then another SSH session finds and starts the carrier's agent on the device,
/// and the two are joined. The engine uses one at a time and reconnects when it drops; each connection has a thread of
/// its own ([`agent_bridge_conn`]), so a stuck ssh cannot hold up the next one.
fn agent_bridge(make: impl Fn() -> Command + Send + Sync + 'static, no_tcp: bool) -> Result<(u16, PathBuf, Vec<u8>)> {
    use rand::RngCore;
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let mut token = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut token);
    let dir = creds::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("vpn-agent-{}.token", std::process::id()));
    {
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        // Windows：設定目錄在使用者自己的 %APPDATA% 底下，本來就只有這個帳號（與管理員）讀得到。
        // Windows: the config directory is under the user's own %APPDATA%, readable by this account (and administrators) only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        let mut f = open.open(&path).context("writing the carrier bridge's token")?;
        f.write_all(&token)?;
    }
    let expected = token.clone();
    if let Err(e) = std::thread::Builder::new().name("carrier-bridge".into()).spawn(move || serve_agent_bridge(listener, expected, make, no_tcp)) {
        let _ = std::fs::remove_file(&path);
        return Err(anyhow!("starting the carrier bridge: {e}"));
    }
    Ok((port, path, token))
}

/// 這個指令跑很久、而且結束前要收尾（VPN 的路由與 DNS、代理、特權那一半、VPN 服務）：寫進關掉的管子不該讓它
/// 被 SIGPIPE 結束。/ Whether this command runs long and must clean up before it ends (the VPN's routes and DNS, the
/// proxy, the privileged half, the VPN service): a write into a closed pipe must not end it by SIGPIPE.
#[cfg(unix)]
fn keeps_running_on_closed_pipes(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::Vpn(_) | Cmd::Proxy(_) | Cmd::VpnHelper(_) | Cmd::VpnServiceHelper(_))
}

/// 同時在驗通行碼的連線最多幾條；再多的直接關掉（通行碼要在 5 秒內送到，正常只有引擎那一條）。
/// At most this many connections checking their token at once; more are closed at once (the token is due within 5 s,
/// and normally only the engine's one is there).
const BRIDGE_PENDING_MAX: usize = 8;

/// 正在用的那條轉接：它的 socket、它的 ssh，以及叫它收工的鈴。下一條連線（引擎已經放棄這條）用 [`BridgeLink::end`]
/// 把它整個收掉，不靠它的 pump 自己發現：ssh 不讀 stdin 時往它寫的 pump 會一直卡在寫入，Windows 上別的 thread 關掉
/// socket 也叫不醒卡在讀取的那一個。
/// The bridge connection in use: its socket, its ssh, and the bell that ends it. The next connection (the engine gave
/// up on this one) ends it whole with [`BridgeLink::end`] instead of waiting for its pumps to notice: a pump writing to
/// an ssh that reads no stdin stays stuck in the write, and on Windows closing the socket from another thread does not
/// wake a read blocked on it.
struct BridgeLink {
    /// 接受的順序：較舊的不能取代較新的。/ The order of acceptance: an older one never replaces a newer one.
    seq: u64,
    sock: std::net::TcpStream,
    child: std::sync::Arc<std::sync::Mutex<std::process::Child>>,
    done: std::sync::mpsc::Sender<()>,
}

impl BridgeLink {
    fn end(&self) {
        let _ = self.child.locked().kill();
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
        let _ = self.done.send(());
    }
}

/// 轉接的接聽迴圈：每條連線一個 thread。/ The bridge's accept loop: a thread per connection.
fn serve_agent_bridge(listener: std::net::TcpListener, expected: Vec<u8>, make: impl Fn() -> Command + Send + Sync + 'static, no_tcp: bool) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let expected = std::sync::Arc::new(expected);
    let make = std::sync::Arc::new(make);
    let current: std::sync::Arc<std::sync::Mutex<Option<BridgeLink>>> = std::sync::Arc::default();
    let pending = std::sync::Arc::new(AtomicUsize::new(0));
    let mut seq: u64 = 0;
    for conn in listener.incoming() {
        if vpn_stopping() {
            break;
        }
        let Ok(conn) = conn else { continue };
        if pending.load(Ordering::SeqCst) >= BRIDGE_PENDING_MAX {
            continue;
        }
        pending.fetch_add(1, Ordering::SeqCst);
        seq = seq.saturating_add(1);
        let order = seq;
        let (expected, make, current, waiting) = (expected.clone(), make.clone(), current.clone(), pending.clone());
        // 開不出 thread（資源用完）就放掉這條，迴圈照常：不能讓整個轉接倒下。
        // A thread that cannot be started (out of resources) drops this connection and the loop goes on: the bridge must not fall over.
        let started = std::thread::Builder::new().name("carrier-bridge-conn".into()).spawn(move || agent_bridge_conn(order, conn, &expected, &current, &*make, no_tcp, &waiting));
        if started.is_err() {
            pending.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// 轉接的一條連線：驗通行碼、開 ssh、兩邊對接，任一邊結束（或被下一條取代）就把整條收掉：結束 ssh、馬上回收它、關掉
/// socket。
/// - 引擎那頭結束就結束 ssh：不靠 ssh 自己在 stdin 關掉後離開（網路卡住時它可能一直不走）。
/// - 新的一條通過通行碼、ssh 也起來了，才取代上一條（[`BridgeLink::end`]）：引擎一次只用一條，新的來了表示它已經
///   放棄舊的。ssh 起不來就只是關掉這條，引擎會再連。
/// - ssh 被結束後馬上回收，不等 pump：共用的主連線（ControlMaster）可能還握著它的 stdout。pump 的 thread 在自己的
///   管子關掉時結束。
///
/// One connection of the bridge: check the token, start ssh, join the two, and when either side ends (or the next
/// connection replaces it) end the whole of it: end ssh, reap it at once, close the socket.
/// - When the engine's side ends ssh is ended too, instead of trusting ssh to leave once its stdin closes (on a stuck
///   network it may never).
/// - A new connection replaces the previous one ([`BridgeLink::end`]) only once its token passed and its ssh started:
///   the engine uses one at a time, so a new one means it gave up on the old. An ssh that cannot start only closes this
///   connection, and the engine connects again.
/// - A killed ssh is reaped at once, not after the pumps: a shared master connection (ControlMaster) may still hold its
///   stdout. The pumps' threads end when their own pipes close.
fn agent_bridge_conn(seq: u64, mut conn: std::net::TcpStream, expected: &[u8], current: &std::sync::Mutex<Option<BridgeLink>>, make: &dyn Fn() -> Command, no_tcp: bool, pending: &std::sync::atomic::AtomicUsize) {
    use std::io::{Read, Write};
    use std::net::Shutdown;
    let mut got = [0u8; 32];
    let passed = read_within(&mut conn, &mut got, std::time::Duration::from_secs(5)) && got[..] == *expected;
    pending.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if !passed {
        return;
    }
    let _ = conn.set_read_timeout(None);
    let _ = conn.set_nodelay(true);
    let mut cmd = make();
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let Ok(mut child) = cmd.spawn() else { return };
    let (Some(mut cin), Some(mut cout), Some(err), Ok(mut back), Ok(mine), Ok(ctl)) = (child.stdin.take(), child.stdout.take(), child.stderr.take(), conn.try_clone(), conn.try_clone(), conn.try_clone()) else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    let (done, finished) = std::sync::mpsc::channel::<()>();
    // 先放掉 `current` 的鎖再收上一條：`end` 還要拿那條 ssh 的鎖。/ Let `current`'s lock go before ending the previous
    // one: `end` takes that ssh's lock too.
    let link = BridgeLink { seq, sock: mine, child: child.clone(), done: done.clone() };
    let previous = {
        let mut now = current.locked();
        if now.as_ref().is_some_and(|l| l.seq > seq) {
            // 比這條新的已經在用了（這條在半路耽擱了，引擎早就放棄它）：收掉自己。
            // A newer one is already in use (this one was delayed on the way and the engine gave up on it): end this one.
            Err(link)
        } else {
            Ok(now.replace(link))
        }
    };
    match previous {
        Ok(Some(old)) => old.end(),
        Ok(None) => {}
        Err(stale) => {
            stale.end();
            let _ = child.locked().wait();
            return;
        }
    }
    let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f).is_ok();
    // stderr 的 thread 開不出來時，管子的讀端跟著關掉：ssh 寫 stderr 會失敗，但不會卡住。
    // When the stderr thread cannot start its pipe's read end closes with it: ssh's stderr writes fail instead of blocking.
    spawn(
        "carrier-bridge-err",
        Box::new(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(err).lines().map_while(std::result::Result::ok) {
                if vpn::ssh_stderr_line(&line) == vpn::SshLine::Keep && !line.starts_with("Warning: Permanently added") && !line.starts_with("debug") {
                    eoutln!("{}", ui::stamped(&format!("  carrier: {line}")));
                }
            }
        }),
    );
    let up_done = done.clone();
    let up = spawn(
        "carrier-bridge-up",
        Box::new(move || {
            pump(&mut conn, &mut cin);
            let _ = up_done.send(());
        }),
    );
    let down_done = done;
    // 裝置的 sshd 限制了轉送：把 agent 開頭說的「會帶 TCP」拿掉再交給引擎，TCP 就留在 sshd 的轉送上。
    // The device's sshd limits forwarding: take "carries TCP" out of the agent's opening before the engine sees it, so TCP stays on sshd's forwarding.
    let down = up
        && spawn(
            "carrier-bridge-down",
            Box::new(move || {
                let opened = !no_tcp || {
                    let mut opening: Vec<u8> = Vec::new();
                    let mut chunk = vec![0u8; 4096];
                    loop {
                        match cout.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => opening.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                        if telepy_carrier::agent::clear_tcp_in_opening(&mut opening).is_some() {
                            break;
                        }
                    }
                    back.write_all(&opening).and_then(|_| back.flush()).is_ok()
                };
                if opened {
                    pump(&mut cout, &mut back);
                }
                let _ = down_done.send(());
            }),
        );
    if down {
        // 任一邊結束，或下一條取代了這條。/ Either side ended, or the next connection replaced this one.
        let _ = finished.recv();
    }
    let _ = child.locked().kill();
    let _ = child.locked().wait();
    let _ = ctl.shutdown(Shutdown::Both);
    let mut now = current.locked();
    if now.as_ref().is_some_and(|l| std::sync::Arc::ptr_eq(&l.child, &child)) {
        *now = None;
    }
}

/// 在 `limit` 之內把 `buf` 讀滿（整體的期限，不是每次讀各算一次：一個位元組一個位元組慢慢送也佔不住）。
/// Fill `buf` within `limit` (one deadline for the whole, not per read: trickling a byte at a time cannot hold on).
fn read_within(conn: &mut std::net::TcpStream, buf: &mut [u8], limit: std::time::Duration) -> bool {
    use std::io::Read;
    let Some(until) = std::time::Instant::now().checked_add(limit) else { return false };
    let mut have: usize = 0;
    while have < buf.len() {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || conn.set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match buf.get_mut(have..).map(|rest| conn.read(rest)) {
            Some(Ok(0)) | Some(Err(_)) | None => return false,
            Some(Ok(n)) => have = have.saturating_add(n),
        }
    }
    // 最後一個位元組也要在期限內到。/ The last byte must also arrive in time.
    std::time::Instant::now() <= until
}

/// 讀到多少就馬上寫多少。不用 `std::io::copy`：它在 Linux 用 splice，socket 到 pipe 會把資料留著等下一筆才送出，
/// 一個 ping 要等到下一個 ping 才到裝置。/ Write whatever was read, at once. Not `std::io::copy`: on Linux it splices, and a
/// socket-to-pipe splice holds data until more arrives, so one ping only reached the device with the next one.
fn pump(from: &mut impl std::io::Read, to: &mut impl std::io::Write) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if to.write_all(buf.get(..n).unwrap_or_default()).and_then(|_| to.flush()).is_err() {
                    return;
                }
            }
        }
    }
}

/// ssh 對轉送說過什麼：還不知道、准了、被 sshd 的設定擋了（`AllowTcpForwarding` / `PermitOpen`）。
/// What ssh said about forwarding: not known yet, allowed, or held back by sshd's settings (`AllowTcpForwarding` / `PermitOpen`).
static FORWARDING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(FORWARDING_UNKNOWN);
const FORWARDING_UNKNOWN: u8 = 0;
const FORWARDING_OPEN: u8 = 1;
const FORWARDING_LIMITED: u8 = 2;
/// 正在探測（`forwarding_limited`）。/ The probe (`forwarding_limited`) is running.
static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 裝置的 sshd 有沒有限制 TCP 轉送。經 `ssh -D` 請裝置連它自己的 127.0.0.1:1（幾乎一定沒人聽）：sshd 在連之前先看
/// 規則，所以「拒絕」= 有限制（`AllowTcpForwarding` 關了，或 `PermitOpen` 只准某些目的地），「連不上」或「連上了」=
/// 沒有限制。看不出來的時候當作有限制：那就照以前的方式，讓 sshd 管每一條。
/// carrier 開的 TCP 連線不經 sshd 的轉送，那些規則管不到；有限制時 TCP 就留在 sshd 的轉送上，尊重它。
/// Whether the device's sshd limits TCP forwarding. Through `ssh -D` the device is asked to reach its own 127.0.0.1:1
/// (almost never listened on): sshd checks its rules before connecting, so a refusal = limited (`AllowTcpForwarding`
/// off, or `PermitOpen` allowing some destinations only), and a failed or a successful connection = not limited.
/// When it can't be told it counts as limited: then everything goes as before, every connection under sshd's rules.
/// TCP connections the carrier opens do not go through sshd's forwarding and those rules can't reach them; when there
/// are limits, TCP stays on sshd's forwarding, which honours them.
fn forwarding_limited(socks_port: u16) -> bool {
    PROBING.store(true, std::sync::atomic::Ordering::SeqCst);
    let limited = probe_forwarding(socks_port);
    // ssh 印那一行比探測結束晚一點：等一下再把開關放掉。/ ssh prints its line a little after the probe ends: wait before letting the switch go.
    std::thread::sleep(std::time::Duration::from_millis(300));
    PROBING.store(false, std::sync::atomic::Ordering::SeqCst);
    limited
}

fn probe_forwarding(socks_port: u16) -> bool {
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;
    let answered = (|| -> Option<bool> {
        let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], socks_port)), std::time::Duration::from_secs(5)).ok()?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(10))).ok()?;
        s.write_all(&[5, 1, 0]).ok()?;
        let mut hello = [0u8; 2];
        s.read_exact(&mut hello).ok()?;
        s.write_all(&vpn::socks5_connect(std::net::Ipv4Addr::LOCALHOST, 1)).ok()?;
        let mut head = [0u8; 4];
        // 回了成功 = 准了；關掉 = 看 ssh 說什麼。/ A success = allowed; closed = see what ssh said.
        Some(s.read_exact(&mut head).is_ok() && head.get(1) == Some(&0))
    })();
    if answered == Some(true) {
        return false;
    }
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(3) {
        match FORWARDING.load(Ordering::SeqCst) {
            FORWARDING_OPEN => return false,
            FORWARDING_LIMITED => return true,
            _ => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    true
}

/// 這個 `telepy vpn` 的 `ssh -D` 連續說了多久「帶滿了」（`vpn::FullSpell`）。/ For how long this `telepy vpn`'s `ssh -D` has kept saying it is full (`vpn::FullSpell`).
static SSH_FULL: std::sync::Mutex<vpn::FullSpell> = std::sync::Mutex::new(vpn::FullSpell::new());

/// 開一條 `ssh -D`，等它的 SOCKS port 能連（最多 30 秒）。/ Start one `ssh -D` and wait until its SOCKS port answers.
fn start_socks(mut cmd: Command, port: u16) -> std::result::Result<std::process::Child, String> {
    let mut ssh = cmd.stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("cannot run ssh (is OpenSSH installed?): {e}"))?;
    // ssh 每條連不上的轉送都印一行（程式已經收到「連線被拒」，VPN 也說了）；裝置不准轉送要說清楚。
    // ssh prints a line per refused forward (the program got "connection refused" and the VPN said so); a device that
    // forbids forwarding is spelled out.
    if let Some(err) = ssh.stderr.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            // 每次重連 ssh 都會再印一次；整個 `telepy vpn` 只說一次。/ ssh prints it again on every reconnect; one `telepy vpn` says it once.
            static SAID_PQ: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            static SAID_FULL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            static SAID_DEVICE_FULL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            for line in std::io::BufReader::new(err).lines().map_while(std::result::Result::ok) {
                // 裝置連不上目的地 = sshd 准了這個轉送（拒絕是在連之前）。/ The device failed to connect = sshd allowed the forward (a refusal comes before connecting).
                if line.contains("open failed: connect failed:") {
                    let _ = FORWARDING.compare_exchange(FORWARDING_UNKNOWN, FORWARDING_OPEN, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst);
                }
                match vpn::ssh_stderr_line(&line) {
                    vpn::SshLine::Keep => eoutln!("{}", ui::stamped(&line)),
                    vpn::SshLine::Drop => {}
                    vpn::SshLine::NoForwarding => {
                        FORWARDING.store(FORWARDING_LIMITED, std::sync::atomic::Ordering::SeqCst);
                        // 探測自己引起的拒絕不說：那是在問規則，不是哪條連線被拒。/ Not for the refusal the probe itself caused: that was a question about the rules, not a connection refused.
                        if !PROBING.load(std::sync::atomic::Ordering::SeqCst) && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                            ui::tell(color::PLAIN, "The device's sshd refused to forward a connection: AllowTcpForwarding is off for this account, or PermitOpen doesn't list that destination. Its sshd_config decides.");
                        }
                    }
                    vpn::SshLine::NoPostQuantum => {
                        if !SAID_PQ.swap(true, std::sync::atomic::Ordering::Relaxed) {
                            ui::tell(color::PLAIN, vpn::NO_POST_QUANTUM_NOTE);
                        }
                    }
                    // ssh 帶滿時每秒印一行；一分鐘說一次就好。連續滿多久另外記著：一直不好的話 `keep_socks` 會重開它。
                    // ssh prints this every second while it is full; once a minute is enough. How long it has stayed full
                    // is kept as well: `keep_socks` starts it again when it does not recover.
                    vpn::SshLine::TooManyOpen => {
                        let now = std::time::Instant::now();
                        if let Ok(mut spell) = SSH_FULL.lock() {
                            spell.said(now);
                        }
                        let Ok(mut said) = SAID_FULL.lock() else { continue };
                        if said.is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_secs(60)) {
                            *said = Some(now);
                            ui::tell(color::PLAIN, vpn::SSH_FULL_NOTE);
                        }
                    }
                    vpn::SshLine::DeviceFull => {
                        let now = std::time::Instant::now();
                        let Ok(mut said) = SAID_DEVICE_FULL.lock() else { continue };
                        if said.is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_secs(60)) {
                            *said = Some(now);
                            ui::tell(color::PLAIN, vpn::DEVICE_FULL_NOTE);
                        }
                    }
                }
            }
        });
    }
    let started = std::time::Instant::now();
    loop {
        if let Ok(Some(status)) = ssh.try_wait() {
            return Err(format!("ssh ended ({status})"));
        }
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(ssh);
        }
        if started.elapsed() > std::time::Duration::from_secs(30) || vpn_stopping() {
            let _ = ssh.kill();
            let _ = ssh.wait();
            return Err("no answer within 30 seconds".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// 請一個 ssh 結束，等它走。先好好說（SIGTERM：它會把自己的 ProxyCommand / 跳板一起收掉），2 秒還在才硬停——直接硬停
/// 的話，那些子程序是自己發現管子斷了才走，還會各印一行 `Broken pipe`。Windows 沒有這種訊號，直接停。
/// Ask an ssh to end and wait for it. Politely first (SIGTERM: it takes its own ProxyCommand / jump with it), by
/// force only when it is still there after 2 s — killed outright, those children leave only once they find their
/// pipe broken, each printing a `Broken pipe` line. Windows has no such signal: it is stopped at once.
fn end_ssh(ssh: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(ssh.id()) {
        // SAFETY: 只是送訊號給我們自己啟動、還沒收回的子程序。/ A signal to a child we started and have not reaped.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        for _ in 0..20 {
            if !matches!(ssh.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let _ = ssh.kill();
    let _ = ssh.wait();
}

/// 顧著 `ssh -D`：斷了就隔 1、2、4…最多 30 秒重連，直到收工。/ Keep `ssh -D` up: reconnect after 1, 2, 4… ≤ 30 s until stopping.
/// 斷線若是有人在 Telepy 結束了這條連線（`ended` 回傳要說的那句），就不重連：說是誰、讓整個 VPN 收工——不然「結束」
/// 按下去一秒後它又連回來，等於沒按。
/// When the drop is someone ending this connection in Telepy (`ended` returns the sentence to say) there is no
/// reconnect: say who and stop the whole VPN — otherwise it was back a second after End was pressed, as if nobody had.
/// `life` = 這條 ssh 什麼時候啟動、什麼時候連上；`ended(啟動, 連上, 發現它斷的時刻)` 去問 Telepy。問是在另一條執行緒
/// 上問的：網路卡住時 Ctrl-C 不必等它，超過 `ASK_LIMIT` 沒答案就當一般斷線。
/// `life` = when this ssh was started and when it was connected; `ended(started, connected, when its end was noticed)`
/// asks Telepy. It asks on another thread: with a stuck network Ctrl-C does not wait for it, and no answer within
/// `ASK_LIMIT` is an ordinary drop.
type AskEnded = std::sync::Arc<dyn Fn(std::time::Instant, std::time::Instant, std::time::Instant) -> Option<vpn::EndedBy> + Send + Sync>;

fn keep_socks(mut ssh: std::process::Child, life: (std::time::Instant, std::time::Instant), make: impl Fn() -> Command, port: u16, tunnel: &str, ended: AskEnded) {
    const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
    let (mut spawned, mut ready) = life;
    let pause = |secs: u64| {
        for _ in 0..secs.saturating_mul(10) {
            if vpn_stopping() {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    };
    loop {
        // `None` = 是我們自己把它停掉的（帶滿了一直沒好），不是斷線。/ `None` = we stopped it ourselves (it stayed full), not a drop.
        let status = loop {
            if vpn_stopping() {
                end_ssh(&mut ssh);
                return;
            }
            match ssh.try_wait() {
                Ok(Some(s)) if s.success() => break Some(String::new()),
                Ok(Some(s)) => break Some(format!(" ({s})")),
                Ok(None) => {}
                Err(e) => break Some(format!(" ({e})")),
            }
            // 帶滿了 30 秒還沒好：它留著的是對方一直不關的連線，只有重開才放得掉（`vpn::FullSpell`）。
            // Full for 30 seconds on end: what it holds are connections whose other end never closes, and only starting
            // it again lets them go (`vpn::FullSpell`).
            if SSH_FULL.lock().is_ok_and(|spell| spell.restart_due(std::time::Instant::now())) {
                ui::tell(color::PLAIN, vpn::SSH_RESTART_NOTE);
                end_ssh(&mut ssh);
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        };
        if let Ok(mut spell) = SSH_FULL.lock() {
            spell.clear();
        }
        // 自己重開的不必問 Telepy「是不是被結束的」，直接再開。/ Our own restart needs no question to Telepy about an end: start it again.
        if let Some(status) = status {
            // Ctrl-C 也會讓 ssh 結束：先看是不是在收工。/ Ctrl-C ends ssh too: check for stopping first.
            let dropped = std::time::Instant::now();
            if !pause(1) {
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let ended = ended.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(ended(spawned, ready, dropped));
                });
            }
            let asked = std::time::Instant::now();
            let answer = loop {
                match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(v) => break v,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if vpn_stopping() => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if asked.elapsed() > ASK_LIMIT => break None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            };
            if vpn_stopping() {
                return;
            }
            if let Some(by) = answer {
                ui::tell(color::WARN, &by.note);
                ui::tell(color::DIM, &vpn::ended_hint(by.code));
                VPN_ENDED.store(by.code, std::sync::atomic::Ordering::SeqCst);
                vpn_stop_now();
                return;
            }
            ui::tell(color::PLAIN, &format!("The SSH connection to {tunnel} ended{status}; reconnecting…"));
        }
        let mut attempt = 0;
        ssh = loop {
            spawned = std::time::Instant::now();
            match start_socks(make(), port) {
                Ok(s) => {
                    ui::tell(color::PLAIN, &format!("Reconnected to {tunnel}."));
                    ready = std::time::Instant::now();
                    break s;
                }
                Err(e) => {
                    let wait = vpn::reconnect_delay(attempt);
                    attempt = attempt.saturating_add(1);
                    if vpn_stopping() {
                        return;
                    }
                    ui::tell(color::PLAIN, &format!("  not yet ({e}); trying again in {wait} s"));
                    if !pause(wait) {
                        return;
                    }
                }
            }
        };
    }
}

/// 等 sudo 跑的引擎結束；收工時請它收好：把它的標準輸入關掉（`--stop-stdin`），30 秒後還在就硬停。SIGTERM 也送，
/// 但只是多一層：sudo 不轉送同一個程序群組送來的訊號，所以 Ctrl-C 漏接時它以前救不了，telepy 就卡著等。
/// Wait for the engine under sudo; when stopping, ask it to finish by closing its standard input (`--stop-stdin`),
/// force after 30 s. SIGTERM is sent too, but only as an extra: sudo does not pass on a signal sent from its own
/// process group, so it never rescued a missed Ctrl-C and telepy sat waiting.
#[cfg(unix)]
fn wait_engine(helper: &mut std::process::Child) -> Result<i32> {
    loop {
        if let Some(status) = helper.try_wait()? {
            return Ok(status.code().unwrap_or(1));
        }
        if vpn_stopping() {
            drop(helper.stdin.take());
            if let Ok(pid) = libc::pid_t::try_from(helper.id()) {
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            for _ in 0..300 {
                if let Some(status) = helper.try_wait()? {
                    return Ok(status.code().unwrap_or(0));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = helper.kill();
            let _ = helper.wait();
            return Ok(1);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// `telepy vpn --check`：不開 VPN，先說它會做什麼（導哪些網段、哪些留在原本的路上），再真的開 `ssh -D`，經裝置去連
/// 幾台已知的主機（掃描看過有開 port 的，加上 `--probe`）。除了虛擬網卡以外整條路都走過一遍，而且不需要 root。
/// `telepy vpn --check`: without starting the VPN, say what it would do (what is routed, what keeps its own path), then
/// really open `ssh -D` and reach a few known hosts through the device (ones a scan saw with an open port, plus
/// `--probe`). That walks the whole path except the TUN device, and needs no root.
#[allow(clippy::too_many_arguments)]
fn vpn_check(path: VpnPath, plan: &VpnPlan, tunnel: &str, target: &str, hosts: &[Value], probes: &[String]) -> Result<i32> {
    let everything = plan.nets.iter().any(|n| n.prefix == 0);
    let list = |nets: &[vpn::Net]| nets.iter().map(|n| if n.prefix == 32 { n.addr.to_string() } else { n.to_string() }).collect::<Vec<_>>().join(", ");
    ui::tell_out(color::PLAIN, &format!("Would route through {tunnel}: {}", if everything { "everything (sites see the device's address)".to_string() } else { list(&plan.nets) }));
    if everything {
        let extra_hosts: Vec<vpn::Net> = plan.nets.iter().copied().filter(|n| n.prefix != 0).collect();
        if !extra_hosts.is_empty() {
            ui::tell_out(color::PLAIN, &format!("  and, host by host on a network this computer shares: {}", list(&extra_hosts)));
        }
        ui::tell_out(color::PLAIN, "  This computer's own networks stay local. IPv6 is refused while it runs.");
    }
    if !plan.bypass.is_empty() {
        ui::tell_out(color::PLAIN, &format!("  Kept on your own network: {} (the Telepy server; the VPN's own connection)", plan.bypass.join(", ")));
    }
    ui::tell_out(color::PLAIN, &format!("  Carried: TCP, and DNS as TCP.{}", if plan.carrier { " With the device's carrier (when it has one) also ping and UDP, and TCP goes through it." } else { " Not ping or other UDP: a ping that gets no answer is expected." }));
    if !plan.domains.is_empty() {
        let how = match plan.dns_server {
            Some(s) => format!("asked of {s} through the device"),
            None => "found by the device".to_string(),
        };
        ui::tell_out(color::PLAIN, &format!("  Names under {}: {how}", plan.domains.join(", ")));
    }
    // 要試的目標：--probe 的，再來是掃描看過、在路由範圍裡、有開 port 的主機（最多 5 個）。
    // What to try: the --probe ones, then scanned hosts inside the routed networks with an open port (5 at most).
    let mut tries: Vec<(std::net::Ipv4Addr, u16, String)> = Vec::new();
    for p in probes {
        let (h, port) = p.rsplit_once(':').ok_or_else(|| anyhow!("--probe takes host:port, e.g. 192.168.1.20:22"))?;
        let ip: std::net::Ipv4Addr = h.parse().map_err(|_| anyhow!("--probe takes an IPv4 address and a port, e.g. 192.168.1.20:22"))?;
        tries.push((ip, port.parse().map_err(|_| anyhow!("'{port}' is not a port"))?, String::new()));
    }
    for h in hosts {
        if tries.len() >= probes.len().saturating_add(5) {
            break;
        }
        let Some(ip) = h["address"].as_str().and_then(|a| a.parse::<std::net::Ipv4Addr>().ok()) else { continue };
        let Some(port) = h["open_ports"].as_array().and_then(|p| p.first()).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()) else { continue };
        if plan.nets.iter().any(|n| n.contains(ip)) && !tries.iter().any(|(i, _, _)| *i == ip) {
            let label = h["label"].as_str().or(h["hostname"].as_str()).unwrap_or("").to_string();
            tries.push((ip, port, label));
        }
    }
    if tries.is_empty() {
        ui::tell_out(color::PLAIN, &format!("Nothing to try: Telepy knows no host with an open port in these networks. Scan first (telepy lan scan {target}) or name one: --probe 192.168.1.20:22"));
        return Ok(0);
    }
    let (port, source) = match path {
        VpnPath::Ssh { file, alias, extra, .. } => {
            ui::tell_out(color::PLAIN, "Trying the device's network through its sshd (the same path the VPN uses)…");
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
            let mut c = Command::new("ssh");
            c.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-D"]).arg(format!("127.0.0.1:{port}")).args(&extra).arg(&alias);
            dies_with_us(&mut c);
            (port, SocksSource::Ssh(start_socks(c, port).map_err(|e| anyhow!("The SSH connection to {tunnel} didn't come up: {e}. Run with --ssh-opt -v to see why."))?))
        }
        VpnPath::Proxy { api, tunnel: id, account } => {
            ui::tell_out(color::PLAIN, "Trying the device's network through Telepy's device proxy (the same path the VPN uses)…");
            let b = proxy::spawn(api, id, account, "telepy vpn")?;
            (b.port, SocksSource::Proxy(b))
        }
    };
    let mut failed: usize = 0;
    for (ip, p, label) in &tries {
        let started = std::time::Instant::now();
        let what = if label.is_empty() { format!("{ip}:{p}") } else { format!("{ip}:{p} ({label})") };
        match socks_probe(port, *ip, *p) {
            Ok(()) => ui::tell_out(color::PLAIN, &format!("  {} {what}: reached in {} ms", color::out(color::GOOD, "ok"), started.elapsed().as_millis())),
            Err(e) => {
                failed = failed.saturating_add(1);
                ui::tell_out(color::PLAIN, &format!("  {} {what}: {e}", color::out(color::BAD, "failed")));
            }
        }
    }
    source.end();
    if failed == 0 {
        // 開始的指令跟這次檢查的範圍一樣（自己指定的網段要寫回去）。/ The start command covers what was just checked (named networks included).
        let scope = if everything { " --all".to_string() } else { plan.nets.iter().map(|n| format!(" {}", if n.prefix == 32 { n.addr.to_string() } else { n.to_string() })).collect::<String>() };
        ui::tell_out(color::PLAIN, &format!("The path works. Start it: telepy vpn {target}{scope}"));
    } else if failed == tries.len() {
        ui::tell_out(color::PLAIN, "Nothing was reached. If the device's sshd forbids forwarding (AllowTcpForwarding) nothing can go through it; otherwise those hosts may be off or on another network.");
    }
    Ok(i32::from(failed > 0))
}

/// 經本機的 SOCKS（`ssh -D`）連一個位址：連上就算。/ Connects to an address through the local SOCKS (`ssh -D`); connected = fine.
fn socks_probe(socks_port: u16, ip: std::net::Ipv4Addr, port: u16) -> std::result::Result<(), String> {
    use std::io::{Read, Write};
    let limit = std::time::Duration::from_secs(8);
    let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], socks_port)), limit).map_err(|e| format!("the SSH connection went away ({e})"))?;
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));
    // ssh 對連不上的目標常常不回 SOCKS 錯誤、直接關掉這條連線。/ For a target it can't reach, ssh often closes the connection instead of answering with a SOCKS error.
    let io = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "no answer in 8 s".to_string(),
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => "the device could not connect to it (refused, or no such host)".to_string(),
        _ => format!("the SSH connection went away ({e})"),
    };
    s.write_all(&[5, 1, 0]).map_err(io)?;
    let mut hello = [0u8; 2];
    s.read_exact(&mut hello).map_err(io)?;
    s.write_all(&vpn::socks5_connect(ip, port)).map_err(io)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).map_err(io)?;
    let rest = vpn::socks5_reply_rest(head)?;
    let mut tail = vec![0u8; rest];
    s.read_exact(&mut tail).map_err(io)?;
    Ok(())
}

/// `ssh -D` 開 SOCKS（裝置的 sshd 開 direct-tcpip，斷了自己重連），再用 root 開虛擬網卡把網段導過去。
/// `ssh -D` for SOCKS (the device's sshd opens direct-tcpip; reconnected when it drops), then root brings up the TUN device.
/// Windows 沒有 sudo：已經是管理員的終端機就在這個程序裡做；不然特權那一半在另一個程序裡，用 Windows 的提示（UAC）
/// 啟動，或交給裝好的服務（第一次會問要哪一種），見 `vpn_link.rs`。
/// Windows has no sudo: in an administrator terminal the engine runs in this process; otherwise the privileged half is
/// another process, started through Windows' prompt (UAC) or handed to the installed service (asked the first time),
/// see `vpn_link.rs`.
fn vpn_run(path: VpnPath, plan: &VpnPlan, tunnel: &str) -> Result<i32> {
    // 從這裡起每一句都帶時間：VPN 常常一跑好幾個鐘頭，事後要看得出斷線、重連是幾點的事。
    // From here every sentence carries the time: a VPN often runs for hours, and a drop or a reconnect must say when.
    ui::stamp_lines(true);
    #[cfg(windows)]
    let (wintun, far) = {
        let dll = wintun::ensure()?;
        (Some(dll), if wintun::elevated() { None } else { Some(admin::far_half()?) })
    };
    #[cfg(unix)]
    let (wintun, far): (Option<PathBuf>, Option<Far>) = (None, if unsafe { libc::geteuid() } == 0 { None } else { Some(admin::far_half()?) });
    // SOCKS 的來源：`ssh -D`（斷了由 keeper 重連），或背景的裝置代理（每條連線各自一條 WebSocket，不用重連）。
    // The SOCKS source: `ssh -D` (the keeper reconnects it), or the background device proxy (one WebSocket per
    // connection, nothing to reconnect).
    let mut asker: Option<(Api, i64)> = None;
    let (port, ssh_parts, mut proxy_source) = match path {
        VpnPath::Ssh { file, alias, extra, api, tunnel } => {
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
            asker = Some((api, tunnel));
            (port, Some((file, alias, extra)), None)
        }
        VpnPath::Proxy { api, tunnel: id, account } => {
            let b = proxy::spawn(api, id, account, "telepy vpn")?;
            ui::tell(color::PLAIN, "Going through Telepy's device proxy (the web port; no SSH key).");
            (b.port, None, Some(b))
        }
    };
    // macOS / Linux：`ssh -D` 當主連線，carrier 那一條走同一條 SSH 連線（OpenSSH 的連線共用），裝置那邊只看到一次登入、
    // 即時 session 也只有一列。Windows 的 OpenSSH 沒有這個功能，兩條各自連。
    // macOS / Linux: `ssh -D` is the master and the carrier's session rides the same SSH connection (OpenSSH's
    // connection sharing), so the device sees one login and Live sessions one row. OpenSSH on Windows has no such
    // thing; there the two connect separately.
    let control = (cfg!(unix) && plan.carrier).then(|| creds::config_dir().join(format!("vpn-{}.ssh", std::process::id())));
    if control.is_some() {
        std::fs::create_dir_all(creds::config_dir())?;
    }
    let make = ssh_parts.as_ref().map(|(file, alias, extra)| {
        let (file, alias, extra, control) = (file.clone(), alias.clone(), extra.clone(), control.clone());
        move || {
            let mut c = Command::new("ssh");
            c.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-D"]).arg(format!("127.0.0.1:{port}"));
            if let Some(path) = &control {
                c.arg("-o").arg("ControlMaster=yes").arg("-o").arg(format!("ControlPath={}", path.display()));
            }
            c.args(&extra).arg(&alias);
            dies_with_us(&mut c);
            c
        }
    });
    let spawned = std::time::Instant::now();
    let ssh = match &make {
        Some(make) => Some(start_socks(make(), port).map_err(|e| anyhow!("The SSH connection to {tunnel} didn't come up: {e}. Run with --ssh-opt -v to see why."))?),
        None => None,
    };
    let life = (spawned, std::time::Instant::now());
    // 從這裡起 Ctrl-C 只是「收工」：等引擎收好再走。/ From here Ctrl-C means "stop": wait for the engine to clean up.
    // （Windows：引擎自己接 Ctrl-C，收工時設 VPN_STOP。/ Windows: the engine takes Ctrl-C itself and sets VPN_STOP when it stops.)
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, vpn_on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGTERM, vpn_on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    let keeper = match (ssh, make) {
        (Some(ssh), Some(make)) => {
            let tunnel = tunnel.to_string();
            // 斷線時先問 Telepy：這條連線是不是被結束的。5 秒內問不到（網路斷了、舊伺服器）就當一般斷線。
            // On a drop ask Telepy first whether this connection was ended. No answer in 5 s (the network is down, an
            // older server) = an ordinary drop.
            // 「斷線到現在」問之前、答案回來各量一次：伺服器說的「多久以前被結束」要落在這中間才是同一件事；這條 ssh
            // 從啟動、從連上到斷線各多久，拿去對伺服器說的「它活了多久」（`vpn::ended_by`）。
            // "Since the drop" is measured before asking and when the answer is back: the server's "ended how long
            // ago" must fall in between to be the same event; how long this ssh ran, from its start and from its
            // connection to the drop, is held against the server's "how long it lived" (`vpn::ended_by`).
            let ended: AskEnded = std::sync::Arc::new(move |spawned, ready, dropped: std::time::Instant| {
                let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
                let (api, id) = asker.as_ref()?;
                let asked_after_ms = ms(dropped.elapsed());
                let answer = api.json_timeout(Method::GET, "/api/sessions/ended", None, Some(std::time::Duration::from_secs(5))).ok()?;
                let d = vpn::Dropped { since_spawn_ms: ms(dropped.duration_since(spawned)), since_ready_ms: ms(dropped.duration_since(ready)), asked_after_ms, answered_after_ms: ms(dropped.elapsed()) };
                vpn::ended_by(&answer, *id, d)
            });
            Some(std::thread::spawn(move || keep_socks(ssh, life, make, port, &tunnel, ended)))
        }
        _ => None,
    };
    // `--carrier`：另一條 SSH 在裝置上啟動 carrier 的 agent（只讀、不寫、SSH 一斷就結束）。只有 SSH 那條路有（vpn_cmd 已擋）。
    // `--carrier`: another SSH session starts the carrier's agent on the device (reads only, writes nothing, ends with
    // SSH). Only on the SSH path (vpn_cmd refuses it otherwise).
    let bridge = if let (true, Some((file, alias, extra))) = (plan.carrier, ssh_parts.as_ref()) {
        let (file, alias, extra, control) = (file.clone(), alias.clone(), extra.clone(), control.clone());
        let limited = forwarding_limited(port);
        if limited {
            ui::tell(color::DIM, "The device's sshd limits TCP forwarding (AllowTcpForwarding / PermitOpen), so TCP stays on its forwarding; the carrier helps with ping, UDP and names only.");
        }
        match agent_bridge(
            move || {
                let mut c = Command::new("ssh");
                c.arg("-F").arg(&file).args(["-T", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15"]);
                // 有主連線就搭它的便車，沒有（剛重連、還沒起來）就自己連。/ Ride the master when there is one, connect on its own when not (reconnecting, not up yet).
                if let Some(path) = &control {
                    c.arg("-o").arg("ControlMaster=no").arg("-o").arg(format!("ControlPath={}", path.display()));
                }
                c.args(&extra).arg(&alias).arg(telepy_carrier::agent::remote_command());
                dies_with_us(&mut c);
                c
            },
            limited,
        ) {
            Ok(bridge) => Some(bridge),
            // 轉接起不來（開不了 port、寫不了通行碼、開不出 thread）：VPN 照樣起來，只是不經 carrier。這裡不能用 `?`：
            // 顧 SSH 的那一邊已經在跑了，提早返回會把它留在背後。
            // The bridge cannot start (no port, no token file, no thread): the VPN still comes up, without the carrier.
            // No `?` here: the side keeping SSH up already runs, and an early return would leave it behind.
            Err(e) => {
                ui::tell(color::DIM, &format!("The carrier's local bridge could not start ({e:#}), so the VPN goes without the carrier."));
                None
            }
        }
    } else {
        None
    };
    let socks = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    // 已經是 root / 管理員就自己做；不然特權那一半在另一個程序（sudo、Windows 的提示或服務）。
    // As root / an administrator do it here; otherwise the privileged half is another process (sudo, Windows' prompt or the service).
    let code = match far {
        None => {
            let agent = bridge.as_ref().map(|(p, _, token)| (std::net::SocketAddr::from(([127, 0, 0, 1], *p)), token.clone()));
            vpn_engine::run(vpn_engine::Options {
                socks,
                nets: plan.nets.clone(),
                dns_domains: plan.domains.clone(),
                dns_server: plan.dns_server,
                owner: None,
                agent,
                sshd_names: plan.sshd_names,
                bypass: plan.bypass.clone(),
                block_v6: plan.block_v6,
                wintun,
                stop: None,
            })
            .map(|_| 0)
        }
        Some(how) => {
            let exe = std::env::current_exe().context("where is telepy?")?;
            let helper = vpn::Helper {
                socks_port: port,
                nets: plan.nets.clone(),
                dns_domains: plan.domains.clone(),
                dns_server: plan.dns_server,
                agent: bridge.as_ref().map(|(p, path, _)| (*p, path.display().to_string())),
                sshd_names: plan.sshd_names,
                bypass: plan.bypass.clone(),
                block_v6: plan.block_v6,
                owner: std::process::id(),
            };
            far_engine(&exe, &helper, how)
        }
    };
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(keeper) = keeper {
        let _ = keeper.join();
    }
    // 在 Telepy 被結束的有自己的結束碼（5 = 有人按了結束，4 = 失去權限），顧著它的程式才不會把它又開回來；引擎自己
    // 出錯的結束碼不蓋掉。
    // Ended in Telepy has exit codes of its own (5 = someone pressed End, 4 = access lost), so whatever supervises it
    // does not bring it straight back; an error code of the engine itself is kept.
    let code = match VPN_ENDED.load(std::sync::atomic::Ordering::SeqCst) {
        0 => code,
        ended => code.map(|c| if c == 0 { ended } else { c }),
    };
    if let Some(b) = proxy_source.as_mut() {
        b.stop();
    }
    if let Some((_, path, _)) = bridge {
        let _ = std::fs::remove_file(path);
    }
    code
}

/// VPN 的一行輸出上色（stderr；終端機不吃顏色、`NO_COLOR`、`--color never` 時就是原字）。給人看時照終端機的寬度折行
/// （回傳的字串裡可能有換行）。
/// One line of VPN output, coloured for stderr (the text as it is when the terminal takes no colour, with `NO_COLOR`,
/// or `--color never`). For people it is wrapped to the terminal's width (the string returned may hold line breaks).
pub(crate) fn vpn_line(line: &str) -> String {
    let on = color::enabled(color::Stream::Err);
    ui::stamped(&vpn_line_at(line, ui::human_err().then(|| ui::prose_width(color::Stream::Err).saturating_sub(ui::stamp_width())), on))
}

/// [`vpn_line`] 的純函式：`width` = 折到幾格（None = 不折，給腳本的格式）。「標籤 內容」的那幾行（`kept`、`rest`…）
/// 內容在自己的那一欄折行；其他的行折下去時留著自己的縮排，`VPN up …` 折下去的行縮兩格。
/// The pure part of [`vpn_line`]: `width` = where to wrap (None = never, the script format). In the "label text" lines
/// (`kept`, `rest`…) the text wraps inside its own column; other lines keep their own indent when they wrap, and the
/// lines `VPN up …` wraps into are indented two cells.
pub(crate) fn vpn_line_at(line: &str, width: Option<usize>, on: bool) -> String {
    let style = |tone: vpn::Tone| match tone {
        vpn::Tone::Plain => color::PLAIN,
        vpn::Tone::Good => color::GOOD.bold(),
        vpn::Tone::Dim => color::DIM,
        vpn::Tone::Warn => color::WARN,
    };
    let tones = vpn::tones(line);
    let Some(width) = width else {
        return tones.into_iter().map(|(tone, text)| color::paint(on, style(tone), text)).collect();
    };
    match tones.as_slice() {
        [(vpn::Tone::Dim, label), (tone, text)] if label.starts_with("  ") => {
            let column = table::width(label);
            let lines = ui::wrap(text, width.saturating_sub(column));
            lines.iter().enumerate().map(|(i, l)| format!("{}{}", if i == 0 { color::paint(on, color::DIM, label) } else { " ".repeat(column) }, color::paint(on, style(*tone), l))).collect::<Vec<_>>().join("\n")
        }
        [(vpn::Tone::Good, head), (vpn::Tone::Plain, _)] => {
            let lines = ui::wrap_hanging(line, width, width.saturating_sub(2));
            lines.iter().enumerate().map(|(i, l)| if i == 0 { format!("{}{}", color::paint(on, style(vpn::Tone::Good), head), l.strip_prefix(head).unwrap_or(l)) } else { format!("  {l}") }).collect::<Vec<_>>().join("\n")
        }
        [(tone, _)] => ui::wrap(line, width).iter().map(|l| color::paint(on, style(*tone), l)).collect::<Vec<_>>().join("\n"),
        _ => tones.into_iter().map(|(tone, text)| color::paint(on, style(tone), text)).collect(),
    }
}

/// 特權那一半在另一個程序時，怎麼把它叫起來。/ How the privileged half is started when it is another process.
enum Far {
    /// sudo（密碼，或開了 Touch ID 的指紋）。/ sudo (a password, or a fingerprint where Touch ID is on).
    #[cfg(unix)]
    Sudo,
    /// Windows 的「是否允許」提示。/ Windows' "allow this app" prompt.
    #[cfg(windows)]
    Uac,
    /// 已經接上、確認過的服務。/ The service, connected and checked.
    Service(std::net::TcpStream),
}

fn far_engine(exe: &std::path::Path, helper: &vpn::Helper, how: Far) -> Result<i32> {
    match how {
        #[cfg(unix)]
        Far::Sudo => {
            ui::tell(color::PLAIN, "Bringing up the network device needs admin rights here: sudo may ask for your password.");
            // 標準輸入是一條管子：關掉它就是請引擎收工（sudo 問密碼用的是終端機本身，不是標準輸入）。
            // Standard input is a pipe: closing it asks the engine to stop (sudo asks for the password on the terminal itself, not on standard input).
            // sudo 不把環境變數帶過去（`NO_COLOR`、`TELEPY_PLAIN`），所以顏色與排版的決定用參數交給特權那一半：它印在同一個終端機上。
            // sudo passes no environment on (`NO_COLOR`, `TELEPY_PLAIN`), so the colour and layout decisions go to the
            // privileged half as arguments: it prints on the same terminal.
            let mut look = vec!["--color", if color::enabled(color::Stream::Err) { "always" } else { "never" }];
            if ui::forced_plain() {
                look.push("--plain");
            }
            let mut helper = Command::new("sudo").arg("--").arg(exe).args(vpn::helper_argv(helper)).arg("--stop-stdin").args(look).stdin(std::process::Stdio::piped()).spawn().context("cannot run sudo")?;
            wait_engine(&mut helper)
        }
        #[cfg(windows)]
        Far::Uac => {
            let _ = exe;
            admin::through_prompt(helper)
        }
        Far::Service(stream) => admin::through_service(stream, helper),
    }
}

/// 沒有管理員權限的 `telepy vpn` 怎麼拿到權限：每次問（sudo / Windows 的提示）、macOS 的 Touch ID、或裝好的服務；
/// 第一次問要哪一種，以及服務的安裝 / 移除 / 換版。
/// How an unprivileged `telepy vpn` gets its rights: asked each time (sudo / Windows' prompt), Touch ID on macOS, or the
/// installed service; the first-run question, and the service's install / removal / update.
mod admin {
    use super::*;
    use crate::prefs::VpnAdmin;

    /// 提升權限跑這個 telepy 的一個指令；回它的結束碼（Windows 不等的話是 0 = 已經啟動）。`vpn_link::DECLINED` = 沒跑起來。
    /// Run one command of this telepy with admin rights; returns its exit code (on Windows without `wait`, 0 = started).
    /// `vpn_link::DECLINED` = it was not started.
    fn elevated(args: &[String], wait: bool) -> Result<i32> {
        let exe = std::env::current_exe().context("where is telepy?")?;
        #[cfg(windows)]
        {
            let cmd = vpn::powershell(&vpn_link::elevate_script(&exe.display().to_string(), args, wait));
            let (program, rest) = cmd.split_first().context("there is no command to ask Windows for permission with")?;
            let status = Command::new(program).args(rest).stdin(std::process::Stdio::null()).status().context("cannot run PowerShell to ask Windows for permission")?;
            Ok(status.code().unwrap_or(1))
        }
        #[cfg(unix)]
        {
            let _ = wait;
            let status = Command::new("sudo").arg("--").arg(exe).args(args).status().context("cannot run sudo")?;
            Ok(status.code().unwrap_or(1))
        }
    }

    const DECLINED: &str = if cfg!(windows) { "Windows did not start it: the prompt was declined, or this account may not approve it. Nothing was changed." } else { "sudo did not let it run. Nothing was changed." };
    /// 這個系統上「每次問」是什麼。/ What "asked each time" is on this system.
    const ASKED: &str = if cfg!(windows) { "Windows' prompt each time" } else { "sudo (your password each time)" };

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
                    ui::flag(ui::Mark::Warn, &format!("The Telepy VPN service can't be used right now ({e:#}), so this run asks for rights the usual way."));
                    ui::tell(color::DIM, "  Put the service back with: telepy vpn-service install");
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
        ui::tell(color::PLAIN, &format!("The Telepy VPN service is telepy {version} and this is {VERSION}: bringing it to the same version…"));
        match sync_service(None) {
            Ok(()) => ui::flag(ui::Mark::Ok, &format!("The Telepy VPN service is telepy {VERSION} now.")),
            Err(e) => ui::flag(ui::Mark::Warn, &format!("It stays at {version} for now ({e:#}). To replace it by hand: telepy vpn-service install")),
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
                    bail!("this telepy is not a release build, so there is no signed release to hand over");
                }
                let target = update::target().ok_or_else(|| anyhow!("there is no release for this platform"))?;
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
        bail!("it took the new version but has not come back yet")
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
            bail!("this macOS has no /etc/pam.d/sudo_local (it came with macOS 14), so Touch ID for sudo can't be turned on from here");
        }
        if touch_id_on() {
            return Ok(());
        }
        if !fingerprint_enrolled() {
            ui::flag(ui::Mark::Warn, "No fingerprint is enrolled on this Mac, so sudo will still ask for your password until one is (System Settings → Touch ID & Password).");
        }
        ui::tell(color::PLAIN, &format!("Turning on Touch ID for sudo on this Mac (one line in {}): sudo asks for your password this once.", vpn::PAM_SUDO_LOCAL));
        let script = format!("printf '%s\\n' '{}' >> {}", vpn::pam_tid_line(), vpn::PAM_SUDO_LOCAL);
        let ok = Command::new("sudo").args(["--", "/bin/sh", "-c", &script]).status().context("cannot run sudo")?.success();
        if !ok || !touch_id_on() {
            bail!("Touch ID for sudo was not turned on");
        }
        Ok(())
    }

    /// macOS：把我們加的那一行拿掉（別人自己加的不動）。/ macOS: take our line out again (one someone added themselves is left alone).
    #[cfg(target_os = "macos")]
    fn touch_id_disable() -> Result<()> {
        if !std::fs::read_to_string(vpn::PAM_SUDO_LOCAL).is_ok_and(|t| t.contains(vpn::PAM_MARK)) {
            return Ok(());
        }
        ui::tell(color::PLAIN, &format!("Taking telepy's Touch ID line out of {}: sudo may ask for your password.", vpn::PAM_SUDO_LOCAL));
        let ok = Command::new("sudo").args(["--", "/usr/bin/sed", "-i", "", &format!("/{}/d", vpn::PAM_MARK), vpn::PAM_SUDO_LOCAL]).status().context("cannot run sudo")?.success();
        if !ok {
            bail!("the line is still in {}", vpn::PAM_SUDO_LOCAL);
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
            name: "Service",
            about: vec![
                "The Telepy VPN service: asked once now, never again.".into(),
                "It starts with the computer, only this account can use it, and it follows telepy update.".into(),
                "Take it off any time: telepy vpn-service remove".into(),
            ],
        };
        #[cfg(windows)]
        let asked = Choice { how: VpnAdmin::Prompt, name: "Prompt", about: vec!["Windows shows its \"allow this app\" prompt whenever a VPN starts.".into(), "Nothing is installed.".into()] };
        #[cfg(unix)]
        let asked = Choice { how: VpnAdmin::Prompt, name: "Password", about: vec!["sudo asks for your password whenever a VPN starts, as it does now.".into(), "Nothing is installed or changed.".into()] };
        #[cfg(target_os = "macos")]
        if touch_id_available() && fingerprint_enrolled() {
            let state = if touch_id_on() { "Touch ID is already on for sudo on this Mac.".to_string() } else { "This turns on Touch ID for sudo on this whole Mac, not only for telepy (your password once, now).".to_string() };
            return vec![Choice { how: VpnAdmin::TouchId, name: "Touch ID", about: vec!["sudo takes your fingerprint instead of your password.".into(), state] }, asked, service];
        }
        vec![asked, service]
    }

    /// 選擇題的文字：標題、對齊的選項、最後一行怎麼答。/ The question's text: a heading, aligned options, and how to answer.
    fn question(choices: &[Choice]) -> String {
        let on = color::enabled(color::Stream::Err);
        let width = choices.iter().map(|c| c.name.len()).max().unwrap_or(0);
        let mut out = String::from("\n");
        out += &color::paint(on, color::BOLD, &format!("telepy vpn needs admin rights on this computer to add its network {} and routes.", if cfg!(windows) { "adapter" } else { "device" }));
        out += "\nHow should it get them?\n\n";
        for (i, c) in choices.iter().enumerate() {
            for (n, line) in c.about.iter().enumerate() {
                let head = if n == 0 { format!("  {}  {}", color::paint(on, color::CODE.bold(), &i.saturating_add(1).to_string()), color::paint(on, color::BOLD, &format!("{:<width$}", c.name))) } else { format!("     {:<width$}", "") };
                out += &format!("{head}   {}\n", if n == 0 { line.clone() } else { color::paint(on, color::DIM, line) });
            }
            out += "\n";
        }
        let numbers = (1..=choices.len()).map(|n| n.to_string()).collect::<Vec<_>>();
        let pick = match numbers.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            _ => "1".to_string(),
        };
        out += &format!("Choose {pick}, or press Enter for 1.  {}\n> ", color::paint(on, color::DIM, "Change it later: telepy config vpn-admin"));
        out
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
            ui::tell(color::PLAIN, "That is not one of the choices, so this run asks for rights the usual way; the question comes again next time.");
            return Ok(VpnAdmin::Prompt);
        };
        match set_way(how) {
            Ok(()) => Ok(how),
            Err(e) => {
                // 選的那種沒設成：說清楚，這次照舊問，下次再問一次。/ The chosen way could not be set up: say so, ask the usual way now, and ask again next time.
                ui::flag(ui::Mark::Warn, &format!("{e:#}\n  This run asks for rights the usual way."));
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
                bail!("Touch ID is a Mac thing; here it is the password (sudo), Windows' prompt, or the service");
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
                ui::tell_out(color::PLAIN, "Forgotten: the next telepy vpn asks how it should get admin rights.");
            }
            Some(v) => {
                let how = VpnAdmin::parse(v).ok_or_else(|| anyhow!("'{v}' is not one of ask, touchid, password, service"))?;
                set_way(how)?;
                ui::tell_out(color::PLAIN, &format!("telepy vpn gets admin rights through: {}.", describe(Some(how))));
                if how != VpnAdmin::Service && vpn_service::registered() {
                    ui::tell_out(color::PLAIN, "The Telepy VPN service is still installed (just not used). Take it off with: telepy vpn-service remove");
                }
            }
        }
        Ok(0)
    }

    fn describe(how: Option<VpnAdmin>) -> &'static str {
        match how {
            Some(VpnAdmin::Service) => "the Telepy VPN service",
            Some(VpnAdmin::TouchId) => "sudo with Touch ID",
            Some(VpnAdmin::Prompt) => ASKED,
            None => "not chosen yet (telepy vpn asks the first time)",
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
        ui::tell(color::PLAIN, &format!("Installing the Telepy VPN service: {}", if cfg!(windows) { "Windows will ask once whether telepy may make changes." } else { "sudo asks for your password this once." }));
        let code = elevated(&["_vpn-service".into(), "install".into(), "--key-file".into(), fresh.display().to_string(), "--report".into(), report.display().to_string()], true);
        let failed = match code {
            Ok(0) => None,
            Ok(vpn_link::DECLINED) => Some(DECLINED.to_string()),
            Ok(_) => Some(std::fs::read_to_string(&report).map(|t| t.trim().to_string()).ok().filter(|t| !t.is_empty()).unwrap_or_else(|| DECLINED.to_string())),
            Err(e) => Some(format!("{e:#}")),
        };
        let _ = std::fs::remove_file(&report);
        if let Some(why) = failed {
            let _ = std::fs::remove_file(&fresh);
            bail!("The Telepy VPN service was not installed. {why}");
        }
        std::fs::rename(&fresh, vpn_service::user_key_path()).context("keeping this account's key for the service")?;
        let mut last = vpn_service::connect();
        for _ in 0..50 {
            if last.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            last = vpn_service::connect();
        }
        last.map_err(|e| anyhow!("The Telepy VPN service was installed but is not answering ({e:#}). Look at it with: telepy vpn-service status"))?;
        prefs::set_vpn_admin(Some(VpnAdmin::Service))?;
        ui::flag(ui::Mark::Ok, "The Telepy VPN service is installed; telepy vpn uses it from now on.");
        ui::tell(color::DIM, "  Take it off again with: telepy vpn-service remove");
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
        open.open(path).and_then(|mut f| f.write_all(bytes)).with_context(|| format!("writing {}", path.display()))
    }

    /// `telepy vpn-service remove`：問一次權限，停掉並刪除服務與它的檔案；之後 `telepy vpn` 每次問。
    /// `telepy vpn-service remove`: rights asked once, the service and its files are gone; `telepy vpn` then asks each time.
    pub fn remove() -> Result<()> {
        if !vpn_service::registered() && !vpn_service::user_key_path().exists() {
            ui::tell(color::PLAIN, "The Telepy VPN service is not installed.");
            return Ok(());
        }
        let report = creds::config_dir().join("vpn-service-report.txt");
        let _ = std::fs::remove_file(&report);
        ui::tell(color::PLAIN, &format!("Removing the Telepy VPN service: {}", if cfg!(windows) { "Windows will ask once whether telepy may make changes." } else { "sudo may ask for your password." }));
        let code = elevated(&["_vpn-service".into(), "remove".into(), "--report".into(), report.display().to_string()], true)?;
        let why = std::fs::read_to_string(&report).map(|t| t.trim().to_string()).unwrap_or_default();
        let _ = std::fs::remove_file(&report);
        match code {
            0 => {}
            _ if why.is_empty() => bail!("The Telepy VPN service is still installed. {DECLINED}"),
            _ => bail!("The Telepy VPN service was not removed cleanly: {why}"),
        }
        let _ = std::fs::remove_file(vpn_service::user_key_path());
        if prefs::vpn_admin() == Some(VpnAdmin::Service) {
            prefs::set_vpn_admin(Some(VpnAdmin::Prompt))?;
        }
        ui::flag(ui::Mark::Ok, "The Telepy VPN service is removed: the service, its folder and this account's key.");
        ui::tell(color::DIM, &format!("  From now on telepy vpn asks for rights each time: {ASKED}."));
        Ok(())
    }

    /// 服務現在怎樣：(好不好, 一句話)。好不好：true = 在回應而且版本一樣；false = 該注意。沒裝 = None。
    /// How the service is: (fine or not, one sentence). Fine = answering with the same version; not fine = worth a look.
    /// Not installed = None.
    pub fn service_state() -> Option<(bool, String)> {
        let registered = vpn_service::registered();
        match vpn_service::connect() {
            Ok((_, version)) if version == VERSION => Some((true, format!("answering, telepy {version} like this one"))),
            Ok((_, version)) => Some((false, format!("answering, but it is telepy {version} and this is {VERSION}; the next telepy vpn brings it to the same version (or: telepy vpn-service install)"))),
            Err(e) if registered || vpn_service::user_key_path().exists() => Some((false, format!("installed, but this account can't use it: {e:#}. Put it back with: telepy vpn-service install"))),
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
            g.marked(if prefs::vpn_admin().is_some() { ui::Mark::Ok } else { ui::Mark::Off }, "admin rights", way());
            match service_state() {
                Some((true, state)) => g.marked(ui::Mark::Ok, "VPN service", state),
                Some((false, state)) => g.marked(ui::Mark::Warn, "VPN service", state),
                None => g.marked(ui::Mark::Off, "VPN service", "not installed").hint("telepy vpn-service install adds it"),
            };
            #[cfg(target_os = "macos")]
            match (touch_id_on(), touch_id_available(), fingerprint_enrolled()) {
                (true, _, _) => g.marked(ui::Mark::Ok, "Touch ID for sudo", "on"),
                (false, true, true) => g.marked(ui::Mark::Off, "Touch ID for sudo", "off").hint("telepy config vpn-admin touchid turns it on"),
                (false, true, false) => g.marked(ui::Mark::Off, "Touch ID for sudo", "off, and no fingerprint is enrolled on this Mac"),
                (false, false, _) => g.marked(ui::Mark::Off, "Touch ID for sudo", "not available on this macOS"),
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
            if rt.block_on(tokio::signal::ctrl_c()).is_ok() {
                vpn_stop_now();
            }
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
        std::fs::write(&path, token).context("writing the token for the privileged half")?;
        let mut argv = vpn::helper_argv(helper);
        argv.extend(["--control".to_string(), addr.to_string(), "--control-token".to_string(), path.display().to_string()]);
        stop_on_ctrl_c();
        ui::tell(color::PLAIN, "Windows will ask whether telepy may make changes: that is the network adapter and routes for this VPN. (No prompt each time: telepy vpn-service install)");
        let started = elevated(&argv, false);
        let stream = match started {
            Ok(vpn_link::DECLINED) => Err(anyhow!("{DECLINED}")),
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
                            return Ok(conn);
                        }
                        continue;
                    }
                    if vpn_stopping() {
                        bail!("stopped before the VPN came up");
                    }
                    if begun.elapsed() > std::time::Duration::from_secs(60) {
                        bail!("the privileged half of telepy vpn did not come up within a minute");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            })(),
        };
        let _ = std::fs::remove_file(&path);
        Ok(vpn_link::drive(stream?, vpn_stopping))
    }

    /// 服務：把這次的參數交給它（carrier 的通行碼直接給，服務不替人讀檔）。
    /// The service: hand it this run's arguments (the carrier token itself, since the service reads no file for a caller).
    pub fn through_service(mut stream: std::net::TcpStream, helper: &vpn::Helper) -> Result<i32> {
        let mut inline = helper.clone();
        let agent = inline.agent.take();
        let mut argv = vpn::helper_argv(&inline);
        if let Some((port, token_file)) = agent {
            let token = std::fs::read(&token_file).context("reading the carrier bridge's token")?;
            argv.extend(["--agent".to_string(), format!("127.0.0.1:{port}"), "--agent-token-hex".to_string(), vpn_service::hex(&token)]);
        }
        vpn_service::request(&mut stream, &argv)?;
        #[cfg(windows)]
        stop_on_ctrl_c();
        Ok(vpn_link::drive(stream, vpn_stopping))
    }
}

/// `telepy vpn-service [status|install|remove]`。
fn vpn_service_cmd(action: &str) -> Result<i32> {
    match action {
        "install" => admin::install().map(|_| 0),
        "remove" => admin::remove().map(|_| 0),
        _ => admin::status(),
    }
}

/// `telepy _vpn-service run | install | remove`：服務本體，以及提升權限後的安裝 / 移除（錯誤也寫到 `--report`：Windows 上
/// 它沒有終端機）。
/// `telepy _vpn-service run | install | remove`: the service itself, and the elevated install / removal (errors go to
/// `--report` too: on Windows it has no terminal).
fn vpn_service_helper(a: &VpnServiceHelperArgs) -> Result<i32> {
    let result = match a.action.as_str() {
        "run" => return vpn_service::run_service().map(|_| 0),
        "install" => match &a.key_file {
            Some(file) => vpn_service::install(file),
            None => Err(anyhow!("--key-file is missing")),
        },
        _ => vpn_service::remove(),
    };
    if let (Err(e), Some(report)) = (&result, &a.report) {
        let _ = std::fs::write(report, format!("{e:#}"));
    }
    result.map(|_| 0)
}

/// 一行 `_vpn …` 參數（服務收到的請求）讀成跟指令列一樣的結構。/ A `_vpn …` argument list (a request to the service) read into the same structure the command line gives.
pub(crate) fn parse_helper_args(argv: &[String]) -> std::result::Result<VpnHelperArgs, String> {
    #[derive(Parser)]
    #[command(no_binary_name = true)]
    enum Line {
        #[command(name = "_vpn")]
        Vpn(VpnHelperArgs),
    }
    Line::try_parse_from(argv).map(|Line::Vpn(a)| a).map_err(|e| e.kind().to_string())
}

/// 特權那一半真正做的事：照參數跑引擎。`stop` = 另一個程序裡的 `telepy vpn` 說收工的旗標。
/// What the privileged half really does: run the engine from its arguments. `stop` = the flag the `telepy vpn` in
/// another process raises to end it.
pub(crate) fn run_helper(a: &VpnHelperArgs, stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) -> Result<()> {
    let nets: Vec<vpn::Net> = a.nets.iter().map(|n| vpn::parse_net(n)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    let domains: Vec<String> = a.dns_domain.iter().map(|d| vpn::check_domain(d)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    let agent = match (a.agent, &a.agent_token, &a.agent_token_hex) {
        (Some(addr), Some(path), _) => Some((addr, std::fs::read(path).context("reading the carrier bridge's token")?)),
        (Some(addr), None, Some(hex)) => Some((addr, vpn_service::unhex(hex).ok_or_else(|| anyhow!("the carrier bridge's token is not hex"))?)),
        _ => None,
    };
    #[cfg(windows)]
    let wintun = Some(wintun::ensure()?);
    #[cfg(not(windows))]
    let wintun = None;
    vpn_engine::run(vpn_engine::Options { socks: a.socks, nets, dns_domains: domains, dns_server: a.dns_server, owner: a.owner, agent, sshd_names: !a.no_sshd_names, bypass: a.bypass.clone(), block_v6: a.block_v6, wintun, stop })
}

/// `telepy _vpn`（root / 管理員）：虛擬網卡、路由、DNS，轉到收工。給了 `--control` 就連回啟動它的 `telepy vpn`：
/// 輸出送過去，線一斷就收工（Windows 的提示那條路）。
/// `telepy _vpn` (root / an administrator): the device, routes, DNS, until stopped. With `--control` it connects back to
/// the `telepy vpn` that started it: output goes there and a dropped line ends it (the Windows prompt's way).
fn vpn_helper(a: &VpnHelperArgs) -> Result<i32> {
    if let Some(addr) = a.control {
        use std::io::Write;
        let token = std::fs::read(a.control_token.as_ref().ok_or_else(|| anyhow!("--control needs --control-token"))?).context("reading the token of the telepy vpn that started this")?;
        let mut stream = std::net::TcpStream::connect(addr).context("the telepy vpn that started this is gone")?;
        stream.write_all(&token)?;
        vpn_link::serve(stream, |stop| run_helper(a, Some(stop)));
        return Ok(0);
    }
    #[cfg(unix)]
    {
        // sudo 那條路：啟動它的 `telepy vpn` 把標準輸入關掉 = 收工。不靠訊號：sudo 不轉送同一個程序群組送來的訊號，
        // 而 `telepy vpn` 跟 sudo 就在同一組；root 的程序它也送不了訊號。
        // The sudo way: the `telepy vpn` that started this closes standard input to say "stop". Not a signal: sudo does
        // not pass on signals sent from its own process group, which is where `telepy vpn` is, and it may not signal a
        // root process itself.
        let stop = a.stop_stdin.then(|| {
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = stop.clone();
            std::thread::spawn(move || {
                use std::io::Read;
                let mut buf = [0u8; 64];
                let mut stdin = std::io::stdin();
                while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            stop
        });
        run_helper(a, stop)?;
        Ok(0)
    }
    #[cfg(not(unix))]
    {
        bail!("telepy _vpn is started by telepy vpn")
    }
}

/// `doctor` 的「現在走哪個 port」：auto 的連線改走網頁 port 時，`telepy-carrier` 在暫存目錄記下時間，30 分鐘內先試
/// 網頁 port；沒有記錄 = 走 SSH 的 port。/ `doctor`'s "which port right now": when an auto connection takes the web
/// port, `telepy-carrier` stamps a file in the temp dir and tries the web port first for 30 minutes; no stamp = the SSH port.
fn right_now(tcp: &str, url: &str, now: i64) -> String {
    let path = telepy_carrier::Memory::for_route(tcp, url).path;
    let stamp = std::fs::read_to_string(&path).ok().and_then(|t| t.split_whitespace().next()?.parse::<i64>().ok());
    right_now_text(tcp, stamp, now)
}

/// `right_now` 的文字（純函式，測試用）。/ The text of `right_now` (pure, for tests).
fn right_now_text(tcp: &str, stamp: Option<i64>, now: i64) -> String {
    let keep = telepy_carrier::REMEMBER.as_secs() as i64;
    let at = |t: i64| chrono::TimeZone::timestamp_opt(&chrono::Local, t, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
    match stamp.filter(|t| now.saturating_sub(*t) < keep) {
        Some(t) => format!("the web port: the SSH port {tcp} didn't answer at {}; it is tried first again after {}", at(t), at(t.saturating_add(keep))),
        None => format!("the SSH port {tcp} (the web port only when it doesn't answer)"),
    }
}

/// 一種連法用一句話說：`config install` 寫完、`doctor` 都用這句。/ One way in, in words: for `config install` and `doctor`.
fn way_in(via: &str) -> &'static str {
    match via {
        "web" => "only through its web port (carried by telepy)",
        "ssh" => "only on its SSH port",
        _ => "on its SSH port, and through its web port when that doesn't answer (carried by telepy)",
    }
}

/// `telepy config tidy`：在這台電腦上簡化 ~/.ssh/config（規則跟網頁的 SSH config 編輯器一樣，見 `tidy.rs`）——列出改了什麼、
/// 值得看一下的行與差異，問過才寫回去，寫之前備份成 `<檔名>.bak`。`--check` 只回報，能更短或有值得看的行就結束碼 1。
/// `telepy config tidy`: simplify ~/.ssh/config on this computer (the web SSH config editor's rules, see `tidy.rs`) —
/// lists what changed, lines worth a look and the diff, asks before writing and backs up to `<file>.bak` first.
/// `--check` only reports and exits 1 when the file could be shorter or has lines worth a look.
fn config_tidy(file: Option<PathBuf>, wildcards: bool, check: bool, yes: bool) -> Result<i32> {
    use std::io::{BufRead, IsTerminal};
    let target = file.unwrap_or_else(|| creds::home_dir().join(".ssh").join("config"));
    let text = std::fs::read_to_string(&target).with_context(|| format!("reading {}", target.display()))?;
    // `config install` 寫的檔整份由 telepy 產生：簡化了 `config update` 就當成被改過、不再更新它。
    // A file `config install` wrote is generated whole: simplifying it would make `config update` see an edit and stop.
    if managed::parse(&text).is_ok() {
        bail!("{} is written by `telepy config install` and kept current by `telepy config update`; there is nothing to simplify by hand.", tilde(&target));
    }
    let r = tidy::tidy(&text, wildcards);
    let paint = |style: anstyle::Style, s: &str| color::out(style, s);
    if !r.failed.is_empty() {
        bail!("The final check found a difference for {}, so nothing was changed. Please report this config.", r.failed.join(", "));
    }
    let worth: Vec<&tidy::Note> = r.notes.iter().filter(|n| !matches!(n, tidy::Note::Wall { .. })).collect();
    let changed = r.text != text;
    let changes: Vec<String> = r
        .changes
        .iter()
        .map(|c| match c {
            tidy::Change::Duplicate { n, key, host } => format!("line {n}: {key} is set again in the same block (Host {host}); removed, ssh only reads the first"),
            tidy::Change::Repeat { n, key, host, by } => format!("line {n}: {key} repeats what line {by} already gives Host {host}; removed"),
            tidy::Change::Shared { hosts, keys, removed, telepy } => format!("{} written once for {} ({removed} lines moved into one {}block)", keys.join(", "), hosts.join(" "), if *telepy { "telepy shared " } else { "" }),
            tidy::Change::Wildcard { pattern, hosts } => format!("Host {pattern} instead of {} (also applies to other names matching {pattern})", hosts.join(" ")),
        })
        .collect();
    let looks: Vec<String> = worth
        .iter()
        .filter_map(|n| Some(match n {
            tidy::Note::Shadowed { n, key, host, by, value, winner } => format!("line {n}: {key} {value} (Host {host}) never takes effect: line {by} already sets {winner}"),
            tidy::Note::Unknown { n, key } => format!("line {n}: {key} is not an OpenSSH option; ssh refuses the whole file unless IgnoreUnknown lists it"),
            tidy::Note::Ignored { n, key } => format!("line {n}: ssh ignores {key}, an option it no longer supports"),
            tidy::Note::Invalid { n } => format!("line {n} can't be read (an unclosed quote?); its block is left alone"),
            tidy::Note::Wall { .. } => return None,
        }))
        .collect();
    const EDITOR: &str = "The SSH config editor in Telepy (SSH config editor in the sidebar) offers one-click fixes for these.";
    let checked = format!("Checked {} names: ssh reads each one exactly as before.", r.checked.len());
    if ui::human() {
        // 給人看：一句結果、「改了什麼」與「值得看一下」各一組，每一項一個記號，太長的句子在記號後面折行。
        // For people: the outcome, then "What changed" and "Worth a look" as groups, a mark per item, long sentences
        // wrapping under their own start.
        let mut groups = Vec::new();
        if changed {
            ui::say_out(ui::Mark::Ok, &format!("{}: {} -> {} lines ({} -> {} settings)", tilde(&target), r.before.lines, r.after.lines, r.before.settings, r.after.settings));
            ui::hint_out(&checked);
            let mut what = ui::Group::new("What changed");
            for line in &changes {
                what.marked(ui::Mark::Off, "", line.clone());
            }
            groups.push(what);
        } else {
            ui::say_out(ui::Mark::Ok, &format!("{}: nothing to simplify.", tilde(&target)));
        }
        if !looks.is_empty() {
            let mut look = ui::Group::new("Worth a look");
            for line in &looks {
                look.marked(ui::Mark::Warn, "", line.clone());
            }
            groups.push(look);
        }
        if !groups.is_empty() {
            outln!();
        }
        ui::print(&groups);
        if !looks.is_empty() {
            ui::hint_out(EDITOR);
        }
    } else {
        if changed {
            outln!("{}: {} -> {} lines ({} -> {} settings). {checked}", target.display(), r.before.lines, r.after.lines, r.before.settings, r.after.settings);
            outln!("\nWhat changed:");
            for line in &changes {
                outln!("  - {line}");
            }
        } else {
            ui::say_out(ui::Mark::Ok, &format!("{}: nothing to simplify.", target.display()));
        }
        if !looks.is_empty() {
            outln!("\nWorth a look:");
            for line in &looks {
                outln!("  {} {line}", paint(color::WARN, "!"));
            }
            outln!("  {EDITOR}");
        }
    }
    if changed {
        outln!();
        outln!("{}", paint(color::BOLD, &format!("--- {}", if ui::human() { tilde(&target) } else { target.display().to_string() })));
        outln!("{}", paint(color::BOLD, "+++ simplified"));
        for h in tidy::hunks(&tidy::diff(&text, &r), 2) {
            match h {
                None => outln!("{}", paint(color::CODE, "@@")),
                Some(l) if l.sign == '-' => outln!("{}", paint(color::BAD, &format!("-{}", l.text))),
                Some(l) if l.sign == '+' => outln!("{}", paint(color::GOOD, &format!("+{}", l.text))),
                Some(l) => outln!(" {}", l.text),
            }
        }
    }
    if check {
        return Ok(i32::from(changed || !worth.is_empty()));
    }
    if !changed {
        return Ok(0);
    }
    let backup = PathBuf::from(format!("{}.bak", target.display()));
    if !yes {
        if !std::io::stdin().is_terminal() {
            if ui::human_err() {
                eoutln!();
                ui::say(ui::Mark::Off, "Not written.");
                ui::hint(&format!("Run again with --yes to write it (the current file is kept as {}).", tilde(&backup)));
            } else {
                eoutln!("\nNot written. Run again with --yes to write it (the current file is kept as {}).", backup.display());
            }
            return Ok(0);
        }
        out!("\nWrite it to {}? The current file is kept as {}. [y/N] ", target.display(), backup.display());
        telepy_carrier::out::flush();
        // 問句沒送到（輸出寫不出去）就不等回答：看不到問題的「y」不算數。/ A question that could not be shown waits
        // for no answer: a "y" to an unseen question does not count.
        if telepy_carrier::out::failed() {
            return Ok(0);
        }
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            ui::say_out(ui::Mark::Off, "Not written.");
            return Ok(0);
        }
    }
    std::fs::write(&backup, &text).with_context(|| format!("writing {}", backup.display()))?;
    // 覆寫既有的檔：權限（例如 600）照舊。/ Overwriting the existing file keeps its permissions (e.g. 600).
    std::fs::write(&target, &r.text).with_context(|| format!("writing {}", target.display()))?;
    ui::say_out(ui::Mark::Ok, &format!("Wrote {} ({} -> {} lines); the previous version is {}.", target.display(), r.before.lines, r.after.lines, backup.display()));
    Ok(0)
}

fn sftp(api: &Api, a: &SftpArgs) -> Result<i32> {
    let (file, alias) = prepare_ssh(api, &a.target, &a.opts)?;
    let mut cmd = Command::new("sftp");
    cmd.arg("-F").arg(&file).args(extra_opts(&a.opts)).arg(&alias);
    hand_over(cmd)
}

fn config(api: &Api, a: ConfigArgs) -> Result<i32> {
    match a.action {
        ConfigAction::Install { tunnels, all, print, file: Some(file), via, fallback, .. } => {
            config_into_file(api, tunnels, all, print, Some(file), via.unwrap_or_else(|| "auto".into()), fallback)
        }
        ConfigAction::Install { tunnels, all, print, file: None, via, fallback, take_over } => {
            fallback_gone(fallback.as_deref());
            config_cmd::run(api, config_cmd::Run::Install { tunnels, all, via, print, take_over })
        }
        // `--check` 判斷不了（網路、伺服器的回答、檔頭壞了…）= 2；登入的 3 / 4 照全指令的規則。
        // `--check` that can't tell (network, the server's answer, a damaged header…) = 2; sign-in problems keep 3 / 4.
        ConfigAction::Update { check, json, take_over } => match config_cmd::run(api, config_cmd::Run::Update { check, json, take_over }) {
            Err(e) if check && exit_code(&e) == 1 => {
                print_error(&e);
                Ok(2)
            }
            other => other,
        },
        ConfigAction::Remove { tunnels, all } => config_cmd::remove(api, &tunnels, all),
        ConfigAction::Fallback { .. } => {
            ui::say(ui::Mark::Warn, &format!("telepy config fallback is gone: Telepy's SSH port is tried first and its web port when that doesn't answer, by itself. To keep to one port, run `telepy config install --via ssh` or `--via web` (or give `telepy ssh` the same flag). {}", api.server));
            Ok(0)
        }
        // 這兩個不用登入，`run_command` 先做掉了；真的走到這裡就照做。/ These two need no sign-in and `run_command` runs them first; should one get here, it is simply run.
        ConfigAction::Tidy { file, wildcards, check, yes } => config_tidy(file, wildcards, check, yes),
        ConfigAction::VpnAdmin { value } => admin::config(value.as_deref()),
    }
}

/// `config install --file`：區塊寫進使用者指定的那一個檔（以前的做法，`config update` 不管它）。
/// `config install --file`: the blocks go into the one file named (the former way; `config update` leaves it alone).
fn config_into_file(api: &Api, tunnels: Vec<String>, all: bool, print: bool, file: Option<PathBuf>, via: String, fallback: Option<String>) -> Result<i32> {
    // 通道 token 沒有個人的 SSH 金鑰，裝了區塊也連不上。/ A tunnel token has no personal SSH key: the blocks couldn't log in.
    refuse_machine(api, "config install")?;
    let d = dashboard(api)?;
    let picked: Vec<(Value, Option<String>)> = if all {
        d.tunnels.iter().map(|t| (t.clone(), None)).collect()
    } else if tunnels.is_empty() {
        bail!("Name the tunnels to install, or pass --all.");
    } else {
        tunnels.iter().map(|n| resolve(&d.tunnels, n)).collect::<Result<_>>()?
    };
    let mut known: Vec<String> = Vec::new();
    // 這台 Telepy 的伺服器區塊別名與舊版的共用別名（每個回應都一樣）。/ This server's alias and the old shared one.
    let mut server = sshcfg::LEGACY_SERVER_ALIAS.to_string();
    let mut legacy = sshcfg::LEGACY_SERVER_ALIAS.to_string();
    let mut carrier: Option<(String, Option<String>)> = None;
    let mut gathered = sshcfg::Gathered::default();
    for (t, account) in &picked {
        let name = name_of(t);
        let id = t["id"].as_i64().ok_or_else(|| anyhow!("Telepy's tunnel list has an entry without an id ({name}); nothing was changed."))?;
        let mut cfg = api.get(&format!("/tunnels/server/config/{id}"))?;
        // `box@root`：只要那個帳號（一個帳號 = 別名就是裝置名稱）。/ `box@root`: that account only (one account = the device name as alias).
        if let Some(acc) = account {
            let uid = cfg.at("usernames").as_array().and_then(|list| list.iter().find(|u| u.at("username").as_str() == Some(acc.as_str()))).and_then(|u| u.at("id").as_i64());
            let uid = uid.ok_or_else(|| anyhow!("{name} has no account {acc} you can use."))?;
            cfg = api.get(&format!("/tunnels/server/config/{id}?username_ids={uid}"))?;
        }
        // 回應不像 ssh config 就停：少了一段不能當成「沒有」。/ An answer that isn't an ssh config stops here: a missing part is not "nothing".
        if !cfg.is_object() || !cfg.at("config").is_string() {
            bail!("Telepy's answer for {name} is not an ssh config; nothing was changed. Try again, or update telepy (`telepy update`).");
        }
        server = sshcfg::server_alias(&cfg).to_string();
        legacy = cfg.at("server").at("legacy_alias").as_str().unwrap_or(sshcfg::LEGACY_SERVER_ALIAS).to_string();
        carrier = carrier_target(&cfg);
        gathered.add(name, &server, sshcfg::server_stanzas(&cfg));
        for l in s(&cfg, "known_hosts").lines().filter(|l| !l.trim().is_empty()) {
            if !known.iter().any(|k| k == l) {
                known.push(l.to_string());
            }
        }
    }
    let sshcfg::Gathered { mut stanzas, clashes, .. } = gathered;
    if stanzas.iter().all(|s| s.alias == server) {
        bail!("None of these tunnels has an account you can use.");
    }
    // auto（預設）/ web：伺服器那一跳交給 `telepy _carrier`（跟 `telepy ssh` 同一個）。伺服器太舊、沒有網頁 port 的
    // 網址：auto 就只走 SSH 的 port，web 說不行。/ auto (the default) / web: the server hop goes to `telepy _carrier` (as
    // for `telepy ssh`). A server too old to give the web port's URL: auto keeps to the SSH port, web refuses.
    fallback_gone(fallback.as_deref());
    let carried = match (via.as_str(), carrier) {
        ("ssh", _) => false,
        ("web", None) => bail!("This Telepy server is too old to be reached through its web port; leave out --via web."),
        (_, None) => false,
        (_, Some((url, tcp))) => {
            let cmd = proxy_for(&exe_for_config()?, &url, tcp.as_deref(), &via, &api.server);
            stanzas = sshcfg::with_server_proxy(&stanzas, &server, &cmd);
            true
        }
    };
    if print {
        out!("{}", sshcfg::marked_blocks(&stanzas));
        return Ok(0);
    }
    let ssh_home = creds::home_dir().join(".ssh");
    // 沒給 --file：區塊寫進 ~/.ssh/telepy.conf，~/.ssh/config 最上面引它（網頁的安裝指令一樣）。給了：只寫那個檔，照舊。
    // No --file: the blocks go to ~/.ssh/telepy.conf, included at the top of ~/.ssh/config (as the web's install
    // command does). With --file: only that file, as before.
    let split = file.is_none();
    let target = file.unwrap_or_else(|| ssh_home.join(sshcfg::INCLUDED_FILE));
    // 要動的檔先全部讀到，才開始寫：讀不到（權限、不是 UTF-8…）就停，不能當成空檔——那會把整份檔案換掉。
    // Every file this touches is read before anything is written: one that can't be read (permissions, not UTF-8…)
    // stops the install instead of counting as empty, which would replace the whole file.
    // 區塊裡寫的是 ~/.ssh/telepy_known_hosts（後端的 LAPTOP_KNOWN_HOSTS），用 --file 時也存在那裡，不放在目標檔旁邊。
    // The blocks name ~/.ssh/telepy_known_hosts (the backend's LAPTOP_KNOWN_HOSTS), so it is saved there with --file too,
    // not next to the target.
    let kh = ssh_home.join("telepy_known_hosts");
    let kh_text = if known.is_empty() { None } else { Some(read_or_empty(&kh)?) };
    let existing = read_or_empty(&target)?;
    let cfg_path = ssh_home.join("config");
    let cfg = if split { read_or_empty(&cfg_path)? } else { String::new() };
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // 生成的 config 指到 ~/.ssh/telepy_known_hosts：先存它（只換這台的行，別的伺服器的留著）。
    // The generated config points at ~/.ssh/telepy_known_hosts: save it first (this server's lines replaced, others kept).
    if let Some(text) = kh_text {
        std::fs::create_dir_all(&ssh_home)?;
        write_owner_only(&kh, &sshcfg::merge_known_hosts(&text, &known))?;
    }
    let (kept, shadowed, shadow_note) = if split {
        let r = sshcfg::install_split(&cfg, &existing, &stanzas, &server, &legacy);
        // 有變才動 ~/.ssh/config（先留 config.bak）；telepy.conf 每次都寫（舊的留 telepy.conf.bak）。
        // ~/.ssh/config is touched only when it changes (config.bak first); telepy.conf is written every time (the old one kept as telepy.conf.bak).
        if r.config != cfg {
            if !cfg.is_empty() {
                std::fs::write(ssh_home.join("config.bak"), &cfg)?;
            }
            write_owner_only(&cfg_path, &r.config)?;
        }
        if !existing.is_empty() {
            std::fs::write(ssh_home.join(format!("{}.bak", sshcfg::INCLUDED_FILE)), &existing)?;
        }
        write_owner_only(&target, &r.conf)?;
        if r.include_added {
            ui::say(ui::Mark::Ok, &format!("Added `Include {}` at the top of {}, so ssh reads Telepy's blocks before your own `Host *` defaults.", sshcfg::INCLUDED_FILE, tilde(&cfg_path)));
        }
        if !r.moved.is_empty() {
            ui::say(ui::Mark::Ok, &format!("Moved {} Telepy block(s) out of {} into {} (the old file is kept as config.bak).", r.moved.len(), tilde(&cfg_path), tilde(&target)));
        }
        (r.kept, r.shadowed, format!("{} also has its own `Host {{}}` outside Telepy's blocks; ssh reads Telepy's first now ({} is included at the top).", tilde(&cfg_path), sshcfg::INCLUDED_FILE))
    } else {
        if !existing.is_empty() {
            std::fs::write(target.with_extension("bak"), &existing)?;
        }
        let done = sshcfg::install_checked(&existing, &stanzas, &server, &legacy);
        write_owner_only(&target, &done.text)?;
        (done.kept, done.shadowed, format!("{} also has its own `Host {{}}` outside Telepy's blocks; ssh uses whichever comes first.", target.display()))
    };
    // 別台 Telepy 已經用了同名的裝置：留著它、這裡不寫，請使用者設前綴。/ Another Telepy server's device of the same name.
    if !kept.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Kept {}: another Telepy server already uses these names on this computer. Set a name prefix for this server (web: SSH config dialog, or ssh_alias_prefix in your settings) and run this again.", kept.join(", ")));
    }
    if !shadowed.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Note: {}", shadow_note.replace("{}", &shadowed.join(" "))));
    }
    if !clashes.is_empty() {
        ui::say(ui::Mark::Warn, &format!("Not written, the name is taken by another tunnel: {}. Rename one of the tunnels to reach both with plain ssh (`telepy ssh <tunnel>` reaches either).", clashes.join(", ")));
    }
    let aliases: Vec<&str> = stanzas.iter().map(|s| s.alias.as_str()).filter(|a| *a != server && !kept.iter().any(|k| k == a)).collect();
    ui::say(ui::Mark::Ok, &format!("Wrote {} host(s) to {}: {}. Connect with: ssh {}", aliases.len(), tilde(&target), aliases.join(", "), aliases.first().unwrap_or(&"")));
    ui::say(ui::Mark::Ok, &format!("They reach Telepy {}.", way_in(if carried { &via } else { "ssh" })));
    Ok(0)
}

/// 讀一個設定檔；不存在 = 空的。其他讀不到的情況（權限、不是 UTF-8…）是錯誤：當成空檔會把整份檔案換掉。
/// Read a config file; a missing one is empty. Any other failure (permissions, not UTF-8…) is an error: counting it as
/// empty would replace the whole file.
fn read_or_empty(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow!("can't read {}: {e}; nothing was changed", tilde(path))),
    }
}

/// 寫檔並設成只有自己能讀寫（ssh 不讀群組可寫的設定檔）。先寫到同一個目錄的暫存檔再換上，寫到一半斷掉時原檔還在；
/// 連結（dotfiles 常把 ~/.ssh/config 連到別處）寫的是它指到的檔，連結本身留著。暫存檔名不以 `.conf` 結尾，ssh 的
/// `Include *.conf` 不會讀到它。
/// Write a file readable by its owner only (ssh refuses a group-writable config). The text goes to a temp file in the
/// same directory first and then replaces the file, so a write cut short leaves the old file; a link (dotfiles often
/// link ~/.ssh/config elsewhere) has its target written and stays a link. The temp name never ends in `.conf`, so an
/// `Include *.conf` never reads it.
fn write_owner_only(path: &std::path::Path, text: &str) -> Result<()> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tmp = dir.join(format!(".{name}.telepy-{}.tmp", std::process::id()));
    let done = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &real)
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow!("can't write {}: {e}", tilde(path)));
    }
    Ok(())
}

/// 家目錄底下的路徑寫成 `~/…`（給人看的訊息）。/ A path under the home directory as `~/…`, for messages.
fn tilde(path: &std::path::Path) -> String {
    let home = creds::home_dir();
    // 家目錄可能經過連結（macOS 的 /var → /private/var）：兩種寫法都試。/ The home may sit behind a link: try both forms.
    let real = std::fs::canonicalize(&home).ok();
    match path.strip_prefix(&home).ok().or_else(|| real.as_deref().and_then(|r| path.strip_prefix(r).ok())) {
        Some(rest) => format!("~/{}", rest.display().to_string().replace('\\', "/")),
        None => path.display().to_string(),
    }
}

// ---------------------------------------------------------------- exec

#[derive(Debug, Clone)]
struct Job {
    tunnel: Value,
    account: Option<String>,
}

#[derive(Debug)]
struct Outcome {
    name: String,
    account: String,
    result: Result<Value, String>,
}

/// 指令列的參數接成一行（一個參數就照原樣，像 ssh）。/ Join the command words into one line, as ssh does.
pub fn command_line(words: &[String]) -> String {
    words.join(" ")
}

/// 一次指令同時開著的 session 數。伺服器對每個人有上限（站台設定，預設 3），CLI 事先不知道是多少、也不知道別的程式
/// 佔了幾個，所以先全部試：被「名額滿了」拒絕的目標記下「當時我們自己還有幾個在跑」當作上限，等其中一個結束再試。
/// 自己一個都沒在跑還是被拒 = 名額是別人佔的，等也沒用，照實回報。
/// How many sessions one command holds at once. The server caps sessions per person (a site setting, 3 by default);
/// the CLI knows neither the number nor what other programs hold, so every target tries first: one refused for the
/// limit records how many of ours were running then as the cap and tries again when one of them ends. Refused with
/// none of ours running = the slots are held elsewhere, waiting would not help, so the refusal is reported.
#[derive(Default)]
pub struct Slots {
    state: std::sync::Mutex<SlotState>,
    freed: std::sync::Condvar,
}

#[derive(Default)]
struct SlotState {
    busy: usize,
    cap: Option<usize>,
}

impl Slots {
    /// 等到有名額再進去（還沒被拒過就不等）。/ Wait for a slot (no waiting until a refusal taught us a cap).
    pub fn enter(&self) {
        let mut g = self.state.locked();
        // 上限 0 也放一個進去試：不然沒有人能發現名額空出來了。/ A cap of 0 still lets one in to try.
        while g.cap.is_some_and(|cap| g.busy >= cap.max(1)) {
            g = self.freed.wait(g).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        g.busy = g.busy.saturating_add(1);
    }

    /// 跑完（或因為別的原因失敗）。/ Done, or failed for another reason.
    pub fn leave(&self) {
        let mut state = self.state.locked();
        state.busy = state.busy.saturating_sub(1);
        drop(state);
        self.freed.notify_all();
    }

    /// 被「名額滿了」拒絕：退出來並記下上限。回傳值 = 值得等嗎（我們自己還有在跑的）。
    /// Refused for the limit: step out and remember the cap. Returns whether waiting can help (some of ours still run).
    pub fn refused(&self) -> bool {
        let mut g = self.state.locked();
        g.busy = g.busy.saturating_sub(1);
        let cap = g.cap.map_or(g.busy, |c| c.min(g.busy));
        g.cap = Some(cap);
        drop(g);
        self.freed.notify_all();
        cap > 0
    }
}

/// 伺服器說名額滿了（新的伺服器給錯誤碼，舊的只有文字）。/ The server says every slot is taken (a code on newer
/// servers, only the text on older ones).
fn is_session_limit(e: &anyhow::Error) -> bool {
    e.downcast_ref::<api::HttpError>().is_some_and(|h| h.body.at("code") == "session_limit" || h.body.at("error").as_str().is_some_and(|m| m.contains("open AI session(s); the limit is ")))
}

/// 在一條隧道上開 session、跑、關。/ Open a session on one tunnel, run, close.
fn run_on(api: &Api, job: &Job, command: &str, timeout: u64, wait: bool, slots: &Slots) -> Outcome {
    let name = name_of(&job.tunnel).to_string();
    let id = job.tunnel.at("id").as_i64().unwrap_or_default();
    let fail = |account: String, e: anyhow::Error| Outcome { name: name.clone(), account, result: Err(format!("{e:#}")) };
    let account = match account(api, &job.tunnel, job.account.as_deref()) {
        Ok((_, a)) => a,
        Err(e) => return fail(job.account.clone().unwrap_or_default(), e),
    };
    let session = loop {
        slots.enter();
        match api.json(Method::POST, "/api/ai/sessions", Some(&json!({ "tunnel_id": id, "username": account }))) {
            Ok(v) => break v,
            // 名額滿了而且是我們自己佔的：等一個跑完再試。/ Full, and by our own targets: try again when one ends.
            Err(e) if is_session_limit(&e) => {
                if !slots.refused() {
                    return fail(account, e);
                }
            }
            Err(e) => {
                slots.leave();
                return fail(account, e);
            }
        }
    };
    let sid = s(&session, "id").to_string();
    let body = json!({ "command": command, "timeout_s": timeout.min(600) });
    let deadline = std::time::Instant::now().plus(Duration::from_secs(600));
    let result = loop {
        match api.json_timeout(Method::POST, &format!("/api/ai/sessions/{sid}/exec"), Some(&body), Some(Duration::from_secs(timeout.min(600).saturating_add(120)))) {
            Ok(v) => break Ok(v),
            Err(e) => {
                let msg = format!("{e:#}");
                // 指令規則要核准：`--wait-approval` 時每 10 秒再問一次（核准一次只能跑一次、10 分鐘內）。
                // Held for approval: with --wait-approval ask again every 10 s (an approval is good for one run within 10 minutes).
                if wait && msg.contains("is waiting in Telepy") && std::time::Instant::now() < deadline {
                    eoutln!("[{name}] waiting for approval…");
                    std::thread::sleep(Duration::from_secs(10));
                    continue;
                }
                break Err(msg);
            }
        }
    };
    let _ = api.json(Method::DELETE, &format!("/api/ai/sessions/{sid}"), None);
    slots.leave();
    Outcome { name, account, result }
}

fn exec_jobs(api: &Api, targets: &[String], labels: &[String], group: Option<&str>, user: Option<&str>) -> Result<Vec<Job>> {
    let d = dashboard(api)?;
    let mut jobs: Vec<Job> = Vec::new();
    // 什麼都沒指定、而且只看得到一條通道（通道 token）：就是它。/ Nothing named and only one tunnel in sight (a tunnel token): that one.
    let only: Vec<String> = if targets.is_empty() && labels.is_empty() && group.is_none() && d.tunnels.len() == 1 { vec![String::new()] } else { Vec::new() };
    for raw in targets.iter().chain(&only) {
        let (t, acc) = resolve(&d.tunnels, raw)?;
        jobs.push(Job { tunnel: t, account: acc.or_else(|| user.map(str::to_string)) });
    }
    if !labels.is_empty() || group.is_some() {
        let more = filter_tunnels(api, &d, labels, group, false)?;
        if more.is_empty() {
            bail!("No tunnels match those labels / that group.");
        }
        for t in more {
            if !jobs.iter().any(|j| j.tunnel.at("id") == t.at("id")) {
                jobs.push(Job { tunnel: t, account: user.map(str::to_string) });
            }
        }
    }
    if jobs.is_empty() {
        bail!("Name a tunnel, or pick tunnels with --label / --group.");
    }
    Ok(jobs)
}

fn exec(api: &Api, a: &ExecArgs) -> Result<i32> {
    let jobs = exec_jobs(api, &a.targets, &a.label, a.group.as_deref(), a.user.as_deref())?;
    let command = command_line(&a.command);
    run_jobs(api, &jobs, &command, a.timeout, a.wait_approval, a.json)
}

/// 每個目標一個 thread（超過伺服器每人 session 上限的目標排隊，見 [`Slots`]）；一個目標就照原樣印輸出，多個就每行加 `名稱 | ` 前綴。結束碼：一個目標 = 它的、多個 = 有任何失敗就 1。
/// One thread per target; a single target prints its output as is, several get a `name | ` prefix per line.
fn run_jobs(api: &Api, jobs: &[Job], command: &str, timeout: u64, wait: bool, as_json: bool) -> Result<i32> {
    let single = jobs.len() == 1;
    let stdout = std::sync::Mutex::new(());
    let slots = Slots::default();
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .enumerate()
            .map(|(i, job)| {
                let (stdout, slots) = (&stdout, &slots);
                scope.spawn(move || {
                    let o = run_on(api, job, command, timeout, wait, slots);
                    if !as_json {
                        let _g = stdout.locked();
                        print_outcome(&o, single, color::prefix(i));
                    }
                    o
                })
            })
            .collect();
        // 一個目標的 thread 自己出錯（panic）：算它失敗，其他目標的結果照樣回報。/ A target whose thread panicked counts as failed; the others still report.
        let stopped = |job: &Job| Outcome { name: name_of(&job.tunnel).to_string(), account: job.account.clone().unwrap_or_default(), result: Err("stopped unexpectedly".to_string()) };
        handles.into_iter().zip(jobs).map(|(h, job)| h.join().unwrap_or_else(|_| stopped(job))).collect()
    });
    let code_of = |o: &Outcome| match &o.result {
        Ok(v) => v["exit_code"].as_i64().unwrap_or(if v["timed_out"].as_bool() == Some(true) { 124 } else { 1 }) as i32,
        Err(_) => 255,
    };
    if as_json {
        let out: Vec<Value> = outcomes
            .iter()
            .map(|o| match &o.result {
                Ok(v) => json!({ "tunnel": o.name, "account": o.account, "ok": code_of(o) == 0, "result": v }),
                Err(e) => json!({ "tunnel": o.name, "account": o.account, "ok": false, "error": e }),
            })
            .collect();
        print_json(&Value::Array(out))?;
    }
    if let (true, Some(only)) = (single, outcomes.first()) {
        return Ok(code_of(only));
    }
    let failed = outcomes.iter().filter(|o| code_of(o) != 0).count();
    if !as_json {
        let ok = format!("{} ok", outcomes.len().saturating_sub(failed));
        let bad = format!("{failed} failed");
        eoutln!("{}, {}", color::err(color::GOOD, &ok), if failed > 0 { color::err(color::BAD, &bad) } else { bad });
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

fn print_outcome(o: &Outcome, single: bool, style: anstyle::Style) {
    // 前綴上色，裝置的輸出原樣轉過去（不管它有沒有自己的顏色碼）。/ The prefix is coloured; the device's output passes through as is.
    let prefix = if single { String::new() } else { format!("{} {} ", color::out(style, &o.name), color::out(color::DIM, "|")) };
    let eprefix = if single { String::new() } else { format!("{} {} ", color::err(style, &o.name), color::err(color::DIM, "|")) };
    let emit = |text: &str, err: bool| {
        if text.is_empty() {
            return;
        }
        if single {
            if err {
                eout!("{text}");
            } else {
                out!("{text}");
            }
            return;
        }
        for line in text.lines() {
            if err {
                eoutln!("{eprefix}{line}");
            } else {
                outln!("{prefix}{line}");
            }
        }
    };
    match &o.result {
        Ok(v) => {
            emit(s(v, "stdout"), false);
            emit(s(v, "stderr"), true);
            if v["truncated"].as_bool() == Some(true) {
                eoutln!("{eprefix}{}", color::err(color::WARN, "(output truncated; the start and the end are kept)"));
            }
            if v["timed_out"].as_bool() == Some(true) {
                eoutln!("{eprefix}{}", color::err(color::WARN, "(timed out and killed)"));
            }
            if !single {
                let code = v["exit_code"].as_i64();
                let text = format!("exit {}", code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()));
                eoutln!("{eprefix}{}", color::err(if code == Some(0) { color::GOOD } else { color::BAD }, &text));
            }
        }
        Err(e) => eoutln!("{eprefix}{} {e}", color::err(color::BAD, "error:")),
    }
    let _ = std::io::stdout().flush();
}

// ---------------------------------------------------------------- cp

/// 區網主機那一邊的檔案 session（`<tunnel>/<host>:path`）：用完關掉（沒傳完的暫存檔一起刪）。
/// A LAN host's file session for `cp` (`<tunnel>/<host>:path`), closed when done.
struct LanFiles<'a> {
    api: &'a Api,
    tunnel_id: i64,
    session: String,
}

impl Drop for LanFiles<'_> {
    fn drop(&mut self) {
        let _ = self.api.send(Method::DELETE, &format!("/api/reverse/server/{}/lan/files/{}", self.tunnel_id, urlencoding::encode(&self.session)), None, Some(Duration::from_secs(10)));
    }
}

/// 經裝置登入那台主機：Telepy 的金鑰，或 `TELEPY_LAN_PASSWORD` 的密碼（只拿來登入）。
/// Log in to the LAN host through the device: Telepy's key, or the password in `TELEPY_LAN_PASSWORD`.
fn open_lan_files<'a>(api: &'a Api, t: &Value, device_account: &str, side: &target::LanSide) -> Result<LanFiles<'a>> {
    let id = t["id"].as_i64().unwrap_or_default();
    let hosts = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?.at("hosts").as_array().cloned().unwrap_or_default();
    let h = find_host(&hosts, &side.host).ok_or_else(|| anyhow!("No LAN host '{}' behind {}. `telepy lan ls {}` lists them (by label, address or id).", side.host, name_of(t), name_of(t)))?;
    let mut body = json!({ "account": device_account, "auth": "telepy" });
    if let Some(login) = &side.login {
        body.put("login", json!(login));
    }
    if let Ok(pw) = std::env::var("TELEPY_LAN_PASSWORD") {
        if !pw.is_empty() {
            body.put("auth", json!("password"));
            body.put("password", json!(pw));
        }
    }
    let res = api.send(Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{}/files", h["id"]), Some(&body), Some(Duration::from_secs(60)))?;
    match api::read(res) {
        Ok(v) => {
            eoutln!("{}", color::err(color::DIM, &format!("{}@{} through {}@{} ({})", s(&v, "login"), s(&v, "address"), device_account, name_of(t), s(&v, "auth"))));
            Ok(LanFiles { api, tunnel_id: id, session: s(&v, "session").to_string() })
        }
        Err(e) => {
            let code = e.downcast_ref::<api::HttpError>().and_then(|h| h.body.at("code").as_str().map(str::to_string)).unwrap_or_default();
            let hint = match code.as_str() {
                "lan_files_login" if body.at("auth") == "telepy" => "\nSet TELEPY_LAN_PASSWORD to log in with a password instead (it's used once and not stored).",
                "lan_login_required" => "\nWrite the login as <tunnel>/<login>@<host>:<path>.",
                _ => "",
            };
            Err(anyhow!("{e}{hint}"))
        }
    }
}

fn cp(api: &Api, a: &CpArgs) -> Result<()> {
    let from = target::parse_remote(&a.from);
    let to = target::parse_remote(&a.to);
    let d = dashboard(api)?;
    match (from, to) {
        (Some((tgt, path)), None) => {
            let (device, lan) = target::split_lan(&tgt);
            let (t, acc) = resolve(&d.tunnels, &device)?;
            let (_, mut user) = account(api, &t, acc.as_deref())?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let _lan = match &lan {
                Some(side) => {
                    let f = open_lan_files(api, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let url = format!("/api/sftp/download/{id}/{}?path={}", urlencoding::encode(&user), urlencoding::encode(&path));
            // 沒有整體時限：大檔 / 大資料夾要多久就多久（資料一直在流）。/ No overall limit: big downloads take as long as they take.
            let mut res = api.request(Method::GET, &url)?.timeout(Duration::from_secs(24 * 3600)).send().with_context(|| format!("download {}", a.from))?;
            if res.status().as_u16() >= 400 {
                return Err(api::failure(res));
            }
            let zip = res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("zip"));
            let base = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
            let mut dest = PathBuf::from(&a.to);
            if dest.is_dir() {
                dest = dest.join(if zip { format!("{base}.zip") } else { base });
            }
            // 直接寫到磁碟，不先放進記憶體；失敗就不留半個檔案。/ Straight to disk; a failure leaves no half file.
            let mut file = std::fs::File::create(&dest).with_context(|| format!("write {}", dest.display()))?;
            let written = match res.copy_to(&mut file) {
                Ok(n) => n,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&dest);
                    return Err(anyhow!(e).context(format!("download {}", a.from)));
                }
            };
            if ui::human_err() {
                // 大小的數字與單位之間用不換行空白：折行不會把「6 B」拆成兩行。/ A no-break space between the number and its unit, so wrapping never splits "6 B".
                ui::say(ui::Mark::Ok, &format!("{} → {} ({}{})", a.from, dest.display(), ui::size(written).replace(' ', &ui::GLUE.to_string()), if zip { ", zipped directory" } else { "" }));
            } else {
                eoutln!("{} → {} ({} bytes{})", a.from, dest.display(), written, if zip { ", zipped directory" } else { "" });
            }
        }
        (None, Some((tgt, path))) => {
            let (device, lan) = target::split_lan(&tgt);
            let (t, acc) = resolve(&d.tunnels, &device)?;
            let (_, mut user) = account(api, &t, acc.as_deref())?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let _lan = match &lan {
                Some(side) => {
                    let f = open_lan_files(api, &t, &user, side)?;
                    user = f.session.clone();
                    Some(f)
                }
                None => None,
            };
            let src = Path::new(&a.from);
            if src.is_dir() {
                bail!("{} is a directory; telepy cp copies files (use `telepy scp -r` for directories).", src.display());
            }
            let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "upload".into());
            // 給人看：裝置那一邊寫成指令裡的樣子（`通道:路徑`）。/ For people the device side reads as it is written in the command (`tunnel:path`).
            let uploaded = |landed: &str| {
                if ui::human_err() {
                    ui::say(ui::Mark::Ok, &format!("{} → {}:{}", a.from, tgt, landed));
                } else {
                    eoutln!("{} → {} {}", a.from, tgt, landed);
                }
            };
            if let Some(landed) = upload_in_parts(api, id, &user, src, &path, &name)? {
                uploaded(&landed);
                return Ok(());
            }
            // 舊的伺服器沒有分段上傳：整個檔案一個請求。/ An older server without parts: one request.
            let part = reqwest::blocking::multipart::Part::file(src).with_context(|| format!("read {}", src.display()))?.file_name(name);
            let form = reqwest::blocking::multipart::Form::new().part("file", part);
            let url = format!("/api/sftp/upload/{id}/{}?destination_path={}", urlencoding::encode(&user), urlencoding::encode(if path.is_empty() { "." } else { &path }));
            let res = api.request(Method::POST, &url)?.timeout(Duration::from_secs(3600)).multipart(form).send()?;
            let v = api::read(res)?;
            uploaded(v.get("path").and_then(Value::as_str).unwrap_or(&path));
        }
        (Some(_), Some(_)) => bail!("Copy between a device and this computer; device-to-device isn't supported."),
        (None, None) => bail!("Write the device side as <tunnel>[@account]:<path>, or a LAN host behind it as <tunnel>[@account]/[login@]<host>:<path>."),
    }
    Ok(())
}

/// 分段上傳的一段多大（後端最多收 32 MiB；前面的代理常常一個請求只放 100 MB）。/ Bytes per upload part.
const UPLOAD_PART: u64 = 8 * 1024 * 1024;

/// 這個狀態值得等一下重送嗎（連線斷了、前面的代理放棄了、太忙）。/ Worth resending after a wait?
fn transient(status: u16) -> bool {
    matches!(status, 408 | 429 | 502 | 503 | 504 | 520..=524)
}

/// 分段上傳（`PUT /api/sftp/upload-part/…`，每段一個請求，斷了重送那一段，完成才改名成目標）。
/// 目標：裝置上的資料夾 → 放進去（保留檔名），否則就是完整路徑；同名就取代（跟以前的 `cp` 一樣）。
/// `Ok(None)` = 伺服器還沒有這個端點（舊版），呼叫端改用一個請求的上傳。
/// Upload in parts (one request per part, failed parts resent, renamed onto the target when complete). A folder on
/// the device keeps the file's name; otherwise the path is the target; an existing file is replaced, as `cp` always
/// did. `Ok(None)` = an older server without the endpoint.
fn upload_in_parts(api: &Api, id: i64, user: &str, src: &Path, path: &str, name: &str) -> Result<Option<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let remote = if path.is_empty() { "~" } else { path };
    let stat = api.send(Method::GET, &format!("/api/sftp/stat/{id}/{}?path={}", urlencoding::encode(user), urlencoding::encode(remote)), None, None)?;
    let target = match stat.status().as_u16() {
        200 => {
            let v = api::read_as(stat, true)?;
            // 指向資料夾的連結也是資料夾（macOS 的 /tmp、/var、/etc 都是連結）：以前把它當成檔名去蓋，伺服器回「is a folder」。
            // A link to a folder is a folder too (macOS's /tmp, /var and /etc are links); it used to be taken for the
            // file's name, and the server answered "is a folder".
            if v.at("type") == "directory" || (v.at("type") == "symlink" && v.at("target_type") == "directory") {
                format!("{}/{name}", v.at("path").as_str().unwrap_or(remote).trim_end_matches('/'))
            } else {
                remote.to_string()
            }
        }
        404 => remote.to_string(),
        _ => return Err(api::failure(stat)),
    };
    let mut file = std::fs::File::open(src).with_context(|| format!("read {}", src.display()))?;
    let size = file.metadata()?.len();
    let upload: String = {
        use rand::seq::SliceRandom;
        let abc = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::thread_rng();
        (0..16).filter_map(|_| abc.choose(&mut rng)).map(|b| *b as char).collect()
    };
    let base = format!("/api/sftp/upload-part/{id}/{}", urlencoding::encode(user));
    let mut offset = 0u64;
    let mut attempt = 0u32;
    loop {
        let len = UPLOAD_PART.min(size.saturating_sub(offset));
        let mut buf = vec![0u8; len as usize];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf).with_context(|| format!("read {}", src.display()))?;
        let q = format!("path={}&upload={upload}&offset={offset}&total={size}&overwrite=1{}", urlencoding::encode(&target), if attempt > 0 { "&retry=1" } else { "" });
        let sent = api
            .request(Method::PUT, &format!("{base}?{q}"))?
            .timeout(Duration::from_secs(600))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(buf)
            .send();
        let status = sent.as_ref().map(|r| r.status().as_u16()).unwrap_or(0);
        if (status == 0 || transient(status)) && attempt < 5 {
            attempt = attempt.saturating_add(1);
            std::thread::sleep(Duration::from_secs(1 << attempt.min(4)));
            continue;
        }
        let res = sent.with_context(|| format!("upload {}", src.display()))?;
        if offset == 0 && attempt == 0 && matches!(status, 404 | 405) {
            return Ok(None);
        }
        let mut body: Value = res.json().unwrap_or(Value::Null);
        // 這裡沒經過 `api::read`：錯誤的那種照樣把字洗過（成功的 `path` 是裝置上的路徑，原樣）。
        // This one bypasses `api::read`: an error body is cleaned all the same (a successful `path` is a device path, kept as it is).
        if status >= 400 {
            clean::value(&mut body);
        }
        match (status, body.at("code").as_str()) {
            (200, _) if body.at("done") == true => return Ok(Some(body.at("path").as_str().unwrap_or(&target).to_string())),
            (200, _) | (409, Some("upload_offset")) if body.at("received").is_u64() => {
                offset = body.at("received").as_u64().unwrap_or(offset);
                attempt = 0;
            }
            _ => return Err(api::HttpError { status, body }.into()),
        }
    }
}

// ---------------------------------------------------------------- sessions / recordings / snippets

fn sessions(api: &Api, a: &SessionsArgs) -> Result<()> {
    if let Some(SessionsAction::End { id }) = a.action {
        api.json(Method::DELETE, &format!("/api/sessions/{id}"), None)?;
        ui::say(ui::Mark::Ok, &format!("Ended session {id}."));
        return Ok(());
    }
    let v = api.get("/api/sessions")?;
    let list = v.at("sessions").as_array().cloned().unwrap_or_default();
    if a.json {
        return print_json(&Value::Array(list));
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, "No live sessions.");
        return Ok(());
    }
    let n = now();
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|e| {
            vec![
                e["id"].to_string(),
                s(&e["tunnel"], "name").to_string(),
                s(&e["user"], "username").to_string(),
                s(e, "kind").to_string(),
                s(e, "ip").to_string(),
                table::ago(e["since"].as_str(), n),
                s(e, "client").to_string(),
                via_words(s(e, "via")).to_string(),
            ]
        })
        .collect();
    // VIA 加在最後：照欄位位置讀的腳本不受影響。/ VIA goes last, so scripts reading columns by position are unaffected.
    print_table(&["ID", "TUNNEL", "USER", "KIND", "IP", "SINCE", "CLIENT", "VIA"], &rows, plain);
    Ok(())
}

/// 筆電的 ssh 從 Telepy 的哪個 port 進來（即時 session 的 `via`）；其他種類沒有。
/// Which of Telepy's ports a laptop's ssh came in on (a live session's `via`); empty for other kinds.
fn via_words(via: &str) -> &'static str {
    match via {
        "ssh" => "SSH port",
        "wss" => "web port (WSS)",
        "ws" => "web port (WS)",
        _ => "",
    }
}

fn recordings(api: &Api, a: RecordingsArgs) -> Result<i32> {
    match a.action {
        RecordingsAction::Ls { tunnel, json: as_json } => {
            let mut path = "/api/recordings".to_string();
            if let Some(tn) = tunnel {
                let d = dashboard(api)?;
                let (t, _) = resolve(&d.tunnels, &tn)?;
                path = format!("{path}?tunnel_id={}", t.at("id"));
            }
            let v = api.get(&path)?;
            let list = v.at("recordings").as_array().cloned().unwrap_or_default();
            if as_json {
                print_json(&Value::Array(list))?;
                return Ok(0);
            }
            if list.is_empty() {
                ui::say(ui::Mark::Off, "No recordings.");
                return Ok(0);
            }
            let n = now();
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|r| {
                    let secs = r["duration_ms"].as_i64().unwrap_or(0) / 1000;
                    vec![
                        r["id"].to_string(),
                        s(&r["tunnel"], "name").to_string(),
                        s(&r["user"], "username").to_string(),
                        s(r, "os_user").to_string(),
                        table::ago(r["started_at"].as_str(), n),
                        if r["live"].as_bool() == Some(true) { "recording".into() } else { format!("{}m{:02}s", secs / 60, secs % 60) },
                    ]
                })
                .collect();
            print_table(&["ID", "TUNNEL", "USER", "ACCOUNT", "STARTED", "LENGTH"], &rows, plain);
            Ok(0)
        }
        RecordingsAction::Play { id, speed, idle_limit } => {
            let res = api.send(Method::GET, &format!("/api/recordings/{id}/cast"), None, None)?;
            if res.status().as_u16() >= 400 {
                return Err(api::failure(res));
            }
            let c = cast::parse(&res.text()?).map_err(|e| anyhow!(e))?;
            if std::io::stdout().is_terminal() {
                eoutln!("Playing recording {id} ({}x{}); Ctrl+C stops.", c.width, c.height);
            }
            for ((_, data), wait) in c.events.iter().zip(cast::schedule(&c.events, speed, idle_limit)) {
                // 錄影檔裡的時間是別人的資料：算不出來的等待（太大、不是數字）就不等。/ The file's times are someone
                // else's data: a wait that cannot be a length (too large, not a number) is skipped.
                if let Ok(pause) = Duration::try_from_secs_f64(wait) {
                    std::thread::sleep(pause);
                }
                out!("{data}");
                telepy_carrier::out::flush();
                // 讀的那一方走了（`| head`）或寫不出去：不必播完。/ The reader left (`| head`) or it cannot be written: no need to play on.
                if telepy_carrier::out::failed() {
                    break;
                }
            }
            Ok(0)
        }
    }
}

fn snippet_list(api: &Api, a: SnippetsArgs) -> Result<()> {
    let (tunnel, as_json) = match a.action {
        Some(SnippetsAction::Ls { tunnel, json }) => (tunnel, json),
        None => (None, false),
    };
    let v = snippets_for(api, tunnel.as_deref())?;
    if as_json {
        return print_json(&Value::Array(v));
    }
    if v.is_empty() {
        ui::say(ui::Mark::Off, "No snippets.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = v.iter().map(|x| vec![x["id"].to_string(), s(x, "scope").into(), s(x, "name").into(), s(x, "command").replace('\n', " ⏎ ")]).collect();
    print_table(&["ID", "SCOPE", "NAME", "COMMAND"], &rows, plain);
    Ok(())
}

fn snippets_for(api: &Api, tunnel: Option<&str>) -> Result<Vec<Value>> {
    let mut path = "/api/snippets".to_string();
    if let Some(tn) = tunnel {
        let d = dashboard(api)?;
        let (t, _) = resolve(&d.tunnels, tn)?;
        path = format!("{path}?tunnel_id={}", t.at("id"));
    }
    Ok(api.get(&path)?.at("snippets").as_array().cloned().unwrap_or_default())
}

fn run_snippet(api: &Api, a: &RunArgs) -> Result<i32> {
    let d = dashboard(api)?;
    let (t, acc) = resolve(&d.tunnels, a.target.as_deref().unwrap_or(""))?;
    let list = snippets_for(api, Some(&t.at("id").to_string()))?;
    let snip = list
        .iter()
        .find(|x| s(x, "name") == a.snippet || x["id"].as_i64().map(|i| i.to_string()) == Some(a.snippet.clone()))
        .ok_or_else(|| anyhow!("No snippet called '{}'. See `telepy snippets ls --tunnel {}`.", a.snippet, name_of(&t)))?;
    let mut vars: HashMap<String, String> = HashMap::new();
    for v in snip["variables"].as_array().cloned().unwrap_or_default() {
        if !s(&v, "default").is_empty() {
            vars.insert(s(&v, "name").to_string(), s(&v, "default").to_string());
        }
    }
    for kv in &a.vars {
        let (k, v) = kv.split_once('=').ok_or_else(|| anyhow!("Write variables as --var name=value."))?;
        vars.insert(k.to_string(), v.to_string());
    }
    let missing: Vec<&str> = snip["variables"].as_array().map(|a| a.iter().map(|v| s(v, "name")).filter(|n| !vars.contains_key(*n)).collect()).unwrap_or_default();
    if !missing.is_empty() {
        bail!("This snippet needs: {}. Pass them with --var name=value.", missing.join(", "));
    }
    let command = snippets::substitute(s(snip, "command"), &vars);
    if snip["confirm"].as_bool() == Some(true) && !a.yes {
        eout!("Run on {}?\n  {command}\n[y/N] ", name_of(&t));
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            ui::say(ui::Mark::Off, "Not run.");
            return Ok(1);
        }
    }
    let _ = api.json(Method::POST, &format!("/api/snippets/{}/used", snip["id"]), None);
    run_jobs(api, &[Job { tunnel: t, account: acc }], &command, a.timeout, false, false)
}

// ---------------------------------------------------------------- keys

fn keys_cmd(api: &Api, a: KeysArgs) -> Result<i32> {
    match a.action.unwrap_or(KeysAction::Ls { json: false }) {
        KeysAction::Ls { json } => keys_ls(api, json || a.json).map(|_| 0),
        KeysAction::Add { file, name, device } => {
            let offered = keys::offered_by_default(&ssh_dir(), &creds::home_dir());
            keycheck::register(api, &offered, file.as_deref(), name.as_deref())?;
            match device {
                // 指定了金鑰檔：放上裝置的就是那一把（它的私鑰當 identity），不是 ssh 預設會給的那把。
                // A key file was named: that key goes onto the device (its private half as the identity), not the one ssh offers by default.
                Some(target) => keys_check(api, &target, true, false, file.as_deref().and_then(private_half)),
                None => Ok(0),
            }
        }
        KeysAction::Check { target, yes, json } => keys_check(api, &target, yes, json, None),
    }
}

/// 公鑰檔（`id_work.pub`）旁邊的私鑰，或它自己就是私鑰；這台電腦上沒有私鑰就是 None。
/// The private key beside a public key file (`id_work.pub`), or the file itself when it is the private key; None when this computer has no private half.
fn private_half(file: &Path) -> Option<PathBuf> {
    let private = if file.extension().is_some_and(|e| e == "pub") { file.with_extension("") } else { file.to_path_buf() };
    private.is_file().then_some(private)
}

/// `telepy keys check <target>`：寫好這條的 ssh config（跟 `telepy ssh` 一樣），再一關一關看。
/// `telepy keys check <target>`: the same ssh config as `telepy ssh`, then hop by hop.
fn keys_check(api: &Api, target: &str, yes: bool, as_json: bool, identity: Option<PathBuf>) -> Result<i32> {
    let opts = SshOpts { via: "auto".into(), no_check: true, identity, ..Default::default() };
    let p = write_ssh_config(api, target, &opts)?;
    keycheck::report(api, &keycheck::Target { tunnel_id: p.tunnel_id, tunnel: &p.tunnel, account: &p.account }, &p.file, &p.alias, yes, as_json)
}

/// `telepy keys`：你在 Telepy 的金鑰，與這台電腦有哪幾把。/ Your keys in Telepy and which of them this computer has.
fn keys_ls(api: &Api, as_json: bool) -> Result<()> {
    let mine = keycheck::my_keys(api)?;
    let home = creds::home_dir();
    let offered = keys::offered_by_default(&ssh_dir(), &home);
    let here = |k: &Value| k["fingerprint"].as_str().and_then(|fp| offered.find(fp));
    if as_json {
        let rows: Vec<Value> = mine
            .iter()
            .map(|k| {
                let local = here(k);
                json!({
                    "id": k["id"], "name": k["host_friendly_name"], "type": k["key_type"], "fingerprint": k["fingerprint"],
                    "expires_at": k["expires_at"], "expired": k["expired"], "last_used_at": k["last_used_at"],
                    "on_this_computer": local.is_some(), "path": local.and_then(|l| l.path.clone()),
                })
            })
            .collect();
        return print_json(&Value::Array(rows));
    }
    if mine.is_empty() {
        ui::say_out(ui::Mark::Warn, "You have no SSH keys in Telepy yet; `telepy ssh` needs one. Add this computer's: telepy keys add");
        return Ok(());
    }
    let t = now();
    let rows: Vec<Vec<String>> = mine
        .iter()
        .map(|k| {
            let expires = match (k["expired"].as_bool(), k["expires_at"].as_str()) {
                (Some(true), _) => "expired".to_string(),
                (_, Some(e)) => e.get(..10).unwrap_or(e).to_string(),
                _ => "never".to_string(),
            };
            let local = match here(k) {
                Some(l) => l.path.as_ref().map(|p| keys::display_path(p, &home)).unwrap_or_else(|| "ssh agent".into()),
                None => String::new(),
            };
            vec![s(k, "host_friendly_name").to_string(), s(k, "key_type").to_string(), s(k, "fingerprint").to_string(), expires, table::ago(k["last_used_at"].as_str(), t), local]
        })
        .collect();
    print_table(&["NAME", "TYPE", "FINGERPRINT", "EXPIRES", "LAST USED", "ON THIS COMPUTER"], &rows, |col, text| match (col, text) {
        (3, "expired") => color::BAD,
        (5, t) if !t.is_empty() => color::GOOD,
        _ => color::PLAIN,
    });
    if !mine.iter().any(|k| here(k).is_some() && k["expired"] != true) {
        outln!();
        ui::say_out(ui::Mark::Warn, "None of these is on this computer, so `telepy ssh` from here would be refused. Add its key: telepy keys add");
    }
    Ok(())
}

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

fn doctor(server: Option<&str>, token: Option<&str>) -> Result<i32> {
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
            let reachable = ui::wait("Reaching the server", || api::http_client().ok().and_then(|c| c.get(format!("{url}/api/auth/setup-status")).timeout(Duration::from_secs(10)).send().ok()).map(|r| r.status().is_success()).unwrap_or(false));
            add(SIGN_IN, passed(reachable), "server", url.clone());
            match Api::open(server, token) {
                Err(e) => add(SIGN_IN, Bad, "sign-in", format!("{e:#}")),
                Ok(api) => match ui::wait("Checking the sign-in", || api.get("/api/auth/user/profile")) {
                    Err(e) => add(SIGN_IN, Bad, "sign-in", format!("{e:#}")),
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
    if server_url.is_some() {
        // `telepy ssh` 與裝好的 ~/.ssh/telepy.conf 怎麼連 Telepy，以及現在實際走哪個 port。
        // How `telepy ssh` and the installed ~/.ssh/telepy.conf reach Telepy, and which port is in use right now.
        let env_via = std::env::var("TELEPY_SSH_VIA").ok().filter(|v| ["auto", "ssh", "web"].contains(&v.as_str()));
        let via = env_via.clone().unwrap_or_else(|| "auto".into());
        add(HERE, Good, "telepy ssh", format!("{}{}", way_in(&via), if env_via.is_some() { " (TELEPY_SSH_VIA)" } else { "" }));
        let conf = creds::home_dir().join(".ssh").join(sshcfg::INCLUDED_FILE);
        // telepy.conf（網頁或舊版裝的）與 telepy.d 裡 `config install` 寫的檔。/ telepy.conf (the web's or an older
        // install) and the files `config install` writes in telepy.d.
        let mut sources: Vec<(PathBuf, String)> = vec![(conf.clone(), std::fs::read_to_string(&conf).unwrap_or_default())];
        sources.extend(config_cmd::installed_files().into_iter().map(|(p, t, _)| (p, t)));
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
        outln!("\n{}", color::out(color::BAD, &format!("{bad} thing{} to fix (marked ✗).", if bad == 1 { "" } else { "s" })));
    }
    Ok(if bad > 0 { 1 } else { 0 })
}

// ---------------------------------------------------------------- update

/// `telepy update [--check] [--to <version>]`：下載這個平台的發行檔、對雜湊、換掉自己（`update::replace`）。
/// `telepy update [--check] [--to <version>]`: download this platform's release, check its hash, replace ourselves.
fn update_cmd(a: UpdateArgs) -> Result<i32> {
    // 一開始就由 telepy 決定 Ctrl+C 怎麼收：換檔前停下（什麼都沒動）、換檔中先換完。/ From the start telepy decides
    // what Ctrl+C does: stop before the swap (nothing changed), finish the swap first while swapping.
    update::interrupt::watch();
    let target = update::target().ok_or_else(|| anyhow!("there is no prebuilt telepy for {}-{}; build it from src/cli", std::env::consts::OS, std::env::consts::ARCH))?;
    let tag = match &a.to {
        Some(v) => {
            let v = v.trim();
            if update::parse_version(v).is_none() {
                bail!("{v} is not a version (e.g. v2.9.0)");
            }
            if v.starts_with('v') { v.to_string() } else { format!("v{v}") }
        }
        None => {
            let tag = update::latest_tag(Duration::from_secs(15)).context("find the latest release")?;
            update::write_cache(&update::Cache { checked_at: now(), latest: tag.clone() });
            tag
        }
    };
    let version = update::plain(&tag).to_string();
    let is_newer = update::newer(&tag, VERSION);
    if a.check {
        if is_newer {
            ui::say_out(ui::Mark::Warn, &format!("telepy {version} is out (you have {VERSION}): run `telepy update`."));
        } else {
            ui::say_out(ui::Mark::Ok, &format!("telepy {VERSION} is up to date (the latest release is {version})."));
        }
        return Ok(0);
    }
    if version == VERSION || (a.to.is_none() && !is_newer) {
        ui::say_out(ui::Mark::Ok, &format!("telepy {VERSION} is up to date."));
        return Ok(0);
    }
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).context("find this telepy")?;
    if let Some(how) = update::managed_by(&exe) {
        bail!("this telepy ({}) was installed with {how}", exe.display());
    }
    update::clean_leftovers(&exe);
    // 給人看時一步一行：下載並檢查 → 換上去；給腳本的那一行不變。/ For people a line a step: downloaded and checked → swapped in; the script line is unchanged.
    let human = ui::human_err();
    if human {
        // 一眼看到從哪一版到哪一版。/ From which version to which, at a glance.
        let c = color::enabled(color::Stream::Err);
        eoutln!("{} {} → {}  {}", color::paint(c, color::BOLD, "telepy"), color::paint(c, color::DIM, VERSION), color::paint(c, color::BOLD, &version), color::paint(c, color::DIM, &format!("({target})")));
    } else {
        eoutln!("Downloading telepy {version} for {target}…");
    }
    let (release, took) = ui::with_progress("Downloading", |report| update::fetch_release_with(&tag, target, report));
    let release = release?;
    let (archive, name) = (&release.archive, &release.name);
    if human {
        ui::say(ui::Mark::Ok, &format!("Downloaded {name} ({} in {})", ui::size(archive.len() as u64), ui::secs(took)));
        ui::say(ui::Mark::Ok, "Signed by a Telepy release key, and the checksum matches");
    }
    let bytes = update::extract_binary(archive, name)?;
    update::interrupt::phase(update::interrupt::SWAP);
    let reported = ui::wait("Swapping it in and starting it once", || update::replace(&exe, &bytes));
    let reported = match reported {
        Ok(r) => r,
        Err(e) => {
            update::interrupt::phase(update::interrupt::DOWNLOAD);
            if update::interrupt::pending() {
                ui::say(ui::Mark::Off, &format!("{e:#}"));
                std::process::exit(130);
            }
            return Err(e);
        }
    };
    // Windows：`telepy vpn` 用的網卡驅動跟著發行檔一起來，放在 telepy.exe 旁邊。/ Windows: the adapter driver `telepy vpn`
    // uses comes in the release archive and lives beside telepy.exe.
    if let Some(dll) = update::extract_named(archive, name, wintun::DLL) {
        if let Err(e) = wintun::install(&exe, &dll) {
            ui::say(ui::Mark::Warn, &format!("telepy was updated, but {} beside it was not ({e:#}); telepy vpn gets it again when it needs it.", wintun::DLL));
        }
    }
    ui::say_out(ui::Mark::Ok, &format!("Updated {} from {VERSION} to {version} ({reported}).", exe.display()));
    update::interrupt::phase(update::interrupt::AFTER);
    if update::interrupt::pending() {
        ui::say(ui::Mark::Off, update::interrupt::message(update::interrupt::AFTER).unwrap_or("Stopped."));
        std::process::exit(130);
    }
    if human {
        ui::hint(&format!("What's new: {}/tag/{tag}", update::releases_url()));
    }
    // 裝了 VPN 服務的話，讓它跟著換成同一版（它自己驗簽章；換不成不算更新失敗，下次 telepy vpn 會再試）。
    // With the VPN service installed, it moves to the same version (it checks the signature itself; a failure is not a
    // failed update: the next telepy vpn tries again).
    if vpn_service::user_key_path().exists() {
        match ui::wait("Bringing the Telepy VPN service to the same version", || admin::sync_service(Some((&release, &version)))) {
            Ok(()) => ui::say_out(ui::Mark::Ok, &format!("The Telepy VPN service is telepy {version} too.")),
            Err(e) => {
                ui::say(ui::Mark::Warn, &format!("The Telepy VPN service was not updated ({e:#})."));
                ui::hint("The next telepy vpn tries again; or replace it by hand: telepy vpn-service install");
            }
        }
    }
    Ok(0)
}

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
    let files = config_cmd::installed_files();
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
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).context("find this telepy")?;
    Ok(Footprint {
        known_hosts: ssh_home.join("telepy_known_hosts").exists(),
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
    })
}

/// 主機一台一列，最多這麼多列。/ Hosts get a row each, up to this many.
const HOST_ROWS: usize = 40;

/// 動手之前給人看的列表。/ The list shown before anything is done.
fn uninstall_plan(f: &Footprint, way: SshWay) -> Vec<ui::Group> {
    use ui::Mark::{Off, Ok as Stay, Warn};
    let mut ssh = ui::Group::new("SSH config");
    let has_ssh = f.conf_exists || !f.files.is_empty() || !f.carrier.is_empty() || !f.devices.is_empty() || sshcfg::has_include(&f.config) || managed::has_dir_include(&f.config, &creds::home_dir().display().to_string());
    if has_ssh {
        match way {
            // 一台一列（太多才收成一列）：每台主機會怎樣都看得到。/ One row per host (folded only when there are many), so
            // what happens to each is visible.
            SshWay::Keep => {
                for a in &f.carrier {
                    ssh.marked(Warn, a, "kept; reaches Telepy on its SSH port directly (the `telepy _carrier` hop goes)");
                }
                if f.devices.len() <= HOST_ROWS {
                    for d in &f.devices {
                        ssh.marked(Stay, d, "kept, works without telepy");
                    }
                } else {
                    ssh.marked(Stay, &format!("{} hosts", f.devices.len()), format!("kept, work without telepy: {}", uninstall::name_list(&f.devices, HOST_ROWS)));
                }
            }
            SshWay::Remove => {
                let all: Vec<String> = f.carrier.iter().chain(&f.devices).cloned().collect();
                if all.len() <= HOST_ROWS {
                    for h in &all {
                        ssh.marked(Off, h, "removed");
                    }
                } else {
                    ssh.marked(Off, &format!("{} hosts", all.len()), format!("removed: {}", uninstall::name_list(&all, HOST_ROWS)));
                }
                if f.conf_exists {
                    ssh.marked(Off, "telepy.conf", tilde(&f.ssh_home.join(sshcfg::INCLUDED_FILE)));
                }
                for (path, _, _) in &f.files {
                    ssh.marked(Off, managed::DIR, tilde(path));
                }
                if sshcfg::has_include(&f.config) || f.config.contains("# >>> telepy ") {
                    ssh.marked(Off, "config", format!("Telepy's Include and blocks leave {} (the rest stays; config.bak first)", tilde(&f.ssh_home.join("config"))));
                }
                if f.known_hosts {
                    ssh.marked(Off, "host keys", tilde(&f.ssh_home.join("telepy_known_hosts")));
                }
            }
        }
    }
    let mut here = ui::Group::new("This computer");
    if let Some((server, oauth)) = &f.signed_in {
        here.marked(Off, "sign-in", format!("{server} ({})", if *oauth { "the CLI's grant is revoked on the server" } else { "the API token keeps working until you revoke it on the API page" }));
    }
    if let Some(d) = &f.config_dir {
        here.marked(Off, "settings", tilde(d));
    }
    if let Some(d) = &f.ssh_dir {
        here.marked(Off, "working files", tilde(d));
    }
    if f.service {
        here.marked(Off, "VPN service", "the Telepy VPN service (needs admin rights)");
    }
    for (file, lines) in &f.rc {
        for (n, l) in lines {
            here.marked(Off, "shell", format!("{} line {n}: {} (backed up first)", tilde(file), l.trim()));
        }
    }
    match f.managed {
        Some(how) => here.marked(Warn, "telepy", format!("{} stays: it was installed with {how}", tilde(&f.exe))),
        None => {
            let admin = f.exe.parent().is_some_and(|d| !dir_writable(d));
            here.marked(Off, "telepy", format!("{}{}", tilde(&f.exe), if admin { " (needs admin rights)" } else { "" }))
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

/// 在終端機上問一個問題，回答案（去掉空白、小寫）。沒有終端機 = None。/ Ask on the terminal; None without one.
fn ask(question: &str) -> Option<String> {
    use std::io::{BufRead, Write};
    if !std::io::stdin().is_terminal() {
        return None;
    }
    eout!("{question}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    // 輸入結束（Ctrl-D）不是「按了 Enter」：當成沒有回答。/ The end of input (Ctrl-D) is not "pressed Enter": no answer.
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_ascii_lowercase()),
    }
}

fn uninstall_cmd(a: UninstallArgs) -> Result<i32> {
    let f = footprint()?;
    let has_ssh = f.conf_exists || !f.files.is_empty() || !f.carrier.is_empty() || !f.devices.is_empty() || sshcfg::has_include(&f.config) || managed::has_dir_include(&f.config, &creds::home_dir().display().to_string());
    let mut way = if a.purge { SshWay::Remove } else { SshWay::Keep };
    ui::eprint(&uninstall_plan(&f, way));
    if a.dry_run {
        eoutln!();
        ui::tell(color::PLAIN, &format!("Nothing was changed (--dry-run).{}", if has_ssh && !a.purge { " With --purge Telepy's hosts would leave your ssh config instead." } else { "" }));
        return Ok(0);
    }
    if !a.yes {
        if has_ssh && !a.purge {
            match ask("\nSSH config: [k] keep it working without telepy  [r] remove Telepy's hosts  (k): ").as_deref() {
                None => bail!("No terminal to ask in: run `telepy uninstall --yes` (keeps the ssh config working without telepy) or add --purge."),
                Some("r") => {
                    way = SshWay::Remove;
                    eoutln!();
                    ui::eprint(&uninstall_plan(&f, way));
                }
                _ => {}
            }
        }
        match ask("\nRemove telepy and everything listed above? [y/N] ").as_deref() {
            None => bail!("No terminal to ask in: run `telepy uninstall --yes` to go ahead."),
            Some("y") | Some("yes") => {}
            _ => {
                eoutln!("Nothing was changed.");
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
                        std::fs::write(f.ssh_home.join(format!("{}.bak", sshcfg::INCLUDED_FILE)), &f.conf)?;
                        write_owner_only(&conf_path, &kept)?;
                    }
                }
                let kept = uninstall::keep_without_telepy(&f.config);
                if kept != f.config {
                    std::fs::write(f.ssh_home.join("config.bak"), &f.config)?;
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
                ui::say(ui::Mark::Ok, &format!("Your ssh config keeps {} host(s); they reach Telepy on its SSH port now.", f.devices.len()));
            }
            SshWay::Remove => {
                let rest = uninstall::remove_telepy_blocks(&f.config);
                if rest != f.config {
                    std::fs::write(f.ssh_home.join("config.bak"), &f.config)?;
                    write_owner_only(&cfg_path, &rest)?;
                }
                for p in [conf_path, f.ssh_home.join("telepy_known_hosts")] {
                    let _ = std::fs::remove_file(p);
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
                ui::say(ui::Mark::Ok, "Telepy's hosts left your ssh config (the old file is kept as config.bak).");
            }
        }
    }
    // 2. 登出（伺服器連不上也照樣忘掉本機的）。/ Sign out (local state is forgotten even when the server can't be reached).
    if f.signed_in.is_some() {
        if let Err(e) = logout() {
            ui::say(ui::Mark::Warn, &format!("Signing out: {e:#}"));
        }
    }
    // 3. VPN 服務（要管理員權限；不成就停在這裡，telepy 還在，之後可以再跑一次）。
    // The VPN service (admin rights; on failure stop here with telepy still in place, so this can run again).
    if f.service {
        admin::remove().context("the Telepy VPN service is still installed, so telepy stays too; run telepy uninstall again")?;
    }
    // 4. shell 的補全那一行（先備份）。/ The completion line (backed up first).
    let known = completion_known();
    for (file, _) in &f.rc {
        let text = std::fs::read_to_string(file)?;
        std::fs::write(PathBuf::from(format!("{}.telepy.bak", file.display())), &text)?;
        std::fs::write(file, uninstall::without_completion_lines(&text, &known))?;
        ui::say(ui::Mark::Ok, &format!("Removed the completion line from {} (the old file is {}.telepy.bak).", tilde(file), tilde(file)));
    }
    // 5. 設定與工作檔。/ Settings and working files.
    for d in [&f.ssh_dir, &f.config_dir].into_iter().flatten() {
        std::fs::remove_dir_all(d).with_context(|| format!("remove {}", d.display()))?;
    }
    // 6. telepy 自己，最後。/ telepy itself, last.
    if let Some(how) = f.managed {
        ui::say(ui::Mark::Warn, &format!("telepy itself stays: it was installed with {how}."));
        return Ok(0);
    }
    update::clean_leftovers(&f.exe);
    remove_self(&f.exe)?;
    ui::say_out(ui::Mark::Ok, &format!("Removed telepy from {}.", tilde(&f.exe)));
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
        eoutln!("{} is in a folder only an admin can change: sudo may ask for your password.", exe.display());
        let ok = Command::new("sudo").arg("rm").arg("-f").arg(exe).status().map(|s| s.success()).unwrap_or(false);
        if !ok || exe.exists() {
            bail!("telepy is still at {}; remove it with: sudo rm {}", exe.display(), exe.display());
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let dir = exe.parent().unwrap_or(std::path::Path::new("."));
        let ours = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("telepy")).is_some_and(|d| d.eq(dir));
        let mut script = format!("ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & del /f /q \"{}\"", exe.display(), dir.join(wintun::DLL).display());
        if ours {
            script.push_str(&format!(" & rmdir \"{}\"", dir.display()));
            let ps = format!("$d = '{}'; $p = [Environment]::GetEnvironmentVariable('Path', 'User'); [Environment]::SetEnvironmentVariable('Path', (($p -split ';') | Where-Object {{ $_ -and $_ -ne $d }}) -join ';', 'User')", dir.display());
            let _ = Command::new("powershell").args(["-NoProfile", "-Command", &ps]).status();
        }
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        Command::new("cmd").args(["/c", &script]).creation_flags(DETACHED_PROCESS).spawn().context("schedule the removal of telepy.exe")?;
        Ok(())
    }
}

// ---------------------------------------------------------------- browse

fn page_line(v: &Value) -> String {
    let title = s(v, "title");
    let url = s(v, "url");
    if title.is_empty() { url.to_string() } else { format!("{title} — {url}") }
}

/// `browse ports` 的列：port、網址（不是網頁 = `-`）、它是什麼（掃描讀到的標題 / 協定，再來是「可能是網頁」這類說明）。
/// The rows of `browse ports`: port, URL (`-` when it isn't a web page), and what it is (the scan's title / protocol,
/// then how sure Telepy is).
fn port_rows(ports: &[Value]) -> Vec<Vec<String>> {
    ports
        .iter()
        .map(|p| {
            let mut what: Vec<String> = Vec::new();
            if let Some(t) = p["title"].as_str() {
                what.push(t.to_string());
            } else if let Some(proto) = p["proto"].as_str().filter(|x| !matches!(*x, "http" | "https")) {
                what.push(proto.to_string());
            }
            match s(p, "web") {
                "usual" => what.push("usually a web page".into()),
                "maybe" => what.push("may be a web page".into()),
                "no" if what.is_empty() => what.push("not a web page".into()),
                _ => {}
            }
            if p["loopback_only"] == true {
                what.push("localhost only".into());
            }
            vec![p["port"].to_string(), p["url"].as_str().unwrap_or("-").to_string(), what.join(", ")]
        })
        .collect()
}

fn browse(api: &Api, a: BrowseArgs) -> Result<()> {
    let as_json = a.json;
    let action = match (a.action, a.target) {
        (Some(action), _) => action,
        (None, Some(target)) => BrowseAction::Open { target, url: a.url },
        (None, None) => BrowseAction::Ls,
    };
    let path = |id: &str, rest: &str| format!("/api/browser/sessions/{id}{rest}");
    let out = match action {
        BrowseAction::Open { target, url } => {
            let d = dashboard(api)?;
            let (t, acct) = resolve(&d.tunnels, &target)?;
            let body = json!({ "tunnel_id": t.at("id"), "username": acct, "url": url });
            let v = api.json_timeout(Method::POST, "/api/browser/sessions", Some(&body), Some(Duration::from_secs(90)))?;
            if !as_json {
                // 終端機上把 id 寫進那句話；接到管線時（`ID=$(telepy browse …)`）照舊單獨印 id。
                // On a terminal the id is part of the sentence; into a pipe (`ID=$(telepy browse …)`) it is printed alone, as before.
                let id = s(&v, "id");
                let opened = if ui::human() {
                    format!("Opened browser {id} through {}", name_of(&t))
                } else {
                    outln!("{id}");
                    format!("Opened through {}", name_of(&t))
                };
                if let Some(page) = v.get("page").filter(|p| p.is_object()) {
                    ui::say(ui::Mark::Ok, &format!("{opened}: {}", page_line(page)));
                } else {
                    ui::say(ui::Mark::Ok, &format!("{opened}. Next: telepy browse go {id} <url>"));
                }
                if let Some(e) = v.get("navigate_error").and_then(Value::as_str) {
                    ui::say(ui::Mark::Warn, &format!("The first page did not load: {e}"));
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Ports { target } => {
            let d = dashboard(api)?;
            let (t, acct) = resolve(&d.tunnels, &target)?;
            let query = acct.as_deref().map(|a| format!("?username={}", urlencoding::encode(a))).unwrap_or_default();
            let v = api.get(&format!("/api/reverse/server/{}/remote-browser/ports{query}", t.at("id")))?;
            if !as_json {
                let list = v.at("ports").as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    if v.at("listed") == false {
                        eoutln!("{} has no tool that lists its ports (ss, netstat, lsof or PowerShell).", name_of(&t));
                    } else {
                        ui::say(ui::Mark::Off, &format!("Nothing on {} listens on localhost or every address.", name_of(&t)));
                    }
                    return Ok(());
                }
                print_table(&["PORT", "URL", "WHAT"], &port_rows(&list), plain);
                if let Some(first) = list.iter().find_map(|p| p["url"].as_str()) {
                    ui::hint(&format!("Open one through the device: telepy browse {target} {first}"));
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Ls => {
            let v = api.get("/api/browser/sessions")?;
            if !as_json {
                let list = v.as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    ui::say(ui::Mark::Off, "No open browsers.");
                    return Ok(());
                }
                let n = now();
                let rows: Vec<Vec<String>> = list.iter().map(|b| vec![s(b, "id").to_string(), s(&b["tunnel"], "name").to_string(), s(b, "username").to_string(), b["actions"].to_string(), table::ago(b["last_used_at"].as_str(), n)]).collect();
                print_table(&["ID", "TUNNEL", "ACCOUNT", "ACTIONS", "LAST USED"], &rows, plain);
                return Ok(());
            }
            v
        }
        BrowseAction::Go { id, url } => api.json_timeout(Method::POST, &path(&id, "/navigate"), Some(&json!({ "url": url })), Some(Duration::from_secs(60)))?,
        BrowseAction::Text { id, selector } => {
            let q = selector.map(|sel| format!("?selector={}", url_escape(&sel))).unwrap_or_default();
            let v = api.json_timeout(Method::GET, &path(&id, &format!("/text{q}")), None, Some(Duration::from_secs(60)))?;
            if !as_json {
                eoutln!("{}", page_line(&v));
                outln!("{}", s(&v, "text"));
                if v.at("truncated") == true {
                    eoutln!("(cut at 100,000 characters)");
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Shot { id, output } => {
            let res = api.send(Method::GET, &path(&id, "/screenshot"), None, Some(Duration::from_secs(60)))?;
            if res.status().as_u16() >= 400 {
                return Err(api::failure(res));
            }
            let page = res.headers().get("x-telepy-page-url").and_then(|v| v.to_str().ok()).map(str::to_string);
            let bytes = res.bytes().context("read the screenshot")?;
            let file = output.unwrap_or_else(|| PathBuf::from(format!("{id}.png")));
            std::fs::write(&file, &bytes).with_context(|| format!("write {}", file.display()))?;
            let v = json!({ "file": file.display().to_string(), "bytes": bytes.len(), "url": page });
            if !as_json {
                outln!("{}", file.display());
                return Ok(());
            }
            v
        }
        BrowseAction::Click { id, selector, text } => {
            if selector.is_none() && text.is_none() {
                bail!("Give a CSS selector, or --text with the visible text to click.");
            }
            api.json_timeout(Method::POST, &path(&id, "/click"), Some(&json!({ "selector": selector, "text": text })), Some(Duration::from_secs(60)))?
        }
        BrowseAction::Type { id, selector, text, enter, show } => {
            let body = json!({ "selector": selector, "text": text, "press_enter": enter, "sensitive": !show });
            api.json_timeout(Method::POST, &path(&id, "/type"), Some(&body), Some(Duration::from_secs(60)))?
        }
        BrowseAction::Close { id } => {
            api.json(Method::DELETE, &path(&id, ""), None)?;
            if !as_json {
                ui::say(ui::Mark::Ok, &format!("Closed {id}."));
                return Ok(());
            }
            json!({ "id": id, "closed": true })
        }
    };
    if as_json {
        return print_json(&out);
    }
    if let Some(c) = out.get("clicked").and_then(Value::as_str) {
        ui::say(ui::Mark::Ok, &format!("Clicked {c}."));
    }
    outln!("{}", page_line(&out));
    Ok(())
}

/// query string 用的百分比編碼（只留 unreserved）。/ Percent-encoding for a query value (unreserved kept).
pub fn url_escape(raw: &str) -> String {
    raw.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ---------------------------------------------------------------- lan

/// `<id | 位址 | 標籤>` → 主機。/ A host by id, address or label.
fn find_host<'a>(hosts: &'a [Value], raw: &str) -> Option<&'a Value> {
    hosts
        .iter()
        .find(|h| h["id"].as_i64().map(|i| i.to_string()).as_deref() == Some(raw))
        .or_else(|| hosts.iter().find(|h| s(h, "address") == raw))
        .or_else(|| hosts.iter().find(|h| s(h, "label").eq_ignore_ascii_case(raw)))
}

/// `lan ls` / `lan scan` 的表：WHAT（認出來的產品或類型）與 NOTE（裝置自己、閘道、上次掃描的變化）。裝置自己排第一、
/// 閘道第二、這次沒看到的排最後。
/// The host table, with WHAT (the recognised product or type) and NOTE (the device itself, the gateway, what the last
/// scan changed). The device itself first, the gateway second, hosts not seen last.
fn print_hosts(hosts: &[Value]) {
    let rank = |h: &Value| if h["own"] == true { 0 } else if h["gateway"] == true { 1 } else if h["missing"] == true { 3 } else { 2 };
    let mut sorted: Vec<&Value> = hosts.iter().collect();
    sorted.sort_by_key(|h| rank(h));
    let rows: Vec<Vec<String>> = sorted
        .iter()
        .map(|h| {
            let ports = h["open_ports"].as_array().map(|p| p.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")).unwrap_or_default();
            let name = [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or("").to_string();
            vec![h["id"].to_string(), s(h, "address").to_string(), name, lan_what(h), s(h, "username").to_string(), ports, s(h, "source").to_string(), lan_note(h)]
        })
        .collect();
    print_table_sparing(&["ID", "ADDRESS", "NAME", "WHAT", "LOGIN", "OPEN PORTS", "SOURCE", "NOTE"], &rows, &["SOURCE", "LOGIN"], |col, text| match col {
        3 => color::DIM,
        7 if text.contains("not seen") => color::WARN,
        7 if text.contains("new") || text.contains('+') => color::GOOD,
        7 => color::DIM,
        _ => color::PLAIN,
    });
}

/// NOTE 一格：裝置自己、閘道、上次掃描新出現 / port 開關、這次沒看到。/ The NOTE cell.
fn lan_note(h: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    if h["own"] == true {
        out.push("this device".into());
    }
    if h["gateway"] == true {
        out.push("gateway".into());
    }
    let since = &h["since_last"];
    if since["new"] == true {
        out.push("new".into());
    }
    let ports = port_changes(since);
    if !ports.is_empty() {
        out.push(ports);
    }
    if h["missing"] == true {
        out.push("not seen".into());
    }
    if h["watched"] == true {
        out.push("watched".into());
    }
    for l in h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(format!("#{l}"));
    }
    out.join(", ")
}

/// `--every` 的值 → 秒（跟後端的間隔一樣）；`off` = 0。/ An `--every` value as seconds (the server's intervals); `off` = 0.
fn parse_every(raw: &str) -> Result<i64> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "0" => Ok(0),
        "1h" | "60m" | "hourly" => Ok(3600),
        "6h" => Ok(6 * 3600),
        "12h" => Ok(12 * 3600),
        "1d" | "24h" | "daily" => Ok(86_400),
        "1w" | "7d" | "weekly" => Ok(7 * 86_400),
        other => bail!("--every takes 1h, 6h, 12h, 1d, 1w or off (not '{other}')."),
    }
}

fn every_words(secs: i64) -> String {
    match secs {
        3600 => "every hour".into(),
        86_400 => "every day".into(),
        604_800 => "every week".into(),
        s if s % 3600 == 0 => format!("every {} hours", s / 3600),
        s => format!("every {s} s"),
    }
}

/// 排程的一行（沒有 = None）。/ The schedule as one line (None when there is none).
fn lan_schedule_line(sched: &Value, off: chrono::FixedOffset) -> Option<String> {
    let every = sched["every_secs"].as_i64()?;
    let when = |k: &str| chrono::DateTime::parse_from_rfc3339(s(sched, k)).ok().map(|t| t.with_timezone(&off).format("%Y-%m-%d %H:%M").to_string());
    let mut line = format!("Rescans {}, next {}", every_words(every), when("next_at").unwrap_or_else(|| "-".into()));
    if !s(sched, "by").is_empty() {
        line.push_str(&format!(" (set by {})", s(sched, "by")));
    }
    line.push('.');
    if !s(sched, "last_error").is_empty() {
        line.push_str(&format!(" The last run failed: {}", s(sched, "last_error")));
    }
    Some(line)
}

/// 等掃描（或檢查）結束，一路印進度。/ Wait for a scan or check to end, printing progress.
fn wait_lan(api: &Api, id: i64, quiet: bool) -> Result<Value> {
    let (mut last, started) = (String::new(), std::time::Instant::now());
    loop {
        let st = api.get(&format!("/api/reverse/server/{id}/lan/scan"))?;
        let phase = s(&st, "phase").to_string();
        let line = lan_scan_line(&st);
        if line != last && !quiet {
            eoutln!("{line}");
            last = line;
        }
        if phase == "done" || phase == "failed" {
            return Ok(st);
        }
        if started.elapsed() > std::time::Duration::from_secs(600) {
            bail!("The scan is still running after 10 minutes; check the web app's Network page.");
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

/// `{opened, closed}` → `+443 -80`。/ Opened and closed ports as `+443 -80`.
fn port_changes(v: &Value) -> String {
    let list = |k: &str, sign: char| v[k].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|p| format!("{sign}{p}")).collect::<Vec<_>>();
    [list("opened", '+'), list("closed", '-')].concat().join(" ")
}

/// 一串位址，最多列 8 個。/ A list of addresses, at most 8 shown.
fn some_addresses(v: &Value) -> String {
    let all: Vec<&str> = v.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let shown = all.iter().take(8).copied().collect::<Vec<_>>().join(", ");
    if all.len() > 8 {
        format!("{shown} +{} more", all.len().saturating_sub(8))
    } else {
        shown
    }
}

/// 跟前一次掃描比的一行（`changes` 是 null = 還沒比過，回 None）。/ What the last scan changed, as one line (None without data).
fn lan_changes_line(c: &Value) -> Option<String> {
    if !c.is_object() {
        return None;
    }
    let count = |k: &str| c[k].as_array().map_or(0, Vec::len);
    let mut parts = Vec::new();
    if count("new") > 0 {
        parts.push(format!("{} new ({})", count("new"), some_addresses(&c["new"])));
    }
    if count("gone") > 0 {
        parts.push(format!("{} not seen ({})", count("gone"), some_addresses(&c["gone"])));
    }
    let changed: Vec<String> = c["changed"].as_array().into_iter().flatten().map(|x| format!("{} {}", s(x, "address"), port_changes(x))).collect();
    if !changed.is_empty() {
        let shown = changed.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        parts.push(format!("ports changed on {} ({shown}{})", changed.len(), if changed.len() > 8 { ", …" } else { "" }));
    }
    Some(if parts.is_empty() { "Nothing changed since the previous scan.".into() } else { format!("Since the previous scan: {}.", parts.join("; ")) })
}

/// `lan ls` 上面那一行：上次什麼時候、掃了哪些網段、閘道是誰。/ The line above `lan ls`: when, which networks, the gateway.
fn lan_meta_line(lan: &Value, off: chrono::FixedOffset) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(s(lan, "scanned_at")).ok()?;
    let nets = lan["networks"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut line = format!("Last scan {} of {}", at.with_timezone(&off).format("%Y-%m-%d %H:%M"), if nets.is_empty() { "-" } else { &nets });
    if !s(lan, "gateway").is_empty() {
        line.push_str(&format!(", gateway {}", s(lan, "gateway")));
    }
    line.push('.');
    Some(line)
}

/// 「這台是什麼」一格：產品（· 系統）、只有類型時是類型。/ The WHAT cell: product (· OS), else the type.
fn lan_what(h: &Value) -> String {
    let id = &h["identity"];
    let (product, kind, os) = (s(id, "product"), s(id, "kind"), s(id, "os"));
    match (product.is_empty(), os.is_empty()) {
        (false, false) if !product.to_ascii_lowercase().contains(&os.to_ascii_lowercase()) => format!("{product} · {os}"),
        (false, _) => product.to_string(),
        (true, false) => format!("{kind} · {os}"),
        (true, true) => kind.to_string(),
    }
}

/// 掃描進度的一行（只在變了才印）。/ One progress line (printed when it changes).
fn lan_scan_line(st: &Value) -> String {
    let phase = s(st, "phase");
    let (n, total, found) = (st["probed"].as_u64().unwrap_or(0), st["total"].as_u64().unwrap_or(0), st["hosts_found"].as_u64().unwrap_or(0));
    let nets = st["networks"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    match phase {
        "connecting" => "Connecting to the device…".into(),
        "networks" => "Finding the device's networks…".into(),
        "discovery" => format!("Looking for machines on {nets} ({n}/{total})"),
        "ports" => format!("Checking ports on {found} machine(s)"),
        "identify" => format!("Recognising web pages ({n}/{total})"),
        "names" => "Looking up names…".into(),
        "self" => "Listing what the device itself listens on…".into(),
        "done" if s(st, "trigger") == "check" => "Done.".into(),
        "done" => format!("Done: {found} machine(s)."),
        other => other.to_string(),
    }
}

/// `lan show` 的內容。/ The lines of `lan show`.
/// `lan os` 的結果：猜的系統與信心、每條線索（重的在前）、矛盾、nmap 的狀況。/ The OS check, clue by clue.
/// `lan os` 給人看的排版：結論一句（記號照把握程度），線索一項一行、照份量排（沒算進去的淡色），最後是淡色的補充。
/// 記號只用 ✓ ! - ：給腳本那邊的「•」「·」在有些終端機是兩格寬。
/// `lan os` laid out for people: the verdict as one sentence (its mark follows the confidence), a line per clue by
/// weight (the ones that did not count dim), then the notes, dim. Only ✓ ! - as marks: the script format's "•" and "·"
/// are two cells wide in some terminals.
fn os_human(os: &Value, width: usize, colour: bool) -> String {
    let conf = s(os, "confidence");
    let head = match (s(os, "name"), s(os, "family")) {
        ("", "") => "Nothing conclusive.".to_string(),
        ("", f) => format!("Probably a {f} system ({conf} confidence)."),
        (n, _) => format!("{n} ({conf} confidence)"),
    };
    let mark = match conf {
        "high" => ui::Mark::Ok,
        "medium" => ui::Mark::Warn,
        _ => ui::Mark::Off,
    };
    let mut out = ui::said(mark, &head, width, colour);
    let mut ev: Vec<&Value> = os["evidence"].as_array().into_iter().flatten().collect();
    ev.sort_by_key(|e| std::cmp::Reverse(e["weight"].as_u64().unwrap_or(0)));
    let mut clues = ui::Group::new("Clues");
    for e in ev {
        let row = clues.marked(ui::Mark::Off, "", s(e, "text"));
        if e["weight"].as_u64().unwrap_or(0) == 0 {
            row.styled(color::DIM);
        }
    }
    if !clues.rows.is_empty() {
        out.push('\n');
        out.push_str(&ui::render_to(&[clues], colour, width));
    }
    let conflict: Vec<&str> = os["conflict"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !conflict.is_empty() {
        out.push_str(&ui::hinted(&format!("Some clues point to {} instead.", conflict.join(", ")), width, colour));
    }
    out.push_str(&ui::hinted(
        match s(os, "nmap") {
            "ran" => "nmap -O ran on the device.",
            "unprivileged" => "nmap is on the device but needs root (or passwordless sudo) for -O.",
            "windows" => "A Windows device: only its ping was used.",
            _ => "No nmap on the device (install it there for a stronger guess).",
        },
        width,
        colour,
    ));
    out
}

fn os_lines(os: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let conf = s(os, "confidence");
    let head = match (s(os, "name"), s(os, "family")) {
        ("", "") => "Nothing conclusive.".to_string(),
        ("", f) => format!("Probably a {f} system ({conf} confidence)."),
        (n, _) => format!("{n} ({conf} confidence)"),
    };
    let style = match conf {
        "high" => color::GOOD,
        "medium" => color::WARN,
        _ => color::DIM,
    };
    out.push(color::out(style, &head));
    let mut ev: Vec<&Value> = os["evidence"].as_array().into_iter().flatten().collect();
    ev.sort_by_key(|e| std::cmp::Reverse(e["weight"].as_u64().unwrap_or(0)));
    for e in ev {
        let mark = if e["weight"].as_u64().unwrap_or(0) == 0 { "·" } else { "•" };
        out.push(format!("  {mark} {}", s(e, "text")));
    }
    let conflict: Vec<&str> = os["conflict"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !conflict.is_empty() {
        out.push(format!("  some clues point to {} instead", conflict.join(", ")));
    }
    out.push(match s(os, "nmap") {
        "ran" => "  nmap -O ran on the device.".to_string(),
        "unprivileged" => "  nmap is on the device but needs root (or passwordless sudo) for -O.".to_string(),
        "windows" => "  a Windows device: only its ping was used.".to_string(),
        _ => "  no nmap on the device (install it there for a stronger guess).".to_string(),
    });
    out
}

/// `lan show` / `lan edit` 給人看的排版：位址與名稱當標題，底下是對齊的「它是什麼 / 標籤 / 備註 / 掃描看到的變化」，
/// 每個 port 一列放在自己的一組。內容跟 [`lan_show_lines`]（給腳本的格式）一樣，只是擺法不同。
/// `lan show` / `lan edit` laid out for people: the address and name as the heading, then aligned rows for what it is,
/// its labels, the note and what the scans saw, and a group of its own with a row per port. The same facts as
/// [`lan_show_lines`] (the script format), placed differently.
fn lan_show_groups(h: &Value) -> Vec<ui::Group> {
    let name = [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or("");
    let mut g = ui::Group::new(format!("{}  {name}", s(h, "address")).trim_end());
    let what = lan_what(h);
    if !what.is_empty() {
        let by = h.at("identity").at("by");
        let from = format!("{} {}", s(by, "source"), s(by, "text"));
        let row = g.row("is", what);
        if !from.trim().is_empty() {
            row.hint(format!("from {}", from.trim()));
        }
    }
    if h["os_check"].is_object() {
        let os = &h["os_check"];
        let system = [s(os, "name"), s(os, "family")].into_iter().find(|x| !x.is_empty()).unwrap_or("unknown");
        g.row("os", system).hint(format!("{} confidence, checked {} by {}", s(os, "confidence"), s(os, "at"), s(os, "by")));
    }
    if !s(h, "vendor").is_empty() {
        g.row("vendor", s(h, "vendor"));
    }
    let labels: Vec<&str> = h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !labels.is_empty() {
        g.row("labels", labels.join(", "));
    }
    for line in s(h, "notes").lines() {
        g.row("note", line);
    }
    if h["own"] == true {
        g.row("role", "this device: what the device itself listens on (reached at localhost on it)");
    }
    if h["gateway"] == true {
        g.row("role", "the device's default gateway");
    }
    if h.at("since_last").at("new") == true {
        g.row("last scan", "new");
    }
    let ports = port_changes(&h["since_last"]);
    if !ports.is_empty() {
        g.row("last scan", format!("ports since the previous scan: {ports}"));
    }
    if h["missing"] == true {
        g.row("last scan", format!("not seen (last seen {})", s(h, "last_seen"))).styled(color::WARN);
    }
    if h["watched"] == true {
        g.row("watch", "you are told when a scan finds it gone, back or with other ports");
    }
    let via: Vec<&str> = h["also_via"].as_array().into_iter().flatten().map(|v| s(v, "tunnel_name")).filter(|n| !n.is_empty()).collect();
    if !via.is_empty() {
        g.row("also via", via.join(", "));
    }
    for w in h["web"].as_array().into_iter().flatten() {
        g.row("web", s(w, "url"));
    }
    let mut ports = ui::Group::new("Ports");
    for svc in h["services"].as_array().into_iter().flatten() {
        let mut parts = Vec::new();
        if let Some(st) = svc["status"].as_u64() {
            parts.push(st.to_string());
        }
        for k in ["title", "server", "realm", "banner"] {
            if !s(svc, k).is_empty() {
                parts.push(format!("{k}: {}", s(svc, k)));
            }
        }
        if let Some(c) = svc.get("cert").filter(|c| c.is_object()) {
            parts.push(format!("cert: {}{}", s(c, "subject"), if c["self_signed"].as_bool() == Some(true) { " (self-signed)" } else { "" }));
        }
        ports.row(&format!("{}/{}", svc["port"], s(svc, "proto")), parts.join("  "));
    }
    vec![g, ports]
}

/// 印一台區網主機：給人看是分組的排版，給腳本是原本的那幾行。/ Print one LAN host: the grouped layout for people, the lines as they were for scripts.
fn print_lan_host(h: &Value) {
    if ui::human() {
        ui::print(&lan_show_groups(h));
    } else {
        for line in lan_show_lines(h) {
            outln!("{line}");
        }
    }
}

fn lan_show_lines(h: &Value) -> Vec<String> {
    let mut out = vec![format!("{}  {}", s(h, "address"), [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or(""))];
    if h["own"] == true {
        out.push("  this device: what the device itself listens on (reached at localhost on it)".into());
    }
    if h["gateway"] == true {
        out.push("  the device's default gateway".into());
    }
    if h.at("since_last").at("new") == true {
        out.push("  new in the last scan".into());
    }
    let ports = port_changes(&h["since_last"]);
    if !ports.is_empty() {
        out.push(format!("  ports since the previous scan: {ports}"));
    }
    if h["missing"] == true {
        out.push(format!("  not seen in the last scan (last seen {})", s(h, "last_seen")));
    }
    if h["watched"] == true {
        out.push("  you watch it (told when a scan finds it gone, back or with other ports)".into());
    }
    // 公網 IP 相同的其他裝置也列了這台機器：另一條路。/ Other devices behind the same public IP list it too: other ways in.
    let via: Vec<&str> = h["also_via"].as_array().into_iter().flatten().map(|v| s(v, "tunnel_name")).filter(|n| !n.is_empty()).collect();
    if !via.is_empty() {
        out.push(format!("  also reachable through: {}", via.join(", ")));
    }
    let labels: Vec<&str> = h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !labels.is_empty() {
        out.push(format!("  labels: {}", labels.join(", ")));
    }
    if !s(h, "notes").is_empty() {
        for (i, line) in s(h, "notes").lines().enumerate() {
            out.push(format!("  {}{line}", if i == 0 { "note: " } else { "      " }));
        }
    }
    if h["os_check"].is_object() {
        let os = &h["os_check"];
        let what = [s(os, "name"), s(os, "family")].into_iter().find(|x| !x.is_empty()).unwrap_or("unknown");
        out.push(format!("  os: {what} ({} confidence, checked {} by {})", s(os, "confidence"), s(os, "at"), s(os, "by")));
    }
    let what = lan_what(h);
    if !what.is_empty() {
        let by = h.at("identity").at("by");
        out.push(format!("  is: {what}  (from {} {})", s(by, "source"), s(by, "text")).trim_end().to_string());
    }
    if !s(h, "vendor").is_empty() {
        out.push(format!("  vendor: {}", s(h, "vendor")));
    }
    for w in h["web"].as_array().into_iter().flatten() {
        out.push(format!("  web: {}", s(w, "url")));
    }
    for svc in h["services"].as_array().into_iter().flatten() {
        let mut parts = vec![format!("{}/{}", svc["port"], s(svc, "proto"))];
        if let Some(st) = svc["status"].as_u64() {
            parts.push(st.to_string());
        }
        for k in ["title", "server", "realm", "banner"] {
            if !s(svc, k).is_empty() {
                parts.push(format!("{k}: {}", s(svc, k)));
            }
        }
        if let Some(c) = svc.get("cert").filter(|c| c.is_object()) {
            let mut cert = format!("cert: {}", s(c, "subject"));
            if c["self_signed"].as_bool() == Some(true) {
                cert.push_str(" (self-signed)");
            }
            parts.push(cert);
        }
        out.push(format!("  {}", parts.join("  ")));
    }
    out
}

fn ipv4(s: &str) -> Option<u32> {
    s.trim().parse::<std::net::Ipv4Addr>().ok().map(u32::from)
}

/// 一塊 /24：起點、屬於網段的那一段、網路 / 廣播位址、標題、是不是從主機推出來的。/ One /24 block of the map.
struct MapBlock {
    base: u32,
    from: u32,
    to: u32,
    edges: Vec<u32>,
    label: String,
}

/// 跟網頁 `lib/ipMap.ts` 一樣切：掃描的網段（大的切成 /24、小的只畫它那段），沒有就用主機位址的 /24；最多 8 塊。
/// Cut like the web's `lib/ipMap.ts`: the scanned networks, else the hosts' /24s; at most 8 blocks.
fn map_blocks(networks: &[String], host_ips: &[u32]) -> Vec<MapBlock> {
    let mut out: Vec<MapBlock> = Vec::new();
    for c in networks {
        let Some((ip, prefix)) = c.split_once('/').and_then(|(ip, p)| Some((ipv4(ip)?, p.parse::<u32>().ok().filter(|p| *p <= 32)?))) else { continue };
        let mask = if prefix == 0 { 0 } else { u32::MAX << 32u32.saturating_sub(prefix) };
        let net = ip & mask;
        let last = net | !mask;
        let edges: Vec<u32> = if prefix <= 30 { vec![net, last] } else { vec![] };
        let mut start = net;
        while start <= last && out.len() < 8 {
            let base = start & 0xffff_ff00;
            let end = last.min(base.saturating_add(255));
            let label = if prefix >= 24 { c.clone() } else { format!("{}/24", std::net::Ipv4Addr::from(base)) };
            match out.iter_mut().find(|b| b.base == base) {
                Some(b) => {
                    b.from = b.from.min(start.saturating_sub(base));
                    b.to = b.to.max(end.saturating_sub(base));
                    b.edges.extend(edges.iter().filter(|e| **e >= base && **e <= base.saturating_add(255)));
                }
                None => out.push(MapBlock { base, from: start.saturating_sub(base), to: end.saturating_sub(base), edges: edges.iter().copied().filter(|e| *e >= base && *e <= base.saturating_add(255)).collect(), label }),
            }
            match base.checked_add(256) {
                Some(n) => start = n,
                None => break,
            }
        }
    }
    if out.is_empty() {
        for ip in host_ips {
            let base = ip & 0xffff_ff00;
            if out.len() < 8 && !out.iter().any(|b| b.base == base) {
                out.push(MapBlock { base, from: 0, to: 255, edges: vec![], label: format!("{}/24", std::net::Ipv4Addr::from(base)) });
            }
        }
    }
    out.sort_by_key(|b| b.base);
    out
}

/// `lan map` 的文字地圖：每塊 /24 一個標題加 16 列，每列 16 格（`#` 主機、`G` 閘道、`D` 裝置自己、`x` 這次沒看到、
/// `-` 網路 / 廣播位址、`.` 空著），最後一行圖例。`paint` 給顏色（測試裡不上色）。
/// The text map of `lan map`: per /24 a heading and 16 rows of 16 cells, then a legend. `paint` colours the marks.
fn lan_map_lines(networks: &[String], hosts: &[Value], device_ips: &[String], paint: &dyn Fn(char) -> String) -> Vec<String> {
    let host_at: Vec<(u32, &Value)> = hosts.iter().filter(|h| h["own"] != true && s(h, "source") != "self").filter_map(|h| Some((ipv4(s(h, "address"))?, h))).collect();
    let device: Vec<u32> = device_ips.iter().filter_map(|ip| ipv4(ip)).collect();
    let blocks = map_blocks(networks, &host_at.iter().map(|(ip, _)| *ip).collect::<Vec<_>>());
    let mut out = Vec::new();
    if blocks.is_empty() {
        out.push("No scanned network or LAN hosts yet.".to_string());
        return out;
    }
    for b in &blocks {
        let mut rows = Vec::new();
        let (mut used, mut free) = (0i32, 0i32);
        for row in 0..16u32 {
            let mut line = format!("{:>5} ", format!(".{}", row.saturating_mul(16)));
            for col in 0..16u32 {
                let i = row.saturating_mul(16).saturating_add(col);
                let ip = b.base.saturating_add(i);
                let mark = if i < b.from || i > b.to {
                    ' '
                } else if device.contains(&ip) {
                    'D'
                } else if let Some((_, h)) = host_at.iter().find(|(a, _)| *a == ip) {
                    used = used.saturating_add(1);
                    if h["gateway"] == true {
                        'G'
                    } else if h["missing"] == true {
                        'x'
                    } else {
                        '#'
                    }
                } else if b.edges.contains(&ip) {
                    '-'
                } else {
                    free = free.saturating_add(1);
                    '.'
                };
                line.push_str(&paint(mark));
                line.push(' ');
            }
            rows.push(line.trim_end().to_string());
        }
        out.push(format!("{}  {used} used, {free} free", b.label));
        out.extend(rows);
        out.push(String::new());
    }
    out.push("# host  G gateway  D this device  x not seen this time  - network / broadcast  . free".into());
    out
}

fn lan(api: &Api, a: LanArgs) -> Result<()> {
    let d = dashboard(api)?;
    let tunnel_of = |raw: &str| find_tunnel(&d.tunnels, raw).cloned().ok_or_else(|| anyhow!("No tunnel called '{raw}'."));
    match a.action {
        LanAction::Ls { tunnel, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&Value::Array(hosts));
            }
            if hosts.is_empty() {
                ui::say(ui::Mark::Off, &format!("No LAN hosts on {} yet. Scan in the web app (Network page) or add one: telepy lan add {} <address>", name_of(&t), name_of(&t)));
                return Ok(());
            }
            // 表格上面的兩行背景資訊：給人看時淡色、照寬度折行。/ The two lines of background above the table: dim and wrapped for people.
            let quiet = if ui::human_err() { color::DIM } else { color::PLAIN };
            if let Some(line) = lan_meta_line(v.at("lan"), local_offset()) {
                ui::tell(quiet, &line);
            }
            if let Some(line) = lan_schedule_line(v.at("schedule"), local_offset()) {
                ui::tell(quiet, &line);
            }
            print_hosts(&hosts);
        }
        LanAction::Scan { tunnel, subnets, ports, no_identify, account, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let mut body = json!({ "identify": !no_identify });
            if !subnets.is_empty() {
                body.put("subnets", json!(subnets));
            }
            if !ports.is_empty() {
                body.put("ports", json!(ports));
            }
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            api.json(Method::POST, &format!("/api/reverse/server/{id}/lan/scan"), Some(&body))?;
            let st = wait_lan(api, id, as_json)?;
            if s(&st, "phase") == "failed" {
                bail!("The scan failed: {}", s(&st, "error"));
            }
            let v = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&json!({ "scan": st, "hosts": hosts, "lan": v.at("lan") }));
            }
            print_hosts(&hosts);
            if let Some(line) = lan_changes_line(st.at("changes")) {
                ui::tell(color::PLAIN, &line);
            }
        }
        LanAction::Check { tunnel, host, ports, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let v = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            let hid = h["id"].as_i64().unwrap_or_default();
            let mut body = json!({});
            if !ports.is_empty() {
                body.put("ports", json!(ports));
            }
            api.json(Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{hid}/check"), Some(&body))?;
            let st = wait_lan(api, id, as_json)?;
            if s(&st, "phase") == "failed" {
                bail!("The check failed: {}", s(&st, "error"));
            }
            let v = api.get(&format!("/api/reverse/server/{id}/lan/hosts"))?;
            let now = v.at("hosts").as_array().and_then(|a| a.iter().find(|x| x.at("id").as_i64() == Some(hid)).cloned()).unwrap_or(Value::Null);
            if as_json {
                return print_json(&json!({ "scan": st, "host": now }));
            }
            let answered = st.at("hosts_found").as_u64().unwrap_or(0) > 0;
            let ports = now.at("open_ports").as_array().map(|p| p.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            if answered {
                ui::say_out(ui::Mark::Ok, &format!("{} answered: ports {}.", s(&now, "address"), if ports.is_empty() { "-" } else { &ports }));
            } else {
                ui::say_out(ui::Mark::Off, &format!("{} didn't answer on any of the ports tried.", s(h, "address")));
            }
            if let Some(line) = lan_changes_line(st.at("changes")).filter(|_| answered) {
                ui::tell(color::PLAIN, &line);
            }
        }
        LanAction::Schedule { tunnel, every, subnets, ports, no_identify, account, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let path = format!("/api/reverse/server/{id}/lan/schedule");
            let shown = match every.as_deref().map(parse_every).transpose()? {
                None => api.get(&path)?,
                Some(0) => {
                    api.json(Method::DELETE, &path, None)?;
                    ui::say(ui::Mark::Ok, &format!("Stopped the rescans of {}.", name_of(&t)));
                    Value::Null
                }
                Some(secs) => {
                    let mut body = json!({ "every_secs": secs, "identify": !no_identify });
                    if !subnets.is_empty() {
                        body.put("subnets", json!(subnets));
                    }
                    if !ports.is_empty() {
                        body.put("ports", json!(ports));
                    }
                    if let Some(a) = &account {
                        body.put("username", json!(a));
                    }
                    api.json(Method::PUT, &path, Some(&body))?
                }
            };
            if as_json {
                return print_json(&shown);
            }
            match lan_schedule_line(&shown, local_offset()) {
                Some(line) => ui::say_out(ui::Mark::Ok, &line),
                None if every.is_none() => ui::say_out(ui::Mark::Off, &format!("No scheduled rescan for {}. Set one with: telepy lan schedule {} --every 6h", name_of(&t), name_of(&t))),
                None => {}
            }
        }
        LanAction::Map { tunnel } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let networks: Vec<String> = v.at("lan").at("networks").as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let device: Vec<String> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|a| a.at("ip").as_str()).map(str::to_string).collect();
            let paint = |c: char| {
                let style = match c {
                    'G' => color::BOLD,
                    'D' => color::GOOD,
                    'x' => color::WARN,
                    '.' | '-' => color::DIM,
                    _ => color::PLAIN,
                };
                color::out(style, &c.to_string())
            };
            let lines = lan_map_lines(&networks, &hosts, &device, &paint);
            for (i, line) in lines.iter().enumerate() {
                // 最後一行是圖例：給人看時淡色，放不下就在兩個項目之間折。/ The last line is the legend: dim for people, and broken between two items when it does not fit.
                if ui::human() && i.saturating_add(1) == lines.len() {
                    for l in ui::wrap_items(&line.split("  ").collect::<Vec<_>>(), "  ", ui::prose_width(color::Stream::Out)) {
                        outln!("{}", color::out(color::DIM, &l));
                    }
                } else {
                    outln!("{line}");
                }
            }
        }
        LanAction::Wake { tunnel, host, account } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            let mut body = json!({});
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            let r = api.json(Method::POST, &format!("/api/reverse/server/{}/lan/hosts/{}/wake", t.at("id"), h.at("id")), Some(&body))?;
            let to = if s(&r, "broadcast").is_empty() { String::new() } else { format!(" to {}", s(&r, "broadcast")) };
            ui::say_out(ui::Mark::Ok, &format!("Sent a wake-up packet for {} ({}){to} with {}.", s(h, "address"), s(&r, "mac"), s(&r, "tool")));
            ui::hint(&format!("It usually takes 10–60 s to start. Then: telepy lan check {} {}", name_of(&t), s(h, "address")));
        }
        LanAction::Os { tunnel, host, smb_port, account, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            let mut body = json!({});
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            if let Some(p) = smb_port {
                body.put("smb_port", json!(p));
            }
            eoutln!("{}", color::err(color::DIM, &format!("Asking {} through {}…", s(h, "address"), name_of(&t))));
            let r = api.json_timeout(Method::POST, &format!("/api/reverse/server/{}/lan/hosts/{}/os", t.at("id"), h.at("id")), Some(&body), Some(Duration::from_secs(150)))?;
            if as_json {
                return print_json(r.at("os_check"));
            }
            if ui::human() {
                out!("{}", os_human(r.at("os_check"), ui::prose_width(color::Stream::Out), color::enabled(color::Stream::Out)));
            } else {
                for line in os_lines(r.at("os_check")) {
                    outln!("{line}");
                }
            }
        }
        LanAction::Edit { tunnel, host, label, user, port, labels, note } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            let mut body = json!({});
            if let Some(x) = label {
                body.put("label", json!(x));
            }
            if let Some(x) = user {
                body.put("username", json!(x));
            }
            if let Some(x) = port {
                body.put("ssh_port", json!(x));
            }
            if let Some(x) = labels {
                body.put("labels", json!(x.split(',').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>()));
            }
            if let Some(x) = note {
                body.put("notes", json!(x));
            }
            if body.as_object().is_some_and(|o| o.is_empty()) {
                bail!("Nothing to change: give --label, --user, --port, --labels or --note.");
            }
            let r = api.json(Method::PATCH, &format!("/api/reverse/server/{}/lan/hosts/{}", t.at("id"), h.at("id")), Some(&body))?;
            print_lan_host(&r);
        }
        LanAction::Watch { tunnel, host, off } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            let method = if off { Method::DELETE } else { Method::PUT };
            api.json(method, &format!("/api/reverse/server/{}/lan/hosts/{}/watch", t.at("id"), h.at("id")), None)?;
            if off {
                ui::say(ui::Mark::Ok, &format!("No longer watching {}.", s(h, "address")));
            } else {
                ui::say(ui::Mark::Ok, &format!("Watching {}: you'll be told when a scan finds it gone, back or with other ports.", s(h, "address")));
            }
        }
        LanAction::Show { tunnel, host, json: as_json } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            if as_json {
                return print_json(h);
            }
            print_lan_host(h);
        }
        LanAction::Add { tunnel, address, label, user, port } => {
            let t = tunnel_of(&tunnel)?;
            let body = json!({ "address": address, "label": label, "username": user, "ssh_port": port });
            let h = api.json(Method::POST, &format!("/api/reverse/server/{}/lan/hosts", t.at("id")), Some(&body))?;
            // 終端機上把 id 寫進那句話；接到管線時（`ID=$(telepy lan add …)`）照舊單獨印 id。
            // On a terminal the id is part of the sentence; into a pipe (`ID=$(telepy lan add …)`) it is printed alone, as before.
            if ui::human() {
                ui::say(ui::Mark::Ok, &format!("Added {} behind {} (host {}).", s(&h, "address"), name_of(&t), h.at("id")));
            } else {
                outln!("{}", h.at("id"));
                ui::say(ui::Mark::Ok, &format!("Added {} behind {}.", s(&h, "address"), name_of(&t)));
            }
        }
        LanAction::Rm { tunnel, host } => {
            let t = tunnel_of(&tunnel)?;
            let v = api.get(&format!("/api/reverse/server/{}/lan/hosts", t.at("id")))?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let h = find_host(&hosts, &host).ok_or_else(|| anyhow!("No host '{host}' behind {}.", name_of(&t)))?;
            api.json(Method::DELETE, &format!("/api/reverse/server/{}/lan/hosts/{}", t.at("id"), h.at("id")), None)?;
            ui::say(ui::Mark::Ok, &format!("Removed {} from {}.", s(h, "address"), name_of(&t)));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- api tokens / activity

/// 本機時區（這一刻的位移）。/ This machine's UTC offset right now.
fn local_offset() -> chrono::FixedOffset {
    *chrono::Local::now().offset()
}

fn api_cmd(api: &Api, a: ApiArgs) -> Result<()> {
    match a.action {
        ApiAction::Tokens { json: as_json } => {
            let list = api.get("/api/auth/tokens")?.as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&Value::Array(list));
            }
            if list.is_empty() {
                ui::say(ui::Mark::Off, "No API tokens. Create one on the web app's API page.");
                return Ok(());
            }
            let (n, off) = (now(), local_offset());
            let rows: Vec<Vec<String>> = list.iter().map(|t| activity::token_row(t, n, off)).collect();
            print_table(activity::TOKEN_HEADERS, &rows, |col, text| match (activity::TOKEN_HEADERS.get(col).copied().unwrap_or_default(), text) {
                ("STATE", "active") => color::GOOD,
                ("STATE", _) => color::DIM,
                ("ERRORS 7D", n) if n != "0" => color::WARN,
                _ => color::PLAIN,
            });
            Ok(())
        }
        ApiAction::Activity(a) => api_activity(api, &a),
    }
}

/// 管理員才能看全站：把 403 admin_only 說清楚。/ Say plainly that the admin view needs an admin.
fn admin_only(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<api::HttpError>() {
        Some(h) if h.status == 403 && h.body.at("code") == "admin_only" => anyhow!("Only admins can see other people's API activity. Leave out --all / --user to see your own."),
        _ => e,
    }
}

/// 一頁一頁往前翻（`before`），直到夠 `limit` 列、比 `since` 舊、或沒有了。`skip` 的列不算數。
/// Page back with `before` until `limit` rows, a row older than `since`, or the end. Rows `skip` hides don't count.
fn fetch_calls(api: &Api, f: &activity::Filters, limit: usize, since: Option<i64>, skip: impl Fn(&Value) -> bool) -> Result<Vec<Value>> {
    let mut out: Vec<Value> = Vec::new();
    let mut before: Option<i64> = None;
    loop {
        let want = limit.saturating_sub(out.len()).clamp(1, activity::PAGE_MAX);
        let v = api.get(&activity::query(f, want, before)).map_err(admin_only)?;
        let rows = v.at("calls").as_array().cloned().unwrap_or_default();
        for r in &rows {
            if since.is_some_and(|s| activity::call_time(r).is_some_and(|t| t < s)) {
                return Ok(out);
            }
            if skip(r) {
                continue;
            }
            out.push(r.clone());
            if out.len() >= limit {
                return Ok(out);
            }
        }
        match rows.last().and_then(|r| r["id"].as_i64()) {
            Some(last) if v.at("has_more").as_bool() == Some(true) => before = Some(last),
            _ => return Ok(out),
        }
    }
}

fn api_activity(api: &Api, a: &ActivityArgs) -> Result<()> {
    let mut f = activity::Filters { all: a.all || a.user.is_some(), status: a.status.clone(), method: a.method.clone(), ..Default::default() };
    if let Some(u) = &a.user {
        activity::user_filter(u, &mut f);
    }
    if let Some(t) = &a.api_token {
        let tokens = api.get("/api/auth/tokens")?.as_array().cloned().unwrap_or_default();
        f.token_id = Some(activity::find_token(&tokens, t).map_err(|e| anyhow!(e))?);
    }
    let since = a.since.as_deref().map(|s| activity::parse_since(s, now())).transpose().map_err(|e| anyhow!(e))?;
    let show_user = f.all;
    let off = local_offset();
    if !a.follow {
        let rows = fetch_calls(api, &f, a.limit as usize, since, |_| false)?;
        if a.json {
            return print_json(&Value::Array(rows));
        }
        if rows.is_empty() {
            ui::say(ui::Mark::Off, &format!("No API calls{}.", if f == (activity::Filters { all: f.all, ..Default::default() }) && since.is_none() { "" } else { " match" }));
            return Ok(());
        }
        let cells: Vec<Vec<String>> = rows.iter().map(|c| activity::row(c, off, show_user)).collect();
        let headers = activity::headers(show_user);
        // 很多列的清單：視窗窄時先不印位址、花了多久、哪個 token，路由才看得完整。/ A list with many rows: a narrow window goes without the address, the duration and the token first, so the route stays readable.
        print_table_sparing(&headers, &cells, &["IP", "DURATION", "TOKEN"], |col, text| if headers.get(col).is_some_and(|h| *h == "STATUS") { color::status_code(text) } else { color::PLAIN });
        return Ok(());
    }
    // --follow：先印最近的（舊的在上，像 tail），再每 2 秒印新的；自己的輪詢不印。
    // --follow: the recent ones first (oldest on top, like tail), then new ones every 2 s; our own polling is hidden.
    let first = fetch_calls(api, &f, a.limit as usize, since, activity::is_log_read)?;
    let mut last_id = first.iter().filter_map(|c| c["id"].as_i64()).max().unwrap_or(0);
    let emit = |c: &Value| -> Result<()> {
        if a.json {
            outln!("{}", serde_json::to_string(c)?);
        } else {
            outln!("{}", activity::follow_line(c, off, show_user));
        }
        telepy_carrier::out::flush();
        Ok(())
    };
    for c in first.iter().rev() {
        emit(c)?;
    }
    // 讀的那一方走了（`| head`）或寫不出去：不再看下去（Unix 的 SIGPIPE 會先結束我們，Windows 沒有）。
    // The reader left (`| head`) or it cannot be written: stop watching (on Unix SIGPIPE ends us first; Windows has none).
    if telepy_carrier::out::failed() {
        return Ok(());
    }
    if !a.json {
        eoutln!("(watching for new calls every 2 s; Ctrl+C stops)");
    }
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let page = match api.get(&activity::query(&f, activity::PAGE_MAX, None)) {
            Ok(v) => v,
            Err(e) => {
                // 登入失效 / 權限不足就停；網路抖一下就下次再試。/ Stop on auth errors; retry on a network hiccup.
                if e.downcast_ref::<api::HttpError>().is_some_and(|h| matches!(h.status, 401 | 403)) {
                    return Err(admin_only(e));
                }
                eoutln!("(cannot reach the server: {e:#}; trying again)");
                continue;
            }
        };
        let fresh: Vec<Value> = page.at("calls").as_array().cloned().unwrap_or_default().into_iter().filter(|c| c.at("id").as_i64().is_some_and(|i| i > last_id)).collect();
        if let Some(max) = fresh.iter().filter_map(|c| c["id"].as_i64()).max() {
            last_id = max;
        }
        for c in fresh.iter().rev().filter(|c| !activity::is_log_read(c)) {
            emit(c)?;
        }
        if telepy_carrier::out::failed() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VPN 的說明行：給腳本的格式照舊；給人看時「標籤 內容」的內容在自己那一欄折行，其他的行留著自己的縮排。
    /// VPN lines: the script format is untouched; for people the text of a "label text" line wraps inside its own
    /// column and other lines keep their indent.
    #[test]
    fn vpn_lines_wrap_inside_their_column() {
        let rest = vpn::up_line("rest", vpn::REST_NOTE);
        assert_eq!(vpn_line_at(&rest, None, false), rest, "scripts get the line as it is");
        assert_eq!(
            vpn_line_at(&rest, Some(60), false),
            "  rest     everything else, the internet included, still\n           leaves from this computer (same public IP); add\n           --all to send it through the device too"
        );
        assert_eq!(vpn_line_at(&rest, Some(200), false), rest, "wide enough: one line");
        let up = "VPN up on utun8: 192.168.1.0/24, 10.0.0.0/8, 172.16.0.0/12, 192.168.50.0/24";
        assert_eq!(vpn_line_at(up, Some(40), false), "VPN up on utun8: 192.168.1.0/24,\n  10.0.0.0/8, 172.16.0.0/12,\n  192.168.50.0/24");
        let down = "  The SSH connection to the device is down; telepy is reconnecting.";
        assert_eq!(vpn_line_at(down, Some(40), false), "  The SSH connection to the device is\n  down; telepy is reconnecting.");
        for line in [rest.as_str(), up, down, "  Press Ctrl-C to stop.", "VPN down."] {
            for width in 24..140 {
                let shown = vpn_line_at(line, Some(width), false);
                assert!(shown.lines().all(|l| table::width(l) <= width), "{width}: {shown}");
                assert_eq!(shown.split_whitespace().collect::<Vec<_>>(), line.split_whitespace().collect::<Vec<_>>(), "no word is lost at {width}");
            }
        }
        // 顏色只包在字外面。/ Colour only wraps the text.
        assert_eq!(tapi::strip_ansi(&vpn_line_at(&rest, Some(60), true)), vpn_line_at(&rest, Some(60), false));
    }

    #[test]
    fn exec_slots_learn_the_cap_from_a_refusal_and_wait_for_a_free_one() {
        use std::time::Duration;
        let s = std::sync::Arc::new(Slots::default());
        for _ in 0..4 {
            s.enter(); // 還沒被拒過：全部先試。/ No refusal yet: everyone tries.
        }
        assert!(s.refused(), "three of ours still run, so waiting helps");
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = {
            let s = s.clone();
            std::thread::spawn(move || {
                s.enter();
                tx.send(()).unwrap();
            })
        };
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err(), "the fourth waits while three run");
        s.leave();
        rx.recv_timeout(Duration::from_secs(5)).expect("a finished target frees a slot");
        waiter.join().unwrap();
        // 我們自己一個都沒在跑還被拒：名額是別人佔的，不等；之後的目標也不會卡住。
        // Refused with none of ours running: the slots are held elsewhere, so no waiting, and later targets don't hang.
        let s = Slots::default();
        s.enter();
        assert!(!s.refused());
        s.enter();
        assert!(!s.refused());
    }

    #[test]
    fn tokens_from_files_and_the_exit_codes_of_refusals() {
        assert_eq!(token_from_text("tpt_abc\n"), Ok("tpt_abc".to_string()));
        assert_eq!(token_from_text("  tpt_abc  \r\n"), Ok("tpt_abc".to_string()));
        assert!(token_from_text("\n").unwrap_err().contains("empty"));
        assert!(token_from_text("hunter2").is_err());
        assert!(token_from_text("tpt_a tpt_b").is_err(), "one token per file");
        let http = |status: u16| anyhow::Error::from(api::HttpError { status, body: Value::Null });
        assert_eq!(exit_code(&http(401)), 3);
        assert_eq!(exit_code(&http(403)), 4);
        assert_eq!(exit_code(&http(502)), 1);
        assert_eq!(exit_code(&http(401).context("listing tunnels")), 3, "context keeps the code");
        assert_eq!(exit_code(&anyhow!("no such tunnel")), 1);
    }

    #[test]
    fn a_machine_token_is_named_by_its_tunnel_and_refuses_the_ssh_commands() {
        let me = json!({"username": "machine:4:abcd1234", "credential": {"kind": "machine_token", "machine": {"tunnel_id": 4, "tunnel_name": "build box", "account": "deploy"}}});
        assert_eq!(machine_of(&me), Some(("build box".to_string(), "deploy".to_string())));
        assert_eq!(machine_of(&json!({"username": "alice", "credential": {"kind": "api_token", "machine": null}})), None);
        assert_eq!(machine_of(&json!({"username": "alice", "credential": null})), None);
        let gone = json!({"credential": {"machine": {"tunnel_id": 9, "tunnel_name": null, "account": null}}});
        assert_eq!(machine_of(&gone), Some(("#9".to_string(), "-".to_string())));
        let msg = machine_refusal("ssh", "build box");
        assert!(msg.contains("telepy ssh needs a personal SSH key") && msg.contains("telepy exec build box -- <command>") && msg.contains("telepy proxy build box"), "{msg}");
    }

    #[test]
    fn status_lists_the_public_and_lan_addresses_and_since_when() {
        let e = json!({
            "ip": "172.19.0.1", "live": true, "connected_at": "2026-11-25T01:02:03Z", "last_seen_at": null,
            "public_ip": "203.0.113.7", "public_geo": {"country": "TW", "org": "Example Net"}, "geo": {"country": null, "org": null},
            "lan": [{"iface": "eth0", "ip": "192.168.1.20", "prefix": 24}, {"iface": "", "ip": "10.0.0.5"}],
        });
        let lines = address_lines(&e);
        assert_eq!(
            lines,
            [
                ("address", "203.0.113.7 (TW, Example Net)".to_string()),
                ("seen from", "172.19.0.1".to_string()),
                ("lan", "192.168.1.20/24 (eth0)".to_string()),
                ("lan", "10.0.0.5".to_string()),
                ("connected", "since 2026-11-25T01:02:03Z".to_string()),
            ]
        );
        // 離線、裝置沒回報過：只有 Telepy 最後看到的來源與時間。/ Offline and never probed: only the source Telepy last saw, and when.
        let off = json!({"ip": "198.51.100.9", "live": false, "connected_at": "2026-11-24T00:00:00Z", "last_seen_at": "2026-11-24T08:00:00Z", "public_ip": null, "geo": {"country": "JP", "org": null}, "lan": []});
        assert_eq!(address_lines(&off), [("address", "198.51.100.9 (JP)".to_string()), ("last seen", "2026-11-24T08:00:00Z".to_string())]);
        // 看不到這台的位址（只能看狀態的分享對象）：什麼都不印。/ Not allowed to see the endpoint: nothing.
        assert!(address_lines(&Value::Null).is_empty());
    }

    #[test]
    fn rsync_keeps_its_options_and_points_the_remote_side_at_the_generated_alias() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let args = words("-avz --progress --exclude node_modules:x -f - *.log ./site box@pi:~/site");
        let (tgt, remotes) = rsync_remotes(&args).unwrap();
        assert_eq!(tgt, "box@pi");
        assert_eq!(remotes, [(8, "~/site".to_string())], "values of --exclude and -f are not paths");
        let argv = rsync_argv(&args, &remotes, std::path::Path::new("/h/.ssh/telepy/box.conf"), "box", &words("-o BatchMode=yes"));
        assert_eq!(argv[..2], ["-e".to_string(), "ssh -F /h/.ssh/telepy/box.conf -o BatchMode=yes".to_string()]);
        assert_eq!(argv[2..], words("-avz --progress --exclude node_modules:x -f - *.log ./site box:~/site")[..]);
        // 下載、好幾個來源、`--` 之後的路徑。/ A download, several sources, paths after `--`.
        let (_, r) = rsync_remotes(&words("-a box:/var/log/a box:/var/log/b ./logs")).unwrap();
        assert_eq!(r.len(), 2);
        let (_, r) = rsync_remotes(&words("-a -- -odd-name box:dst/")).unwrap();
        assert_eq!(r, [(3, "dst/".to_string())]);
        // 空白的路徑照 rsync 的 -e 規則加單引號。/ A path with a space, quoted the way rsync's -e reads it.
        let argv = rsync_argv(&words("a box:b"), &[(1, "b".into())], std::path::Path::new("/Users/J Doe/c'f.conf"), "box", &[]);
        assert_eq!(argv[1], "ssh -F '/Users/J Doe/c''f.conf'");
    }

    #[test]
    fn rsync_refuses_what_would_bypass_telepy() {
        let refused = |s: &str| rsync_remotes(&s.split(' ').map(String::from).collect::<Vec<_>>()).unwrap_err().to_string();
        assert!(refused("-a -e ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("-ave ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("--rsh=ssh ./x box:y").contains("sets rsync's -e itself"));
        assert!(refused("./x box::module").contains("daemon module"));
        assert!(refused("./x rsync://box/m").contains("daemon address"));
        assert!(refused("-a ./x ./y").contains("remote side"));
        assert!(refused("box:a nas:b").contains("same tunnel"));
    }

    #[test]
    fn ssh_passes_every_kind_of_forward_on() {
        let c = Cli::try_parse_from(["telepy", "ssh", "box@pi", "-N", "-L", "8080:localhost:80", "-L", "15432:localhost:5432", "-R", "9000:localhost:3000", "-D", "1080"]).unwrap();
        let Cmd::Ssh(a) = c.command else { panic!("not ssh") };
        assert_eq!(forward_args(&a), ["-N", "-L", "8080:localhost:80", "-L", "15432:localhost:5432", "-R", "9000:localhost:3000", "-D", "1080"]);
        let c = Cli::try_parse_from(["telepy", "ssh", "box", "--", "uptime"]).unwrap();
        let Cmd::Ssh(a) = c.command else { panic!("not ssh") };
        assert!(forward_args(&a).is_empty(), "a plain shell or command forwards nothing");
    }

    /// `doctor` 的「現在」：記錄在 30 分鐘內 = 網頁 port，過了或沒有 = SSH 的 port。
    /// `doctor`'s "right now": a stamp within 30 minutes = the web port; older or none = the SSH port.
    #[test]
    fn right_now_reads_the_memory() {
        let now = 1_800_000_000;
        assert!(right_now_text("t:24242", None, now).starts_with("the SSH port t:24242"));
        assert!(right_now_text("t:24242", Some(now - 1800), now).starts_with("the SSH port"), "30 minutes on, the SSH port is first again");
        let web = right_now_text("t:24242", Some(now - 60), now);
        assert!(web.starts_with("the web port: the SSH port t:24242 didn't answer at ") && web.contains("tried first again after"), "{web}");
    }

    /// 每個指令預設都是 auto；`--fallback` 還收（舊腳本），但不再影響寫出來的那一行；`--via web` 只帶網址。
    /// Every command defaults to auto; `--fallback` is still accepted (older scripts) but changes nothing written;
    /// `--via web` carries only the URL.
    #[test]
    fn a_config_file_that_cannot_be_read_is_not_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_or_empty(&dir.path().join("missing")).unwrap(), "", "missing = empty");
        let bad = dir.path().join("latin1");
        std::fs::write(&bad, b"Host caf\xe9\n").unwrap();
        let e = read_or_empty(&bad).unwrap_err().to_string();
        assert!(e.contains("nothing was changed"), "{e}");
        assert!(read_or_empty(dir.path()).is_err(), "a directory is not an empty file");
    }

    #[test]
    fn config_files_are_replaced_whole_and_links_stay_links() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("config");
        write_owner_only(&plain, "one\n").unwrap();
        write_owner_only(&plain, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&plain).unwrap(), "two\n");
        let left: Vec<String> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["config"], "no temp file is left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&plain).unwrap().permissions().mode() & 0o777, 0o600);
            // dotfiles 的連結：寫的是它指到的檔，連結還在。/ A dotfiles link: its target is written, the link stays.
            let real = dir.path().join("dotfiles-ssh-config");
            std::fs::write(&real, "old\n").unwrap();
            let link = dir.path().join("linked");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            write_owner_only(&link, "new\n").unwrap();
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(std::fs::read_to_string(&real).unwrap(), "new\n");
            // 寫不進去：原檔不動，暫存檔不留。/ A write that fails leaves the file and no temp file.
            let ro = dir.path().join("ro");
            std::fs::create_dir(&ro).unwrap();
            std::fs::write(ro.join("config"), "keep\n").unwrap();
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
            assert!(write_owner_only(&ro.join("config"), "lost\n").is_err());
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(std::fs::read_to_string(ro.join("config")).unwrap(), "keep\n");
            assert_eq!(std::fs::read_dir(&ro).unwrap().count(), 1);
        }
    }

    #[test]
    fn config_install_via_and_the_carrier_fallback() {
        let via = |argv: &[&str]| match Cli::try_parse_from(argv).unwrap().command {
            Cmd::Config(ConfigArgs { action: ConfigAction::Install { via, fallback, .. } }) => (via, fallback),
            _ => panic!("not config install"),
        };
        // 沒給 --via：新裝的用 auto，裝過的照檔頭記的（`config_cmd`）。/ No --via: auto for a new install, the header's for an existing one.
        assert_eq!(via(&["telepy", "config", "install", "--all"]), (None, None));
        for argv in [&["telepy", "ssh", "box"][..], &["telepy", "scp", "a", "box:b"], &["telepy", "sftp", "box"], &["telepy", "forward", "box", "nas:80"], &["telepy", "rsync", "a", "box:b"]] {
            let c = Cli::try_parse_from(argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
            let v = match c.command {
                Cmd::Ssh(a) => a.opts.via,
                Cmd::Scp(a) => a.opts.via,
                Cmd::Sftp(a) => a.opts.via,
                Cmd::Forward(a) => a.opts.via,
                Cmd::Rsync(a) => a.via,
                _ => unreachable!(),
            };
            assert_eq!(v, "auto", "{argv:?}");
        }
        let auto = proxy_for("telepy", "wss://t/ws/gateway/", Some("t:24242"), "auto", "https://t");
        assert_eq!(auto, "telepy _carrier --url wss://t/ws/gateway/ --tcp t:24242 --prefer ssh --server https://t");
        assert_eq!(proxy_for("telepy", "wss://t/ws/gateway/", Some("t:24242"), "web", "https://t"), "telepy _carrier --url wss://t/ws/gateway/ --server https://t", "web only: no SSH port to fall back to");
        assert!(Cli::try_parse_from(["telepy", "config", "fallback", "always"]).is_ok(), "the hidden subcommand still parses, to say it is gone");
        assert_eq!(via(&["telepy", "config", "install", "box", "--via", "web"]), (Some("web".to_string()), None));
        assert_eq!(via(&["telepy", "config", "install", "--all", "--via", "web", "--fallback", "always"]), (Some("web".to_string()), Some("always".to_string())));
        assert_eq!(via(&["telepy", "config", "install", "--all", "--via", "auto"]), (Some("auto".to_string()), None));
        let Cmd::Config(ConfigArgs { action: ConfigAction::Update { check, json, take_over } }) = Cli::try_parse_from(["telepy", "config", "update", "--check"]).unwrap().command else { panic!("not config update") };
        assert_eq!((check, json, take_over), (true, false, false));
        let Cmd::Config(ConfigArgs { action: ConfigAction::Remove { tunnels, all } }) = Cli::try_parse_from(["telepy", "config", "remove", "nas", "pi"]).unwrap().command else { panic!("not config remove") };
        assert_eq!((tunnels, all), (vec!["nas".to_string(), "pi".to_string()], false));
        let Cmd::Config(ConfigArgs { action: ConfigAction::Install { take_over, .. } }) = Cli::try_parse_from(["telepy", "config", "install", "--all", "--take-over"]).unwrap().command else { panic!("not config install") };
        assert!(take_over);
        assert!(Cli::try_parse_from(["telepy", "config", "install", "--all", "--via", "carrier-pigeon"]).is_err());
        let Cmd::Carrier(a) = Cli::try_parse_from(["telepy", "_carrier", "--url", "wss://t/ws/gateway/", "--server", "https://t"]).unwrap().command else { panic!("not _carrier") };
        assert_eq!((a.fallback, a.prefer.as_str()), (None, "web"));
        let Cmd::Carrier(a) = Cli::try_parse_from(["telepy", "_carrier", "--url", "wss://t/ws/gateway/", "--tcp", "t:22", "--prefer", "ssh", "--server", "https://t"]).unwrap().command else { panic!("not _carrier") };
        assert_eq!(a.prefer, "ssh");
    }

    #[test]
    fn os_lines_put_the_guess_first_and_the_heaviest_clues_next() {
        let os = serde_json::json!({
            "family": "windows", "name": "Windows 11 23H2 (build 22631)", "confidence": "high", "nmap": "absent",
            "evidence": [
                {"source": "ttl", "text": "ping TTL 128: starts at 128 (Windows), 0 hop(s) away", "weight": 1},
                {"source": "smb", "text": "SMB on port 445: Windows 10.0 build 22631", "weight": 5},
                {"source": "ssh", "text": "SSH greeting: OpenSSH_9.8 (no distribution tag)", "weight": 0}
            ],
            "conflict": ["linux"]
        });
        let lines: Vec<String> = os_lines(&os).iter().map(|l| l.replace(|c: char| c == '\x1b', "")).collect();
        assert!(lines[0].contains("Windows 11 23H2 (build 22631) (high confidence)"), "{lines:?}");
        assert!(lines[1].contains("• SMB on port 445") && lines[2].contains("• ping TTL") && lines[3].contains("· SSH greeting"), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("point to linux instead")));
        assert!(lines.last().unwrap().contains("no nmap on the device"));
        let none = os_lines(&serde_json::json!({"confidence": "none", "evidence": [], "nmap": "unprivileged"}));
        assert!(none[0].contains("Nothing conclusive."));
    }

    #[test]
    fn lan_map_draws_the_addresses() {
        let hosts = vec![
            json!({"address": "192.168.1.1", "gateway": true}),
            json!({"address": "192.168.1.20"}),
            json!({"address": "192.168.1.30", "missing": true}),
            json!({"address": "localhost", "own": true, "source": "self"}),
        ];
        let plain = |c: char| c.to_string();
        let lines = lan_map_lines(&["192.168.1.0/24".to_string()], &hosts, &["192.168.1.10".to_string()], &plain);
        assert_eq!(lines[0], "192.168.1.0/24  3 used, 250 free");
        assert_eq!(lines[1], "   .0 - G . . . . . . . . D . . . . .");
        assert_eq!(lines[2], "  .16 . . . . # . . . . . . . . . x .", "20 is a host, 30 was not seen this time");
        assert_eq!(lines[16], " .240 . . . . . . . . . . . . . . . -");
        assert!(lines.last().unwrap().starts_with("# host  G gateway"));
        // 比 /24 小的網段只畫它那一段。/ A network smaller than a /24 draws only its part.
        let part = lan_map_lines(&["192.168.1.64/27".to_string()], &[], &[], &plain);
        assert_eq!(part[0], "192.168.1.64/27  0 used, 30 free");
        assert_eq!(part[1], "   .0");
        assert_eq!(part[5], "  .64 - . . . . . . . . . . . . . . .");
        // 沒有掃描紀錄：主機所在的 /24。/ No scan record: the hosts' /24.
        let derived = lan_map_lines(&[], &hosts, &[], &plain);
        assert!(derived[0].starts_with("192.168.1.0/24  3 used"), "{derived:?}");
        assert_eq!(lan_map_lines(&[], &[], &[], &plain), vec!["No scanned network or LAN hosts yet.".to_string()]);
    }

    #[test]
    fn lan_labels_and_notes() {
        assert_eq!(lan_note(&json!({"labels": ["prod", "rack-2"], "since_last": null})), "#prod, #rack-2");
        let lines = lan_show_lines(&json!({"address": "10.0.0.5", "labels": ["prod"], "notes": "rack 2\nUPS left", "services": [], "web": []}));
        let via = lan_show_lines(&json!({"address": "10.0.0.5", "also_via": [{"tunnel_id": 4, "tunnel_name": "garage-nas", "host_id": 9, "address": "10.0.0.5"}, {"tunnel_id": 5, "tunnel_name": "attic-pi", "host_id": 12, "address": "10.0.0.5"}]}));
        assert!(via.contains(&"  also reachable through: garage-nas, attic-pi".to_string()), "{via:?}");
        assert!(!lines.iter().any(|l| l.contains("also reachable")), "nothing without other paths");
        assert!(lines.contains(&"  labels: prod".to_string()), "{lines:?}");
        assert!(lines.contains(&"  note: rack 2".to_string()) && lines.contains(&"        UPS left".to_string()), "{lines:?}");
    }

    #[test]
    fn lan_schedule_words() {
        assert_eq!(parse_every("6h").unwrap(), 21_600);
        assert_eq!(parse_every("1W").unwrap(), 604_800);
        assert_eq!(parse_every("off").unwrap(), 0);
        assert!(parse_every("90m").is_err());
        let off = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let sched = json!({"every_secs": 21600, "next_at": "2026-11-03T10:00:00+00:00", "by": "alice", "last_error": null});
        assert_eq!(lan_schedule_line(&sched, off).unwrap(), "Rescans every 6 hours, next 2026-11-03 18:00 (set by alice).");
        assert_eq!(lan_schedule_line(&Value::Null, off), None);
        assert_eq!(lan_note(&json!({"watched": true, "since_last": null})), "watched");
    }

    #[test]
    fn lan_notes_changes_and_the_scan_line() {
        let h = json!({"own": false, "gateway": true, "missing": false, "since_last": {"new": false, "opened": [443], "closed": [80]}});
        assert_eq!(lan_note(&h), "gateway, +443 -80");
        assert_eq!(lan_note(&json!({"own": true, "since_last": null})), "this device");
        assert_eq!(lan_note(&json!({"missing": true, "since_last": null})), "not seen");
        assert_eq!(lan_note(&json!({"since_last": {"new": true, "opened": [], "closed": []}})), "new");
        assert_eq!(lan_changes_line(&Value::Null), None);
        assert_eq!(lan_changes_line(&json!({"new": [], "gone": [], "changed": []})).unwrap(), "Nothing changed since the previous scan.");
        let c = json!({"new": ["10.0.0.9"], "gone": ["10.0.0.3"], "changed": [{"address": "10.0.0.2", "opened": [443], "closed": [80]}]});
        assert_eq!(lan_changes_line(&c).unwrap(), "Since the previous scan: 1 new (10.0.0.9); 1 not seen (10.0.0.3); ports changed on 1 (10.0.0.2 +443 -80).");
        let many: Vec<String> = (1..=10).map(|i| format!("10.0.0.{i}")).collect();
        assert!(lan_changes_line(&json!({"new": many, "gone": [], "changed": []})).unwrap().contains("10.0.0.8 +2 more"));
        let off = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let lan = json!({"networks": ["192.168.1.0/24"], "gateway": "192.168.1.1", "scanned_at": "2026-11-03T06:05:00+00:00"});
        assert_eq!(lan_meta_line(&lan, off).unwrap(), "Last scan 2026-11-03 14:05 of 192.168.1.0/24, gateway 192.168.1.1.");
        assert_eq!(lan_meta_line(&Value::Null, off), None);
    }

    #[test]
    fn resolves_names_ids_and_both_account_orders() {
        let tunnels = vec![json!({"id": 3, "host_friendly_name": "box"}), json!({"id": 9, "host_friendly_name": "nas"})];
        assert_eq!(resolve(&tunnels, "box").unwrap().0["id"], 3);
        assert_eq!(resolve(&tunnels, "9").unwrap().0["id"], 9);
        let (t, a) = resolve(&tunnels, "box@pi").unwrap();
        assert_eq!((t["id"].as_i64(), a.as_deref()), (Some(3), Some("pi")));
        let (t, a) = resolve(&tunnels, "pi@nas").unwrap();
        assert_eq!((t["id"].as_i64(), a.as_deref()), (Some(9), Some("pi")));
        assert!(resolve(&tunnels, "nope").unwrap_err().to_string().contains("box, nas"));
    }

    #[test]
    fn command_lines_and_slugs() {
        assert_eq!(command_line(&["uname".into(), "-a".into()]), "uname -a");
        assert_eq!(server_slug("https://t.example:8443"), "t.example_8443");
    }

    #[test]
    fn clap_definition_is_valid() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let c = Cli::try_parse_from(["telepy", "exec", "box@pi", "--", "uname", "-a"]).unwrap();
        match c.command {
            Cmd::Exec(e) => assert_eq!((e.targets, e.command), (vec!["box@pi".to_string()], vec!["uname".to_string(), "-a".to_string()])),
            other => panic!("{other:?}"),
        }
        let c = Cli::try_parse_from(["telepy", "exec", "--label", "env=prod", "--", "uptime"]).unwrap();
        assert!(matches!(c.command, Cmd::Exec(ref e) if e.label == ["env=prod"]));
        // `browse <tunnel> [url]` 或子命令。/ `browse <tunnel> [url]` or a subcommand.
        let c = Cli::try_parse_from(["telepy", "browse", "ports", "box@pi"]).unwrap();
        assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Ports { ref target }), .. }) if target == "box@pi"));
        let rows = port_rows(&[
            json!({"port": 3000, "web": "seen", "url": "http://localhost:3000/", "title": "Grafana", "proto": "http", "loopback_only": true}),
            json!({"port": 5173, "web": "maybe", "url": "http://localhost:5173/", "title": null, "proto": null, "loopback_only": false}),
            json!({"port": 22, "web": "no", "url": null, "title": null, "proto": "ssh", "loopback_only": false}),
            json!({"port": 5432, "web": "no", "url": null, "title": null, "proto": null, "loopback_only": true}),
        ]);
        assert_eq!(rows[0], ["3000", "http://localhost:3000/", "Grafana, localhost only"]);
        assert_eq!(rows[1], ["5173", "http://localhost:5173/", "may be a web page"]);
        assert_eq!(rows[2], ["22", "-", "ssh"]);
        assert_eq!(rows[3], ["5432", "-", "not a web page, localhost only"]);
        let c = Cli::try_parse_from(["telepy", "browse", "box@pi", "http://192.168.1.1"]).unwrap();
        assert!(matches!(c.command, Cmd::Browse(ref b) if b.action.is_none() && b.target.as_deref() == Some("box@pi") && b.url.as_deref() == Some("http://192.168.1.1")));
        let c = Cli::try_parse_from(["telepy", "browse", "shot", "aib_1", "-o", "x.png"]).unwrap();
        assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Shot { ref id, .. }), .. }) if id == "aib_1"));
        let c = Cli::try_parse_from(["telepy", "browse", "type", "aib_1", "#q", "weather", "--enter"]).unwrap();
        assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Type { enter: true, show: false, .. }), .. })));
        let c = Cli::try_parse_from(["telepy", "lan", "add", "box", "192.168.1.9", "--label", "nas", "--port", "2222"]).unwrap();
        assert!(matches!(c.command, Cmd::Lan(LanArgs { action: LanAction::Add { port: Some(2222), .. } })));
    }

    #[test]
    fn api_activity_arguments() {
        let parse = |args: &[&str]| Cli::try_parse_from([&["telepy", "api"], args].concat());
        let c = parse(&["activity", "--api-token", "ci", "--status", "4XX", "--method", "post", "--since", "2h", "-f", "--json"]).unwrap();
        match c.command {
            Cmd::Api(ApiArgs { action: ApiAction::Activity(a) }) => {
                assert_eq!((a.api_token.as_deref(), a.status.as_deref(), a.method.as_deref(), a.since.as_deref()), (Some("ci"), Some("4xx"), Some("POST"), Some("2h")));
                assert!(a.follow && a.json && !a.all);
                assert_eq!(a.limit, 50);
            }
            other => panic!("{other:?}"),
        }
        assert!(parse(&["activity", "--status", "teapot"]).is_err());
        assert!(parse(&["activity", "--method", "HEAD"]).is_err());
        assert!(parse(&["activity", "--limit", "1001"]).is_err());
        assert!(parse(&["activity", "--limit", "0"]).is_err());
        assert!(matches!(parse(&["activity", "--all", "--user", "bob", "--limit", "1000"]).unwrap().command, Cmd::Api(ApiArgs { action: ApiAction::Activity(ActivityArgs { all: true, limit: 1000, .. }) })));
        assert!(matches!(parse(&["tokens", "--json"]).unwrap().command, Cmd::Api(ApiArgs { action: ApiAction::Tokens { json: true } })));
        // 全域的 --token（登入用）照舊能跟 api 一起用。/ The global sign-in --token still works with it.
        let c = Cli::try_parse_from(["telepy", "--token", "tpt_x", "api", "activity"]).unwrap();
        assert_eq!(c.token.as_deref(), Some("tpt_x"));
    }

    #[test]
    fn hosts_by_id_address_or_label_and_escaping() {
        let hosts = vec![json!({"id": 4, "address": "192.168.1.4", "label": "NAS"}), json!({"id": 7, "address": "192.168.1.7", "label": null})];
        assert_eq!(find_host(&hosts, "7").unwrap()["id"], 7);
        assert_eq!(find_host(&hosts, "192.168.1.4").unwrap()["id"], 4);
        assert_eq!(find_host(&hosts, "nas").unwrap()["id"], 4);
        assert!(find_host(&hosts, "printer").is_none());
        assert_eq!(url_escape("div.main > a"), "div.main%20%3E%20a");
    }

    /// 轉接的測試：一個接聽中的轉接，第 i 條連線跑 `make(i)` 給的指令（代替 ssh）；回傳位址、通行碼與開過幾個指令。
    /// For the bridge tests: a listening bridge whose i-th connection runs the command `make(i)` gives (in place of ssh);
    /// returns the address, the token and how many commands were started.
    #[cfg(unix)]
    fn test_bridge(make: impl Fn(usize) -> Command + Send + Sync + 'static) -> (std::net::SocketAddr, Vec<u8>, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let token = vec![7u8; 32];
        let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (expected, count) = (token.clone(), started.clone());
        std::thread::spawn(move || serve_agent_bridge(listener, expected, move || make(count.fetch_add(1, std::sync::atomic::Ordering::SeqCst)), false));
        (addr, token, started)
    }

    /// `sh -c <script>`。/ `sh -c <script>`.
    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    /// 先把自己的 pid 寫進 `pid`（寫好再改名，讀的那頭不會讀到一半），再跑 `then`。/ Write its own pid to `pid`
    /// first (written, then renamed, so the reader never sees half of it), then run `then`.
    #[cfg(unix)]
    fn sh_with_pid(pid: &std::path::Path, then: &str) -> Command {
        sh(&format!("echo $$ > '{0}.tmp' && mv '{0}.tmp' '{0}'; {then}", pid.display()))
    }

    #[cfg(unix)]
    fn bridge_conn(addr: std::net::SocketAddr, token: &[u8]) -> std::net::TcpStream {
        use std::io::Write;
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.write_all(token).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s
    }

    /// 等 `pid` 檔出現並讀出它。/ Wait for the `pid` file and read it.
    #[cfg(unix)]
    fn read_pid(pid: &std::path::Path) -> i32 {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(n) = std::fs::read_to_string(pid).ok().and_then(|t| t.trim().parse().ok()) {
                return n;
            }
            assert!(std::time::Instant::now() < until, "the command never wrote its pid");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 這個程序還在不在（`kill(pid, 0)`；已經被回收的才算不在，殭屍還算在）。
    /// Whether the process is still there (`kill(pid, 0)`; only a reaped one is gone, a zombie still counts).
    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    fn gone_within(pid: i32, wait: Duration) -> bool {
        let until = std::time::Instant::now() + wait;
        while std::time::Instant::now() < until {
            if !alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// 「ssh」不理 stdin、永遠不走（像網路卡住的 ssh）：引擎放掉連線時它被結束並回收，下一條連線照樣有人服務。
    /// 以前接聽迴圈一次只處理一條，卡在等這個 ssh，後面每一條都沒人理。
    /// An "ssh" that ignores stdin and never leaves (like ssh on a stuck network) is ended and reaped when the engine
    /// lets the connection go, and the next connection is still served. The accept loop used to serve one at a time and
    /// sat waiting on that ssh, so nothing after it was answered.
    #[cfg(unix)]
    #[test]
    fn a_stuck_ssh_is_ended_and_the_next_connection_is_served() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let pf = pid_file.clone();
        let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
        let first = bridge_conn(addr, &token);
        let pid = read_pid(&pid_file);
        assert!(alive(pid), "the stuck ssh runs while its connection is open");
        drop(first);
        assert!(gone_within(pid, Duration::from_secs(5)), "the stuck ssh is ended and reaped once the engine lets go");
        let mut second = bridge_conn(addr, &token);
        let mut got = String::new();
        second.read_to_string(&mut got).unwrap();
        assert_eq!(got, "second\n");
    }

    /// 引擎一次只用一條：新的一條起來，上一條就被關掉、它的 ssh 結束並回收。
    /// The engine uses one at a time: when a new connection is up the previous one is closed and its ssh ended and reaped.
    #[cfg(unix)]
    #[test]
    fn a_new_connection_replaces_the_previous_one() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let pf = pid_file.clone();
        let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
        let mut first = bridge_conn(addr, &token);
        let pid = read_pid(&pid_file);
        let mut second = bridge_conn(addr, &token);
        let mut rest = Vec::new();
        assert!(first.read_to_end(&mut rest).is_ok(), "the first connection ends instead of timing out");
        assert!(gone_within(pid, Duration::from_secs(5)), "and its ssh is ended and reaped");
        let mut got = String::new();
        second.read_to_string(&mut got).unwrap();
        assert_eq!(got, "second\n");
    }

    /// 「ssh」不讀 stdin、管子也塞滿了：往它寫的那一邊卡在寫入，看不到引擎已經走了。下一條連線照樣把它整個收掉。
    /// An "ssh" that reads no stdin, with its pipe full: the side writing to it is stuck in the write and cannot see that
    /// the engine left. The next connection still ends the whole of it.
    #[cfg(unix)]
    #[test]
    fn an_ssh_with_a_full_stdin_is_still_replaced() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let pf = pid_file.clone();
        let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
        let first = bridge_conn(addr, &token);
        let pid = read_pid(&pid_file);
        // 寫到塞住為止（管子 + socket 的緩衝都滿了）；寫入失敗就是這條被收掉了。
        // Write until it blocks (the pipe's and the sockets' buffers full); a failed write means this one was ended.
        let mut writer = first.try_clone().unwrap();
        let written = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let progress = written.clone();
        let filler = std::thread::spawn(move || {
            let chunk = vec![0u8; 16 * 1024];
            while writer.write_all(&chunk).is_ok() {
                progress.fetch_add(chunk.len(), std::sync::atomic::Ordering::SeqCst);
            }
        });
        // 等到寫不動為止（寫過一些、而且半秒沒有進展）：socket 塞滿表示轉接那頭沒在讀，也就是卡在寫 ssh 的 stdin。
        // Wait until writing stalls (something written, then no progress for half a second): full sockets mean the
        // bridge is not reading, i.e. it is stuck writing ssh's stdin.
        let until = std::time::Instant::now() + Duration::from_secs(10);
        let mut last = usize::MAX;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let now = written.load(std::sync::atomic::Ordering::SeqCst);
            if now == last && now > 0 {
                break;
            }
            assert!(std::time::Instant::now() < until, "writing never stalled ({now} bytes)");
            last = now;
        }
        let mut second = bridge_conn(addr, &token);
        assert!(gone_within(pid, Duration::from_secs(5)), "the ssh with a full stdin is ended and reaped");
        let mut got = String::new();
        second.read_to_string(&mut got).unwrap();
        assert_eq!(got, "second\n");
        drop(first);
        filler.join().unwrap();
    }

    /// ssh 起不來：這條連線馬上被關掉（引擎會再連），而不是一直開著等一個不會來的開場。
    /// An ssh that cannot start: this connection is closed at once (the engine connects again) instead of left open
    /// waiting for an opening that never comes.
    #[cfg(unix)]
    #[test]
    fn an_ssh_that_cannot_start_closes_the_connection() {
        use std::io::Read;
        let (addr, token, started) = test_bridge(|_| Command::new("/nonexistent/telepy-test-ssh"));
        let mut conn = bridge_conn(addr, &token);
        let mut rest = Vec::new();
        assert!(conn.read_to_end(&mut rest).is_ok() && rest.is_empty(), "closed at once, nothing sent");
        assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// 通行碼不對的連線不開 ssh，也不影響正在用的那條。/ A connection with the wrong token starts no ssh and leaves the one in use alone.
    #[cfg(unix)]
    #[test]
    fn a_wrong_token_changes_nothing() {
        use std::io::{BufRead, Read, Write};
        let (addr, token, started) = test_bridge(|_| sh("echo ready; read x; echo \"first:$x\""));
        let first = bridge_conn(addr, &token);
        let mut lines = std::io::BufReader::new(first.try_clone().unwrap());
        let mut ready = String::new();
        lines.read_line(&mut ready).unwrap();
        assert_eq!(ready, "ready\n", "the first connection is up before the stranger comes");
        let mut stranger = bridge_conn(addr, &[0u8; 32]);
        let mut nothing = Vec::new();
        assert!(stranger.read_to_end(&mut nothing).is_ok() && nothing.is_empty());
        (&first).write_all(b"go\n").unwrap();
        let mut rest = String::new();
        lines.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "first:go\n");
        assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1, "only the right token started a command");
    }

    /// 通行碼的期限是整體的：一個位元組一個位元組慢慢送，也在期限到時被放掉。
    /// The token's deadline is for the whole: trickling a byte at a time is still let go when it runs out.
    #[test]
    fn a_trickled_token_runs_out_of_time() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let trickle = std::thread::spawn(move || {
            for _ in 0..32 {
                if client.write_all(&[7]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let started = std::time::Instant::now();
        let mut got = [0u8; 32];
        assert!(!read_within(&mut server, &mut got, Duration::from_millis(400)));
        assert!(started.elapsed() < Duration::from_secs(2), "let go at the deadline, not after the last byte");
        drop(server);
        trickle.join().unwrap();
    }

    /// 較舊的連線（半路耽擱了，引擎早就放棄它）不能取代已經在用的較新那條：它收掉自己。
    /// An older connection (delayed on the way, long given up by the engine) never replaces the newer one in use: it ends itself.
    #[cfg(unix)]
    #[test]
    fn an_older_connection_never_replaces_a_newer_one() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let (newer_pid, older_pid) = (dir.path().join("newer"), dir.path().join("older"));
        // 已經在用的較新那條（第 5 條）。/ The newer one already in use (the 5th).
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let _newer_client = std::net::TcpStream::connect(addr).unwrap();
        let (newer_sock, _) = listener.accept().unwrap();
        let newer_child = sh_with_pid(&newer_pid, "exec sleep 600").spawn().unwrap();
        let (newer_done, newer_rang) = std::sync::mpsc::channel();
        let newer_child = std::sync::Arc::new(std::sync::Mutex::new(newer_child));
        let current = std::sync::Mutex::new(Some(BridgeLink { seq: 5, sock: newer_sock, child: newer_child.clone(), done: newer_done }));
        // 較舊的第 3 條這時才來。/ The older 3rd arrives only now.
        let mut older_client = std::net::TcpStream::connect(addr).unwrap();
        let (older_sock, _) = listener.accept().unwrap();
        older_client.write_all(&[7u8; 32]).unwrap();
        older_client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let pending = std::sync::atomic::AtomicUsize::new(1);
        let op = older_pid.clone();
        agent_bridge_conn(3, older_sock, &[7u8; 32], &current, &move || sh_with_pid(&op, "exec sleep 600"), false, &pending);
        let mut rest = Vec::new();
        assert!(older_client.read_to_end(&mut rest).is_ok(), "the older connection is closed");
        // 它的 ssh 在函式返回前就被收掉並回收了（可能快到連 pid 都還沒寫）。/ Its ssh was ended and reaped before the
        // function returned (maybe before it even wrote its pid).
        if let Some(pid) = std::fs::read_to_string(&older_pid).ok().and_then(|t| t.trim().parse().ok()) {
            assert!(!alive(pid), "the older one's ssh is gone");
        }
        let newer = read_pid(&newer_pid);
        assert!(alive(newer), "the newer one's ssh keeps running");
        assert!(newer_rang.try_recv().is_err(), "the newer one was not told to end");
        assert_eq!(current.locked().as_ref().map(|l| l.seq), Some(5));
        let _ = newer_child.locked().kill();
        let _ = newer_child.locked().wait();
    }

    /// 要收尾的長時間指令忽略 SIGPIPE，列表類的指令不忽略。/ Long-running commands that clean up ignore SIGPIPE; the listing commands do not.
    #[cfg(unix)]
    #[test]
    fn long_running_commands_keep_running_on_closed_pipes() {
        let cmd = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).unwrap().command;
        assert!(keeps_running_on_closed_pipes(&cmd(&["telepy", "vpn", "dev"])));
        assert!(keeps_running_on_closed_pipes(&cmd(&["telepy", "proxy", "dev"])));
        assert!(!keeps_running_on_closed_pipes(&cmd(&["telepy", "ls"])));
        assert!(!keeps_running_on_closed_pipes(&cmd(&["telepy", "examples"])));
    }
}
