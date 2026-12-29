//! 「誰能用哪條通道」存在資料庫裡的樣子：一次讀成一份 [`World`]，改完把不同的地方一次寫回去。
//!
//! 寫這幾張表的只有這裡，而且要拿著 [`AccessTx`]。例外只有：建立新通道時的第一批登入帳號、登記新的登入帳號、刪除整條通道、
//! 通道 token 的身分（`machines.rs`），和 schema 的資料搬移。
//!
//! Who may use which tunnel, as the database keeps it: read into one [`World`] in one go, and what a change makes different
//! written back in one go.
//!
//! Nothing else writes these tables, and writing takes an [`AccessTx`]. The only exceptions: the first login accounts of a
//! new tunnel, registering another login account, deleting a whole tunnel, a tunnel token's identity (`machines.rs`), and
//! the schema's data migrations.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::SqliteConnection;

use super::features::{LABEL, SHARING};
use super::machines::NOT_A_PERSON;
use super::users::ANOTHER_ADMINISTRATOR;
use super::Db;
use crate::access_change::{Account, AccessTx, Change, Group, MemberEdit, Person, Raise, Row, Share, Tunnel, Unfit, World};
use crate::permissions::Permission;
use crate::util::now_db;

const T: &str = "authorized_keys_reverseserverauthorizedkeys";
const U: &str = "authorized_keys_reverseserverusernames";
const S: &str = "tunnels_tunnelsharing";
const A: &str = "tunnels_tunnelsharingallowedusername";
const G: &str = "telepy_group_share";
const GU: &str = "telepy_group_share_username";
const GROUP: &str = "telepy_user_group";
const MEMBER: &str = "telepy_user_group_member";
const R: &str = "telepy_access_request";
/// 登入帳號的編號寫成 JSON 清單的地方：金鑰只裝到哪幾個、申請要哪幾個。
/// Where ids of login accounts are kept as a JSON list: the ones a key goes to, the ones a request asks for.
const LISTS: [(&str, &str); 2] = [("telepy_device_key", "accounts"), (R, "username_ids")];

/// 要讀哪些通道。通道之間互不影響，所以只讀改動碰得到的。
/// Which tunnels to read. Tunnels do not affect each other, so only those a change can reach.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    pub tunnels: BTreeSet<i64>,
    /// 這些群組分享所在的通道。/ The tunnels these group shares are on.
    pub shares: BTreeSet<i64>,
    /// 分享給這些群組的每一條通道。/ Every tunnel shared with these groups.
    pub groups: BTreeSet<i64>,
    /// 分享給這些人建的個人群組的每一條通道。/ Every tunnel shared with a personal group these people made.
    pub makers: BTreeSet<i64>,
    /// 改動點名的人：現在一條都用不了，也要認得他。/ People a change names: known even when they can use none of the tunnels yet.
    pub people: BTreeSet<i64>,
    /// 每一條分享給群組的、或有東西到期了的通道。/ Every tunnel shared with a group, or with something past its end.
    pub everything: bool,
}

impl Scope {
    pub fn tunnel(id: i64) -> Scope {
        Scope { tunnels: [id].into(), ..Scope::default() }
    }

    /// 這些改動碰得到的。/ What these changes can reach.
    pub fn of(changes: &[Change]) -> Scope {
        let mut s = Scope::default();
        for change in changes {
            match change {
                Change::Share { tunnel, person, by, .. } | Change::Grant { tunnel, person, by, .. } => {
                    s.tunnels.insert(*tunnel);
                    s.people.extend([person, by]);
                }
                Change::Edit { tunnel, person, .. } | Change::End { tunnel, person } => {
                    s.tunnels.insert(*tunnel);
                    s.people.insert(*person);
                }
                Change::GroupShare { tunnel, group, by, .. } => {
                    s.tunnels.insert(*tunnel);
                    s.groups.insert(*group);
                    s.people.insert(*by);
                }
                Change::EditGroupShare { share, .. } | Change::EndGroupShare { share } => {
                    s.shares.insert(*share);
                }
                Change::Members { group, edit } => {
                    s.groups.insert(*group);
                    match edit {
                        MemberEdit::Exactly(all) => s.people.extend(all),
                        MemberEdit::Delta { add, remove } => s.people.extend(add.iter().chain(remove)),
                    }
                }
                Change::DeleteGroup { group } => {
                    s.groups.insert(*group);
                }
                Change::RenameAccount { tunnel, .. } | Change::DeleteAccount { tunnel, .. } => {
                    s.tunnels.insert(*tunnel);
                }
                Change::Active { person, .. } => {
                    s.makers.insert(*person);
                    s.people.insert(*person);
                }
            }
        }
        s
    }
}

/// 一串編號，給 `json_each(?)`。/ A list of ids for `json_each(?)`.
fn ids<'a>(of: impl IntoIterator<Item = &'a i64>) -> String {
    let list: Vec<String> = of.into_iter().map(ToString::to_string).collect();
    format!("[{}]", list.join(","))
}

const IN: &str = "IN (SELECT value FROM json_each(?))";

/// 讀出這個範圍。全部在一個讀取交易裡，看到的是同一刻。/ Reads the scope, in one read transaction, so it is all of one moment.
pub async fn load(db: &Db, scope: &Scope) -> sqlx::Result<World> {
    let mut tx = db.read.begin().await?;
    let mut w = World { now: now_db(), ..World::default() };
    let tunnels = ids(&reached(&mut tx, scope, &w.now).await?);

    let rows: Vec<(i64, String, i64, bool, Option<i64>)> =
        sqlx::query_as(&format!("SELECT id, host_friendly_name, user_id, require_step_up, default_username_id FROM {T} WHERE id {IN}")).bind(&tunnels).fetch_all(&mut *tx).await?;
    for (id, name, owner, step_up, default_account) in rows {
        w.tunnels.insert(id, Tunnel { name, owner, step_up, accounts: BTreeMap::new(), default_account });
    }
    let accounts: Vec<(i64, i64, String, i64)> = sqlx::query_as(&format!("SELECT reverse_server_id, id, username, user_id FROM {U} WHERE reverse_server_id {IN}")).bind(&tunnels).fetch_all(&mut *tx).await?;
    for (tunnel, id, name, owner) in accounts {
        if let Some(t) = w.tunnels.get_mut(&tunnel) {
            t.accounts.insert(id, Account { name, owner });
        }
    }
    load_rows(&mut tx, &tunnels, &mut w).await?;
    load_groups(&mut tx, &tunnels, scope, &mut w).await?;

    // 通道 token 的身分不是人；帳號已經不在的也認不得。群組的名單照原樣留著，所以不會因此被改寫。
    // A tunnel token's identity is not a person, and an account that is gone is nobody. Group lists keep them as they are,
    // so nothing rewrites those.
    let mut people = scope.people.clone();
    people.extend(w.tunnels.values().flat_map(|t| t.accounts.values().map(|a| a.owner).chain([t.owner])));
    people.extend(w.rows.iter().flat_map(|((_, person), row)| [*person, row.shared_by]));
    people.extend(w.shares.values().map(|s| s.shared_by));
    people.extend(w.groups.values().flat_map(|g| g.members.iter().copied().chain(g.maker)));
    let found: Vec<(i64, String, bool)> = sqlx::query_as(&format!("SELECT id, username, is_active FROM auth_user WHERE id {IN} AND id NOT IN ({NOT_A_PERSON})")).bind(ids(&people)).fetch_all(&mut *tx).await?;
    w.people = found.into_iter().map(|(id, name, active)| (id, Person { name, active })).collect();
    Ok(w)
}

/// 這個人在這條通道上現在那一筆，到期了但還沒有人收掉的也算進去。給「寫著的那一筆已經到期」的那一小段時間用；其他時候寫著的就是答案，
/// 直接讀那一列。/ What this person holds on this tunnel now, with the ends nobody has settled yet taken into account. For the
/// short while in which the row written down has run out; at any other time that row is the answer, so just read it.
pub async fn row_now(db: &Db, tunnel: i64, person: i64) -> sqlx::Result<Option<Row>> {
    Ok(load(db, &Scope::tunnel(tunnel)).await?.settled().rows.remove(&(tunnel, person)))
}

/// 這個範圍是哪些通道。/ Which tunnels the scope comes to.
async fn reached(c: &mut SqliteConnection, scope: &Scope, now: &str) -> sqlx::Result<BTreeSet<i64>> {
    let mut found = scope.tunnels.clone();
    let shared = format!("SELECT gs.tunnel_id FROM {G} gs LEFT JOIN {GROUP} g ON g.id = gs.group_id WHERE gs.id {IN} OR gs.group_id {IN} OR g.owner_id {IN}");
    let by_group: Vec<i64> = sqlx::query_scalar(&shared).bind(ids(&scope.shares)).bind(ids(&scope.groups)).bind(ids(&scope.makers)).fetch_all(&mut *c).await?;
    found.extend(by_group);
    if scope.everything {
        let due = format!(
            "SELECT tunnel_id FROM {G} UNION SELECT tunnel_id FROM {S} WHERE group_share_id IS NOT NULL OR expires_at <= ?1 OR permission_until <= ?1 \
             UNION SELECT s.tunnel_id FROM {A} a JOIN {S} s ON s.id = a.tunnel_sharing_id WHERE a.expires_at <= ?1"
        );
        let due: Vec<i64> = sqlx::query_scalar(&due).bind(now).fetch_all(&mut *c).await?;
        found.extend(due);
    }
    Ok(found)
}

/// 不認得的權限當成最少的。/ A permission nobody knows counts as the least.
fn level(text: &str) -> Permission {
    Permission::parse(text).unwrap_or(Permission::View)
}

#[derive(sqlx::FromRow)]
struct RowRecord {
    id: i64,
    tunnel_id: i64,
    shared_by_id: i64,
    shared_with_id: i64,
    permission_type: String,
    base_permission: Option<String>,
    permission_until: Option<String>,
    expires_at: Option<String>,
    group_share_id: Option<i64>,
}

async fn load_rows(c: &mut SqliteConnection, tunnels: &str, w: &mut World) -> sqlx::Result<()> {
    let lists: Vec<(i64, i64, Option<String>)> = sqlx::query_as(&format!(
        "SELECT a.tunnel_sharing_id, a.reverse_server_username_id, a.expires_at FROM {A} a JOIN {S} s ON s.id = a.tunnel_sharing_id \
         JOIN {U} u ON u.id = a.reverse_server_username_id AND u.reverse_server_id = s.tunnel_id WHERE s.tunnel_id {IN}"
    ))
    .bind(tunnels)
    .fetch_all(&mut *c)
    .await?;
    let mut accounts: BTreeMap<i64, BTreeMap<i64, Option<String>>> = BTreeMap::new();
    for (row, account, until) in lists {
        accounts.entry(row).or_default().insert(account, until);
    }
    let rows: Vec<RowRecord> = sqlx::query_as(&format!(
        "SELECT id, tunnel_id, shared_by_id, shared_with_id, permission_type, base_permission, permission_until, expires_at, group_share_id \
         FROM {S} WHERE tunnel_id {IN} AND shared_with_id NOT IN ({NOT_A_PERSON})"
    ))
    .bind(tunnels)
    .fetch_all(&mut *c)
    .await?;
    for r in rows {
        let now = level(&r.permission_type);
        let (level, raise) = match (r.base_permission, r.permission_until) {
            (Some(base), Some(until)) => (level(&base), Some(Raise { level: now, until })),
            _ => (now, None),
        };
        let accounts = accounts.remove(&r.id).unwrap_or_default();
        let row = Row { id: Some(r.id), shared_by: r.shared_by_id, group_share: r.group_share_id, level, raise, accounts, expires_at: r.expires_at };
        w.rows.insert((r.tunnel_id, r.shared_with_id), row);
    }
    Ok(())
}

/// 一筆群組分享：編號、通道、群組、誰分享的、權限、期限。/ One group share: id, tunnel, group, who shared it, permission, end.
type ShareRow = (i64, i64, i64, Option<i64>, String, Option<String>);

/// 這幾條通道分享給的群組，加上改動點名的；角色永遠不算。/ The groups these tunnels are shared with, plus those a change names; never a role.
async fn load_groups(c: &mut SqliteConnection, tunnels: &str, scope: &Scope, w: &mut World) -> sqlx::Result<()> {
    let shares: Vec<ShareRow> = sqlx::query_as(&format!(
        "SELECT gs.id, gs.tunnel_id, gs.group_id, gs.shared_by_id, gs.permission_type, gs.expires_at FROM {G} gs JOIN {GROUP} g ON g.id = gs.group_id AND {SHARING} WHERE gs.tunnel_id {IN}"
    ))
    .bind(tunnels)
    .fetch_all(&mut *c)
    .await?;
    for (id, tunnel, group, shared_by, permission, expires_at) in shares {
        // 舊資料沒寫是誰分享的：當成擁有者。/ Old data does not say who shared it: the owner, then.
        let Some(owner) = w.tunnels.get(&tunnel).map(|t| t.owner) else { continue };
        w.shares.insert(id, Share { tunnel, group, shared_by: shared_by.unwrap_or(owner), level: level(&permission), accounts: BTreeSet::new(), expires_at });
    }
    let accounts: Vec<(i64, i64)> = sqlx::query_as(&format!(
        "SELECT gu.group_share_id, gu.username_id FROM {GU} gu JOIN {G} gs ON gs.id = gu.group_share_id JOIN {U} u ON u.id = gu.username_id AND u.reverse_server_id = gs.tunnel_id WHERE gs.tunnel_id {IN}"
    ))
    .bind(tunnels)
    .fetch_all(&mut *c)
    .await?;
    for (share, account) in accounts {
        if let Some(s) = w.shares.get_mut(&share) {
            s.accounts.insert(account);
        }
    }
    let named = ids(scope.groups.iter().chain(w.shares.values().map(|s| &s.group)));
    let groups: Vec<(i64, String, Option<i64>)> = sqlx::query_as(&format!("SELECT g.id, {LABEL}, g.owner_id FROM {GROUP} g WHERE g.id {IN} AND {SHARING}")).bind(&named).fetch_all(&mut *c).await?;
    for (id, label, maker) in groups {
        w.groups.insert(id, Group { label, maker, members: BTreeSet::new() });
    }
    let members: Vec<(i64, i64)> = sqlx::query_as(&format!("SELECT group_id, user_id FROM {MEMBER} WHERE group_id {IN}")).bind(&named).fetch_all(&mut *c).await?;
    for (group, person) in members {
        if let Some(g) = w.groups.get_mut(&group) {
            g.members.insert(person);
        }
    }
    Ok(())
}

/// `since` 之後最早的一個期限：分享、群組分享、暫時的帳號與暫時提高的權限。
/// The earliest end after `since`: of a share, a group share, a temporary account or a temporary raise.
pub async fn next_end(db: &Db, since: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(&format!(
        "SELECT MIN(at) FROM (SELECT MIN(expires_at) AS at FROM {S} WHERE expires_at > ?1 UNION ALL SELECT MIN(permission_until) FROM {S} WHERE permission_until > ?1 \
         UNION ALL SELECT MIN(expires_at) FROM {A} WHERE expires_at > ?1 UNION ALL SELECT MIN(expires_at) FROM {G} WHERE expires_at > ?1)"
    ))
    .bind(since)
    .fetch_one(&db.read)
    .await
}

#[derive(Debug)]
pub enum WriteError {
    /// 寫的時候才看得到套不上去：申請已經有人決定了、要停用的是最後一位管理員。/ It turned out not to fit when it was written: somebody already decided the
    /// request, or the one to be switched off is the last administrator.
    Unfit(Unfit),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for WriteError {
    fn from(e: sqlx::Error) -> Self {
        WriteError::Db(e)
    }
}

/// 把 `before` 到 `after` 不同的地方寫進去，回寫完的樣子（新的分享和群組分享有了真的編號）。沒提交就什麼都沒寫。
/// Writes what differs between `before` and `after`, and returns how it stands once written (new shares and group shares
/// have their real ids). Nothing is written until the transaction is committed.
pub async fn write(tx: &mut AccessTx, before: &World, after: &World) -> Result<World, WriteError> {
    let c = tx.conn();
    let mut out = after.clone();
    for (request, d) in after.decided.iter().filter(|(id, _)| !before.decided.contains_key(id)) {
        let decided = sqlx::query(&format!("UPDATE {R} SET status = 'approved', decided_by_id = ?, decided_at = ?, ends_at = ? WHERE id = ? AND status = 'pending'"))
            .bind(d.by)
            .bind(&after.now)
            .bind(&d.ends_at)
            .bind(request)
            .execute(&mut *c)
            .await?;
        if decided.rows_affected() == 0 {
            return Err(WriteError::Unfit(Unfit::NotWaiting));
        }
    }
    write_accounts(c, before, after).await?;
    write_shares(c, before, &mut out).await?;
    write_rows(c, before, &mut out).await?;
    drop_accounts(c, before, after).await?;
    write_groups(c, before, after).await?;
    for (id, person) in &after.people {
        if before.people.get(id).is_some_and(|p| p.active != person.active) {
            switch(c, *id, person.active).await?;
        }
    }
    Ok(out)
}

/// 啟用、停用一個帳號；網站一定留著一位登入得了的管理員。/ Switches an account on or off; the site always keeps an administrator who can sign in.
async fn switch(c: &mut SqliteConnection, person: i64, on: bool) -> Result<(), WriteError> {
    let sql = format!("UPDATE auth_user SET is_active = ?1 WHERE id = ?2 AND (?1 OR NOT is_superuser OR {ANOTHER_ADMINISTRATOR})");
    if sqlx::query(&sql).bind(on).bind(person).execute(&mut *c).await?.rows_affected() > 0 {
        return Ok(());
    }
    let there: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM auth_user WHERE id = ?)").bind(person).fetch_one(&mut *c).await?;
    Err(WriteError::Unfit(if there { Unfit::LastAdministrator } else { Unfit::NoPerson }))
}

/// 登入帳號改名、換人登記。/ Login accounts renamed, or registered to someone else now.
async fn write_accounts(c: &mut SqliteConnection, before: &World, after: &World) -> sqlx::Result<()> {
    for (tunnel, t) in &after.tunnels {
        let had = before.tunnels.get(tunnel).map(|t| &t.accounts);
        for (id, account) in &t.accounts {
            if had.and_then(|h| h.get(id)) != Some(account) {
                sqlx::query(&format!("UPDATE {U} SET username = ?, user_id = ?, updated_at = ? WHERE id = ?")).bind(&account.name).bind(account.owner).bind(&after.now).bind(id).execute(&mut *c).await?;
            }
        }
    }
    Ok(())
}

/// 名單和分享都寫好之後，拿掉不在了的登入帳號。/ Removes the login accounts that are gone, once the lists and shares are written.
async fn drop_accounts(c: &mut SqliteConnection, before: &World, after: &World) -> sqlx::Result<()> {
    for (tunnel, t) in &before.tunnels {
        let Some(now) = after.tunnels.get(tunnel) else { continue };
        if t.default_account != now.default_account {
            sqlx::query(&format!("UPDATE {T} SET default_username_id = ? WHERE id = ?")).bind(now.default_account).bind(tunnel).execute(&mut *c).await?;
        }
        for (id, gone) in t.accounts.iter().filter(|(id, _)| !now.accounts.contains_key(id)) {
            // 名稱一樣的，在裝置上就是同一個帳號：還有一個的話，別的地方寫著的編號改成那一個的。
            // The same name is the same account on the device: while there is another one, ids written down elsewhere become its.
            if let Some((same, _)) = now.accounts.iter().find(|(_, a)| a.name == gone.name) {
                for (table, list) in LISTS {
                    let sql = format!(
                        "UPDATE {table} SET {list} = (SELECT json_group_array(id) FROM (SELECT iif(value = ?1, ?2, value) AS id FROM json_each({list}) GROUP BY 1 ORDER BY MIN(key))) \
                         WHERE tunnel_id = ?3 AND CASE WHEN json_valid({list}) THEN ?1 IN (SELECT value FROM json_each({list})) END"
                    );
                    sqlx::query(&sql).bind(id).bind(same).bind(tunnel).execute(&mut *c).await?;
                }
            }
            for sql in [format!("DELETE FROM {A} WHERE reverse_server_username_id = ?"), format!("DELETE FROM {GU} WHERE username_id = ?"), format!("DELETE FROM {U} WHERE id = ?")] {
                sqlx::query(&sql).bind(id).execute(&mut *c).await?;
            }
        }
    }
    Ok(())
}

/// 群組分享；新的寫進去之後，`out` 裡指著它的都換成真的編號。/ Group shares; once a new one is in, whatever points at it in `out` gets its real id.
async fn write_shares(c: &mut SqliteConnection, before: &World, out: &mut World) -> sqlx::Result<()> {
    for id in before.shares.keys().filter(|id| !out.shares.contains_key(id)) {
        for sql in [format!("DELETE FROM {GU} WHERE group_share_id = ?"), format!("DELETE FROM {G} WHERE id = ?")] {
            sqlx::query(&sql).bind(id).execute(&mut *c).await?;
        }
    }
    let mut made = BTreeMap::new();
    for (id, share) in &out.shares {
        let was = before.shares.get(id);
        let real = match was {
            Some(was) => {
                if (was.level, &was.expires_at) != (share.level, &share.expires_at) {
                    sqlx::query(&format!("UPDATE {G} SET permission_type = ?, expires_at = ?, updated_at = ? WHERE id = ?")).bind(share.level.as_str()).bind(&share.expires_at).bind(&out.now).bind(id).execute(&mut *c).await?;
                }
                *id
            }
            None => sqlx::query(&format!("INSERT INTO {G} (tunnel_id, group_id, shared_by_id, permission_type, expires_at, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)"))
                .bind(share.tunnel)
                .bind(share.group)
                .bind(share.shared_by)
                .bind(share.level.as_str())
                .bind(&share.expires_at)
                .bind(&out.now)
                .bind(&out.now)
                .execute(&mut *c)
                .await?
                .last_insert_rowid(),
        };
        let had = was.map(|w| w.accounts.clone()).unwrap_or_default();
        for gone in had.difference(&share.accounts) {
            sqlx::query(&format!("DELETE FROM {GU} WHERE group_share_id = ? AND username_id = ?")).bind(real).bind(gone).execute(&mut *c).await?;
        }
        for new in share.accounts.difference(&had) {
            sqlx::query(&format!("INSERT INTO {GU} (group_share_id, username_id) VALUES (?, ?)")).bind(real).bind(new).execute(&mut *c).await?;
        }
        made.insert(*id, real);
    }
    let real = |id: i64| made.get(&id).copied().unwrap_or(id);
    out.shares = std::mem::take(&mut out.shares).into_iter().map(|(id, s)| (real(id), s)).collect();
    for row in out.rows.values_mut() {
        row.group_share = row.group_share.map(real);
    }
    Ok(())
}

/// 每個人的分享與他能用的帳號；新的有了真的編號。/ Everyone's shares and the accounts on them; new ones get their real ids.
async fn write_rows(c: &mut SqliteConnection, before: &World, out: &mut World) -> sqlx::Result<()> {
    // 先刪：一個人在一條通道上只能有一筆，換成新的一筆時舊的要先走。/ Deletions first: a person can hold one row per
    // tunnel, so where a new one takes its place the old one has to be gone.
    for (key, was) in &before.rows {
        if out.rows.get(key).and_then(|r| r.id) != was.id {
            for sql in [format!("DELETE FROM {A} WHERE tunnel_sharing_id = ?"), format!("DELETE FROM {S} WHERE id = ?")] {
                sqlx::query(&sql).bind(was.id).execute(&mut *c).await?;
            }
        }
        if !out.rows.contains_key(key) {
            forget(c, *key, &out.now).await?;
        }
    }
    for ((tunnel, person), row) in &mut out.rows {
        let was = before.rows.get(&(*tunnel, *person)).filter(|was| was.id == row.id);
        let id = match row.id {
            Some(id) => id,
            None => sqlx::query(&format!("INSERT INTO {S} (tunnel_id, shared_with_id, shared_by_id, permission_type, shared_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)"))
                .bind(*tunnel)
                .bind(*person)
                .bind(row.shared_by)
                .bind(row.level.as_str())
                .bind(&out.now)
                .bind(&out.now)
                .execute(&mut *c)
                .await?
                .last_insert_rowid(),
        };
        row.id = Some(id);
        let none = BTreeMap::new();
        let had = was.map_or(&none, |w| &w.accounts);
        if was.is_none_or(|was| Row { accounts: BTreeMap::new(), ..was.clone() } != Row { accounts: BTreeMap::new(), ..row.clone() }) {
            sqlx::query(&format!("UPDATE {S} SET shared_by_id = ?, permission_type = ?, base_permission = ?, permission_until = ?, expires_at = ?, group_share_id = ?, updated_at = ? WHERE id = ?"))
                .bind(row.shared_by)
                .bind(row.level_now().as_str())
                .bind(row.raise.as_ref().map(|_| row.level.as_str()))
                .bind(row.raise.as_ref().map(|r| &r.until))
                .bind(&row.expires_at)
                .bind(row.group_share)
                .bind(&out.now)
                .bind(id)
                .execute(&mut *c)
                .await?;
        }
        for gone in had.keys().filter(|a| !row.accounts.contains_key(a)) {
            sqlx::query(&format!("DELETE FROM {A} WHERE tunnel_sharing_id = ? AND reverse_server_username_id = ?")).bind(id).bind(gone).execute(&mut *c).await?;
        }
        for (account, until) in row.accounts.iter().filter(|(a, until)| had.get(a) != Some(until)) {
            sqlx::query(&format!(
                "INSERT INTO {A} (tunnel_sharing_id, reverse_server_username_id, expires_at) VALUES (?, ?, ?) \
                 ON CONFLICT (tunnel_sharing_id, reverse_server_username_id) DO UPDATE SET expires_at = excluded.expires_at"
            ))
            .bind(id)
            .bind(account)
            .bind(until)
            .execute(&mut *c)
            .await?;
        }
    }
    Ok(())
}

/// 再也看不到這條通道的人：他的釘選、放上這台裝置的金鑰、他的分組、他的金鑰群組對它的授予、等待中的申請一起走。
/// Someone who no longer sees the tunnel: their pin, their keys listed for the device, their grouping of it, their key
/// groups' grants to it and their waiting requests go with the share.
async fn forget(c: &mut SqliteConnection, (tunnel, person): (i64, i64), now: &str) -> sqlx::Result<()> {
    for sql in [
        "DELETE FROM telepy_tunnel_pin WHERE tunnel_id = ? AND user_id = ?",
        "DELETE FROM telepy_device_key WHERE tunnel_id = ? AND user_id = ?",
        "DELETE FROM telepy_tunnel_group_member WHERE tunnel_id = ? AND user_id = ?",
        "DELETE FROM telepy_key_group_grant WHERE tunnel_id = ? AND key_group_id IN (SELECT id FROM telepy_key_group WHERE user_id = ?)",
    ] {
        sqlx::query(sql).bind(tunnel).bind(person).execute(&mut *c).await?;
    }
    sqlx::query(&format!("UPDATE {R} SET status = 'cancelled', decided_at = ? WHERE tunnel_id = ? AND requester_id = ? AND status = 'pending'")).bind(now).bind(tunnel).bind(person).execute(&mut *c).await?;
    Ok(())
}

/// 群組的成員，和刪掉的群組。/ Group members, and groups that are gone.
async fn write_groups(c: &mut SqliteConnection, before: &World, after: &World) -> sqlx::Result<()> {
    for (id, was) in &before.groups {
        let Some(now) = after.groups.get(id) else {
            // 分享給它的已經在上面拿掉了；這裡再清一次，免得留下指著不在的通道的。
            // What was shared with it is already gone above; swept once more for any that point at a tunnel that is gone.
            for sql in [
                format!("DELETE FROM {GU} WHERE group_share_id IN (SELECT id FROM {G} WHERE group_id = ?)"),
                format!("DELETE FROM {G} WHERE group_id = ?"),
                format!("DELETE FROM {MEMBER} WHERE group_id = ?"),
                "DELETE FROM telepy_feature_grant WHERE subject_kind = 'group' AND subject_id = ?".to_string(),
                format!("DELETE FROM {GROUP} WHERE id = ?"),
            ] {
                sqlx::query(&sql).bind(id).execute(&mut *c).await?;
            }
            continue;
        };
        for gone in was.members.difference(&now.members) {
            sqlx::query(&format!("DELETE FROM {MEMBER} WHERE group_id = ? AND user_id = ?")).bind(id).bind(gone).execute(&mut *c).await?;
        }
        for new in now.members.difference(&was.members) {
            sqlx::query(&format!("INSERT INTO {MEMBER} (group_id, user_id) VALUES (?, ?)")).bind(id).bind(new).execute(&mut *c).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_change::rule_tests::{busy, changes_that_give, changes_that_take};
    use crate::access_change::samples::*;
    use crate::access_change::lines;
    use crate::permissions::Permission::{Admin, Edit, View};

    const BOX: i64 = 11;

    async fn db() -> Db {
        let db = Db::open_memory().await.unwrap();
        crate::db::schema::ensure_schema(&db.write).await.unwrap();
        db
    }
    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(&db.write).await.unwrap();
    }

    /// 清空，再把一份 [`World`] 原樣放進去；另外有一個還沒決定的存取申請（7）。
    /// Empties the tables and puts a [`World`] in as it is, plus one access request nobody decided yet (7).
    async fn store(db: &Db, w: &World) {
        let text = |t: &Option<String>| t.as_ref().map_or("NULL".to_string(), |t| format!("'{t}'"));
        let id = |id: Option<i64>| id.map_or("NULL".to_string(), |id| id.to_string());
        let mut put: Vec<(&str, &str, Vec<String>)> = vec![
            ("auth_user", "id, username, is_active, password, is_superuser, last_name, email, is_staff, date_joined, first_name", vec![]),
            (T, "id, host_friendly_name, user_id, require_step_up, default_username_id, key, reverse_port, created_at, updated_at", vec![]),
            (U, "id, username, reverse_server_id, user_id, created_at, updated_at", vec![]),
            (GROUP, "id, name, owner_id, display_name, purpose, created_at", vec![]),
            (MEMBER, "group_id, user_id", vec![]),
            (G, "id, tunnel_id, group_id, shared_by_id, permission_type, expires_at, created_at, updated_at", vec![]),
            (GU, "group_share_id, username_id", vec![]),
            (S, "id, tunnel_id, shared_with_id, shared_by_id, permission_type, base_permission, permission_until, expires_at, group_share_id, shared_at, updated_at", vec![]),
            (A, "tunnel_sharing_id, reverse_server_username_id, expires_at", vec![]),
            (R, "id, tunnel_id, requester_id, username_ids, duration_secs, reason, status, created_at", vec![format!("7, {NAS}, {BOB}, '[]', 3600, '', 'pending', ''")]),
        ];
        let [people, tunnels, accounts, groups, members, shares, share_accounts, rows, lists, _] = &mut put[..] else { unreachable!() };
        people.2 = w.people.iter().map(|(id, p)| format!("{id}, '{}', {}, '', 0, '', '', 0, '', ''", p.name, p.active)).collect();
        for (t, tunnel) in &w.tunnels {
            tunnels.2.push(format!("{t}, '{}', {}, {}, {}, 'k{t}', {t}, '', ''", tunnel.name, tunnel.owner, tunnel.step_up, id(tunnel.default_account)));
            accounts.2.extend(tunnel.accounts.iter().map(|(a, account)| format!("{a}, '{}', {t}, {}, '', ''", account.name, account.owner)));
        }
        for (g, group) in &w.groups {
            groups.2.push(format!("{g}, 'group:{g}', {}, '{}', 'group', ''", id(group.maker), group.label));
            members.2.extend(group.members.iter().map(|m| format!("{g}, {m}")));
        }
        for (s, share) in &w.shares {
            shares.2.push(format!("{s}, {}, {}, {}, '{}', {}, '', ''", share.tunnel, share.group, share.shared_by, share.level.as_str(), text(&share.expires_at)));
            share_accounts.2.extend(share.accounts.iter().map(|a| format!("{s}, {a}")));
        }
        for ((tunnel, person), r) in &w.rows {
            let row = r.id.unwrap();
            let base = r.raise.as_ref().map(|_| r.level.as_str().to_string());
            let until = r.raise.as_ref().map(|x| x.until.clone());
            let level = r.raise.as_ref().map_or(r.level, |x| x.level).as_str();
            rows.2.push(format!("{row}, {tunnel}, {person}, {}, '{level}', {}, {}, {}, {}, '', ''", r.shared_by, text(&base), text(&until), text(&r.expires_at), id(r.group_share)));
            lists.2.extend(r.accounts.iter().map(|(a, until)| format!("{row}, {a}, {}", text(until))));
        }
        let mut sql = vec!["BEGIN".to_string(), "DELETE FROM telepy_machine_identity".to_string()];
        sql.extend(put.iter().rev().map(|(table, ..)| format!("DELETE FROM {table}")));
        sql.extend(put.iter().filter(|(_, _, rows)| !rows.is_empty()).map(|(table, columns, rows)| format!("INSERT INTO {table} ({columns}) VALUES ({})", rows.join("), ("))));
        sql.push("COMMIT".to_string());
        sqlx::raw_sql(&sql.join(";
")).execute(&db.write).await.unwrap();
    }

    /// 兩條通道和每一個群組。/ Both tunnels and every group.
    fn all() -> Scope {
        Scope { tunnels: [NAS, BOX].into(), groups: [OPS, NIGHT, DAY, LEADS].into(), ..Scope::default() }
    }
    async fn read(db: &Db, scope: &Scope) -> World {
        World { now: NOW.into(), ..load(db, scope).await.unwrap() }
    }
    /// 存在資料庫裡的那些：不含時刻、誰是誰、剛核可的申請。/ What the database keeps: not the moment, who is who, or the requests just approved.
    fn kept(w: &World) -> World {
        World { now: String::new(), people: BTreeMap::new(), decided: BTreeMap::new(), ..w.clone() }
    }
    async fn change(db: &Db, before: &World, after: &World) -> Result<World, WriteError> {
        let mut tx = AccessTx::for_tests(db).await;
        let done = write(&mut tx, before, after).await?;
        tx.done().await;
        Ok(done)
    }

    #[tokio::test]
    async fn what_is_stored_is_what_is_read() {
        let db = db().await;
        for (name, w) in samples().into_iter().chain([("busy", busy())]) {
            store(&db, &w).await;
            let read = read(&db, &all()).await;
            assert_eq!(kept(&read), kept(&w), "{name}");
            let reached: BTreeSet<i64> = w.rows.keys().map(|(_, p)| *p).chain(w.groups.values().flat_map(|g| g.members.iter().copied().chain(g.maker))).chain([ROOT]).collect();
            assert_eq!(read.people, w.people.into_iter().filter(|(p, _)| reached.contains(p)).collect(), "{name}");
        }
    }

    #[tokio::test]
    async fn rows_that_do_not_belong_are_not_read() {
        let db = db().await;
        let mut w = nas().with_ops(View, &[PI], &[BOB]).with_row(DAVE, own(View, &[PI])).stored();
        w.tunnels.insert(BOX, Tunnel { name: "box".into(), owner: ALICE, step_up: false, accounts: [(121, Account { name: "pi".into(), owner: ALICE })].into(), default_account: None });
        store(&db, &w).await;
        for sql in [
            // 通道 token 的身分（erin）：在群組裡，還有一筆指著它的分享。/ A tunnel token's identity (erin): in the group, and with a share pointing at it.
            format!("INSERT INTO telepy_machine_identity (user_id, tunnel_id, account, created_at) VALUES ({ERIN}, {NAS}, 'pi', '')"),
            format!("INSERT INTO {S} (id, tunnel_id, shared_with_id, shared_by_id, shared_at, updated_at, permission_type) VALUES (900, {NAS}, {ERIN}, {ROOT}, '', '', 'admin')"),
            format!("INSERT INTO {MEMBER} (group_id, user_id) VALUES ({OPS}, {ERIN}), ({OPS}, 999)"),
            // 別條通道的登入帳號，和已經不在的。/ Another tunnel's login account, and one that is gone.
            format!("INSERT INTO {A} (tunnel_sharing_id, reverse_server_username_id) VALUES ({}, 121)", 50 + DAVE),
            format!("INSERT INTO {GU} (group_share_id, username_id) VALUES ({OPS_SHARE}, 121), ({OPS_SHARE}, 777)"),
            // 分享給角色、分享給不在的群組。/ Shared with a role, and with a group that is gone.
            format!("INSERT INTO {GROUP} (id, name, created_at, purpose) VALUES (88, 'staff', '', 'role')"),
            format!("INSERT INTO {G} (id, tunnel_id, group_id, permission_type, created_at, updated_at) VALUES (900, {NAS}, 88, 'admin', '', ''), (901, {NAS}, 89, 'admin', '', '')"),
            // 沒寫是誰分享的（舊資料）、看不懂的權限、只有一半的暫時提高。
            // Nobody recorded as sharing it (old data), a permission nobody knows, half a raise.
            format!("UPDATE {G} SET shared_by_id = NULL WHERE id = {OPS_SHARE}"),
            format!("UPDATE {S} SET permission_type = 'owner', base_permission = 'edit' WHERE id = {}", 50 + DAVE),
        ] {
            exec(&db, &sql).await;
        }
        w.groups.get_mut(&OPS).unwrap().members.extend([ERIN, 999]);
        let read = read(&db, &all()).await;
        assert_eq!(kept(&read), kept(&w));
        assert_eq!(read.people.keys().copied().collect::<Vec<_>>(), vec![ROOT, ALICE, BOB, DAVE], "no identities, nobody who is gone");
        assert_eq!(read.settled().rows, read.rows, "and what settles from it is what is there");
    }

    #[tokio::test]
    async fn what_is_written_is_what_was_worked_out() {
        // 分四份、各用一個資料庫一起跑。/ In four parts at once, each with a database of its own.
        let states: Vec<(&'static str, World)> = samples().into_iter().chain([("busy", busy())]).collect();
        let counts = futures::future::join_all((0..4).map(|part| every_change_on(states.iter().skip(part).step_by(4)))).await;
        let (done, unfit) = counts.into_iter().fold((0, 0), |(a, b), (c, d)| (a + c, b + d));
        assert!(done > 200 && done > unfit, "{done} written, {unfit} did not fit");
    }

    /// 每個樣子、每一種改動各做一次；回寫了幾個、幾個套不上去。/ Every kind of change on each state; how many were written and how many did not fit.
    async fn every_change_on(states: impl Iterator<Item = &(&'static str, World)>) -> (usize, usize) {
        let db = db().await;
        let changes: Vec<(&str, Vec<Change>)> = changes_that_give().into_iter().chain(changes_that_take()).map(|(what, c)| (what, vec![c])).chain([("nothing but time", vec![])]).collect();
        let named = Scope { people: changes.iter().flat_map(|(_, c)| Scope::of(c).people).collect(), ..all() };
        // 除了編號以外的樣子：群組給的那一筆，寫的是哪個群組。/ Everything but the ids: a row a group gives names the group.
        let apart_from_ids = |w: &World| {
            let mut w = kept(w);
            let shares = std::mem::take(&mut w.shares);
            w.rows.values_mut().for_each(|r| (r.id, r.group_share) = (None, r.group_share.map(|g| shares[&g].group)));
            (w, shares.into_values().collect::<Vec<_>>())
        };
        let (mut done, mut unfit) = (0, 0);
        for (name, w) in states {
            store(&db, w).await;
            let stored = read(&db, &named).await;
            for (what, change_) in &changes {
                for now in if change_.is_empty() { vec![NOW, NOON, EVENING, NEXT_WEEK] } else { vec![NOW] } {
                    let before = World { now: now.into(), ..stored.clone() };
                    let Ok(after) = before.apply(change_) else {
                        unfit += 1;
                        continue;
                    };
                    let written = change(&db, &before, &after).await.unwrap();
                    let read = read(&db, &all()).await;
                    assert_eq!(kept(&read), kept(&written), "{name}: {what} at {now}");
                    assert_eq!(apart_from_ids(&written), apart_from_ids(&after), "{name}: {what} at {now}");
                    assert!(read.people.iter().all(|(id, p)| after.people.get(id) == Some(p)), "{name}: {what}: who is switched on");
                    store(&db, w).await;
                    done += 1;
                }
            }
        }
        (done, unfit)
    }

    #[tokio::test]
    async fn an_approval_is_recorded_with_who_gave_it_and_until_when() {
        let db = db().await;
        store(&db, &busy()).await;
        let before = read(&db, &all()).await;
        let grant = Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ALICE, level: None, accounts: [SU].into(), until: NOON.into() };
        change(&db, &before, &before.apply(&[grant.clone()]).unwrap()).await.unwrap();
        let row: (String, i64, String, String) = sqlx::query_as(&format!("SELECT status, decided_by_id, decided_at, ends_at FROM {R} WHERE id = 7")).fetch_one(&db.read).await.unwrap();
        assert_eq!(row, ("approved".into(), ALICE, NOW.into(), NOON.into()));
        // 已經決定過的：什麼都不寫。/ One already decided: nothing is written.
        store(&db, &busy()).await;
        exec(&db, &format!("UPDATE {R} SET status = 'denied' WHERE id = 7")).await;
        let refused = change(&db, &before, &before.apply(&[grant]).unwrap()).await;
        assert!(matches!(refused, Err(WriteError::Unfit(Unfit::NotWaiting))), "{refused:?}");
        assert_eq!(kept(&read(&db, &all()).await), kept(&before));
    }

    /// 最後一位登入得了的管理員停用不了：帳號停用著的那一位不算數。同一次的別的改動也不算。
    /// The last administrator who can sign in can't be switched off (one whose account is off doesn't count), and nothing else of that change is done either.
    #[tokio::test]
    async fn the_last_administrator_is_never_switched_off() {
        let db = db().await;
        store(&db, &busy()).await;
        exec(&db, &format!("UPDATE auth_user SET is_superuser = id IN ({ALICE}, {BOB})")).await;
        let off = async |people: &[i64]| {
            let changes: Vec<Change> = people.iter().map(|person| Change::Active { person: *person, on: false }).collect();
            let before = read(&db, &Scope::of(&changes)).await;
            change(&db, &before, &before.apply(&changes).unwrap()).await.map(drop)
        };
        off(&[ALICE]).await.unwrap();
        for people in [vec![BOB], vec![CAROL, BOB]] {
            let refused = off(&people).await;
            assert!(matches!(refused, Err(WriteError::Unfit(Unfit::LastAdministrator))), "{people:?}: {refused:?}");
        }
        let on: Vec<i64> = sqlx::query_scalar(&format!("SELECT id FROM auth_user WHERE is_active = 1 AND id IN ({ALICE}, {BOB}, {CAROL}) ORDER BY id")).fetch_all(&db.read).await.unwrap();
        assert_eq!(on, [BOB, CAROL]);
        off(&[CAROL]).await.unwrap();
    }

    #[tokio::test]
    async fn what_hung_on_a_share_goes_with_it() {
        // (放一筆, 還剩幾筆)：釘選、放上裝置的金鑰、分組、金鑰群組的授予、等待中的申請。
        // (put one in, how many are left): a pin, a key listed for the device, a grouping, a key group's grant, a waiting request.
        let things = [
            ("INSERT INTO telepy_tunnel_pin (user_id, tunnel_id, created_at) VALUES (@p, @t, '')", "telepy_tunnel_pin WHERE user_id = @p AND tunnel_id = @t"),
            ("INSERT INTO telepy_device_key (tunnel_id, user_key_id, user_id, added_by_id, created_at) VALUES (@t, @p, @p, @p, '')", "telepy_device_key WHERE user_id = @p AND tunnel_id = @t"),
            ("INSERT INTO telepy_tunnel_group_member (user_id, tunnel_id, group_id, created_at) VALUES (@p, @t, 1, '')", "telepy_tunnel_group_member WHERE user_id = @p AND tunnel_id = @t"),
            ("INSERT INTO telepy_key_group_grant (key_group_id, tunnel_id, created_at) VALUES (@p, @t, '')", "telepy_key_group_grant WHERE key_group_id = @p AND tunnel_id = @t"),
            (
                "INSERT INTO telepy_access_request (tunnel_id, requester_id, username_ids, duration_secs, reason, status, created_at) VALUES (@t, @p, '[]', 60, '', 'pending', '')",
                "telepy_access_request WHERE requester_id = @p AND tunnel_id = @t AND status = 'pending'",
            ),
        ];
        let fill = |sql: &str, person: i64, tunnel: i64| sql.replace("@p", &person.to_string()).replace("@t", &tunnel.to_string());
        // bob 沒有自己的設定還有 ops 給的；carol 就什麼都沒有了。/ Without a share of their own bob still has what ops gives; carol has nothing.
        let w = nas().with_row(BOB, own(View, &[PI])).with_row(CAROL, own(View, &[PI])).with_ops(View, &[PI], &[BOB]).stored();
        let db = db().await;
        store(&db, &w).await;
        exec(&db, &format!("DELETE FROM {R}")).await;
        for person in [BOB, CAROL] {
            exec(&db, &format!("INSERT INTO telepy_key_group (id, user_id, name, created_at) VALUES ({person}, {person}, 'keys', '')")).await;
            for tunnel in [NAS, BOX] {
                for (put, _) in things {
                    exec(&db, &fill(put, person, tunnel)).await;
                }
            }
        }
        let before = read(&db, &all()).await;
        let both = [BOB, CAROL].map(|person| Change::End { tunnel: NAS, person });
        change(&db, &before, &before.apply(&both).unwrap()).await.unwrap();
        for (person, tunnel, left) in [(BOB, NAS, 1), (BOB, BOX, 1), (CAROL, NAS, 0), (CAROL, BOX, 1)] {
            for (_, still) in things {
                let n: i64 = sqlx::query_scalar(&fill(&format!("SELECT COUNT(*) FROM {still}"), person, tunnel)).fetch_one(&db.read).await.unwrap();
                assert_eq!(n, left, "person {person}, tunnel {tunnel}: {still}");
            }
        }
        let how: (String, String) = sqlx::query_as(&format!("SELECT status, decided_at FROM {R} WHERE requester_id = {CAROL} AND tunnel_id = {NAS}")).fetch_one(&db.read).await.unwrap();
        assert_eq!(how, ("cancelled".into(), NOW.into()));
    }

    #[tokio::test]
    async fn lists_kept_elsewhere_follow_an_account_that_became_another() {
        // bob 登記的 pi 交還擁有者，而擁有者已經有一個 pi：選了它的金鑰、點名它的申請，改指擁有者的那一個。
        // The pi bob registered goes back to the owner, who has a pi already: keys chosen for it and requests naming it now mean the owner's.
        const BOBS_PI: i64 = 24;
        let mut w = nas().with_row(BOB, own(Edit, &[SU])).with_row(CAROL, own(View, &[SU])).stored();
        w.tunnels.get_mut(&NAS).unwrap().accounts.insert(BOBS_PI, Account { name: "pi".into(), owner: BOB });
        let db = db().await;
        store(&db, &w).await;
        let lists = [("[24]", "[21]"), ("[24,22]", "[21,22]"), ("[21,24]", "[21]"), ("[22]", "[22]"), ("[]", "[]")];
        for (n, (was, _)) in lists.iter().enumerate() {
            exec(&db, &format!("INSERT INTO telepy_device_key (tunnel_id, user_key_id, user_id, added_by_id, created_at, accounts) VALUES ({NAS}, {n}, {CAROL}, {CAROL}, '', '{was}')")).await;
            exec(&db, &format!("INSERT INTO {R} (id, tunnel_id, requester_id, username_ids, duration_secs, reason, status, created_at) VALUES ({}, {NAS}, {CAROL}, '{was}', 60, '', 'pending', '')", 100 + n)).await;
        }
        exec(&db, &format!("INSERT INTO telepy_device_key (tunnel_id, user_key_id, user_id, added_by_id, created_at) VALUES ({NAS}, 99, {CAROL}, {CAROL}, '')")).await;
        let before = read(&db, &all()).await;
        change(&db, &before, &before.apply(&[Change::End { tunnel: NAS, person: BOB }]).unwrap()).await.unwrap();
        let of = async |sql: String| sqlx::query_scalar::<_, Option<String>>(&sql).fetch_all(&db.read).await.unwrap();
        let want: Vec<Option<String>> = lists.iter().map(|(_, is)| Some(is.to_string())).collect();
        assert_eq!(of(format!("SELECT username_ids FROM {R} WHERE requester_id = {CAROL} ORDER BY id")).await, want);
        assert_eq!(of("SELECT accounts FROM telepy_device_key ORDER BY user_key_id".into()).await, [want, vec![None]].concat(), "a key for every account stays so");
    }

    #[tokio::test]
    async fn a_write_that_fails_halfway_leaves_everything_as_it_was() {
        let db = db().await;
        store(&db, &busy()).await;
        exec(&db, &format!("CREATE TRIGGER no_more BEFORE INSERT ON {A} BEGIN SELECT RAISE(ABORT, 'full'); END")).await;
        let before = read(&db, &all()).await;
        let both = Change::EditGroupShare { share: OPS_SHARE, level: Some(Edit), accounts: Some([PI, SU].into()), expires_at: None };
        let failed = change(&db, &before, &before.apply(&[both]).unwrap()).await;
        assert!(matches!(failed, Err(WriteError::Db(_))), "{failed:?}");
        assert_eq!(kept(&read(&db, &all()).await), kept(&before));
    }

    /// `busy` 的那條通道再抄一條一模一樣的 `box`，群組共用。/ A second tunnel `box`, a copy of the one in `busy`, sharing the groups.
    fn on_two_tunnels() -> World {
        let mut w = busy();
        let more = |id: i64| id + 100;
        let t = w.tunnels[&NAS].clone();
        let accounts = t.accounts.iter().map(|(id, a)| (more(*id), a.clone())).collect();
        w.tunnels.insert(BOX, Tunnel { name: "box".into(), accounts, default_account: t.default_account.map(more), ..t });
        let shares: Vec<_> = w.shares.iter().map(|(id, s)| (more(*id), Share { tunnel: BOX, accounts: s.accounts.iter().copied().map(more).collect(), ..s.clone() })).collect();
        w.shares.extend(shares);
        let rows: Vec<_> = w.rows.iter().map(|((_, p), r)| ((BOX, *p), Row { id: r.id.map(more), group_share: r.group_share.map(more), accounts: r.accounts.iter().map(|(a, u)| (more(*a), u.clone())).collect(), ..r.clone() })).collect();
        w.rows.extend(rows);
        w
    }

    #[tokio::test]
    async fn a_change_reads_every_tunnel_it_can_reach_and_no_other() {
        let db = db().await;
        let w = on_two_tunnels();
        store(&db, &w).await;
        let everything = read(&db, &all()).await;
        assert_eq!(kept(&everything), kept(&w));
        for (what, change) in changes_that_give().into_iter().chain(changes_that_take()) {
            let change = [change];
            let scoped = read(&db, &Scope::of(&change)).await;
            let (all, some) = (everything.apply(&change).unwrap(), scoped.apply(&change).unwrap());
            assert_eq!(lines(&scoped, &some), lines(&everything, &all), "{what}: nobody is missed");
            // 只有動群組、動帳號（停用、啟用）會到另一條通道。/ Only a group's own change and an account's reach the other tunnel.
            let both = matches!(change[0], Change::Members { .. } | Change::DeleteGroup { .. } | Change::Active { .. });
            assert_eq!(scoped.tunnels.len(), if both { 2 } else { 1 }, "{what}");
        }
        assert_eq!(read(&db, &Scope::default()).await.tunnels, BTreeMap::new());
        assert_eq!(everything.apply(&[Change::Members { group: 88, edit: MemberEdit::Exactly([BOB].into()) }]), Err(Unfit::NoGroup));
    }

    #[tokio::test]
    async fn time_reads_the_tunnels_shared_with_a_group_and_those_with_something_past_its_end() {
        let db = db().await;
        let (past, ahead) = ("2020-01-01 00:00:00.000000", "2099-01-01 00:00:00.000000");
        let everything = Scope { everything: true, ..Scope::default() };
        let cases = [
            ("a share without an end", nas().with_row(BOB, own(View, &[PI])), false),
            ("a share that ends later", nas().with_row(BOB, until(own(View, &[PI]), ahead)), false),
            ("a share past its end", nas().with_row(BOB, until(own(View, &[PI]), past)), true),
            ("an account past its end", nas().with_row(BOB, and_for_a_while(own(View, &[PI]), SU, past)), true),
            ("a raise past its end", nas().with_row(BOB, raised(own(View, &[PI]), Admin, past)), true),
            ("shared with a group, nobody in it", nas().with_ops(View, &[PI], &[]), true),
            ("a row of a group share that is gone", nas().with_row(BOB, Row { group_share: Some(777), ..own(View, &[PI]) }), true),
        ];
        for (what, w, listed) in cases {
            store(&db, &w).await;
            assert_eq!(read(&db, &everything).await.tunnels.contains_key(&NAS), listed, "{what}");
        }
    }

    #[tokio::test]
    async fn the_next_end_is_the_earliest_one_after_a_moment() {
        let db = db().await;
        let at = |year: u32| format!("{year}-01-01 00:00:00.000000");
        let past = at(2020);
        let w = |share: &str, raise: &str, account: &str, group: &str| {
            nas().with_row(BOB, until(and_for_a_while(raised(own(View, &[PI]), Admin, raise), SU, account), share)).with_group(OPS, None, "ops", &[]).with_share(OPS_SHARE, OPS, ROOT, View, &[], Some(group))
        };
        let (a, b, c, d) = (at(2091), at(2092), at(2093), at(2094));
        for ends in [[&a, &b, &c, &d], [&b, &a, &c, &d], [&b, &c, &a, &d], [&b, &c, &d, &a], [&past, &past, &a, &past]] {
            store(&db, &w(ends[0], ends[1], ends[2], ends[3])).await;
            assert_eq!(next_end(&db, &at(2021)).await.unwrap(), Some(a.clone()), "{ends:?}");
        }
        store(&db, &w(&past, &past, &past, &past)).await;
        assert_eq!(next_end(&db, &at(2021)).await.unwrap(), None);
        assert_eq!(next_end(&db, &past).await.unwrap(), None, "one at that very moment is dealt with already");
        assert_eq!(next_end(&db, &at(2019)).await.unwrap(), Some(past), "one nobody dealt with yet is still to come");
    }

    /// 「誰能用哪條通道」只有這個檔案在寫：走過整個 `src/`，找出每一句寫這些表的 SQL，剩下的正好是下面這些例外。
    /// 多一個 = 有一條路繞過了規矩（沒問、沒記、沒通知）；少一個 = 那個例外不需要了，從清單拿掉。
    /// Only this file writes who may use which tunnel: goes through all of `src/` for every SQL that writes these tables, and what
    /// is left is exactly the exceptions below. One more = some path goes round the rules (nothing asked, logged or told); one
    /// less = that exception is not needed any more, so take it off the list.
    #[test]
    fn only_this_file_writes_who_may_use_what() {
        let exceptions = [
            // 剛建好的群組，還沒有通道分享給它。/ A group just made: no tunnel is shared with it yet.
            ("db/features.rs", "first_members"),
            // 角色管的是功能，跟通道無關。/ Roles are about features, not tunnels.
            ("db/features.rs", "role_delta"),
            ("db/features.rs", "join_role"),
            ("db/features.rs", "delete_role"),
            // 通道 token 的身分，不是人。/ Tunnel tokens' identities, not people.
            ("db/machines.rs", "retire"),
            ("db/machines.rs", "cleanup"),
            // 被拒絕的註冊：從來沒有登入過。/ A declined sign-up: it never signed in.
            ("db/registrations.rs", "purge_declined"),
            // 多一個登入帳號：還沒有人能用它。/ One more login account: nobody may use it yet.
            ("db/tunnels.rs", "insert_username"),
            // 整條通道一起刪掉。/ The whole tunnel goes.
            ("db/tunnels.rs", "delete_and"),
            // `{table}` 是另外幾張表。/ `{table}` stands for other tables.
            ("db/device_keys.rs", "delete_tunnel"),
            ("secret_key.rs", "reseal_all"),
        ];
        let find = |re: &str| regex::Regex::new(re).unwrap();
        let (tests, function) = (find(r"(?ms)^#\[cfg\(test\)\]\n(?:pub(?:\(crate\))? )?mod \w+ \{.*?^\}"), find(r"\bfn (\w+)"));
        let named = find(r#"const (\w+): &str = "(\w+)""#);
        let write = find(r"(?s)\b(INSERT(?:\s+OR\s+\w+)?\s+INTO|REPLACE\s+INTO|UPDATE(?:\s+OR\s+\w+)?|DELETE\s+FROM)\s+(\{?\w+\}?)(?:\s+SET\s+(.*?)WHERE)?");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut left, mut folders) = (BTreeSet::new(), vec![src.clone()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let file = path.strip_prefix(&src).unwrap().to_str().unwrap().replace('\\', "/");
                if !file.ends_with(".rs") || file == "db/access_world.rs" || file.starts_with("db/schema/") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let code = tests.replace_all(&text, "");
                let names: BTreeMap<&str, &str> = named.captures_iter(&code).map(|c| c.extract()).map(|(_, [name, table])| (name, table)).collect();
                for m in write.captures_iter(&code) {
                    let (deletes, sets) = (m[1].starts_with("DELETE"), m.get(3).map_or("", |set| set.as_str()));
                    let ours = match names.get(m[2].trim_matches(['{', '}'])).copied().unwrap_or(&m[2]) {
                        S | A | G | GU | MEMBER | U => true,
                        GROUP => deletes,
                        "auth_user" => deletes || sets.contains("is_active"),
                        other => other.starts_with('{'),
                    };
                    if ours {
                        let within = function.captures_iter(&code[..m.get(0).unwrap().start()]).last().unwrap();
                        left.insert((file.clone(), within[1].to_string()));
                    }
                }
            }
        }
        assert_eq!(left, exceptions.map(|(file, name)| (file.to_string(), name.to_string())).into());
    }
}
