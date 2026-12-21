//! 向裝置要一條 channel（session / direct-tcpip）一律有期限。russh 送出 CHANNEL_OPEN 之後一直等裝置回答，**沒有期限**：
//! 裝置的傳輸還活著（keepalive 有回、任何收到的資料都讓 russh 的 keepalive 計數歸零）卻一直不回這個請求時，呼叫端會永遠
//! 等下去 —— 共用 SFTP 那條路上還握著 `opening_sftp`，同一個 (port, 帳號) 的檔案管理全部跟著卡住。
//!
//! - [`session`] / [`direct_tcpip`]：整個請求（含排進 russh 的佇列）都算在期限裡；沒回答 = [`Unanswered`]，跟裝置明白
//!   拒絕（[`OpenError::Ssh`]）分得開。期限的值在 `Config::device_session_open`（10 s）/ `device_direct_open`（15 s），
//!   測試只對自己那個 app 縮短。
//! - 逾時之後裝置可能才確認：russh 不會替我們關那條 channel（確認送不到已經放掉的接收端就算了），它會占著裝置的一個
//!   MaxSessions 名額，直到 channel 或整條連線關掉。所以連線池把逾時的連線**退休**（`ssh::pool`），最後一個人放手時斷線。
//! - [`cleanup`]：盡力而為的收尾（關 channel、斷線）最多等 [`CLEANUP`]；佇列卡住時 `close()` / `disconnect()` 也會卡。
//!
//! Every channel request to a device has a deadline: russh waits for the answer to a CHANNEL_OPEN with none, and a
//! device whose transport is alive (keepalives answered) but which never answers the open keeps the caller waiting
//! forever. A late confirmation after the deadline is never closed by russh, so it holds a device session slot until
//! the channel or the connection goes: the pool retires such a connection (`ssh::pool`).

use std::fmt;
use std::future::Future;
use std::time::Duration;

use russh::client::{Handle, Handler, Msg};
use russh::Channel;

/// 開 session channel 的期限（一次協定往返，跟 sftp 子系統的回覆一樣）。/ How long a session open may take.
pub const SESSION_OPEN: Duration = Duration::from_secs(10);
/// 開 direct-tcpip 的期限：裝置的 sshd 要先連上目標才回答，給長一點。/ A direct-tcpip open: the device connects first.
pub const DIRECT_OPEN: Duration = Duration::from_secs(15);
/// 盡力而為的收尾（close、disconnect）最多等多久。/ How long best-effort cleanup may take.
pub const CLEANUP: Duration = Duration::from_secs(2);

/// 給前端的錯誤代碼（REST 的 `code`、檔案管理的 `code`）；終端機用關閉碼 [`CLOSE_CODE`]。
/// The error code the frontend maps (REST and file manager `code`); the terminal uses the close code [`CLOSE_CODE`].
pub const ERROR_CODE: &str = "device_not_answering";
/// WebSocket 關閉碼：裝置沒回答開 channel 的請求（不是離線，可以再試）。/ Close code: the device did not answer the open.
pub const CLOSE_CODE: u16 = 4019;

/// 要的是哪一種 channel。/ Which kind of channel was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    DirectTcpip,
    /// 已經開好的 session 上要 `sftp` 子系統（`device::open_sftp`）。/ The sftp subsystem on an open session.
    Sftp,
}

/// 裝置在期限內沒有回答開 channel 的請求。/ The device did not answer a channel open in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unanswered {
    pub kind: Kind,
    pub after: Duration,
}

impl fmt::Display for Unanswered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            Kind::Session => "a session",
            Kind::DirectTcpip => "a connection",
            Kind::Sftp => "SFTP",
        };
        write!(f, "the device did not answer the request to open {what} within {} s; try again", self.after.as_secs().max(1))
    }
}

impl std::error::Error for Unanswered {}

/// 開不了 channel：裝置沒回答，或 SSH 層的錯誤（裝置拒絕、連線斷了）。/ No channel: unanswered, or an SSH error.
#[derive(Debug)]
pub enum OpenError {
    Unanswered(Unanswered),
    Ssh(russh::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unanswered(u) => u.fmt(f),
            Self::Ssh(e) => e.fmt(f),
        }
    }
}

// 沒有 source：Display 已經是裡面那個的字，再接一次 `{:#}` 會重複。/ No source: Display already is the inner text.
impl std::error::Error for OpenError {}

/// 錯誤鏈裡有沒有「裝置沒回答」（`context` 包過也找得到）。/ Whether an error chain holds an unanswered open.
pub fn unanswered(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<Unanswered>().is_some() || matches!(c.downcast_ref::<OpenError>(), Some(OpenError::Unanswered(_))))
}

/// 任何一個開 channel 的 future 加上期限（client 的 `Channel<client::Msg>`，或 gateway 那端 server 的 channel）。
/// Bound any channel-open future (a client channel, or the gateway's server-side one).
pub async fn within<T>(kind: Kind, limit: Duration, open: impl Future<Output = Result<T, russh::Error>>) -> Result<T, OpenError> {
    match tokio::time::timeout(limit, open).await {
        Ok(Ok(channel)) => Ok(channel),
        Ok(Err(e)) => Err(OpenError::Ssh(e)),
        Err(_) => Err(OpenError::Unanswered(Unanswered { kind, after: limit })),
    }
}

/// 開一條 session channel，最多等 `limit`。/ Open a session channel, waiting at most `limit`.
pub async fn session<H: Handler>(handle: &Handle<H>, limit: Duration) -> Result<Channel<Msg>, OpenError> {
    within(Kind::Session, limit, handle.channel_open_session()).await
}

/// 開一條 direct-tcpip channel，最多等 `limit`。/ Open a direct-tcpip channel, waiting at most `limit`.
pub async fn direct_tcpip<H: Handler>(handle: &Handle<H>, host: impl Into<String>, port: u32, originator: impl Into<String>, originator_port: u32, limit: Duration) -> Result<Channel<Msg>, OpenError> {
    within(Kind::DirectTcpip, limit, handle.channel_open_direct_tcpip(host, port, originator, originator_port)).await
}

/// 盡力而為的收尾，最多等 [`CLEANUP`]；逾時 = None。/ Best-effort cleanup, at most [`CLEANUP`]; None on timeout.
pub async fn cleanup<F: Future>(work: F) -> Option<F::Output> {
    tokio::time::timeout(CLEANUP, work).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[tokio::test]
    async fn an_open_that_never_answers_ends_at_the_deadline_and_an_answer_passes_through() {
        let limit = Duration::from_millis(50);
        let silent = within(Kind::DirectTcpip, limit, std::future::pending::<Result<u8, russh::Error>>()).await;
        assert!(matches!(silent, Err(OpenError::Unanswered(Unanswered { kind: Kind::DirectTcpip, after })) if after == limit), "{silent:?}");
        let refused = within(Kind::Session, limit, async { Err::<u8, _>(russh::Error::Disconnect) }).await;
        assert!(matches!(refused, Err(OpenError::Ssh(russh::Error::Disconnect))), "{refused:?}");
        let answered = within(Kind::Session, limit, async { Ok::<u8, russh::Error>(7) }).await;
        assert_eq!(answered.ok(), Some(7));
    }

    #[test]
    fn an_unanswered_open_is_recognised_through_any_context() {
        let silent = Unanswered { kind: Kind::Session, after: SESSION_OPEN };
        let cases: Vec<(&str, anyhow::Error, bool)> = vec![
            ("bare", anyhow::Error::new(silent), true),
            ("in OpenError", anyhow::Error::new(OpenError::Unanswered(silent)), true),
            ("with context", Err::<(), _>(OpenError::Unanswered(silent)).context("open a channel").unwrap_err(), true),
            ("context twice", Err::<(), _>(silent).context("a").context("b").unwrap_err(), true),
            ("a refusal", anyhow::Error::new(OpenError::Ssh(russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::AdministrativelyProhibited))), false),
            ("a disconnect", anyhow::Error::new(OpenError::Ssh(russh::Error::Disconnect)), false),
            ("other text that says timed out", anyhow::anyhow!("timed out connecting to the device"), false),
        ];
        for (name, e, want) in cases {
            assert_eq!(unanswered(&e), want, "{name}: {e:#}");
        }
    }

    #[test]
    fn the_message_says_what_was_asked_and_how_long_was_waited() {
        let cases = [
            (Kind::Session, SESSION_OPEN, "the device did not answer the request to open a session within 10 s; try again"),
            (Kind::DirectTcpip, DIRECT_OPEN, "the device did not answer the request to open a connection within 15 s; try again"),
            (Kind::Session, Duration::from_millis(300), "the device did not answer the request to open a session within 1 s; try again"),
            (Kind::Sftp, Duration::from_secs(10), "the device did not answer the request to open SFTP within 10 s; try again"),
        ];
        for (kind, after, want) in cases {
            let e = OpenError::Unanswered(Unanswered { kind, after });
            assert_eq!(e.to_string(), want);
            assert_eq!(format!("{:#}", anyhow::Error::new(e)), want, "no repeated text in the chain");
        }
    }
}
