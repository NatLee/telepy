//! 通知：webhook（`api::webhooks`）、通知偏好（`api::notify_prefs`）、推播（`api::push`）。
//! Notifications: webhooks (`api::webhooks`), notification preferences (`api::notify_prefs`), push (`api::push`).

use super::*;

/// 一個 webhook。/ A webhook.
#[derive(ToSchema)]
pub struct Webhook {
    pub id: i64,
    /// user（個人的）/ site（管理員共管）。/ user (personal) or site (shared by the admins).
    pub scope: String,
    pub name: String,
    pub url: String,
    pub host: String,
    /// auto / json / slack / discord / google_chat / teams / telegram / ntfy
    pub format: String,
    /// `auto` 依網址判斷出來的格式。/ The format `auto` resolves to for this URL.
    pub format_resolved: Option<String>,
    /// 訊息語言：en / zh-TW / ja。/ Message language.
    pub language: String,
    /// 訂的事件（`GET /api/webhooks` 的 catalog）。/ Subscribed events (see the catalog).
    pub events: Vec<String>,
    /// true = 所有（看得到的）隧道，包含之後的。/ All (visible) tunnels, later ones included.
    pub all_tunnels: bool,
    /// all_tunnels = false 時限定的隧道 `{id, name}`。/ The tunnels it is limited to.
    #[schema(value_type = Vec<Object>)]
    pub tunnels: Vec<serde_json::Value>,
    /// 離線 / 降級要持續幾秒才送。/ Seconds a status condition must last before it is sent.
    pub delay: i64,
    pub enabled: bool,
    /// `failing` = 連續失敗太多次被暫停。/ `failing` = paused after too many failures in a row.
    pub paused_reason: Option<String>,
    /// 連續失敗次數。/ Consecutive failed deliveries.
    pub failures: i64,
    /// 最近一次送出 `{status, at, http_status, error}`。/ The latest delivery.
    #[schema(value_type = Option<Object>)]
    pub last: Option<serde_json::Value>,
    /// 自訂 header `{name, value}`。/ Custom headers.
    #[schema(value_type = Vec<Object>)]
    pub headers: Vec<serde_json::Value>,
    /// 自訂 header 解不開（換了 SECRET_KEY），要重新輸入。/ The custom headers can't be opened (SECRET_KEY changed).
    pub headers_unreadable: bool,
    /// 建立的人（全站 webhook 給管理員看）。/ Who created it.
    pub created_by: Option<String>,
    /// 全站的：`enforced`（沒人能退出）/ `default`（隧道的 owner / ADMIN 可以退出）；個人的 null。
    /// Site webhooks: `enforced` (nobody opts out) or `default` (tunnel owners / ADMINs may); null for personal ones.
    pub mode: Option<String>,
    /// 全站的退出 `{tunnel_id, tunnel_name, by, at, active}`（active = 退的人現在還管那條隧道）。
    /// A site webhook's opt-outs (active = whoever opted out still manages the tunnel).
    #[schema(value_type = Vec<Object>)]
    pub optouts: Vec<serde_json::Value>,
    pub created_at: String,
    pub updated_at: String,
}

/// 我要退出的隧道（整組取代我對這個 webhook 的退出）。/ The tunnels I opt out (replaces my opt-outs of this webhook).
#[derive(ToSchema)]
pub struct WebhookOptOutInput {
    pub tunnel_ids: Vec<i64>,
}

/// 新增或修改 webhook（PATCH 只帶要改的欄位）。/ Create or change a webhook (send only what changes on PATCH).
#[derive(ToSchema)]
pub struct WebhookInput {
    /// user（預設）/ site（管理員）；只在新增時有用。/ user (default) or site (admins); create only.
    pub scope: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    pub format: Option<String>,
    pub language: Option<String>,
    pub events: Option<Vec<String>>,
    pub all_tunnels: Option<bool>,
    pub tunnel_ids: Option<Vec<i64>>,
    pub delay: Option<i64>,
    pub enabled: Option<bool>,
    /// 全站的：enforced / default（預設）。/ Site webhooks: enforced or default (the default).
    pub mode: Option<String>,
    /// 自訂 header `[{name, value}]`（≤ 10；整組取代，沒帶 = 不變）。/ Custom headers (replaces the set; omitted = unchanged).
    #[schema(value_type = Option<Vec<Object>>)]
    pub headers: Option<Vec<serde_json::Value>>,
}

#[derive(ToSchema)]
pub struct WebhookCreated {
    pub webhook: Webhook,
    /// 簽章密鑰（之後也能在 `/secret` 取得）。/ The signing secret (also available from `/secret`).
    pub secret: String,
}

/// 目錄裡的一個事件。/ One catalogue event.
#[derive(ToSchema)]
pub struct WebhookCatalogEvent {
    pub event: String,
    /// status / device / sharing / commands / sessions / account / admin
    pub group: String,
    /// 個人 webhook 上誰收得到（全站目錄是 `site`）。/ Who receives it on a personal webhook (`site` in the site catalogue).
    pub audience: String,
    /// 狀態事件（套用延遲）。/ A status event (the delay applies).
    pub status: bool,
    /// 跟某條隧道有關（套用隧道篩選）。/ About a tunnel (the tunnel filter applies).
    pub tunnel: bool,
    /// info / ok / warning
    pub severity: String,
}

/// 全站 webhook 的摘要：沒有網址、header、密鑰、送出紀錄或建立者。
/// A redacted site-wide webhook: no URL, headers, secret, deliveries or creator.
#[derive(ToSchema)]
pub struct SiteWebhookSummary {
    pub id: i64,
    /// 沒取名（= 網址的主機）時非管理員拿到 null。/ null for non-admins when it was left unnamed (= the URL's host).
    pub name: Option<String>,
    /// 實際的送出格式（`auto` 已依網址判斷）。/ The effective format (`auto` resolved from the URL).
    pub service: Option<String>,
    pub events: Vec<String>,
    pub all_tunnels: bool,
    /// 選的隧道裡呼叫者看得到的 `{id, name}`，依名稱排序。/ Picked tunnels the caller can see, by name.
    #[schema(value_type = Vec<Object>)]
    pub tunnels: Vec<serde_json::Value>,
    /// 選的隧道裡呼叫者看不到的數量。/ How many picked tunnels the caller cannot see.
    pub hidden_tunnels: i64,
    pub enabled: bool,
    pub paused: bool,
    /// enforced / default
    pub mode: String,
    /// 我退出的隧道 id。/ Tunnel ids I opted out.
    pub my_optout: Vec<i64>,
    /// 它涵蓋的、我管的隧道 `{id, name, opted_out, by: [username], mine}`（opted_out = 有現在的管理者退出了）。
    /// Tunnels I manage that it covers (opted_out = a current manager opted it out; by = who).
    #[schema(value_type = Vec<Object>)]
    pub managed: Vec<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct WebhookList {
    pub mine: Vec<Webhook>,
    /// 全站 webhook（只有管理員）。/ Site-wide webhooks (admins only).
    pub site: Option<Vec<Webhook>>,
    /// 全站 webhook 的摘要，給每個登入者（非管理員只有開著的）。/ Redacted site-wide webhooks for everyone (non-admins: enabled only).
    pub site_summary: Vec<SiteWebhookSummary>,
    /// `{personal: [...], site: [...] | null}`
    #[schema(value_type = Object)]
    pub catalog: serde_json::Value,
    /// `{personal_enabled, private_targets, max, used, pause_after, per_minute}`
    #[schema(value_type = Object)]
    pub policy: serde_json::Value,
    pub can_manage_site: bool,
    /// 全站 webhook 能限定的隧道 `{id, name}`（只給管理員）。/ Every tunnel, for site-wide webhooks (admins only).
    #[schema(value_type = Option<Vec<Object>>)]
    pub site_tunnels: Option<Vec<serde_json::Value>>,
    /// 訊息裡連結用的網址（PUBLIC_URL）。/ The base URL used for links in messages.
    pub public_url: Option<String>,
}

#[derive(ToSchema)]
pub struct WebhookDelivery {
    pub id: i64,
    pub event: String,
    /// `webhook-id` header。/ The `webhook-id` header.
    pub message_id: String,
    pub at: String,
    /// ok / failed / skipped
    pub status: String,
    pub http_status: Option<i64>,
    pub error: String,
    pub attempts: i64,
    pub duration_ms: i64,
    pub test: bool,
    /// 送出的內容（最多 16 KB）。/ What was sent (up to 16 KB).
    pub body: String,
    /// 這是重送的話，原本那一筆。/ For a re-send, the original delivery.
    pub redelivered_from: Option<i64>,
    /// 能不能重送（測試送出不行）。/ Whether it can be sent again (test sends can't).
    pub can_redeliver: bool,
}

#[derive(ToSchema)]
pub struct WebhookTestResult {
    pub ok: bool,
    pub http_status: Option<i64>,
    pub error: Option<String>,
    pub duration_ms: i64,
}

#[derive(ToSchema)]
pub struct WebhookSecret {
    /// `whsec_…`（Standard Webhooks）。/ `whsec_…` (Standard Webhooks).
    pub secret: String,
}

/// Per-channel values: `toast` (in-app) and / or `desktop` (desktop notification), only the channels the event has
#[derive(ToSchema)]
pub struct NotifyChannels {
    pub toast: Option<bool>,
    pub desktop: Option<bool>,
}

/// One event of the site defaults (`site` value null = built-in on)
#[derive(ToSchema)]
pub struct NotifyDefaultEvent {
    #[schema(example = "tunnel.host_key_changed")]
    pub event: String,
    #[schema(example = "device")]
    pub group: String,
    #[schema(example = "tunnel")]
    pub audience: String,
    /// About a tunnel (tunnel mutes apply)
    pub tunnel: bool,
    /// A status event (online / offline / degraded / recovered)
    pub status: bool,
    #[schema(example = json!(["toast", "desktop"]))]
    pub channels: Vec<String>,
    /// Enforced by an admin: always shown, nobody can turn it off or mute it
    pub locked: bool,
    pub site: NotifyChannels,
}

/// One event of my preferences
#[derive(ToSchema)]
pub struct NotifyPrefEvent {
    pub event: String,
    pub group: String,
    pub audience: String,
    pub tunnel: bool,
    pub status: bool,
    pub channels: Vec<String>,
    pub locked: bool,
    pub site: NotifyChannels,
    /// My override per channel (null = follow the site default)
    pub mine: NotifyChannels,
    /// The result before any tunnel mute
    pub effective: NotifyChannels,
    /// Which layer decided, per channel: locked | mine | site | builtin
    #[schema(value_type = Object)]
    pub source: serde_json::Value,
}

#[derive(ToSchema)]
pub struct NotifyMute {
    pub tunnel_id: i64,
    /// all | status | null (unmuted)
    pub scope: Option<String>,
}

#[derive(ToSchema)]
pub struct NotifyMuteRow {
    pub tunnel_id: i64,
    pub tunnel_name: String,
    /// all | status
    pub scope: String,
}

#[derive(ToSchema)]
pub struct NotifyPreferences {
    pub events: Vec<NotifyPrefEvent>,
    pub mutes: Vec<NotifyMuteRow>,
}

#[derive(ToSchema)]
pub struct NotifyDefaults {
    pub events: Vec<NotifyDefaultEvent>,
}

/// One change: `value` = on | off | inherit (also true / false / null)
#[derive(ToSchema)]
pub struct NotifyChange {
    pub event: String,
    #[schema(example = "toast")]
    pub channel: String,
    #[schema(value_type = String, example = "off")]
    pub value: serde_json::Value,
}

/// PUT body: only the listed event × channel pairs change
#[derive(ToSchema)]
pub struct NotifyPrefsBody {
    pub prefs: Vec<NotifyChange>,
}

#[derive(ToSchema)]
pub struct NotifyLock {
    pub event: String,
    pub locked: bool,
}

/// PUT body (admins): site values (inherit = built-in on) and locks; both optional
#[derive(ToSchema)]
pub struct NotifyDefaultsBody {
    pub defaults: Option<Vec<NotifyChange>>,
    pub locks: Option<Vec<NotifyLock>>,
}

#[derive(ToSchema)]
pub struct NotifyMuteBody {
    /// all (default) | status
    pub scope: Option<String>,
}

/// 推播通知：`GET /api/push` 等。/ Push notifications.
#[derive(ToSchema)]
pub struct PushView {
    /// 網站設定 `notify_push`。/ The `notify_push` site setting.
    pub enabled: bool,
    /// 開著而且有 VAPID 金鑰。/ On and a VAPID key is available.
    pub available: bool,
    /// VAPID 公鑰（base64url、未壓縮），給瀏覽器的 `applicationServerKey`。/ The VAPID public key for `applicationServerKey`.
    #[schema(example = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8")]
    pub public_key: Option<String>,
    pub key_error: Option<String>,
    /// 每台裝置每分鐘最多幾則。/ Pushes per device per minute.
    pub per_minute: i64,
    pub subscriptions: Vec<PushSubscriptionJson>,
    /// Online / offline pushes: `{delay (your choice), effective (after the site's limit), max_delay, per_hour, choices}`
    #[schema(value_type = Object)]
    pub status: serde_json::Value,
}

#[derive(ToSchema)]
pub struct PushSubscriptionJson {
    pub id: i64,
    pub user_agent: String,
    #[schema(example = "zh-TW")]
    pub lang: String,
    /// 這台裝置的通知寫出指令內容。/ This device's notifications show commands.
    pub details: bool,
    /// google | apple | mozilla | microsoft
    pub service: Option<String>,
    /// 這次請求的登入開的。/ Made by this request's sign-in.
    pub current: bool,
    pub created_at: String,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
}
