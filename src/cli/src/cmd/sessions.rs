//! `telepy sessions`、`recordings`、`snippets`、`run`。
//! `telepy sessions`, `recordings`, `snippets`, `run`.

use super::*;

// ---------------------------------------------------------------- sessions / recordings / snippets

pub(crate) fn sessions(api: &Api, a: &SessionsArgs) -> Result<()> {
    if let Some(SessionsAction::End { id }) = a.action {
        ui::wait("Ending it", || api.json(Method::DELETE, &format!("/api/sessions/{id}"), None)).map_err(|e| api::listed_by(e, "telepy sessions"))?;
        ui::say(ui::Mark::Ok, &format!("Ended session {id}."));
        return Ok(());
    }
    let v = ui::wait("Reading the live sessions", || api.get("/api/sessions"))?;
    let list = v.at("sessions").as_array().cloned().unwrap_or_default();
    if a.json || matches!(a.action, Some(SessionsAction::Ls { json: true })) {
        return print_json(&Value::Array(list));
    }
    if list.is_empty() {
        ui::say(ui::Mark::Off, "No live sessions.");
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
    print_table(&["ID", "TUNNEL", "USER", "KIND", "IP", "SINCE", "CLIENT", "VIA"], &rows, plain);
    Ok(())
}

/// 筆電的 ssh 從 Telepy 的哪個 port 進來（即時 session 的 `via`）；其他種類沒有。
/// Which of Telepy's ports a laptop's ssh came in on (a live session's `via`); empty for other kinds.
fn via_words(via: &str) -> &'static str {
    match via {
        "ssh" => "SSH port",
        "wss" => "web port (WSS)",
        "ws" => "web port (WS)",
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
            let v = ui::wait("Reading the recordings", || api.get(&path))?;
            let list = v.at("recordings").as_array().cloned().unwrap_or_default();
            if as_json {
                print_json(&Value::Array(list))?;
                return Ok(0);
            }
            if list.is_empty() {
                ui::say(ui::Mark::Off, "No recordings.");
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
                        if r["live"].as_bool() == Some(true) { "recording".into() } else { format!("{}m{:02}s", secs / 60, secs % 60) },
                    ]
                })
                .collect();
            print_table(&["ID", "TUNNEL", "USER", "ACCOUNT", "STARTED", "LENGTH"], &rows, plain);
            Ok(0)
        }
        RecordingsAction::Play { id, speed, idle_limit } => {
            let res = ui::wait("Fetching the recording", || api.send(Method::GET, &format!("/api/recordings/{id}/cast"), None, None))?;
            if res.status().as_u16() >= 400 {
                return Err(api::listed_by(api::failure(res), "telepy recordings ls"));
            }
            let c = cast::parse(&res.text()?).map_err(|e| anyhow!(e))?;
            if std::io::stdout().is_terminal() {
                eoutln!("Playing recording {id} ({}x{}); Ctrl+C stops.", c.width, c.height);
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
        ui::say(ui::Mark::Off, "No snippets.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = v.iter().map(|x| vec![x["id"].to_string(), s(x, "scope").into(), s(x, "name").into(), s(x, "command").replace('\n', " ⏎ ")]).collect();
    print_table(&["ID", "SCOPE", "NAME", "COMMAND"], &rows, plain);
    Ok(())
}

fn snippets_for(api: &Api, tunnel: Option<&str>) -> Result<Vec<Value>> {
    let mut path = "/api/snippets".to_string();
    if let Some(tn) = tunnel {
        let d = dashboard(api)?;
        let (t, _) = resolve(&d.tunnels, tn)?;
        path = format!("{path}?tunnel_id={}", t.at("id"));
    }
    Ok(ui::wait("Reading the toolbox", || api.get(&path))?.at("snippets").as_array().cloned().unwrap_or_default())
}

pub(crate) fn run_snippet(api: &Api, a: &RunArgs) -> Result<i32> {
    let d = dashboard(api)?;
    let (t, acc) = resolve(&d.tunnels, a.target.as_deref().unwrap_or(""))?;
    let list = snippets_for(api, Some(&t.at("id").to_string()))?;
    let snip = list
        .iter()
        .find(|x| s(x, "name") == a.snippet || x["id"].as_i64().map(|i| i.to_string()) == Some(a.snippet.clone()))
        .ok_or_else(|| anyhow!("No snippet called '{}'. See `telepy snippets ls --tunnel {}`.", a.snippet, name_of(&t)))?;
    let mut vars: HashMap<String, String> = HashMap::new();
    for v in snip["variables"].as_array().cloned().unwrap_or_default() {
        if !s(&v, "default").is_empty() {
            vars.insert(s(&v, "name").to_string(), s(&v, "default").to_string());
        }
    }
    for kv in &a.vars {
        let (k, v) = kv.split_once('=').ok_or_else(|| anyhow!("Write variables as --var name=value."))?;
        vars.insert(k.to_string(), v.to_string());
    }
    let missing: Vec<&str> = snip["variables"].as_array().map(|a| a.iter().map(|v| s(v, "name")).filter(|n| !vars.contains_key(*n)).collect()).unwrap_or_default();
    if !missing.is_empty() {
        bail!("This snippet needs: {}. Pass them with --var name=value.", missing.join(", "));
    }
    let command = snippets::substitute(s(snip, "command"), &vars);
    if snip["confirm"].as_bool() == Some(true) && !a.yes {
        eout!("Run on {}?\n  {command}\n[y/N] ", name_of(&t));
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            ui::say(ui::Mark::Off, "Not run.");
            return Ok(1);
        }
    }
    let _ = api.json(Method::POST, &format!("/api/snippets/{}/used", snip["id"]), None);
    run_jobs(api, &[Job { tunnel: t, account: acc }], &command, a.timeout, false, false)
}
