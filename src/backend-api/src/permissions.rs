//! 隧道權限：VIEW < EDIT < ADMIN 階層 + 允許的目標使用者名稱。
//! 對應 Django 的 `TunnelPermissionManager` 與 `TunnelPermissionService.get_allowed_usernames`。
//! Tunnel permission hierarchy and allowed-usernames resolution (pure logic + thin DB wrappers).

use std::collections::HashMap;

use crate::db::{self, tunnels::Tunnel, tunnels::UsernameWithCreator, Db};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    View = 1,
    Edit = 2,
    Admin = 3,
}

impl Permission {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "view" => Some(Permission::View),
            "edit" => Some(Permission::Edit),
            "admin" => Some(Permission::Admin),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::View => "view",
            Permission::Edit => "edit",
            Permission::Admin => "admin",
        }
    }
    /// `get_permission_type_display()`
    pub fn display(self) -> &'static str {
        match self {
            Permission::View => "View Only",
            Permission::Edit => "Edit",
            Permission::Admin => "Admin",
        }
    }
}

/// 目前使用者對隧道的有效權限：Owner（等同 admin）/ Shared(level) / None。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effective {
    Owner,
    Shared(Permission),
}

impl Effective {
    pub fn level(self) -> Permission {
        match self {
            Effective::Owner => Permission::Admin,
            Effective::Shared(p) => p,
        }
    }
    pub fn satisfies(self, required: Permission) -> bool {
        self.level() >= required
    }
    /// serializer 的 `user_permission` 欄位：'owner' | 'admin' | 'edit' | 'view'。
    pub fn label(self) -> &'static str {
        match self {
            Effective::Owner => "owner",
            Effective::Shared(p) => p.as_str(),
        }
    }
}

/// 純函式版：由 owner 與（可能的）分享列決定有效權限。
pub fn effective(user_id: i64, tunnel_owner_id: i64, sharing_permission: Option<&str>) -> Option<Effective> {
    if user_id == tunnel_owner_id {
        return Some(Effective::Owner);
    }
    sharing_permission.and_then(Permission::parse).map(Effective::Shared)
}

/// 通道 token 的身分：自己那條隧道 VIEW，其他一律沒有（純函式）。/ A machine identity: VIEW on its own tunnel, nothing elsewhere (pure).
pub fn machine_effective(machine_tunnel_id: i64, tunnel_id: i64) -> Option<Effective> {
    (machine_tunnel_id == tunnel_id).then_some(Effective::Shared(Permission::View))
}

pub async fn effective_for(db: &Db, user_id: i64, tunnel: &Tunnel) -> sqlx::Result<Option<Effective>> {
    // 機器身分先判斷，而且只看它自己的那一列：分享表、群組、甚至「它是 owner」都不會給它別的東西。
    // A machine identity is decided first and from its own row only: no share, group or even ownership gives it more.
    if let Some(m) = db::machines::by_user(db, user_id).await? {
        return Ok(machine_effective(m.tunnel_id, tunnel.id));
    }
    if user_id == tunnel.user_id {
        return Ok(Some(Effective::Owner));
    }
    // 寫著的那一筆一到期就不算。接下來可能是群組給的，而收掉它是下一步的事：那之前照模型算，不然還能用的連線會被當成沒有權限切掉。
    // A row stops counting the moment it runs out. A group may give what comes next, and settling that is a step of its own:
    // until then the model says, or connections that are still allowed would be cut as having no access.
    let Some(sharing) = db::sharing::get(db, tunnel.id, user_id).await? else { return Ok(None) };
    if sharing.counts() {
        return Ok(effective(user_id, tunnel.user_id, Some(sharing.permission())));
    }
    Ok(db::access_world::row_now(db, tunnel.id, user_id).await?.map(|row| Effective::Shared(row.level_now())))
}

/// `TunnelPermissionManager.check_access`
pub async fn check_access(db: &Db, user_id: i64, tunnel: &Tunnel, required: Permission) -> sqlx::Result<bool> {
    Ok(effective_for(db, user_id, tunnel).await?.map(|e| e.satisfies(required)).unwrap_or(false))
}

/// `check_share_access` / `check_delete_access`：owner 或 ADMIN 分享。
pub async fn check_share_access(db: &Db, user_id: i64, tunnel: &Tunnel) -> sqlx::Result<bool> {
    check_access(db, user_id, tunnel, Permission::Admin).await
}

/// 能用哪些目標 OS 帳號（terminal / 檔案 / SFTP / 遠端瀏覽器 / 腳本 / MCP 全部走這裡）：
/// - owner / ADMIN → 該隧道全部 usernames（也只有他們能新增 / 改 / 刪 OS 帳號）
/// - VIEW / EDIT 分享 → 只有 owner / ADMIN 指派的允許清單；清單空 = 一個都沒有
/// - 未分享 → 無
///
/// 自己建立的不會自動算進去：裝置分不出是哪位 Telepy 使用者（大家都用同一把服務金鑰），所以允許清單是唯一的關卡。
/// Usable target accounts: everything for owner / ADMIN, exactly the allow-list for other sharees.
pub async fn allowed_usernames(db: &Db, user_id: i64, tunnel: &Tunnel) -> sqlx::Result<Vec<UsernameWithCreator>> {
    let all = db::tunnels::usernames_for_tunnel(db, tunnel.id).await?;
    // 機器身分：只有建立時釘住的那個帳號（帳號被刪掉 = 一個都沒有）。/ A machine identity: only its pinned account (deleted = none).
    if let Some(m) = db::machines::by_user(db, user_id).await? {
        return Ok(if m.tunnel_id == tunnel.id { all.into_iter().filter(|u| u.username == m.account).collect() } else { vec![] });
    }
    let eff = effective_for(db, user_id, tunnel).await?;
    match eff {
        Some(e) if e.satisfies(Permission::Admin) => Ok(all),
        Some(_) => {
            let allowed = match db::sharing::get(db, tunnel.id, user_id).await? {
                Some(sharing) if sharing.counts() => db::sharing::allowed_username_ids(db, sharing.id).await?,
                // 同 [`effective_for`]。/ As in [`effective_for`].
                Some(_) => db::access_world::row_now(db, tunnel.id, user_id).await?.map(|row| row.accounts.into_keys().collect()).unwrap_or_default(),
                None => vec![],
            };
            Ok(filter_allowed(all, &allowed))
        }
        None => Ok(vec![]),
    }
}

/// 看得到的每一條隧道各能用哪些帳號（名稱，順序同 [`allowed_usernames`]）：答案跟一條一條問 [`allowed_usernames`] 一樣，但不管
/// 幾條都是固定幾次查詢（`telepy ls` 要整份清單的）。沒列到的隧道 = 一個都沒有。
/// The accounts usable on every tunnel in sight (names, in [`allowed_usernames`]' order): the same answer as asking
/// [`allowed_usernames`] for each one, in a fixed number of queries however many there are (`telepy ls` wants the whole
/// list). A tunnel not in the map has none.
pub async fn accounts_by_tunnel(db: &Db, user_id: i64) -> sqlx::Result<HashMap<i64, Vec<String>>> {
    let owners: HashMap<i64, i64> = db::tunnels::visible_to(db, user_id).await?.iter().map(|t| (t.id, t.user_id)).collect();
    let ids: Vec<i64> = owners.keys().copied().collect();
    let all = db::tunnels::usernames_of(db, &ids).await?;
    let machine = db::machines::by_user(db, user_id).await?;
    let (shares, _) = db::sharing::permission_context(db, user_id).await?;
    let allowed = db::sharing::usernames_allowed_to(db, user_id).await?;
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    for u in all {
        let usable = match &machine {
            Some(m) => m.tunnel_id == u.reverse_server_id && m.account == u.username,
            None => match owners.get(&u.reverse_server_id).and_then(|owner| effective(user_id, *owner, shares.get(&u.reverse_server_id).map(String::as_str))) {
                Some(e) if e.satisfies(Permission::Admin) => true,
                Some(_) => allowed.contains(&u.id),
                None => false,
            },
        };
        if usable {
            out.entry(u.reverse_server_id).or_default().push(u.username);
        }
    }
    Ok(out)
}

/// 用「Telepy 的金鑰」（這條隧道的服務金鑰）以 `login` 登入區網跳板的目標：owner / ADMIN 可以用任何名稱（隧道是他們管的）；
/// 其他人只能用允許給他的帳號——那把金鑰在裝置帳號清單的每個帳號上都有效，經跳板連回裝置自己就等於登入那些帳號。純函式。
/// Logging in to a LAN-hop target as `login` with "Telepy's key" (the tunnel's service key): owner / ADMIN may use any
/// name (they run the tunnel); anyone else only an account allowed to them — that key works for every account on the
/// device's list, so a hop back to the device itself would log in as any of them. Pure.
pub fn may_hop_with_tunnel_key(eff: Option<Effective>, allowed: &[UsernameWithCreator], login: &str) -> bool {
    match eff {
        Some(e) if e.satisfies(Permission::Admin) => true,
        Some(_) => allowed.iter().any(|u| u.username == login),
        None => false,
    }
}

/// [`may_hop_with_tunnel_key`]，從 DB 讀權限與允許帳號。/ [`may_hop_with_tunnel_key`] with the permission and accounts read from the database.
pub async fn may_hop_with_tunnel_key_for(db: &Db, user_id: i64, tunnel: &Tunnel, login: &str) -> sqlx::Result<bool> {
    let eff = effective_for(db, user_id, tunnel).await?;
    let allowed = allowed_usernames(db, user_id, tunnel).await?;
    Ok(may_hop_with_tunnel_key(eff, &allowed, login))
}

/// 筆電能不能經 gateway（使用者金鑰的 direct-tcpip）連到這台裝置的 sshd：owner、ADMIN sharee，或至少有一個
/// 允許帳號的 sharee。gateway 放行時與失去權限的重新檢查（`crate::access_recheck`）共用這條規則。
/// May a laptop reach this device's sshd through the gateway (user-key direct-tcpip): owner, ADMIN sharee, or a sharee
/// with at least one allowed account. Shared by the gateway's admission and the access recheck.
pub fn can_reach_device(eff: Option<Effective>, has_allowed_account: bool) -> bool {
    match eff {
        Some(e) if e.satisfies(Permission::Admin) => true,
        Some(_) => has_allowed_account,
        None => false,
    }
}

/// 從允許的 username 挑一個：指定的必須在清單內；沒指定就用隧道預設（若允許），清單只有一個就用它。
/// 錯誤訊息直接給人看（列出可用的）。/ Pick a target username: the requested one must be allowed;
/// otherwise the tunnel default (when allowed) or the only allowed one.
pub fn choose_username(allowed: &[UsernameWithCreator], default_id: Option<i64>, requested: Option<&str>, tunnel_name: &str) -> Result<String, String> {
    let names: Vec<&str> = allowed.iter().map(|u| u.username.as_str()).collect();
    if names.is_empty() {
        return Err(format!("No target username is available to you on '{tunnel_name}'. Add one in Telepy (tunnel → usernames) first."));
    }
    match requested.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) if names.contains(&u) => Ok(u.to_string()),
        Some(u) => Err(format!("Username '{u}' is not allowed on '{tunnel_name}'. Allowed: {}", names.join(", "))),
        None => match default_id.and_then(|d| allowed.iter().find(|u| u.id == d)) {
            Some(u) => Ok(u.username.clone()),
            None => match names.as_slice() {
                [only] => Ok(only.to_string()),
                _ => Err(format!("Pick a username for '{tunnel_name}': {}", names.join(", "))),
            },
        },
    }
}

/// 看不看得到裝置的公網 IP：跟著「能不能登入裝置」走，不看 VIEW / EDIT 標籤——能開 terminal、remote browser
/// 或 MCP exec 的人本來就能 `curl ifconfig.me` 查到，藏起來只是假安全。只看狀態的 sharee（沒有任何允許帳號）看不到。
/// Device public IP visibility follows the ability to log in to the device (anyone who can run a shell
/// there can look it up anyway); status-only sharees (no allowed account) don't see it.
pub fn can_see_endpoint(eff: Option<Effective>, has_allowed_usernames: bool, is_superuser: bool) -> bool {
    match eff {
        None => false,
        Some(e) => is_superuser || e.satisfies(Permission::Admin) || has_allowed_usernames,
    }
}

/// 「誰在用、從哪個 IP」：只給 owner / ADMIN / 管理員；其他看得到隧道的人只看到人數。別人的 IP 從裝置上
/// 查不到（所有 session 在裝置看來都來自 127.0.0.1），所以這裡不比照 [`can_see_endpoint`] 放寬。
/// Who is using the tunnel and from where: owner / ADMIN / superuser only; everyone else gets the count.
pub fn can_see_presence_details(eff: Option<Effective>, is_superuser: bool) -> bool {
    match eff {
        None => false,
        Some(e) => is_superuser || e.satisfies(Permission::Admin),
    }
}

pub fn filter_allowed(all: Vec<UsernameWithCreator>, allowed: &[i64]) -> Vec<UsernameWithCreator> {
    all.into_iter().filter(|u| allowed.contains(&u.id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(id: i64, user_id: i64) -> UsernameWithCreator {
        UsernameWithCreator {
            id,
            user_id,
            reverse_server_id: 1,
            username: format!("u{id}"),
            created_at: String::new(),
            updated_at: String::new(),
            created_by: String::new(),
        }
    }

    #[test]
    fn who_reaches_the_device_through_the_gateway() {
        assert!(can_reach_device(Some(Effective::Owner), false));
        assert!(can_reach_device(Some(Effective::Shared(Permission::Admin)), false), "ADMIN without an account of their own");
        assert!(can_reach_device(Some(Effective::Shared(Permission::View)), true));
        assert!(!can_reach_device(Some(Effective::Shared(Permission::Edit)), false), "status only");
        assert!(!can_reach_device(None, true), "not shared");
    }

    #[test]
    fn presence_details_for_owner_admin_and_superuser_only() {
        assert!(can_see_presence_details(Some(Effective::Owner), false));
        assert!(can_see_presence_details(Some(Effective::Shared(Permission::Admin)), false));
        assert!(!can_see_presence_details(Some(Effective::Shared(Permission::Edit)), false));
        assert!(!can_see_presence_details(Some(Effective::Shared(Permission::View)), false));
        assert!(can_see_presence_details(Some(Effective::Shared(Permission::View)), true));
        assert!(!can_see_presence_details(None, true));
    }

    #[test]
    fn endpoint_visibility_follows_device_access() {
        // owner / ADMIN: always
        assert!(can_see_endpoint(Some(Effective::Owner), false, false));
        assert!(can_see_endpoint(Some(Effective::Shared(Permission::Admin)), false, false));
        // VIEW / EDIT: only with at least one account they may log in as
        for p in [Permission::View, Permission::Edit] {
            assert!(!can_see_endpoint(Some(Effective::Shared(p)), false, false));
            assert!(can_see_endpoint(Some(Effective::Shared(p)), true, false));
        }
        // superuser sees it on any tunnel they can see, never on one they can't
        assert!(can_see_endpoint(Some(Effective::Shared(Permission::View)), false, true));
        assert!(!can_see_endpoint(None, true, true));
    }

    #[test]
    fn hierarchy() {
        assert!(Effective::Owner.satisfies(Permission::Admin));
        assert!(Effective::Shared(Permission::Edit).satisfies(Permission::View));
        assert!(!Effective::Shared(Permission::Edit).satisfies(Permission::Admin));
        assert_eq!(effective(1, 1, None), Some(Effective::Owner));
        assert_eq!(effective(2, 1, Some("edit")), Some(Effective::Shared(Permission::Edit)));
        assert_eq!(effective(2, 1, None), None);
        assert_eq!(effective(2, 1, Some("bogus")), None);
    }

    #[test]
    fn allowed_filtering() {
        // rows 2 and 3 were created by the sharee (user 20): creating a row grants nothing
        let all = vec![u(1, 10), u(2, 20), u(3, 20)];
        assert!(filter_allowed(all.clone(), &[]).is_empty(), "empty allow-list → nothing");
        let r = filter_allowed(all, &[1]);
        assert_eq!(r.iter().map(|x| x.id).collect::<Vec<_>>(), vec![1]);
    }
}
