//! 其餘子指令的參數：`join` / `rejoin`、`keys`、`sessions`、`recordings`、`snippets`、`run`、`browse`、`lan`、`api`（含 `api activity`）。
//! Arguments of the other subcommands: `join` / `rejoin`, `keys`, `sessions`, `recordings`, `snippets`, `run`,
//! `browse`, `lan`, `api` (with `api activity`).

use super::*;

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
        /// Machine-readable output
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
        /// <tunnel>[@account] (account@tunnel works too); leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::target))]
        target: Option<String>,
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
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum SessionsAction {
    /// The live sessions on your tunnels
    ///
    /// What `telepy sessions` does when no subcommand is given.
    Ls {
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// End one live session
    ///
    /// They can reconnect: this is not a revoke.
    End {
        /// The session's id, as `telepy sessions` lists it; leave it out in a terminal to pick one from a list
        #[arg(index = 1, required = true)]
        id: Option<u64>,
    },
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
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Play a recording in this terminal, with its timing
    Play {
        /// The recording's id, as `telepy recordings ls` lists it; leave it out in a terminal to pick one from a list
        #[arg(index = 1, required = true)]
        id: Option<i64>,
        /// Playback speed (0.01 to 1000)
        #[arg(long, default_value_t = cast::SPEED, value_parser = cast::parse_speed)]
        speed: f64,
        /// Longest pause in seconds (0 = keep every pause)
        #[arg(long, default_value_t = cast::IDLE_LIMIT, value_parser = cast::parse_idle_limit)]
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
        /// Also the snippets that belong to this tunnel (default: yours and the site's)
        #[arg(long, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug)]
pub struct RunArgs {
    /// Snippet name or id; leave it out in a terminal to pick one from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::snippet))]
    pub snippet: Option<String>,
    /// <tunnel>[@account]; leave it out in a terminal to pick a device from a list (with only one tunnel, as with a tunnel token, it is that one)
    #[arg(index = 2, add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// Variable value: --var name=value (repeatable)
    #[arg(long = "var")]
    pub vars: Vec<String>,
    /// Skip the confirmation snippets marked "ask first" need
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Seconds before the command is killed (max 600)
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
        /// Page to open first; without one, `telepy browse go` opens it later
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
    Go {
        /// The browser's id, as `telepy browse ls` lists it
        id: String,
        /// Address to go to
        url: String,
    },
    /// Print the page's text (of one element with --selector)
    Text {
        /// The browser's id, as `telepy browse ls` lists it; leave it out in a terminal to pick one from a list
        #[arg(index = 1, required = true)]
        id: Option<String>,
        /// Only this element's text, by CSS selector (default: the whole page)
        #[arg(long)]
        selector: Option<String>,
    },
    /// Save a PNG screenshot
    Shot {
        /// The browser's id, as `telepy browse ls` lists it; leave it out in a terminal to pick one from a list
        #[arg(index = 1, required = true)]
        id: Option<String>,
        /// Output file (default: <id>.png)
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
    },
    /// Click an element by CSS selector, or by its text with --text
    Click {
        /// The browser's id, as `telepy browse ls` lists it
        id: String,
        /// CSS selector of the element
        selector: Option<String>,
        /// Click the element that says this, instead of a selector
        #[arg(long)]
        text: Option<String>,
    },
    /// Type into a field (logged by length only unless --show)
    Type {
        /// The browser's id, as `telepy browse ls` lists it
        id: String,
        /// CSS selector of the field
        selector: String,
        /// What to type
        text: String,
        /// Press Enter afterwards (submits most forms)
        #[arg(long)]
        enter: bool,
        /// Let the audit log show the text (it only records the length otherwise)
        #[arg(long)]
        show: bool,
    },
    /// Close a browser
    Close {
        /// The browser's id, as `telepy browse ls` lists it; leave it out in a terminal to pick one from a list
        #[arg(index = 1, required = true)]
        id: Option<String>,
    },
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
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Scan the device's network and list what it found
    ///
    /// Needs network:scan. It waits, shows progress, then lists the hosts.
    Scan {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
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
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Check one host again now
    ///
    /// Needs network:scan. Every port it had open plus the defaults, on that address only.
    Check {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Ports to probe, comma-separated (default: the ones it had open plus the server's list)
        #[arg(long, value_delimiter = ',')]
        ports: Vec<u16>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Show or set the scheduled rescan
    ///
    /// Setting it needs network:scan: --every 1h|6h|12h|1d|1w, or --every off.
    Schedule {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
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
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Be told when a scan finds a host gone, back or changed
    ///
    /// Watch a host: you are told when a scan finds it gone, back or with other ports. --off stops.
    Watch {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Stop watching it
        #[arg(long)]
        off: bool,
    },
    /// Send a Wake-on-LAN packet from the device to a host
    ///
    /// Needs ssh:exec and the host's MAC address from an earlier scan.
    Wake {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Device account to run it as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
    },
    /// Find out which OS one host runs
    ///
    /// Needs network:scan. A ping from the device, the host's SSH greeting, its SMB's NTLM info, and nmap -O when the device has nmap and root.
    Os {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Ask this port's SMB server too (default 445 when the last scan saw it open)
        #[arg(long)]
        smb_port: Option<u16>,
        /// Device account to run the ping / nmap as (default: the tunnel's default)
        #[arg(long)]
        account: Option<String>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Change a host's name, login, SSH port, labels or note
    ///
    /// Needs tunnels:manage.
    Edit {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Display name (empty clears it)
        #[arg(long)]
        label: Option<String>,
        /// Default login on that machine (empty clears it)
        #[arg(long)]
        user: Option<String>,
        /// SSH port on that machine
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
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
    },
    /// What Telepy saw on one host
    ///
    /// What it is, and each port's page title, server, certificate or banner.
    Show {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Add a host by hand
    Add {
        /// Tunnel name or id
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: String,
        /// Private IPv4 address
        address: String,
        /// Display name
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
    #[command(visible_alias = "remove")]
    Rm {
        /// Tunnel name or id; leave it out in a terminal to pick a device from a list
        #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
        tunnel: Option<String>,
        /// Id, address or label; leave it out in a terminal to pick a host from a list
        #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
        host: Option<String>,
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
        /// Machine-readable output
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

/// `join` 與 `rejoin` 共用的旗標：印哪一條指令、要不要等、給腳本的格式。現在只能 `--print`（在裝置上直接跑是之後的事，
/// 到時候加 `--now`，這些旗標不用改）。
/// The flags `join` and `rejoin` share: which command to print, whether to wait, the format for scripts. Only
/// `--print` for now (running it on the device comes later as `--now`; these flags stay as they are).
#[derive(Args, Debug, Clone, Default)]
pub struct JoinOutput {
    /// Print the command to run on the device: alone on standard output, the details on standard error
    #[arg(long)]
    pub print: bool,
    /// The command without sudo: the tunnel runs as a user service of the account that runs it
    #[arg(long, conflicts_with = "windows")]
    pub no_sudo: bool,
    /// The PowerShell command for a Windows PC (as administrator: a task that starts at boot)
    #[arg(long)]
    pub windows: bool,
    /// The command for an OpenWrt router: wget and no sudo, as a stock image has neither curl nor sudo
    #[arg(long, conflicts_with = "windows")]
    pub openwrt: bool,
    /// The Docker command: the tunnel runs in a container on the device
    #[arg(long, conflicts_with_all = ["windows", "openwrt", "no_sudo"])]
    pub docker: bool,
    /// The Docker Compose command: the same container, from a compose file it writes on the device
    #[arg(long, conflicts_with_all = ["windows", "openwrt", "no_sudo", "docker"])]
    pub compose: bool,
    /// Then wait until Telepy has logged in through the tunnel (Ctrl+C stops waiting, not the command)
    #[arg(long)]
    pub wait: bool,
    /// Machine-readable output: id, expires_at, level, transport, tunnel, command. The command holds a one-time secret
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
#[command(args_conflicts_with_subcommands = true)]
pub struct JoinArgs {
    #[command(subcommand)]
    pub action: Option<JoinAction>,
    /// The new tunnel's name (default: the device's hostname)
    #[arg(long)]
    pub name: Option<String>,
    /// How the device reaches Telepy: auto = its SSH port, and its web port when that is blocked (default); ssh = only the SSH port; web = only the web port
    #[arg(long, value_parser = ["auto", "ssh", "web"], default_value = "auto")]
    pub via: String,
    /// On this computer: go ahead without asking first (the script still asks before it installs anything missing)
    #[arg(long, short = 'y', conflicts_with = "print")]
    pub yes: bool,
    #[command(flatten)]
    pub out: JoinOutput,
}

impl JoinArgs {
    /// 在這台電腦上加入：沒有子指令，也不是只印指令。/ Joins this computer: no action, and not only printing the command.
    pub fn here(&self) -> bool {
        self.action.is_none() && !self.out.print
    }
}

#[derive(Subcommand, Debug)]
pub enum JoinAction {
    /// Where a join command is: waiting, registered, verified…
    ///
    /// One look at a join command by its id (the id telepy join printed, not its token).
    Status {
        /// The join command's id
        id: String,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// Wait until a join command's device is in
    ///
    /// Shows each step as the device takes it; exits 0 once Telepy has logged in through the tunnel, 1 when it failed or expired. Ctrl+C stops waiting, not the command.
    Wait {
        /// The join command's id
        id: String,
    },
    /// Cancel a join command nobody has used yet
    Cancel {
        /// The join command's id
        id: String,
    },
}

#[derive(Args, Debug)]
pub struct RmArgs {
    /// Tunnel name or id (yours, or one you are an ADMIN on); leave it out in a terminal to pick it from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// Don't ask to type the tunnel's name first (for scripts; a delete cannot be undone)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Leave the tunnel's service and the keys Telepy installed for people on the device (Telepy's own login key still goes)
    #[arg(long)]
    pub keep_device: bool,
    /// Also revoke the apps that could reach this tunnel only
    #[arg(long)]
    pub revoke_apps: bool,
    /// Machine-readable output: Telepy's report of the delete
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct RejoinArgs {
    /// Tunnel name or id (yours: only its owner can rejoin it); leave it out in a terminal to pick it from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// Run it on the device now, through its own tunnel (Linux, OpenWrt, and Windows when the tunnel starts with the computer; Telepy logs in as the account the tunnel's service needs). The tunnel restarts; nothing is retried
    #[arg(long, conflicts_with_all = ["print", "no_sudo", "windows", "openwrt", "docker", "compose"])]
    pub now: bool,
    /// Run it on this computer, which must be the tunnel's own device
    #[arg(long, conflicts_with_all = ["now", "print", "windows", "openwrt", "docker", "compose", "wait", "json"])]
    pub here: bool,
    /// With --here: go ahead without asking first
    #[arg(long, short = 'y', requires = "here")]
    pub yes: bool,
    #[command(flatten)]
    pub out: JoinOutput,
}
