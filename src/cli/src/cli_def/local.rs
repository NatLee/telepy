//! 在這台電腦上跑的子指令的參數：`vpn`、`proxy`、VPN 服務與特權那一半、`_carrier`、`examples`、`completions`、
//! `uninstall`、`update`（還有共用的 `--json`）。
//! Arguments of the subcommands that run on this computer: `vpn`, `proxy`, the VPN service and the privileged half,
//! `_carrier`, `examples`, `completions`, `uninstall`, `update` (and the shared `--json`).

use super::*;

#[derive(Args, Debug)]
pub struct VpnArgs {
    /// <tunnel>[@account] (account@tunnel works too); leave it out in a terminal to pick a device from a list (with only one tunnel, as with a tunnel token, it is that one)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Only these networks go through the device, e.g. 192.168.1.0/24 (default: everything does, as with --all)
    pub nets: Vec<String>,
    /// Send everything through the device, so sites see the device's address: the default (the Telepy server itself stays on your own network; IPv6 is refused while it runs)
    #[arg(long, conflicts_with = "nets")]
    pub all: bool,
    /// Only the device's own networks Telepy knows; everything else, websites too, stays on your own network
    #[arg(long = "lan-only", conflicts_with_all = ["nets", "all"])]
    pub lan_only: bool,
    /// With everything going through the device, leave IPv6 on your own network: sites that support IPv6 see this computer's own address (without it, a computer whose IPv6 can't be taken into the VPN doesn't start one)
    #[arg(long = "keep-ipv6", conflicts_with = "lan_only")]
    pub keep_ipv6: bool,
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

#[derive(Args, Debug, Clone)]
pub struct ProxyArgs {
    /// <tunnel>[@account] to leave through (account@tunnel works too); leave it out to pick one from a list (a pipe gets the list of the tunnels you may use)
    #[arg(add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Port on this computer (0 = any free one)
    #[arg(short = 'p', long, default_value_t = proxy::PORT)]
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
    /// The language the telepy that started it speaks (sudo passes no environment on)
    #[arg(long)]
    pub speak: Option<String>,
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
    /// A topic (everyday, forward, vpn, many, files, sessions, toolbox, network, ci, setup), a command (lan, lan wake…) or any words to look for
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
    /// Don't ask (the ssh config is kept working without the CLI unless --purge)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Remove Telepy's hosts from your ssh config too (~/.ssh/telepy.conf, the Include, blocks in ~/.ssh/config, telepy_known_hosts) instead of keeping them working without the CLI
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
pub struct UpdateHelperArgs {
    /// Trust these release keys instead of the built-in ones (a mirror that signs with its own)
    #[arg(long)]
    pub trust: Option<String>,
    /// The language the telepy that started it speaks (sudo passes no environment on)
    #[arg(long)]
    pub speak: Option<String>,
}
