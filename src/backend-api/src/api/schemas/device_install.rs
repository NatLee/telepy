//! 裝置安裝名稱：查看、整理、切換連入方式、改名。
//! Device install names: the view, tidying, switching the way in, renaming.

use super::*;

#[derive(ToSchema)]
pub struct DeviceInstallNames {
    /// systemd unit (`telepy-<install id>.service`)
    pub systemd: String,
    /// launchd label (`com.telepy.tunnel.<install id>`)
    pub launchd: String,
    /// The reconnect loop (`~/.ssh/telepy-<install id>.sh`)
    #[schema(rename = "loop")]
    pub loop_: String,
    pub known_hosts: String,
    /// Docker container name
    pub container: String,
    /// The unit / plist description (the install id only)
    pub description: String,
}

#[derive(ToSchema)]
pub struct DeviceInstallPart {
    /// service | process | cron | container | script | file
    pub kind: String,
    /// systemd / systemd-user / launchd / loop / docker / key / known_hosts / log …
    pub what: String,
    /// Unit, label, container or path
    pub name: String,
    /// The login account whose survey found it
    pub account: String,
    /// Named after this tunnel's install id
    pub private: bool,
    /// One of Telepy's earlier standard names
    pub earlier: bool,
    /// An extra copy: the tunnel already runs from its install-id service and this one would fight it on boot (decided from the key, server and what runs — not the name)
    pub extra: bool,
    /// The deleted tunnel whose install id this name carries (from the ledger); tunnel_id / tunnel_name only when it had the same owner
    pub retired: Option<DeviceInstallRetired>,
}

#[derive(ToSchema)]
pub struct DeviceInstallRetired {
    pub install_id: String,
    pub tunnel_id: Option<i64>,
    pub tunnel_name: Option<String>,
    pub retired_at: String,
}

#[derive(ToSchema)]
pub struct DeviceInstallTidyPlan {
    pub possible: bool,
    /// not_surveyed | windows | nothing_extra | needs_root | look_failed (null when possible)
    pub blocker: Option<String>,
    /// The extra services / containers that would be removed
    pub names: Vec<String>,
}

#[derive(ToSchema)]
pub struct DeviceInstallOther {
    /// Unit / plist / script file name, or the running ssh command
    pub name: String,
    pub port: Option<u16>,
    pub process: bool,
    pub account: String,
}

#[derive(ToSchema)]
pub struct DeviceInstallRenamePlan {
    pub possible: bool,
    /// not_surveyed | windows | nothing_to_rename | no_process | unparsed | needs_root | unknown_owner | odd_command | unsupported | extra | look_failed (null when possible)
    pub blocker: Option<String>,
    /// systemd | systemd_user | launchd_daemon | launchd_agent | loop
    pub method: Option<String>,
    /// The login account that installs the new service
    pub account: Option<String>,
    /// The account the tunnel runs as
    pub run_user: Option<String>,
    pub new_name: Option<String>,
    /// Older service names that would be replaced
    pub old: Vec<String>,
}

#[derive(ToSchema)]
pub struct DeviceInstallAccount {
    pub account: String,
    /// posix | windows (null = could not log in)
    pub platform: Option<String>,
    pub os: Option<String>,
    pub error: Option<String>,
}

#[derive(ToSchema)]
#[schema(description = "A tunnel's names on its device (a random install id, so nothing reveals who set it up) and what the last survey found there")]
pub struct DeviceInstall {
    pub install_id: String,
    pub names: DeviceInstallNames,
    pub online: bool,
    /// A rename is running
    pub busy: bool,
    pub surveyed_at: Option<String>,
    pub survey_error: Option<String>,
    pub accounts: Vec<DeviceInstallAccount>,
    pub parts: Vec<DeviceInstallPart>,
    /// Services to rename: neither named after the install id nor one of Telepy's earlier standard names (e.g. a name that shows who set the device up)
    pub older: Vec<String>,
    /// Telepy's earlier standard names (telepy-tunnel-<n>.service, com.telepy.tunnel.<n>, telepy-tunnel.service): fine to keep, may be renamed
    pub earlier: Vec<String>,
    /// Extra copies to remove (the tunnel already runs from its install-id service)
    pub extra: Vec<String>,
    /// Things on the device that dial another server; never touched by delete, survey or rename
    pub others: Vec<DeviceInstallOther>,
    /// The tunnel's key file when another server's tunnel uses it too (kept on delete)
    pub shared_key: Option<String>,
    /// The gateway port this server's devices dial
    pub server_port: String,
    pub rename: DeviceInstallRenamePlan,
    pub tidy: DeviceInstallTidyPlan,
    /// 換連線方式（例如改成自動）。/ Switching how it connects (e.g. to automatic).
    pub switch: DeviceInstallSwitchPlan,
    /// 裝置上的安裝是哪種格式：`settings`（值都在設定檔、服務只跑啟動腳本）、`earlier`（更早的），沒盤點過 = null。
    /// The install's layout on the device: `settings` (every value in the settings file, the service only starts the
    /// launcher), `earlier`, or null when never surveyed.
    pub layout: Option<String>,
    /// The level of this tunnel's service at the last survey: `system` (rejoin with sudo), `user`, or null
    pub level: Option<String>,
    /// Which kind of command a rejoin of this tunnel needs, the same answer as `service` of `POST …/rejoin`: `docker`, `compose`, `windows`, `openwrt`, or null (the usual sh command)
    pub service: Option<String>,
    /// 把較早格式的換成設定檔格式（怎麼連照舊）。/ Moving an earlier-layout install to the settings layout.
    pub update: DeviceInstallUpdatePlan,
    pub renamed_at: Option<String>,
    pub renamed_from: Vec<String>,
    /// 裝置上載體最近一次檢查 / 更新：`{state: current|updated|failed|skipped, kind?: binary|python, file?, version?, previous?, skip?, error?, by?}`；沒檢查過 = null。
    /// The device carrier's latest check / update; null = never checked.
    #[schema(value_type = Option<Object>)]
    pub carrier: Option<serde_json::Value>,
    pub carrier_checked_at: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceInstallStep {
    /// survey | install | standby | check | switch | remove | confirm (removing an extra copy: survey | remove | confirm)
    pub id: String,
    /// done | failed
    pub state: String,
    pub detail: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceInstallReport {
    /// The new service took over and nothing of the old one is left
    pub ok: bool,
    pub steps: Vec<DeviceInstallStep>,
    /// Failure code: a blocker, survey_failed, login_failed, install_failed, standby_timeout, check_failed, switch_failed, old_left, old_came_back, extra_left, extra_came_back, connection_lost
    pub code: Option<String>,
    pub error: Option<String>,
    pub method: Option<String>,
    pub account: Option<String>,
    pub new_name: Option<String>,
    pub old: Vec<String>,
    /// The new service's last log lines when it did not connect
    pub log: Option<String>,
}

/// `POST …/device-install/switch` 的內容。/ The switch request.
#[derive(ToSchema)]
pub struct DeviceInstallSwitchRequest {
    /// `auto`（SSH port 優先，被擋時走網頁 port）/ `websocket`（只走網頁 port）/ `ssh`（只走 SSH port）。
    #[schema(example = "auto")]
    pub transport: String,
}

/// 換連線方式能不能做、現在怎麼設定的。/ Whether a switch is possible, and how the device is set up now.
#[derive(ToSchema)]
pub struct DeviceInstallSwitchPlan {
    pub possible: bool,
    /// 不能做的原因（同改名的 blocker；Windows：`windows` = 不是一鍵加入裝的開機工作排程、`windows_sign_in` = 登入時才
    /// 啟動的安裝）。/ Why not (the rename's blockers; on Windows `windows` = not a one-command join's boot task,
    /// `windows_sign_in` = an install that starts at sign-in).
    pub blocker: Option<String>,
    /// 隧道的 `way_in`（`ssh` / `websocket` / `auto`；null = 不知道）。/ The tunnel's way in.
    pub way_in: Option<String>,
    /// 會被換掉的服務（現在跑這條隧道的）。/ The services a switch replaces (what runs the tunnel now).
    pub old: Option<Vec<String>>,
}

/// `update`：把較早格式的安裝換成設定檔格式（怎麼連照舊）能不能做。/ Whether an earlier-layout install can be moved
/// to the settings layout (the way it connects unchanged).
#[derive(ToSchema)]
pub struct DeviceInstallUpdatePlan {
    pub possible: bool,
    /// 不能做的原因（同改名的 blocker）；已經是新格式時 possible 是 false、這裡是 null。/ Why not (the rename's
    /// blockers); null with possible false when the install is in the settings layout already.
    pub blocker: Option<String>,
    /// 會被換掉的服務。/ The services it replaces.
    pub old: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct DeviceInstallRename {
    pub report: DeviceInstallReport,
    pub view: DeviceInstall,
}
