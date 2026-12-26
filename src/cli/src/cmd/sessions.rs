//! `telepy sessions`、`recordings`、`snippets`、`run`。
//! `telepy sessions`, `recordings`, `snippets`, `run`.

use super::*;

// ---------------------------------------------------------------- sessions / recordings / snippets

/// 選單裡的一列：通道在前，後面幾格是認得出它的事，最後是編號（`12`、`#12` 都是它）。打的字也比對後面那幾格。
/// A row of a menu: the tunnel first, then what tells it apart, the id last (`12` and `#12` both mean it). What is typed is looked for in those cells too.
fn listed(tunnel: &str, cells: &[&str], id: &Value) -> pick::Row {
    let cell = |text: String, right: bool| pick::Cell { text, style: color::DIM, right };
    let cells_: Vec<pick::Cell> = cells.iter().map(|c| cell(c.to_string(), false)).chain([cell(format!("#{id}"), true)]).collect();
    pick::Row { name: tunnel.to_string(), cells: cells_, also: vec![id.to_string(), format!("#{id}")], words: cells.iter().map(|c| c.to_string()).collect(), enabled: true, ..pick::Row::default() }
}

/// `sessions end` 選單的列。/ The rows of the menu of `sessions end`.
fn session_rows(list: &[Value], now: i64) -> Vec<pick::Row> {
    list.iter().map(|e| listed(s(&e["tunnel"], "name"), &[s(&e["user"], "username"), s(e, "kind"), s(e, "ip"), &table::ago(e["since"].as_str(), now), s(e, "client")], &e["id"])).collect()
}

/// `recordings play` 選單的列（伺服器給的順序：新的在前）。/ The rows of the menu of `recordings play` (the server's order: newest first).
fn recording_rows(list: &[Value], now: i64) -> Vec<pick::Row> {
    let length = |r: &Value| match r["live"].as_bool() {
        Some(true) => ts!("recording").to_string(),
        _ => {
            let secs = r["duration_ms"].as_i64().unwrap_or(0) / 1000;
            format!("{}m{:02}s", secs / 60, secs % 60)
        }
    };
    list.iter().map(|r| listed(s(&r["tunnel"], "name"), &[s(&r["user"], "username"), s(r, "os_user"), &table::ago(r["started_at"].as_str(), now), &length(r)], &r["id"])).collect()
}

pub(crate) fn sessions(api: &Api, a: &SessionsArgs) -> Result<()> {
    if let Some(SessionsAction::End { id }) = a.action {
        // 沒說哪一個：`parse` 只在能問的時候才讓它空著。/ None named: `parse` lets that be only where asking is possible.
        let id = match id {
            Some(id) => id.to_string(),
            None => {
                let v = ui::wait(ts!("Reading the live sessions"), || api.get("/api/sessions"))?;
                let list = v.at("sessions").as_array().cloned().unwrap_or_default();
                // 沒有東西可以選：跟沒有裝置可選一樣，說出來、算沒做成。/ Nothing to pick from: said, and not done, as with no device to pick.
                if list.is_empty() {
                    bail!(ts!("There are no live sessions to end."));
                }
                let at = choose::one_of(ts!("End a live session"), ts!("end"), noun::SESSION, &[ts!("TUNNEL"), ts!("USER"), ts!("KIND"), ts!("IP"), ts!("SINCE"), ts!("CLIENT"), ts!("ID")], session_rows(&list, now()))?;
                let id = list.get(at).map(|e| e["id"].to_string()).ok_or(pick::Cancelled)?;
                choose::say(&["sessions", "end"], None, std::slice::from_ref(&id));
                id
            }
        };
        ui::wait(ts!("Ending it"), || api.json(Method::DELETE, &format!("/api/sessions/{id}"), None)).map_err(|e| api::listed_by(e, "telepy sessions"))?;
        ui::say(ui::Mark::Ok, &tr!("Ended session {id}."));
        return Ok(());
    }
    let v = ui::wait(ts!("Reading the live sessions"), || api.get("/api/sessions"))?;
    let list = v.at("sessions").as_array().cloned().unwrap_or_default();
    if a.json || matches!(a.action, Some(SessionsAction::Ls { json: true })) {
        return print_json(&Value::Array(list));
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, ts!("No live sessions."));
        return Ok(());
    }
    let n = now();
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|e| {
            vec![
                e["id"].to_string(),
                s(&e["tunnel"], "name").to_string(),
                s(&e["user"], "username").to_string(),
                s(e, "kind").to_string(),
                s(e, "ip").to_string(),
                table::ago(e["since"].as_str(), n),
                s(e, "client").to_string(),
                via_words(s(e, "via")).to_string(),
            ]
        })
        .collect();
    // VIA 加在最後：照欄位位置讀的腳本不受影響。/ VIA goes last, so scripts reading columns by position are unaffected.
    print_table(&[ts!("ID"), ts!("TUNNEL"), ts!("USER"), ts!("KIND"), ts!("IP"), ts!("SINCE"), ts!("CLIENT"), ts!("VIA")], &rows, plain);
    Ok(())
}

/// 筆電的 ssh 從 Telepy 的哪個 port 進來（即時 session 的 `via`）；其他種類沒有。
/// Which of Telepy's ports a laptop's ssh came in on (a live session's `via`); empty for other kinds.
fn via_words(via: &str) -> &'static str {
    match via {
        "ssh" => ts!("SSH port"),
        "wss" => ts!("web port (WSS)"),
        "ws" => ts!("web port (WS)"),
        _ => "",
    }
}

pub(crate) fn recordings(api: &Api, a: RecordingsArgs) -> Result<i32> {
    match a.action {
        RecordingsAction::Ls { tunnel, json: as_json } => {
            let mut path = "/api/recordings".to_string();
            if let Some(tn) = tunnel {
                let d = dashboard(api)?;
                let (t, _) = resolve(&d.tunnels, &tn)?;
                path = format!("{path}?tunnel_id={}", t.at("id"));
            }
            let v = ui::wait(ts!("Reading the recordings"), || api.get(&path))?;
            let list = v.at("recordings").as_array().cloned().unwrap_or_default();
            if as_json {
                print_json(&Value::Array(list))?;
                return Ok(0);
            }
            if list.is_empty() {
                ui::say(ui::Mark::Off, ts!("No recordings."));
                return Ok(0);
            }
            let n = now();
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|r| {
                    let secs = r["duration_ms"].as_i64().unwrap_or(0) / 1000;
                    vec![
                        r["id"].to_string(),
                        s(&r["tunnel"], "name").to_string(),
                        s(&r["user"], "username").to_string(),
                        s(r, "os_user").to_string(),
                        table::ago(r["started_at"].as_str(), n),
                        if r["live"].as_bool() == Some(true) { ts!("recording").into() } else { format!("{}m{:02}s", secs / 60, secs % 60) },
                    ]
                })
                .collect();
            print_table(&[ts!("ID"), ts!("TUNNEL"), ts!("USER"), ts!("ACCOUNT"), ts!("STARTED"), ts!("LENGTH")], &rows, plain);
            Ok(0)
        }
        RecordingsAction::Play { id, mut speed, mut idle_limit } => {
            let id = match id {
                Some(id) => id.to_string(),
                None => {
                    let v = ui::wait(ts!("Reading the recordings"), || api.get("/api/recordings"))?;
                    let list = v.at("recordings").as_array().cloned().unwrap_or_default();
                    if list.is_empty() {
                        bail!(ts!("There are no recordings to play."));
                    }
                    loop {
                        let at = choose::one_of(ts!("Play a recording"), ts!("play"), noun::RECORDING, &[ts!("TUNNEL"), ts!("USER"), ts!("ACCOUNT"), ts!("STARTED"), ts!("LENGTH"), ts!("ID")], recording_rows(&list, now()))?;
                        let id = list.get(at).map(|r| r["id"].to_string()).ok_or(pick::Cancelled)?;
                        let settings = ready::play(ready::said(&["--speed"]), ready::said(&["--idle-limit"]));
                        // Esc 回來再選一段。/ Esc comes back to the list.
                        if let Some(cmd) = ready::settle(&[], &["recordings", "play"], None, &[choose::Said::Word(id.clone())], &tr!("recording {id}"), settings)? {
                            if let Cmd::Recordings(RecordingsArgs { action: RecordingsAction::Play { speed: s, idle_limit: i, .. } }) = cmd {
                                (speed, idle_limit) = (s, i);
                            }
                            break id;
                        }
                    }
                }
            };
            let res = ui::wait(ts!("Fetching the recording"), || api.send(Method::GET, &format!("/api/recordings/{id}/cast"), None, None))?;
            if res.status().as_u16() >= 400 {
                return Err(api::listed_by(api::failure(res), "telepy recordings ls"));
            }
            let c = cast::parse(&res.text()?).map_err(|e| anyhow!(e))?;
            if std::io::stdout().is_terminal() {
                eoutln!("{}", tr!("Playing recording {id} ({}x{}); Ctrl+C stops.", c.width, c.height));
            }
            for ((_, data), wait) in c.events.iter().zip(cast::schedule(&c.events, speed, idle_limit)) {
                // 錄影檔裡的時間是別人的資料：算不出來的等待（太大、不是數字）就不等。/ The file's times are someone
                // else's data: a wait that cannot be a length (too large, not a number) is skipped.
                if let Ok(pause) = Duration::try_from_secs_f64(wait) {
                    std::thread::sleep(pause);
                }
                out!("{data}");
                telepy_carrier::out::flush();
                // 讀的那一方走了（`| head`）或寫不出去：不必播完。/ The reader left (`| head`) or it cannot be written: no need to play on.
                if telepy_carrier::out::failed() {
                    break;
                }
            }
            Ok(0)
        }
    }
}

pub(crate) fn snippet_list(api: &Api, a: SnippetsArgs) -> Result<()> {
    let (tunnel, as_json) = match a.action {
        Some(SnippetsAction::Ls { tunnel, json }) => (tunnel, json),
        None => (None, false),
    };
    let v = snippets_for(api, tunnel.as_deref())?;
    if as_json {
        return print_json(&Value::Array(v));
    }
    if v.is_empty() {
        ui::say(ui::Mark::Off, ts!("No snippets."));
        return Ok(());
    }
    let rows: Vec<Vec<String>> = v.iter().map(|x| vec![x["id"].to_string(), lang::value::snippet(s(x, "scope")).into(), s(x, "name").into(), s(x, "command").replace('\n', " ⏎ ")]).collect();
    print_table(&[ts!("ID"), ts!("SCOPE"), ts!("NAME"), ts!("COMMAND")], &rows, plain);
    Ok(())
}

fn snippets_for(api: &Api, tunnel: Option<&str>) -> Result<Vec<Value>> {
    let found = match tunnel {
        Some(tn) => Some(resolve(&dashboard(api)?.tunnels, tn)?.0),
        None => None,
    };
    snippets_of(api, found.as_ref())
}

/// 這條通道（None = 不限通道）能用的 snippet。拿的是通道本身：`run` 的那一台已經定了，不再把它的編號當成打的字讀一次
/// （名稱是別條編號的通道會讀成別條）。/ The snippets usable on this tunnel (None = on any). It takes the tunnel itself:
/// `run`'s device is settled, and its id is not read again as if typed (a tunnel named like another's id would read as
/// that one).
fn snippets_of(api: &Api, tunnel: Option<&Value>) -> Result<Vec<Value>> {
    let path = match tunnel {
        Some(t) => format!("/api/snippets?tunnel_id={}", t.at("id")),
        None => "/api/snippets".to_string(),
    };
    Ok(ui::wait(ts!("Reading the toolbox"), || api.get(&path))?.at("snippets").as_array().cloned().unwrap_or_default())
}

/// `telepy run <字>` 指的是哪一個 snippet：清單裡第一個名稱或編號是這個字的。/ Which snippet `telepy run <word>` names: the first of the list whose name or id is that word.
fn snippet_named<'a>(list: &'a [Value], word: &str) -> Option<&'a Value> {
    list.iter().find(|x| s(x, "name") == word || x["id"].as_i64().map(|i| i.to_string()).as_deref() == Some(word))
}

/// `run` 選單的列：名稱，後面是它屬於誰（你的、全站的、這條通道的）與指令的開頭。
/// The rows of the menu of `run`: the name, then whose it is (yours, the site's, this tunnel's) and how the command begins.
fn snippet_rows(list: &[Value]) -> Vec<pick::Row> {
    let cell = |text: String| pick::Cell { text, style: color::DIM, right: false };
    let row = |x: &Value| {
        let command = s(x, "command").replace('\n', " ⏎ ");
        pick::Row { name: s(x, "name").to_string(), cells: vec![cell(lang::value::snippet(s(x, "scope")).to_string()), cell(command.clone())], words: vec![lang::value::snippet(s(x, "scope")).to_string(), command], enabled: true, ..pick::Row::default() }
    };
    list.iter().map(row).collect()
}

pub(crate) fn run_snippet(api: &Api, a: &RunArgs) -> Result<i32> {
    let d = dashboard(api)?;
    // 沒說哪一台、又不只一條：能問就選（只有一條時照舊直接用它）。/ No device named and more than one: it is picked when someone can be asked (a single tunnel is simply used, as before).
    // 選的與打的（沒打的也是：看得到的只有一條時就是它）都是一個 `Device`，之後同一條路。/ Picked or typed (or left
    // out: the only tunnel in sight), it is one `Device`, and the same path after.
    let picked = match &a.target {
        None if d.tunnels.len() > 1 && pick::may_ask(false) => Some(choose::device_unsaid(api, &d, &["run"], choose::For::Connect, false)?),
        _ => None,
    };
    let Device { tunnel: t, account: acc, .. } = match &picked {
        Some(device) => device.clone(),
        None => Device::typed(&d.tunnels, a.target.as_deref().unwrap_or(""))?,
    };
    let list = snippets_of(api, Some(&t))?;
    // 沒說哪一個 snippet：`parse` 只在能問的時候才讓它空著。/ No snippet named: `parse` lets that be only where asking is possible.
    let wanted = match &a.snippet {
        Some(named) => named.clone(),
        None => {
            if list.is_empty() {
                bail!(tr!("There are no snippets to run on {}. Make one in the web app (Toolbox).", name_of(&t)));
            }
            let at = choose::one_of(&tr!("Choose a snippet to run on {}", name_of(&t)), ts!("run"), noun::SNIPPET, &[ts!("NAME"), ts!("SCOPE"), ts!("COMMAND")], snippet_rows(&list))?;
            let x = list.get(at).ok_or(pick::Cancelled)?;
            // 名稱讀不回這一個（重複、或是別個的編號）就用編號；連編號都讀成別個就說出來，不跑另一個。
            // The id when the name doesn't read back as this one (taken twice, or another's id); when the id reads as another too, that is said: never another snippet.
            let same = |w: &String| snippet_named(&list, w).is_some_and(|found| found["id"] == x["id"]);
            let written = [s(x, "name").to_string(), x["id"].to_string()].into_iter().find(same);
            written.ok_or_else(|| anyhow!(tr!("The snippet '{}' (id {}) can't be written on a command line without reading as another one: a snippet is named like this one's id. Rename one of them.", s(x, "name"), x["id"])))?
        }
    };
    let snip = snippet_named(&list, &wanted).ok_or_else(|| anyhow!(tr!("No snippet called '{wanted}'. See `telepy snippets ls --tunnel {}`.", name_of(&t))))?;
    if picked.is_some() || a.snippet.is_none() {
        // 選的那一台接在 snippet 後面；寫不出來就只說為什麼，照樣在它上面跑。/ The picked device goes after the
        // snippet; when it can't be written only that is said, and it still runs there.
        let mut words = vec![choose::Said::Word(wanted.clone())];
        words.extend(picked.as_ref().map(|device| choose::Said::Device(device, None)));
        choose::say_line(&d.tunnels, &["run"], a.snippet.as_deref(), &words);
    }
    let mut vars: HashMap<String, String> = HashMap::new();
    for v in snip["variables"].as_array().cloned().unwrap_or_default() {
        if !s(&v, "default").is_empty() {
            vars.insert(s(&v, "name").to_string(), s(&v, "default").to_string());
        }
    }
    for kv in &a.vars {
        let (k, v) = kv.split_once('=').ok_or_else(|| anyhow!(ts!("Write variables as --var name=value.")))?;
        vars.insert(k.to_string(), v.to_string());
    }
    let missing: Vec<&str> = snip["variables"].as_array().map(|a| a.iter().map(|v| s(v, "name")).filter(|n| !vars.contains_key(*n)).collect()).unwrap_or_default();
    if !missing.is_empty() {
        bail!(tr!("This snippet needs: {}. Pass them with --var name=value.", missing.join(ts!(", "))));
    }
    let command = snippets::substitute(s(snip, "command"), &vars);
    if snip["confirm"].as_bool() == Some(true) && !a.yes {
        eout!("{}", tr!("Run on {}?\n  {command}\n[y/N] ", name_of(&t)));
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            ui::say(ui::Mark::Off, ts!("Not run."));
            return Ok(1);
        }
    }
    let _ = api.json(Method::POST, &format!("/api/snippets/{}/used", snip["id"]), None);
    run_jobs(api, &[Job { tunnel: t, account: acc }], &command, a.timeout, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_list_what_tells_a_session_or_a_recording_apart() {
        let now = table::parse_iso("2026-12-23T12:00:00Z").unwrap();
        let texts = |r: &pick::Row| (r.name.clone(), r.cells.iter().map(|c| c.text.clone()).collect::<Vec<_>>().join(" | "));
        let sessions = [json!({ "id": 12, "tunnel": { "name": "nas" }, "user": { "username": "alice" }, "kind": "terminal", "ip": "203.0.113.7", "since": "2026-12-23T11:58:00Z", "client": "Firefox" })];
        let rows = session_rows(&sessions, now);
        assert_eq!(texts(&rows[0]), ("nas".to_string(), "alice | terminal | 203.0.113.7 | 2m ago | Firefox | #12".to_string()));
        // 打使用者、種類、位址或編號都找得到。/ Typing the user, the kind, the address or the id finds it.
        assert_eq!((&rows[0].also[..], &rows[0].words[..]), (&["12", "#12"].map(String::from)[..], &["alice", "terminal", "203.0.113.7", "2m ago", "Firefox"].map(String::from)[..]));
        assert!(rows[0].enabled && rows[0].cells.last().unwrap().right);
        let recordings = [json!({ "id": 5, "tunnel": { "name": "box" }, "user": { "username": "bob" }, "os_user": "pi", "started_at": "2026-12-22T12:00:00Z", "duration_ms": 125_000 }), json!({ "id": 6, "tunnel": { "name": "box" }, "user": { "username": "bob" }, "os_user": "root", "started_at": "2026-12-23T11:59:00Z", "live": true })];
        let rows = recording_rows(&recordings, now);
        assert_eq!(texts(&rows[0]), ("box".to_string(), "bob | pi | 1d ago | 2m05s | #5".to_string()));
        assert_eq!(texts(&rows[1]).1, "bob | root | 1m ago | recording | #6");
        // snippet：誰的，與指令的開頭（多行的寫成一行）。/ A snippet: whose it is, and how its command begins (several lines as one).
        let snippets = [json!({ "id": 3, "name": "disk", "scope": "site", "command": "df -h\nfree -m" }), json!({ "id": 4, "name": "3", "scope": "mine", "command": "uptime" }), json!({ "id": 5, "name": "disk", "scope": "tunnel", "command": "du -sh /" })];
        let rows = snippet_rows(&snippets);
        assert_eq!(texts(&rows[0]), ("disk".to_string(), "site | df -h ⏎ free -m".to_string()));
        // 清單裡第一個名稱或編號對得上的：重複的名稱指的是第一個，叫「3」的排在編號 3 後面就輪不到它。
        // The first of the list whose name or id matches: a name taken twice means the first, and one called "3" that comes after id 3 is not reached by that word.
        for (word, id) in [("disk", Some(3)), ("3", Some(3)), ("4", Some(4)), ("5", Some(5)), ("nope", None)] {
            assert_eq!(snippet_named(&snippets, word).and_then(|x| x["id"].as_i64()), id, "{word}");
        }
    }
}
