//! 測試：檔頭與摘要、讀檔與身分、規劃的規則（含量過的 ssh 行為）、區塊的修改、`Include`。
//! Tests: the header and digest, reading and identities, the plan's rules (with the measured ssh behaviour), block
//! edits, the `Include`.

use super::*;
use crate::sshcfg::{self, Stanza};


fn st(alias: &str, opts: &[(&str, &str)]) -> Stanza {
    Stanza { alias: alias.into(), options: opts.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}

fn header() -> Header {
    let mut h = Header::new("https://telepy.example.com", 3, "alice", "auto");
    h.alias = "srv".into();
    h.all = true;
    h.tunnels = vec![
        Entry { id: 42, name: "office-pi".into(), accounts: Accounts::All },
        Entry { id: 43, name: "old box\twith\nlines".into(), accounts: Accounts::Ids(vec![7, 8]) },
    ];
    h.excluded = vec![(44, "lab".into())];
    h
}

/// 一個標記的裝置區塊。/ A marked device block.
fn dev(alias: &str, via: &str, key: &str, user: &str) -> String {
    format!("# >>> telepy {alias} >>>\nHost {alias}\n    User {user}\n    HostKeyAlias {key}\n    ProxyCommand ssh -W %h:%p {via}\n# <<< telepy {alias} <<<\n")
}

fn gw(alias: &str) -> String {
    format!("# >>> telepy {alias} >>>\nHost {alias}\n    HostName h\n    HostKeyAlias telepy-h-22\n# <<< telepy {alias} <<<\n")
}

fn want(alias: &str, tunnel: i64, user: &str) -> Want {
    Want { alias: alias.into(), tunnel, user: Some(user.into()) }
}

/// 檔 0 = 新檔，1 = ~/.ssh/config，2 = telepy.conf，3 = 別人的 telepy.d 檔。/ File 0 = the new one, 1 =
/// ~/.ssh/config, 2 = telepy.conf, 3 = another person's telepy.d file.
fn ep() -> (String, String) {
    ("h".into(), "22".into())
}

fn state(files: &[&str]) -> Vec<Host> {
    files.iter().enumerate().flat_map(|(i, t)| hosts_in(i, t, "srv", Some(&ep()), i == 3)).collect()
}

/// 套用之後檔 `file` 的內容。/ File `file` after applying.
fn applied(files: &[&str], hosts: &[Host], remove: &[usize], file: usize) -> String {
    let texts: Vec<String> = files.iter().map(|t| t.to_string()).collect();
    apply(&texts, 0, hosts, remove, Some(&ep())).get(file).cloned().unwrap_or_default()
}

fn removed(hosts: &[Host], p: &Plan) -> Vec<(usize, String)> {
    p.remove.iter().filter_map(|i| hosts.get(*i)).map(|h| (h.file, h.alias.clone())).collect()
}

#[test]
fn a_file_reads_back_as_written_and_an_edit_is_seen() {
    let text = render(&header(), "# >>> telepy x >>>\nHost x\n    User pi\n# <<< telepy x <<<\n");
    let p = parse(&text).unwrap();
    assert!(p.intact, "{text}");
    assert_eq!(p.header.alias, "srv");
    assert_eq!(p.header.tunnels[1].name, "old box with lines", "a name is one line in the header");
    assert_eq!(p.header.tunnels[1].accounts, Accounts::Ids(vec![7, 8]));
    assert_eq!(p.header.excluded, vec![(44, "lab".to_string())]);
    assert_eq!((p.header.user_id, p.header.username.as_str(), p.header.via.as_str(), p.header.all), (3, "alice", "auto", true));
    assert!(p.body.starts_with("# >>> telepy x >>>"));
    assert_eq!(render(&p.header, &p.body), text, "render ∘ parse is stable");
    assert!(!parse(&text.replace("User pi", "User root")).unwrap().intact);
    assert!(!parse(&text.replace("scope all", "scope tunnels")).unwrap().intact);
    assert!(parse(&text.replace('\n', "\r\n")).unwrap().intact, "CRLF line ends don't count as an edit");
    assert!(!parse(&without_digest(&text).0).unwrap().intact);
    assert!(parse(&reseal(&text.replace("User pi", "User root"))).unwrap().intact);
}

#[test]
fn files_this_cannot_take_are_named() {
    assert_eq!(parse("Host x\n    User me\n"), Err(Unreadable::NotManaged));
    assert_eq!(parse("# telepy-managed v2\n# server s\n\nHost x\n"), Err(Unreadable::Newer("v2".into())));
    assert_eq!(parse("# telepy-managed v1\n# user 1 a\n\n"), Err(Unreadable::Broken("no server line")));
    assert!(matches!(parse("# telepy-managed v1\n# server s\n# user x a\n# via auto\n# scope all\n\n"), Err(Unreadable::Broken(_))));
}

#[test]
fn names_and_tags() {
    let a = file_name("https://telepy.example.com", 3);
    assert!(a.starts_with("telepy.example.com-") && a.ends_with(".conf") && a.len() == "telepy.example.com-".len() + 8 + 5, "{a}");
    assert_ne!(a, file_name("https://telepy.example.com", 4), "another person, another file");
    assert_ne!(a, file_name("http://telepy.example.com", 3));
    assert!(file_name("http://127.0.0.1:8000/", 1).starts_with("127.0.0.1-8000-"));
    assert!(file_name("://", 1).starts_with("telepy-"));
    assert_eq!(gateway_alias("telepy-h-22", "https://h", 1), format!("telepy-h-22-{}", tag("https://h", 1)));
    assert_eq!(Accounts::Ids(vec![7, 8]).query(), "?username_ids=7,8");
    assert_eq!(Accounts::All.query(), "");
    assert_eq!(Accounts::Ids(vec![]).query(), "", "an empty list is never sent");
}

#[test]
fn identities_come_from_the_host_key_alias_and_the_marker() {
    let text = format!(
        "{}{}{}{}Host hand\n    HostKeyAlias srv-device-9\n",
        gw("srv"),
        dev("pi", "srv", "srv-device-1", "pi"),
        dev("far", "other", "other-device-1", "pi"),
        dev("old", "srv", "", "pi").replace("    HostKeyAlias \n", "")
    );
    let roles: Vec<(String, Role)> = hosts_in(1, &text, "srv", Some(&ep()), false).into_iter().map(|h| (h.alias, h.role)).collect();
    assert_eq!(
        roles,
        vec![
            ("srv".into(), Role::Gateway),
            ("pi".into(), Role::Device { tunnel: 1, user: Some("pi".into()) }),
            ("far".into(), Role::Other),
            ("old".into(), Role::Other),
            ("hand".into(), Role::Other),
        ],
        "a copied block without the marker, another server's and an unproven one are all other"
    );
    // 網域本身含 -device-：伺服器 telepy-lab-device-22 的裝置 telepy-lab-device-22-device-5。/ A domain holding
    // -device-: server telepy-lab-device-22, its device telepy-lab-device-22-device-5.
    let s = "telepy-lab-device-22";
    let lab = format!("{}{}", gw(s).replace("telepy-h-22", s), dev("box", s, &format!("{s}-device-5"), "pi"));
    let roles: Vec<Role> = hosts_in(1, &lab, s, Some(&ep()), false).into_iter().map(|h| h.role).collect();
    assert_eq!(roles, vec![Role::Gateway, Role::Device { tunnel: 5, user: Some("pi".into()) }]);
    // 網頁的精簡格式：User 與 ProxyCommand 在 shared 區塊。/ The web's compact form: User and ProxyCommand in the shared block.
    let compact = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy shared srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n# <<< telepy pi <<<\n";
    let roles: Vec<Role> = hosts_in(1, &format!("{}{compact}", gw("srv")), "srv", Some(&ep()), false).into_iter().map(|h| h.role).collect();
    assert_eq!(roles, vec![Role::Gateway, Role::Device { tunnel: 1, user: Some("pi".into()) }, Role::Other], "nas, listed only by the shared block, holds its name");
    // 別人的檔：全部是其他。/ Another person's file: all other.
    assert!(hosts_in(3, &text, "srv", Some(&ep()), true).iter().all(|h| h.role == Role::Other));
    // 另一個 SSH 端點的伺服器（同一個 S）：它的裝置不是我們的。/ A server on another SSH endpoint (the same S): its
    // devices are not ours.
    let elsewhere = format!("{}{pi}", gw("srv").replace("HostName h", "HostName other-host"), pi = dev("pi", "srv", "srv-device-1", "pi"));
    assert!(hosts_in(1, &elsewhere, "srv", Some(&ep()), false).iter().all(|h| h.role == Role::Other));
    // 標記區塊裡多塞了一個手寫的 Host：整塊算其他。/ A marked block with a hand-written Host added: all of it is other.
    let stuffed = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi").replace("# <<< telepy pi <<<", "Host work\n    User me\n# <<< telepy pi <<<"));
    assert_eq!(hosts_in(1, &stuffed, "srv", Some(&ep()), false).iter().find(|h| h.alias == "pi").map(|h| h.role.clone()), Some(Role::Other));
    // 別台伺服器的伺服器區塊，HostKeyAlias 剛好像 S-device-2222：它不跳，不是裝置。/ Another server's server block
    // whose HostKeyAlias happens to read S-device-2222: it doesn't jump, so it is no device.
    let lookalike = "# >>> telepy x >>>\nHost x\n    HostName h\n    HostKeyAlias srv-device-2222\n# <<< telepy x <<<\n";
    assert_eq!(hosts_in(1, lookalike, "srv", Some(&ep()), false).first().map(|h| h.role.clone()), Some(Role::Other));
}

/// 每一列：(說明, 檔案, 想要的, 選擇, 預期的 skip, 預期拿掉的)。前幾輪審查找到的情況都在這裡。
/// Each row: (what, files, wanted, choice, expected skips, expected removals). The cases earlier reviews found are here.
#[test]
fn the_plan_follows_one_set_of_rules() {
    let g = gw("srv");
    let pi1 = dev("pi", "srv", "srv-device-1", "pi");
    type Row<'a> = (&'a str, Vec<String>, Vec<Want>, Older, Vec<Option<Skip>>, Vec<(usize, &'a str)>);
    let rows: Vec<Row> = vec![
        ("replace: the same identity goes", vec![String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Replace, vec![None], vec![(1, "pi")]),
        ("keep: the older host keeps its name", vec![String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Keep, vec![Some(Skip::Older)], vec![]),
        ("delete: every older host of S goes", vec![String::new(), format!("{g}{pi1}{}", dev("vm", "srv", "srv-device-7", "x"))], vec![want("pi", 1, "pi")], Older::Delete, vec![None], vec![(1, "pi"), (1, "vm")]),
        (
            "same name, another tunnel: not a replacement",
            vec![String::new(), format!("{g}{}", dev("nas-root", "srv", "srv-device-2", "root"))],
            vec![want("nas-root", 1, "root")],
            Older::Replace,
            vec![Some(Skip::Older)],
            vec![],
        ),
        (
            "one name in two files for two tunnels: nothing is lost",
            vec![String::new(), format!("{g}{}", dev("box", "srv", "srv-device-2", "pi")), format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"))],
            vec![want("box", 1, "pi")],
            Older::Replace,
            vec![Some(Skip::Older)],
            vec![],
        ),
        (
            "a replacement whose name stays held: the older one stays too",
            vec![String::new(), format!("{g}{}{}", dev("box", "srv", "srv-device-1", "pi"), dev("box-pi", "srv", "srv-device-2", "pi"))],
            vec![want("box-pi", 1, "pi")],
            Older::Replace,
            vec![Some(Skip::Older)],
            vec![],
        ),
        (
            "a rename: the older name goes once the new one is written",
            vec![String::new(), format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"))],
            vec![want("box-pi", 1, "pi")],
            Older::Replace,
            vec![None],
            vec![(1, "box")],
        ),
        ("a hand-written Host takes the name", vec![String::new(), "Host='pi'\n    User me\n".into()], vec![want("pi", 1, "pi")], Older::Replace, vec![Some(Skip::Taken)], vec![]),
        (
            "another server's block of the same name: taken, never removed",
            vec![String::new(), format!("{g}{}", dev("pi", "other", "other-device-9", "pi"))],
            vec![want("pi", 1, "pi")],
            Older::Delete,
            vec![Some(Skip::Taken)],
            vec![],
        ),
        ("another person's telepy.d file: taken", vec![String::new(), String::new(), String::new(), format!("{g}{pi1}")], vec![want("pi", 1, "pi")], Older::Delete, vec![Some(Skip::Taken)], vec![]),
        (
            "the older file's owner keeps its name and moves over",
            vec![String::new(), format!("{g}{}", dev("nas-root", "srv", "srv-device-2", "admin"))],
            vec![want("nas-root", 1, "root"), want("nas-root", 2, "admin")],
            Older::Replace,
            vec![Some(Skip::Clash(1)), None],
            vec![(1, "nas-root")],
        ),
        (
            "an older host with no User can't be proven the same: it stays",
            vec![String::new(), format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", ""))],
            vec![want("pi", 1, "pi")],
            Older::Replace,
            vec![Some(Skip::Older)],
            vec![],
        ),
    ];
    for (what, files, wants, policy, skip, remove) in rows {
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        let hosts = state(&refs);
        let p = plan(&hosts, 0, &wants, policy);
        assert_eq!(p.skip, skip, "{what}");
        let want_removed: Vec<(usize, String)> = remove.iter().map(|(f, a)| (*f, a.to_string())).collect();
        assert_eq!(removed(&hosts, &p), want_removed, "{what}");
    }
}

#[test]
fn files_are_read_the_way_ssh_reads_them() {
    // `Host=work` 塞進標記區塊：兩個 Host，整塊是其他，兩個名字都佔著。/ `Host=work` slipped into a marked block:
    // two Hosts, the whole block is other, holding both names.
    let stuffed = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi").replace("# <<< telepy pi <<<", "Host=work\n    User=me\n# <<< telepy pi <<<"));
    let hosts = hosts_in(1, &stuffed, "srv", Some(&ep()), false);
    let others: Vec<&str> = hosts.iter().filter(|h| h.role == Role::Other).map(|h| h.alias.as_str()).collect();
    assert!(others.contains(&"pi") && others.contains(&"work"), "{hosts:?}");
    // `Port=2222` 照樣讀得到：端點不同就不是這台。/ `Port=2222` is read too: another endpoint is not this server.
    let other_port = format!("{}{}", gw("srv").replace("    HostName h\n", "    HostName h\n    Port=2222\n"), dev("pi", "srv", "srv-device-1", "pi"));
    assert!(hosts_in(1, &other_port, "srv", Some(&ep()), false).iter().all(|h| h.role == Role::Other));
    // 沒有結尾的標記：後面手寫的 Host 照樣算名字。/ An unclosed marker: the hand-written Hosts after it still count.
    let open = "# >>> telepy x >>>\nHost x\nHost later\n    User me\n";
    assert_eq!(host_names(open, false), ["x", "later"]);
    // 不知道端點：什麼都證明不了。/ No endpoint known: nothing can be proven.
    let plain = format!("{}{}", gw("srv"), dev("pi", "srv", "srv-device-1", "pi"));
    assert!(hosts_in(1, &plain, "srv", None, false).iter().all(|h| h.role == Role::Other));
}

#[test]
fn ssh_options_count_the_way_ssh_counts_them() {
    let g = gw("srv");
    let ep = ep();
    let role = |text: String| hosts_in(1, &format!("{g}{text}"), "srv", Some(&ep), false).into_iter().find(|h| h.alias == "pi").map(|h| h.role);
    // 第一個 ProxyCommand 算數：前面有 nc 就沒經過 S。/ The first ProxyCommand counts: an nc before it means no S.
    let nc = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh", "    ProxyCommand nc %h %p\n    ProxyCommand ssh");
    assert_eq!(role(nc), Some(Role::Other));
    // ProxyJump 指定了另一個 port：不是這個端點。/ A ProxyJump with another port: not this endpoint.
    let other_port = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump srv:2222");
    assert_eq!(role(other_port), Some(Role::Other));
    // Telepy 從不寫 ProxyJump：用它的區塊是改過的。/ Telepy never writes ProxyJump: a block using it was edited.
    let same_port = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump me@srv:22");
    assert_eq!(role(same_port), Some(Role::Other));
    // 多一行你自己的設定：改過了，整塊不碰（你加的 IdentityFile 不會被換掉）。/ One line of your own: edited, left
    // alone (the IdentityFile you added is never replaced).
    let mine = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    IdentityFile ~/.ssh/work\n");
    assert_eq!(role(mine), Some(Role::Other));
    // 值改過也一樣：多一個 known_hosts 路徑、Compression no。/ Edited values too: an extra known_hosts path,
    // Compression no.
    let two_files = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    UserKnownHostsFile ~/.ssh/telepy_known_hosts ~/.ssh/known_hosts\n");
    assert_eq!(role(two_files), Some(Role::Other));
    let no_compression = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Compression no\n");
    assert_eq!(role(no_compression), Some(Role::Other));
    let as_written = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Compression yes\n    UserKnownHostsFile ~/.ssh/telepy_known_hosts\n    StrictHostKeyChecking accept-new\n    Port 22\n");
    assert!(matches!(role(as_written), Some(Role::Device { .. })));
    let checking_off = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    StrictHostKeyChecking no\n");
    assert_eq!(role(checking_off), Some(Role::Other), "Telepy never writes `no` for a device");
    // 後端寫出帶引號的帳號（Windows 的 "John Doe"）：一個值，照樣是 Telepy 的。/ The backend writes a quoted account
    // (Windows' "John Doe"): one value, still Telepy's.
    let quoted = dev("pi", "srv", "srv-device-1", "\"John Doe\"");
    assert_eq!(role(quoted), Some(Role::Device { tunnel: 1, user: Some("John Doe".into()) }));
    // 不借別台伺服器的 shared：User 從自己那台的 shared 來。/ Never another server's shared: User comes from its own.
    let two = "# >>> telepy shared other >>>\nHost pi\n    User root\n# <<< telepy shared other <<<\n# >>> telepy shared srv >>>\nHost pi\n    User pi\n# <<< telepy shared srv <<<\n# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy pi <<<\n";
    assert_eq!(role(two.to_string()), Some(Role::Device { tunnel: 1, user: Some("pi".into()) }));
    // 而別台伺服器的 shared 列著 pi：這個名字也被它佔著，新檔不能再寫一個 pi。/ And another server's shared block
    // lists pi: the name is held by it too, so the new file may not write another pi.
    let hosts = hosts_in(1, &format!("{g}{two}"), "srv", Some(&ep), false);
    assert!(hosts.iter().any(|h| h.alias == "pi" && h.role == Role::Other));
    // `ProxyJump ssh://srv:22` 也是在用伺服器區塊。/ `ProxyJump ssh://srv:22` uses the server block too.
    assert!(named_in("Host db\n    ProxyJump ssh://me@srv:22\n", &[]).contains(&"srv".to_string()));
    // shared 區塊的 `Host=pi nas`：拿掉 pi 之後留下 nas。/ A shared block's `Host=pi nas`: nas stays once pi goes.
    let shared = "# >>> telepy shared srv >>>\nHost=\"pi\" nas\n    User pi\n# <<< telepy shared srv <<<\n";
    assert_eq!(sshcfg::release_shared(shared, &["pi".into()], "srv"), "# >>> telepy shared srv >>>\nHost nas\n    User pi\n# <<< telepy shared srv <<<\n");
    // 引號裡的空格是路徑的一部分。/ A space inside quotes is part of the path.
    assert!(!has_dir_include("Include \"work telepy.d/*.conf\"\n", "/home/a"));
    assert!(!reads_telepy_conf("Include \"work telepy.conf\"\n", "/home/a"));
    // 只認 Telepy 寫的格式：多了 -p、或多跳，就證明不了。/ Only the forms Telepy writes: an extra -p, or several hops, is unproven.
    let p2222 = dev("pi", "srv", "srv-device-1", "pi").replace("ssh -W %h:%p srv", "ssh -p 2222 -W %h:%p srv");
    assert_eq!(role(p2222), Some(Role::Other));
    let hops = dev("pi", "srv", "srv-device-1", "pi").replace("    ProxyCommand ssh -W %h:%p srv", "    ProxyJump srv,other:2222");
    assert_eq!(role(hops), Some(Role::Other));
    assert!(named_in("Host db\n    ProxyJump ssh://srv/\n", &[]).contains(&"srv".to_string()));
    // shared 裡列了、卻沒有自己區塊的名字也佔名。/ A name only a shared block lists holds it too.
    let only_shared = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n# <<< telepy shared srv <<<\n";
    assert!(hosts_in(1, only_shared, "srv", Some(&ep), false).iter().any(|h| h.alias == "nas" && h.role == Role::Other));
    // glob：字集與逐層。/ Globs: classes, and one path part at a time.
    assert!(glob("work[0-9].conf", "work7.conf") && !glob("work[!0-9].conf", "work7.conf") && glob("*.conf", "a.conf") && !glob("*.conf", "a.cfg"));
    assert!(glob("[[:digit:]]*.conf", "10-work.conf") && !glob("[[:digit:]]*.conf", "work.conf"));
    assert!(!glob("*.conf", ".old.conf") && glob(".*.conf", ".old.conf"), "a hidden file needs a pattern starting with a dot");
    // 區塊裡有 Include：不是 Telepy 寫的樣子。/ An Include inside the block: not how Telepy writes it.
    let included = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    Include other.conf\n");
    assert_eq!(role(included), Some(Role::Other));
    // 第一個 Host 之前就有選項，或 shared 區塊裡有 Include：證明不了。/ Options before the first Host, or an Include
    // in the shared block: unproven.
    let stray = dev("pi", "srv", "srv-device-1", "pi").replace("# >>> telepy pi >>>\n", "# >>> telepy pi >>>\nInclude keys.conf\n");
    assert_eq!(role(stray), Some(Role::Other));
    let shared_inc = two.replace("    User pi\n# <<< telepy shared srv <<<", "    User pi\n    Include keys.conf\n# <<< telepy shared srv <<<");
    assert_eq!(role(shared_inc), Some(Role::Other));
    assert!(glob("[[:graph:]]*.conf", "10.conf") && glob("a[[:blank:]]b", "a b"));
    // 依角色檢查：裝置不會有 ServerAliveInterval；伺服器那一跳的 ProxyCommand 只會是 telepy 的載具。/ Checked per
    // part: a device never has ServerAliveInterval; the server hop's ProxyCommand is only ever telepy's carrier.
    let alive = dev("pi", "srv", "srv-device-1", "pi").replace("    User pi\n", "    User pi\n    ServerAliveInterval 60\n");
    assert_eq!(role(alive), Some(Role::Other));
    let nc_gw = format!("{}{}", gw("srv").replace("    HostName h\n", "    HostName h\n    ProxyCommand nc -X 5 -x corp:1080 %h %p\n"), dev("pi", "srv", "srv-device-1", "pi"));
    assert!(hosts_in(1, &nc_gw, "srv", Some(&ep), false).iter().all(|h| h.role == Role::Other));
    // 兩個 shared 都列了 pi、其中一個被改過：證明不了。/ Two shared blocks list pi, one of them edited: unproven.
    let overlap = "# >>> telepy shared srv >>>\nHost pi nas\n    User pi\n# <<< telepy shared srv <<<\n# >>> telepy shared srv >>>\nHost pi box\n    IdentityFile ~/.ssh/work\n# <<< telepy shared srv <<<\n# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n# <<< telepy pi <<<\n";
    assert_eq!(role(overlap.to_string()), Some(Role::Other));
    // HostKeyAlias 只是一樣的字，不是引用。/ A HostKeyAlias merely holds the same text; it is no reference.
    assert!(named_in("Host old\n    HostKeyAlias srv\n", &[]).is_empty());
    // 伺服器那一跳：只認 Telepy 寫的三種載具，自己的包裝腳本不算。/ The server hop: only Telepy's three carriers; a
    // wrapper of your own is not one.
    for (cmd, telepy) in [
        ("telepy _carrier --url wss://h/ws/gateway/ --tcp h:22 --prefer ssh --server https://h", true),
        ("/usr/local/bin/telepy _carrier --url wss://h/ws/gateway/ --server https://h", true),
        ("~/.ssh/telepy-carrier --tcp h:22 wss://h/ws/gateway/", true),
        ("python3 ~/.ssh/telepy-ws.py wss://h/ws/gateway/", true),
        ("~/.ssh/telepy-carrier-wrapper %h %p", false),
        ("telepy _carrier --url wss://h/ws/gateway/ --server https://h --then evil", false),
        ("sh -c 'telepy _carrier --url wss://h'", false),
    ] {
        assert_eq!(carrier_form(&cmd.split_whitespace().collect::<Vec<_>>()), telepy, "{cmd}");
    }
}

#[test]
fn apply_acts_on_identities_not_names() {
    let g = gw("srv");
    // 兩個檔各有一個 box：一個是 S 的（要走），另一個經過別的伺服器、在 shared 區塊裡。後者的 shared 不能動。
    // Two files each hold a box: one is S's (going), the other goes through another server and sits in a shared
    // block. That shared block must stay as it is.
    let mine = format!("{g}{}", dev("box", "srv", "srv-device-1", "pi"));
    let theirs = "# >>> telepy shared other >>>\nHost box\n    User root\n    ProxyCommand ssh -W %h:%p other\n# <<< telepy shared other <<<\n# >>> telepy box >>>\nHost box\n    HostKeyAlias other-device-2\n# <<< telepy box <<<\n".to_string();
    let hosts = state(&["", &mine, &theirs]);
    let p = plan(&hosts, 0, &[], Older::Delete);
    assert_eq!(removed(&hosts, &p), vec![(1, "box".to_string())]);
    assert_eq!(applied(&["", &mine, &theirs], &hosts, &p.remove, 2), theirs, "the other server's shared block is untouched");
    // 同名、但端點不同的標記區塊不是 S 的伺服器區塊：不拿。/ A marked block of the same name on another endpoint is
    // not S's server block: it stays.
    let lookalike = gw("srv").replace("HostName h", "HostName elsewhere");
    let hosts = state(&["", &mine, &lookalike]);
    let p = plan(&hosts, 0, &[], Older::Delete);
    let after = applied(&["", &mine, &lookalike], &hosts, &p.remove, 2);
    assert_eq!(after, lookalike);
    // `ProxyJump me@srv` 或多跳 `ProxyJump srv,bastion` 還在用：伺服器區塊留著。/ Still used through `ProxyJump me@srv`
    // or a hop list: the server block stays.
    for hand in ["Host db\n    ProxyJump me@srv\n", "Host db\n    ProxyJump=srv,bastion\n", "Host db\n    ProxyJump bastion,srv:22\n"] {
        let files = vec![String::new(), mine.clone(), hand.to_string()];
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        let hosts = state(&refs);
        let p = plan(&hosts, 0, &[], Older::Delete);
        assert!(applied(&refs, &hosts, &p.remove, 1).contains("Host srv"), "{hand}");
    }
}

#[test]
fn a_name_stays_with_the_identity_that_had_it() {
    // 新檔原本 nas-root = 通道 2；通道 1 多了 root 帳號也想要這個名字。/ The file had nas-root = tunnel 2; tunnel 1
    // gained a root account and wants the name too.
    let ours = format!("{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-2", "admin"));
    let hosts = state(&[&ours]);
    let wants = vec![want("nas-pi", 1, "pi"), want("nas-root", 1, "root"), want("nas-root", 2, "admin")];
    let p = plan(&hosts, 0, &wants, Older::Replace);
    assert_eq!(p.skip, vec![None, Some(Skip::Clash(2)), None]);
    // 新檔原本的主人（通道 2）與舊檔佔著名字的（通道 1）都要 nas-root：舊檔的那個只能由自己的身分取代，所以通道 1
    // 拿到；一次就收斂。/ The new file's owner (tunnel 2) and the older file's holder (tunnel 1) both want nas-root:
    // the older one can only be replaced by its own identity, so tunnel 1 gets it; settled in one run.
    let older = format!("{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-1", "root"));
    let hosts = state(&[&ours, &older]);
    let p = plan(&hosts, 0, &[want("nas-root", 1, "root"), want("nas-root", 2, "admin")], Older::Replace);
    assert_eq!((p.skip.clone(), removed(&hosts, &p)), (vec![None, Some(Skip::Clash(0))], vec![(1, "nas-root".to_string())]));
    // 沒有記錄：先來的。/ No record: the first.
    let p = plan(&[], 0, &wants, Older::Replace);
    assert_eq!(p.skip, vec![None, None, Some(Skip::Clash(1))]);
}

#[test]
fn applying_removes_only_what_the_plan_says_and_a_second_plan_is_empty() {
    let g = gw("srv");
    let config = format!("# mine\nHost work\n    User me\n{g}{}{}{}", dev("pi", "srv", "srv-device-1", "pi"), dev("vm", "srv", "srv-device-7", "x"), dev("pi2", "other", "other-device-1", "pi"));
    let files = vec![String::new(), config.clone()];
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let hosts = state(&refs);
    let wants = vec![want("pi", 1, "pi")];
    let p = plan(&hosts, 0, &wants, Older::Replace);
    let after = applied(&["", &config], &hosts, &p.remove, 1);
    assert!(!after.contains("Host pi\n") && after.contains("Host vm") && after.contains("Host srv") && after.contains("Host pi2") && after.contains("Host work"), "{after}");
    // 新檔寫好、舊的拿掉之後再規劃一次：什麼都不用做（中斷後重跑也一樣收斂）。/ Planned again once the new file is
    // written and the older one gone: nothing to do (a rerun after an interruption converges the same way).
    let ours = format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi"));
    let refs2 = vec![ours.as_str(), after.as_str()];
    let hosts2 = state(&refs2);
    let p2 = plan(&hosts2, 0, &wants, Older::Replace);
    assert_eq!((p2.skip, p2.remove), (vec![None], vec![]));
    // 只做了一半（舊的還在、新檔已寫）：同一個答案。/ Half done (older still there, new file written): the same answer.
    let refs3 = vec![ours.as_str(), config.as_str()];
    let hosts3 = state(&refs3);
    let p3 = plan(&hosts3, 0, &wants, Older::Replace);
    assert_eq!(removed(&hosts3, &p3), vec![(1, "pi".to_string())]);
    // 全部刪掉：伺服器區塊沒人用了也走；別台的留著。/ Delete all: the server block goes once unused; another server's stays.
    let all = plan(&hosts, 0, &wants, Older::Delete);
    let gone = applied(&["", &config], &hosts, &all.remove, 1);
    assert!(!gone.contains("Host srv\n") && !gone.contains("Host vm") && gone.contains("Host pi2") && gone.contains("Host work"), "{gone}");
    // 新檔自己也經過同名的伺服器區塊：它的行不算「提到」，舊的照樣走。/ The new file goes through a server block of
    // the same name too: its lines don't count, the older one still goes.
    let ours = format!("{g}{}", dev("pi", "srv", "srv-device-1", "pi"));
    let hosts = state(&[&ours, &config]);
    let all = plan(&hosts, 0, &wants, Older::Delete);
    let gone = applied(&[&ours, &config], &hosts, &all.remove, 1);
    assert!(!gone.contains("Host srv\n") && gone.contains("Host pi2"), "{gone}");
}

#[test]
fn the_compact_form_and_the_legacy_alias_are_handled_alike() {
    let compact = "# >>> telepy shared srv >>>\nHost pi nas\n    ProxyCommand ssh -W %h:%p srv\n    User pi\n# <<< telepy shared srv <<<\n\
# >>> telepy pi >>>\nHost pi\n    HostKeyAlias srv-device-1\n# <<< telepy pi <<<\n\
# >>> telepy nas >>>\nHost nas\n    HostKeyAlias srv-device-2\n# <<< telepy nas <<<\n";
    let text = format!("{}{compact}", gw("srv"));
    let hosts = state(&["", &text]);
    let p = plan(&hosts, 0, &[want("pi", 1, "pi")], Older::Replace);
    let after = applied(&["", &text], &hosts, &p.remove, 1);
    assert!(!after.contains("Host pi\n") && after.contains("Host nas\n") && after.contains("Host srv"), "{after}");
    // 舊版的共用伺服器別名：一樣是 S 的伺服器區塊。/ The old shared server alias: S's server block all the same.
    let legacy = format!("{}{}", gw("telepy-ssh-server"), dev("pi", "telepy-ssh-server", "srv-device-1", "pi"));
    let hosts = state(&["", &legacy]);
    assert_eq!(hosts.first().map(|h| h.role.clone()), Some(Role::Gateway));
    let p = plan(&hosts, 0, &[], Older::Delete);
    assert!(applied(&["", &legacy], &hosts, &p.remove, 1).trim().is_empty());
    // 另一個檔裡手寫的一行還經過舊的伺服器區塊：它留著。/ A hand-written line in another file still goes through
    // the old server block: it stays.
    let mine = "Host db\n    ProxyJump telepy-ssh-server\n".to_string();
    let hosts = state(&["", &mine, &legacy]);
    let p = plan(&hosts, 0, &[], Older::Delete);
    let after = applied(&["", &mine, &legacy], &hosts, &p.remove, 2);
    assert!(after.contains("Host telepy-ssh-server") && !after.contains("Host pi"), "{after}");
}

#[test]
fn the_server_block_gets_its_own_alias() {
    let s = vec![
        st("srv", &[("HostName", "h"), ("HostKeyAlias", "telepy-h-22"), ("ProxyCommand", "/bin/telepy _carrier --url wss://h/ws/gateway/ srv")]),
        st("pi", &[("ProxyCommand", "ssh -W %h:%p srv"), ("HostKeyAlias", "srv-device-42")]),
        st("jump", &[("ProxyJump", "srv")]),
        st("other", &[("ProxyCommand", "ssh -W %h:%p srv-two")]),
    ];
    let r = rehome(&s, "srv", "srv-ab12");
    assert_eq!(r[0].alias, "srv-ab12");
    assert_eq!(r[0].options[2].1, "/bin/telepy _carrier --url wss://h/ws/gateway/ srv", "the carrier line is not a jump");
    assert_eq!(r[1].options[0].1, "ssh -W %h:%p srv-ab12");
    assert_eq!(r[1].options[1].1, "srv-device-42", "the device key alias stays");
    assert_eq!(r[2].options[0].1, "srv-ab12");
    assert_eq!(r[3].options[0].1, "ssh -W %h:%p srv-two");
}

#[test]
fn changes_are_told_by_identity() {
    let old = "Host srv\n    HostKeyAlias telepy-h\n    Port 22\nHost pi\n    HostKeyAlias srv-device-42\n    User pi\nHost nas\n    HostKeyAlias srv-device-43\n    User a\nHost vm\n    HostKeyAlias srv-device-44\n";
    let new = "Host srv\n    HostKeyAlias telepy-h\n    Port 2222\nHost pi\n    HostKeyAlias srv-device-42\n    User pi\n    Port 2\nHost nas-box\n    HostKeyAlias srv-device-43\n    User a\nHost cam\n    HostKeyAlias srv-device-45\n";
    assert_eq!(
        changes(old, new, "srv"),
        vec![Change::Server, Change::Changed("pi".into()), Change::Renamed("nas".into(), "nas-box".into()), Change::Added("cam".into()), Change::Removed("vm".into(), Some(44))]
    );
    assert!(changes(new, new, "srv").is_empty());
    // 兩條通道互換名字：兩筆改名。/ Two tunnels swap names: two renames.
    let a = "Host x\n    HostKeyAlias srv-device-1\nHost y\n    HostKeyAlias srv-device-2\n";
    let b = "Host y\n    HostKeyAlias srv-device-1\nHost x\n    HostKeyAlias srv-device-2\n";
    assert_eq!(changes(a, b, "srv"), vec![Change::Renamed("x".into(), "y".into()), Change::Renamed("y".into(), "x".into())]);
    let jumping = "Host srv\n    HostKeyAlias telepy-lab-device-22\nHost x\n    HostKeyAlias srv-device-1\n    ProxyCommand ssh -W %h:%p srv\n";
    assert_eq!(infer_alias(jumping), Some("srv".into()), "the server block's own -device- alias is not a device");
    assert_eq!(infer_alias("Host x\n    HostKeyAlias a-device-1\n    ProxyJump a\nHost y\n    HostKeyAlias b-device-2\n    ProxyJump b\n"), None, "two servers: no guess");
}

#[test]
fn the_include_goes_on_top_once_and_keeps_the_file_as_it_was() {
    let home = "/home/a";
    assert_eq!(add_dir_include("", home), INCLUDE_DIR_BLOCK);
    let with_conf = format!("{}\nHost work\n", sshcfg::INCLUDE_BLOCK);
    let added = add_dir_include(&with_conf, home);
    assert!(added.starts_with(&format!("{INCLUDE_DIR_BLOCK}{}", sshcfg::INCLUDE_BLOCK)), "{added}");
    assert_eq!(add_dir_include(&added, home), added);
    assert_eq!(add_dir_include("Host a\n", home), format!("{INCLUDE_DIR_BLOCK}\nHost a\n"));
    // BOM 留在最前面，CRLF 的檔加的也是 CRLF。/ A BOM stays first; a CRLF file gets CRLF.
    let win = add_dir_include("\u{feff}Host a\r\n", home);
    assert!(win.starts_with("\u{feff}# >>> telepy include telepy.d >>>\r\nInclude telepy.d/*.conf\r\n") && win.ends_with("\r\nHost a\r\n"), "{win:?}");
    assert!(has_dir_include("Include ~/.ssh/telepy.d/*.conf\nHost a\n", home));
    assert!(has_dir_include("Include \"/home/a/.ssh/telepy.d/*.conf\"\n", home));
    assert!(!has_dir_include("Include /home/b/.ssh/telepy.d/*.conf\n", home), "another person's folder");
    assert!(!has_dir_include("Include other.conf # telepy.d/*.conf\n", home), "a comment");
    assert!(!has_dir_include("Host a\n    Include telepy.d/*.conf\n", home), "under a Host it only applies there");
    assert!(!sshcfg::has_include(INCLUDE_DIR_BLOCK), "telepy.conf's own check is not fooled by this one");
}

#[test]
fn telepy_conf_counts_when_an_include_may_reach_it() {
    let home = "/home/a";
    for yes in ["Include telepy.conf\n", "Include 'telepy.conf'\n", "Include *.conf\n", "Include ~/.ssh/telepy.*\n", "Include /home/a/.ssh/telepy.conf\n", "include=\"t?lepy.conf\"\n", "Match host x\n    Include telepy.conf\n"] {
        assert!(reads_telepy_conf(yes, home), "{yes:?}");
    }
    for no in ["Include other.conf # telepy.conf\n", "Include /home/b/.ssh/telepy.conf\n", "Include telepy.d/*.conf\n", ""] {
        assert!(!reads_telepy_conf(no, home), "{no:?}");
    }
}

#[test]
fn drift_is_told_from_the_list_alone() {
    let h = parse(&render(&header(), "")).unwrap().header;
    let now = vec![(42, "office-pi".to_string()), (43, "nas-box".to_string()), (44, "lab".to_string()), (45, "cam".to_string())];
    let d = drift(&h, &now);
    assert_eq!(d.renamed, vec![("old box with lines".to_string(), "nas-box".to_string())]);
    assert_eq!(d.added, ["cam"], "lab is excluded");
    assert!(d.gone.is_empty());
    let d = drift(&h, &[(43, "old box with lines".into())]);
    assert_eq!((d.gone.clone(), d.is_empty()), (vec!["office-pi".to_string()], false));
    let mut only = h.clone();
    only.all = false;
    assert!(drift(&only, &[(42, "office-pi".into()), (43, "old box\twith\nlines".into()), (99, "new".into())]).is_empty(), "a scope of tunnels doesn't grow");
}

#[test]
fn host_names_read_like_ssh() {
    let text = "Host=a\nHost \"b\" c # not d\n  host e\n# Host f\nHost 'g'\n# >>> telepy h >>>\nHost h\n# <<< telepy h <<<\n";
    assert_eq!(host_names(text, false), ["a", "b", "c", "e", "g"]);
    assert_eq!(host_names(text, true), ["a", "b", "c", "e", "g", "h"]);
}

#[test]
fn known_hosts_already_right_stay_as_they_are() {
    let file = "a k1\nother x\nb k2\n";
    assert_eq!(sshcfg::merge_known_hosts(file, &["b k2".into(), "a k1".into()]), file, "same lines: untouched, order kept");
    assert_eq!(sshcfg::merge_known_hosts(file, &["a k3".into()]), "other x\nb k2\na k3\n");
}

#[test]
fn a_tunnel_leaves_with_all_its_accounts() {
    let body = format!("{}{}{}{}", gw("srv"), dev("nas-root", "srv", "srv-device-43", "root"), dev("nas-pi", "srv", "srv-device-43", "pi"), dev("pi", "srv", "srv-device-42", "pi"));
    let (left, gone) = without_tunnel(&body, 43, "srv");
    assert_eq!(gone, ["nas-root", "nas-pi"]);
    assert!(left.contains("Host srv") && left.contains("Host pi") && !left.contains("nas"), "{left}");
    // 網域含 -device-：伺服器區塊不是通道 22。/ A domain holding -device-: the server block is not tunnel 22.
    let s = "telepy-lab-device-22";
    let lab = format!("{}{}", gw(s).replace("telepy-h-22", s), dev("box", s, &format!("{s}-device-22"), "pi"));
    let (left, gone) = without_tunnel(&lab, 22, s);
    assert_eq!(gone, ["box"]);
    assert!(left.contains(&format!("Host {s}")), "{left}");
}

#[test]
fn a_host_still_going_through_a_name_that_is_gone_is_named() {
    let own = |name: &str, line: &str| format!("Host {name}\n    HostName 192.168.1.9\n    {line}\n");
    let had = ["nas".to_string(), "cam".to_string()];
    // (那一行, 算不算還經過 nas) / (the line, whether it still goes through nas)
    let forms = [
        ("ProxyJump nas", true),
        ("ProxyJump me@nas:2222", true),
        ("ProxyJump=nas", true),
        ("proxyjump nas", true),
        ("ProxyJump \"nas\"", true),
        ("ProxyJump bastion,nas", true),
        ("ProxyJump ssh://me@nas:22", true),
        ("ProxyJump [nas]:22", true),
        ("ProxyJump nas # the box in the cupboard", true),
        ("ProxyCommand ssh -W %h:%p nas", true),
        ("ProxyCommand ssh -W %h:%p me@nas", true),
        ("ProxyCommand ssh -W \"%h:%p\" nas", true),
        ("ProxyJump 'nas'", true),
        ("# ProxyJump nas", false),
        ("ProxyJump NAS", false),
        ("ProxyJump nas2", false),
        ("HostKeyAlias nas", false),
        // ProxyCommand 只認一字不差的 `ssh -W %h:%p <目的地>`；其餘的是 shell 指令，不讀也不猜，所以帳號、選項的值、
        // 別的程式的參數都不會被當成裝置。（網頁的移除指令用同一張表：`sshConfig.test.ts`。）
        // Of ProxyCommand only the exact `ssh -W %h:%p <destination>` is read; anything else is a shell command,
        // neither read nor guessed, so an account, an option's value or another program's argument is never taken for
        // a device. (The web's removal commands use the same table: `sshConfig.test.ts`.)
        ("ProxyCommand /usr/bin/ssh -q -W %h:%p nas", false),
        ("ProxyCommand ssh -o \"StrictHostKeyChecking no\" -W %h:%p nas", false),
        ("ProxyCommand ssh -qW %h:%p nas", false),
        ("ProxyCommand ssh -l nas -W %h:%p bastion", false),
        ("ProxyCommand ssh -ql nas -W %h:%p bastion", false),
        ("ProxyCommand ssh -l \"my nas\" -W %h:%p bastion", false),
        ("ProxyCommand /usr/local/bin/telepy _carrier --url wss://t.example/ws --prefer nas --server x", false),
        ("ProxyCommand nc nas 22", false),
        ("ProxyCommand nas -W %h:%p bastion", false),
        ("ProxyJump work-nas # formerly nas", false),
        ("ProxyJump none", false),
    ];
    for (line, yes) in forms {
        let left = left_jumping(&had, &[own("mine", line)]);
        assert_eq!(left, if yes { vec![("mine".to_string(), "nas".to_string())] } else { Vec::new() }, "{line}");
    }
    // ssh 只認先出現的那一行；`Host` 行上有幾個名字就照寫的說；`Match` 段沒有名字，不說；同一對只說一次。
    // ssh honours the line that comes first; a `Host` line's names are said as written; a `Match` section has no name
    // and is not said; a pair is said once.
    let config = format!(
        "{}{}Match host elsewhere\n    ProxyJump nas\n{}{}",
        "Host first\n    ProxyJump bastion\n    ProxyJump nas\n",
        "Host printer scanner\n    ProxyJump nas\n",
        own("tv", "ProxyJump cam"),
        own("tv", "ProxyJump cam"),
    );
    let pairs = |v: Vec<(String, String)>| v.into_iter().map(|(h, n)| format!("{h}>{n}")).collect::<Vec<_>>();
    assert_eq!(pairs(left_jumping(&had, std::slice::from_ref(&config))), ["printer scanner>nas", "tv>cam"]);
    // 寫完後還有 Host 叫這個名稱（在別的檔也算）：經過它的還連得到某個地方，不說；另一個名稱照說。
    // Some Host still carries the name afterwards (in another file too): what goes through it still reaches something
    // and is not said; the other name is.
    let other_file = dev("nas", "srv", "other-device-9", "root");
    assert_eq!(pairs(left_jumping(&had, &[config, other_file])), ["tv>cam"]);
    assert!(left_jumping(&had, &[]).is_empty());
    // `Host` 行照 ssh 的讀法：註解裡的字沒有定義那個名稱，加了引號的名稱有；一行有兩個名字就是兩個名字。
    // A `Host` line the way ssh reads it: a word in a comment does not define the name, a quoted name does; two names
    // on a line are two names.
    let mine = own("mine", "ProxyJump nas");
    for (line, defined) in [("Host office # via nas", false), ("Host \"nas\"", true), ("Host 'nas'", true), ("Host nas nas-local", true)] {
        let left = left_jumping(&had, &[format!("{mine}{line}\n    User me\n")]);
        assert_eq!(left.is_empty(), defined, "{line}");
    }
    // `none` 不是主機，裝置叫 none 也一樣。/ `none` is no host, also with a device called none.
    assert!(left_jumping(&["none".to_string()], &[own("mine", "ProxyJump none")]).is_empty());
}
