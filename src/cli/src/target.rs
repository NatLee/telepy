//! 指令列上的目標：`<tunnel>[@account]`、`<tunnel>[@account]:<path>`（cp / scp）。純函式。
//! Targets on the command line: `<tunnel>[@account]` and `<tunnel>[@account]:<path>` (cp / scp). Pure.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub tunnel: String,
    pub account: Option<String>,
}

/// 可能的讀法，依序試：整串是隧道名稱 → `<tunnel>@<account>` → `<account>@<tunnel>`（ssh 的習慣）。
/// 呼叫端拿第一個對得到隧道的。/ Possible readings, in order; the caller takes the first that names a tunnel.
pub fn candidates(raw: &str) -> Vec<Target> {
    let mut out = vec![Target { tunnel: raw.to_string(), account: None }];
    if let Some((left, right)) = raw.split_once('@') {
        if !left.is_empty() && !right.is_empty() {
            out.push(Target { tunnel: left.to_string(), account: Some(right.to_string()) });
            out.push(Target { tunnel: right.to_string(), account: Some(left.to_string()) });
        }
    }
    out
}

/// 不查隧道清單時的讀法：`<tunnel>@<account>`。/ The reading without the tunnel list: `<tunnel>@<account>`.
pub fn parse_target(raw: &str) -> Target {
    candidates(raw).into_iter().nth(1).unwrap_or_else(|| Target { tunnel: raw.to_string(), account: None })
}

/// `box@pi:/etc/hosts` → (`box@pi`, path)；本機路徑（沒有冒號、`./x`、`/x`、Windows 的 `C:\x`）→ None。
/// A remote spec → (the target text, path); a local path → None.
pub fn parse_remote(raw: &str) -> Option<(String, String)> {
    if raw.starts_with('.') || raw.starts_with('/') || raw.starts_with('~') {
        return None;
    }
    let (host, path) = raw.split_once(':')?;
    // `C:\x`、`C:/x`：一個字母的磁碟機代號。/ A Windows drive letter.
    if host.len() == 1 && host.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    // `:路徑` = 唯一看得到的那條通道（通道 token）；`resolve` 收空名稱。/ `:path` = the only tunnel in sight (a tunnel token); `resolve` takes the empty name.
    Some((host.to_string(), path.to_string()))
}

/// 經裝置到的區網主機：`[login@]host`。/ A LAN host behind the device: `[login@]host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanSide {
    pub login: Option<String>,
    pub host: String,
}

/// `box/nas`、`box@ubuntu/admin@nas` → (裝置那段, 區網主機)；沒有 `/` = 裝置本身。隧道名稱與帳號都不會有 `/`。
/// Split a target at its first `/`: the device part, then the LAN host (`[login@]host`). Tunnel names and accounts
/// never contain `/`, so a `/` always starts the LAN host.
pub fn split_lan(raw: &str) -> (String, Option<LanSide>) {
    let Some((device, rest)) = raw.split_once('/') else { return (raw.to_string(), None) };
    if device.is_empty() || rest.is_empty() {
        return (raw.to_string(), None);
    }
    let side = match rest.split_once('@') {
        Some((login, host)) if !login.is_empty() && !host.is_empty() => LanSide { login: Some(login.to_string()), host: host.to_string() },
        _ => LanSide { login: None, host: rest.to_string() },
    };
    (device.to_string(), Some(side))
}

/// `telepy ssh` 的目標：裝置本身、裝置後面要選的一台（`box/`）、或說好的那一台。
/// What `telepy ssh` is pointed at: the device itself, a host behind it still to be picked (`box/`), or a named one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshTarget {
    Device(String),
    LanPick(String),
    Lan { device: String, login: Option<String>, host: String, port: Option<u16> },
}

/// `<通道>[@帳號]` | `<通道>[@帳號]/` | `<通道>[@帳號]/[登入@]<主機>[:port]`（IPv6 加中括號）。第一個 `/` 起算是區網主機；
/// 寫不對的（少了登入或主機、多一個 `/`、中括號沒關、port 不是 1–65535）在這裡就說，不必問伺服器。跟 [`split_lan`]
/// （`cp` 用的）不一樣的地方：`box/` 是「讓我選」，而且讀得出 port。
/// `<tunnel>[@account]`, `<tunnel>[@account]/`, or `<tunnel>[@account]/[login@]<host>[:port]` (IPv6 in brackets). The
/// first `/` begins the LAN host; what is written wrongly (a missing login or host, another `/`, an unclosed bracket, a
/// port that is not 1–65535) is said here, with no server asked. Unlike [`split_lan`] (which `cp` uses), `box/` means
/// "let me pick", and a port is read.
pub fn ssh_target(raw: &str) -> Result<SshTarget, String> {
    let Some((device, rest)) = raw.split_once('/') else { return Ok(SshTarget::Device(raw.to_string())) };
    let form = ts!("<tunnel>[@account]/[login@]<host>[:port]");
    if device.is_empty() {
        return Err(tr!("'{raw}': the tunnel before the / is missing. Write it as {form}."));
    }
    if rest.is_empty() {
        return Ok(SshTarget::LanPick(device.to_string()));
    }
    if rest.contains('/') {
        return Err(tr!("'{raw}' has more than one /. Write it as {form}."));
    }
    let (login, to) = match rest.rsplit_once('@') {
        Some((login, to)) => (Some(login), to),
        None => (None, rest),
    };
    if login == Some("") {
        return Err(tr!("'{raw}': the login before the @ is missing. Write it as {form}."));
    }
    if to.is_empty() {
        return Err(tr!("'{raw}': the host after the @ is missing. Write it as {form}."));
    }
    let (host, port) = crate::forward::parse_to(to)?;
    if host.is_empty() {
        return Err(tr!("'{raw}': the host is missing. Write it as {form}."));
    }
    Ok(SshTarget::Lan { device: device.to_string(), login: login.map(str::to_string), host, port })
}

/// 這個字是不是指到一條**名稱裡有 `/`** 的通道（很舊的名稱；現在取不了）：整個字就是它、`<它>@<帳號>`、或
/// `<帳號>@<它>`，不分大小寫。`telepy ssh` 只對這種字保留原本的意思（那台裝置），其他有 `/` 的字一律是「裝置後面的
/// 主機」。**執行、選完印的那一行、Tab、`lan ls` 的提示都問這一個函式**：telepy 自己寫出來的字若會被它讀成那種通道，就
/// 不寫（照抄會連到另一台）。帳號裡的 `/` 不算：作業系統的帳號名稱沒有 `/`，為它留特例只會多出撞名。
/// Whether a word names a tunnel **with a `/` in its name** (a very old name; none can be given now): the word itself,
/// `<it>@<account>` or `<account>@<it>`, whatever the case. `telepy ssh` keeps the old meaning (that device) for such
/// a word only; any other word with a `/` is "a host behind the device". **Running, the line after a pick, Tab and
/// the hint of `lan ls` all ask this one function**: a word telepy itself writes that would be read as such a tunnel
/// is not written (copied, it would open another machine). A `/` in an account does not count: no operating system
/// has account names with one, and an exception for it only adds clashes.
pub fn names_a_slash_tunnel<'a>(word: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
    let word = word.to_lowercase();
    names.into_iter().filter(|name| name.contains('/')).map(str::to_lowercase).any(|name| word == name || word.starts_with(&format!("{name}@")) || word.ends_with(&format!("@{name}")))
}

/// [`ssh_target`] 讀得回同一個地方的寫法：`<裝置那段>/<位址>[:port]`，IPv6 加中括號。
/// The spelling [`ssh_target`] reads back as the same place: `<device part>/<address>[:port]`, IPv6 in brackets.
pub fn ssh_target_text(device: &str, address: &str, port: Option<u16>) -> String {
    let host = if address.contains(':') { format!("[{address}]") } else { address.to_string() };
    match port {
        Some(port) => format!("{device}/{host}:{port}"),
        None => format!("{device}/{host}"),
    }
}

/// 名稱是 `typed` 的那一個：一字不差的先，沒有才看只差大小寫的。/ The one whose name is `typed`: to the letter first, and only then one that differs in case.
pub(crate) fn called<'a, T>(all: &'a [T], name: impl Fn(&T) -> &str, typed: &str) -> Option<&'a T> {
    all_called(all, name, typed).first().copied()
}

/// 名稱是 `typed` 的每一個：一字不差的在前，只差大小寫的在後。/ Everyone whose name is `typed`: to the letter first, then those that differ in case.
pub(crate) fn all_called<'a, T>(all: &'a [T], name: impl Fn(&T) -> &str, typed: &str) -> Vec<&'a T> {
    let wanted = typed.to_lowercase();
    let mut those: Vec<&T> = all.iter().filter(|one| name(one).to_lowercase() == wanted).collect();
    those.sort_by_key(|one| name(one) != typed);
    those
}

/// 名稱列幾個就停：再多就請人看 `telepy ls`。/ How many names are listed before pointing at `telepy ls`.
const LISTED: usize = 8;

/// 跟打的字像的名稱，最像的在前，最多三個。/ The names like what was typed, the closest first, three at most.
pub(crate) fn alike<'a>(typed: &str, names: &[&'a str]) -> Vec<&'a str> {
    let wanted: Vec<String> = candidates(typed).into_iter().map(|c| c.tunnel.to_lowercase()).filter(|t| !t.is_empty()).collect();
    let score = |name: &str| {
        let name = name.to_lowercase();
        let one = |t: &String| {
            // 打了一部分（至少三個字）也算。/ A part of the name counts too (three letters at least).
            let part = if t.chars().count() >= 3 && name.contains(t.as_str()) { 0.8 } else { 0.0 };
            strsim::normalized_damerau_levenshtein(t, &name).max(part)
        };
        wanted.iter().map(one).fold(0.0, f64::max)
    };
    let mut scored: Vec<(f64, &str)> = names.iter().map(|n| (score(n), *n)).filter(|(s, _)| *s >= 0.6).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(3).map(|(_, n)| n).collect()
}

/// 有哪些可以用：太多就只列前幾個。/ What there is to choose from; only the first few when there are many.
pub fn listed(names: &[&str]) -> String {
    let more = names.len().saturating_sub(LISTED);
    let first = names.iter().take(LISTED).copied().collect::<Vec<_>>().join(ts!(", "));
    match (names.is_empty(), more) {
        (true, _) => ts!("(none)").into(),
        (_, 0) => first,
        _ => tr!("{first} and {more} more (telepy ls lists them)"),
    }
}

/// 打錯通道名稱時的話：說像哪幾個，再列出有哪些。只是提示，從不自己改用。
/// What is said of a tunnel name that isn't there: which ones it is like, then what there is. Only a hint; none is ever used instead.
pub fn unknown(what: &str, typed: &str, names: &[&str]) -> String {
    let near = alike(typed, names);
    let have = tr!("You can use: {}", listed(names));
    match near.split_last() {
        None => tr!("{what}. {have}"),
        Some((last, [])) => tr!("{what}. Did you mean {last}?\n  {have}"),
        Some((last, before)) => tr!("{what}. Did you mean {} or {last}?\n  {have}", before.join(ts!(", "))),
    }
}

/// `--label env=prod` 對隧道標籤：`k` 對 `k` 或 `k=任何值`，`k=v` 要完全一樣。/ Label filter matching.
pub fn label_matches(labels: &[String], want: &str) -> bool {
    labels.iter().any(|l| l == want || (!want.contains('=') && l.split_once('=').is_some_and(|(k, _)| k == want)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_of_ssh_is_a_device_a_pick_or_a_host_behind_it() {
        let lan = |device: &str, login: Option<&str>, host: &str, port: Option<u16>| Ok(SshTarget::Lan { device: device.into(), login: login.map(str::to_string), host: host.into(), port });
        for (raw, want) in [
            ("box", Ok(SshTarget::Device("box".into()))),
            ("box@pi", Ok(SshTarget::Device("box@pi".into()))),
            ("box/", Ok(SshTarget::LanPick("box".into()))),
            ("box@pi/", Ok(SshTarget::LanPick("box@pi".into()))),
            ("box/nas", lan("box", None, "nas", None)),
            ("box@pi/admin@192.168.1.9", lan("box@pi", Some("admin"), "192.168.1.9", None)),
            ("box/admin@nas:2222", lan("box", Some("admin"), "nas", Some(2222))),
            ("box/[fd00::1]:22", lan("box", None, "fd00::1", Some(22))),
            ("box/me@[fd00::1]", lan("box", Some("me"), "fd00::1", None)),
            ("box/fd00::1", lan("box", None, "fd00::1", None)),
            // 登入名稱裡的 @ 留在登入那一邊（主機不會有 @）。/ An @ inside a login stays with the login (a host has none).
            ("box/me@corp@nas", lan("box", Some("me@corp"), "nas", None)),
        ] {
            assert_eq!(ssh_target(raw), want, "{raw}");
        }
        for wrong in ["/nas", "box/admin@", "box/@nas", "box/a/b", "box/nas/", "box/[fd00::1", "box/nas:0", "box/nas:70000", "box/nas:ssh", "box/:22"] {
            assert!(ssh_target(wrong).is_err(), "{wrong}");
        }
        // 印出來的寫法讀得回同一個地方。/ What is printed reads back as the same place.
        for (address, port) in [("192.168.1.9", None), ("192.168.1.9", Some(2222)), ("fd00::1", None), ("fd00::1", Some(22))] {
            let text = ssh_target_text("box@pi", address, port);
            assert_eq!(ssh_target(&text), lan("box@pi", None, address, port), "{text}");
        }
    }

    #[test]
    fn only_a_tunnel_with_a_slash_in_its_name_keeps_a_slash_for_itself() {
        let names = ["box", "lab/nas", "Box/192.168.1.20", "box/admin"];
        for (word, is) in [
            ("lab/nas", true),
            ("LAB/NAS", true),
            ("lab/nas@pi", true),
            ("pi@lab/nas", true),
            ("box/192.168.1.20", true),
            ("box/admin@nas", true),
            ("box/nas", false),
            ("box@pi/nas", false),
            ("lab/nas2", false),
            ("xlab/nas", false),
            ("box", false),
            ("", false),
        ] {
            assert_eq!(names_a_slash_tunnel(word, names), is, "{word}");
        }
        assert!(!names_a_slash_tunnel("box/nas", ["box", "nas"]), "names without a slash never take one");
    }

    #[test]
    fn lan_hosts_follow_a_slash() {
        assert_eq!(split_lan("box"), ("box".into(), None));
        assert_eq!(split_lan("box/nas"), ("box".into(), Some(LanSide { login: None, host: "nas".into() })));
        assert_eq!(split_lan("box@ubuntu/admin@192.168.1.20"), ("box@ubuntu".into(), Some(LanSide { login: Some("admin".into()), host: "192.168.1.20".into() })));
        assert_eq!(split_lan("/x"), ("/x".into(), None));
        assert_eq!(split_lan("box/"), ("box/".into(), None));
        assert_eq!(parse_remote("box/nas:/etc/hosts"), Some(("box/nas".into(), "/etc/hosts".into())));
    }

    #[test]
    fn targets() {
        assert_eq!(parse_target("box"), Target { tunnel: "box".into(), account: None });
        assert_eq!(parse_target("box@pi"), Target { tunnel: "box".into(), account: Some("pi".into()) });
        let c = candidates("pi@box");
        assert_eq!(c.len(), 3);
        assert_eq!(c[2], Target { tunnel: "box".into(), account: Some("pi".into()) });
        assert_eq!(parse_target("@box"), Target { tunnel: "@box".into(), account: None });
        assert_eq!(parse_remote("box@pi:/etc/hosts"), Some(("box@pi".to_string(), "/etc/hosts".into())));
        assert_eq!(parse_remote("box:notes.txt"), Some(("box".to_string(), "notes.txt".into())));
        assert_eq!(parse_remote("./box:x"), None);
        assert_eq!(parse_remote("C:\\temp\\x"), None);
        assert_eq!(parse_remote("file.txt"), None);
        assert_eq!(parse_remote(":/tmp/x"), Some((String::new(), "/tmp/x".into())), "the only tunnel");
    }

    #[test]
    fn a_name_that_is_not_there_gets_the_near_ones_and_a_short_list() {
        let few = ["natlee-rpi5", "hd-dev", "機房-東京", "rpi-old"];
        let many: Vec<String> = (0..150).map(|i| format!("node-{i:03}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        for (typed, names, want) in [
            ("natle-rpi5", &few[..], "Did you mean natlee-rpi5?\n  You can use: natlee-rpi5, hd-dev, 機房-東京, rpi-old"),
            ("NATLEE-RPI5@pi", &few, "Did you mean natlee-rpi5?"),
            ("pi@hd-dv", &few, "Did you mean hd-dev?"),
            ("rpi", &few, "Did you mean natlee-rpi5 or rpi-old?"),
            ("東京", &few, "Nothing called it. You can use: natlee-rpi5"),
            ("zzz", &few, "Nothing called it. You can use: natlee-rpi5"),
            ("zzz", &[], "You can use: (none)"),
            ("node-1000", &many, "or node-"),
            ("zzz", &many, "node-006, node-007 and 142 more (telepy ls lists them)"),
        ] {
            let said = unknown("Nothing called it", typed, names);
            assert!(said.contains(want), "{typed}: {said}");
        }
    }

    #[test]
    fn labels() {
        let l = vec!["env=prod".to_string(), "edge".to_string()];
        assert!(label_matches(&l, "env=prod"));
        assert!(label_matches(&l, "env"));
        assert!(label_matches(&l, "edge"));
        assert!(!label_matches(&l, "env=dev"));
    }
}
