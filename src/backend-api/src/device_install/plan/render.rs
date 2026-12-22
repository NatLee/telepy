//! 安裝、復原與試跑的腳本。檔案本身（設定檔、啟動腳本、服務檔）由裝置上那份共用的安裝程式寫
//! （`templates/telepy_install_lib.sh`，一鍵加入用的是同一份）；這裡只把值交給它。
//! The install, undo and trial scripts. The files themselves (settings, launcher, service file) are written on the
//! device by the shared installer (`templates/telepy_install_lib.sh`, the same text the join uses); this only hands
//! it the values.

use super::*;
use crate::tunnel_service::sh_quote;

/// 包裝腳本裡設定 User-Agent 的那一行（含換行）；沒設 = 空字串。/ The wrapper's User-Agent line (with its newline), or "".
pub fn ua_export(user_agent: Option<&str>) -> String {
    user_agent.map(|ua| format!("export TELEPY_USER_AGENT={ua}\n")).unwrap_or_default()
}

/// 共用安裝程式要的那幾個變數：代號、目錄、帳號、服務種類、怎麼寫系統檔。/ What the shared installer needs: the id,
/// the folder, the account, the kind of service and how a system file is written.
fn installer_vars(plan: &Plan, names: &Names) -> String {
    let (service, system) = match plan.method {
        Method::Systemd => ("systemd", 1),
        Method::SystemdUser => ("systemd-user", 0),
        Method::LaunchdDaemon => ("launchd", 1),
        Method::LaunchdAgent => ("launchd", 0),
        Method::Procd => ("procd", 1),
        Method::Loop => ("loop", 0),
    };
    format!(
        "TI_ID={id}\nTI_DIR={dir}\nTI_USER={user}\nTI_HOME={home}\nTI_SERVICE={service}\nTI_SYSTEM={system}\nTI_SUDO=$S\n",
        id = names.id,
        dir = sh_quote(&plan.dir()),
        user = sh_quote(&plan.run_user),
        home = sh_quote(&plan.home),
    )
}

/// 腳本開頭：回報用的 `out`、`sudo` 的寫法、`systemctl --user` 要的環境。/ A script's head: `out` for the report, how
/// sudo is written, what `systemctl --user` needs.
fn head(plan: &Plan, title: &str) -> String {
    let sudo = if plan.sudo { "sudo -n" } else { "" };
    format!("# {title}\nunset GREP_OPTIONS 2>/dev/null || true\nout() {{ printf 'TELEPY|%s|%s|%s\\n' \"$1\" \"$2\" \"$3\"; }}\nS='{sudo}'\nexport XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n")
}

/// 為什麼沒連上，給不留 log 的迴圈看的：請啟動腳本在前景跑一次同一道指令，限時，而且**不帶 `-R`**（這樣它不可能被算成
/// 隧道連上了、也不會被當成交接的備援；內建 client 沒有不帶 forward 的跑法：None）。輸出寫進金鑰旁邊的暫存檔
/// （`Names::try_log`，復原時也會刪），不接管線：指令留下的小程式握著管線的話，這次 exec 會一直等。讀完就刪。
/// Why it did not connect, for a loop that keeps no log: the launcher runs the same command once in the foreground,
/// with a time limit and **without its `-R`** (so the run can never be counted as the tunnel or become a handover's
/// standby; the built-in client has no way to run without a forward: None). The output goes to a temporary file
/// next to the key (`Names::try_log`, which an undo deletes too), not a pipe, so a helper the command leaves behind
/// cannot keep this exec waiting; the file is deleted after reading.
pub fn try_once_script(plan: &Plan, names: &Names) -> Option<String> {
    if plan.spec.builtin.is_some() {
        return None;
    }
    let file = sh_quote(&format!("{}/{}", plan.dir(), names.try_log()));
    let launcher = sh_quote(&format!("{}/{}", plan.dir(), names.runner()));
    Some(format!(
        "F={file}\n( umask 077; : > \"$F\" )\n/bin/sh {launcher} try >> \"$F\" 2>&1 </dev/null &\nP=$!\n( sleep 12; kill \"$P\" 2>/dev/null ) >/dev/null 2>&1 &\nW=$!\nwait \"$P\" 2>/dev/null\nkill \"$W\" 2>/dev/null\ntail -n 15 \"$F\" 2>/dev/null\nrm -f \"$F\"\n"
    ))
}

/// 安裝腳本：known_hosts、（要的話）載體，然後把設定交給共用的安裝程式，由它寫設定檔、啟動腳本、服務檔並啟動。每個結果
/// 一行 `TELEPY|…`。
/// - `settings` = [`settings`] 給的那些行；載體（[`carrier_plan`]）在裝置上決定：下載 telepy-carrier、不然 python3；兩者
///   都沒有時，`plain_ok` = 裝不經載體的（只走 SSH 的 port，回報 `note no_carrier`），不然停下來（舊服務沒動）。
/// - 改名沿用舊載體時，網址、代理、User-Agent 從舊的包裝腳本讀（只在裝置上，代理的帳密不經過伺服器）。
/// - `old_install` = 被換掉的那個代號（換連線方式）：它的設定檔裡這台機器自己的東西與紀錄帶到新檔。
///
/// The install script: known_hosts, the carrier when one is wanted, then the settings go to the shared installer,
/// which writes the settings file, the launcher and the service file and starts the service. Every result is a line
/// `TELEPY|…`.
/// - `settings` are the lines [`settings`] gives; the carrier ([`carrier_plan`]) is decided on the device: the
///   prebuilt telepy-carrier, else python3; with neither, `plain_ok` installs without one (the SSH port only,
///   `note no_carrier`), else it stops (the old service untouched).
/// - A rename that keeps the old carrier reads the URL, proxy and User-Agent from the old wrapper (on the device
///   only: a proxy's password never passes through the server).
/// - `old_install` = the id being replaced (a switch): what its settings file holds of the machine's own and of the
///   record is carried into the new one.
pub fn install_script(plan: &Plan, names: &Names, settings: &[Setting], known_hosts: &str, plain_ok: bool, old_install: Option<&str>) -> String {
    let ssh_dir = plan.dir();
    let kh = format!("{ssh_dir}/{}", names.known_hosts());
    let to_py = format!("{ssh_dir}/{}", names.ws_py());
    let to_bin = format!("{ssh_dir}/{}", names.ws_bin());
    let mut s = head(plan, "telepy-install-tunnel: run by Telepy over SSH to give this tunnel's service private names.");
    // 檔案：先寫到旁邊的暫存檔再改名，寫一半的不會被服務讀到。/ Files: written beside, then renamed.
    s.push_str("put() { $S mkdir -p \"$(dirname \"$1\")\" && printf '%s' \"$2\" | $S tee \"$1.telepy-new\" >/dev/null && $S chmod \"$3\" \"$1.telepy-new\" && $S mv -f \"$1.telepy-new\" \"$1\" && out wrote file \"$1\" || { out failed file \"$1\"; exit 0; }; }\n");
    s.push_str("C_PROG=\"\"; C_ARG=\"\"; W_PROXY=\"\"; W_UA=\"\"; W_URL=\"\"; WAY=\"\"\n");
    if !known_hosts.is_empty() {
        s.push_str(&format!("put {} {} 644\n", sh_quote(&kh), sh_quote(known_hosts)));
    }
    let carrier_plan = carrier_plan(plan);
    // 舊服務的載體包裝腳本（Telepy 自己的檔）：裡面有指令列上看不到的代理與 User-Agent。/ The old service's carrier
    // wrapper (Telepy's own file) holds the proxy and the User-Agent, which no command line shows.
    if let Some((wrapper, _)) = carrier(plan) {
        s.push_str(&format!(
            "OLD_WS={w}\nW_LINE=$(grep '^exec ' \"$OLD_WS\" 2>/dev/null | tail -n 1)\nW_PROXY=$(printf '%s\\n' \"$W_LINE\" | sed -n 's/.* --proxy \\([^ ]*\\) .*/\\1/p')\nW_UA=$(sed -n 's/^export TELEPY_USER_AGENT=//p' \"$OLD_WS\" 2>/dev/null | tail -n 1)\n",
            w = sh_quote(&wrapper)
        ));
    }
    if plan.spec.builtin.is_some() {
        // 內建的 client 就是它自己的載體：把現在跑的那個 binary 複製到新名稱（不必再下載，舊的也還在跑）。
        // The built-in client is its own carrier: copy the running binary to the new name (no download; the old one
        // keeps running).
        let from = &plan.spec.program;
        if *from != to_bin {
            s.push_str(&format!(
                "[ -f {f} ] || {{ out failed carrier {f}; exit 0; }}\n$S cp -f {f} {t}.telepy-new && $S chmod 700 {t}.telepy-new && $S mv -f {t}.telepy-new {t} && out wrote file {t} || {{ out failed file {t}; exit 0; }}\n",
                f = sh_quote(from),
                t = sh_quote(&to_bin),
            ));
        }
        // 它的代理位址（可能帶密碼）只在裝置上：從正在跑的那道指令讀，不經過伺服器。/ Its proxy address (which may
        // carry a password) is only on the device: read from the running command, never through the server.
        // 先讀 /proc/<pid>/cmdline（完整）：BusyBox 的 `ps w` 會把一行截在 132 欄，`--proxy` 常常在那之後。
        // /proc/<pid>/cmdline first (complete): BusyBox's `ps w` cuts a line at 132 columns, often before `--proxy`.
        s.push_str(&format!(
            "B_LINE=''\nfor B_C in /proc/[0-9]*/cmdline; do\n    [ -r \"$B_C\" ] || continue\n    B_L=$(tr '\\000' ' ' < \"$B_C\" 2>/dev/null) || continue\n    case \"$B_L\" in {needle}*) B_LINE=$B_L; break ;; esac\ndone\n[ -n \"$B_LINE\" ] || B_LINE=$( {{ ps -A -o args= 2>/dev/null || ps w 2>/dev/null; }} | grep -F -- {needle} | head -n 1)\nW_PROXY=$(printf '%s\\n' \"$B_LINE \" | sed -n 's/.* --proxy[= ]\\([^ ]*\\) .*/\\1/p')\n",
            needle = sh_quote(&format!("{from} tunnel ")),
        ));
        // 現在的服務有代理、卻讀不回來：停在這裡，不裝一個少了代理的（它過得了交接，下次要走網頁的 port 才連不上）。
        // The current service has a proxy and it cannot be read back: stop here instead of installing one without it
        // (it would pass the handover and fail the next time it needs the web port).
        if plan.spec.builtin.as_ref().is_some_and(|b| b.proxy.is_some()) && plan.route.is_none() {
            s.push_str("[ -n \"$W_PROXY\" ] || { out failed proxy 'the proxy address of the running client could not be read on the device'; exit 0; }\n");
        }
    }
    match (&carrier_plan, plan.route_carrier()) {
        (CarrierPlan::Fetch { .. }, Some(c)) => {
            // 新的載體：先在裝置上下載這台機器的預編 telepy-carrier（curl / wget / uclient-fetch，核對 Telepy 給的 sha256，
            // 跑一次 --version），沒有再用 python3（程式內容由這裡帶過去）。
            // The new carrier: the device downloads the prebuilt telepy-carrier for its platform (curl / wget /
            // uclient-fetch, checked against the sha256 Telepy publishes, run once with --version), else python3 (the
            // program travels in this script).
            s.push_str("fetch() { if command -v curl >/dev/null 2>&1; then curl -fsSL \"$1\" -o \"$2\"; elif command -v wget >/dev/null 2>&1; then wget -q -O \"$2\" \"$1\"; elif command -v uclient-fetch >/dev/null 2>&1; then uclient-fetch -q -O \"$2\" \"$1\"; else return 1; fi; }\n");
            s.push_str("carrier_ok() { chmod 755 \"$1\" 2>/dev/null || return 1; if [ -n \"$2\" ]; then if command -v sha256sum >/dev/null 2>&1; then g=$(sha256sum \"$1\" | cut -d' ' -f1); elif command -v shasum >/dev/null 2>&1; then g=$(shasum -a 256 \"$1\" | cut -d' ' -f1); elif command -v openssl >/dev/null 2>&1; then g=$(openssl dgst -sha256 \"$1\" | sed 's/^.*= *//'); else g=$2; fi; [ \"$g\" = \"$2\" ] || return 1; fi; \"$1\" --version >/dev/null 2>&1; }\n");
            s.push_str(&crate::scripts::carrier_case_sh());
            s.push_str(&format!(
                "WS_FROM={url}\nWS_TMP=$(mktemp -d 2>/dev/null || echo \"$HOME/.telepy-carrier-tmp\"); mkdir -p \"$WS_TMP\"\n\
                 if [ -n \"$WS_TARGET\" ] && fetch \"$WS_FROM/$WS_TARGET/sha256?soft=1\" \"$WS_TMP/sha\" && grep -q '^STATUS=200' \"$WS_TMP/sha\" && fetch \"$WS_FROM/$WS_TARGET\" \"$WS_TMP/bin\" && carrier_ok \"$WS_TMP/bin\" \"$(sed -n 's/^SHA256=//p' \"$WS_TMP/sha\")\"; then\n\
                 \x20   $S mv -f \"$WS_TMP/bin\" {bin} && $S chmod 700 {bin} && out wrote file {bin} && C_PROG={bin} || {{ out failed file {bin}; exit 0; }}\n\
                 elif PY=$(command -v python3 2>/dev/null); then\n\
                 \x20   put {py} {program} 700\n\
                 \x20   C_PROG=$PY; C_ARG={py}\n\
                 fi\nrm -rf \"$WS_TMP\"\n",
                url = sh_quote(&c.carrier_url),
                bin = sh_quote(&to_bin),
                py = sh_quote(&to_py),
                program = sh_quote(&c.program),
            ));
            // 下載不到、也沒有 python3，但舊服務的載體就在裝置上：沿用它（複製到新名稱）。原本走得了網頁 port 的裝置，不會因為
            // 這一刻抓不到新的就悄悄變成只走 SSH 的 port。/ Nothing could be fetched and there is no python3, but the old
            // service's carrier is right there: it is kept (copied to the new name). A device that could use the web
            // port does not quietly become SSH-port-only because a download failed at this moment.
            let old_bin = match (carrier(plan), plan.spec.proxy_command.as_deref().and_then(launcher_carrier)) {
                (Some((wrapper, _)), _) => wrapper.strip_suffix("-ws.sh").map(|base| format!("{base}-ws.bin")),
                (None, Some(base)) => Some(format!("{base}-ws.bin")),
                (None, None) => None,
            };
            if let Some(old_bin) = old_bin.filter(|b| *b != to_bin) {
                s.push_str(&format!(
                    "if [ -z \"$C_PROG\" ] && [ -f {old} ]; then\n    $S cp -f {old} {bin}.telepy-new && $S chmod 700 {bin}.telepy-new && $S mv -f {bin}.telepy-new {bin} && out wrote file {bin} && C_PROG={bin} && out note carrier_kept {old}\nfi\n",
                    old = sh_quote(&old_bin),
                    bin = sh_quote(&to_bin),
                ));
            }
            if plain_ok {
                s.push_str("[ -n \"$C_PROG\" ] || out note no_carrier 'no prebuilt telepy-carrier for this machine and no python3: the SSH port only'\n");
            } else {
                s.push_str("[ -n \"$C_PROG\" ] || { out failed carrier 'no prebuilt telepy-carrier for this machine and no python3 on the device'; exit 0; }\n");
            }
        }
        (CarrierPlan::Reuse { wrapper }, _) => {
            // 改名：載體照舊，複製到新名稱；怎麼連（網址、有沒有先試 SSH 的 port）照舊包裝腳本實際的那一行 exec。
            // A rename: the same carrier under the new name; how it connects (the URL, the SSH port first or not) as
            // the old wrapper's exec line really says.
            let old_py = carrier(plan).map(|(_, py)| py).unwrap_or_default();
            let old_bin = wrapper.strip_suffix("-ws.sh").map(|base| format!("{base}-ws.bin")).unwrap_or_default();
            s.push_str(&format!(
                "[ -n \"$W_LINE\" ] || {{ out failed carrier \"$OLD_WS\"; exit 0; }}\n\
                 W_URL=$(printf '%s\\n' \"$W_LINE\" | grep -oE 'wss?://[^ ]+' | tail -n 1)\n\
                 [ -n \"$W_URL\" ] || {{ out failed carrier \"$OLD_WS (no web address in it)\"; exit 0; }}\n\
                 case \" $W_LINE \" in *\" --tcp \"*) WAY=auto ;; *) WAY=websocket ;; esac\n\
                 OLD_BIN={old_bin}\nOLD_PY={old_py}\n\
                 if [ -n \"$OLD_BIN\" ] && [ -f \"$OLD_BIN\" ]; then\n\
                 \x20   [ \"$OLD_BIN\" = {bin} ] || {{ $S cp -f \"$OLD_BIN\" {bin}.telepy-new && $S chmod 700 {bin}.telepy-new && $S mv -f {bin}.telepy-new {bin} && out wrote file {bin} || {{ out failed file {bin}; exit 0; }}; }}\n\
                 \x20   C_PROG={bin}\n\
                 elif [ -f \"$OLD_PY\" ]; then\n\
                 \x20   [ \"$OLD_PY\" = {py} ] || put {py} \"$(cat \"$OLD_PY\")\" 700\n\
                 \x20   C_PROG=$(printf '%s\\n' \"$W_LINE\" | awk '{{print $2}}'); C_ARG={py}\n\
                 else\n\
                 \x20   out failed carrier \"$OLD_WS\"; exit 0\n\
                 fi\n",
                old_bin = sh_quote(&old_bin),
                old_py = sh_quote(&old_py),
                bin = sh_quote(&to_bin),
                py = sh_quote(&to_py),
            ));
        }
        (CarrierPlan::Carry { base }, _) => {
            // 舊服務已經是新格式：載體複製到新名稱，怎麼連照它的設定檔（下面 ti_carry）。/ The old service is already in
            // the new layout: its carrier is copied to the new name; how it connects comes from its settings (ti_carry below).
            s.push_str(&format!(
                "OLD_C={base}\n\
                 if [ -f \"$OLD_C-ws.bin\" ]; then\n\
                 \x20   [ \"$OLD_C-ws.bin\" = {bin} ] || {{ $S cp -f \"$OLD_C-ws.bin\" {bin}.telepy-new && $S chmod 700 {bin}.telepy-new && $S mv -f {bin}.telepy-new {bin} && out wrote file {bin} || {{ out failed file {bin}; exit 0; }}; }}\n\
                 \x20   C_PROG={bin}\n\
                 elif [ -f \"$OLD_C-ws.py\" ]; then\n\
                 \x20   [ \"$OLD_C-ws.py\" = {py} ] || put {py} \"$(cat \"$OLD_C-ws.py\")\" 700\n\
                 \x20   C_PROG=$(sed -n 's/^CARRIER=//p' \"$OLD_C.install\" 2>/dev/null | tail -n 1); C_ARG={py}\n\
                 fi\n\
                 [ -n \"$C_PROG\" ] || {{ out failed carrier \"$OLD_C.install\"; exit 0; }}\n",
                base = sh_quote(base),
                bin = sh_quote(&to_bin),
                py = sh_quote(&to_py),
            ));
        }
        _ => {}
    }
    // 共用的安裝程式（跟一鍵加入帶的是同一份），再把值交給它。/ The shared installer (the same text the join carries),
    // then the values.
    s.push_str(&crate::device_install::conf::install_lib());
    s.push_str(&installer_vars(plan, names));
    // 順序不必管：ti_install 照設定檔的版面排（ti_arrange），跟一鍵加入寫的一樣。/ Any order: ti_install lays the
    // file out (ti_arrange), the same as the join's.
    s.push_str("ti_begin || { out failed file \"$TI_ERROR\"; exit 0; }\n");
    for line in settings {
        let call = if crate::device_install::conf::def(line.key).is_some_and(|d| d.repeat) { "ti_add" } else { "ti_set" };
        s.push_str(&format!("{call} {} {}\n", line.key, sh_quote(&line.value)));
    }
    match &carrier_plan {
        CarrierPlan::Fetch { way, ws_url } => {
            let ua = plan.route_carrier().and_then(|c| c.user_agent.clone()).unwrap_or_default();
            s.push_str(&format!(
                "if [ -n \"$C_PROG\" ]; then\n    ti_set WAY {way}\n    ti_set WS_URL {url}\n    ti_set CARRIER \"$C_PROG\"\n    ti_add CARRIER_ARG \"$C_ARG\"\n    ti_set USER_AGENT {ua}\n    ti_set HTTP_PROXY \"$W_PROXY\"\nfi\n",
                url = sh_quote(ws_url),
                ua = sh_quote(&ua),
            ));
        }
        CarrierPlan::Reuse { .. } => s.push_str("ti_set WAY \"$WAY\"\nti_set WS_URL \"$W_URL\"\nti_set CARRIER \"$C_PROG\"\nti_add CARRIER_ARG \"$C_ARG\"\nti_set USER_AGENT \"$W_UA\"\nti_set HTTP_PROXY \"$W_PROXY\"\n"),
        CarrierPlan::Carry { .. } => s.push_str("ti_set WAY ''\nti_set CARRIER \"$C_PROG\"\nti_add CARRIER_ARG \"$C_ARG\"\nti_carry \"$OLD_C.install\" WAY WS_URL USER_AGENT HTTP_PROXY\n"),
        CarrierPlan::None => {}
    }
    if plan.spec.builtin.is_some() {
        s.push_str("[ -z \"$W_PROXY\" ] || ti_set HTTP_PROXY \"$W_PROXY\"\n");
    }
    // 被換掉的那個安裝的設定檔（改名 = 同一個代號的舊紀錄）：這台機器的代理與安裝紀錄帶過來；它在共用檔案裡加過的行也
    // 記到新檔，之後才刪得掉。這些只在裝置上搬。
    // The settings of the install being replaced (a rename: the same id's older record): the machine's proxy and the
    // record of the install come along, and so do the lines it added to shared files, so they can still be removed
    // later. All of it moves on the device only.
    s.push_str(&format!(
        "OLD_CONF={old}\nti_carry \"$OLD_CONF\" HTTP_PROXY TUNNEL_ID SERVER INSTALLER SYSTEM SHELL SSH_SERVER SSH_ENDPOINT HOST_KEY_SOURCE AUTHORIZED_KEYS AUTHORIZED_KEYS_LINE KEY_FORMAT COMPAT DBCLIENT_KNOWN_HOSTS KNOWN_HOSTS_LINE\n\
         ti_set INSTALLED_AT \"$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date)\"\n",
        old = sh_quote(&format!("{ssh_dir}/telepy-{}.install", old_install.filter(|i| crate::device_install::names::is_id(i)).unwrap_or(&names.id))),
    ));
    s.push_str(
        "if ti_install; then\n    out wrote file \"$(ti_conf)\"\n    out wrote file \"$(ti_launcher)\"\n    [ \"$TI_SERVICE\" = loop ] || out wrote file \"$TI_FILE\"\n    [ \"$TI_SERVICE\" != loop ] || [ \"$TI_BOOT\" != yes ] || out wrote cron \"@reboot /bin/sh $TI_FILE\"\n    out started \"$TI_SERVICE\" \"$TI_NAME\"\nelse\n    out failed start \"$TI_ERROR\"\nfi\nout done install ok\n",
    );
    s
}

/// 復原：新服務沒連上來時，把剛裝的停掉、刪掉（舊的完全沒動）。/ Undo: stop and delete what was just installed.
pub fn undo_script(plan: &Plan, names: &Names) -> String {
    let mut s = head(plan, "telepy-undo-install: run by Telepy over SSH to take back a service that did not connect.");
    s.push_str(&crate::device_install::conf::install_lib());
    s.push_str(&installer_vars(plan, names));
    s.push_str(&format!("ti_remove\n$S rm -f {}\nprintf 'TELEPY|done|undo|ok\\n'\n", sh_quote(&format!("{}/{}", plan.dir(), names.try_log()))));
    s
}
