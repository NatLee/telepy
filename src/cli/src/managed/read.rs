//! 讀檔：照 ssh 的讀法把一個檔拆成標記區塊與手寫的名字，認出 Telepy 寫的樣子，得到每個主機的身分（`hosts_in`）。
//! Reading: a file split as ssh reads it into marked blocks and hand-written names, Telepy's form recognised, and
//! every host's identity worked out (`hosts_in`).

use super::*;
use crate::sshcfg::{self, Stanza};

// ── 讀檔：一套讀法（`tidy::lex_line`，照 OpenSSH）/ Reading: one tokeniser (`tidy::lex_line`, as OpenSSH) ──────────

/// 一個 `Host`（或 `Match`）段：名字與選項（照 ssh，同一個選項第一個值算數；值是參數用空白接起來）。
/// One `Host` (or `Match`) section: its names and options (as ssh: the first value of an option counts; a value is its
/// arguments joined by spaces).
#[derive(Debug, Clone, Default)]
pub(super) struct Section {
    pub(super) names: Vec<String>,
    pub(super) options: Vec<(String, String)>,
    /// 跳板：第一個 `ProxyJump` / `ProxyCommand`（ssh 只認先出現的那個）指到的 (host, 指定的 port)；`ProxyCommand` 不是
    /// `ssh -W … <host>` 就沒有。/ The jump: (host, an explicit port) of the first `ProxyJump` / `ProxyCommand` (ssh honours
    /// whichever comes first); none when that `ProxyCommand` isn't `ssh -W … <host>`.
    pub(super) jump: Option<(String, Option<String>)>,
    proxy_seen: bool,
    /// 那一行真的會經過的主機（[`through_of`]）：`jump` 只認 Telepy 自己寫的樣子，這個是「你手寫的區塊還經過誰」。
    /// The hosts that line really goes through ([`through_of`]): `jump` only reads the forms Telepy writes, this is
    /// "who a hand-written block still goes through".
    through: Vec<String>,
    /// 段落裡有 `Include`（Telepy 從不寫）：裡面的東西也會算進這個主機，證明不了。/ The section holds an `Include`
    /// (Telepy never writes one): what it brings in counts for this host too, so it can't be proven.
    includes: bool,
    /// 每一行的關鍵字（小寫、照順序、重複的也在）。/ Every line's keyword (lowercase, in order, repeats included).
    keys: Vec<String>,
    /// 每個選項（第一次出現的那行）有幾個參數：引號裡的空白不算分隔（`User "John Doe"` 是一個）。/ How many arguments
    /// each option (its first line) has: a space inside quotes doesn't split (`User "John Doe"` is one).
    arity: Vec<(String, usize)>,
}

/// 一個完整的 Telepy 標記區塊。/ A complete Telepy-marked block.
#[derive(Debug, Clone)]
pub(super) struct Block {
    pub(super) name: String,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) sections: Vec<Section>,
    /// 第一個 `Host` 之前就有選項（ssh 會把它們算進前一段）：Telepy 從不這樣寫。/ Options before the first `Host`
    /// (ssh counts them in the section before): Telepy never writes that.
    pub(super) stray: bool,
}

/// 一個檔在 ssh 眼中的樣子：完整的標記區塊、區塊外手寫的 `Host` 名字。沒有結尾標記的區塊照手寫的算。
/// A file as ssh sees it: the complete marked blocks and the hand-written `Host` names outside them. A block without
/// its closing marker counts as hand-written.
pub(super) struct View {
    pub(super) blocks: Vec<Block>,
    pub(super) hand: Vec<String>,
}

/// `ProxyJump` 的一跳：`[ssh://][user@]host[:port]`（`[v6]:port` 也行）→ (host, port)。/ One `ProxyJump` hop:
/// `[ssh://][user@]host[:port]` (`[v6]:port` too) → (host, port).
fn hop(hop: &str) -> (String, Option<String>) {
    // `ssh://user@host:port/`：網址的路徑不算 host。/ `ssh://user@host:port/`: a URL's path is not the host.
    let h = hop.strip_prefix("ssh://").map_or(hop, |r| r.split('/').next().unwrap_or(r));
    let h = h.rsplit_once('@').map_or(h, |(_, h)| h);
    if let Some(rest) = h.strip_prefix('[') {
        let (host, after) = rest.split_once(']').unwrap_or((rest, ""));
        return (host.to_string(), after.strip_prefix(':').map(str::to_string));
    }
    match h.split_once(':') {
        Some((host, port)) => (host.to_string(), Some(port.to_string())),
        None => (h.to_string(), None),
    }
}

/// 一行用到的主機（引用）。/ The hosts a line uses (references).
fn refs_of(key: &str, args: &[String]) -> Vec<String> {
    // 只有跳板會「用到」另一個 Host：ProxyJump 的每一跳、ProxyCommand 的每個參數（腳本也算）。HostKeyAlias 之類只是
    // 名字一樣的值，不是引用。/ Only proxies use another Host: each ProxyJump hop, every ProxyCommand argument (scripts
    // too). A HostKeyAlias and the like merely holds the same text; it is no reference.
    match key {
        "proxyjump" => args.join(",").split(',').filter(|h| !h.is_empty()).map(|h| hop(h).0).collect(),
        "proxycommand" => args.iter().flat_map(|a| [a.clone(), a.rsplit_once('@').map(|(_, h)| h.to_string()).unwrap_or_default()]).filter(|a| !a.is_empty()).collect(),
        _ => Vec::new(),
    }
}

/// `ssh` 後面要跟一個值的選項（`ssh(1)` 的 synopsis；網頁的移除指令用同一串，`lib/sshConfig.ts` `SSH_FLAGS_WITH_VALUE`）。
/// ssh's options that take a value (the synopsis of `ssh(1)`; the web's removal commands use the same string,
/// `lib/sshConfig.ts` `SSH_FLAGS_WITH_VALUE`).
const SSH_FLAGS_WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// 一行 `ProxyJump` / `ProxyCommand` 真的會經過的主機（[`refs_of`] 是「可能提到的每個字」，給「這個名字能不能用」保守地
/// 算；這個要說給人聽，不能把帳號或選項的值當成主機）：
/// - `ProxyJump`：每一跳；`none` 不是主機。
/// - `ProxyCommand`：只有跑 `ssh` 的才看；目的地 = 第一個不是選項、也不是選項的值的字，另外加上 `-J` 的每一跳。
///   `ssh -l pi …` 的 `pi`、載具的 `--prefer ssh` 都不是主機，裝置剛好叫那個字也不算。
///
/// The hosts a `ProxyJump` / `ProxyCommand` line really goes through ([`refs_of`] is "every word it may mention", a
/// careful answer to "is this name free"; this one is said to a person and must not take an account or an option's
/// value for a host):
/// - `ProxyJump`: every hop; `none` is no host.
/// - `ProxyCommand`: only one that runs `ssh`; its destination = the first word that is neither an option nor an
///   option's value, plus every hop of `-J`. The `pi` of `ssh -l pi …` and a carrier's `--prefer ssh` are no hosts,
///   also when a device happens to be called that.
fn through_of(key: &str, args: &[String]) -> Vec<String> {
    let hops = |v: &str| v.split(',').filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("none")).map(|h| hop(h).0).collect::<Vec<_>>();
    if key == "proxyjump" {
        return args.iter().flat_map(|a| hops(a)).collect();
    }
    let Some((program, rest)) = args.split_first() else { return Vec::new() };
    if !matches!(program.rsplit(['/', '\\']).next(), Some("ssh" | "ssh.exe")) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix('-') else {
            out.push(hop(word).0);
            break;
        };
        if flag.len() == 1 && SSH_FLAGS_WITH_VALUE.contains(flag) {
            let value = words.next();
            if flag == "J" {
                out.extend(value.into_iter().flat_map(|v| hops(v)));
            }
        } else if let Some(joined) = flag.strip_prefix('J') {
            out.extend(hops(joined));
        }
    }
    out
}

/// 一段是不是 Telepy 寫的樣子：只有後端會產生的那幾個關鍵字（`sshcfg::CLIENT_CONFIG_KEYWORDS`，伺服器那一跳再加
/// `ServerAliveInterval`），每個一次。多一行你自己的設定（`IdentityFile`、`LocalForward`…）就是改過了：證明不了，整塊
/// 不碰，你加的不會被換掉。/ Whether a section looks like Telepy's: only the keywords the backend generates
/// (`sshcfg::CLIENT_CONFIG_KEYWORDS`, plus `ServerAliveInterval` on the server hop), each once. One line of your own
/// (`IdentityFile`, `LocalForward`…) means it was edited: unproven, the block is left alone and what you added stays.
/// 伺服器那一跳的 `ProxyCommand` 是不是 Telepy 寫的那三種之一（逐個參數比，不是找字串）：
/// - CLI：`<telepy> _carrier --url <u> [--tcp <t> --prefer ssh] --server <s>`（舊版的 `--fallback <x>` 也算）；
/// - 網頁：`<…/telepy-carrier[.exe]> [--tcp <t>] <ws(s)://…>`；
/// - 更舊的：`python3 <…/telepy-ws.py> [--tcp <t>] <ws(s)://…>`。
///
/// 包了一層自己的腳本就不是。/ Whether the server hop's `ProxyCommand` is one of the three Telepy writes (compared
/// argument by argument, not by searching text): the CLI's `_carrier`, the web's `telepy-carrier`, the older
/// `telepy-ws.py`. A wrapper script of your own is not.
pub(super) fn carrier_form(args: &[&str]) -> bool {
    let base = |a: &str| a.rsplit(['/', '\\']).next().unwrap_or(a).to_string();
    let ws = |a: &str| a.starts_with("ws://") || a.starts_with("wss://");
    let flags_ok = |rest: &[&str], allowed: &[&str]| rest.chunks(2).all(|c| matches!(c, [k, _] if allowed.contains(k)));
    match args {
        [exe, "_carrier", rest @ ..] if matches!(base(exe).as_str(), "telepy" | "telepy.exe") => {
            rest.len() % 2 == 0 && flags_ok(rest, &["--url", "--tcp", "--prefer", "--server", "--fallback"]) && rest.contains(&"--url")
        }
        [exe, rest @ ..] if matches!(base(exe).as_str(), "telepy-carrier" | "telepy-carrier.exe") => match rest {
            [url] => ws(url),
            ["--tcp", _, url] => ws(url),
            _ => false,
        },
        [py, script, rest @ ..] if matches!(*py, "python3" | "python") && base(script) == "telepy-ws.py" => match rest {
            [url] => ws(url),
            ["--tcp", _, url] => ws(url),
            _ => false,
        },
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Device,
    Shared,
    Gateway,
}

pub(super) fn telepy_form(x: &Section, part: Part) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let keys_ok = x.keys.iter().all(|k| {
        let listed = sshcfg::CLIENT_CONFIG_KEYWORDS.iter().any(|w| w.eq_ignore_ascii_case(k)) || (part == Part::Gateway && k == "serveraliveinterval");
        let ok = listed && !seen.contains(&k.as_str());
        seen.push(k);
        ok
    });
    // ProxyCommand：裝置與 shared 只會是 `ssh -W %h:%p <host>`（`jump` 已經讀出來了），伺服器那一跳只會是 telepy 的
    // 載具。/ ProxyCommand: devices and shared blocks only ever have `ssh -W %h:%p <host>` (already read as `jump`), the
    // server hop only telepy's carrier.
    let proxy = option(&x.options, "ProxyCommand");
    let proxy_ok = match (part, proxy) {
        (_, None) => true,
        (Part::Gateway, Some(p)) => carrier_form(&p.split_whitespace().collect::<Vec<_>>()),
        (_, Some(_)) => x.jump.is_some(),
    };
    // 值也要是 Telepy 寫的樣子：除了 ProxyCommand，每個值都是一個字；固定的那幾個就是那個值。/ The values must look
    // like Telepy's too: apart from ProxyCommand every value is one word, and the fixed ones hold exactly that value.
    let one = |k: &str| x.arity.iter().find(|(a, _)| a == k).is_some_and(|(_, n)| *n == 1);
    let values_ok = x.options.iter().filter(|(k, _)| k != "proxycommand").all(|(k, v)| {
        one(k)
            && match k.as_str() {
                "compression" => v == "yes",
                "userknownhostsfile" => v == LAPTOP_KNOWN_HOSTS,
                // 裝置只會是 yes / accept-new，伺服器那一跳只會是 yes / no。/ A device only ever has yes / accept-new, the
                // server hop yes / no.
                "stricthostkeychecking" => matches!((part, v.as_str()), (Part::Gateway, "yes" | "no") | (Part::Device | Part::Shared, "yes" | "accept-new")),
                "port" => v.chars().all(|c| c.is_ascii_digit()),
                "serveraliveinterval" => v == "30",
                "user" if part == Part::Gateway => v == "telepy",
                _ => true,
            }
    });
    !x.includes && keys_ok && proxy_ok && values_ok
}

/// 產生的區塊裡 known_hosts 的路徑（後端的 `LAPTOP_KNOWN_HOSTS`）。/ The known_hosts path the generated blocks use
/// (the backend's `LAPTOP_KNOWN_HOSTS`).
const LAPTOP_KNOWN_HOSTS: &str = "~/.ssh/telepy_known_hosts";

pub(super) fn sections(lines: &[&str]) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for raw in lines {
        let Some(Some((key, args))) = crate::tidy::lex_line(raw) else { continue };
        if key == "host" || key == "match" {
            out.push(Section { names: if key == "host" { args } else { Vec::new() }, ..Default::default() });
            continue;
        }
        let Some(cur) = out.last_mut() else { continue };
        cur.keys.push(key.clone());
        if key == "include" {
            cur.includes = true;
        }
        if (key == "proxyjump" || key == "proxycommand") && !cur.proxy_seen {
            cur.proxy_seen = true;
            cur.through = through_of(&key, &args);
            // 只認 Telepy 自己寫的那兩種：一跳的 `ProxyJump`，或一字不差的 `ProxyCommand ssh -W %h:%p <host>`。多跳、
            // 多了選項的 ssh（`-p`、`-J`…）實際走哪裡就不一定是那個區塊——證明不了。/ Only the two forms Telepy writes: a
            // one-hop `ProxyJump`, or exactly `ProxyCommand ssh -W %h:%p <host>`. Several hops, or ssh with more options
            // (`-p`, `-J`…), may really go elsewhere — unproven.
            cur.jump = if key == "proxyjump" {
                let hops: Vec<&str> = args.iter().flat_map(|a| a.split(',')).filter(|h| !h.is_empty()).collect();
                match hops.as_slice() {
                    [one] if !one.eq_ignore_ascii_case("none") => Some(hop(one)),
                    _ => None,
                }
            } else {
                match args.as_slice() {
                    [ssh, w, target, host] if ssh == "ssh" && w == "-W" && target == "%h:%p" => Some((host.clone(), None)),
                    _ => None,
                }
            };
        }
        if !cur.options.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) {
            cur.arity.push((key.clone(), args.len()));
            cur.options.push((key, args.join(" ")));
        }
    }
    out
}

pub(super) fn view(text: &str) -> View {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare = |i: usize| lines.get(i).map(|l| l.trim_end_matches(['\n', '\r'])).unwrap_or_default();
    let mut blocks = Vec::new();
    let mut inside = vec![false; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if let Some(name) = bare(i).strip_prefix("# >>> telepy ").and_then(|r| r.strip_suffix(" >>>")) {
            let close = format!("# <<< telepy {name} <<<");
            let end = (i.saturating_add(1)..lines.len()).take_while(|j| !bare(*j).starts_with("# >>> telepy ")).find(|j| bare(*j) == close);
            if let Some(end) = end {
                let body: Vec<&str> = lines.get(i.saturating_add(1)..end).unwrap_or_default().to_vec();
                let stray = body.iter().map(|l| crate::tidy::lex_line(l)).take_while(|l| !matches!(l, Some(Some((k, _))) if k == "host" || k == "match")).any(|l| !matches!(l, Some(None)));
                blocks.push(Block { name: name.to_string(), start: i, end, sections: sections(&body), stray });
                for slot in inside.iter_mut().take(end.saturating_add(1)).skip(i) {
                    *slot = true;
                }
                i = end.saturating_add(1);
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    let outside: Vec<&str> = lines.iter().zip(&inside).filter(|(_, x)| !**x).map(|(l, _)| *l).collect();
    let mut hand: Vec<String> = Vec::new();
    for n in sections(&outside).into_iter().flat_map(|s| s.names) {
        if !hand.contains(&n) {
            hand.push(n);
        }
    }
    View { blocks, hand }
}

/// 一段文字裡（`skip` 那些行以外）提到的主機。/ The hosts a text names, outside the `skip` line ranges.
pub(super) fn named_in(text: &str, skip: &[(usize, usize)]) -> Vec<String> {
    text.split_inclusive('\n')
        .enumerate()
        .filter(|(i, _)| !skip.iter().any(|(a, z)| i >= a && i <= z))
        .filter_map(|(_, l)| crate::tidy::lex_line(l).flatten())
        .flat_map(|(k, a)| if k == "host" || k == "match" { Vec::new() } else { refs_of(&k, &a) })
        .collect()
}

/// 一段文字用到（引用）的每個主機名字：`ProxyJump` / `ProxyCommand` 的參數。被引用的名字不能拿去用——引用它的人會改走
/// 那個新區塊。/ Every host name a text uses (references): `ProxyJump` / `ProxyCommand` arguments. A referenced name is
/// not free — whoever references it would start using the new block.
pub fn references(text: &str) -> Vec<String> {
    named_in(text, &[])
}

/// 名稱拿掉之後還經過它的主機：(那一段的 `Host` 名稱, 經過的名稱)。`had` = 這台伺服器的裝置之前用的名稱，`after` =
/// 這次寫完後 ssh 會讀的每個檔。寫完後還有 `Host` 叫這個名稱的（改名後被別台接手、你自己寫的同名）不算——那個名稱在檔裡
/// 還有意思。手寫的區塊（網路頁貼的區網主機就是）Telepy 從不改，所以至少說出是哪些。
/// The hosts that still go through a name once it is gone: (that section's `Host` names, the name). `had` = the names
/// this server's devices went by before, `after` = every file ssh reads once this is written. A name some `Host` still
/// carries afterwards (taken over by another device after a rename, one you wrote yourself) does not count: the name
/// still means something in the files. Telepy never edits a hand-written block (a LAN host pasted from the Network
/// page is one), so it at least says which.
pub fn left_jumping(had: &[String], after: &[String]) -> Vec<(String, String)> {
    let all: Vec<Section> = after.iter().flat_map(|t| sections(&t.split_inclusive('\n').collect::<Vec<_>>())).collect();
    let gone: Vec<&String> = had.iter().filter(|n| !all.iter().any(|s| s.names.contains(n))).collect();
    let mut out: Vec<(String, String)> = Vec::new();
    for s in all.iter().filter(|s| !s.names.is_empty()) {
        for g in gone.iter().filter(|g| s.through.contains(g)) {
            let pair = (s.names.join(" "), (*g).clone());
            if !out.contains(&pair) {
                out.push(pair);
            }
        }
    }
    out
}

pub(super) fn endpoint_of(options: &[(String, String)]) -> (String, String) {
    (option(options, "HostName").unwrap_or_default().to_string(), option(options, "Port").unwrap_or("22").to_string())
}

/// 這台伺服器的 SSH 端點：伺服器區塊的 `HostName` 與 `Port`。/ This server's SSH endpoint: the server block's
/// `HostName` and `Port`.
pub fn endpoint(gateway: &Stanza) -> (String, String) {
    endpoint_of(&gateway.options)
}

/// 一個檔裡的主機與它們的身分（見 `mod.rs` 的模型）。`endpoint` = 這台伺服器的 SSH 端點；不知道就什麼都證明不了（全部算其他）。
/// `foreign` = 別人的檔（另一個人的 telepy.d 檔、你自己 Include 的檔）：全部算其他。
/// The hosts of one file and their identities (see the model in `mod.rs`). `endpoint` = this server's SSH endpoint; unknown, nothing
/// can be proven (all other). `foreign` = someone else's file (another person's telepy.d file, a file you include
/// yourself): all other.
pub fn hosts_in(file: usize, text: &str, server: &str, endpoint: Option<&(String, String)>, foreign: bool) -> Vec<Host> {
    let v = view(text);
    let single = |b: &Block, part: Part| !b.stray && matches!(b.sections.as_slice(), [s] if s.names == [b.name.clone()] && telepy_form(s, part));
    let gateway_ok = |name: &str| {
        v.blocks.iter().filter(|b| b.name == name && single(b, Part::Gateway)).any(|b| endpoint.is_some_and(|e| b.sections.first().is_some_and(|s| endpoint_of(&s.options) == *e)))
    };
    let mut out: Vec<Host> = Vec::new();
    let mut gateways: Vec<String> = Vec::new();
    for b in v.blocks.iter().filter(|b| !b.name.contains(' ')) {
        let proven = if foreign || server.is_empty() || !single(b, Part::Device) {
            None
        } else {
            // 裝置的選項：自己的，再加上列了它的 `shared` 區塊的（網頁的精簡格式）。/ A device's options: its own, then
            // those of a `shared` block listing it (the web's compact form).
            let mut own = b.sections.first().cloned().unwrap_or_default();
            // 只借它自己那台伺服器的 `shared` 區塊：自己有跳板就是 `shared <跳板>`；自己沒有，列了它的 shared 只能有
            // 一個，多於一個就證明不了。/ Borrow only from its own server's `shared` block: with a jump of its own that is
            // `shared <jump>`; without one, exactly one shared block may list it, more = unproven.
            let listing: Vec<&Block> = v.blocks.iter().filter(|s| s.name.starts_with("shared ") && s.sections.iter().any(|x| x.names.contains(&b.name))).collect();
            let chosen: Option<&Block> = match &own.jump {
                Some((j, _)) => listing.iter().copied().find(|s| s.name == format!("shared {j}")),
                None if listing.len() == 1 => listing.first().copied(),
                None => None,
            };
            // 借來的 shared 區塊也要是 Telepy 寫的樣子（沒有 Include、沒有多出來的行）。/ A borrowed shared block must
            // look like Telepy's too (no Include, no stray lines).
            // 列了它的每一個 shared 區塊都要是 Telepy 的樣子（移除時每一個都會動到）。/ Every shared block listing it must
            // look like Telepy's (removal touches each of them).
            let clean = listing.iter().all(|sh| !sh.stray && sh.sections.iter().all(|x| telepy_form(x, Part::Shared)));
            if let Some(sh) = chosen.filter(|_| clean) {
                for x in sh.sections.iter().filter(|x| x.names.contains(&b.name)) {
                    for (k, val) in &x.options {
                        if !own.options.iter().any(|(y, _)| y == k) {
                            own.options.push((k.clone(), val.clone()));
                        }
                    }
                    if !own.proxy_seen {
                        own.proxy_seen = x.proxy_seen;
                        own.jump = x.jump.clone();
                    }
                }
            }
            let port_ok = |p: &Option<String>| p.as_ref().is_none_or(|p| endpoint.is_some_and(|e| e.1 == *p));
            match (tunnel_in(&own.options, server), &own.jump) {
                (Some(tunnel), Some((j, port))) if clean && gateway_ok(j) && port_ok(port) => Some((tunnel, option(&own.options, "User").map(unquote), j.clone())),
                _ => None,
            }
        };
        match proven {
            Some((tunnel, user, via)) => {
                if !gateways.contains(&via) {
                    gateways.push(via.clone());
                }
                out.push(Host { file, alias: b.name.clone(), role: Role::Device { tunnel, user }, block: Some((b.start, b.end)), via: Some(via), jump: None });
            }
            // 證明不了：區塊裡每個名字都算其他（塞了別的 Host 的也一樣佔著那些名字）。/ Unproven: every name in the
            // block is other (a block stuffed with another Host holds those names too).
            None => {
                // 跳板：自己的，或列了它的 shared 區塊的。/ The jump: its own, or a listing shared block's.
                let shared_jump = v.blocks.iter().filter(|s| s.name.starts_with("shared ")).flat_map(|s| s.sections.iter()).filter(|s| s.names.contains(&b.name)).find_map(|s| s.jump.clone());
                for x in &b.sections {
                    for n in &x.names {
                        let jump = x.jump.clone().or_else(|| shared_jump.clone()).map(|(j, _)| j);
                        out.push(Host { file, alias: n.clone(), role: Role::Other, block: Some((b.start, b.end)), via: None, jump });
                    }
                }
            }
        }
    }
    for h in out.iter_mut().filter(|h| h.role == Role::Other && gateways.contains(&h.alias)) {
        h.role = Role::Gateway;
    }
    // `shared` 區塊列的名字：不是這個區塊自己那台伺服器的裝置的（沒有自己的區塊、或屬於別台），ssh 一樣讀得到，
    // 佔著名字。/ Names a `shared` block lists that aren't devices of that block's own server (no block of their own,
    // or another server's): ssh reads them all the same, so they hold their names.
    for b in v.blocks.iter().filter(|b| b.name.starts_with("shared ")) {
        let owner = b.name.trim_start_matches("shared ");
        for n in b.sections.iter().flat_map(|x| x.names.iter()) {
            let its_own = out.iter().any(|h| h.alias == *n && h.via.as_deref() == Some(owner));
            if !its_own {
                out.push(Host { file, alias: n.clone(), role: Role::Other, block: None, via: None, jump: None });
            }
        }
    }
    // 其他標記區塊（`include …` 之類）裡被塞進去的 Host 一樣佔名。/ A Host slipped into any other marked block
    // (`include …` and the like) holds its name all the same.
    for n in v.blocks.iter().filter(|b| b.name.contains(' ') && !b.name.starts_with("shared ")).flat_map(|b| b.sections.iter()).flat_map(|x| x.names.iter()) {
        out.push(Host { file, alias: n.clone(), role: Role::Other, block: None, via: None, jump: None });
    }
    for n in v.hand {
        out.push(Host { file, alias: n, role: Role::Other, block: None, via: None, jump: None });
    }
    out
}
