//! 裝置加入（`api::join`）：加入票與註冊。
//! Device join (`api::join`): join tickets and registration.

use super::*;

#[derive(ToSchema)]
pub struct JoinRequest {
    /// Tunnel name to use (default: the device's hostname)
    pub name: Option<String>,
    /// `auto` (default: the SSH port first, the web port when it is blocked; the command gets `--auto`), `ssh` (`--via-ssh`, the SSH port only) or `websocket` (`--via-web`, the web port only)
    pub transport: Option<String>,
    /// "mine" seeds the new device's key list with your keys; "empty" (default) leaves it empty
    #[schema(example = "mine")]
    pub key_list: Option<String>,
    /// New devices only (default false): a machine whose key already is one of your tunnels is refused (409) and left as it is
    pub new_only: Option<bool>,
}

#[derive(ToSchema)]
#[schema(description = "A join ticket as the owner sees it; the token itself is only returned once, on creation")]
pub struct JoinTicket {
    pub id: String,
    pub name: Option<String>,
    pub key_list_mine: bool,
    /// ssh | websocket
    pub transport: String,
    /// The tunnel this command rejoins (minted on the tunnel's page): any other machine key is refused
    pub rejoin: Option<i64>,
    /// Accepts a new device only: a machine that already is a tunnel is refused
    pub new_only: bool,
    /// waiting | registered | connected | verified | failed
    pub phase: String,
    pub detail: Option<String>,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub reverse_port: Option<i64>,
    pub username: Option<String>,
    pub ssh_port: Option<i64>,
    pub hostname: Option<String>,
    pub os: Option<String>,
    /// Your other tunnel on this very machine (same SSH host key), when there is one
    pub same_machine_as: Option<SameMachineTunnel>,
    pub created_at: String,
    pub expires_at: String,
    /// Telepy running this command on the device for the owner (`POST /api/reverse/server/{id}/rejoin/run`); null when the owner pastes it
    pub run: Option<RejoinRun>,
}

#[derive(ToSchema)]
#[schema(description = "Telepy running a rejoin on the device. Never the token, never the folder on the device")]
pub struct RejoinRun {
    /// starting | running | finished | failed | unknown (never tried again by itself)
    pub state: String,
    /// The login account Telepy ran it as
    pub account: String,
    /// system | user
    pub level: String,
    /// Why it did not succeed: launch_unknown (its start was not seen; still followed) | launch_failed | device_changed | install_failed | secure_http_unavailable (no HTTP tool that keeps the token off a command line; nothing installed) | not_verified | timeout | restarted
    pub code: Option<String>,
    /// The end of the script's output (at most 4 KiB; join tokens and the values of ARG= / PROXY_COMMAND= / PROXY_JUMP= / HTTP_PROXY= masked)
    pub log_tail: Option<String>,
    /// done | left | pending: whether the temporary folder on the device was removed (the token and the script are removed by the device itself)
    pub cleanup: String,
}

#[derive(ToSchema)]
#[schema(description = "Telepy started the rejoin on the device; follow it with GET /api/reverse/join/{id}")]
pub struct RejoinRunStarted {
    pub id: String,
    /// waiting at first
    pub phase: String,
    pub expires_at: String,
    /// The tunnel being rejoined
    pub rejoin: i64,
    pub tunnel_name: String,
    pub run: RejoinRun,
}

#[derive(ToSchema)]
pub struct JoinTicketCreated {
    /// The ticket's fields sit at the top level of the answer, next to the command fields
    #[serde(flatten)]
    pub ticket: JoinTicket,
    /// Single-use secret for the device (`tpj_…`)
    pub token: String,
    pub install_url: String,
    /// `curl -fsSL '<install_url>' | sudo sh -s -- --token <token>`
    pub command: String,
    /// The same without sudo (user-level service)
    pub command_no_sudo: String,
    /// The command for an OpenWrt router: `wget -O- '<install_url>' | sh -s -- --token <token>` (a stock image has no curl and no sudo; its login is root)
    pub command_openwrt: String,
    /// The Windows PowerShell script (`/api/join/install.ps1`)
    pub install_url_windows: String,
    /// The Windows command, for PowerShell or cmd: `powershell -NoProfile -ExecutionPolicy Bypass -Command "… & ([scriptblock]::Create((irm '<install_url_windows>'))) -Token <token>"`. Run in a window opened as administrator, the tunnel starts at boot; in a normal one, at sign-in
    pub command_windows: String,
    /// The tunnel in a Docker container: the sh script with `--service docker`, without sudo (the script asks for it when only the docker commands need it)
    pub command_docker: String,
    /// The same from a compose file the script writes: `--service compose`
    pub command_compose: String,
}

#[derive(ToSchema)]
pub struct JoinCommand {
    #[serde(flatten)]
    pub created: JoinTicketCreated,
    /// The level of the service the last survey found: `system` (run the command with sudo), `user`, or null (unknown)
    pub level: Option<String>,
    /// Which of the commands fits this device: `docker` / `compose` when the tunnel was last joined as a container (`command_docker` / `command_compose`), `windows` when its survey, else its last join, else its device facts say so (`command_windows`), `openwrt` when its last join or its device facts say it is an OpenWrt router (`command_openwrt`); null = the usual one, by `level`
    pub service: Option<String>,
}

#[derive(ToSchema)]
#[schema(description = "Sent by the install script")]
pub struct JoinRegistration {
    /// The script writes the `LOGIN_TAG` it is answered into the new service's login (`GATEWAY_USER-INSTALL_ID.LOGIN_TAG`). Only then does a registration of an existing tunnel get a tag, and only then is its check bound to it
    pub login_tags: Option<bool>,
    pub public_key: String,
    pub hostname: Option<String>,
    /// Account on the device that Telepy logs in to
    pub username: String,
    #[schema(example = 22)]
    pub ssh_port: Option<i64>,
    pub os: Option<String>,
    pub name: Option<String>,
    /// This machine's SSH host keys (`type base64`, verified by the script with a strict handshake). Pinned at once; a machine another account's tunnel already pins is refused (409)
    pub host_keys: Option<Vec<String>>,
    /// What the script found on the device: `shell`, `os`, `arch`, `http`, `client`, `server`, `init`, `keepalive` (ssh | tcp), `key_format`, `authorized_keys`, `ssh_host`, `transport` (ssh | websocket | auto), `carrier` (`binary <target>` | `python3` | `none`: which web-port carrier was installed), `compat` (list, e.g. `no_server_alive`). Allow-listed, ≤ 120 chars each
    #[schema(value_type = Object)]
    pub facts: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct JoinError {
    pub error: String,
    /// too_many_join_tokens
    pub code: String,
}

#[derive(ToSchema)]
#[schema(description = "The join token in the body, so it is never part of a URL")]
pub struct JoinTokenBody {
    /// The join command's one-time token (`tpj_…`)
    pub token: String,
}

#[derive(ToSchema)]
#[schema(description = "Sent by the install script to `POST /api/join/register`: the registration with the join token in the body")]
pub struct JoinRegisterBody {
    /// The join command's one-time token (`tpj_…`)
    pub token: String,
    #[serde(flatten)]
    pub registration: JoinRegistration,
}
