//! Tab 補完。shell 每按一次 Tab 就執行 `TELEPY_COMPLETE=<shell> telepy -- <目前的字>`（clap_complete 的動態補完），
//! 所以指令、旗標之外，隧道名稱、`box@<帳號>`、標籤、群組與工具箱片段也補得出來。那些名字從本機的小快取來
//! （`<設定目錄>/completion.json`，0600；一般指令順手更新它），過期才花最多 2 秒問伺服器，問不到就用舊的——
//! 按 Tab 不該卡住，也不該在伺服器連不上時什麼都沒有。補完的程序從不換 OAuth token（`Api::get_quick`）。
//! `telepy completions <shell>` 印出要放進 shell 設定檔的那段；不給 shell 就說該加哪一行、加在哪。
//! 同一個檔也記得上次打的字連到了哪裡（[`Way`]），`telepy ssh` 那幾個靠它一開始就知道要問什麼。
//! Tab completion. On every Tab the shell runs `TELEPY_COMPLETE=<shell> telepy -- <words so far>` (clap_complete's
//! dynamic completion), so besides commands and flags it completes tunnel names, `box@<account>`, labels, groups and
//! toolbox snippets. Those names come from a small local cache (`<config dir>/completion.json`, 0600; ordinary commands
//! refresh it on the way); only when it is stale does completion ask the server, for at most 2 seconds, falling back to
//! the stale names — Tab should never hang, nor come up empty because the server is unreachable. Completion never
//! renews an OAuth token (`Api::get_quick`). `telepy completions <shell>` prints what goes into the shell's startup
//! file; without a shell it says which line to add where. The same file remembers where the words typed last time led
//! to ([`Way`]), which tells `telepy ssh` and its kin what to ask from the start.

use crate::json::JsonAt;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Result};
use clap_complete::engine::{CompletionCandidate, PathCompleter, ValueCompleter};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{api::Api, color, creds, target};

/// shell 呼叫補完時設的環境變數（不用 clap 預設的 `COMPLETE`，免得跟別的工具撞名）。
/// The variable the shell sets when it asks for completions (not clap's default `COMPLETE`, which other tools use too).
pub const VAR: &str = "TELEPY_COMPLETE";

/// 每個 shell：設定檔、要加的那一行。/ Per shell: its startup file and the line to add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub shell: &'static str,
    pub file: &'static str,
    pub line: &'static str,
}

/// `eval "$(…)"` 而不是 `source <(…)`：macOS 內建的 bash 3.2 讀不到 `source <(…)`（什麼都不做也不報錯）。
/// `eval "$(…)"` rather than `source <(…)`: the bash 3.2 macOS ships silently does nothing with `source <(…)`.
pub const SETUP: [Setup; 5] = [
    Setup { shell: "bash", file: "~/.bashrc (macOS: ~/.bash_profile)", line: r#"eval "$(telepy completions bash)""# },
    Setup { shell: "zsh", file: "~/.zshrc", line: r#"eval "$(telepy completions zsh)""# },
    Setup { shell: "fish", file: "~/.config/fish/config.fish", line: "telepy completions fish | source" },
    Setup { shell: "powershell", file: "$PROFILE", line: "telepy completions powershell | Out-String | Invoke-Expression" },
    Setup { shell: "elvish", file: "~/.config/elvish/rc.elv", line: "eval (telepy completions elvish | slurp)" },
];

/// zsh 的 `compdef` 要先有補完系統；設定檔沒開（沒有 oh-my-zsh 之類）就幫忙開，`-i` 不為不安全的目錄停下來問。
/// zsh's `compdef` needs the completion system; when the startup file never loaded it (no oh-my-zsh or the like),
/// load it, `-i` so it never stops to ask about insecure directories.
const ZSH_PRELUDE: &str = "(( $+functions[compdef] )) || { autoload -Uz compinit && compinit -i }\n";

/// zsh 會在 `pi:` 後面補一個空白（bash、fish 看到結尾是冒號就不補），所以把「裝置那一邊」當成資料夾那樣處理：
/// 冒號當後綴、不加空白，接著就能打路徑。clap 的腳本改了的話測試會說。
/// zsh would add a blank after `pi:` (bash and fish leave it out after a colon), so the device side of cp / scp is
/// treated like a folder: the colon becomes the suffix with no blank, ready for the path. A test notices when clap's script changes.
const ZSH_PATCHES: [(&str, &str); 3] = [
    ("        local -a other=()\n", "        local -a other=()\n        local -a remotes=()\n"),
    (
        "            else\n                other+=(\"$completion\")\n",
        "            elif [[ \"$value\" == *\\\\ ]]; then\n                remotes+=(\"${completion/\\\\:/}\")\n            else\n                other+=(\"$completion\")\n",
    ),
    ("        [[ -n $other ]] && _describe -V 'values' other\n", "        [[ -n $other ]] && _describe -V 'values' other\n        [[ -n $remotes ]] && _describe -V 'values' remotes -S ':'\n"),
];

/// 套上 [`ZSH_PATCHES`]；有一處對不上就原樣返回（補完照常，只是冒號後面多一個空白）。
/// Apply [`ZSH_PATCHES`]; when one doesn't match the script is returned as is (completion works, with a blank after the colon).
pub fn patch_zsh(script: &str) -> String {
    if ZSH_PATCHES.iter().any(|(from, _)| !script.contains(from)) {
        return script.to_string();
    }
    ZSH_PATCHES.iter().fold(script.to_string(), |s, (from, to)| s.replacen(from, to, 1))
}

/// 從 `$SHELL`（Windows 上沒有它就當 PowerShell）猜目前的 shell。/ Guess the shell from `$SHELL` (Windows without it = PowerShell).
pub fn detect_shell(windows: bool, env: impl Fn(&str) -> Option<String>) -> Option<&'static str> {
    let from_shell = env("SHELL").and_then(|s| {
        let name = s.rsplit(['/', '\\']).next().unwrap_or("").trim_end_matches(".exe").to_ascii_lowercase();
        match name.as_str() {
            "bash" => Some("bash"),
            "zsh" => Some("zsh"),
            "fish" => Some("fish"),
            "elvish" => Some("elvish"),
            "pwsh" | "powershell" => Some("powershell"),
            _ => None,
        }
    });
    from_shell.or(if windows { Some("powershell") } else { None })
}

/// 說明結尾的兩句（給腳本的格式，一字不改；給人看的在 [`setup_human`] 裡翻譯）。/ The two closing sentences (the script format, to the letter; the one for people translates them in [`setup_human`]).
const THEN_TAB: &str = "Tab then completes commands and flags, and also your tunnel names, accounts (box@<Tab>), labels, groups, snippets and LAN hosts.";
const NO_SH: &str = "Plain sh, dash and BusyBox ash have no programmable completion, so there is nothing to add there.";

/// `telepy completions`（沒給 shell）印的說明：給腳本、管線的格式（穩定，一字不改）。
/// What `telepy completions` without a shell prints: the format for scripts and pipes (stable, to the letter).
pub fn setup_text(shell: Option<&str>, code: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mine = shell.and_then(|s| SETUP.iter().find(|x| x.shell == s));
    if let Some(s) = mine {
        out.push_str(&format!("Tab completion for {}: add this line to {} and open a new terminal.\n\n  {}\n\n", s.shell, s.file, code(s.line)));
        out.push_str("Other shells:\n");
    } else {
        out.push_str("Tab completion: add the line for your shell to its startup file and open a new terminal.\n\n");
    }
    let w = SETUP.iter().map(|s| s.file.len()).max().unwrap_or(0);
    for s in SETUP.iter().filter(|s| Some(s.shell) != shell) {
        out.push_str(&format!("  {:<11} {:<w$}  {}\n", s.shell, s.file, code(s.line)));
    }
    out.push_str(&format!("\n{THEN_TAB}\n{NO_SH}\n"));
    out
}

/// 同一份說明給人看的排版（終端機上）：你的 shell 那一行單獨放、好複製；其他 shell 一個一列，設定檔在上、要加的那一行
/// 在下（三欄並排在 80 格的終端機上放不下）；句子照寬度折行，要加的那一行從不折。
/// The same text laid out for people (on a terminal): your shell's line stands alone, easy to copy; the other shells
/// take a row each, the startup file above the line to add (three columns side by side don't fit an 80-column
/// terminal); sentences wrap to the width, the lines to add never do.
pub fn setup_human(shell: Option<&str>, width: usize, colour: bool) -> String {
    use crate::ui;
    let mine = shell.and_then(|s| SETUP.iter().find(|x| x.shell == s));
    let mut out = String::new();
    let mut others = ui::Group::new(ts!("Other shells"));
    match mine {
        Some(s) => {
            out.push_str(&ui::told(&tr!("Tab completion for {}: add this line to {} and open a new terminal.", s.shell, s.file), color::PLAIN, width, colour));
            out.push_str(&format!("\n  {}\n\n", color::paint(colour, color::CODE, s.line)));
        }
        None => {
            out.push_str(&ui::told(ts!("Tab completion: add the line for your shell to its startup file and open a new terminal."), color::PLAIN, width, colour));
            out.push('\n');
            others.title = ts!("Shells").to_string();
        }
    }
    for s in SETUP.iter().filter(|s| Some(s.shell) != shell) {
        others.row(s.shell, s.file).code(s.line);
    }
    out.push_str(&ui::render_to(&[others], colour, width));
    out.push('\n');
    out.push_str(&ui::told(ts!("Tab then completes commands and flags, and also your tunnel names, accounts (box@<Tab>), labels, groups, snippets and LAN hosts."), color::DIM, width, colour));
    out.push_str(&ui::told(ts!("Plain sh, dash and BusyBox ash have no programmable completion, so there is nothing to add there."), color::DIM, width, colour));
    out
}

/// `telepy completions [shell]`。
pub fn run(shell: Option<&str>) -> Result<i32> {
    let Some(shell) = shell else {
        let found = detect_shell(cfg!(windows), |k| std::env::var(k).ok());
        if crate::ui::human() {
            out!("{}", setup_human(found, crate::ui::prose_width(color::Stream::Out), color::enabled(color::Stream::Out)));
        } else {
            out!("{}", setup_text(found, |l| color::out(color::CODE, l)));
        }
        return Ok(0);
    };
    let shells = clap_complete::env::Shells::builtins();
    let completer = shells.completer(shell).ok_or_else(|| anyhow!("unknown shell {shell}"))?;
    let mut buf = Vec::new();
    if shell == "zsh" {
        buf.extend_from_slice(ZSH_PRELUDE.as_bytes());
    }
    completer.write_registration(VAR, "telepy", "telepy", &completer_path(), &mut buf)?;
    if shell == "zsh" {
        buf = patch_zsh(&String::from_utf8_lossy(&buf)).into_bytes();
    }
    out!("{}", String::from_utf8_lossy(&buf));
    Ok(0)
}

/// 補完時 shell 要叫的程式：照怎麼叫我們的（在 PATH 上就是 `telepy`，升級後照樣找得到；給路徑的就換成絕對路徑）。
/// What the shell calls when completing: how we were called (`telepy` from PATH keeps working after an update; a path
/// becomes absolute).
fn completer_path() -> String {
    let arg0 = PathBuf::from(std::env::args_os().next().unwrap_or_else(|| "telepy".into()));
    let path = if arg0.components().count() > 1 { std::env::current_dir().map(|d| d.join(&arg0)).unwrap_or(arg0) } else { arg0 };
    path.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- the cache

/// 隧道清單在快取裡多久算新。/ How long the cached tunnel list counts as fresh.
const TUNNELS_FRESH: i64 = 30;
/// 帳號、群組、片段很少變。/ Accounts, groups and snippets rarely change.
const OTHERS_FRESH: i64 = 300;
/// 問伺服器最多等多久（之後就用舊的）。/ The longest a Tab waits for the server (then the stale names do).
const ASK_FOR: Duration = Duration::from_secs(2);
/// 問不到之後隔多久再問：伺服器連不上時不讓每個 Tab 都等兩秒。/ After a failed ask, wait this long before asking again, so an unreachable server doesn't cost every Tab two seconds.
const RETRY_AFTER: i64 = 30;

/// 問不到時的時間戳：舊的名字再用 [`RETRY_AFTER`] 秒。/ The stamp after a failed ask: the old names count as fresh for [`RETRY_AFTER`] more seconds.
fn failed_at(ttl: i64) -> i64 {
    now().saturating_sub(ttl).saturating_add(RETRY_AFTER)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tunnel {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub health: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

/// 裝置後面的一台主機。/ A host behind a device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Host {
    pub address: String,
    /// 取的名字；沒有就是空的。/ Its label; "" = none.
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub what: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Hosts {
    at: i64,
    hosts: Vec<Host>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Stamped {
    at: i64,
    names: Vec<String>,
}

/// 用這些字連到了哪裡：下次就先拿這些編號去問（`cmd/ssh.rs` `ask_ahead`）。只用來搶先，用的一定是那次問到的。
/// Where these words led to: next time these numbers are what is asked about first (`cmd/ssh.rs` `ask_ahead`). Only a
/// head start: what is used is always what was asked for that time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    /// `box`、`box@pi`：指令列上怎麼寫的。/ As written on the command line.
    pub typed: String,
    pub tunnel: i64,
    pub account_id: i64,
    pub account: String,
    /// ssh 設定裡的別名，那個檔也用它開頭。/ The alias in the ssh config; that file's name begins with it.
    pub alias: String,
}

/// 記得幾個，最久沒用的先忘。/ How many are kept; the one not used for the longest is forgotten first.
const WAYS: usize = 200;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    server: String,
    /// 誰的名字：`telepy login` 的是空的，環境變數 token 的是它的雜湊（見 [`who`]）。/ Whose names: "" for `telepy login`'s, a digest for a token from the environment (see [`who`]).
    #[serde(default)]
    who: String,
    #[serde(default)]
    tunnels_at: i64,
    #[serde(default)]
    tunnels: Vec<Tunnel>,
    #[serde(default)]
    accounts: BTreeMap<i64, Stamped>,
    #[serde(default)]
    hosts: BTreeMap<i64, Hosts>,
    #[serde(default)]
    groups: Option<Stamped>,
    #[serde(default)]
    snippets: Option<Stamped>,
    /// 最近用到的在前。/ The latest used first.
    #[serde(default)]
    ways: Vec<Way>,
}

fn path() -> PathBuf {
    creds::config_dir().join("completion.json")
}

fn now() -> i64 {
    crate::now()
}

/// 補完現在用誰的身分問：`TELEPY_TOKEN` 的名字不能混進存著的登入（反過來也是），所以快取記著是誰的；token 本身不留。
/// Whose access completion asks with: names seen through `TELEPY_TOKEN` must not mix with the stored sign-in's (or the
/// other way round), so the cache says whose they are. The token itself is not kept.
fn who() -> String {
    use sha2::{Digest, Sha256};
    std::env::var("TELEPY_TOKEN").ok().filter(|t| !t.is_empty()).map(|t| format!("{:x}", Sha256::digest(t))).unwrap_or_default()
}

/// 這台伺服器、這個身分的快取（換了就從空的開始）。/ This server's cache for whoever is asking (another server or person starts empty).
fn load(server: &str) -> Cache {
    let who = who();
    let cache: Cache = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if cache.server == server && cache.who == who {
        cache
    } else {
        Cache { server: server.to_string(), who, ..Default::default() }
    }
}

fn save(cache: &Cache) {
    if let Ok(s) = serde_json::to_string(cache) {
        let _ = creds::write_private(&path(), &s);
    }
}

/// 登出就忘掉（名字留在本機也沒用了）。/ Forgotten on sign-out.
pub fn forget() {
    let _ = std::fs::remove_file(path());
}

/// 後端的隧道 JSON → 快取裡的樣子。/ The backend's tunnel JSON → the cached shape.
pub fn tunnels_from(list: &[Value]) -> Vec<Tunnel> {
    list.iter()
        .filter_map(|t| {
            Some(Tunnel {
                id: t["id"].as_i64()?,
                name: t["host_friendly_name"].as_str()?.to_string(),
                health: t["health"].as_str().unwrap_or("").to_string(),
                labels: t["labels"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default(),
            })
        })
        .collect()
}

/// 一般指令拿到隧道清單時順手記下（盡力而為）。/ Ordinary commands note the tunnel list on the way (best effort).
pub fn remember_tunnels(server: &str, list: &[Value]) {
    let mut c = load(server);
    c.tunnels = tunnels_from(list);
    c.tunnels_at = now();
    let ids: Vec<i64> = c.tunnels.iter().map(|t| t.id).collect();
    c.accounts.retain(|id, _| ids.contains(id));
    c.hosts.retain(|id, _| ids.contains(id));
    c.ways.retain(|w| ids.contains(&w.tunnel));
    save(&c);
}

/// 最近一次連到的、`which` 說是的那個。/ The latest of those connected to that `which` says it is.
pub fn way(server: &str, which: impl Fn(&Way) -> bool) -> Option<Way> {
    load(server).ways.into_iter().find(which)
}

/// 記下這次連到哪裡；就是上一次那個的話不必寫檔。/ Note where this one led to; nothing is written when it is the same as the time before.
pub fn remember_way(server: &str, way: Way) {
    let mut c = load(server);
    if c.ways.first() != Some(&way) {
        latest_first(&mut c.ways, way);
        save(&c);
    }
}

fn latest_first(ways: &mut Vec<Way>, way: Way) {
    ways.retain(|w| w.typed != way.typed);
    ways.insert(0, way);
    ways.truncate(WAYS);
}

/// `ls` / `status` 查到的帳號也記下。/ Accounts that `ls` / `status` looked up, noted too.
pub fn remember_accounts(server: &str, found: &[(i64, Vec<String>)]) {
    let mut c = load(server);
    for (id, names) in found {
        c.accounts.insert(*id, Stamped { at: now(), names: names.clone() });
    }
    save(&c);
}

/// 後端的區網主機 JSON → 快取裡的樣子。/ The backend's LAN hosts → the cached shape.
fn hosts_from(v: &Value) -> Vec<Host> {
    let text = |h: &Value, k: &str| h[k].as_str().unwrap_or("").to_string();
    let hosts = v["hosts"].as_array().map(Vec::as_slice).unwrap_or_default();
    hosts.iter().map(|h| Host { address: text(h, "address"), label: text(h, "label"), what: text(h, "hostname") }).filter(|h| !h.address.is_empty()).collect()
}

/// `lan …` 查到的主機也記下。/ The hosts `lan …` looked up, noted too.
pub fn remember_hosts(server: &str, tunnel: i64, answer: &Value) {
    let mut c = load(server);
    c.hosts.insert(tunnel, Hosts { at: now(), hosts: hosts_from(answer) });
    save(&c);
}

/// 現在登入的伺服器（`TELEPY_URL` 或 `telepy login` 存的；只讀設定檔，不碰金鑰圈）。
/// The server in use (`TELEPY_URL` or the stored one; reads the config file only, never the keyring).
fn current_server() -> Option<String> {
    std::env::var("TELEPY_URL").ok().filter(|s| !s.is_empty()).map(|s| creds::normalize_server(&s)).or_else(|| creds::load_profile().map(|p| p.server))
}

/// 這台電腦已經記得的名字（不連網；範例拿來填佔位字）。/ The names this computer already remembers (no network; the examples fill their placeholders with them).
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub server: String,
    pub tunnels: Vec<Tunnel>,
    pub accounts: BTreeMap<i64, Vec<String>>,
    pub groups: Vec<String>,
    pub snippets: Vec<String>,
}

pub fn known() -> Known {
    let Some(server) = current_server() else { return Known::default() };
    let c = load(&server);
    let names = |s: Option<Stamped>| s.map(|s| s.names).unwrap_or_default();
    Known { server, tunnels: c.tunnels, accounts: c.accounts.into_iter().map(|(id, s)| (id, s.names)).collect(), groups: names(c.groups), snippets: names(c.snippets) }
}

/// 快取過期才開 API（才讀金鑰圈）。`TELEPY_URL` 跟存的登入不是同一台時開不了：寧可沒有，也不把別台的名字記到這台。
/// Opens the API (and reads the keyring) only when the cache is stale. With `TELEPY_URL` naming another server than the
/// stored sign-in it fails: no names rather than the other server's names under this one.
fn api() -> Option<Api> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    Api::open(env("TELEPY_URL").as_deref(), env("TELEPY_TOKEN").as_deref()).ok()
}

fn fresh(at: i64, ttl: i64) -> bool {
    now().saturating_sub(at) < ttl
}

fn tunnels() -> (Option<String>, Vec<Tunnel>) {
    let Some(server) = current_server() else { return (None, Vec::new()) };
    let mut c = load(&server);
    if !fresh(c.tunnels_at, TUNNELS_FRESH) {
        match api().and_then(|a| a.get_quick("/api/reverse/server/dashboard", ASK_FOR).ok()) {
            Some(v) => {
                c.tunnels = tunnels_from(v.at("tunnels").as_array().map(Vec::as_slice).unwrap_or_default());
                c.tunnels_at = now();
            }
            None => c.tunnels_at = failed_at(TUNNELS_FRESH),
        }
        save(&c);
    }
    (Some(server), c.tunnels)
}

fn accounts(server: &str, id: i64) -> Vec<String> {
    let mut c = load(server);
    if let Some(s) = c.accounts.get(&id).filter(|s| fresh(s.at, OTHERS_FRESH)) {
        return s.names.clone();
    }
    let names = match api().and_then(|a| a.get_quick(&format!("/api/reverse/server/{id}/usernames"), ASK_FOR).ok()) {
        Some(v) => Stamped { at: now(), names: v.at("usernames").as_array().map(|a| a.iter().filter_map(|u| u.at("username").as_str().map(str::to_string)).collect()).unwrap_or_default() },
        None => Stamped { at: failed_at(OTHERS_FRESH), names: c.accounts.get(&id).map(|s| s.names.clone()).unwrap_or_default() },
    };
    c.accounts.insert(id, names.clone());
    save(&c);
    names.names
}

/// 一條通道後面的主機（快取 5 分鐘）。/ The hosts behind a tunnel, cached for 5 minutes.
fn hosts(server: &str, id: i64) -> Vec<Host> {
    let mut c = load(server);
    if let Some(s) = c.hosts.get(&id).filter(|s| fresh(s.at, OTHERS_FRESH)) {
        return s.hosts.clone();
    }
    let found = match api().and_then(|a| a.get_quick(&format!("/api/reverse/server/{id}/lan/hosts"), ASK_FOR).ok()) {
        Some(v) => Hosts { at: now(), hosts: hosts_from(&v) },
        None => Hosts { at: failed_at(OTHERS_FRESH), hosts: c.hosts.get(&id).map(|s| s.hosts.clone()).unwrap_or_default() },
    };
    c.hosts.insert(id, found.clone());
    save(&c);
    found.hosts
}

/// 群組或片段的名字（快取 5 分鐘）。/ Group or snippet names, cached for 5 minutes.
fn names(pick: fn(&mut Cache) -> &mut Option<Stamped>, path: &str, list: &str) -> Vec<String> {
    let Some(server) = current_server() else { return Vec::new() };
    let mut c = load(&server);
    if let Some(s) = pick(&mut c).as_ref().filter(|s| fresh(s.at, OTHERS_FRESH)) {
        return s.names.clone();
    }
    let names = match api().and_then(|a| a.get_quick(path, ASK_FOR).ok()) {
        Some(v) => Stamped { at: now(), names: v.at(list).as_array().map(|a| a.iter().filter_map(|x| x.at("name").as_str().map(str::to_string)).collect()).unwrap_or_default() },
        None => Stamped { at: failed_at(OTHERS_FRESH), names: pick(&mut c).as_ref().map(|s| s.names.clone()).unwrap_or_default() },
    };
    *pick(&mut c) = Some(names.clone());
    save(&c);
    names.names
}

// ---------------------------------------------------------------- picking candidates (pure)

/// 一個候選：值與一行說明。/ A candidate: the value and a one-line help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cand {
    pub value: String,
    pub help: Option<String>,
}

/// 以 `prefix` 開頭的；一個都沒有時不分大小寫再找一次（隧道名稱本來就不分大小寫）。
/// Those starting with `prefix`; when none do, again ignoring case (tunnel names are unique ignoring case anyway).
pub fn starting_with<'a>(items: &'a [String], prefix: &str) -> Vec<&'a str> {
    let exact: Vec<&str> = items.iter().map(String::as_str).filter(|n| n.starts_with(prefix)).collect();
    if !exact.is_empty() {
        return exact;
    }
    let lower = prefix.to_lowercase();
    items.iter().map(String::as_str).filter(|n| n.to_lowercase().starts_with(&lower)).collect()
}

fn tunnel_cands(tunnels: &[Tunnel], prefix: &str, before: &str) -> Vec<Cand> {
    let names: Vec<String> = tunnels.iter().map(|t| t.name.clone()).collect();
    starting_with(&names, prefix)
        .into_iter()
        .map(|n| {
            let t = tunnels.iter().find(|t| t.name == n);
            Cand { value: format!("{before}{n}"), help: t.map(|t| t.health.clone()).filter(|h| !h.is_empty()) }
        })
        .collect()
}

/// `<tunnel>[@account]`：`box@` 之後補 box 上的帳號；`root@` 而 root 不是隧道 = ssh 的 `account@tunnel` 寫法，補隧道。
/// `<tunnel>[@account]`: after `box@` the accounts on box; `root@` where root is no tunnel = ssh's `account@tunnel`, so tunnels.
pub fn targets(word: &str, tunnels: &[Tunnel], with_account: bool, accounts_of: impl Fn(i64) -> Vec<String>) -> Vec<Cand> {
    if with_account {
        if let Some((left, right)) = word.split_once('@') {
            return match tunnels.iter().find(|t| t.name.eq_ignore_ascii_case(left)) {
                Some(t) => starting_with(&accounts_of(t.id), right).into_iter().map(|a| Cand { value: format!("{left}@{a}"), help: None }).collect(),
                None => tunnel_cands(tunnels, right, &format!("{left}@")),
            };
        }
    }
    tunnel_cands(tunnels, word, "")
}

/// `telepy ssh` 的目標：`<通道>[@帳號]`（名稱或帳號裡可以有 `/`），再來是斜線之後那台裝置後面的主機（`box/`、
/// `box@pi/admin@`）；寫法就是指令收的，沒有 `cp` 那個冒號。
/// The target of `telepy ssh`: `<tunnel>[@account]` (either may have a `/` in it), then the hosts behind the device a
/// slash follows (`box/`, `box@pi/admin@`), written as the command takes them, without the colon `cp` puts there.
pub fn ssh_targets(word: &str, tunnels: &[Tunnel], accounts_of: impl Fn(i64) -> Vec<String>, hosts_of: impl Fn(i64) -> Vec<Host>) -> Vec<Cand> {
    let Some((device, rest)) = word.split_once('/') else { return targets(word, tunnels, true, accounts_of) };
    // 斜線前面沒有字的，指令不收（[`target::ssh_target`]），不當成唯一的那條。/ Nothing before the slash is refused by the command
    // ([`target::ssh_target`]): not taken for the only tunnel there is.
    let behind = tunnel_of(device, tunnels).filter(|_| !device.is_empty());
    // `box/admin@` 是「box 後面的主機、用 admin 登入」，不是帳號 `box/admin` 要接哪條通道。
    // `box/admin@` is a login on a host behind box, not the account `box/admin` with a tunnel to follow.
    let a_login = |left: &str| behind.is_some() && left.contains('/') && !tunnels.iter().any(|t| t.name.eq_ignore_ascii_case(left));
    let mut out = if word.split_once('@').is_some_and(|(left, _)| a_login(left)) { Vec::new() } else { targets(word, tunnels, true, &accounts_of) };
    let Some(t) = behind else { return out };
    let (login, host) = rest.rsplit_once('@').map_or(("", rest), |(l, h)| (l, h));
    let before = if login.is_empty() { format!("{device}/") } else { format!("{device}/{login}@") };
    let hosts = hosts_of(t.id);
    // 補上去的字，指令要讀得回同一台：標籤裡有 `@`、`:`、`/` 的會被讀成登入、port 或別的主機，像編號或位址的讀成那個編號、
    // 那個位址，好幾台同一個標籤的指令會拒絕——這些都改補位址。/ What is offered has to read back in the command as that
    // host: a label with `@`, `:` or `/` in it would be read as a login, a port or another host, one like an id or an
    // address as that id or address, and a label several hosts share is refused by the command, so for those the address
    // is offered.
    let reads_back = |label: &str| {
        let alone = hosts.iter().filter(|h| h.label.eq_ignore_ascii_case(label) || h.address == label).count() == 1;
        alone && target::reads_as_a_label(label) && matches!(target::ssh_target(&format!("{before}{label}")), Ok(target::SshTarget::Lan { host, port: None, login: read, .. }) if host == label && read.as_deref().unwrap_or_default() == login)
    };
    // 跟 [`lan_hosts`] 一樣：有標籤的補標籤（說明是位址），開始打數字就補位址；只是每一台自己算，同名的不會併成一個。
    // As [`lan_hosts`]: a label where there is one (the address as its help), addresses once digits are typed; only each
    // host is worked out by itself, so hosts of one name are not folded into one.
    let by_address = host.starts_with(|c: char| c.is_ascii_digit());
    // 通道清單換成指令解析用的樣子，問的就是同一個函式（`cmd::keeps_its_slash`）。/ The tunnel list in the shape the
    // commands resolve from, so the very same function is asked (`cmd::keeps_its_slash`).
    let as_the_commands_see: Vec<serde_json::Value> = tunnels.iter().map(|t| serde_json::json!({ "id": t.id, "host_friendly_name": t.name })).collect();
    // 帳號每條通道只查一次。/ The accounts are looked up once a tunnel.
    let looked_up = std::cell::RefCell::new(BTreeMap::new());
    let has_account = |t: &serde_json::Value, account: &str| {
        let id = t["id"].as_i64().unwrap_or_default();
        Ok(looked_up.borrow_mut().entry(id).or_insert_with(|| accounts_of(id)).iter().any(|a| a == account))
    };
    for h in &hosts {
        // 補出來的整個字若剛好說的是一台裝置（名稱或帳號裡有 `/` 的），指令會連到那一台：改補位址。
        // A whole word that happens to name a device (one with a `/` in its name or its account) would lead the command
        // there: the address is offered then.
        let a_device = |value: &str| crate::cmd::keeps_its_slash(&as_the_commands_see, &format!("{before}{value}"), has_account).unwrap_or(true);
        let named = !by_address && !h.label.is_empty() && reads_back(&h.label) && !a_device(&h.label);
        let value = if named { &h.label } else { &h.address };
        // 打的字對得上補出來的字，或對得上它的標籤（補的是位址時，打 `cam` 也找得到那兩台叫 cam 的）。
        // What was typed begins the word offered, or its label (with the address offered, typing `cam` still finds the two called cam).
        let begins = |text: &String| !text.is_empty() && !starting_with(std::slice::from_ref(text), host).is_empty();
        if value.is_empty() || a_device(value) || !(begins(value) || (!by_address && begins(&h.label))) {
            continue;
        }
        let other = if named { &h.address } else if h.label.is_empty() { &h.what } else { &h.label };
        out.push(Cand { value: format!("{before}{value}"), help: Some(other.clone()).filter(|o| !o.is_empty()).or(Some("LAN host".into())) });
    }
    out
}

/// 區網主機：有名字的補名字（說明是位址），沒有的、名字會被讀成編號或位址的補位址；開始打數字就全部補位址。
/// LAN hosts: by label (the address is the help), or by address when there is none or it would be read as an id or an
/// address; once digits are typed, by address.
pub fn lan_hosts(word: &str, hosts: &[Host]) -> Vec<Cand> {
    let by_address = word.starts_with(|c: char| c.is_ascii_digit());
    let named = |h: &Host| !by_address && !h.label.is_empty() && target::reads_as_a_label(&h.label);
    let values: Vec<String> = hosts.iter().map(|h| if named(h) { h.label.clone() } else { h.address.clone() }).collect();
    let help = |value: &str| {
        let h = hosts.iter().find(|h| if named(h) { h.label == value } else { h.address == value })?;
        let other = if named(h) { &h.address } else if h.label.is_empty() { &h.what } else { &h.label };
        Some(other.clone()).filter(|o| !o.is_empty())
    };
    starting_with(&values, word).into_iter().map(|v| Cand { value: v.to_string(), help: help(v) }).collect()
}

/// 這個字指的通道，跟指令認的一樣（`cmd::tunnels::resolve`）：沒寫名字（空的、`@帳號`）是唯一的那條；先看名稱，都不是才看代號。
/// The tunnel a word names, the way the commands read it (`cmd::tunnels::resolve`): without a name (empty, `@account`) the
/// only one there is; by name first, by id only when no name fits.
fn tunnel_of<'a>(word: &str, tunnels: &'a [Tunnel]) -> Option<&'a Tunnel> {
    if word.trim().is_empty() || word.trim().starts_with('@') {
        return tunnels.first().filter(|_| tunnels.len() == 1);
    }
    let by_id = |name: &str| name.parse::<i64>().ok().and_then(|id| tunnels.iter().find(|t| t.id == id));
    target::candidates(word).into_iter().find_map(|c| tunnels.iter().find(|t| t.name == c.tunnel).or_else(|| by_id(&c.tunnel)))
}

/// 子指令之後第一個不是選項（也不是選項的值）的字：`forward --local 7 box …`、`lan show box …` 的 `box`。
/// The first word after the subcommands that is neither a flag nor a flag's value: `box` in `forward --local 7 box …` and `lan show box …`.
fn first_word(words: &[String], root: &clap::Command) -> Option<String> {
    let mut cur = root;
    let mut words = words.iter();
    while let Some(w) = words.next() {
        if w.starts_with('-') && w.len() > 1 {
            let name = w.trim_start_matches('-');
            let known = root.get_arguments().chain(cur.get_arguments());
            let arg = known.into_iter().find(|a| if w.starts_with("--") { a.get_long_and_visible_aliases().is_some_and(|l| l.contains(&name)) } else { a.get_short().is_some_and(|c| name.chars().eq([c])) });
            if arg.is_some_and(|a| a.get_action().takes_values()) {
                words.next();
            }
        } else if let Some(sub) = cur.find_subcommand(w) {
            cur = sub;
        } else {
            return Some(w.clone());
        }
    }
    None
}

/// cp / scp 的一邊：本機路徑或 `<tunnel>[@account]:`（裝置上的路徑不補，那要連過去才知道）。
/// One side of cp / scp: a local path or `<tunnel>[@account]:` (paths on the device aren't completed; that needs a connection).
pub fn remotes(word: &str, tunnels: &[Tunnel], accounts_of: impl Fn(i64) -> Vec<String>, hosts_of: Option<&dyn Fn(i64) -> Vec<Host>>) -> Vec<Cand> {
    if target::parse_remote(word).is_some() || word.starts_with(['.', '/', '~']) {
        return Vec::new();
    }
    // `box/`、`box/admin@`：裝置後面的主機。前面那段不是通道就是本機的資料夾。
    // `box/`, `box/admin@`: the hosts behind the device (only `cp` reaches them: `hosts_of`). When the part before isn't a tunnel, it is a local folder.
    if let Some((device, rest)) = word.split_once('/') {
        let Some((t, hosts_of)) = tunnel_of(device, tunnels).zip(hosts_of) else { return Vec::new() };
        let (login, host) = rest.rsplit_once('@').map_or(("", rest), |(l, h)| (l, h));
        let before = if login.is_empty() { format!("{device}/") } else { format!("{device}/{login}@") };
        return lan_hosts(host, &hosts_of(t.id)).into_iter().map(|c| Cand { value: format!("{before}{}:", c.value), help: c.help.or(Some("LAN host".into())) }).collect();
    }
    targets(word, tunnels, true, accounts_of).into_iter().map(|c| Cand { value: format!("{}:", c.value), help: c.help.or(Some("device".into())) }).collect()
}

/// 每條隧道的標籤，去重排序。/ Every tunnel's labels, de-duplicated and sorted.
pub fn labels_of(tunnels: &[Tunnel]) -> Vec<String> {
    let mut all: Vec<String> = tunnels.iter().flat_map(|t| t.labels.iter().cloned()).collect();
    all.sort();
    all.dedup();
    all
}

/// bash 不會幫值加跳脫：有空白的名字（群組、片段）先跳脫好。其他 shell 自己會。
/// bash doesn't escape values: names with blanks (groups, snippets) are escaped first. Other shells do it themselves.
pub fn for_shell(value: &str, bash: bool) -> String {
    if !bash {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c.is_whitespace() || "\\'\"$`!&;|<>()*?[]{}#~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------- what the shell calls

fn bash() -> bool {
    // 只有 bash 的補完腳本會帶這個。/ Only the bash completion script passes this.
    std::env::var_os("_CLAP_COMPLETE_COMP_TYPE").is_some()
}

fn out(cands: Vec<Cand>) -> Vec<CompletionCandidate> {
    let bash = bash();
    cands.into_iter().map(|c| CompletionCandidate::new(for_shell(&c.value, bash)).help(c.help.map(Into::into))).collect()
}

fn word(current: &OsStr) -> String {
    current.to_string_lossy().into_owned()
}

fn with_accounts(current: &OsStr, with_account: bool) -> Vec<CompletionCandidate> {
    let (server, list) = tunnels();
    let Some(server) = server else { return Vec::new() };
    out(targets(&word(current), &list, with_account, |id| accounts(&server, id)))
}

/// 隧道名稱。/ Tunnel names.
pub fn tunnel(current: &OsStr) -> Vec<CompletionCandidate> {
    with_accounts(current, false)
}

/// `<tunnel>[@account]`。
pub fn target(current: &OsStr) -> Vec<CompletionCandidate> {
    with_accounts(current, true)
}

/// `telepy ssh`：`<tunnel>[@account]`，或斜線後面裝置背後的主機。/ `telepy ssh`: `<tunnel>[@account]`, or after a slash a host behind the device.
pub fn ssh_target(current: &OsStr) -> Vec<CompletionCandidate> {
    let (server, list) = tunnels();
    let Some(server) = server else { return Vec::new() };
    out(ssh_targets(&word(current), &list, |id| accounts(&server, id), |id| hosts(&server, id)))
}

/// scp / rsync：本機路徑加上 `<tunnel>:`。/ scp / rsync: local paths plus `<tunnel>:`.
pub fn remote_or_path(current: &OsStr) -> Vec<CompletionCandidate> {
    path_or_remote(current, false)
}

/// cp：另外還有裝置後面的主機 `<tunnel>/<host>:`。/ cp: also the hosts behind a device, `<tunnel>/<host>:`.
pub fn cp_side(current: &OsStr) -> Vec<CompletionCandidate> {
    path_or_remote(current, true)
}

fn path_or_remote(current: &OsStr, lan: bool) -> Vec<CompletionCandidate> {
    let mut found = PathCompleter::any().complete(current);
    let (server, list) = tunnels();
    if let Some(server) = server {
        let behind = |id| hosts(&server, id);
        found.extend(out(remotes(&word(current), &list, |id| accounts(&server, id), lan.then_some(&behind))));
    }
    found
}

/// 前面已經打好的字（shell 把整行給我們：`telepy -- telepy forward box …`；bash 與 elvish 另外說游標在第幾個，其他的在最後）。
/// The words typed before this one (the shell passes the whole line: `telepy -- telepy forward box …`; bash and elvish
/// also say which word the cursor is on, for the others it is the last).
fn words_before() -> Vec<String> {
    let words: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).skip_while(|a| a != "--").skip(1).collect();
    let at = std::env::var("_CLAP_COMPLETE_INDEX").ok().and_then(|i| i.parse().ok()).unwrap_or(words.len().saturating_sub(1));
    words.into_iter().take(at).skip(1).collect()
}

/// `forward <tunnel> <主機>`、`lan show <tunnel> <主機>`……/ The host after a tunnel: `forward <tunnel> <host>`, `lan show <tunnel> <host>`…
pub fn lan_host(current: &OsStr) -> Vec<CompletionCandidate> {
    let (server, list) = tunnels();
    let Some((server, tunnel)) = server.zip(first_word(&words_before(), &crate::command()).and_then(|w| tunnel_of(&w, &list))) else { return Vec::new() };
    out(lan_hosts(&word(current), &hosts(&server, tunnel.id)))
}

/// `--label`。
pub fn label(current: &OsStr) -> Vec<CompletionCandidate> {
    let all = labels_of(&tunnels().1);
    out(starting_with(&all, &word(current)).into_iter().map(|l| Cand { value: l.to_string(), help: None }).collect())
}

/// `--group`：自己的隧道群組。/ Your tunnel groups.
pub fn group(current: &OsStr) -> Vec<CompletionCandidate> {
    let all = names(|c| &mut c.groups, "/api/reverse/tunnel-groups", "groups");
    out(starting_with(&all, &word(current)).into_iter().map(|g| Cand { value: g.to_string(), help: None }).collect())
}

/// `run <snippet>`：工具箱片段。/ Toolbox snippets.
pub fn snippet(current: &OsStr) -> Vec<CompletionCandidate> {
    let all = names(|c| &mut c.snippets, "/api/snippets", "snippets");
    out(starting_with(&all, &word(current)).into_iter().map(|s| Cand { value: s.to_string(), help: None }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: i64, name: &str, health: &str, labels: &[&str]) -> Tunnel {
        Tunnel { id, name: name.into(), health: health.into(), labels: labels.iter().map(|s| s.to_string()).collect() }
    }

    fn values(c: Vec<Cand>) -> Vec<String> {
        c.into_iter().map(|c| c.value).collect()
    }

    fn list() -> Vec<Tunnel> {
        vec![t(1, "box", "online", &["env=prod"]), t(2, "Bastion", "offline", &["env=prod", "edge"]), t(3, "pi", "never", &[])]
    }

    fn accounts(id: i64) -> Vec<String> {
        match id {
            1 => vec!["root".into(), "pi".into()],
            _ => vec![],
        }
    }

    fn hosts(id: i64) -> Vec<Host> {
        let host = |address: &str, label: &str, what: &str| Host { address: address.into(), label: label.into(), what: what.into() };
        if id == 1 { vec![host("10.0.0.5", "nas", ""), host("10.0.0.7", "", "printer.lan")] } else { vec![] }
    }

    #[test]
    fn the_ways_used_lately_are_kept() {
        let way = |typed: &str, tunnel| Way { typed: typed.into(), tunnel, account_id: 1, account: "pi".into(), alias: "box-pi".into() };
        let mut ways = Vec::new();
        for n in 0..WAYS as i64 {
            latest_first(&mut ways, way(&format!("t{n}"), n));
        }
        // 同樣的字換了地方：只留新的；滿了就忘掉最久沒用的。/ The same words leading elsewhere: only the new one stays; when full, the one unused for the longest goes.
        latest_first(&mut ways, way("t1", 900));
        latest_first(&mut ways, way("new", 901));
        assert_eq!((ways[0].typed.as_str(), ways[1].tunnel, ways.len()), ("new", 900, WAYS));
        assert_eq!(ways.iter().filter(|w| w.typed == "t1").count(), 1);
        assert_eq!(ways.last().unwrap().typed, "t2");
    }

    #[test]
    fn tunnel_names_with_their_health() {
        let l = list();
        assert_eq!(targets("b", &l, true, accounts), vec![Cand { value: "box".into(), help: Some("online".into()) }]);
        assert_eq!(values(targets("", &l, true, accounts)), ["box", "Bastion", "pi"]);
        assert_eq!(values(targets("ba", &l, true, accounts)), ["Bastion"], "case only matters when something matches exactly");
        assert_eq!(values(targets("B", &l, true, accounts)), ["Bastion"]);
    }

    #[test]
    fn accounts_after_the_at() {
        let l = list();
        assert_eq!(values(targets("box@", &l, true, accounts)), ["box@root", "box@pi"]);
        assert_eq!(values(targets("box@r", &l, true, accounts)), ["box@root"]);
        assert_eq!(values(targets("BOX@p", &l, true, accounts)), ["BOX@pi"], "what was typed stays");
        // `root@` 不是隧道：ssh 的 account@tunnel 寫法。/ `root@` is no tunnel: ssh's account@tunnel.
        assert_eq!(values(targets("root@b", &l, true, accounts)), ["root@box"]);
        assert_eq!(values(targets("root@B", &l, true, accounts)), ["root@Bastion"]);
        assert_eq!(values(targets("box@", &l, false, accounts)), Vec::<String>::new(), "status takes a name only");
    }

    #[test]
    fn copy_sides_end_with_a_colon() {
        let l = list();
        for (typed, want) in [
            ("p", &["pi:"][..]),
            ("box@r", &["box@root:"]),
            // 裝置後面的主機：名字優先，打數字就是位址；登入帳號與裝置的帳號都留著。
            // Hosts behind the device: by label, by address once digits are typed; the login and the device's account stay.
            ("box/", &["box/nas:", "box/10.0.0.7:"]),
            ("box/10", &["box/10.0.0.5:", "box/10.0.0.7:"]),
            ("box@pi/admin@n", &["box@pi/admin@nas:"]),
            // 裝置上的路徑不補；不是通道的那段是本機資料夾。/ No paths on the device; a first part that is no tunnel is a local folder.
            ("box:/etc", &[]),
            ("box/nas:/etc", &[]),
            ("src/", &[]),
            ("./b", &[]),
            ("~/b", &[]),
        ] {
            assert_eq!(values(remotes(typed, &l, accounts, Some(&hosts))), want, "{typed}");
        }
        assert!(remotes("box/", &l, accounts, None).is_empty(), "scp and rsync don't reach them");
    }

    #[test]
    fn hosts_after_a_tunnel() {
        let l = list();
        let root = crate::command();
        let words = |w: &str| w.split(' ').map(String::from).collect::<Vec<_>>();
        for (before, want) in [("forward box", Some(1)), ("forward --open root@box", Some(1)), ("forward --local 3 box", Some(1)), ("--server https://x lan show 3", Some(3)), ("lan show", None), ("lan show nope box", None)] {
            assert_eq!(first_word(&words(before), &root).and_then(|w| tunnel_of(&w, &l)).map(|t| t.id), want, "{before:?}");
        }
        // 名字先、代號後，跟指令一樣；名字剛好是子指令也不會認錯。/ Names before ids, like the commands; a tunnel named like a subcommand misleads nobody.
        let odd = [t(2, "edge", "online", &[]), t(9, "2", "online", &[]), t(4, "lan", "online", &[])];
        for (word, all, want) in [("2", &odd[..], Some(9)), ("04", &odd, Some(4)), ("@pi", &odd, None), ("@pi", &odd[..1], Some(2)), ("", &odd[..1], Some(2))] {
            assert_eq!(tunnel_of(word, all).map(|t| t.id), want, "{word:?}");
        }
        assert_eq!(first_word(&words("lan show edge"), &root).as_deref(), Some("edge"));
        let cand = |v: &str, h: &str| Cand { value: v.into(), help: (!h.is_empty()).then(|| h.into()) };
        assert_eq!(lan_hosts("", &hosts(1)), [cand("nas", "10.0.0.5"), cand("10.0.0.7", "printer.lan")]);
        assert_eq!(lan_hosts("1", &hosts(1)), [cand("10.0.0.5", "nas"), cand("10.0.0.7", "printer.lan")]);
        // 標籤只有數字（指令讀成編號）、或就是一個位址（指令讀成那個位址）：補自己的位址。
        // A label of digits alone (the commands read an id) or one that is an address (they read that address): its own address is offered.
        let odd = |address: &str, label: &str| Host { address: address.into(), label: label.into(), what: String::new() };
        assert_eq!(lan_hosts("", &[odd("10.0.0.5", "7"), odd("10.0.0.6", "10.0.0.9"), odd("10.0.0.7", "nas")]), [cand("10.0.0.5", "7"), cand("10.0.0.6", "10.0.0.9"), cand("nas", "10.0.0.7")]);
    }

    /// `telepy ssh` 斜線後面補的字，指令要讀得回同一台：標籤裡有 `@`、`:` 的會被讀成登入或 port，兩台同一個標籤的指令
    /// 會拒絕，這些都補位址（說明寫標籤）。
    /// What is offered after the slash of `telepy ssh` reads back in the command as that host: a label with `@` or `:`
    /// in it would be read as a login or a port, and a label two hosts share is refused, so those get their address (with
    /// the label as the help).
    #[test]
    fn ssh_offers_hosts_in_a_spelling_that_reads_back() {
        let l = list();
        let host = |address: &str, label: &str| Host { address: address.into(), label: label.into(), what: String::new() };
        // 只有數字的標籤指令讀成編號，像位址的讀成那個位址：也補自己的位址。/ A label of digits alone is read as an id and one like an address as that address: they get their own address too.
        let behind = |_: i64| vec![host("10.0.0.5", "nas"), host("10.0.0.6", "backup@nas"), host("10.0.0.7", "web:8080"), host("10.0.0.8", "cam"), host("10.0.0.9", "cam"), host("10.0.0.10", ""), host("10.0.0.11", "7"), host("10.0.0.12", "10.0.0.99")];
        let accounts = |_: i64| vec!["pi".to_string()];
        let got = |word: &str| values(ssh_targets(word, &l, accounts, behind));
        assert_eq!(got("box/"), ["box/nas", "box/10.0.0.6", "box/10.0.0.7", "box/10.0.0.8", "box/10.0.0.9", "box/10.0.0.10", "box/10.0.0.11", "box/10.0.0.12"]);
        assert_eq!(got("box@pi/admin@n"), ["box@pi/admin@nas"]);
        assert_eq!(got("box/1"), ["box/10.0.0.5", "box/10.0.0.6", "box/10.0.0.7", "box/10.0.0.8", "box/10.0.0.9", "box/10.0.0.10", "box/10.0.0.11", "box/10.0.0.12"]);
        assert_eq!(got("box/cam"), ["box/10.0.0.8", "box/10.0.0.9"], "typing a label two hosts share finds both, by address");
        // 每一個補出來的字，指令讀回去就是那個位址或那個獨一無二的標籤。/ Each word offered reads back as that address or that one label.
        for word in got("box/") {
            let Ok(target::SshTarget::Lan { host, login: None, port: None, .. }) = target::ssh_target(&word) else { panic!("{word}") };
            assert!(behind(1).iter().filter(|h| h.address == host || h.label == host).count() == 1, "{word}");
        }
        assert!(got("nope/").is_empty() && got("bo") == values(targets("bo", &l, true, accounts)));
        // 只有一條通道時，`@帳號` 說的就是它；斜線前面什麼都沒有的，指令不收（說少了通道），就什麼都不補。
        // With a single tunnel `@account` means that one. Nothing at all before the slash is refused by the command (the tunnel is
        // missing), so nothing is offered.
        for (word, want) in [("@pi/na", &["@pi/nas"][..]), ("/na", &[]), ("/1", &[]), ("/", &[])] {
            assert_eq!(values(ssh_targets(word, &l[..1], accounts, behind)), want, "{word}");
            assert_eq!(target::ssh_target(&format!("{word}x")).is_ok(), !want.is_empty(), "{word}");
        }
        // 有一條（很舊的）通道名稱裡有 `/`：補出來的字若會被讀成它，改補位址；連位址也會的就不補。
        // With a (very old) tunnel that has a `/` in its name: a word that would be read as it gets the address instead,
        // and is left out when the address would be read so too.
        let old = [l.clone(), vec![t(8, "box/nas", "online", &[]), t(9, "box/admin", "online", &[])]].concat();
        let with_old = |word: &str| values(ssh_targets(word, &old, accounts, behind));
        assert_eq!(with_old("box/n"), ["box/nas", "box/10.0.0.5"], "the device of that name, and the host by its address");
        assert!(with_old("box/admin@n").is_empty() && with_old("box/admin@1").is_empty());
        for word in with_old("box/") {
            let seen: Vec<serde_json::Value> = old.iter().map(|t| serde_json::json!({ "id": t.id, "host_friendly_name": t.name })).collect();
            let a_device = crate::cmd::keeps_its_slash(&seen, &word, |_, _| Ok(false)).unwrap();
            assert_eq!(a_device, old.iter().any(|t| t.name == word), "{word}");
        }
    }

    /// 名稱或帳號裡有 `/` 的裝置：打到 `/` 之後照樣補得出來，而會被讀成那個帳號的主機改補位址，連位址也會的不補。
    /// `<帳號>@<通道>` 裡的 `/` 也是帳號的。
    /// A device with a `/` in its name or its account is still completed after the `/`, and a host whose word would be
    /// read as that account is offered by its address, or not at all when that would be read so too. A `/` in
    /// `<account>@<tunnel>` belongs to the account as well.
    #[test]
    fn ssh_completes_an_account_with_a_slash() {
        let l = [list(), vec![t(8, "lab/pi", "online", &[])]].concat();
        let host = |address: &str, label: &str| Host { address: address.into(), label: label.into(), what: String::new() };
        let behind = |_: i64| vec![host("10.0.0.5", "nas"), host("10.0.0.6", "user")];
        let accounts = |id: i64| if id == 1 { vec!["pi".to_string(), "team/user".into(), "team/10.0.0.5".into()] } else { Vec::new() };
        let got = |word: &str| values(ssh_targets(word, &l, accounts, behind));
        for (word, want) in [
            ("lab", &["lab/pi"][..]),
            ("lab/", &["lab/pi"]),
            ("box@t", &["box@team/user", "box@team/10.0.0.5"]),
            ("box@team/", &["box@team/user", "box@team/10.0.0.5", "box@team/nas", "box@team/10.0.0.6"]),
            ("box@team/u", &["box@team/user", "box@team/10.0.0.6"]),
            ("box@team/1", &["box@team/10.0.0.5", "box@team/10.0.0.6"]),
            ("box@pi/n", &["box@pi/nas"]),
            // 左邊不是通道：右邊是通道，帳號照打的。/ The left is no tunnel: the right one is, with the account as typed.
            ("team/user@b", &["team/user@box"]),
            // 左邊的前半是通道：那是它後面的主機的登入，後面不接通道（`box`）。
            // The part before the slash is a tunnel: a login on a host behind it, with no tunnel (`box`) to follow.
            ("box/admin@n", &["box/admin@nas"]),
            ("box/admin@b", &[]),
        ] {
            assert_eq!(got(word), want, "{word}");
        }
    }

    #[test]
    fn labels_once_each() {
        assert_eq!(labels_of(&list()), ["edge", "env=prod"]);
    }

    #[test]
    fn bash_gets_escaped_values() {
        assert_eq!(for_shell("Home lab", true), "Home\\ lab");
        assert_eq!(for_shell("Home lab", false), "Home lab");
        assert_eq!(for_shell("box@root", true), "box@root");
        assert_eq!(for_shell("a$b", true), "a\\$b");
    }

    #[test]
    fn the_shell_is_guessed_from_shell() {
        let env = |v: &'static str| move |k: &str| (k == "SHELL").then(|| v.to_string());
        assert_eq!(detect_shell(false, env("/bin/zsh")), Some("zsh"));
        assert_eq!(detect_shell(false, env("/usr/local/bin/bash")), Some("bash"));
        assert_eq!(detect_shell(false, env("/opt/homebrew/bin/fish")), Some("fish"));
        assert_eq!(detect_shell(false, env("/usr/bin/pwsh")), Some("powershell"));
        assert_eq!(detect_shell(false, env("/bin/sh")), None);
        assert_eq!(detect_shell(true, |_| None), Some("powershell"));
        assert_eq!(detect_shell(false, |_| None), None);
    }

    #[test]
    fn the_setup_for_people_fits_the_terminal_and_never_breaks_a_line_to_add() {
        for shell in [Some("zsh"), Some("fish"), None] {
            for width in [40usize, 60, 79, 100] {
                let text = setup_human(shell, width, false);
                for s in SETUP {
                    assert!(text.lines().any(|l| l.trim_start() == s.line), "{} at {width}: the line to add is whole\n{text}", s.shell);
                }
                let prose: Vec<&str> = text.lines().filter(|l| !SETUP.iter().any(|s| l.trim_start() == s.line)).collect();
                assert!(prose.iter().all(|l| crate::table::width(l) <= width), "{width}:\n{text}");
            }
        }
        let text = setup_human(Some("zsh"), 79, false);
        assert!(text.starts_with("Tab completion for zsh: add this line to ~/.zshrc and open a new terminal.\n\n  eval \"$(telepy completions zsh)\"\n\nOther shells\n  bash        ~/.bashrc (macOS: ~/.bash_profile)\n              eval \"$(telepy completions bash)\"\n"), "{text}");
        assert!(setup_human(None, 79, false).contains("\nShells\n  bash "));
    }

    #[test]
    fn the_setup_text_puts_your_shell_first() {
        let text = setup_text(Some("zsh"), str::to_string);
        assert!(text.starts_with("Tab completion for zsh: add this line to ~/.zshrc"), "{text}");
        assert!(text.contains("\n  eval \"$(telepy completions zsh)\"\n"), "{text}");
        assert_eq!(text.matches("telepy completions zsh").count(), 1, "zsh is not listed again");
        assert!(text.contains("telepy completions fish | source"));
        let any = setup_text(None, str::to_string);
        assert!(SETUP.iter().all(|s| any.contains(s.line)), "{any}");
    }

    #[test]
    fn the_zsh_script_still_takes_the_colon_patch() {
        let mut buf = Vec::new();
        clap_complete::env::Shells::builtins().completer("zsh").unwrap().write_registration(VAR, "telepy", "telepy", "telepy", &mut buf).unwrap();
        let script = String::from_utf8(buf).unwrap();
        let patched = patch_zsh(&script);
        assert_ne!(patched, script, "clap's zsh script changed: update ZSH_PATCHES");
        assert!(patched.contains("_describe -V 'values' remotes -S ':'"));
        assert!(patched.contains(r#"remotes+=("${completion/\\:/}")"#), "{patched}");
    }

    #[test]
    fn every_setup_shell_is_one_clap_knows() {
        for s in SETUP {
            assert!(clap_complete::env::Shells::builtins().completer(s.shell).is_some(), "{}", s.shell);
        }
    }
}
