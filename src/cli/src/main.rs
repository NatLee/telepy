//! `telepy` 的進入點：解析參數、跑、把錯誤印出來。/ Entry point: parse, run, print errors.
use telepy_cli::{color, complete, lang};

fn main() {
    #[cfg(windows)]
    telepy_cli::xfer::pipes::forget_sshds();
    // Rust 預設忽略 SIGPIPE，輸出管線被關掉（`telepy ls | head`）時寫入只會得到錯誤（`outln!` 不 panic，但會照樣
    // 跑完）。改回預設：跟其他命令列工具一樣立刻安靜結束。子程序（ssh 等）本來就從預設開始，不受影響；網路連線
    // 不會收到 SIGPIPE（std 在 Linux 用 MSG_NOSIGNAL、在 macOS 設 SO_NOSIGPIPE）。
    // Rust ignores SIGPIPE, so a write to a closed output pipe (`telepy ls | head`) only gets an error (`outln!` does
    // not panic, but the command would run on). Restore the default: end quietly at once like other command-line
    // tools. Child processes (ssh…) already start with the default; sockets never raise SIGPIPE (std sends with
    // MSG_NOSIGNAL on Linux and sets SO_NOSIGPIPE on macOS).
    #[cfg(unix)]
    // SAFETY: called first thing in main, before any other thread exists; SIG_DFL is a valid disposition.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // shell 按 Tab 時叫的就是這裡（`TELEPY_COMPLETE=<shell>`）：印出候選就結束。/ A Tab in the shell lands here: print the candidates and exit.
    clap_complete::CompleteEnv::with_factory(telepy_cli::command).var(complete::VAR).complete();
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // `--color` 先看：clap 自己的說明與錯誤訊息也照它。/ `--color` first: clap's own help and errors follow it too.
    let when = color::when_from_args(&args);
    color::set(when);
    color::set_links(color::links_supported(|k| std::env::var(k).ok()));
    // 語言也在解析之前決定：`--help` 與 clap 的錯誤也要用。/ The language before parsing as well: `--help` and clap's errors use it too.
    lang::init(&args);
    let cli = telepy_cli::parse(args, when.clap());
    match telepy_cli::run(cli) {
        Ok(code) => telepy_cli::end(code),
        Err(e) => {
            // 給人看時多一個 ✗、照終端機的寬度折行，建議（訊息裡換行後的那幾行）淡一點；給腳本的格式不變。
            // For people a ✗ in front, wrapped to the terminal's width, and the advice (the lines after a line break)
            // dimmer; the script format is unchanged.
            telepy_cli::print_error(&e);
            // 401 = 3（換 token）、403 = 4（改權限）、其他 = 1。/ 401 = 3 (replace the token), 403 = 4 (change its permissions), else 1.
            std::process::exit(telepy_cli::exit_code(&e));
        }
    }
}
