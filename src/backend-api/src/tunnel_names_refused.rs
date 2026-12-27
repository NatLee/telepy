//! 不給通道用的名稱：網站設定 `tunnel_names_refused`，管理員自己增減的名單（純函式，有單元測試）。
//!
//! 為什麼需要：通道的名稱會變成每個安裝者 ssh config 裡的 `Host`。一條叫 `github.com` 的通道裝進去之後，那台電腦上的
//! `git@github.com` 就經過 Telepy 連到通道的裝置（`ssh -G` 實測）；分享給你的通道是它的擁有者取的名字。規則管不到「哪些
//! 名字在這個環境裡是真的主機」，所以交給管理員列出來。
//!
//! 名單：一筆是一個名稱，可以用 `*` 代表任意一段字（`*.com`、`prod-*`）；`*` 可以是空的、也會跨過 `.`，所以
//! `*.example.com` 擋 `a.example.com` 與 `a.b.example.com`，不擋 `example.com` 本身（要另外列）。比對整個名稱、不分
//! 大小寫（ssh 連線時主機名稱轉成小寫）。一筆最多 80 字，整份 2000 字；輸入時用逗號、分號、空白或換行分開，存成逗號
//! 接起來的一行小寫字。只管新取的名稱（建立、改名、加入）：已經叫這個名字的通道不動。前端
//! `lib/tunnelNamesRefused.ts` 是同一份。
//!
//! Names a tunnel may not be given: the site setting `tunnel_names_refused`, a list its administrators keep (pure,
//! unit-tested).
//!
//! Why: a tunnel's name becomes the `Host` in the ssh config of everyone who installs it. With a tunnel called
//! `github.com` installed, `git@github.com` on that computer goes through Telepy to the tunnel's device (measured
//! with `ssh -G`), and a tunnel shared with you was named by its owner. No rule can know which names are real hosts
//! where this server runs, so its administrators list them.
//!
//! The list: an entry is a name, where `*` stands for any run of characters (`*.com`, `prod-*`). A `*` may stand for
//! nothing and runs across `.`, so `*.example.com` refuses `a.example.com` and `a.b.example.com` but not
//! `example.com` itself (list that too). The whole name is compared, ignoring case (ssh lowercases a host name when
//! it connects). An entry is at most 80 characters, the list 2000; typed entries are separated by commas,
//! semicolons, spaces or line breaks, and stored as one line of lower-case entries joined by commas. Only a name
//! being given is checked (create, rename, join): a tunnel that has such a name keeps it. The frontend's
//! `lib/tunnelNamesRefused.ts` mirrors this.
//!
//! `localhost` is not on the list: no new tunnel is called that whatever the list says
//! ([`crate::tunnel_name::NameProblem::Localhost`]).

/// 整份名單存起來最多幾個字。/ The stored list's length limit.
pub const MAX: usize = 2000;
/// 送進來的原文最多幾個字（整理前：大寫、重複、多餘的空白都還在）。/ The raw text's limit as it is sent (before
/// tidying: capitals, duplicates and extra spaces are still in it).
pub const RAW_MAX: usize = 8000;
/// 一筆最多幾個字（名稱最長 63，加上幾個 `*`）。/ One entry's limit (a name is at most 63, plus some `*`).
pub const ENTRY_MAX: usize = 80;

/// 新裝的與升級上來的伺服器預設的名單：大家最常用 ssh 連的三個程式碼代管服務。管理員可以改、可以清空（空 = 名單什麼都
/// 不擋）。刻意只有這幾個、沒有萬用字元：哪些名字在這裡是真的主機，只有這台伺服器的管理員知道。
/// What a new or an upgraded server starts with: the three code hosts people most often reach over ssh.
/// Administrators may change it or empty it (empty = the list refuses nothing). Kept this short and free of
/// wildcards on purpose: which names are real hosts here is for this server's administrators to say.
pub const DEFAULT: &str = "github.com,gitlab.com,bitbucket.org";

fn entry_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '*')
}

/// 一筆哪裡不行（訊息的後半句）。/ What is wrong with one entry (the tail of the message).
fn entry_problem(entry: &str) -> Option<&'static str> {
    if !entry.chars().all(entry_char) {
        return Some("may hold only letters, digits, '.', '_', '-' and '*'");
    }
    if entry.chars().all(|c| c == '*') {
        return Some("would refuse every name");
    }
    if entry.len() > ENTRY_MAX {
        return Some("is longer than 80 characters");
    }
    None
}

/// 存檔前的整理：用逗號、分號或空白（含換行）分開，每筆轉小寫、連續的 `*` 收成一個、去重（保留順序），用逗號接起來。
/// 第一筆壞掉的會被點名；空白 = 什麼都不擋。
/// Before saving: split on commas, semicolons or whitespace (line breaks too), each entry lower-cased, a run of `*`
/// made one, duplicates dropped (order kept), joined with commas. The first bad entry is named; blank = nothing is
/// refused.
pub fn normalize(raw: &str) -> Result<String, String> {
    let too_long = || format!("Ensure this field has no more than {MAX} characters.");
    let mut out: Vec<String> = Vec::new();
    // 邊讀邊算存起來的長度：貼上一大段時不必先把每一筆都比過一輪才發現太長。/ The stored length is counted while
    // reading, so a huge paste is refused before every entry has been compared with every other.
    let mut length: usize = 0;
    for part in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        let entry = tidy(part);
        if let Some(why) = entry_problem(&entry) {
            return Err(format!("\"{part}\" {why}."));
        }
        if !out.contains(&entry) {
            length = length.saturating_add(entry.len()).saturating_add(usize::from(!out.is_empty()));
            if length > MAX {
                return Err(too_long());
            }
            out.push(entry);
        }
    }
    Ok(out.join(","))
}

/// 一筆存的樣子：小寫，連續的 `*` 收成一個（不檢查能不能用）。/ An entry's stored form: lower case, a run of `*` made
/// one (not checked for being usable).
fn tidy(part: &str) -> String {
    let mut entry = String::new();
    for c in part.chars().map(|c| c.to_ascii_lowercase()) {
        if !(c == '*' && entry.ends_with('*')) {
            entry.push(c);
        }
    }
    entry
}

/// 名單加幾筆、拿掉幾筆之後的樣子（存的樣子），照**現在的名單**算。管理員的面板送的是這個，不是整份名單：面板手上的名單
/// 可能是舊的（設定沒載到、上一次存的結果沒收到、別的分頁剛改過），送整份就會把它沒看到的那幾筆蓋掉；送增減的話，加只會
/// 多、拿掉只會少掉說的那幾筆。拿掉名單上沒有的不算錯；要加的照 [`normalize`] 檢查，壞掉的那一筆會被點名。
/// The list after some entries are added and some removed (in its stored form), worked out from **the list as it is
/// now**. This is what the administrators' panel sends, not the whole list: the panel's copy may be old (the settings
/// did not load, the answer to the last save never arrived, another tab just changed it), and a whole list would
/// overwrite the entries it never saw; with a change, adding only adds and removing takes away only what is named.
/// Removing what is not on the list is no error; what is added is checked as [`normalize`] does, and a bad entry is
/// named.
pub fn changed(list: &str, add: &[String], remove: &[String]) -> Result<String, String> {
    let gone: Vec<String> = remove.iter().map(|entry| tidy(entry.trim())).collect();
    let kept = entries(list).filter(|entry| !gone.contains(&tidy(entry)));
    normalize(&kept.chain(add.iter().map(String::as_str)).collect::<Vec<_>>().join(","))
}

/// 名單裡的每一筆（存的樣子；手動改過資料庫的也照樣讀）。/ The entries of a stored list (one edited by hand in the
/// database reads the same way).
pub fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|e| !e.is_empty())
}

/// 這個名稱被名單的哪一筆擋下；`None` = 沒被擋。/ The entry of the list that refuses this name; `None` = none does.
pub fn refused_by<'a>(list: &'a str, name: &str) -> Option<&'a str> {
    let name = name.to_ascii_lowercase();
    entries(list).find(|entry| matches(&entry.to_ascii_lowercase(), &name))
}

/// `*` = 任意一段字（可以是空的），其餘的字要一樣；比對整個名稱。兩邊都已經是小寫。
/// `*` = any run of characters (an empty one too), every other character as it is; the whole name. Both in lower case.
fn matches(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    // 經典的回溯寫法：記住最後一個 `*` 與它當時吃到哪裡。/ The classic backtracking walk: the last `*` and how far it has eaten.
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        match p.get(i) {
            Some(b'*') => {
                star = Some((i, j));
                i = i.saturating_add(1);
            }
            Some(c) if n.get(j) == Some(c) => {
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
            _ => match star {
                Some((si, sj)) => {
                    star = Some((si, sj.saturating_add(1)));
                    i = si.saturating_add(1);
                    j = sj.saturating_add(1);
                }
                None => return false,
            },
        }
    }
    p.get(i..).is_some_and(|rest| rest.iter().all(|c| *c == b'*'))
}

/// 被名單擋下時的訊息（前端 `lib/tunnelName.ts` 認這句的開頭，換成使用者的語言）。/ The message when the list refuses a
/// name (the frontend's `lib/tunnelName.ts` knows its beginning and shows it in the person's language).
pub const MESSAGE: &str = "This server does not give this name to tunnels: its administrators keep a list of names that mean something else here.";
/// 精靈的檢查回的代碼。/ The code the wizard's check answers with.
pub const CODE: &str = "name_refused";

/// 一個新名稱為什麼不收：規則（[`crate::tunnel_name::problem`]），或管理員的名單。
/// Why a new name is not given: the rule ([`crate::tunnel_name::problem`]), or the administrators' list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Rule(crate::tunnel_name::NameProblem),
    Listed,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Refusal::Rule(p) => p.code(),
            Refusal::Listed => CODE,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::Rule(p) => p.message(),
            Refusal::Listed => MESSAGE,
        }
    }
}

/// 新名稱收不收：先看規則，再看名單。每一個取新名稱的地方都問這裡（建立、精靈、改名、加入的票、裝置自己的 `--name`、
/// 主機名稱變成的名稱、撞名時加的 `-2`）。/ May a tunnel be given this name: the rule first, then the list. Every
/// place a name is given asks here (create, the wizard, a rename, a join's ticket, the device's own `--name`, a name
/// made from a hostname, the `-2` put on a taken name).
pub fn refusal(list: &str, name: &str) -> Option<Refusal> {
    crate::tunnel_name::problem(name).map(Refusal::Rule).or_else(|| refused_by(list, name).map(|_| Refusal::Listed))
}

/// 寫進某人 ssh config 的一個 `Host` 別名，在那台電腦上原本還有別的意思：ssh 把它讀成位址、它是 `localhost`、或它在
/// 管理員的名單上。問的是**寫進去的那個字**（個人前綴、`-<帳號>`、撞名的 `-2` 都算在內），不是通道的名稱：有前綴的人
/// 寫進去的是 `work-github.com`，那就沒有別的意思。新取的名稱已經不會有這些（[`refusal`]）；這裡看得到的是規則與名單
/// 之前就有的通道、後來才列進名單的名稱、以及前綴自己湊出來的字（`1.` 加 `2`）。只有這三種：長度、開頭的字那些形狀
/// 上的問題跟「還有別的意思」無關。設定的回應把它放在 `hosts[].also`，對話框與 CLI 照著提醒。
/// A `Host` alias written into somebody's ssh config that already means something else on that computer: ssh reads
/// it as an address, it is `localhost`, or it is on the administrators' list. The question is about **the word as
/// written** (the personal prefix, `-<account>` and a collision's `-2` included), not about the tunnel's name: a
/// person with a prefix gets `work-github.com` written, and that means nothing else. A name being given can no
/// longer be any of these ([`refusal`]); what shows up here is a tunnel older than the rule or the list, a name
/// listed after the tunnel got it, and a word a prefix makes by itself (`1.` in front of `2`). Only these three:
/// problems of shape (length, the first character) have nothing to do with meaning something else. The config
/// responses carry it as `hosts[].also`, and the dialogs and the CLI say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Also {
    Address,
    Localhost,
    Listed,
}

impl Also {
    /// 回應裡的字。/ The word in a response.
    pub fn code(self) -> &'static str {
        match self {
            Also::Address => "address",
            Also::Localhost => "localhost",
            Also::Listed => "listed",
        }
    }
}

/// 這個別名在別人電腦上還有什麼意思；`None` = 沒有可說的。/ What else this alias means on a computer; `None` =
/// nothing to say.
pub fn also(list: &str, alias: &str) -> Option<Also> {
    use crate::tunnel_name::reads_as_an_address;
    if alias.eq_ignore_ascii_case("localhost") {
        Some(Also::Localhost)
    } else if reads_as_an_address(alias) {
        Some(Also::Address)
    } else {
        refused_by(list, alias).map(|_| Also::Listed)
    }
}

/// 主機名稱變成的名稱（已經整理成合規則的）被名單擋下時改用的名稱，照順序試：它自己、第一段（`git.corp.example` 的
/// `git`：伺服器的主機名稱常是完整網域，而名單常列整個網域 `*.corp.example`）、前面加 `device-` 的整個名稱、前面加
/// `device-` 的第一段。都被擋 = `None`，請裝置帶 `--name`。加入不該因為主機名稱剛好在名單上就失敗，所以盡量找得到名稱。
/// The name used for one made from a hostname (already valid), tried in this order: itself, its first label (`git` of
/// `git.corp.example`: a server's hostname is often its full domain name, and a list often names the whole domain,
/// `*.corp.example`), the whole name with `device-` in front, the first label with `device-` in front. `None` when
/// all are refused, and the device is told to pass `--name`. A join should not fail only because the hostname happens
/// to be listed, hence the tries.
pub fn from_hostname(list: &str, suggested: &str) -> Option<String> {
    use crate::tunnel_name::suggest;
    let label = suggested.split('.').next().unwrap_or(suggested);
    [suggested.to_string(), suggest(label), suggest(&format!("device-{suggested}")), suggest(&format!("device-{label}"))].into_iter().find(|name| refusal(list, name).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_refused_by_the_entry_that_matches_all_of_it() {
        let list = "localhost,github.com,*.corp.example,prod-*,db*01,*vpn*";
        // (名稱, 擋下它的那一筆) / (the name, the entry that refuses it)
        for (name, by) in [
            ("localhost", Some("localhost")),
            ("LocalHost", Some("localhost")),
            ("GitHub.com", Some("github.com")),
            ("git.corp.example", Some("*.corp.example")),
            ("a.b.corp.example", Some("*.corp.example")),
            ("prod-", Some("prod-*")),
            ("prod-db", Some("prod-*")),
            ("db01", Some("db*01")),
            ("db-eu-01", Some("db*01")),
            ("vpn", Some("*vpn*")),
            ("office-vpn-2", Some("*vpn*")),
            // 只差一點的不算。/ Near misses.
            ("localhost2", None),
            ("my-github.com", None),
            ("github.com.tw", None),
            ("corp.example", None),
            ("xcorp.example", None),
            ("prod", None),
            ("preprod-db", None),
            ("db011", None),
            ("office-pi", None),
            ("", None),
        ] {
            assert_eq!(refused_by(list, name), by, "{name}");
        }
        assert_eq!(refused_by("", "localhost"), None, "an empty list refuses nothing");
        // `*` 可以是空的、也跨過 `.`：`*.example.com` 不擋 `example.com` 本身。/ A `*` may be empty and runs across `.`:
        // `*.example.com` does not refuse `example.com` itself.
        assert_eq!(refused_by("*.example.com", "example.com"), None);
        assert_eq!(refused_by("*.example.com", ".example.com"), Some("*.example.com"));
        assert_eq!(refused_by("*.example.com", "a.b.example.com"), Some("*.example.com"));
        // 手動改過的名單（大寫、換行、空白）照樣讀。/ A list edited by hand (capitals, line breaks, spaces) reads the same.
        assert_eq!(refused_by("GitHub.com\n  *.Internal ", "git.internal"), Some("*.Internal"));
        // 回溯的最壞情況也很快就有答案。/ The worst case of the backtracking walk still answers at once.
        assert_eq!(refused_by(&"*a".repeat(40), &"a".repeat(63)), Some("*a".repeat(40).as_str()));
        assert_eq!(refused_by(&format!("{}b", "*a".repeat(39)), &"a".repeat(63)), None);
    }

    #[test]
    fn a_list_is_tidied_before_it_is_saved_and_a_bad_entry_is_named() {
        for (raw, want) in [
            ("", ""),
            ("  \n ", ""),
            ("GitHub.com", "github.com"),
            ("github.com, GITHUB.COM;gitlab.com\nlocalhost  github.com", "github.com,gitlab.com,localhost"),
            ("**.corp***", "*.corp*"),
            ("prod-*  *.com", "prod-*,*.com"),
            // 空白也是分隔：這是兩筆。/ A space separates too: these are two entries.
            ("github.com, my box", "github.com,my,box"),
        ] {
            assert_eq!(normalize(raw).as_deref(), Ok(want), "{raw:?}");
        }
        for (raw, named, why) in [
            ("ok, a@b", "\"a@b\"", "may hold only"),
            ("a/b", "\"a/b\"", "may hold only"),
            ("客廳", "\"客廳\"", "may hold only"),
            ("github.com *", "\"*\"", "every name"),
            ("***", "\"***\"", "every name"),
            (&"x".repeat(81), "\"xxx", "longer than 80"),
        ] {
            let err = normalize(raw).expect_err(raw);
            assert!(err.contains(named) && err.contains(why), "{raw}: {err}");
        }
        let long = (0..400).map(|i| format!("name-{i}")).collect::<Vec<_>>().join(",");
        assert!(normalize(&long).expect_err("too long").contains("2000"));
        // 預設的名單本身是整理過的樣子，而且擋得住它列的名稱。/ The default is in its saved form and refuses what it lists.
        assert_eq!(normalize(DEFAULT).as_deref(), Ok(DEFAULT));
        for name in ["github.com", "GitLab.com", "bitbucket.org"] {
            assert_eq!(refusal(DEFAULT, name), Some(Refusal::Listed), "{name}");
        }
    }

    #[test]
    fn a_change_is_worked_out_from_the_list_as_it_is_now() {
        let s = |entries: &[&str]| entries.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        // (現在的名單, 加, 拿掉, 結果) / (the list now, added, removed, the result)
        for (list, add, remove, want) in [
            ("github.com,gitlab.com", s(&["nas.home"]), s(&[]), Ok("github.com,gitlab.com,nas.home")),
            ("github.com,gitlab.com", s(&[]), s(&["GitLab.com"]), Ok("github.com")),
            ("github.com,gitlab.com", s(&["NAS.home", "*.Corp.Example"]), s(&["github.com"]), Ok("gitlab.com,nas.home,*.corp.example")),
            // 面板以為名單只有 github.com（它沒看到 nas.home）：加一筆不會把 nas.home 蓋掉。
            // The panel believes the list is github.com alone (it never saw nas.home): adding one does not lose it.
            ("github.com,nas.home", s(&["gitlab.com"]), s(&[]), Ok("github.com,nas.home,gitlab.com")),
            // 已經在的再加、不在的拿掉：都不算錯。/ Adding what is there, removing what is not: neither is an error.
            ("github.com", s(&["github.com"]), s(&["never-there"]), Ok("github.com")),
            ("", s(&["github.com", "gitlab.com", "bitbucket.org"]), s(&[]), Ok(DEFAULT)),
            ("github.com", s(&[]), s(&["github.com"]), Ok("")),
            // 手動改壞的那一筆可以拿掉；還在的時候加別的會被點名。/ An entry spoilt by hand can be removed; while it is
            // there, adding another names it.
            ("github.com,*", s(&[]), s(&["*"]), Ok("github.com")),
            ("github.com,*", s(&["nas.home"]), s(&[]), Err("every name")),
            ("github.com", s(&["ok.example", "my@box"]), s(&[]), Err("\"my@box\"")),
        ] {
            match (changed(list, &add, &remove), want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{list} + {add:?} - {remove:?}"),
                (Err(got), Err(want)) => assert!(got.contains(want), "{list} + {add:?} - {remove:?}: {got}"),
                (got, want) => panic!("{list} + {add:?} - {remove:?}: {got:?}, wanted {want:?}"),
            }
        }
        let many: Vec<String> = (0..400).map(|i| format!("name-{i}")).collect();
        assert!(changed("github.com", &many, &[]).expect_err("too long").contains("2000"));
    }

    #[test]
    fn an_alias_is_asked_as_the_word_that_is_written() {
        let list = "github.com,*.corp.example";
        for (alias, want) in [
            ("office-pi", None),
            ("gitea.home", None),
            // 規則之前就有的通道。/ Tunnels older than the rule.
            ("10.0.0.5", Some(Also::Address)),
            ("127.0.0.1", Some(Also::Address)),
            ("42", Some(Also::Address)),
            ("1.2", Some(Also::Address)),
            ("0x1F", Some(Also::Address)),
            ("localhost", Some(Also::Localhost)),
            ("LocalHost", Some(Also::Localhost)),
            // 名單上的。/ On the list.
            ("GitHub.com", Some(Also::Listed)),
            ("git.corp.example", Some(Also::Listed)),
            // 有前綴、有帳號的就是另一個字。/ With a prefix or an account it is another word.
            ("work-github.com", None),
            ("github.com-root", None),
            ("work-10.0.0.5", None),
            ("localhost-2", None),
            // 前綴自己湊出來的。/ What a prefix makes by itself.
            ("1.2.3.4", Some(Also::Address)),
            // 名單用 `*` 時，前綴擋不掉。/ A `*` on the list still matches behind a prefix.
            ("work-git.corp.example", Some(Also::Listed)),
            // 太長的別名照樣問名單（形狀不在這裡管）。/ An alias that is too long is still asked of the list.
            (&format!("{}.corp.example", "x".repeat(70)), Some(Also::Listed)),
        ] {
            assert_eq!(also(list, alias), want, "{alias}");
        }
        assert_eq!(also("", "github.com"), None, "an empty list marks nothing");
        assert_eq!([Also::Address, Also::Localhost, Also::Listed].map(Also::code), ["address", "localhost", "listed"]);
        // 新名稱被擋的三種「還有別的意思」，別名都會被標；沒被擋的名稱不會。/ The three refusals that are about meaning
        // something else are all marked as an alias, and a name that is given is not.
        for name in ["10.0.0.5", "42", "localhost", "github.com", "office-pi", "nas.home"] {
            let refused = matches!(refusal(list, name), Some(Refusal::Listed | Refusal::Rule(crate::tunnel_name::NameProblem::Address | crate::tunnel_name::NameProblem::Digits | crate::tunnel_name::NameProblem::Localhost)));
            assert_eq!(also(list, name).is_some(), refused, "{name}");
        }
    }

    #[test]
    fn a_new_name_passes_the_rule_and_the_list() {
        use crate::tunnel_name::NameProblem;
        let list = "github.com,*.corp.example,device-*bad";
        for (name, want) in [
            ("office-pi", None),
            ("github.com", Some(Refusal::Listed)),
            ("git.corp.example", Some(Refusal::Listed)),
            // 規則先說：名單擋不擋都一樣。/ The rule speaks first, whatever the list says.
            ("42", Some(Refusal::Rule(NameProblem::Digits))),
            ("10.0.0.5", Some(Refusal::Rule(NameProblem::Address))),
            ("localhost", Some(Refusal::Rule(NameProblem::Localhost))),
            // 結尾的 `-` 會在 ssh config 的別名裡消失：規則擋在名單之前。/ A trailing `-` vanishes from the alias in
            // an ssh config: the rule stops it before the list is asked.
            ("github.com-", Some(Refusal::Rule(NameProblem::LastChar))),
            ("my box", Some(Refusal::Rule(NameProblem::Chars))),
        ] {
            assert_eq!(refusal(list, name), want, "{name}");
        }
        // 代碼：名單的是 `name_refused`，規則的是規則自己的。/ The codes: the list's is `name_refused`, a rule's is its own.
        let codes: Vec<_> = [Refusal::Listed, Refusal::Rule(NameProblem::Address), Refusal::Rule(NameProblem::LastChar), Refusal::Rule(NameProblem::Localhost)].iter().map(|r| r.code()).collect();
        assert_eq!(codes, ["name_refused", "name_address", "name_last_char", "name_localhost"]);
        assert_eq!((Refusal::Listed.message(), Refusal::Rule(NameProblem::Address).message()), (MESSAGE, NameProblem::Address.message()));
        // 主機名稱變成的名稱：沒被擋就用它；被擋就照順序試第一段、加 `device-` 的；都被擋就沒有名稱。
        // A name made from a hostname: itself when it passes; else its first label, then `device-` in front; none
        // when every try is refused.
        for (list, suggested, want) in [
            (list, "office-pi", Some("office-pi")),
            (list, "bad", Some("bad")),
            (list, "github.com", Some("github")),
            (list, "git.corp.example", Some("git")),
            ("github.com,github", "github.com", Some("device-github.com")),
            ("*.corp.example,git", "git.corp.example", Some("device-git")),
            ("nas", "nas", Some("device-nas")),
            // 第一段只有數字：整理成合規則的名稱再試。/ A first label of digits alone is made valid before it is tried.
            ("*.corp.example", "42.corp.example", Some("device-42")),
            ("bad,device-*", "bad", None),
            ("*", "anything", None),
        ] {
            assert_eq!(from_hostname(list, suggested).as_deref(), want, "{list}: {suggested}");
        }
        let long = format!("{}.corp.example", "x".repeat(50));
        assert_eq!(from_hostname(list, &long), Some("x".repeat(50)));
    }
}
