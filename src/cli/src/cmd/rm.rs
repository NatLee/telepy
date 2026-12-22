//! `telepy rm <tunnel>`：刪除一條通道。先向 Telepy 問刪了會帶走什麼（刪除前的檢查，跟網頁的刪除視窗看的是同一份），
//! 列出來，請人把通道的名字打一次（`--yes` 給腳本），再刪；裝置連著時 Telepy 先把裝置上的服務與金鑰收掉。刪除在伺服器上
//! 跑到完：這邊的連線被前面的代理切掉，就改成等通道從清單消失。
//!
//! 刪除要 `tunnels:delete`：救不回來，所以它不在預設的登入裡，同意頁上要自己勾、還會先警告。登入沒有它時，這個指令在
//! 終端機上直接帶人重新登入一次去要（不必自己查要加什麼）。
//!
//! `telepy rm <tunnel>`: delete a tunnel. It first asks Telepy what goes with it (the check before a delete, the same
//! one the web's dialog shows), lists that, has the person type the tunnel's name (`--yes` for scripts), then deletes;
//! while the device is connected Telepy first takes the tunnel's service and keys off it. The delete runs to its end
//! on the server: when a proxy in front cuts this connection, the command waits for the tunnel to leave the list.
//!
//! Deleting needs `tunnels:delete`. It cannot be undone, so a default sign-in does not have it: it is ticked by hand
//! on the approval page, which warns first. When the sign-in lacks it, on a terminal this command signs in again to
//! ask for it, so nobody has to work out what to add.

use super::*;

/// 刪除在伺服器上最久多久（停服務等 25 秒、確認不再連回來 13 秒、每個帳號清金鑰 20 秒…）。/ How long a delete may
/// take on the server (25 s for the service to stop, 13 s to see it stay away, 20 s of keys per account…).
const DELETE_TIMEOUT: Duration = Duration::from_secs(300);
/// 連線被切掉之後，最多等通道從清單消失多久，多久看一次。/ After a cut connection: how long to wait for the tunnel to
/// leave the list, and how often to look.
const GONE_WAIT: Duration = Duration::from_secs(360);
const GONE_POLL: Duration = Duration::from_secs(5);

/// 登入要加上的那個 scope。/ The scope a sign-in has to add.
pub(crate) const DELETE_SCOPE: &str = "tunnels:delete";

/// 名稱與 id 不能有兩種讀法：一條通道叫 `42`、另一條的 id 是 42 時拒絕（刪錯救不回來）。純函式。
/// A name can't read two ways: refused when one tunnel is called `42` and another's id is 42 (a wrong delete cannot
/// be undone). Pure.
pub(crate) fn two_readings(tunnels: &[Value], raw: &str) -> Option<String> {
    let id = raw.trim().parse::<i64>().ok()?;
    let by_name = tunnels.iter().find(|t| name_of(t) == raw.trim())?;
    let by_id = tunnels.iter().find(|t| t.at("id").as_i64() == Some(id))?;
    (by_name.at("id") != by_id.at("id")).then(|| format!("'{raw}' is the name of tunnel #{} and the id of '{}': name the tunnel the other way to be sure which one is deleted.", by_name.at("id"), name_of(by_id)))
}

/// 被拒的原因換成一句人話與該跑的指令。不是這幾種就 None（照一般的錯誤印）。純函式。
/// A refusal in plain words with the command to run. None for any other error (printed the usual way). Pure.
pub(crate) fn rm_refusal(status: u16, body: &Value, server: &str, token: bool) -> Option<String> {
    if status != 403 {
        return None;
    }
    match (s(body, "code"), s(body, "scope")) {
        ("token_scope", DELETE_SCOPE) if token => Some(format!(
            "This API token was not given {DELETE_SCOPE}, which deleting a tunnel needs.\nMake a token with {DELETE_SCOPE} on the API page (it asks you to confirm, since a delete cannot be undone) and use that one: telepy login {server} --with-token -"
        )),
        ("token_scope", DELETE_SCOPE) => Some(format!(
            "This sign-in may not delete tunnels: that needs {DELETE_SCOPE}, which the approval page leaves unticked and warns about.\nSign in again and tick it: telepy login {server} --scope \"{DEFAULT_SCOPE} {DELETE_SCOPE}\"\nOr delete the tunnel in the Telepy web app."
        )),
        // 還沒把刪除分出來的伺服器：刪除要 tunnels:manage，只有 API token 拿得到。/ A server from before deleting had a
        // scope of its own: it needs tunnels:manage, which only API tokens carry.
        ("token_scope", "tunnels:manage") => Some(format!("This Telepy server is older: deleting a tunnel there needs tunnels:manage, which only API tokens have.\nUse an API token with tunnels:manage (telepy login {server} --with-token -), or delete the tunnel in the Telepy web app.")),
        ("token_route", _) => Some("This Telepy server is older and does not let telepy delete tunnels: delete the tunnel in the Telepy web app.".to_string()),
        _ => None,
    }
}

fn explained(e: anyhow::Error, api: &Api) -> anyhow::Error {
    let text = e.downcast_ref::<api::HttpError>().and_then(|h| rm_refusal(h.status, &h.body, &api.server, api.uses_token()).map(|m| (h.status, m)));
    match text {
        Some((status, message)) => api::Explained { status, message }.into(),
        None => e,
    }
}

/// 重新登入要的 scope：現在有的（問不到就用預設的）加上刪除。純函式。/ The scope a new sign-in asks for: what this one
/// holds (the default when that is not known) plus the delete. Pure.
pub(crate) fn scope_with_delete(held: &[String]) -> String {
    let mut scopes: Vec<&str> = if held.is_empty() { DEFAULT_SCOPE.split_whitespace().collect() } else { held.iter().map(String::as_str).collect() };
    if !scopes.contains(&DELETE_SCOPE) {
        scopes.push(DELETE_SCOPE);
    }
    scopes.join(" ")
}

/// 一個清單寫成「3: a, b, c」（太多就寫前幾個與還有幾個）。純函式。/ A list as "3: a, b, c" (the first few and how many
/// more when it is long). Pure.
fn counted(names: &[String]) -> String {
    const SHOWN: usize = 6;
    let head: Vec<&str> = names.iter().take(SHOWN).map(String::as_str).collect();
    let more = names.len().saturating_sub(SHOWN);
    format!("{}: {}{}", names.len(), head.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
}

/// 刪除前的檢查 → 給人看的幾行（標籤、內容）：通道本身、會失去存取的人、正在用的人、裝置上會被收掉的、受影響的 app。
/// 沒有的那幾行不出現。`keep_device` = 不動裝置。純函式。
/// The check before a delete → the lines a person reads (label, text): the tunnel, who loses access, who is using it,
/// what comes off the device, the apps it touches. A line with nothing to say is left out. `keep_device`: the device
/// is left alone. Pure.
pub(crate) fn impact_lines(check: &Value, keep_device: bool) -> Vec<(&'static str, String)> {
    let names = |v: &Value, key: &str| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.at(key).as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let strings = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let online = check.at("online").as_bool() == Some(true);
    let mut out = vec![("tunnel", format!("{} (#{}, port {}), {}", s(check.at("tunnel"), "name"), check.at("tunnel").at("id"), check.at("tunnel").at("reverse_port"), if online { "connected" } else { "offline" }))];
    let sharees = names(check.at("sharees"), "username");
    if !sharees.is_empty() {
        out.push(("shared with", format!("{} (they lose it)", counted(&sharees))));
    }
    let using = names(check.at("in_use"), "username");
    if !using.is_empty() {
        out.push(("in use by", format!("{} (their sessions end)", counted(&using))));
    }
    let sessions = check.at("ai_sessions").as_array().map(Vec::len).unwrap_or(0);
    if sessions > 0 {
        out.push(("app sessions", format!("{sessions} open, closed by the delete")));
    }
    let apps = names(check.at("grants"), "client_name");
    if !apps.is_empty() {
        out.push(("apps", format!("{} (they lose this tunnel; an app that reaches only it stays authorized unless --revoke-apps)", counted(&apps))));
    }
    let hosts = check.at("lan_hosts").as_i64().or_else(|| check.at("lan_hosts").as_array().map(|a| i64::try_from(a.len()).unwrap_or(i64::MAX))).unwrap_or(0);
    if hosts > 0 {
        out.push(("LAN hosts", format!("{hosts} on record, deleted with it")));
    }
    let accounts = strings(check.at("accounts"));
    let keys = check.at("device_keys").as_array().map(Vec::len).unwrap_or(0);
    let device = if keep_device && online {
        "--keep-device: the tunnel's service and the keys Telepy installed for people stay there; only Telepy's own login key is taken out of authorized_keys".to_string()
    } else if keep_device {
        "--keep-device, and it is offline anyway: nothing is touched there".to_string()
    } else if online {
        format!(
            "its tunnel service is removed and Telepy's own key taken out of authorized_keys{}{}",
            if keys > 0 { format!(", with {keys} key{} Telepy installed there", if keys == 1 { "" } else { "s" }) } else { String::new() },
            if accounts.is_empty() { String::new() } else { format!(" ({})", accounts.join(", ")) }
        )
    } else {
        format!("offline, so nothing can be cleaned there; on the device later: {}", s(check, "uninstall_script"))
    };
    out.push(("device", device));
    out
}

/// 刪完的報告 → 每一步一行（步驟、結果、原因）。純函式。/ The report of a delete → one line a step (step, outcome,
/// reason). Pure.
pub(crate) fn step_lines(report: &Value) -> Vec<(String, String, String)> {
    let label = |step: &str| match step {
        "service" => "device service",
        "keys" => "device keys",
        "stop" => "stopping it",
        "watch" => "staying away",
        "telepy" => "Telepy's records",
        "disconnect" => "disconnecting",
        other => return other.to_string(),
    }
    .to_string();
    report.at("steps").as_array().map(|steps| steps.iter().map(|st| (label(s(st, "step")), s(st, "state").to_string(), s(st, "reason").to_string())).collect()).unwrap_or_default()
}

fn step_mark(state: &str) -> ui::Mark {
    match state {
        "done" => ui::Mark::Ok,
        "skipped" => ui::Mark::Off,
        "warn" => ui::Mark::Warn,
        _ => ui::Mark::Bad,
    }
}

/// `telepy rm <tunnel>`。
pub(crate) fn rm_cmd(mut api: Api, a: RmArgs) -> Result<i32> {
    let raw = a.tunnel.trim();
    if raw.is_empty() || raw.contains('@') {
        print_error(&anyhow!("telepy rm takes one tunnel, by its name or id (not an account on it): telepy rm <tunnel>"));
        return Ok(2);
    }
    let d = dashboard(&api)?;
    if let Some(why) = two_readings(&d.tunnels, raw) {
        print_error(&anyhow!("{why}"));
        return Ok(2);
    }
    let (t, _) = resolve(&d.tunnels, raw)?;
    let id = t.at("id").as_i64().ok_or_else(|| anyhow!("Telepy's answer has no id for '{raw}'; try again."))?;
    let name = name_of(&t).to_string();
    let check_path = format!("/api/reverse/server/{id}/delete-check");
    let mut check = api.get(&check_path);
    // 這次登入沒有刪除的權限（預設就沒有）：在終端機上直接重新登入一次去要，同意頁會先警告。
    // The sign-in has no delete permission (the default has none): on a terminal, sign in again right here to ask for
    // it; the approval page warns first.
    let lacks = |e: &anyhow::Error| e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 403 && s(&h.body, "code") == "token_scope" && s(&h.body, "scope") == DELETE_SCOPE);
    if check.as_ref().is_err_and(lacks) && api.is_stored() && !api.is_token() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        ui::tell(color::PLAIN, &format!("Deleting a tunnel needs the {DELETE_SCOPE} permission, which this sign-in does not have. Signing in again to ask for it: tick \"Delete tunnels\" on the approval page (it warns you first)…"));
        let server = api.server.clone();
        // 要的是這次登入本來就有的，再加上刪除：不順便把別的權限要回來。/ What this sign-in already holds, plus the
        // delete: nothing else is asked for along the way.
        let held: Vec<String> = api.get("/api/auth/user/profile").ok().and_then(|me| me.at("credential").at("scopes").as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())).unwrap_or_default();
        login(LoginArgs { url: server.clone(), with_token: None, scope: scope_with_delete(&held), no_browser: false, device: false, no_device: false }, None, None)?;
        api = Api::open(Some(&server), None)?;
        check = api.get(&check_path);
    }
    let check = check.map_err(|e| explained(e, &api))?;
    if !a.json {
        let mut g = ui::Group::new(&format!("Deleting {name} takes with it"));
        for (label, text) in impact_lines(&check, a.keep_device) {
            g.row(label, text);
        }
        ui::eprint(&[g]);
    }
    if !a.yes {
        // 第二次確認：把名字打一次。沒有終端機可問就不刪。/ The second check: the name, typed. No terminal to ask
        // in means no delete.
        match uninstall_cmd::ask(&format!("\nThis cannot be undone. Type the tunnel's name ({name}) to delete it: ")) {
            None => bail!("No terminal to ask in: run telepy rm {raw} --yes to delete without being asked."),
            Some(typed) if typed == name.to_lowercase() => {}
            Some(_) => {
                ui::say(ui::Mark::Off, "That is not the tunnel's name: nothing was deleted.");
                return Ok(1);
            }
        }
    }
    let on_device = !a.keep_device;
    let path = format!("/api/reverse/server/keys/{id}?remove_device_keys={on_device}&remove_service={on_device}&revoke_grants={}", a.revoke_apps);
    let sent = ui::wait(&format!("Deleting {name}"), || api.json_timeout(Method::DELETE, &path, None, Some(DELETE_TIMEOUT)));
    let report = match sent {
        Ok(report) => report,
        // 被拒絕（403、404、409…）就是沒刪；根本沒送到（連不上、查不到名稱）也是。/ A refusal (403, 404, 409…) means
        // nothing was deleted, and so does a request that never arrived (nothing listening, no such name).
        Err(e) if !may_be_running(&e) => return Err(explained(e, &api)),
        // 送出之後連線斷了，或前面的代理等不及：刪除在伺服器上照樣跑完，等通道從清單消失。/ The connection dropped after
        // the request went out, or a proxy in front gave up: the delete still runs to its end on the server, so wait for
        // the tunnel to leave the list.
        Err(e) => {
            ui::say(ui::Mark::Warn, &format!("The connection was cut ({}); the delete goes on at Telepy. Waiting for {name} to leave the list…", format!("{e:#}").lines().next().unwrap_or_default()));
            match ui::wait(&format!("Waiting for {name} to be gone"), || gone(&api, id)) {
                Gone::Yes => {}
                // `--revoke-apps` 撤掉的可能就是這次登入：走到那一步表示資料已經刪了。/ `--revoke-apps` may have
                // revoked this very sign-in: reaching that step means the rows were already deleted.
                Gone::SignedOut => {
                    ui::say_out(ui::Mark::Ok, &format!("This sign-in no longer works, which is what --revoke-apps does once {name} is deleted. Sign in again to see the list: telepy login {}", api.server));
                    return Ok(0);
                }
                Gone::No => bail!("{name} is still listed after {} s: look at it in the Telepy web app (a delete may still be running there).", GONE_WAIT.as_secs()),
            }
            json!({ "deleted": true, "steps": [] })
        }
    };
    if a.json {
        return print_json(&report).map(|_| 0);
    }
    ui::say_out(ui::Mark::Ok, &format!("Deleted {name}."));
    for (step, state, reason) in step_lines(&report) {
        ui::say(step_mark(&state), &format!("{step}: {state}{}", if reason.is_empty() { String::new() } else { format!(" ({reason})") }));
    }
    let left = report.at("keys_left").as_i64().unwrap_or(0);
    if left > 0 {
        ui::say(ui::Mark::Off, &format!("{left} key{} not from Telepy stay{} on the device.", if left == 1 { "" } else { "s" }, if left == 1 { "s" } else { "" }));
    }
    Ok(0)
}

/// 刪除的請求出錯之後，伺服器上的刪除可能還在跑嗎：前面的代理等不及（502 / 504 / 52x）或送出之後連線斷了、逾時 = 可能；
/// 被拒絕、或根本沒連上 = 不可能。/ After a failed delete request, may the delete still be running on the server: a proxy
/// that stopped waiting (502 / 504 / 52x), or a connection that broke or timed out once the request was out = yes; a
/// refusal, or a server that was never reached = no.
fn may_be_running(e: &anyhow::Error) -> bool {
    if let Some(h) = e.downcast_ref::<api::HttpError>() {
        return matches!(h.status, 502 | 504 | 520..=524);
    }
    e.downcast_ref::<crate::unreached::Unreached>().is_none_or(crate::unreached::Unreached::may_have_arrived)
}

/// 等的結果。/ What the wait came to.
enum Gone {
    Yes,
    No,
    /// 這次登入不能用了（401）。/ This sign-in no longer works (401).
    SignedOut,
}

/// 等通道從清單消失（刪完了）。/ Wait for the tunnel to leave the list (the delete is done).
fn gone(api: &Api, id: i64) -> Gone {
    let until = std::time::Instant::now().checked_add(GONE_WAIT);
    loop {
        match api.json_timeout(Method::GET, &format!("/api/reverse/server/keys/{id}"), None, Some(LOOK_TIMEOUT)) {
            Err(e) if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 404) => return Gone::Yes,
            Err(e) if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 401) => return Gone::SignedOut,
            _ => {}
        }
        if until.is_none_or(|u| std::time::Instant::now() >= u) {
            return Gone::No;
        }
        std::thread::sleep(GONE_POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 被拒的原因說得出該怎麼辦：瀏覽器登入去補勾、API token 去重發、舊伺服器去網頁；其他錯誤照原樣。
    /// A refusal says what to do: tick it at a browser sign-in, make another API token, the web app for an older
    /// server; any other error is printed as it is.
    #[test]
    fn a_refused_delete_says_what_to_do() {
        let scope = |name: &str| json!({ "error": "x", "code": "token_scope", "scope": name });
        let cases: [(u16, Value, bool, &[&str]); 6] = [
            (403, scope("tunnels:delete"), false, &["tick it: telepy login https://t.example --scope \"", "tunnels:delete\"", "warns about"]),
            (403, scope("tunnels:delete"), true, &["This API token was not given tunnels:delete", "--with-token -"]),
            (403, scope("tunnels:manage"), false, &["older", "tunnels:manage"]),
            (403, json!({ "code": "token_route" }), true, &["older", "web app"]),
            (403, json!({ "detail": "You don't have permission to delete this tunnel." }), false, &[]),
            (404, scope("tunnels:delete"), false, &[]),
        ];
        for (status, body, token, says) in cases {
            let text = rm_refusal(status, &body, "https://t.example", token);
            assert_eq!(text.is_some(), !says.is_empty(), "{status} {body}");
            for say in says {
                assert!(text.as_deref().unwrap_or_default().contains(say), "{say:?} in {text:?}");
            }
        }
    }

    /// 刪除前給人看的：每一行只在有東西時出現；裝置那一行照「連著 / 離線 / 不動裝置」說不同的話。
    /// What a person sees before a delete: a line only when it has something to say, and the device's line by whether
    /// it is connected, offline or left alone.
    #[test]
    fn the_impact_lists_what_goes_and_what_happens_on_the_device() {
        let full = json!({
            "tunnel": { "id": 7, "name": "pi-box", "reverse_port": 40007 }, "online": true, "uninstall_script": "sh ~/.ssh/telepy-k7m2q9xd.sh uninstall",
            "accounts": ["pi", "root"], "sharees": [{ "username": "bob" }, { "username": "dave" }], "in_use": [{ "username": "bob" }], "lan_hosts": 3,
            "device_keys": [{}, {}], "grants": [{ "client_name": "Claude" }], "ai_sessions": [{}],
        });
        let lines = impact_lines(&full, false);
        assert_eq!(lines.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["tunnel", "shared with", "in use by", "app sessions", "apps", "LAN hosts", "device"]);
        let text = |label: &str| lines.iter().find(|(l, _)| *l == label).map(|(_, t)| t.clone()).unwrap_or_default();
        assert_eq!(text("tunnel"), "pi-box (#7, port 40007), connected");
        assert_eq!(text("shared with"), "2: bob, dave (they lose it)");
        assert!(text("device").starts_with("its tunnel service is removed") && text("device").contains("2 keys Telepy installed there (pi, root)"), "{}", text("device"));
        let bare = json!({ "tunnel": { "id": 7, "name": "pi-box", "reverse_port": 40007 }, "online": false, "uninstall_script": "sh ~/.ssh/telepy-k7m2q9xd.sh uninstall", "accounts": [], "sharees": [], "in_use": [], "lan_hosts": 0, "device_keys": [], "grants": [], "ai_sessions": [] });
        let lines = impact_lines(&bare, false);
        assert_eq!(lines.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["tunnel", "device"]);
        assert_eq!(lines.last().map(|(_, t)| t.as_str()), Some("offline, so nothing can be cleaned there; on the device later: sh ~/.ssh/telepy-k7m2q9xd.sh uninstall"));
        assert!(impact_lines(&full, true).last().is_some_and(|(_, t)| t.starts_with("--keep-device: the tunnel's service and the keys Telepy installed for people stay") && t.contains("only Telepy's own login key")));
        assert!(impact_lines(&bare, true).last().is_some_and(|(_, t)| t.starts_with("--keep-device, and it is offline anyway")));
        let many: Vec<Value> = (0..9).map(|i| json!({ "username": format!("u{i}") })).collect();
        let crowded = json!({ "tunnel": {}, "sharees": many });
        assert!(impact_lines(&crowded, false).iter().any(|(l, t)| *l == "shared with" && t.starts_with("9: u0, u1, u2, u3, u4, u5 and 3 more")));
    }

    /// 重新登入要的是現在有的加上刪除，不多要；問不到現在有什麼才用預設的。
    /// A new sign-in asks for what this one holds plus the delete and no more; the default only when that is unknown.
    #[test]
    fn a_new_sign_in_asks_for_what_this_one_holds_plus_the_delete() {
        let held = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(scope_with_delete(&held(&["tunnels:read", "ssh:exec"])), "tunnels:read ssh:exec tunnels:delete");
        assert_eq!(scope_with_delete(&held(&["tunnels:read", "tunnels:delete"])), "tunnels:read tunnels:delete");
        assert_eq!(scope_with_delete(&[]), format!("{DEFAULT_SCOPE} tunnels:delete"));
    }

    /// 名稱與 id 兩種讀法指到不同通道時不刪；報告的每一步有自己的說法。
    /// A name that reads two ways deletes nothing; each step of the report has its own words.
    #[test]
    fn two_readings_delete_nothing_and_steps_read_plainly() {
        let tunnels = [json!({ "id": 42, "host_friendly_name": "lab" }), json!({ "id": 7, "host_friendly_name": "42" })];
        assert!(two_readings(&tunnels, "42").is_some_and(|w| w.contains("which one is deleted")));
        assert!(two_readings(&tunnels, "lab").is_none() && two_readings(&tunnels, "7").is_none());
        let report = json!({ "steps": [{ "step": "service", "state": "done" }, { "step": "keys", "state": "skipped", "reason": "offline" }, { "step": "watch", "state": "warn", "reason": "came back" }, { "step": "new-step", "state": "failed" }] });
        assert_eq!(
            step_lines(&report),
            [("device service", "done", ""), ("device keys", "skipped", "offline"), ("staying away", "warn", "came back"), ("new-step", "failed", "")].map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        );
        assert!(step_lines(&json!({})).is_empty());
    }
}
