//! `telepy`：Telepy 的命令列。給「在終端機裡」的那些事：看隧道（`ls` / `status`）、直接 `ssh` / `scp` / `sftp` 進裝置
//! （寫好 ssh config 與 Telepy 的 known_hosts 再交給系統的 OpenSSH）、在一台或一群裝置上跑指令（`exec`，經後端，
//! 指令規則與稽核照舊）、搬檔案（`cp`）、看 / 結束 session、播錄影、跑工具箱片段，以及 `doctor`。
//! 登入用瀏覽器的 OAuth（PKCE、loopback）或個人 API token（`--token tpt_…`、`TELEPY_TOKEN`，給 CI）。
//! `telepy`, Telepy's command line: list tunnels (`ls` / `status`), `ssh` / `scp` / `sftp` straight into devices
//! (the generated ssh config and Telepy's known_hosts, then the system OpenSSH), run commands on one device or a
//! group (`exec`, through the backend: command rules and audit apply), copy files (`cp`), see / end sessions, play
//! recordings, run toolbox snippets, and `doctor`. Sign in with the browser (OAuth + PKCE, loopback) or a personal
//! API token (`--token tpt_…`, `TELEPY_TOKEN` for CI).
//!
//! 這個檔是整個 crate 的地圖與入口（`run`）：指令列的定義在 `cli_def/`，子指令做的事在 `cmd/`（`password`、`mfa`、`admin users` 的定義與做法都在 `account.rs`、`admin_users.rs`）；`admin.rs` 是
//! `telepy vpn` 怎麼拿到管理員權限（原本寫在這裡的 `mod admin`）。
//! This file is the crate's map and entry point (`run`): the command line is defined in `cli_def/`, what the
//! subcommands do is in `cmd/` (`password`, `mfa` and `admin users` keep both in `account.rs` and `admin_users.rs`); `admin.rs` is how `telepy vpn` gets admin rights (the former inline `mod admin`).

/// 不會 panic 的輸出（`out!` / `outln!` / `eout!` / `eoutln!`，`telepy_carrier::out`）。/ Output that cannot panic.
#[macro_use]
extern crate telepy_carrier;
/// `tr!` / `ts!`：印給人看的句子，英文就是查翻譯的鍵（`lang/`）。/ Sentences for people; the English is the key to their translations (`lang/`).
#[macro_use]
extern crate telepy_tr;
/// 巨集展開成 `::telepy_cli::lang::…`，在這個 crate 裡也要找得到。/ The macros expand to `::telepy_cli::lang::…`, which has to resolve inside this crate as well.
extern crate self as telepy_cli;

/// VPN 特權那一半說的一句英文（使用者這一側才翻，見 `lang/wire.rs`）：就是 `format!`，但檢查會要求它有翻譯。
/// An English sentence of the VPN's privileged half (translated on the user's side, see `lang/wire.rs`): plain `format!`, but the check wants its translation.
macro_rules! wire {
    ($($t:tt)*) => { format!($($t)*) };
}

/// 同 `wire!`，沒有值的一句。/ Like `wire!`, a sentence without values.
macro_rules! wire_str {
    ($text:literal) => {
        $text
    };
}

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
pub mod landing;
pub mod keep;
pub mod keycheck;
pub mod keys;
pub mod lang;
pub mod launch;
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
pub mod pick;
pub mod picture;
pub mod prefs;
pub mod proxy;
/// HTTP 代理請求的讀法：跟後端的代理入口同一個檔。/ Reading HTTP proxy requests: the same file as the backend's proxy endpoint.
#[path = "../../backend-api/src/proxy/request.rs"]
pub mod proxy_request;
#[path = "../../backend-api/src/release_key.rs"]
pub mod release_key;
pub mod rsync;
pub mod settings;
pub mod sftp;
pub mod signals;
pub mod signed_in;
pub mod snippets;
pub mod sshcfg;
pub mod table;
pub mod target;
pub mod tidy;
pub mod time_math;
pub mod ui;
pub mod undo;
pub mod uninstall;
pub mod unreached;
pub mod update;
pub mod update_rights;
pub mod vpn;
pub mod vpn_engine;
pub mod vpn_link;
pub mod vpn_service;
pub mod wintun;
pub mod xfer;

mod admin;
mod cli_def;
mod cmd;
pub use cli_def::*;
pub use cmd::*;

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
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_complete::engine::ArgValueCompleter;
use reqwest::Method;
use serde_json::{json, Value};

use api::Api;
use telepy_carrier::Locked;
use lang::noun::{self, Noun};
use creds::Kind;

/// OAuth 登入預設要的 scope：CLI 平常用得到的（`tunnels:manage` 只有 API token 有）。要哪些由人在同意頁上決定，
/// 所以指令與說明都不必叫人自己加 `--scope`；伺服器還不認得的（比較舊的伺服器）會自動拿掉，見 `oauth::fit_scope`。
/// `tunnels:share` 和 `tunnels:delete` 不在裡面：收不回來的事，第一次用到時才重新登入去要（`cmd::allowed`）。
/// `tunnels:join`（`telepy join` / `rejoin` 發加入指令）也在裡面，但同意頁預設不勾：發加入指令等於能把一台機器放進
/// 這個帳號，要人自己選。
/// Scopes the browser sign-in asks for by default: what the CLI's commands need day to day (`tunnels:manage` is for API
/// tokens only). The person decides on the approval page, so no command or hint has to tell them to add `--scope`;
/// the ones a server doesn't know yet (an older server) are dropped, see `oauth::fit_scope`. `tunnels:share` and
/// `tunnels:delete` are not among them: what can't be taken back is asked for when a command first needs it, by signing
/// in again (`cmd::allowed`). `tunnels:join` (join commands for `telepy join` / `rejoin`) is asked for too, but the
/// approval page leaves it unticked: making join commands puts machines on the account, so the person opts in.
pub const DEFAULT_SCOPE: &str = "tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:join";
/// 預設裡伺服器不認得就拿掉的 scope。/ Default scopes dropped when the server doesn't know them.
pub const OPTIONAL_DEFAULT_SCOPES: &[&str] = &["network:scan", "browser:use", "proxy:use", "tunnels:join"];

/// 版本：發行版由 CI 帶 `TELEPY_VERSION`（Telepy 發行的 tag，去掉開頭的 `v`）編進來，跟伺服器同一個版號；
/// 自己編的就是 Cargo.toml 的版本（一直是 0.1.0）。
/// The version: release builds get `TELEPY_VERSION` (the Telepy release tag without its `v`) from CI, so the CLI
/// carries the server's version number; a local build reports Cargo.toml's (always 0.1.0).
pub const VERSION: &str = match option_env!("TELEPY_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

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
    let check = if matches!(cli.command, Cmd::Update(_) | Cmd::UpdateHelper(_) | Cmd::Doctor(_) | Cmd::Dig | Cmd::Carrier(_) | Cmd::VpnHelper(_) | Cmd::VpnServiceHelper(_) | Cmd::Completions(_) | Cmd::Examples(_)) { None } else { update::start() };
    // 換成這台電腦的語言之後提一次怎麼改；自己會問、或沒有人在看的指令不提。
    // Once, after it took up this computer's language: how to change it. Not from the commands that ask themselves or that nobody watches.
    let quiet = matches!(cli.command, Cmd::Login(_) | Cmd::Completions(_) | Cmd::UpdateHelper(_) | Cmd::Carrier(_) | Cmd::VpnHelper(_) | Cmd::VpnServiceHelper(_) | Cmd::Language(_));
    if !quiet {
        lang::noted_after_update();
    }
    let result = run_command(cli);
    if matches!(result, Ok(0)) {
        update::finish(check);
    }
    // 金鑰檢查擋下、說明已經印過：結束碼 1，不再多一行 `telepy: …`。/ Stopped by the key check (explained): exit 1, no extra line.
    match result {
        Err(e) if e.is::<keycheck::Stopped>() => Ok(1),
        // 在選單裡按了 Esc / Ctrl+C：不多說，130 跟 Ctrl+C 一樣。/ Esc / Ctrl+C in the menu: nothing to add, 130 like Ctrl+C.
        Err(e) if e.is::<pick::Cancelled>() => Ok(130),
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

/// 做完了，照這個結束碼結束。輸出寫不出去（導到 `/dev/full`、磁碟滿）卻說成功，腳本會以為拿到了完整的結果：改回失敗並說原因。
/// All done; end with this code. A run whose output could not be written (sent to `/dev/full`, a full disk) must not report
/// success, or a script takes the missing output for the whole result: it fails instead and says why.
pub fn end(code: i32) -> ! {
    match telepy_carrier::out::finish() {
        Some(why) if code == 0 => {
            eoutln!("{}", tr!("{} could not write the output: {why}", color::err(color::ERROR, "telepy:")));
            std::process::exit(1);
        }
        _ => std::process::exit(code),
    }
}

pub fn exit_code(e: &anyhow::Error) -> i32 {
    // OAuth 換 token 被拒（伺服器回 4xx）= 登入不在了，跟 401 一樣要重新登入。/ An OAuth refresh refused (4xx) =
    // the sign-in is gone; like a 401 it needs a new sign-in.
    if e.downcast_ref::<api::SignInGone>().is_some() {
        return 3;
    }
    let status = e.downcast_ref::<api::HttpError>().map(|h| h.status).or_else(|| e.downcast_ref::<api::Explained>().map(|x| x.status));
    match status {
        Some(401) => 3,
        Some(403) => 4,
        _ => 1,
    }
}

fn run_command(cli: Cli) -> Result<i32> {
    // `config update --check` 判斷不了（還沒登入、token 檔讀不到、網路、伺服器的回答、檔頭壞了…）= 2；登入被拒的
    // 3 / 4 照全指令的規則。/ `config update --check` that can't tell (not signed in, an unreadable token file, the
    // network, the server's answer, a damaged header…) = 2; refused sign-ins keep 3 / 4 like every command.
    let check_update = matches!(&cli.command, Cmd::Config(ConfigArgs { action: ConfigAction::Update { check: true, .. } }));
    match run_command_inner(cli) {
        Err(e) if check_update && exit_code(&e) == 1 => {
            print_error(&e);
            Ok(2)
        }
        other => other,
    }
}

fn run_command_inner(cli: Cli) -> Result<i32> {
    ui::set_plain(cli.plain);
    let server = cli.server.as_deref();
    // 空的 `TELEPY_TOKEN`（CI 沒填值的變數）就是沒給。/ An empty `TELEPY_TOKEN` (a variable CI never filled in) is none at all.
    let given = cli.token.as_deref().filter(|t| !t.is_empty());
    // `--token` 優先；沒有就讀 `--token-file` / `TELEPY_TOKEN_FILE`。/ `--token` first, else `--token-file` / `TELEPY_TOKEN_FILE`.
    let from_file = match (given, &cli.token_file) {
        (None, Some(path)) => Some(read_token_file(path)?),
        _ => None,
    };
    let token = given.or(from_file.as_deref());
    let from = token_source(given, cli.token_file.as_deref(), &cli_def::on_the_line(&launch::typed()));
    // 401 時說得出是哪裡來的 token。/ So a 401 can name where the token came from.
    if token.is_some() {
        api::token_from(from);
    }
    // 在終端機上，用不了的登入會當場問要不要補（`cmd/door.rs`）。兩種不問：用 token 的（腳本的登入方式），與本來就不該問
    // 任何事的指令（`config update --check` 是給登入 shell 的啟動腳本用的報告，卡在問題上的話每個新終端機都開不起來；
    // `config fallback` 只印一句話，不連伺服器）。
    // On a terminal, a sign-in that can't be used is offered to be made good right there (`cmd/door.rs`). Two never
    // ask: a run with a token (how a script signs in), and the commands that must never ask anything (`config update
    // --check` is the report a login shell's start-up script runs, and stuck on a question no new terminal would open;
    // `config fallback` only prints a sentence and asks nothing of the server).
    let quiet = matches!(&cli.command, Cmd::Config(ConfigArgs { action: ConfigAction::Update { check: true, .. } | ConfigAction::Fallback { .. } }));
    let open = || if quiet || token.is_some() { Api::open(server, token) } else { door::open(server) };
    match cli.command {
        // 這個 token 是哪來的，`--device` / `--no-device` 跟它一起給時要說出來。/ Where the token came from is named when `--device` / `--no-device` comes with it.
        Cmd::Login(a) => login_at(a, server, token, from).map(|_| 0),
        Cmd::Logout => logout().map(|_| 0),
        // 只存在這台電腦，不用登入。/ Saved on this computer only: no sign-in needed.
        Cmd::Language(a) => lang::command(&a),
        Cmd::Doctor(a) => doctor(server, token, a.json),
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
        Cmd::UpdateHelper(a) => update_rights::helper(a.trust.as_deref(), a.speak.as_deref()),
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
        Cmd::Ssh(a) => ssh(&open()?, &a),
        Cmd::Scp(a) => scp(&open()?, &a),
        Cmd::Rsync(a) => rsync(&open()?, &a),
        Cmd::Sftp(a) => sftp(&open()?, &a),
        Cmd::Forward(a) => forward_cmd(&open()?, &a),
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
        // `--print` 還沒給就不必登入：先說要加什麼。/ Without `--print` no sign-in is needed: say what to add first.
        Cmd::Join(a) => join_cmd(a, open),
        Cmd::Rejoin(a) => rejoin_cmd(a, open),
        Cmd::Rm(a) => rm_cmd(open()?, a),
        Cmd::Share(a) => cmd::share::run(open()?, a),
        Cmd::Password(a) => account::password(&open()?, &a),
        Cmd::Mfa(a) => account::mfa(&open()?, a),
        Cmd::Admin(a) => admin_users::run(&open()?, a),
    }
}

#[cfg(test)]
mod tests;
