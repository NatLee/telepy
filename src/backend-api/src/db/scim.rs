//! SCIM 帳號同步的紀錄：身分提供者管理哪些帳號（`telepy_scim_user`）與哪些使用者群組（`telepy_scim_group`）。
//! SCIM records: which accounts (`telepy_scim_user`) and user groups (`telepy_scim_group`) a provider manages.

use super::Db;
use crate::scim::ScimUser;
use crate::util::now_db;

const USER: &str = "telepy_scim_user";
const GROUP: &str = "telepy_scim_group";

/// 身分提供者管理的一個帳號（連同 auth_user 的資料）。/ An account a provider manages, with its auth_user fields.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScimUserRow {
    pub user_id: i64,
    pub user_name: String,
    pub external_id: Option<String>,
    pub display_name: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub username: String,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub is_active: bool,
    pub is_superuser: bool,
}

const USER_COLS: &str = "s.user_id, s.user_name, s.external_id, s.display_name, s.created_at, s.updated_at, u.username, u.email, u.first_name, u.last_name, u.is_active, u.is_superuser";

pub async fn users(db: &Db, provider_id: i64) -> sqlx::Result<Vec<ScimUserRow>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM {USER} s JOIN auth_user u ON u.id = s.user_id WHERE s.provider_id = ? AND s.deleted = 0 ORDER BY s.user_id"))
        .bind(provider_id)
        .fetch_all(&db.read)
        .await
}

pub async fn user(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<Option<ScimUserRow>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM {USER} s JOIN auth_user u ON u.id = s.user_id WHERE s.provider_id = ? AND s.user_id = ? AND s.deleted = 0"))
        .bind(provider_id)
        .bind(user_id)
        .fetch_optional(&db.read)
        .await
}

/// 提供者剛建好的帳號：從此歸它管。/ An account the provider just made: it manages it from now on.
/// 建一個帳號，從第一刻起就歸這個提供者管：帳號和「它管的」那一列是同一個交易。帳號建了、那一列沒寫成的話，帳號在卻不歸它管，它之後每次
/// 再送都是 409，永遠認不回來。
/// Makes an account that is the provider's from its first moment: the account and the row that says so are one transaction. An account
/// made without that row exists and is not the provider's, which then hears 409 every time it sends it again, for ever.
pub async fn create_user(db: &Db, provider_id: i64, new: super::users::NewUser<'_>, active: bool, u: &ScimUser) -> sqlx::Result<super::users::User> {
    let mut tx = db.begin_write().await?;
    let (id, _) = super::users::insert(&mut tx, &new, active).await?;
    add_user(&mut tx, provider_id, id, u).await?;
    tx.commit().await?;
    super::users::by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

async fn add_user(c: &mut sqlx::SqliteConnection, provider_id: i64, user_id: i64, u: &ScimUser) -> sqlx::Result<()> {
    let now = now_db();
    sqlx::query(&format!("INSERT INTO {USER} (provider_id, user_id, user_name, external_id, display_name, deleted, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 0, ?, ?)"))
        .bind(provider_id)
        .bind(user_id)
        .bind(&u.user_name)
        .bind(&u.external_id)
        .bind(&u.display_name)
        .bind(&now)
        .bind(&now)
        .execute(c)
        .await?;
    Ok(())
}

/// 不再管這個帳號；回傳是不是這一次做的。/ Stops managing the account; returns whether this did it.
pub async fn stop_managing(db: &Db, provider_id: i64, user_id: i64) -> sqlx::Result<bool> {
    let sql = format!("UPDATE {USER} SET deleted = 1, updated_at = ? WHERE provider_id = ? AND user_id = ? AND deleted = 0");
    Ok(sqlx::query(&sql).bind(now_db()).bind(provider_id).bind(user_id).execute(&db.write).await?.rows_affected() > 0)
}

/// 換上提供者送來的資料（啟用與否不在這裡）：`to` 看著要換掉的那一份算出新的，所以請求沒說到的照那一刻的樣子留著。`back` = 連同把它
/// 建過、放掉過的帳號接回來，跟換資料是同一次寫入，不會只做到一半。回傳（之前, 之後）；None = 帳號不歸它管（`back` 的話：不是它放掉過
/// 的）；`to` 說不行就什麼都沒寫。
/// Puts in the details the provider sent (not whether the account is on): `to` works out the new ones from those being replaced, so
/// whatever the request doesn't name stays as it is at that moment. `back` = also takes back an account it made and let go of, in the same
/// write, so it is never half done. Returns (before, after); None = it doesn't manage the account (with `back`: it is not one it let go
/// of). When `to` refuses, nothing is written.
pub async fn set_details<E>(
    db: &Db,
    provider_id: i64,
    user_id: i64,
    back: bool,
    to: impl FnOnce(&ScimUserRow) -> Result<ScimUser, E> + Send,
) -> sqlx::Result<Option<Result<(ScimUserRow, ScimUser), E>>> {
    let mut tx = db.begin_write().await?;
    // 第一個 UPDATE 說它是不是歸它管的；寫入鎖已經拿著，所以接著讀到的就是要換掉的那一份。
    // The first UPDATE says whether the account is its to change; the write lock is held, so what is read next is what gets replaced.
    let mine = format!("UPDATE {USER} SET deleted = 0, updated_at = ? WHERE provider_id = ? AND user_id = ? AND deleted = ?");
    if sqlx::query(&mine).bind(now_db()).bind(provider_id).bind(user_id).bind(back).execute(&mut *tx).await?.rows_affected() == 0 {
        return Ok(None);
    }
    let was: ScimUserRow = sqlx::query_as(&format!("SELECT {USER_COLS} FROM {USER} s JOIN auth_user u ON u.id = s.user_id WHERE s.provider_id = ? AND s.user_id = ?"))
        .bind(provider_id)
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    let u = match to(&was) {
        Ok(u) => u,
        Err(e) => return Ok(Some(Err(e))),
    };
    sqlx::query(&format!("UPDATE {USER} SET user_name = ?, external_id = ?, display_name = ? WHERE provider_id = ? AND user_id = ?"))
        .bind(&u.user_name)
        .bind(&u.external_id)
        .bind(&u.display_name)
        .bind(provider_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE auth_user SET first_name = ?, last_name = ?, email = ? WHERE id = ?")
        .bind(&u.given_name)
        .bind(&u.family_name)
        .bind(u.email.as_deref().unwrap_or_default())
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(Ok((was, u))))
}

/// 單一登入第一次登入時找預先建好的帳號，都比完整的字串（不分大小寫）：`email`（呼叫端保證已驗證）對帳號的 email 或
/// SCIM 送來的 `userName`；`login`（`preferred_username`）對 SCIM 送來的 `userName`。不比 Telepy 的使用者名稱：那是
/// `@` 前面的部分，另一個網域的同名帳號也會對上。
/// For a first SSO sign-in, whole strings compared without case: `email` (verified, the caller's job) against the
/// account's email or the `userName` SCIM sent; `login` (`preferred_username`) against that `userName`. Never the
/// Telepy username: it is the part before `@`, which the same name at another domain would match too.
pub async fn provisioned_for(db: &Db, provider_id: i64, email: Option<&str>, login: Option<&str>) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(&format!(
        "SELECT s.user_id FROM {USER} s JOIN auth_user u ON u.id = s.user_id WHERE s.provider_id = ? AND s.deleted = 0 \
         AND ((? IS NOT NULL AND (lower(u.email) = lower(?) OR lower(s.user_name) = lower(?))) OR (? IS NOT NULL AND lower(s.user_name) = lower(?))) ORDER BY s.user_id LIMIT 1"
    ))
    .bind(provider_id)
    .bind(email)
    .bind(email)
    .bind(email)
    .bind(login)
    .bind(login)
    .fetch_optional(&db.read)
    .await
}

/// 每個帳號是哪個身分提供者在管理（使用者清單用）。/ Which provider manages each account (for the user list).
pub async fn managers(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("SELECT s.user_id, p.name FROM {USER} s JOIN telepy_oidc_provider p ON p.id = s.provider_id WHERE s.deleted = 0")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

/// 管理這個帳號的提供者，開著的才算（它的密碼歸不歸 Telepy 管）。/ The provider that manages this account, if it is
/// switched on (whether its password is up to Telepy).
pub async fn manager_of(db: &Db, user_id: i64) -> sqlx::Result<Option<String>> {
    let sql = format!("SELECT p.name FROM {USER} s JOIN telepy_oidc_provider p ON p.id = s.provider_id WHERE s.user_id = ? AND s.deleted = 0 AND p.enabled = 1 ORDER BY p.id LIMIT 1");
    sqlx::query_scalar(&sql).bind(user_id).fetch_optional(&db.read).await
}

/// (帳號數, 群組數)。/ (accounts, groups) a provider manages.
pub async fn counts(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, (i64, i64)>> {
    let mut out: std::collections::HashMap<i64, (i64, i64)> = std::collections::HashMap::new();
    let users: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT provider_id, COUNT(*) FROM {USER} WHERE deleted = 0 GROUP BY provider_id")).fetch_all(&db.read).await?;
    for (p, n) in users {
        out.entry(p).or_default().0 = n;
    }
    let groups: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT provider_id, COUNT(*) FROM {GROUP} GROUP BY provider_id")).fetch_all(&db.read).await?;
    for (p, n) in groups {
        out.entry(p).or_default().1 = n;
    }
    Ok(out)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScimGroupRow {
    pub group_id: i64,
    pub external_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// 給人看的名稱（角色的 `name`、群組的 `display_name`）。/ The shown name (a role's `name`, a group's `display_name`).
    pub name: String,
    /// role = 角色（功能權限）、group = 管理員維護的群組（分享）。/ role (features) | group (admin-kept, sharing).
    pub purpose: String,
}

impl ScimGroupRow {
    pub fn is_role(&self) -> bool {
        self.purpose == "role"
    }
}

/// 只有角色與管理員維護的群組會被 SCIM 管（個人群組永遠不會）。/ Only roles and admin-kept groups are SCIM-managed (never personal ones).
const GROUP_COLS: &str = "s.group_id, s.external_id, s.created_at, s.updated_at, COALESCE(g.display_name, g.name) AS name, g.purpose";

pub async fn groups(db: &Db, provider_id: i64) -> sqlx::Result<Vec<ScimGroupRow>> {
    sqlx::query_as(&format!("SELECT {GROUP_COLS} FROM {GROUP} s JOIN telepy_user_group g ON g.id = s.group_id AND g.owner_id IS NULL WHERE s.provider_id = ? ORDER BY s.group_id")).bind(provider_id).fetch_all(&db.read).await
}

pub async fn group(db: &Db, provider_id: i64, group_id: i64) -> sqlx::Result<Option<ScimGroupRow>> {
    sqlx::query_as(&format!("SELECT {GROUP_COLS} FROM {GROUP} s JOIN telepy_user_group g ON g.id = s.group_id AND g.owner_id IS NULL WHERE s.provider_id = ? AND s.group_id = ?"))
        .bind(provider_id)
        .bind(group_id)
        .fetch_optional(&db.read)
        .await
}

/// 建一個角色（`role`）或管理員維護的群組，連同成員，從第一刻起就是這個提供者推來的：同一個交易，理由同 [`create_user`]。
/// Makes a role (`role`) or an admin-kept group with its members, pushed by the provider from its first moment: one transaction, for
/// the reason [`create_user`] gives.
pub async fn create_group(db: &Db, provider_id: i64, role: bool, name: &str, description: &str, members: &[i64], external_id: Option<&str>) -> sqlx::Result<i64> {
    let mut tx = db.begin_write().await?;
    let id = if role { super::features::create_group_on(&mut tx, name, description, members).await? } else { super::features::create_share_group_on(&mut tx, name, description, members).await? };
    let now = now_db();
    sqlx::query(&format!("INSERT INTO {GROUP} (provider_id, group_id, external_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?)"))
        .bind(provider_id)
        .bind(id)
        .bind(external_id)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn touch_group(db: &Db, provider_id: i64, group_id: i64, external_id: Option<&str>) -> sqlx::Result<()> {
    sqlx::query(&format!("UPDATE {GROUP} SET external_id = ?, updated_at = ? WHERE provider_id = ? AND group_id = ?")).bind(external_id).bind(now_db()).bind(provider_id).bind(group_id).execute(&db.write).await?;
    Ok(())
}

/// SCIM 推來的列（角色或群組）的 id。/ The ids of rows SCIM pushed (roles or groups).
pub async fn mapped_groups(db: &Db) -> sqlx::Result<std::collections::HashSet<i64>> {
    Ok(sqlx::query_scalar::<_, i64>(&format!("SELECT DISTINCT group_id FROM {GROUP}")).fetch_all(&db.read).await?.into_iter().collect())
}

/// 群組成員（全部）。/ A group's members (all of them).
pub async fn members(db: &Db, group_id: i64) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as("SELECT m.user_id, u.username FROM telepy_user_group_member m JOIN auth_user u ON u.id = m.user_id WHERE m.group_id = ? ORDER BY m.user_id").bind(group_id).fetch_all(&db.read).await
}
