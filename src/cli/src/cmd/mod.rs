//! 子指令真正做的事，一個主題一個檔（`password`、`mfa`、`admin users` 在 `account.rs`、`admin_users.rs`）；`lib.rs` 的 `run_command_inner` 照子指令分派到這裡。這裡放大家共用的小工具
//! （表格、JSON、時間）。
//! What the subcommands do, one file per subject (`password`, `mfa` and `admin users` are in `account.rs` and
//! `admin_users.rs`); `run_command_inner` in `lib.rs` dispatches here. This file keeps
//! the small helpers they share (tables, JSON, the time).
//!
//! - `login.rs`：登入、登出、`whoami`、通道 token 的身分 / sign-in, sign-out, `whoami`, tunnel-token identity
//! - `address.rs`：沒寫伺服器網址時在終端機上問 / the server's address, asked for on the terminal when left out
//! - `door.rs`：要登入的指令開 API 的地方；沒登入就當場問 / where a command that needs a sign-in opens the API; not signed in, it offers to
//! - `allowed.rs`：這次登入缺一個權限，當場重新登入一次去要 / a permission this sign-in lacks: sign in once more to ask for it
//! - `tunnels.rs`：通道清單、名稱解析、`ls`、`status` / the tunnel list, name resolution, `ls`, `status`
//! - `choose.rs`：沒填通道（或帳號）時的選單 / the menu when the tunnel (or account) was left out
//! - `ssh.rs`：寫 `ssh -F` 檔、`ssh` / `scp` / `rsync` / `forward` / `sftp` / writing the `ssh -F` file and those commands
//! - `config.rs`：`config` 的分派、`config tidy`、設定檔的讀寫與備份 / `config`, `config tidy`, reading and writing config files
//! - `vpn_start.rs`：`telepy vpn` 的開頭、`telepy proxy` / the start of `telepy vpn`, `telepy proxy`
//! - `vpn_socks.rs`：本機的 SOCKS（`ssh -D`）、carrier 的轉接、重連 / the local SOCKS (`ssh -D`), the carrier bridge, reconnects
//! - `vpn_up.rs`：`vpn --check`、跑起 VPN、特權那一半與 VPN 服務的指令 / `vpn --check`, running the VPN, the privileged half
//! - `join.rs`：`join` / `rejoin` 印加入指令、`join status` / `wait` / `cancel` / `join` / `rejoin` print a join command, `join status` / `wait` / `cancel`
//! - `rm.rs`：`rm` 刪除一條通道（先列出會帶走什麼、再確認一次）/ `rm` deletes a tunnel (what goes with it first, then a second check)
//! - `share/`：`share`，誰能用我的通道、怎麼給、改、收回 / `share`: who can use my tunnels, giving, changing and taking back
//! - `exec.rs`、`cp.rs`、`sessions.rs`（session / 錄影 / 片段）、`keys_cmd.rs`、`doctor.rs`、`update_cmd.rs`、
//!   `uninstall_cmd.rs`、`browse.rs`、`lan.rs`（`lan_map.rs` = `lan map` 的圖）、`tokens.rs`（`api tokens` / `api activity`）

use super::*;

pub(crate) mod address;
mod allowed;
mod browse;
pub(crate) mod choose;
mod config;
mod cp;
mod doctor;
pub(crate) mod door;
mod exec;
mod join;
mod join_here;
mod keys_cmd;
mod lan;
mod lan_map;
mod login;
mod ready;
mod rm;
mod sessions;
pub(crate) mod share;
mod ssh;
#[cfg(unix)]
mod ssh_keep;
mod tokens;
mod tunnels;
mod uninstall_cmd;
mod update_cmd;
mod vpn_socks;
mod vpn_start;
mod vpn_up;
pub use browse::*;
pub(crate) use config::*;
pub(crate) use cp::*;
pub(crate) use doctor::*;
pub use exec::*;
pub(crate) use join::*;
pub(crate) use keys_cmd::*;
pub(crate) use lan::*;
pub(crate) use lan_map::*;
pub use login::*;
pub(crate) use rm::*;
pub(crate) use sessions::*;
pub use ssh::*;
pub(crate) use tokens::*;
pub(crate) use tunnels::*;
pub(crate) use uninstall_cmd::*;
pub(crate) use update_cmd::*;
pub(crate) use vpn_socks::*;
pub(crate) use vpn_start::*;
pub(crate) use vpn_up::*;

/// 通道的 id 寫成文字（拿來跟人打的目標比）。/ A tunnel's id as text, to compare with a target someone typed.
fn id_text(t: &Value) -> String {
    t["id"].to_string()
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
pub(crate) fn print_table_sparing(headers: &[&str], rows: &[Vec<String>], spare: &[&str], style: impl Fn(usize, &str) -> anstyle::Style) {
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

pub(crate) fn print_json(v: &Value) -> Result<()> {
    outln!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

/// 同時最多問伺服器幾件事：幾百條通道時不一次全開。/ How many requests go out at once, so hundreds of tunnels don't open hundreds of connections.
const AT_ONCE: usize = 8;

/// 對每一項做 `work`，同時最多 [`AT_ONCE`] 件；結果跟 `items` 一一對應（那一件沒做完就是 `None`，後面的不會往前擠）。
/// `work` on every item, at most [`AT_ONCE`] at a time; one result per item, in their order (`None` when that one did not finish, so the rest never move up).
pub(crate) fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let one_after_another = || {
        let mut mine = Vec::new();
        loop {
            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(item) = items.get(at) else { break mine };
            mine.push((at, work(item)));
        }
    };
    let mut all: Vec<Option<R>> = items.iter().map(|_| None).collect();
    let done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let hands: Vec<_> = (0..items.len().min(AT_ONCE)).map(|_| scope.spawn(one_after_another)).collect();
        hands.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    for (at, r) in done {
        if let Some(slot) = all.get_mut(at) {
            *slot = Some(r);
        }
    }
    all
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub(crate) fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
