//! `POST /api/reverse/server/{id}/rejoin/run`：Telepy 自己在裝置上跑一次重新加入（`telepy rejoin <通道> --now`）。
//! Linux、OpenWrt 用 sh；Windows 用 PowerShell（只有開機就啟動的安裝），兩套指令在 `join::run::Kit`，流程是同一個。
//! 只有擁有者；token 要有 `tunnels:join` 與 `ssh:exec`。經現在的連線、以服務那一層需要的帳號登入（系統服務 = root，
//! 使用者層 = 跑它的那個帳號，沒有 sudo 這條路），在私有暫存目錄放好腳本、`runner.sh` 與 token（stdin，0600），脫離連線
//! 啟動，等它開始就回 202；背景的工作接著跟到驗證、收記錄、清目錄。**不重試**：失敗了，人拿 `--print` 的指令自己貼。
//! 純的部分（帳號 / 層級、shell、遮記錄）在 `device_install::plan::rejoin_target` 與 `join::run`。
//!
//! Telepy runs one rejoin on the device itself (`telepy rejoin <tunnel> --now`). Linux and OpenWrt through sh, Windows
//! through PowerShell (only an install that starts at boot); both sets of commands are `join::run::Kit`, the flow is one.
//! The owner only; a token needs both
//! `tunnels:join` and `ssh:exec`. It logs in over the current connection as the account the service's level needs
//! (system = root, user level = the account running it; no sudo path), puts the script, `runner.sh` and the token
//! (stdin, 0600) in a private temporary folder, starts it detached from the connection and answers 202 once it started;
//! a background task then follows it to the verification, collects the log and removes the folder. **Never retried**:
//! on a failure the person pastes the `--print` command. The pure parts are in `device_install::plan::rejoin_target`
//! and `join::run`.

use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::detached::Told;
use super::join::{advance, install_script_text, install_script_windows_text, join_error, may_rejoin, notify_owner};
use crate::access_change::{Actor, Doer};
use crate::auth::extractor::Delegated;
use crate::db::{self, tunnels::Tunnel};
use crate::device_install::{self, names::Names, plan};
use crate::error::{ApiError, ApiResult};
use crate::join::run::{self, Cleanup, Kit, RunInfo, RunState};
use crate::join::{run_windows, Phase};
use crate::operation::{self, Kind};
use crate::ssh::{device, exec};
use crate::state::AppState;
use crate::util::{bare_or_quoted, JsonAt, TimeMath};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(run_rejoin))
}

/// 委派 token 除了 `tunnels:join`（路由規則）還要這個：它在裝置上跑固定的加入腳本，`ssh:exec` 本來就能跑任何指令，
/// 所以沒有放寬什麼。/ What a delegated token needs besides `tunnels:join` (the route rule): the run executes the fixed
/// join script on the device, and `ssh:exec` already runs any command there, so nothing is widened.
pub const EXEC_SCOPE: &str = "ssh:exec";

/// 指令的期限。/ Time limits of the commands.
const SHORT: Duration = Duration::from_secs(20);
const UPLOAD: Duration = Duration::from_secs(60);
/// 等 `started` 標記最多多久。/ How long the `started` marker is waited for.
const START_WAIT: Duration = Duration::from_secs(10);
/// Windows：工作排程先啟動，再開 PowerShell，慢一點。/ Windows: the Task Scheduler starts it, then PowerShell; slower.
const START_WAIT_WINDOWS: Duration = Duration::from_secs(25);
/// 跟多久（之後 = unknown / timeout；票的階段不動，之後的驗證照樣算）。/ How long it is followed (then unknown /
/// timeout; the ticket's phase is left alone, a later verification still counts).
const FOLLOW_LIMIT: Duration = Duration::from_secs(5 * 60);
/// 幾秒推進一次。/ How often the ticket is moved forward.
const TICK: Duration = Duration::from_secs(2);
/// 幾秒看一次 `result`（腳本可能在註冊之前就結束了，票就一直停在等待）。/ How often `result` is looked at (the
/// script may end before it registers, and the ticket would then wait until it expires).
const RESULT_EVERY: Duration = Duration::from_secs(10);
/// 驗證過（或失敗）之後等腳本寫完結果多久：腳本的狀態查詢可能還在逾時重試，太早放手會在它還在跑時放掉鎖。/ How long
/// the result is waited for after the join verified (or failed): the script's status polls may still be timing out,
/// and letting go earlier would release the locks while it still runs.
const RESULT_WAIT: Duration = Duration::from_secs(5 * 60);
/// 收結果時重新登入的時限（通道可能剛換了一條連線）。/ How long collecting retries the login (the tunnel may have
/// just changed its connection).
const COLLECT_WAIT: Duration = Duration::from_secs(60);
/// 啟動時沒看到開始、裝置也連得到：這麼久之後還沒有 `started`，就是從沒開始（執行器的第一件事就是寫它），
/// 目錄（連同 token）收掉、票作廢。/ Unseen at the launch, the device reachable: with no `started` after this long it
/// never began (writing it is the runner's first step), so the folder (token included) goes and the ticket ends.
const NEVER_STARTED: Duration = Duration::from_secs(60);

const CHANGED_HANDS: &str = "the tunnel's port changed hands";

fn coded(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

#[utoipa::path(
    post,
    path = "/api/reverse/server/{id}/rejoin/run",
    tag = "Device join",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Tunnel id")),
    responses(
        (status = 202, description = "Started on the device (or `run.state` = unknown when its start could not be seen; it is never started twice). Follow it with GET /api/reverse/join/{id}. With `Accept: text/event-stream` it says how far it is while it runs: `event: step` with `step` = look (at the device's service), send (the script), start; then one `event: result` with `{status, body}`", body = super::schemas::RejoinRunStarted),
        (status = 403, description = "Not the owner; code = token_scope (a token needs `ssh:exec` too) | step_up_required | feature_disabled", body = super::schemas::ErrorBody),
        (status = 404, body = super::schemas::ErrorBody),
        (status = 409, description = "code = no_public_url | deleting | busy | device_offline | device_changed | platform | needs_root | unknown_owner | unknown_level | container | detach_unsupported | windows_sign_in | needs_admin", body = super::schemas::ErrorBody),
        (status = 429, body = super::schemas::ErrorBody),
        (status = 502, description = "code = survey_failed | launch_failed", body = super::schemas::ErrorBody)
    )
)]
async fn run_rejoin(State(state): State<AppState>, Doer(user, by): Doer, d: Delegated, headers: HeaderMap, Path(id): Path<i64>) -> ApiResult<Response> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    crate::permissions::effective_for(&state.db, user.id, &tunnel).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !may_rejoin(user.id, &tunnel) {
        return Err(ApiError::forbidden("Only the tunnel's owner can rejoin it."));
    }
    if d.0.as_ref().is_some_and(|p| !p.has_scope(EXEC_SCOPE)) {
        let mut e = coded(StatusCode::FORBIDDEN, "token_scope", format!("This token was not given the `{EXEC_SCOPE}` scope."));
        e.body.put("scope", json!(EXEC_SCOPE));
        return Err(e);
    }
    // 跟裝置上其他的操作（終端機、檔案）一樣：要再確認一次的通道，token 給不了。/ Like the other operations on the device
    // (terminal, files): a tunnel asking for a step-up refuses tokens.
    super::step_up::check(&state, user.id, &tunnel, &headers)?;
    // 腳本的伺服器位址只用設定好的公開位址，不從這個請求的 header 推。/ The script's server URL is the configured public
    // URL only, never one derived from this request's headers.
    let Some(base) = state.config.public_base() else {
        return Err(coded(StatusCode::CONFLICT, "no_public_url", "Telepy's public URL is not set (PUBLIC_URL, or Site settings → Server), so it cannot hand the device a script to run. Set it, or paste the command yourself (`telepy rejoin <tunnel> --print`)."));
    };
    let st = state.clone();
    Ok(super::detached::run_with_steps(&state, user.id, &headers, ("join.rejoin_run", StatusCode::ACCEPTED), Some(id), |told| async move { start(&st, tunnel, by, base, told).await }).await)
}

/// 檢查、盤點、登入、放檔案、啟動、確認開始了，然後把跟進交給背景。/ Check, survey, log in, place the files, start,
/// see it start, then hand the following to the background.
async fn start(state: &AppState, tunnel: Tunnel, by: Actor, base: String, told: Told) -> ApiResult<Json<Value>> {
    let operation = operation::take(&state.db, &tunnel, Kind::Service).await?;
    let state = state.clone();
    match launch(&state, operation.tunnel.clone(), by, base, &told).await {
        Ok((answer, follow, started)) => {
            // 擁有這條通道直到腳本跑完。/ The tunnel is owned until the script has ended.
            tokio::spawn(async move {
                follow.run(started).await;
                device_install::finish(&state, operation).await;
            });
            Ok(answer)
        }
        Err(e) => {
            device_install::finish(&state, operation).await;
            Err(e)
        }
    }
}

async fn launch(state: &AppState, tunnel: Tunnel, by: Actor, base: String, told: &Told) -> ApiResult<(Json<Value>, Follow, bool)> {
    // 現在在做哪一步：等的人看得到（盤點在小機器上要十幾秒）。/ The step being taken, for whoever waits (looking at a small
    // device takes ten seconds and more).
    let doing = |step: &str| told.say(&json!({ "step": step, "state": "active" }));
    let name = tunnel.host_friendly_name.clone();
    if !crate::device_keys::online(state, tunnel.reverse_port) {
        return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{name}' is offline; Telepy reaches it through its tunnel. Paste the command on the device instead (`telepy rejoin {name} --print`).")));
    }
    let logins: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, tunnel.id).await?.into_iter().map(|u| u.username).collect();
    doing("look");
    let not_looked = |e: String| coded(StatusCode::BAD_GATEWAY, "survey_failed", format!("Telepy could not look at the device's service: {e}"));
    let (survey, logged_in) = device_install::survey_and_record_keeping(state, &tunnel, &Told::default()).await.map_err(not_looked)?;
    let install_id = db::device_install::ensure(&state.db, tunnel.id).await?;
    let target = plan::rejoin_target(&survey, &Names::new(&install_id), &logins).map_err(|b| match (b, crate::tunnel_service::broke_off(&survey)) {
        (plan::RejoinBlock::LookFailed, Some(why)) => not_looked(format!("{why}; try again")),
        _ => coded(StatusCode::CONFLICT, b.code(), b.message(&name)),
    })?;
    let port = tunnel.reverse_port;

    let launch_failed = |what: String| coded(StatusCode::BAD_GATEWAY, "launch_failed", format!("Nothing was started on the device: {what}. Paste the command yourself (`telepy rejoin {name} --print`)."));
    let changed = || coded(StatusCode::CONFLICT, "device_changed", format!("The tunnel '{name}' changed its port, or another device holds it now, so nothing was sent; try again, or paste the command yourself (`telepy rejoin {name} --print`)."));
    doing("send");
    // 盤點時登入的那條接著用；問一句就知道還通不通，不通（通道剛換了一條連線）才重新登入。/ The survey's login is used on; one
    // question tells whether it still works, and only when it does not (the tunnel just changed its connection) is there a
    // new one.
    let kept = logged_in.into_iter().find(|(account, _)| *account == target.account).map(|(_, conn)| conn);
    let kept = match kept {
        Some(c) if exec::run(&c.device, "exit 0", SHORT, 64).await.is_ok_and(|r| !r.timed_out) => Some(c),
        _ => None,
    };
    // 通道已經不擁有這個 port（登入前就換了）：跟下面的檢查同一個答案。/ The tunnel no longer owns the port (it changed
    // before the login): the same answer as the check below.
    let conn = match kept {
        Some(c) => c,
        None => device::connect(state, &target.account, crate::ports::Device::of(&tunnel))
            .await
            .map_err(|e| if crate::ports::superseded(&e) { changed() } else { launch_failed(format!("Telepy could not log in as {}: {e:#}", target.account)) })?,
    };
    // 登入是照 port 走的：確認那個 port 還是這條通道的、上面的連線也是它的。/ The login went by port: check the port is
    // still this tunnel's and the connection on it is this tunnel's too.
    if !carried_by_its_key(state, &tunnel) {
        return Err(changed());
    }
    let unit = format!("telepy-rejoin-{}", crate::util::random_alnum(8).to_ascii_lowercase());
    let windows = target.service == "task";
    let kit = if windows {
        let r = exec::run(&conn.device, &run_windows::probe(&install_id), SHORT, 4096).await.map_err(|e| launch_failed(format!("{e:#}")))?;
        let (elevated, boot_task) = run_windows::parse_probe(&r.stdout.text);
        if !elevated {
            return Err(coded(StatusCode::CONFLICT, "needs_admin", format!("The tunnel starts with the computer, and only an administrator can replace that; Telepy's login as {} is not one. Run `telepy rejoin {name} --print` and paste the command in PowerShell opened as administrator.", target.account)));
        }
        if !boot_task {
            return Err(coded(StatusCode::CONFLICT, plan::RejoinBlock::UnknownLevel.code(), plan::RejoinBlock::UnknownLevel.message(&name)));
        }
        Kit::Windows { task: format!("\\Telepy\\{unit}") }
    } else {
        let probe = exec::run(&conn.device, run::PROBE, SHORT, 4096).await.map_err(|e| launch_failed(format!("{e:#}")))?;
        let probe = run::parse_probe(&probe.stdout.text);
        if target.level == plan::RejoinLevel::System && !probe.root {
            return Err(coded(StatusCode::CONFLICT, "needs_root", plan::RejoinBlock::NeedsRoot.message(&name)));
        }
        let how = run::detach_for(&probe, target.service).map_err(|why| coded(StatusCode::CONFLICT, "detach_unsupported", format!("Telepy cannot run the rejoin here: {why}. Or run `telepy rejoin {name} --print` and paste the command on the device.")))?;
        Kit::Posix { how, unit }
    };
    let make_dir = if windows { run_windows::mkdir() } else { run::MKDIR.to_string() };
    let made = exec::run(&conn.device, &make_dir, SHORT, 4096).await.map_err(|e| launch_failed(format!("{e:#}")))?;
    let dir = made.stdout.text.trim().to_string();
    if made.exit_code != Some(0) || !(if windows { run_windows::valid_dir(&dir) } else { run::valid_dir(&dir) }) {
        return Err(launch_failed(format!("no private temporary folder could be made ({})", made.stderr.text.trim())));
    }
    let rm_dir = kit.remove(&dir);
    let remove_dir = async || exec::run(&conn.device, &rm_dir, SHORT, 1024).await;

    // 票：跟網頁的「重新加入」同一種，只認這條通道。/ The ticket: the same kind as the page's rejoin, for this tunnel only.
    let transport = tunnel.way_in.as_deref().filter(|w| matches!(*w, "ssh" | "websocket" | "auto")).unwrap_or("auto").to_string();
    // 另一行指令正在註冊這條通道（還沒驗證完）就不跑：兩份腳本不能同時改它的服務。檢查、發票、標成代跑中在同一把鎖裡
    // （`mint_run`），之後的註冊會被 `run_active_on` 擋下。/ Not while another command is registering this tunnel (not
    // verified yet): two scripts must not change its service at once. The check, the mint and marking the run happen
    // under one lock (`mint_run`); later registrations meet `run_active_on`.
    let (token, ticket) = match state.join.mint_run(tunnel.user_id, by.clone(), tunnel.id, &transport, RunInfo::new(&target.account, target.level.as_str()), &dir) {
        Ok(minted) => minted,
        Err(crate::join::RunMint::Busy) => {
            let _ = remove_dir().await;
            return Err(coded(StatusCode::CONFLICT, "busy", format!("Another join command is registering '{name}' right now; wait for it to finish, or run `telepy rejoin {name} --print` on the device.")));
        }
        Err(crate::join::RunMint::TooMany) => {
            let _ = remove_dir().await;
            return Err(join_error(StatusCode::TOO_MANY_REQUESTS, "too_many_join_tokens", "Too many open join commands; use or cancel one first."));
        }
    };
    let hash = ticket.token_hash.clone();
    state.join.flushed().await;

    // 送出啟動指令之前的失敗：確定什麼都沒啟動，目錄（連同 token）收掉、票作廢。/ A failure before the launch command was
    // sent: nothing started for sure, so the folder (token included) goes and the ticket is ended.
    // 日誌只說停在哪一步（`step`）；裝置說了什麼在票上，給擁有者看。/ The log says at which step (`step`); what the device said is on the
    // ticket, for the owner.
    let not_started = async |code: &str, step: &str, why: String| {
        let removed = remove_dir().await.is_ok_and(|r| kit.removed(r.exit_code, &r.stdout.text) == Some(run::Removed::Gone));
        state.join.update_run(&hash, |r| {
            r.state = RunState::Failed;
            r.code = Some(code.to_string());
            r.cleanup = if removed { Cleanup::Done } else { Cleanup::Left };
        });
        state.join.end_run(&hash);
        if let Some(t) = state.join.set_phase(&hash, Phase::Failed, Some(format!("Telepy did not start the rejoin on the device: {why}"))) {
            notify_owner(state, &t);
        }
        state.join.flushed().await;
        state.gateway.event("rejoin_failed", None, u16::try_from(port).ok(), Some(tunnel.id), format!("Telepy did not start the rejoin of {name} for {by} as {}: {step}", bare_or_quoted(&target.account))).await;
    };
    let secret = format!("{token}\n").into_bytes();
    let files: [(&str, Vec<u8>); 3] = match &kit {
        Kit::Windows { task } => [("install.ps1", install_script_windows_text(&base).into_bytes()), ("runner.ps1", run_windows::runner_script(&install_id, task).into_bytes()), ("token", secret)],
        Kit::Posix { .. } => {
            let settings = format!("{}/{}.install", target.dir, Names::new(&install_id).base());
            let runner = run::runner_script(&dir, &run::RunnerArgs { service: target.service.to_string(), transport, ssh_dir: target.ssh_dir.clone(), user: target.user_arg.clone(), settings });
            [("install.sh", install_script_text(&base).into_bytes()), ("runner.sh", runner.into_bytes()), ("token", secret)]
        }
    };
    drop(token);
    let put = async |(file, bytes): &(&str, Vec<u8>)| {
        let (cmd, input) = kit.upload(&dir, file, bytes);
        match exec::run_with_input(&conn.device, &cmd, &input, UPLOAD, 4096).await {
            Ok(r) if r.exit_code == Some(0) => None,
            Ok(r) => Some(format!("could not write {file} ({})", r.stderr.text.trim())),
            Err(e) => Some(format!("could not write {file}: {e:#}")),
        }
    };
    let [install, runner, token] = &files;
    // 兩個腳本同時送（Windows 上每一個都要開一個 PowerShell）；沒送成的單獨再送一次——有的 sshd 一條連線只給一個 session。
    // token 最後才送。/ The two scripts go side by side (each takes a PowerShell of its own on Windows); one that failed is
    // sent again by itself, since some sshd give a connection a single session. The token goes last.
    let (first, second) = tokio::join!(put(install), put(runner));
    for (file, tried) in [(install, Some(first)), (runner, Some(second)), (token, None)] {
        if tried == Some(None) {
            continue;
        }
        // token 送出前再確認一次裝置。/ The device is checked once more before the token goes.
        if file.0 == "token" && !carried_by_its_key(state, &tunnel) {
            not_started("device_changed", CHANGED_HANDS, CHANGED_HANDS.into()).await;
            return Err(changed());
        }
        if let Some(p) = put(file).await {
            // 說第一次的原因：再送一次時檔案可能已經建了一半，Windows 會改說「已經存在」。/ The first reason is the one to
            // tell: the file may be there half made by the second time, and Windows then only says that it exists.
            let p = tried.flatten().unwrap_or(p);
            not_started("launch_failed", "a file could not be written on the device", p.clone()).await;
            return Err(launch_failed(p));
        }
    }
    // 啟動指令送出之後：回答丟了不代表沒啟動。只有明確的失敗（systemd-run 說它沒啟動）才算沒啟動；其他一律「不知道」，
    // 照樣跟下去，絕不再啟動一次。/ Once the launch command is sent, a lost answer does not mean it did not start. Only a
    // clear refusal (systemd-run saying it did not start it) counts as not started; anything else is unknown, followed
    // all the same, and never launched again.
    doing("start");
    let launched = exec::run(&conn.device, &kit.launch(&dir), SHORT, 4096).await;
    if let Ok(r) = &launched {
        if r.exit_code.is_some_and(|c| c != 0) {
            let p = format!("could not start it ({})", r.stderr.text.trim());
            not_started("launch_failed", "the device did not start it", p.clone()).await;
            return Err(launch_failed(p));
        }
    }
    let mut follow = Follow { state: state.clone(), tunnel, by: by.clone(), hash: hash.clone(), account: target.account.clone(), kit, dir, conn: Some(conn) };

    // 開始了嗎（最多 10 秒，連線斷了就重新登入看）；沒看到就說不知道，但絕不再啟動一次。/ Did it start (10 s at most,
    // logging in again when the connection broke)? Unseen = unknown, but it is never started again.
    let since = Instant::now();
    let mut started = false;
    while since.elapsed() < if windows { START_WAIT_WINDOWS } else { START_WAIT } {
        if follow.exec(&follow.kit.started(&follow.dir)).await.is_some_and(|r| r.exit_code == Some(0)) {
            started = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let updated = state.join.update_run(&hash, |r| {
        if started {
            r.state = RunState::Running;
        } else {
            r.state = RunState::Unknown;
            r.code = Some("launch_unknown".into());
        }
    });
    if let Some(t) = &updated {
        notify_owner(state, t);
    }
    state.join.flushed().await;
    state
        .gateway
        .event(
            "rejoin_started",
            None,
            u16::try_from(port).ok(),
            Some(follow.tunnel.id),
            format!(
                "Telepy {} the rejoin of {name} on its device for {by}: logged in as {}, {} service ({})",
                if started { "started" } else { "launched (its start was not seen)" },
                bare_or_quoted(&target.account),
                target.level.as_str(),
                target.service
            ),
        )
        .await;
    let t = state.join.by_hash(&hash).unwrap_or(ticket);
    let answer = json!({ "id": t.id, "phase": t.phase, "expires_at": t.expires_at, "rejoin": t.rejoin, "tunnel_name": name, "run": t.run });
    Ok((Json(answer), follow, started))
}

/// 持有這條通道 port 的連線是以它的金鑰認出來的（不是誰的個人登入）。這次代跑擁有這條通道（`operation`），號碼與金鑰不會換。
/// The connection holding the tunnel's port was identified by its key (not a person's login). This run owns the tunnel
/// (`operation`), so its number and key do not change.
fn carried_by_its_key(state: &AppState, tunnel: &Tunnel) -> bool {
    u16::try_from(tunnel.reverse_port).is_ok_and(|p| state.gateway.forward_tunnel(p) == Some(tunnel.id))
}

/// 背景跟著代跑的那次；它結束之前這條通道都算在換服務。/ Following the run in the background; until it ends, the tunnel's
/// service counts as being changed.
struct Follow {
    state: AppState,
    tunnel: Tunnel,
    /// 誰叫 Telepy 做的。/ Who had Telepy do it.
    by: Actor,
    hash: String,
    account: String,
    kit: Kit,
    dir: String,
    conn: Option<device::DeviceConn>,
}

impl Follow {
    /// 在裝置上跑一道指令：先用手上的連線，斷了就重新登入一次（通道可能已經換成新服務的連線）。
    /// Run one command on the device: on the connection in hand, logging in again once when it broke (the tunnel may
    /// be on the new service's connection by now).
    async fn exec(&mut self, cmd: &str) -> Option<exec::ExecResult> {
        if let Some(c) = &self.conn {
            match exec::run(&c.device, cmd, SHORT, run::LOG_READ.saturating_mul(2)).await {
                Ok(r) => return Some(r),
                Err(_) => self.conn = None,
            }
        }
        // 重新登入也只去這條通道的裝置。/ A new login goes to this tunnel's device only.
        if !carried_by_its_key(&self.state, &self.tunnel) {
            return None;
        }
        let fresh = tokio::time::timeout(SHORT, device::connect(&self.state, &self.account, crate::ports::Device::of(&self.tunnel))).await.ok()?.ok()?;
        let r = exec::run(&fresh.device, cmd, SHORT, run::LOG_READ.saturating_mul(2)).await.ok();
        self.conn = Some(fresh);
        r
    }

    async fn run(mut self, mut started: bool) {
        let began = Instant::now();
        let mut exit: Option<i32> = None;
        let mut last_look: Option<Instant> = None;
        // 驗證過或失敗了：再等腳本寫完結果（最多 [`RESULT_WAIT`]；狀態查詢可能還在逾時重試）。/ Verified or failed: the
        // script gets up to [`RESULT_WAIT`] more to write its result (its status polls may still be timing out).
        let mut ended_at: Option<Instant> = None;
        let phase = loop {
            let Some(t) = self.state.join.by_hash(&self.hash) else { break None };
            let t = advance(&self.state, t).await;
            if matches!(t.phase, Phase::Verified | Phase::Failed) {
                let at = *ended_at.get_or_insert_with(Instant::now);
                if exit.is_some() || at.elapsed() >= RESULT_WAIT {
                    break Some(t.phase);
                }
            }
            // 腳本可能在註冊前就結束了（缺套件、金鑰被拒…）：那時票會一直等到過期，所以也看 `result`。
            // The script may end before it registers (a missing package, a refused key…): the ticket would then wait
            // until it expires, so `result` is looked at too.
            let every = if ended_at.is_some() { TICK } else { RESULT_EVERY };
            if exit.is_none() && last_look.is_none_or(|l| l.elapsed() >= every) {
                last_look = Some(Instant::now());
                if let Some(r) = self.exec(&self.kit.result(&self.dir)).await {
                    let (seen, e) = run::parse_progress(&r.stdout.text);
                    // 啟動時沒看到、後來看到了。/ Not seen at the launch, seen now.
                    if seen && !started {
                        started = true;
                        if let Some(u) = self.state.join.update_run(&self.hash, |r| {
                            r.state = RunState::Running;
                            r.code = None;
                        }) {
                            notify_owner(&self.state, &u);
                        }
                    }
                    exit = e;
                    // 探測本身要成功（沒輸出的失敗不算「沒開始」），票也還在等（已註冊的表示它早就開始了）。
                    // The probe itself must have worked (a failure with no output is not "never began"), and the ticket
                    // still waiting (a registered one shows it began long ago).
                    let never = !seen && !started && r.exit_code == Some(0) && t.phase == Phase::Waiting && began.elapsed() >= NEVER_STARTED;
                    if never && self.never_started().await {
                        return;
                    }
                }
                if exit.is_some_and(|c| c != 0) {
                    break Some(t.phase);
                }
            }
            if ended_at.is_none() && began.elapsed() >= FOLLOW_LIMIT {
                break Some(t.phase);
            }
            tokio::time::sleep(TICK).await;
        };
        self.settle(phase, exit).await;
    }

    /// 從沒開始過（[`NEVER_STARTED`]）：收掉目錄，記成啟動失敗，票作廢。/ It never began: remove the folder, record a
    /// failed launch, end the ticket.
    ///
    /// `false` = 它剛剛開始了，或問不到：什麼都沒動，繼續跟。/ `false` = it has just begun, or could not be asked: nothing was
    /// touched, keep following.
    async fn never_started(&mut self) -> bool {
        let Some(r) = self.exec(&self.kit.remove(&self.dir)).await else { return false };
        let removed = match self.kit.removed(r.exit_code, &r.stdout.text) {
            None | Some(run::Removed::Begun) => return false,
            Some(r) => r == run::Removed::Gone,
        };
        if self.state.join.by_hash(&self.hash).is_some_and(|t| t.phase == Phase::Waiting) {
            self.state.join.set_phase(&self.hash, Phase::Failed, Some("Telepy's run of the rejoin never started on the device; nothing was installed.".to_string()));
        }
        let updated = self.state.join.update_run(&self.hash, |r| {
            r.state = RunState::Failed;
            r.code = Some("launch_failed".into());
            r.cleanup = if removed { Cleanup::Done } else { Cleanup::Left };
        });
        self.state.join.end_run(&self.hash);
        if let Some(t) = updated.or_else(|| self.state.join.by_hash(&self.hash)) {
            notify_owner(&self.state, &t);
        }
        self.state.join.flushed().await;
        self.tell("rejoin_failed", "launched", &format!("never started (the folder on the device was {})", if removed { "removed" } else { "left" })).await;
        true
    }

    /// 收結果（重新登入最多 [`COLLECT_WAIT`]）、清目錄、記下結果並通知。/ Collect (logging in again for up to
    /// [`COLLECT_WAIT`]), remove the folder, record the outcome and tell the owner.
    async fn settle(mut self, phase: Option<Phase>, exit: Option<i32>) {
        let cmd = self.kit.collect(&self.dir);
        let until = Instant::now().plus(COLLECT_WAIT);
        let mut collected = None;
        while collected.is_none() && Instant::now() < until {
            // 任何結束碼都算收到了（`rm` 失敗也一樣：記錄照樣要，目錄就算留下）。/ Any exit code counts as collected
            // (a failed `rm` too: the log is still wanted, the folder then counts as left).
            collected = self.exec(&cmd).await.filter(|r| r.exit_code.is_some());
            if collected.is_none() {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
        let (exit, log, removed) = match &collected {
            Some(r) => {
                let (e, log, removed) = run::parse_collected(&r.stdout.text);
                (exit.or(e), log, removed)
            }
            None => (exit, String::new(), false),
        };
        let (state, code) = match (phase, exit) {
            (_, Some(run::NO_SECURE_HTTP)) => (RunState::Failed, Some("secure_http_unavailable")),
            (Some(Phase::Verified), Some(0)) => (RunState::Finished, None),
            (_, Some(c)) if c != 0 => (RunState::Failed, Some("install_failed")),
            (Some(Phase::Failed), _) => (RunState::Failed, Some("not_verified")),
            _ => (RunState::Unknown, Some("timeout")),
        };
        let tail = run::redact_log(&log);
        // 腳本在註冊之前就失敗了：票還在等，token 已經在裝置上待過，這張就此作廢。/ The script failed before it registered:
        // the ticket still waits and its token has been on the device, so it ends here.
        if state == RunState::Failed && self.state.join.by_hash(&self.hash).is_some_and(|t| t.phase == Phase::Waiting) {
            let why = match code {
                Some("secure_http_unavailable") => "The device has no HTTP tool that can send the token without putting it on a command line, so nothing was installed; see the log.".to_string(),
                _ => format!("The join script on the device ended with exit code {} before it registered; see the log.", exit.unwrap_or(-1)),
            };
            self.state.join.set_phase(&self.hash, Phase::Failed, Some(why));
        }
        let updated = self.state.join.update_run(&self.hash, |r| {
            r.state = state;
            r.code = code.map(String::from);
            r.log_tail = (!tail.is_empty()).then(|| tail.clone());
            r.cleanup = if removed { Cleanup::Done } else { Cleanup::Left };
        });
        self.state.join.end_run(&self.hash);
        if let Some(t) = updated.or_else(|| self.state.join.by_hash(&self.hash)) {
            notify_owner(&self.state, &t);
        }
        self.state.join.flushed().await;
        let (kind, how) = match state {
            RunState::Finished => ("rejoin_finished", format!("finished and was verified (as {})", bare_or_quoted(&self.account))),
            _ => (
                "rejoin_failed",
                format!(
                    "did not finish ({}; exit {}; the folder on the device was {})",
                    code.unwrap_or("?"),
                    exit.map_or_else(|| "unknown".to_string(), |c| c.to_string()),
                    if removed { "removed" } else { "left" }
                ),
            ),
        };
        self.tell(kind, "ran", &how).await;
    }

    /// 後來怎麼了：做完的時候叫它做的人多半不在了，所以每一行都寫是替誰做的。
    /// How it went: whoever asked is mostly gone by the time it is done, so every line says for whom it was.
    async fn tell(&self, kind: &str, did: &str, how: &str) {
        let line = format!("The rejoin of {} that Telepy {did} on its device for {} {how}", self.tunnel.host_friendly_name, self.by);
        self.state.gateway.event(kind, None, u16::try_from(self.tunnel.reverse_port).ok(), Some(self.tunnel.id), line).await;
    }
}
