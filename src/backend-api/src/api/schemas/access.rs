//! 功能權限（角色、管理員群組）與個人群組（`api::personal_groups`）。
//! Feature permissions (roles, admin-kept groups) and personal groups (`api::personal_groups`).

use super::*;

// ---------------------------------------------------------------- feature permissions (access)

#[derive(ToSchema)]
pub struct AccessFeature {
    #[schema(example = "terminal")]
    pub id: String,
    /// Built-in value when nothing is set (true for every feature)
    pub default: bool,
}

#[derive(ToSchema)]
#[schema(description = "Effective value of one feature and where it comes from: superuser | user | group (with group_id) | everyone | default")]
pub struct AccessResolved {
    pub allowed: bool,
    #[schema(example = "group")]
    pub from: String,
    pub group_id: Option<i64>,
}

/// 單一登入給的成員資格。/ A membership a sign-in provider gave.
#[derive(ToSchema)]
pub struct SsoMember {
    pub user_id: i64,
    /// 提供者的名字。/ The provider's name.
    pub provider: String,
}

/// 角色：只決定功能權限，永遠不能拿來分享通道。/ A role: feature permissions only, never shared with.
#[derive(ToSchema)]
pub struct AccessGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub created_at: String,
    /// User ids
    pub members: Vec<i64>,
    pub sso_members: Vec<SsoMember>,
    /// feature id → true (allow) / false (deny); missing = inherit
    #[schema(example = json!({"terminal": false}))]
    pub grants: std::collections::HashMap<String, bool>,
    /// SCIM 推來的。/ Pushed by SCIM.
    pub scim: bool,
}

/// 管理員維護的群組：只用來分享通道，功能權限永遠不看它。/ An admin-kept group: sharing only; feature permissions never read it.
#[derive(ToSchema)]
pub struct AccessShareGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub created_at: String,
    /// User ids
    pub members: Vec<i64>,
    pub sso_members: Vec<SsoMember>,
    /// 成員由身分提供者同步（SCIM 推的，或單一登入規則指向它）。/ An identity provider keeps its members (SCIM, or a sign-in rule).
    pub synced: bool,
    /// SCIM 推來的。/ Pushed by SCIM.
    pub scim: bool,
    /// 分享給這個群組的通道。/ The tunnels shared with this group.
    pub shares: Vec<AccessGroupShare>,
}

#[derive(ToSchema)]
pub struct AccessGroupShare {
    /// Group share id
    pub id: i64,
    pub tunnel_id: i64,
    pub tunnel_name: String,
    /// The tunnel's owner
    pub owner: String,
    pub permission_type: String,
    /// Members holding access through it
    pub through: i64,
    pub expires_at: Option<String>,
}

/// 成員增減（角色、管理員維護群組、個人群組共用）。/ A member delta (roles, admin-kept and personal groups).
#[derive(ToSchema)]
pub struct MembersDelta {
    /// User ids to add (existing accounts; personal groups: other active accounts)
    pub add: Option<Vec<i64>>,
    /// User ids to remove
    pub remove: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct GroupPreviewRequest {
    /// 換成這份成員名單會怎樣。/ What this member list would do.
    pub members: Option<Vec<i64>>,
    /// 刪掉群組會怎樣。/ What deleting the group would do.
    pub delete: Option<bool>,
}

#[derive(ToSchema)]
pub struct PreviewTunnel {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct PreviewPerson {
    pub user_id: i64,
    pub username: String,
    /// 帳號還能用嗎（停用的人多拿到通道也登不進來）。/ Whether the account works (a disabled one gains nothing usable).
    pub is_active: bool,
    pub tunnels: Vec<PreviewTunnel>,
}

/// 某一刻能用什麼。/ What is held at one moment.
#[derive(ToSchema)]
pub struct PreviewAccess {
    /// null = 看不到這條通道。/ null = the tunnel is out of their sight.
    #[schema(example = "view")]
    pub permission_type: Option<String>,
    /// 「管理」：每一個帳號都能用（`accounts` 是空的）。/ ADMIN: every account, and `accounts` is empty.
    pub every_account: bool,
    #[schema(example = json!(["pi"]))]
    pub accounts: Vec<String>,
}

#[derive(ToSchema)]
pub struct ChangedTunnel {
    pub id: i64,
    pub name: String,
    /// 某一刻起會比原本多。/ From some moment on it is more than before.
    pub more: bool,
    pub before: PreviewAccess,
    pub after: PreviewAccess,
    /// 從什麼時候開始不同（UTC）；null = 馬上。/ From when it differs (UTC); null = at once.
    pub from: Option<String>,
    /// 從現在起的每一刻，照時間排：第一個是現在，之後任何一邊變一次就一個。null = 你管不了這條通道，說的也不是你自己：那就只說上面那一刻。
    /// Every moment from now on, in order: the first is now, then one for each time either side changes. null = you don't manage that tunnel and it isn't about you: then only the moment above is told.
    pub steps: Option<Vec<PreviewStep>>,
}

/// 其中一刻。/ One of those moments.
#[derive(ToSchema)]
pub struct PreviewStep {
    /// 從什麼時候起（UTC）；null = 現在。/ From when (UTC); null = now.
    pub from: Option<String>,
    /// 沒改的話那時有的。/ What is held then without the change.
    pub before: PreviewAccess,
    /// 改完那時有的。/ What is held then with it.
    pub after: PreviewAccess,
    /// 那時候改完的比較多。/ With the change it is more, at that moment.
    pub more: bool,
}

#[derive(ToSchema)]
pub struct ChangedPerson {
    pub user_id: i64,
    pub username: String,
    pub is_active: bool,
    pub tunnels: Vec<ChangedTunnel>,
}

#[derive(ToSchema)]
pub struct GroupPreview {
    /// 會多拿到通道的人（自己另有分享或經由別的群組的不算）。/ People who would gain tunnels (not those holding them another way).
    pub gain: Vec<PreviewPerson>,
    /// 會失去通道的人。/ People who would lose tunnels.
    pub lose: Vec<PreviewPerson>,
    /// 通道還在，但權限或帳號會變的人。/ People who keep a tunnel but whose level or accounts change.
    pub changed: Vec<ChangedPerson>,
    /// 會結束的群組分享數（刪群組）。/ Group shares that would end (delete).
    pub shares: i64,
}

#[derive(ToSchema)]
pub struct PersonalGroupShare {
    pub id: i64,
    pub tunnel_id: i64,
    /// null = 你已經看不到這條通道（分享暫停中）。/ null = you can no longer see this tunnel (the share is paused).
    pub tunnel_name: Option<String>,
    pub permission_type: String,
    /// false = paused (you no longer manage that tunnel)
    pub active: bool,
}

#[derive(ToSchema)]
pub struct PersonalGroupMember {
    pub id: i64,
    pub username: String,
    pub email: String,
    /// false = 帳號已停用（還留在群組裡）。/ false = the account is disabled (still in the group).
    pub is_active: bool,
}

#[derive(ToSchema)]
pub struct PersonalGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    /// User ids
    pub members: Vec<i64>,
    pub member_names: Vec<String>,
    /// 成員本人，含停用的（`users` 只列還能加的人）。/ The members themselves, disabled ones too (`users` lists only who can be added).
    pub member_people: Vec<PersonalGroupMember>,
    pub shares: Vec<PersonalGroupShare>,
    pub created_at: String,
}

#[derive(ToSchema)]
pub struct MemberOfTunnel {
    pub id: i64,
    pub name: String,
    pub permission_type: String,
    /// 我是經由這個群組拿到的（否則是自己的分享或別的群組）。/ I hold it through this group (else my own share or another group).
    pub through: bool,
}

#[derive(ToSchema)]
pub struct MemberOfGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    /// org = 管理員維護的群組 | personal（角色永遠不列）。/ org = an admin-kept group | personal (roles are never listed).
    pub kind: String,
    /// 個人群組的主人（可以退出）；管理員維護的群組 = null。/ A personal group's owner (you may leave it); null for admin-kept groups.
    pub owner: Option<String>,
    /// 管理員維護的群組，成員由身分提供者同步。/ An admin-kept group whose members an identity provider keeps.
    pub synced: bool,
    /// 分享給它、我看得到的通道。/ Tunnels shared with it that I can see.
    pub tunnels: Vec<MemberOfTunnel>,
}

#[derive(ToSchema)]
pub struct PersonalGroups {
    pub groups: Vec<PersonalGroup>,
    /// 我所在的群組：別人的個人群組，以及管理員維護的群組（角色不列）。/ Groups I'm in: others' personal groups and admin-kept groups (never roles).
    pub member_of: Vec<MemberOfGroup>,
    /// 你至少管得到一條通道的分享（擁有者或 ADMIN）；否則 `users` 是空的、不能放成員。
    /// You manage sharing on at least one tunnel (owner or ADMIN); otherwise `users` is empty and members can't be added.
    pub can_share: bool,
    /// 能加進來的人：其他還在用的帳號（只給 `can_share`）。/ Who can be added: other active accounts (only with `can_share`).
    pub users: Vec<AvailableUser>,
    pub limit: i64,
    pub max_members: i64,
}

#[derive(ToSchema)]
pub struct GroupLeft {
    pub left: bool,
    pub group: String,
    /// 分享給這個群組的通道數（你經由它拿到的已收回）。/ Tunnels shared with the group (what you held through it is gone).
    pub tunnels: i64,
}

#[derive(ToSchema)]
pub struct PersonalGroupWrite {
    /// 1–64 characters, unique among your personal groups (case-insensitive); required on create
    pub name: Option<String>,
    pub description: Option<String>,
    /// Replaces the member list (user ids of other active accounts, ≤ 200)
    pub members: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct AccessUser {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub is_superuser: bool,
    pub is_active: bool,
    /// Role ids
    pub groups: Vec<i64>,
    /// 單一登入給的管理員（提供者名字）。/ Admin rights a sign-in provider gave (its name).
    pub sso_admin: Option<String>,
    /// The user's own settings (the leaf that overrides their roles); missing = inherit
    pub grants: std::collections::HashMap<String, bool>,
    /// feature id → effective value
    pub effective: std::collections::HashMap<String, AccessResolved>,
}

#[derive(ToSchema)]
#[schema(description = "Feature permissions and admin-kept groups. Resolution: administrators have everything; else the user's own setting; else their roles (a deny in any role wins, else an allow); else everyone; else the default. Groups (`share_groups`) never decide features; roles (`groups`) never appear in sharing")]
pub struct AccessPolicy {
    pub features: Vec<AccessFeature>,
    /// feature id → allow / deny for everyone; missing = the default
    pub everyone: std::collections::HashMap<String, bool>,
    /// 角色。/ Roles.
    pub groups: Vec<AccessGroup>,
    /// 管理員維護的群組。/ Admin-kept groups.
    pub share_groups: Vec<AccessShareGroup>,
    pub users: Vec<AccessUser>,
    /// Only on POST /api/access/groups and /api/access/share-groups: the new row's id
    pub created_id: Option<i64>,
}

/// 角色的新增 / 修改。送 `shareable` = 400（角色不能被分享）。/ Create / change a role. Sending `shareable` is a 400 (roles can't be shared with).
#[derive(ToSchema)]
pub struct AccessGroupWrite {
    /// 1–64 characters, unique among roles (case-insensitive); required on create
    pub name: Option<String>,
    pub description: Option<String>,
    /// Replaces the member list (user ids)
    pub members: Option<Vec<i64>>,
}

/// 管理員維護群組的新增 / 修改。/ Create / change an admin-kept group.
#[derive(ToSchema)]
pub struct ShareGroupWrite {
    /// 1–64 characters, unique among admin-kept groups (case-insensitive); required on create
    pub name: Option<String>,
    pub description: Option<String>,
    /// Replaces the member list (user ids of existing accounts)
    pub members: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct AccessGrantWrite {
    /// everyone | group | user
    #[schema(example = "group")]
    pub subject: String,
    /// Role or user id (not for everyone); a group id is a 404
    pub id: Option<i64>,
    #[schema(example = "terminal")]
    pub feature: String,
    /// allow | deny | inherit (removes the setting)
    #[schema(example = "deny")]
    pub value: String,
}
