/**
 * 日誌頁的小工具：事件種類 → 標籤色 / 分類、篩選。純函式，`gatewayLogs.test.ts` 有測試；依日期分組與高亮在 `timeline.ts`。
 * Logs page helpers: event kind → badge tone / category and filtering; day grouping and highlighting live in `timeline.ts`.
 */
import type { TranslationKey } from "@/locales/en";

/** 事件分類，給「需要注意 / 連線 / 工作階段 / 設定與操作」篩選用。/ Event categories behind the type filter. */
export type LogCategory = "problem" | "connection" | "session" | "change";
export type CategoryFilter = "all" | LogCategory;
export const CATEGORY_FILTERS: CategoryFilter[] = ["all", "problem", "connection", "session", "change"];

export type EventTone = "default" | "secondary" | "destructive" | "outline" | "success" | "warning";

export interface EventKind {
    key: TranslationKey;
    tone: EventTone;
    category: LogCategory;
}

// 標籤依 gateway 的 `event` 欄位決定（不是比對訊息字串），所以可以翻譯。不在表裡的種類照原字顯示，只出現在「全部」。
// Badges key off the gateway's `event` field (not message text), so their labels are translatable. Unknown kinds
// show verbatim and only under "all".
export const EVENT_KINDS: Record<string, EventKind> = {
    listening: { key: "logs.event.listening", tone: "outline", category: "connection" },
    accepted: { key: "logs.event.accepted", tone: "default", category: "connection" },
    forward: { key: "logs.event.forward", tone: "default", category: "connection" },
    forward_released: { key: "logs.event.forward_released", tone: "secondary", category: "connection" },
    standby_forward: { key: "logs.event.standby_forward", tone: "outline", category: "connection" },
    handover: { key: "logs.event.handover", tone: "default", category: "connection" },
    service_renamed: { key: "logs.event.service_renamed", tone: "outline", category: "change" },
    service_switched: { key: "logs.event.service_switched", tone: "outline", category: "change" },
    carrier_updated: { key: "logs.event.carrier_updated", tone: "outline", category: "change" },
    carrier_update_failed: { key: "logs.event.carrier_update_failed", tone: "warning", category: "problem" },
    service_extra_removed: { key: "logs.event.service_extra_removed", tone: "outline", category: "change" },
    service_extra_unfinished: { key: "logs.event.service_extra_unfinished", tone: "warning", category: "problem" },
    // Telepy 在裝置上代跑重新加入（`telepy rejoin --now`）。/ Telepy running a rejoin on the device (`telepy rejoin --now`).
    rejoin_started: { key: "logs.event.rejoin_started", tone: "outline", category: "change" },
    rejoin_finished: { key: "logs.event.rejoin_finished", tone: "success", category: "change" },
    rejoin_failed: { key: "logs.event.rejoin_failed", tone: "warning", category: "problem" },
    disconnect: { key: "logs.event.disconnect", tone: "secondary", category: "connection" },
    preauth_close: { key: "logs.event.preauth_close", tone: "outline", category: "connection" },
    recovered: { key: "logs.event.recovered", tone: "success", category: "connection" },
    ip_changed: { key: "logs.event.ip_changed", tone: "warning", category: "connection" },
    // 裝置說通道的服務在它那邊被移除了；沒被採信的（還連著、不是現在的安裝）另外記。/ The device said its tunnel service was
    // removed there; one that was not taken (still connected, not the current install) is logged apart.
    left: { key: "logs.event.left", tone: "warning", category: "change" },
    leave_refused: { key: "logs.event.leave_refused", tone: "outline", category: "change" },
    // 同一家業者換發的新位址：只是紀錄，不是警示。/ A new address from the same network: a record, not a warning.
    ip_rotated: { key: "logs.event.ip_rotated", tone: "outline", category: "connection" },
    join: { key: "logs.event.join", tone: "outline", category: "connection" },
    refused_forward: { key: "logs.event.refused_forward", tone: "destructive", category: "problem" },
    refused_direct: { key: "logs.event.refused_direct", tone: "destructive", category: "problem" },
    refused_proxy: { key: "logs.event.refused_proxy", tone: "destructive", category: "problem" },
    proxy_unlisted: { key: "logs.event.proxy_unlisted", tone: "warning", category: "problem" },
    failed_publickey: { key: "logs.event.failed_publickey", tone: "destructive", category: "problem" },
    invalid_user: { key: "logs.event.invalid_user", tone: "destructive", category: "problem" },
    expired_key: { key: "logs.event.expired_key", tone: "destructive", category: "problem" },
    host_key_mismatch: { key: "logs.event.host_key_mismatch", tone: "destructive", category: "problem" },
    claim_refused: { key: "logs.event.claim_refused", tone: "destructive", category: "problem" },
    claim_attempt: { key: "logs.event.claim_attempt", tone: "destructive", category: "problem" },
    device_warning: { key: "logs.event.device_warning", tone: "warning", category: "problem" },
    degraded: { key: "logs.event.degraded", tone: "warning", category: "problem" },
    step_up_required: { key: "logs.event.step_up_required", tone: "warning", category: "problem" },
    terminal_open: { key: "logs.event.terminal_open", tone: "default", category: "session" },
    lan_terminal: { key: "logs.event.lan_terminal", tone: "default", category: "session" },
    terminal_close: { key: "logs.event.terminal_close", tone: "secondary", category: "session" },
    files_open: { key: "logs.event.files_open", tone: "default", category: "session" },
    files_close: { key: "logs.event.files_close", tone: "secondary", category: "session" },
    lan_files: { key: "logs.event.lan_files", tone: "default", category: "session" },
    lan_files_close: { key: "logs.event.lan_files_close", tone: "secondary", category: "session" },
    files_delete: { key: "logs.event.files_delete", tone: "warning", category: "change" },
    files_edit: { key: "logs.event.files_edit", tone: "outline", category: "change" },
    files_upload_cleaned: { key: "logs.event.files_upload_cleaned", tone: "outline", category: "change" },
    browser_open: { key: "logs.event.browser_open", tone: "default", category: "session" },
    browser_close: { key: "logs.event.browser_close", tone: "secondary", category: "session" },
    desktop_open: { key: "logs.event.desktop_open", tone: "default", category: "session" },
    desktop_close: { key: "logs.event.desktop_close", tone: "secondary", category: "session" },
    proxy_open: { key: "logs.event.proxy_open", tone: "default", category: "session" },
    proxy_close: { key: "logs.event.proxy_close", tone: "secondary", category: "session" },
    rustdesk_open: { key: "logs.event.rustdesk_open", tone: "default", category: "session" },
    rustdesk_close: { key: "logs.event.rustdesk_close", tone: "secondary", category: "session" },
    rustdesk_file_delete: { key: "logs.event.rustdesk_file_delete", tone: "warning", category: "change" },
    rustdesk_file_rename: { key: "logs.event.rustdesk_file_rename", tone: "outline", category: "change" },
    session_ended: { key: "logs.event.session_ended", tone: "warning", category: "session" },
    terminal_watch: { key: "logs.event.terminal_watch", tone: "warning", category: "session" },
    terminal_watch_end: { key: "logs.event.terminal_watch_end", tone: "secondary", category: "session" },
    terminal_control_granted: { key: "logs.event.terminal_control_granted", tone: "warning", category: "session" },
    terminal_control_revoked: { key: "logs.event.terminal_control_revoked", tone: "secondary", category: "session" },
    recording_setting: { key: "logs.event.recording_setting", tone: "outline", category: "change" },
    terminal_detach_setting: { key: "logs.event.terminal_detach_setting", tone: "outline", category: "change" },
    recording_deleted: { key: "logs.event.recording_deleted", tone: "outline", category: "change" },
    step_up_setting: { key: "logs.event.step_up_setting", tone: "outline", category: "change" },
    access_request: { key: "logs.event.access_request", tone: "outline", category: "change" },
    share: { key: "logs.event.share", tone: "outline", category: "change" },
    group_share: { key: "logs.event.group_share", tone: "outline", category: "change" },
    command_blocked: { key: "logs.event.command_blocked", tone: "destructive", category: "problem" },
    command_held: { key: "logs.event.command_held", tone: "warning", category: "session" },
    command_approved: { key: "logs.event.command_approved", tone: "success", category: "session" },
    command_denied: { key: "logs.event.command_denied", tone: "destructive", category: "session" },
    command_expired: { key: "logs.event.command_expired", tone: "secondary", category: "session" },
    command_cancelled: { key: "logs.event.command_cancelled", tone: "secondary", category: "session" },
    command_rule: { key: "logs.event.command_rule", tone: "outline", category: "change" },
    webhook: { key: "logs.event.webhook", tone: "outline", category: "change" },
    webhook_optout: { key: "logs.event.webhook_optout", tone: "outline", category: "change" },
    user_group: { key: "logs.event.user_group", tone: "outline", category: "change" },
    share_group: { key: "logs.event.share_group", tone: "outline", category: "change" },
    feature_grant: { key: "logs.event.feature_grant", tone: "outline", category: "change" },
    notify_default: { key: "logs.event.notify_default", tone: "outline", category: "change" },
    site_settings: { key: "logs.event.site_settings", tone: "outline", category: "change" },
    // 全站的指令；自己的、一條通道的不記在這裡。/ A command for the whole site; one's own and a tunnel's are not told here.
    snippet: { key: "logs.event.snippet", tone: "outline", category: "change" },
    health_ack: { key: "logs.event.health_ack", tone: "outline", category: "change" },
    password_changed: { key: "logs.event.password_changed", tone: "outline", category: "change" },
    password_link: { key: "logs.event.password_link", tone: "outline", category: "change" },
    // 管理員設了臨時密碼：兩步驟一起被移除，值得多看一眼。/ An admin set a temporary password: two-step went with it.
    password_temporary: { key: "logs.event.password_temporary", tone: "warning", category: "change" },
    mfa_changed: { key: "logs.event.mfa_changed", tone: "outline", category: "change" },
    // 別人的兩步驟驗證被拿掉、多了或少了一個管理員、帳號被停用：值得多看一眼。
    // Somebody's two-step verification taken off, an administrator more or less, an account disabled: worth a second look.
    mfa_reset: { key: "logs.event.mfa_reset", tone: "warning", category: "change" },
    admin_role: { key: "logs.event.admin_role", tone: "warning", category: "change" },
    user_disabled: { key: "logs.event.user_disabled", tone: "warning", category: "change" },
    user_enabled: { key: "logs.event.user_enabled", tone: "outline", category: "change" },
    user_signed_out: { key: "logs.event.user_signed_out", tone: "outline", category: "change" },
    // 換掉的登入 token 又被拿來用：可能有人拿到了副本。/ A replaced sign-in token was used again: somebody may hold a copy.
    sign_in_reused: { key: "logs.event.sign_in_reused", tone: "warning", category: "problem" },
    // 管理員（或 telepy-server create-user）建了帳號；Google 邀請在第一次登入時連上。/ An account was created; a Google invite was linked.
    user_created: { key: "logs.event.user_created", tone: "outline", category: "change" },
    // 有人自己註冊（要核准時）、管理員核准或拒絕。/ A sign-up (when approval is on), approved or declined.
    registration: { key: "logs.event.registration", tone: "outline", category: "change" },
    google_link: { key: "logs.event.google_link", tone: "outline", category: "change" },
    sso_provider: { key: "logs.event.sso_provider", tone: "outline", category: "change" },
    sso_link: { key: "logs.event.sso_link", tone: "outline", category: "change" },
    sso_role: { key: "logs.event.sso_role", tone: "outline", category: "change" },
    scim_token: { key: "logs.event.scim_token", tone: "outline", category: "change" },
    scim_user: { key: "logs.event.scim_user", tone: "outline", category: "change" },
    scim_group: { key: "logs.event.scim_group", tone: "outline", category: "change" },
    audit_reseal: { key: "logs.event.audit_reseal", tone: "warning", category: "change" },
    carriers_updated: { key: "logs.event.carriers_updated", tone: "outline", category: "change" },
    carriers_update_failed: { key: "logs.event.carriers_update_failed", tone: "warning", category: "problem" },
    datasets_updated: { key: "logs.event.datasets_updated", tone: "outline", category: "change" },
    datasets_update_failed: { key: "logs.event.datasets_update_failed", tone: "warning", category: "problem" },
    api_token: { key: "logs.event.api_token", tone: "outline", category: "change" },
    machine_token: { key: "logs.event.machine_token", tone: "outline", category: "change" },
    // 進得了帳號的 app 與 `telepy login`：連上、結束。/ Apps and `telepy login`, each a way into an account: connected, ended.
    connected_app: { key: "logs.event.connected_app", tone: "outline", category: "change" },
    cli_sign_in: { key: "logs.event.cli_sign_in", tone: "outline", category: "change" },
    user_key: { key: "logs.event.user_key", tone: "outline", category: "change" },
    user_key_import: { key: "logs.event.user_key_import", tone: "outline", category: "change" },
    token_call: { key: "logs.event.token_call", tone: "outline", category: "change" },
    host_key_pinned: { key: "logs.event.host_key_pinned", tone: "outline", category: "change" },
    host_key_sent: { key: "logs.event.host_key_sent", tone: "outline", category: "change" },
    service_key_migrated: { key: "logs.event.service_key_migrated", tone: "success", category: "change" },
    device_key_owner_disabled: { key: "logs.event.device_key_owner_disabled", tone: "warning", category: "change" },
    device_keys: { key: "logs.event.device_keys", tone: "outline", category: "change" },
    // 通道自己、它的登入帳號、它後面的區網主機；整條刪掉值得多看一眼。/ The tunnel itself, its login accounts, the LAN hosts behind it; all of it deleted is worth a second look.
    tunnel_created: { key: "logs.event.tunnel_created", tone: "outline", category: "change" },
    tunnel_changed: { key: "logs.event.tunnel_changed", tone: "outline", category: "change" },
    tunnel_deleted: { key: "logs.event.tunnel_deleted", tone: "warning", category: "change" },
    login_account: { key: "logs.event.login_account", tone: "outline", category: "change" },
    lan_host: { key: "logs.event.lan_host", tone: "outline", category: "change" },
    host_key_accepted: { key: "logs.event.host_key_accepted", tone: "warning", category: "change" },
    host_key_forgotten: { key: "logs.event.host_key_forgotten", tone: "secondary", category: "change" },
    device_key_changed: { key: "logs.event.device_key_changed", tone: "warning", category: "change" },
    reverse_port_changed: { key: "logs.event.reverse_port_changed", tone: "outline", category: "change" },
    lan_scan: { key: "logs.event.lan_scan", tone: "outline", category: "change" },
    lan_schedule: { key: "logs.event.lan_schedule", tone: "outline", category: "change" },
    lan_new_hosts: { key: "logs.event.lan_new_hosts", tone: "warning", category: "change" },
    lan_wake: { key: "logs.event.lan_wake", tone: "outline", category: "change" },
    lan_os: { key: "logs.event.lan_os", tone: "outline", category: "change" },
};

/** 頁面需要的欄位（`useLogsPage` 的 LogEntry 是它的超集）。/ The fields these helpers read (LogEntry is a superset). */
export interface LogLike {
    event: string;
    message: string;
    at: string;
    /** 依 locale 格式化的時間與日期（給搜尋比對）。/ Locale-formatted time and date (searched too). */
    time: string;
    date: string;
}

export interface LogFilter {
    query: string;
    category: CategoryFilter;
    /** 事件標籤的顯示文字，讓搜尋也能比對翻譯後的標籤。/ Badge text, so the search also matches translated labels. */
    label?: (event: string) => string;
}

export function categoryOf(event: string): LogCategory | null {
    return EVENT_KINDS[event]?.category ?? null;
}

function matchesQuery<T extends LogLike>(log: T, q: string, label?: (event: string) => string): boolean {
    if (!q) return true;
    return (
        log.message.toLowerCase().includes(q) ||
        log.event.includes(q) ||
        (label ? label(log.event).toLowerCase().includes(q) : false) ||
        log.time.toLowerCase().includes(q) ||
        log.date.toLowerCase().includes(q) ||
        log.at.toLowerCase().includes(q)
    );
}

export function filterLogs<T extends LogLike>(logs: T[], f: LogFilter): T[] {
    const q = f.query.trim().toLowerCase();
    return logs.filter((log) => (f.category === "all" || categoryOf(log.event) === f.category) && matchesQuery(log, q, f.label));
}

/** 套用搜尋後每個分類各有幾筆（分類鈕上的數字）。/ Per-category counts after the search (the numbers on the filter). */
export function countByCategory<T extends LogLike>(logs: T[], query: string, label?: (event: string) => string): Record<CategoryFilter, number> {
    const q = query.trim().toLowerCase();
    const counts: Record<CategoryFilter, number> = { all: 0, problem: 0, connection: 0, session: 0, change: 0 };
    for (const log of logs) {
        if (!matchesQuery(log, q, label)) continue;
        counts.all += 1;
        const c = categoryOf(log.event);
        if (c) counts[c] += 1;
    }
    return counts;
}
