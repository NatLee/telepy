use sqlx::FromRow;

use super::Db;
use crate::util::now_db;

#[derive(Debug, Clone, FromRow)]
pub struct User {
    pub id: i64,
    pub password: String,
    pub last_login: Option<String>,
    pub is_superuser: bool,
    pub username: String,
    pub last_name: String,
    pub email: String,
    pub is_staff: bool,
    pub is_active: bool,
    pub date_joined: String,
    pub first_name: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct UserSettings {
    pub id: i64,
    pub user_id: i64,
    pub language: Option<String>,
    pub theme: String,
    pub terminal_font_size: i64,
    /// 介面顯示大小（%）。/ UI display scale in percent (85–130).
    pub ui_scale: i64,
    /// 終端機字型 / 配色 id（清單在前端 lib/terminalAppearance.ts）。/ Terminal font / colour-scheme ids.
    pub terminal_font: String,
    pub terminal_scheme: String,
    /// 粗體的畫法（face / bright / both）與連字。/ Bold style (face / bright / both) and ligatures.
    pub terminal_bold: String,
    pub terminal_ligatures: bool,
    /// 遠端桌面剪貼簿方向（both / to_remote / off；站台設定是上限）。/ Desktop clipboard direction; the site setting caps it.
    pub desktop_clipboard: String,
    /// 網頁終端機斷線後 shell 留幾秒（0 = 立刻結束；站台上限與隧道政策會再收窄）。
    /// Seconds a web terminal's shell survives a dropped socket (0 = end at once; the site ceiling and tunnel policy narrow it).
    pub terminal_detach_secs: i64,
    /// 各頁的卡片 / 清單顯示（JSON 物件，`api::users::parse_view_modes` 檢查過）。/ Card / list view per page (a JSON object).
    pub view_modes: String,
    /// 遠端桌面的顯示偏好（JSON，`desktop::display::parse` 檢查過；空 = 還沒選過）。/ Desktop display preferences; empty = never chosen.
    pub desktop_display: String,
    /// ~/.ssh/config 裡裝置別名的前綴（空 = 不加，`scripts::alias_prefix_problem` 檢查過）。/ The device alias prefix.
    pub ssh_alias_prefix: String,
    /// Tapi 十字髮夾的顏色（`mascot::CLIP_COLORS` 的名字）；空 = 還沒找到 Tapi。/ Tapi's clip colour; empty = not found yet.
    pub tapi_color: String,
    /// 「每天換一個」解鎖了（看完片尾名單）。/ "A new colour every day" is unlocked (watched the credits).
    pub tapi_daily: bool,
    /// Tapi 偶爾自己來串門子（網頁的探頭與節日）。/ Tapi drops by now and then (the web's peeks and festivals).
    pub tapi_visits: bool,
    /// 網頁終端機 / agent shell 打的指令寫不寫進裝置的歷史檔（keep / skip，`crate::shell_history`）。
    /// Whether commands typed in Telepy's shells go into the device's shell history (keep / skip).
    pub shell_history: String,
    /// 離線多久才推播（秒，`push::STATUS_DELAYS` 之一；站台上限再收窄）。/ Seconds offline before a push (the site max narrows it).
    pub push_status_delay: i64,
}

/// 個人設定的部分更新：None = 不動。/ Partial settings update: None leaves the field alone.
#[derive(Debug, Clone, Default)]
pub struct SettingsPatch {
    /// Some(None) 把語言清成 NULL（= 從未選過）。/ Some(None) clears the language.
    pub language: Option<Option<String>>,
    pub theme: Option<String>,
    pub terminal_font_size: Option<i64>,
    pub ui_scale: Option<i64>,
    pub terminal_font: Option<String>,
    pub terminal_scheme: Option<String>,
    pub terminal_bold: Option<String>,
    pub terminal_ligatures: Option<bool>,
    pub desktop_clipboard: Option<String>,
    pub terminal_detach_secs: Option<i64>,
    /// 整份取代（已正規化的 JSON）。/ Replaces the whole map (normalised JSON).
    pub view_modes: Option<String>,
    /// 整份取代（已正規化的 JSON）。/ Replaces the whole object (normalised JSON).
    pub desktop_display: Option<String>,
    pub ssh_alias_prefix: Option<String>,
    pub tapi_color: Option<String>,
    pub tapi_daily: Option<bool>,
    pub tapi_visits: Option<bool>,
    pub shell_history: Option<String>,
    pub push_status_delay: Option<i64>,
}

#[derive(Debug, Clone, FromRow)]
pub struct SocialAccount {
    pub id: i64,
    pub provider: String,
    pub unique_id: String,
    pub user_id: i64,
}

const USER_COLS: &str = "id, password, last_login, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name";

/// 「是人」的條件：通道 token 的身分（`db::machines`）也是 auth_user 的列，但不是人，清單、選人、計數都不算它。
/// `by_id` / `by_username` 不套這個條件（驗證 token 要找得到它）。
/// The "is a person" condition: a tunnel token's identity is an auth_user row too, but not a person, so lists,
/// pickers and counts leave it out. `by_id` / `by_username` do not apply it (resolving a token must find it).
pub const PEOPLE: &str = "id NOT IN (SELECT user_id FROM telepy_machine_identity)";

/// 啟用中的管理員 id（通知用）。/ Ids of active administrators (for notifications).
pub async fn superuser_ids(db: &Db) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT id FROM auth_user WHERE is_superuser = 1 AND is_active = 1").fetch_all(&db.read).await
}

pub async fn count(db: &Db) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM auth_user WHERE {PEOPLE}")).fetch_one(&db.read).await
}

pub async fn by_id(db: &Db, id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM auth_user WHERE id = ?"))
        .bind(id)
        .fetch_optional(&db.read)
        .await
}

/// 以 id 找「人」：機器身分回 None。管理使用者、分享對象、核准人這些「對象必須是人」的地方用這個。
/// A person by id: None for a machine identity. For every place whose target has to be a person (managing users,
/// share targets, approvers).
pub async fn person_by_id(db: &Db, id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM auth_user WHERE id = ? AND {PEOPLE}")).bind(id).fetch_optional(&db.read).await
}

/// 以名稱找人（登入、SSO、SCIM、匯入金鑰）：機器身分找不到。/ A person by name (sign-in, SSO, SCIM, key import): never a machine identity.
pub async fn by_username(db: &Db, username: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM auth_user WHERE username = ? AND {PEOPLE}"))
        .bind(username)
        .fetch_optional(&db.read)
        .await
}

pub async fn all_ordered(db: &Db) -> sqlx::Result<Vec<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM auth_user WHERE {PEOPLE} ORDER BY id"))
        .fetch_all(&db.read)
        .await
}

/// `User.objects.exclude(id__in=...)`，回 (id, username, email)。
/// 除了這些人以外的每個人：(id, username, email, is_active)。/ Everyone but these: (id, username, email, is_active).
pub async fn all_except(db: &Db, exclude: &[i64]) -> sqlx::Result<Vec<(i64, String, String, bool)>> {
    let users: Vec<(i64, String, String, bool)> =
        sqlx::query_as(&format!("SELECT id, username, email, is_active FROM auth_user WHERE {PEOPLE} ORDER BY id")).fetch_all(&db.read).await?;
    Ok(users.into_iter().filter(|(id, _, _, _)| !exclude.contains(id)).collect())
}

pub struct NewUser<'a> {
    pub username: &'a str,
    pub password_hash: &'a str,
    pub email: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
}

/// `User.objects.create_user(...)` + `make_first_user_as_superuser` signal：第一位使用者自動成為
/// superuser/staff。/ Create a user; the first user becomes superuser+staff (Django signal parity).
pub async fn create(db: &Db, new: NewUser<'_>) -> sqlx::Result<User> {
    create_as(db, new, true).await
}

/// 同 [`create`]；`active` 見 [`insert`]。/ As [`create`]; `active` as in [`insert`].
pub async fn create_as(db: &Db, new: NewUser<'_>, active: bool) -> sqlx::Result<User> {
    let mut tx = db.begin_write().await?;
    let (id, _) = insert(&mut tx, &new, active).await?;
    tx.commit().await?;
    by_id(db, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// 在呼叫端的交易裡新增帳號，回傳 (id, 是不是第一位)。`active` = false 是等管理員核准的註冊（`db::registrations::create_account`）：
/// 帳號從第一刻就是停用的，不是先啟用再停用——中間那一步失敗會留下一個繞過核准的可用帳號。第一位使用者不管怎樣都啟用
/// （總得有人是管理員）。
/// Insert an account inside the caller's transaction; returns (id, whether it is the first). `active` = false is a
/// sign-up waiting for an administrator (`db::registrations::create_account`): the account is disabled from its first
/// moment instead of being enabled and then switched off, where a failure in between left a usable account that had
/// skipped approval. The first user is active whatever is asked (somebody has to be the administrator).
pub(crate) async fn insert(tx: &mut sqlx::SqliteConnection, new: &NewUser<'_>, active: bool) -> sqlx::Result<(i64, bool)> {
    let existing: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM auth_user").fetch_one(&mut *tx).await?;
    let first = existing == 0;
    let now = now_db();
    let id = sqlx::query(
        "INSERT INTO auth_user (password, last_login, is_superuser, username, last_name, email, is_staff, is_active, date_joined, first_name) \
         VALUES (?, NULL, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new.password_hash)
    .bind(first)
    .bind(new.username)
    .bind(new.last_name)
    .bind(new.email)
    .bind(first)
    .bind(first || active)
    .bind(&now)
    .bind(new.first_name)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    Ok((id, first))
}

pub async fn touch_last_login(db: &Db, id: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE auth_user SET last_login = ? WHERE id = ?")
        .bind(now_db())
        .bind(id)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// 寫密碼，只能在呼叫端的交易裡：密碼從來不單獨寫，連結與待辦跟它一起（`db::passwords` 的 `redeem_link` /
/// `change_password` / `set_temporary_password`）。
/// Write the password, only inside the caller's transaction: a password is never written by itself, its links and
/// to-do go with it (`db::passwords`: `redeem_link` / `change_password` / `set_temporary_password`).
pub(crate) async fn set_password_on(conn: &mut sqlx::SqliteConnection, id: i64, password_hash: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE auth_user SET password = ? WHERE id = ?").bind(password_hash).bind(id).execute(&mut *conn).await?;
    Ok(())
}

/// 停用中的帳號 id。/ Ids of disabled accounts.
pub async fn inactive_ids(db: &Db) -> sqlx::Result<std::collections::HashSet<i64>> {
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT id FROM auth_user WHERE is_active = 0").fetch_all(&db.read).await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// 別人裡面還有啟用中的管理員：拿掉一位管理員的身分、或停用他的那個 UPDATE 自己要看這一條。先查再寫的話，兩個請求同時來，各自都看到對方還在，
/// 網站就一位都不剩了。
/// Somebody else is an administrator whose account is on: the very UPDATE that takes an administrator's role or switches one off asks for it.
/// Looked up first and written after, two requests at the same moment would each see the other one still there, and the site would be left with none.
pub(crate) const ANOTHER_ADMINISTRATOR: &str = "EXISTS (SELECT 1 FROM auth_user AS other WHERE other.is_superuser = 1 AND other.is_active = 1 AND other.id <> auth_user.id)";

/// 給或拿掉管理員身分之後怎麼樣了。/ What came of giving or taking the administrator role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleWrite {
    Changed,
    AsItWas,
    /// 沒有拿掉：啟用中的管理員只剩這一位。/ Not taken: this is the only administrator left whose account is on.
    LastAdministrator,
}

/// 是不是管理員；跟第一位使用者一樣，superuser 同時是 staff。啟用、停用帳號不在這裡：那會牽動他建的群組，走
/// `access_recheck::{enable, disable}`。
/// Administrator or not; like the first user, a superuser is staff too. Switching an account on or off is not here: the groups
/// they made follow it, so that goes through `access_recheck::{enable, disable}`.
pub async fn set_superuser(db: &Db, id: i64, on: bool) -> sqlx::Result<RoleWrite> {
    let mut tx = db.begin_write().await?;
    let write = set_superuser_on(&mut tx, id, on).await?;
    tx.commit().await?;
    Ok(write)
}

/// [`set_superuser`] 在呼叫端的交易裡：跟它一起成立的另一筆寫入（「這是哪個提供者給的」）用。
/// [`set_superuser`] inside the caller's transaction, for a write that has to hold together with it (the record of which provider gave it).
pub(crate) async fn set_superuser_on(c: &mut sqlx::SqliteConnection, id: i64, on: bool) -> sqlx::Result<RoleWrite> {
    let sql = format!("UPDATE auth_user SET is_superuser = ?1, is_staff = ?1 WHERE id = ?2 AND is_superuser <> ?1 AND (?1 OR NOT is_active OR {ANOTHER_ADMINISTRATOR})");
    let changed = sqlx::query(&sql).bind(on).bind(id).execute(&mut *c).await?.rows_affected() > 0;
    // 沒改到：是本來就那樣，還是不能拿掉。/ Nothing changed: it was so already, or it can't be taken.
    let is: Option<bool> = sqlx::query_scalar("SELECT is_superuser FROM auth_user WHERE id = ?").bind(id).fetch_optional(&mut *c).await?;
    Ok(match is {
        _ if changed => RoleWrite::Changed,
        Some(true) if !on => RoleWrite::LastAdministrator,
        _ => RoleWrite::AsItWas,
    })
}

// ---------------------------------------------------------------- settings

pub async fn settings_for(db: &Db, user_id: i64) -> sqlx::Result<Option<UserSettings>> {
    sqlx::query_as("SELECT id, user_id, language, theme, terminal_font_size, ui_scale, terminal_font, terminal_scheme, terminal_bold, terminal_ligatures, desktop_clipboard, terminal_detach_secs, view_modes, desktop_display, ssh_alias_prefix, tapi_color, tapi_daily, tapi_visits, shell_history, push_status_delay FROM user_management_usersettings WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(&db.read)
        .await
}

/// `UserSettings.for_user()`：沒有就建立。/ get_or_create.
pub async fn settings_get_or_create(db: &Db, user_id: i64) -> sqlx::Result<UserSettings> {
    if let Some(s) = settings_for(db, user_id).await? {
        return Ok(s);
    }
    sqlx::query("INSERT OR IGNORE INTO user_management_usersettings (language, theme, terminal_font_size, ui_scale, terminal_font, terminal_scheme, user_id) VALUES (NULL, 'system', 14, 100, 'hack', 'telepy', ?)")
        .bind(user_id)
        .execute(&db.write)
        .await?;
    settings_for(db, user_id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn settings_update(db: &Db, user_id: i64, patch: SettingsPatch) -> sqlx::Result<UserSettings> {
    let SettingsPatch { language, theme, terminal_font_size, ui_scale, terminal_font, terminal_scheme, terminal_bold, terminal_ligatures, desktop_clipboard, terminal_detach_secs, view_modes, desktop_display, ssh_alias_prefix, tapi_color, tapi_daily, tapi_visits, shell_history, push_status_delay } = patch;
    settings_get_or_create(db, user_id).await?;
    if let Some(lang) = language {
        sqlx::query("UPDATE user_management_usersettings SET language = ? WHERE user_id = ?")
            .bind(lang)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(t) = theme {
        sqlx::query("UPDATE user_management_usersettings SET theme = ? WHERE user_id = ?")
            .bind(t)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(f) = terminal_font_size {
        sqlx::query("UPDATE user_management_usersettings SET terminal_font_size = ? WHERE user_id = ?")
            .bind(f)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(s) = ui_scale {
        sqlx::query("UPDATE user_management_usersettings SET ui_scale = ? WHERE user_id = ?")
            .bind(s)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(f) = terminal_font {
        sqlx::query("UPDATE user_management_usersettings SET terminal_font = ? WHERE user_id = ?")
            .bind(f)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(s) = terminal_scheme {
        sqlx::query("UPDATE user_management_usersettings SET terminal_scheme = ? WHERE user_id = ?")
            .bind(s)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(b) = terminal_bold {
        sqlx::query("UPDATE user_management_usersettings SET terminal_bold = ? WHERE user_id = ?")
            .bind(b)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(l) = terminal_ligatures {
        sqlx::query("UPDATE user_management_usersettings SET terminal_ligatures = ? WHERE user_id = ?")
            .bind(l)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(c) = desktop_clipboard {
        sqlx::query("UPDATE user_management_usersettings SET desktop_clipboard = ? WHERE user_id = ?")
            .bind(c)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(d) = push_status_delay {
        sqlx::query("UPDATE user_management_usersettings SET push_status_delay = ? WHERE user_id = ?")
            .bind(d)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(d) = terminal_detach_secs {
        sqlx::query("UPDATE user_management_usersettings SET terminal_detach_secs = ? WHERE user_id = ?")
            .bind(d)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(v) = view_modes {
        sqlx::query("UPDATE user_management_usersettings SET view_modes = ? WHERE user_id = ?")
            .bind(v)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(d) = desktop_display {
        sqlx::query("UPDATE user_management_usersettings SET desktop_display = ? WHERE user_id = ?")
            .bind(d)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(p) = ssh_alias_prefix {
        sqlx::query("UPDATE user_management_usersettings SET ssh_alias_prefix = ? WHERE user_id = ?")
            .bind(p)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(c) = tapi_color {
        sqlx::query("UPDATE user_management_usersettings SET tapi_color = ? WHERE user_id = ?")
            .bind(c)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(d) = tapi_daily {
        sqlx::query("UPDATE user_management_usersettings SET tapi_daily = ? WHERE user_id = ?")
            .bind(d)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(v) = tapi_visits {
        sqlx::query("UPDATE user_management_usersettings SET tapi_visits = ? WHERE user_id = ?")
            .bind(v)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    if let Some(h) = shell_history {
        sqlx::query("UPDATE user_management_usersettings SET shell_history = ? WHERE user_id = ?")
            .bind(h)
            .bind(user_id)
            .execute(&db.write)
            .await?;
    }
    settings_for(db, user_id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// 這些 id 的帳號名稱（不存在的略過）。/ The usernames of these ids (missing ones are skipped).
pub async fn usernames_for(db: &Db, ids: &[i64]) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    text_for(db, "username", ids).await
}

/// 這些帳號的 email。/ The email addresses of these accounts.
pub async fn emails_for(db: &Db, ids: &[i64]) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    text_for(db, "email", ids).await
}

async fn text_for(db: &Db, column: &str, ids: &[i64]) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("SELECT id, {column} FROM auth_user WHERE id IN ({list})")).fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

/// 啟用中的帳號（id, username），給核准人清單用。/ Active accounts (id, username), for approver pickers.
pub async fn active_brief(db: &Db) -> sqlx::Result<Vec<(i64, String)>> {
    sqlx::query_as(&format!("SELECT id, username FROM auth_user WHERE is_active = 1 AND {PEOPLE} ORDER BY username")).fetch_all(&db.read).await
}

/// 一次載入所有使用者的 language（admin 使用者列表用，避免 N+1）。
pub async fn settings_language_map(db: &Db) -> sqlx::Result<std::collections::HashMap<i64, Option<String>>> {
    let rows: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT user_id, language FROM user_management_usersettings").fetch_all(&db.read).await?;
    Ok(rows.into_iter().collect())
}

// ---------------------------------------------------------------- social accounts

pub async fn social_for(db: &Db, user_id: i64, provider: &str) -> sqlx::Result<Option<SocialAccount>> {
    sqlx::query_as("SELECT id, provider, unique_id, user_id FROM social_account WHERE user_id = ? AND provider = ?")
        .bind(user_id)
        .bind(provider)
        .fetch_optional(&db.read)
        .await
}

/// 這個外部帳號（provider + 它的不變 id，例如 Google 的 `sub`）連到哪個使用者。/ Whom this external account is linked to.
pub async fn social_by_uid(db: &Db, provider: &str, unique_id: &str) -> sqlx::Result<Option<SocialAccount>> {
    sqlx::query_as("SELECT id, provider, unique_id, user_id FROM social_account WHERE provider = ? AND unique_id = ? ORDER BY id LIMIT 1")
        .bind(provider)
        .bind(unique_id)
        .fetch_optional(&db.read)
        .await
}

pub async fn social_create(db: &Db, user_id: i64, provider: &str, unique_id: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, ?, ?)")
        .bind(provider)
        .bind(unique_id)
        .bind(user_id)
        .execute(&db.write)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 給了、拿掉了、本來就那樣，還是最後一位所以沒有拿掉：寫入自己說得出來。停用中的管理員不算數，也隨時可以拿掉。
    /// Given, taken, as it was already, or not taken because they are the last one: the write itself says which. An administrator
    /// whose account is off doesn't count, and can always lose the role.
    #[tokio::test]
    async fn the_administrator_role_never_goes_from_the_last_one() {
        use RoleWrite::{AsItWas, Changed, LastAdministrator};
        let db = Db::open_memory().await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        let mut ids = Vec::new();
        for username in ["ann", "bob", "eve"] {
            ids.push(create_as(&db, NewUser { username, password_hash: "", email: "", first_name: "", last_name: "" }, username != "eve").await.unwrap().id);
        }
        // 第一個帳號一建好就是管理員。/ The first account is an administrator from the start.
        let [ann, bob, eve] = ids[..] else { unreachable!() };
        let steps = [(ann, true, AsItWas), (eve, true, Changed), (ann, false, LastAdministrator), (bob, true, Changed), (ann, false, Changed), (ann, false, AsItWas), (bob, false, LastAdministrator), (eve, false, Changed), (99, false, AsItWas)];
        for (n, (who, on, want)) in steps.into_iter().enumerate() {
            assert_eq!(set_superuser(&db, who, on).await.unwrap(), want, "step {}: {who} {on}", n + 1);
        }
        assert_eq!(superuser_ids(&db).await.unwrap(), [bob]);
    }
}
