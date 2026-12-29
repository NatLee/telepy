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

/// 只給管理這條通道的人看的（主人、ADMIN、管理員）：別人的金鑰，和通道、登入帳號、區網主機怎麼變的。裡面有帳號清單沒給這個人的登入名稱、有位址和 port，
/// 頁面上也只有管得到的人看得到。
/// For who manages the tunnel only (its owner, an ADMIN, an administrator): other people's keys, and what became of the tunnel, its login accounts
/// and the LAN hosts behind it. Login names a person wasn't given, addresses and ports are in there, and the pages show those to the same people only.
pub const MANAGERS_ONLY: &[&str] = &["device_keys", "tunnel_created", "tunnel_changed", "tunnel_deleted", "login_account", "lan_host"];

/// [`MANAGERS_ONLY`]，寫成 SQL 的 `IN (…)` 裡面那樣。/ [`MANAGERS_ONLY`], as written inside an SQL `IN (…)`.
pub fn managers_only() -> String {
    MANAGERS_ONLY.iter().map(|kind| format!("'{kind}'")).collect::<Vec<_>>().join(", ")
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
        assert!(MANAGERS_ONLY.iter().all(|kind| seen.contains(kind)));
    }
}
