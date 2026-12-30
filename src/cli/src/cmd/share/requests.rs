//! `telepy share requests`：別人在我管的通道上想多要一些（帳號、更高的權限）、還沒有人決定的，先來的在前面。原因是申請的人
//! 自己寫的：一行、放在引號裡，不會看起來像 Telepy 說的話。
//! `telepy share requests`: what others would like to have more of on the tunnels I manage (accounts, a higher permission) and
//! nobody has decided yet, the oldest first. The reason is the requester's own words: on one line and in quotes, so it
//! never reads as something Telepy says.

use super::access;
use super::who::Off;
use super::*;
use crate::cli_def::Permission;

/// 一個還在等的申請，和它的通道。/ A request that still waits, and its tunnel.
#[derive(Clone, Debug)]
pub(super) struct Waiting<'a> {
    pub tunnel: &'a Value,
    pub entry: Value,
}

/// 讀到的申請，和讀不到的：哪一條通道、有幾個在等，以及是不是因為少了權限。
/// The requests that were read, and those that weren't: on which tunnel and how many wait there, and whether that is for want of the permission.
pub(super) struct Inbox<'a> {
    pub all: Vec<Waiting<'a>>,
    pub unread: Vec<(&'a Value, u64)>,
    pub lack: Option<Lack>,
}

pub(super) fn run(api: &Api, a: &ShareRequests) -> Result<i32> {
    let (me, d) = who_and_what(api)?;
    let d = d?;
    let one = a.tunnel.as_deref().map(|raw| menu::mine(&d.tunnels, raw)).transpose()?;
    let inbox = one.map_or_else(|| waiting(api, &d.tunnels), |t| waiting(api, [t]))?;
    if a.json {
        print_json(&Value::Array(inbox.json()))?;
    } else if inbox.all.is_empty() && inbox.unread.is_empty() {
        ui::say(ui::Mark::Off, &one.map_or_else(|| ts!("No access requests wait for you.").to_string(), |t| tr!("No access requests wait for you on {}.", name_of(t))));
    } else {
        inbox.print(&Me::of(&me));
    }
    inbox.say_unread(api);
    Ok(0)
}

/// 這些通道上還在等的申請：只問通道清單說有的那幾條（不歸我管的，它說沒有），先來的在前面。只有一條有、而沒讀到，就是錯誤。
/// The requests that wait on these tunnels: only the ones the tunnel list says have some are asked (it says none for those that aren't mine to manage), the oldest first. When a single one has some and can't be read, that is an error.
pub(super) fn waiting<'a>(api: &Api, tunnels: impl IntoIterator<Item = &'a Value>) -> Result<Inbox<'a>> {
    let some: Vec<(&Value, u64)> = tunnels.into_iter().map(|t| (t, t.at("access_requests").as_u64().unwrap_or(0))).filter(|(_, n)| *n > 0).collect();
    if some.is_empty() {
        return Ok(Inbox { all: Vec::new(), unread: Vec::new(), lack: None });
    }
    let answers = ui::wait(ts!("Reading who asks for access"), || each(&some, |(t, _)| api.get(&format!("/api/reverse/server/{}/access-requests", id_text(t)))));
    gather(some, answers.into_iter().map(|r| r.unwrap_or_else(|| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment."))))))
}

/// 把回答接回每一條通道（順序跟問的一樣）。/ Put the answers with their tunnels (they come in the order they were asked for).
fn gather<'a>(some: Vec<(&'a Value, u64)>, answers: impl IntoIterator<Item = Result<Value>>) -> Result<Inbox<'a>> {
    let alone = some.len() == 1;
    let mut inbox = Inbox { all: Vec::new(), unread: Vec::new(), lack: None };
    for ((tunnel, n), answer) in some.into_iter().zip(answers) {
        let open = |list: Value| Ok(listed(&list, "requests")?.iter().filter(|r| s(r, "status") == "pending").cloned().collect::<Vec<_>>());
        match answer.and_then(open) {
            Ok(open) => inbox.all.extend(open.into_iter().map(|entry| Waiting { tunnel, entry })),
            Err(e) => match Lack::of(&e) {
                None if alone => return Err(e),
                lack => {
                    inbox.lack = inbox.lack.or(lack);
                    inbox.unread.push((tunnel, n));
                }
            },
        }
    }
    // 編號是照順序給的。/ Numbers are given in order.
    inbox.all.sort_by_key(Waiting::id);
    Ok(inbox)
}

impl Inbox<'_> {
    /// 哪幾條沒讀到，或少了什麼權限。/ Which ones weren't read, or which permission is missing.
    pub fn say_unread(&self, api: &Api) {
        let unread: Vec<String> = self.unread.iter().map(|(t, _)| name_of(t).to_string()).collect();
        if let Some(lack) = self.lack {
            ui::say(ui::Mark::Off, &format!("{}\n{}", ts!("Shown without who asks, and for what."), lack.asked(api)));
        } else if !unread.is_empty() {
            ui::say(ui::Mark::Warn, &tr!("Telepy didn't answer for {}, so what is asked for there isn't shown. Try again in a moment.", change::several(&unread)));
        }
    }

    /// 給程式讀的；沒讀到的，知道的只有通道。/ For programs; of what wasn't read only the tunnel is known.
    fn json(&self) -> Vec<Value> {
        let unknown = |(t, n): &(&Value, u64)| {
            let none = json!({ "id": null, "tunnel_id": t.at("id"), "status": "pending", "requester": null, "accounts": null, "permission": null, "duration_secs": null, "reason": null, "created_at": null });
            (0..*n).map(|_| with_name(none.clone(), t)).collect::<Vec<_>>()
        };
        self.all.iter().map(Waiting::json).chain(self.unread.iter().flat_map(unknown)).collect()
    }

    fn print(&self, me: &Me) {
        if ui::human() {
            let now = now();
            let shown: Vec<Shown> = self.all.iter().map(|w| w.shown(me, now)).collect();
            out!("{}", laid_out(&shown, ui::columns(color::Stream::Out), color::enabled(color::Stream::Out)));
            for (t, n) in &self.unread {
                outln!("{}: {}", name_of(t), ui::count(usize::try_from(*n).unwrap_or(usize::MAX), noun::REQUEST));
            }
            how_to_answer(&self.all, me).iter().for_each(|how| ui::hint(how));
            return;
        }
        let headers = ["ID", "TUNNEL", "WHO", "PERMISSION", "ACCOUNTS", "FOR", "ASKED", "REASON"];
        let rows: Vec<Vec<String>> = self.all.iter().map(Waiting::cells).chain(self.unread.iter().flat_map(|(t, n)| (0..*n).map(|_| not_read(t)))).collect();
        print_table_sparing(&headers, &rows, &[], |_, _| color::PLAIN);
    }
}

/// 怎麼回答其中一個。核准只提得了在這裡核准的那一個，分享被關掉的人也不提：照打的要真的做得到。/ How to answer one of them. Approving is only suggested for one that can be approved here, and not to somebody whose sharing is turned off: a command that is typed as printed has to work.
fn how_to_answer(all: &[Waiting], me: &Me) -> Option<String> {
    let telepy = choose::telepy();
    match all.iter().find(|w| me.may_give && w.no_approval(&me.name).is_none()) {
        Some(w) => Some(tr!("Answer one: `{telepy} share approve {id}` or `{telepy} share decline {id}`", id = w.id())),
        None => all.iter().find(|w| w.mine(&me.name).is_none()).map(|w| tr!("Decline one: `{telepy} share decline {id}`", id = w.id())),
    }
}

/// 伺服器的欄位，加上通道的名稱。/ The server's own fields, and the tunnel's name.
fn with_name(mut entry: Value, t: &Value) -> Value {
    entry.as_object_mut().into_iter().for_each(|o| drop(o.insert("tunnel".into(), json!(name_of(t)))));
    entry
}

/// 沒讀到的一列：只知道是哪一條通道。/ The row of one that wasn't read: only its tunnel is known.
fn not_read(t: &Value) -> Vec<String> {
    let mut cells = vec!["?".to_string(); 8];
    if let Some(cell) = cells.get_mut(1) {
        *cell = name_of(t).to_string();
    }
    cells
}

impl Waiting<'_> {
    pub fn id(&self) -> i64 {
        self.entry.at("id").as_i64().unwrap_or_default()
    }

    /// 申請了多久（秒）。/ For how long they ask (seconds).
    pub fn secs(&self) -> i64 {
        self.entry.at("duration_secs").as_i64().unwrap_or_default()
    }

    pub fn requester(&self) -> i64 {
        self.entry.at("requester").at("id").as_i64().unwrap_or_default()
    }

    /// 申請的人的帳號已經刪除：核准沒有任何作用。/ The requester's account is deleted: approving would do nothing.
    pub fn gone(&self) -> bool {
        self.entry.at("requester").at("deleted") == true
    }

    /// 申請的權限；只要帳號的是 None。/ The permission asked for; None when it is only about accounts.
    pub fn level(&self) -> Option<Permission> {
        access::permission(s(&self.entry, "permission"))
    }

    /// 申請的帳號；那條通道已經沒有的，寫編號。/ The accounts asked for; one the tunnel no longer has, by its number.
    fn accounts(&self) -> Vec<String> {
        let one = |a: &Value| a.at("username").as_str().map_or_else(|| tr!("#{} (gone)", a.at("id")), str::to_string);
        self.entry.at("accounts").as_array().into_iter().flatten().map(one).collect()
    }

    /// 申請的帳號裡，通道還有的。/ Of the accounts asked for, the ones the tunnel still has.
    pub fn here(&self) -> Vec<String> {
        self.entry.at("accounts").as_array().into_iter().flatten().filter_map(|a| a.at("username").as_str()).map(str::to_string).collect()
    }

    /// 想要的，短的寫法：「編輯，root」。/ What they want, in short: "edit, root".
    pub fn wants(&self) -> String {
        self.level().map(|level| access::level(level).to_string()).into_iter().chain(self.accounts()).collect::<Vec<_>>().join(ts!(", "))
    }

    /// 我自己的申請：不能自己回答。/ A request of my own: I can't answer it myself.
    pub fn mine(&self, me: &str) -> Option<Why> {
        (self.entry.at("requester").at("username") == me).then_some(Why::Mine)
    }

    /// 為什麼我不能在這裡核准它：我自己的，或 [`Self::not_here`]。/ Why I can't approve it here: my own, or [`Self::not_here`].
    pub fn no_approval(&self, me: &str) -> Option<Why> {
        self.mine(me).or_else(|| self.not_here())
    }

    /// 為什麼不能在這裡核准它，不管是誰。/ Why it can't be approved here, whoever does it.
    fn not_here(&self) -> Option<Why> {
        if self.tunnel.at("require_step_up") == true {
            Some(Why::Web)
        } else if self.gone() {
            Some(Why::Deleted)
        } else {
            (self.level().is_none() && self.here().is_empty()).then_some(Why::Empty)
        }
    }

    /// 給程式讀的。/ For programs.
    pub fn json(&self) -> Value {
        with_name(self.entry.clone(), self.tunnel)
    }

    /// 申請的人：停用的、已經刪除的說出來。/ Who asks; a disabled or deleted account is said to be that.
    pub fn who(&self) -> String {
        let who = self.entry.at("requester");
        match who.at("username").as_str() {
            Some(name) if who.at("is_active") == false => Off::Disabled.after(name),
            Some(name) => name.to_string(),
            None => ts!("somebody whose account is deleted").to_string(),
        }
    }

    /// 一句話：誰、想要什麼、在哪一條通道、多久。/ In one sentence: who wants what, on which tunnel, for how long.
    pub fn asks(&self) -> String {
        let (who, tunnel, time) = (self.who(), name_of(self.tunnel), until::spelled(self.secs()));
        let accounts = self.accounts().join(ts!(", "));
        match self.level().map(access::level) {
            None => tr!("{who} wants to sign in to {tunnel} as {accounts}, for {time}"),
            Some(level) if accounts.is_empty() => tr!("{who} wants {level} on {tunnel}, for {time}"),
            Some(level) => tr!("{who} wants {level} on {tunnel} and to sign in as {accounts}, for {time}"),
        }
    }

    /// 為什麼：對方自己寫的，一行，放在引號裡；沒寫就沒有。/ Why: their own words, on one line and in quotes; None when they wrote nothing.
    pub fn reason(&self) -> Option<String> {
        let line = clean::line(s(&self.entry, "reason"));
        Some(line.trim()).filter(|said| !said.is_empty()).map(|said| tr!("“{said}”"))
    }

    /// 清單上寫的：原因，或沒有寫。/ As a list has it: the reason, or that there is none.
    pub fn why(&self) -> String {
        self.reason().unwrap_or_else(|| ts!("no reason given").to_string())
    }

    fn shown(&self, me: &Me, now: i64) -> Shown {
        // 分享被關掉的人，去網頁上也核准不了。/ Somebody whose sharing is turned off can't approve it on the web either.
        let not_here = self.no_approval(&me.name).filter(|why| me.may_give || *why != Why::Web);
        Shown { number: self.id().to_string(), asks: self.asks(), ago: ui::since(s(&self.entry, "created_at"), now), why: self.why(), not_here: not_here.map(|why| why.whole(self)) }
    }

    /// 給腳本的一列。/ A row for scripts.
    fn cells(&self) -> Vec<String> {
        let some = |text: String| if text.is_empty() { "-".to_string() } else { text };
        let who = s(self.entry.at("requester"), "username").to_string();
        let level = self.level().map(access::word).unwrap_or_default().to_string();
        let reason = clean::line(s(&self.entry, "reason")).trim().to_string();
        vec![self.id().to_string(), name_of(self.tunnel).to_string(), some(who), some(level), some(self.accounts().join(",")), until::for_flag(self.secs()), some(s(&self.entry, "created_at").to_string()), some(reason)]
    }
}

/// 為什麼一個申請不能在這裡回答。/ Why a request can't be answered here.
#[derive(Clone, Copy, PartialEq)]
pub enum Why {
    /// 自己的申請。/ One's own.
    Mine,
    /// 通道要先確認身分。/ The tunnel asks for a confirmation first.
    Web,
    /// 申請的人的帳號已經刪除。/ The requester's account is deleted.
    Deleted,
    /// 申請的帳號都不在了，也沒有要權限。/ None of the accounts is left, and no permission was asked for.
    Empty,
}

impl Why {
    /// 整句，給會換行的地方。/ The whole sentence, for where it wraps.
    pub fn whole(self, w: &Waiting) -> String {
        match self {
            Why::Mine => ts!("your own request: somebody else has to answer it").to_string(),
            Why::Web => tr!("approve it in the web app: {} asks for a confirmation first", name_of(w.tunnel)),
            Why::Deleted => ts!("their account is deleted, so there is nothing to approve").to_string(),
            Why::Empty => ts!("what they ask for is no longer there").to_string(),
        }
    }

    /// 選單的一格：80 欄的視窗只剩三十格左右，不能被切掉。/ A cell of the menu: a window of 80 columns has some thirty left for it, and it must not be cut.
    pub fn brief(self) -> &'static str {
        match self {
            Why::Mine => ts!("your own request"),
            Why::Web => ts!("approve it in the web app"),
            Why::Deleted => ts!("their account is deleted"),
            Why::Empty => ts!("the account is gone"),
        }
    }
}

/// 給人看的一個申請。/ One request as people see it.
struct Shown {
    number: String,
    asks: String,
    ago: String,
    why: String,
    /// 不能在這裡核准的話，為什麼。/ When it can't be approved here, why.
    not_here: Option<String>,
}

/// 視窗至少這麼寬，多久以前才自己一欄；再窄就寫在下面那一行。/ How long ago stands in a column of its own from this width on; in a narrower window it goes into the line below.
const BESIDE: usize = 60;

/// 排成幾行：編號、那一句話、多久以前；下面是為什麼要，和為什麼不能在這裡核准。放不下的折行，什麼都不切掉。
/// Laid out: the number, the sentence, how long ago; below it why they ask, and why it can't be approved here. What doesn't fit wraps, nothing is cut off.
fn laid_out(all: &[Shown], columns: usize, colour: bool) -> String {
    let widest = |of: fn(&Shown) -> &str| all.iter().map(|s| table::width(of(s))).max().unwrap_or(0);
    let (number, ago) = (widest(|s| &s.number), widest(|s| &s.ago));
    let dim = |text: &str| color::paint(colour, color::DIM, text);
    let indent = " ".repeat(number.saturating_add(4));
    // 最後一格不寫：寫滿一整列時有的終端機會先換行。/ The last cell stays free: a full row makes some terminals wrap first.
    let room = columns.saturating_sub(1).saturating_sub(indent.len()).max(1);
    let beside = columns >= BESIDE;
    let first = if beside { room.saturating_sub(ago.saturating_add(2)) } else { room };
    let asks: Vec<Vec<String>> = all.iter().map(|s| ui::wrap(&s.asks, first)).collect();
    let column = asks.iter().flatten().map(|l| table::width(l)).max().unwrap_or(0);
    let mut out = String::new();
    for (s, lines) in all.iter().zip(&asks) {
        for (i, line) in lines.iter().enumerate() {
            let gap = |text: &str, to: usize| " ".repeat(to.saturating_sub(table::width(text)));
            match i {
                0 if beside => out.push_str(&format!("  {}{}  {line}{}  {}\n", gap(&s.number, number), color::paint(colour, color::BOLD, &s.number), gap(line, column), dim(&s.ago))),
                0 => out.push_str(&format!("  {}{}  {line}\n", gap(&s.number, number), color::paint(colour, color::BOLD, &s.number))),
                _ => out.push_str(&format!("{indent}{line}\n")),
            }
        }
        let below = if beside { s.why.clone() } else { tr!("{}, {}", s.ago, s.why) };
        let below = std::iter::once(&below).chain(&s.not_here).flat_map(|text| ui::wrap(text, room));
        below.for_each(|line| out.push_str(&format!("{indent}{}\n", dim(&line))));
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 伺服器回的一個申請。/ A request as the server answers it.
    pub fn entry(id: i64, who: Value, accounts: Value, level: Option<&str>, secs: i64, reason: &str) -> Value {
        json!({ "id": id, "tunnel_id": 1, "requester": who, "accounts": accounts, "permission": level, "duration_secs": secs, "reason": reason, "status": "pending", "created_at": "2026-12-26T06:17:41.410551Z", "decided_by": null, "decided_at": null, "ends_at": null })
    }

    pub fn bob() -> Value {
        json!({ "id": 3, "username": "bob", "is_active": true, "deleted": false })
    }

    /// 要什麼、要多久，三種語言；停用的、刪除的帳號，和通道上已經沒有的帳號都說出來。
    /// What is wanted and for how long, in the three languages; a disabled or deleted account is named as that, and so is an account the tunnel no longer has.
    #[test]
    fn what_is_asked_for() {
        let nas = json!({ "id": 1, "host_friendly_name": "nas" });
        let root = json!([{ "id": 2, "username": "root" }]);
        let both = json!([{ "id": 1, "username": "pi" }, { "id": 2, "username": "root" }]);
        let off = json!({ "id": 3, "username": "bob", "is_active": false, "deleted": false });
        let deleted = json!({ "id": 3, "username": null, "is_active": false, "deleted": true });
        for (what, who, accounts, level, secs, en, zh, ja) in [
            ("an account", bob(), root.clone(), None, 7200, "bob wants to sign in to nas as root, for 2 hours", "bob 想用 root 登入 nas，2 小時", "bob が root で nas へのログインを希望しています（2 時間）"),
            ("a permission", bob(), json!([]), Some("edit"), 86_400, "bob wants edit on nas, for 1 day", "bob 想要 nas 的編輯權限，1 天", "bob が nas の編集権限を希望しています（1 日）"),
            ("both", bob(), both, Some("admin"), 2700, "bob wants admin on nas and to sign in as pi, root, for 45 minutes", "bob 想要 nas 的管理權限，也想用 pi、root 登入，45 分鐘", "bob が nas の管理権限と pi、root でのログインを希望しています（45 分）"),
            ("a disabled account", off, root.clone(), None, 3600, "bob (disabled) wants to sign in to nas as root, for 1 hour", "bob（已停用） 想用 root 登入 nas，1 小時", "bob（無効） が root で nas へのログインを希望しています（1 時間）"),
            ("a deleted one", deleted, root, None, 3600, "somebody whose account is deleted wants to sign in to nas as root, for 1 hour", "帳號已刪除的人 想用 root 登入 nas，1 小時", "削除されたアカウントの人 が root で nas へのログインを希望しています（1 時間）"),
            ("an account that is gone", bob(), json!([{ "id": 7, "username": null }]), None, 3600, "bob wants to sign in to nas as #7 (gone), for 1 hour", "bob 想用 #7（已經沒有了） 登入 nas，1 小時", "bob が #7（もうありません） で nas へのログインを希望しています（1 時間）"),
        ] {
            let w = Waiting { tunnel: &nas, entry: entry(12, who, accounts, level, secs, "") };
            for (lang, want) in [(Lang::En, en), (Lang::ZhTw, zh), (Lang::Ja, ja)] {
                let _said = Speaking::now(lang);
                // 全形括號後面的空白由翻譯的規則收掉。/ The blank after a full-width bracket is taken out by the translation's own rule.
                assert_eq!(w.asks(), want.replace("） ", "）"), "{what}");
            }
        }
    }

    /// 原因是別人的字：一行、在引號裡；跳脫序列、換行、倒著顯示的記號都進不來。
    /// The reason is somebody else's text: one line, in quotes; escape sequences, line breaks and marks that reverse text don't get through.
    #[test]
    fn the_reason_is_their_words() {
        let _said = Speaking::now(Lang::En);
        let nas = json!({ "id": 1, "host_friendly_name": "nas" });
        let long = "x".repeat(500);
        for (reason, want) in [
            ("swap a disk", "“swap a disk”".to_string()),
            ("", "no reason given".into()),
            (" \n\t ", "no reason given".into()),
            ("thanks\n✓ Approved by alice", "“thanks ✓ Approved by alice”".into()),
            ("\u{1b}[2J\u{1b}[31mred\r\u{202e}desrever", "“[2J[31mreddesrever”".into()),
            (long.as_str(), format!("“{long}”")),
        ] {
            let w = Waiting { tunnel: &nas, entry: entry(12, bob(), json!([]), Some("edit"), 3600, reason) };
            assert_eq!(w.why(), want, "{reason:?}");
            assert_eq!(w.cells()[7], if want.starts_with('“') { want.trim_matches(['“', '”']).to_string() } else { "-".into() });
        }
    }

    /// 給人看的排法：寬的視窗裡多久以前自己一欄；窄的寫在下面。什麼都沒切掉，一行都不超過寬度。
    /// As people see it: in a wide window how long ago has a column of its own; in a narrow one it goes below. Nothing is cut off and no line is too wide.
    #[test]
    fn requests_are_laid_out() {
        let _said = Speaking::now(Lang::En);
        let one = |number: &str, asks: &str, ago: &str, why: &str| Shown { number: number.into(), asks: asks.into(), ago: ago.into(), why: why.into(), not_here: None };
        let all = [one("9", "bob wants to sign in to nas as root, for 2 hours", "3 minutes ago", "“swap a disk, then mount it again”"), one("13", "carol wants edit on web-01, for 1 day", "1 day ago", "no reason given")];
        assert_eq!(
            laid_out(&all, 80, false),
            "   9  bob wants to sign in to nas as root, for 2 hours  3 minutes ago\n      “swap a disk, then mount it again”\n  13  carol wants edit on web-01, for 1 day             1 day ago\n      no reason given\n"
        );
        assert_eq!(
            laid_out(&all, 40, false),
            "   9  bob wants to sign in to nas as\n      root, for 2 hours\n      3 minutes ago, “swap a disk, then\n      mount it again”\n  13  carol wants edit on web-01, for 1\n      day\n      1 day ago, no reason given\n"
        );
        // 60 欄起自己一欄。/ From 60 columns on it has one of its own.
        assert!(laid_out(&all, 60, false).contains("      no reason given\n") && laid_out(&all, 59, false).contains("      1 day ago, no reason given\n"));
        for columns in 24..130 {
            let said = laid_out(&all, columns, false);
            assert!(said.lines().all(|l| table::width(l) < columns), "{columns}: {said}");
            let flat = said.split_whitespace().collect::<Vec<_>>().join(" ");
            for part in ["bob wants to sign in to nas as root, for 2 hours", "3 minutes ago", "carol wants edit on web-01, for 1 day", "no reason given"] {
                assert!(flat.contains(part) || columns >= BESIDE, "{columns}: {part} in {flat}");
            }
        }
        assert_eq!(laid_out(&[], 80, false), "");
        // 不能在這裡核准的，寫在最下面一行。/ One that can't be approved here says so on a line of its own, the last.
        let web = [Shown { not_here: Some("approve it in the web app: vault asks for a confirmation first".into()), ..one("14", "dave wants edit on vault, for 1 day", "just now", "no reason given") }];
        assert_eq!(laid_out(&web, 80, false), "  14  dave wants edit on vault, for 1 day  just now\n      no reason given\n      approve it in the web app: vault asks for a confirmation first\n");
        assert_eq!(laid_out(&web, 40, false), "  14  dave wants edit on vault, for 1\n      day\n      just now, no reason given\n      approve it in the web app: vault\n      asks for a confirmation first\n");
    }

    /// 清單最後教的指令，要真的做得到：核准只提在這裡核准得了的，一個都沒有就只教怎麼婉拒；自己的申請兩種都不行。
    /// The commands the list ends with have to work: approving is only suggested for one that can be approved here, and when there is none, only declining; with one's own request neither works.
    #[test]
    fn the_commands_under_the_list_work() {
        let _said = Speaking::now(Lang::En);
        let tunnel = |id: i64, name: &str, asks: bool| json!({ "id": id, "host_friendly_name": name, "require_step_up": asks });
        let (nas, vault) = (tunnel(1, "nas", false), tunnel(2, "vault", true));
        let root = || json!([{ "id": 2, "username": "root" }]);
        let deleted = json!({ "id": 3, "username": null, "is_active": false, "deleted": true });
        let on = |tunnel, id: i64, who: Value, accounts: Value| Waiting { tunnel, entry: entry(id, who, accounts, None, 3600, "") };
        let web = on(&vault, 5, bob(), root());
        let nobody = on(&nas, 6, deleted, root());
        let nothing = on(&nas, 7, bob(), json!([{ "id": 7, "username": null }]));
        let fine = on(&nas, 8, bob(), root());
        let mine = on(&nas, 4, json!({ "id": 1, "username": "me", "is_active": true, "deleted": false }), root());
        // 每一個底下寫的為什麼：分享被關掉的人去網頁上也核准不了，所以不說那一句。/ Why not, under each of them: somebody whose sharing is turned off can't approve it on the web either, so that isn't said.
        let me = |may_give| Me { name: "me".into(), may_give };
        for (w, on, off) in [
            (&mine, Some("your own request: somebody else has to answer it"), Some("your own request: somebody else has to answer it")),
            (&web, Some("approve it in the web app: vault asks for a confirmation first"), None),
            (&nobody, Some("their account is deleted, so there is nothing to approve"), Some("their account is deleted, so there is nothing to approve")),
            (&fine, None, None),
        ] {
            assert_eq!([true, false].map(|may_give| w.shown(&me(may_give), 0).not_here), [on, off].map(|why| why.map(str::to_string)), "{}", w.id());
        }
        let both = "Answer one: `telepy share approve 8` or `telepy share decline 8`";
        for (may_give, all, want) in [
            (true, vec![mine.clone(), web.clone(), nobody.clone(), fine.clone()], Some(both)),
            (true, vec![mine.clone(), web, nobody, nothing], Some("Decline one: `telepy share decline 5`")),
            (true, vec![mine.clone()], None),
            (true, vec![], None),
            // 分享被關掉的人只能婉拒。/ Somebody whose sharing is turned off can only decline.
            (false, vec![mine, fine], Some("Decline one: `telepy share decline 8`")),
        ] {
            assert_eq!(how_to_answer(&all, &me(may_give)).as_deref(), want);
        }
    }

    /// 先來的在前面；決定過的不列；沒讀到的留著、說得出是哪一條，少了權限的分得出來。
    /// The oldest first and none that is decided; what wasn't read stays, with its tunnel, and a missing permission is told apart.
    #[test]
    fn what_waits_is_put_together_from_every_tunnel() {
        let tunnel = |id: i64, name: &str| json!({ "id": id, "host_friendly_name": name, "access_requests": 2 });
        let (nas, web) = (tunnel(1, "nas"), tunnel(2, "web"));
        let at = |id: i64, when: &str, status: &str| {
            let mut e = entry(id, bob(), json!([]), Some("edit"), 3600, "");
            e["created_at"] = json!(when);
            e["status"] = json!(status);
            e
        };
        let mine = || Ok(json!({ "requests": [at(9, "2026-12-26T06:00:00Z", "pending"), at(7, "2026-12-25T06:00:00Z", "pending"), at(3, "2026-12-01T06:00:00Z", "approved")] }));
        let theirs = || Ok(json!({ "requests": [at(8, "2026-12-26T05:59:59.5Z", "pending")] }));
        let refused = || Err(api::HttpError { status: 403, body: json!({ "code": "token_scope", "scope": "tunnels:share" }) }.into());
        let down = || Err(anyhow!("no answer"));
        let cases: Vec<(&str, Vec<Result<Value>>, Vec<i64>, Vec<&str>, Option<Lack>)> = vec![
            ("both read", vec![mine(), theirs()], vec![7, 8, 9], vec![], None),
            ("one that didn't answer", vec![mine(), down()], vec![7, 9], vec!["web"], None),
            ("without the permission", vec![refused(), refused()], vec![], vec!["nas", "web"], Some(Lack::Permission)),
            // 中間的代理回的一頁，不是一份空的名單。/ A page from a proxy on the way is no empty list.
            ("an answer that makes no sense", vec![Ok(json!({ "ok": true })), theirs()], vec![8], vec!["nas"], None),
        ];
        for (what, answers, ids, unread, lack) in cases {
            let inbox = gather(vec![(&nas, 2), (&web, 2)], answers).unwrap();
            assert_eq!(inbox.all.iter().map(Waiting::id).collect::<Vec<_>>(), ids, "{what}");
            assert_eq!((inbox.unread.iter().map(|(t, _)| name_of(t)).collect::<Vec<_>>(), inbox.lack), (unread.clone(), lack), "{what}");
            // 沒讀到的每一個都還算在內：不知道不是沒有。/ Each one that wasn't read still counts: not known isn't none.
            let out = inbox.json();
            assert_eq!(out.len(), ids.len() + 2 * unread.len(), "{what}");
            assert!(out.iter().skip(ids.len()).all(|e| e["id"].is_null() && e["reason"].is_null() && unread.contains(&e["tunnel"].as_str().unwrap())), "{what}: {out:?}");
        }
        assert_eq!(gather(vec![(&nas, 2)], vec![down()]).map(|_| ()).unwrap_err().to_string(), "no answer", "a single tunnel that can't be read is an error");
        assert!(gather(vec![(&nas, 2)], vec![refused()]).is_ok_and(|i| i.unread.len() == 1 && i.lack == Some(Lack::Permission)));
        assert_eq!(not_read(&web), ["?", "web", "?", "?", "?", "?", "?", "?"]);
    }
}
