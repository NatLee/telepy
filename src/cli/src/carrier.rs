//! `telepy _carrier`：`telepy ssh / scp / sftp` 與 `telepy config install` 寫的區塊連 Telepy 那一跳的 ProxyCommand。
//! 預設（`--via auto`，寫成 `--prefer ssh`）先連 SSH 的 port，不通就改走網頁 port 的 WebSocket（`/ws/gateway/`），
//! 從不問；`--via web` 只給網址（只走網頁 port）、`--via ssh` 根本不經過這裡。裡面是同一條 SSH，金鑰與 host key
//! 檢查都不變，不需要 python3。連線、HTTP CONNECT 代理（`HTTPS_PROXY` / `NO_PROXY`）與轉接都是 `telepy-carrier`
//! crate 的（裝置端的 `telepy-carrier` binary 用同一組）。
//! 舊版寫的 `--tcp` 卻沒有 `--prefer`（網頁 port 先、退回要同意）照樣看得懂：現在不問了，網頁 port 不通就改走
//! SSH 的 port；只有那一行寫了 `--fallback never`、或這台伺服器存過 `never` 才不退回（`may_fall_back`）。
//! `telepy _carrier`: the ProxyCommand of the hop to Telepy, for `telepy ssh / scp / sftp` and the blocks `telepy
//! config install` writes. By default (`--via auto`, written as `--prefer ssh`) the SSH port first, then a WebSocket on
//! the web port (`/ws/gateway/`), never asking; `--via web` gives only the URL (the web port only), and `--via ssh`
//! doesn't come here at all. The SSH inside is the same, keys and host-key checks included; no python3 needed.
//! Connecting, the HTTP CONNECT proxy (`HTTPS_PROXY` / `NO_PROXY`) and relaying come from the `telepy-carrier` crate
//! (the device binary shares them).
//! Lines older versions wrote — `--tcp` without `--prefer` (web port first, consent to fall back) — still work: nothing
//! is asked any more, the SSH port is used when the web port fails, unless that line says `--fallback never` or this
//! server's saved choice is `never` (`may_fall_back`).

use std::time::Duration;

use anyhow::{anyhow, Result};
use telepy_carrier::{connect_link, connect_ws, relay_tcp, relay_ws, split_host_port, tcp_connect, ws_endpoint, Link, Proxy};

use crate::prefs::Fallback;

const WS_TIMEOUT: Duration = Duration::from_secs(15);
const TCP_TIMEOUT: Duration = Duration::from_secs(10);

/// 舊版寫的行（網頁 port 先、有 `--tcp`）網頁 port 不通時可不可以改走 SSH 的 port：那一行的 `--fallback`
/// 優先，沒寫就看這台伺服器存的；只有 `never` 不行（以前的 `ask` 在沒有終端機的編輯器裡等於拒絕，現在不問了）。
/// Whether an older line (web port first, with `--tcp`) may use the SSH port when the web port fails: the line's
/// `--fallback` first, else the server's saved choice; only `never` says no (the old `ask` refused in an editor with
/// no terminal; nothing is asked any more).
pub fn may_fall_back(line: Option<&str>, saved: Fallback) -> bool {
    line.and_then(Fallback::parse).unwrap_or(saved) != Fallback::Never
}

/// 在終端機上問（ssh 自己問密碼也是這樣：stdin / stdout 是 SSH 連線本身）。沒有終端機 = None。
/// Ask on the terminal (as ssh asks for passwords: stdin / stdout are the SSH stream). No terminal = None.
pub(crate) fn ask_terminal(question: &str) -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    #[cfg(unix)]
    {
        let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
        tty.write_all(question.as_bytes()).ok()?;
        tty.flush().ok()?;
        let mut line = String::new();
        BufReader::new(tty).read_line(&mut line).ok()?;
        Some(line)
    }
    #[cfg(windows)]
    {
        let mut out = std::fs::OpenOptions::new().write(true).open("CONOUT$").ok()?;
        out.write_all(question.as_bytes()).ok()?;
        out.flush().ok()?;
        let input = std::fs::OpenOptions::new().read(true).open("CONIN$").ok()?;
        let mut line = String::new();
        BufReader::new(input).read_line(&mut line).ok()?;
        Some(line)
    }
}

/// 網頁 port 先（只給網址 = 只走網頁 port；舊版寫的 `--tcp` = 不通就改走那個 SSH 的 port，`fall_back` 是 false 時除外）。
/// 回結束碼（連上後由連線結束決定，這個函式在那之前就讓程式結束）。
/// The web port first (only a URL = the web port only; an older line's `--tcp` = that SSH port when the web port fails,
/// unless `fall_back` is false). Returns an exit code (once connected the process ends when the connection does).
pub fn run(url: &str, tcp: Option<&str>, fall_back: bool) -> Result<i32> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async move {
        // 代理照環境變數（HTTPS_PROXY / NO_PROXY），網頁 port 與 SSH 的 port 一樣。/ The proxy from the environment, both ways.
        let ws_host = ws_endpoint(url).map(|(h, _, _)| h).unwrap_or_default();
        let proxy = Proxy::from_env(&ws_host);
        let err = match connect_ws(url, proxy.as_ref(), WS_TIMEOUT).await {
            Ok(ws) => {
                relay_ws(ws).await;
                std::process::exit(0);
            }
            Err(e) => format!("{e:#}"),
        };
        let Some(tcp) = tcp.filter(|_| fall_back) else {
            eoutln!("telepy: {}", tr!("Telepy's web port can't be reached ({err})."));
            if tcp.is_some() {
                eoutln!("telepy: {}", ts!("this config never uses the SSH port; run `telepy config install` again to try both ports."));
            }
            return Ok(255);
        };
        eoutln!("telepy: {}", tr!("Telepy's web port can't be reached ({err}); connecting on the SSH port {tcp}"));
        let (host, port) = split_host_port(tcp).ok_or_else(|| anyhow!("--tcp wants host:port, got {tcp}"))?;
        let tcp_proxy = Proxy::from_env(&host);
        let (stream, pending) = tcp_connect(&host, port, tcp_proxy.as_ref(), TCP_TIMEOUT).await?;
        relay_tcp(stream, &pending).await;
        std::process::exit(0);
    })
}

/// SSH 的 port 優先（`telepy config install --via auto`、`telepy ssh --via auto`）：先連 SSH 的 port，看到 gateway 的
/// banner 才算；不通就走網頁 port，不必問——網頁 port 那邊 Telepy 看得到你真正的位址，沒有少什麼。用的是裝置端
/// `telepy-carrier` 同一套（`connect_link`）：網頁 port 走通過，接下來 30 分鐘先試它，不用每次等 SSH 的 port 逾時。
/// 走 SSH 的 port 時什麼都不說；改走網頁 port 時在 stderr 說一聲為什麼（終端機看得到，編輯器記在它的 log）。
/// 跟裝置端不同：連上網頁 port 之後不會因為 SSH 的 port 回來就切斷——那會斷掉編輯器正在用的連線。
/// The SSH port first (`telepy config install --via auto`, `telepy ssh --via auto`): the SSH port counts once the
/// gateway's banner arrives; otherwise the web port, without asking, since nothing is lost there (Telepy sees your real
/// address on the web port). The same policy as the device's `telepy-carrier` (`connect_link`): once the web port
/// worked it is tried first for 30 minutes, so the SSH port's timeout isn't paid on every connection. Silent on the SSH
/// port; on the web port one stderr line says why (a terminal shows it, an editor keeps it in its log). Unlike the
/// device, a web-port connection is never cut when the SSH port comes back: that would drop an editor's session.
pub fn run_ssh_first(url: &str, tcp: &str) -> Result<i32> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async move {
        let ws_host = ws_endpoint(url).map(|(h, _, _)| h).unwrap_or_default();
        let proxy = Proxy::from_env(&ws_host);
        let note = |m: &str| {
            if m.contains("web port") {
                eoutln!("telepy: {m}");
            }
        };
        match connect_link(Some(tcp), Some(url), proxy.as_ref(), &note).await {
            Ok(Link::Ssh(stream, seen)) => {
                relay_tcp(stream, &seen).await;
                std::process::exit(0);
            }
            Ok(Link::Web(ws)) => {
                relay_ws(*ws).await;
                std::process::exit(0);
            }
            Err(e) => {
                eoutln!("telepy: {}", tr!("can't reach Telepy: {e:#}"));
                Ok(255)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 舊版的行：只有 `never`（那一行寫的，或存的）不退回；那一行寫的蓋過存的。
    /// Older lines: only `never` (on the line, or saved) keeps off the SSH port; the line's word beats the saved one.
    #[test]
    fn older_lines_fall_back_unless_never() {
        for saved in [Fallback::Ask, Fallback::Always] {
            assert!(may_fall_back(None, saved));
        }
        assert!(!may_fall_back(None, Fallback::Never));
        assert!(may_fall_back(Some("ask"), Fallback::Never) && may_fall_back(Some("always"), Fallback::Never));
        assert!(!may_fall_back(Some("never"), Fallback::Always));
        assert!(may_fall_back(Some("nonsense"), Fallback::Ask));
    }
}
