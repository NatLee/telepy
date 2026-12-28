//! `telepy` 的指令列定義（clap）：`Cli`、`command()` 與子指令的列舉 `Cmd`。這些 doc comment 就是 `--help` 的文字，
//! 子指令照宣告的順序印。各子指令的參數在旁邊：`local.rs`（這台電腦上的：VPN、代理、carrier、補完、範例、移除、更新）、
//! `connect.rs`（登入、列表、ssh / scp / rsync / forward / sftp、config、exec、cp）、`manage.rs`（金鑰、session、錄影、
//! 片段、browse、lan、api）、`share.rs`（通道分享）。`password`、`mfa`、`admin` 的參數在 `account.rs`、`admin_users.rs`。
//! telepy's command line (clap): `Cli`, `command()` and the `Cmd` enum of subcommands. Their doc comments are the
//! `--help` text, and subcommands print in declaration order. Each subcommand's arguments are next door: `local.rs`
//! (this computer: VPN, proxy, carrier, completions, examples, uninstall, update), `connect.rs` (sign-in, lists,
//! ssh / scp / rsync / forward / sftp, config, exec, cp), `manage.rs` (keys, sessions, recordings, snippets, browse,
//! lan, api), `share.rs` (sharing a tunnel). The arguments of `password`, `mfa` and `admin` are in `account.rs` and `admin_users.rs`.

use super::*;

mod connect;
mod local;
mod manage;
mod share;
pub use connect::*;
pub use local::*;
pub use manage::*;
pub use share::*;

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
    if lang::current() == lang::Lang::En {
        return examples::attach(help::arrange(Cli::command(), width), width);
    }
    // 其他語言：字換掉，折行不交給 clap（見 `lang/help.rs`）。/ Another language: the texts replaced, the wrapping taken from clap (see `lang/help.rs`).
    examples::attach(help::arrange(lang::help::translate(Cli::command()), width), width).term_width(0).max_term_width(0)
}

/// 解析指令列。[`ASKED`] 的那些參數是必填，只有在能跳出選單的地方（`pick::may_ask`）才可以空著：先用放寬的定義解析，
/// 真的沒填又不能問（`--plain`、那個子指令的 `--json`），就用原本的定義再解析一次——印出來的說明、錯誤與結束碼就是沒有選單
/// 時的那些。
/// Parse the command line. The arguments of [`ASKED`] are required, except where a menu may come up (`pick::may_ask`): the
/// relaxed definition parses first, and when one is missing and asking is not possible (`--plain`, that subcommand's
/// `--json`) the strict one parses again — so the help, the errors and the exit codes are those of a telepy without a menu.
pub fn parse(mut args: Vec<std::ffi::OsString>, colour: clap::ColorChoice) -> Cli {
    // 只打了 `telepy`、又有人可以問：先從清單選一條指令（`launch.rs`），再照那一行解析。取消就照舊印出說明。
    // Only `telepy` was typed and someone can be asked: a command is picked from the list first (`launch.rs`), and that
    // line is what gets parsed. Cancelled, it is the help as before.
    let mut cancelled = false;
    if args.len() == 1 && pick::may_ask(false) {
        match launch::choose(&command()) {
            Ok(Some(words)) => {
                launch::remember(&words);
                let path: Vec<&str> = words.iter().map(String::as_str).collect();
                args.extend(words.iter().map(std::ffi::OsString::from));
                // 這一行本身就跑得起來、後面也不會再問的指令：這裡印出它的寫法。會再問的由最後那張選單印一次完整的；還缺
                // 參數的（`login`、`exec`）不印：那一行照打也跑不起來，接著印的是它的說明。
                // A command whose line runs as it is and asks nothing more: its line is printed here. One that asks prints
                // the full line once, after its last menu; one that still lacks arguments (`login`, `exec`) prints none:
                // that line would not run when typed either, and what follows is its help.
                if !asks_more(&path) && asking(command()).try_get_matches_from(args.clone()).is_ok() {
                    crate::cmd::choose::say(&path, None, &[]);
                }
            }
            // Ctrl+C：不做了，跟其他選單一樣什麼都不印。/ Ctrl+C: leave, with nothing printed, as in every other menu.
            Err(e) if e.downcast_ref::<pick::Cancelled>().is_some() => std::process::exit(130),
            // 沒選（或清單畫不出來）：就是沒有清單時的那個 `telepy`，用原本的定義，印的字一個都不差。
            // No pick (or the list could not be drawn): the `telepy` of before there was a list, by the strict definition, to the letter.
            _ => cancelled = true,
        }
    }
    let read = |cmd: clap::Command| {
        let cmd = cmd.color(colour);
        let matches = cmd.try_get_matches_from(args.clone()).map_err(without_hidden).unwrap_or_else(|e| if lang::current() == lang::Lang::En { e.exit() } else { lang::help::leave(e, &args) });
        (Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit()), matches)
    };
    if cancelled {
        return read(command()).0;
    }
    // 一看就不能問（管線、CI，或這一行有 `--plain` / `--json`）：直接用原本的定義，連 `--help` 與別的錯誤都一樣。
    // Plainly nobody to ask (a pipe, CI, or `--plain` / `--json` on the line): the strict definition at once, `--help` and
    // every other error included.
    if !pick::may_ask(false) || for_a_program(&args) {
        return read(command()).0;
    }
    let (cli, matches) = read(asking(command()));
    ui::set_plain(cli.plain);
    match lacking(&matches) {
        Some(json) if !pick::may_ask(json) => read(command()).0,
        _ => cli,
    }
}

/// 這一行（不含 `telepy`）是哪條指令、什麼參數：選單與設定頁選完之後，用選出來的那一行再解析一次（[`crate::cmd::choose::Line`]）。
/// Which command this line (without `telepy`) is, with which arguments: after the menus and the settings page, the line
/// they came to is parsed again ([`crate::cmd::choose::Line`]).
pub(crate) fn again(words: &[String]) -> anyhow::Result<Cmd> {
    let line = std::iter::once("telepy").chain(words.iter().map(String::as_str));
    let matches = asking(command()).try_get_matches_from(line)?;
    Ok(Cli::from_arg_matches(&matches)?.command)
}

/// 一行（不含 `telepy`）自己寫了哪台伺服器、哪個 token；環境變數給的不在裡面。
/// Which server and which token a line (without `telepy`) names itself; what the environment gives is not in it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct OnTheLine {
    pub server: bool,
    pub token: bool,
    pub token_file: Option<String>,
}

/// 由 clap 來認：別的選項的值可以長得跟這幾個選項一模一樣（token 的名稱是別人取的），值也可以跟環境變數的一樣。
/// clap tells them apart: another option's value may look just like one of these (a token's name is somebody else's choice), and a value may be the environment's.
pub(crate) fn on_the_line(words: &[String]) -> OnTheLine {
    let line = std::iter::once("telepy").chain(words.iter().map(String::as_str));
    let Ok(matches) = asking(Cli::command()).try_get_matches_from(line) else { return OnTheLine::default() };
    let typed = |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    let file = || matches.get_one::<PathBuf>("token_file").map(|path| path.to_string_lossy().into_owned());
    OnTheLine { server: typed("server"), token: typed("token"), token_file: typed("token_file").then(file).flatten() }
}

/// 打錯時只建議人看得到的指令與選項：clap 也會拿藏起來的（`_update`、`--fallback`）來建議。
/// Something mistyped is only answered with commands and flags people can see: clap suggests hidden ones (`_update`, `--fallback`) as well.
fn without_hidden(mut e: clap::Error) -> clap::Error {
    use clap::error::{ContextKind, ContextValue};
    // 藏起來的指令底下的也算藏起來的。/ What is under a hidden command counts as hidden too.
    fn collect(cmd: &clap::Command, seen: bool, hidden: &mut Vec<String>, shown: &mut Vec<String>) {
        for (long, hide) in cmd.get_arguments().filter_map(|a| Some((a.get_long()?, a.is_hide_set()))) {
            if seen && !hide { &mut *shown } else { &mut *hidden }.push(format!("--{long}"));
        }
        for sub in cmd.get_subcommands() {
            let seen = seen && !sub.is_hide_set();
            if seen { &mut *shown } else { &mut *hidden }.push(sub.get_name().to_string());
            collect(sub, seen, hidden, shown);
        }
    }
    let (mut hidden, mut shown) = (Vec::new(), Vec::new());
    collect(&command(), true, &mut hidden, &mut shown);
    hidden.retain(|name| !shown.contains(name));
    let seen = |name: &String| !hidden.contains(name);
    // `'ls --online' exists`：打錯地方的選項，說它是哪個指令的。/ `'ls --online' exists`: a flag typed in the wrong place, and whose it is.
    let of_seen = |tip: &clap::builder::StyledStr| !hidden.iter().any(|name| tip.to_string().starts_with(&format!("'{name} ")));
    for kind in [ContextKind::SuggestedSubcommand, ContextKind::SuggestedArg, ContextKind::Suggested] {
        let left = match e.remove(kind) {
            Some(ContextValue::Strings(near)) => Some(near.into_iter().filter(seen).collect::<Vec<_>>()).filter(|near| !near.is_empty()).map(ContextValue::Strings),
            Some(ContextValue::String(near)) => Some(near).filter(seen).map(ContextValue::String),
            Some(ContextValue::StyledStrs(tips)) => Some(tips.into_iter().filter(of_seen).collect::<Vec<_>>()).filter(|tips| !tips.is_empty()).map(ContextValue::StyledStrs),
            other => other,
        };
        if let Some(left) = left {
            e.insert(kind, left);
        }
    }
    e
}

/// 這一行是不是寫明了要給程式讀的格式（`--plain`、`--json`，在 `--` 之前）。解析之前就看：這樣連說明與別的錯誤都跟沒有
/// 選單時一樣。某個選項的值剛好是這兩個字也算——頂多是不問。
/// Whether the line asks for the format a program reads (`--plain`, `--json`, before a `--`). Looked at before parsing, so
/// that the help and every other error are those of a telepy without a menu too. An option's value that happens to be one
/// of the two counts as well: at worst nobody is asked.
pub(crate) fn for_a_program(args: &[std::ffi::OsString]) -> bool {
    args.iter().skip(1).take_while(|a| *a != "--").any(|a| a == "--plain" || a == "--json")
}

/// 必填、但有人可以問時能空著的位置參數：子指令（一層一層）與參數的名字。空著的那一個由選單補上（`cmd/choose.rs`）。
/// `mut_arg` 會把參數移到最後，所以這些子指令的位置參數都寫明 `index`：不然 `ssh -- uptime` 的 `uptime` 會被當成通道。
/// The required positionals that may be left out when someone can be asked: the subcommand, level by level, and the
/// argument's name. A menu fills in the one left out (`cmd/choose.rs`). `mut_arg` moves an argument to the end, so the
/// positionals of these subcommands carry an explicit `index`; else `uptime` in `ssh -- uptime` would be read as the tunnel.
pub(crate) const ASKED: &[(&[&str], &str)] = &[
    (&["login"], "url"),
    (&["ssh"], "target"),
    (&["sftp"], "target"),
    (&["keys", "check"], "target"),
    (&["sessions", "end"], "id"),
    (&["recordings", "play"], "id"),
    (&["lan", "ls"], "tunnel"),
    (&["lan", "map"], "tunnel"),
    (&["lan", "scan"], "tunnel"),
    (&["lan", "schedule"], "tunnel"),
    (&["lan", "check"], "tunnel"),
    (&["lan", "check"], "host"),
    (&["lan", "wake"], "tunnel"),
    (&["lan", "wake"], "host"),
    (&["lan", "os"], "tunnel"),
    (&["lan", "os"], "host"),
    (&["lan", "watch"], "tunnel"),
    (&["lan", "watch"], "host"),
    (&["lan", "show"], "tunnel"),
    (&["lan", "show"], "host"),
    (&["lan", "edit"], "tunnel"),
    (&["lan", "edit"], "host"),
    (&["lan", "rm"], "tunnel"),
    (&["lan", "rm"], "host"),
    (&["run"], "snippet"),
    (&["browse", "text"], "id"),
    (&["browse", "shot"], "id"),
    (&["browse", "close"], "id"),
    (&["admin", "users", "approve"], "name"),
    (&["admin", "users", "decline"], "name"),
    (&["forward"], "target"),
    (&["forward"], "to"),
    (&["rm"], "tunnel"),
    (&["rejoin"], "tunnel"),
    (&["share", "add"], "tunnel"),
    (&["share", "add"], "who"),
    (&["share", "edit"], "tunnel"),
    (&["share", "edit"], "who"),
    (&["share", "rm"], "tunnel"),
    (&["share", "rm"], "who"),
    (&["share", "approve"], "request"),
    (&["share", "decline"], "request"),
    (&["share", "group", "edit"], "group"),
    (&["share", "group", "rm"], "group"),
];

/// 說了「不要問我」的旗標：帶著它，[`ASKED`] 的參數就不能空著（照原本的定義，印說明、結束碼 2），選單不出來。`rm --yes`
/// 沒寫通道時出選單的話，選一下、按一次 Enter 就刪掉了，中間沒有任何確認；`rejoin --here -y`、`share … --yes` 同理。
/// The flags that say "don't ask me": with one, an argument of [`ASKED`] may not be left out (the strict definition:
/// the help, exit 2) and no menu comes up. A menu for `rm --yes` without a tunnel would delete on one pick and one
/// Enter, with no check at all in between; `rejoin --here -y` and `share … --yes` likewise.
pub(crate) const NEVER_WITH: &[(&[&str], &str)] = &[(&["rm"], "yes"), (&["rejoin"], "yes"), (&["share", "add"], "yes"), (&["share", "edit"], "yes"), (&["share", "rm"], "yes"), (&["share", "approve"], "yes"), (&["share", "decline"], "yes"), (&["share", "group", "edit"], "yes"), (&["share", "group", "rm"], "yes")];

/// 參數本來就可以不填、沒填時自己會跳出選單的子指令（不在 [`ASKED`] 裡）。/ The subcommands whose argument was optional all along and that open a menu themselves when it is missing (not in [`ASKED`]).
const ASKING_ANYWAY: &[&[&str]] = &[&["status"], &["vpn"], &["proxy"], &["config", "install"], &["config", "remove"]];

/// 這條指令（沒有任何參數）還會不會再跳出選單、選完自己印出完整的指令。/ Whether this command, given no arguments, opens a menu of its own and prints the full command after it.
fn asks_more(path: &[&str]) -> bool {
    ASKED.iter().any(|(p, _)| *p == path) || ASKING_ANYWAY.contains(&path)
}

/// [`ASKED`] 的參數可以空著的定義。/ The definition in which the arguments of [`ASKED`] may be left out.
fn asking(cmd: clap::Command) -> clap::Command {
    fn relax(cmd: clap::Command, path: &[&str], arg: &'static str) -> clap::Command {
        match path.split_first() {
            None => cmd.arg_required_else_help(false).mut_arg(arg, |a| a.required(false)),
            Some((first, rest)) => cmd.mut_subcommand(first, |sub| relax(sub, rest, arg)),
        }
    }
    ASKED.iter().fold(cmd, |cmd, (path, arg)| relax(cmd, path, arg))
}

/// 這一行是不是少了 [`ASKED`] 的某個參數；少了的話，那個子指令（或它上面的哪一層）有沒有要 `--json`（要了就不能問）。
/// Whether this line lacks one of the arguments of [`ASKED`]; when it does, whether that subcommand (or a level above it)
/// was given `--json`, which means nobody is to be asked.
fn lacking(matches: &clap::ArgMatches) -> Option<bool> {
    let set = |m: &clap::ArgMatches, flag: &str| m.try_get_one::<bool>(flag).ok().flatten().copied().unwrap_or(false);
    ASKED.iter().find_map(|(path, arg)| {
        let (leaf, asked) = path.iter().try_fold((matches, false), |(m, asked), name| m.subcommand().filter(|(n, _)| n == name).map(|(_, sub)| (sub, asked || set(sub, "json"))))?;
        let given = leaf.try_contains_id(arg).unwrap_or(true);
        let never = NEVER_WITH.iter().any(|(of, flag)| of == path && set(leaf, flag));
        (!given).then_some(asked || never)
    })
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
    /// Copy files and folders to or from a device over SSH
    ///
    /// Write a remote side as <tunnel>[@account]:<path>. On a terminal telepy shows one progress for the whole copy and replaces a file only once all of it has arrived; into a pipe or with --plain, your system's scp copies.
    Scp(ScpArgs),
    /// Browse a device's files and copy them, at an sftp prompt
    ///
    /// ls, cd, get, put, rm and the rest of sftp's commands, all over one sign-in. Copies show one progress, as with `telepy scp`; Ctrl+C stops a copy without leaving, and Tab completes names on both sides. When the commands come from a pipe, or with --plain, your system's sftp runs.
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
    /// TCP, plus names under chosen domains; ping and UDP too when the device has Telepy's carrier, a small program that runs there only while the VPN does (--no-carrier leaves it out). Everything goes through the device, so sites see its address; name networks, or add --lan-only for the ones the device itself is on, and only those do. It needs admin rights on this computer, asked the way you chose: sudo, Touch ID, Windows' prompt or the Telepy VPN service.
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
    /// Who can use your tunnels: share, change, take back
    ///
    /// Without a subcommand it lists who can use the tunnels you manage. A person is written as their username, a group as group:<name>. Changing it needs the tunnels:share permission: a sign-in without it is asked to sign in again for it.
    Share(ShareArgs),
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
    /// The language telepy speaks to you
    ///
    /// English, Traditional Chinese or Japanese. Nothing chosen: the one of this computer. A pipe, --plain and --json stay in English, so scripts read the same words everywhere. TELEPY_LANG=en (zh-TW, ja) sets it for one run.
    Language(lang::LanguageArgs),
    /// Remove the telepy CLI from this computer (your tunnels stay)
    ///
    /// The telepy command goes, with what it put on this computer (sign-in, settings, the VPN service, the completion line): everything is listed first, then it asks. Your tunnels are not touched: they stay in Telepy, and one that runs on this computer keeps running. `telepy rm <tunnel>` deletes a tunnel.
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
    /// The part of `telepy update` that needs admin rights (putting the new telepy in place), started with sudo
    #[command(name = "_update")]
    #[command(hide = true)]
    UpdateHelper(UpdateHelperArgs),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 看得到的每個參數都說自己是什麼；有預設值的，`--help` 的那一段看得到它（clap 自己的 `[default: …]`，或寫在說明裡）。
    /// Every argument that can be seen says what it is, and one with a default shows it in its part of `--help` (clap's own
    /// `[default: …]`, or in the text).
    #[test]
    fn every_argument_says_what_it_is_and_its_default() {
        fn walk(cmd: &mut clap::Command, path: &str, silent: &mut Vec<String>) {
            // 值會折行、有空白的會加引號，比對時都拿掉。/ A value wraps, and one with spaces is quoted: both are left out of the comparison.
            let plain = |s: &str| s.chars().filter(|c| !c.is_whitespace() && *c != '"').collect::<String>();
            let long = plain(&cmd.render_long_help().to_string());
            for a in cmd.get_arguments().filter(|a| !a.is_hide_set()) {
                let name = a.get_long().map_or_else(|| a.get_id().to_string(), |l| format!("--{l}"));
                let said = a.get_long_help().or_else(|| a.get_help()).map(|h| h.to_string()).unwrap_or_default();
                let default = a.get_default_values().iter().map(|v| v.to_string_lossy()).collect::<Vec<_>>().join(" ");
                let told = default.is_empty() || !a.get_action().takes_values() || said.contains("default") || long.contains(&plain(&format!("[default: {default}]")));
                if said.trim().is_empty() || !told {
                    silent.push(format!("{path} {name}"));
                }
            }
            for sub in cmd.get_subcommands_mut().filter(|s| !s.is_hide_set()) {
                let path = format!("{path} {}", sub.get_name());
                walk(sub, &path, silent);
            }
        }
        let (mut cmd, mut silent) = (command(), Vec::new());
        cmd.build();
        walk(&mut cmd, "telepy", &mut silent);
        assert!(silent.is_empty(), "no description, or a default that is not told: {silent:#?}");
    }

    /// 藏起來的指令、選項不拿來建議；看得到的照 clap 原本的說法。/ Hidden commands and flags are not suggested; what can be seen is, in clap's own words.
    #[test]
    fn only_what_can_be_seen_is_suggested() {
        for (line, tip) in [
            ("telepy updat", Some("a similar subcommand exists: 'update'")),
            ("telepy upd", Some("a similar subcommand exists: 'update'")),
            ("telepy config fallbak", None),
            ("telepy ssh box --falback", Some("to pass '--falback' as a value, use '-- --falback'")),
            ("telepy exec --timeot 3 box -- true", Some("a similar argument exists: '--timeout'")),
            ("telepy --revoke-apps rm box", Some("'rm --revoke-apps' exists")),
            ("telepy --bypass x _vpn", None),
        ] {
            let e = command().try_get_matches_from(line.split(' ')).map(|_| ()).unwrap_err();
            let (before, said) = (e.to_string(), without_hidden(e).to_string());
            assert_eq!(said.lines().find_map(|l| l.trim().strip_prefix("tip: ")), tip, "{line}: {before}");
        }
    }

    /// [`ASKED`] 的每一個：放寬的定義可以空著（`lacking` 認得出來，`--json` 也看得到），原本的定義不行；填了就兩邊都一樣。
    /// 位置參數的順序不能因為放寬而變（`mut_arg` 會把沒寫 `index` 的移到最後）。
    /// Each of [`ASKED`]: the relaxed definition lets it be missing (`lacking` tells, and sees `--json`), the strict one
    /// doesn't; given, both read the same. Relaxing must not reorder the positionals (`mut_arg` moves one without an
    /// `index` to the end).
    #[test]
    fn every_asked_argument_may_be_missing_only_in_the_relaxed_definition() {
        let leaf = |cmd: &clap::Command, path: &[&str]| path.iter().fold(cmd.clone(), |c, name| c.find_subcommand(name).unwrap_or_else(|| panic!("{path:?}")).clone());
        let mut paths: Vec<&[&str]> = ASKED.iter().map(|(path, _)| *path).collect();
        paths.dedup();
        for path in paths {
            let args: Vec<&str> = ASKED.iter().filter(|(p, _)| *p == path).map(|(_, arg)| *arg).collect();
            let line = |more: &[&'static str]| -> Vec<&'static str> { [&["telepy"], path, more].concat() };
            let (strict, relaxed) = (leaf(&command(), path), leaf(&asking(command()), path));
            // 照位置排（`get_positionals` 給的是定義的順序，`mut_arg` 動過的排到後面）。/ By place (`get_positionals` goes by definition order, and `mut_arg` moves what it touched to the end).
            let places = |c: &clap::Command| {
                let mut all: Vec<(Option<usize>, String)> = c.get_positionals().map(|a| (a.get_index(), a.get_id().to_string())).collect();
                all.sort();
                all
            };
            assert_eq!(places(&strict), places(&relaxed), "{path:?}");
            assert!(strict.get_positionals().all(|a| a.get_index().is_some()), "{path:?}");
            // 這個子指令在表裡的參數是它最前面的幾個位置參數，照順序。/ The subcommand's arguments in the table are its first positionals, in order.
            assert_eq!(places(&strict).iter().take(args.len()).map(|(_, id)| id.as_str()).collect::<Vec<_>>(), args, "{path:?}");
            let values: Vec<&str> = args.iter().map(|arg| if ["id", "request"].contains(arg) { "7" } else { "box" }).collect();
            // 從一個都沒給，到只差最後一個：放寬的定義都讀得了、認得出少了，原本的定義都不行。
            // From none given to all but the last: the relaxed definition reads each and tells something is missing, the strict one reads none.
            for given in 0..args.len() {
                let some = line(&values[..given]);
                let read = asking(command()).try_get_matches_from(some.clone()).unwrap_or_else(|e| panic!("{some:?}: {e}"));
                assert_eq!(lacking(&read), Some(false), "{some:?}");
                assert!(Cli::from_arg_matches(&read).is_ok(), "{some:?}: the fields take a missing value");
                assert!(command().try_get_matches_from(some.clone()).is_err(), "{some:?}: the strict one needs {:?}", &args[given..]);
            }
            if strict.get_arguments().any(|a| a.get_id() == "json") {
                assert_eq!(lacking(&asking(command()).try_get_matches_from(line(&["--json"])).unwrap()), Some(true), "{path:?}: --json means nobody is asked");
            }
            for cmd in [command(), asking(command())] {
                assert_eq!(lacking(&cmd.try_get_matches_from(line(&values)).unwrap_or_else(|e| panic!("{path:?}: {e}"))), None, "{path:?}");
            }
        }
        // 上一層的 `--json` 也算。別的指令不受影響。/ A `--json` one level up counts too. Other commands are not affected.
        let read = |args: &[&str]| lacking(&asking(command()).try_get_matches_from([&["telepy"], args].concat()).unwrap());
        assert_eq!(read(&["sessions", "--json", "end"]), Some(true));
        assert_eq!(read(&["sessions"]), None);
        assert_eq!(read(&["ls", "--json"]), None);
        assert_eq!(read(&["lan", "scan", "--subnet", "192.168.1.0/24"]), Some(false));
        assert_eq!(read(&["lan", "scan", "box", "--subnet", "192.168.1.0/24"]), None);
        assert_eq!(read(&["lan", "wake", "box"]), Some(false), "the host is still missing");
        assert_eq!(read(&["lan", "add", "box", "192.168.1.9"]), None);
        assert_eq!(read(&["browse", "close", "--json"]), Some(true));
        assert_eq!(read(&["browse", "box"]), None);
        assert_eq!(read(&["run", "deploy"]), None, "the device of `run` was optional all along");
        // 說了「不要問我」的旗標：少了通道也不出選單（照原本的定義，說明與結束碼 2）；不帶它就可以問。
        // A flag that says "don't ask me": no menu for the tunnel left out (the strict definition: the help, exit 2); without it, asking is fine.
        for (args, never) in [(&["rm"][..], false), (&["rm", "--yes"], true), (&["rm", "-y", "--keep-device"], true), (&["rm", "--keep-device"], false), (&["rejoin"], false), (&["rejoin", "--now"], false), (&["rejoin", "--here"], false), (&["rejoin", "--here", "-y"], true)] {
            assert_eq!(read(args), Some(never), "{args:?}");
        }
        assert_eq!(read(&["rm", "box", "--yes"]), None);
        assert_eq!(read(&["rejoin", "box", "--here", "-y"]), None);
        // 有 `--yes` 的每一條都要在那張表裡：少了一條，它就會照樣出選單、或晚一步才說少了什麼。只有這兩條照舊可以選：`keys check` 放上去的是自己的金鑰，選哪一台就是放到哪一台；`run` 的
        // `--yes` 只跳過標了「先問」的那一次確認。/ Every command that has `--yes` is in that table: one left out would bring up its menu all the same, or say only later what is missing. Only these two still let one pick: `keys check`
        // puts one's own key on the device that is picked, and with `run` it only skips the confirmation of a snippet marked "ask first".
        let quiet = |path: &[&str]| path.iter().try_fold(Cli::command(), |cmd, name| cmd.find_subcommand(name).cloned()).is_some_and(|cmd| cmd.get_arguments().any(|arg| arg.get_id() == "yes"));
        let left: Vec<&[&str]> = ASKED.iter().map(|(path, _)| *path).filter(|path| quiet(path) && !NEVER_WITH.contains(&(*path, "yes"))).collect();
        assert_eq!(left, [&["keys", "check"][..], &["run"]]);
        // 這一行寫明要給程式讀的格式：解析之前就知道不問。/ A line that asks for the format a program reads: known before parsing that nobody is asked.
        let line = |args: &[&str]| for_a_program(&[&["telepy"], args].concat().into_iter().map(std::ffi::OsString::from).collect::<Vec<_>>());
        for (args, plain) in [(&["--plain", "lan", "wake"][..], true), (&["lan", "ls", "--json"], true), (&["ssh", "box", "--", "ls", "--json"], false), (&["lan", "wake"], false), (&["ssh", "--", "--plain"], false)] {
            assert_eq!(line(args), plain, "{args:?}");
        }
    }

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
