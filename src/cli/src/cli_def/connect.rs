//! 登入與連進裝置的子指令的參數：`login`、`ls`、`status`、ssh 共用的選項、`ssh` / `scp` / `rsync` / `forward` / `sftp`、
//! `config`、`exec`、`cp`。
//! Arguments of signing in and getting into devices: `login`, `ls`, `status`, the shared ssh options,
//! `ssh` / `scp` / `rsync` / `forward` / `sftp`, `config`, `exec`, `cp`.

use super::*;

#[derive(Args, Debug)]
pub struct LoginArgs {
    /// Telepy server URL, e.g. https://telepy.example.com; leave it out in a terminal to be asked for it
    #[arg(index = 1, required = true)]
    pub url: Option<String>,
    /// Sign in with an API token (personal: the API page; machine: the tunnel's page) instead of the browser; - reads it from standard input
    #[arg(long = "with-token", alias = "api-token")]
    pub with_token: Option<String>,
    /// Scopes to ask for (space-separated)
    #[arg(long, default_value = DEFAULT_SCOPE)]
    pub scope: String,
    /// Print the sign-in URL instead of opening a browser; you still approve on this computer
    #[arg(long)]
    pub no_browser: bool,
    /// Sign in with a code you approve on any device (picked by itself over SSH when the server offers it)
    #[arg(long, conflicts_with = "no_device")]
    pub device: bool,
    /// Never sign in with a code, even over SSH: approve in a browser on this computer
    #[arg(long)]
    pub no_device: bool,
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
    /// Tunnel name or id; leave it out in a terminal to pick one from a list (with only one tunnel, as with a tunnel token, it is that one)
    #[arg(add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Clone, Default)]
pub struct SshOpts {
    /// Private key for both hops (adds IdentityFile + IdentitiesOnly; default: the keys your ssh offers by itself)
    #[arg(short = 'i', long, value_hint = clap::ValueHint::FilePath)]
    pub identity: Option<PathBuf>,
    /// Extra option for ssh, e.g. --ssh-opt "-L 8080:localhost:80" (repeatable)
    #[arg(long = "ssh-opt", allow_hyphen_values = true)]
    pub ssh_opt: Vec<String>,
    /// How to reach Telepy: auto = its SSH port, and its web port when that doesn't answer (default); ssh = only the SSH port; web = only the web port
    #[arg(long, value_parser = ["auto", "ssh", "web"], default_value = "auto", env = "TELEPY_SSH_VIA", hide_env_values = true)]
    pub via: String,
    /// No longer used: --via auto switches ports by itself (kept so older scripts still run)
    #[arg(long, hide = true, env = "TELEPY_SSH_FALLBACK", hide_env_values = true)]
    pub fallback: Option<String>,
    /// Skip Telepy's check that your SSH key gets in before connecting (also TELEPY_NO_KEY_CHECK=1)
    #[arg(long)]
    pub no_check: bool,
}

#[derive(Args, Debug)]
pub struct SshArgs {
    /// <tunnel>[@account] (account@tunnel works too); leave it out in a terminal to pick a device from a list
    ///
    /// A machine behind the device: <tunnel>[@account]/[login@]<host>[:port], the host by its label or address from
    /// `telepy lan ls`. <tunnel>/ alone lists them to pick from. You sign in to that machine with your own key or
    /// password; a key just for it goes in --ssh-opt "-i <file>".
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::ssh_target))]
    pub target: Option<String>,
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
    /// Sign in to the device again instead of using the connection kept from the last time
    ///
    /// After a shell is left, its signed-in connection stays for 5 minutes (TELEPY_SSH_KEEP: minutes, 0 = never), and the
    /// next `telepy ssh` to that device uses it. Not on Windows.
    #[arg(long)]
    pub new: bool,
    /// Command to run instead of a shell (after --)
    #[arg(index = 2, last = true)]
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
    /// Private key for both hops (default: the keys your ssh offers by itself). Long form only: rsync's own -i is --itemize-changes
    #[arg(long, value_hint = clap::ValueHint::FilePath)]
    pub identity: Option<PathBuf>,
    /// Extra option for ssh, e.g. --ssh-opt "-o ServerAliveInterval=30" (repeatable)
    #[arg(long = "ssh-opt", allow_hyphen_values = true)]
    pub ssh_opt: Vec<String>,
    /// How to reach Telepy: auto = its SSH port, and its web port when that doesn't answer (default); ssh = only the SSH port; web = only the web port
    #[arg(long, value_parser = ["auto", "ssh", "web"], default_value = "auto", env = "TELEPY_SSH_VIA", hide_env_values = true)]
    pub via: String,
    /// No longer used: --via auto switches ports by itself (kept so older scripts still run)
    #[arg(long, hide = true, env = "TELEPY_SSH_FALLBACK", hide_env_values = true)]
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
    /// <tunnel>[@account] (account@tunnel works too); leave it out in a terminal to pick a device from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
    /// What to reach, as the device sees it: <host>[:port]. A LAN host's address, label or id, or localhost for the device itself; without a port, the host's first web port. Leave it out in a terminal to pick one of the ports Telepy knows behind the device
    #[arg(index = 2, required = true, add = ArgValueCompleter::new(complete::lan_host))]
    pub to: Option<String>,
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
    /// <tunnel>[@account] (account@tunnel works too); leave it out in a terminal to pick a device from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::target))]
    pub target: Option<String>,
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
        /// Tunnels (names or ids); omit with --all, or in a terminal to tick them in a list
        #[arg(add = ArgValueCompleter::new(complete::tunnel))]
        tunnels: Vec<String>,
        /// Every tunnel you can use
        #[arg(long)]
        all: bool,
        /// Print the blocks instead of writing them
        #[arg(long)]
        print: bool,
        /// Write the blocks into this file only (for example ~/.ssh/config itself, as before), not into Telepy's own file under ~/.ssh/telepy.d (the default); `config update` doesn't keep it current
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
    /// Take tunnels out of your ssh config (the tunnels stay)
    ///
    /// Only the file `config install` wrote changes; with --all it is deleted. `telepy rm <tunnel>` deletes a tunnel.
    #[command(visible_alias = "rm")]
    Remove {
        /// Tunnels (names or ids); omit with --all, or in a terminal to tick them in a list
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
    /// What to copy: a file here, or <tunnel>[@account]:<path>
    #[arg(add = ArgValueCompleter::new(complete::cp_side))]
    pub from: String,
    /// Where to put it: a path here, or <tunnel>[@account]:<path>
    #[arg(add = ArgValueCompleter::new(complete::cp_side))]
    pub to: String,
}
