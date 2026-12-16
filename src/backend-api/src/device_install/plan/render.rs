//! 產生新服務的檔案（systemd unit / launchd plist / procd init 腳本 / 迴圈腳本）與安裝、復原腳本。
//! Rendering the new service's file (systemd unit / launchd plist / procd init script / loop) and the install and
//! undo scripts.

use super::*;
use crate::tunnel_service::sh_quote;

/// 包裝腳本裡設定 User-Agent 的那一行（含換行）；沒設 = 空字串。/ The wrapper's User-Agent line (with its newline), or "".
pub fn ua_export(user_agent: Option<&str>) -> String {
    user_agent.map(|ua| format!("export TELEPY_USER_AGENT={ua}\n")).unwrap_or_default()
}

fn systemd_quote(arg: &str) -> String {
    let a = arg.replace('%', "%%");
    if a.contains(' ') {
        format!("\"{a}\"")
    } else {
        a
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 新服務的檔案路徑與內容。/ The new service file's path and content.
pub fn service_file(plan: &Plan, names: &Names, args: &[String]) -> (String, String) {
    // systemd / launchd 要絕對路徑。/ Units and plists need an absolute path.
    let program = service_program(plan, names);
    let exec = std::iter::once(program.clone()).chain(args.iter().cloned()).map(|a| systemd_quote(&a)).collect::<Vec<_>>().join(" ");
    match plan.method {
        Method::Systemd => (
            format!("/etc/systemd/system/{}", names.unit()),
            format!(
                "[Unit]\nDescription={}\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n\n[Service]\nUser={}\nExecStart={exec}\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=multi-user.target\n",
                names.description(),
                plan.run_user
            ),
        ),
        Method::SystemdUser => (
            format!("{}/.config/systemd/user/{}", plan.home, names.unit()),
            format!("[Unit]\nDescription={}\nStartLimitIntervalSec=0\n\n[Service]\nExecStart={exec}\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n", names.description()),
        ),
        Method::LaunchdDaemon | Method::LaunchdAgent => {
            let daemon = plan.method == Method::LaunchdDaemon;
            let path = if daemon { format!("/Library/LaunchDaemons/{}.plist", names.launchd_label()) } else { format!("{}/Library/LaunchAgents/{}.plist", plan.home, names.launchd_label()) };
            let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n");
            s.push_str(&format!("    <key>Label</key><string>{}</string>\n", names.launchd_label()));
            if daemon {
                s.push_str(&format!("    <key>UserName</key><string>{}</string>\n", xml(&plan.run_user)));
            }
            s.push_str("    <key>ProgramArguments</key>\n    <array>\n");
            for a in std::iter::once(&program).chain(args.iter()) {
                s.push_str(&format!("        <string>{}</string>\n", xml(a)));
            }
            // 沒有 StandardErrorPath：launchd 就把 ssh 印的東西丟掉，裝置上不會有一個越長越大的 log（見 `try_once_script`）。
            // No StandardErrorPath: launchd then throws away what ssh prints, so no log grows on the device.
            s.push_str("    </array>\n    <key>RunAtLoad</key><true/>\n    <key>KeepAlive</key><true/>\n    <key>ThrottleInterval</key><integer>10</integer>\n</dict>\n</plist>\n");
            (path, s)
        }
        // 跟一鍵加入裝的一樣：procd 管重啟（每次結束 10 秒後再起，永不放棄），stdout / stderr 進 logread。
        // The same shape the join installs: procd respawns 10 s after every exit, forever; output goes to logread.
        Method::Procd => {
            let cmd = std::iter::once(program.clone()).chain(args.iter().cloned()).map(|a| sh_quote(&a)).collect::<Vec<_>>().join(" ");
            let user = if plan.run_user == "root" { String::new() } else { format!("    procd_set_param user {}\n", sh_quote(&plan.run_user)) };
            (
                format!("/etc/init.d/{}", names.base()),
                format!(
                    "#!/bin/sh /etc/rc.common\n# {}\nUSE_PROCD=1\nSTART=99\nSTOP=10\n\nstart_service() {{\n    procd_open_instance\n    procd_set_param command {cmd}\n    procd_set_param respawn 3600 10 0\n    procd_set_param stdout 1\n    procd_set_param stderr 1\n    procd_set_param env HOME={}\n{user}    procd_close_instance\n}}\n",
                    names.description(),
                    sh_quote(&plan.home)
                ),
            )
        }
        // 迴圈不寫 log：啟動它的地方（`finish_install`、crontab）把輸出導到 /dev/null。/ The loop writes no log: where it
        // is started (`finish_install`, crontab) its output goes to /dev/null.
        Method::Loop => (format!("{}/.ssh/{}", plan.home, names.runner()), format!("#!/bin/sh\n# {}: reconnects forever.\nwhile :; do\n    {}\n    sleep 10\ndone\n", names.description(), loop_line(plan, &program, args))),
    }
}

/// 迴圈裡那一行 ssh 指令。/ The loop's ssh line.
fn loop_line(plan: &Plan, program: &str, args: &[String]) -> String {
    std::iter::once(if plan.spec.builtin.is_some() { program.to_string() } else { plan.spec.program.clone() }).chain(args.iter().cloned()).map(|a| sh_quote(&a)).collect::<Vec<_>>().join(" ")
}

/// 迴圈沒連上來時看為什麼。**裝置上不留 log**（裝置離線時每 10 秒一行、沒有上限，小機器的儲存空間會被吃光；通道發生
/// 過什麼事記在 Telepy 自己的 Logs），所以把同一道指令在前景跑一次、最多 12 秒，印出它最後幾行。**不帶 `-R`**：這一次
/// 不可能變成通道或交接的備援，只看連線與驗證哪裡失敗（內建 client 沒有不帶轉發的跑法：None）。輸出先進金鑰旁的
/// 暫存檔（`Names::try_log`，復原也會刪）而不是管線：指令留下的小幫手不會讓這次 exec 等下去；讀完就刪。
/// Why a loop did not connect. **No log is kept on the device** (an offline device would add a line every 10 s with no
/// limit, which fills a small machine's storage; what happened to a tunnel is in Telepy's own Logs), so the same
/// command runs once in the foreground, 12 s at most, and its last lines are printed. **Without its `-R`**: this run
/// can never become the tunnel or a handover's standby; it only shows where connecting or logging in fails (the
/// built-in client has no way to run without a forward: None). The output goes to a temporary file next to the key
/// (`Names::try_log`, which an undo deletes too), not a pipe, so a helper the command leaves behind cannot keep this
/// exec waiting; the file is deleted after reading.
pub fn try_once_script(plan: &Plan, names: &Names, args: &[String]) -> Option<String> {
    if plan.spec.builtin.is_some() {
        return None;
    }
    // `-R` 和它後面的那個值都拿掉。/ `-R` and the value after it both go.
    let at = args.iter().position(|a| a == "-R")?;
    let plain: Vec<String> = args.iter().enumerate().filter(|(i, _)| *i != at && i.checked_sub(1) != Some(at)).map(|(_, a)| a.clone()).collect();
    let program = service_program(plan, names);
    let file = sh_quote(&format!("{}/.ssh/{}", plan.home, names.try_log()));
    Some(format!(
        "F={file}\n( umask 077; : > \"$F\" )\n{} >> \"$F\" 2>&1 </dev/null &\nP=$!\n( sleep 12; kill \"$P\" 2>/dev/null ) >/dev/null 2>&1 &\nW=$!\nwait \"$P\" 2>/dev/null\nkill \"$W\" 2>/dev/null\ntail -n 15 \"$F\" 2>/dev/null\nrm -f \"$F\"\n",
        loop_line(plan, &program, &plain)
    ))
}

/// 安裝腳本：寫 known_hosts（與 WebSocket 載具）、寫服務檔、啟動。每個結果一行 `TELEPY|…`。
/// The install script: known_hosts (and the WebSocket carrier), the service file, start it.
/// `plain` = 沒有載體的參數（換成自動、裝置卻沒有任何載體時裝這個，只走 SSH 的 port，回報 `note no_carrier`）；None = 沒有
/// 載體就停下來。/ `plain` = the arguments without the carrier: installed instead when the device has no carrier at all
/// (the SSH port only, reported as `note no_carrier`); None = stop without one.
pub fn install_script(plan: &Plan, names: &Names, args: &[String], known_hosts: &str, plain: Option<&[String]>) -> String {
    let (path, content) = service_file(plan, names, args);
    let ssh_dir = format!("{}/.ssh", plan.home);
    let kh = format!("{ssh_dir}/{}", names.known_hosts());
    let sudo = if plan.sudo { "sudo -n " } else { "" };
    let owner = format!("{}:$(id -gn {} 2>/dev/null || echo {})", plan.run_user, sh_quote(&plan.run_user), sh_quote(&plan.run_user));
    let mut s = String::from("# telepy-install-tunnel: run by Telepy over SSH to give this tunnel's service private names.\nout() { printf 'TELEPY|%s|%s|%s\\n' \"$1\" \"$2\" \"$3\"; }\n");
    s.push_str(&format!("S='{sudo}'\nexport XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n"));
    // 檔案：先寫到旁邊的暫存檔再改名，寫一半的不會被服務讀到。/ Files: written beside, then renamed.
    s.push_str("put() { $S mkdir -p \"$(dirname \"$1\")\" && printf '%s' \"$2\" | $S tee \"$1.telepy-new\" >/dev/null && $S chmod \"$3\" \"$1.telepy-new\" && $S mv -f \"$1.telepy-new\" \"$1\" && out wrote file \"$1\" || { out failed file \"$1\"; exit 0; }; }\n");
    if !known_hosts.is_empty() {
        s.push_str(&format!("put {} {} 644\n", sh_quote(&kh), sh_quote(known_hosts)));
    }
    if plan.spec.builtin.is_some() {
        // 內建的 client 就是它自己的載體：把現在跑的那個 binary 複製到新名稱（不必再下載，舊的也還在跑）。
        // The built-in client is its own carrier: copy the running binary to the new name (no download; the old one
        // keeps running).
        let from = &plan.spec.program;
        let to = format!("{ssh_dir}/{}", names.ws_bin());
        if *from != to {
            s.push_str(&format!(
                "[ -f {f} ] || {{ out failed carrier {f}; exit 0; }}\n$S cp -f {f} {t}.telepy-new && $S chmod 700 {t}.telepy-new && $S mv -f {t}.telepy-new {t} && out wrote file {t} || {{ out failed file {t}; exit 0; }}\n",
                f = sh_quote(from),
                t = sh_quote(&to),
            ));
        }
    } else if let Some(c) = plan.route_carrier() {
        // 新的載體：先在裝置上下載這台機器的預編 telepy-carrier（curl / wget / uclient-fetch，核對 Telepy 給的 sha256，
        // 跑一次 --version），沒有再用 python3（程式內容由這裡帶過去）；兩者都沒有就看 `plain`：裝沒有載體的版本（只走
        // SSH 的 port，回報 note no_carrier）或停下來（舊服務完全沒動）。包裝腳本寫死路徑（服務的 PATH 可能很短）。
        // The new carrier: the device downloads the prebuilt telepy-carrier for its platform (curl / wget / uclient-fetch,
        // checked against the sha256 Telepy publishes, run once with --version), else python3 (the program travels in
        // this script); with neither, `plain` decides: the carrier-less service (the SSH port only, `note no_carrier`)
        // or stop (the old service untouched). The wrapper pins paths (a service's PATH may be short).
        let to_sh = format!("{ssh_dir}/{}", names.ws_sh());
        let to_py = format!("{ssh_dir}/{}", names.ws_py());
        let to_bin = format!("{ssh_dir}/{}", names.ws_bin());
        s.push_str("fetch() { if command -v curl >/dev/null 2>&1; then curl -fsSL \"$1\" -o \"$2\"; elif command -v wget >/dev/null 2>&1; then wget -q -O \"$2\" \"$1\"; elif command -v uclient-fetch >/dev/null 2>&1; then uclient-fetch -q -O \"$2\" \"$1\"; else return 1; fi; }\n");
        s.push_str("carrier_ok() { chmod 755 \"$1\" 2>/dev/null || return 1; if [ -n \"$2\" ]; then if command -v sha256sum >/dev/null 2>&1; then g=$(sha256sum \"$1\" | cut -d' ' -f1); elif command -v shasum >/dev/null 2>&1; then g=$(shasum -a 256 \"$1\" | cut -d' ' -f1); elif command -v openssl >/dev/null 2>&1; then g=$(openssl dgst -sha256 \"$1\" | sed 's/^.*= *//'); else g=$2; fi; [ \"$g\" = \"$2\" ] || return 1; fi; \"$1\" --version >/dev/null 2>&1; }\n");
        s.push_str(&crate::scripts::carrier_case_sh());
        s.push_str(&format!(
            "WS_URL={url}\nWS_TMP=$(mktemp -d 2>/dev/null || echo \"$HOME/.telepy-carrier-tmp\"); mkdir -p \"$WS_TMP\"\nWS_CMD=\"\"\n\
             if [ -n \"$WS_TARGET\" ] && fetch \"$WS_URL/$WS_TARGET/sha256?soft=1\" \"$WS_TMP/sha\" && grep -q '^STATUS=200' \"$WS_TMP/sha\" && fetch \"$WS_URL/$WS_TARGET\" \"$WS_TMP/bin\" && carrier_ok \"$WS_TMP/bin\" \"$(sed -n 's/^SHA256=//p' \"$WS_TMP/sha\")\"; then\n\
             \x20   $S mv -f \"$WS_TMP/bin\" {bin} && $S chmod 700 {bin} && out wrote file {bin} && WS_CMD={bin} || {{ out failed file {bin}; exit 0; }}\n\
             elif PY=$(command -v python3 2>/dev/null); then\n\
             \x20   put {py} {program} 700\n\
             \x20   WS_CMD=\"$PY {py}\"\n\
             fi\nrm -rf \"$WS_TMP\"\n",
            url = sh_quote(&c.carrier_url),
            bin = sh_quote(&to_bin),
            py = sh_quote(&to_py),
            program = sh_quote(&c.program),
        ));
        let wrapper = format!(
            "put {ts} \"$(printf '#!/bin/sh\\n# %s: the way to Telepy (the SSH port first when --tcp is given).\\n%sexec %s %s\\n' {desc} {env} \"$WS_CMD\" {args})\" 700\n",
            ts = sh_quote(&to_sh),
            desc = sh_quote(&names.description()),
            env = sh_quote(&ua_export(c.user_agent.as_deref())),
            args = sh_quote(&c.args),
        );
        match plain {
            // 沒有載體：裝沒有小程式的版本，只走 SSH 的 port。/ No carrier: the carrier-less service, the SSH port only.
            Some(plain_args) => {
                let (_, plain_content) = service_file(plan, names, plain_args);
                let mode = if matches!(plan.method, Method::Loop | Method::Procd) { "755" } else { "644" };
                s.push_str(&format!(
                    "if [ -n \"$WS_CMD\" ]; then\n{wrapper}put {p} {c} {mode}\nelse\nout note no_carrier 'no prebuilt telepy-carrier for this machine and no python3: the SSH port only'\nput {p} {pc} {mode}\nfi\n",
                    p = sh_quote(&path),
                    c = sh_quote(&content),
                    pc = sh_quote(&plain_content),
                ));
                return finish_install(plan, names, s, &path, &kh, &owner);
            }
            None => {
                s.push_str("[ -n \"$WS_CMD\" ] || { out failed carrier 'no prebuilt telepy-carrier for this machine and no python3 on the device'; exit 0; }\n");
                s.push_str(&wrapper);
            }
        }
    } else if let Some((from_sh, from_py)) = carrier(plan).filter(|_| plan.route.is_none()) {
        let to_sh = format!("{ssh_dir}/{}", names.ws_sh());
        let to_py = format!("{ssh_dir}/{}", names.ws_py());
        s.push_str(&format!(
            "[ -f {fp} ] && [ -f {fs} ] || {{ out failed carrier {fs}; exit 0; }}\nput {tp} \"$(cat {fp})\" 700\nput {ts} \"$(sed 's#{fpe}#{tpe}#g' {fs})\" 700\n",
            fp = sh_quote(&from_py),
            fs = sh_quote(&from_sh),
            tp = sh_quote(&to_py),
            ts = sh_quote(&to_sh),
            fpe = from_py.replace('#', ""),
            tpe = to_py.replace('#', ""),
        ));
    }
    let mode = match plan.method {
        Method::Loop => "700",
        Method::Procd => "755",
        _ => "644",
    };
    s.push_str(&format!("put {} {} {mode}\n", sh_quote(&path), sh_quote(&content)));
    finish_install(plan, names, s, &path, &kh, &owner)
}

/// 安裝腳本的後半：檔案歸屬、啟動服務。/ The install script's second half: ownership, then start the service.
fn finish_install(plan: &Plan, names: &Names, mut s: String, path: &str, kh: &str, owner: &str) -> String {
    let ssh_dir = format!("{}/.ssh", plan.home);
    let path = path.to_string();
    // 家目錄裡的檔案歸隧道的帳號。/ Files in the home belong to the tunnel's account.
    if plan.sudo || plan.account == "root" {
        let mut owned = vec![kh.to_string()];
        if plan.has_carrier() {
            owned.push(format!("{ssh_dir}/{}", names.ws_sh()));
            owned.push(format!("{ssh_dir}/{}", names.ws_py()));
            owned.push(format!("{ssh_dir}/{}", names.ws_bin()));
        }
        if !plan.method.system() {
            owned.push(path.clone());
        }
        let list = owned.iter().map(|p| sh_quote(p)).collect::<Vec<_>>().join(" ");
        s.push_str(&format!("for f in {list}; do [ -e \"$f\" ] && $S chown {owner} \"$f\" 2>/dev/null; done\n"));
    }
    let unit = names.unit();
    let label = names.launchd_label();
    s.push_str(&match plan.method {
        Method::Systemd => format!("$S systemctl daemon-reload && $S systemctl enable {unit} >/dev/null 2>&1 && $S systemctl restart {unit} && out started systemd {unit} || out failed start {unit}\n"),
        Method::SystemdUser => format!("systemctl --user daemon-reload && systemctl --user enable {unit} >/dev/null 2>&1 && systemctl --user restart {unit} && out started systemd-user {unit} || out failed start {unit}\n"),
        Method::LaunchdDaemon => format!("$S launchctl bootout system/{label} >/dev/null 2>&1; $S chown root:wheel {p}; $S launchctl bootstrap system {p} && out started launchd {label} || out failed start {label}\n", p = sh_quote(&path)),
        Method::LaunchdAgent => format!(
            "D=gui/$(id -u); launchctl print \"$D\" >/dev/null 2>&1 || D=user/$(id -u); launchctl bootout \"$D/{label}\" >/dev/null 2>&1; launchctl bootstrap \"$D\" {p} && out started launchd {label} || out failed start {label}\n",
            p = sh_quote(&path)
        ),
        // 新服務用 start（procd 對還沒跑過的服務下 restart 會印誤導的 Not found）。/ `start` for a fresh service.
        Method::Procd => format!("$S chmod 755 {p} && $S {p} enable >/dev/null 2>&1; if $S {p} running >/dev/null 2>&1; then $S {p} restart; else $S {p} start; fi && out started procd {b} || out failed start {b}\n", p = sh_quote(&path), b = names.base()),
        Method::Loop => format!(
            "R={r}\nif command -v crontab >/dev/null 2>&1; then {{ crontab -l 2>/dev/null | grep -vF \"$R\"; printf '@reboot sh %s >/dev/null 2>&1\\n' \"$R\"; }} | crontab - && out wrote cron \"@reboot sh $R\"; fi\n\
             if command -v setsid >/dev/null 2>&1; then setsid sh \"$R\" </dev/null >/dev/null 2>&1 & else nohup sh \"$R\" </dev/null >/dev/null 2>&1 & fi\nout started loop \"$R\"\n",
            r = sh_quote(&path)
        ),
    });
    s.push_str("out done install ok\n");
    s
}

/// 復原：新服務沒連上來時，把剛裝的停掉、刪掉（舊的完全沒動）。/ Undo: stop and delete what was just installed.
pub fn undo_script(plan: &Plan, names: &Names) -> String {
    let (path, _) = service_file(plan, names, &[]);
    let ssh_dir = format!("{}/.ssh", plan.home);
    let sudo = if plan.sudo { "sudo -n " } else { "" };
    let unit = names.unit();
    let label = names.launchd_label();
    let mut s = format!("S='{sudo}'\nexport XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n");
    s.push_str(&match plan.method {
        Method::Systemd => format!("$S systemctl disable --now {unit} >/dev/null 2>&1\n"),
        Method::SystemdUser => format!("systemctl --user disable --now {unit} >/dev/null 2>&1\n"),
        Method::LaunchdDaemon => format!("$S launchctl bootout system/{label} >/dev/null 2>&1\n"),
        Method::LaunchdAgent => format!("launchctl bootout gui/$(id -u)/{label} >/dev/null 2>&1 || launchctl bootout user/$(id -u)/{label} >/dev/null 2>&1\n"),
        Method::Procd => format!("$S {p} stop >/dev/null 2>&1; $S {p} disable >/dev/null 2>&1\n", p = sh_quote(&path)),
        Method::Loop => format!(
            "R={r}\npkill -f \"[s]h $R\" 2>/dev/null; pkill -f '[t]elepy-{id}.known_hosts' 2>/dev/null\nif command -v crontab >/dev/null 2>&1 && crontab -l 2>/dev/null | grep -qF \"$R\"; then crontab -l 2>/dev/null | grep -vF \"$R\" | crontab -; fi\n",
            r = sh_quote(&path),
            id = names.id
        ),
    });
    let mut files = vec![path, format!("{ssh_dir}/{}", names.known_hosts()), format!("{ssh_dir}/{}", names.log()), format!("{ssh_dir}/{}", names.try_log())];
    if plan.has_carrier() {
        files.push(format!("{ssh_dir}/{}", names.ws_sh()));
        files.push(format!("{ssh_dir}/{}", names.ws_py()));
        files.push(format!("{ssh_dir}/{}", names.ws_bin()));
    }
    s.push_str(&format!("$S rm -f {}\n", files.iter().map(|f| sh_quote(f)).collect::<Vec<_>>().join(" ")));
    if plan.method == Method::Systemd {
        s.push_str("$S systemctl daemon-reload >/dev/null 2>&1\n");
    }
    if plan.method == Method::SystemdUser {
        s.push_str("systemctl --user daemon-reload >/dev/null 2>&1\n");
    }
    s.push_str("printf 'TELEPY|done|undo|ok\\n'\n");
    s
}
