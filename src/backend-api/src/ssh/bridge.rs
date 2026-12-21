//! 給 OpenSSH 客戶端用的一次性入口：在 `127.0.0.1:<臨時埠>` 等**一條**連線，把它橋到連線池那條裝置連線上、
//! 由裝置 sshd 開往 `host:port` 的 direct-tcpip channel（= 以前 `ProxyCommand ssh -W` 那一跳）。
//! 區網主機的網頁終端機用它：最後一跳仍是 OpenSSH（密碼 / 鍵盤互動提示要出現在 PTY 裡），第一跳不再經過
//! gateway 的 loopback listener。只收第一條連線、30 秒沒人來就關掉。
//! A one-shot local entry point for an OpenSSH client: one connection, bridged to a direct-tcpip channel
//! the device's sshd opens to `host:port` on the shared device connection.

use std::time::Duration;

use anyhow::Context;
use tokio::net::TcpListener;

use super::open::OpenError;
use super::pool::Lease;
use super::resolve::{NotFound, Resolver};
use crate::state::AppState;

/// 裝置連不到那台區網主機（在裝置上解析不了名稱、裝置拒絕或連不上）：通道本身好好的，不是離線。終端機回 4023。
/// The device could not reach the LAN host (the name did not resolve on the device, a refusal, a failed connect): the
/// tunnel itself is fine, so not offline. The terminal answers 4023.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 開往區網主機的 channel 失敗時，算不算「裝置連不到那台主機」（4023）：只有裝置**明白拒絕**（`ChannelOpenFailure`：
/// 連不上、被拒、名稱不對）而且裝置連線還在才算。連線斷了（傳輸錯誤、裝置剛斷）是通道的問題，照「離線」走；
/// 沒回答另有 4019。/ Whether a failed open toward a LAN host means "the device could not reach it" (4023): only an
/// explicit refusal from the device while its connection is still up. A dropped connection is the tunnel's problem
/// (offline), and no answer has its own 4019.
pub fn lan_unreachable(err: &OpenError, device_gone: bool) -> bool {
    !device_gone && matches!(err, OpenError::Ssh(russh::Error::ChannelOpenFailure(_)))
}

/// 終端機的關閉碼：裝置連不到區網主機。/ The terminal's close code: the device could not reach the LAN host.
pub const CLOSE_UNREACHABLE: u16 = 4023;

/// 沒人來連的話多久關掉。/ How long to wait for the client.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);

/// 開好入口，回 loopback 埠；連線結束（或逾時）時 lease（傳輸 lease）一起歸還。到目標的 channel **先**開好才回：
/// 名稱解析不了、裝置拒絕或沒回答（`ssh::open::Unanswered`）都直接是呼叫端的錯誤（終端機據此回 4019 / 4005），
/// 不會變成 OpenSSH 那邊一句看不出原因的「連線被關了」。/ Returns the loopback port to dial. The channel to the target
/// is opened first, so a name that won't resolve, a refusal or no answer is the caller's error (the terminal turns it
/// into 4019 / 4005) instead of an unexplained "connection closed" in OpenSSH.
pub async fn one_shot(state: AppState, lease: Lease, host: String, port: u16) -> anyhow::Result<u16> {
    // 名稱（例如 nas.local）先經 resolve：macOS 裝置上不能把名稱交給 sshd-session。
    // 只有確定「裝置上查不到這個名稱」（`resolve::NotFound`）才算連不到；解析自己借的 session 開不了、握手失敗、
    // 沒回答，都是裝置連線的問題。/ Only a confirmed "the name does not resolve on the device" counts as unreachable;
    // the lookup's own session failing to open, a failed handshake or no answer is the device connection's problem.
    let target = match Resolver::default().target(&state, &lease, &host).await {
        Ok(target) => target,
        Err(e) if e.chain().any(|c| c.is::<NotFound>()) && !lease.device().is_closed() => return Err(e.context(Unreachable(format!("cannot resolve {host} on the device")))),
        Err(e) => return Err(e),
    };
    let channel = match lease.direct_tcpip(target.as_str(), u32::from(port), "127.0.0.1", 0).await {
        Ok(channel) => channel,
        Err(e) if lan_unreachable(&e, lease.device().is_closed()) => return Err(anyhow::Error::new(e).context(Unreachable(format!("the device could not reach {host}:{port}")))),
        Err(e) => return Err(anyhow::Error::new(e).context(format!("open a channel to {host}:{port} through the device"))),
    };
    let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
        Ok(l) => l,
        Err(e) => {
            let _ = crate::ssh::open::cleanup(channel.close()).await;
            return Err(e).context("bind a loopback entry point");
        }
    };
    let local = listener.local_addr()?.port();
    tokio::spawn(async move {
        let Ok(Ok((tcp, _peer))) = tokio::time::timeout(ACCEPT_TIMEOUT, listener.accept()).await else {
            tracing::debug!(%host, port, "bridge: nobody connected; closing");
            // drop 一條 `Channel` 不會送 close：自己關。/ Dropping a `Channel` sends no close: close it.
            let _ = crate::ssh::open::cleanup(channel.close()).await;
            return;
        };
        drop(listener);
        let _ = tcp.set_nodelay(true);
        crate::relay::both(tcp, channel.into_stream(), state.config.relay_half_closed).await;
        drop(lease);
    });
    Ok(local)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::open::{Kind, Unanswered};
    use std::time::Duration;

    #[test]
    fn only_an_explicit_refusal_on_a_live_connection_is_unreachable() {
        let refused = || OpenError::Ssh(russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::ConnectFailed));
        let unanswered = || OpenError::Unanswered(Unanswered { kind: Kind::DirectTcpip, after: Duration::from_secs(15) });
        let cases = [
            (refused(), false, true, "the device refused: the host is unreachable"),
            (refused(), true, false, "the device connection is gone: offline, not unreachable"),
            (OpenError::Ssh(russh::Error::Disconnect), false, false, "a transport error is the tunnel's problem"),
            (OpenError::Ssh(russh::Error::SendError), false, false, "so is a send error"),
            (unanswered(), false, false, "no answer has its own code"),
        ];
        for (err, gone, want, why) in cases {
            assert_eq!(lan_unreachable(&err, gone), want, "{why}");
        }
    }
}
