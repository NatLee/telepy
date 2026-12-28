//! `telepy login` / `logout` / `whoami`，以及通道 token 的身分（哪些指令它不能跑）。
//! `telepy login` / `logout` / `whoami`, and a tunnel token's identity (the commands it may not run).

use super::*;

// ---------------------------------------------------------------- login

/// 從檔案讀 token：去掉前後空白（檔案結尾常有換行）；空的或看起來不是 token 就說清楚。
/// Read a token from a file: surrounding whitespace dropped (files often end in a newline); empty or not a token is said plainly.
pub(crate) fn read_token_file(path: &Path) -> Result<String> {
    let text = std::fs::read_to_string(path).with_context(|| tr!("cannot read the token file {}", path.display()))?;
    token_from_text(&text).map_err(|e| anyhow!(tr!("{e} ({path})", path = path.display())))
}

/// 一段文字裡的 token（純函式）。/ The token in a piece of text (pure).
pub fn token_from_text(text: &str) -> std::result::Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(ts!("the token file is empty").into());
    }
    if !t.starts_with("tpt_") || t.contains(char::is_whitespace) {
        return Err(ts!("that is not a Telepy API token (one line starting with tpt_)").into());
    }
    Ok(t.to_string())
}

/// 全域的 token 是從哪來的（純函式）：`--token` 與 `TELEPY_TOKEN` 是同一個參數，打的那一行（`line`）上沒寫的就是環境變數給的；
/// `--token-file` 與 `TELEPY_TOKEN_FILE` 同理。
/// Where the global token came from (pure): `--token` and `TELEPY_TOKEN` are one argument, and what isn't on the typed
/// line (`line`) came from the environment; likewise `--token-file` and `TELEPY_TOKEN_FILE`.
pub(crate) fn token_source(token: Option<&str>, token_file: Option<&Path>, line: &crate::cli_def::OnTheLine) -> Option<&'static str> {
    match (token, token_file) {
        (Some(_), _) => Some(if line.token { "--token" } else { "TELEPY_TOKEN" }),
        (None, Some(_)) => Some(if line.token_file.is_some() { "--token-file" } else { "TELEPY_TOKEN_FILE" }),
        (None, None) => None,
    }
}

/// `--device` / `--no-device` 和 token 一起給：token 登入用不到它們，別悄悄改成 token 登入（純函式）。
/// `--device` / `--no-device` with a token: a token sign-in has no use for them, so it doesn't quietly become one (pure).
pub fn device_flag_refusal(device_flag: bool, with_token: bool, global: Option<&str>) -> Option<String> {
    let source = if with_token { Some("--with-token") } else { global }?;
    device_flag.then(|| {
        tr!("--device and --no-device choose how a browser sign-in is approved, but a token was given ({source}), which would sign in with that token instead. Drop {source} to sign in through the browser or with a code, or drop --device / --no-device to sign in with the token.")
    })
}

/// `telepy login` 沒寫網址：`--server` / `TELEPY_URL` 就是它。只有在終端機上才會走到這裡還沒有網址（不然 clap 已經
/// 印說明結束了），所以腳本的行為一個字都沒變。
/// `telepy login` without an address: `--server` / `TELEPY_URL` is it. Only on a terminal does a line get here
/// without one (elsewhere clap has printed the help and left), so nothing changes for a script.
pub(crate) fn login_at(mut a: LoginArgs, server: Option<&str>, global_token: Option<&str>, token_from: Option<&str>) -> Result<()> {
    if a.url.is_none() {
        if let Some(server) = server.map(str::trim).filter(|s| !s.is_empty()).map(creds::normalize_server) {
            // 從指令清單選進來的：照打就能跑的那一行還沒印過。/ Come here through the command list: the line that runs when typed has not been printed yet.
            if pick::came_up() {
                choose::say(&["login"], None, std::slice::from_ref(&server));
            }
            a.url = Some(server);
        }
    }
    login(a, global_token, token_from)
}

pub(crate) fn login(a: LoginArgs, global_token: Option<&str>, token_from: Option<&str>) -> Result<()> {
    if let Some(refusal) = device_flag_refusal(a.device || a.no_device, a.with_token.is_some(), global_token.filter(|t| !t.is_empty()).and(token_from)) {
        bail!("{refusal}");
    }
    // 第一次登入先問要哪個語言，之後的字就都是那個語言；用 token 登入的多半是腳本，不問。
    // The first sign-in asks for the language first, so everything after it is in it; a token sign-in is mostly a script's and asks nothing.
    if a.with_token.is_none() && global_token.is_none_or(str::is_empty) {
        lang::at_login()?;
    }
    // 沒寫網址、又有人可以問：問到一個真的是 Telepy 的為止，然後印出照打就能跑的那一行。
    // No address and someone to ask: asked until it is a Telepy's, then the line that runs when typed is printed.
    let (server, meta) = match a.url.as_deref() {
        Some(url) => (creds::normalize_server(url), None),
        None if pick::may_ask(false) => {
            let (server, meta) = address::ask(false)?;
            choose::say(&["login"], None, std::slice::from_ref(&server));
            (server, Some(meta))
        }
        None => bail!(ts!("Which server? Give its address: telepy login <url>")),
    };
    sign_in_to(server, meta, a, global_token, None)
}

/// 登入這一台：`meta` = 已經拿到的登入設定（問網址時問來的），沒有就自己去要；`before` = 請人核可之前說什麼（[`oauth::Ask`]）。
/// 別的指令在門口替人登入（`cmd/door.rs`）、為一個缺的權限重新登入（`cmd/allowed.rs`）也走這裡。
/// Sign in to this server: `meta` = its sign-in settings when they are at hand already (fetched while asking for the
/// address), else they are fetched here; `before` = what to say before asking for the approval ([`oauth::Ask`]). A command
/// signing the person in at its door (`cmd/door.rs`), or signing in again for a permission that is missing
/// (`cmd/allowed.rs`), comes this way too.
pub(crate) fn sign_in_to(server: String, meta: Option<oauth::Meta>, a: LoginArgs, global_token: Option<&str>, before: Option<&dyn Fn(bool) -> Vec<String>>) -> Result<()> {
    // `--with-token -`：從標準輸入讀（不會留在 shell 的歷史裡）。/ `--with-token -`: read from standard input (stays out of the shell history).
    let with_token = match a.with_token.as_deref() {
        Some("-") => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).context(ts!("reading the token from standard input"))?;
            Some(token_from_text(&text).map_err(|e| anyhow!(tr!("{e} (standard input)")))?)
        }
        _ => a.with_token,
    };
    // `telepy login <url> --token tpt_…`（全域的 --token / TELEPY_TOKEN）或 `--with-token`。/ Either spelling.
    let token = with_token.or_else(|| global_token.map(str::to_string)).filter(|t| !t.is_empty());
    let (kind, secret, client_id) = match token {
        Some(t) => {
            if !t.starts_with("tpt_") {
                bail!(ts!("That does not look like a Telepy API token (they start with tpt_).\n  Make one in the Telepy web app: a personal token on the API page, a tunnel token on the tunnel's page (Access)."));
            }
            (Kind::Token, creds::Secret { access: t, refresh: None, expires_at: None }, None)
        }
        None => {
            // 只有沒加 --scope 的預設才會被調整；自己指定的原樣送出（伺服器不認得就會說）。
            // Only the default (no --scope) is fitted; an explicit list goes as is, and the server says so if it doesn't know one.
            let optional: &[&str] = if a.scope == DEFAULT_SCOPE { OPTIONAL_DEFAULT_SCOPES } else { &[] };
            // `--device` / `--no-device`；兩個都沒給 = oauth 自己判斷（SSH 連線裡、伺服器有開就用代碼）。
            // `--device` / `--no-device`; neither = oauth decides (a code in an SSH session when the server offers it).
            let device = if a.device { Some(true) } else if a.no_device { Some(false) } else { None };
            let ask = oauth::Ask { device, no_browser: a.no_browser, before };
            let l = match meta {
                Some(meta) => oauth::login_with(&server, meta, &a.scope, optional, ask)?,
                None => oauth::login(&server, &a.scope, optional, ask)?,
            };
            (Kind::Oauth, l.secret, Some(l.client_id))
        }
    };
    let probe = Api::with_token(&server, &secret.access)?;
    let me = ui::wait(ts!("Checking the sign-in"), || probe.get("/api/auth/user/profile")).context(ts!("check the sign-in"))?;
    let mut profile = creds::Profile { server: server.clone(), kind, client_id, username: Some(s(&me, "username").to_string()), store: None };
    let store = {
        // 別的 telepy 正在換上一個登入的話，等它存好，才不會寫在這一個上面；一直等不到也照寫，人都登入好了。
        // Another telepy may be renewing the last sign-in: once that is stored it can't land on top of this one. A turn that never comes doesn't stop it: the person has signed in.
        let alone = ui::wait(ts!("Checking the sign-in"), || creds::alone(None)).unwrap_or_default();
        let store = alone.save(&profile, &secret)?;
        profile.store = Some(store.to_string());
        creds::save_profile(&profile)?;
        // 登出之後還記得是哪一台，下次 `telepy login` 拿來當預設值；記不下來也不擋登入。
        // Remembered past a sign-out, as the next `telepy login`'s default; failing to note it doesn't stop the sign-in.
        let _ = prefs::set_last_server(&server);
        store
    };
    // 可能換了人：上一個人的名字不留給補完與範例，上一個登入留著的連線也收掉。/ It may be someone else now: the last person's names don't stay for completion and the examples, and the connections kept under the last sign-in are ended.
    complete::forget();
    #[cfg(unix)]
    super::ssh_keep::stop_all();
    let msg = if store == "keyring" {
        tr!("Signed in to {server} as {} (credentials in the system keyring).", s(&me, "username"))
    } else {
        tr!("Signed in to {server} as {} (credentials in the config file).", s(&me, "username"))
    };
    match tapi::paint_for(color::Stream::Err) {
        // 終端機：Tapi 揮手，訊息在旁邊；不是終端機時輸出跟以前一樣。/ A terminal gets Tapi waving beside it; otherwise unchanged.
        Some(paint) => {
            // 十字髮夾用帳號選的顏色（「每天換一個」照 UTC 日期）。/ The clips wear the account's colour.
            let clip = mascot::clip_color(mascot::clip_name(s(&me, "tapi_color"), mascot::unix_day()));
            for line in tapi::beside(&mascot::render_with(mascot::WAVE, paint, clip), &[&msg], tapi::columns(tapi::Out::Stderr)) {
                eoutln!("{line}");
            }
        }
        None => ui::say(ui::Mark::Ok, &msg),
    }
    Ok(())
}

pub(crate) fn logout() -> Result<()> {
    // 留著的連線是登入著的：先收掉，沒登入也收（上一次登出到一半的）。/ Kept connections are signed in: they go first, also when not signed in (left by a sign-out that was cut short).
    #[cfg(unix)]
    super::ssh_keep::stop_all();
    let Some(p) = creds::load_profile() else {
        ui::say(ui::Mark::Off, ts!("Not signed in."));
        return Ok(());
    };
    ui::wait(ts!("Signing out"), || {
        // 別的 telepy 正在換新的話，等它存好：要撤銷、要忘掉的是那一把。/ Another telepy may be renewing it: what it stores is the one to revoke and forget.
        let _alone = creds::alone(None);
        let of_the_browser = p.client_id.as_deref().and_then(|client| Some((creds::load_secret(&p)?.refresh?, client)));
        if let Some((refresh, client)) = of_the_browser {
            // 盡力撤銷（伺服器連不上也照樣忘掉本機的）。/ Best effort; local state is forgotten anyway.
            let _ = api::http_client()?.post(format!("{}/api/oauth/revoke", p.server)).form(&[("token", refresh.as_str()), ("client_id", client)]).send();
        }
        creds::forget(&p.server)
    })?;
    complete::forget();
    ui::say(ui::Mark::Ok, &tr!("Signed out of {}.", p.server));
    if p.kind == Kind::Token {
        ui::hint(ts!("The API token itself still works until you revoke it in Telepy (the API page → Your tokens)."));
    }
    Ok(())
}

/// 通道 token（屬於一條通道、不屬於任何人）：profile 的 `credential.machine` → (通道名稱, 裝置上的帳號)。
/// A tunnel token (it belongs to one tunnel, not to a person): the profile's `credential.machine` → (tunnel, account).
pub fn machine_of(me: &Value) -> Option<(String, String)> {
    let m = me.get("credential")?.get("machine").filter(|m| m.is_object())?;
    let tunnel = m["tunnel_name"].as_str().map(str::to_string).unwrap_or_else(|| format!("#{}", m["tunnel_id"]));
    Some((tunnel, m["account"].as_str().unwrap_or("-").to_string()))
}

/// `telepy ssh` 那一類指令走的是 SSH，要一把屬於某個人的 SSH 金鑰；通道 token 沒有，所以先說清楚、指到能用的指令。
/// `telepy ssh` and its kind go over SSH and need a person's SSH key; a tunnel token has none, so this says so
/// first and points at the commands that work.
pub fn machine_refusal(command: &str, tunnel: &str) -> String {
    tr!(
        "telepy {command} needs a personal SSH key, and a tunnel token has none: it belongs to the tunnel \"{tunnel}\", not to a person.\n\
         Use these with a tunnel token instead:\n  telepy exec {tunnel} -- <command>   run a command\n  telepy cp <from> <to>               copy files\n  telepy proxy {tunnel}                reach what the device can reach (needs proxy:use)\n  telepy vpn {tunnel}                  send everything, or some networks, through it (needs proxy:use)"
    )
}

/// 用 token 時先問一次自己是誰：是通道 token 就拒絕 SSH 類的指令。瀏覽器登入不多打這一趟。
/// With a token, ask once who this is and refuse the SSH commands for a tunnel token. Browser sign-ins skip the call.
pub(crate) fn refuse_machine(api: &Api, command: &str) -> Result<()> {
    if !api.uses_token() {
        return Ok(());
    }
    // 問不到就照舊往下走，讓原本的錯誤說話。/ When the answer can't be had, carry on and let the usual error speak.
    let Ok(me) = api.get("/api/auth/user/profile") else { return Ok(()) };
    match machine_of(&me) {
        Some((tunnel, _)) => bail!("{}", machine_refusal(command, &tunnel)),
        None => Ok(()),
    }
}

/// 憑證的代理目的地清單，給人看的一行（沒有清單 = None）。/ A credential's proxy destinations as one line (None = no list).
fn destinations_of(c: &Value) -> Option<String> {
    let list: Vec<&str> = c["proxy_destinations"].as_array()?.iter().filter_map(Value::as_str).collect();
    Some(list.join(ts!(", ")))
}

pub(crate) fn whoami(api: &Api, as_json: bool) -> Result<()> {
    let me = ui::wait(ts!("Asking Telepy who you are"), || api.get("/api/auth/user/profile"))?;
    if as_json {
        return print_json(&json!({ "server": api.server, "user": me }));
    }
    if ui::human() {
        let mut g = ui::Group::new("");
        // 通道 token 不是誰的帳號：說它是哪條通道的機器、以哪個帳號登入裝置。/ A tunnel token is nobody's account: name its tunnel and its account on the device.
        match machine_of(&me) {
            Some((tunnel, account)) => {
                g.row(ts!("tunnel token"), tunnel).styled(color::BOLD);
                g.row(ts!("logs in as"), account);
            }
            None => {
                g.row(ts!("account"), s(&me, "username")).styled(color::BOLD);
            }
        }
        g.row(ts!("server"), api.server.clone());
        if let Some(c) = me.get("credential").filter(|c| c.is_object()) {
            g.row(ts!("signed in"), tr!("via {}", s(c, "name")));
            let scopes: Vec<&str> = c["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            // 一行放四個，不讓一長串 scope 被終端機折得亂七八糟。/ Four a line, so a long run of scopes is never wrapped at random.
            for chunk in scopes.chunks(4) {
                g.row(ts!("scopes"), chunk.join("  "));
            }
            g.row(ts!("tunnels"), c["tunnel_ids"].as_array().map(|a| ui::count(a.len(), noun::TUNNEL)).unwrap_or_else(|| ts!("every tunnel").into()));
            if let Some(only) = destinations_of(c) {
                g.row(ts!("proxy only to"), only);
            }
            if let Some(e) = c["expires_at"].as_str() {
                let soon = table::parse_iso(e).is_some_and(|t| t.saturating_sub(now()) <= 3 * 86_400);
                let row = g.row(ts!("expires"), ui::moment(e, now()));
                if soon {
                    row.styled(color::WARN);
                }
            } else if c["never_expires"].as_bool() == Some(true) {
                // 不會到期：只有撤銷才會停，所以標出來。/ Never expires: only a revoke stops it, so it is marked.
                g.row(ts!("expires"), ts!("never")).styled(color::WARN);
            }
        }
        ui::print(&[g]);
        return Ok(());
    }
    match machine_of(&me) {
        Some((tunnel, account)) => outln!("tunnel token of {} (logs in as {account}) on {}", color::out(color::BOLD, &tunnel), api.server),
        None => outln!("{} on {}", color::out(color::BOLD, s(&me, "username")), api.server),
    }
    if let Some(c) = me.get("credential").filter(|c| c.is_object()) {
        let scopes: Vec<&str> = c["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        outln!("  via {} · {}", s(c, "name"), scopes.join(" "));
        let tunnels = c["tunnel_ids"].as_array().map(|a| format!("{} tunnel(s)", a.len())).unwrap_or_else(|| "every tunnel".into());
        outln!("  tunnels: {tunnels}");
        if let Some(only) = destinations_of(c) {
            outln!("  proxy only to: {only}");
        }
        if let Some(e) = c["expires_at"].as_str() {
            outln!("  expires: {e}");
        } else if c["never_expires"].as_bool() == Some(true) {
            outln!("  expires: never");
        }
    }
    Ok(())
}
