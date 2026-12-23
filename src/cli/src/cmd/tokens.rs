//! `telepy api tokens` 與 `telepy api activity`（API 呼叫紀錄、`--follow`）。
//! `telepy api tokens` and `telepy api activity` (the API call log, `--follow`).

use super::*;

// ---------------------------------------------------------------- api tokens / activity

/// 本機時區（這一刻的位移）。/ This machine's UTC offset right now.
pub(super) fn local_offset() -> chrono::FixedOffset {
    *chrono::Local::now().offset()
}

pub(crate) fn api_cmd(api: &Api, a: ApiArgs) -> Result<()> {
    match a.action {
        ApiAction::Tokens { json: as_json } => {
            let list = ui::wait(ts!("Reading your tokens"), || api.get("/api/auth/tokens"))?.as_array().cloned().unwrap_or_default();
            if as_json {
                return print_json(&Value::Array(list));
            }
            if list.is_empty() {
                ui::say(ui::Mark::Off, ts!("No API tokens. Create one on the web app's API page."));
                return Ok(());
            }
            let (n, off) = (now(), local_offset());
            let rows: Vec<Vec<String>> = list.iter().map(|t| activity::token_row(t, n, off)).collect();
            // 上色照欄的位置，不照翻譯過的表頭。/ The colour goes by the column's place, not by its translated header.
            print_table(&activity::token_headers(), &rows, |col, text| match (col, text) {
                (activity::TOKEN_STATE_COLUMN, state) if state == lang::value::token("active") => color::GOOD,
                (activity::TOKEN_STATE_COLUMN, _) => color::DIM,
                (activity::TOKEN_ERRORS_COLUMN, n) if n != "0" => color::WARN,
                _ => color::PLAIN,
            });
            Ok(())
        }
        ApiAction::Activity(a) => api_activity(api, &a),
    }
}

/// 管理員才能看全站：把 403 admin_only 說清楚。/ Say plainly that the admin view needs an admin.
fn admin_only(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<api::HttpError>() {
        Some(h) if h.status == 403 && h.body.at("code") == "admin_only" => anyhow!(ts!("Only admins can see other people's API activity. Leave out --all / --user to see your own.")),
        _ => e,
    }
}

/// 一頁一頁往前翻（`before`），直到夠 `limit` 列、比 `since` 舊、或沒有了。`skip` 的列不算數。
/// Page back with `before` until `limit` rows, a row older than `since`, or the end. Rows `skip` hides don't count.
fn fetch_calls(api: &Api, f: &activity::Filters, limit: usize, since: Option<i64>, skip: impl Fn(&Value) -> bool) -> Result<Vec<Value>> {
    let mut out: Vec<Value> = Vec::new();
    let mut before: Option<i64> = None;
    loop {
        let want = limit.saturating_sub(out.len()).clamp(1, activity::PAGE_MAX);
        let v = api.get(&activity::query(f, want, before)).map_err(admin_only)?;
        let rows = v.at("calls").as_array().cloned().unwrap_or_default();
        for r in &rows {
            if since.is_some_and(|s| activity::call_time(r).is_some_and(|t| t < s)) {
                return Ok(out);
            }
            if skip(r) {
                continue;
            }
            out.push(r.clone());
            if out.len() >= limit {
                return Ok(out);
            }
        }
        match rows.last().and_then(|r| r["id"].as_i64()) {
            Some(last) if v.at("has_more").as_bool() == Some(true) => before = Some(last),
            _ => return Ok(out),
        }
    }
}

fn api_activity(api: &Api, a: &ActivityArgs) -> Result<()> {
    let mut f = activity::Filters { all: a.all || a.user.is_some(), status: a.status.clone(), method: a.method.clone(), ..Default::default() };
    if let Some(u) = &a.user {
        activity::user_filter(u, &mut f);
    }
    if let Some(t) = &a.api_token {
        let tokens = ui::wait(ts!("Reading your tokens"), || api.get("/api/auth/tokens"))?.as_array().cloned().unwrap_or_default();
        f.token_id = Some(activity::find_token(&tokens, t).map_err(|e| anyhow!(e))?);
    }
    let since = a.since.as_deref().map(|s| activity::parse_since(s, now())).transpose().map_err(|e| anyhow!(e))?;
    let show_user = f.all;
    let off = local_offset();
    if !a.follow {
        let rows = ui::wait(ts!("Reading the call log"), || fetch_calls(api, &f, a.limit as usize, since, |_| false))?;
        if a.json {
            return print_json(&Value::Array(rows));
        }
        if rows.is_empty() {
            ui::say(ui::Mark::Off, if f == (activity::Filters { all: f.all, ..Default::default() }) && since.is_none() { ts!("No API calls.") } else { ts!("No API calls match.") });
            return Ok(());
        }
        let cells: Vec<Vec<String>> = rows.iter().map(|c| activity::row(c, off, show_user)).collect();
        let headers = activity::headers(show_user);
        // 很多列的清單：視窗窄時先不印位址、花了多久、哪個 token，路由才看得完整。/ A list with many rows: a narrow window goes without the address, the duration and the token first, so the route stays readable.
        let status = activity::status_column(show_user);
        print_table_sparing(&headers, &cells, &[ts!("IP"), ts!("DURATION"), ts!("TOKEN")], |col, text| if col == status { color::status_code(text) } else { color::PLAIN });
        return Ok(());
    }
    // --follow：先印最近的（舊的在上，像 tail），再每 2 秒印新的；自己的輪詢不印。
    // --follow: the recent ones first (oldest on top, like tail), then new ones every 2 s; our own polling is hidden.
    let first = ui::wait(ts!("Reading the call log"), || fetch_calls(api, &f, a.limit as usize, since, activity::is_log_read))?;
    let mut last_id = first.iter().filter_map(|c| c["id"].as_i64()).max().unwrap_or(0);
    let emit = |c: &Value| -> Result<()> {
        if a.json {
            outln!("{}", serde_json::to_string(c)?);
        } else {
            outln!("{}", activity::follow_line(c, off, show_user));
        }
        telepy_carrier::out::flush();
        Ok(())
    };
    for c in first.iter().rev() {
        emit(c)?;
    }
    // 讀的那一方走了（`| head`）或寫不出去：不再看下去（Unix 的 SIGPIPE 會先結束我們，Windows 沒有）。
    // The reader left (`| head`) or it cannot be written: stop watching (on Unix SIGPIPE ends us first; Windows has none).
    if telepy_carrier::out::failed() {
        return Ok(());
    }
    if !a.json {
        eoutln!("{}", ts!("(watching for new calls every 2 s; Ctrl+C stops)"));
    }
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let page = match api.get(&activity::query(&f, activity::PAGE_MAX, None)) {
            Ok(v) => v,
            Err(e) => {
                // 登入失效 / 權限不足就停；網路抖一下就下次再試。/ Stop on auth errors; retry on a network hiccup.
                if e.downcast_ref::<api::HttpError>().is_some_and(|h| matches!(h.status, 401 | 403)) {
                    return Err(admin_only(e));
                }
                eoutln!("{}", tr!("(cannot reach the server: {e:#}; trying again)"));
                continue;
            }
        };
        let fresh: Vec<Value> = page.at("calls").as_array().cloned().unwrap_or_default().into_iter().filter(|c| c.at("id").as_i64().is_some_and(|i| i > last_id)).collect();
        if let Some(max) = fresh.iter().filter_map(|c| c["id"].as_i64()).max() {
            last_id = max;
        }
        for c in fresh.iter().rev().filter(|c| !activity::is_log_read(c)) {
            emit(c)?;
        }
        if telepy_carrier::out::failed() {
            return Ok(());
        }
    }
}
