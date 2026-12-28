//! 通道清單（dashboard）、名稱 → 通道與帳號、`telepy ls`、`telepy status`。
//! The tunnel list (dashboard), a name → its tunnel and account, `telepy ls`, `telepy status`.

use super::*;

// ---------------------------------------------------------------- tunnels

pub(crate) struct Dashboard {
    pub(crate) tunnels: Vec<Value>,
    pub(super) latency: Value,
}

pub(super) const DASHBOARD: &str = "/api/reverse/server/dashboard";

pub(crate) fn dashboard(api: &Api) -> Result<Dashboard> {
    read(api, DASHBOARD)
}

/// 同 [`dashboard`]，每一條連同我能用的帳號一起要（舊的伺服器不認得這個選項，就沒有那一欄：[`accounts_of`] 會自己去問）。
/// Like [`dashboard`], each tunnel with the accounts I may use on it (an older server does not know the option and leaves
/// them out: [`accounts_of`] then asks for them itself).
pub(super) fn dashboard_with_accounts(api: &Api) -> Result<Dashboard> {
    read(api, "/api/reverse/server/dashboard?accounts=true")
}

fn read(api: &Api, path: &str) -> Result<Dashboard> {
    let d = ui::wait(ts!("Reading your tunnels"), || api.get(path))?;
    // 少了清單不能當成「沒有通道」：之後的指令照這份清單做事。/ A missing list is not "no tunnels": what follows acts on it.
    let tunnels = d.at("tunnels").as_array().cloned().ok_or_else(|| anyhow!(ts!("Telepy's answer has no tunnel list; try again, or update telepy (`telepy update`).")))?;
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

/// 這段字有兩種讀法：是一條通道的名稱，也是另一條的 id（叫 `42` 的那條、id 是 42 的那條）。會刪通道、重啟通道的指令
/// 不收這種字（`two_readings`、`ambiguous_number`），而選完印給人照打的那一行只寫指令收的字（`rm_takes`、
/// `rejoin_takes`）：問的都是這同一條規則。純函式。
/// Text that reads two ways: the name of one tunnel and the id of another (the one called `42`, the one whose id is
/// 42). The commands that delete or restart a tunnel refuse such text (`two_readings`, `ambiguous_number`), and the
/// line printed after a pick for the person to type writes only text its command takes (`rm_takes`,
/// `rejoin_takes`): they all ask this one rule. Pure.
pub(crate) fn reads_two_ways<'a>(tunnels: &'a [Value], raw: &str) -> Option<(&'a Value, &'a Value)> {
    let id = raw.trim().parse::<i64>().ok()?;
    let by_name = tunnels.iter().find(|t| name_of(t) == raw.trim())?;
    let by_id = tunnels.iter().find(|t| t.at("id").as_i64() == Some(id))?;
    (by_name.at("id") != by_id.at("id")).then_some((by_name, by_id))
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
            [] => bail!(ts!("There are no tunnels you can use.\n  `telepy join` adds this computer as a device; `telepy join --print` prints the command that adds another one.")),
            _ => bail!(tr!("Name a tunnel. You can use: {}", target::listed(&tunnels.iter().map(name_of).collect::<Vec<_>>()))),
        };
    }
    for c in target::candidates(raw) {
        if let Some(t) = find_tunnel(tunnels, &c.tunnel) {
            return Ok((t.clone(), c.account));
        }
    }
    let names: Vec<&str> = tunnels.iter().map(name_of).collect();
    bail!("{}", target::unknown(&tr!("No tunnel called '{raw}'"), raw, &names))
}

/// 這個有 `/` 的字，指令讀出來是不是一台裝置：名稱裡有 `/` 的通道（很舊的名稱；現在取不了），或那條通道上我能用的、名稱裡有
/// `/` 的帳號（`has_account`；只在靠它才分得出來時才問，問不到就是錯誤，不能當成沒有）。`telepy ssh` 對這種字保留原本的意思，
/// 其他有 `/` 的字才是「裝置後面的主機」：後來才有的寫法不能把原本連得到的地方換成別台。答案就是 [`resolve`] 的答案，不另外
/// 寫一套比對：自己寫的那一版在兩條通道都對得上時（`box@pi/nas`，有 `box` 也有 `pi/nas`）選的跟 `resolve` 不一樣。**執行、
/// 選完印的那一行、Tab、`lan ls` 的提示都問這一個函式**：telepy 自己寫出來的字若會被讀成那台裝置，就不寫（照抄會連到另一台）。
/// Whether a word with a `/` in it, read as the commands read it, is a device: a tunnel with a `/` in its name (a very
/// old name; none can be given now), or an account with one that I may use on the tunnel (`has_account`; asked only where
/// that decides it, and not being able to tell is an error, never a no). `telepy ssh` keeps the old meaning for such a
/// word, and only any other word with a `/` is "a host behind the device": a spelling that came later must not turn a
/// place that was reached before into another machine. The answer is [`resolve`]'s own, not a second way of matching: a
/// hand-written one chose differently from `resolve` where two tunnels fit (`box@pi/nas` with both `box` and `pi/nas`
/// there). **Running, the line after a pick, Tab and the hint of `lan ls` all ask this one function**: a word telepy
/// itself writes that would be read as such a device is not written (copied, it would open another machine).
pub(crate) fn keeps_its_slash(tunnels: &[Value], word: &str, has_account: impl FnOnce(&Value, &str) -> Result<bool>) -> Result<bool> {
    if !word.contains('/') {
        return Ok(false);
    }
    match resolve(tunnels, word) {
        Ok((tunnel, _)) if name_of(&tunnel).contains('/') => Ok(true),
        // 通道的名稱裡沒有，`/` 就在帳號裡。/ Not in the tunnel's name, so the `/` is in the account.
        Ok((tunnel, Some(account))) => has_account(&tunnel, &account),
        _ => Ok(false),
    }
}

/// 要用的那一台：哪一條通道、哪個帳號。選單選出來的與打的字讀出來的（[`Device::typed`]）是同一種東西，之後的步驟都拿它，
/// 不再把它寫成字又讀回來（名稱是 `@box`、或是別條的編號時，讀回來會是別台）。
/// The device to use: which tunnel and which account. What a menu picked and what typed text reads as ([`Device::typed`])
/// are the same thing, and the steps after take it as it is, never written as text and read back (a name like `@box`, or
/// another tunnel's id, would read back as another device).
#[derive(Clone, Debug)]
pub(crate) struct Device {
    pub(crate) tunnel: Value,
    /// 指令列上說的帳號：打的，或選單裡剛選的；None = 沒說（預設的、唯一的那個）。/ The account the command line says:
    /// typed, or just picked in a menu; None = not said (the default one, the only one).
    pub(crate) account: Option<String>,
    /// 指令列上打的字；選單選的 = None。/ What was typed on the command line; None = picked in a menu.
    pub(super) typed: Option<String>,
    /// 伺服器答過的帳號（編號、名稱）：讀過帳號清單就記在這裡，之後不再讀。/ The account as the server answered (id,
    /// name): once the account list was read it is kept here and not read again.
    pub(crate) known: Option<(i64, String)>,
}

impl Device {
    /// 選單選的一條，帳號還沒說。/ A tunnel picked in a menu, no account said yet.
    pub(crate) fn of(tunnel: &Value) -> Self {
        Self { tunnel: tunnel.clone(), account: None, typed: None, known: None }
    }

    /// 打的字讀一次（[`resolve`]）：錯誤與讀法都跟原本一樣。/ Typed text, read once ([`resolve`]): the same reading and
    /// the same errors as ever.
    pub(crate) fn typed(tunnels: &[Value], raw: &str) -> Result<Self> {
        let (tunnel, account) = resolve(tunnels, raw)?;
        Ok(Self { tunnel, account, typed: Some(raw.to_string()), known: None })
    }

    /// 帳號定了（伺服器答的，或從它答的清單裡選的）：指令列上從此也說它。/ The account settled (the server's answer, or
    /// one picked from the list it gave): from now on the command line says it too.
    pub(super) fn with(self, known: (i64, String)) -> Self {
        Self { account: Some(known.1.clone()), known: Some(known), ..self }
    }

    /// 要用的帳號（編號、名稱）：伺服器答過就用那次的答案，否則現在問（[`account`]）。/ The account to use (id, name):
    /// the server's earlier answer when there is one, else asked now ([`account`]).
    pub(super) fn settled(&self, api: &Api) -> Result<(i64, String)> {
        match &self.known {
            Some(known) => Ok(known.clone()),
            None => account(api, &self.tunnel, self.account.as_deref()),
        }
    }
}

/// 問這條通道上我能用哪些帳號的路徑。/ The path that says which accounts I may use on this tunnel.
pub(super) fn usernames_of(tunnel: i64) -> String {
    format!("/api/reverse/server/{tunnel}/usernames")
}

/// [`usernames_of`] 的答案裡的帳號（編號、名稱）。/ The accounts (id, name) in the answer to [`usernames_of`].
fn answered(v: &Value) -> Vec<(i64, String)> {
    v.at("usernames").as_array().map(|a| a.iter().map(|u| (u.at("id").as_i64().unwrap_or_default(), s(u, "username").to_string())).collect()).unwrap_or_default()
}

/// 通道清單上連帶列出的、我能用的帳號（[`dashboard_with_accounts`]）；沒帶 = `None`。
/// The accounts I may use as the tunnel list itself gives them ([`dashboard_with_accounts`]); `None` = it doesn't.
fn given_accounts(tunnel: &Value) -> Option<Vec<String>> {
    Some(tunnel["accounts"].as_array()?.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// 這條通道上我能不能用這個帳號：清單帶了就看清單，沒帶才問；問不到是錯誤。/ Whether I may use this account on the tunnel: by the list where it gives them, else asked; not being able to read them is an error.
pub(super) fn has_account(api: &Api, tunnel: &Value, name: &str) -> Result<bool> {
    if let Some(given) = given_accounts(tunnel) {
        return Ok(given.iter().any(|a| a == name));
    }
    let v = ui::wait(ts!("Reading its accounts"), || api.get(&usernames_of(tunnel["id"].as_i64().unwrap_or_default())))?;
    Ok(answered(&v).iter().any(|(_, n)| n == name))
}

/// 這條隧道上要用哪個帳號（給了就照給的、否則預設、否則唯一的那個）。/ Which device account to use.
pub(super) fn account(api: &Api, tunnel: &Value, wanted: Option<&str>) -> Result<(i64, String)> {
    let id = tunnel["id"].as_i64().unwrap_or_default();
    let v = api.get(&usernames_of(id))?;
    let list = answered(&v);
    let names = || list.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(ts!(", "));
    if list.is_empty() {
        bail!(tr!("You have no accounts on '{}'. Ask its owner to allow one.", name_of(tunnel)));
    }
    if let Some(w) = wanted {
        return list.iter().find(|(_, n)| n == w).cloned().ok_or_else(|| anyhow!(tr!("'{w}' is not an account you can use on '{}'. Allowed: {}", name_of(tunnel), names())));
    }
    if let Some(d) = v.at("default_username_id").as_i64() {
        if let Some(hit) = list.iter().find(|(i, _)| *i == d) {
            return Ok(hit.clone());
        }
    }
    if let (1, Some(only)) = (list.len(), list.first()) {
        return Ok(only.clone());
    }
    Err(choose::SeveralAccounts { tunnel: name_of(tunnel).to_string(), accounts: list }.into())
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
        None => bail!(tr!("No tunnel group called '{group}'. Yours: {}", groups.iter().map(|g| s(g, "name")).collect::<Vec<_>>().join(ts!(", ")))),
    }
}

/// 群組的名字；問不到 = `None`。/ The groups' names; `None` = could not be read.
fn group_names(api: &Api) -> Option<HashMap<i64, String>> {
    let v = api.get("/api/reverse/tunnel-groups").ok()?;
    Some(v.at("groups").as_array()?.iter().filter_map(|g| Some((g["id"].as_i64()?, s(g, "name").to_string()))).collect())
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

/// 每條隧道我能用的帳號（也記給 Tab 補完）：清單帶了就用它的，沒帶（舊的伺服器）才一條一條問，並行；問不到的是 `None`，
/// 跟「一個都沒有」不同。
/// The accounts I may use on each tunnel (noted for Tab completion too): the list's own when it carries them, else (an
/// older server) asked one tunnel at a time, in parallel. `None` = could not be read, which is not "none".
fn accounts_of(api: &Api, tunnels: &[Value]) -> Vec<Option<Vec<String>>> {
    let found: Vec<_> = each(tunnels, |t| {
        given_accounts(t).or_else(|| {
            let v = api.get(&usernames_of(t["id"].as_i64().unwrap_or_default())).ok()?;
            Some(v.at("usernames").as_array()?.iter().map(|u| s(u, "username").to_string()).collect())
        })
    })
    .into_iter()
    .map(Option::flatten)
    .collect();
    if api.is_stored() {
        let known = tunnels.iter().zip(&found).filter_map(|(t, names)| Some((t["id"].as_i64()?, names.clone()?)));
        complete::remember_accounts(&api.server, &known.collect::<Vec<_>>());
    }
    found
}

/// 帳號那一格：`?` = 問不到，`-` = 一個都沒有。/ The accounts cell: `?` = could not be read, `-` = none.
fn accounts_cell(names: Option<&[String]>, between: &str) -> String {
    match names {
        None => "?".into(),
        Some([]) => "-".into(),
        Some(names) => names.join(between),
    }
}

pub(crate) fn ls(api: &Api, a: &LsArgs) -> Result<()> {
    let d = dashboard_with_accounts(api)?;
    let list = filter_tunnels(api, &d, &a.label, a.group.as_deref(), a.online)?;
    let grouped = list.iter().any(|t| t["group_id"].is_i64());
    let (accounts, groups) = ui::wait(ts!("Reading their accounts"), || {
        std::thread::scope(|scope| {
            let groups = scope.spawn(|| if grouped { group_names(api) } else { Some(HashMap::new()) });
            (accounts_of(api, &list), groups.join().ok().flatten())
        })
    });
    let group_of = |t: &Value| t["group_id"].as_i64().map(|g| groups.as_ref().map_or(Some("?".to_string()), |names| names.get(&g).cloned()));
    if a.json {
        let out: Vec<Value> = list
            .iter()
            .zip(&accounts)
            .map(|(t, acc)| {
                json!({
                    "id": t["id"], "name": name_of(t), "health": t["health"], "latency_ms": latency_of(&d, t),
                    "accounts": acc, "labels": t["labels"], "group": t["group_id"].as_i64().and_then(|g| groups.as_ref()?.get(&g)),
                    "last_seen_at": t["last_seen_at"], "left_at": t["left_at"], "permission": t["user_permission"], "pinned": t["pinned"],
                })
            })
            .collect();
        print_json(&Value::Array(out))?;
        say_unread(&accounts, groups.is_none());
        return Ok(());
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, if a.label.is_empty() && a.group.is_none() && !a.online { ts!("No tunnels.") } else { ts!("No tunnels match.") });
        return Ok(());
    }
    let n = now();
    let rows: Vec<Vec<String>> = list
        .iter()
        .zip(&accounts)
        .map(|(t, acc)| {
            vec![
                name_of(t).to_string(),
                lang::value::health(health_word(t)).to_string(),
                table::ms(latency_of(&d, t)),
                accounts_cell(acc.as_deref(), ","),
                label_list(t).join(" "),
                group_of(t).flatten().unwrap_or_default(),
                if s(t, "health") == "online" || s(t, "health") == "degraded" { ts!("now").into() } else { table::ago(t["last_seen_at"].as_str(), n) },
            ]
        })
        .collect();
    let headers = [ts!("NAME"), ts!("HEALTH"), ts!("LATENCY"), ts!("ACCOUNTS"), ts!("LABELS"), ts!("GROUP"), ts!("SEEN")];
    print_table_sparing(&headers, &rows, &[ts!("GROUP"), ts!("LABELS"), ts!("LATENCY")], |col, text| match col {
        1 => health_style(text),
        3 if text == "?" => color::WARN,
        _ if text == "-" => color::DIM,
        _ => color::PLAIN,
    });
    let online = list.iter().filter(|t| s(t, "health") == "online").count();
    ui::footer(&tr!("{}, {online} online", ui::count(list.len(), noun::TUNNEL)));
    say_unread(&accounts, groups.is_none());
    Ok(())
}

/// 清單裡有 `?` 時說一次是什麼意思。/ Says once what the `?`s in the list are.
fn say_unread(accounts: &[Option<Vec<String>>], groups_too: bool) {
    let unread = accounts.iter().filter(|a| a.is_none()).count();
    let said = match (unread, groups_too) {
        (0, false) => return,
        (0, true) => ts!("Couldn't read the groups (?); try again in a moment.").to_string(),
        (n, false) => tr!("Couldn't read the accounts of {} (?); try again in a moment.", ui::count(n, noun::TUNNEL)),
        (n, true) => tr!("Couldn't read the accounts of {} and the groups (?); try again in a moment.", ui::count(n, noun::TUNNEL)),
    };
    ui::say(ui::Mark::Warn, &said);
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

/// [`address_lines`] 的鍵給人看時的標籤（腳本拿到的是鍵本身）。/ The label people see for a key of [`address_lines`] (scripts get the key itself).
pub(crate) fn address_label(key: &str) -> &str {
    match key {
        "address" => ts!("address"),
        "seen from" => ts!("seen from"),
        "lan" => ts!("lan"),
        "connected" => ts!("connected"),
        "last seen" => ts!("last seen"),
        other => other,
    }
}

/// 列表上的狀態：離線、而且裝置說通道的服務在它那邊被移除了，就寫 `removed`（不會自己回來）；其他照 `health`。純函式。
/// The state a list shows: `removed` for an offline tunnel whose device said its service was removed there (it will
/// not come back by itself), else the tunnel's `health`. Pure.
pub(crate) fn health_word(t: &Value) -> &str {
    if s(t, "health") == "offline" && t["left_at"].as_str().is_some() {
        "removed"
    } else {
        s(t, "health")
    }
}

/// 表格裡印出來的那個說法是哪個狀態的顏色。/ The colour of the state a table cell's text stands for.
fn health_style(said: &str) -> anstyle::Style {
    ["online", "degraded", "offline", "removed", "never"].into_iter().find(|word| lang::value::health(word) == said).map_or(color::PLAIN, color::health)
}

/// 「在裝置上被移除了」那一句（沒有就 None）。/ The line for a tunnel removed on its device (None when it was not).
fn left_note(t: &Value) -> Option<String> {
    let at = t["left_at"].as_str().filter(|_| health_word(t) == "removed")?;
    let ago = table::ago(Some(at), now());
    Some(match t["left_from"].as_str() {
        Some(ip) => tr!("its service was uninstalled on the device {ago} (said from {ip})"),
        None => tr!("its service was uninstalled on the device {ago}"),
    })
}

/// `status` 給人看的樣子：同樣的資訊分成四組（通道、位址、裝置、上線率）。
/// `status` for people: the same facts in four groups (the tunnel, its addresses, the device, uptime).
fn status_groups(t: &Value, latency: Option<f64>, acc: Option<&[String]>, conn: &Value, facts: &Value) -> Vec<ui::Group> {
    let mut tunnel = ui::Group::new(ts!("Tunnel"));
    tunnel.row(ts!("name"), name_of(t)).styled(color::BOLD);
    tunnel.row(ts!("health"), lang::value::health(health_word(t))).styled(color::health(health_word(t)));
    if let Some(note) = left_note(t) {
        tunnel.row(ts!("removed"), note).hint(ts!("it stays offline until it is set up there again; delete the tunnel in Telepy if it is not coming back"));
    }
    tunnel.row(ts!("latency"), table::ms(latency));
    tunnel.row(ts!("accounts"), accounts_cell(acc, ts!(", ")));
    if !label_list(t).is_empty() {
        tunnel.row(ts!("labels"), label_list(t).join("  "));
    }
    tunnel.row(ts!("permission"), lang::value::permission(s(t, "user_permission")));
    if t["require_step_up"].as_bool() == Some(true) {
        tunnel.row(ts!("note"), ts!("this tunnel asks to confirm it's you")).hint(ts!("tokens can't open sessions on it"));
    }
    let mut addresses = ui::Group::new(ts!("Addresses"));
    for (k, v) in address_lines(&t["endpoint"]) {
        // 時間寫成這台電腦的時區，附上多久了。/ Times in this computer's zone, with how long that is.
        let v = match k {
            "connected" => v.strip_prefix("since ").map(|at| tr!("since {}", ui::moment(at, now()))).unwrap_or(v),
            "last seen" => ui::moment(&v, now()),
            _ => v,
        };
        addresses.row(address_label(k), v);
    }
    let mut device = ui::Group::new(ts!("Device"));
    if let Some(h) = t.at("endpoint").at("hostname").as_str() {
        device.row(ts!("hostname"), h);
    }
    if facts.is_object() {
        for (k, label) in [("os", ts!("os")), ("kernel", ts!("kernel")), ("uptime", ts!("uptime")), ("load", ts!("load")), ("disk", ts!("disk")), ("memory", ts!("memory"))] {
            if let Some(v) = facts.get(k).filter(|v| !v.is_null()) {
                device.row(label, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        for w in facts["warnings"].as_array().cloned().unwrap_or_default() {
            device.row(ts!("warning"), w.as_str().map(str::to_string).or_else(|| w.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| w.to_string())).styled(color::WARN);
        }
    }
    let mut uptime = ui::Group::new(ts!("Uptime"));
    let pct = |v: &Value| v.as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into());
    if conn.is_object() {
        uptime.row(ts!("24 hours"), pct(conn.at("uptime").at("h24")));
        uptime.row(ts!("7 days"), pct(conn.at("uptime").at("d7")));
    }
    vec![tunnel, addresses, device, uptime]
}

pub(crate) fn status(api: &Api, a: &StatusArgs) -> Result<()> {
    let d = dashboard_with_accounts(api)?;
    // 沒填、而且看得到好幾條：在終端機上就讓人選（只有一條時照舊就是它）。/ Left out with several in sight: on a terminal, pick (with only one it is that one, as before).
    let mut t = match &a.tunnel {
        None if d.tunnels.len() > 1 && pick::may_ask(a.json) => choose::device(api, &d, &["status"], choose::For::Look, false)?.tunnel,
        named => resolve(&d.tunnels, named.as_deref().unwrap_or(""))?.0,
    };
    let id = t.at("id").as_i64().unwrap_or_default();
    let conn = ui::wait(ts!("Reading its connections"), || api.get(&format!("/api/reverse/server/{id}/connections"))).unwrap_or(Value::Null);
    let acc = ui::wait(ts!("Reading its accounts"), || accounts_of(api, std::slice::from_ref(&t))).pop().flatten();
    // `tunnel` 給出去的樣子不因伺服器新舊而不同：帳號另有一欄。/ `tunnel` reads the same whatever the server's age: the accounts have a field of their own.
    if let Some(fields) = t.as_object_mut() {
        fields.remove("accounts");
    }
    let facts = t.at("endpoint").at("facts").clone();
    if a.json {
        return print_json(&json!({ "tunnel": t, "latency_ms": latency_of(&d, &t), "accounts": acc, "connections": conn, "facts": facts }));
    }
    if ui::human() {
        ui::print(&status_groups(&t, latency_of(&d, &t), acc.as_deref(), &conn, &facts));
        return Ok(());
    }
    let line = |k: &str, v: String| outln!("{k:<12} {v}");
    line("name", color::out(color::BOLD, name_of(&t)));
    line("health", color::out(color::health(health_word(&t)), health_word(&t)));
    if let Some(note) = left_note(&t) {
        line("removed", format!("{note}; it stays offline until it is set up there again"));
    }
    line("latency", table::ms(latency_of(&d, &t)));
    line("accounts", accounts_cell(acc.as_deref(), ", "));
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
