//! OIDC 身分提供者與帳號連結（`telepy_oidc_provider`、`social_account` 裡 provider = `oidc:<id>` 的列）。
//! OIDC providers and account links (`telepy_oidc_provider`, `social_account` rows with provider `oidc:<id>`).

use sqlx::SqliteConnection;

use super::Db;
use crate::util::now_db;

const T: &str = "telepy_oidc_provider";
const COLS: &str = "id, slug, name, issuer, client_id, client_secret, scopes, username_from, allowed_domains, create_users, link_by_email, enabled, created_at, updated_at, groups_claim, required_groups, end_session, scim_token, scim_token_prefix, scim_token_created, scim_last_used, scim_groups_as";
const SESSION: &str = "telepy_oidc_session";
const RULE: &str = "telepy_oidc_group_rule";
const GRANT: &str = "telepy_oidc_grant";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Provider {
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    /// vault 封存過的；空 = public client（只靠 PKCE）。/ Sealed; empty = a public client (PKCE only).
    pub client_secret: String,
    pub scopes: String,
    pub username_from: String,
    pub allowed_domains: String,
    pub create_users: bool,
    pub link_by_email: bool,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    /// 群組 claim 的路徑（`groups`、`roles`、`realm_access.roles`…）。/ The groups claim path.
    pub groups_claim: String,
    /// 「只有這些群組能登入」（JSON 陣列；空 = 不限）。/ Required groups (JSON array; empty = anyone).
    pub required_groups: String,
    /// 登出時一併登出身分提供者。/ Sign out at the provider too.
    pub end_session: bool,
    /// SCIM 權杖的 SHA-256（空 = 沒開帳號同步）。/ The SCIM token's SHA-256 (empty = provisioning off).
    pub scim_token: String,
    pub scim_token_prefix: String,
    pub scim_token_created: Option<String>,
    pub scim_last_used: Option<String>,
    /// SCIM 推來的群組變成什麼：`role`（功能權限）或 `group`（分享）。/ What SCIM-pushed groups become: `role` | `group`.
    pub scim_groups_as: String,
}

impl Provider {
    pub fn required(&self) -> Vec<String> {
        serde_json::from_str(&self.required_groups).unwrap_or_default()
    }

    /// social_account 裡的 provider 值。/ The provider value in social_account.
    pub fn link_key(&self) -> String {
        link_key(self.id)
    }
}

pub fn link_key(id: i64) -> String {
    format!("oidc:{id}")
}

pub struct NewProvider<'a> {
    pub slug: &'a str,
    pub name: &'a str,
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub scopes: &'a str,
    pub username_from: &'a str,
    pub allowed_domains: &'a str,
    pub create_users: bool,
    pub link_by_email: bool,
    pub enabled: bool,
    pub groups_claim: &'a str,
    /// JSON 陣列。/ A JSON array.
    pub required_groups: &'a str,
    pub end_session: bool,
    /// role | group
    pub scim_groups_as: &'a str,
}

pub async fn list(db: &Db) -> sqlx::Result<Vec<Provider>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} ORDER BY name COLLATE NOCASE, id")).fetch_all(&db.read).await
}

pub async fn enabled(db: &Db) -> sqlx::Result<Vec<Provider>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE enabled = 1 ORDER BY name COLLATE NOCASE, id")).fetch_all(&db.read).await
}

pub async fn by_id(db: &Db, id: i64) -> sqlx::Result<Option<Provider>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(&db.read).await
}

/// [`by_id`]，在改它的那個寫入裡：讀到的到提交為止都不會變。/ [`by_id`] inside the write that changes it: what is read holds until the commit.
pub async fn by_id_on(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Provider>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE id = ?")).bind(id).fetch_optional(conn).await
}

pub async fn by_slug(db: &Db, slug: &str) -> sqlx::Result<Option<Provider>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE slug = ?")).bind(slug).fetch_optional(&db.read).await
}

pub async fn create(conn: &mut SqliteConnection, p: &NewProvider<'_>) -> sqlx::Result<i64> {
    let now = now_db();
    Ok(sqlx::query(&format!("INSERT INTO {T} (slug, name, issuer, client_id, scopes, username_from, allowed_domains, create_users, link_by_email, enabled, created_at, updated_at, groups_claim, required_groups, end_session, scim_groups_as) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"))
        .bind(p.slug)
        .bind(p.name)
        .bind(p.issuer)
        .bind(p.client_id)
        .bind(p.scopes)
        .bind(p.username_from)
        .bind(p.allowed_domains)
        .bind(p.create_users)
        .bind(p.link_by_email)
        .bind(p.enabled)
        .bind(&now)
        .bind(&now)
        .bind(p.groups_claim)
        .bind(p.required_groups)
        .bind(p.end_session)
        .bind(p.scim_groups_as)
        .execute(conn)
        .await?
        .last_insert_rowid())
}

/// 整列換掉（secret 另外存）。/ Replace the row (the secret is stored separately).
pub async fn update(conn: &mut SqliteConnection, id: i64, p: &NewProvider<'_>) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET slug = ?, name = ?, issuer = ?, client_id = ?, scopes = ?, username_from = ?, allowed_domains = ?, create_users = ?, link_by_email = ?, enabled = ?, updated_at = ?, groups_claim = ?, required_groups = ?, end_session = ?, scim_groups_as = ? WHERE id = ?"))
        .bind(p.slug)
        .bind(p.name)
        .bind(p.issuer)
        .bind(p.client_id)
        .bind(p.scopes)
        .bind(p.username_from)
        .bind(p.allowed_domains)
        .bind(p.create_users)
        .bind(p.link_by_email)
        .bind(p.enabled)
        .bind(now_db())
        .bind(p.groups_claim)
        .bind(p.required_groups)
        .bind(p.end_session)
        .bind(p.scim_groups_as)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn set_secret(conn: &mut SqliteConnection, id: i64, sealed: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET client_secret = ?, updated_at = ? WHERE id = ?")).bind(sealed).bind(now_db()).bind(id).execute(conn).await?;
    Ok(())
}

/// 跟著提供者刪掉的帳號連結有幾個，和它管過、留了下來的帳號、角色和群組各有幾個。
/// How many account links went with a provider, and how many accounts, roles and groups it managed, which stay.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Deleted {
    pub links: usize,
    pub accounts: usize,
    pub roles: usize,
    pub groups: usize,
}

/// 刪掉身分提供者，連結、群組規則、它給過什麼與管理誰的紀錄一起刪（帳號、成員資格與管理員身分留著，變成一般的）。沒有這個提供者 = None。
/// Deletes a provider with its links, group rules and the records of what it gave and whom it manages (the accounts, memberships
/// and admin rights themselves stay, as ordinary ones). No such provider = None.
pub async fn delete(db: &Db, id: i64) -> sqlx::Result<Option<Deleted>> {
    let mut tx = db.begin_write().await?;
    let gone = delete_on(&mut tx, id).await?;
    if gone.is_some() {
        tx.commit().await?;
    }
    Ok(gone)
}

/// [`delete`] 在呼叫端的寫入裡；沒有這個提供者的話，呼叫的人不要提交。/ [`delete`] inside the caller's write; with no such provider the caller does not commit.
pub async fn delete_on(c: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Deleted>> {
    let count = |n: i64| usize::try_from(n).unwrap_or_default();
    let links = sqlx::query("DELETE FROM social_account WHERE provider = ?").bind(link_key(id)).execute(&mut *c).await?.rows_affected();
    let accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_scim_user WHERE provider_id = ? AND deleted = 0").bind(id).fetch_one(&mut *c).await?;
    let (roles, groups): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(g.purpose = 'role'), 0), COALESCE(SUM(g.purpose = 'group'), 0) FROM telepy_scim_group s JOIN telepy_user_group g ON g.id = s.group_id WHERE s.provider_id = ?",
    )
    .bind(id)
    .fetch_one(&mut *c)
    .await?;
    let its_own = [
        format!("DELETE FROM {RULE} WHERE provider_id = ?"),
        format!("DELETE FROM {GRANT} WHERE provider_id = ?"),
        format!("DELETE FROM {SESSION} WHERE provider_id = ?"),
        "DELETE FROM telepy_scim_user WHERE provider_id = ?".to_string(),
        "DELETE FROM telepy_scim_group WHERE provider_id = ?".to_string(),
    ];
    for rows in &its_own {
        sqlx::query(rows).bind(id).execute(&mut *c).await?;
    }
    if sqlx::query(&format!("DELETE FROM {T} WHERE id = ?")).bind(id).execute(&mut *c).await?.rows_affected() == 0 {
        return Ok(None);
    }
    Ok(Some(Deleted { links: usize::try_from(links).unwrap_or(usize::MAX), accounts: count(accounts), roles: count(roles), groups: count(groups) }))
}

/// 這個身分提供者的 sub 連到誰。/ Who this provider's sub is linked to.
pub async fn user_for(db: &Db, provider_id: i64, sub: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT user_id FROM social_account WHERE provider = ? AND unique_id = ? ORDER BY id LIMIT 1").bind(link_key(provider_id)).bind(sub).fetch_optional(&db.read).await
}

/// 這個人在這個身分提供者連了哪個 sub。/ The sub this person linked at this provider.
pub async fn sub_for(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT unique_id FROM social_account WHERE provider = ? AND user_id = ? ORDER BY id LIMIT 1").bind(link_key(provider_id)).bind(user_id).fetch_optional(&db.read).await
}

/// 把這個身分接到帳號上。停用著的不接（回 false）：趁它停用時接上的話，等它再啟用，那個身分就進得來。
/// Links the identity to the account, unless that is off (returns false): one linked while it is would get in once the account is on again.
pub async fn link(db: &Db, provider_id: i64, user_id: i64, sub: &str) -> sqlx::Result<bool> {
    let sql = "INSERT INTO social_account (provider, unique_id, user_id) SELECT ?, ?, id FROM auth_user WHERE id = ? AND is_active = 1";
    Ok(sqlx::query(sql).bind(link_key(provider_id)).bind(sub).bind(user_id).execute(&db.write).await?.rows_affected() > 0)
}

pub async fn unlink(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM social_account WHERE provider = ? AND user_id = ?").bind(link_key(provider_id)).bind(user_id).execute(&db.write).await?.rows_affected())
}

/// 這個人連了哪些身分提供者（provider id）。/ The provider ids this person linked.
pub async fn linked_ids(db: &Db, user_id: i64) -> sqlx::Result<Vec<i64>> {
    let keys: Vec<String> = sqlx::query_scalar("SELECT provider FROM social_account WHERE user_id = ? AND provider LIKE 'oidc:%'").bind(user_id).fetch_all(&db.read).await?;
    Ok(keys.iter().filter_map(|k| k.strip_prefix("oidc:")?.parse().ok()).collect())
}

/// 用 email 找既有帳號（不分大小寫；正好一個才算）。/ An existing account by email (case-insensitive; exactly one).
pub async fn user_by_email(db: &Db, email: &str) -> sqlx::Result<Option<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM auth_user WHERE lower(email) = lower(?) LIMIT 2").bind(email).fetch_all(&db.read).await?;
    Ok(match ids.as_slice() {
        [only] => Some(*only),
        _ => None,
    })
}

/// 每個身分提供者連了幾個帳號。/ How many accounts each provider links.
pub async fn link_counts(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, i64>> {
    let rows: Vec<(String, i64)> = sqlx::query_as("SELECT provider, COUNT(*) FROM social_account WHERE provider LIKE 'oidc:%' GROUP BY provider").fetch_all(&db.read).await?;
    Ok(rows.into_iter().filter_map(|(k, n)| Some((k.strip_prefix("oidc:")?.parse().ok()?, n))).collect())
}

// ---------------------------------------------------------------- groups → roles

use crate::oidc::roles::{Rule, Target};
use std::collections::BTreeSet;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RuleRow {
    pub provider_id: i64,
    pub idp_group: String,
    pub target: String,
    pub group_id: Option<i64>,
}

impl RuleRow {
    pub fn rule(&self) -> Option<Rule> {
        Some(Rule { idp_group: self.idp_group.clone(), target: Target::from_parts(&self.target, self.group_id)? })
    }
}

pub async fn all_rules(db: &Db) -> sqlx::Result<Vec<RuleRow>> {
    sqlx::query_as(&format!("SELECT provider_id, idp_group, target, group_id FROM {RULE} ORDER BY provider_id, id")).fetch_all(&db.read).await
}

pub async fn rules(db: &Db, provider_id: i64) -> sqlx::Result<Vec<Rule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!("SELECT provider_id, idp_group, target, group_id FROM {RULE} WHERE provider_id = ? ORDER BY id")).bind(provider_id).fetch_all(&db.read).await?;
    Ok(rows.iter().filter_map(RuleRow::rule).collect())
}

/// [`rules`]，在改它們的那個寫入裡。/ [`rules`] inside the write that changes them.
pub async fn rules_on(conn: &mut SqliteConnection, provider_id: i64) -> sqlx::Result<Vec<Rule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!("SELECT provider_id, idp_group, target, group_id FROM {RULE} WHERE provider_id = ? ORDER BY id")).bind(provider_id).fetch_all(conn).await?;
    Ok(rows.iter().filter_map(RuleRow::rule).collect())
}

/// 換掉一個提供者的整組規則，在呼叫的人的寫入裡。/ Replaces a provider's rules, inside the caller's write.
pub async fn set_rules(conn: &mut SqliteConnection, provider_id: i64, rules: &[Rule]) -> sqlx::Result<()> {
    sqlx::query(&format!("DELETE FROM {RULE} WHERE provider_id = ?")).bind(provider_id).execute(&mut *conn).await?;
    for r in rules {
        sqlx::query(&format!("INSERT INTO {RULE} (provider_id, idp_group, target, group_id) VALUES (?, ?, ?, ?)"))
            .bind(provider_id)
            .bind(&r.idp_group)
            .bind(r.target.kind())
            .bind(r.target.group_id())
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// 這個提供者給過這個人什麼。/ What this provider granted this person.
pub async fn granted(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<BTreeSet<Target>> {
    let rows: Vec<(String, Option<i64>)> = sqlx::query_as(&format!("SELECT target, group_id FROM {GRANT} WHERE provider_id = ? AND user_id = ?")).bind(provider_id).bind(user_id).fetch_all(&db.read).await?;
    Ok(rows.into_iter().filter_map(|(k, g)| Target::from_parts(&k, g)).collect())
}

pub async fn record(db: &Db, provider_id: i64, user_id: i64, target: Target) -> sqlx::Result<()> {
    record_on(&mut *db.write.acquire().await?, provider_id, user_id, target).await
}

async fn record_on(c: &mut SqliteConnection, provider_id: i64, user_id: i64, target: Target) -> sqlx::Result<()> {
    sqlx::query(&format!("INSERT OR IGNORE INTO {GRANT} (provider_id, user_id, target, group_id, created_at) VALUES (?, ?, ?, ?, ?)"))
        .bind(provider_id)
        .bind(user_id)
        .bind(target.kind())
        .bind(target.group_id())
        .bind(now_db())
        .execute(c)
        .await?;
    Ok(())
}

/// 提供者把一個人放進角色（`joins`）或移出去，回傳有沒有真的動到。放進去和「這是它給的」那筆紀錄是同一個交易：角色給了、紀錄沒寫成的話，
/// 那個角色之後沒有哪一次登入收得回來。
/// A provider puts somebody into a role (`joins`) or takes them out; answers whether anything moved. Joining and the record that the
/// provider gave it are one transaction: a role given without its record is one no later sign-in ever takes back.
pub async fn move_in_role(db: &Db, provider_id: i64, user_id: i64, role: i64, joins: bool) -> sqlx::Result<bool> {
    let me = [user_id];
    let (add, remove): (&[i64], &[i64]) = if joins { (&me, &[]) } else { (&[], &me) };
    let mut tx = db.begin_write().await?;
    let Some((added, removed)) = super::features::role_delta_on(&mut tx, role, add, remove).await? else { return Ok(false) };
    if !added.is_empty() {
        record_on(&mut tx, provider_id, user_id, Target::Group(role)).await?;
    }
    tx.commit().await?;
    Ok(!added.is_empty() || !removed.is_empty())
}

/// 提供者讓一個人成為管理員：真的改到了才記成它給的，兩筆同一個交易（理由同 [`move_in_role`]）。
/// A provider makes somebody an administrator: on record as given by it only when the write changed something, both in one transaction
/// (for the reason [`move_in_role`] gives).
pub async fn make_admin(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<super::users::RoleWrite> {
    let mut tx = db.begin_write().await?;
    let write = super::users::set_superuser_on(&mut tx, user_id, true).await?;
    if write == super::users::RoleWrite::Changed {
        record_on(&mut tx, provider_id, user_id, Target::Admin).await?;
    }
    tx.commit().await?;
    Ok(write)
}

pub async fn forget(db: &Db, provider_id: i64, user_id: i64, target: Target) -> sqlx::Result<()> {
    sqlx::query(&format!("DELETE FROM {GRANT} WHERE provider_id = ? AND user_id = ? AND target = ? AND IFNULL(group_id, 0) = ?"))
        .bind(provider_id)
        .bind(user_id)
        .bind(target.kind())
        .bind(target.group_id().unwrap_or(0))
        .execute(&db.write)
        .await?;
    Ok(())
}

/// 角色或管理員維護的群組刪掉了：指向它的規則、給過誰的紀錄和 SCIM 的對應一起走。回傳少了幾條規則。
/// A role or an admin-kept group was deleted: the rules pointing at it, the record of whom they gave it to and its SCIM mapping go
/// too. Returns how many rules went.
pub async fn forget_group(db: &Db, group_id: i64) -> sqlx::Result<usize> {
    let mut tx = db.begin_write().await?;
    let rules = forget_group_on(&mut tx, group_id).await?;
    tx.commit().await?;
    Ok(rules)
}

/// [`forget_group`]，在刪掉它的那個寫入裡。/ [`forget_group`] inside the write that deletes it.
pub async fn forget_group_on(c: &mut SqliteConnection, group_id: i64) -> sqlx::Result<usize> {
    let rules = sqlx::query(&format!("DELETE FROM {RULE} WHERE target = 'group' AND group_id = ?")).bind(group_id).execute(&mut *c).await?.rows_affected();
    sqlx::query(&format!("DELETE FROM {GRANT} WHERE target = 'group' AND group_id = ?")).bind(group_id).execute(&mut *c).await?;
    sqlx::query("DELETE FROM telepy_scim_group WHERE group_id = ?").bind(group_id).execute(&mut *c).await?;
    Ok(usize::try_from(rules).unwrap_or(usize::MAX))
}

/// 單一登入給的成員資格：(group_id, user_id, 提供者名字)。/ Memberships a provider granted: (group, user, provider name).
pub async fn granted_memberships(db: &Db) -> sqlx::Result<Vec<(i64, i64, String)>> {
    sqlx::query_as(&format!("SELECT g.group_id, g.user_id, p.name FROM {GRANT} g JOIN {T} p ON p.id = g.provider_id WHERE g.target = 'group' ORDER BY g.group_id, g.user_id"))
        .fetch_all(&db.read)
        .await
}

/// 單一登入給的管理員：(user_id, 提供者名字)。/ Admin rights a provider granted: (user, provider name).
pub async fn granted_admins(db: &Db) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as(&format!("SELECT g.user_id, p.name FROM {GRANT} g JOIN {T} p ON p.id = g.provider_id WHERE g.target = 'admin' ORDER BY g.user_id")).fetch_all(&db.read).await
}

/// 除了這個人以外還有幾位啟用中的管理員。/ Active administrators other than this one.
pub async fn other_admins(db: &Db, user_id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM auth_user WHERE is_superuser = 1 AND is_active = 1 AND id != ?").bind(user_id).fetch_one(&db.read).await
}

// ---------------------------------------------------------------- sign-out at the provider

/// 記下這個網頁登入是哪個身分提供者開的，以及它的 id_token（已封存）。/ Remember a web sign-in's provider and sealed id_token.
pub async fn set_session(db: &Db, session_id: i64, provider_id: i64, sealed_id_token: &str) -> sqlx::Result<()> {
    sqlx::query(&format!("INSERT OR REPLACE INTO {SESSION} (session_id, provider_id, id_token, created_at) VALUES (?, ?, ?, ?)"))
        .bind(session_id)
        .bind(provider_id)
        .bind(sealed_id_token)
        .bind(now_db())
        .execute(&db.write)
        .await?;
    Ok(())
}

/// (provider_id, 封存的 id_token)。/ (provider id, sealed id_token).
pub async fn session(db: &Db, session_id: i64) -> sqlx::Result<Option<(i64, String)>> {
    sqlx::query_as(&format!("SELECT provider_id, id_token FROM {SESSION} WHERE session_id = ?")).bind(session_id).fetch_optional(&db.read).await
}

pub async fn forget_session(db: &Db, session_id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("DELETE FROM {SESSION} WHERE session_id = ?")).bind(session_id).execute(&db.write).await?;
    Ok(())
}

/// 登入已經不在（登出、撤銷、到期）的就不用留 id_token。/ Drop id_tokens of sign-ins that are gone (logout, revoked, expired).
pub async fn purge_sessions(db: &Db) -> sqlx::Result<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM {SESSION} WHERE session_id NOT IN (SELECT id FROM telepy_web_session WHERE revoked_at IS NULL AND expires_at > ?)"
    ))
    .bind(now_db())
    .execute(&db.write)
    .await?
    .rows_affected())
}

/// 設定 / 拿掉 SCIM 權杖（存 SHA-256），在呼叫的人的寫入裡。回原來有沒有一把；沒有這個提供者 = None，什麼都沒寫。拿掉一把本來就沒有的也什麼都不寫。
/// Sets or clears the SCIM token (its SHA-256), inside the caller's write. Answers whether there was one before; None = no such provider, and nothing was
/// written. Clearing one that isn't there writes nothing either.
pub async fn set_scim_token(conn: &mut SqliteConnection, id: i64, hash: &str, prefix: &str) -> sqlx::Result<Option<bool>> {
    let Some(was): Option<String> = sqlx::query_scalar(&format!("SELECT scim_token FROM {T} WHERE id = ?")).bind(id).fetch_optional(&mut *conn).await? else { return Ok(None) };
    if hash.is_empty() && was.is_empty() {
        return Ok(Some(false));
    }
    let created: Option<String> = (!hash.is_empty()).then(now_db);
    sqlx::query(&format!("UPDATE {T} SET scim_token = ?, scim_token_prefix = ?, scim_token_created = ?, scim_last_used = NULL WHERE id = ?"))
        .bind(hash)
        .bind(prefix)
        .bind(created)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(Some(!was.is_empty()))
}

pub async fn by_scim_token(db: &Db, hash: &str) -> sqlx::Result<Option<Provider>> {
    if hash.is_empty() {
        return Ok(None);
    }
    sqlx::query_as(&format!("SELECT {COLS} FROM {T} WHERE scim_token = ?")).bind(hash).fetch_optional(&db.read).await
}

pub async fn touch_scim(db: &Db, id: i64) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {T} SET scim_last_used = ? WHERE id = ?")).bind(now_db()).bind(id).execute(&db.write).await?;
    Ok(())
}
