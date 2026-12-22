//! 通道清單（dashboard）、名稱 → 通道與帳號、`telepy ls`、`telepy status`。
//! The tunnel list (dashboard), a name → its tunnel and account, `telepy ls`, `telepy status`.

use super::*;

// ---------------------------------------------------------------- tunnels

pub(crate) struct Dashboard {
    pub(crate) tunnels: Vec<Value>,
    pub(super) latency: Value,
}

pub(crate) fn dashboard(api: &Api) -> Result<Dashboard> {
    let d = ui::wait("Reading your tunnels", || api.get("/api/reverse/server/dashboard"))?;
    // 少了清單不能當成「沒有通道」：之後的指令照這份清單做事。/ A missing list is not "no tunnels": what follows acts on it.
    let tunnels = d.at("tunnels").as_array().cloned().ok_or_else(|| anyhow!("Telepy's answer has no tunnel list; try again, or update telepy (`telepy update`)."))?;
    // Tab 補完的名字順手更新；CI 用環境變數的 token 時不留檔。/ Tab completion's names, refreshed on the way; none written for a token from the environment (CI).
    if api.is_stored() {
        complete::remember_tunnels(&api.server, &tunnels);
    }
    Ok(Dashboard { tunnels, latency: d.at("latency").clone() })
}

pub(crate) fn name_of(t: &Value) -> &str {
    s(t, "host_friendly_name")
}

pub(super) fn find_tunnel<'a>(tunnels: &'a [Value], name: &str) -> Option<&'a Value> {
    tunnels.iter().find(|t| name_of(t) == name).or_else(|| name.parse::<i64>().ok().and_then(|id| tunnels.iter().find(|t| t["id"].as_i64() == Some(id))))
}

/// `<tunnel>[@account]`（或 `account@tunnel`）→ 隧道 + 帳號。/ A target → the tunnel and the account.
pub(crate) fn resolve(tunnels: &[Value], raw: &str) -> Result<(Value, Option<String>)> {
    // 沒給通道名稱（`""`、`@帳號`）：看得到的只有一條時就是它（通道 token 永遠如此）。
    // No tunnel name (`""`, `@account`): the only tunnel in sight, when there is just one (always so for a tunnel token).
    let bare = raw.trim();
    if bare.is_empty() || bare.starts_with('@') {
        let account = bare.strip_prefix('@').filter(|a| !a.is_empty()).map(str::to_string);
        return match tunnels {
            [only] => Ok((only.clone(), account)),
            [] => bail!("There are no tunnels you can use."),
            _ => bail!("Name a tunnel. You can use: {}", tunnels.iter().map(name_of).collect::<Vec<_>>().join(", ")),
        };
    }
    for c in target::candidates(raw) {
        if let Some(t) = find_tunnel(tunnels, &c.tunnel) {
            return Ok((t.clone(), c.account));
        }
    }
    let names: Vec<&str> = tunnels.iter().map(name_of).collect();
    bail!("No tunnel called '{raw}'. You can use: {}", if names.is_empty() { "(none)".to_string() } else { names.join(", ") })
}

/// 這條隧道上要用哪個帳號（給了就照給的、否則預設、否則唯一的那個）。/ Which device account to use.
pub(super) fn account(api: &Api, tunnel: &Value, wanted: Option<&str>) -> Result<(i64, String)> {
    let id = tunnel["id"].as_i64().unwrap_or_default();
    let v = api.get(&format!("/api/reverse/server/{id}/usernames"))?;
    let list: Vec<(i64, String)> = v.at("usernames").as_array().map(|a| a.iter().map(|u| (u.at("id").as_i64().unwrap_or_default(), s(u, "username").to_string())).collect()).unwrap_or_default();
    let names = || list.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    if list.is_empty() {
        bail!("You have no accounts on '{}'. Ask its owner to allow one.", name_of(tunnel));
    }
    if let Some(w) = wanted {
        return list.iter().find(|(_, n)| n == w).cloned().ok_or_else(|| anyhow!("'{w}' is not an account you can use on '{}'. Allowed: {}", name_of(tunnel), names()));
    }
    if let Some(d) = v.at("default_username_id").as_i64() {
        if let Some(hit) = list.iter().find(|(i, _)| *i == d) {
            return Ok(hit.clone());
        }
    }
    if let (1, Some(only)) = (list.len(), list.first()) {
        return Ok(only.clone());
    }
    Err(choose::SeveralAccounts { id, tunnel: name_of(tunnel).to_string(), accounts: list.into_iter().map(|(_, n)| n).collect() }.into())
}

pub(super) fn label_list(t: &Value) -> Vec<String> {
    t["labels"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn group_ids(api: &Api, group: &str) -> Result<Option<i64>> {
    let v = api.get("/api/reverse/tunnel-groups")?;
    let groups = v.at("groups").as_array().cloned().unwrap_or_default();
    let hit = groups.iter().find(|g| s(g, "name").eq_ignore_ascii_case(group) || g["id"].as_i64().map(|i| i.to_string()) == Some(group.to_string()));
    match hit {
        Some(g) => Ok(g["id"].as_i64()),
        None => bail!("No tunnel group called '{group}'. Yours: {}", groups.iter().map(|g| s(g, "name")).collect::<Vec<_>>().join(", ")),
    }
}

fn group_names(api: &Api) -> HashMap<i64, String> {
    api.get("/api/reverse/tunnel-groups")
        .ok()
        .and_then(|v| v.at("groups").as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|g| Some((g["id"].as_i64()?, s(g, "name").to_string())))
        .collect()
}

pub(super) fn latency_of(d: &Dashboard, t: &Value) -> Option<f64> {
    d.latency.get(t["reverse_port"].as_i64().unwrap_or_default().to_string()).and_then(Value::as_f64)
}

pub(super) fn filter_tunnels(api: &Api, d: &Dashboard, labels: &[String], group: Option<&str>, online: bool) -> Result<Vec<Value>> {
    let gid = match group {
        Some(g) => group_ids(api, g)?,
        None => None,
    };
    Ok(d.tunnels
        .iter()
        .filter(|t| labels.iter().all(|l| target::label_matches(&label_list(t), l)))
        .filter(|t| gid.is_none() || t["group_id"].as_i64() == gid)
        .filter(|t| !online || matches!(s(t, "health"), "online" | "degraded"))
        .cloned()
        .collect())
}

/// 每條隧道我能用的帳號（並行查；也記給 Tab 補完）。/ The accounts I may use on each tunnel, fetched in parallel (and noted for Tab completion).
fn accounts_of(api: &Api, tunnels: &[Value]) -> Vec<Vec<String>> {
    let found = accounts_fetch(api, tunnels);
    if api.is_stored() {
        let ids = tunnels.iter().map(|t| t["id"].as_i64().unwrap_or_default());
        complete::remember_accounts(&api.server, &ids.zip(found.iter().cloned()).collect::<Vec<_>>());
    }
    found
}

fn accounts_fetch(api: &Api, tunnels: &[Value]) -> Vec<Vec<String>> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = tunnels
            .iter()
            .map(|t| {
                let id = t["id"].as_i64().unwrap_or_default();
                scope.spawn(move || {
                    api.get(&format!("/api/reverse/server/{id}/usernames"))
                        .ok()
                        .and_then(|v| v.at("usernames").as_array().map(|a| a.iter().map(|u| s(u, "username").to_string()).collect()))
                        .unwrap_or_default()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    })
}

pub(crate) fn ls(api: &Api, a: &LsArgs) -> Result<()> {
    let d = dashboard(api)?;
    let list = filter_tunnels(api, &d, &a.label, a.group.as_deref(), a.online)?;
    let accounts = accounts_of(api, &list);
    let groups = group_names(api);
    if a.json {
        let out: Vec<Value> = list
            .iter()
            .zip(&accounts)
            .map(|(t, acc)| {
                json!({
                    "id": t["id"], "name": name_of(t), "health": t["health"], "latency_ms": latency_of(&d, t),
                    "accounts": acc, "labels": t["labels"], "group": t["group_id"].as_i64().and_then(|g| groups.get(&g)),
                    "last_seen_at": t["last_seen_at"], "permission": t["user_permission"], "pinned": t["pinned"],
                })
            })
            .collect();
        return print_json(&Value::Array(out));
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, &format!("No tunnels{}.", if a.label.is_empty() && a.group.is_none() && !a.online { "" } else { " match" }));
        return Ok(());
    }
    let n = now();
    let rows: Vec<Vec<String>> = list
        .iter()
        .zip(&accounts)
        .map(|(t, acc)| {
            vec![
                name_of(t).to_string(),
                s(t, "health").to_string(),
                table::ms(latency_of(&d, t)),
                if acc.is_empty() { "-".into() } else { acc.join(",") },
                label_list(t).join(" "),
                t["group_id"].as_i64().and_then(|g| groups.get(&g).cloned()).unwrap_or_default(),
                if s(t, "health") == "online" || s(t, "health") == "degraded" { "now".into() } else { table::ago(t["last_seen_at"].as_str(), n) },
            ]
        })
        .collect();
    print_table_sparing(&["NAME", "HEALTH", "LATENCY", "ACCOUNTS", "LABELS", "GROUP", "SEEN"], &rows, &["GROUP"], |col, text| match col {
        1 => color::health(text),
        _ if text == "-" => color::DIM,
        _ => color::PLAIN,
    });
    let online = list.iter().filter(|t| s(t, "health") == "online").count();
    ui::footer(&format!("{} tunnel{}, {online} online", list.len(), if list.len() == 1 { "" } else { "s" }));
    Ok(())
}

/// 裝置的位址與連線（`status` 印的那幾行）：對外 IP（附國家 / 網路業者）、Telepy 看到的來源（跟對外 IP 不同時：
/// 中間有代理或 NAT）、每張內網網卡的位址、現在連了多久或最後一次看到是什麼時候。
/// The device's addresses and connection, as `status` prints them: the public IP (with country / network owner), the
/// source Telepy sees when it differs (a proxy or NAT in between), every LAN interface's address, and since when it is
/// connected or when it was last seen.
pub(crate) fn address_lines(e: &Value) -> Vec<(&'static str, String)> {
    let place = |g: &Value| {
        let parts: Vec<&str> = ["country", "org"].iter().filter_map(|k| g[*k].as_str()).filter(|v| !v.is_empty()).collect();
        if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
    };
    let mut out = Vec::new();
    let seen = e["ip"].as_str();
    let public = e["public_ip"].as_str();
    if let Some(ip) = public.or(seen) {
        out.push(("address", format!("{ip}{}", place(if public.is_some() { &e["public_geo"] } else { &e["geo"] }))));
    }
    if let (Some(p), Some(from)) = (public, seen) {
        if p != from {
            out.push(("seen from", from.to_string()));
        }
    }
    for l in e["lan"].as_array().into_iter().flatten() {
        if let Some(ip) = l["ip"].as_str() {
            let prefix = l["prefix"].as_u64().map(|p| format!("/{p}")).unwrap_or_default();
            let iface = l["iface"].as_str().filter(|v| !v.is_empty()).map(|v| format!(" ({v})")).unwrap_or_default();
            out.push(("lan", format!("{ip}{prefix}{iface}")));
        }
    }
    match (e["live"].as_bool(), e["connected_at"].as_str(), e["last_seen_at"].as_str()) {
        (Some(true), Some(at), _) => out.push(("connected", format!("since {at}"))),
        (Some(false), _, Some(at)) => out.push(("last seen", at.to_string())),
        _ => {}
    }
    out
}

/// `status` 給人看的樣子：同樣的資訊分成四組（通道、位址、裝置、上線率）。
/// `status` for people: the same facts in four groups (the tunnel, its addresses, the device, uptime).
fn status_groups(t: &Value, latency: Option<f64>, acc: &[String], conn: &Value, facts: &Value) -> Vec<ui::Group> {
    let mut tunnel = ui::Group::new("Tunnel");
    tunnel.row("name", name_of(t)).styled(color::BOLD);
    tunnel.row("health", s(t, "health")).styled(color::health(s(t, "health")));
    tunnel.row("latency", table::ms(latency));
    tunnel.row("accounts", if acc.is_empty() { "-".to_string() } else { acc.join(", ") });
    if !label_list(t).is_empty() {
        tunnel.row("labels", label_list(t).join("  "));
    }
    tunnel.row("permission", s(t, "user_permission"));
    if t["require_step_up"].as_bool() == Some(true) {
        tunnel.row("note", "this tunnel asks to confirm it's you").hint("tokens can't open sessions on it");
    }
    let mut addresses = ui::Group::new("Addresses");
    for (k, v) in address_lines(&t["endpoint"]) {
        // 時間寫成這台電腦的時區，附上多久了。/ Times in this computer's zone, with how long that is.
        let v = match k {
            "connected" => v.strip_prefix("since ").map(|at| format!("since {}", ui::moment(at, now()))).unwrap_or(v),
            "last seen" => ui::moment(&v, now()),
            _ => v,
        };
        addresses.row(k, v);
    }
    let mut device = ui::Group::new("Device");
    if let Some(h) = t.at("endpoint").at("hostname").as_str() {
        device.row("hostname", h);
    }
    if facts.is_object() {
        for k in ["os", "kernel", "uptime", "load", "disk", "memory"] {
            if let Some(v) = facts.get(k).filter(|v| !v.is_null()) {
                device.row(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        for w in facts["warnings"].as_array().cloned().unwrap_or_default() {
            device.row("warning", w.as_str().map(str::to_string).or_else(|| w.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| w.to_string())).styled(color::WARN);
        }
    }
    let mut uptime = ui::Group::new("Uptime");
    let pct = |v: &Value| v.as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into());
    if conn.is_object() {
        uptime.row("24 hours", pct(conn.at("uptime").at("h24")));
        uptime.row("7 days", pct(conn.at("uptime").at("d7")));
    }
    vec![tunnel, addresses, device, uptime]
}

pub(crate) fn status(api: &Api, a: &StatusArgs) -> Result<()> {
    let d = dashboard(api)?;
    // 沒填、而且看得到好幾條：在終端機上就讓人選（只有一條時照舊就是它）。/ Left out with several in sight: on a terminal, pick (with only one it is that one, as before).
    let target = match &a.tunnel {
        Some(named) => named.clone(),
        None if d.tunnels.len() > 1 && pick::may_ask(a.json) => choose::device(api, &d, "status", choose::For::Look, false)?,
        None => String::new(),
    };
    let (t, _) = resolve(&d.tunnels, &target)?;
    let id = t.at("id").as_i64().unwrap_or_default();
    let conn = ui::wait("Reading its connections", || api.get(&format!("/api/reverse/server/{id}/connections"))).unwrap_or(Value::Null);
    let acc = accounts_of(api, std::slice::from_ref(&t)).pop().unwrap_or_default();
    let facts = t.at("endpoint").at("facts").clone();
    if a.json {
        return print_json(&json!({ "tunnel": t, "latency_ms": latency_of(&d, &t), "accounts": acc, "connections": conn, "facts": facts }));
    }
    if ui::human() {
        ui::print(&status_groups(&t, latency_of(&d, &t), &acc, &conn, &facts));
        return Ok(());
    }
    let line = |k: &str, v: String| outln!("{k:<12} {v}");
    line("name", color::out(color::BOLD, name_of(&t)));
    line("health", color::out(color::health(s(&t, "health")), s(&t, "health")));
    line("latency", table::ms(latency_of(&d, &t)));
    line("accounts", if acc.is_empty() { "-".into() } else { acc.join(", ") });
    line("labels", label_list(&t).join(" "));
    line("permission", s(&t, "user_permission").into());
    for (k, v) in address_lines(t.at("endpoint")) {
        line(k, v);
    }
    if let Some(h) = t.at("endpoint").at("hostname").as_str() {
        line("hostname", h.into());
    }
    let pct = |v: &Value| v.as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into());
    if conn.is_object() {
        line("uptime 24h", pct(conn.at("uptime").at("h24")));
        line("uptime 7d", pct(conn.at("uptime").at("d7")));
    }
    if facts.is_object() {
        for k in ["os", "kernel", "uptime", "load", "disk", "memory"] {
            if let Some(v) = facts.get(k).filter(|v| !v.is_null()) {
                line(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        for w in facts.at("warnings").as_array().cloned().unwrap_or_default() {
            outln!("{}      {}", color::out(color::WARN, "warning"), w.as_str().map(str::to_string).or_else(|| w.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| w.to_string()));
        }
    }
    if t.at("require_step_up").as_bool() == Some(true) {
        outln!("note         this tunnel asks to confirm it's you; tokens can't open sessions on it");
    }
    Ok(())
}
