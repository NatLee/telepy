//! `telepy share` 的參數：誰能用（ls）、分享（add）、修改（edit）、取消（rm）。給什麼（權限、帳號、期限）在 add 和 edit
//! 是同一組旗標（[`AccessArgs`]）。
//! Arguments of `telepy share`: who can use a tunnel (ls), share it (add), change a share (edit), take it back (rm).
//! What is given (permission, accounts, end) is the same set of flags for `add` and `edit` ([`AccessArgs`]).

use super::*;
use crate::cmd::share::until::{self, End};

#[derive(Args, Debug, Default, PartialEq)]
pub struct ShareArgs {
    #[command(subcommand)]
    pub action: Option<ShareAction>,
    /// Machine-readable output (for the list)
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum ShareAction {
    /// Who can use a tunnel; without one, every tunnel you manage
    ///
    /// What `telepy share` does when no subcommand is given. With a tunnel: each person and group, their permission, the accounts they can sign in to and when it ends. --who turns it around: the tunnels one person can use.
    Ls(ShareLs),
    /// Share a tunnel with a person or a group
    ///
    /// `telepy share add nas alice --account pi` shares at once. What you leave out is asked in a terminal: which tunnel, who, then one page for the permission, the accounts and the end that says what they will be able to do. A script has to say which accounts: --account, --no-accounts or --permission admin; only a tunnel without any accounts yet needs none of them.
    Add(ShareAdd),
    /// Change what somebody you share a tunnel with can do
    ///
    /// Only what you write changes; the rest stays as it is. With none of it, a terminal opens the page of `telepy share add`, starting from what they have now.
    Edit(ShareEdit),
    /// Stop sharing a tunnel with a person or a group
    ///
    /// Their connections through Telepy end, and the keys Telepy put on the device for them come off. When it reaches further (people they shared with, tokens they made, a group that still lets them in), it says so first and asks.
    #[command(visible_alias = "remove")]
    Rm(ShareRm),
}

#[derive(Args, Debug, Default, PartialEq)]
pub struct ShareLs {
    /// Tunnel name or id (default: every tunnel you manage)
    #[arg(add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// Only this person: the tunnels they can use, and through which group
    #[arg(long, value_name = "PERSON")]
    pub who: Option<String>,
    /// Also list the members of each group
    #[arg(long)]
    pub members: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Default, PartialEq)]
pub struct ShareAdd {
    /// Tunnel name or id (yours, or one you are an ADMIN on); leave it out in a terminal to pick it from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// A username, or group:<name> for a group; leave it out in a terminal to pick from a list
    #[arg(index = 2, required = true)]
    pub who: Option<String>,
    #[command(flatten)]
    pub access: AccessArgs,
    /// Don't ask, also when it changes something for other people (for scripts)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Default, PartialEq)]
pub struct ShareEdit {
    /// Tunnel name or id (yours, or one you are an ADMIN on); leave it out in a terminal to pick it from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// A username, or group:<name> for a group; leave it out in a terminal to pick from a list
    #[arg(index = 2, required = true)]
    pub who: Option<String>,
    #[command(flatten)]
    pub access: AccessArgs,
    /// Keep this tunnel token of theirs, which would stop working when they are no longer an ADMIN; it becomes yours (repeat for more)
    // 名稱可以是 `-bot`：這裡寫的是別人取的名字，照印的打要收。/ A name may be `-bot`: it is somebody else's choice, and the command as printed has to be taken.
    #[arg(long, value_name = "NAME", allow_hyphen_values = true)]
    pub keep_token: Vec<String>,
    /// Don't ask, also when it changes something for other people (for scripts)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Default, PartialEq)]
pub struct ShareRm {
    /// Tunnel name or id (yours, or one you are an ADMIN on); leave it out in a terminal to pick it from a list
    #[arg(index = 1, required = true, add = ArgValueCompleter::new(complete::tunnel))]
    pub tunnel: Option<String>,
    /// A username, or group:<name> for a group; leave it out in a terminal to pick from a list
    #[arg(index = 2, required = true)]
    pub who: Option<String>,
    /// Keep this tunnel token of theirs, which would stop working; it becomes yours (repeat for more)
    #[arg(long, value_name = "NAME", allow_hyphen_values = true)]
    pub keep_token: Vec<String>,
    /// Go ahead although they still get in through a group, as the group says (--yes alone doesn't)
    #[arg(long)]
    pub back_to_group: bool,
    /// Don't ask, also when it changes something for other people (for scripts)
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

/// 給什麼：權限、可登入的帳號、期限。沒寫的，`add` 用預設（帳號沒有預設，一定要說），`edit` 照舊。
/// What is given: the permission, the accounts to sign in to, the end. What isn't said: for `add` the default (the
/// accounts have none and must be said), for `edit` what it was.
#[derive(Args, Clone, Debug, Default, PartialEq)]
pub struct AccessArgs {
    /// view = see the tunnel and its state, edit = change its settings too, admin = every account, share it, delete it (default for a new share: view)
    #[arg(long, value_enum, value_name = "LEVEL", ignore_case = true)]
    pub permission: Option<Permission>,
    /// An account on the device they can sign in to (repeat for more); these replace the ones they have
    #[arg(long, value_name = "NAME", conflicts_with = "no_accounts")]
    pub account: Vec<String>,
    /// No account: they see the tunnel but can't sign in
    #[arg(long)]
    pub no_accounts: bool,
    /// Ends this long from now: 30m, 8h, 7d, 4w
    #[arg(long = "for", value_name = "LENGTH", conflicts_with = "until", value_parser = until::length)]
    pub for_: Option<i64>,
    /// Ends when this day is over (2026-12-31) or at this time (2026-12-31T18:00), by this computer's clock; or never (default for a new share: never)
    #[arg(long, value_name = "WHEN", value_parser = until::end)]
    pub until: Option<End>,
}

impl AccessArgs {
    /// 寫的東西互相矛盾：「管理」就是每一個帳號，旁邊不能再寫帳號。沒有 = None。
    /// What was written contradicts itself: ADMIN is every account, so no accounts can stand next to it. None when it doesn't.
    pub fn contradicts(&self) -> Option<&'static str> {
        (self.permission == Some(Permission::Admin) && (self.no_accounts || !self.account.is_empty())).then(|| ts!("--permission admin is every account of the device: leave out --account and --no-accounts, or give view or edit."))
    }
}

/// 對一條通道的權限，低的在前。/ What one may do with a tunnel, the least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Permission {
    View,
    Edit,
    Admin,
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    /// 設計裡寫的每一種寫法，讀出來就是那個意思；自相矛盾、少了東西的，結束在用法錯誤。
    /// Every way the design writes it reads as what it means; what contradicts itself or lacks something ends as a usage error.
    #[test]
    fn sharing_reads_what_the_design_writes() {
        let s = |text: &str| Some(text.to_string());
        let list = |all: &[&str]| all.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let read = |line: &str| match Cli::from_arg_matches(&command().try_get_matches_from(line.split(' '))?)?.command {
            Cmd::Share(a) => Ok::<_, clap::Error>(a),
            other => panic!("{line}: {other:?}"),
        };
        let action = |action| ShareArgs { action: Some(action), json: false };
        let add = |who: &str, access| ShareAdd { tunnel: s("nas"), who: s(who), access, ..Default::default() };
        let edit = |who: &str, access| ShareEdit { tunnel: s("nas"), who: s(who), access, ..Default::default() };
        let rm = |who: &str| ShareRm { tunnel: s("nas"), who: s(who), ..Default::default() };
        let what = AccessArgs::default;
        for (line, want) in [
            ("telepy share", ShareArgs::default()),
            ("telepy share --json", ShareArgs { action: None, json: true }),
            ("telepy share ls", action(ShareAction::Ls(ShareLs::default()))),
            ("telepy share ls nas --members", action(ShareAction::Ls(ShareLs { tunnel: s("nas"), members: true, ..Default::default() }))),
            ("telepy share ls --who alice --json", action(ShareAction::Ls(ShareLs { who: s("alice"), json: true, ..Default::default() }))),
            ("telepy share add nas alice", action(ShareAction::Add(add("alice", what())))),
            ("telepy share add nas alice --account pi", action(ShareAction::Add(add("alice", AccessArgs { account: list(&["pi"]), ..what() })))),
            (
                "telepy share add nas group:ops --permission edit --account pi --account root --for 7d --yes",
                action(ShareAction::Add(ShareAdd { yes: true, ..add("group:ops", AccessArgs { permission: Some(Permission::Edit), account: list(&["pi", "root"]), for_: Some(7 * 86_400), ..what() }) })),
            ),
            // 伺服器回的是大寫：從 `--json` 抄過來也行。/ The server answers in capitals: copied from `--json` it reads the same.
            (
                "telepy share add nas alice --permission ADMIN --until 2126-12-31T23:59:59Z -y",
                action(ShareAction::Add(ShareAdd { yes: true, ..add("alice", AccessArgs { permission: Some(Permission::Admin), until: Some(End::At(4_954_435_199)), ..what() }) })),
            ),
            ("telepy share add nas user-id:7 --no-accounts --json", action(ShareAction::Add(ShareAdd { json: true, ..add("user-id:7", AccessArgs { no_accounts: true, ..what() }) }))),
            (
                "telepy share edit nas alice --until never --keep-token deploy-bot --keep-token nightly",
                action(ShareAction::Edit(ShareEdit { keep_token: list(&["deploy-bot", "nightly"]), ..edit("alice", AccessArgs { until: Some(End::Never), ..what() }) })),
            ),
            ("telepy share edit nas group-id:12 --permission view --account pi", action(ShareAction::Edit(edit("group-id:12", AccessArgs { permission: Some(Permission::View), account: list(&["pi"]), ..what() })))),
            ("telepy share rm nas alice", action(ShareAction::Rm(rm("alice")))),
            ("telepy share rm nas carol --keep-token -bot --keep-token=-7 -y", action(ShareAction::Rm(ShareRm { keep_token: list(&["-bot", "-7"]), yes: true, ..rm("carol") }))),
            ("telepy share remove nas carol --keep-token deploy-bot --yes", action(ShareAction::Rm(ShareRm { keep_token: list(&["deploy-bot"]), yes: true, ..rm("carol") }))),
            ("telepy share rm nas bob --back-to-group --json", action(ShareAction::Rm(ShareRm { back_to_group: true, json: true, ..rm("bob") }))),
        ] {
            assert_eq!(read(line).unwrap_or_else(|e| panic!("{line}: {e}")), want, "{line}");
        }
        for (line, kind) in [
            ("telepy share nas", ErrorKind::InvalidSubcommand),
            ("telepy share add nas", ErrorKind::MissingRequiredArgument),
            ("telepy share add nas alice --account pi --no-accounts", ErrorKind::ArgumentConflict),
            ("telepy share add nas alice --account pi --for 8h --until never", ErrorKind::ArgumentConflict),
            ("telepy share add nas alice --permission owner", ErrorKind::InvalidValue),
            ("telepy share add nas alice --for 1y", ErrorKind::ValueValidation),
            ("telepy share add nas alice --until 2020-12-31", ErrorKind::ValueValidation),
            ("telepy share edit nas alice --back-to-group", ErrorKind::UnknownArgument),
            ("telepy share rm nas alice --account pi", ErrorKind::UnknownArgument),
        ] {
            assert_eq!(read(line).map_err(|e| e.kind()).expect_err(line), kind, "{line}");
        }
        // 「管理」本來就是每一個帳號：再寫帳號是矛盾，不猜哪一個才算數。/ ADMIN is every account: naming accounts next to it contradicts itself, and nobody guesses which counts.
        for (flags, wrong) in [("--permission admin --account pi", true), ("--permission admin --no-accounts", true), ("--permission admin", false), ("--permission edit --account pi", false), ("--no-accounts", false)] {
            let line = format!("telepy share add nas alice {flags}");
            let Some(ShareAction::Add(a)) = read(&line).unwrap_or_else(|e| panic!("{line}: {e}")).action else { panic!("{line}") };
            assert_eq!(a.access.contradicts().is_some(), wrong, "{line}: {:?}", a.access.contradicts());
        }
    }
}
