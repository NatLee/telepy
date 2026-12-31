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
pub(super) const DELETE: allowed::Needs = allowed::Needs {
    scopes: &["tunnels:read", DELETE_SCOPE],
    asking: || tr!("Deleting a tunnel needs the {DELETE_SCOPE} permission, which this sign-in does not have. Signing in again to ask for it: tick \"Delete tunnels\" on the approval page (it warns you first)…"),
};

/// 名稱與 id 不能有兩種讀法：一條通道叫 `42`、另一條的 id 是 42 時拒絕（刪錯救不回來）。純函式。
/// A name can't read two ways: refused when one tunnel is called `42` and another's id is 42 (a wrong delete cannot
/// be undone). Pure.
pub(crate) fn two_readings(tunnels: &[Value], raw: &str) -> Option<String> {
    reads_two_ways(tunnels, raw).map(|(by_name, by_id)| tr!("'{raw}' is the name of tunnel #{} and the id of '{}': name the tunnel the other way to be sure which one is deleted.", by_name.at("id"), name_of(by_id)))
}

/// 打的字不是一條通道：空的，或帶著帳號（`@`）。讀清單之前就知道。純函式。/ Typed text that is not one tunnel: empty,
/// or with an account in it (`@`). Known before the list is read. Pure.
fn not_one_tunnel(raw: &str) -> bool {
    raw.is_empty() || raw.contains('@')
}

/// `telepy rm <text>` 照打會收、而且讀的就是這段字：`rm_cmd` 先去掉前後空白（所以前後有空白的字讀的是別的），不是一條
/// 通道的與有兩種讀法的不收。選完印出來的那一行只寫這種字（`choose::Said::Taken`）。純函式。
/// Text that `telepy rm <text>` takes when typed, and reads as it is: `rm_cmd` drops surrounding blanks first (so text
/// with them reads as something else), and refuses what is not one tunnel and what reads two ways. The line printed
/// after a pick writes only such text (`choose::Said::Taken`). Pure.
pub(crate) fn rm_takes(tunnels: &[Value], text: &str) -> bool {
    text == text.trim() && !not_one_tunnel(text) && two_readings(tunnels, text).is_none()
}

/// 被拒的原因換成一句人話與該跑的指令；`with_delete` = 重新登入要的那些權限，`keep` = 那時候要自己選的（`allowed::Held::to_keep`）。
/// 不是這幾種就 None（照一般的錯誤印）。純函式。
/// A refusal in plain words with the command to run; `with_delete` = the permissions to sign in again for, `keep` = what to
/// choose by hand then (`allowed::Held::to_keep`). None for any other error (printed the usual way). Pure.
pub(crate) fn rm_refusal(status: u16, body: &Value, server: &str, token: bool, with_delete: &str, keep: &[String]) -> Option<String> {
    if status != 403 {
        return None;
    }
    match (s(body, "code"), s(body, "scope")) {
        ("token_scope", DELETE_SCOPE) if token => Some(tr!(
            "This API token was not given {DELETE_SCOPE}, which deleting a tunnel needs.\nMake a token with {DELETE_SCOPE} on the API page (it asks you to confirm, since a delete cannot be undone) and use that one: telepy login {server} --with-token -"
        )),
        ("token_scope", DELETE_SCOPE) => {
            let how = tr!("This sign-in may not delete tunnels: that needs {DELETE_SCOPE}, which the approval page leaves unticked and warns about.\nSign in again and tick it: telepy login {server} --scope \"{with_delete}\"\nOr delete the tunnel in the Telepy web app.");
            Some(std::iter::once(how).chain(keep.iter().cloned()).collect::<Vec<_>>().join("\n"))
        }
        // 還沒把刪除分出來的伺服器：刪除要 tunnels:manage，只有 API token 拿得到。/ A server from before deleting had a
        // scope of its own: it needs tunnels:manage, which only API tokens carry.
        ("token_scope", "tunnels:manage") => Some(tr!("This Telepy server is older: deleting a tunnel there needs tunnels:manage, which only API tokens have.\nUse an API token with tunnels:manage (telepy login {server} --with-token -), or delete the tunnel in the Telepy web app.")),
        ("token_route", _) => Some(ts!("This Telepy server is older and does not let telepy delete tunnels: delete the tunnel in the Telepy web app.").to_string()),
        _ => None,
    }
}

/// 這次登入沒有刪除的權限（預設就沒有）。/ This sign-in has no delete permission (the default has none).
fn lacks(e: &anyhow::Error) -> bool {
    e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 403 && s(&h.body, "code") == "token_scope" && s(&h.body, "scope") == DELETE_SCOPE)
}

fn explained(e: anyhow::Error, api: &Api) -> anyhow::Error {
    // 印出來的指令要現在有的那些權限，再加上刪除，和頁面上要自己選的：照打的人不會因此弄丟別的。
    // The printed command names what is held now and the delete, and what is to be chosen on the page follows it: whoever types it loses nothing else by it.
    let held = if lacks(&e) && !api.uses_token() { allowed::Held::ask(api).ok() } else { None };
    let with_delete = held.as_ref().map_or_else(|| format!("{DEFAULT_SCOPE} {DELETE_SCOPE}"), |held| held.with(&DELETE));
    let keep = held.map(|held| held.to_keep(api, &DELETE, false)).unwrap_or_default();
    let text = e.downcast_ref::<api::HttpError>().and_then(|h| rm_refusal(h.status, &h.body, &api.server, api.uses_token(), &with_delete, &keep).map(|m| (h.status, m)));
    match text {
        Some((status, message)) => api::Explained { status, message }.into(),
        None => e,
    }
}

/// 一個清單寫成「3: a, b, c」（太多就寫前幾個與還有幾個）。純函式。/ A list as "3: a, b, c" (the first few and how many
/// more when it is long). Pure.
fn counted(names: &[String]) -> String {
    const SHOWN: usize = 6;
    let head: Vec<&str> = names.iter().take(SHOWN).map(String::as_str).collect();
    let more = names.len().saturating_sub(SHOWN);
    let (count, list) = (names.len(), head.join(ts!(", ")));
    if more > 0 {
        tr!("{count}: {list} and {more} more")
    } else {
        tr!("{count}: {list}")
    }
}

/// 刪除前的檢查 → 給人看的幾行（標籤、內容）：通道本身、會失去存取的人、正在用的人、裝置上會被收掉的、受影響的 app。
/// 沒有的那幾行不出現。`keep_device` = 不動裝置。純函式。
/// The check before a delete → the lines a person reads (label, text): the tunnel, who loses access, who is using it,
/// what comes off the device, the apps it touches. A line with nothing to say is left out. `keep_device`: the device
/// is left alone. Pure.
pub(crate) fn impact_lines(check: &Value, keep_device: bool, now: i64) -> Vec<(&'static str, String)> {
    let names = |v: &Value, key: &str| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.at(key).as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let strings = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let online = check.at("online").as_bool() == Some(true);
    let (name, id, port) = (s(check.at("tunnel"), "name"), check.at("tunnel").at("id"), check.at("tunnel").at("reverse_port"));
    let mut out = vec![("tunnel", if online { tr!("{name} (#{id}, port {port}), connected") } else { tr!("{name} (#{id}, port {port}), offline") })];
    let sharees = names(check.at("sharees"), "username");
    if !sharees.is_empty() {
        out.push(("shared with", tr!("{} (they lose it)", counted(&sharees))));
    }
    // Telepy 回的是人數（不是名單）。/ Telepy answers with how many people, not who.
    let using = check.at("in_use").as_i64().unwrap_or(0);
    if using > 0 {
        let people = crate::lang::noun::PERSON.count(usize::try_from(using).unwrap_or(usize::MAX));
        out.push(("in use by", tr!("{people} right now (their sessions end)")));
    }
    let sessions = check.at("ai_sessions").as_array().map(Vec::len).unwrap_or(0);
    if sessions > 0 {
        out.push(("app sessions", tr!("{sessions} open, closed by the delete")));
    }
    // 不限通道的授權（多半就是這次的 CLI 登入）什麼都沒少，不列；範圍沒說、或是這邊不認得的說法，不猜，照兩種都涵蓋的
    // 說法列出來（不能因為不認得就漏掉）。
    // An authorization for every tunnel (this very CLI sign-in, as a rule) loses nothing and is not listed; one whose
    // reach is not said, or said in a word this version does not know, is not guessed at: it is listed with the
    // wording that covers both (never dropped for being unknown).
    let reach = |want: &dyn Fn(&str) -> bool| -> Vec<String> {
        let grants = check.at("grants").as_array().map(Vec::as_slice).unwrap_or_default();
        grants.iter().filter(|g| want(g.at("coverage").as_str().unwrap_or_default())).filter_map(|g| g.at("client_name").as_str().map(str::to_string)).collect()
    };
    for (names, what) in [
        (reach(&|c| c == "only"), ts!("this is the only tunnel they reach: left with none, and still authorized unless --revoke-apps")),
        (reach(&|c| c == "shared"), ts!("they lose this tunnel and keep their others")),
        (reach(&|c| !matches!(c, "only" | "shared" | "all")), ts!("they lose this tunnel; an app that reaches only it stays authorized unless --revoke-apps")),
    ] {
        if !names.is_empty() {
            out.push(("apps", tr!("{} ({what})", counted(&names))));
        }
    }
    let hosts = check.at("lan_hosts").as_i64().or_else(|| check.at("lan_hosts").as_array().map(|a| i64::try_from(a.len()).unwrap_or(i64::MAX))).unwrap_or(0);
    if hosts > 0 {
        out.push(("LAN hosts", tr!("{hosts} on record, deleted with it")));
    }
    let accounts = strings(check.at("accounts"));
    let keys = check.at("device_keys").as_array().map(Vec::len).unwrap_or(0);
    // 裝置說過它那邊的服務已經移除（清單上的 removed）：那邊沒有服務可收了。/ The device said its service was removed
    // there (`removed` in the list): no service is left to take off it.
    let left = check.at("left_at").as_str().filter(|_| !online).map(|at| table::ago(Some(at), now));
    let device = if let Some(when) = left {
        // 裝置上的移除只問通道金鑰與 Telepy 的登入金鑰；Telepy 替人裝的金鑰它不碰，所以一定還在。
        // The uninstall on a device asks only about the tunnel's key and Telepy's login key; keys Telepy installed for
        // people are not its to touch, so they are still there.
        // 哪些帳號：讀得到這些金鑰的那幾個（不是通道全部的登入帳號）。/ Which accounts: the ones that read these keys,
        // not every login account of the tunnel.
        let mut holders: Vec<&str> = Vec::new();
        for account in check.at("device_keys").as_array().into_iter().flatten().flat_map(|k| k.at("accounts").as_array().into_iter().flatten()).filter_map(Value::as_str) {
            if !holders.contains(&account) {
                holders.push(account);
            }
        }
        let holders = holders.join(ts!(", "));
        let stay = match (keys, holders.is_empty()) {
            (0, _) => ts!("Telepy's own key stays in authorized_keys if the uninstall on the device kept it").to_string(),
            (1, true) => tr!("the {keys} key Telepy installed there stays in authorized_keys until removed by hand, and so does Telepy's own key if the uninstall on the device kept it"),
            (1, false) => tr!("the {keys} key Telepy installed there (for {holders}) stays in authorized_keys until removed by hand, and so does Telepy's own key if the uninstall on the device kept it"),
            (_, true) => tr!("the {keys} keys Telepy installed there stay in authorized_keys until removed by hand, and so does Telepy's own key if the uninstall on the device kept it"),
            (_, false) => tr!("the {keys} keys Telepy installed there (for {holders}) stay in authorized_keys until removed by hand, and so does Telepy's own key if the uninstall on the device kept it"),
        };
        tr!("its tunnel service was already uninstalled there {when}, so there is no service to remove; Telepy cannot reach it: {stay}")
    } else if keep_device && online {
        ts!("--keep-device: the tunnel's service and the keys Telepy installed for people stay there; only Telepy's own login key is taken out of authorized_keys").to_string()
    } else if keep_device {
        ts!("--keep-device, and it is offline anyway: nothing is touched there").to_string()
    } else if online {
        let accounts = accounts.join(ts!(", "));
        match (keys, accounts.is_empty()) {
            (0, true) => ts!("its tunnel service is removed and Telepy's own key taken out of authorized_keys").to_string(),
            (0, false) => tr!("its tunnel service is removed and Telepy's own key taken out of authorized_keys ({accounts})"),
            (1, true) => tr!("its tunnel service is removed and Telepy's own key taken out of authorized_keys, with {keys} key Telepy installed there"),
            (1, false) => tr!("its tunnel service is removed and Telepy's own key taken out of authorized_keys, with {keys} key Telepy installed there ({accounts})"),
            (_, true) => tr!("its tunnel service is removed and Telepy's own key taken out of authorized_keys, with {keys} keys Telepy installed there"),
            (_, false) => tr!("its tunnel service is removed and Telepy's own key taken out of authorized_keys, with {keys} keys Telepy installed there ({accounts})"),
        }
    } else {
        tr!("offline, so nothing can be cleaned there; on the device later: {}", s(check, "uninstall_script"))
    };
    out.push(("device", device));
    out
}

/// 做完的一步 → 給人看的一行：（步驟、結果、原因）。純函式。/ A finished step → its line for people: (step, outcome,
/// reason). Pure.
pub(crate) fn step_line(st: &Value) -> (String, String, String) {
    let label = |step: &str| match step {
        "service" => ts!("device service"),
        "keys" => ts!("device keys"),
        "stop" => ts!("stopping it"),
        "watch" => ts!("staying away"),
        "telepy" => ts!("Telepy's records"),
        "disconnect" => ts!("disconnecting"),
        other => return other.to_string(),
    }
    .to_string();
    (label(s(st, "step")), s(st, "state").to_string(), reason_words(s(st, "reason")).to_string())
}

/// 看裝置看到一半斷了，也沒有找到可以停的服務。/ The look at the device broke off with nothing found to stop.
const LOOK_FAILED: &str = "look_failed";

/// 一步為什麼是這個結果：伺服器給的代號，用人話說（認不得的照原樣）。/ Why a step ended as it did: the server's code in
/// words for people (an unknown one as it is).
fn reason_words(reason: &str) -> &str {
    match reason {
        "off" => ts!("not asked for"),
        "offline" => ts!("the device is offline"),
        "forced" => ts!("the device was skipped"),
        "not_found" => ts!("nothing to stop was found"),
        "still_connected" => ts!("the device is still connected"),
        "not_stopped" => ts!("it never stopped"),
        "came_back" => ts!("the device tried to connect again"),
        LOOK_FAILED => ts!("the look at the device broke off"),
        other => other,
    }
}

/// 正在做的那幾步（可能同時兩步）→ 轉圈那一行說什麼。純函式。/ The steps being taken (there may be two at once) → what the turning line says. Pure.
fn doing(name: &str, active: &[String]) -> String {
    let on = |step: &str| active.iter().any(|a| a == step);
    match (on("service"), on("keys")) {
        (true, true) => tr!("Taking the service and the keys off {name}"),
        (true, false) => tr!("Taking the service off {name}"),
        (false, true) => tr!("Taking the keys off {name}"),
        _ if on("stop") => tr!("Waiting for {name} to disconnect"),
        _ if on("watch") => tr!("Checking {name} stays away (Ctrl+C: don't wait)"),
        _ => tr!("Deleting {name}"),
    }
}

/// 刪除走到哪了：Ctrl+C 時說的話看它。/ How far the delete got: what Ctrl+C says depends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reached {
    /// 還在看裝置：看到一半斷了，伺服器就停下來不刪。/ Still looking at the device: should that break off, the server stops without deleting.
    Looking,
    /// 一定會刪，停不下來。/ Certain to be deleted; it cannot be called off.
    UnderWay,
    /// 伺服器停下來沒有刪，正在問要不要照刪。/ The server stopped without deleting, and the person is being asked.
    Kept,
    /// 從 Telepy 刪掉了。/ Deleted from Telepy.
    Gone,
    /// 做完了，要說的也都說了（或正在說）。/ All done, and all said (or being said).
    Told,
}

/// 只知道刪掉了：伺服器沒有說報告（舊的），或連線斷過。/ All that is known is that it is deleted: the server told no report (an older one), or the connection was cut.
fn only_deleted() -> Value {
    json!({ "deleted": true, "steps": [] })
}

/// 這一步說明刪除一定會做下去嗎：伺服器只在步驟 `service` 看不成裝置時停下來，別的步驟開始了、或那一步有別的結果，就不會停了。純函式。
/// Does this step mean the delete is certain to go on? The server stops only when step `service` could not look at the
/// device; once another step begins, or that one ends in any other way, it does not stop. Pure.
fn goes_on(st: &Value) -> bool {
    s(st, "step") != "service" || (s(st, "state") != "active" && s(st, "reason") != LOOK_FAILED)
}

/// 沒有刪，還在。/ Not deleted, still there.
fn still_there(name: &str, raw: &str) {
    ui::say(ui::Mark::Off, &tr!("{name} is still there. To try again: telepy rm {raw}"));
}

/// 一步一步印出來的刪除。/ A delete shown step by step.
struct Live {
    name: String,
    /// `--json`：只換轉圈那一行，不印每一步。/ `--json`: only the turning line changes, no step is printed.
    quiet: bool,
    line: Option<ui::Spinner>,
    active: Vec<String>,
    /// 印過的步驟。/ The steps already printed.
    printed: Vec<String>,
    /// 看裝置時斷了就會停下來問人：那一步不必先印（問題裡說得更清楚）。/ A look that breaks off stops and asks: that step
    /// is not printed first (the question says more).
    asks: bool,
    reached: std::sync::Arc<std::sync::Mutex<Reached>>,
    /// 開始看裝置會不會又來之前，伺服器說的報告（只差那一件事）：不等的人靠它知道還有什麼要自己動手。舊的伺服器不說。
    /// The report the server tells before it watches whether the device comes back (all but that): whoever does not
    /// wait learns from it what is left to do by hand. An older server tells none.
    so_far: std::sync::Arc<std::sync::Mutex<Option<Value>>>,
}

impl Live {
    /// 開始畫，並接管 Ctrl+C：刪除在伺服器上停不下來，離開時要說清楚，不能讓人以為取消了。
    /// Start drawing, and take Ctrl+C over: the delete cannot be called off on the server, and leaving has to say so
    /// rather than let anyone think it was cancelled.
    fn start(name: &str, raw: &str, quiet: bool, asks: bool) -> Live {
        let reached = std::sync::Arc::new(std::sync::Mutex::new(if asks { Reached::Looking } else { Reached::UnderWay }));
        let so_far = std::sync::Arc::new(std::sync::Mutex::new(None::<Value>));
        let (now, known, who, raw) = (reached.clone(), so_far.clone(), name.to_string(), raw.to_string());
        crate::signals::watch(move |stop| {
            // 說完之前不放：正在印的報告先印完（[`Live::finish`]），這裡要說的也不會被追上。/ Held to the end: a report being
            // printed is printed whole first ([`Live::finish`]), and nothing overtakes what is said here.
            let reached = now.locked();
            // 在同一把鎖裡說完就結束：轉圈那一行不會又畫回來。/ Said and ended under one lock: the turning line is not drawn again.
            ui::over_spinner(|| {
                match *reached {
                    Reached::Told => {}
                    Reached::Gone => {
                        ui::say(ui::Mark::Off, &tr!("Not waiting: {who} is deleted. Whether its device keeps trying to connect was not checked."));
                        // 那時候知道的報告：沒等的那一步不在裡面。/ The report as known by now: the step that was not waited for is not in it.
                        match known.locked().take() {
                            report if quiet => drop(print_json(&report.unwrap_or_else(only_deleted))),
                            Some(report) => left_by_hand(&report),
                            None => {}
                        }
                    }
                    Reached::Kept => {
                        // 游標還在問題那一行。/ The cursor is still on the question's line.
                        eoutln!();
                        still_there(&who, &raw);
                    }
                    Reached::Looking => {
                        ui::say(ui::Mark::Off, &tr!("Stopped waiting. Telepy goes on by itself and deletes {who}, unless its look at the device breaks off."));
                        ui::hint(ts!("See whether it is gone: telepy ls"));
                    }
                    Reached::UnderWay => {
                        ui::say(ui::Mark::Off, &tr!("Stopped waiting. A delete that has begun goes on at Telepy: {who} is still being deleted."));
                        ui::hint(ts!("See whether it is gone: telepy ls"));
                    }
                }
                // 要做的做完了，只是不等確認。/ What was asked for is done; only the check was not waited for.
                if stop == crate::signals::Stop::CtrlC && matches!(*reached, Reached::Gone | Reached::Told) {
                    crate::end(0);
                }
                crate::signals::leave(crate::signals::Why::Signal(stop));
            });
        });
        Live { line: Self::turning(name), name: name.to_string(), quiet, active: Vec::new(), printed: Vec::new(), asks, reached, so_far }
    }

    /// 轉圈的那一行，還沒有哪一步在做。/ The turning line, before any step is being taken.
    fn turning(name: &str) -> Option<ui::Spinner> {
        ui::spin(&doing(name, &[]), Duration::from_millis(350), None)
    }

    /// 伺服器停下來沒有刪：擦掉那一行，接下來要問人。/ The server stopped without deleting: the line goes, a question comes.
    fn kept(&mut self) {
        self.line = None;
        *self.reached.locked() = Reached::Kept;
    }

    /// 說了照刪：從頭再來一次，這次不會再問。/ Told to delete anyway: from the beginning, with no more questions.
    fn again(&mut self) {
        *self.reached.locked() = Reached::UnderWay;
        self.asks = false;
        self.active.clear();
        self.printed.clear();
        self.line = Self::turning(&self.name);
    }

    /// 伺服器說的一步：開始了就換那一行，結束了就印出來。/ A step as the server tells it: one that starts changes the
    /// line, one that ends is printed.
    fn step(&mut self, st: &Value) {
        if goes_on(st) {
            let mut reached = self.reached.locked();
            if *reached == Reached::Looking {
                *reached = Reached::UnderWay;
            }
        }
        let (id, state) = (s(st, "step").to_string(), s(st, "state"));
        if st.at("report").is_object() {
            *self.so_far.locked() = Some(st.at("report").clone());
        }
        self.active.retain(|a| *a != id);
        if state == "active" {
            self.active.push(id.clone());
        } else if !(self.asks && s(st, "reason") == LOOK_FAILED) {
            self.ended(st);
        }
        if let Some(line) = &self.line {
            // 只有「看它回不回來」是固定那麼久；其他的秒數是最多等多久。/ Only "does it come back" takes exactly that long; elsewhere the seconds are the longest wait.
            let left = (id == "watch" && state == "active").then(|| st.at("secs").as_u64()).flatten().map(Duration::from_secs);
            line.say(&doing(&self.name, &self.active), left);
        }
    }

    fn ended(&mut self, st: &Value) {
        let id = s(st, "step").to_string();
        if self.printed.contains(&id) {
            return;
        }
        if !self.quiet {
            let (step, state, reason) = step_line(st);
            let said = state_words(&state);
            let text = if reason.is_empty() { tr!("{step}: {said}") } else { tr!("{step}: {said} ({reason})") };
            ui::over_spinner(|| ui::say(step_mark(&state), &text));
        }
        let gone = id == "disconnect";
        self.printed.push(id);
        if gone {
            self.said_deleted();
        }
    }

    /// 說「刪好了」（只說一次）。/ Say it is deleted (once).
    fn said_deleted(&self) {
        if std::mem::replace(&mut *self.reached.locked(), Reached::Gone) != Reached::Gone && !self.quiet {
            let name = &self.name;
            ui::over_spinner(|| ui::say_out(ui::Mark::Ok, &tr!("Deleted {name}.")));
        }
    }

    /// 做完了：補上伺服器沒有邊做邊說的（舊的伺服器、連線斷過），再說還有什麼要自己動手，`--json` 就是印出報告。
    /// It is over: whatever the server did not tell on the way (an older server, a connection that was cut), then what is
    /// left to do by hand; with `--json`, the report.
    fn finish(mut self, report: &Value) -> Result<()> {
        self.line = None;
        for st in report.at("steps").as_array().into_iter().flatten() {
            self.ended(st);
        }
        self.said_deleted();
        // 說完之前不放：Ctrl+C 不會把報告切成一半（[`Live::start`]）。/ Held until all is said: Ctrl+C does not cut the report in half ([`Live::start`]).
        let mut reached = self.reached.locked();
        *reached = Reached::Told;
        if self.quiet {
            return print_json(report);
        }
        if report.at("service").at("came_back").as_bool() == Some(true) {
            ui::hint(ts!("Something on the device still starts this tunnel. It can't get in any more; to end it, look there for a service, a crontab line or a container that runs it."));
        }
        left_by_hand(report);
        Ok(())
    }
}

/// 一步的結果，給人看的字（認不得的照原樣）。/ A step's outcome in words for people (an unknown one as it is).
fn state_words(state: &str) -> &str {
    match state {
        "done" => ts!("done"),
        "skipped" => ts!("skipped"),
        "warn" => ts!("warn"),
        "failed" => ts!("failed"),
        other => other,
    }
}

/// 檢查的一行的標籤，給人看的那一份。/ A label of the check, as people read it.
fn impact_label(key: &'static str) -> &'static str {
    match key {
        "tunnel" => ts!("tunnel"),
        "shared with" => ts!("shared with"),
        "in use by" => ts!("in use by"),
        "app sessions" => ts!("app sessions"),
        "apps" => ts!("apps"),
        "LAN hosts" => ts!("LAN hosts"),
        "device" => ts!("device"),
        other => other,
    }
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
/// 這條通道刪不刪得了：自己的，或自己是它的管理者。/ Whether this tunnel is one's to delete: one's own, or one that one may manage.
fn may_delete(t: &Value) -> bool {
    t.at("is_owner").as_bool() == Some(true) || s(t, "user_permission") == "admin"
}

pub(crate) fn rm_cmd(mut api: Api, a: RmArgs) -> Result<i32> {
    let typed = a.tunnel.as_deref().map(str::trim);
    if typed.is_some_and(not_one_tunnel) {
        print_error(&anyhow!(ts!("telepy rm takes one tunnel, by its name or id (not an account on it): telepy rm <tunnel>")));
        return Ok(2);
    }
    let d = dashboard(&api)?;
    let (t, raw) = match typed {
        Some(raw) => {
            if let Some(why) = two_readings(&d.tunnels, raw) {
                print_error(&anyhow!("{why}"));
                return Ok(2);
            }
            (resolve(&d.tunnels, raw)?.0, raw.to_string())
        }
        // 沒寫是哪一條（只有在終端機上、沒加 `--yes` 才會到這裡）：從清單選。選了不算確認，下面照樣要把名稱打一次。
        // No tunnel was named (which only gets here on a terminal, without `--yes`): it is picked from the list. A pick
        // is no confirmation: the name is still to be typed below.
        None => {
            let none = ts!("None of your tunnels is yours to delete: only a tunnel's owner, or someone who may manage it, can delete it.");
            let device = choose::tunnel_itself(&d, &d.tunnels, ts!("Choose a tunnel to delete"), ts!("choose"), none, |t| (!may_delete(t)).then(|| ts!("not yours to delete").to_string()))?;
            // 印出來的那一行照打要能跑、讀到的是選的這一條：只寫上面收的字（`rm_takes`），過不了的名稱寫成 id。
            // The printed line has to run when typed and read as the tunnel picked: only text that is taken above is
            // written (`rm_takes`), and a name that is not is written as the id.
            let takes = |text: &str| rm_takes(&d.tunnels, text);
            choose::say_line(&d.tunnels, &["rm"], None, &[choose::Said::Taken(&device, &takes)]);
            let raw = choose::written_taken(&d.tunnels, &device, &takes);
            (device.tunnel, raw)
        }
    };
    let raw = raw.as_str();
    let id = t.at("id").as_i64().ok_or_else(|| anyhow!(tr!("Telepy's answer has no id for '{raw}'; try again.")))?;
    // 之後的訊息把這一條寫進指令裡（「再試一次：telepy rm …」），人會照著打進 shell：要引號才打得進去的（舊名稱裡的
    // 空白）就加上引號。/ Later messages write this tunnel into a command («To try again: telepy rm …») that is typed
    // into a shell as shown: text that needs quotes there (a blank in an older name) gets them.
    let quoted = choose::shell_word(raw);
    let raw = quoted.as_str();
    let name = name_of(&t).to_string();
    let check_path = format!("/api/reverse/server/{id}/delete-check");
    let mut check = api.get(&check_path);
    // 這次登入沒有刪除的權限（預設就沒有）：在終端機上直接重新登入一次去要，同意頁會先警告。
    // The sign-in has no delete permission (the default has none): on a terminal, sign in again right here to ask for
    // it; the approval page warns first.
    if check.as_ref().is_err_and(lacks) && allowed::may_ask(&api) {
        api = allowed::again(&api, &DELETE)?;
        check = api.get(&check_path);
    }
    let check = check.map_err(|e| explained(e, &api))?;
    if !a.json {
        let mut g = ui::Group::new(&tr!("Deleting {name} takes with it"));
        for (label, text) in impact_lines(&check, a.keep_device, now()) {
            g.row(impact_label(label), text);
        }
        ui::eprint(&[g]);
    }
    if !a.yes {
        // 第二次確認：把名字打一次。沒有終端機可問就不刪。/ The second check: the name, typed. No terminal to ask
        // in means no delete.
        match uninstall_cmd::ask(&tr!("\nThis cannot be undone. Type the tunnel's name ({name}) to delete it: ")) {
            None => bail!(tr!("No terminal to ask in: run telepy rm {raw} --yes to delete without being asked.")),
            Some(typed) if typed == name.to_lowercase() => {}
            Some(_) => {
                ui::say(ui::Mark::Off, ts!("That is not the tunnel's name: nothing was deleted."));
                return Ok(1);
            }
        }
    }
    let on_device = !a.keep_device;
    let mut live = Live::start(&name, raw, a.json, !a.yes);
    let send = |live: &mut Live, stop_when_unseen: bool| {
        let path = format!("/api/reverse/server/keys/{id}?remove_device_keys={on_device}&remove_service={on_device}&revoke_grants={}&stop_when_unseen={stop_when_unseen}", a.revoke_apps);
        api.json_told(Method::DELETE, &path, DELETE_TIMEOUT, |st| live.step(st))
    };
    // 看裝置時斷了，不知道服務還在不在：先問要不要照刪。`--yes` 說了不要問，就照刪（報告會說沒看成）。
    // The look at the device broke off, so nobody knows whether the service is there: ask before deleting anyway.
    // `--yes` said not to ask, so it goes on (the report says that the device was not seen).
    let mut sent = send(&mut live, !a.yes);
    if let Some(accounts) = sent.as_ref().err().and_then(unseen) {
        live.kept();
        ui::say(ui::Mark::Warn, ts!("Telepy could not finish looking at the device, so the tunnel is not deleted yet:"));
        for (account, why) in &accounts {
            ui::say(ui::Mark::Off, &format!("{account}: {why}"));
        }
        match uninstall_cmd::ask(&tr!("Delete {name} anyway? What runs the tunnel may stay on the device. [y/N] ")).as_deref() {
            Some("y" | "yes") => {
                live.again();
                sent = send(&mut live, false);
            }
            _ => {
                still_there(&name, raw);
                return Ok(1);
            }
        }
    }
    let report = match sent {
        Ok(report) => report,
        // 被拒絕（403、404、409…）就是沒刪；根本沒送到（連不上、查不到名稱）也是。/ A refusal (403, 404, 409…) means
        // nothing was deleted, and so does a request that never arrived (nothing listening, no such name).
        Err(e) if !may_be_running(&e) => return Err(explained(e, &api)),
        // 送出之後連線斷了，或前面的代理等不及：伺服器照樣做下去，等通道從清單消失。還在看裝置的話，它也可能停下來不刪：
        // 不說「一定會刪」。/ The connection dropped after the request went out, or a proxy in front gave up: the server
        // goes on all the same, so wait for the tunnel to leave the list. While it was still looking at the device it may
        // also stop without deleting, so nothing says that it certainly deletes.
        Err(e) => {
            live.line = None;
            let looking = *live.reached.locked() == Reached::Looking;
            let why = format!("{e:#}").lines().next().unwrap_or_default().to_string();
            ui::say(ui::Mark::Warn, &if looking { tr!("The connection was cut ({why}); Telepy goes on by itself. Waiting for {name} to leave the list…") } else { tr!("The connection was cut ({why}); the delete goes on at Telepy. Waiting for {name} to leave the list…") });
            match ui::wait(&tr!("Waiting for {name} to be gone"), || gone(&api, id)) {
                Gone::Yes => {}
                // `--revoke-apps` 撤掉的可能就是這次登入：走到那一步表示資料已經刪了。/ `--revoke-apps` may have
                // revoked this very sign-in: reaching that step means the rows were already deleted.
                Gone::SignedOut => {
                    ui::say_out(ui::Mark::Ok, &tr!("This sign-in no longer works, which is what --revoke-apps does once {name} is deleted. Sign in again to see the list: telepy login {}", api.server));
                    return Ok(0);
                }
                Gone::No if looking => bail!(tr!("{name} is still listed after {} s: Telepy deletes nothing when its look at the device breaks off, and may have stopped there. Look at it in the Telepy web app, or try again: telepy rm {raw}", GONE_WAIT.as_secs())),
                Gone::No => bail!(tr!("{name} is still listed after {} s: look at it in the Telepy web app (a delete may still be running there).", GONE_WAIT.as_secs())),
            }
            only_deleted()
        }
    };
    live.finish(&report).map(|()| 0)
}

/// 報告裡要人自己動手的事。看裝置會不會又來之前就知道了，所以不等的人（Ctrl+C）也聽得到。/ What the report leaves to do by
/// hand. It is known before the device is watched for coming back, so whoever does not wait (Ctrl+C) hears it too.
fn left_by_hand(report: &Value) {
    let left = report.at("keys_left").as_i64().unwrap_or(0);
    if left > 0 {
        // `keys_left` = Telepy 裝過、還留在裝置上的金鑰（離線、失敗或選擇保留）。/ `keys_left`: keys Telepy
        // installed that are still on the device (offline, a failure, or kept on purpose).
        ui::say(ui::Mark::Off, &if left == 1 { tr!("{left} key Telepy installed is still on the device: remove it from authorized_keys there by hand.") } else { tr!("{left} keys Telepy installed are still on the device: remove them from authorized_keys there by hand.") });
    }
}

/// Telepy 看裝置時斷了、停下來沒有刪：哪些帳號、斷在哪。別的錯誤 = None。純函式。/ Telepy stopped without deleting because
/// its look at the device broke off: which accounts, and where. None for any other error. Pure.
fn unseen(e: &anyhow::Error) -> Option<Vec<(String, String)>> {
    let h = e.downcast_ref::<api::HttpError>().filter(|h| h.status == 409 && s(&h.body, "code") == "device_not_seen")?;
    Some(h.body.at("accounts").as_array().map(|all| all.iter().map(|a| (s(a, "account").to_string(), s(a, "error").to_string())).collect()).unwrap_or_default())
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
            (403, scope("tunnels:delete"), false, &["tick it: telepy login https://t.example --scope \"tunnels:read tunnels:delete\"", "warns about", "web app.\nTick these too.\nOnly these tunnels."]),
            (403, scope("tunnels:delete"), true, &["This API token was not given tunnels:delete", "--with-token -"]),
            (403, scope("tunnels:manage"), false, &["older", "tunnels:manage"]),
            (403, json!({ "code": "token_route" }), true, &["older", "web app"]),
            (403, json!({ "detail": "You don't have permission to delete this tunnel." }), false, &[]),
            (404, scope("tunnels:delete"), false, &[]),
        ];
        for (status, body, token, says) in cases {
            let text = rm_refusal(status, &body, "https://t.example", token, "tunnels:read tunnels:delete", &["Tick these too.".into(), "Only these tunnels.".into()]);
            assert!(token || status != 403 || body.at("scope") == "tunnels:delete" || !text.as_deref().unwrap_or_default().contains("Tick"), "{text:?}");
            assert_eq!(text.is_some(), !says.is_empty(), "{status} {body}");
            for say in says {
                assert!(text.as_deref().unwrap_or_default().contains(say), "{say:?} in {text:?}");
            }
        }
    }

    /// 只有「看裝置時斷了」才問要不要照刪；別的 409（正在刪、正在換服務）照一般的錯誤說。
    /// Only a look that broke off asks about deleting anyway; any other 409 (being deleted, being switched) is an error.
    #[test]
    fn only_a_look_that_broke_off_asks_about_deleting_anyway() {
        let http = |status: u16, body: Value| anyhow::Error::from(api::HttpError { status, body });
        let accounts = json!([{ "account": "pi", "error": "the connection to the device dropped" }]);
        assert_eq!(unseen(&http(409, json!({ "code": "device_not_seen", "accounts": accounts }))), Some(vec![("pi".to_string(), "the connection to the device dropped".to_string())]));
        assert_eq!(unseen(&http(409, json!({ "code": "device_not_seen" }))), Some(vec![]));
        for (status, code) in [(409, "busy"), (502, "device_not_seen"), (404, "")] {
            assert_eq!(unseen(&http(status, json!({ "code": code, "accounts": accounts }))), None, "{status} {code}");
        }
        assert_eq!(unseen(&anyhow!("no route")), None);
    }

    /// 還在看裝置時不說「一定會刪」：看不成的話伺服器會停下來。/ While the device is still being looked at nothing says that
    /// the delete is certain: the server stops when the look breaks off.
    #[test]
    fn a_delete_is_certain_once_the_look_is_over() {
        for (step, state, reason, certain) in [("service", "active", "", false), ("service", "failed", LOOK_FAILED, false), ("service", "warn", "not_found", true), ("service", "done", "", true), ("service", "skipped", "offline", true), ("keys", "active", "", true), ("telepy", "done", "", true)] {
            assert_eq!(goes_on(&json!({ "step": step, "state": state, "reason": reason })), certain, "{step} {state} {reason}");
        }
    }

    /// 刪除前給人看的：每一行只在有東西時出現；裝置那一行照「連著 / 離線 / 不動裝置」說不同的話。
    /// What a person sees before a delete: a line only when it has something to say, and the device's line by whether
    /// it is connected, offline or left alone.
    #[test]
    fn the_impact_lists_what_goes_and_what_happens_on_the_device() {
        // 「現在」是固定的：已在裝置上移除的那一條是 5 分鐘前說的。/ "Now" is fixed: the tunnel removed on its device
        // said so five minutes before.
        const LEFT_AT: &str = "2026-12-23T05:12:58.303023Z";
        const NOW: i64 = 1_798_002_778 + 300;
        assert_eq!(table::parse_iso(LEFT_AT), Some(NOW - 300));
        let full = json!({
            "tunnel": { "id": 7, "name": "pi-box", "reverse_port": 40007 }, "online": true, "uninstall_script": "sh ~/.ssh/telepy-k7m2q9xd.sh uninstall",
            "accounts": ["pi", "root"], "sharees": [{ "username": "bob" }, { "username": "dave" }], "in_use": 2, "lan_hosts": 3,
            "device_keys": [{}, {}], "grants": [{ "client_name": "Claude" }], "ai_sessions": [{}],
        });
        let lines = impact_lines(&full, false, NOW);
        assert_eq!(lines.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["tunnel", "shared with", "in use by", "app sessions", "apps", "LAN hosts", "device"]);
        assert_eq!(lines.iter().find(|(l, _)| *l == "apps").map(|(_, t)| t.as_str()), Some("1: Claude (they lose this tunnel; an app that reaches only it stays authorized unless --revoke-apps)"), "no reach said: nothing is guessed");
        let text = |label: &str| lines.iter().find(|(l, _)| *l == label).map(|(_, t)| t.clone()).unwrap_or_default();
        assert_eq!(text("tunnel"), "pi-box (#7, port 40007), connected");
        assert_eq!(text("shared with"), "2: bob, dave (they lose it)");
        assert_eq!(text("in use by"), "2 people right now (their sessions end)");
        assert!(text("device").starts_with("its tunnel service is removed") && text("device").contains("2 keys Telepy installed there (pi, root)"), "{}", text("device"));
        let bare = json!({ "tunnel": { "id": 7, "name": "pi-box", "reverse_port": 40007 }, "online": false, "uninstall_script": "sh ~/.ssh/telepy-k7m2q9xd.sh uninstall", "accounts": [], "sharees": [], "in_use": 0, "lan_hosts": 0, "device_keys": [], "grants": [], "ai_sessions": [] });
        let lines = impact_lines(&bare, false, NOW);
        assert_eq!(lines.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["tunnel", "device"]);
        assert_eq!(lines.last().map(|(_, t)| t.as_str()), Some("offline, so nothing can be cleaned there; on the device later: sh ~/.ssh/telepy-k7m2q9xd.sh uninstall"));
        assert!(impact_lines(&full, true, NOW).last().is_some_and(|(_, t)| t.starts_with("--keep-device: the tunnel's service and the keys Telepy installed for people stay") && t.contains("only Telepy's own login key")));
        assert!(impact_lines(&bare, true, NOW).last().is_some_and(|(_, t)| t.starts_with("--keep-device, and it is offline anyway")));
        // 已經在裝置上移除的：不再叫人去那邊跑移除（--keep-device 也一樣，本來就沒有可留的）；又連上了就不算。
        // Removed on its device already: nobody is sent there to run the uninstall (the same with --keep-device, there
        // is nothing to keep); connected again, the mark does not count.
        let mut gone = bare.clone();
        gone["left_at"] = json!(LEFT_AT);
        for keep in [false, true] {
            let text = impact_lines(&gone, keep, NOW).last().map(|(_, t)| t.clone()).unwrap_or_default();
            assert!(text.starts_with("its tunnel service was already uninstalled there 5m ago, so there is no service to remove") && !text.contains("telepy-k7m2q9xd"), "{text}");
            assert!(text.ends_with("Telepy cannot reach it: Telepy's own key stays in authorized_keys if the uninstall on the device kept it"), "{text}");
        }
        // Telepy 替人裝的金鑰，裝置上的移除不會碰：說出還有幾把、在哪些帳號。/ Keys Telepy installed for people are not
        // touched by an uninstall on the device: how many are still there, and for which accounts.
        // 帳號是讀得到那些金鑰的帳號，不是通道全部的登入帳號（這裡 root 沒有任何一把）。/ The accounts are those that
        // read the keys, not every login account of the tunnel (root has none of them here).
        gone["accounts"] = json!(["pi", "root", "deploy"]);
        gone["device_keys"] = json!([{ "accounts": ["pi"] }, { "accounts": ["deploy", "pi"] }]);
        assert!(impact_lines(&gone, false, NOW).last().is_some_and(|(_, t)| t.contains("the 2 keys Telepy installed there (for pi, deploy) stay in authorized_keys until removed by hand, and so does Telepy's own key")));
        gone["device_keys"] = json!([{}]);
        assert!(impact_lines(&gone, false, NOW).last().is_some_and(|(_, t)| t.contains("the 1 key Telepy installed there stays in authorized_keys until removed by hand")));
        let mut back = full.clone();
        back["left_at"] = json!(LEFT_AT);
        assert!(impact_lines(&back, false, NOW).last().is_some_and(|(_, t)| t.starts_with("its tunnel service is removed")));
        // app：只碰得到這一條的、還有別條的各說各的；不限通道的（這次的 CLI 登入）不列。/ Apps: one line for those
        // that reach only this tunnel, one for those with others; one for every tunnel (this CLI sign-in) is not listed.
        let mut apps = bare.clone();
        apps["grants"] = json!([{ "client_name": "telepy CLI (laptop)", "coverage": "all" }, { "client_name": "Notes", "coverage": "only" }, { "client_name": "Ops", "coverage": "shared" }, { "client_name": "Bot", "coverage": "shared" }]);
        let lines: Vec<String> = impact_lines(&apps, false, NOW).into_iter().filter(|(l, _)| *l == "apps").map(|(_, t)| t).collect();
        assert_eq!(lines, ["1: Notes (this is the only tunnel they reach: left with none, and still authorized unless --revoke-apps)", "2: Ops, Bot (they lose this tunnel and keep their others)"]);
        // 不認得的說法不能讓那個 app 消失。/ A word this version does not know must not make the app vanish.
        apps["grants"] = json!([{ "client_name": "Later", "coverage": "some-new-word" }]);
        assert!(impact_lines(&apps, false, NOW).iter().any(|(l, t)| *l == "apps" && t.starts_with("1: Later (they lose this tunnel; an app that reaches only it")));
        apps["grants"] = json!([{ "client_name": "telepy CLI (laptop)", "coverage": "all" }]);
        assert!(impact_lines(&apps, false, NOW).iter().all(|(l, _)| *l != "apps"));
        let many: Vec<Value> = (0..9).map(|i| json!({ "username": format!("u{i}") })).collect();
        let crowded = json!({ "tunnel": {}, "sharees": many });
        assert!(impact_lines(&crowded, false, NOW).iter().any(|(l, t)| *l == "shared with" && t.starts_with("9: u0, u1, u2, u3, u4, u5 and 3 more")));
    }

    /// 名稱與 id 兩種讀法指到不同通道時不刪；報告的每一步有自己的說法。
    /// A name that reads two ways deletes nothing; each step of the report has its own words.
    #[test]
    fn two_readings_delete_nothing_and_steps_read_plainly() {
        let tunnels = [json!({ "id": 42, "host_friendly_name": "lab" }), json!({ "id": 7, "host_friendly_name": "42" })];
        assert!(two_readings(&tunnels, "42").is_some_and(|w| w.contains("which one is deleted")));
        assert!(two_readings(&tunnels, "lab").is_none() && two_readings(&tunnels, "7").is_none());
        let lines = |report: &Value| report.at("steps").as_array().into_iter().flatten().map(step_line).collect::<Vec<_>>();
        let report = json!({ "steps": [{ "step": "service", "state": "done" }, { "step": "keys", "state": "skipped", "reason": "offline" }, { "step": "watch", "state": "failed", "reason": "came_back" }, { "step": "new-step", "state": "failed", "reason": "a later reason" }] });
        assert_eq!(
            lines(&report),
            [("device service", "done", ""), ("device keys", "skipped", "the device is offline"), ("staying away", "failed", "the device tried to connect again"), ("new-step", "failed", "a later reason")].map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        );
        // 同時做的兩步說在一起；倒數那一步說得出可以不等。/ Two steps taken at once are said together; the one that counts down says it can be left.
        let on = |steps: &[&str]| doing("lab", &steps.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(on(&["service", "keys"]), "Taking the service and the keys off lab");
        assert_eq!(on(&["keys"]), "Taking the keys off lab");
        assert_eq!(on(&["telepy"]), "Deleting lab");
        assert!(on(&["watch"]).contains("Ctrl+C"));
    }
}
