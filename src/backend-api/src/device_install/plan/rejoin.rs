//! 由 Telepy 在裝置上跑重新加入（`POST …/rejoin/run`）時，用哪個帳號、以哪一層、裝成哪種服務：從剛做的盤點認出**這個**
//! 安裝（名稱帶著它的安裝代號），不用 [`super::plan`]（那個故意把現在的安裝排除在外）。純函式。
//! Who runs a rejoin that Telepy starts on the device (`POST …/rejoin/run`), at which level and as which kind of
//! service: read from the survey just made by recognising **this** install (its names carry the install id), not with
//! [`super::plan`] (which leaves the current install out on purpose). Pure.

use serde::Serialize;

use super::{install_dir, parse_ssh, safe_word};
use crate::device_install::names::Names;
use crate::tunnel_service::{AccountResult, Item, Platform};

/// 服務在哪一層。/ The level of the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejoinLevel {
    /// systemd 的系統 unit、procd 的 init 腳本、root 的迴圈：要用 root 登入。/ A system unit, a procd init script,
    /// root's loop: needs a root login.
    System,
    /// systemd --user、一般帳號的迴圈：用跑它的那個帳號登入。/ systemd --user, a normal account's loop: log in as
    /// the account that runs it.
    User,
}

impl RejoinLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            RejoinLevel::System => "system",
            RejoinLevel::User => "user",
        }
    }
}

/// 跑加入腳本的方式。/ How the join script is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejoinTarget {
    /// Telepy 用哪個登入帳號跑。/ The login account Telepy runs it as.
    pub account: String,
    pub level: RejoinLevel,
    /// 隧道跑在哪個帳號下（腳本的 `--user`，Telepy 之後登入用的帳號）。/ The account the tunnel runs as.
    pub run_user: String,
    /// 腳本的 `--service`：`systemd` | `procd` | `loop`。/ The script's `--service`.
    pub service: &'static str,
    /// 這個安裝的檔案所在的目錄（金鑰、設定檔、啟動腳本）。/ The folder the install's files are in.
    pub dir: String,
    /// 不是 `<家目錄>/.ssh` 時要給腳本的 `--ssh-dir`。/ `--ssh-dir` for the script when it is not `<home>/.ssh`.
    pub ssh_dir: Option<String>,
    /// root 登入裝一個以別的帳號執行的系統服務：腳本的 `--user`。/ A root login installing a system service that
    /// runs as another account: the script's `--user`.
    pub user_arg: Option<String>,
}

/// 為什麼不能由 Telepy 代跑（API 的 `code`）。/ Why Telepy cannot run it (the API's `code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejoinBlock {
    /// Windows / macOS / 其他系統：這一版只做 Linux 與 OpenWrt。/ Windows / macOS / anything else: Linux and OpenWrt only for now.
    Platform,
    /// 系統層的服務，但這條通道的登入帳號裡沒有 root。/ A system-level service and no login account is root.
    NeedsRoot,
    /// 不知道是誰在跑它，或那個帳號不是這條通道的登入帳號。/ Unknown owner, or the owner is not a login account.
    UnknownOwner,
    /// 找不到這個安裝的服務、有不只一個，或看不出它在哪一層。/ This install's service was not found, there is more
    /// than one, or its level is unclear.
    UnknownLevel,
    /// 通道在 Docker 容器裡跑：這一版不代跑。/ The tunnel runs in a Docker container: not run by Telepy for now.
    Container,
}

impl RejoinBlock {
    pub fn code(self) -> &'static str {
        match self {
            RejoinBlock::Platform => "platform",
            RejoinBlock::NeedsRoot => "needs_root",
            RejoinBlock::UnknownOwner => "unknown_owner",
            RejoinBlock::UnknownLevel => "unknown_level",
            RejoinBlock::Container => "container",
        }
    }

    /// 給人看的一句話（`name` = 通道名稱）。/ The sentence a person reads.
    pub fn message(self, name: &str) -> String {
        let print = format!("run `telepy rejoin {name} --print` and paste the command on the device yourself");
        match self {
            RejoinBlock::Platform => format!("Telepy runs a rejoin by itself on Linux and OpenWrt devices only; {print}."),
            RejoinBlock::NeedsRoot => format!("The tunnel runs as a system service, and Telepy can only reinstall one by logging in as root, which is not one of this tunnel's login accounts; {print} (with sudo)."),
            RejoinBlock::UnknownOwner => format!("Telepy could not tell which account runs the tunnel, or that account is not one of this tunnel's login accounts; {print}."),
            RejoinBlock::UnknownLevel => format!("Telepy found no single service of this install on the device (none, more than one, or one it does not reinstall), so it cannot tell how to reinstall it; {print}."),
            RejoinBlock::Container => format!("The tunnel runs in a Docker container, which Telepy does not replace by itself; {print}."),
        }
    }
}

/// 服務的種類 → (腳本的 `--service`, 層級；None = 看跑它的帳號)。不是這一版代跑的種類 → Err。
/// A service kind → (the script's `--service`, its level; None = by the account running it). A kind this version does
/// not run → Err.
fn service_kind(item: &Item) -> Result<(&'static str, Option<RejoinLevel>), RejoinBlock> {
    match item.what.as_str() {
        // 盤點的 `systemd` 只來自系統的 unit 目錄；使用者的是 `systemd-user`。/ The survey's `systemd` is a system unit only.
        "systemd" => Ok(("systemd", Some(RejoinLevel::System))),
        "systemd-user" => Ok(("systemd", Some(RejoinLevel::User))),
        "initd" if item.detail.starts_with("/etc/init.d/") => Ok(("procd", Some(RejoinLevel::System))),
        "loop" => Ok(("loop", None)),
        "launchd" | "task" | "service" | "run-key" | "startup" => Err(RejoinBlock::Platform),
        _ => Err(RejoinBlock::UnknownLevel),
    }
}

/// 盤點裡算「一個服務」的種類（`launcher` 是服務的檔案、`script` 是沒在跑的下載腳本，都不算）。
/// The survey kinds that are a service (a `launcher` is a file of one, a `script` a downloaded script not running).
const SERVICE_KINDS: &[&str] = &["systemd", "systemd-user", "initd", "loop", "launchd", "task", "service", "run-key", "startup", "docker", "rc.local", "cron"];

/// 從剛做的盤點決定怎麼代跑重新加入。`logins` = 這條通道的登入帳號。/ Decide how to run the rejoin from the survey
/// just made. `logins` = the tunnel's login accounts.
pub fn rejoin_target(accounts: &[AccountResult], names: &Names, logins: &[String]) -> Result<RejoinTarget, RejoinBlock> {
    let surveyed: Vec<&AccountResult> = accounts.iter().filter(|a| a.platform.is_some() && a.error.is_none()).collect();
    if surveyed.is_empty() {
        return Err(RejoinBlock::UnknownLevel);
    }
    if surveyed.iter().any(|a| a.platform == Some(Platform::Windows) || a.os.as_deref() != Some("Linux")) {
        return Err(if super::in_container(accounts, names) { RejoinBlock::Container } else { RejoinBlock::Platform });
    }
    if super::in_container(accounts, names) {
        return Err(RejoinBlock::Container);
    }
    let found = |what: &'static str| surveyed.iter().flat_map(|a| a.items.iter()).filter(move |i| i.kind == "found" && i.what == what);

    // 服務：每樣只算一次（兩個帳號可能都看到同一個系統 unit）。這個安裝的那個要剛好一個，而且沒有別的。
    // Services, each counted once (two accounts may both see one system unit). Exactly one of this install, and no other.
    let mut services: Vec<&Item> = Vec::new();
    for item in SERVICE_KINDS.iter().flat_map(|k| found(k)) {
        // 迴圈的 `@reboot` 那行是迴圈的一部分。/ A loop's `@reboot` line is part of the loop.
        if item.what == "cron" && names.owns(&item.detail) {
            continue;
        }
        if !services.iter().any(|s| s.what == item.what && s.detail == item.detail) {
            services.push(item);
        }
    }
    let [service] = services.as_slice() else { return Err(RejoinBlock::UnknownLevel) };
    if !names.owns(&service.detail) {
        return Err(RejoinBlock::UnknownLevel);
    }
    let (kind, level) = service_kind(service)?;

    // 誰在跑它：這個安裝的 ssh（名稱帶著代號），沒有就看唯一在跑的那個。/ Who runs it: this install's ssh (its line
    // carries the id), else the only one running.
    let procs: Vec<&Item> = found("process").collect();
    let own: Vec<&Item> = procs.iter().copied().filter(|p| names.owns(&p.detail)).collect();
    let procs = if own.is_empty() { procs } else { own };
    let owner_of = |p: &Item| -> Option<(String, String)> {
        let pid = p.detail.split_whitespace().next()?;
        found("owner").find_map(|o| {
            let mut w = o.detail.splitn(3, ' ');
            (w.next() == Some(pid)).then(|| (w.next().unwrap_or("").to_string(), w.next().unwrap_or("").to_string()))
        })
    };
    let mut owners: Vec<(String, String)> = procs.iter().filter_map(|p| owner_of(p)).collect();
    owners.sort();
    owners.dedup();
    let [(run_user, home)] = owners.as_slice() else { return Err(RejoinBlock::UnknownOwner) };
    if run_user.is_empty() || !home.starts_with('/') || !safe_word(run_user) || !safe_word(home) {
        return Err(RejoinBlock::UnknownOwner);
    }

    // 檔案在哪：這個安裝的金鑰所在的目錄（加入時可能用了 `--ssh-dir`），讀不出來就看設定檔在哪。
    // Where the files are: the folder of the install's key (the join may have used `--ssh-dir`), else where its
    // settings file is.
    let key = procs.iter().find_map(|p| parse_ssh(&p.detail)).and_then(|s| s.key);
    let record_dir = found("record").filter(|r| names.owns(&r.detail)).find_map(|r| r.detail.rsplit_once('/').map(|(d, _)| d.to_string()));
    let default = format!("{home}/.ssh");
    let dir = match (key.as_deref().map(|k| install_dir(Some(k), home)), record_dir) {
        (Some(d), _) if d != default => d,
        (_, Some(r)) if r.starts_with('/') && safe_word(&r) => r,
        (Some(d), None) => d,
        _ => default.clone(),
    };
    let ssh_dir = (dir != default).then(|| dir.clone());

    let level = level.unwrap_or(if run_user == "root" { RejoinLevel::System } else { RejoinLevel::User });
    let logged = |name: &str| logins.iter().any(|l| l == name) && surveyed.iter().any(|a| a.account == name);
    let (account, user_arg) = match level {
        RejoinLevel::System => {
            if !logged("root") {
                return Err(RejoinBlock::NeedsRoot);
            }
            ("root".to_string(), (run_user != "root").then(|| run_user.clone()))
        }
        RejoinLevel::User => {
            // root 的 systemd --user 不是一鍵加入會裝的東西。/ Root's systemd --user is nothing the join installs.
            if run_user == "root" {
                return Err(RejoinBlock::UnknownLevel);
            }
            if !logged(run_user) {
                return Err(RejoinBlock::UnknownOwner);
            }
            (run_user.clone(), None)
        }
    };
    Ok(RejoinTarget { account, level, run_user: run_user.clone(), service: kind, dir, ssh_dir, user_arg })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "k7m2q9xd";

    fn item(kind: &str, what: &str, detail: &str) -> Item {
        Item { kind: kind.into(), what: what.into(), detail: detail.into() }
    }

    fn account(name: &str, root: bool, items: Vec<Item>) -> AccountResult {
        let mut all = vec![item("platform", "Linux", &format!("{name} root={}", root as u8))];
        all.extend(items);
        AccountResult { account: name.into(), platform: Some(Platform::Posix), os: Some("Linux".into()), items: all, error: None }
    }

    fn ssh(pid: u32, key: &str) -> Item {
        item("found", "process", &format!("{pid} /usr/bin/ssh -NT -o UserKnownHostsFile=/x/telepy-{ID}.known_hosts -i {key} -p 24242 -R 0:127.0.0.1:22 telepy-{ID}@gw"))
    }

    fn logins(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn target(account: &str, level: RejoinLevel, run_user: &str, service: &'static str, dir: &str, ssh_dir: Option<&str>, user_arg: Option<&str>) -> RejoinTarget {
        RejoinTarget { account: account.into(), level, run_user: run_user.into(), service, dir: dir.into(), ssh_dir: ssh_dir.map(String::from), user_arg: user_arg.map(String::from) }
    }

    #[test]
    fn the_rejoin_runs_as_the_account_the_service_needs() {
        let unit = format!("/etc/systemd/system/telepy-{ID}.service");
        let user_unit = format!("/home/pi/.config/systemd/user/telepy-{ID}.service");
        let initd = format!("/etc/init.d/telepy-{ID}");
        let pi_loop = format!("/home/pi/.ssh/telepy-{ID}.sh");
        let tmp_loop = format!("/tmp/tp/telepy-{ID}.sh");
        let root_key = "/root/.ssh/telepy_tunnel_ed25519";
        let pi_key = "/home/pi/.ssh/telepy_tunnel_ed25519";
        let cases: Vec<(&str, Vec<AccountResult>, Vec<String>, Result<RejoinTarget, RejoinBlock>)> = vec![
            (
                "root procd on OpenWrt",
                vec![account("root", true, vec![ssh(12, root_key), item("found", "owner", "12 root /root"), item("found", "initd", &initd)])],
                logins(&["root"]),
                Ok(target("root", RejoinLevel::System, "root", "procd", "/root/.ssh", None, None)),
            ),
            (
                "a systemd system unit running as pi: root logs in and passes --user pi",
                vec![
                    account("root", true, vec![item("found", "systemd", &unit), ssh(40, pi_key), item("found", "owner", "40 pi /home/pi")]),
                    account("pi", false, vec![item("found", "systemd", &unit), ssh(40, pi_key), item("found", "owner", "40 pi /home/pi")]),
                ],
                logins(&["pi", "root"]),
                Ok(target("root", RejoinLevel::System, "pi", "systemd", "/home/pi/.ssh", None, Some("pi"))),
            ),
            (
                "a systemd system unit without a root login",
                vec![account("pi", true, vec![item("found", "systemd", &unit), ssh(40, pi_key), item("found", "owner", "40 pi /home/pi")])],
                logins(&["pi"]),
                Err(RejoinBlock::NeedsRoot),
            ),
            (
                "systemd --user: the account that runs it",
                vec![account("pi", false, vec![item("found", "systemd-user", &user_unit), ssh(41, pi_key), item("found", "owner", "41 pi /home/pi")])],
                logins(&["pi"]),
                Ok(target("pi", RejoinLevel::User, "pi", "systemd", "/home/pi/.ssh", None, None)),
            ),
            (
                "a normal account's loop with --ssh-dir: its key's folder, its @reboot line is part of it",
                vec![account(
                    "pi",
                    false,
                    vec![item("found", "loop", &tmp_loop), item("found", "cron", &format!("@reboot /bin/sh '{tmp_loop}' >/dev/null 2>&1")), ssh(42, "/tmp/tp/telepy_tunnel_ed25519"), item("found", "owner", "42 pi /home/pi")],
                )],
                logins(&["pi"]),
                Ok(target("pi", RejoinLevel::User, "pi", "loop", "/tmp/tp", Some("/tmp/tp"), None)),
            ),
            (
                "root's loop is system level",
                vec![account("root", true, vec![item("found", "loop", &format!("/root/.ssh/telepy-{ID}.sh")), ssh(43, root_key), item("found", "owner", "43 root /root")])],
                logins(&["root"]),
                Ok(target("root", RejoinLevel::System, "root", "loop", "/root/.ssh", None, None)),
            ),
            (
                "the loop's account is not a login account",
                vec![account("root", true, vec![item("found", "loop", &pi_loop), ssh(44, pi_key), item("found", "owner", "44 pi /home/pi")])],
                logins(&["root"]),
                Err(RejoinBlock::UnknownOwner),
            ),
            (
                "two services of the tunnel",
                vec![account("root", true, vec![item("found", "systemd", &unit), item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), ssh(45, root_key), item("found", "owner", "45 root /root")])],
                logins(&["root"]),
                Err(RejoinBlock::UnknownLevel),
            ),
            (
                "a service named another way only",
                vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), ssh(45, root_key), item("found", "owner", "45 root /root")])],
                logins(&["root"]),
                Err(RejoinBlock::UnknownLevel),
            ),
            ("nothing found", vec![account("root", true, vec![])], logins(&["root"]), Err(RejoinBlock::UnknownLevel)),
            (
                "no process: nobody known to run it",
                vec![account("pi", false, vec![item("found", "loop", &pi_loop)])],
                logins(&["pi"]),
                Err(RejoinBlock::UnknownOwner),
            ),
            (
                "Windows",
                vec![AccountResult { account: "u".into(), platform: Some(Platform::Windows), os: Some("Windows".into()), items: vec![item("found", "task", &format!(r"\Telepy\telepy-{ID}"))], error: None }],
                logins(&["u"]),
                Err(RejoinBlock::Platform),
            ),
            (
                "macOS",
                vec![AccountResult { os: Some("Darwin".into()), ..account("gil", false, vec![item("found", "launchd", &format!("/Users/gil/Library/LaunchAgents/com.telepy.tunnel.{ID}.plist"))]) }],
                logins(&["gil"]),
                Err(RejoinBlock::Platform),
            ),
            (
                "an account that could not be surveyed does not count",
                vec![AccountResult { error: Some("cannot log in".into()), platform: None, ..account("root", true, vec![]) }],
                logins(&["root"]),
                Err(RejoinBlock::UnknownLevel),
            ),
        ];
        let names = Names::new(ID);
        for (what, accounts, logins, want) in cases {
            assert_eq!(rejoin_target(&accounts, &names, &logins), want, "{what}");
        }
    }

    #[test]
    fn every_block_points_to_the_command_to_paste() {
        for b in [RejoinBlock::Platform, RejoinBlock::NeedsRoot, RejoinBlock::UnknownOwner, RejoinBlock::UnknownLevel] {
            assert!(b.message("pi").contains("telepy rejoin pi --print"), "{b:?}");
            assert_eq!(serde_json::to_value(b).unwrap(), serde_json::json!(b.code()));
        }
    }
}
