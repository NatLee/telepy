//! `telepy lan`：區網主機、掃描與排程、主機的細節（`lan map` 的圖在 `lan_map.rs`）。
//! `telepy lan`: LAN hosts, scans and their schedule, a host's details (the `lan map` picture is `lan_map.rs`).

use super::*;

// ---------------------------------------------------------------- lan

/// `<id | 位址 | 標籤>` → 主機。/ A host by id, address or label.
pub(crate) fn find_host<'a>(hosts: &'a [Value], raw: &str) -> Option<&'a Value> {
    hosts.iter().find(|h| h["id"].as_i64().map(|i| i.to_string()).as_deref() == Some(raw)).or_else(|| host_called(hosts, raw))
}

/// 位址或標籤 → 主機。/ A host by address or label.
fn host_called<'a>(hosts: &'a [Value], raw: &str) -> Option<&'a Value> {
    hosts.iter().find(|h| s(h, "address") == raw).or_else(|| target::called(hosts, |h| s(h, "label"), raw))
}

/// 選單上寫的名稱：標籤，沒有就是掃描到的主機名稱，再沒有就是位址。/ The name the menus show: the label, else the host name a scan found, else the address.
pub(super) fn name_in_menu(h: &Value) -> &str {
    ["label", "hostname", "address"].into_iter().map(|key| s(h, key)).find(|name| !name.is_empty()).unwrap_or_default()
}

/// 打在選單上的字說的是哪幾台：跟指令一樣讀（[`find_host`]），那就只有一台；只有編號不算，選單上沒有寫，數字在那裡說的是 port。指令不認得掃描到的主機名稱，但選單上寫的是它，所以也算；好幾台可以叫同一個。
/// Which hosts a text typed in a menu means: read as in a command ([`find_host`]), which makes it one; only not by the id, since the menus show none and a number there means a port.
/// A command doesn't know the host name a scan found, but it is what the menu shows, so it counts too, and several hosts can have the same.
pub(super) fn hosts_in_menu<'a>(hosts: &'a [Value], typed: &str) -> Vec<&'a Value> {
    host_called(hosts, typed).map_or_else(|| target::all_called(hosts, name_in_menu, typed), |known| vec![known])
}

/// `lan ls` / `lan scan` 的表：WHAT（認出來的產品或類型）與 NOTE（裝置自己、閘道、上次掃描的變化）。裝置自己排第一、
/// 閘道第二、這次沒看到的排最後。
/// The host table, with WHAT (the recognised product or type) and NOTE (the device itself, the gateway, what the last
/// scan changed). The device itself first, the gateway second, hosts not seen last.
fn print_hosts(hosts: &[Value]) {
    let rank = |h: &Value| if h["own"] == true { 0 } else if h["gateway"] == true { 1 } else if h["missing"] == true { 3 } else { 2 };
    let mut sorted: Vec<&Value> = hosts.iter().collect();
    sorted.sort_by_key(|h| rank(h));
    // NOTE 的顏色照主機的值決定，不看印出來的字（字是翻譯過的）：每一格的字對到它那台主機算出來的顏色。
    // The NOTE colour comes from the host's values, never from the printed words (they are translated): each cell's text maps to the colour worked out for its host.
    let mut note_styles: HashMap<String, anstyle::Style> = HashMap::new();
    let rows: Vec<Vec<String>> = sorted
        .iter()
        .map(|h| {
            let ports = h["open_ports"].as_array().map(|p| p.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")).unwrap_or_default();
            let name = [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or("").to_string();
            let note = lan_note(h);
            note_styles.insert(note.clone(), note_style(h));
            vec![h["id"].to_string(), s(h, "address").to_string(), name, lan_what(h), s(h, "username").to_string(), ports, lang::value::source(s(h, "source")).to_string(), note]
        })
        .collect();
    let headers = [ts!("ID"), ts!("ADDRESS"), ts!("NAME"), ts!("WHAT"), ts!("LOGIN"), ts!("OPEN PORTS"), ts!("SOURCE"), ts!("NOTE")];
    print_table_sparing(&headers, &rows, &[ts!("SOURCE"), ts!("LOGIN")], |col, text| match col {
        3 => color::DIM,
        7 => note_styles.get(text).copied().unwrap_or(color::DIM),
        _ => color::PLAIN,
    });
}

/// NOTE 一格的顏色：這次沒看到 = 警告；新出現或多開了 port = 好消息；其他淡色。純函式。
/// The NOTE cell's colour: not seen this time = a warning; new, or ports opened = good news; else dim. Pure.
fn note_style(h: &Value) -> anstyle::Style {
    let opened = h.at("since_last").at("opened").as_array().is_some_and(|a| !a.is_empty());
    if h["missing"] == true {
        color::WARN
    } else if h.at("since_last").at("new") == true || opened {
        color::GOOD
    } else {
        color::DIM
    }
}

/// NOTE 一格：裝置自己、閘道、上次掃描新出現 / port 開關、這次沒看到。/ The NOTE cell.
pub(crate) fn lan_note(h: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    if h["own"] == true {
        out.push(ts!("this device").into());
    }
    if h["gateway"] == true {
        out.push(ts!("gateway").into());
    }
    let since = &h["since_last"];
    if since["new"] == true {
        out.push(ts!("new").into());
    }
    let ports = port_changes(since);
    if !ports.is_empty() {
        out.push(ports);
    }
    if h["missing"] == true {
        out.push(ts!("not seen").into());
    }
    if h["watched"] == true {
        out.push(ts!("watched").into());
    }
    for l in h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(format!("#{l}"));
    }
    out.join(ts!(", "))
}

/// `--every` 的值 → 秒（跟後端的間隔一樣）；`off` = 0。/ An `--every` value as seconds (the server's intervals); `off` = 0.
pub(crate) fn parse_every(raw: &str) -> Result<i64> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "0" => Ok(0),
        "1h" | "60m" | "hourly" => Ok(3600),
        "6h" => Ok(6 * 3600),
        "12h" => Ok(12 * 3600),
        "1d" | "24h" | "daily" => Ok(86_400),
        "1w" | "7d" | "weekly" => Ok(7 * 86_400),
        other => bail!(tr!("--every takes 1h, 6h, 12h, 1d, 1w or off (not '{other}').")),
    }
}

fn every_words(secs: i64) -> String {
    match secs {
        3600 => ts!("every hour").into(),
        86_400 => ts!("every day").into(),
        604_800 => ts!("every week").into(),
        s if s % 3600 == 0 => tr!("every {} hours", s / 3600),
        s => tr!("every {s} s"),
    }
}

/// 排程的一行（沒有 = None）。/ The schedule as one line (None when there is none).
pub(crate) fn lan_schedule_line(sched: &Value, off: chrono::FixedOffset) -> Option<String> {
    let every = sched["every_secs"].as_i64()?;
    let when = |k: &str| chrono::DateTime::parse_from_rfc3339(s(sched, k)).ok().map(|t| t.with_timezone(&off).format("%Y-%m-%d %H:%M").to_string());
    let (every, next, by) = (every_words(every), when("next_at").unwrap_or_else(|| "-".into()), s(sched, "by"));
    let line = if by.is_empty() { tr!("Rescans {every}, next {next}.") } else { tr!("Rescans {every}, next {next} (set by {by}).") };
    Some(match s(sched, "last_error") {
        "" => line,
        error => tr!("{line} The last run failed: {error}"),
    })
}

/// 等掃描（或檢查）結束，一路印進度。/ Wait for a scan or check to end, printing progress.
fn wait_lan(api: &Api, id: i64, quiet: bool) -> Result<Value> {
    let (mut last, started) = (String::new(), std::time::Instant::now());
    loop {
        let st = api.get(&format!("/api/reverse/server/{id}/lan/scan"))?;
        let phase = s(&st, "phase").to_string();
        let line = lan_scan_line(&st);
        if line != last && !quiet {
            eoutln!("{line}");
            last = line;
        }
        if phase == "done" || phase == "failed" {
            return Ok(st);
        }
        if started.elapsed() > std::time::Duration::from_secs(600) {
            bail!(ts!("The scan is still running after 10 minutes; check the web app's Network page."));
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

/// `{opened, closed}` → `+443 -80`。/ Opened and closed ports as `+443 -80`.
fn port_changes(v: &Value) -> String {
    let list = |k: &str, sign: char| v[k].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|p| format!("{sign}{p}")).collect::<Vec<_>>();
    [list("opened", '+'), list("closed", '-')].concat().join(" ")
}

/// 一串位址，最多列 8 個。/ A list of addresses, at most 8 shown.
fn some_addresses(v: &Value) -> String {
    let all: Vec<&str> = v.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let shown = all.iter().take(8).copied().collect::<Vec<_>>().join(ts!(", "));
    if all.len() > 8 {
        tr!("{shown} +{} more", all.len().saturating_sub(8))
    } else {
        shown
    }
}

/// 跟前一次掃描比的一行（`changes` 是 null = 還沒比過，回 None）。/ What the last scan changed, as one line (None without data).
pub(crate) fn lan_changes_line(c: &Value) -> Option<String> {
    if !c.is_object() {
        return None;
    }
    let count = |k: &str| c[k].as_array().map_or(0, Vec::len);
    let mut parts = Vec::new();
    if count("new") > 0 {
        parts.push(tr!("{} new ({})", count("new"), some_addresses(&c["new"])));
    }
    if count("gone") > 0 {
        parts.push(tr!("{} not seen ({})", count("gone"), some_addresses(&c["gone"])));
    }
    let changed: Vec<String> = c["changed"].as_array().into_iter().flatten().map(|x| format!("{} {}", s(x, "address"), port_changes(x))).collect();
    if !changed.is_empty() {
        let shown = changed.iter().take(8).cloned().collect::<Vec<_>>().join(ts!(", "));
        parts.push(if changed.len() > 8 { tr!("ports changed on {} ({shown}, …)", changed.len()) } else { tr!("ports changed on {} ({shown})", changed.len()) });
    }
    Some(if parts.is_empty() { ts!("Nothing changed since the previous scan.").into() } else { tr!("Since the previous scan: {}.", parts.join(ts!("; "))) })
}

/// `lan ls` 上面那一行：上次什麼時候、掃了哪些網段、閘道是誰。/ The line above `lan ls`: when, which networks, the gateway.
pub(crate) fn lan_meta_line(lan: &Value, off: chrono::FixedOffset) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(s(lan, "scanned_at")).ok()?;
    let nets = lan["networks"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let (at, nets) = (at.with_timezone(&off).format("%Y-%m-%d %H:%M").to_string(), if nets.is_empty() { "-" } else { &nets });
    Some(match s(lan, "gateway") {
        "" => tr!("Last scan {at} of {nets}."),
        gateway => tr!("Last scan {at} of {nets}, gateway {gateway}."),
    })
}

/// 「這台是什麼」一格：產品（· 系統）、只有類型時是類型。/ The WHAT cell: product (· OS), else the type.
fn lan_what(h: &Value) -> String {
    let id = &h["identity"];
    let (product, kind, os) = (s(id, "product"), s(id, "kind"), s(id, "os"));
    match (product.is_empty(), os.is_empty()) {
        (false, false) if !product.to_ascii_lowercase().contains(&os.to_ascii_lowercase()) => format!("{product} · {os}"),
        (false, _) => product.to_string(),
        (true, false) => format!("{kind} · {os}"),
        (true, true) => kind.to_string(),
    }
}

/// 掃描進度的一行（只在變了才印）。/ One progress line (printed when it changes).
fn lan_scan_line(st: &Value) -> String {
    let phase = s(st, "phase");
    let (n, total, found) = (st["probed"].as_u64().unwrap_or(0), st["total"].as_u64().unwrap_or(0), st["hosts_found"].as_u64().unwrap_or(0));
    let nets = st["networks"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    match phase {
        "connecting" => ts!("Connecting to the device…").into(),
        "networks" => ts!("Finding the device's networks…").into(),
        "discovery" => tr!("Looking for machines on {nets} ({n}/{total})"),
        "ports" => tr!("Checking ports on {}", ui::count(found as usize, noun::MACHINE)),
        "identify" => tr!("Recognising web pages ({n}/{total})"),
        "names" => ts!("Looking up names…").into(),
        "self" => ts!("Listing what the device itself listens on…").into(),
        "done" if s(st, "trigger") == "check" => ts!("Done.").into(),
        "done" => tr!("Done: {}.", ui::count(found as usize, noun::MACHINE)),
        other => other.to_string(),
    }
}

/// `lan show` 的內容。/ The lines of `lan show`.
/// `lan os` 的結果：猜的系統與信心、每條線索（重的在前）、矛盾、nmap 的狀況。/ The OS check, clue by clue.
/// `lan os` 給人看的排版：結論一句（記號照把握程度），線索一項一行、照份量排（沒算進去的淡色），最後是淡色的補充。
/// 記號只用 ✓ ! - ：給腳本那邊的「•」「·」在有些終端機是兩格寬。
/// `lan os` laid out for people: the verdict as one sentence (its mark follows the confidence), a line per clue by
/// weight (the ones that did not count dim), then the notes, dim. Only ✓ ! - as marks: the script format's "•" and "·"
/// are two cells wide in some terminals.
fn os_human(os: &Value, width: usize, colour: bool) -> String {
    let conf = s(os, "confidence");
    let confidence = confidence_words(conf);
    let head = match (s(os, "name"), s(os, "family")) {
        ("", "") => ts!("Nothing conclusive.").to_string(),
        ("", f) => tr!("Probably a {f} system ({confidence})."),
        (n, _) => tr!("{n} ({confidence})"),
    };
    let mark = match conf {
        "high" => ui::Mark::Ok,
        "medium" => ui::Mark::Warn,
        _ => ui::Mark::Off,
    };
    let mut out = ui::said(mark, &head, width, colour);
    let mut ev: Vec<&Value> = os["evidence"].as_array().into_iter().flatten().collect();
    ev.sort_by_key(|e| std::cmp::Reverse(e["weight"].as_u64().unwrap_or(0)));
    let mut clues = ui::Group::new(ts!("Clues"));
    for e in ev {
        let row = clues.marked(ui::Mark::Off, "", s(e, "text"));
        if e["weight"].as_u64().unwrap_or(0) == 0 {
            row.styled(color::DIM);
        }
    }
    if !clues.rows.is_empty() {
        out.push('\n');
        out.push_str(&ui::render_to(&[clues], colour, width));
    }
    let conflict: Vec<&str> = os["conflict"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !conflict.is_empty() {
        out.push_str(&ui::hinted(&tr!("Some clues point to {} instead.", conflict.join(ts!(", "))), width, colour));
    }
    out.push_str(&ui::hinted(
        match s(os, "nmap") {
            "ran" => ts!("nmap -O ran on the device."),
            "unprivileged" => ts!("nmap is on the device but needs root (or passwordless sudo) for -O."),
            "windows" => ts!("A Windows device: only its ping was used."),
            _ => ts!("No nmap on the device (install it there for a stronger guess)."),
        },
        width,
        colour,
    ));
    out
}

/// 把握的程度（伺服器的值 `high` / `medium` / `low`）給人看的說法：`high confidence`。/ The confidence (the server's
/// `high` / `medium` / `low`) as people read it: `high confidence`.
fn confidence_words(conf: &str) -> String {
    match conf {
        "high" => ts!("high confidence").to_string(),
        "medium" => ts!("medium confidence").to_string(),
        "low" => ts!("low confidence").to_string(),
        other => tr!("{other} confidence"),
    }
}

pub(crate) fn os_lines(os: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let conf = s(os, "confidence");
    let head = match (s(os, "name"), s(os, "family")) {
        ("", "") => "Nothing conclusive.".to_string(),
        ("", f) => format!("Probably a {f} system ({conf} confidence)."),
        (n, _) => format!("{n} ({conf} confidence)"),
    };
    let style = match conf {
        "high" => color::GOOD,
        "medium" => color::WARN,
        _ => color::DIM,
    };
    out.push(color::out(style, &head));
    let mut ev: Vec<&Value> = os["evidence"].as_array().into_iter().flatten().collect();
    ev.sort_by_key(|e| std::cmp::Reverse(e["weight"].as_u64().unwrap_or(0)));
    for e in ev {
        let mark = if e["weight"].as_u64().unwrap_or(0) == 0 { "·" } else { "•" };
        out.push(format!("  {mark} {}", s(e, "text")));
    }
    let conflict: Vec<&str> = os["conflict"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !conflict.is_empty() {
        out.push(format!("  some clues point to {} instead", conflict.join(", ")));
    }
    out.push(match s(os, "nmap") {
        "ran" => "  nmap -O ran on the device.".to_string(),
        "unprivileged" => "  nmap is on the device but needs root (or passwordless sudo) for -O.".to_string(),
        "windows" => "  a Windows device: only its ping was used.".to_string(),
        _ => "  no nmap on the device (install it there for a stronger guess).".to_string(),
    });
    out
}

/// `lan show` / `lan edit` 給人看的排版：位址與名稱當標題，底下是對齊的「它是什麼 / 標籤 / 備註 / 掃描看到的變化」，
/// 每個 port 一列放在自己的一組。內容跟 [`lan_show_lines`]（給腳本的格式）一樣，只是擺法不同。
/// `lan show` / `lan edit` laid out for people: the address and name as the heading, then aligned rows for what it is,
/// its labels, the note and what the scans saw, and a group of its own with a row per port. The same facts as
/// [`lan_show_lines`] (the script format), placed differently.
fn lan_show_groups(h: &Value) -> Vec<ui::Group> {
    let name = [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or("");
    let mut g = ui::Group::new(format!("{}  {name}", s(h, "address")).trim_end());
    let what = lan_what(h);
    if !what.is_empty() {
        let by = h.at("identity").at("by");
        let from = format!("{} {}", s(by, "source"), s(by, "text"));
        let row = g.row(ts!("is"), what);
        if !from.trim().is_empty() {
            row.hint(tr!("from {}", from.trim()));
        }
    }
    if h["os_check"].is_object() {
        let os = &h["os_check"];
        let system = [s(os, "name"), s(os, "family")].into_iter().find(|x| !x.is_empty()).unwrap_or(ts!("unknown"));
        g.row(ts!("os"), system).hint(tr!("{}, checked {} by {}", confidence_words(s(os, "confidence")), s(os, "at"), s(os, "by")));
    }
    if !s(h, "vendor").is_empty() {
        g.row(ts!("vendor"), s(h, "vendor"));
    }
    let labels: Vec<&str> = h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !labels.is_empty() {
        g.row(ts!("labels"), labels.join(ts!(", ")));
    }
    for line in s(h, "notes").lines() {
        g.row(ts!("note"), line);
    }
    if h["own"] == true {
        g.row(ts!("role"), ts!("this device: what the device itself listens on (reached at localhost on it)"));
    }
    if h["gateway"] == true {
        g.row(ts!("role"), ts!("the device's default gateway"));
    }
    if h.at("since_last").at("new") == true {
        g.row(ts!("last scan"), ts!("new"));
    }
    let ports = port_changes(&h["since_last"]);
    if !ports.is_empty() {
        g.row(ts!("last scan"), tr!("ports since the previous scan: {ports}"));
    }
    if h["missing"] == true {
        g.row(ts!("last scan"), tr!("not seen (last seen {})", s(h, "last_seen"))).styled(color::WARN);
    }
    if h["watched"] == true {
        g.row(ts!("watch"), ts!("you are told when a scan finds it gone, back or with other ports"));
    }
    let via: Vec<&str> = h["also_via"].as_array().into_iter().flatten().map(|v| s(v, "tunnel_name")).filter(|n| !n.is_empty()).collect();
    if !via.is_empty() {
        g.row(ts!("also via"), via.join(ts!(", ")));
    }
    for w in h["web"].as_array().into_iter().flatten() {
        g.row(ts!("web"), s(w, "url"));
    }
    let mut ports = ui::Group::new(ts!("Ports"));
    for svc in h["services"].as_array().into_iter().flatten() {
        let mut parts = Vec::new();
        if let Some(st) = svc["status"].as_u64() {
            parts.push(st.to_string());
        }
        for k in ["title", "server", "realm", "banner"] {
            if !s(svc, k).is_empty() {
                parts.push(format!("{k}: {}", s(svc, k)));
            }
        }
        if let Some(c) = svc.get("cert").filter(|c| c.is_object()) {
            parts.push(if c["self_signed"].as_bool() == Some(true) { tr!("cert: {} (self-signed)", s(c, "subject")) } else { format!("cert: {}", s(c, "subject")) });
        }
        ports.row(&format!("{}/{}", svc["port"], s(svc, "proto")), parts.join("  "));
    }
    vec![g, ports]
}

/// 印一台區網主機：給人看是分組的排版，給腳本是原本的那幾行。/ Print one LAN host: the grouped layout for people, the lines as they were for scripts.
fn print_lan_host(h: &Value) {
    if ui::human() {
        ui::print(&lan_show_groups(h));
    } else {
        for line in lan_show_lines(h) {
            outln!("{line}");
        }
    }
}

pub(crate) fn lan_show_lines(h: &Value) -> Vec<String> {
    let mut out = vec![format!("{}  {}", s(h, "address"), [s(h, "label"), s(h, "hostname")].into_iter().find(|x| !x.is_empty()).unwrap_or(""))];
    if h["own"] == true {
        out.push("  this device: what the device itself listens on (reached at localhost on it)".into());
    }
    if h["gateway"] == true {
        out.push("  the device's default gateway".into());
    }
    if h.at("since_last").at("new") == true {
        out.push("  new in the last scan".into());
    }
    let ports = port_changes(&h["since_last"]);
    if !ports.is_empty() {
        out.push(format!("  ports since the previous scan: {ports}"));
    }
    if h["missing"] == true {
        out.push(format!("  not seen in the last scan (last seen {})", s(h, "last_seen")));
    }
    if h["watched"] == true {
        out.push("  you watch it (told when a scan finds it gone, back or with other ports)".into());
    }
    // 公網 IP 相同的其他裝置也列了這台機器：另一條路。/ Other devices behind the same public IP list it too: other ways in.
    let via: Vec<&str> = h["also_via"].as_array().into_iter().flatten().map(|v| s(v, "tunnel_name")).filter(|n| !n.is_empty()).collect();
    if !via.is_empty() {
        out.push(format!("  also reachable through: {}", via.join(", ")));
    }
    let labels: Vec<&str> = h["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !labels.is_empty() {
        out.push(format!("  labels: {}", labels.join(", ")));
    }
    if !s(h, "notes").is_empty() {
        for (i, line) in s(h, "notes").lines().enumerate() {
            out.push(format!("  {}{line}", if i == 0 { "note: " } else { "      " }));
        }
    }
    if h["os_check"].is_object() {
        let os = &h["os_check"];
        let what = [s(os, "name"), s(os, "family")].into_iter().find(|x| !x.is_empty()).unwrap_or("unknown");
        out.push(format!("  os: {what} ({} confidence, checked {} by {})", s(os, "confidence"), s(os, "at"), s(os, "by")));
    }
    let what = lan_what(h);
    if !what.is_empty() {
        let by = h.at("identity").at("by");
        out.push(format!("  is: {what}  (from {} {})", s(by, "source"), s(by, "text")).trim_end().to_string());
    }
    if !s(h, "vendor").is_empty() {
        out.push(format!("  vendor: {}", s(h, "vendor")));
    }
    for w in h["web"].as_array().into_iter().flatten() {
        out.push(format!("  web: {}", s(w, "url")));
    }
    for svc in h["services"].as_array().into_iter().flatten() {
        let mut parts = vec![format!("{}/{}", svc["port"], s(svc, "proto"))];
        if let Some(st) = svc["status"].as_u64() {
            parts.push(st.to_string());
        }
        for k in ["title", "server", "realm", "banner"] {
            if !s(svc, k).is_empty() {
                parts.push(format!("{k}: {}", s(svc, k)));
            }
        }
        if let Some(c) = svc.get("cert").filter(|c| c.is_object()) {
            let mut cert = format!("cert: {}", s(c, "subject"));
            if c["self_signed"].as_bool() == Some(true) {
                cert.push_str(" (self-signed)");
            }
            parts.push(cert);
        }
        out.push(format!("  {}", parts.join("  ")));
    }
    out
}

/// 一條通道後面的主機（與掃描的狀況）；順手記給 Tab 補完。/ The hosts behind a tunnel (and how its scans stand); noted for Tab completion on the way.
fn lan_hosts(api: &Api, tunnel: &Value) -> Result<Value> {
    let id = tunnel["id"].as_i64().unwrap_or_default();
    let v = ui::wait(ts!("Reading its LAN hosts"), || api.get(&format!("/api/reverse/server/{id}/lan/hosts")))?;
    if api.is_stored() {
        complete::remember_hosts(&api.server, id, &v);
    }
    Ok(v)
}

/// 主機的選單；回傳每一列是 `hosts` 的第幾個。/ The menu of hosts; also returns which of `hosts` each row is.
fn host_menu(hosts: &[Value], title: String, enter: &'static str) -> (Vec<usize>, pick::List) {
    let (order, rows) = host_rows(hosts);
    let words = pick::Words { title, hint: ts!("type a name, an address or a port"), enter, noun: noun::HOST, none_enabled: "" };
    let (all, hosts, there) = (hosts.to_vec(), hosts.to_vec(), order.clone());
    let place = move |named: &Value| there.iter().position(|i| hosts.get(*i).is_some_and(|h| h["id"] == named["id"]));
    let reads = move |typed: &str| hosts_in_menu(&all, typed).first().map_or(pick::Read::Unknown, |named| pick::Read::at(place(named)));
    let list = pick::List::new(words, rows).columns(&[ts!("HOST"), ts!("ADDRESS"), ts!("WHAT"), ts!("OPEN PORTS"), ts!("NOTE")]).read_as(reads);
    (order, list)
}

/// 主機選單的列（跟 `lan ls` 一樣的順序：裝置自己、閘道、其他、這次沒看到的）。回傳每一列是 `hosts` 的第幾個。
/// The rows of the host menu, in the order of `lan ls`: the device itself, the gateway, the others, those not seen last.
/// Also returns which of `hosts` each row is.
fn host_rows(hosts: &[Value]) -> (Vec<usize>, Vec<pick::Row>) {
    let rank = |h: &Value| if h["own"] == true { 0 } else if h["gateway"] == true { 1 } else if h["missing"] == true { 3 } else { 2 };
    let mut order: Vec<(usize, &Value)> = hosts.iter().enumerate().collect();
    order.sort_by_key(|(_, h)| rank(h));
    order
        .into_iter()
        .map(|(i, h)| {
            let (address, hostname, name) = (s(h, "address"), s(h, "hostname"), name_in_menu(h));
            let ports: Vec<String> = h["open_ports"].as_array().map(|p| p.iter().map(|x| x.to_string()).collect()).unwrap_or_default();
            let cell = |text: String| pick::Cell { text, style: color::DIM, right: false };
            let cells = vec![cell(if name == address { String::new() } else { address.to_string() }), cell(lan_what(h)), cell(ports.join(",")), cell(lan_note(h))];
            // 整個打出來的位址就是它，整個打出來的 port 是真的開著它的哪一台；它是什麼、掃描到的主機名稱（有標籤的沒寫出來）只幫忙找。編號這裡沒有寫，看不出為什麼會是它，所以不算：數字說的是 port。
            // An address typed in full is this host, and a port typed in full is one that has it open; what it is and the host name a scan found (not shown where there is a label) only help to find. The id isn't shown here and nobody could tell why it brought a host up, so it doesn't count: a number means a port.
            let also = std::iter::once(address.to_string()).chain(ports).collect();
            let words = vec![lan_what(h), hostname.to_string()];
            (i, pick::Row { name: name.to_string(), cells, also, words, enabled: true, ..pick::Row::default() })
        })
        .unzip()
}

/// 這台主機在指令列上怎麼寫，[`find_host`] 才讀得回它：標籤，標籤指到別台（重複、或是別台的編號或位址）就用位址，再不行
/// 用編號。/ How this host is written on a command line so that [`find_host`] reads it back: its label, its address when the
/// label reads as another (taken twice, or another's id or address), else its id.
fn host_word(hosts: &[Value], h: &Value) -> String {
    let same = |w: &&str| !w.is_empty() && find_host(hosts, w).is_some_and(|found| found["id"] == h["id"]);
    [s(h, "label"), s(h, "address")].into_iter().find(same).map_or_else(|| h["id"].to_string(), str::to_string)
}

/// 沒說哪一台主機：從這條通道後面的主機裡選。回傳那台主機與它在指令列上的寫法（指令由呼叫的人印）。
/// No host named: one of those behind this tunnel is picked. Returns the host and how it is written on a command line (the
/// caller prints the command).
fn pick_host(hosts: &[Value], tunnel: &Value, word: &str) -> Result<(Value, String)> {
    if hosts.is_empty() {
        bail!(tr!("No LAN hosts on {name} yet.\n  telepy lan scan {name} finds them.", name = name_of(tunnel)));
    }
    let enter = match word {
        "rm" => ts!("remove"),
        "os" => ts!("ask"),
        "wake" | "check" | "watch" | "show" | "edit" => ts!("choose"),
        _ => ts!("choose"),
    };
    let (order, list) = host_menu(hosts, tr!("Choose a host behind {}", name_of(tunnel)), enter);
    let at = pick::pick_from(list)?;
    let h = order.get(at).and_then(|i| hosts.get(*i)).ok_or(pick::Cancelled)?;
    Ok((h.clone(), host_word(hosts, h)))
}

fn no_host(host: &str, tunnel: &Value) -> anyhow::Error {
    anyhow!(tr!("No host '{host}' behind {name}.\n  telepy lan ls {name} lists them.", name = name_of(tunnel)))
}

pub(crate) fn lan(api: &Api, a: LanArgs) -> Result<()> {
    let d = dashboard(api)?;
    let names: Vec<&str> = d.tunnels.iter().map(name_of).collect();
    let tunnel_of = |raw: &str| find_tunnel(&d.tunnels, raw).cloned().ok_or_else(|| anyhow!("{}", target::unknown(&tr!("No tunnel called '{raw}'"), raw, &names)));
    // 沒說哪一台：選（`parse` 只在能問的時候才讓它空著）。/ No device named: it is picked (`parse` lets that be only where asking is possible).
    let tunnel_or_ask = |raw: &Option<String>, word: &str, what: choose::For| match raw {
        Some(named) => tunnel_of(named),
        None => choose::device(api, &d, &["lan", word], what, false).map(|device| device.tunnel),
    };
    // 通道與它後面的主機：沒說的就選（先裝置、再主機），都定了才印一次完整的指令。
    // The tunnel and a host behind it: what wasn't named is picked (the device, then the host), and the full command is
    // printed once, when both are settled.
    let host_or_ask = |tunnel: &Option<String>, host: &Option<String>, word: &str| -> Result<(Value, Value)> {
        let path = ["lan", word];
        // 要從裝置去碰那台主機的（喚醒、再查一次、問作業系統）要連得上的裝置；其他只是看或改 Telepy 記的東西。
        // Reaching the host from the device (wake, check again, ask its OS) needs a device that is reachable; the others only look at or change what Telepy keeps.
        let what = if matches!(word, "wake" | "check" | "os") { choose::For::Connect } else { choose::For::Look };
        // 選的那一台就是用的那一台（不寫成字再讀一次）；指令裡怎麼寫它，等主機也選了再說。
        // The device picked is the one used (not written as text and read again); how the command writes it waits until
        // the host is picked too.
        let (t, picked) = match tunnel {
            Some(named) => (tunnel_of(named)?, None),
            None => {
                let device = choose::device_unsaid(api, &d, &path, what, false)?;
                (device.tunnel.clone(), Some(device))
            }
        };
        let hosts = lan_hosts(api, &t)?.at("hosts").as_array().cloned().unwrap_or_default();
        match host {
            Some(named) => find_host(&hosts, named).cloned().ok_or_else(|| no_host(named, &t)).map(|h| (t, h)),
            None => {
                let (h, word_for_host) = pick_host(&hosts, &t, word)?;
                // 沒選的就是打的那一個（照打的寫）。/ One not picked is the one typed (written as typed).
                let first = picked.as_ref().map_or_else(|| choose::Said::Word(tunnel.clone().unwrap_or_default()), |device| choose::Said::Device(device, None));
                choose::say_line(&d.tunnels, &path, tunnel.as_deref(), &[first, choose::Said::Word(word_for_host)]);
                Ok((t, h))
            }
        }
    };
    match a.action {
        LanAction::Ls { tunnel, json: as_json } => {
            let t = tunnel_or_ask(&tunnel, "ls", choose::For::Look)?;
            let v = lan_hosts(api, &t)?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&Value::Array(hosts));
            }
            if hosts.is_empty() {
                ui::say(ui::Mark::Off, &tr!("No LAN hosts on {name} yet. Scan in the web app (Network page) or add one: telepy lan add {name} <address>", name = name_of(&t)));
                return Ok(());
            }
            // 表格上面的兩行背景資訊：給人看時淡色、照寬度折行。/ The two lines of background above the table: dim and wrapped for people.
            let quiet = if ui::human_err() { color::DIM } else { color::PLAIN };
            if let Some(line) = lan_meta_line(v.at("lan"), local_offset()) {
                ui::tell(quiet, &line);
            }
            if let Some(line) = lan_schedule_line(v.at("schedule"), local_offset()) {
                ui::tell(quiet, &line);
            }
            print_hosts(&hosts);
        }
        LanAction::Scan { tunnel, subnets, ports, no_identify, account, json: as_json } => {
            let (mut subnets, mut ports, mut no_identify) = (subnets, ports, no_identify);
            let t = match &tunnel {
                Some(named) => tunnel_of(named)?,
                None => loop {
                    let device = choose::device_unsaid(api, &d, &["lan", "scan"], choose::For::Connect, false)?;
                    let settings = ready::scan(&subnets, &ports, no_identify, &ready::scan_nets(device.tunnel.at("endpoint").at("lan")));
                    // Esc 從設定頁回來就再選一次裝置。/ Esc on the settings page comes back to picking a device.
                    if let Some(cmd) = ready::settle(&d.tunnels, &["lan", "scan"], None, &[choose::Said::Device(&device, None)], name_of(&device.tunnel), settings)? {
                        if let Cmd::Lan(LanArgs { action: LanAction::Scan { subnets: s, ports: p, no_identify: n, .. } }) = cmd {
                            (subnets, ports, no_identify) = (s, p, n);
                        }
                        break device.tunnel;
                    }
                },
            };
            let id = t.at("id").as_i64().unwrap_or_default();
            let mut body = json!({ "identify": !no_identify });
            if !subnets.is_empty() {
                body.put("subnets", json!(subnets));
            }
            if !ports.is_empty() {
                body.put("ports", json!(ports));
            }
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            api.json(Method::POST, &format!("/api/reverse/server/{id}/lan/scan"), Some(&body))?;
            let st = wait_lan(api, id, as_json)?;
            if s(&st, "phase") == "failed" {
                bail!(tr!("The scan failed: {}", s(&st, "error")));
            }
            let v = lan_hosts(api, &t)?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&json!({ "scan": st, "hosts": hosts, "lan": v.at("lan") }));
            }
            print_hosts(&hosts);
            if let Some(line) = lan_changes_line(st.at("changes")) {
                ui::tell(color::PLAIN, &line);
            }
        }
        LanAction::Check { tunnel, host, ports, json: as_json } => {
            let (t, h) = host_or_ask(&tunnel, &host, "check")?;
            let h = &h;
            let id = t.at("id").as_i64().unwrap_or_default();
            let hid = h["id"].as_i64().unwrap_or_default();
            let mut body = json!({});
            if !ports.is_empty() {
                body.put("ports", json!(ports));
            }
            api.json(Method::POST, &format!("/api/reverse/server/{id}/lan/hosts/{hid}/check"), Some(&body))?;
            let st = wait_lan(api, id, as_json)?;
            if s(&st, "phase") == "failed" {
                bail!(tr!("The check failed: {}", s(&st, "error")));
            }
            let v = lan_hosts(api, &t)?;
            let now = v.at("hosts").as_array().and_then(|a| a.iter().find(|x| x.at("id").as_i64() == Some(hid)).cloned()).unwrap_or(Value::Null);
            if as_json {
                return print_json(&json!({ "scan": st, "host": now }));
            }
            let answered = st.at("hosts_found").as_u64().unwrap_or(0) > 0;
            let ports = now.at("open_ports").as_array().map(|p| p.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            if answered {
                ui::say_out(ui::Mark::Ok, &tr!("{} answered: ports {}.", s(&now, "address"), if ports.is_empty() { "-" } else { &ports }));
            } else {
                ui::say_out(ui::Mark::Off, &tr!("{} didn't answer on any of the ports tried.", s(h, "address")));
            }
            if let Some(line) = lan_changes_line(st.at("changes")).filter(|_| answered) {
                ui::tell(color::PLAIN, &line);
            }
        }
        LanAction::Schedule { tunnel, every, subnets, ports, no_identify, account, json: as_json } => {
            let t = tunnel_or_ask(&tunnel, "schedule", choose::For::Look)?;
            let id = t.at("id").as_i64().unwrap_or_default();
            let path = format!("/api/reverse/server/{id}/lan/schedule");
            let shown = match every.as_deref().map(parse_every).transpose()? {
                None => api.get(&path)?,
                Some(0) => {
                    api.json(Method::DELETE, &path, None)?;
                    ui::say(ui::Mark::Ok, &tr!("Stopped the rescans of {}.", name_of(&t)));
                    Value::Null
                }
                Some(secs) => {
                    let mut body = json!({ "every_secs": secs, "identify": !no_identify });
                    if !subnets.is_empty() {
                        body.put("subnets", json!(subnets));
                    }
                    if !ports.is_empty() {
                        body.put("ports", json!(ports));
                    }
                    if let Some(a) = &account {
                        body.put("username", json!(a));
                    }
                    api.json(Method::PUT, &path, Some(&body))?
                }
            };
            if as_json {
                return print_json(&shown);
            }
            match lan_schedule_line(&shown, local_offset()) {
                Some(line) => ui::say_out(ui::Mark::Ok, &line),
                None if every.is_none() => ui::say_out(ui::Mark::Off, &tr!("No scheduled rescan for {name}. Set one with: telepy lan schedule {name} --every 6h", name = name_of(&t))),
                None => {}
            }
        }
        LanAction::Map { tunnel } => {
            let t = tunnel_or_ask(&tunnel, "map", choose::For::Look)?;
            let v = lan_hosts(api, &t)?;
            let hosts = v.at("hosts").as_array().cloned().unwrap_or_default();
            let networks: Vec<String> = v.at("lan").at("networks").as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let device: Vec<String> = t.at("endpoint").at("lan").as_array().into_iter().flatten().filter_map(|a| a.at("ip").as_str()).map(str::to_string).collect();
            let paint = |c: char| {
                let style = match c {
                    'G' => color::BOLD,
                    'D' => color::GOOD,
                    'x' => color::WARN,
                    '.' | '-' => color::DIM,
                    _ => color::PLAIN,
                };
                color::out(style, &c.to_string())
            };
            let lines = lan_map_lines(&networks, &hosts, &device, &paint);
            for (i, line) in lines.iter().enumerate() {
                // 最後一行是圖例：給人看時淡色，放不下就在兩個項目之間折。/ The last line is the legend: dim for people, and broken between two items when it does not fit.
                if ui::human() && i.saturating_add(1) == lines.len() {
                    for l in ui::wrap_items(&line.split("  ").collect::<Vec<_>>(), "  ", ui::prose_width(color::Stream::Out)) {
                        outln!("{}", color::out(color::DIM, &l));
                    }
                } else {
                    outln!("{line}");
                }
            }
        }
        LanAction::Wake { tunnel, host, account } => {
            let (t, h) = host_or_ask(&tunnel, &host, "wake")?;
            let h = &h;
            let mut body = json!({});
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            let r = api.json(Method::POST, &format!("/api/reverse/server/{}/lan/hosts/{}/wake", t.at("id"), h.at("id")), Some(&body))?;
            let (address, mac, tool) = (s(h, "address"), s(&r, "mac"), s(&r, "tool"));
            let said = match s(&r, "broadcast") {
                "" => tr!("Sent a wake-up packet for {address} ({mac}) with {tool}."),
                to => tr!("Sent a wake-up packet for {address} ({mac}) to {to} with {tool}."),
            };
            ui::say_out(ui::Mark::Ok, &said);
            ui::hint(&tr!("It usually takes 10–60 s to start. Then: telepy lan check {} {}", name_of(&t), s(h, "address")));
        }
        LanAction::Os { tunnel, host, smb_port, account, json: as_json } => {
            let (t, h) = host_or_ask(&tunnel, &host, "os")?;
            let h = &h;
            let mut body = json!({});
            if let Some(a) = &account {
                body.put("username", json!(a));
            }
            if let Some(p) = smb_port {
                body.put("smb_port", json!(p));
            }
            eoutln!("{}", color::err(color::DIM, &tr!("Asking {} through {}…", s(h, "address"), name_of(&t))));
            let r = api.json_timeout(Method::POST, &format!("/api/reverse/server/{}/lan/hosts/{}/os", t.at("id"), h.at("id")), Some(&body), Some(Duration::from_secs(150)))?;
            if as_json {
                return print_json(r.at("os_check"));
            }
            if ui::human() {
                out!("{}", os_human(r.at("os_check"), ui::prose_width(color::Stream::Out), color::enabled(color::Stream::Out)));
            } else {
                for line in os_lines(r.at("os_check")) {
                    outln!("{line}");
                }
            }
        }
        LanAction::Edit { tunnel, host, label, user, port, labels, note } => {
            // 沒說要改什麼：先說，不要等選完才說。/ Nothing to change: said first, not after a host was picked.
            if label.is_none() && user.is_none() && port.is_none() && labels.is_none() && note.is_none() {
                bail!(ts!("Nothing to change: give --label, --user, --port, --labels or --note."));
            }
            let (t, h) = host_or_ask(&tunnel, &host, "edit")?;
            let h = &h;
            let mut body = json!({});
            if let Some(x) = label {
                body.put("label", json!(x));
            }
            if let Some(x) = user {
                body.put("username", json!(x));
            }
            if let Some(x) = port {
                body.put("ssh_port", json!(x));
            }
            if let Some(x) = labels {
                body.put("labels", json!(x.split(',').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>()));
            }
            if let Some(x) = note {
                body.put("notes", json!(x));
            }
            if body.as_object().is_some_and(|o| o.is_empty()) {
                bail!(ts!("Nothing to change: give --label, --user, --port, --labels or --note."));
            }
            let r = api.json(Method::PATCH, &format!("/api/reverse/server/{}/lan/hosts/{}", t.at("id"), h.at("id")), Some(&body))?;
            print_lan_host(&r);
        }
        LanAction::Watch { tunnel, host, off } => {
            let (t, h) = host_or_ask(&tunnel, &host, "watch")?;
            let h = &h;
            let method = if off { Method::DELETE } else { Method::PUT };
            api.json(method, &format!("/api/reverse/server/{}/lan/hosts/{}/watch", t.at("id"), h.at("id")), None)?;
            if off {
                ui::say(ui::Mark::Ok, &tr!("No longer watching {}.", s(h, "address")));
            } else {
                ui::say(ui::Mark::Ok, &tr!("Watching {}: you'll be told when a scan finds it gone, back or with other ports.", s(h, "address")));
            }
        }
        LanAction::Show { tunnel, host, json: as_json } => {
            let (_, h) = host_or_ask(&tunnel, &host, "show")?;
            let h = &h;
            if as_json {
                return print_json(h);
            }
            print_lan_host(h);
        }
        LanAction::Add { tunnel, address, label, user, port } => {
            let t = tunnel_of(&tunnel)?;
            let body = json!({ "address": address, "label": label, "username": user, "ssh_port": port });
            let h = api.json(Method::POST, &format!("/api/reverse/server/{}/lan/hosts", t.at("id")), Some(&body))?;
            // 終端機上把 id 寫進那句話；接到管線時（`ID=$(telepy lan add …)`）照舊單獨印 id。
            // On a terminal the id is part of the sentence; into a pipe (`ID=$(telepy lan add …)`) it is printed alone, as before.
            if ui::human() {
                ui::say(ui::Mark::Ok, &tr!("Added {} behind {} (host {}).", s(&h, "address"), name_of(&t), h.at("id")));
            } else {
                outln!("{}", h.at("id"));
                ui::say(ui::Mark::Ok, &tr!("Added {} behind {}.", s(&h, "address"), name_of(&t)));
            }
        }
        LanAction::Rm { tunnel, host } => {
            let (t, h) = host_or_ask(&tunnel, &host, "rm")?;
            let h = &h;
            api.json(Method::DELETE, &format!("/api/reverse/server/{}/lan/hosts/{}", t.at("id"), h.at("id")), None)?;
            ui::say(ui::Mark::Ok, &tr!("Removed {} from {}.", s(h, "address"), name_of(&t)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Vec<Value> {
        vec![
            json!({ "id": 3, "address": "192.168.1.20", "label": "printer", "hostname": "", "open_ports": [80, 631], "identity": { "kind": "printer" } }),
            json!({ "id": 1, "address": "192.168.1.1", "label": "", "hostname": "router.lan", "open_ports": [53, 80], "gateway": true, "identity": { "product": "OpenWrt" } }),
            json!({ "id": 2, "address": "192.168.1.5", "label": "", "hostname": "", "open_ports": [22], "own": true }),
            json!({ "id": 4, "address": "192.168.1.30", "label": "Printer", "hostname": "", "open_ports": [], "missing": true }),
            json!({ "id": 5, "address": "192.168.1.40", "label": "3", "hostname": "", "open_ports": [] }),
            json!({ "id": 6, "address": "192.168.1.50", "label": "printer", "hostname": "", "open_ports": [] }),
        ]
    }

    /// 打的字整個是一台的名稱或位址就是那一台。有標籤的，掃描到的主機名稱沒寫在選單上，只幫忙找：不能搶走名稱真的叫那樣的那一台，直接打指令也不認它。
    /// What is typed is a host when it is its whole name or address. With a label, the host name a scan found isn't shown and only helps to find it: it must not win over the host that is really called that,
    /// and a command given that name doesn't take it either.
    #[test]
    fn a_name_the_menu_does_not_show_only_helps_to_find_a_host() {
        let hosts = [
            json!({ "id": 1, "address": "192.168.1.20", "label": "backup", "hostname": "nas", "open_ports": [] }),
            json!({ "id": 2, "address": "192.168.1.2", "label": "NAS", "hostname": "", "open_ports": [] }),
            json!({ "id": 3, "address": "192.168.1.3", "label": "old-nas", "hostname": "attic", "open_ports": [] }),
            json!({ "id": 4, "address": "192.168.1.4", "label": "", "hostname": "nas-2", "open_ports": [] }),
        ];
        for (typed, picked) in [("nas", 2), ("NAS", 2), ("192.168.1.2", 2), ("nas-2", 4), ("attic", 3), ("backup", 1)] {
            assert_eq!(picked_by(&hosts, typed), Some(json!(picked)), "{typed}");
        }
        assert_eq!(find_host(&hosts, "nas").map(|h| &h["id"]), Some(&json!(2)));
        assert!(find_host(&hosts, "attic").is_none());
    }

    /// 在選單上打這幾個字再按 Enter，拿到的是哪一台的編號（列的順序跟 `hosts` 的不一樣）；None = 什麼都沒選。
    /// The id of the host that typing this in the menu and pressing Enter takes (the rows are in another order than `hosts`); None = nothing is picked.
    fn picked_by(hosts: &[Value], typed: &str) -> Option<Value> {
        let (order, list) = host_menu(hosts, String::new(), "");
        pick::taken(list, typed).map(|at| hosts[order[at]]["id"].clone())
    }

    /// 整個打出來的標籤或位址，在選單上和直接寫在指令裡，說的是同一台：位址在標籤前面，標籤是一字不差的先，沒有才看只差大小寫的。
    /// A label or an address typed in full means the same host in the menu as on the command line: an address goes before a label, and of the labels the one to the letter first, then one that differs in case.
    #[test]
    fn the_menu_takes_the_host_that_the_command_would() {
        let hosts = [
            json!({ "id": 1, "address": "192.168.1.2", "label": "NAS", "hostname": "", "open_ports": [] }),
            json!({ "id": 2, "address": "nas", "label": "backup", "hostname": "", "open_ports": [] }),
            json!({ "id": 3, "address": "192.168.1.9", "label": "", "hostname": "tv", "open_ports": [] }),
            json!({ "id": 4, "address": "192.168.1.10", "label": "TV", "hostname": "", "open_ports": [80] }),
            json!({ "id": 80, "address": "192.168.1.11", "label": "", "hostname": "pi", "open_ports": [] }),
            json!({ "id": 6, "address": "192.168.1.12", "label": "printer", "hostname": "", "open_ports": [] }),
            json!({ "id": 7, "address": "192.168.1.13", "label": "Printer", "hostname": "", "open_ports": [] }),
        ];
        for (typed, id) in [("nas", 2), ("NAS", 1), ("backup", 2), ("Backup", 2), ("192.168.1.2", 1), ("tv", 4), ("TV", 4), ("192.168.1.9", 3), ("printer", 6), ("Printer", 7), ("PRINTER", 6)] {
            assert_eq!((picked_by(&hosts, typed), find_host(&hosts, typed).map(|h| &h["id"])), (Some(json!(id)), Some(&json!(id))), "{typed}");
        }
        // 選單上沒有編號：數字說的是 port。/ The menu shows no ids: a number means a port.
        assert_eq!((picked_by(&hosts, "80"), picked_by(&hosts, "Pi")), (Some(json!(4)), Some(json!(80))));
    }

    /// 選單上沒有寫編號：它不能讓一台主機出現，更不能贏過真的開著那個 port 的那一台。整個打出來的 port 先，不是剛好有那幾個數字的。
    /// The menu shows no ids: an id must not bring a host up, let alone win over the one that has that port open. A port typed in full goes first, not one that merely holds those digits.
    #[test]
    fn a_number_in_the_host_menu_is_an_open_port() {
        let host = |id: i64, address: &str, ports: &[u16]| json!({ "id": id, "address": address, "label": "", "hostname": "", "open_ports": ports });
        let hosts = [host(180, "192.168.1.5", &[22]), host(7, "192.168.1.6", &[8080]), host(80, "192.168.1.7", &[80, 443]), host(443, "192.168.1.9", &[])];
        let took = |typed: &str| picked_by(&hosts, typed).map(|id| hosts.iter().find(|h| h["id"] == id).unwrap()["address"].clone());
        for (typed, want) in [("80", Some("192.168.1.7")), ("443", Some("192.168.1.7")), ("180", None), ("808", Some("192.168.1.6")), ("22", Some("192.168.1.5"))] {
            assert_eq!(took(typed), want.map(Value::from), "{typed}");
        }
    }

    /// 打得出來的每一段字都打一次：指令認得的（編號不算，選單上沒有寫），選單上就是同一台；整個就是哪幾台寫在選單上的名稱的，拿到的只會是其中一台。
    /// Every text that can be typed is typed once: one the command knows (not by the id, which the menu doesn't show) is the same host in the menu; one that is the whole name the menu shows for some hosts takes only one of those.
    #[test]
    fn no_host_is_taken_for_another() {
        // 裝置自己和閘道排在前面、這次沒看到的在最後：列的順序跟主機表的不一樣。/ The device itself and the gateway go first and one not seen this time last: the rows are in another order than the hosts.
        let host = |id: i64, address: &str, label: &str, hostname: &str, ports: &[u16]| json!({ "id": id, "address": address, "label": label, "hostname": hostname, "open_ports": ports, "missing": id == 80, "gateway": id == 6, "own": id == 5 });
        let hosts = [
            host(80, "192.168.1.2", "nas-old", "nas", &[22]),
            host(22, "192.168.1.20", "nas", "", &[80]),
            host(3, "192.168.1.3", "NAS", "tv", &[443]),
            host(4, "192.168.1.4", "", "tv", &[]),
            host(5, "192.168.1.5", "TV", "", &[]),
            host(6, "192.168.1.6", "Café", "", &[]),
            host(7, "192.168.1.7", "192.168.1.2", "", &[]),
            host(8, "fd00::1", "", "", &[22]),
            host(9, "fd00::12", "Office: NAS", "", &[8022]),
            host(10, "192.168.1.8", "80", "", &[]),
        ];
        let text = |h: &Value, key: &str| h[key].as_str().unwrap().to_string();
        let names: Vec<String> = hosts.iter().flat_map(|h| [text(h, "address"), text(h, "label"), text(h, "hostname"), h["id"].to_string()]).collect();
        for typed in pick::every_text(&names) {
            let word = typed.trim();
            let took = picked_by(&hosts, &typed).and_then(|id| hosts.iter().find(|h| h["id"] == id));
            // 編號只有指令認得。/ Only the command goes by ids.
            let by_id = |h: &Value| h["id"].to_string() == word && text(h, "label") != word;
            if let Some(h) = find_host(&hosts, word).filter(|h| !by_id(h)) {
                assert_eq!(took.map(|t| &t["id"]), Some(&h["id"]), "{typed:?}");
            } else if hosts.iter().any(|h| name_in_menu(h).to_lowercase() == word.to_lowercase()) {
                assert!(took.is_some_and(|h| name_in_menu(h).to_lowercase() == word.to_lowercase()), "{typed:?}: {took:?}");
            }
        }
        assert_eq!(["CAFÉ", "office: nas"].map(|typed| find_host(&hosts, typed).map(|h| h["id"].clone())), [Some(json!(6)), Some(json!(9))]);
    }

    #[test]
    fn the_host_menu_lists_them_like_lan_ls_and_writes_each_so_that_it_reads_back() {
        let hosts = hosts();
        let (order, rows) = host_rows(&hosts);
        assert_eq!(order, [2, 1, 0, 4, 5, 3], "the device itself, the gateway, the others, those not seen last");
        let seen: Vec<(&str, &str, &str)> = rows.iter().map(|r| (r.name.as_str(), r.cells[0].text.as_str(), r.cells[1].text.as_str())).collect();
        // 沒有名字的就叫它的位址，位址那一格不重複寫。/ One without a name goes by its address, which is not repeated in its own cell.
        assert_eq!(seen[..3], [("192.168.1.5", "", ""), ("router.lan", "192.168.1.1", "OpenWrt"), ("printer", "192.168.1.20", "printer")]);
        assert_eq!((&rows[2].also[..], &rows[2].words[..]), (&["192.168.1.20", "80", "631"].map(String::from)[..], &["printer", ""].map(String::from)[..]), "its address is this host, a port typed in full is one it has open, and the id, which isn't shown, finds nothing");
        // 標籤、位址、編號，用第一個讀得回這一台的：重複的標籤、剛好是別台編號的標籤，都換成位址。
        // The label, the address, the id: the first that reads back as this host. A label taken twice or one that is another host's id gives way to the address.
        for (at, want) in [(0, "printer"), (1, "192.168.1.1"), (2, "192.168.1.5"), (3, "Printer"), (4, "192.168.1.40"), (5, "192.168.1.50")] {
            let word = host_word(&hosts, &hosts[at]);
            assert_eq!(word, want);
            assert_eq!(find_host(&hosts, &word).map(|h| &h["id"]), Some(&hosts[at]["id"]), "{word}");
        }
    }
}
