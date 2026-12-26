//! `telepy browse`：遠端瀏覽器（開、看、點、打字）與裝置的網頁 port。
//! `telepy browse`: the remote browser (open, look, click, type) and the device's web ports.

use super::*;

// ---------------------------------------------------------------- browse

fn page_line(v: &Value) -> String {
    let title = s(v, "title");
    let url = s(v, "url");
    if title.is_empty() { url.to_string() } else { format!("{title} — {url}") }
}

/// `browse ports` 的列：port、網址（不是網頁 = `-`）、它是什麼（掃描或確認讀到的標題 / 協定，再來是「可能是網頁」、
/// 「http / https 是猜的」這類說明）。
/// The rows of `browse ports`: port, URL (`-` when it isn't a web page), and what it is (the title / protocol a scan or
/// the check read, then how sure Telepy is, and whether the URL's http / https is only a guess).
pub(crate) fn port_rows(ports: &[Value]) -> Vec<Vec<String>> {
    ports
        .iter()
        .map(|p| {
            let mut what: Vec<String> = Vec::new();
            if let Some(t) = p["title"].as_str() {
                what.push(t.to_string());
            } else if let Some(proto) = p["proto"].as_str().filter(|x| !matches!(*x, "http" | "https")) {
                what.push(proto.to_string());
            }
            match s(p, "web") {
                "usual" => what.push(ts!("usually a web page").into()),
                "maybe" => what.push(ts!("may be a web page").into()),
                "no" if what.is_empty() => what.push(ts!("not a web page").into()),
                _ => {}
            }
            // 照 port 號猜的 http / https：確認過沒回應，或來不及確認。/ A scheme guessed from the port number: silent, or not checked in time.
            if p["guess"] == true {
                what.push(if s(p, "check") == "silent" { ts!("nothing answered, URL guessed").into() } else { ts!("URL guessed").into() });
            }
            if p["loopback_only"] == true {
                what.push(ts!("localhost only").into());
            }
            vec![p["port"].to_string(), p["url"].as_str().unwrap_or("-").to_string(), what.join(ts!(", "))]
        })
        .collect()
}

/// `browse text` / `shot` / `close` 選單的列。/ The rows of the menu of `browse text` / `shot` / `close`.
fn browser_rows(list: &[Value], now: i64) -> Vec<pick::Row> {
    let cell = |text: String, right: bool| pick::Cell { text, style: color::DIM, right };
    let row = |b: &Value| {
        let (account, used) = (s(b, "username").to_string(), table::ago(b["last_used_at"].as_str(), now));
        pick::Row { name: s(&b["tunnel"], "name").to_string(), cells: vec![cell(account.clone(), false), cell(used, false), cell(s(b, "id").to_string(), false)], also: vec![s(b, "id").to_string()], words: vec![account], enabled: true, ..pick::Row::default() }
    };
    list.iter().map(row).collect()
}

/// 沒說哪一個瀏覽器：從這次登入開著的裡面選；回傳它的 id，並印出完整的指令。
/// No browser named: one of those this sign-in has open is picked; returns its id and prints the full command.
fn pick_browser(api: &Api, word: &str) -> Result<String> {
    let v = ui::wait(ts!("Reading the open browsers"), || api.get("/api/browser/sessions"))?;
    let list = v.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        bail!(ts!("No open browsers.\n  telepy browse <tunnel> opens one."));
    }
    let enter = match word {
        "close" => ts!("close"),
        "shot" => ts!("take it"),
        _ => ts!("read"),
    };
    let at = choose::one_of(ts!("Choose a browser"), enter, noun::BROWSER, &[ts!("TUNNEL"), ts!("ACCOUNT"), ts!("LAST USED"), ts!("ID")], browser_rows(&list, now()))?;
    let id = list.get(at).map(|b| s(b, "id").to_string()).ok_or(pick::Cancelled)?;
    choose::say(&["browse", word], None, std::slice::from_ref(&id));
    Ok(id)
}

pub(crate) fn browse(api: &Api, a: BrowseArgs) -> Result<()> {
    let as_json = a.json;
    let action = match (a.action, a.target) {
        (Some(action), _) => action,
        (None, Some(target)) => BrowseAction::Open { target, url: a.url },
        (None, None) => BrowseAction::Ls,
    };
    let path = |id: &str, rest: &str| format!("/api/browser/sessions/{id}{rest}");
    let gone = |e| api::listed_by(e, "telepy browse ls");
    let out = match action {
        BrowseAction::Open { target, url } => {
            let d = dashboard(api)?;
            let (t, acct) = resolve(&d.tunnels, &target)?;
            let body = json!({ "tunnel_id": t.at("id"), "username": acct, "url": url });
            let v = ui::wait(ts!("Opening a browser through it"), || api.json_timeout(Method::POST, "/api/browser/sessions", Some(&body), Some(Duration::from_secs(90))))?;
            if !as_json {
                // 終端機上把 id 寫進那句話；接到管線時（`ID=$(telepy browse …)`）照舊單獨印 id。
                // On a terminal the id is part of the sentence; into a pipe (`ID=$(telepy browse …)`) it is printed alone, as before.
                let id = s(&v, "id");
                let human = ui::human();
                if !human {
                    outln!("{id}");
                }
                let tunnel = name_of(&t);
                let said = match (human, v.get("page").filter(|p| p.is_object()).map(page_line)) {
                    (true, Some(page)) => tr!("Opened browser {id} through {tunnel}: {page}"),
                    (true, None) => tr!("Opened browser {id} through {tunnel}. Next: telepy browse go {id} <url>"),
                    (false, Some(page)) => tr!("Opened through {tunnel}: {page}"),
                    (false, None) => tr!("Opened through {tunnel}. Next: telepy browse go {id} <url>"),
                };
                ui::say(ui::Mark::Ok, &said);
                if let Some(e) = v.get("navigate_error").and_then(Value::as_str) {
                    ui::say(ui::Mark::Warn, &tr!("The first page did not load: {e}"));
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Ports { target } => {
            let d = dashboard(api)?;
            let (t, acct) = resolve(&d.tunnels, &target)?;
            // `check=true`：照 port 號猜 http / https 的先從裝置連一下確認（最多 10 秒），網址才不會是猜的。
            // `check=true`: ports whose http / https is guessed from the number are connected to first (≤ 10 s).
            let query = acct.as_deref().map(|a| format!("&username={}", urlencoding::encode(a))).unwrap_or_default();
            let v = ui::wait(ts!("Asking the device what listens there"), || api.json_timeout(Method::GET, &format!("/api/reverse/server/{}/remote-browser/ports?check=true{query}", t.at("id")), None, Some(Duration::from_secs(45))))?;
            if !as_json {
                let list = v.at("ports").as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    if v.at("listed") == false {
                        eoutln!("{}", tr!("{} has no tool that lists its ports (ss, netstat, lsof or PowerShell).", name_of(&t)));
                    } else {
                        ui::say(ui::Mark::Off, &tr!("Nothing on {} listens on localhost or every address.", name_of(&t)));
                    }
                    return Ok(());
                }
                print_table(&[ts!("PORT"), ts!("URL"), ts!("WHAT")], &port_rows(&list), plain);
                if let Some(first) = list.iter().find_map(|p| p["url"].as_str()) {
                    ui::hint(&tr!("Open one through the device: telepy browse {target} {first}"));
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Ls => {
            let v = ui::wait(ts!("Reading the open browsers"), || api.get("/api/browser/sessions"))?;
            if !as_json {
                let list = v.as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    ui::say(ui::Mark::Off, ts!("No open browsers."));
                    return Ok(());
                }
                let n = now();
                let rows: Vec<Vec<String>> = list.iter().map(|b| vec![s(b, "id").to_string(), s(&b["tunnel"], "name").to_string(), s(b, "username").to_string(), b["actions"].to_string(), table::ago(b["last_used_at"].as_str(), n)]).collect();
                print_table(&[ts!("ID"), ts!("TUNNEL"), ts!("ACCOUNT"), ts!("ACTIONS"), ts!("LAST USED")], &rows, plain);
                return Ok(());
            }
            v
        }
        BrowseAction::Go { id, url } => ui::wait(ts!("Loading the page"), || api.json_timeout(Method::POST, &path(&id, "/navigate"), Some(&json!({ "url": url })), Some(Duration::from_secs(60)))).map_err(gone)?,
        BrowseAction::Text { id, selector } => {
            let id = id.map_or_else(|| pick_browser(api, "text"), Ok)?;
            let q = selector.map(|sel| format!("?selector={}", url_escape(&sel))).unwrap_or_default();
            let v = ui::wait(ts!("Reading the page"), || api.json_timeout(Method::GET, &path(&id, &format!("/text{q}")), None, Some(Duration::from_secs(60)))).map_err(gone)?;
            if !as_json {
                eoutln!("{}", page_line(&v));
                outln!("{}", s(&v, "text"));
                if v.at("truncated") == true {
                    eoutln!("{}", ts!("(cut at 100,000 characters)"));
                }
                return Ok(());
            }
            v
        }
        BrowseAction::Shot { id, output } => {
            let id = id.map_or_else(|| pick_browser(api, "shot"), Ok)?;
            let res = api.send(Method::GET, &path(&id, "/screenshot"), None, Some(Duration::from_secs(60)))?;
            if res.status().as_u16() >= 400 {
                return Err(api::failure(res));
            }
            let page = res.headers().get("x-telepy-page-url").and_then(|v| v.to_str().ok()).map(str::to_string);
            let bytes = res.bytes().context(ts!("read the screenshot"))?;
            let file = output.unwrap_or_else(|| PathBuf::from(format!("{id}.png")));
            std::fs::write(&file, &bytes).with_context(|| tr!("write {}", file.display()))?;
            let v = json!({ "file": file.display().to_string(), "bytes": bytes.len(), "url": page });
            if !as_json {
                outln!("{}", file.display());
                return Ok(());
            }
            v
        }
        BrowseAction::Click { id, selector, text } => {
            if selector.is_none() && text.is_none() {
                bail!(ts!("Give a CSS selector, or --text with the visible text to click."));
            }
            api.json_timeout(Method::POST, &path(&id, "/click"), Some(&json!({ "selector": selector, "text": text })), Some(Duration::from_secs(60)))?
        }
        BrowseAction::Type { id, selector, text, enter, show } => {
            let body = json!({ "selector": selector, "text": text, "press_enter": enter, "sensitive": !show });
            api.json_timeout(Method::POST, &path(&id, "/type"), Some(&body), Some(Duration::from_secs(60)))?
        }
        BrowseAction::Close { id } => {
            let id = id.map_or_else(|| pick_browser(api, "close"), Ok)?;
            ui::wait(ts!("Closing it"), || api.json(Method::DELETE, &path(&id, ""), None)).map_err(gone)?;
            if !as_json {
                ui::say(ui::Mark::Ok, &tr!("Closed {id}."));
                return Ok(());
            }
            json!({ "id": id, "closed": true })
        }
    };
    if as_json {
        return print_json(&out);
    }
    if let Some(c) = out.get("clicked").and_then(Value::as_str) {
        ui::say(ui::Mark::Ok, &tr!("Clicked {c}."));
    }
    outln!("{}", page_line(&out));
    Ok(())
}

/// query string 用的百分比編碼（只留 unreserved）。/ Percent-encoding for a query value (unreserved kept).
pub fn url_escape(raw: &str) -> String {
    raw.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 兩個瀏覽器可能在同一條通道上，清單上認得出來的是編號；打出來就是那一個。/ Two browsers may be on one tunnel; what tells them apart in the list is the id, and typed in full it is that one.
    #[test]
    fn a_browser_is_known_by_its_id() {
        let one = |id: &str| json!({ "id": id, "tunnel": { "name": "nas" }, "username": "pi", "last_used_at": null });
        let rows = browser_rows(&[one("b12"), one("b1")], 0);
        assert_eq!(rows.iter().map(|r| (r.name.as_str(), &r.also[..], &r.words[..])).collect::<Vec<_>>(), [("nas", &["b12".to_string()][..], &["pi".to_string()][..]), ("nas", &["b1".to_string()], &["pi".to_string()])]);
    }
}
