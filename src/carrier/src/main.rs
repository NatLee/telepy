//! `telepy-carrier` 的進入點：`vpn-agent`（`telepy vpn --carrier` 的幫手）、`tunnel` / `keygen` 子指令（內建的 SSH
//! client），其餘是 ssh 的 ProxyCommand（參數跟以前一樣，裝好的裝置的包裝腳本照舊能用）。/ Entry point: `vpn-agent`
//! (the helper of `telepy vpn --carrier`), the `tunnel` / `keygen` subcommands (the built-in SSH client); anything else
//! is the ssh ProxyCommand, with the same arguments as before (installed wrappers keep working).

#[macro_use]
extern crate telepy_carrier;

/// 單一 thread 的 tokio runtime；起不來（極少見：開不了 epoll / kqueue）就說原因，`Err` 是結束碼。
/// The single-threaded tokio runtime; when it cannot start (rare: no epoll / kqueue) the reason is printed and `Err`
/// is the exit code.
fn runtime() -> Result<tokio::runtime::Runtime, i32> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| {
        eoutln!("telepy-carrier: cannot start: {e}");
        1
    })
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("vpn-agent") {
        // `telepy vpn --carrier`：經 SSH 的 stdin / stdout 幫 VPN 送 UDP、ping、查名稱，stdin 關掉就結束。
        // `telepy vpn --carrier`: UDP, ping and names for the VPN over the SSH session's stdin / stdout, until stdin closes.
        let rt = runtime().unwrap_or_else(|code| std::process::exit(code));
        let done = rt.block_on(telepy_carrier::agent::serve(tokio::io::stdin(), tokio::io::stdout(), telepy_carrier::VERSION));
        std::process::exit(if done.is_ok() { 0 } else { 1 });
    }
    #[cfg(feature = "client")]
    match args.peek().map(String::as_str) {
        Some("tunnel") => {
            args.next();
            std::process::exit(tunnel(args.collect()));
        }
        Some("keygen") => {
            args.next();
            std::process::exit(keygen(args.collect()));
        }
        _ => {}
    }
    let cli = match telepy_carrier::parse_args(args) {
        Ok(c) => c,
        Err(e) => {
            eoutln!("telepy-carrier: {e}");
            std::process::exit(2);
        }
    };
    if cli.version || cli.help {
        if cli.version {
            outln!("telepy-carrier {}", telepy_carrier::VERSION);
        } else {
            out!("{}", telepy_carrier::USAGE);
        }
        // 寫不出去（導到 `/dev/full`）就不說成功。/ Output that could not be written is not a success.
        if let Some(why) = telepy_carrier::out::finish() {
            eoutln!("telepy-carrier: could not write the output: {why}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = telepy_carrier::init_user_agent(cli.user_agent.as_deref(), &|m| eoutln!("telepy-carrier: {m}")) {
        eoutln!("telepy-carrier: {e}");
        std::process::exit(2);
    }
    let url = cli.url.clone().unwrap_or_default();
    let host = match telepy_carrier::ws_endpoint(&url) {
        Ok((h, _, _)) => h,
        Err(e) => {
            eoutln!("telepy-carrier: {e:#}");
            std::process::exit(2);
        }
    };
    let proxy = match telepy_carrier::choose_proxy(&cli, &host) {
        Ok(p) => p,
        Err(e) => {
            eoutln!("telepy-carrier: {e}");
            std::process::exit(2);
        }
    };
    let rt = runtime().unwrap_or_else(|code| std::process::exit(code));
    let note = |m: &str| eoutln!("telepy-carrier: {m}");
    // 筆電（~/.ssh/telepy-carrier 或 --stay）：走了網頁 port 就不切回去。/ A laptop: once on the web port, never cut back.
    let stay = cli.stay || std::env::current_exe().map(|p| telepy_carrier::laptop_install(&p)).unwrap_or(false);
    let code = rt.block_on(telepy_carrier::run_device(cli.tcp.as_deref(), &url, proxy.as_ref(), &note, stay));
    std::process::exit(code);
}

#[cfg(feature = "client")]
fn tunnel(args: Vec<String>) -> i32 {
    use telepy_carrier::tunnel;
    let t = match tunnel::parse_tunnel_args(args) {
        Ok(t) => t,
        Err(e) => {
            eoutln!("telepy-carrier: {e}");
            return tunnel::EXIT_USAGE;
        }
    };
    if t.help {
        out!("{}", tunnel::TUNNEL_USAGE);
        return 0;
    }
    if let Err(e) = telepy_carrier::init_user_agent(t.user_agent.as_deref(), &|m| eoutln!("telepy-carrier: {m}")) {
        eoutln!("telepy-carrier: {e}");
        return tunnel::EXIT_USAGE;
    }
    let rt = match runtime() {
        Ok(rt) => rt,
        Err(code) => return code,
    };
    let note = |m: &str| eoutln!("telepy-carrier: {m}");
    rt.block_on(tunnel::run(&t, &note))
}

#[cfg(feature = "client")]
fn keygen(args: Vec<String>) -> i32 {
    use telepy_carrier::tunnel;
    let k = match tunnel::parse_keygen_args(args) {
        Ok(v) => v,
        Err(e) => {
            eoutln!("telepy-carrier: {e}");
            return tunnel::EXIT_USAGE;
        }
    };
    let made = if k.public_only { tunnel::public_line(&k.file) } else { tunnel::keygen(&k.file, &k.comment) };
    match made {
        Ok(public) => {
            outln!("{public}");
            0
        }
        Err(e) => {
            eoutln!("telepy-carrier: {e:#}");
            1
        }
    }
}
