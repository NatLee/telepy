//! 稽核日誌的每一種紀錄（`telepy_gateway_event.event`），全部在這張表裡。`Gateway::event` 在 debug 建置裡會查，所以跑到新的
//! 種類而忘了加的測試會失敗；網頁的 `gatewayLogs.test.ts` 讀這個檔案，每一種都要有標籤和三種語言的名稱。
//! Every kind of line in the audit log (`telepy_gateway_event.event`), all of them here. `Gateway::event` checks it in debug
//! builds, so a test that reaches a kind somebody forgot to add fails; the web's `gatewayLogs.test.ts` reads this file, and
//! each kind needs a badge there, named in three languages.

pub const KINDS: &[&str] = &[
    // 裝置的連線。/ A device's connection.
    "listening",
    "accepted",
    "forward",
    "forward_released",
    "standby_forward",
    "handover",
    "disconnect",
    "preauth_close",
    "degraded",
    "recovered",
    "ip_changed",
    "ip_rotated",
    "join",
    "left",
    "leave_refused",
    // 被擋下來的，或不對勁的。/ Refused, or not as it should be.
    "refused_forward",
    "refused_direct",
    "refused_proxy",
    "proxy_unlisted",
    "failed_publickey",
    "invalid_user",
    "expired_key",
    "host_key_mismatch",
    "claim_refused",
    "claim_attempt",
    "device_warning",
    // 裝置上的服務。/ The service on the device.
    "service_renamed",
    "service_switched",
    "service_extra_removed",
    "service_extra_unfinished",
    "carrier_updated",
    "carrier_update_failed",
    "rejoin_started",
    "rejoin_finished",
    "rejoin_failed",
    // 通道本身和它的登入帳號。/ The tunnel itself and its login accounts.
    "tunnel_created",
    "tunnel_changed",
    "tunnel_deleted",
    "login_account",
    // 通道的金鑰、主機金鑰、號碼。/ A tunnel's keys, host key and number.
    "host_key_pinned",
    "host_key_sent",
    "host_key_accepted",
    "host_key_forgotten",
    "device_key_changed",
    "device_key_owner_disabled",
    "device_keys",
    "reverse_port_changed",
    // 有人用了一條通道。/ Somebody used a tunnel.
    "terminal_open",
    "terminal_close",
    "terminal_watch",
    "terminal_watch_end",
    "terminal_control_granted",
    "terminal_control_revoked",
    "terminal_detach_setting",
    "files_open",
    "files_close",
    "files_edit",
    "files_delete",
    "files_upload_cleaned",
    "browser_open",
    "browser_close",
    "desktop_open",
    "desktop_close",
    "rustdesk_open",
    "rustdesk_close",
    "rustdesk_file_delete",
    "rustdesk_file_rename",
    "proxy_open",
    "proxy_close",
    "session_ended",
    "recording_setting",
    "recording_deleted",
    "command_blocked",
    "command_held",
    "command_approved",
    "command_denied",
    "command_expired",
    "command_cancelled",
    "command_rule",
    // 區網。/ The LAN behind a device.
    "lan_host",
    "lan_terminal",
    "lan_files",
    "lan_files_close",
    "lan_scan",
    "lan_schedule",
    "lan_new_hosts",
    "lan_wake",
    "lan_os",
    // 誰能用什麼。/ Who may use what.
    "share",
    "group_share",
    "share_group",
    "access_request",
    "step_up_required",
    "step_up_setting",
    "user_group",
    "feature_grant",
    // 帳號，和進得了帳號的每一種方式。/ Accounts, and every way into one.
    "user_created",
    "user_disabled",
    "user_enabled",
    "admin_role",
    "registration",
    "password_changed",
    "password_link",
    "password_temporary",
    "mfa_changed",
    "mfa_reset",
    "user_signed_out",
    "sign_in_reused",
    "user_key",
    "user_key_import",
    "google_link",
    "sso_link",
    "sso_role",
    "scim_user",
    "scim_group",
    "api_token",
    "machine_token",
    "connected_app",
    "cli_sign_in",
    "token_call",
    // 整個網站。/ The whole site.
    "site_settings",
    "sso_provider",
    "scim_token",
    "snippet",
    "webhook",
    "webhook_optout",
    "notify_default",
    "health_ack",
    "audit_reseal",
    "carriers_updated",
    "carriers_update_failed",
    "datasets_updated",
    "datasets_update_failed",
];

// 一條通道的日誌，只能用它的人（不管理它的）讀得到哪幾種（[`super::readers`]）：說到他自己的，和下面 `DEVICE`、`DEVICE_DETAILS` 這兩張。兩張都沒有的只給
// 管理的人，所以新的一種沒有想過要給誰看，是少給人看，不是多給。說設定的（`reverse_port_changed` 這些）不在上面：誰改的、用哪把 token 或哪台電腦改的寫在裡面。
// Which kinds of a tunnel's log are read by those who only use it, and don't manage it ([`super::readers`]): what is about themselves, and the two lists
// below, `DEVICE` and `DEVICE_DETAILS`. A kind on neither is for who manages the tunnel, so a new one nobody thought about is read by too few and not by too many.
// Those about a setting (`reverse_port_changed` and the like) are not on them: who changed it, and with which token or on which computer, is in the line.

/// 裝置自己的事：看得到這條通道的人都讀得到。記了來源（`peer`）的，那個位址也在文字裡，就只給看得到裝置位址的人。
/// What the device does by itself: for everybody who sees the tunnel. One that keeps where it came from (`peer`) has that address in its text as well, and is then
/// only for who may see the device's address.
pub const DEVICE: &[&str] = &["forward", "forward_released", "handover", "degraded", "recovered", "host_key_mismatch", "claim_refused", "lan_new_hosts"];

/// 裝置自己的事，但說的就是它的位址或它的狀況：只給看得到這些的人（`permissions::can_see_endpoint`）。
/// The device's own doing as well, but about its address or the state it is in: only for who may see those (`permissions::can_see_endpoint`).
pub const DEVICE_DETAILS: &[&str] = &["ip_changed", "ip_rotated", "device_warning"];

/// 說的是裝置後面的區網：還要有「區網探索」，管理的人也一樣，跟區網頁相同。經過裝置去用一台區網主機（`lan_terminal`、`lan_files`、`lan_wake`）不算：那是一個
/// session，跟別的一樣。
/// About the LAN behind the device: needs LAN discovery on top, managers too, as the Network page does. Using a LAN host through the device (`lan_terminal`,
/// `lan_files`, `lan_wake`) doesn't count: that is a session like any other.
pub const LAN: &[&str] = &["lan_host", "lan_scan", "lan_schedule", "lan_new_hosts", "lan_os"];

/// 一定說得出是哪個人的（`EventLog::event_about`）：那個人要讀得到自己的，忘了說的話 debug 建置會停下來。
/// Always about somebody (`EventLog::event_about`), who is to read their own; a debug build stops at one written without saying whom.
pub const ABOUT_SOMEBODY: &[&str] = &[
    "terminal_open",
    "terminal_close",
    "terminal_watch",
    "terminal_watch_end",
    "terminal_control_granted",
    "terminal_control_revoked",
    "files_open",
    "files_close",
    "files_edit",
    "files_delete",
    "files_upload_cleaned",
    "browser_open",
    "browser_close",
    "desktop_open",
    "desktop_close",
    "rustdesk_open",
    "rustdesk_close",
    "rustdesk_file_delete",
    "rustdesk_file_rename",
    "proxy_open",
    "proxy_close",
    "session_ended",
    "recording_deleted",
    "command_blocked",
    "command_held",
    "command_approved",
    "command_denied",
    "command_expired",
    "command_cancelled",
    "lan_terminal",
    "lan_files",
    "lan_files_close",
    "lan_wake",
    "share",
    "access_request",
    "step_up_required",
    "token_call",
];

/// MCP 的 `tunnel_status` 不說的，不管是誰的 token：別人的金鑰、通道和登入帳號怎麼變的，那是在面板上管理的事。
/// What MCP's `tunnel_status` never tells, whoever the token belongs to: other people's keys, and what became of the tunnel and its login accounts, is managed on
/// the panel.
pub const NOT_FOR_A_TOKEN: &[&str] = &["device_keys", "tunnel_created", "tunnel_changed", "tunnel_deleted", "login_account", "lan_host"];

/// 一張清單，寫成 SQL 的 `IN (…)` 裡面那樣。/ A list, as written inside an SQL `IN (…)`.
pub fn sql(kinds: &[&str]) -> String {
    kinds.iter().map(|kind| format!("'{kind}'")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for kind in KINDS {
            assert!(seen.insert(kind), "{kind} is listed twice");
        }
        for list in [DEVICE, DEVICE_DETAILS, LAN, ABOUT_SOMEBODY, NOT_FOR_A_TOKEN] {
            assert!(list.iter().all(|kind| seen.contains(kind)), "{list:?}");
        }
    }
}
