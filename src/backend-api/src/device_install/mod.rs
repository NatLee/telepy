//! 隧道在裝置上的名稱與足跡：
//! - **安裝代號**（`names`）：每條隧道一個隨機代號，腳本裝到裝置上的服務、檔案都用它取名，記在 `telepy_device_install`。
//! - **盤點**（`survey`）：透過隧道跑 `remove_tunnel.sh` 的 survey 模式（只回報），記下裝置上跑這條隧道的是什麼、叫什麼。
//!   一鍵加入驗證後、詳細資料按「重新檢查」、以及 device_info 每天那一趟（沒盤點過或超過 7 天）都會跑。
//! - **改名**（`rename`）：把舊名稱（例如 `telepy-natlee.service`，看得出是誰裝的）換成用代號取名的新服務，**先接上
//!   再拆舊的**，因為指令本身就是經這條隧道送過去的：
//!   (1) 開交接（gateway 讓同一條隧道的第二條連線先當備援）→ (2) 經舊連線裝好並啟動新服務 → (3) 等新服務連上來當
//!   備援 → (4) 經備援登入一次確認到得了 → (5) 備援接手 forward → (6) 經**新**連線移除舊服務（relabel 模式：留下金鑰
//!   與新服務）→ (7) 確認舊連線斷了、沒有再連回來 → 再盤點一次記下結果。(2)–(4) 任何一步失敗都把剛裝的拆掉，舊的沒動過。
//!
//! A tunnel's names and footprint on its device: a random install id names everything Telepy installs; a survey (the
//! removal script in report-only mode, through the tunnel) records what runs the tunnel there; a rename replaces older
//! names make-before-break — the new service connects as a standby, is checked, takes over the forward, and only then
//! is the old one removed, over the new connection. Any failure before the switch undoes the new service only.

pub mod carrier;
pub mod conf;
pub mod names;
pub mod plan;
pub mod windows;

use crate::util::TimeMath;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::access_change::Actor;
use crate::api::detached::Told;
use crate::db::{self, tunnels::Tunnel};
use crate::gateway::Carrier;
use crate::operation::{self, Kind, Operation, Refused};
use crate::ssh::{device, exec};
use crate::state::AppState;
use crate::tunnel_service::{self, AccountResult, Item, Mode, Removal};
use crate::util::{bare_or_quoted, db_to_iso_utc_z, listed, path_or_quoted, quoted_answer};
use names::Names;

const INSTALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Windows 換連線方式的安裝：可能要先下載 carrier（最多 120 秒）。/ The Windows switch's install may download the carrier first (120 s at most).
const WINDOWS_INSTALL_TIMEOUT: Duration = Duration::from_secs(240);
/// 新服務連上來當備援最多等多久（systemd / launchd 10 秒後重試一次）；用的值在 `Config::standby_wait`，測試只對自己的
/// app 縮短。/ How long the new service gets to connect; the value in force is `Config::standby_wait`, which a test
/// shortens for its own app only.
pub const STANDBY_WAIT: Duration = Duration::from_secs(45);
const MAX_OUTPUT: usize = 128 * 1024;
/// 背景盤點的間隔。/ How old a survey may get before the daily probe redoes it.
pub const SURVEY_EVERY_DAYS: i64 = 7;

fn online(state: &AppState, tunnel: &Tunnel) -> bool {
    crate::device_keys::online(state, tunnel.reverse_port)
}

async fn login_accounts(state: &AppState, tunnel: &Tunnel) -> sqlx::Result<Vec<String>> {
    Ok(db::tunnels::usernames_for_tunnel(&state.db, tunnel.id).await?.into_iter().map(|u| u.username).collect())
}

/// 讀出存著的盤點結果。/ The stored survey.
fn stored(row: &db::device_install::Row) -> Vec<AccountResult> {
    row.survey.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// 通知擁有者與 ADMIN 被分享者（詳細資料、改名對話框重新讀）。/ Tell the managers to refetch.
async fn notify(state: &AppState, tunnel: &Tunnel, extra: Value) {
    let mut users = vec![tunnel.user_id];
    if let Ok(admins) = db::sharing::admin_sharee_ids(&state.db, tunnel.id).await {
        users.extend(admins);
    }
    let mut msg = json!({ "action": "DEVICE-INSTALL-UPDATED", "tunnel_id": tunnel.id });
    if let (Some(m), Some(e)) = (msg.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    state.hub.notify_users(users, &msg);
}

/// 換完服務：先放掉這條通道，才叫頁面重新讀。先通知的話，讀到的還是「正在換」，之後也不會再有下一則。
/// A change of the service is over: let the tunnel go, then have the pages read again. Told first, they would read
/// "being changed" and hear nothing more.
pub async fn finish(state: &AppState, operation: Operation) {
    let tunnel = operation.tunnel.clone();
    drop(operation);
    notify(state, &tunnel, json!({})).await;
}

/// 盤點失敗的原因結尾有這句 = 看到一半斷了，再試一次可能就好（`view` 靠它分辨）。/ A failed survey's reason ending in this
/// broke off and may work on another try (`view` tells by it).
const TRY_AGAIN: &str = "; try again";

/// 盤點並記下。全部帳號都失敗時只記錯誤（保留上次看到的）。/ Survey and record; when every account fails only the error is kept.
pub async fn survey_and_record(state: &AppState, tunnel: &Tunnel) -> Result<Vec<AccountResult>, String> {
    Ok(survey_and_record_keeping(state, tunnel, &Told::default()).await?.0)
}

/// [`survey_and_record`]，連同它的登入，邊看邊說看到哪（[`tunnel_service::survey_keeping`]）。/ [`survey_and_record`] with its logins,
/// saying what it looks at while it does ([`tunnel_service::survey_keeping`]).
pub async fn survey_and_record_keeping(state: &AppState, tunnel: &Tunnel, told: &Told) -> Result<(Vec<AccountResult>, Vec<(String, crate::ssh::device::DeviceConn)>), String> {
    db::device_install::ensure(&state.db, tunnel.id).await.map_err(|e| format!("{e:#}"))?;
    let accounts = login_accounts(state, tunnel).await.map_err(|e| format!("{e:#}"))?;
    if accounts.is_empty() {
        return Err("the tunnel has no login accounts".into());
    }
    if !online(state, tunnel) {
        return Err("the device is offline".into());
    }
    let (results, logins) = tunnel_service::survey_keeping(state, tunnel, &accounts, told).await;
    let ok = results.iter().any(|a| a.error.is_none() && a.platform.is_some());
    // 看到一半斷了的先說（再試一次可能就好），其他的錯誤再試也一樣。/ A look that broke off is said first (another try may
    // do); the other errors stay as they are however often it is tried.
    let error = if ok { None } else { tunnel_service::broke_off(&results).map(|why| format!("{why}{TRY_AGAIN}")).or_else(|| results.iter().find_map(|a| a.error.clone())).or_else(|| Some("no account could be surveyed".into())) };
    let json = serde_json::to_string(&results).unwrap_or_else(|_| "[]".into());
    let _ = db::device_install::record_survey(&state.db, tunnel.id, ok.then_some(json.as_str()), error.as_deref()).await;
    notify(state, tunnel, json!({})).await;
    match error {
        None => Ok((results, logins)),
        Some(e) => Err(e),
    }
}

/// 背景盤點（device_info 每天那一趟用）：沒盤點過或太舊才跑，同時在改名的不跑。
/// Background survey for the daily probe: only when never done or stale, and not during a rename.
pub async fn survey_if_due(state: &AppState, tunnel: &Tunnel) {
    if operation::changing(tunnel).is_some() {
        return;
    }
    if db::device_install::survey_due(&state.db, tunnel.id, SURVEY_EVERY_DAYS).await.unwrap_or(false) {
        if let Err(e) = survey_and_record(state, tunnel).await {
            tracing::debug!(tunnel = tunnel.id, error = %e, "device install survey skipped");
        }
    }
}

/// 列表項目的摘要（擁有者 / ADMIN）：代號、上次盤點找到的舊名稱服務、多出來的那份。/ The list item summary for managers.
pub fn summary(row: Option<&db::device_install::Row>) -> Value {
    let Some(row) = row else { return Value::Null };
    let names = Names::new(&row.install_id);
    let parts = plan::parts(&stored(row), &names);
    json!({ "id": row.install_id, "older": plan::older_services(&parts), "extra": plan::extra_services(&parts) })
}

/// 盤點的各部分，名稱裡帶的代號對過帳本（刪掉的隧道的名字只給同一個擁有者）。
/// The survey's parts, with ids in names looked up in the ledger (a deleted tunnel's name only for the same owner).
async fn parts_with_ledger(state: &AppState, tunnel: &Tunnel, survey: &[AccountResult], names: &Names) -> Vec<plan::Part> {
    let mut parts = plan::parts(survey, names);
    let ids = plan::candidate_ids(&parts);
    if ids.is_empty() {
        return parts;
    }
    let ledger: std::collections::HashMap<String, plan::RetiredRef> = db::device_install::retired(&state.db, &ids)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(id, r)| {
            let mine = r.user_id == tunnel.user_id;
            (id, plan::RetiredRef { install_id: r.install_id, tunnel_id: mine.then_some(r.tunnel_id), tunnel_name: mine.then_some(r.tunnel_name), retired_at: db_to_iso_utc_z(&r.retired_at) })
        })
        .collect();
    plan::mark_retired(&mut parts, &ledger);
    parts
}

/// `GET …/device-install` 的內容。/ The device-install JSON.
pub async fn view(state: &AppState, tunnel: &Tunnel) -> sqlx::Result<Value> {
    let id = db::device_install::ensure(&state.db, tunnel.id).await?;
    let row = db::device_install::get(&state.db, tunnel.id).await?;
    let endpoint = db::tunnel_endpoints::of_tunnel(&state.db, tunnel.id).await?;
    let names = Names::new(&id);
    let survey = row.as_ref().map(stored).unwrap_or_default();
    let parts = parts_with_ledger(state, tunnel, &survey, &names).await;
    let older = plan::older_services(&parts);
    let earlier = plan::earlier_services(&parts);
    let extra = plan::extra_services(&parts);
    // 看過但沒看成（上一次盤點失敗，也沒有更早的可用）：不說「還沒看過」。/ Looked at, but the look failed and nothing
    // earlier is known: not "not looked at yet".
    // （登入被拒也有 `survey_error`，但再看一次也一樣：不算。）/ (A refused login leaves a `survey_error` too, but another
    // look changes nothing: not counted.)
    let not_surveyed = if row.as_ref().and_then(|r| r.survey_error.as_deref()).is_some_and(|e| e.ends_with(TRY_AGAIN)) { plan::Blocker::LookFailed } else { plan::Blocker::NotSurveyed };
    let said = |b: plan::Blocker| if b == plan::Blocker::NotSurveyed { not_surveyed } else { b };
    let planned = plan::plan(&survey, &names).map_err(said);
    let tidy = match plan::tidy_check(&survey, &names).map_err(said) {
        Ok(names) => json!({ "possible": true, "blocker": null, "names": names }),
        Err(b) => json!({ "possible": false, "blocker": b, "names": extra }),
    };
    // 換連線方式：用一個不存在的代號排計畫，現在的服務（不論叫什麼）都算「要換掉的」。
    // Switching: plan with an id nothing uses, so the current service (whatever its name) is the one to replace.
    // Windows：一鍵加入裝的開機工作排程才能換（`windows::plan_switch`）。/ Windows: a one-command join's boot task only.
    let windows_switch = survey.iter().any(|a| a.platform == Some(tunnel_service::Platform::Windows)).then(|| windows::plan_switch(&survey, &id));
    let container = plan::in_container(&survey, &names);
    let switch = match windows_switch {
        // 容器：不從這裡換（[`plan::Blocker::Container`]）。/ A container is not replaced from here.
        None if container => json!({ "possible": false, "blocker": plan::Blocker::Container, "way_in": tunnel.way_in }),
        Some(Ok(w)) => json!({ "possible": true, "blocker": null, "way_in": tunnel.way_in, "old": [windows::task_name(&w.old_id)] }),
        Some(Err(b)) => json!({ "possible": false, "blocker": b, "way_in": tunnel.way_in }),
        None => match plan::plan(&survey, &Names::new("switchprobe")).map_err(said) {
        Ok(p) if p.spec.dbclient => json!({ "possible": false, "blocker": plan::Blocker::Dbclient, "way_in": tunnel.way_in }),
        Ok(p) => json!({ "possible": true, "blocker": null, "way_in": tunnel.way_in, "old": p.old }),
        Err(b) => json!({ "possible": false, "blocker": b, "way_in": tunnel.way_in }),
        },
    };
    // 格式：盤點過才知道（設定檔有 `FORMAT=` = 新格式）。更新檔案 = 把較早格式的換成新格式、怎麼連照舊；跟換連線方式用
    // 同一個計畫（現在的服務就是要換掉的），已經是新格式就沒有東西要做。
    // The layout is known once surveyed (a settings file with a `FORMAT=` line = the settings layout). Updating the
    // files moves an earlier-layout install to it with the way it connects unchanged; the plan is the switch's (the
    // current service is what gets replaced), and there is nothing to do when it is in that layout already.
    let surveyed = row.as_ref().is_some_and(|r| r.surveyed_at.is_some());
    let in_settings = row.as_ref().is_some_and(|r| settings_layout(r.survey.as_deref(), &id));
    // 「較早的格式」要有證據：上次盤點成功、看得懂至少一個帳號（Windows 只回報平台，失敗的盤點什麼都沒看到）。
    // "The earlier layout" needs evidence: the last survey worked and read at least one account (Windows only reports
    // the platform, a failed survey saw nothing).
    let seen = surveyed && row.as_ref().is_some_and(|r| r.survey_error.is_none()) && survey.iter().any(|a| a.platform == Some(tunnel_service::Platform::Posix) && a.error.is_none());
    let layout = if in_settings { json!("settings") } else if seen { json!("earlier") } else { Value::Null };
    let update = if in_settings {
        json!({ "possible": false, "blocker": null })
    } else if survey.iter().any(|a| a.platform == Some(tunnel_service::Platform::Windows)) {
        // Windows 的加入沒有「較早的格式」可換（沒有設定檔格式）。/ A Windows join has no earlier layout to move from.
        json!({ "possible": false, "blocker": plan::Blocker::Windows })
    } else if container {
        json!({ "possible": false, "blocker": plan::Blocker::Container })
    } else if !seen {
        json!({ "possible": false, "blocker": not_surveyed })
    } else if !extra.is_empty() {
        // 多出來的那份先拿掉：用新代號排計畫時分不出哪個才是現在的。/ An extra copy goes first: a plan under a fresh
        // id cannot tell which one is the current service.
        json!({ "possible": false, "blocker": plan::Blocker::Extra })
    } else {
        match plan::plan(&survey, &Names::new("switchprobe")) {
            Ok(p) => json!({ "possible": true, "blocker": null, "old": p.old }),
            Err(b) => json!({ "possible": false, "blocker": b }),
        }
    };
    let rename = match &planned {
        Ok(p) => json!({
            "possible": true,
            "blocker": null,
            "method": p.method,
            "account": p.account,
            "run_user": p.run_user,
            "new_name": new_name(p.method, &names),
            "old": p.old,
        }),
        Err(b) => json!({ "possible": false, "blocker": b, "old": older.iter().chain(earlier.iter()).collect::<Vec<_>>() }),
    };
    let accounts: Vec<Value> = survey.iter().map(|a| json!({ "account": a.account, "platform": a.platform, "os": a.os, "error": a.error })).collect();
    let renamed_from: Vec<String> = row.as_ref().and_then(|r| r.renamed_from.as_deref()).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    // 一鍵加入腳本回報的環境（shell、client → server、init、keepalive 模式）。/ What the join script found.
    let join_facts: Value = row.as_ref().and_then(|r| r.join_facts.as_deref()).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    let join = if join_facts.is_null() {
        Value::Null
    } else {
        json!({ "facts": join_facts, "summary": crate::join::facts_summary(&join_facts), "at": row.as_ref().and_then(|r| r.join_facts_at.as_deref()).map(db_to_iso_utc_z) })
    };
    Ok(json!({
        "join": join,
        "install_id": id,
        "names": {
            "systemd": names.unit(),
            "launchd": names.launchd_label(),
            "loop": format!("~/.ssh/{}", names.runner()),
            "known_hosts": format!("~/.ssh/{}", names.known_hosts()),
            "container": names.base(),
            "description": names.description(),
        },
        "online": online(state, tunnel),
        "busy": operation::changing(tunnel) == Some(Kind::Service),
        "surveyed_at": row.as_ref().and_then(|r| r.surveyed_at.as_deref()).map(db_to_iso_utc_z),
        "survey_error": row.as_ref().and_then(|r| r.survey_error.clone()),
        "accounts": accounts,
        "parts": parts,
        "older": older,
        "earlier": earlier,
        "extra": extra,
        "others": plan::others(&survey),
        "shared_key": plan::shared_key(&survey),
        "server_port": state.config.reverse_server_ssh_port.trim(),
        "rename": rename,
        "tidy": tidy,
        "switch": switch,
        "layout": layout,
        // 上次盤點看到的服務層級（重新加入的指令要不要 sudo）。/ The service level the last survey saw (sudo for a rejoin?).
        "level": install_level(row.as_ref()),
        // 重新加入要用哪一種指令（跟重新加入的回答同一個欄位、同一個函式）。/ Which kind of command a rejoin needs (the
        // rejoin answer's field, from the same function).
        "service": rejoin_service(row.as_ref(), endpoint.as_ref().and_then(|e| e.facts.as_deref())),
        "update": update,
        "renamed_at": row.as_ref().and_then(|r| r.renamed_at.as_deref()).map(db_to_iso_utc_z),
        "renamed_from": renamed_from,
        // 裝置上的載體：最近一次檢查的結果（`carrier_check`）。/ The device's carrier: the latest check.
        "carrier": row.as_ref().and_then(|r| r.carrier.as_deref()).and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or(Value::Null),
        "carrier_checked_at": row.as_ref().and_then(|r| r.carrier_checked_at.as_deref()).map(db_to_iso_utc_z),
    }))
}

fn new_name(method: plan::Method, names: &Names) -> String {
    match method {
        plan::Method::Systemd | plan::Method::SystemdUser => names.unit(),
        plan::Method::LaunchdDaemon | plan::Method::LaunchdAgent => names.launchd_label(),
        plan::Method::Loop => names.runner(),
        plan::Method::Procd => names.base(),
    }
}

/// 改名的一個步驟。/ One step of a rename.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    /// survey / install / standby / check / switch / remove / confirm
    pub id: &'static str,
    /// done / failed / undone
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub ok: bool,
    pub steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<plan::Method>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    pub old: Vec<String>,
    pub install: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<Vec<Item>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removal: Option<Removal>,
    /// 新服務沒連上來時它自己的 log 最後幾行。/ The new service's last log lines when it did not connect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// 換連線方式時：換成哪種（`auto` / `websocket` / `ssh`）。/ When switching: the new way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// 要自動、裝置卻沒有任何載體（沒有這台機器的預編 telepy-carrier、也沒有 python3）：裝成只走 SSH 的 port（新主機）。
    /// Automatic asked, no carrier at all (no prebuilt telepy-carrier for the machine, no python3): the SSH port only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_carrier: bool,
}

/// 換連線方式：新服務怎麼連 Telepy。`ws_url` = 網頁的 `/ws/gateway/`，`carrier_url` = `…/api/join/carrier`（auto / websocket 用）。
/// Switching how a device connects: the new way, the web `/ws/gateway/` URL and where the carrier is downloaded from.
pub struct Switch {
    pub transport: &'static str,
    pub ws_url: String,
    pub carrier_url: String,
}

/// 新服務要連的 gateway（`telepy@<SSH 主機>`、port）與 known_hosts 別名（網域的，見 `scripts::gateway_alias`）；
/// 沒設網域時用舊指令裡的主機。/ Where the new service dials and its known_hosts alias; the old command's host
/// when no domain is configured.
fn gateway_route(state: &AppState, old_dest: &str, old_port: Option<u16>) -> (String, u16, String) {
    let old_host = old_dest.rsplit('@').next().unwrap_or("").to_string();
    let host = state.config.ssh_host().or_else(|| state.config.server_host().filter(|h| !h.is_empty())).unwrap_or_else(|| old_host.clone());
    let port = state.config.reverse_server_ssh_port.trim().parse::<u16>().ok().or(old_port).unwrap_or(22);
    let domain = state.config.server_host().filter(|h| !h.is_empty()).unwrap_or(old_host);
    (format!("{}@{host}", state.config.gateway_user), port, crate::scripts::gateway_alias(&domain, &port.to_string()))
}

/// 為什麼沒動裝置上的服務。/ Why the device's service was left alone.
#[derive(Debug)]
pub enum NotDone {
    Refused(Refused),
    Offline,
    NoAccounts,
}

struct Run<'a> {
    state: &'a AppState,
    tunnel: &'a Tunnel,
    report: Report,
}

impl Run<'_> {
    async fn step(&mut self, id: &'static str, state: &'static str, detail: Option<String>) {
        self.report.steps.push(Step { id, state, detail });
        notify(self.state, self.tunnel, json!({ "step": id, "state": state })).await;
    }
    async fn fail(mut self, id: &'static str, code: &str, error: String) -> Report {
        self.step(id, "failed", Some(error.clone())).await;
        self.report.code = Some(code.to_string());
        self.report.error = Some(error);
        self.report
    }

    /// 最後一步：都好了沒有（[`unfinished`]）；沒有的話回給日誌的話。/ The last step: whether all is well ([`unfinished`]); if not, the words for the log.
    async fn confirm(&mut self, gone: Gone, broken: Option<(&'static str, &str)>, came_back: bool, left: Afterwards) -> Option<String> {
        let unfinished = unfinished(gone, broken, came_back, &left);
        let Afterwards { still, unseen } = left;
        let seen: Vec<String> = (!still.is_empty()).then(|| still.join(", ")).into_iter().chain(unseen.clone()).collect();
        self.report.error = unseen;
        self.step("confirm", if unfinished.is_none() { "done" } else { "failed" }, (!seen.is_empty()).then(|| seen.join("; "))).await;
        self.report.ok = unfinished.is_none();
        let (code, why) = unfinished?;
        self.report.code = Some(code.to_string());
        Some(why)
    }
}

/// 把裝置上跑這條隧道的服務換成用安裝代號取名的新服務（先接上再拆舊的）。/ Rename the device's service, make-before-break.
pub async fn rename(state: &AppState, tunnel: &Tunnel, by: &Actor) -> Result<Report, NotDone> {
    replace(state, tunnel, by, None, false).await
}

/// 換連線方式（例如改成自動）：同一套先接上再拆舊的，只是新服務用**新的安裝代號**取名（才能跟現在的並存），連到現在的
/// SSH 主機，需要時帶小程式；接手後隧道改用新代號，舊代號進紀錄（這條隧道以前的安裝）。
/// Switch how the device connects (e.g. to automatic): the same make-before-break, but the new service is named
/// after a **fresh install id** (so it can run next to the current one), dials the current SSH host and carries the
/// carrier when needed; once it took over the tunnel adopts the new id and the old one goes to the ledger.
pub async fn switch_transport(state: &AppState, tunnel: &Tunnel, by: &Actor, switch: Switch) -> Result<Report, NotDone> {
    replace(state, tunnel, by, Some(switch), false).await
}

/// 把較早格式的安裝換成設定檔格式，**怎麼連完全照舊**：同一個方法與帳號、同一台伺服器與 port、同一條路線（擁有者自己
/// 的 ProxyCommand / 跳板機、載體與它的網址、代理都留著），只是換成新的安裝代號、值都收進設定檔。跟換連線方式一樣
/// 先接上再拆舊的；跟它不同的是不重選路線，也不動「怎麼連」的紀錄。
/// Move an earlier-layout install to the settings layout **with the way it connects left exactly as it is**: the same
/// method and account, the same server and port, the same route (the owner's own ProxyCommand / jump host, the carrier
/// and its URL, the proxy all stay); only a fresh install id, with every value in the settings file. Make-before-break
/// like a switch; unlike one, no route is chosen anew and the recorded way in is not touched.
pub async fn update_files(state: &AppState, tunnel: &Tunnel, by: &Actor) -> Result<Report, NotDone> {
    replace(state, tunnel, by, None, true).await
}

async fn replace(state: &AppState, tunnel: &Tunnel, by: &Actor, switch: Option<Switch>, update: bool) -> Result<Report, NotDone> {
    let operation = operation::take(&state.db, tunnel, Kind::Service).await.map_err(NotDone::Refused)?;
    let done = replace_owned(state, &operation.tunnel, by, switch, update).await;
    finish(state, operation).await;
    done
}

async fn replace_owned(state: &AppState, tunnel: &Tunnel, by: &Actor, switch: Option<Switch>, update: bool) -> Result<Report, NotDone> {
    if !online(state, tunnel) {
        return Err(NotDone::Offline);
    }
    let accounts = login_accounts(state, tunnel).await.unwrap_or_default();
    if accounts.is_empty() {
        return Err(NotDone::NoAccounts);
    }
    let port = u16::try_from(tunnel.reverse_port).map_err(|_| NotDone::Offline)?;
    let mut run = Run { state, tunnel, report: Report::default() };

    // 1. 盤點（每次都重新看，不信舊的紀錄）。換連線方式時用一個新的代號（現在的服務在它眼裡就是「舊的」）。
    // Survey afresh. A switch uses a fresh id (the current service then counts as the older one).
    let current = match db::device_install::ensure(&state.db, tunnel.id).await {
        Ok(id) => id,
        Err(e) => return Ok(run.fail("survey", "internal", format!("{e:#}")).await),
    };
    // 換連線方式與更新檔案都用新的代號（現在的服務在它眼裡就是「舊的」）；改名用現在的。
    // A switch and an update of the files use a fresh id (the current service then counts as the older one); a rename
    // uses the current one.
    // 已經是設定檔格式的就不必更新（換連線方式、改名照常）。/ An install already in the settings layout needs no
    // update (a switch or a rename goes on as usual).
    let fresh = switch.is_some() || update;
    let id = if fresh {
        match db::device_install::fresh_id(&state.db).await {
            Ok(id) => id,
            Err(e) => return Ok(run.fail("survey", "internal", format!("{e:#}")).await),
        }
    } else {
        current.clone()
    };
    run.report.transport = switch.as_ref().map(|s| s.transport.to_string());
    // 換連線方式前先確認伺服器這邊的 SSH 主機連得到（解析得到、不在 Cloudflare 的代理上），不然新服務裝了也連不上，
    // 白等一次 standby 才復原。/ Before a switch, check the SSH host from this side (resolves, not on Cloudflare's
    // proxy); otherwise the new service could never connect and the standby wait would just be undone.
    if switch.is_some() {
        if let Some(host) = state.config.ssh_host().or_else(|| state.config.server_host().filter(|h| !h.is_empty())) {
            let l = crate::ssh_host::lookup(&host).await;
            // 伺服器解析不到不算錯：名稱可能只在裝置那邊的網路解析得到（內部 DNS、host.docker.internal）；備援連不上自然會
            // 復原。只有確定落在 Cloudflare 代理上的才擋。/ Unresolved here is not a verdict: the name may only resolve on the
            // devices' network (split DNS, host.docker.internal); the standby wait undoes a bad one anyway. Only a name
            // that provably sits on Cloudflare's proxy is refused.
            match crate::ssh_host::verdict(&l, &host, false) {
                crate::ssh_host::Verdict::SshProxied => return Ok(run.fail("survey", "ssh_host_proxied", format!("the SSH host {host} resolves to Cloudflare's proxy, which does not carry the SSH port; set a name that goes straight to this server first")).await),
                crate::ssh_host::Verdict::Unresolved => tracing::info!(tunnel = tunnel.id, %host, "the SSH host does not resolve from the server; trying anyway"),
                _ => {}
            }
        }
    }
    let names = Names::new(&id);
    let survey = match survey_and_record(state, tunnel).await {
        Ok(s) => s,
        Err(e) => return Ok(run.fail("survey", "survey_failed", e).await),
    };
    if update {
        // 看剛剛那次盤點（手上這份，不是資料庫裡記的）：擁有者可能已經在裝置上重新加入過（已經是設定檔格式），或多了一份。
        // 排在計畫之前，計畫的錯誤才不會蓋過這兩個原因。
        // Judged from the survey just made (the one in hand, not the stored row): the owner may have re-run the join
        // on the device since (already the settings layout), or an extra copy may have appeared. Before the plan, so
        // a planning error cannot hide either reason.
        if in_settings_layout(&survey, &current) {
            return Ok(run.fail("survey", "already_settings", "the install is in the settings layout already".into()).await);
        }
        if !plan::extra_services(&plan::parts(&survey, &Names::new(&current))).is_empty() {
            return Ok(run.fail("survey", "extra", "an extra copy of the service is on the device: remove it first".into()).await);
        }
    }
    // Windows 只換連線方式（一鍵加入裝的開機工作排程，`windows::plan_switch`）；其他照 POSIX 的計畫。之後的交接兩邊一樣。
    // Windows only switches (a one-command join's boot task, `windows::plan_switch`); everything else follows the POSIX
    // plan. The handover after it is the same for both.
    let is_windows = survey.iter().any(|a| a.platform == Some(tunnel_service::Platform::Windows));
    let posix_plan: plan::Plan;
    let win_plan: windows::WinPlan;
    // `replacement`：從裝新的開始，到舊的拆完（或這裡結束，不管哪一種）為止（`gateway::Replacement`）。
    // `replacement`: from installing the new service until the older one is removed, or this returns, whichever way
    // (`gateway::Replacement`).
    let dev = crate::ports::Device::of(tunnel);
    let (target, conn, replacement) = if let (true, Some(sw)) = (is_windows, switch.as_ref()) {
        win_plan = match windows::plan_switch(&survey, &current) {
            Ok(w) => w,
            Err(b) => {
                let (code, why) = refusal(b, &survey, "the service cannot be replaced automatically");
                return Ok(run.fail("survey", &code, why).await);
            }
        };
        match install_windows(&mut run, sw, &win_plan, &id).await {
            Ok((conn, replacement)) => (Target::Windows { plan: &win_plan, new_id: &id }, conn, replacement),
            Err((step, code, detail)) => return Ok(run.fail(step, &code, detail).await),
        }
    } else {
        // 現在的安裝（`current`）在容器裡：說清楚，不要說成「找不到服務」。/ The current install is a container: say so, not
        // "no service found".
        if plan::in_container(&survey, &Names::new(&current)) {
            return Ok(run.fail("survey", "container", "the tunnel runs in a Docker container, which is not replaced from here: run the Docker command again on the device".into()).await);
        }
        let mut p = match plan::plan(&survey, &names) {
            Ok(p) => p,
            Err(b) => {
                let (code, why) = refusal(b, &survey, "the service cannot be replaced automatically");
                return Ok(run.fail("survey", &code, why).await);
            }
        };
        p.gateway_user = state.config.gateway_user.clone();
        // 只走網頁 port 的內建 client 指令列沒有 SSH 的 port：這條通道是這台伺服器的，照這台的寫（不然設定檔會寫 22，之後盤點
        // 會把它當成別台伺服器的）。
        // A built-in client on the web port only names no SSH port: the tunnel is this server's, so this server's port
        // is written (22 would make a later survey take the install for another server's).
        if switch.is_none() && p.spec.builtin.is_some() && p.spec.port.is_none() {
            p.spec.port = state.config.reverse_server_ssh_port.trim().parse::<u16>().ok();
        }
        if switch.is_some() && p.spec.dbclient {
            return Ok(run.fail("survey", "dbclient", "a service run by dbclient cannot be switched from here: re-run the join on the device".into()).await);
        }
        run.report.method = Some(p.method);
        run.report.account = Some(p.account.clone());
        run.report.new_name = Some(new_name(p.method, &names));
        run.report.old = p.old.clone();
        run.step("survey", "done", Some(p.old.join(", "))).await;

        // 2. 經舊連線裝好新服務。/ Install the new service over the current connection.
        let alias = match &switch {
            Some(sw) => {
                let (dest, port, alias) = gateway_route(state, &p.spec.dest, p.spec.port);
                // 網站設定的載體 User-Agent，寫進新的包裝腳本。/ The site's carrier User-Agent, for the new wrapper.
                let user_agent = crate::db::settings::get_solo(&state.db).await.ok().and_then(|s| crate::carriers::device_user_agent(&s.carrier_user_agent));
                let carrier = match sw.transport {
                    "auto" => Some(plan::RouteCarrier { args: format!("--tcp {}:{port} {}", dest.rsplit('@').next().unwrap_or(""), sw.ws_url), carrier_url: sw.carrier_url.clone(), program: crate::api::join::WS_CLIENT.to_string(), user_agent }),
                    "websocket" => Some(plan::RouteCarrier { args: sw.ws_url.clone(), carrier_url: sw.carrier_url.clone(), program: crate::api::join::WS_CLIENT.to_string(), user_agent }),
                    _ => None,
                };
                p.route = Some(plan::Route { dest, port, carrier });
                alias
            }
            None => {
                let host = p.spec.dest.rsplit('@').next().unwrap_or("").to_string();
                crate::scripts::gateway_alias(&host, &p.spec.port.unwrap_or(22).to_string())
            }
        };
        let host_keys = state.gateway.host_public_keys();
        let known = crate::scripts::known_hosts_lines(&alias, &host_keys);
        let mut settings = plan::settings(&p, &names, &alias, !host_keys.is_empty());
        // 哪條通道、哪台 Telepy：伺服器自己知道，跟一鍵加入一樣寫上（不靠舊檔有沒有；沒設公開網址時才沿用舊檔的 SERVER）。
        // Which tunnel and which Telepy: the server knows both, so it writes them as the join does (not only when an older
        // file had them; the older file's SERVER is kept only when no public URL is set).
        settings.push(plan::Setting { key: "TUNNEL_ID", value: tunnel.id.to_string() });
        if let Some(base) = state.config.public_base() {
            settings.push(plan::Setting { key: "SERVER", value: base });
        }
        let Some(replacement) = state.gateway.replace(dev, &id) else {
            return Ok(run.fail("install", "device_offline", "the device went offline".into()).await);
        };
        let conn = match device::connect(state, &p.account, dev).await {
            Ok(c) => c,
            Err(e) => return Ok(run.fail("install", "login_failed", format!("{e:#}")).await),
        };
        // 自動但裝置上沒有任何載體：裝不經載體的（只走 SSH 的 port），不是失敗。/ Automatic with no carrier at all on the
        // device: the carrier-less service (the SSH port only) instead of a failure.
        let plain_ok = switch.as_ref().is_some_and(|s| s.transport == "auto");
        let script = plan::install_script(&p, &names, &settings, if host_keys.is_empty() { "" } else { &known }, plain_ok, fresh.then_some(current.as_str()));
        let installed = exec::run_script(&conn.device, &script, INSTALL_TIMEOUT, MAX_OUTPUT).await;
        let items = match installed {
            Ok(r) => {
                let items = tunnel_service::parse_items(&r.stdout.text);
                if !items.iter().any(|i| i.kind == "done") && !r.stderr.text.trim().is_empty() {
                    run.report.log = Some(r.stderr.text.chars().take(2000).collect());
                }
                items
            }
            Err(e) => vec![Item { kind: "failed".into(), what: "exec".into(), detail: format!("{e:#}") }],
        };
        run.report.install = items.clone();
        if items.iter().any(|i| i.kind == "note" && i.what == "no_carrier") {
            run.report.no_carrier = true;
            run.report.transport = Some("ssh".into());
        }
        if let Some(f) = items.iter().find(|i| i.kind == "failed").or(if items.iter().any(|i| i.kind == "done") { None } else { items.last() }) {
            let detail = format!("{} {}", f.what, f.detail);
            let code = match (f.kind.as_str(), f.what.as_str()) {
                ("failed", "carrier") => "no_carrier",
                ("failed", "proxy") => "proxy_unreadable",
                _ => "install_failed",
            };
            undo(&mut run, &conn, &p, &names).await;
            return Ok(run.fail("install", code, detail).await);
        }
        if !items.iter().any(|i| i.kind == "done") {
            undo(&mut run, &conn, &p, &names).await;
            return Ok(run.fail("install", "install_failed", "the install script stopped early".into()).await);
        }
        run.step("install", "done", run.report.new_name.clone()).await;
        posix_plan = p;
        (Target::Posix { p: &posix_plan, names: &names }, conn, replacement)
    };

    // 3. 新服務連上來，排在現在帶著通道的那個後面（舊的剛好自己斷了，它就直接帶著：一樣算）。只有這次新裝的算（登入名稱帶著新
    // 代號），裝置上別的東西剛好重連上來的不算。/ The new service connects and waits in line behind the one that carries the
    // tunnel (had the older one dropped by itself, it carries already: just as good). Only the service just installed
    // counts (its login name carries the new id), not something else that reconnected.
    let deadline = tokio::time::Instant::now().plus(state.config.standby_wait);
    let candidate = loop {
        let candidate = replacement.candidate();
        if candidate.is_some() || tokio::time::Instant::now() >= deadline {
            break candidate;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let Some(new_conn) = candidate else {
        run.report.log = target.log(&conn).await;
        target.undo(&mut run, &conn).await;
        return Ok(run.fail("standby", "standby_timeout", "the new service did not connect to Telepy".into()).await);
    };
    run.step("standby", "done", None).await;

    // 4. 經它登入一次。/ Log in once through it.
    if let Err(e) = device::connect_through(state, target.account(), dev, Some(new_conn)).await {
        target.undo(&mut run, &conn).await;
        return Ok(run.fail("check", "check_failed", format!("{e:#}")).await);
    }
    run.step("check", "done", None).await;

    // 5. 檢查過的那條接手。/ The connection that was checked takes over.
    if !replacement.promote(new_conn).await {
        target.undo(&mut run, &conn).await;
        return Ok(run.fail("switch", "switch_failed", "the new connection went away before it could take over".into()).await);
    }
    // 拆舊的之前確認：現在帶著這條通道的就是新裝的服務。新的若剛接手就斷了，舊的還排在它後面，通道已經回到它身上（還在線上），
    // 這時把剛裝的拆掉就好。沒有人帶著就什麼都不動。這裡只看：真正不再給舊的機會，是停掉它的前一刻
    // （`tunnel_service::finish_relabel`），中間新連線斷了都還回得去。
    // Before anything older is removed: the connection carrying the tunnel is the new service's. Had it dropped right
    // after taking over, the older one, next in line, carries the tunnel again (it is still up) and only what was just
    // installed is undone. Nobody carrying it: nothing is touched. A look only: the older one stops being eligible at the
    // last moment before it is stopped (`tunnel_service::finish_relabel`), so a drop of the new connection anywhere before
    // that still has somewhere to go.
    match replacement.carrier() {
        Carrier::New => {}
        Carrier::Other => {
            target.undo(&mut run, &conn).await;
            return Ok(run.fail("switch", "switch_failed", "the new service dropped right after taking over; the older one carries the tunnel again".into()).await);
        }
        Carrier::Nobody => {
            return Ok(run.fail("switch", "switch_failed", "the new service dropped right after taking over and nothing was removed; it reconnects by itself, check the device again in a moment".into()).await);
        }
    }
    drop(conn);
    // 共用的連線多半還是經舊服務開的：不再借出去，之後的終端機、檔案都走新的那條（用著的不斷）。/ The pooled connections were made
    // through the older service: they are lent no more, so new terminals and files go through the new one (those in use stay).
    state.pool.service_changed(tunnel.id);
    // 新服務接手了：換連線方式時隧道從這裡起用新的代號，舊的進紀錄；記下它現在怎麼連。
    // The new service took over: a switch makes the tunnel use the new id from here on and records the way in.
    if fresh {
        if let Err(e) = db::device_install::adopt(&state.db, tunnel.id, &id, &tunnel.host_friendly_name, tunnel.user_id).await {
            tracing::warn!(tunnel = tunnel.id, error = %e, "cannot adopt the new install id");
        }
    }
    if let Some(sw) = &switch {
        let way = if run.report.no_carrier { "ssh" } else { sw.transport };
        if let Err(e) = db::tunnels::set_way_in(&state.db, tunnel.id, way).await {
            tracing::warn!(tunnel = tunnel.id, error = %e, "cannot record the new way in");
        }
    }
    run.step("switch", "done", None).await;

    // 6. 經新連線移除舊服務（留下金鑰與新服務）。/ Remove the older service over the new connection.
    let ctx = tunnel_service::Context { install_id: Some(id.clone()), old_install: fresh.then(|| current.clone()), ..tunnel_service::Context::load(state, tunnel).await };
    let through = replacement.candidate().unwrap_or(new_conn);
    let prepared = tunnel_service::prepare_with(state, tunnel, &accounts, Mode::Relabel, &ctx, Some(through)).await;
    let removal = tunnel_service::finish_relabel(tunnel, prepared, &replacement).await;
    // 舊服務沒停掉的話，它還排在新的後面（它還連著，新連線斷了還有它）。/ An older service that was not stopped stays in line
    // behind the new one (it is still connected, and carries the tunnel again should the new connection drop).
    drop(replacement);
    let broken = match (removal.stopped, removal.handed_over) {
        (true, Some(true)) => None,
        (true, _) => Some(CONNECTION_LOST),
        (false, _) => Some(("old_left", "the older connection is still up")),
    };
    let removed_ok = broken.is_none() && !removal.came_back;
    let needs_root: Vec<String> = removal.accounts.iter().flat_map(|a| a.items.iter().filter(|i| i.kind == "needs_root").map(|i| i.detail.clone())).collect();
    run.step("remove", if removed_ok && needs_root.is_empty() { "done" } else { "failed" }, (!needs_root.is_empty()).then(|| needs_root.join("\n"))).await;
    run.report.removal = Some(removal.clone());

    // 7. 再盤點一次記下現在的樣子。/ Survey once more to record the result.
    let left = Afterwards::look(state, tunnel, &survey, |after| target.still_old(after)).await;
    let _ = db::device_install::record_rename(&state.db, tunnel.id, &target.old()).await;
    let unfinished = run.confirm(Gone::Older, broken, removal.came_back, left).await;
    let (kind, verb) = match &switch {
        Some(sw) => ("service_switched", format!("switched to {}, now", if run.report.no_carrier { "the SSH port only (no prebuilt telepy-carrier for the device and no python3 for the automatic way)" } else if sw.transport == "auto" { "automatic (the SSH port first, the web port when it is blocked)" } else if sw.transport == "websocket" { "the web port only" } else { "the SSH port only" })),
        None if update => ("service_renamed", "moved to the settings layout (the way it connects unchanged), now".to_string()),
        None => ("service_renamed", "renamed to".to_string()),
    };
    state
        .gateway
        .event(
            kind,
            None,
            Some(port),
            Some(tunnel.id),
            format!(
                "Device service of {} {verb} {} ({}, as {}) by {by}; was {}{}",
                tunnel.host_friendly_name,
                run.report.new_name.as_deref().unwrap_or("?"),
                target.method(),
                bare_or_quoted(target.run_user()),
                named(&target.old()),
                unfinished.map(|why| format!("; {why}")).unwrap_or_default()
            ),
        )
        .await;
    Ok(run.report)
}

/// 拿掉多出來的那份：這條隧道已經由用代號取名的服務在跑，別的服務（例如刪掉的隧道留下、開機時會跟它搶的 init
/// 腳本）經**現在這條**連線以 relabel 模式移除——金鑰與用代號取名的一切留著，連線不會斷。
/// Remove the extra copies: the tunnel already runs from its install-id service; the others (e.g. a deleted tunnel's
/// init script that would fight it on boot) go over the current connection in relabel mode — the key and everything
/// named after the install id stay, so the connection never drops.
pub async fn tidy(state: &AppState, tunnel: &Tunnel, by: &Actor) -> Result<Report, NotDone> {
    let operation = operation::take(&state.db, tunnel, Kind::Service).await.map_err(NotDone::Refused)?;
    let done = tidy_owned(state, &operation.tunnel, by).await;
    finish(state, operation).await;
    done
}

/// 計畫被擋下時的代碼與說明；看到一半斷了就說斷在哪。/ A refused plan's code and its detail; a look that broke off says
/// where.
fn refusal(b: plan::Blocker, survey: &[AccountResult], what: &str) -> (String, String) {
    let code = serde_json::to_value(b).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let why = match tunnel_service::broke_off(survey) {
        Some(why) if b == plan::Blocker::LookFailed => format!("{why}; nothing was changed, try again"),
        _ => format!("{what}: {code}"),
    };
    (code, why)
}

async fn tidy_owned(state: &AppState, tunnel: &Tunnel, by: &Actor) -> Result<Report, NotDone> {
    if !online(state, tunnel) {
        return Err(NotDone::Offline);
    }
    let accounts = login_accounts(state, tunnel).await.unwrap_or_default();
    if accounts.is_empty() {
        return Err(NotDone::NoAccounts);
    }
    let port = u16::try_from(tunnel.reverse_port).map_err(|_| NotDone::Offline)?;
    let mut run = Run { state, tunnel, report: Report::default() };

    // 1. 重新盤點（不信舊紀錄）。/ Survey afresh.
    let id = match db::device_install::ensure(&state.db, tunnel.id).await {
        Ok(id) => id,
        Err(e) => return Ok(run.fail("survey", "internal", format!("{e:#}")).await),
    };
    let names = Names::new(&id);
    let survey = match survey_and_record(state, tunnel).await {
        Ok(s) => s,
        Err(e) => return Ok(run.fail("survey", "survey_failed", e).await),
    };
    let extra = match plan::tidy_check(&survey, &names) {
        Ok(e) => e,
        Err(b) => {
            let (code, why) = refusal(b, &survey, "nothing to remove automatically");
            return Ok(run.fail("survey", &code, why).await);
        }
    };
    run.report.old = extra.clone();
    run.step("survey", "done", Some(extra.join(", "))).await;

    // 2. 經現在的連線移除（relabel 模式）。/ Remove over the current connection (relabel mode).
    let Some(keep_conn) = state.gateway.forward_conn(port) else {
        return Ok(run.fail("remove", "device_offline", "the device went offline".into()).await);
    };
    let ctx = tunnel_service::Context { install_id: Some(id.clone()), old_install: None, ..tunnel_service::Context::load(state, tunnel).await };
    let prepared = tunnel_service::prepare_with(state, tunnel, &accounts, Mode::Relabel, &ctx, None).await;
    let removal = tunnel_service::finish_tidy(state, tunnel, prepared, keep_conn).await;
    let needs_root: Vec<String> = removal.accounts.iter().flat_map(|a| a.items.iter().filter(|i| i.kind == "needs_root").map(|i| i.detail.clone())).collect();
    let broken = (removal.kept != Some(true)).then_some(CONNECTION_LOST);
    run.step("remove", if broken.is_none() && needs_root.is_empty() { "done" } else { "failed" }, (!needs_root.is_empty()).then(|| needs_root.join("\n"))).await;
    run.report.removal = Some(removal.clone());

    // 3. 再盤點，確認多出來的不見了、隧道還在自己的服務上。/ Survey again: the extras are gone, the tunnel still on its own service.
    let left = Afterwards::look(state, tunnel, &survey, |after| plan::other_services(&plan::parts(after, &names))).await;
    let what = format!("the extra device service of {}: {}", tunnel.host_friendly_name, named(&extra));
    let (kind, line) = match run.confirm(Gone::Extra, broken, removal.came_back, left).await {
        None => ("service_extra_removed", format!("{by} removed {what}")),
        Some(why) => ("service_extra_unfinished", format!("{by} asked Telepy to remove {what}; {why}")),
    };
    state.gateway.event(kind, None, Some(port), Some(tunnel.id), line).await;
    Ok(run.report)
}

/// 裝置上的東西，每一個都照它在裝置上的名字。/ What is on the device, each by the name it has there.
fn named(found: &[String]) -> String {
    listed(&found.iter().map(|name| bare_or_quoted(name)).collect::<Vec<_>>(), 20)
}

const CONNECTION_LOST: (&str, &str) = ("connection_lost", "the tunnel's connection dropped on the way");

/// 拆掉的是什麼。畫面上的話不一樣：多出來的那份沒有「新的服務」可說。/ What was taken down. The page has other words for each: with an extra copy there is no "new service" to speak of.
#[derive(Debug, Clone, Copy)]
enum Gone {
    /// 換上新服務之後，舊的。/ The older service, after a new one took over.
    Older,
    /// 多出來的那份。/ An extra copy.
    Extra,
}

/// 拆掉東西之後，再看一次看到的。/ What another look saw after something was taken down.
struct Afterwards {
    /// 還在的。/ What is still there.
    still: Vec<String>,
    /// 沒看成，或有帳號這次看不到了：上面還有沒有東西，不知道。/ The look failed, or an account cannot be seen this time: whether anything is left there is not known.
    unseen: Option<String>,
}

impl Afterwards {
    /// `before` = 拆之前看到的；`still` 從新的盤點裡挑出還在的。/ `before` = what was seen before it was taken down; `still` picks what is left out of the new survey.
    async fn look(state: &AppState, tunnel: &Tunnel, before: &[AccountResult], still: impl FnOnce(&[AccountResult]) -> Vec<String>) -> Self {
        match survey_and_record(state, tunnel).await {
            Ok(after) => Afterwards { still: still(&after), unseen: tunnel_service::lost_sight(before, &after) },
            Err(why) => Afterwards { still: Vec::new(), unseen: Some(why) },
        }
    }
}

/// 拆掉東西之後，還有什麼不是該有的樣子：畫面用的代碼，和寫進日誌的話；都好了 = `None`。`broken` = 拆的時候就知道的，`left` = 之後再看一次看到的。
/// 沒看到的就說沒看到，不說它不在了。不只一件時都說，代碼是第一件的。
/// What is not as it should be after something was taken down: the page's code, and the words for the log; `None` when all is well. `broken` = known
/// from taking it down, `left` = what another look saw. What could not be seen is said to be so, not to be gone. With more than one, all are told and
/// the code is the first one's.
fn unfinished(gone: Gone, broken: Option<(&'static str, &str)>, came_back: bool, left: &Afterwards) -> Option<(&'static str, String)> {
    let (still_there, starts_again) = match gone {
        Gone::Older => ("old_left", "old_came_back"),
        Gone::Extra => ("extra_left", "extra_came_back"),
    };
    let restarted = came_back.then(|| (starts_again, "something on the device starts it again".to_string()));
    let still = (!left.still.is_empty()).then(|| (still_there, format!("still on the device: {}", named(&left.still))));
    let unseen = left.unseen.as_ref().map(|why| ("survey_failed", format!("Telepy could not look at the device afterwards ({})", quoted_answer(why))));
    let all: Vec<_> = [broken.map(|(code, why)| (code, why.to_string())), restarted, still, unseen].into_iter().flatten().collect();
    let code = all.first()?.0;
    Some((code, all.into_iter().map(|(_, why)| why).collect::<Vec<_>>().join("; ")))
}

/// 這個安裝是不是新格式（值都在設定檔、服務只跑啟動腳本）：移除腳本在盤點時看到設定檔有 `FORMAT=` 就回報
/// `note layout "settings <代號>"`。沒盤點過 = 不知道，當成較早的格式。
/// Whether this install is in the settings layout (every value in the settings file, the service only starts the
/// launcher): the removal script reports `note layout "settings <id>"` in a survey when the file has a `FORMAT=`
/// line. Never surveyed = unknown, taken for the earlier layout.
fn in_settings_layout(accounts: &[AccountResult], install_id: &str) -> bool {
    let want = format!("settings {install_id}");
    accounts.iter().any(|a| a.items.iter().any(|i| i.kind == "note" && i.what == "layout" && i.detail == want))
}

/// 上次盤點看到這條通道的服務在哪一層：`system`（systemd 系統 unit、LaunchDaemon、init.d：要用 sudo 重新加入）、
/// `user`（systemd --user、LaunchAgent、迴圈），兩種都有算 `system`（重新加入要 root 才收得乾淨），沒看到 = None。
/// The level of this tunnel's service at the last survey: `system` (a system unit, a LaunchDaemon, an init script:
/// rejoin with sudo), `user` (systemd --user, a LaunchAgent, a loop); both count as `system` (only root can clear them
/// up); nothing seen = None.
pub fn install_level(row: Option<&db::device_install::Row>) -> Option<&'static str> {
    let row = row?;
    let names = Names::new(&row.install_id);
    let mut level = None;
    for item in stored(row).iter().flat_map(|a| a.items.iter()).filter(|i| i.kind == "found" && names.owns(&i.detail)) {
        let found = match item.what.as_str() {
            // 盤點的 `systemd` 只來自系統的 unit 目錄（/etc、/lib、/usr/lib）；使用者的是 `systemd-user`。
            // The survey's `systemd` comes from the system unit folders only; a user's is `systemd-user`.
            "systemd" | "initd" => "system",
            "launchd" if item.detail.starts_with("/Library/LaunchDaemons/") => "system",
            "systemd-user" | "launchd" | "loop" | "cron" => "user",
            // Windows：排程工作（加入時是管理員才建）、服務、HKLM 的 Run 值 = 系統層；HKCU 的 Run 值、啟動資料夾 = 使用者。
            // Windows: a scheduled task (a join makes one only when elevated), a service, an HKLM Run value = system;
            // an HKCU Run value or a Startup item = user.
            "task" | "service" => "system",
            "run-key" if item.detail.starts_with("HKLM:") => "system",
            "run-key" | "startup" => "user",
            _ => continue,
        };
        if found == "system" {
            return Some("system");
        }
        level = Some(found);
    }
    level
}

/// 重新加入這條通道要用哪一種特別的指令：`docker` / `compose` / `windows` / `openwrt`，其他 = None（一般的 sh 指令）。
/// 這是唯一回答「哪一種」的地方（重新加入的回答與 `GET …/device-install` 的 `service` 都是它）。依序問三件事：
/// 1. 上次是加入成容器嗎（加入腳本回報的 `init`）；
/// 2. 它的服務是 Windows 的嗎：用手上最有力的那一項證據：現在裝置上裝的是什麼（盤點）→ 上次怎麼加入的（`shell`）→ 這台
///    裝置是什麼（每天一次的裝置資訊）。前一項有說法，後一項就不問：用 sh 加入的通道，裝置資訊寫 Windows 也還是 sh；
/// 3. 是 OpenWrt 路由器嗎（加入時回報的 `os`，或裝置資訊的）。
///
/// Which special command a rejoin of this tunnel needs: `docker` / `compose` / `windows` / `openwrt`, else None (the
/// usual sh one). The one place that answers "which kind" (the rejoin answer's `service` and the one in
/// `GET …/device-install`). Three questions in order:
/// 1. was it last joined as a container (the join script's `init`);
/// 2. is its service a Windows one, from the strongest evidence there is: what is installed on the device now (the
///    survey) → how it was joined (`shell`) → what the device is (the daily device facts). A later one is asked only
///    when the one before says nothing: a tunnel joined with sh stays sh on a device whose facts say Windows;
/// 3. is it an OpenWrt router (the `os` its join reported, or the device facts').
pub fn rejoin_service(row: Option<&db::device_install::Row>, device_facts: Option<&str>) -> Option<&'static str> {
    let read = |facts: Option<&str>| facts.and_then(|f| serde_json::from_str::<serde_json::Value>(f).ok()).unwrap_or_default();
    let (joined, device) = (read(row.and_then(|r| r.join_facts.as_deref())), read(device_facts));
    let fact = |k: &str| joined.get(k).and_then(serde_json::Value::as_str).unwrap_or_default();
    // 這幾欄裡有沒有哪一個字（不分大小寫）。/ Whether one of these fields holds one of the words, whatever the case.
    let says = |facts: &serde_json::Value, keys: &[&str], words: &[&str]| {
        let values = keys.iter().filter_map(|k| facts.get(*k).and_then(serde_json::Value::as_str)).map(str::to_ascii_lowercase);
        values.into_iter().any(|v| words.iter().any(|w| v.contains(w)))
    };
    if let Some(container) = ["docker", "compose"].into_iter().find(|k| fact("init") == *k) {
        return Some(container);
    }
    let seen: Vec<_> = row.map(stored).unwrap_or_default().iter().filter(|a| a.error.is_none()).filter_map(|a| a.platform).collect();
    let windows = if !seen.is_empty() {
        seen.iter().all(|p| *p == crate::tunnel_service::Platform::Windows)
    } else if joined.as_object().is_some_and(|o| !o.is_empty()) {
        // PowerShell 的加入腳本一定回報 `shell`。/ The PowerShell join script always reports its `shell`.
        fact("shell").contains("PowerShell")
    } else {
        says(&device, &["os", "kernel"], &["windows"])
    };
    if windows {
        return Some("windows");
    }
    (says(&joined, &["os"], &["openwrt", "lede"]) || says(&device, &["os"], &["openwrt", "lede"])).then_some("openwrt")
}

/// 同上，看資料庫裡記的那次盤點。/ The same, from the stored survey.
pub fn settings_layout(survey: Option<&str>, install_id: &str) -> bool {
    settings_launcher(survey, install_id).is_some()
}

/// 新格式安裝的啟動腳本在裝置上的路徑（盤點回報的設定檔旁邊那支；加入時用 `--ssh-dir` 的不在 `~/.ssh`）。不是新格式、
/// 或沒盤點過 = None。/ The path of a settings-layout install's launcher on the device (next to the settings file the
/// survey reported; not in `~/.ssh` after a join with `--ssh-dir`). None when it is not that layout, or never surveyed.
pub fn settings_launcher(survey: Option<&str>, install_id: &str) -> Option<String> {
    let accounts = survey.and_then(|s| serde_json::from_str::<Vec<AccountResult>>(s).ok())?;
    let want = format!("settings {install_id}");
    let file = format!("/telepy-{install_id}.install");
    accounts.iter().find_map(|a| {
        a.items.iter().any(|i| i.kind == "note" && i.what == "layout" && i.detail == want).then_some(())?;
        a.items.iter().find(|i| i.kind == "found" && i.what == "record" && i.detail.ends_with(&file)).and_then(|i| i.detail.strip_suffix(".install")).map(|base| format!("{base}.sh"))
    })
}

/// 換上的新服務是哪一種：POSIX 的計畫，或 Windows 的開機工作排程。交接之後的步驟（復原、看為什麼沒連上、舊的還在不在、
/// 事件的說法）照它分。
/// What the new service is: a POSIX plan, or a Windows boot task. The steps after the install (undo, why it did not
/// connect, whether the old one is still there, the event's words) go by it.
enum Target<'a> {
    Posix { p: &'a plan::Plan, names: &'a Names },
    Windows { plan: &'a windows::WinPlan, new_id: &'a str },
}

impl Target<'_> {
    async fn undo(&self, run: &mut Run<'_>, conn: &device::DeviceConn) {
        match self {
            Target::Posix { p, names } => undo(run, conn, p, names).await,
            Target::Windows { new_id, .. } => {
                let items = match tunnel_service::run_powershell(&conn.device, &windows::undo_script(new_id), INSTALL_TIMEOUT, MAX_OUTPUT).await {
                    Ok(r) => tunnel_service::parse_items(&r.stdout.text),
                    Err(e) => vec![Item { kind: "failed".into(), what: "undo".into(), detail: format!("{e:#}") }],
                };
                run.report.undo = Some(items);
            }
        }
    }

    /// 新服務沒連上來時的線索。Windows：ssh 自己的 log（`-E`，每次啟動前清掉，所以只有這一次的）。
    /// Why the new service did not connect. Windows: ssh's own log (`-E`, emptied before each start: this run's only).
    async fn log(&self, conn: &device::DeviceConn) -> Option<String> {
        match self {
            Target::Posix { p, names } => service_log(conn, p, names).await,
            Target::Windows { new_id, .. } => {
                let script = format!("Get-Content -LiteralPath (Join-Path $env:USERPROFILE '.ssh\\telepy-{new_id}.log') -Tail 15 -ErrorAction SilentlyContinue");
                let r = tunnel_service::run_powershell(&conn.device, &script, Duration::from_secs(25), 16 * 1024).await.ok()?;
                let text = r.stdout.text.trim().to_string();
                (!text.is_empty()).then_some(text)
            }
        }
    }

    fn old(&self) -> Vec<String> {
        match self {
            Target::Posix { p, .. } => p.old.clone(),
            Target::Windows { plan, .. } => vec![windows::task_name(&plan.old_id)],
        }
    }

    fn method(&self) -> &'static str {
        match self {
            Target::Posix { p, .. } => p.method.as_str(),
            Target::Windows { .. } => "scheduled task",
        }
    }

    fn account(&self) -> &str {
        match self {
            Target::Posix { p, .. } => &p.account,
            Target::Windows { plan, .. } => &plan.account,
        }
    }

    fn run_user(&self) -> &str {
        match self {
            Target::Posix { p, .. } => &p.run_user,
            Target::Windows { plan, .. } => &plan.account,
        }
    }

    /// 新的盤點裡還有舊服務的哪些東西。Windows：還提到舊代號的工作排程、啟動腳本、程序或 carrier。
    /// What of the older service the new survey still shows. Windows: a task, launcher, process or carrier naming the
    /// old id.
    fn still_old(&self, after: &[tunnel_service::AccountResult]) -> Vec<String> {
        match self {
            Target::Posix { names, .. } => plan::other_services(&plan::parts(after, names)),
            Target::Windows { plan, .. } => {
                let needle = format!("telepy-{}", plan.old_id);
                let mut still: Vec<String> = after
                    .iter()
                    .flat_map(|a| a.items.iter())
                    .filter(|i| i.kind == "found" && i.detail.to_ascii_lowercase().contains(&needle))
                    .map(|i| format!("{} {}", i.what, i.detail))
                    .collect();
                still.sort();
                still.dedup();
                still
            }
        }
    }
}

/// Windows 換連線方式的安裝：經舊連線以跑通道的那個帳號登入，裝好新的開機工作排程並啟動（`windows::install_script`），
/// 失敗就把剛裝的拆掉。回傳（這次的連線、開著的更換）；失敗 = （步驟、代碼、說明）。
/// The Windows switch's install: log in over the old connection as the account running the tunnel, install and start
/// the new boot task (`windows::install_script`), and undo it on a failure. Returns (this connection, the
/// replacement under way); a failure = (step, code, detail).
async fn install_windows(run: &mut Run<'_>, sw: &Switch, w: &windows::WinPlan, id: &str) -> Result<(device::DeviceConn, crate::gateway::Replacement), (&'static str, String, String)> {
    let (state, tunnel) = (run.state, run.tunnel);
    run.report.account = Some(w.account.clone());
    run.report.new_name = Some(windows::task_name(id));
    run.report.old = vec![windows::task_name(&w.old_id)];
    run.step("survey", "done", Some(run.report.old.join(", "))).await;
    let (dest, gw_port, alias) = gateway_route(state, "", None);
    let gw_host = dest.rsplit('@').next().unwrap_or("").to_string();
    if gw_host.is_empty() {
        return Err(("install", "install_failed".into(), "Telepy does not know its SSH host name: set SERVER_DOMAIN (or the SSH host in the site settings) first".into()));
    }
    let host_keys = state.gateway.host_public_keys();
    if host_keys.is_empty() {
        return Err(("install", "install_failed".into(), "Telepy publishes no host key for its gateway, so the new service could not tell it from anything else".into()));
    }
    let carrier_ua = crate::db::settings::get_solo(&state.db).await.ok().and_then(|s| crate::carriers::device_user_agent(&s.carrier_user_agent)).unwrap_or_default();
    let values = windows::SwitchValues {
        old: w.old_id.clone(),
        new: id.to_string(),
        transport: sw.transport.to_string(),
        ws_url: sw.ws_url.clone(),
        tcp: format!("{gw_host}:{gw_port}"),
        gw_host,
        gw_port,
        gw_user: state.config.gateway_user.clone(),
        known_hosts: crate::scripts::known_hosts_lines(&alias, &host_keys),
        alias,
        carrier_ua,
        tunnel_name: tunnel.host_friendly_name.clone(),
        telepy_url: sw.carrier_url.trim_end_matches("/api/join/carrier").to_string(),
    };
    let dev = crate::ports::Device::of(tunnel);
    let Some(replacement) = state.gateway.replace(dev, id) else {
        return Err(("install", "device_offline".into(), "the device went offline".into()));
    };
    let conn = match device::connect(state, &w.account, dev).await {
        Ok(c) => c,
        Err(e) => return Err(("install", "login_failed".into(), format!("{e:#}"))),
    };
    let items = match tunnel_service::run_powershell(&conn.device, &windows::install_script(&values), WINDOWS_INSTALL_TIMEOUT, MAX_OUTPUT).await {
        Ok(r) => {
            let items = tunnel_service::parse_items(&r.stdout.text);
            if !items.iter().any(|i| i.kind == "done") && !r.stderr.text.trim().is_empty() {
                run.report.log = Some(r.stderr.text.chars().take(2000).collect());
            }
            items
        }
        Err(e) => vec![Item { kind: "failed".into(), what: "exec".into(), detail: format!("{e:#}") }],
    };
    run.report.install = items.clone();
    if items.iter().any(|i| i.kind == "note" && i.what == "no_carrier") {
        run.report.no_carrier = true;
        run.report.transport = Some("ssh".into());
    }
    let target = Target::Windows { plan: w, new_id: id };
    if let Some(f) = items.iter().find(|i| i.kind == "failed").or(if items.iter().any(|i| i.kind == "done") { None } else { items.last() }) {
        let detail = format!("{} {}", f.what, f.detail);
        let code = if f.kind == "failed" && f.what == "carrier" { "no_carrier" } else { "install_failed" };
        target.undo(run, &conn).await;
        return Err(("install", code.into(), detail));
    }
    if !items.iter().any(|i| i.kind == "done") {
        target.undo(run, &conn).await;
        return Err(("install", "install_failed".into(), "the install script stopped early".into()));
    }
    run.step("install", "done", run.report.new_name.clone()).await;
    Ok((conn, replacement))
}

/// 新服務沒成：經舊連線把剛裝的拆掉（舊服務沒動過）。/ Undo the new service over the old connection.
async fn undo(run: &mut Run<'_>, conn: &device::DeviceConn, p: &plan::Plan, names: &Names) {
    let script = plan::undo_script(p, names);
    let items = match exec::run_script(&conn.device, &script, INSTALL_TIMEOUT, MAX_OUTPUT).await {
        Ok(r) => tunnel_service::parse_items(&r.stdout.text),
        Err(e) => vec![Item { kind: "failed".into(), what: "undo".into(), detail: format!("{e:#}") }],
    };
    run.report.undo = Some(items);
}

/// 新服務沒連上來時給人看為什麼：systemd / procd 讀系統自己的 log；迴圈與 launchd 在裝置上不留 log，所以迴圈把同一道
/// 指令在前景試跑一次（`plan::try_once_script`），launchd 讀工作的狀態與上次結束碼。
/// Why the new service did not connect: the system's own log for systemd / procd; a loop and launchd keep no log on
/// the device, so a loop's command is run once in the foreground (`plan::try_once_script`) and launchd reports the
/// job's state and last exit code.
async fn service_log(conn: &device::DeviceConn, p: &plan::Plan, names: &Names) -> Option<String> {
    let sudo = if p.sudo { "sudo -n " } else { "" };
    let cmd = match p.method {
        plan::Method::Systemd => format!("{sudo}journalctl -u {} -n 15 --no-pager 2>&1", names.unit()),
        plan::Method::SystemdUser => format!("journalctl --user -u {} -n 15 --no-pager 2>&1", names.unit()),
        plan::Method::LaunchdDaemon => format!("{sudo}launchctl print system/{} 2>&1 | grep -E '^[[:space:]]*(state|runs|last exit code) = '", names.launchd_label()),
        plan::Method::LaunchdAgent => format!("{{ launchctl print gui/$(id -u)/{l} 2>/dev/null || launchctl print user/$(id -u)/{l} 2>&1; }} | grep -E '^[[:space:]]*(state|runs|last exit code) = '", l = names.launchd_label()),
        plan::Method::Loop => plan::try_once_script(p, names)?,
        plan::Method::Procd => format!("{sudo}logread -e {} 2>&1 | tail -n 15", names.base()),
    };
    let r = exec::run(&conn.device, &cmd, Duration::from_secs(25), 16 * 1024).await.ok()?;
    let text = r.stdout.text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------- 裝置上的載體 / the device's carrier

/// 探查與換檔各自最多等多久（換檔要送幾 MB 過隧道）。/ How long the probe and the swap may take (the swap sends MBs).
const CARRIER_PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const CARRIER_SWAP_TIMEOUT: Duration = Duration::from_secs(180);
/// 自動檢查的間隔。/ How often the automatic check runs per device.
pub const CARRIER_EVERY_HOURS: i64 = 24;

/// 載體檢查 / 更新的結果（存進 DB、放進 view）。`state`：current = 已經是最新、updated = 剛換上、failed = 換的時候出錯
/// （原本那份沒動）、skipped = 不能 / 不該動（`skip` 說為什麼）。
/// A carrier check / update (stored, and part of the view). `state`: current, updated, failed (the old file stays),
/// skipped (`skip` says why).
#[derive(Debug, Clone, Serialize)]
pub struct CarrierResult {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<carrier::Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// 裝置上現在的版本（換上之後就是新的）。/ The version on the device now (the new one after an update).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 換之前的版本。/ The version before an update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<carrier::Skip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

impl CarrierResult {
    fn new(state: &'static str) -> Self {
        CarrierResult { state, kind: None, file: None, version: None, previous: None, skip: None, error: None, by: None }
    }
}

/// 檢查裝置上的載體，比伺服器的舊就換上新的（手動的「立刻更新」與每天的自動檢查都走這裡）。結果記進 DB、通知管理的人；
/// 換了或換失敗都留一筆事件。`by` = 誰按的（自動 = None）。
/// Check the device's carrier and replace it when the server's is newer (the manual "update now" and the daily check
/// both come here). The result is stored and the managers told; an update or a failed one leaves an event. `by` = who
/// asked (None = automatic).
pub async fn carrier_check(state: &AppState, tunnel: &Tunnel, by: Option<&Actor>) -> Result<CarrierResult, NotDone> {
    let kind = if by.is_some() { Kind::Service } else { Kind::Upkeep };
    let operation = operation::take(&state.db, tunnel, kind).await.map_err(NotDone::Refused)?;
    let done = carrier_owned(state, &operation.tunnel, by).await;
    finish(state, operation).await;
    done
}

async fn carrier_owned(state: &AppState, tunnel: &Tunnel, by: Option<&Actor>) -> Result<CarrierResult, NotDone> {
    if !online(state, tunnel) {
        return Err(NotDone::Offline);
    }
    let mut result = carrier_run(state, tunnel).await;
    // 頁面上只寫名字；從哪裡來的在日誌裡。/ The page shows the name; by what way in is in the log.
    result.by = by.and_then(Actor::name).map(str::to_string);
    if matches!(result.state, "updated" | "failed") {
        let (kind, msg) = if result.state == "updated" {
            let version = |v: &Option<String>, none: &str| v.as_deref().map_or_else(|| none.to_string(), bare_or_quoted);
            let file = result.file.as_deref().map_or_else(|| "?".to_string(), path_or_quoted);
            ("carrier_updated", format!("Carrier of {} updated from {} to {} ({file}){}", tunnel.host_friendly_name, version(&result.previous, "?"), version(&result.version, "the server's copy"), by.map(|b| format!(" by {b}")).unwrap_or_default()))
        } else {
            let asked = by.map(|b| format!(" (asked for by {b})")).unwrap_or_default();
            ("carrier_update_failed", format!("Carrier of {} not updated{asked}: {}; the old one stays", tunnel.host_friendly_name, quoted_answer(result.error.as_deref().unwrap_or("?"))))
        };
        state.gateway.event(kind, None, Some(tunnel.reverse_port as u16), Some(tunnel.id), msg).await;
    }
    let _ = db::device_install::record_carrier(&state.db, tunnel.id, &serde_json::to_string(&result).unwrap_or_default()).await;
    Ok(result)
}

async fn carrier_run(state: &AppState, tunnel: &Tunnel) -> CarrierResult {
    let skipped = |s: carrier::Skip| CarrierResult { skip: Some(s), ..CarrierResult::new("skipped") };
    let failed = |e: String| CarrierResult { error: Some(e), ..CarrierResult::new("failed") };
    // 看盤點：沒有就先盤點一次。/ From the survey; survey first when there is none.
    let row = db::device_install::get(&state.db, tunnel.id).await.ok().flatten();
    let mut survey = row.as_ref().map(stored).unwrap_or_default();
    if survey.is_empty() {
        match survey_and_record(state, tunnel).await {
            Ok(s) => survey = s,
            Err(e) => return skipped(if e.ends_with(TRY_AGAIN) { carrier::Skip::LookFailed } else { carrier::Skip::NotSurveyed }),
        }
    }
    let install_id = row.as_ref().map(|r| r.install_id.clone()).unwrap_or_default();
    let loc = match carrier::locate(&survey, &install_id) {
        Ok(l) => l,
        Err(s) => return skipped(s),
    };
    let conn = match device::connect(state, &loc.account, crate::ports::Device::of(tunnel)).await {
        Ok(c) => c,
        Err(e) => return failed(format!("login as {}: {e:#}", loc.account)),
    };
    let probe_script = if loc.windows { carrier::probe_script_windows(&loc.hint) } else { carrier::probe_script(&loc) };
    let probe = match exec::run(&conn.device, &carrier::command_for(&loc, &probe_script), CARRIER_PROBE_TIMEOUT, MAX_OUTPUT).await {
        Ok(r) => carrier::parse_probe(&tunnel_service::parse_items(&r.stdout.text)),
        Err(e) => return failed(format!("looking at the carrier: {e:#}")),
    };
    let base = |state: &'static str| CarrierResult { kind: probe.kind, file: Some(probe.file.clone()).filter(|f| !f.is_empty()), version: probe.version.clone(), ..CarrierResult::new(state) };
    let target = crate::carriers::target_for(&probe.os, &probe.machine);
    let cached = match (probe.kind, target) {
        (Some(carrier::Kind::Binary), Some(t)) => crate::carriers::for_a_device(state, t, "to update the one on a device").await.ok(),
        _ => None,
    };
    let python_sha = crate::carriers::sha256_hex(crate::api::join::WS_CLIENT.as_bytes());
    let decision = carrier::decide(&probe, cached.as_ref().map(|c| (c.sha256.as_str(), c.version.as_deref())), &python_sha);
    let version = match decision {
        carrier::Decision::Current => return base("current"),
        carrier::Decision::Skip(s) => return CarrierResult { skip: Some(s), ..base("skipped") },
        carrier::Decision::Update { version } => version,
    };
    let Some(kind) = probe.kind else { return skipped(carrier::Skip::NoCarrier) };
    let (bytes, sha) = match (kind, &cached) {
        (carrier::Kind::Binary, Some(c)) => match tokio::fs::read(&c.path).await {
            Ok(b) => (b, c.sha256.clone()),
            Err(e) => return CarrierResult { error: Some(format!("reading the server's copy: {e}")), ..base("failed") },
        },
        (carrier::Kind::Binary, None) => return CarrierResult { skip: Some(carrier::Skip::NotCached), ..base("skipped") },
        (carrier::Kind::Python, _) => (crate::api::join::WS_CLIENT.as_bytes().to_vec(), python_sha),
    };
    let script = match (loc.windows, version.as_deref()) {
        (true, Some(v)) => carrier::swap_script_windows(&probe.file, &sha, v, bytes.len()),
        // Windows 只有 binary，而且只在知道版本時換。/ Windows has the binary only, replaced only with a known version.
        (true, None) => return CarrierResult { skip: Some(carrier::Skip::Unknown), ..base("skipped") },
        (false, _) => carrier::swap_script(&probe.file, kind, &sha, version.as_deref()),
    };
    let out = match exec::run_with_input(&conn.device, &carrier::command_for(&loc, &script), &bytes, CARRIER_SWAP_TIMEOUT, MAX_OUTPUT).await {
        Ok(r) => tunnel_service::parse_items(&r.stdout.text),
        Err(e) => return CarrierResult { error: Some(format!("sending the new carrier: {e:#}")), ..base("failed") },
    };
    if out.iter().any(|i| i.kind == "updated") {
        CarrierResult { previous: probe.version.clone(), version: version.or(probe.version.clone()), ..base("updated") }
    } else {
        let why = out.iter().find(|i| i.kind == "failed").map(|i| format!("{} {}", i.what, i.detail).trim().to_string()).unwrap_or_else(|| "no answer from the device".into());
        CarrierResult { error: Some(why), ..base("failed") }
    }
}

/// 每天那一趟：網站設定開著、裝置在線、上次檢查超過一天才跑。/ The daily pass: when the site setting is on, the device
/// is online and the last check is more than a day old.
pub async fn carrier_if_due(state: &AppState, tunnel: &Tunnel) {
    let on = db::settings::get_solo(&state.db).await.map(|s| s.carrier_device_update).unwrap_or(true);
    if !on || !online(state, tunnel) {
        return;
    }
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::hours(CARRIER_EVERY_HOURS)));
    if db::device_install::carrier_due(&state.db, tunnel.id, &since).await.unwrap_or(false) {
        if let Err(e) = carrier_check(state, tunnel, None).await {
            tracing::debug!(tunnel = tunnel.id, error = ?e, "carrier check skipped");
        }
    }
}

#[cfg(test)]
mod level_tests {
    use super::*;

    fn row(items: &[(&str, &str)]) -> db::device_install::Row {
        let items: Vec<Value> = items.iter().map(|(what, detail)| json!({ "kind": "found", "what": what, "detail": detail })).collect();
        let survey = json!([{ "account": "pi", "platform": "posix", "os": "Linux", "items": items, "error": null }]).to_string();
        db::device_install::Row {
            tunnel_id: 1,
            install_id: "k7m2q9xd".into(),
            created_at: String::new(),
            survey: Some(survey),
            surveyed_at: Some(String::new()),
            survey_error: None,
            renamed_at: None,
            renamed_from: None,
            join_facts: None,
            join_facts_at: None,
            carrier: None,
            carrier_checked_at: None,
        }
    }

    /// 重新加入要不要 sudo：看這個安裝自己的服務在哪一層；別人的（別的代號）不算，兩層都有算系統層。
    /// Whether a rejoin needs sudo: the level of this install's own service; another id's does not count, both = system.
    #[test]
    fn the_install_level_comes_from_its_own_service() {
        assert_eq!(install_level(None), None);
        assert_eq!(install_level(Some(&row(&[]))), None);
        assert_eq!(install_level(Some(&row(&[("systemd", "/etc/systemd/system/telepy-k7m2q9xd.service")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("launchd", "/Library/LaunchDaemons/com.telepy.tunnel.k7m2q9xd.plist")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("initd", "/etc/init.d/telepy-k7m2q9xd")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("launchd", "/Users/pi/Library/LaunchAgents/com.telepy.tunnel.k7m2q9xd.plist")]))), Some("user"));
        assert_eq!(install_level(Some(&row(&[("systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service")]))), Some("user"));
        assert_eq!(install_level(Some(&row(&[("systemd", "/lib/systemd/system/telepy-k7m2q9xd.service")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("launcher", "/home/pi/.ssh/telepy-k7m2q9xd.sh")]))), None, "a launcher says nothing about the level");
        assert_eq!(install_level(Some(&row(&[("cron", "@reboot /bin/sh '/home/pi/.ssh/telepy-k7m2q9xd.sh'"), ("loop", "/home/pi/.ssh/telepy-k7m2q9xd.sh")]))), Some("user"));
        assert_eq!(install_level(Some(&row(&[("loop", "/home/pi/.ssh/telepy-k7m2q9xd.sh"), ("systemd", "/etc/systemd/system/telepy-k7m2q9xd.service")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("systemd", "/etc/systemd/system/telepy-otherid1.service")]))), None, "another install's");
        // Windows：管理員加入的開機工作 = 系統層；HKCU 的 Run 值 = 使用者。/ Windows: an elevated join's boot task =
        // system; an HKCU Run value = user.
        assert_eq!(install_level(Some(&row(&[("task", r"\Telepy\telepy-k7m2q9xd"), ("loop", r"123 powershell.exe -File C:\Users\a\.ssh\telepy-k7m2q9xd.ps1")]))), Some("system"));
        assert_eq!(install_level(Some(&row(&[("run-key", r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel k7m2q9xd")]))), Some("user"));
    }

    /// 重新加入給哪一種指令：最有力的那一項證據說了算（盤點 → 加入時回報的 → 裝置資訊），前一項有說法就不問後一項。
    /// Which kind of command a rejoin gets: the strongest evidence there is decides (the survey → what the join
    /// reported → the device facts), and a later one is asked only when the one before says nothing.
    #[test]
    fn the_rejoin_kind_comes_from_the_strongest_evidence_there_is() {
        let with = |survey: Option<&str>, joined: Option<&str>| {
            let accounts = survey.map(|platform| json!([{ "account": "u", "platform": platform, "os": null, "items": [], "error": null }]).to_string());
            db::device_install::Row { survey: accounts, join_facts: joined.map(str::to_string), ..row(&[]) }
        };
        const WINDOWS: &str = r#"{"os": "Microsoft Windows 11 Pro 10.0.26100", "kernel": "Windows 10.0.26100"}"#;
        const ROUTER: &str = r#"{"os": "OpenWrt 23.05.5", "kernel": "Linux 5.15.167"}"#;
        const LINUX: &str = r#"{"os": "Debian GNU/Linux 12 (bookworm)", "kernel": "Linux 6.1.0"}"#;
        for (what, survey, joined, device, kind) in [
            ("nothing known", None, None, None, None),
            ("a Linux device", None, None, Some(LINUX), None),
            // 精靈裝的、沒盤點過的 Windows：只有每天那一次的裝置資訊知道。/ Installed by the wizard and never surveyed:
            // only the daily facts know.
            ("Windows by its facts alone", None, None, Some(WINDOWS), Some("windows")),
            ("Windows by its kernel alone", None, None, Some(r#"{"kernel": "Windows 10.0.26100"}"#), Some("windows")),
            ("a router by its facts alone", None, None, Some(ROUTER), Some("openwrt")),
            ("joined with PowerShell", None, Some(r#"{"shell": "PowerShell 7.4.6"}"#), None, Some("windows")),
            ("joined with sh on a device whose facts say Windows", None, Some(r#"{"shell": "bash 5.2", "init": "loop"}"#), Some(WINDOWS), None),
            ("joined without saying its shell", None, Some(r#"{"init": "systemd"}"#), Some(WINDOWS), None),
            ("a router by what its join said", None, Some(r#"{"os": "OpenWrt 23.05.5", "init": "procd"}"#), None, Some("openwrt")),
            ("the survey saw Windows", Some("windows"), Some(r#"{"shell": "bash 5.2"}"#), Some(LINUX), Some("windows")),
            ("the survey saw a POSIX account", Some("posix"), Some(r#"{"shell": "PowerShell 7.4.6"}"#), Some(WINDOWS), None),
            ("the survey saw a POSIX account on a router", Some("posix"), None, Some(ROUTER), Some("openwrt")),
            ("a container comes first", Some("posix"), Some(r#"{"init": "docker", "os": "OpenWrt 23.05.5"}"#), Some(WINDOWS), Some("docker")),
            ("a compose container", None, Some(r#"{"init": "compose"}"#), None, Some("compose")),
            ("facts that are not JSON", None, Some("{"), Some("windows"), None),
            ("a Mac", None, None, Some(r#"{"os": "macOS 15.1", "kernel": "Darwin 24.1.0"}"#), None),
            ("device facts with nothing in them", None, None, Some("{}"), None),
        ] {
            assert_eq!(rejoin_service(Some(&with(survey, joined)), device), kind, "{what}");
        }
        // 盤點裡出錯的帳號什麼都沒看到（不算）；兩種系統的帳號都有 = 不是 Windows 的服務。/ An account whose survey
        // failed saw nothing and does not count; accounts of both systems = not a Windows service.
        let accounts = |list: &[(&str, Option<&str>)]| {
            let list: Vec<Value> = list.iter().map(|(platform, error)| json!({ "account": "u", "platform": platform, "os": null, "items": [], "error": error })).collect();
            db::device_install::Row { survey: Some(Value::Array(list).to_string()), ..row(&[]) }
        };
        assert_eq!(rejoin_service(Some(&accounts(&[("windows", Some("timed out"))])), Some(LINUX)), None, "only a failed account");
        assert_eq!(rejoin_service(Some(&accounts(&[("posix", Some("timed out"))])), Some(WINDOWS)), Some("windows"), "a failed account leaves it to the facts");
        assert_eq!(rejoin_service(Some(&accounts(&[("windows", None), ("posix", None)])), Some(WINDOWS)), None, "accounts of both systems");
        assert_eq!(rejoin_service(None, Some(WINDOWS)), Some("windows"), "no install row yet");
    }

    /// 拆掉東西之後說的，只有看到的：看不成就說看不成。/ What is said after something was taken down is what was seen: a look that failed says so.
    #[test]
    fn what_is_left_is_told_as_it_was_seen() {
        let left = |names: &[&str]| Afterwards { still: names.iter().map(|n| n.to_string()).collect(), unseen: None };
        let unseen = |names: &[&str]| Afterwards { unseen: Some("pi: the connection \"dropped\"".to_string()), ..left(names) };
        let unseen_said = "Telepy could not look at the device afterwards (\"pi: the connection 'dropped'\")";
        for (what, gone, broken, came_back, left, want) in [
            ("nothing left", Gone::Older, None, false, left(&[]), None),
            ("two left, one with a space in its name", Gone::Older, None, false, left(&["telepy-a.sh", "Telepy A"]), Some(("old_left", "still on the device: telepy-a.sh, \"Telepy A\"".to_string()))),
            ("started again", Gone::Older, None, true, left(&[]), Some(("old_came_back", "something on the device starts it again".to_string()))),
            ("nobody could look", Gone::Older, None, false, unseen(&[]), Some(("survey_failed", unseen_said.to_string()))),
            ("one account shows what is left, another could not be looked at", Gone::Older, None, false, unseen(&["a"]), Some(("old_left", format!("still on the device: a; {unseen_said}")))),
            ("lost on the way, and nobody could look", Gone::Older, Some(CONNECTION_LOST), false, unseen(&[]), Some(("connection_lost", format!("the tunnel's connection dropped on the way; {unseen_said}")))),
            ("lost, started again, and still there", Gone::Older, Some(CONNECTION_LOST), true, left(&["a"]), Some(("connection_lost", "the tunnel's connection dropped on the way; something on the device starts it again; still on the device: a".to_string()))),
            // 多出來的那份沒有「新的服務」可說，畫面上的話不一樣。/ With an extra copy there is no "new service" to speak of, so the page has other words.
            ("an extra copy left", Gone::Extra, None, false, left(&["a"]), Some(("extra_left", "still on the device: a".to_string()))),
            ("an extra copy started again", Gone::Extra, None, true, left(&[]), Some(("extra_came_back", "something on the device starts it again".to_string()))),
        ] {
            assert_eq!(unfinished(gone, broken, came_back, &left), want, "{what}");
        }
    }
}
