//! `telepy exec`：在一台或一群裝置上跑指令（經後端），同時跑幾個、session 的上限、輸出。
//! `telepy exec`: a command on one device or a group (through the backend), how many at once, session limits, output.

use super::*;
use crate::undo::{guarded, Undo};

// ---------------------------------------------------------------- exec

#[derive(Debug, Clone)]
pub(super) struct Job {
    pub(super) tunnel: Value,
    pub(super) account: Option<String>,
}

#[derive(Debug)]
struct Outcome {
    name: String,
    account: String,
    result: Result<Value, String>,
}

/// 指令列的參數接成一行（一個參數就照原樣，像 ssh）。/ Join the command words into one line, as ssh does.
pub fn command_line(words: &[String]) -> String {
    words.join(" ")
}

/// 一次指令同時開著的 session 數。伺服器對每個人有上限（站台設定，預設 3），CLI 事先不知道是多少、也不知道別的程式
/// 佔了幾個，所以先全部試：被「名額滿了」拒絕的目標記下「當時我們自己還有幾個在跑」當作上限，等其中一個結束再試。
/// 自己一個都沒在跑還是被拒 = 名額是別人佔的，等也沒用，照實回報。
/// How many sessions one command holds at once. The server caps sessions per person (a site setting, 3 by default);
/// the CLI knows neither the number nor what other programs hold, so every target tries first: one refused for the
/// limit records how many of ours were running then as the cap and tries again when one of them ends. Refused with
/// none of ours running = the slots are held elsewhere, waiting would not help, so the refusal is reported.
#[derive(Default)]
pub struct Slots {
    state: std::sync::Mutex<SlotState>,
    freed: std::sync::Condvar,
}

#[derive(Default)]
struct SlotState {
    busy: usize,
    cap: Option<usize>,
}

impl Slots {
    /// 等到有名額再進去（還沒被拒過就不等）。/ Wait for a slot (no waiting until a refusal taught us a cap).
    pub fn enter(&self) {
        let mut g = self.state.locked();
        // 上限 0 也放一個進去試：不然沒有人能發現名額空出來了。/ A cap of 0 still lets one in to try.
        while g.cap.is_some_and(|cap| g.busy >= cap.max(1)) {
            g = self.freed.wait(g).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        g.busy = g.busy.saturating_add(1);
    }

    /// 跑完（或因為別的原因失敗）。/ Done, or failed for another reason.
    pub fn leave(&self) {
        let mut state = self.state.locked();
        state.busy = state.busy.saturating_sub(1);
        drop(state);
        self.freed.notify_all();
    }

    /// 被「名額滿了」拒絕：退出來並記下上限。回傳值 = 值得等嗎（我們自己還有在跑的）。
    /// Refused for the limit: step out and remember the cap. Returns whether waiting can help (some of ours still run).
    pub fn refused(&self) -> bool {
        let mut g = self.state.locked();
        g.busy = g.busy.saturating_sub(1);
        let cap = g.cap.map_or(g.busy, |c| c.min(g.busy));
        g.cap = Some(cap);
        drop(g);
        self.freed.notify_all();
        cap > 0
    }
}

/// 伺服器說名額滿了（新的伺服器給錯誤碼，舊的只有文字）。/ The server says every slot is taken (a code on newer
/// servers, only the text on older ones).
fn is_session_limit(e: &anyhow::Error) -> bool {
    e.downcast_ref::<api::HttpError>().is_some_and(|h| h.body.at("code") == "session_limit" || h.body.at("error").as_str().is_some_and(|m| m.contains("open AI session(s); the limit is ")))
}

/// 在一條隧道上開 session、跑、關。/ Open a session on one tunnel, run, close.
fn run_on<'a>(api: &'a Api, undo: &Undo<'a>, job: &Job, command: &str, timeout: u64, wait: bool, slots: &Slots) -> Outcome {
    let name = name_of(&job.tunnel).to_string();
    let id = job.tunnel.at("id").as_i64().unwrap_or_default();
    let fail = |account: String, e: anyhow::Error| Outcome { name: name.clone(), account, result: Err(format!("{e:#}")) };
    let account = match account(api, &job.tunnel, job.account.as_deref()) {
        Ok((_, a)) => a,
        Err(e) => return fail(job.account.clone().unwrap_or_default(), e),
    };
    let close = |sid: &str| {
        let path = format!("/api/ai/sessions/{sid}");
        move || {
            let _ = api.json_timeout(Method::DELETE, &path, None, Some(Duration::from_secs(10)));
        }
    };
    let (sid, open) = loop {
        slots.enter();
        // 被 Ctrl+C 時也要關掉：不然它在伺服器上閒置十分鐘才收，一直佔著名額。/ Closed on Ctrl+C too, or it idles on the server for ten minutes holding a slot.
        let opening = undo.opening();
        match api.json(Method::POST, "/api/ai/sessions", Some(&json!({ "tunnel_id": id, "username": account }))) {
            Ok(v) => {
                let sid = s(&v, "id").to_string();
                let open = opening.opened(close(&sid));
                break (sid, open);
            }
            // 名額滿了而且是我們自己佔的：等一個跑完再試。/ Full, and by our own targets: try again when one ends.
            Err(e) if is_session_limit(&e) => {
                // 沒開成；下面可能要等很久，停下來時不必等它。/ It did not open; what follows may wait long, and a stop need not wait for it.
                drop(opening);
                if !slots.refused() {
                    return fail(account, e);
                }
            }
            Err(e) => {
                slots.leave();
                return fail(account, e);
            }
        }
    };
    let body = json!({ "command": command, "timeout_s": timeout.min(600) });
    let deadline = std::time::Instant::now().plus(Duration::from_secs(600));
    let result = loop {
        // session 開到一半被叫停：開好了也不送指令。/ Stopped while the session was opening: it did open, but the command is not sent.
        undo.go_on();
        match api.json_timeout(Method::POST, &format!("/api/ai/sessions/{sid}/exec"), Some(&body), Some(Duration::from_secs(timeout.min(600).saturating_add(120)))) {
            Ok(v) => break Ok(v),
            Err(e) => {
                let msg = format!("{e:#}");
                // 指令規則要核准：`--wait-approval` 時每 10 秒再問一次（核准一次只能跑一次、10 分鐘內）。
                // Held for approval: with --wait-approval ask again every 10 s (an approval is good for one run within 10 minutes).
                if wait && msg.contains("is waiting in Telepy") && std::time::Instant::now() < deadline {
                    eoutln!("{}", tr!("[{name}] waiting for approval…"));
                    std::thread::sleep(Duration::from_secs(10));
                    continue;
                }
                break Err(msg);
            }
        }
    };
    close(&sid)();
    undo.done(open);
    slots.leave();
    Outcome { name, account, result }
}

fn exec_jobs(api: &Api, targets: &[String], labels: &[String], group: Option<&str>, user: Option<&str>) -> Result<Vec<Job>> {
    let d = dashboard(api)?;
    let mut jobs: Vec<Job> = Vec::new();
    // 什麼都沒指定、而且只看得到一條通道（通道 token）：就是它。/ Nothing named and only one tunnel in sight (a tunnel token): that one.
    let only: Vec<String> = if targets.is_empty() && labels.is_empty() && group.is_none() && d.tunnels.len() == 1 { vec![String::new()] } else { Vec::new() };
    for raw in targets.iter().chain(&only) {
        let (t, acc) = resolve(&d.tunnels, raw)?;
        jobs.push(Job { tunnel: t, account: acc.or_else(|| user.map(str::to_string)) });
    }
    if !labels.is_empty() || group.is_some() {
        let more = filter_tunnels(api, &d, labels, group, false)?;
        if more.is_empty() {
            bail!(ts!("No tunnels match those labels / that group.\n  `telepy ls` shows each tunnel's labels and group."));
        }
        for t in more {
            if !jobs.iter().any(|j| j.tunnel.at("id") == t.at("id")) {
                jobs.push(Job { tunnel: t, account: user.map(str::to_string) });
            }
        }
    }
    if jobs.is_empty() {
        bail!(ts!("Name a tunnel, or pick tunnels with --label / --group."));
    }
    Ok(jobs)
}

pub(crate) fn exec(api: &Api, a: &ExecArgs) -> Result<i32> {
    let jobs = exec_jobs(api, &a.targets, &a.label, a.group.as_deref(), a.user.as_deref())?;
    let command = command_line(&a.command);
    run_jobs(api, &jobs, &command, a.timeout, a.wait_approval, a.json)
}

/// 每個目標一個 thread（超過伺服器每人 session 上限的目標排隊，見 [`Slots`]）；一個目標就照原樣印輸出，多個就每行加 `名稱 | ` 前綴。結束碼：一個目標 = 它的、多個 = 有任何失敗就 1。
/// One thread per target; a single target prints its output as is, several get a `name | ` prefix per line.
pub(super) fn run_jobs(api: &Api, jobs: &[Job], command: &str, timeout: u64, wait: bool, as_json: bool) -> Result<i32> {
    let single = jobs.len() == 1;
    let stdout = std::sync::Mutex::new(());
    let slots = Slots::default();
    let undo = Undo::default();
    let stopped = |open: usize| if open == 0 { ts!("Stopped.").to_string() } else { ts!("Stopped. A command that had already started may still finish on its device.").to_string() };
    let outcomes: Vec<Outcome> = guarded(&undo, stopped, || std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .enumerate()
            .map(|(i, job)| {
                let (stdout, slots, undo) = (&stdout, &slots, &undo);
                scope.spawn(move || {
                    let o = run_on(api, undo, job, command, timeout, wait, slots);
                    if !as_json {
                        let _g = stdout.locked();
                        print_outcome(&o, single, color::prefix(i));
                    }
                    o
                })
            })
            .collect();
        // 一個目標的 thread 自己出錯（panic）：算它失敗，其他目標的結果照樣回報。/ A target whose thread panicked counts as failed; the others still report.
        let stopped = |job: &Job| Outcome { name: name_of(&job.tunnel).to_string(), account: job.account.clone().unwrap_or_default(), result: Err(ts!("stopped unexpectedly").to_string()) };
        handles.into_iter().zip(jobs).map(|(h, job)| h.join().unwrap_or_else(|_| stopped(job))).collect()
    }));
    let code_of = |o: &Outcome| match &o.result {
        Ok(v) => v["exit_code"].as_i64().unwrap_or(if v["timed_out"].as_bool() == Some(true) { 124 } else { 1 }) as i32,
        Err(_) => 255,
    };
    if as_json {
        let out: Vec<Value> = outcomes
            .iter()
            .map(|o| match &o.result {
                Ok(v) => json!({ "tunnel": o.name, "account": o.account, "ok": code_of(o) == 0, "result": v }),
                Err(e) => json!({ "tunnel": o.name, "account": o.account, "ok": false, "error": e }),
            })
            .collect();
        print_json(&Value::Array(out))?;
    }
    if let (true, Some(only)) = (single, outcomes.first()) {
        return Ok(code_of(only));
    }
    let failed = outcomes.iter().filter(|o| code_of(o) != 0).count();
    if !as_json {
        let ok = tr!("{} ok", outcomes.len().saturating_sub(failed));
        let bad = tr!("{failed} failed");
        eoutln!("{}{}{}", color::err(color::GOOD, &ok), ts!(", "), if failed > 0 { color::err(color::BAD, &bad) } else { bad });
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

fn print_outcome(o: &Outcome, single: bool, style: anstyle::Style) {
    // 前綴上色，裝置的輸出原樣轉過去（不管它有沒有自己的顏色碼）。/ The prefix is coloured; the device's output passes through as is.
    let prefix = if single { String::new() } else { format!("{} {} ", color::out(style, &o.name), color::out(color::DIM, "|")) };
    let eprefix = if single { String::new() } else { format!("{} {} ", color::err(style, &o.name), color::err(color::DIM, "|")) };
    let emit = |text: &str, err: bool| {
        if text.is_empty() {
            return;
        }
        if single {
            if err {
                eout!("{text}");
            } else {
                out!("{text}");
            }
            return;
        }
        for line in text.lines() {
            if err {
                eoutln!("{eprefix}{line}");
            } else {
                outln!("{prefix}{line}");
            }
        }
    };
    match &o.result {
        Ok(v) => {
            emit(s(v, "stdout"), false);
            emit(s(v, "stderr"), true);
            if v["truncated"].as_bool() == Some(true) {
                eoutln!("{eprefix}{}", color::err(color::WARN, ts!("(output truncated; the start and the end are kept)")));
            }
            if v["timed_out"].as_bool() == Some(true) {
                eoutln!("{eprefix}{}", color::err(color::WARN, ts!("(timed out and killed)")));
            }
            if !single {
                let code = v["exit_code"].as_i64();
                let text = format!("exit {}", code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()));
                eoutln!("{eprefix}{}", color::err(if code == Some(0) { color::GOOD } else { color::BAD }, &text));
            }
        }
        Err(e) => eoutln!("{eprefix}{} {e}", color::err(color::BAD, ts!("error:"))),
    }
    let _ = std::io::stdout().flush();
}
