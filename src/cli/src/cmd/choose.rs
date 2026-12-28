//! 沒填通道時讓人自己選（`ssh`、`sftp`、`status`、`vpn`），以及通道有好幾個帳號、又沒有預設時選帳號。
//! 規則：只缺「哪一台」才問；缺「做什麼」照舊報錯，從來不猜。打錯的名稱也是錯誤，不會跳出選單。什麼時候能問是
//! `pick::may_ask`；不能問的時候這裡的東西都不跑，輸出跟沒有選單時一字不差。選完在 stderr 印一行可以照打的完整指令。
//! `config install` / `config remove` 沒說哪幾條通道時也列出來，一次可以勾好幾條（`remove` 的清單來自檔案，在 `config_cmd.rs`）。
//!
//! Letting people pick the tunnel they left out (`ssh`, `sftp`, `status`, `vpn`), and the account when a tunnel has several
//! and no default. The rule: ask only when "which device" is all that is missing; "what to do" missing stays an error, and
//! nothing is ever guessed. A mistyped name is an error too, never a menu. `pick::may_ask` says when asking is allowed;
//! when it isn't, nothing here runs and the output is what it was without a menu, to the letter. After picking, one line
//! on stderr is the full command, ready to be typed again. `config install` / `config remove` without tunnels list them
//! too, several to be ticked at once (the list of `remove` comes from the file and is in `config_cmd.rs`).

use super::*;
use crate::pick::{self, Cell, Row, Words};

/// 選來做什麼。/ What the pick is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum For {
    /// 連進去：離線的選不了。/ Getting in: offline ones can't be picked.
    Connect,
    /// 看看它：離線的也行。/ Looking at it: offline ones too.
    Look,
}

/// 這條通道有好幾個帳號、沒有預設，也沒說要哪個。`accounts` = 伺服器答的（編號、名稱）：選了就是定下來的帳號，不必再問一次。
/// The tunnel has several accounts, no default, and none was named. `accounts` = the server's answer (id, name): the one
/// picked is the settled account, with no second request.
#[derive(Debug)]
pub(crate) struct SeveralAccounts {
    pub(super) tunnel: String,
    pub(super) accounts: Vec<(i64, String)>,
}

impl std::fmt::Display for SeveralAccounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.accounts.iter().map(|(_, n)| n.as_str()).collect();
        f.write_str(&tr!("'{tunnel}' has several accounts; pick one with {tunnel}@<account>: {}", names.join(ts!(", ")), tunnel = self.tunnel))
    }
}

impl std::error::Error for SeveralAccounts {}

pub(super) fn online(t: &Value) -> bool {
    !matches!(s(t, "health"), "offline" | "never")
}

/// 清單的列：連得上的在前（其餘照伺服器的順序），離線的寫多久以前看到。回傳每一列是 `tunnels` 的第幾條。
/// The menu's rows: the reachable ones first (otherwise the server's order), offline ones with when they were last seen.
/// Also returns which of `tunnels` each row is.
fn rows(d: &Dashboard, what: For, now: i64) -> (Vec<usize>, Vec<Row>) {
    let mut order: Vec<(usize, &Value)> = d.tunnels.iter().enumerate().collect();
    order.sort_by_key(|(_, t)| !online(t));
    order
        .into_iter()
        .map(|(i, t)| {
            let labels = label_list(t);
            let health = s(t, "health");
            let more = match (online(t), latency_of(d, t)) {
                (true, None) => String::new(),
                (true, ms) => table::ms(ms),
                (false, _) => t["last_seen_at"].as_str().map(|at| table::ago(Some(at), now)).unwrap_or_default(),
            };
            let dot = if online(t) { "●" } else { "○" };
            let cells = vec![
                Cell { text: format!("{dot} {}", lang::value::health(health)), style: color::health(health), right: false },
                Cell { text: more, style: color::DIM, right: true },
                Cell { text: labels.join(" "), style: color::DIM, right: false },
            ];
            (i, Row { name: name_of(t).to_string(), cells, words: labels, enabled: what == For::Look || online(t), ..Row::default() })
        })
        .unzip()
}

/// 印給人照打的那一行裡，指名這條通道（與帳號）的字，`resolve` 讀得回同一條。打的字本身已經讀得回這一台與這個帳號就照打的
/// （`pi@box`、`02@pi`），什麼都不改；否則依序試打的字接上帳號、名稱、編號，用第一個讀得回來的。名稱重複（別人分享的）或有
/// `@` 而讀成別條時落到編號；連編號都是別條的名稱就說出來。要用的那一台是 [`Device`]，不是這段字：寫不出來也照樣用選的那一台
/// （[`say_line`]）。`config install` 例外，它照這段字做（見那裡）。
/// The text naming this tunnel (and account) in a line printed for the person to type again, which `resolve` reads back
/// as the same one. Typed text that already reads back as this device and account is kept as typed (`pi@box`, `02@pi`),
/// nothing changed in it; otherwise what was typed with the account added, its name, its id, the first of them that
/// reads back. The id is for a name taken twice (one shared by someone else) or with an `@` that reads as another; when
/// the id is another tunnel's name too, that is said. The device used is a [`Device`], not this text: when it can't be
/// written the picked one is still the one used ([`say_line`]). `config install` is the exception, it acts on this text
/// (see there).
fn target_text(tunnels: &[Value], t: &Value, account: Option<&str>, typed: Option<&str>) -> Result<String> {
    text_for(tunnels, t, account, typed, &|_| true)
}

/// 同 [`target_text`]，而且寫出來的字要是這一行的指令照打會收的（`takes`）：`rm` 與 `rejoin` 對打的字有自己的檢查（帶
/// `@` 的、有兩種讀法的、`rm` 還會去掉前後空白），過不了那個檢查的名稱就寫成 id。純函式。
/// As [`target_text`], and what is written has to be text the command of this line takes when typed (`takes`): `rm`
/// and `rejoin` check typed text in their own ways (an `@` in it, text that reads two ways, and `rm` drops
/// surrounding blanks), so a name that does not pass is written as the id. Pure.
pub(super) fn text_for(tunnels: &[Value], t: &Value, account: Option<&str>, typed: Option<&str>, takes: &dyn Fn(&str) -> bool) -> Result<String> {
    // `-` 開頭的會被當成選項（打的人用了 `--`），寫編號。/ One with a leading `-` would read as an option (typed after a `--`): the id then.
    let same = |text: &String| !text.starts_with('-') && takes(text) && resolve(tunnels, text).is_ok_and(|(found, acc)| found.at("id") == t.at("id") && acc.as_deref() == account);
    // 先看打的字原樣：帳號已經在裡面的，再接一次就成了 `pi@box@pi`。/ What was typed, as it is, first: with the
    // account already in it, adding it again would make `pi@box@pi`.
    if let Some(as_typed) = typed.map(str::to_string).filter(same) {
        return Ok(as_typed);
    }
    let with = |who: &str| account.map_or_else(|| who.to_string(), |a| format!("{who}@{a}"));
    let id = id_text(t);
    let found = typed.into_iter().chain([name_of(t), id.as_str()]).map(with).find(same);
    found.ok_or_else(|| anyhow!(tr!("'{}' (id {id}) can't be written on a command line without reading as another tunnel: one of your tunnels is named like this one's id. Rename one of them.", name_of(t))))
}

/// 印出來那一行裡的一個字：一台裝置（[`target_text`] 寫；第二個 = 指令列上為它打的字，沒打是 None），選出來的一條通道、
/// 而指令對打的字有自己的檢查（[`text_for`]；第二個 = 那個檢查收不收這段字），或已經是字的（打的通道、選的主機、port、
/// snippet），或寫不成一個字的（裡面是為什麼）。/ One word of the printed line: a device (written by [`target_text`];
/// the second = the text typed for it on the command line, None when none was), a picked tunnel for a command that
/// checks typed text in its own way ([`text_for`]; the second = whether that check takes a text), one that is text
/// already (a typed tunnel, a picked host, port or snippet), or one that can't be written (why not).
#[derive(Clone)]
pub(crate) enum Said<'a> {
    Device(&'a Device, Option<&'a str>),
    Taken(&'a Device, &'a dyn Fn(&str) -> bool),
    Word(String),
    Unwritable(String),
}

/// 選完之後印完整的指令（[`say`]）：`typed` = 要換掉的那個打的字，`words` = 換上去的。裡面的裝置寫不出來就在這裡說為什麼，
/// 整行不印，照樣用選的那一台。
/// After a pick, print the full command ([`say`]): `typed` = the typed word to replace, `words` = what goes in its place.
/// When a device among them can't be written that is said here instead of the line, and the picked one is still the one
/// used.
pub(crate) fn say_line(tunnels: &[Value], path: &[&str], typed: Option<&str>, words: &[Said]) {
    match line(tunnels, path, typed, words).shown {
        Ok(text) => print_line(&text),
        Err(e) => ui::say(ui::Mark::Warn, &e),
    }
}

/// 選完之後的那一整行：印出來的樣子，與它的每個字（重新解析用，[`Line::parse`]）。
/// The whole line after a pick: as it is printed, and its words (for parsing it again, [`Line::parse`]).
pub(crate) struct Line {
    /// 寫不出來（裝置的名稱寫不成一個參數）就是為什麼。/ When it can't be written (a device's name that makes no argument), why.
    pub(crate) shown: std::result::Result<String, String>,
    raw: Vec<String>,
}

impl Line {
    /// 把這一行當成打的，重新解析：印出來的指令與這次執行的參數就是同一份。裝置那個字只佔位置（選的那一台另外帶著，見
    /// [`Device`]）。
    /// Parse the line as if it had been typed, so the command printed and the arguments of this run are one thing. The
    /// device's word only holds its place (the picked device is carried by itself, see [`Device`]).
    pub(crate) fn parse(&self) -> Result<crate::cli_def::Cmd> {
        crate::cli_def::again(&self.raw)
    }
}

/// 組出那一行（[`say_line`] 的參數）。/ Put the line together (arguments as for [`say_line`]).
pub(crate) fn line(tunnels: &[Value], path: &[&str], typed: Option<&str>, words: &[Said]) -> Line {
    line_in(&crate::launch::typed(), tunnels, path, typed, words)
}

/// 同 [`line`]，打的那一行是 `args`（純函式）。/ As [`line`], with `args` as what was typed (pure).
pub(super) fn line_in(args: &[String], tunnels: &[Value], path: &[&str], typed: Option<&str>, words: &[Said]) -> Line {
    let mut why = None;
    let mut spelled: Vec<(String, String)> = Vec::with_capacity(words.len());
    for word in words {
        let text = match word {
            Said::Word(w) => {
                spelled.push((w.clone(), w.clone()));
                continue;
            }
            Said::Device(device, as_typed) => target_text(tunnels, &device.tunnel, device.account.as_deref(), *as_typed).map_err(|e| e.to_string()),
            Said::Taken(device, takes) => text_for(tunnels, &device.tunnel, device.account.as_deref(), None, *takes).map_err(|e| e.to_string()),
            Said::Unwritable(reason) => Err(reason.clone()),
        };
        spelled.push(("device".to_string(), text.unwrap_or_else(|e| {
            why.get_or_insert(e);
            String::new()
        })));
    }
    let words = put_together(args, &spellings(path), typed, &spelled);
    Line { shown: why.map_or_else(|| Ok(shown(&words)), Err), raw: words.into_iter().map(|(raw, _)| raw).collect() }
}

/// 之後的訊息（「開始：telepy vpn …」）裡怎麼寫這一台：[`target_text`]，寫不出來就寫名稱（為什麼寫不出來，選完時說過了）。
/// How later messages ("Start it: telepy vpn …") write this device: [`target_text`], else its name (why it can't be
/// written was said after the pick).
pub(super) fn written(tunnels: &[Value], device: &Device, typed: Option<&str>) -> String {
    target_text(tunnels, &device.tunnel, device.account.as_deref(), typed).unwrap_or_else(|_| name_of(&device.tunnel).to_string())
}

/// 同 [`written`]，給對打的字有自己檢查的指令（[`Said::Taken`]）選出來的那一條。訊息裡的指令沒有替 shell 加引號，所以
/// 這裡還要是不必加引號的一個字：有空白的名稱照著訊息打會讀成別的，寫成 id。
/// As [`written`], for the tunnel picked for a command that checks typed text in its own way ([`Said::Taken`]). A
/// command inside a message is not quoted for the shell, so here the text also has to be a word that needs no
/// quotes: a name with blanks, typed as the message shows it, would read as something else, so the id is written.
pub(super) fn written_taken(tunnels: &[Value], device: &Device, takes: &dyn Fn(&str) -> bool) -> String {
    let plain = |text: &str| takes(text) && shell_word(text) == text;
    text_for(tunnels, &device.tunnel, device.account.as_deref(), None, &plain).unwrap_or_else(|_| name_of(&device.tunnel).to_string())
}

/// 從這條通道的幾個帳號裡選一個。/ Pick one of this tunnel's accounts.
pub(crate) fn account_of(tunnel: &str, accounts: Vec<String>) -> Result<String> {
    let at = account_at(tunnel, accounts.iter().map(String::as_str))?;
    accounts.get(at).cloned().ok_or_else(|| pick::Cancelled.into())
}

/// 從伺服器答的那幾個帳號裡選一個：定下來的帳號（編號、名稱）。/ Pick one of the accounts the server gave: the settled
/// account (id, name).
fn pick_account(SeveralAccounts { tunnel, accounts }: &SeveralAccounts) -> Result<(i64, String)> {
    let at = account_at(tunnel, accounts.iter().map(|(_, n)| n.as_str()))?;
    accounts.get(at).cloned().ok_or_else(|| pick::Cancelled.into())
}

/// 帳號的選單：選了第幾個。/ The account menu: which of them was picked.
fn account_at<'a>(tunnel: &str, names: impl Iterator<Item = &'a str>) -> Result<usize> {
    let words = Words { title: tr!("Choose an account on {tunnel}"), hint: ts!("type a name"), enter: ts!("choose"), noun: noun::ACCOUNT, none_enabled: "" };
    pick::pick(words, names.map(|a| Row { name: a.to_string(), enabled: true, ..Row::default() }).collect())
}

/// 選裝置的選單上寫什麼：標題，與 Enter 會做什麼。/ What the device menu says: its title, and what Enter does.
fn asks(path: &[&str], what: For) -> (&'static str, &'static str) {
    match path {
        ["ssh"] => (ts!("Choose a device for ssh"), ts!("connect")),
        ["sftp"] => (ts!("Choose a device for sftp"), ts!("connect")),
        ["vpn"] => (ts!("Choose a device for the VPN"), ts!("connect")),
        ["keys", "check"] => (ts!("Choose a device to check your key on"), ts!("check")),
        ["lan", "ls"] => (ts!("Choose a device to see the hosts behind it"), ts!("show")),
        ["lan", "map"] => (ts!("Choose a device to map its networks"), ts!("show")),
        ["lan", "scan"] => (ts!("Choose a device to scan from"), ts!("scan")),
        ["lan", "schedule"] => (ts!("Choose a device for the scheduled scan"), ts!("choose")),
        ["lan", _] => (ts!("Choose a device, then a host behind it"), ts!("choose")),
        ["run"] => (ts!("Choose a device to run it on"), ts!("choose")),
        ["forward"] => (ts!("Choose a device to forward through"), ts!("choose")),
        _ if what == For::Connect => (ts!("Choose a device"), ts!("connect")),
        _ => (ts!("Choose a device"), ts!("show")),
    }
}

/// 選一條通道；`accounts` 為真時連帳號一起定下來（預設的那個，沒有預設就再選）。`path` = 是哪個子指令在問
/// （`["lan", "ls"]`）。回傳選的那一台，並印出完整的指令。帳號清單只讀這一次：回傳的 [`Device`] 帶著伺服器的答案。
/// Pick a tunnel; with `accounts` the account is settled too (the default one, else picked). `path` = the subcommand that
/// asks (`["lan", "ls"]`). Returns the device picked, and prints the full command. The account list is read this once:
/// the [`Device`] returned carries the server's answer.
pub(crate) fn device(api: &Api, d: &Dashboard, path: &[&str], what: For, accounts: bool) -> Result<Device> {
    let device = device_unsaid(api, d, path, what, accounts)?;
    say_line(&d.tunnels, path, None, &[Said::Device(&device, None)]);
    Ok(device)
}

/// 同 [`device`]，但不印指令：後面還要選別的（主機、snippet），由呼叫的人在都定了之後印一次（[`say_line`]）。
/// Like [`device`], without printing the command: something else is picked next (a host, a snippet), and the caller
/// prints it once when all is settled ([`say_line`]).
pub(crate) fn device_unsaid(api: &Api, d: &Dashboard, path: &[&str], what: For, accounts: bool) -> Result<Device> {
    if d.tunnels.is_empty() {
        bail!(ts!("There are no tunnels you can use.\n  `telepy join` adds this computer as a device; `telepy join --print` prints the command that adds another one."));
    }
    if what == For::Connect && !d.tunnels.iter().any(online) {
        bail!(ts!("None of your devices is online right now. `telepy ls` shows when each was last seen."));
    }
    let (title, enter) = asks(path, what);
    let (order, rows) = rows(d, what, now());
    let at = pick::pick(Words { title: title.to_string(), hint: ts!("type a name or a label"), enter, noun: noun::DEVICE, none_enabled: ts!("Only offline devices match") }, rows)?;
    let device = Device::of(order.get(at).and_then(|i| d.tunnels.get(*i)).ok_or(pick::Cancelled)?);
    if accounts { its_account(api, device) } else { Ok(device) }
}

/// 選單選的那一條，帳號也定下來（預設的那個，沒有預設就再選）；印出來的指令連預設的帳號也寫上。
/// The account of the tunnel picked in the menu, settled too (the default one, else picked); the printed command names
/// even the default account.
pub(super) fn its_account(api: &Api, device: Device) -> Result<Device> {
    match account(api, &device.tunnel, None) {
        Ok(known) => Ok(device.with(known)),
        Err(e) => match e.downcast_ref::<SeveralAccounts>() {
            Some(several) => Ok(device.with(pick_account(several)?)),
            None => Err(e),
        },
    }
}

/// 選一條要動它本身的通道（`rm` 刪掉它、`rejoin` 在裝置上重設它），不是要連進去：離線的照樣可以選，也不排到後面。
/// `refuse` 說這一條為什麼不行（不是你的）：那幾列是暗的、寫著原因、選不到。一條都不行就是 `none` 那句話（錯誤），不出
/// 選單。不印指令：呼叫的人印（後面可能還要選別的）。`back` = 按 Esc 是回上一張選單（[`pick::Back`]），不是取消。
/// Pick a tunnel to act on itself (`rm` deletes it, `rejoin` sets it up again on its device), not to get into: an
/// offline one can be picked all the same, and is not sorted last. `refuse` says why one won't do (not yours): those
/// rows are dimmed with the reason and can't be picked. When none will do, that is the sentence `none` (an error) and no
/// menu. The command is not printed: the caller does that (something else may be picked next). `back` = Esc leads back
/// to the menu before ([`pick::Back`]) and is no cancel.
/// `known` = 看得到的每一條，`d` 只列其中幾條的時候也是：打的是沒列出來的那一條的名稱，才不會拿到名稱更長的另一條。
/// `known` = every tunnel in sight, also where `d` lists only some of them: with the name of one that isn't listed typed, none whose name is merely longer is taken.
pub(crate) fn tunnel_itself(d: &Dashboard, known: &[Value], title: &str, enter: &'static str, none: &str, refuse: impl Fn(&Value) -> Option<String>) -> Result<Device> {
    if d.tunnels.is_empty() {
        bail!(ts!("There are no tunnels you can use.\n  `telepy join` adds this computer as a device; `telepy join --print` prints the command that adds another one."));
    }
    let words = Words { title: title.to_string(), hint: ts!("type a name or a label"), enter, noun: noun::TUNNEL, none_enabled: ts!("None of the tunnels that match can be picked") };
    let menu = tunnel_menu(&d.tunnels, known, words, refuse);
    if !menu.can_pick() {
        bail!("{none}");
    }
    let at = pick::pick_from(menu)?;
    Ok(Device::of(d.tunnels.get(at).ok_or(pick::Cancelled)?))
}

/// 上面那張選單，列出 `listed`。打的字先看是不是哪一條的名稱（一個站上不會有兩條只差大小寫的），`known` 裡沒列出來的也認得。這裡沒有寫編號，數字是名稱的一部分，不照指令那樣也當編號讀。
/// The menu of the above, of the tunnels `listed`. What is typed is first a tunnel's name (no two on a site differ in case only), and those of `known` that aren't listed are known as well. No ids are shown here: a number is part of a name and isn't read as an id too, as a command does.
fn tunnel_menu(listed: &[Value], known: &[Value], words: Words, refuse: impl Fn(&Value) -> Option<String>) -> pick::List {
    let rows: Vec<Row> = listed
        .iter()
        .map(|t| {
            let health = s(t, "health");
            let dot = if online(t) { "●" } else { "○" };
            let why = refuse(t);
            let cells = vec![Cell { text: format!("{dot} {}", lang::value::health(health)), style: color::health(health), right: false }, Cell { text: why.clone().unwrap_or_else(|| label_list(t).join(" ")), style: color::DIM, right: false }];
            Row { name: name_of(t).to_string(), cells, words: label_list(t), enabled: why.is_none(), ..Row::default() }
        })
        .collect();
    let names: Vec<(String, Option<usize>)> = known.iter().map(|t| (name_of(t).to_string(), listed.iter().position(|one| one.at("id") == t.at("id")))).collect();
    pick::List::new(words, rows).read_as(move |typed| target::called(&names, |(name, _)| name, typed).map_or(pick::Read::Unknown, |(_, place)| pick::Read::at(*place)))
}

/// `telepy rejoin` 沒說怎麼做：三種做法選一種。`--print` 排第一（沒有後果，Enter 直接選到的就是它）；`refused` =
/// 每一種現在為什麼不行（通道離線、已經打了跟它不能並用的旗標）：那一列是暗的、寫著原因。`back` 為真時 Esc 回到
/// 上一張選單（[`pick::Back`]）。回選的那個旗標。
/// `telepy rejoin` without a way: one of the three is picked. `--print` comes first (it has no consequence, and it is
/// what Enter lands on); `refused` = why each won't do right now (the tunnel is offline, a flag was typed that it
/// can't go with): that row is dimmed with the reason. With `back`, Esc leads back to the menu before
/// ([`pick::Back`]). Returns the flag picked. What each does is said in few words, so that none is cut short in a
/// narrow window (the menu doesn't wrap): what `--now` risks is said in full by its warning, before it is confirmed.
pub(crate) fn way_to_rejoin(tunnel: &str, refused: [Option<String>; 3], back: bool) -> Result<&'static str> {
    let ways: [(&'static str, &'static str); 3] = [
        ("--print", ts!("print the command; you run it on the device")),
        ("--now", ts!("Telepy runs it there now; the tunnel restarts")),
        ("--here", ts!("run it here: this computer is the device")),
    ];
    let rows: Vec<Row> = ways
        .iter()
        .zip(refused)
        .map(|((flag, does), why)| Row { name: flag.to_string(), cells: vec![Cell { text: why.clone().unwrap_or_else(|| does.to_string()), style: color::DIM, right: false }], words: vec![does.to_string()], enabled: why.is_none(), ..Row::default() })
        .collect();
    let words = Words { title: tr!("How to set {tunnel} up again"), hint: ts!("type to filter"), enter: ts!("choose"), noun: noun::WAY, none_enabled: "" };
    let list = pick::List::new(words, rows);
    let at = pick::pick_from(if back { list.esc(ts!("back")) } else { list })?;
    ways.get(at).map(|(flag, _)| *flag).ok_or_else(|| pick::Cancelled.into())
}

/// 從一份不是通道的清單（session、錄影）選一個；回傳選了第幾列。`columns` = 每一欄上面寫什麼（第一個是名稱那一欄）。
/// Pick one from a list that isn't tunnels (sessions, recordings); returns the row's place. `columns` = what is written
/// above each column (the first is the name's).
pub(crate) fn one_of(title: &str, enter: &'static str, noun: Noun, columns: &[&'static str], rows: Vec<Row>) -> Result<usize> {
    let words = Words { title: title.to_string(), hint: ts!("type to filter"), enter, noun, none_enabled: "" };
    pick::pick_from(pick::List::new(words, rows).columns(columns))
}

/// `config install` 的列：還沒裝的在前、可以勾；`have` 裡已經在檔裡的排最後、勾不了；`partly` 裡只裝了幾個帳號的照樣
/// 可以勾（勾了就是全部帳號）。回傳每一列是 `tunnels` 的第幾條。
/// The rows of `config install`: the ones not installed yet first, to be ticked; those in `have`, already in the file, last
/// and not to be ticked; those in `partly`, in it for some accounts only, to be ticked like any other (which means all
/// their accounts). Also returns which of `tunnels` each row is.
fn install_rows(d: &Dashboard, have: &[i64], partly: &[i64]) -> (Vec<usize>, Vec<Row>) {
    let within = |t: &Value, ids: &[i64]| t.at("id").as_i64().is_some_and(|id| ids.contains(&id));
    let there = |t: &Value| within(t, have);
    let mut order: Vec<(usize, &Value)> = d.tunnels.iter().enumerate().collect();
    order.sort_by_key(|(_, t)| there(t));
    order
        .into_iter()
        .map(|(i, t)| {
            let labels = label_list(t);
            let health = s(t, "health");
            let state = if there(t) {
                Cell { text: ts!("installed").to_string(), style: color::DIM, right: false }
            } else if within(t, partly) {
                Cell { text: ts!("some accounts").to_string(), style: color::DIM, right: false }
            } else {
                Cell { text: format!("{} {}", if online(t) { "●" } else { "○" }, lang::value::health(health)), style: color::health(health), right: false }
            };
            let cells = vec![state, Cell { text: labels.join(" "), style: color::DIM, right: false }];
            (i, Row { name: name_of(t).to_string(), cells, words: labels, enabled: !there(t), ..Row::default() })
        })
        .unzip()
}

/// `config install` 沒說哪幾條：列出你能用的通道讓人勾（`have` = 已經在檔裡的，`partly` = 只裝了幾個帳號的）。回傳指令
/// 列上的寫法，並印出完整的指令。
/// `config install` without tunnels: the ones you can use, to be ticked (`have` = those already in the file, `partly` =
/// those in it for some accounts only). Returns them as written on a command line, and prints the full command.
pub(crate) fn tunnels_to_install(d: &Dashboard, have: &[i64], partly: &[i64]) -> Result<Vec<String>> {
    if d.tunnels.is_empty() {
        bail!(ts!("There are no tunnels you can use.\n  `telepy join` adds this computer as a device; `telepy join --print` prints the command that adds another one."));
    }
    let (order, rows) = install_rows(d, have, partly);
    let words = Words { title: ts!("Choose tunnels for your ssh config").to_string(), hint: ts!("type a name or a label"), enter: ts!("install"), noun: noun::TUNNEL, none_enabled: ts!("Only installed tunnels match") };
    let picked = pick::pick_several(words, rows)?;
    let those = picked.iter().filter_map(|at| order.get(*at).and_then(|i| d.tunnels.get(*i)));
    let written = those.map(|t| target_text(&d.tunnels, t, None, None)).collect::<Result<Vec<String>>>()?;
    say(&["config", "install"], None, &written);
    Ok(written)
}

/// 把帳號定下來（帳號清單讀一次，答案記在 [`Device`] 裡）；通道有好幾個帳號、沒有預設、也沒說要哪個時，能問就問。
/// 已經定下來的（選單選的）原樣回傳。`typed` = 指令列上打的通道（印出完整指令時換掉它）。
/// Settle the account (the account list read once, the answer kept in the [`Device`]); when the tunnel has several, no
/// default and none was named, ask if that is possible. One already settled (picked in a menu) comes back as it is.
/// `typed` = the tunnel as typed on the command line (replaced in the printed command).
pub(super) fn settle_or_ask(api: &Api, word: &str, tunnels: &[Value], device: Device, typed: Option<&str>) -> Result<Device> {
    if device.known.is_some() {
        return Ok(device);
    }
    // 先試再問：帳號定得下來的（平常都是）不必為了問而多問伺服器一次；問了，選的就是伺服器那次答的其中一個。
    // Try first, ask after: an account that settles by itself (the usual case) costs no extra request just to find out;
    // when asked, the one picked is one of that same answer's.
    let e = match account(api, &device.tunnel, device.account.as_deref()) {
        Ok(known) => return Ok(Device { known: Some(known), ..device }),
        Err(e) => e,
    };
    match e.downcast_ref::<SeveralAccounts>() {
        Some(several) if pick::may_ask(false) => ask_account(word, tunnels, device, several, typed),
        _ => Err(e),
    }
}

/// 從那幾個帳號裡選一個接上去，並印出完整的指令。/ Pick one of those accounts for it, and print the full command.
fn ask_account(word: &str, tunnels: &[Value], device: Device, several: &SeveralAccounts, typed: Option<&str>) -> Result<Device> {
    let device = device.with(pick_account(several)?);
    say_line(tunnels, &[word], typed, &[Said::Device(&device, typed)]);
    Ok(device)
}

/// 沒說帳號、通道又有好幾個而且沒有預設時，選一個接上去；其他都照原樣（帳號沒說就交給之後的那一步，例如裝置代理的預設）。
/// 帳號定得下來就記著伺服器的答案（[`Device::known`]），但仍然算沒說。
/// When no account was said and the tunnel has several without a default, pick one and add it; anything else stays as it
/// is (an account not said is left to the next step, the device proxy's default for one). An account that settles is
/// kept as the server answered it ([`Device::known`]), and still counts as not said.
pub(super) fn with_account(api: &Api, word: &str, tunnels: &[Value], device: Device, typed: Option<&str>) -> Result<Device> {
    if device.account.is_some() {
        return Ok(device);
    }
    match account(api, &device.tunnel, None) {
        Ok(known) => Ok(Device { known: Some(known), ..device }),
        Err(e) => match e.downcast_ref::<SeveralAccounts>() {
            Some(several) => ask_account(word, tunnels, device, several, typed),
            // 別的錯誤留給後面說。/ Any other error is reported further on.
            None => Ok(device),
        },
    }
}

/// 同 [`with_account`]，但不印指令（後面還要選別的，由呼叫的人印一次），而且只在能問的時候問。帳號定得下來就記著伺服器的
/// 答案（[`Device::known`]），寫設定時不必再讀一次；沒說的照樣沒說，印出來的指令也就照打的。
/// Like [`with_account`], without printing the command (something else is picked next and the caller prints once), and
/// asking only where that is possible. An account that settles is kept as the server answered it ([`Device::known`]), so
/// the config needs no second read; one not said stays not said, so the printed command keeps what was typed.
pub(super) fn with_account_unsaid(api: &Api, device: Device) -> Result<Device> {
    if !pick::may_ask(false) || device.account.is_some() {
        return Ok(device);
    }
    match account(api, &device.tunnel, None) {
        Ok(known) => Ok(Device { known: Some(known), ..device }),
        Err(e) => match e.downcast_ref::<SeveralAccounts>() {
            Some(several) => Ok(device.with(pick_account(several)?)),
            // 別的錯誤留給後面說。/ Any other error is reported further on.
            None => Ok(device),
        },
    }
}

/// 印出可以照打的完整指令：打的那一行，加上選的東西。`path` = 子指令（`["config", "remove"]`）。
/// Print the full command, ready to be typed again: the line that was typed with what was picked in it. `path` = the
/// subcommand (`["config", "remove"]`).
pub(crate) fn say(path: &[&str], typed: Option<&str>, picked: &[String]) {
    // 從指令清單選進來的（單獨打 `telepy`）：打的就是選出來的那一行。/ Come here through the command list (`telepy` alone): what was typed is the line picked there.
    print_line(&reusable(&crate::launch::typed(), &spellings(path), typed, picked));
}

/// 不折行：要能整條複製。/ Never wrapped: it has to copy whole.
pub(crate) fn print_line(text: &str) {
    eoutln!("{} {}", color::err(color::DIM, "→"), color::err(color::CODE, text));
}

/// 訊息裡給人之後照打的指令怎麼開頭：`telepy`，再加上少了就會到別台伺服器、或用別的登入去做的選項。寫在指令上的 `--server` 一律
/// 照寫：現在存著的登入就是那一台的，照打的時候可能已經登入到別台了。
/// How a command for the person to type later begins in a message: `telepy`, and the options without which that command would
/// go to another server or act by another sign-in. A `--server` that was typed is always written: the stored sign-in is that
/// server's now, but by the time the command is typed one may be signed in to another.
pub(crate) fn telepy() -> String {
    let Some(here) = api::here() else { return "telepy".to_string() };
    beginning(&crate::launch::typed(), here, creds::load_profile().map(|p| p.server).as_deref())
}

/// `typed` = 這次打的字，`here` = 這次連的伺服器，`stored` = `telepy login` 存的登入是哪一台的（沒登入就不必說：照打會說還沒登入，
/// 不會做到別台去）。token 的值不印。純函式。
/// `typed` = the words of this run, `here` = the server it talks to, `stored` = the server of the sign-in `telepy login`
/// stored (with none there is nothing to say: the command then answers that nobody is signed in, and reaches no other
/// server). The token itself is not printed. Pure.
fn beginning(typed: &[String], here: &str, stored: Option<&str>) -> String {
    let line = crate::cli_def::on_the_line(typed);
    let server = (line.server || stored.is_some_and(|stored| stored != here)).then(|| format!(" --server {}", shell_word(here)));
    let token = match (line.token, line.token_file) {
        (true, _) => " --token …".to_string(),
        (false, Some(path)) => format!(" --token-file {}", shell_word(&path)),
        (false, None) => String::new(),
    };
    format!("telepy{}{token}", server.unwrap_or_default())
}

/// 讀懂打的那一行要知道的，都直接問 clap。/ What it takes to read the typed line, all asked of clap itself.
struct Spellings {
    /// 子指令每一層可以怎麼打（名稱與別名：`remove`、`rm`）。/ How each level of the subcommand may be spelled (its name and aliases: `remove`, `rm`).
    levels: Vec<Vec<String>>,
    /// 它（與全域）會吃掉下一個字的選項。/ The options of it (and the global ones) that take the next word.
    valued: Vec<String>,
    /// `--` 後面是給裝置的指令（`ssh`、`exec`），不是這個子指令自己的參數。/ What follows `--` is a command for the device (`ssh`, `exec`), not this subcommand's own arguments.
    command_after: bool,
    /// 值不能印出來的選項：全域的 `--token`，與 `login` 的 `--with-token`（連同它的別名）。/ The options whose value
    /// must not be printed: the global `--token`, and `login`'s `--with-token` (with its aliases).
    secret: Vec<String>,
}

fn spellings(path: &[&str]) -> Spellings {
    // 一個選項的每種長寫法，藏起來的別名也算（`--api-token`）：照樣會吃掉下一個字。/ Every long spelling of an option,
    // hidden aliases included (`--api-token`): they take the next word all the same.
    fn longs(a: &clap::Arg) -> Vec<String> {
        a.get_long().into_iter().chain(a.get_all_aliases().unwrap_or_default()).map(|l| format!("--{l}")).collect()
    }
    let root = Cli::command();
    let of = |c: &clap::Command| -> Vec<String> {
        c.get_arguments()
            .filter(|a| !a.is_positional() && a.get_action().takes_values())
            .flat_map(|a| longs(a).into_iter().chain(a.get_short().map(|s| format!("-{s}"))))
            .collect()
    };
    let (mut levels, mut valued) = (Vec::new(), of(&root));
    let mut at = &root;
    for word in path {
        let Some(sub) = at.find_subcommand(word) else { break };
        levels.push(std::iter::once(sub.get_name()).chain(sub.get_all_aliases()).map(str::to_string).collect());
        valued.extend(of(sub));
        at = sub;
    }
    let command_after = at.get_positionals().any(clap::Arg::is_last_set);
    let secret = std::iter::once("--token".to_string()).chain(at.get_arguments().filter(|a| a.get_id() == "with_token").flat_map(longs)).collect();
    Spellings { levels, valued, command_after, secret }
}

/// 打的那一行加上選的東西（純函式）：換掉本來打的那個 `typed`，沒打就接在子指令後面。
/// 不印可能是秘密的東西：`--token`（與 `login --with-token`）的值，與 `--` 後面給裝置的指令（shell 已經把 `"$TOKEN"` 展開了）。
/// The line that was typed with what was picked in it (pure): in place of `typed`, or right after the subcommand when
/// none was typed. What may be a secret is not printed: the value of `--token` (and of `login --with-token`), and the device's command after `--` (the
/// shell has already expanded a `"$TOKEN"` in it).
fn reusable(args: &[String], how: &Spellings, typed: Option<&str>, picked: &[String]) -> String {
    let picked: Vec<(String, String)> = picked.iter().map(|w| (w.clone(), w.clone())).collect();
    shown(&put_together(args, how, typed, &picked))
}

/// 印出來的樣子。/ As it is printed.
fn shown(words: &[(String, String)]) -> String {
    let words: Vec<&str> = words.iter().map(|(_, shown)| shown.as_str()).filter(|w| !w.is_empty()).collect();
    format!("telepy {}", words.join(" "))
}

/// 打的那一行換上選的字：每個字的 (原文, 印出來的樣子)；不印的（給裝置的指令、token）印出來的樣子是 `…` 或空的。
/// The typed line with the picked words in it: each word as (itself, as printed); what isn't printed (a command for the
/// device, a token) prints as `…` or as nothing.
fn put_together(args: &[String], how: &Spellings, typed: Option<&str>, picked: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // 子指令（走到第幾層的那個字）在 `out` 的第幾個、`typed` 在第幾個。/ Where in `out` the subcommand is (the word of the level reached), and `typed`.
    let (mut command, mut named) = (None, None);
    // 不是給裝置的指令時，`--` 在第幾個：後面的字都是參數，不是選項。/ Where the `--` is when no command for the device follows it: the words after it are arguments, none is an option.
    let mut plain_after = None;
    let mut level: usize = 0;
    let mut value_of: Option<&str> = None;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if let Some(flag) = value_of.take() {
            // `-`（從標準輸入讀）不是祕密，而且少了它那一行照打就跑不起來。/ `-` (read it from standard input) is no secret, and without it the line would not run when typed.
            out.push((a.clone(), if a != "-" && how.secret.iter().any(|s| s == flag) { "…".to_string() } else { shell_word(a) }));
        } else if plain_after.is_some() {
            if named.is_none() && typed == Some(a.as_str()) {
                named = Some(out.len());
            }
            out.push((a.clone(), shell_word(a)));
        } else if a == "--" && !how.command_after {
            plain_after = Some(out.len());
            out.push(("--".to_string(), "--".to_string()));
        } else if a == "--" {
            out.push(("--".to_string(), "-- …".to_string()));
            out.extend(args.by_ref().map(|rest| (rest.clone(), String::new())));
        } else if let Some(flag) = how.secret.iter().find(|s| a.strip_prefix(s.as_str()).is_some_and(|rest| rest.starts_with('=') && rest != "=-")) {
            out.push((a.clone(), format!("{flag}=…")));
        } else {
            if how.valued.contains(a) {
                value_of = Some(a);
            } else if how.levels.get(level).is_some_and(|names| names.contains(a)) {
                command = Some(out.len());
                level = level.saturating_add(1);
            } else if named.is_none() && typed == Some(a.as_str()) {
                named = Some(out.len());
            }
            out.push((a.clone(), shell_word(a)));
        }
    }
    let place = command.map_or(0, |c| c.saturating_add(1)).min(out.len());
    let words = picked.iter().map(|(raw, text)| (raw.clone(), shell_word(text)));
    match (named, plain_after) {
        // 打的那個在 `--` 後面（`telepy forward -- nas`）：選的字接在它的位置，參數的順序才不變；裡面的選項（連同它的值）移到
        // `--` 前面，在後面就不是選項了。打的字照用而且以 `-` 開頭的（`run -- -disk`）不是選項，留在後面。`--` 照打的留著：
        // 它前面的選項可能可以帶值也可以不帶（`proxy --browser -- nas`）。
        // The typed one stands behind the `--` (`telepy forward -- nas`): the picked words take its place, which keeps the
        // arguments in order, and the options among them (with their values) go before the `--`, behind which they would
        // be none. A typed word that is kept and begins with `-` (`run -- -disk`) is no option and stays behind it. The `--`
        // is kept as typed: the option before it may be one that takes a value or none (`proxy --browser -- nas`).
        (Some(n), Some(dashes)) if dashes < n => {
            let mut value = false;
            let (options, rest): (Vec<_>, Vec<_>) = words.partition(|(raw, _)| {
                let option = value || raw.starts_with('-') && typed != Some(raw.as_str());
                value = option && !value && how.valued.contains(raw);
                option
            });
            drop(out.splice(n..n.saturating_add(1).min(out.len()), rest));
            drop(out.splice(dashes..dashes, options));
        }
        (Some(n), _) => drop(out.splice(n..n.saturating_add(1).min(out.len()), words)),
        (None, _) => drop(out.splice(place..place, words)),
    }
    // 後面沒有字了的 `--` 沒有用處。/ A `--` with nothing left after it serves nothing.
    if plain_after.is_some() && out.last().is_some_and(|(raw, _)| raw == "--") {
        out.pop();
    }
    out
}

/// 一個字怎麼打進 shell：沒有特別的字就照原樣。/ How a word is typed into a shell: as it is when nothing in it is special.
pub(crate) fn shell_word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "@%+=:,./_-".contains(c) || (cfg!(windows) && c == '\\')) {
        return w.to_string();
    }
    if cfg!(windows) {
        return format!("\"{}\"", w.replace('"', "\\\""));
    }
    format!("'{}'", w.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel(id: i64, name: &str, health: &str) -> Value {
        json!({ "id": id, "host_friendly_name": name, "health": health, "reverse_port": id, "labels": ["env=prod"], "last_seen_at": "2026-12-20T00:00:00Z" })
    }

    #[test]
    fn a_picked_row_names_its_own_tunnel() {
        let tunnels = [tunnel(1, "box", "online"), tunnel(2, "box", "online"), tunnel(3, "me@home", "online"), tunnel(4, "nas", "online"), tunnel(5, "nas@pi", "online")];
        // (第幾條, 帳號, 本來打的字, 寫成) / (which tunnel, account, what was typed, written as)
        for (i, account, typed, want) in [
            (0, Some("pi"), None, "box@pi"),
            (0, None, None, "box"),
            (1, Some("pi"), None, "2@pi"),
            (1, None, None, "2"),
            (2, None, None, "me@home"),
            (2, Some("pi"), None, "3@pi"),
            (3, Some("pi"), None, "4@pi"),
            (3, Some("root"), None, "nas@root"),
            (4, None, None, "nas@pi"),
            // 打的字讀得回來就照打的；讀不回來（沒打名稱、名稱裡有 `@`）才換。/ What was typed stays when it reads back; else the name, else the id.
            (3, Some("root"), Some("4"), "4@root"),
            (3, Some("root"), Some("04"), "04@root"),
            (3, Some("root"), Some(""), "nas@root"),
            (2, Some("pi"), Some("me@home"), "3@pi"),
            // 打的字已經帶著這個帳號、也讀得回這一台：一字不改（不會成了 `pi@box@pi`）。/ Typed text with this account in it
            // that reads back as this device: kept to the letter (never `pi@box@pi`).
            (0, Some("pi"), Some("pi@box"), "pi@box"),
            (3, Some("root"), Some("root@nas"), "root@nas"),
        ] {
            let text = target_text(&tunnels, &tunnels[i], account, typed).unwrap();
            assert_eq!(text, want);
            let (found, acc) = resolve(&tunnels, &text).unwrap();
            assert_eq!((found["id"].clone(), acc.as_deref()), (tunnels[i]["id"].clone(), account), "{want}");
        }
        // `-` 開頭的名稱會被當成選項，打的人就算寫在 `--` 後面，印出來的也是編號。
        // A name with a leading `-` would read as an option: the id is printed, even when it was typed after a `--`.
        let dash = [tunnel(7, "-nas", "online")];
        assert_eq!(target_text(&dash, &dash[0], Some("pi"), Some("-nas")).unwrap(), "7@pi");
        // 名稱跟別條重複、編號又是另一條的名稱：沒有一種寫法只指它，就說出來，不連到別台。
        // A name shared with another tunnel and an id that is a third one's name: no spelling names only it, so that is said.
        let clash = [tunnel(1, "box", "online"), tunnel(2, "box", "online"), tunnel(3, "2", "online")];
        let said = target_text(&clash, &clash[1], Some("pi"), None).unwrap_err().to_string();
        assert!(said.contains("'box' (id 2)") && said.contains("Rename"), "{said}");
        assert_eq!(target_text(&clash, &clash[1], Some("pi"), Some("02")).unwrap(), "02@pi", "what was typed did name it");
        assert_eq!(target_text(&clash, &clash[1], Some("pi"), Some("02@pi")).unwrap(), "02@pi", "what was typed, account and all, did name it");
        assert_eq!(target_text(&clash, &clash[2], None, None).unwrap(), "2", "the tunnel that is named 2");
    }

    /// `share` 的選單只列歸我管的：別條通道的名稱整個打出來，不拿名稱更長的那一條，大小寫不同也一樣。選單上沒有寫編號，數字就是名稱的一部分。
    /// The menu of `share` lists only the tunnels that are mine to manage: with another one's whole name typed, whatever its case, it takes none whose name is merely longer. It shows no ids, so a number is part of a name.
    #[test]
    fn no_tunnel_is_taken_for_another() {
        let all = [tunnel(1, "attic", "online"), tunnel(2, "attic-2", "online"), tunnel(3, "Nas", "offline"), tunnel(4, "nas-old", "offline"), tunnel(6, "web2", "online"), tunnel(8, "web", "online"), tunnel(10, "12", "online"), tunnel(12, "lab", "online"), tunnel(14, "lab-2", "online"), tunnel(9, "4", "online"), tunnel(16, "box42", "online")];
        let mine = |t: &Value| t["id"].as_i64().unwrap() % 2 == 0;
        let refuse = |t: &Value| (name_of(t) == "lab").then(|| "not this one".to_string());
        let listed: Vec<Value> = all.iter().filter(|t| mine(t)).cloned().collect();
        let took = |typed: &str| {
            let words = Words { title: String::new(), hint: "", enter: "", noun: noun::TUNNEL, none_enabled: "" };
            pick::taken(tunnel_menu(&listed, &all, words, refuse), typed).map(|at| name_of(&listed[at]).to_string())
        };
        let names: Vec<&str> = all.iter().map(name_of).collect();
        for typed in pick::every_text(&names) {
            let text = typed.trim().to_lowercase();
            let called = all.iter().find(|t| name_of(t).to_lowercase() == text);
            // 不是哪一條的整個名稱：列出來的裡面，第一條含有這幾個字、選得了的。/ Not a whole name: the first of those listed that holds it and can be picked.
            let first = || listed.iter().find(|t| refuse(t).is_none() && (name_of(t).to_lowercase().contains(&text) || label_list(t).iter().any(|label| label.to_lowercase().contains(&text))));
            let want = called.map_or_else(first, |t| (mine(t) && refuse(t).is_none()).then_some(t));
            assert_eq!(took(&typed), want.map(|t| name_of(t).to_string()), "{typed:?}");
        }
        // 2 是 attic-2 的編號、16 是 box42 的：選單上看不到，找的是名稱裡有那幾個數字的。/ 2 is the id of attic-2 and 16 that of box42: the menu doesn't show them, and names that hold the digits are found.
        assert_eq!([took("2"), took("16"), took("42"), took("prod")], [Some("attic-2".to_string()), None, Some("box42".to_string()), Some("attic-2".to_string())]);
    }

    /// `rm` 與 `rejoin` 對打的字有自己的檢查，所以替它們寫的那一行只寫過得了檢查的字：照打不會被拒絕，讀回來是同一條
    /// （`rm` 會先去掉前後空白再讀）。過不了的名稱寫成 id；別的指令照舊寫名稱。
    /// `rm` and `rejoin` check typed text in their own ways, so the line written for them holds only text that
    /// passes: typed, it is not refused and reads back as the same tunnel (`rm` drops surrounding blanks before it
    /// reads). A name that does not pass is written as the id; other commands write the name as before.
    /// 之後才照打的指令要做在同一台、用同一個登入：給的 token 是用旗標說的就再說一次，伺服器跟存的登入不同就寫出來；環境變數給的，照打時還在。
    /// A command typed later has to reach the same server by the same sign-in: a token named by a flag is named again, and a server other than the stored sign-in's is written out; what an environment variable gave is still there then.
    #[test]
    fn a_command_for_later_reaches_the_same_server() {
        let words = |line: &str| line.split(' ').map(str::to_string).collect::<Vec<_>>();
        let (here, other) = ("https://b.example", "https://a.example");
        for (typed, stored, says) in [
            ("share rm nas bob", Some(here), "telepy"),
            ("share rm nas bob", None, "telepy"),
            ("share rm nas bob", Some(other), "telepy --server https://b.example"),
            ("--server https://b.example/ share rm nas bob --token-file /run/token", Some(here), "telepy --server https://b.example --token-file /run/token"),
            ("share rm nas bob --token=tpt_1 --server=b.example", None, "telepy --server https://b.example --token …"),
            ("--token tpt_1 --token-file /run/token share rm nas bob", Some(here), "telepy --token …"),
            // `--` 後面的不是選項。/ What follows `--` is no option.
            ("share rm -- nas --token-file=x", Some(here), "telepy"),
            // 別的選項的值，就算長得一模一樣：token 的名稱是別人取的。/ Nor is the value of another option, however much it looks like one: a token's name is somebody else's choice.
            ("share rm nas carol --keep-token --token-file=/work --yes", Some(here), "telepy"),
            ("share rm nas carol --keep-token --server --keep-token --token", Some(here), "telepy"),
            ("share rm nas carol --keep-token --token-file=/work --token-file /run/token", Some(here), "telepy --token-file /run/token"),
        ] {
            assert_eq!(beginning(&words(typed), here, stored), says, "{typed}, signed in to {stored:?}");
        }
        assert_eq!(beginning(&["--token-file", "/run/my token", "share", "ls"].map(String::from), here, None), format!("telepy --token-file {}", shell_word("/run/my token")));
    }

    #[test]
    fn a_line_holds_only_text_its_command_takes() {
        let tunnels = [tunnel(7, "42", "online"), tunnel(42, "router", "online"), tunnel(3, "3", "online"), tunnel(8, "-9", "online"), tunnel(9, "box", "online"), tunnel(10, "me@home", "online"), tunnel(11, " box", "online"), tunnel(12, "007", "online")];
        let rm = |text: &str| rm_takes(&tunnels, text);
        let restart = |text: &str| rejoin_takes(&tunnels, text, true);
        let print = |text: &str| rejoin_takes(&tunnels, text, false);
        let any = |_: &str| true;
        // (第幾條, 別的指令, rm, 會重啟的 rejoin, rejoin --print) / (which tunnel, another command, rm, a rejoin that restarts, rejoin --print)
        for (i, plain, for_rm, for_restart, for_print) in [
            (0, "42", "7", "7", "42"),
            (1, "router", "router", "router", "router"),
            (2, "3", "3", "3", "3"),
            (3, "8", "8", "8", "8"),
            (4, "box", "box", "box", "box"),
            (5, "me@home", "10", "10", "10"),
            (6, " box", "11", " box", " box"),
            (7, "007", "12", "12", "007"),
        ] {
            let cases: [(&dyn Fn(&str) -> bool, &str, &str); 4] = [(&any, plain, "plain"), (&rm, for_rm, "rm"), (&restart, for_restart, "restart"), (&print, for_print, "print")];
            for (takes, want, what) in cases {
                let text = text_for(&tunnels, &tunnels[i], None, None, takes).unwrap();
                assert_eq!(text, want, "tunnel {i} for {what}");
                // 訊息裡的指令沒有引號：要加引號才打得進 shell 的名稱（` box`），訊息裡寫 id。/ A command in a message has
                // no quotes: a name that needs them to be typed into a shell (` box`) is written there as the id.
                let in_a_message = if shell_word(want) == want { want.to_string() } else { tunnels[i]["id"].to_string() };
                assert_eq!(written_taken(&tunnels, &Device::of(&tunnels[i]), takes), in_a_message, "tunnel {i} for {what}, in a message");
                // 照打：rm 先去掉前後空白；之後讀到的是同一條，而且沒有被拒絕。/ Typed: rm drops surrounding blanks first; what is read then is the same tunnel, and nothing refuses it.
                let typed = if what == "rm" { text.trim() } else { text.as_str() };
                assert_eq!(resolve(&tunnels, typed).unwrap().0["id"], tunnels[i]["id"], "{want} for {what}");
                match what {
                    "rm" => assert!(!typed.contains('@') && two_readings(&tunnels, typed).is_none(), "rm refuses {want}"),
                    "restart" => assert!(!typed.contains('@') && ambiguous_number(&tunnels, typed).is_none(), "rejoin --now refuses {want}"),
                    "print" => assert!(!typed.contains('@'), "rejoin --print refuses {want}"),
                    _ => {}
                }
            }
        }
        // 名稱有兩種讀法、id 又是第三條的名稱：沒有寫法，就說出來；之後的訊息寫名稱。
        // A name that reads two ways and an id that is a third tunnel's name: no spelling, and that is said; later messages write the name.
        let none = [tunnel(7, "42", "online"), tunnel(42, "router", "online"), tunnel(9, "7", "online")];
        let rm = |text: &str| rm_takes(&none, text);
        let said = text_for(&none, &none[0], None, None, &rm).unwrap_err().to_string();
        assert!(said.contains("'42' (id 7)") && said.contains("Rename"), "{said}");
        assert_eq!(target_text(&none, &none[0], None, None).unwrap(), "42");
        assert_eq!(written_taken(&none, &Device::of(&none[0]), &rm), "42");
        assert_eq!(written_taken(&tunnels, &Device::of(&tunnels[6]), &restart), "11", "a name with a blank, in a message");
    }

    #[test]
    fn offline_devices_come_last_and_can_only_be_looked_at() {
        let d = Dashboard { tunnels: vec![tunnel(1, "old", "offline"), tunnel(2, "box", "online"), tunnel(3, "new", "never"), tunnel(4, "slow", "degraded")], latency: json!({ "2": 8.2 }) };
        let now = table::parse_iso("2026-12-22T00:00:00Z").unwrap();
        let (order, list) = rows(&d, For::Connect, now);
        assert_eq!(order, [1, 3, 0, 2]);
        assert_eq!(list.iter().map(|r| r.enabled).collect::<Vec<_>>(), [true, true, false, false]);
        assert_eq!(list[0].cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["● online", "8 ms", "env=prod"]);
        assert_eq!(list[1].cells[1].text, "", "no latency yet");
        assert_eq!(list[2].cells[1].text, "2d ago");
        assert!(rows(&d, For::Look, now).1.iter().all(|r| r.enabled));
    }

    #[test]
    fn the_printed_command_is_what_was_typed_with_the_device_in_it() {
        for (args, word, typed, want) in [
            (&["ssh"][..], "ssh", None, "telepy ssh box@pi"),
            (&["--server", "https://t", "ssh", "-L", "8080:localhost:80"], "ssh", None, "telepy --server https://t ssh box@pi -L 8080:localhost:80"),
            (&["ssh", "--ssh-opt", "-o BatchMode=yes"], "ssh", None, "telepy ssh box@pi --ssh-opt '-o BatchMode=yes'"),
            (&["vpn", "192.168.1.0/24", "--check"], "vpn", None, "telepy vpn box@pi 192.168.1.0/24 --check"),
            (&["--server", "ssh", "ssh"], "ssh", None, "telepy --server ssh ssh box@pi"),
            (&["ssh", "-N", "box"], "ssh", Some("box"), "telepy ssh -N box@pi"),
            (&["ssh", "-i", "box", "box"], "ssh", Some("box"), "telepy ssh -i box box@pi"),
            (&["ssh", "box", "--identity", "box"], "ssh", Some("box"), "telepy ssh box@pi --identity box"),
            // 只有一條通道、沒打名稱，只選了帳號。/ One tunnel, no name typed, only the account picked.
            (&["vpn", "10.9.0.0/24"], "vpn", Some("box"), "telepy vpn box@pi 10.9.0.0/24"),
            (&["--token", "tpt_secret", "ssh"], "ssh", None, "telepy --token … ssh box@pi"),
            (&["ssh", "--token=tpt_secret"], "ssh", None, "telepy ssh box@pi --token=…"),
            (&["ssh", "--token", "tpt_secret"], "ssh", None, "telepy ssh box@pi --token …"),
            (&["ssh", "--", "deploy", "--key", "tpt_secret"], "ssh", None, "telepy ssh box@pi -- …"),
            (&["ssh", "--ssh-opt", "--", "--token", "tpt_secret"], "ssh", None, "telepy ssh box@pi --ssh-opt -- --token …"),
            // `--` 後面不是給裝置的指令：是參數，照印，打的通道也找得到。/ After a `--` that starts no command for the device: arguments, printed as they are, the typed tunnel among them found.
            (&["vpn", "--", "192.168.1.0/24"], "vpn", None, "telepy vpn box@pi -- 192.168.1.0/24"),
            (&["vpn", "--check", "--", "box", "192.168.1.0/24"], "vpn", Some("box"), "telepy vpn --check -- box@pi 192.168.1.0/24"),
            (&["forward", "--local", "80", "--", "-box"], "forward", Some("-box"), "telepy forward --local 80 -- box@pi"),
            (&["forward", "--"], "forward", None, "telepy forward box@pi"),
        ] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let got = reusable(&args, &spellings(&[word]), typed, &["box@pi".to_string()]);
            assert_eq!(if cfg!(windows) { got.replace('"', "'") } else { got.clone() }, want);
            assert!(!got.contains("tpt_secret"));
        }
        // `login` 問來的網址接在後面；它自己的 token（`--with-token`，連同藏起來的別名）也不印。
        // The address `login` asked for goes in; its own token (`--with-token`, the hidden alias too) isn't printed either.
        for (args, want) in [
            (&["login"][..], "telepy login https://t.example"),
            (&["login", "--with-token", "tpt_secret"], "telepy login https://t.example --with-token …"),
            (&["login", "--with-token=tpt_secret", "--no-browser"], "telepy login https://t.example --with-token=… --no-browser"),
            (&["login", "--api-token", "tpt_secret"], "telepy login https://t.example --api-token …"),
            (&["login", "--with-token", "-"], "telepy login https://t.example --with-token -"),
            (&["login", "--with-token=-"], "telepy login https://t.example --with-token=-"),
            (&["--token", "tpt_secret", "login", "--scope", "tunnels:read ssh:exec"], "telepy --token … login https://t.example --scope 'tunnels:read ssh:exec'"),
        ] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let got = reusable(&args, &spellings(&["login"]), None, &["https://t.example".to_string()]);
            assert_eq!(if cfg!(windows) { got.replace('"', "'") } else { got.clone() }, want);
            assert!(!got.contains("tpt_secret"));
        }
        // 兩層的子指令、別名、一次好幾個：接在最後一層的那個字後面。/ A subcommand two levels deep, an alias, several at once: after the word of the last level.
        for (args, path, picked, want) in [
            (&["config", "remove"][..], &["config", "remove"][..], &["nas", "web 1"][..], "telepy config remove nas 'web 1'"),
            (&["config", "rm"], &["config", "remove"], &["nas"], "telepy config rm nas"),
            // 打的字照用、又以 `-` 開頭：留在 `--` 後面，照打才讀得回來。/ A typed word kept that begins with `-` stays behind the `--`, so the line reads back when typed.
            (&["run", "--", "-disk"], &["run"], &["-disk", "box"], "telepy run -- -disk box"),
            (&["run", "--", "disk"], &["run"], &["disk", "box"], "telepy run -- disk box"),
            (&["proxy", "--browser", "--", "nas"], &["proxy"], &["nas@pi"], "telepy proxy --browser -- nas@pi"),
            // 選的字裡的選項（連同它的值）在 `--` 前面才是選項；其他的接在打的字的位置，順序不變。
            // An option among the picked words (with its value) is one only before the `--`; the others take the typed word's place, in order.
            (&["share", "add", "--", "nas"], &["share", "add"], &["nas", "alice", "--account", "pi", "--no-accounts"], "telepy share add --account pi --no-accounts -- nas alice"),
            (&["share", "add", "nas", "--for", "1h", "--", "-al"], &["share", "add"], &["-al", "--permission", "view"], "telepy share add nas --for 1h --permission view -- -al"),
            (&["--server", "https://t", "config", "install", "--file", "x", "--via", "web"], &["config", "install"], &["a", "b"], "telepy --server https://t config install a b --file x --via web"),
            (&["config", "install", "--file", "install", "--print"], &["config", "install"], &["a"], "telepy config install a --file install --print"),
            (&["--server", "config", "config", "remove"], &["config", "remove"], &["nas"], "telepy --server config config remove nas"),
            (&["--token", "remove", "config", "remove"], &["config", "remove"], &["nas"], "telepy --token … config remove nas"),
        ] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let picked: Vec<String> = picked.iter().map(|a| a.to_string()).collect();
            let typed = args.iter().skip_while(|a| *a != "--").nth(1).map(String::as_str);
            let got = reusable(&args, &spellings(path), typed, &picked);
            assert_eq!(if cfg!(windows) { got.replace('"', "'") } else { got }, want);
        }
    }

    #[test]
    fn the_list_of_install_puts_what_is_installed_last_and_out_of_reach() {
        let d = Dashboard { tunnels: vec![tunnel(1, "in", "online"), tunnel(2, "box", "online"), tunnel(3, "old", "offline"), tunnel(4, "in-too", "offline"), tunnel(5, "half", "online")], latency: json!({}) };
        let (order, list) = install_rows(&d, &[1, 4], &[5]);
        assert_eq!(order, [1, 2, 4, 0, 3]);
        let seen: Vec<(&str, &str, bool)> = list.iter().map(|r| (r.name.as_str(), r.cells[0].text.as_str(), r.enabled)).collect();
        // 離線的也裝得了：裝的是 ssh 設定，不是連線。只裝了幾個帳號的還勾得了。
        // An offline one can be installed too: it is ssh config, not a connection. One in for some accounts only can still be ticked.
        assert_eq!(seen, [("box", "● online", true), ("old", "○ offline", true), ("half", "some accounts", true), ("in", "installed", false), ("in-too", "installed", false)]);
        assert_eq!(list[0].words, ["env=prod"]);
    }
}
