/** 
 * 通知相關型別 / Notification types
 * Defines the shapes for WebSocket notification messages and actions.
 */

export const NOTIFICATION_ACTIONS = {
    // 可能漏了通知：連線斷過又接上（或頁面打開後才第一次連上）由 `lib/websocket.ts` 說，伺服器來不及送而丟掉時由伺服器說。靠通知
    // 保持最新的東西都要重讀一次；用 `useNotificationHandlers` 的檔案要處理它，或在 `lib/noticesMissed.test.ts` 說為什麼不用。
    // Notices may have been missed: `lib/websocket.ts` says so when the connection is back after a gap (or comes up for
    // the first time after the page opened), the server when it had to drop some. Whatever notices keep current is read
    // again; every file with `useNotificationHandlers` handles this one or tells `lib/noticesMissed.test.ts` why not.
    NOTICES_MISSED: "NOTICES-MISSED",
    UPDATE_TUNNEL_STATUS_DATA: "UPDATE-TUNNEL-STATUS-DATA",
    UPDATE_TUNNEL_STATUS: "UPDATE-TUNNEL-STATUS",
    UPDATE_TUNNEL_LATENCY: "UPDATE-TUNNEL-LATENCY",
    // 誰在用某條隧道變了：{tunnel_id, count}（送給看得到它的人）。/ Presence count changed (tunnel audience).
    UPDATE_TUNNEL_PRESENCE: "UPDATE-TUNNEL-PRESENCE",
    // 裝置從另一家業者 / 另一個國家的 IP 連上來（或分不出來）：{tunnel_id, tunnel_name, ip, previous_ip, change: network|country|unknown, geo, previous_geo}（送給擁有者與 ADMIN；同業者換發的不送）。/ Device IP changed (owner + ADMIN).
    TUNNEL_IP_CHANGED: "TUNNEL-IP-CHANGED",
    // 裝置說通道的服務在它那邊被移除了：{tunnel_id, tunnel_name, left_at, from, notify}（送給擁有者與 ADMIN；`notify` false = 只刷新列表，這一小時已經提醒過）。/ The device said its tunnel service was removed there (owner + ADMIN; `notify` false = refresh only, already told within the hour).
    TUNNEL_LEFT: "TUNNEL-LEFT",
    // 隧道降級 / 恢復：{tunnel_id, port, health}（送給看得到它的人）。/ Degraded / recovered (tunnel audience).
    UPDATE_TUNNEL_HEALTH: "UPDATE-TUNNEL-HEALTH",
    TUNNEL_SHARED: "TUNNEL-SHARED",
    TUNNEL_UNSHARED: "TUNNEL-UNSHARED",
    // 有人退出了我的個人群組：{group_id, group, user}（送給群組主人）。/ Someone left my personal group (to its owner).
    PERSONAL_GROUP_LEFT: "PERSONAL-GROUP-LEFT",
    TUNNEL_PERMISSION_UPDATED: "TUNNEL-PERMISSION-UPDATED",
    TUNNEL_USERNAMES_UPDATED: "TUNNEL-USERNAMES-UPDATED",
    UPDATED_TUNNELS: "UPDATED-TUNNELS",
    // AI（MCP）工具開/關 SSH session：送給 session 的使用者與隧道擁有者。/ AI session lifecycle (user + tunnel owner).
    AI_SESSION_OPENED: "AI-SESSION-OPENED",
    AI_SESSION_CLOSED: "AI-SESSION-CLOSED",
    // 裝置代理的 session 開 / 關（送給開的人與通道擁有者）。/ A device-proxy session opened or closed (its user + the tunnel owner).
    PROXY_SESSION_OPENED: "PROXY-SESSION-OPENED",
    PROXY_SESSION_CLOSED: "PROXY-SESSION-CLOSED",
    // 裝置出示了和釘選不同的 SSH host key（送給隧道擁有者與被分享者）。/ A device presented a different host key (tunnel audience).
    HOST_KEY_CHANGED: "HOST-KEY-CHANGED",
    // 別的帳號把隧道指到了你的機器、被拒絕（送給擁有者與 ADMIN 被分享者）。/ Another account's tunnel reached your machine and was refused.
    DEVICE_CLAIM_ATTEMPT: "DEVICE-CLAIM-ATTEMPT",
    // 裝置金鑰清單同步完（送給隧道擁有者與被分享者）。/ A device's key list was synced (tunnel audience).
    DEVICE_KEYS_UPDATED: "DEVICE-KEYS-UPDATED",
    // 你自己在別處（另一個分頁、CLI、MCP）改了金鑰 / 金鑰群組 / 通道群組 / 裝置清單：{scope: keys | key-groups | tunnel-groups |
    // device-keys, tab}（`tab` = 發出請求的分頁，自己的略過；只送給你）。開著的金鑰頁、通道頁重讀（`hooks/useKeySourcesFollow.ts`）。
    // You changed keys, key groups, tunnel groups or a device's list somewhere else (another tab, the CLI, MCP): {scope,
    // tab} (`tab` = the tab that sent the request, which skips its own; to you only). Open keys / tunnels pages read again.
    KEY_SOURCES_CHANGED: "KEY-SOURCES-CHANGED",
    // 裝置的位址 / 基本狀況重新讀過了：{tunnel_id}（送給看得到隧道的人，開著的詳細資訊視窗重抓）。
    // A device's addresses / facts were read again (tunnel audience; open details dialogs refetch).
    DEVICE_FACTS_UPDATED: "DEVICE-FACTS-UPDATED",
    // 裝置上的安裝（名稱、盤點、改名進度）：{tunnel_id, step?, state?, done?}（送給擁有者與 ADMIN 被分享者）。
    // A device's install names / survey / rename progress: owner + ADMIN sharees.
    DEVICE_INSTALL_UPDATED: "DEVICE-INSTALL-UPDATED",
    // 刪除隧道的進度：{tunnel_id, step, state, …}（只送給按刪除的人；請求還在跑）。/ Tunnel delete progress (to the person deleting).
    TUNNEL_DELETE_PROGRESS: "TUNNEL-DELETE-PROGRESS",
    // 一個長請求在伺服器上做完了：{request, what, tunnel_id, status, body}（只送給發出請求、而且帶了 X-Telepy-Request 的人；
    // 請求被前面的代理切斷時頁面等這個，見 `lib/longRequest.ts`）。/ A long request finished on the server (to whoever sent it
    // with an X-Telepy-Request id; pages wait for it when a proxy cut their request).
    REQUEST_FINISHED: "REQUEST-FINISHED",
    // 一個長請求正在做什麼：{request, told: {step, …}}（送給同一個人，請求被切斷了也繼續送；`lib/waits.ts`）。
    // What a long request is doing now: {request, told: {step, …}} (to the same person, also once the request was cut; `lib/waits.ts`).
    REQUEST_PROGRESS: "REQUEST-PROGRESS",
    // 遠端瀏覽器開起來的進度：{tunnel_id, progress_id, step, state, …}（只送給按開始的人）。/ Remote browser start progress.
    REMOTE_BROWSER_PROGRESS: "REMOTE-BROWSER-PROGRESS",
    // 裝置需要注意（磁碟 / 記憶體 / 負載 / 重開機）：{tunnel_id, tunnel_name, warnings}（送給擁有者與 ADMIN）。
    // A device needs attention (disk / memory / load / reboot): owner + ADMIN sharees.
    DEVICE_WARNING: "DEVICE-WARNING",
    // 區網掃描（#20）：進度 / 完成只送給發起的人，主機表更新送給看得到隧道的人。
    // LAN scan progress / done go to the scanner; host-list updates go to the tunnel's audience.
    LAN_SCAN_PROGRESS: "LAN-SCAN-PROGRESS",
    LAN_SCAN_DONE: "LAN-SCAN-DONE",
    UPDATED_LAN_HOSTS: "UPDATED-LAN-HOSTS",
    LAN_NEW_HOSTS: "LAN-NEW-HOSTS",
    LAN_HOST_WATCH: "LAN-HOST-WATCH",
    // 一行指令加入裝置的進度（送給發指令的人）。/ One-command join progress (to the ticket owner).
    JOIN_UPDATED: "JOIN-UPDATED",
    // 有人從即時 session 頁結束了你的 session：{tunnel_id, kind, by}。/ Someone ended your session: {tunnel_id, kind, by}.
    SESSION_ENDED: "SESSION-ENDED",
    // 有人開始 / 停止看你的網頁終端機：{tunnel_id, tunnel_name, shell_id, by, watching}。/ Someone started / stopped watching your terminal.
    TERMINAL_WATCHED: "TERMINAL-WATCHED",
    // 從 90 天內沒見過的國家 / 瀏覽器登入你的帳號：{ip, geo, device, user_agent, method, second_factor, at}。
    // A sign-in from a country or browser not seen in 90 days.
    SIGN_IN_NEW_DEVICE: "SIGN-IN-NEW-DEVICE",
    // 用你的帳號、但不是在網頁上改的分享（CLI 登入、API token、連接的 app）：{details, texts: {en, zh-TW, ja}, tunnel_id: 只有一條時}。
    // Sharing changed with your account but not on the web (a CLI sign-in, an API token, a connected app): {details, texts, tunnel_id when it is one}.
    SHARE_BY_CREDENTIAL: "SHARE-BY-CREDENTIAL",
    // 筆電經 gateway 連敏感隧道被擋：{tunnel_id, tunnel_name}（送給那個人）。/ Laptop SSH to a step-up tunnel was refused.
    STEP_UP_REQUIRED: "STEP-UP-REQUIRED",
    // 存取申請：新申請送給 owner / ADMIN；決定送給申請人；其他變動讓 owner / ADMIN 端刷新。
    // Access requests: new ones go to the owner / ADMINs, decisions to the requester, other changes refresh deciders.
    ACCESS_REQUEST_CREATED: "ACCESS-REQUEST-CREATED",
    ACCESS_REQUEST_DECIDED: "ACCESS-REQUEST-DECIDED",
    ACCESS_REQUEST_UPDATED: "ACCESS-REQUEST-UPDATED",
    // 指令規則：有指令等核准 {request, approver_ids}（送給 owner / ADMIN 與申請人）；有結果了 {request}（同一群人）。
    // Command rules: a command waits for approval {request, approver_ids} (owner / ADMINs + the requester); decided {request}.
    COMMAND_APPROVAL_REQUESTED: "COMMAND-APPROVAL-REQUESTED",
    COMMAND_APPROVAL_DECIDED: "COMMAND-APPROVAL-DECIDED",
    // webhook 連續失敗被暫停：{webhook_id, name, scope}（個人的送給擁有者，全站的送給每個管理員）。
    // A webhook was paused after failing again and again (its owner; every admin for a site-wide one).
    WEBHOOK_PAUSED: "WEBHOOK-PAUSED",
    // 裝置載體換到新版（{tag, targets, by}）/ 自動更新失敗（{tag, error}）：送給每個管理員，按的人除外。
    // The device carriers were updated ({tag, targets, by}) / the automatic update failed ({tag, error}): every admin but the clicker.
    CARRIERS_UPDATED: "CARRIERS-UPDATED",
    CARRIERS_UPDATE_FAILED: "CARRIERS-UPDATE-FAILED",
    // 有人自己註冊、等核准：{username, method: password|google, details}（送給每位管理員）。/ A sign-up waits for approval (every admin).
    REGISTRATION_REQUESTED: "REGISTRATION-REQUESTED",
} as const;

export type NotificationAction = typeof NOTIFICATION_ACTIONS[keyof typeof NOTIFICATION_ACTIONS];

export interface NotificationPayload {
    action: NotificationAction | string;
    details?: string;
    tunnel_id?: number;
    port?: number;
    status?: string;
    data?: unknown;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    [key: string]: any;
}
