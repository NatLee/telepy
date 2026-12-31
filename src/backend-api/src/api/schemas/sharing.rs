//! 分享通道、可用的帳號（`api::usernames`）與存取申請（`api::access_requests`）。
//! Tunnel sharing, target accounts (`api::usernames`) and access requests (`api::access_requests`).

use super::*;

#[derive(ToSchema)]
pub struct Message {
    pub message: String,
}

#[derive(ToSchema)]
pub struct Requester {
    pub id: i64,
    /// null = 帳號已刪除。/ null = the account was deleted.
    pub username: Option<String>,
    /// 帳號還能用嗎（false = 停用或已刪除：核准也登不進來）。/ Whether the account works (false = disabled or deleted: approving won't let them in).
    pub is_active: bool,
    /// 帳號已經刪除。/ The account was deleted.
    pub deleted: bool,
}

#[derive(ToSchema)]
pub struct Username {
    pub id: i64,
    pub username: String,
    pub created_at: String,
    pub updated_at: String,
    pub reverse_server: i64,
    pub user: i64,
}

#[derive(ToSchema)]
pub struct UsernameWrite {
    pub reverse_server: i64,
    pub username: String,
}

#[derive(ToSchema)]
pub struct UsernamePatch {
    pub username: String,
}

/// 分享到什麼時候：RFC 3339 或 `YYYY-MM-DD`（那天 UTC 結束），null = 一直有效。到期後 30 秒內自動取消分享。
/// When a share ends: RFC 3339 or `YYYY-MM-DD` (end of that day, UTC), null = never. Ended within 30 s of expiry.
#[derive(ToSchema)]
pub struct ShareExpiryRequest {
    #[schema(example = "2026-12-31T18:00:00+08:00")]
    pub expires_at: Option<String>,
}

/// 存取申請：要哪些帳號、要不要更高權限、多久（15 分鐘到 7 天）、理由。
/// An access request: accounts, an optional higher permission, how long (15 minutes to 7 days), and why.
#[derive(ToSchema)]
pub struct AccessRequestCreate {
    pub account_ids: Vec<i64>,
    #[schema(example = "edit")]
    pub permission: Option<String>,
    #[schema(example = 28800)]
    pub duration_secs: i64,
    pub reason: Option<String>,
}

/// 核准時可以改時長（省略 = 照申請的）。/ Approve with a different duration (omit = as requested).
#[derive(ToSchema)]
pub struct AccessRequestDecision {
    pub duration_secs: Option<i64>,
}

#[derive(ToSchema)]
pub struct AccessRequestItem {
    pub id: i64,
    pub tunnel_id: i64,
    pub requester: Requester,
    pub accounts: Vec<UserRef>,
    pub permission: Option<String>,
    pub duration_secs: i64,
    pub reason: String,
    /// pending / approved / denied / cancelled
    pub status: String,
    pub created_at: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    /// 核准給的，對方真的全都有到什麼時候：自己的分享先到期，就是那時候；之後被拿回去了就是 null。已經過了的，是核准時說的時間。
    /// Until when they really have all that was approved: sooner than the approval's own end where their share ends first; null once some of it was taken back. One that is over keeps the time that was approved.
    pub ends_at: Option<String>,
}

#[derive(ToSchema)]
pub struct RequestableAccount {
    pub id: i64,
    pub username: String,
    pub allowed: bool,
    /// 暫時給的到什麼時候；和申請的 `ends_at` 是同一個。/ Until when a temporary one lasts; the same moment as the request's `ends_at`.
    pub until: Option<String>,
}

/// owner / ADMIN：等待中與最近的申請；其他 sharee：自己的申請 + 可以要的帳號。
/// Owner / ADMIN: pending and recent requests. Other sharees: their own + the accounts they could ask for.
#[derive(ToSchema)]
pub struct AccessRequestList {
    pub can_decide: bool,
    pub can_request: bool,
    pub permission: String,
    pub requests: Vec<AccessRequestItem>,
    pub accounts: Option<Vec<RequestableAccount>>,
    /// 暫時提高的權限到什麼時候；和申請的 `ends_at` 是同一個。/ Until when a raised permission lasts; the same moment as the request's `ends_at`.
    pub permission_until: Option<String>,
}

// ---------------------------------------------------------------- sharing

#[derive(ToSchema)]
pub struct ShareRequest {
    pub shared_with_user_id: i64,
    #[schema(example = "view")]
    pub permission_type: Option<String>,
    pub allowed_target_username_ids: Option<Vec<i64>>,
    /// 分享到什麼時候（RFC 3339 / `YYYY-MM-DD`）；不給 = 一直有效。/ When the share ends; omitted = never.
    pub expires_at: Option<String>,
}

#[derive(ToSchema)]
pub struct PermissionUpdateRequest {
    #[schema(example = "edit")]
    pub permission_type: String,
    /// 降到 ADMIN 以下時，跟著失效的通道 token 裡要留下的 id（從此由你負責）；其他的撤銷。留不住的話什麼都不做，回 409 `cannot_keep`。
    /// Below ADMIN: which of the tunnel tokens that end with it to keep (you answer for them from then on); the rest are revoked. When one can't be kept nothing is done: 409 `cannot_keep`.
    pub keep_machine_tokens: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct PermissionUpdated {
    pub message: String,
    pub permission_type: String,
    /// 這次撤銷的、他建的通道 token 數。/ Tunnel tokens they made that were revoked by this change.
    pub machine_tokens_revoked: i64,
}

/// 改一個人的分享；沒給的不動。/ Change someone's share; what is left out stays.
#[derive(ToSchema)]
pub struct ShareEdit {
    #[schema(example = "edit")]
    pub permission_type: Option<String>,
    pub allowed_target_username_ids: Option<Vec<i64>>,
    /// 到什麼時候（RFC 3339 / `YYYY-MM-DD`）；null = 一直有效。/ When it ends; null = never.
    pub expires_at: Option<String>,
    /// 降到 ADMIN 以下時，跟著失效的通道 token 裡要留下的 id；其他的撤銷。留不住的話什麼都不做，回 409 `cannot_keep`。
    /// Below ADMIN: which of the tunnel tokens that end with it to keep; the rest are revoked. When one can't be kept nothing is done: 409 `cannot_keep`.
    pub keep_machine_tokens: Option<Vec<i64>>,
}

/// 改完之後的樣子。/ What the share is now.
#[derive(ToSchema)]
pub struct ShareEdited {
    pub message: String,
    pub permission_type: String,
    /// 暫時提高的時候，之後回到的權限；null = 沒有暫時提高。/ While it is raised for a while, the level it returns to; null = not raised.
    pub base_permission: Option<String>,
    /// 提高到什麼時候（UTC）。/ Until when it is raised (UTC).
    pub permission_until: Option<String>,
    pub allowed_target_usernames: Vec<AllowedUsername>,
    /// 到什麼時候（UTC）；null = 一直有效。/ When it ends (UTC); null = never.
    pub expires_at: Option<String>,
    /// 這次撤銷的、他建的通道 token 數。/ Tunnel tokens they made that were revoked by this change.
    pub machine_tokens_revoked: i64,
}

/// 取消分享（或自己離開）之後。/ After unsharing (or leaving).
#[derive(ToSchema)]
pub struct Unshared {
    pub message: String,
    /// 自己的分享沒有了，群組還給的；null = 現在什麼都沒有了。/ What a group still gives without a share of their own; null = nothing any more.
    pub now_through: Option<NowThrough>,
    /// 他還在哪些分享給這條通道的群組裡。/ The groups this tunnel is shared with that they are still in.
    pub still_via_groups: Vec<String>,
    /// 這次撤銷的、他建的通道 token 數。/ Tunnel tokens they made that were revoked by this change.
    pub machine_tokens_revoked: i64,
    /// 跟著從這台裝置的清單拿掉的、他的金鑰數；再分享一次不會回來。/ How many of their keys went from the device's list with the access; sharing again doesn't bring them back.
    pub device_keys_removed: i64,
}

/// 群組給一個人什麼。/ What a group gives someone.
#[derive(ToSchema)]
pub struct NowThrough {
    #[schema(example = "ops")]
    pub group: String,
    pub group_id: i64,
    /// 某個人建的群組（不是管理員維護的）。/ A group someone made, not one the admins keep.
    pub personal: bool,
    /// 建那個群組的人；null = 管理員維護的。/ Who made it; null = the admins keep it.
    #[schema(example = json!(null))]
    pub owner: Option<String>,
    #[schema(example = "view")]
    pub permission_type: String,
    /// 「管理」：每一個帳號都能用（`accounts` 是空的）。/ ADMIN: every account, and `accounts` is empty.
    pub every_account: bool,
    #[schema(example = json!(["pi"]))]
    pub accounts: Vec<String>,
    /// 到什麼時候（UTC）；null = 一直有效。/ When it ends (UTC); null = never.
    pub expires_at: Option<String>,
    /// 比自己的分享給的多。/ It is more than their own share gave.
    pub more: bool,
    /// 從什麼時候開始（UTC）；null = 現在。/ From when (UTC); null = now.
    pub from: Option<String>,
}

/// 分享的 403。/ A share's 403.
pub const SHARE_REFUSED: &str = "Needs ADMIN / owner; a confirmation (step_up_required / step_up_refused); or feature_disabled: sharing (`tunnels.share`) is turned off for this person, who can make a share smaller and end it but give nobody more";
/// 自己的群組的 403。/ A personal group's 403.
pub const NOBODY_ADDED: &str = "Putting somebody in: no_tunnels (they own or administer no tunnel to share) or feature_disabled (sharing, `tunnels.share`, is turned off for them). Renaming the group and taking people out always work";

/// 409 `share_changed` 的說明：能先問的路由都用這一句。/ What 409 `share_changed` means, on every route that can be asked first.
pub const SHARE_CHANGED: &str = "share_changed: what it would change is no longer the list that `seen` stands for, or the tunnel's sharing is no longer the one that `state` stands for; nothing was done";

/// 做了的話會改到誰、從什麼變成什麼（`dry_run=true`）；409 `share_changed` 帶的是新的這一份。
/// Who a request would reach, and from what to what (`dry_run=true`); with 409 `share_changed` it is the new list.
#[derive(ToSchema)]
pub struct AccessChanges {
    /// 只是問問的時候才有。/ Only when it was only asked.
    pub dry_run: Option<bool>,
    /// 這一份的識別碼：真的做的時候放在網址的 `seen`。/ This list's mark: goes into `seen` on the address when doing it.
    #[schema(example = "9f2c41d07ab35e18")]
    pub seen: String,
    /// 現在每條相關的通道是哪一份狀況（通道編號 → 名單 `shared-users` 的 `state`），只有你管得了的。跟手上名單的一樣，那份名單就還是對的。
    /// Which state each tunnel in question is in now (tunnel id → the `state` of its list, `shared-users`), only those you manage. The same as on a list you have read: that list still holds.
    #[schema(example = json!({ "1": "5c2e90ab47d1f36e" }))]
    pub states: std::collections::HashMap<String, String>,
    pub changes: Vec<AccessChange>,
    /// 跟著失效的通道 token：建立的人管不了那條通道了。/ Tunnel tokens that end with it: whoever made them no longer manages the tunnel.
    pub tokens: Vec<EndingToken>,
    /// 做的話會收到的拒絕，一字不差；null = 不會被擋。/ The refusal doing it would get, word for word; null = none.
    #[schema(value_type = Option<Object>)]
    pub refused: Option<serde_json::Value>,
    /// 只有 409。/ Only with 409.
    pub error: Option<String>,
    #[schema(example = "share_changed")]
    pub code: Option<String>,
}

/// 一個人，或一筆群組分享（之後加入的人照這個拿到）：兩個之中有一個。
/// One person, or one group share (whoever joins later gets what it says): one of the two.
#[derive(ToSchema)]
pub struct AccessChange {
    pub tunnel: AccessChangeTunnel,
    pub person: Option<AccessChangePerson>,
    pub group: Option<AccessChangeGroup>,
    /// 請求說的就是他們；false = 跟著變的。/ The request is about them; false = reached along with it.
    pub named: bool,
    /// 往後有任何一刻變多。/ More at any moment from now on.
    pub more: bool,
    /// 現在有的；null = 什麼都沒有。/ What they hold now; null = nothing.
    pub before: Option<AccessHeld>,
    pub after: Option<AccessHeld>,
    /// 變多（或不同）是之後才有的事；null = 馬上，或只差在設定。/ When it becomes more (or different) only later; null = at once, or only in whose settings apply.
    pub later: Option<AccessLater>,
    /// 多出來的到什麼時候為止（UTC）；null = 一直都有，或沒有變多。核可申請是從動手那一刻算起，所以那個時間不影響 `seen`。
    /// Until when there is more (UTC); null = for good, or there is no more. Approving a request counts from the moment it is made, so that time is no part of `seen`.
    pub until: Option<String>,
    /// 從現在起的每一刻，照時間排：第一個是現在，之後沒改的話會有的、或改完會有的，每變一次就一個。上面那幾格只說得出其中的兩刻。null = 不說給你：你管不了那條通道，說的也不是你。
    /// Every moment from now on, in order: the first is now, then one for each time that either what is held without the change or what is held with it changes. The fields above tell only two of them. null = not told to you: you don't manage that tunnel, and it isn't about you.
    pub steps: Option<Vec<AccessStep>>,
    /// 改完之後，從現在起會讓這個人進來的每一個群組，照名稱排；他自己有分享、或別的群組給得更多也算：要把他擋在外面，每一個都得處理。每一刻說的 `group` 只是給最多的那一個。null = 這一筆說的是群組，或不說給你（跟 `steps` 一樣）。
    /// With the change made, every group that lets this person in at some moment from now on, by name; also when they have a share of their own or another group gives more: keeping them out means dealing with each. The `group` of a moment is only the one that gives the most. null = the entry is about a group, or it isn't told to you (as with `steps`).
    pub via_groups: Option<Vec<AccessChangeGroup>>,
}

/// 其中一刻。/ One of those moments.
#[derive(ToSchema)]
pub struct AccessStep {
    /// 從什麼時候起（UTC）；null = 現在。/ From when (UTC); null = now.
    pub from: Option<String>,
    /// 沒改的話那時有的；null = 什麼都沒有。/ What is held then without the change; null = nothing.
    pub before: Option<AccessHeld>,
    /// 改完那時有的。/ What is held then with it.
    pub after: Option<AccessHeld>,
    /// 那時候改完的比較多。/ With the change it is more, at that moment.
    pub more: bool,
}

#[derive(ToSchema)]
pub struct AccessChangeTunnel {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct AccessChangePerson {
    pub id: i64,
    pub username: String,
    pub email: String,
}

#[derive(ToSchema)]
pub struct AccessChangeGroup {
    pub id: i64,
    pub name: String,
    /// 裡面有幾個人。/ How many people are in it.
    pub members: i64,
    /// 某個人建的群組（不是管理員維護的）。/ A group someone made, not one the admins keep.
    pub personal: bool,
    /// 建那個群組的人；null = 管理員維護的。/ Who made it; null = the admins keep it.
    pub owner: Option<String>,
}

/// 某一刻有什麼。/ What is held at one moment.
#[derive(ToSchema)]
pub struct AccessHeld {
    #[schema(example = "view")]
    pub permission_type: String,
    /// 「管理」：每一個帳號都能用（`accounts` 是空的）。/ ADMIN: every account, and `accounts` is empty.
    pub every_account: bool,
    #[schema(example = json!(["pi"]))]
    pub accounts: Vec<String>,
    /// 到什麼時候（UTC）；null = 一直有效。/ When it ends (UTC); null = never.
    pub expires_at: Option<String>,
    /// 經由哪個群組；自己的分享是 null。/ The group it comes through; null for a share of one's own.
    pub group: Option<String>,
    pub group_id: Option<i64>,
    pub personal: bool,
    pub owner: Option<String>,
}

#[derive(ToSchema)]
pub struct AccessLater {
    /// 從什麼時候起（UTC）。/ From when (UTC).
    pub from: String,
    pub before: Option<AccessHeld>,
    pub after: Option<AccessHeld>,
}

#[derive(ToSchema)]
pub struct EndingToken {
    pub id: i64,
    pub name: String,
    pub made_by: String,
    pub tunnel_id: i64,
    /// 這個請求說要留下它（`keep_machine_tokens`），也留得住。/ This request keeps it (`keep_machine_tokens`), and it can be kept.
    pub keep: bool,
}

#[derive(ToSchema)]
pub struct AllowedUsername {
    pub id: i64,
    pub username: String,
    /// 存取申請給的暫時帳號：到什麼時候（UTC）；永久的是 null。/ Temporary (access request): when it ends; null = permanent.
    pub until: Option<String>,
}

/// 之後的一次改變。/ One later change.
#[derive(ToSchema)]
pub struct AccessAhead {
    /// 從什麼時候起（UTC）。/ From when (UTC).
    pub from: String,
    /// 那時起有的；null = 什麼都沒有。/ What is held from then on; null = nothing.
    pub held: Option<AccessHeld>,
}

#[derive(ToSchema)]
pub struct SharedUser {
    pub id: i64,
    pub username: String,
    pub email: String,
    /// 帳號還能用嗎（false = 被停用：分享還在，但登不進來）。/ Whether the account works (false = disabled: the share stays, they cannot sign in).
    pub is_active: bool,
    pub permission_type: String,
    pub shared_at: String,
    /// 到什麼時候就什麼都沒有了（UTC）；null = 一直有效。/ When there is nothing left (UTC); null = never.
    pub expires_at: Option<String>,
    /// 存取申請暫時提升了權限：到什麼時候、之後回到哪個。/ A temporary raise: until when, and the permission after it.
    pub permission_until: Option<String>,
    pub base_permission: Option<String>,
    pub allowed_target_usernames: Vec<AllowedUsername>,
    /// 經由哪個群組（null = 直接分享給他）。/ The group it comes through (null = shared directly).
    pub via_group: Option<ViaGroup>,
    /// 取消他自己的分享之後，群組會給什麼（只給 owner / ADMIN 看）；null = 就沒有了。
    /// What a group would give once their own share is stopped (owner / ADMIN only); null = nothing.
    pub without_own: Option<NowThrough>,
    /// 這一列不再是這樣之後，群組會給什麼（只給 owner / ADMIN 看）；null = 沒有這回事，或那時候就沒有了。自己的分享：到期之後，`from` 是 null
    /// 就是馬上接著。經由好幾個群組的：其中一個先到期之後，`from` 就是那一刻。
    /// What a group gives once this row is no longer so (owner / ADMIN only); null = no such moment, or nothing by then. A share of their own:
    /// after its end, at once when `from` is null. Through several groups: after the first of them to end, and `from` is that moment.
    pub after_end: Option<NowThrough>,
    /// 這一列之後自己會變的每一次，照時間排（只給 owner / ADMIN 看）：提高的權限或暫時的帳號到期、分享到期、群組接手或停下；空的 = 一直是這樣。
    /// Every time this row will change by itself, in order (owner / ADMIN only): a raise or an account given for a while ends, the share ends, a group takes over or stops; empty = it stays as it is.
    pub ahead: Option<Vec<AccessAhead>>,
    /// 誰分享給對方的（只給 owner / ADMIN 看）；null = 經由群組（看那個群組的分享）。
    /// Who shared it with them (owner / ADMIN only); null = through a group (that group's share says it).
    pub shared_by: Option<String>,
    /// 他在這條通道建的、還有效的通道 token（只給 owner / ADMIN 看；擁有者自己的不列）。
    /// Live tunnel tokens this person made on the tunnel (owner / ADMIN only; the owner's own aren't listed).
    pub machine_tokens: Vec<SharedUserMachineToken>,
}

#[derive(ToSchema)]
pub struct SharedUserMachineToken {
    pub id: i64,
    pub name: String,
    /// 秘密的前幾個字（辨認用）。/ The secret's first characters, to recognise it.
    pub prefix: String,
}

#[derive(ToSchema)]
pub struct ViaGroup {
    pub group_share_id: i64,
    pub group_id: i64,
    pub name: String,
}

/// 分享給使用者群組的請求（建立；修改時每個欄位都可省略）。/ Share with a user group (create; every field optional on change).
#[derive(ToSchema)]
pub struct GroupShareRequest {
    pub group_id: Option<i64>,
    #[schema(example = "view")]
    pub permission_type: Option<String>,
    pub allowed_target_username_ids: Option<Vec<i64>>,
    /// 到什麼時候（RFC 3339 / `YYYY-MM-DD`）；null = 一直有效。/ When it ends; null = never.
    pub expires_at: Option<String>,
}

#[derive(ToSchema)]
pub struct GroupShare {
    pub id: i64,
    pub group_id: i64,
    pub name: String,
    /// org（組織群組）| personal（個人群組）/ org | personal
    #[schema(example = "org")]
    pub kind: String,
    /// 個人群組的主人。/ A personal group's owner.
    pub owner: Option<String>,
    /// 看的人自己的個人群組。/ The viewer's own personal group.
    pub mine: bool,
    /// 組織群組的成員由身分提供者同步（SCIM 或單一登入規則）。/ An organization group whose members an identity provider keeps.
    pub synced: bool,
    /// false = 暫停：個人群組的主人已經管不到這條通道（或帳號停用），成員經由它拿不到東西。
    /// false = paused: a personal group whose owner no longer manages the tunnel (or is disabled); members get nothing through it.
    pub active: bool,
    /// 群組有幾個人。/ How many people the group has.
    pub members: i64,
    /// 成員名稱（只給能管分享的人）。/ Members by name (only for those who manage sharing).
    pub member_names: Option<Vec<String>>,
    /// 其中帳號被停用的（只給能管分享的人）。/ Those whose account is disabled (only for those who manage sharing).
    pub member_disabled: Option<Vec<String>>,
    /// 經由這筆拿到存取的人數；另有直接分享的人照自己的。/ Members holding access through it; ones with a direct share keep theirs.
    pub through: i64,
    pub direct: i64,
    /// 經由另一個群組分享拿到的成員數。/ Members holding it through another group share.
    pub elsewhere: i64,
    /// 通道擁有者也在這個群組裡。/ The tunnel's owner is in the group.
    pub owner_in: bool,
    pub permission_type: String,
    pub expires_at: Option<String>,
    pub shared_by: Option<String>,
    pub created_at: String,
    pub allowed_target_usernames: Vec<AllowedUsername>,
}

#[derive(ToSchema)]
pub struct GroupChoice {
    pub id: i64,
    pub name: String,
    pub members: i64,
    /// org | personal
    pub kind: String,
    /// 成員由身分提供者同步。/ Members kept by an identity provider.
    pub synced: bool,
    pub shared: bool,
    /// 現在分享給它會不會算數。自己的個人群組要自己是擁有者，或不靠任何個人群組就是 ADMIN，才算；不算的分享是暫停的，裡面的人什麼都拿不到。
    /// Whether a share with it would count now. One's own personal group needs its maker to own the tunnel, or to be an ADMIN on it without any personal group; a share that doesn't count is paused, and gives its members nothing.
    pub active: bool,
    /// 裡面有幾個人在這條通道上有自己的分享：分享給群組不會改到他們。/ How many of its people hold a share of their own on this tunnel: sharing with the group doesn't change theirs.
    pub direct: i64,
}

#[derive(ToSchema)]
pub struct GroupShares {
    pub can_manage: bool,
    pub shares: Vec<GroupShare>,
    /// 看的人能選的群組：自己的個人群組，再來是開放分享的組織群組（只給能管分享的人）。
    /// The groups the viewer may pick: their personal groups, then organization groups open to sharing (managers only).
    pub groups: Vec<GroupChoice>,
}

/// 不再分享給一個群組之後：還分享給哪些群組，和 [`Unshared`] 一樣的金鑰數。
/// After a tunnel is no longer shared with a group: the groups it still is shared with, and the number of keys as in [`Unshared`].
#[derive(ToSchema)]
pub struct GroupUnshared {
    pub can_manage: bool,
    pub shares: Vec<GroupShare>,
    pub groups: Vec<GroupChoice>,
    /// 跟著從這台裝置的清單拿掉的、群組裡的人的金鑰數。/ How many keys of the group's people went from the device's list with their access.
    pub device_keys_removed: i64,
}

#[derive(ToSchema)]
pub struct SharedUsers {
    /// 通道的擁有者。/ The tunnel's owner.
    pub owner: Option<UserRef>,
    pub users: Vec<SharedUser>,
    /// 這條通道的分享現在是哪一份狀況（只給 owner / ADMIN 看）：做改動的時候帶著它（`state`），名單不是這樣了就不會做。
    /// Which state the tunnel's sharing is in (owner / ADMIN only): sent along with a change (`state`), nothing is done once the list is no longer this one.
    #[schema(example = "5c2e90ab47d1f36e")]
    pub state: Option<String>,
}

#[derive(ToSchema)]
pub struct AvailableUsers {
    pub users: Vec<AvailableUser>,
}

#[derive(ToSchema)]
pub struct AllowedUsernamesRequest {
    /// The only target users this sharee (VIEW / EDIT) may log in as; empty = none
    pub allowed_target_username_ids: Vec<i64>,
}
