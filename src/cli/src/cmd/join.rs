//! `telepy join` / `telepy rejoin`：發一張一行指令的加入票（新裝置，或把一條通道在它的裝置上重新裝好），把要在裝置上
//! 跑的那一行印出來（`--print`），必要時等它跑完；`join status` / `wait` / `cancel` 照票的 id 看進度、等、取消。不加
//! `--print` 的 `join` 與 `rejoin --here` 直接在這台電腦上跑（`join_here`），`rejoin --now` 請 Telepy 在裝置上跑。現在的伺服器把票寫進資料庫；比較舊的只放記憶體，重開機就不認得了，
//! 所以到期前的 404 不算失敗。
//! `telepy join` / `telepy rejoin`: mint a one-command join ticket (a new device, or a tunnel set up again on its
//! device), print the line to run on the device (`--print`) and optionally wait for it; `join status` / `wait` / `cancel`
//! follow a ticket by its id. `join` without `--print` and `rejoin --here` run it on this computer (`join_here`),
//! `rejoin --now` has Telepy run it on the device.
//! Current servers keep tickets in their database; older ones kept them in memory, which a restart forgets, so a 404
//! before the expiry is not proof of failure.

use super::*;

/// 等的時候多久問一次（跟網頁的加入面板一樣）。/ How often a wait asks (as the web's join panel does).
const POLL: Duration = Duration::from_secs(2);
/// 驗證之後最多等 Telepy 從裝置收回紀錄多久（總時間，不是次數）。/ How long, all together, to wait after the check for
/// Telepy to collect the device's log.
const SETTLE_WAIT: Duration = Duration::from_secs(120);
/// 一次查詢最多等多久。/ How long one look may take.
pub(crate) const LOOK_TIMEOUT: Duration = Duration::from_secs(20);

/// `--via` → API 的 `transport`（`web` = `websocket`）。/ `--via` → the API's `transport` (`web` = `websocket`).
pub(crate) fn api_transport(via: &str) -> &'static str {
    match via {
        "web" | "websocket" => "websocket",
        "ssh" => "ssh",
        _ => "auto",
    }
}

/// Telepy 在裝置上代跑的那一份（`run`）結束了沒有成功：失敗，或看不出結果。純函式。/ Whether the run Telepy does on
/// the device (`run`) is over without success: failed, or its outcome unknown. Pure.
pub(crate) fn run_over(t: &Value) -> bool {
    // 「啟動有沒有成功看不出來」不算結束：Telepy 還在跟，可能晚點看到它開始。/ "Whether the launch worked can't be
    // told" is not the end: Telepy goes on following and may still see it start.
    match t.at("run").at("state").as_str() {
        Some("failed") => true,
        Some("unknown") => t.at("run").at("code").as_str() != Some("launch_unknown"),
        _ => false,
    }
}

/// 代跑的票還沒驗證時，那一步怎麼說（沒有代跑 = None）。純函式。/ What a run ticket's step says before it is
/// verified (None when Telepy isn't running it). Pure.
pub(crate) fn run_step(t: &Value) -> Option<(ui::Mark, String)> {
    let run = t.at("run");
    let state = run.at("state").as_str()?;
    if s(t, "phase") == "verified" {
        return None;
    }
    let code = run.at("code").as_str();
    Some(match (state, s(t, "phase")) {
        ("failed", _) => (ui::Mark::Bad, code.map_or_else(|| ts!("The join failed on the device.").to_string(), |c| tr!("The join failed on the device ({c}).", c = c))),
        ("unknown", _) => (ui::Mark::Bad, code.map_or_else(|| ts!("Telepy can't tell how the join on the device went.").to_string(), |c| tr!("Telepy can't tell how the join on the device went ({c}).", c = c))),
        (_, "waiting") => (
            ui::Mark::Off,
            match (run.at("account").as_str(), run.at("level").as_str()) {
                (Some(a), Some(l)) => tr!("Running the join on the device as {a} ({l} service).", a = a, l = l),
                (Some(a), None) => tr!("Running the join on the device as {a}.", a = a),
                _ => ts!("Running the join on the device.").to_string(),
            },
        ),
        _ => return None,
    })
}

/// 代跑被拒（409 等）時說的話，附回頭路：在裝置上自己跑的那一行。純函式。/ What a refused run says (409 and such), with
/// the way back: the line to run on the device yourself. Pure.
pub(crate) fn now_refusal(body: &Value, tunnel: &str) -> String {
    // 伺服器的話是英文、不翻（它自己的字）；前面加的那句才是這次的語言。/ The server's words are its own, in English;
    // the sentence put in front is in this run's language.
    let said = body.at("error").as_str().or_else(|| body.at("detail").as_str()).unwrap_or(ts!("Telepy can't run the rejoin on this device."));
    let why = match s(body, "code") {
        "device_offline" => Some(ts!("The device is offline, so Telepy can't reach it through its tunnel.")),
        "platform" => Some(ts!("Telepy runs the rejoin itself on Linux, OpenWrt and Windows devices only.")),
        "windows_sign_in" => Some(ts!("The tunnel starts when its account signs in to Windows, and Telepy can't start one inside that session.")),
        "needs_admin" => Some(ts!("The tunnel starts with the computer, and Telepy's login there isn't an administrator's.")),
        "needs_root" => Some(ts!("The tunnel runs as a system service, and Telepy can't log in to the device as root.")),
        "unknown_owner" => Some(ts!("Telepy can't log in as the account that runs the tunnel's service.")),
        "unknown_level" => Some(ts!("Telepy can't tell which service runs the tunnel on the device.")),
        "busy" => Some(ts!("Something else is changing this tunnel's service on the device right now; try again in a minute.")),
        "no_public_url" => Some(ts!("Telepy has no public address set, so it can't point the device back at itself.")),
        _ => None,
    };
    let text = why.map_or_else(|| said.to_string(), |why| format!("{why}\n{said}"));
    format!("{text}\n{}", tr!("Run it on the device yourself instead: telepy rejoin {tunnel} --print"))
}

/// 代跑收尾了沒有（成功、失敗或看不出結果）；沒有代跑也算。純函式。/ Whether a run settled (finished, failed or
/// unknown); a ticket without a run counts as settled. Pure.
pub(crate) fn run_settled(t: &Value) -> bool {
    !matches!(t.at("run").at("state").as_str(), Some("starting" | "running")) && t.at("run").at("code").as_str() != Some("launch_unknown")
}

/// 代跑的最後結果決定結束碼：驗證過就成功，就算前面等的時候查詢失敗過。純函式。/ A run's final state decides the
/// exit: verified is success even when a look failed earlier while waiting. Pure.
pub(crate) fn now_succeeded(last: Option<&Value>, waited: bool) -> bool {
    match last {
        Some(t) => s(t, "phase") == "verified" && !matches!(t.at("run").at("state").as_str(), Some("failed")),
        None => waited,
    }
}

/// `--now` 會重啟一條通道，所以名稱與 id 不能有兩種讀法：一條通道叫 `42`、另一條的 id 是 42 時拒絕。純函式。
/// `--now` restarts a tunnel, so its name can't read two ways: refused when one tunnel is called `42` and another's id
/// is 42. Pure.
pub(crate) fn ambiguous_number(tunnels: &[Value], raw: &str) -> Option<String> {
    reads_two_ways(tunnels, raw).map(|(by_name, by_id)| tr!("'{raw}' is the name of tunnel #{} and the id of '{}': name the tunnel the other way to be sure which one restarts.", by_name.at("id"), name_of(by_id)))
}

/// `telepy rejoin <text>` 照打會收的字：帶 `@` 的不收（哪種做法都是）；會重啟通道的做法（`restarts`：`--now`、`--here`）
/// 還不收有兩種讀法的。選完印出來的那一行只寫這種字（`choose::Said::Taken`）。純函式。
/// Text that `telepy rejoin <text>` takes when typed: none with an `@` (whatever the way), and for the ways that
/// restart the tunnel (`restarts`: `--now`, `--here`) none that reads two ways. The line printed after a pick writes
/// only such text (`choose::Said::Taken`). Pure.
pub(crate) fn rejoin_takes(tunnels: &[Value], text: &str, restarts: bool) -> bool {
    !text.contains('@') && !(restarts && ambiguous_number(tunnels, text).is_some())
}

/// 代跑的開頭警告（stderr）。純函式。/ The warning before a run (standard error). Pure.
pub(crate) fn now_warning(tunnel: &str) -> String {
    tr!("Rejoining {tunnel} on its device now. Its tunnel restarts; if the new service can't connect, the device stays offline until someone runs the command on it. This runs once and is never retried.")
}

/// 檢查使用者給的票 id：伺服器發的是英數字（現在 12 個）。其他字元一律拒絕——id 會接在網址路徑後面，`../` 會讓
/// `DELETE` 打到別的路由；`tpj_` 開頭的是指令裡的一次性 token，不是 id，拒絕時也不把它印出來。純函式。
/// Check a ticket id the person typed: the server hands out letters and digits (12 today). Anything else is refused —
/// the id goes into the URL path, where `../` would send the `DELETE` to another route; `tpj_…` is the command's
/// one-time token, not its id, and is never echoed back. Pure.
pub(crate) fn ticket_id(raw: &str) -> Result<&str> {
    let id = raw.trim();
    if id.starts_with("tpj_") {
        bail!(ts!("That is the join command's one-time token, not its id: use the id telepy join printed (or the one on the web page). Keep the token to yourself; cancel the command if it was shared."));
    }
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!(ts!("A join command's id is letters and digits only, as telepy join printed it."));
    }
    Ok(id)
}

/// 印哪一條指令。/ Which of the answer's commands is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavour {
    Sudo,
    NoSudo,
    Windows,
    OpenWrt,
    Docker,
    Compose,
}

impl Flavour {
    /// 回答裡的欄位。/ The field of the answer.
    pub(crate) fn field(self) -> &'static str {
        match self {
            Flavour::Sudo => "command",
            Flavour::NoSudo => "command_no_sudo",
            Flavour::Windows => "command_windows",
            Flavour::OpenWrt => "command_openwrt",
            Flavour::Docker => "command_docker",
            Flavour::Compose => "command_compose",
        }
    }
    /// 直接指定的那一種（`--windows` / `--openwrt` / `--docker` / `--compose` / `--no-sudo`）。/ The one asked for by a flag.
    fn asked(out: &JoinOutput) -> Option<Self> {
        [(out.windows, Flavour::Windows), (out.openwrt, Flavour::OpenWrt), (out.docker, Flavour::Docker), (out.compose, Flavour::Compose), (out.no_sudo, Flavour::NoSudo)].into_iter().find(|(on, _)| *on).map(|(_, f)| f)
    }
}

/// 重新加入的回答說這台裝置是哪一種：`service`（伺服器的 `rejoin_service`）。只有 2.44.0 的伺服器把路由器另外放在
/// `openwrt` 欄位、`service` 留空；CLI 會比伺服器先更新，所以那一版的答案也要讀得出來。純函式。
/// What a rejoin's answer says the device is: `service` (the server's `rejoin_service`). Only a 2.44.0 server said a
/// router in a field of its own, `openwrt`, with `service` empty; the CLI is updated before servers are, so that
/// version's answer has to read too. Pure.
fn kind_of(t: &Value) -> Option<&str> {
    t.at("service").as_str().or_else(|| (t.at("openwrt").as_bool() == Some(true)).then_some("openwrt"))
}

/// 照旗標與（重新加入時）通道的服務層級選指令，附一句給 stderr 的說明（`rejoin` 只在不知道層級時改那句話）。純函式。
/// `level` = 上次盤點看到的服務層級：`system` 要 sudo、`user` 不要、None = 不知道（新加入一律如此）。
/// Pick the command from the flags and (for a rejoin) the level of the tunnel's service, with a sentence for stderr.
/// `rejoin` only changes what is said when the level is unknown.
/// `level` = what the last survey found: `system` needs sudo, `user` does not, None = unknown (always so for a new
/// join). Pure.
/// `service` = 重新加入的回答說這台裝置是哪一種（[`kind_of`]：`docker` / `compose` / `windows` / `openwrt`）：沒指定別的
/// 就給那一種。/ `service` = what a rejoin's answer says the device is ([`kind_of`]): that kind's command unless a flag
/// says otherwise.
pub(crate) fn choose(asked: Option<Flavour>, level: Option<&str>, service: Option<&str>, rejoin: bool) -> (Flavour, &'static str) {
    if let (Some(f @ (Flavour::Docker | Flavour::Compose)), Some("system")) = (asked, level) {
        return (f, ts!("Its tunnel runs as a system service, which only root can replace, so the command uses sudo; from then on Docker keeps the tunnel running."));
    }
    match (asked, service) {
        (Some(Flavour::OpenWrt), _) | (None, Some("openwrt")) => return (Flavour::OpenWrt, ts!("Run it on the router as root (ssh in, or its web console): wget fetches the script, and the tunnel runs as a procd service that starts at boot.")),
        (Some(Flavour::Windows), _) | (None, Some("windows")) => return (Flavour::Windows, ts!("Paste it into PowerShell or cmd on the Windows PC: as administrator the tunnel starts at boot, otherwise when that account signs in.")),
        (Some(Flavour::Docker), _) | (None, Some("docker")) => return (Flavour::Docker, ts!("The tunnel runs in a Docker container that Docker keeps running. Run it as an account that may log in; it asks for sudo only when Docker needs it.")),
        (Some(Flavour::Compose), _) | (None, Some("compose")) => return (Flavour::Compose, ts!("The tunnel runs in a container from a compose file the command writes next to the tunnel's settings (~/.ssh). It asks for sudo only when Docker needs it.")),
        _ => {}
    }
    match (asked == Some(Flavour::NoSudo), level) {
        (true, Some("system")) => (Flavour::NoSudo, ts!("Without sudo, as asked; but this tunnel runs as a system service, so the script stops without changing anything unless it runs as root.")),
        (true, _) => (Flavour::NoSudo, ts!("Without sudo the tunnel runs as a user service of the account that runs it, which may stop when that account signs out.")),
        (false, Some("user")) => (Flavour::NoSudo, ts!("Its tunnel runs as a user service, so the command has no sudo: run it as the account that holds the tunnel's key.")),
        (false, Some("system")) => (Flavour::Sudo, ts!("Its tunnel runs as a system service, so the command uses sudo.")),
        (false, _) if rejoin => (Flavour::Sudo, ts!("Telepy hasn't seen how its tunnel runs yet: this is the command for a system service; --no-sudo prints the one for a user service.")),
        (false, _) => (Flavour::Sudo, ts!("With sudo the tunnel runs as a system service that survives reboots, and Telepy logs in as the account that ran sudo; --no-sudo prints the command for a user service.")),
    }
}

/// `--json` 的內容：只有這幾欄（`command` = 選好的那一條；它帶著一次性的 token），不是整個回答。純函式。
/// What `--json` prints: these fields only (`command` = the chosen one, holding the one-time token), never the whole
/// answer. Pure.
pub(crate) fn json_answer(t: &Value, flavour: Flavour) -> Value {
    let tunnel = t.at("tunnel_name").as_str().or_else(|| t.at("name").as_str());
    json!({
        "id": t.at("id"),
        "expires_at": t.at("expires_at"),
        "level": t.at("level"),
        "transport": t.at("transport"),
        "tunnel": tunnel,
        "command": t.at(flavour.field()),
    })
}

/// 票是哪一條通道的重新加入（通道的 id）。/ The tunnel a ticket rejoins, by id.
fn rejoin_of(t: &Value) -> Option<i64> {
    t.at("rejoin").as_i64()
}

/// 這張票到了哪一步，一句話（給人看）。純函式。/ Where a ticket is, in one sentence. Pure.
pub(crate) fn step(t: &Value) -> (ui::Mark, String) {
    let name = t.at("tunnel_name").as_str().filter(|n| !n.is_empty());
    let detail = t.at("detail").as_str().filter(|d| !d.is_empty());
    if let Some(text) = run_step(t) {
        return text;
    }
    match s(t, "phase") {
        "waiting" => (ui::Mark::Off, detail.map(str::to_string).unwrap_or_else(|| ts!("Waiting for the device to run the command.").to_string())),
        "registered" => (
            ui::Mark::Off,
            match name {
                Some(n) => tr!("The device registered as '{n}'; waiting for its tunnel to connect.", n = n),
                None => ts!("The device registered; waiting for its tunnel to connect.").to_string(),
            },
        ),
        "connected" => (
            ui::Mark::Off,
            match name {
                Some(n) => tr!("'{n}' is connected; Telepy is logging in once to check.", n = n),
                None => ts!("The tunnel is connected; Telepy is logging in once to check.").to_string(),
            },
        ),
        "verified" => {
            let said = match (name, rejoin_of(t).is_some(), t.at("username").as_str()) {
                (Some(n), true, Some(u)) => tr!("'{n}' rejoined: Telepy logged in as {u} through the tunnel.", n = n, u = u),
                (Some(n), true, None) => tr!("'{n}' rejoined: Telepy logged in through the tunnel.", n = n),
                (Some(n), false, Some(u)) => tr!("'{n}' joined: Telepy logged in as {u} through the tunnel.", n = n, u = u),
                (Some(n), false, None) => tr!("'{n}' joined: Telepy logged in through the tunnel.", n = n),
                (None, true, Some(u)) => tr!("The device rejoined: Telepy logged in as {u} through the tunnel.", u = u),
                (None, true, None) => ts!("The device rejoined: Telepy logged in through the tunnel.").to_string(),
                (None, false, Some(u)) => tr!("The device joined: Telepy logged in as {u} through the tunnel.", u = u),
                (None, false, None) => ts!("The device joined: Telepy logged in through the tunnel.").to_string(),
            };
            (ui::Mark::Ok, said)
        }
        "failed" => (ui::Mark::Bad, detail.unwrap_or(ts!("The join failed.")).to_string()),
        other => (ui::Mark::Off, tr!("Step: {other}.")),
    }
}

/// Telepy 不認得這張票了（404）時說的話。`last` = 最後一次看到的票（沒看到過 = None）。過了期限 = 過期；還沒到 =
/// 不知道（多半是伺服器重開過：票只放在記憶體），不說它失敗。純函式。
/// What to say when Telepy no longer knows the ticket (404). `last` = the ticket as last seen (None = never seen).
/// Past its time = expired; before it = unknown (cancelled, or an older server that kept tickets in memory restarted), never called a
/// failure. Pure.
pub(crate) fn gone_text(id: &str, last: Option<&Value>, now: i64) -> String {
    let Some(t) = last else {
        let never_seen = tr!("Telepy knows no join command '{id}': it was cancelled or has expired (or an older Telepy server restarted: those kept join commands in memory only).");
        return never_seen;
    };
    let expires = t.at("expires_at").as_str().and_then(table::parse_iso);
    match expires {
        Some(at) if at <= now => {
            let when = ui::moment(s(t, "expires_at"), now);
            match (s(t, "phase") == "waiting", rejoin_of(t).is_some()) {
                (true, true) => tr!("The join command expired ({when}) before the device used it.\n  Make a new one: telepy rejoin <tunnel> --print"),
                (true, false) => tr!("The join command expired ({when}) before the device used it.\n  Make a new one: telepy join --print"),
                (false, _) => tr!("Telepy stopped following join command '{id}' ({when}) before it was done; the last step it saw: {}.", s(t, "phase")),
            }
        }
        _ if rejoin_of(t).is_some() => tr!("Telepy no longer knows join command '{id}' (it was cancelled, or an older Telepy server restarted: those kept join commands in memory only), so whether the device rejoined can't be told from here."),
        _ => tr!("Telepy no longer knows join command '{id}' (it was cancelled, or an older Telepy server restarted: those kept join commands in memory only), so whether the device joined can't be told from here."),
    }
}

/// 通道現在的樣子（重新加入的結果查不到時，至少說這個）。純函式。
/// The tunnel as it is now (said when a rejoin's result can't be known). Pure.
pub(crate) fn tunnel_now(t: &Value, now: i64, rejoin: bool) -> String {
    let (name, health) = (name_of(t), lang::value::health(s(t, "health")));
    // 連上的時刻與最後看到的時刻只會有一個（`address_lines`）。/ Only one of "connected" and "last seen" is there (`address_lines`).
    let when = address_lines(t.at("endpoint")).into_iter().find_map(|(k, v)| match k {
        "connected" => Some((true, ui::moment(v.strip_prefix("since ").unwrap_or(&v), now))),
        "last seen" => Some((false, ui::moment(&v, now))),
        _ => None,
    });
    match (when, rejoin) {
        (Some((true, at)), true) => tr!("'{name}' is {health}, connected since {at} now; that can't confirm this rejoin's result."),
        (Some((true, at)), false) => tr!("'{name}' is {health}, connected since {at} now; that can't confirm this join's result."),
        (Some((false, at)), true) => tr!("'{name}' is {health}, last seen {at} now; that can't confirm this rejoin's result."),
        (Some((false, at)), false) => tr!("'{name}' is {health}, last seen {at} now; that can't confirm this join's result."),
        (None, true) => tr!("'{name}' is {health} now; that can't confirm this rejoin's result."),
        (None, false) => tr!("'{name}' is {health} now; that can't confirm this join's result."),
    }
}

/// 被拒的原因換成一句人話與該跑的指令（加入要 `tunnels:join`）。不是這幾種就 None（照一般的錯誤印）。純函式。
/// A refusal in plain words with the command to run (joins need `tunnels:join`). None for any other error (printed
/// the usual way). Pure.
pub(crate) fn refusal_text(status: u16, body: &Value, server: &str, token: bool) -> Option<String> {
    if status != 403 {
        return None;
    }
    match (s(body, "code"), s(body, "scope")) {
        ("token_scope", "tunnels:join") if token => Some(tr!(
            "This API token was not given tunnels:join, which join commands need.\nMake a token with tunnels:join (or tunnels:manage) on the API page and use that one, or sign in with the browser and tick tunnels:join on the approval page: telepy login {server}\n(A token in TELEPY_TOKEN, TELEPY_TOKEN_FILE or --token is used instead of any sign-in: change or unset it first.)"
        )),
        ("token_scope", "tunnels:join") => Some(tr!(
            "This sign-in may not make join commands: that needs tunnels:join, which the approval page leaves unticked.\nSign in again and tick tunnels:join: telepy login {server}\nOr use an API token with tunnels:join (or tunnels:manage): telepy login {server} --with-token -"
        )),
        // 還不認得 tunnels:join 的伺服器：加入指令要 tunnels:manage，只有 API token 拿得到。/ A server without tunnels:join yet: joins need tunnels:manage, which only API tokens carry.
        ("token_scope", "tunnels:manage") => Some(tr!("This Telepy server is older: its join commands need tunnels:manage, which only API tokens have.\nUse an API token with tunnels:manage: telepy login {server} --with-token -")),
        ("token_tunnels", _) => Some(tr!(
            "A token limited to some tunnels can't make or follow join commands (a join puts a machine on your account).\nUse a token without a tunnel limit, or sign in with the browser: telepy login {server}"
        )),
        _ => None,
    }
}

/// [`refusal_text`] 用在一個錯誤上：換成帶狀態碼的 `Explained`（結束碼照舊 4），其他原樣。
/// [`refusal_text`] applied to an error: an `Explained` keeping the status (exit code 4), anything else unchanged.
pub(crate) fn explained(e: anyhow::Error, api: &Api) -> anyhow::Error {
    let text = e.downcast_ref::<api::HttpError>().and_then(|h| refusal_text(h.status, &h.body, &api.server, api.uses_token()).map(|m| (h.status, m)));
    match text {
        Some((status, message)) => api::Explained { status, message }.into(),
        None => e,
    }
}

/// 一次查詢的結果。/ One look at a ticket.
pub(crate) enum Look {
    Ticket(Value),
    /// 404：Telepy 不認得（過期、取消，或比較舊的伺服器重開過）。/ 404: Telepy doesn't know it (expired, cancelled, or
    /// an older server restarted).
    Gone,
}

/// 等到哪裡為止。/ How a wait ended.
pub(crate) enum WaitEnd {
    Verified(Value),
    Failed(Value),
    /// 帶著最後一次看到的票。/ With the ticket as last seen.
    Gone(Option<Value>),
}

/// 等的迴圈（純，I/O 從外面給）：`look` 查一次，階段或說明變了就 `report`，驗證成功、失敗或不見了就停，其他時候
/// `pause` 之後再查。不會重發票、也不重試失敗的查詢（錯誤直接往上丟）。
/// The wait loop (pure; the I/O is passed in): `look` once, `report` when the phase or its detail changed, stop on
/// verified, failed or gone, otherwise `pause` and look again. It never mints again nor retries a failed look (the
/// error goes up).
pub(crate) fn follow(start: Option<Value>, mut look: impl FnMut() -> Result<Look>, mut pause: impl FnMut(&Value), mut report: impl FnMut(&Value)) -> Result<WaitEnd> {
    let mut last = start;
    let mut said: Option<(String, String)> = None;
    loop {
        let t = match look()? {
            Look::Gone => return Ok(WaitEnd::Gone(last)),
            Look::Ticket(t) => t,
        };
        let key = (s(&t, "phase").to_string(), format!("{}|{}", s(&t, "detail"), t.at("run").at("state").as_str().unwrap_or("")));
        match key.0.as_str() {
            "verified" => return Ok(WaitEnd::Verified(t)),
            "failed" => return Ok(WaitEnd::Failed(t)),
            _ => {}
        }
        // Telepy 代跑的：裝置上的腳本失敗了、或看不出結果了，就不再等（票可能永遠等不到裝置）。/ Run by Telepy: once
        // the script on the device failed or its outcome can't be told, stop (the ticket may never hear from the device).
        if run_over(&t) {
            return Ok(WaitEnd::Failed(t));
        }
        if said.as_ref() != Some(&key) {
            report(&t);
            said = Some(key);
        }
        pause(&t);
        last = Some(t);
    }
}

/// Ctrl+C 時說的兩句：停了、票沒取消（到什麼時候還能用），以及怎麼再看 / 取消。純函式。
/// The two sentences for Ctrl+C: stopped, the ticket was not cancelled (and until when it works), and how to follow
/// or cancel it. Pure.
pub(crate) fn stopped_text(id: &str, expires: Option<&str>, phase: Option<&str>, run: bool, now: i64) -> (String, String) {
    // Telepy 在裝置上代跑的：腳本已經在跑，取消不了，只能再看。/ Run by Telepy: the script is already running on the
    // device; it can't be cancelled, only followed.
    if run {
        return (tr!("Stopped waiting. Telepy goes on running the rejoin on the device ({id})."), tr!("Follow it again: telepy join wait {id}"));
    }
    // 裝置已經用了這行指令：取消不了，只能再看。/ The device used the command already: it can't be cancelled, only followed.
    if phase.is_some_and(|p| p != "waiting") {
        return (tr!("Stopped waiting. The device already used join command {id}; Telepy goes on checking it."), tr!("Follow it again: telepy join wait {id}"));
    }
    let stopped = match expires {
        Some(e) => tr!("Stopped waiting. Join command {id} was not cancelled; it works until {}.", ui::moment(e, now)),
        None => tr!("Stopped waiting. Join command {id} was not cancelled."),
    };
    (stopped, tr!("Follow it again: telepy join wait {id}  ·  cancel it: telepy join cancel {id}"))
}

/// Ctrl+C（或終端機關掉、被要求結束）：停下來、說票還在，結束碼 130（不取消票）。/ Ctrl+C (or a closed terminal, or a
/// request to end): stop, say the ticket is still there, exit 130 (it is not cancelled).
/// 等的時候最後看到的期限、階段，以及是不是 Telepy 代跑的（Ctrl+C 時說的話看它們）。/ What the wait last saw: the expiry,
/// the phase, and whether Telepy runs it (what Ctrl+C says depends on them).
type Seen = std::sync::Arc<std::sync::Mutex<(Option<String>, Option<String>, bool)>>;

fn stop_on_ctrl_c(id: String, seen: Seen) {
    crate::signals::watch(move |_| {
        let (expires, phase, run) = seen.locked().clone();
        let (what, todo) = stopped_text(&id, expires.as_deref(), phase.as_deref(), run, now());
        ui::over_spinner(|| {
            ui::say(ui::Mark::Off, &what);
            ui::hint(&todo);
        });
        std::process::exit(130);
    });
}

/// 查一次票。/ Look at a ticket once.
pub(crate) fn look_up(api: &Api, id: &str) -> Result<Look> {
    match api.json_timeout(Method::GET, &format!("/api/reverse/join/{id}"), None, Some(LOOK_TIMEOUT)) {
        Ok(t) => Ok(Look::Ticket(t)),
        Err(e) if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 404) => Ok(Look::Gone),
        Err(e) => Err(explained(e, api)),
    }
}

/// 加入的那台裝置，從跑這個指令的電腦看。/ The device that joined, as seen from the computer running this command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JoinedOn {
    /// 別台，或不知道是哪一台（貼上去跑的指令、`--now`、`join wait`）。/ Another one, or one that can't be told (a
    /// pasted command, `--now`, `join wait`).
    Elsewhere,
    /// 就是這台電腦（`telepy join`、`rejoin --here`）。/ This very computer (`telepy join`, `rejoin --here`).
    ThisComputer,
}

/// 加入成功後的下一步。就是這台電腦的時候不說「試試看 telepy ssh」：那是從裝置連回它自己，還得先替它加一把本來用不到的
/// 個人金鑰（2026-12-24 有人照著做了）。純函式。
/// The next step once a device is in. For this very computer it is not "try telepy ssh": that connects the device to
/// itself, and first needs a personal key it has no other use for (someone followed it on 2026-12-24). Pure.
pub(crate) fn next_step(name: &str, on: JoinedOn) -> String {
    match on {
        JoinedOn::Elsewhere => tr!("Try it: telepy ssh {name}"),
        JoinedOn::ThisComputer => tr!("From another computer: telepy ssh {name}"),
    }
}

/// 等到裝置加入（或失敗、過期、不見）。`start` = 剛發出的票（有的話）。
/// Wait until the device is in (or it failed, expired or is gone). `start` = the ticket just minted, if any.
pub(crate) fn wait_for(api: &Api, id: &str, start: Option<Value>, on: JoinedOn) -> Result<i32> {
    // 最後看到的期限與階段（Ctrl+C 時說的話看它們）。/ The expiry and phase last seen (what Ctrl+C says depends on them).
    let field = |t: Option<&Value>, k: &str| t.and_then(|t| t.at(k).as_str().map(str::to_string));
    let is_run = |t: Option<&Value>| t.is_some_and(|t| !t.at("run").is_null());
    let seen = std::sync::Arc::new(std::sync::Mutex::new((field(start.as_ref(), "expires_at"), field(start.as_ref(), "phase"), is_run(start.as_ref()))));
    stop_on_ctrl_c(id.to_string(), seen.clone());
    let end = ui::wait(ts!("Waiting for the device"), || {
        follow(
            start,
            || look_up(api, id),
            |t| {
                let mut now_seen = seen.locked();
                if let Some(e) = t.at("expires_at").as_str() {
                    now_seen.0 = Some(e.to_string());
                }
                now_seen.1 = t.at("phase").as_str().map(str::to_string);
                now_seen.2 = !t.at("run").is_null();
                drop(now_seen);
                std::thread::sleep(POLL);
            },
            |t| {
                let (mark, text) = step(t);
                ui::over_spinner(|| ui::say(mark, &text));
            },
        )
    })
    .map_err(|e| e.context(tr!("telepy join wait {id} picks it up again")))?;
    match end {
        WaitEnd::Verified(t) => {
            let (mark, text) = step(&t);
            ui::say(mark, &text);
            if let Some(name) = t.at("tunnel_name").as_str().filter(|n| !n.is_empty()) {
                ui::hint(&next_step(name, on));
            }
            Ok(0)
        }
        WaitEnd::Failed(t) => Err(anyhow!("{}", step(&t).1)),
        WaitEnd::Gone(last) => {
            let mut text = gone_text(id, last.as_ref(), now());
            // 查不到結果時，至少說那條通道現在怎樣。/ When the result can't be known, at least say how the tunnel is now.
            let tunnel = last.as_ref().and_then(|t| rejoin_of(t).map(|id| (id, true)).or_else(|| t.at("tunnel_id").as_i64().map(|id| (id, false))));
            if let Some((tid, rejoin)) = tunnel {
                if let Ok(d) = dashboard(api) {
                    if let Some(t) = d.tunnels.iter().find(|t| t.at("id").as_i64() == Some(tid)) {
                        text.push('\n');
                        text.push_str(&tunnel_now(t, now(), rejoin));
                    }
                }
            }
            Err(anyhow!(text))
        }
    }
}

/// 只對印出來的指令有意義的旗標（在這台電腦上加入時沒有）。純函式。/ The flags that only mean something for a printed
/// command, not for a join on this computer. Pure.
pub(crate) fn print_only(out: &JoinOutput) -> Option<&'static str> {
    [(out.windows, "--windows"), (out.openwrt, "--openwrt"), (out.docker, "--docker"), (out.compose, "--compose"), (out.wait, "--wait"), (out.json, "--json")].into_iter().find(|(on, _)| *on).map(|(_, f)| f)
}

/// 印出發好的票：指令單獨一行在 stdout（或 `--json`），其餘在 stderr；`--wait` 就接著等。
/// Hand out a minted ticket: the command alone on stdout (or `--json`), the rest on stderr; `--wait` then waits.
fn hand_out(api: &Api, t: &Value, out: &JoinOutput) -> Result<i32> {
    let id = s(t, "id").to_string();
    let (flavour, note) = choose(Flavour::asked(out), t.at("level").as_str(), kind_of(t), rejoin_of(t).is_some());
    let command = s(t, flavour.field());
    if id.is_empty() || command.is_empty() {
        // 票已經開了，但用不上：收回，免得佔著名額到過期。/ A ticket nobody can use: give it back rather than let it count
        // against the limit until it expires.
        let gone = ticket_id(&id).is_ok_and(|id| api.json(Method::DELETE, &format!("/api/reverse/join/{id}"), None).is_ok());
        let field = flavour.field();
        if gone || id.is_empty() {
            bail!(tr!("Telepy's answer has no {field} for the device; update the server or telepy (`telepy update`)."));
        }
        bail!(tr!("Telepy's answer has no {field} for the device; update the server or telepy (`telepy update`). Its unused command {id} is still open: telepy join cancel {id}"));
    }
    let name = t.at("tunnel_name").as_str();
    let rejoin = rejoin_of(t).is_some();
    if out.json {
        print_json(&json_answer(t, flavour))?;
        let said = match name {
            Some(name) if rejoin => tr!("Rejoin command {id} for '{name}': run its command (.command in the JSON) on its device."),
            _ if rejoin => tr!("Rejoin command {id}: run its command (.command in the JSON) on its device."),
            _ => tr!("Join command {id}: run its command (.command in the JSON) on the device."),
        };
        ui::say(ui::Mark::Ok, &said);
    } else {
        let said = match name {
            Some(name) if rejoin => tr!("Rejoin command {id} for '{name}': run the line below on its device."),
            _ if rejoin => tr!("Rejoin command {id}: run the line below on its device."),
            _ => tr!("Join command {id}: run the line below on the device."),
        };
        ui::say(ui::Mark::Ok, &said);
        // 要照抄的那一行：單獨一行、不折、不上色。/ The line to copy: alone, never wrapped or coloured.
        outln!("{command}");
    }
    ui::hint(note);
    if let Some(e) = t.at("expires_at").as_str() {
        ui::hint(&tr!("It works once and expires {}.", ui::moment(e, now())));
    }
    if out.wait {
        return wait_for(api, &id, Some(t.clone()), JoinedOn::Elsewhere);
    }
    ui::hint(&tr!("Follow it: telepy join wait {id}  ·  cancel it: telepy join cancel {id}"));
    Ok(0)
}

/// 一張票的欄位（`join status` 印的）。純函式。/ A ticket's fields as `join status` prints them. Pure.
pub(crate) fn status_rows(t: &Value, now: i64) -> Vec<(&'static str, String)> {
    let mut rows = vec![("id", s(t, "id").to_string()), ("step", s(t, "phase").to_string())];
    rows.push(("kind", if rejoin_of(t).is_some() { ts!("rejoin of a tunnel").to_string() } else { ts!("a new device").to_string() }));
    if let Some(n) = t.at("tunnel_name").as_str().or_else(|| t.at("name").as_str()).filter(|n| !n.is_empty()) {
        rows.push(("tunnel", n.to_string()));
    }
    let device: Vec<&str> = ["hostname", "os"].iter().filter_map(|k| t.at(*k).as_str()).filter(|v| !v.is_empty()).collect();
    if !device.is_empty() {
        rows.push(("device", device.join(", ")));
    }
    if let Some(u) = t.at("username").as_str() {
        rows.push(("account", u.to_string()));
    }
    let way = match s(t, "transport") {
        "ssh" => ts!("the SSH port only"),
        "websocket" => ts!("the web port only"),
        _ => ts!("auto (the SSH port, the web port when that is blocked)"),
    };
    rows.push(("way in", way.to_string()));
    if let Some(e) = t.at("expires_at").as_str() {
        rows.push(("expires", ui::moment(e, now)));
    }
    if let Some(d) = t.at("detail").as_str().filter(|d| !d.is_empty()) {
        rows.push(("detail", d.to_string()));
    }
    rows
}

fn join_status(api: &Api, id: &str, as_json: bool) -> Result<i32> {
    let t = match ui::wait(ts!("Reading the join command"), || look_up(api, id))? {
        Look::Ticket(t) => t,
        Look::Gone => bail!("{}", gone_text(id, None, now())),
    };
    if as_json {
        print_json(&t)?;
        return Ok(0);
    }
    let rows = status_rows(&t, now());
    if ui::human() {
        let mut g = ui::Group::new(ts!("Join command"));
        for (k, v) in rows {
            let style = match (k, v.as_str()) {
                ("step", "verified") => Some(color::GOOD),
                ("step", "failed") => Some(color::BAD),
                ("id", _) => Some(color::BOLD),
                _ => None,
            };
            let v = if k == "step" { lang::value::join_phase(&v).to_string() } else { v };
            let row = g.row(status_label(k), v);
            if let Some(st) = style {
                row.styled(st);
            }
        }
        ui::print(&[g]);
    } else {
        for (k, v) in rows {
            outln!("{k:<10} {v}");
        }
    }
    Ok(0)
}

/// `join status` 的標籤，給人看的那一份（給腳本的照舊是英文的鍵）。/ A `join status` label as people read it (scripts keep the English key).
fn status_label(key: &'static str) -> &'static str {
    match key {
        "id" => ts!("id"),
        "step" => ts!("step"),
        "kind" => ts!("kind"),
        "tunnel" => ts!("tunnel"),
        "device" => ts!("device"),
        "account" => ts!("account"),
        "way in" => ts!("way in"),
        "expires" => ts!("expires"),
        "detail" => ts!("detail"),
        other => other,
    }
}

fn join_cancel(api: &Api, id: &str) -> Result<i32> {
    match api.json(Method::DELETE, &format!("/api/reverse/join/{id}"), None) {
        Ok(_) => {
            ui::say(ui::Mark::Ok, &tr!("Cancelled join command {id}: its command no longer works."));
            Ok(0)
        }
        Err(e) if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 404) => {
            bail!(tr!("Nothing to cancel: Telepy knows no unused join command '{id}' (it was used, cancelled or has expired)."))
        }
        Err(e) => Err(explained(e, api)),
    }
}

/// `telepy join …`。
pub(crate) fn join_cmd(a: JoinArgs, open: impl Fn() -> Result<Api>) -> Result<i32> {
    match a.action {
        Some(JoinAction::Status { id, json }) => join_status(&open()?, ticket_id(&id)?, json),
        Some(JoinAction::Wait { id }) => wait_for(&open()?, ticket_id(&id)?, None, JoinedOn::Elsewhere),
        Some(JoinAction::Cancel { id }) => join_cancel(&open()?, ticket_id(&id)?),
        None if a.here() => {
            if let Some(flag) = print_only(&a.out) {
                print_error(&anyhow!(tr!("{flag} goes with --print: telepy join --print {flag} prints the command to run on the device. Without --print, telepy join adds this computer.")));
                return Ok(2);
            }
            let name = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
            join_here::run_here(&join_here::signed_in(open())?, name, &a.via, join_here::Asked { no_sudo: a.out.no_sudo, yes: a.yes, careful: false }, None)
        }
        None => {
            let api = open()?;
            let mut body = json!({ "transport": api_transport(&a.via) });
            if let Some(name) = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                body.put("name", json!(name));
            }
            let t = ui::wait(ts!("Making the join command"), || api.json(Method::POST, "/api/reverse/join", Some(&body))).map_err(|e| explained(e, &api))?;
            hand_out(&api, &t, &a.out)
        }
    }
}

/// 已經打了的旗標裡，跟這種做法不能並用的那一個（clap 的 `conflicts_with` 是同一份名單）。/ Among the flags typed, the
/// one this way can't go with (the same lists as clap's `conflicts_with`).
fn not_with(a: &RejoinArgs, way: &str) -> Option<&'static str> {
    let o = &a.out;
    let platform = [(o.windows, "--windows"), (o.openwrt, "--openwrt"), (o.docker, "--docker"), (o.compose, "--compose")];
    let typed = |flags: &[(bool, &'static str)]| flags.iter().find(|(set, _)| *set).map(|(_, flag)| *flag);
    match way {
        "--now" => typed(&[(o.no_sudo, "--no-sudo")]).or_else(|| typed(&platform)),
        "--here" => typed(&platform).or_else(|| typed(&[(o.wait, "--wait")])),
        _ => None,
    }
}

/// `telepy rejoin <tunnel>`。在終端機上，沒寫通道就從清單選，沒說怎麼做（`--print` / `--now` / `--here`）就再選一次；
/// 兩樣都選完才印一次完整的指令。
/// `telepy rejoin <tunnel>`. On a terminal, a tunnel left out is picked from the list, and a way left out (`--print` /
/// `--now` / `--here`) is picked after it; the full command is printed once, when both are settled.
pub(crate) fn rejoin_cmd(mut a: RejoinArgs, open: impl Fn() -> Result<Api>) -> Result<i32> {
    let no_way = !a.out.print && !a.now && !a.here;
    if no_way && !pick::may_ask(a.out.json) {
        print_error(&anyhow!(ts!("add --now to have Telepy run it on the device through the tunnel, --here when this computer is the device, or --print for the command to run there yourself.")));
        return Ok(2);
    }
    // 打的字原樣拿去讀（前後的空白也是）：跟一直以來的一樣。/ What was typed is read as it is (surrounding blanks too), as it always was.
    let typed = a.tunnel.clone();
    if let Some(with_account) = typed.as_deref().filter(|t| t.contains('@')) {
        print_error(&anyhow!(tr!("telepy rejoin takes a tunnel, not an account: the device decides which account runs the tunnel. Use telepy rejoin {} --print", with_account.split('@').find(|p| !p.is_empty()).unwrap_or("<tunnel>"))));
        return Ok(2);
    }
    let api = open()?;
    // 名稱要用清單（`tunnels:read`）換成 id；只有 `tunnels:join` 的登入看不到清單，那就讓它直接給通道的數字 id。
    // A name is turned into an id through the list (`tunnels:read`); a sign-in with `tunnels:join` alone can't read the
    // list, so it may give the tunnel's numeric id instead.
    let d = match dashboard(&api) {
        Ok(d) => Some(d),
        Err(e) if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 403 && s(&h.body, "code") == "token_scope") => None,
        Err(e) => return Err(e),
    };
    let tunnels: &[Value] = d.as_ref().map_or(&[], |d| d.tunnels.as_slice());
    // 一樣是被拒（結束碼 4），只是多說怎麼繞過。/ Still a refusal (exit 4), with the way around it.
    let no_list = || api::Explained { status: 403, message: ts!("This sign-in can't read your tunnel list (it has no tunnels:read), so name the tunnel by its number: telepy rejoin <id> --print (the number is in the tunnel page's address).").to_string() };
    let (id, device, way) = loop {
        // 哪一條：打的照舊讀；沒打就選（只有擁有者能重設）。/ Which tunnel: one that was typed is read as ever; none typed, it is picked (only its owner can set it up again).
        let (id, device) = match (typed.as_deref(), d.as_ref()) {
            (Some(raw), Some(d)) => {
                // 打的名稱也是另一條通道的 id 的話，會重啟通道的做法不收：在讀名稱之前就看，跟一直以來的順序一樣。
                // A typed name that is also another tunnel's id is refused for the ways that restart a tunnel: looked at
                // before the name is read, in the order it always was.
                if a.now || a.here {
                    if let Some(why) = ambiguous_number(&d.tunnels, raw) {
                        print_error(&anyhow!("{why}"));
                        return Ok(2);
                    }
                }
                let device = Device::typed(&d.tunnels, raw)?;
                let id = device.tunnel.at("id").as_i64().ok_or_else(|| anyhow!(tr!("Telepy's answer has no id for '{raw}'; try again.")))?;
                (id, Some(device))
            }
            (Some(raw), None) => (raw.parse::<i64>().map_err(|_| no_list())?, None),
            (None, Some(d)) => {
                let none = ts!("None of your tunnels is yours to set up again: only a tunnel's owner can rejoin it.");
                let device = choose::tunnel_itself(d, &d.tunnels, ts!("Choose a tunnel to set up again on its device"), ts!("choose"), none, |t| (t.at("is_owner").as_bool() != Some(true)).then(|| ts!("only its owner can rejoin it").to_string()))?;
                let id = device.tunnel.at("id").as_i64().ok_or_else(|| anyhow!(tr!("Telepy's answer has no id for '{}'; try again.", name_of(&device.tunnel))))?;
                (id, Some(device))
            }
            (None, None) => return Err(no_list().into()),
        };
        if !no_way {
            break (id, device, None);
        }
        // 怎麼做：三種選一種。通道離線、或已經打了不能並用的旗標的，是暗的。Esc 回到上一張（有的話）。
        // The way: one of three. Those the tunnel being offline, or a flag already typed, rules out are dimmed. Esc
        // leads back to the menu before, when there was one.
        let name = device.as_ref().map_or_else(|| format!("#{id}"), |device| name_of(&device.tunnel).to_string());
        let with = |way: &str| not_with(&a, way).map(|flag| tr!("not with {flag}"));
        let offline = device.as_ref().is_some_and(|device| !choose::online(&device.tunnel));
        let now = if offline { Some(ts!("the device is offline").to_string()) } else { with("--now") };
        match choose::way_to_rejoin(&name, [None, now, with("--here")], typed.is_none()) {
            Ok(way) => break (id, device, Some(way)),
            Err(e) if e.is::<pick::Back>() && typed.is_none() => continue,
            Err(e) => return Err(e),
        }
    };
    match way {
        Some("--now") => a.now = true,
        Some("--here") => a.here = true,
        Some(_) => a.out.print = true,
        None => {}
    }
    // 做法是選的（上面那次檢查時還不知道）：同一個檢查。/ The way was picked (not known yet at the check above): the same check.
    if let Some(why) = typed.as_deref().filter(|_| a.now || a.here).and_then(|raw| ambiguous_number(tunnels, raw)) {
        print_error(&anyhow!("{why}"));
        return Ok(2);
    }
    // 選的通道寫成字（印出來的那一行、之後的訊息）：只寫這個指令照打會收的（`rejoin_takes`），過不了的名稱寫成 id。
    // A picked tunnel written as text (the printed line, the messages after it): only text this command takes when
    // typed (`rejoin_takes`), and a name that is not is written as the id.
    let restarts = a.now || a.here;
    let takes = |text: &str| rejoin_takes(tunnels, text, restarts);
    // 選過東西：印一次照打就能跑的那一行。/ Something was picked: the line that runs when typed, once.
    if typed.is_none() || way.is_some() {
        let mut words: Vec<choose::Said> = Vec::new();
        match (device.as_ref(), typed.as_deref()) {
            (Some(device), None) => words.push(choose::Said::Taken(device, &takes)),
            (Some(device), typed) => words.push(choose::Said::Device(device, typed)),
            (None, Some(raw)) => words.push(choose::Said::Word(raw.to_string())),
            (None, None) => {}
        }
        words.extend(way.map(|way| choose::Said::Word(way.to_string())));
        choose::say_line(tunnels, &["rejoin"], typed.as_deref(), &words);
        // 選單只問了三種做法：其餘的選項（平台、要不要等）說一聲在哪裡。/ The menu asked for one of three ways only: where the other options (the platform, whether to wait) are is said.
        if way.is_some() {
            ui::hint(ts!("More options (--no-sudo, --windows, --wait …): telepy rejoin --help"));
        }
    }
    // 之後的訊息裡怎麼寫這一條。/ How later messages write this tunnel.
    let said = match (typed.as_deref(), device.as_ref()) {
        // 打的字：訊息裡的指令是照著打進 shell 的，要引號才打得進去的（舊名稱裡的空白）就加上引號。/ What was typed: a
        // command in a message is typed into a shell as shown, so text that needs quotes there (a blank in an older
        // name) gets them.
        (Some(raw), _) => choose::shell_word(raw),
        (None, Some(device)) => choose::written_taken(tunnels, device, &takes),
        (None, None) => id.to_string(),
    };
    // 訊息裡叫它什麼：選的那一條叫名稱，一字不改（指令裡寫成 id 的時候也是）；打的跟以前一樣，是打的字去掉前後空白。
    // What messages call it: a picked one by its name, to the letter (also where a command writes it as the id); a
    // typed one as before, what was typed without its surrounding blanks.
    let called = match (typed.as_deref(), device.as_ref()) {
        (None, Some(device)) => name_of(&device.tunnel).to_string(),
        (Some(raw), _) => raw.trim().to_string(),
        (None, None) => said.clone(),
    };
    let label = match device.as_ref() {
        Some(device) => format!("'{}' (#{id})", name_of(&device.tunnel)),
        None => tr!("tunnel #{}", said.trim()),
    };
    // 這次執行出現過選單（通道或做法是選的）：會重啟通道的做法，做之前要明確答「好」。整行都自己打的跟以前一樣：
    // `--now` 不問，`--here` 問、Enter 就是好。
    // A menu came up in this run (the tunnel or the way was picked): a way that restarts the tunnel needs a plain yes
    // first. A line typed in full is as before: `--now` asks nothing, `--here` asks and takes Enter for a yes.
    let picked = pick::came_up();
    if a.here {
        return join_here::run_here(&api, None, "auto", join_here::Asked { no_sudo: a.out.no_sudo, yes: a.yes, careful: picked }, Some((id, &called, &said)));
    }
    if a.now {
        return rejoin_now(&api, id, &said, &label, a.out.json, picked);
    }
    let r = ui::wait(ts!("Making the rejoin command"), || api.json(Method::POST, &format!("/api/reverse/server/{id}/rejoin"), None)).map_err(|e| explained(e, &api))?;
    hand_out(&api, &r, &a.out)
}

/// 啟動一次最久多久：盤點每個登入帳號、送腳本、等它開始。/ The longest starting one may take: a look at every login
/// account, sending the scripts, seeing it start.
const START_TIMEOUT: Duration = Duration::from_secs(300);

/// `telepy rejoin <tunnel> --now`：先警告，請 Telepy 在裝置上跑一次（不重試），等它結束；失敗就印裝置上的紀錄尾巴與
/// 回頭路。/ `telepy rejoin <tunnel> --now`: warn, have Telepy run it once on the device (never retried), wait for
/// the end; on failure print the tail of the device's log and the way back.
fn rejoin_now(api: &Api, id: i64, tunnel: &str, label: &str, as_json: bool, confirm: bool) -> Result<i32> {
    ui::say(ui::Mark::Off, &now_warning(label));
    if confirm && !join_here::go_ahead(true) {
        ui::say(ui::Mark::Off, ts!("Nothing was changed."));
        return Ok(1);
    }
    let line = ui::spin(ts!("Starting the rejoin on the device"), Duration::from_millis(350), None);
    // 舊的伺服器什麼都不說，那一行就一直是上面那句。/ An older server says nothing, and the line stays as it is above.
    let started = api.json_told(Method::POST, &format!("/api/reverse/server/{id}/rejoin/run"), START_TIMEOUT, |st| {
        let text = match s(st, "step") {
            "look" => ts!("Looking at how the tunnel runs on the device"),
            "send" => ts!("Sending the join script to the device"),
            _ => ts!("Starting the rejoin on the device"),
        };
        if let Some(line) = &line {
            line.say(text, None);
        }
    });
    drop(line);
    let t = match started {
        Ok(t) => t,
        Err(e) => {
            if let Some(h) = e.downcast_ref::<api::HttpError>() {
                if h.status == 409 {
                    return Err(anyhow!("{}", now_refusal(&h.body, tunnel)));
                }
            }
            return Err(explained(e, api));
        }
    };
    let ticket = ticket_id(s(&t, "id"))?.to_string();
    // 「正在裝置上執行」由等待的第一眼說（這裡再說一次就重複了）。/ "Running on the device" is said by the wait's first
    // look (saying it here too printed it twice).
    let result = wait_for(api, &ticket, Some(t.clone()), JoinedOn::Elsewhere);
    // 驗證（或失敗）之後，Telepy 還要從裝置收回紀錄、清掉資料夾：等它收尾（最多兩分鐘），失敗時才印得出裝置上的紀錄。
    // After the check (or a failure) Telepy still collects the log from the device and removes the folder: wait for
    // that (two minutes at most), so a failure can show the device's log.
    let mut last = None;
    let began = std::time::Instant::now();
    let _ = ui::wait(ts!("Collecting the log from the device"), || {
        while began.elapsed() < SETTLE_WAIT {
            if let Ok(Look::Ticket(t)) = look_up(api, &ticket) {
                let done = run_settled(&t);
                last = Some(t);
                if done {
                    break;
                }
            }
            std::thread::sleep(POLL);
        }
        Ok::<(), anyhow::Error>(())
    });
    if as_json {
        // 收尾時一直查不到也給一份：至少有 id 與等到的結果。/ Something even when no look after the wait worked: at
        // least the id and what the wait saw.
        let out = match &last {
            Some(t) => json!({ "id": t.at("id"), "phase": t.at("phase"), "run": t.at("run") }),
            None => json!({ "id": ticket, "phase": if result.is_ok() { json!("verified") } else { Value::Null }, "run": Value::Null }),
        };
        print_json(&out)?;
    }
    // 結束碼看收尾後的最終狀態：等的時候查詢失敗過，最後驗證過了照樣算成功；反過來也是。
    // The exit follows the final state after collection: a look that failed while waiting doesn't turn a verified run
    // into a failure, nor the other way round.
    let ok = now_succeeded(last.as_ref(), result.is_ok());
    if !ok {
        if let Some(tail) = last.as_ref().and_then(|t| t.at("run").at("log_tail").as_str()).filter(|l| !l.trim().is_empty()) {
            ui::hint(ts!("The last lines of the join on the device:"));
            // 原樣（不折行）：那是裝置上印的。/ As it is (never wrapped): it is what the device printed.
            for line in tail.lines() {
                eoutln!("    {line}");
            }
        }
        ui::hint(&tr!("Nothing is retried. To run it yourself on the device: telepy rejoin {tunnel} --print"));
    }
    match (ok, result) {
        (true, _) => Ok(0),
        (false, Err(e)) => Err(e),
        (false, Ok(_)) => Err(anyhow!(tr!("The rejoin on the device did not finish: {}", last.as_ref().map(|t| step(t).1).unwrap_or_default()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `rejoin` 的選單裡，已經打了的旗標讓哪一種做法不能選：跟 clap 自己會拒絕的組合是同一份（這裡拿 clap 來對）。
    /// In `rejoin`'s menu, which way a flag already typed rules out: the very combinations clap itself refuses (checked
    /// against clap here).
    #[test]
    fn a_typed_flag_rules_out_the_ways_it_cannot_go_with() {
        use clap::Parser;
        let parsed = |args: &[&str]| match crate::cli_def::Cli::try_parse_from([&["telepy", "rejoin", "box"], args].concat()).map(|cli| cli.command) {
            Ok(crate::cli_def::Cmd::Rejoin(a)) => Some(a),
            _ => None,
        };
        for flag in ["--no-sudo", "--windows", "--openwrt", "--docker", "--compose", "--wait"] {
            let typed = parsed(&[flag]).unwrap_or_else(|| panic!("{flag} alone parses"));
            for way in ["--print", "--now", "--here"] {
                let clap_takes_both = parsed(&[flag, way]).is_some();
                assert_eq!(not_with(&typed, way).is_none(), clap_takes_both, "{flag} with {way}");
                assert!(not_with(&typed, way).is_none_or(|named| named == flag), "{flag} with {way}");
            }
        }
        let plain = parsed(&[]).unwrap();
        assert!(["--print", "--now", "--here"].iter().all(|way| not_with(&plain, way).is_none()));
    }

    #[test]
    fn a_run_by_telepy_is_described_and_stops_the_wait_when_it_failed() {
        let waiting = json!({"phase": "waiting", "run": {"state": "running", "account": "root", "level": "system"}});
        assert_eq!(run_step(&waiting).unwrap().1, "Running the join on the device as root (system service).");
        assert!(!run_over(&waiting));
        let failed = json!({"phase": "waiting", "run": {"state": "failed", "code": "install_failed"}});
        assert!(run_over(&failed) && run_step(&failed).unwrap().1.contains("failed on the device (install_failed)"));
        assert!(run_over(&json!({"phase": "registered", "run": {"state": "unknown", "code": "timeout"}})));
        assert!(run_step(&json!({"phase": "verified", "run": {"state": "finished"}})).is_none(), "verified says it the usual way");
        assert!(run_step(&json!({"phase": "waiting"})).is_none(), "not a run: the usual text");
        // 等的迴圈：代跑失敗就停，不等票過期。/ The wait stops on a failed run instead of waiting for the expiry.
        let mut looks = vec![json!({"phase": "waiting", "run": {"state": "running"}}), json!({"phase": "waiting", "run": {"state": "failed"}})].into_iter();
        let end = follow(None, || Ok(Look::Ticket(looks.next().unwrap())), |_| {}, |_| {}).unwrap();
        assert!(matches!(end, WaitEnd::Failed(_)));
    }

    #[test]
    fn a_refused_run_says_why_and_the_way_back() {
        let text = now_refusal(&json!({"error": "The device is offline.", "code": "device_offline"}), "box");
        assert!(text.contains("offline") && text.ends_with("telepy rejoin box --print"), "{text}");
        let text = now_refusal(&json!({"detail": "Only the tunnel's owner can rejoin it."}), "box");
        assert!(text.starts_with("Only the tunnel's owner") && text.contains("--print"), "{text}");
        assert!(now_warning("'box' (#7)").contains("never retried"));
        let tunnels = vec![json!({"id": 42, "host_friendly_name": "router"}), json!({"id": 7, "host_friendly_name": "42"})];
        assert!(ambiguous_number(&tunnels, "42").unwrap().contains("#7"), "a name that is another tunnel's id is refused");
        assert_eq!(ambiguous_number(&tunnels, "router"), None);
        assert_eq!(ambiguous_number(&[json!({"id": 42, "host_friendly_name": "42"})], "42"), None, "the same tunnel both ways is fine");
        assert!(run_settled(&json!({"run": {"state": "failed"}})) && !run_settled(&json!({"run": {"state": "running"}})) && run_settled(&json!({})));
        let unsure = json!({"phase": "waiting", "run": {"state": "unknown", "code": "launch_unknown"}});
        assert!(!run_over(&unsure) && !run_settled(&unsure), "an unseen launch is still followed");
        assert!(now_succeeded(Some(&json!({"phase": "verified", "run": {"state": "finished"}})), false), "verified wins over an earlier failed look");
        assert!(!now_succeeded(Some(&json!({"phase": "failed", "run": {"state": "failed"}})), true));
        assert!(now_succeeded(None, true) && !now_succeeded(None, false));
        let (what, todo) = stopped_text("abc", None, Some("waiting"), true, 0);
        assert!(what.contains("goes on running") && !todo.contains("cancel"), "a run can't be cancelled: {todo}");
    }

    #[test]
    fn the_next_step_is_not_to_connect_a_computer_to_itself() {
        assert_eq!(next_step("nas", JoinedOn::Elsewhere), "Try it: telepy ssh nas");
        assert_eq!(next_step("nas", JoinedOn::ThisComputer), "From another computer: telepy ssh nas");
    }

    #[test]
    fn a_ticket_id_is_letters_and_digits_and_never_the_token() {
        assert_eq!(ticket_id(" wV50aBc12xYz ").unwrap(), "wV50aBc12xYz");
        for bad in ["../server/keys/5", "a/b", "a%2Fb", "", "x y", "é"] {
            assert!(ticket_id(bad).is_err(), "{bad}");
        }
        let e = ticket_id("tpj_SECRETvalue123").unwrap_err().to_string();
        assert!(e.contains("one-time token") && !e.contains("SECRET"), "never echoed: {e}");
    }

    #[test]
    fn via_maps_to_the_apis_transport() {
        assert_eq!(api_transport("web"), "websocket");
        assert_eq!(api_transport("ssh"), "ssh");
        assert_eq!(api_transport("auto"), "auto");
    }

    #[test]
    fn the_command_follows_the_flags_and_the_services_level() {
        let no_sudo = Some(Flavour::NoSudo);
        assert_eq!(choose(None, None, None, false).0, Flavour::Sudo, "a new join: sudo by default");
        assert_eq!(choose(no_sudo, None, None, false).0, Flavour::NoSudo);
        assert_eq!(choose(Some(Flavour::Windows), Some("user"), Some("docker"), true).0, Flavour::Windows, "a flag wins");
        assert_eq!(choose(Some(Flavour::Compose), None, None, false).0, Flavour::Compose);
        assert_eq!(choose(None, None, Some("docker"), true).0, Flavour::Docker, "a container is rejoined as one");
        assert_eq!(choose(None, Some("system"), Some("windows"), true).0, Flavour::Windows, "a Windows device gets its own command");
        assert_eq!(choose(no_sudo, None, Some("compose"), true).0, Flavour::NoSudo, "unless asked otherwise");
        assert_eq!(choose(Some(Flavour::OpenWrt), None, None, false).0, Flavour::OpenWrt);
        // (回答, 哪一種)：現在的伺服器、2.44.0 的伺服器（路由器在 `openwrt` 欄位）、更舊的。
        // (answer, kind): a current server, a 2.44.0 one (a router in its `openwrt` field), an older one.
        for (answer, kind) in [
            (json!({"service": "openwrt"}), Some("openwrt")),
            (json!({"service": "docker"}), Some("docker")),
            (json!({"service": null}), None),
            (json!({"service": null, "openwrt": true}), Some("openwrt")),
            (json!({"service": "docker", "openwrt": true}), Some("docker")),
            (json!({"service": null, "openwrt": false}), None),
            (json!({}), None),
        ] {
            assert_eq!(kind_of(&answer), kind, "{answer}");
        }
        assert_eq!(choose(None, Some("system"), Some("openwrt"), true).0, Flavour::OpenWrt, "a router is rejoined with wget, not sudo");
        let (f, note) = choose(Some(Flavour::Docker), Some("system"), None, true);
        assert!(f == Flavour::Docker && note.contains("only root can replace"), "{note}");
        let (f, note) = choose(None, Some("user"), None, true);
        assert_eq!(f, Flavour::NoSudo, "a user service: no sudo, said on stderr");
        assert!(note.contains("user service"), "{note}");
        assert_eq!(choose(None, Some("system"), None, true).0, Flavour::Sudo);
        let (f, note) = choose(None, None, None, true);
        assert!(f == Flavour::Sudo && note.contains("hasn't seen"), "a rejoin without a survey: {note}");
        let (f, note) = choose(no_sudo, Some("system"), None, true);
        assert_eq!(f, Flavour::NoSudo, "as asked");
        assert!(note.contains("system service"), "and warned: {note}");
        assert_eq!((Flavour::Windows.field(), Flavour::OpenWrt.field(), Flavour::Docker.field(), Flavour::Compose.field()), ("command_windows", "command_openwrt", "command_docker", "command_compose"));
    }

    #[test]
    fn json_holds_only_the_chosen_command_and_a_few_fields() {
        let t = json!({"id": "abc", "token": "tpj_secret", "command": "sudo x", "command_no_sudo": "x", "command_windows": "w", "expires_at": "2026-12-21T10:00:00Z", "level": "user", "transport": "auto", "tunnel_name": "box", "phase": "waiting"});
        let v = json_answer(&t, Flavour::NoSudo);
        assert_eq!(v, json!({"id": "abc", "expires_at": "2026-12-21T10:00:00Z", "level": "user", "transport": "auto", "tunnel": "box", "command": "x"}));
        let v = json_answer(&json!({"id": "n", "name": null, "command": "c"}), Flavour::Sudo);
        assert_eq!((v.at("tunnel"), v.at("level")), (&Value::Null, &Value::Null));
        assert!(!v.to_string().contains("tpj_secret"));
    }

    #[test]
    fn each_step_reads_as_a_sentence() {
        assert_eq!(step(&json!({"phase": "waiting"})).1, "Waiting for the device to run the command.");
        assert_eq!(step(&json!({"phase": "registered", "tunnel_name": "box"})).1, "The device registered as 'box'; waiting for its tunnel to connect.");
        assert_eq!(step(&json!({"phase": "verified", "tunnel_name": "box", "username": "pi"})), (ui::Mark::Ok, "'box' joined: Telepy logged in as pi through the tunnel.".to_string()));
        assert!(step(&json!({"phase": "verified", "tunnel_name": "box", "rejoin": 4})).1.contains("rejoined"));
        assert_eq!(step(&json!({"phase": "failed", "detail": "sshd said no"})), (ui::Mark::Bad, "sshd said no".to_string()));
        assert_eq!(step(&json!({"phase": "failed"})).1, "The join failed.");
    }

    #[test]
    fn a_ticket_telepy_forgot_is_expired_only_past_its_time() {
        let now = table::parse_iso("2026-12-21T10:00:00Z").unwrap();
        assert!(gone_text("abc", None, now).contains("knows no join command 'abc'"));
        let past = json!({"phase": "waiting", "expires_at": "2026-12-21T09:59:00Z"});
        assert!(gone_text("abc", Some(&past), now).starts_with("The join command expired"), "{}", gone_text("abc", Some(&past), now));
        let later = json!({"phase": "connected", "expires_at": "2026-12-21T10:20:00Z", "rejoin": 3});
        let text = gone_text("abc", Some(&later), now);
        assert!(text.contains("restarted") && text.contains("rejoined") && !text.contains("fail"), "not called a failure: {text}");
        let registered = json!({"phase": "registered", "expires_at": "2026-12-21T09:00:00Z"});
        assert!(gone_text("abc", Some(&registered), now).contains("last step it saw: registered"));
    }

    #[test]
    fn the_tunnel_as_it_is_now() {
        let now = table::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let t = json!({"host_friendly_name": "box", "health": "online", "endpoint": {"live": true, "connected_at": "2026-12-21T09:57:00Z"}});
        let text = tunnel_now(&t, now, true);
        assert!(text.starts_with("'box' is online, connected since ") && text.contains("3 minutes ago") && text.ends_with("can't confirm this rejoin's result."), "{text}");
        let off = json!({"host_friendly_name": "box", "health": "offline", "endpoint": {"live": false, "last_seen_at": "2026-12-20T10:00:00Z"}});
        assert!(tunnel_now(&off, now, true).contains("offline, last seen "));
    }

    #[test]
    fn a_missing_join_scope_says_how_to_get_it() {
        let body = json!({"error": "This token was not given the `tunnels:join` scope.", "code": "token_scope", "scope": "tunnels:join"});
        let oauth = refusal_text(403, &body, "https://t.example", false).unwrap();
        assert!(oauth.contains("telepy login https://t.example\n") && oauth.contains("tick tunnels:join"), "{oauth}");
        let token = refusal_text(403, &body, "https://t.example", true).unwrap();
        assert!(token.contains("API token was not given tunnels:join") && token.contains("telepy login https://t.example"), "{token}");
        let older = json!({"code": "token_scope", "scope": "tunnels:manage"});
        assert!(refusal_text(403, &older, "s", false).unwrap().contains("older"));
        assert!(refusal_text(403, &json!({"code": "token_tunnels"}), "s", true).unwrap().contains("limited to some tunnels"));
        assert_eq!(refusal_text(403, &json!({"detail": "Only the tunnel's owner can rejoin it."}), "s", false), None, "the server's own words");
        assert_eq!(refusal_text(400, &body, "s", false), None);
        assert!(!oauth.contains("tpj_") && !token.contains("tpj_"));
    }

    #[test]
    fn waiting_reports_each_change_and_stops_on_the_outcome() {
        let seq = |phases: Vec<Option<(&str, &str)>>| {
            let mut it = phases.into_iter();
            let mut said = Vec::new();
            let mut pauses = 0;
            let end = follow(
                None,
                || Ok(match it.next().flatten() {
                    Some((p, d)) => Look::Ticket(json!({"phase": p, "detail": d, "expires_at": "2026-12-21T10:30:00Z"})),
                    None => Look::Gone,
                }),
                |_| pauses += 1,
                |t| said.push(s(t, "phase").to_string()),
            )
            .unwrap();
            (end, said, pauses)
        };
        let (end, said, pauses) = seq(vec![Some(("waiting", "")), Some(("waiting", "")), Some(("registered", "")), Some(("connected", "")), Some(("verified", ""))]);
        assert!(matches!(end, WaitEnd::Verified(_)));
        assert_eq!(said, ["waiting", "registered", "connected"], "a repeated phase is said once");
        assert_eq!(pauses, 4);
        let (end, _, _) = seq(vec![Some(("waiting", "")), Some(("failed", "no login"))]);
        assert!(matches!(end, WaitEnd::Failed(t) if s(&t, "detail") == "no login"));
        let (end, said, _) = seq(vec![Some(("waiting", "")), Some(("waiting", "the device asked a question")), None]);
        assert_eq!(said.len(), 2, "a new detail is said too");
        assert!(matches!(end, WaitEnd::Gone(Some(t)) if s(&t, "phase") == "waiting"), "gone keeps the last ticket seen");
        // 查詢失敗就停，不自己重試。/ A failed look stops the wait; no retry of its own.
        let mut looks = 0;
        let r = follow(None, || { looks += 1; Err(anyhow!("network")) }, |_| {}, |_| {});
        assert!(r.is_err() && looks == 1);
    }

    #[test]
    fn ctrl_c_says_the_ticket_is_still_there() {
        let now = table::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let (what, todo) = stopped_text("abc", Some("2026-12-21T10:30:00Z"), Some("waiting"), false, now);
        assert!(what.contains("was not cancelled") && what.contains("in 30 minutes"), "{what}");
        assert!(todo.contains("telepy join wait abc") && todo.contains("telepy join cancel abc"));
        // 裝置已經用了：不能再取消，就不提取消。/ Already used by the device: cancelling is not offered.
        let (what, todo) = stopped_text("abc", Some("2026-12-21T10:30:00Z"), Some("registered"), false, now);
        assert!(what.contains("already used") && !todo.contains("cancel"), "{what} / {todo}");
    }

    #[test]
    fn status_lists_the_tickets_fields() {
        let t = json!({"id": "abc", "phase": "registered", "tunnel_name": "box", "hostname": "pi4", "os": "Debian", "username": "pi", "transport": "websocket", "expires_at": "2026-12-21T10:30:00Z"});
        let rows = status_rows(&t, table::parse_iso("2026-12-21T10:00:00Z").unwrap());
        let get = |k: &str| rows.iter().find(|(key, _)| *key == k).map(|(_, v)| v.clone());
        assert_eq!(get("step").as_deref(), Some("registered"));
        assert_eq!(get("device").as_deref(), Some("pi4, Debian"));
        assert_eq!(get("way in").as_deref(), Some("the web port only"));
        assert_eq!(get("kind").as_deref(), Some("a new device"));
    }
}
