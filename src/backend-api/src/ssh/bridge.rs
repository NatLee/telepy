//! 給 OpenSSH 客戶端用的一次性入口：在 `127.0.0.1:<臨時埠>` 等**一條**連線，把它橋到連線池那條裝置連線上、
//! 由裝置 sshd 開往 `host:port` 的 direct-tcpip channel（= 以前 `ProxyCommand ssh -W` 那一跳）。
//! 區網主機的網頁終端機用它：最後一跳仍是 OpenSSH（密碼 / 鍵盤互動提示要出現在 PTY 裡），第一跳不再經過
//! gateway 的 loopback listener。只收第一條連線、30 秒沒人來就關掉。
//! A one-shot local entry point for an OpenSSH client: one connection, bridged to a direct-tcpip channel
//! the device's sshd opens to `host:port` on the shared device connection.

use std::time::Duration;

use anyhow::Context;
use tokio::net::TcpListener;

use super::pool::Lease;
use super::resolve::Resolver;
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
    let target = Resolver::default().target(&state, &lease, &host).await.map_err(|e| e.context(Unreachable(format!("cannot resolve {host} on the device"))))?;
    let channel = lease.direct_tcpip(target.as_str(), u32::from(port), "127.0.0.1", 0).await.map_err(|e| anyhow::Error::new(e).context(Unreachable(format!("the device could not reach {host}:{port}"))))?;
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
