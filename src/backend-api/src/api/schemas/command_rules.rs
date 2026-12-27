//! 指令規則：規則、檢查、指令申請。
//! Command rules: rules, checks, command requests.

use super::*;

// ---------------------------------------------------------------- command rules

/// 規則套用的一條隧道。/ A tunnel a rule covers.
#[derive(ToSchema)]
pub struct CommandRuleTunnel {
    pub id: i64,
    pub name: String,
    /// 只有自己的個人規則有：這條隧道上算不算數（管別人的規則要你是 owner / ADMIN）。
    /// Your own personal rules only: whether it counts there (rules about other people need you to own or administer it).
    pub applies: Option<bool>,
}

/// 一條指令規則。/ A command rule.
#[derive(ToSchema)]
pub struct CommandRule {
    pub id: i64,
    /// site（管理員的全站規則）/ personal（某個人自己的）。/ site (admins') or personal (someone's own).
    pub scope: String,
    /// 個人規則的主人。/ The owner of a personal rule.
    pub owner: Option<UserRef>,
    /// 是你的個人規則。/ It is your own personal rule.
    pub mine: bool,
    /// 套用所有隧道（個人：你管的 / 能用的全部，之後加的也算）；否則只有 `tunnels`。
    /// Every tunnel (personal: all you manage / can use, later ones too); otherwise only `tunnels`.
    pub all_tunnels: bool,
    /// 限定的隧道（你看不到的只算在 `hidden_tunnels`）。/ The tunnels it is limited to (ones you can't see are only counted).
    pub tunnels: Vec<CommandRuleTunnel>,
    pub hidden_tunnels: i64,
    /// 全站規則能不能覆寫：default（隧道的 owner / ADMIN 可以在自己的隧道上關掉；提醒每個人可以靜音）/ enforced（誰都不行）。個人規則一律 default。
    /// Site rules: default (owners / ADMINs may turn it off on their tunnels; anyone may mute a reminder) or enforced (nobody). Personal rules: default.
    #[schema(example = "default")]
    pub mode: String,
    /// 「要核准」等多久（秒）；null = 網站設定。/ How long an approval waits (seconds); null = the site setting.
    pub approval_timeout: Option<i64>,
    /// 我的覆寫：`{off: {all_tunnels, tunnels} | null, muted}`。/ My overrides: `{off: {all_tunnels, tunnels} | null, muted}`.
    #[schema(value_type = Object)]
    pub my_override: serde_json::Value,
    /// 在一條隧道上看時：誰（現在的 owner / ADMIN）在這裡關掉了它。/ On one tunnel: who (current owners / ADMINs) turned it off there.
    pub off_here: Option<Vec<UserRef>>,
    /// block / approve / warn（提醒：照跑，結果帶一句話）/ allow（例外：豁免同一位主人的規則，見指令規則的說明）。
    /// block, approve, warn (a reminder: it runs, and a note comes with it) or allow (an exception: exempts the same owner's rules).
    pub action: String,
    /// command（程式 + 必要參數）/ regex（整行）。/ command (program + required arguments) or regex (whole line).
    pub kind: String,
    pub pattern: String,
    /// everyone / sharees（只管不能核准的人）/ me（只管主人自己，個人規則才有）。
    /// everyone, sharees (people who can't approve) or me (just the owner; personal rules only).
    pub who: String,
    /// all / terminal / agents
    pub via: String,
    pub note: String,
    pub enabled: bool,
    /// 「要核准」規則指定的核准人；空 = owner + ADMIN sharee。/ The approvers an approve rule names; empty = owner + ADMIN.
    pub approver_ids: Vec<i64>,
    /// 同上，附名字。/ The same with usernames.
    pub approvers: Vec<UserRef>,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增或修改規則（修改時只帶要改的欄位）。/ Create or change a rule (send only what changes on PATCH).
#[derive(ToSchema)]
pub struct CommandRuleInput {
    /// 新增時：personal（預設）/ site（管理員）。/ On create: personal (default) or site (admins).
    pub scope: Option<String>,
    /// 全站規則：default（預設，可以覆寫）/ enforced。/ Site rules: default (overridable, the default) or enforced.
    pub mode: Option<String>,
    /// 「要核准」等多久（30–86400 秒，不能比網站設定長）；null = 網站設定。/ Approval wait (30–86400 s, ≤ the site setting); null = the site setting.
    pub approval_timeout: Option<i64>,
    /// block / approve / warn / allow
    pub action: Option<String>,
    pub kind: Option<String>,
    pub pattern: Option<String>,
    pub who: Option<String>,
    pub via: Option<String>,
    pub note: Option<String>,
    pub enabled: Option<bool>,
    /// 核准人（只對 approve 有意義；null / [] = owner + ADMIN；「只有我」= 自己）。個人規則：你管的隧道的 owner / ADMIN
    /// sharee；全站規則：任何啟用中的帳號。
    /// Approvers (approve rules only; null / [] = owner + ADMIN; "me" rules = yourself). Personal rules: owners / ADMIN
    /// sharees of tunnels you manage; site rules: any active user.
    pub approver_ids: Option<Vec<i64>>,
    /// 預設 true。/ Defaults to true.
    pub all_tunnels: Option<bool>,
    /// `all_tunnels` false 時的隧道（≤ 200）。管別人的個人規則只能選你是 owner / ADMIN 的。
    /// The tunnels when `all_tunnels` is false (≤ 200). A personal rule about other people only takes tunnels you own or administer.
    pub tunnel_ids: Option<Vec<i64>>,
}

/// 覆寫的範圍。/ The reach of an override.
#[derive(ToSchema)]
pub struct CommandRuleOverrideInput {
    /// 預設 true：我現在與之後管（關掉）/ 能用（靜音）的全部隧道。/ Default true: all tunnels I manage (off) / use (mute), later ones too.
    pub all_tunnels: Option<bool>,
    pub tunnel_ids: Option<Vec<i64>>,
}

/// 隧道選單的一項。/ One entry of the tunnel picker.
#[derive(ToSchema)]
pub struct CommandRuleTunnelChoice {
    pub id: i64,
    pub name: String,
    /// 你是 owner / ADMIN（能替別人設規則）。/ You own or administer it (rules about other people are possible).
    pub manage: bool,
}

#[derive(ToSchema)]
pub struct CommandRuleList {
    /// 你的個人規則。/ Your personal rules.
    pub mine: Vec<CommandRule>,
    /// 全站規則（大家都看得到）。/ The site-wide rules (everyone reads them).
    pub site: Vec<CommandRule>,
    pub can_edit_site: bool,
    /// 每個人 / 全站最多幾條。/ Rules per person / site-wide at most.
    pub limit: i64,
    /// 規則自己的核准等待最多幾秒（網站設定）。/ The longest a rule's own approval wait may be (the site setting).
    pub approval_timeout_max: i64,
    /// 你看得到的隧道。/ The tunnels you can see.
    pub tunnels: Vec<CommandRuleTunnelChoice>,
    /// 個人規則可以指定的核准人。/ Who a personal rule may name.
    pub approver_candidates: Vec<UserRef>,
    /// 全站規則可以指定的核准人（管理員才有；其他人為空）。/ Who a site rule may name (admins only; empty otherwise).
    pub site_approver_candidates: Vec<UserRef>,
    /// 全站規則可以限定的隧道（管理員才有）。/ Tunnels a site rule may be limited to (admins only).
    pub site_tunnels: Option<Vec<CommandRuleTunnel>>,
}

#[derive(ToSchema)]
pub struct TunnelCommandRules {
    pub tunnel: CommandRuleTunnel,
    /// 這裡算數的個人規則：owner / ADMIN 寫的，加上你自己「只有我」的。/ Personal rules in force here: by the owner /
    /// ADMINs, plus your own "only me" ones.
    pub rules: Vec<CommandRule>,
    /// 也適用的全站規則。/ Site-wide rules that apply as well.
    pub site_rules: Vec<CommandRule>,
    pub can_edit: bool,
    pub can_edit_site: bool,
    /// 可以指定的核准人：owner 與 ADMIN sharee（能改規則的人才有）。/ Who a tunnel rule may name: owner + ADMIN sharees (editors only).
    pub approver_candidates: Vec<UserRef>,
}

#[derive(ToSchema)]
pub struct CommandCheckInput {
    pub command: String,
    /// 不帶 = 全站與你自己管所有隧道的規則（想成一條你管的隧道）。/ Omit for the site's and your own every-tunnel rules
    /// (as on a tunnel you manage).
    pub tunnel_id: Option<i64>,
    /// site = 只看全站規則。/ site = site-wide rules only.
    pub scope: Option<String>,
    /// terminal（預設）/ agent。/ terminal (default) or agent.
    pub source: Option<String>,
    /// 還沒存的規則 `{kind, pattern}`。/ An unsaved rule `{kind, pattern}`.
    #[schema(value_type = Option<Object>)]
    pub rule: Option<serde_json::Value>,
}

/// 一個範圍（全站 / 個人）的結果。/ One scope's outcome (site-wide / personal).
#[derive(ToSchema)]
pub struct CommandScopeVerdict {
    /// 符合的擋下 / 要核准 / 提醒規則（被豁免時也列出）。/ The block / approve / warn rule that matched (listed even when exempted).
    #[schema(value_type = Option<Object>)]
    pub hit: Option<serde_json::Value>,
    /// 豁免這個範圍的允許規則。/ The allow rule that exempts this scope.
    #[schema(value_type = Option<Object>)]
    pub allowed_by: Option<serde_json::Value>,
    /// `hit` 被 `allowed_by` 豁免了。/ `hit` was exempted by `allowed_by`.
    pub exempted: bool,
}

#[derive(ToSchema)]
pub struct CommandVerdict {
    /// allow / block / approve / warn
    pub action: String,
    /// 決定的那條規則（擋下 / 要核准 / 提醒）。/ The deciding rule (block / approve / warn).
    #[schema(value_type = Option<Object>)]
    pub rule: Option<serde_json::Value>,
    /// 放行是因為這條允許規則（本來會被擋下 / 要核准）。/ Allowed thanks to this allow rule (it would otherwise be caught).
    #[schema(value_type = Option<Object>)]
    pub allowed_by: Option<serde_json::Value>,
    pub site: CommandScopeVerdict,
    /// 個人規則：每位主人各自算完後最嚴的那個。/ Personal rules: the strictest of each owner's own outcome.
    pub personal: CommandScopeVerdict,
    /// 要核准時：`{default, users: [{id, username}]}`（`default` = owner + ADMIN，沒選隧道時 users 為空）。
    /// For approve: `{default, users}` (`default` = owner + ADMIN; `users` empty when no tunnel was given).
    #[schema(value_type = Option<Object>)]
    pub approvers: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct CommandCheckResult {
    /// 拆出來的簡單指令。/ The simple commands found.
    #[schema(value_type = Vec<Object>)]
    pub commands: Vec<serde_json::Value>,
    pub for_approvers: CommandVerdict,
    pub for_sharees: CommandVerdict,
    /// 你能不能核准這條隧道。/ Whether you approve on this tunnel.
    pub you_approve: bool,
    /// `{matches, error}`，帶 `rule` 時才有。/ Only with `rule`.
    #[schema(value_type = Option<Object>)]
    pub draft: Option<serde_json::Value>,
}

/// 一筆被擋下或送核准的指令。/ A command that was blocked or held for approval.
#[derive(ToSchema)]
pub struct CommandRequest {
    pub id: i64,
    pub tunnel_id: i64,
    pub tunnel_name: Option<String>,
    pub user: UserRef,
    /// terminal / agent
    pub source: String,
    /// agent 的 app 名稱。/ The agent's app name.
    pub client: Option<String>,
    pub account: String,
    pub lan_host: Option<String>,
    pub command: String,
    /// {id, pattern, kind, scope, note, approver_ids}（scope = site / personal / self / tunnel（升級前）；approver_ids = 當時能決定的人）
    /// {id, pattern, kind, scope, note, approver_ids} (scope = site / personal / self / tunnel (pre-upgrade); approver_ids = who could decide)
    #[schema(value_type = Object)]
    pub rule: serde_json::Value,
    /// blocked / pending / approved / denied / cancelled / expired
    pub status: String,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub reason: String,
    pub used: bool,
    pub can_decide: Option<bool>,
    pub can_cancel: Option<bool>,
}

#[derive(ToSchema)]
pub struct CommandRequestList {
    pub requests: Vec<CommandRequest>,
    /// 等你決定的筆數。/ How many wait for your decision.
    pub pending: i64,
}

#[derive(ToSchema)]
pub struct CommandDecision {
    pub reason: Option<String>,
}
