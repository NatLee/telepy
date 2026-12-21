//! 以 russh 原生連到裝置（取代 spawn `ssh`/`scp`）。
//! 傳輸在行程內：向內建 gateway 要一條裝置隧道上的 forwarded-tcpip 通道（`Gateway::open_stream`），直接在上面做
//! 對裝置 sshd 的 SSH 握手 —— 不經 loopback TCP、不占本機 port。共用連線見 `ssh::pool`。
//! gateway 沒啟用（沒有 host key 的開發環境、自帶 sshd 的測試）時才退回 TCP `ssh_target_host:port`。
//! 主機金鑰依隧道釘選（第一次使用時記下，之後不同就拒絕），見 `ssh::host_keys`。
//! 登入只用這條隧道自己的服務金鑰（`ssh::tunnel_keys`）；成功就記下「這個帳號驗證過」。
//! The device's host key is pinned per tunnel (trust on first use, refused when it changes), see `ssh::host_keys`.
//! Login uses the tunnel's own service key only; a success marks the account verified.
//! Native SSH connection to a device over an in-process gateway channel (no loopback TCP).

use crate::util::Locked;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context};
use russh::client::{self, Handle, Handler};
use russh::{Channel, ChannelMsg};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;

use crate::ports::{Device, Superseded};
use crate::ssh::host_keys;
use crate::ssh::sftp_watch::{Watch, Watched};
use crate::state::AppState;

/// 握手時要比對的隧道（沒有對應的隧道列時不檢查，例如測試自帶的 sshd）。/ The tunnel to check the host key against.
struct PinCheck {
    state: AppState,
    tunnel_id: i64,
    reverse_port: u16,
    /// 被拒絕時記下原因與這次看到的指紋（給錯誤訊息用）。/ Why and which fingerprint we refused, for the error message.
    refused: Arc<std::sync::Mutex<Option<(host_keys::Decision, String)>>>,
    /// 還沒釘選、握手時看到的那把：登入成功後才釘（[`settle`]）。/ The not-yet-pinned key the handshake saw; pinned after a login.
    unproven: Arc<std::sync::Mutex<Option<host_keys::KeyInfo>>>,
}

pub struct ClientHandler {
    pin: Option<PinCheck>,
}

impl ClientHandler {
    /// 不比對 host key（測試連 gateway 本身用；連裝置一律經 [`connect`]）。/ No host-key check (tests that dial the gateway itself).
    pub fn unchecked() -> Self {
        Self { pin: None }
    }
}

impl Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let Some(pin) = &self.pin else { return Ok(true) };
        let info = host_keys::key_info(key);
        match host_keys::verify(&pin.state, pin.tunnel_id, pin.reverse_port, &info).await {
            Ok(host_keys::Decision::Trust) => Ok(true),
            Ok(host_keys::Decision::Unproven) => {
                *pin.unproven.locked() = Some(info);
                Ok(true)
            }
            Ok(why) => {
                *pin.refused.locked() = Some((why, info.fingerprint));
                Ok(false)
            }
            // 查不到就拒絕（fail closed）。/ Fail closed when the check itself fails.
            Err(e) => {
                tracing::error!(tunnel_id = pin.tunnel_id, error = %e, "device host key check failed; refusing the connection");
                *pin.refused.locked() = Some((host_keys::Decision::Changed, info.fingerprint));
                Ok(false)
            }
        }
    }
}

/// 到裝置的一條 SSH 連線（drop 即關閉）。
pub struct DeviceConn {
    pub device: Handle<ClientHandler>,
}

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

fn client_config() -> Arc<client::Config> {
    Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        ..Default::default()
    })
}

/// 一次公鑰登入；回傳是否成功（失敗不是錯誤：還可以換一把再試）。/ One publickey attempt; false = refused, try another key.
async fn try_key(handle: &mut Handle<ClientHandler>, user: &str, key: &Arc<PrivateKey>) -> anyhow::Result<bool> {
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    Ok(handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(key.clone(), hash)).await?.success())
}

/// 這條隧道的金鑰不被接受時給人看的說明（終端機、檔案管理、API 的錯誤訊息都會帶到）。
/// What people read when the device refuses the tunnel's key (terminal, file manager and API errors carry it).
pub const KEY_REFUSED: &str = "the device does not accept this tunnel's service key";
pub const KEY_REFUSED_HINT: &str =
    "its authorized_keys does not list the key, so authorize the device again: run the one-line join again, or add the key from step 3 of the tunnel's setup (the tunnel's Service Keys shows it)";

/// 只用這條隧道自己的金鑰（全站共用一把的做法已經拿掉：誰能把隧道指到一台機器，就能讓後端用那把登入）。
/// The tunnel's own key only. (There used to be one site-wide key; whoever could point a tunnel at a machine could
/// make the backend log in there with it.)
async fn authenticate(state: &AppState, handle: &mut Handle<ClientHandler>, user: &str, id: i64) -> anyhow::Result<()> {
    let Some(key) = crate::ssh::tunnel_keys::private(state, id).await else {
        bail!("this tunnel's service key cannot be read (a changed SECRET_KEY makes the stored keys unreadable; `telepy-server doctor` lists them). Put the previous SECRET_KEY back");
    };
    if try_key(handle, user, &key).await? {
        return Ok(());
    }
    bail!("{KEY_REFUSED} for user '{user}': {KEY_REFUSED_HINT}")
}

/// 到裝置的握手（含主機金鑰鎖定），還沒認證。釘選、登入用的都是 `dev` 這條通道的（不用 port 去查是誰的）。通道已經不擁有
/// 這個 port（換了號碼、被刪了、port 給了別條）就是 [`Superseded`]；經 gateway 時，轉發本身也要是這條通道的
/// （`Gateway::open_stream`），所以查完 DB 之後才換手的也到不了別人的機器。
/// The handshake with the device (host-key pinning included), not authenticated. The pin and the login are `dev`'s
/// tunnel's (nothing looks the port's owner up). A tunnel that no longer owns the port (renumbered, deleted, the port
/// given to another) is [`Superseded`]; through the gateway the forward itself must be this tunnel's
/// (`Gateway::open_stream`), so a change of hands after the DB check cannot reach another machine either.
async fn handshake(state: &AppState, dev: Device, standby: bool) -> anyhow::Result<(Handle<ClientHandler>, Unproven)> {
    let port = u16::try_from(dev.port).context("invalid reverse port")?;
    if !still_owns(state, dev).await? {
        return Err(Superseded::error());
    }
    let refused = Arc::new(std::sync::Mutex::new(None));
    let unproven = Arc::new(std::sync::Mutex::new(None));
    let tunnel_id = dev.tunnel_id;
    let handler = || ClientHandler { pin: Some(PinCheck { state: state.clone(), tunnel_id, reverse_port: port, refused: refused.clone(), unproven: unproven.clone() }) };
    let connected = if state.config.gateway_enabled {
        let stream = if standby { state.gateway.open_standby_stream(dev).await? } else { state.gateway.open_stream(dev).await? };
        client::connect_stream(client_config(), stream, handler()).await.context("ssh handshake with the device")
    } else {
        let host = state.config.ssh_target_host.as_str();
        client::connect(client_config(), (host, port), handler()).await.with_context(|| format!("connect to {host}:{port}"))
    };
    match connected {
        Ok(d) => Ok((d, Unproven { tunnel_id, port, key: unproven.locked().take() })),
        Err(e) => {
            match refused.locked().take() {
                Some((why, fp)) => Err(refusal(why, &fp)),
                None => Err(e),
            }
        }
    }
}

/// 這條通道現在還是這個 port 的主人。/ Whether the tunnel still owns this port.
async fn still_owns(state: &AppState, dev: Device) -> anyhow::Result<bool> {
    let t = crate::db::tunnels::by_id(&state.db, dev.tunnel_id).await.context("look the tunnel up")?;
    Ok(t.is_some_and(|t| t.reverse_port == dev.port))
}

fn refusal(why: host_keys::Decision, fingerprint: &str) -> anyhow::Error {
    match why {
        host_keys::Decision::Claimed => anyhow::anyhow!("{}: the device presented {fingerprint}; {}.", host_keys::CLAIMED, host_keys::CLAIMED_HINT),
        _ => anyhow::anyhow!("{}: the device presented {fingerprint}, which is not the key Telepy pinned for this tunnel. The owner can review it in the tunnel's details.", host_keys::CHANGED),
    }
}

/// 握手時看到、還沒釘選的主機金鑰。釘選等於認領這台機器，所以等登入成功才做。
/// The host key a handshake saw while nothing was pinned. A pin claims the machine, so it waits for a login.
struct Unproven {
    tunnel_id: i64,
    port: u16,
    key: Option<host_keys::KeyInfo>,
}

impl Unproven {
    /// 登入成功後呼叫：釘選。期間被別的金鑰釘走或機器被別的帳號認領 → 這條連線不能用。
    /// Call after a successful login: pin. Pinned to another key or claimed by another account meanwhile → an error.
    async fn settle(self, state: &AppState) -> anyhow::Result<()> {
        let (tunnel_id, Some(key)) = (self.tunnel_id, self.key) else { return Ok(()) };
        match host_keys::confirm(state, tunnel_id, self.port, &key).await {
            Ok(host_keys::Decision::Trust) => Ok(()),
            Ok(why) => Err(refusal(why, &key.fingerprint)),
            Err(e) => {
                tracing::error!(tunnel_id, error = %e, "device host key could not be pinned; refusing the connection");
                Err(refusal(host_keys::Decision::Changed, &key.fingerprint))
            }
        }
    }
}

async fn connect_inner(state: &AppState, username: &str, dev: Device, standby: bool) -> anyhow::Result<DeviceConn> {
    let (mut device, unproven) = handshake(state, dev, standby).await?;
    authenticate(state, &mut device, username, dev.tunnel_id).await.context("device auth")?;
    unproven.settle(state).await?;
    crate::ssh::tunnel_keys::verified(state, dev.tunnel_id, username).await;
    Ok(DeviceConn { device })
}

/// 連線 + 認證，整體 30s 逾時。每次都是新的一條；要共用請走 `ssh::pool`。連的是 `dev` 這條通道的裝置：通道已經不擁有
/// 這個 port 時是 [`Superseded`]（[`handshake`]）。
/// Connect and authenticate (30 s overall). Always a fresh connection; use `ssh::pool` to share one. It reaches `dev`'s
/// device: [`Superseded`] when the tunnel no longer owns the port ([`handshake`]).
pub async fn connect(state: &AppState, username: &str, dev: Device) -> anyhow::Result<DeviceConn> {
    tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(state, username, dev, false))
        .await
        .map_err(|_| anyhow::anyhow!("timed out connecting to the device"))?
}

/// 裝置的 sshd 收不收這把金鑰（只試這一把，不碰服務金鑰；成功就斷線）。找 authorized_keys 用：在候選檔裡暫時放一把
/// 臨時金鑰，能登入 = sshd 讀的是那個檔。/ Whether the device's sshd accepts this one key (only this key, never the
/// service keys; disconnects right after). Used to find the authorized_keys file the server reads: a throwaway key placed
/// in a candidate file logs in = the server reads that file.
pub async fn accepts_key(state: &AppState, username: &str, dev: Device, key: &Arc<PrivateKey>) -> anyhow::Result<bool> {
    let run = async {
        let (mut device, unproven) = handshake(state, dev, false).await?;
        let ok = try_key(&mut device, username, key).await?;
        let _ = device.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        if ok {
            unproven.settle(state).await?;
        }
        anyhow::Ok(ok)
    };
    tokio::time::timeout(CONNECT_TIMEOUT, run).await.map_err(|_| anyhow::anyhow!("timed out connecting to the device"))?
}

/// 經**備援**連線登入（改名交接時，確認新的服務真的到得了裝置，才讓它接手）。
/// Log in through the standby connection (a rename checks the new service reaches the device before promoting it).
pub async fn connect_standby(state: &AppState, username: &str, dev: Device) -> anyhow::Result<DeviceConn> {
    tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(state, username, dev, true))
        .await
        .map_err(|_| anyhow::anyhow!("timed out connecting to the device"))?
}

impl DeviceConn {
    /// 開 `sftp` subsystem。/ Open an SFTP subsystem channel.
    pub async fn sftp(&self) -> anyhow::Result<SftpSession> {
        let channel = crate::ssh::open::session(&self.device, crate::ssh::open::SESSION_OPEN).await?;
        start_sftp(channel).await
    }
}

/// 等裝置回覆 `sftp` 子系統要求的時間。/ How long to wait for the subsystem reply.
const SUBSYSTEM_REPLY: Duration = Duration::from_secs(10);

/// 在 session channel 上要 `sftp` 子系統並**等裝置回覆**：沒有這個子系統的裝置回 failure，立刻報錯，
/// 不必等 SFTP 初始化逾時（檔案管理因此能馬上退回 exec）。
/// Request the sftp subsystem and wait for the reply, so a device without it fails fast.
pub async fn start_sftp(channel: Channel<client::Msg>) -> anyhow::Result<SftpSession> {
    let channel = open_sftp(channel).await?;
    SftpSession::new(channel.into_stream()).await.context("start SFTP")
}

/// 大量傳輸用：INIT（和 `limits@openssh.com`）照一般的 10 秒，開好之後每個請求才放寬到 `secs` —— 一開始就用
/// 120 秒的話，一台不回答的裝置光是開 SFTP 就要等到 ~240 秒。
/// For a bulk transfer: startup (INIT, then `limits@openssh.com`) keeps the normal 10 s per request and only then is
/// each request allowed `secs`; starting with 120 s let an unanswering device hold the opening for ~240 s.
pub async fn start_sftp_slow_requests(channel: Channel<client::Msg>, secs: u64) -> anyhow::Result<SftpSession> {
    let sftp = start_sftp(channel).await?;
    sftp.set_timeout(secs);
    Ok(sftp)
}

/// [`start_sftp`]，外加看著 channel 的健康狀態（連線池共用的那條）。
/// [`start_sftp`] plus a health watch on the channel (the pool's shared one).
pub async fn start_sftp_watched(channel: Channel<client::Msg>) -> anyhow::Result<(SftpSession, Arc<Watch>)> {
    let channel = open_sftp(channel).await?;
    let (stream, watch) = Watched::new(channel.into_stream());
    Ok((SftpSession::new(stream).await.context("start SFTP")?, watch))
}

/// 要子系統；失敗就把 channel 關掉 —— 光是 drop 一條 `Channel` 不會送 close，裝置會一直算著這個 session（MaxSessions）。
/// Ask for the subsystem; on failure close the channel, since dropping a bare `Channel` sends no close and the
/// device would keep counting the session against MaxSessions.
pub(crate) async fn open_sftp(mut channel: Channel<client::Msg>) -> anyhow::Result<Channel<client::Msg>> {
    match ask_for_sftp(&mut channel).await {
        Ok(()) => Ok(channel),
        Err(e) => {
            // 收尾也有期限：佇列卡住時 close 也會卡。/ Bounded too: a stuck queue blocks the close as well.
            let _ = crate::ssh::open::cleanup(channel.close()).await;
            Err(e)
        }
    }
}

/// 送出要求與等回覆一起算在 [`SUBSYSTEM_REPLY`] 裡（送出本身也可能排在卡住的佇列後面）。
/// Sending the request and waiting for the reply share [`SUBSYSTEM_REPLY`] (the send itself can queue behind a stall).
async fn ask_for_sftp(channel: &mut Channel<client::Msg>) -> anyhow::Result<()> {
    let reply = tokio::time::timeout(SUBSYSTEM_REPLY, async {
        channel.request_subsystem(true, "sftp").await.context("request the sftp subsystem")?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => bail!("the device has no sftp subsystem"),
                Some(ChannelMsg::Close) | Some(ChannelMsg::Eof) | None => bail!("the device closed the channel"),
                Some(_) => {}
            }
        }
    })
    .await;
    match reply {
        Ok(r) => r,
        // 型別化：連線池 / 檔案管理認得「沒回答」，不再冷開第二條。/ Typed, so the pool and file manager don't cold-open again.
        Err(_) => Err(crate::ssh::open::Unanswered { kind: crate::ssh::open::Kind::Sftp, after: SUBSYSTEM_REPLY }.into()),
    }
}
