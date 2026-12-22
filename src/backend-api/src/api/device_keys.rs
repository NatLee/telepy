//! 裝置金鑰清單的 REST 端點（模型見 `device_keys` 模組）。
//! - `GET    /api/reverse/server/{id}/device-keys`：這台裝置的清單、每把金鑰裝在哪些帳號、同步狀態
//! - `POST   /api/reverse/server/{id}/device-keys`：把「自己的」金鑰加進清單（任何有存取權的人；`accounts` = 只裝到這些帳號）
//! - `PATCH  /api/reverse/server/{id}/device-keys/{key_id}`：改這把金鑰只裝到哪些帳號（`{accounts: ids | null}`）
//! - `DELETE /api/reverse/server/{id}/device-keys/{key_id}`：移出清單（金鑰擁有者；擁有者 / ADMIN 可移任何人的）
//! - `POST   /api/reverse/server/{id}/device-keys/sync`：立刻同步（重讀每個帳號的 authorized_keys）
//! - `GET    /api/reverse/server/{id}/authorized-keys`：稽核——實際讀裝置每個帳號的 authorized_keys（擁有者 / ADMIN）
//! - `POST   /api/reverse/server/{id}/authorized-keys/remove`：從某帳號移除清單外的金鑰（一把或一批；擁有者 / ADMIN；回 `removal_id`）
//! - `POST   /api/reverse/server/{id}/authorized-keys/restore/{removal_id}`：把移掉的行接回去（7 天內；擁有者 / ADMIN）
//! - `GET    /api/reverse/server/{id}/authorized-keys/removals`：最近的移除（擁有者 / ADMIN）
//! - `GET    /api/reverse/user/keys/devices`：金鑰頁的矩陣——我的金鑰 × 我能用的裝置（依裝置名稱排序）
//! - `POST   /api/reverse/server/{id}/ssh-check`：這台電腦送的金鑰（指紋）進得去哪個帳號嗎——每一關的狀況（`ssh_check`）
//!
//! REST endpoints for per-device key lists, the live authorized_keys audit, removal undo and the keys-page matrix.

use crate::util::TimeMath;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::AppJson;
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, device_keys::Installed, device_keys::SyncStatus, tunnels::Tunnel};
use crate::device_keys::authorized_keys::{parse_authorized_keys, parse_public_key, plan_removal, remove_key_lines, restore_lines};
use crate::device_keys::ssh_check;
use crate::device_keys::view::{self, KnownKey};
use crate::device_keys::{self as dk, remote::AuthorizedKeysFile, Desired, Device};
use crate::error::{ApiError, ApiResult};
use crate::operation::{self, Kind};
use crate::permissions::{self, Effective, Permission};
use crate::state::AppState;
use crate::util::{db_to_iso, json_str, parse_db_datetime};
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(show, add))
        .routes(routes!(remove, set_accounts))
        .routes(routes!(sync_now))
        .routes(routes!(audit))
        .routes(routes!(audit_remove))
        .routes(routes!(audit_restore))
        .routes(routes!(audit_removals))
        .routes(routes!(my_devices))
        .routes(routes!(ssh_check))
}

/// 稽核讀檔的整體逾時（每個帳號一條 SSH 連線，並行）。/ Overall audit deadline.
const AUDIT_TIMEOUT: Duration = Duration::from_secs(45);
/// 「立即同步」時，這麼新的讀檔結果就不再讀一次（連按也不會一直連裝置）。
/// A read this recent is reused by "sync now" (repeated clicks don't keep dialing the device).
const FRESH: Duration = Duration::from_secs(5);

fn coded(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 有存取權才看得到（否則 404，不洩漏存在與否）。/ 404 unless the caller can see the tunnel.
async fn access(state: &AppState, user_id: i64, id: i64) -> ApiResult<(Tunnel, Effective)> {
    let not_found = || ApiError::not_found("Tunnel not found or access denied");
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(not_found)?;
    let eff = permissions::effective_for(&state.db, user_id, &t).await?.ok_or_else(not_found)?;
    Ok((t, eff))
}

fn require_manager(eff: Effective) -> ApiResult<()> {
    if eff.satisfies(Permission::Admin) {
        Ok(())
    } else {
        Err(coded(StatusCode::FORBIDDEN, "not_manager", "Only the tunnel owner or an ADMIN sharee can manage this device's authorized_keys."))
    }
}

/// 一把金鑰實際用到的帳號（username id）：每一列（直接 / 各群組授予）的聯集；有一列是「全部」就是 None。
/// 群組授予用帳號名稱，對照這台裝置上的帳號換成 id。
/// The accounts a key really goes to: the union over its entries (direct and each group grant); None when any
/// of them means "all". Grants name accounts, mapped to this device's account ids.
fn union_accounts(entries: &[&db::device_keys::Entry], tunnel_accounts: &[(i64, String)]) -> Option<Vec<i64>> {
    let mut ids = BTreeSet::new();
    for e in entries {
        match (e.account_ids(), e.grant_accounts()) {
            (Some(chosen), _) => ids.extend(chosen),
            (None, Some(names)) => ids.extend(tunnel_accounts.iter().filter(|(_, n)| names.contains(n)).map(|(id, _)| *id)),
            (None, None) => return None,
        }
    }
    Some(ids.into_iter().collect())
}

/// 一把金鑰經由哪些群組來到這台裝置（JSON）。/ The group grants bringing a key to this device (JSON).
fn group_sources(entries: &[&db::device_keys::Entry]) -> Vec<Value> {
    entries
        .iter()
        .filter(|e| !e.is_direct())
        .map(|e| {
            json!({
                "id": e.via_group,
                "name": e.group_name,
                "tunnel_group": e.via_tunnel_group.map(|id| json!({ "id": id, "name": e.tunnel_group_name })),
                "accounts": e.grant_accounts(),
            })
        })
        .collect()
}

/// 依金鑰分好的列（保留第一次出現的順序：直接的在前）。/ Entries grouped per key, in first-seen order (direct first).
fn by_key(entries: &[db::device_keys::Entry]) -> Vec<(i64, Vec<&db::device_keys::Entry>)> {
    let mut out: Vec<(i64, Vec<&db::device_keys::Entry>)> = Vec::new();
    for e in entries {
        match out.iter_mut().find(|(k, _)| *k == e.user_key_id) {
            Some((_, v)) => v.push(e),
            None => out.push((e.user_key_id, vec![e])),
        }
    }
    out
}

/// 一台裝置算狀態要的資料。
struct Snapshot {
    desired: Desired,
    installed: Vec<Installed>,
    sync: HashMap<String, SyncStatus>,
}

async fn snapshot(state: &AppState, t: &Tunnel) -> ApiResult<Snapshot> {
    Ok(Snapshot {
        desired: dk::desired(&state.db, t).await?,
        installed: db::device_keys::installed_for_tunnel(&state.db, t.id).await?,
        sync: db::device_keys::sync_for_tunnel(&state.db, t.id).await?.into_iter().map(|s| (s.username.clone(), s)).collect(),
    })
}

impl Snapshot {
    /// 一把金鑰在每個（應裝的）帳號上的狀態：installed / pending / error。
    fn targets(&self, bare: &str) -> Vec<Value> {
        let installed: BTreeSet<(&str, &str)> = self.installed.iter().map(|i| (i.username.as_str(), i.key_bare.as_str())).collect();
        self.desired
            .iter()
            .filter(|(_, keys)| keys.contains_key(bare))
            .map(|(acct, _)| {
                let (status, error) = if installed.contains(&(acct.as_str(), bare)) {
                    ("installed", None)
                } else {
                    match self.sync.get(acct) {
                        Some(s) if !s.ok => ("error", s.error.clone()),
                        _ => ("pending", None),
                    }
                };
                json!({ "username": acct, "status": status, "error": error })
            })
            .collect()
    }

    /// 裝過但已不該在的（等裝置上線後移除）。
    fn removals(&self) -> Vec<&Installed> {
        self.installed.iter().filter(|i| !self.desired.get(&i.username).is_some_and(|k| k.contains_key(&i.key_bare))).collect()
    }
}

/// 面板要顯示的帳號：擁有者 / ADMIN = 隧道上的帳號 ∪ 清單會用到的 ∪ Telepy 裝過的；其他人 = 自己被允許的。
/// Accounts the panel shows: owner / ADMIN see every account involved; others only the ones they may use.
async fn visible_accounts(state: &AppState, t: &Tunnel, user_id: i64, manager: bool, desired: &Desired) -> ApiResult<Vec<String>> {
    if !manager {
        return Ok(permissions::allowed_usernames(&state.db, user_id, t).await?.into_iter().map(|u| u.username).collect());
    }
    let mut set: BTreeSet<String> = audit_accounts(state, t).await?.into_iter().collect();
    set.extend(desired.keys().cloned());
    Ok(set.into_iter().collect())
}

/// 合併檢視：清單 × Telepy 裝過的 × 最近一次讀到的檔案（`device_keys::view`）。不連裝置。
/// The merged per-account view; never dials the device.
async fn build_view(state: &AppState, t: &Tunnel, snap: &Snapshot, accounts: &[String], viewer: i64, manager: bool, delegated: &Delegated) -> ApiResult<Vec<view::AccountView>> {
    let desired: BTreeMap<String, BTreeSet<String>> = snap.desired.iter().map(|(a, keys)| (a.clone(), keys.keys().cloned().collect())).collect();
    let installed: Vec<(String, String, String, Option<i64>)> = snap.installed.iter().map(|i| (i.username.clone(), i.key_bare.clone(), i.fingerprint.clone(), i.user_id)).collect();
    let mut errors: HashMap<String, String> = snap.sync.values().filter(|s| !s.ok).filter_map(|s| s.error.clone().map(|e| (s.username.clone(), e))).collect();
    // 同一個 port 以前那條隧道留下的不算。/ Ignore snapshots left by an earlier tunnel on the same port.
    let since = parse_db_datetime(&t.created_at).map(|d| d.and_utc());
    let mut snapshots: HashMap<String, view::Snapshot> = HashMap::new();
    let mut file_paths: HashMap<String, String> = HashMap::new();
    for a in accounts {
        let Some(s) = state.device_keys.snapshot(Device::of(t), a) else { continue };
        if since.is_some_and(|c| s.at < c) {
            continue;
        }
        if let Some(p) = s.path.clone() {
            file_paths.insert(a.clone(), p);
        }
        match s.error {
            Some(e) => {
                errors.entry(a.clone()).or_insert(e);
            }
            None => {
                snapshots.insert(a.clone(), (s.content, s.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
            }
        }
    }
    let service: BTreeSet<String> = dk::service_bares(state, t.id).await?;
    let mut known: HashMap<String, KnownKey> = HashMap::new();
    let mut users: HashMap<i64, String> = HashMap::new();
    for (id, key, name, uid, username) in db::keys::all_with_owner(&state.db).await? {
        users.insert(uid, username.clone());
        if let Some(parsed) = parse_public_key(&key) {
            known.insert(parsed.bare.clone(), KnownKey { user_key_id: id, name, owner_id: uid, owner: username, parsed });
        }
    }
    for uid in snap.installed.iter().filter_map(|i| i.user_id) {
        if let std::collections::hash_map::Entry::Vacant(slot) = users.entry(uid) {
            if let Some(u) = db::users::by_id(&state.db, uid).await? {
                slot.insert(u.username);
            }
        }
    }
    let platform = state.device_keys.cached_platform(Device::of(t));
    let entries = db::device_keys::effective_entries_for_tunnel(&state.db, t.id).await?;
    let tunnel_accounts: Vec<(i64, String)> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| (u.id, u.username)).collect();
    let mut restrictions: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut sources: HashMap<i64, view::Sources> = HashMap::new();
    for (key_id, list) in by_key(&entries) {
        if let Some(ids) = union_accounts(&list, &tunnel_accounts) {
            restrictions.insert(key_id, ids);
        }
        let groups = list.iter().filter_map(|e| e.via_group.map(|id| view::GroupRef { id, name: e.group_name.clone().unwrap_or_default() })).fold(Vec::new(), |mut acc: Vec<view::GroupRef>, g| {
            if !acc.contains(&g) {
                acc.push(g);
            }
            acc
        });
        sources.insert(key_id, view::Sources { direct: list.iter().any(|e| e.is_direct()), groups });
    }
    let mut views = view::build(&view::Inputs {
        accounts,
        desired: &desired,
        installed: &installed,
        sync_errors: &errors,
        snapshots: &snapshots,
        file_paths: &file_paths,
        service: &service,
        known: &known,
        users: &users,
        viewer,
        manager,
        platform: platform.as_ref(),
        restrictions: &restrictions,
        sources: &sources,
        disabled: &db::users::inactive_ids(&state.db).await?,
    });
    // 哪些列其實是某條通道的裝置金鑰：用指紋對每條通道的金鑰。看得到的通道給名字，看不到的只說「另一條通道」。
    // Which rows are some tunnel's device key: fingerprints against every tunnel's key. Tunnels the viewer can see are
    // named, the rest only "another tunnel".
    // 沒有列就不必比對（每條通道的金鑰都要讀）。/ No rows: nothing to compare (it reads every tunnel's key).
    if views.iter().all(|a| a.rows.iter().all(|r| r.fingerprint.is_none())) {
        return Ok(views);
    }
    // 看得到的通道：自己的與分享給自己的，再受限於 token 的通道限制（限定通道的 token 不會知道別條通道的名字）。
    // Visible tunnels: owned and shared, within the token's tunnel restriction (a tunnel-limited token learns no other name).
    let visible: BTreeSet<i64> = db::tunnels::visible_to(&state.db, viewer).await?.iter().map(|t| t.id).filter(|id| delegated.allows(*id)).collect();
    let mut tunnel_keys: HashMap<String, Vec<view::DeviceOf>> = HashMap::new();
    for (id, name, key) in db::tunnels::all_device_keys(&state.db).await? {
        let Some(p) = parse_public_key(&key) else { continue };
        let seen = visible.contains(&id);
        tunnel_keys.entry(p.fingerprint).or_default().push(view::DeviceOf { id: seen.then_some(id), name: seen.then_some(name) });
    }
    for a in &mut views {
        for r in &mut a.rows {
            if let Some(list) = r.fingerprint.as_ref().and_then(|f| tunnel_keys.get(f)) {
                r.device_of = list.clone();
            }
        }
    }
    Ok(views)
}

/// 重讀這些帳號的檔案（最近 `fresh` 內讀過的跳過），失敗的記下原因。/ Re-read accounts not read within `fresh`.
async fn refresh_snapshots(state: &AppState, t: &Tunnel, accounts: &[String], fresh: Duration) {
    let cutoff = chrono::Utc::now().minus(chrono::Duration::from_std(fresh).unwrap_or_default());
    let reads = accounts
        .iter()
        .filter(|a| state.device_keys.snapshot(Device::of(t), a).is_none_or(|s| s.at < cutoff))
        .map(|acct| {
            let (state, acct, dev) = (state.clone(), acct.clone(), Device::of(t));
            async move {
                let read = async { AuthorizedKeysFile::open(&state, &acct, dev, false, false).await?.read().await }.await;
                if let Err(e) = read {
                    state.device_keys.record_failure(dev, &acct, format!("{e:#}"));
                }
            }
        });
    let _ = tokio::time::timeout(AUDIT_TIMEOUT, futures::future::join_all(reads)).await;
}

async fn device_json(state: &AppState, user_id: i64, t: &Tunnel, delegated: &Delegated) -> ApiResult<Value> {
    // 回覆用「現在」的權限：寫入或同步可能跑了一陣子，期間暫時提升的權限到期了，或分享被收回。
    // The reply uses the permission as of now: a write or sync may have taken a while, long enough for a temporary
    // raise to run out or the share to be taken back.
    let Some(eff) = permissions::effective_for(&state.db, user_id, t).await? else {
        return Err(ApiError::forbidden("You no longer have access to this tunnel."));
    };
    let tz = state.config.tz_offset_minutes;
    let manager = eff.satisfies(Permission::Admin);
    let snap = snapshot(state, t).await?;
    let allowed = permissions::allowed_usernames(&state.db, user_id, t).await?;
    let accounts: Vec<String> = allowed.iter().map(|u| u.username.clone()).collect();
    let account_ids: Vec<Value> = allowed.iter().map(|u| json!({ "id": u.id, "username": u.username })).collect();
    // 直接在清單上的 + 金鑰群組授予來的；同一把金鑰合成一筆，`direct` / `groups` 說它從哪來。
    // Direct entries plus the ones from key group grants, one item per key; `direct` / `groups` say why it is here.
    let entries = db::device_keys::effective_entries_for_tunnel(&state.db, t.id).await?;
    let direct: Vec<&db::device_keys::Entry> = entries.iter().filter(|e| e.is_direct()).collect();
    let in_list: BTreeSet<i64> = direct.iter().filter(|e| e.user_id == user_id).map(|e| e.user_key_id).collect();
    let my_restrictions: HashMap<i64, Option<Vec<i64>>> = direct.iter().filter(|e| e.user_id == user_id).map(|e| (e.user_key_id, e.account_ids())).collect();
    let mut names: HashMap<i64, String> = HashMap::new();
    let mut entry_values = Vec::new();
    let grouped = by_key(&entries);
    for (_, list) in grouped.iter().filter(|(_, l)| manager || l.first().is_some_and(|e| e.user_id == user_id)) {
        let Some(&e) = list.first() else { continue };
        let direct_entry = list.iter().find(|e| e.is_direct()).copied();
        let parsed = parse_public_key(&e.key);
        if let std::collections::hash_map::Entry::Vacant(slot) = names.entry(e.added_by_id) {
            let n = db::users::by_id(&state.db, e.added_by_id).await?.map(|u| u.username).unwrap_or_default();
            slot.insert(n);
        }
        entry_values.push(json!({
            "user_key_id": e.user_key_id,
            "name": e.name,
            "fingerprint": parsed.as_ref().map(|p| p.fingerprint.clone()),
            "key_type": parsed.as_ref().map(|p| p.label),
            "owner": { "id": e.user_id, "username": e.owner_username },
            "mine": e.user_id == user_id,
            // 擁有者的帳號停用了：還在清單上，但已不在（或正在離開）裝置上。/ The owner is disabled: listed, off the device.
            "owner_disabled": !e.owner_active,
            "added_by": names.get(&e.added_by_id),
            "created_at": db_to_iso(&e.created_at, tz),
            "accounts": direct_entry.and_then(|d| d.account_ids()),
            "direct": direct_entry.is_some(),
            "groups": group_sources(list),
            "targets": parsed.map(|p| snap.targets(&p.bare)).unwrap_or_default(),
        }));
    }
    let my_via: HashMap<i64, Vec<Value>> = grouped.iter().filter(|(_, l)| l.first().is_some_and(|e| e.user_id == user_id)).map(|(k, l)| (*k, group_sources(l))).collect();
    let owners: HashMap<i64, String> = entries.iter().map(|e| (e.user_id, e.owner_username.clone())).collect();
    let removals: Vec<Value> = if manager {
        let mut out = Vec::new();
        for i in snap.removals() {
            let owner = match i.user_id {
                Some(uid) => match owners.get(&uid) {
                    Some(n) => Some(n.clone()),
                    None => db::users::by_id(&state.db, uid).await?.map(|u| u.username),
                },
                None => None,
            };
            let failed = snap.sync.get(&i.username).filter(|s| !s.ok);
            out.push(json!({
                "username": i.username,
                "fingerprint": i.fingerprint,
                "owner": owner,
                "status": if failed.is_some() { "error" } else { "pending" },
                "error": failed.and_then(|s| s.error.clone()),
            }));
        }
        out
    } else {
        vec![]
    };
    let sync: Vec<Value> = snap
        .sync
        .values()
        .filter(|s| manager || accounts.contains(&s.username))
        .map(|s| json!({ "username": s.username, "ok": s.ok, "error": s.error, "synced_at": db_to_iso(&s.synced_at, tz) }))
        .collect();
    let my_groups_of = db::groups::key_groups_of(&state.db, user_id).await?;
    let my_keys: Vec<Value> = db::keys::user_keys(&state.db, user_id)
        .await?
        .iter()
        .map(|k| {
            let p = parse_public_key(&k.key);
            json!({
                "id": k.id,
                "name": k.host_friendly_name,
                "fingerprint": p.as_ref().map(|p| p.fingerprint.clone()),
                "key_type": p.as_ref().map(|p| p.label),
                "in_list": in_list.contains(&k.id),
                "expired": k.expired(),
                "accounts": my_restrictions.get(&k.id).cloned().flatten(),
                "group_id": my_groups_of.get(&k.id).and_then(|g| g.first()),
                "group_ids": my_groups_of.get(&k.id).cloned().unwrap_or_default(),
                "via_groups": my_via.get(&k.id).cloned().unwrap_or_default(),
            })
        })
        .collect();
    let my_key_groups = my_key_groups_here(state, user_id, t.id, &my_groups_of).await?;
    let view_accounts = visible_accounts(state, t, user_id, manager, &snap.desired).await?;
    let view = build_view(state, t, &snap, &view_accounts, user_id, manager, delegated).await?;
    let platform = match state.device_keys.cached_platform(Device::of(t)) {
        Some(p) => {
            let held = p.error.is_some() && dk::windows_signs(state, t).await?;
            Some(json!({ "windows": p.windows, "error": p.error, "held": held }))
        }
        None => None,
    };
    let reply = json!({
        "tunnel": { "id": t.id, "host_friendly_name": t.host_friendly_name, "online": dk::online(state, t.reverse_port), "role": eff.label() },
        "view": { "accounts": view },
        "platform": platform,
        "can_manage": manager,
        "accounts": accounts,
        "account_ids": account_ids,
        "entries": entry_values,
        "removals": removals,
        "sync": sync,
        "my_keys": my_keys,
        "my_key_groups": my_key_groups,
        "people": if manager { people_here(state, t).await? } else { vec![] },
    });
    // 組回應時（讀裝置可能要一陣子）權限又變了：管理者才有的資料不能交出去，用現在的權限重組一次（那次不會再是管理者，不會再遞迴）。
    // The permission changed while the reply was built (reading the device can take a while): manager-only data must not
    // go out, so build it once more with the permission now (no longer a manager, so it does not recurse again).
    if manager && !permissions::effective_for(&state.db, user_id, t).await?.is_some_and(|e| e.satisfies(Permission::Admin)) {
        return Box::pin(device_json(state, user_id, t, delegated)).await;
    }
    Ok(reply)
}

/// 管理者看「別人的金鑰」時要知道那個人怎麼拿到這條通道：擁有者、直接分享或經由群組（權限、到期、帳號停用了沒有）。
/// 清單上別人的金鑰是他們用自己的分享加進來的；分享一結束，金鑰也會被拿掉。只給管理者。
/// For a manager looking at other people's keys: how each person has this tunnel — the owner, a direct share or one
/// through a group (permission, end, whether the account is disabled). Others' keys on the list were added through
/// their own share, and leave when it ends. Managers only.
async fn people_here(state: &AppState, t: &Tunnel) -> ApiResult<Vec<Value>> {
    let via = db::group_shares::row_groups(&state.db, t.id).await?;
    // 每個人經由的「每一條」群組分享（同一個人可能在好幾個分享到這裡的群組裡，權限、到期各不同；暫停的不算）。
    // Every group share each person holds the tunnel through (one person may be in several shared groups, each with its own
    // permission and end; paused ones don't count).
    let active = crate::group_shares::active_shares(state).await?;
    let mut paths: HashMap<i64, Vec<Value>> = HashMap::new();
    for gs in db::group_shares::for_tunnel(&state.db, t.id).await? {
        if !active.contains(&gs.id) {
            continue;
        }
        let Some(group) = db::features::sharing_group(&state.db, gs.group_id).await? else { continue };
        for (uid, _) in db::group_shares::member_names(&state.db, gs.group_id).await? {
            // 分享的人不從自己的群組分享拿到（同 `group_shares` 的規則）。/ The sharer gets nothing from their own group share (as `group_shares`).
            if Some(uid) == gs.shared_by_id {
                continue;
            }
            paths.entry(uid).or_default().push(json!({
                "group": group.label(),
                "permission": gs.permission_type,
                "expires_at": gs.expires_at.as_deref().map(crate::util::db_to_iso_utc_z),
            }));
        }
    }
    let mut out = Vec::new();
    if let Some(owner) = db::users::by_id(&state.db, t.user_id).await? {
        out.push(json!({ "id": owner.id, "username": owner.username, "access": "owner", "is_active": owner.is_active }));
    }
    let now = crate::util::now_db();
    for s in db::sharing::for_tunnel(&state.db, t.id).await? {
        // 分享已經到期、只是還沒被收掉（清理每 30 秒跑一次）：他已經進不來，金鑰也正在被拿掉，不列——面板就會說
        // 「已經沒有存取權」，而不是「分享到 <過去的時間>」。
        // A share past its end that the 30 s cleanup has not taken yet: the person is already out and their keys are
        // being removed, so it is not listed — the panel then says "no access any more" instead of "shared until
        // <a time in the past>".
        if s.expires_at.as_deref().is_some_and(|e| e <= now.as_str()) {
            continue;
        }
        out.push(json!({
            "id": s.shared_with_id,
            "username": s.username,
            "access": "share",
            "permission": s.permission(),
            "via_group": via.get(&s.id).map(|(_, _, name)| name.clone()),
            "expires_at": s.expires_at.as_deref().map(crate::util::db_to_iso_utc_z),
            "is_active": s.is_active,
            // 他拿到這條通道的每一條路：直接分享（`direct`）與每個群組分享（`groups`）。要讓他進不來，每一條都要結束。
            // Every way they have the tunnel: a direct share (`direct`) and each group share (`groups`). Keeping them out
            // means ending every one.
            // （到期但還沒被收掉的分享在上面就跳過了。）/ (A share past its end, not reaped yet, was skipped above.)
            "direct": s.group_share_id.is_none(),
            "groups": paths.remove(&s.shared_with_id).unwrap_or_default(),
        }));
    }
    Ok(out)
}

/// 面板的「你的金鑰群組」：每組有幾把金鑰、有沒有直接授予這台裝置、經由我的哪個通道群組授予了。
/// The panel's "your key groups": key count, a direct grant to this device, and grants through my tunnel group.
async fn my_key_groups_here(state: &AppState, user_id: i64, tunnel_id: i64, groups_of: &HashMap<i64, Vec<i64>>) -> ApiResult<Vec<Value>> {
    let groups = db::groups::key_groups(&state.db, user_id).await?;
    if groups.is_empty() {
        return Ok(vec![]);
    }
    let grants = db::groups::grants_of_user(&state.db, user_id).await?;
    let my_tunnel_group = db::groups::tunnel_group_of(&state.db, user_id).await?.get(&tunnel_id).copied();
    Ok(groups
        .iter()
        .map(|g| {
            let direct = grants.iter().find(|gr| gr.key_group_id == g.id && gr.tunnel_id == Some(tunnel_id));
            let via = grants.iter().find(|gr| gr.key_group_id == g.id && gr.tunnel_group_id.is_some() && gr.tunnel_group_id == my_tunnel_group);
            json!({
                "id": g.id,
                "name": g.name,
                "key_count": groups_of.values().filter(|v| v.contains(&g.id)).count(),
                "grant": direct.map(|gr| json!({ "id": gr.id, "accounts": gr.account_names() })),
                "via_tunnel_group": via.map(|gr| json!({ "id": gr.tunnel_group_id, "name": gr.tunnel_group_name, "grant_id": gr.id, "accounts": gr.account_names() })),
            })
        })
        .collect())
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/device-keys", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::DeviceKeys), (status = 404, body = super::schemas::ErrorBody)))]
async fn show(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (t, _) = access(&state, me.id, id).await?;
    Ok(Json(device_json(&state, me.id, &t, &delegated).await?))
}

/// `accounts`：沒給 / null = 每個允許的帳號；否則是這條隧道的 username id（非空、去重、排序），不是的回 400 `bad_accounts`。
/// 選到擁有者不被允許的帳號也存（只是不生效），權限放寬時就會裝上去。
/// `accounts`: absent / null = every allowed account; else username ids of this tunnel (non-empty, deduplicated,
/// sorted), 400 `bad_accounts` otherwise. Ids outside the owner's allow-list are kept (unused until access widens).
async fn chosen_accounts(state: &AppState, t: &Tunnel, body: &Value) -> ApiResult<Option<Vec<i64>>> {
    let bad = || coded(StatusCode::BAD_REQUEST, "bad_accounts", "accounts must be null or a non-empty list of this device's login account ids");
    let list = match body.get("accounts") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err(bad()),
    };
    let known: BTreeSet<i64> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.id).collect();
    let mut ids = BTreeSet::new();
    for v in list {
        let id = v.as_i64().filter(|i| known.contains(i)).ok_or_else(bad)?;
        ids.insert(id);
    }
    Ok(Some(ids.into_iter().collect()))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-keys", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::DeviceKeysAdd, responses((status = 200, body = super::schemas::DeviceKeys), (status = 400, description = "Missing ids, a key that is not yours, or bad account ids (code bad_accounts)", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn add(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<(super::notify::Unchanged, Json<Value>)> {
    let (t, _) = access(&state, me.id, id).await?;
    let ids: Vec<i64> = match body.get("user_key_ids") {
        Some(Value::Array(a)) if !a.is_empty() => a.iter().filter_map(Value::as_i64).collect(),
        _ => return Err(coded(StatusCode::BAD_REQUEST, "user_key_ids_required", "user_key_ids must be a non-empty list of your key ids")),
    };
    for kid in &ids {
        // 只能放自己的金鑰。/ Only your own keys.
        if db::keys::user_key_by_id(&state.db, me.id, *kid).await?.is_none() {
            return Err(coded(StatusCode::BAD_REQUEST, "not_your_key", format!("Key {kid} is not one of your keys")));
        }
    }
    let accounts = chosen_accounts(&state, &t, &body).await?;
    // 有沒有改到，看寫入本身（加進了一列、改了帳號），不是前後比：別人同時的寫入不會讓這次看起來「沒改」。
    // Whether it changed anything is what the writes themselves report (a row added, accounts changed), not a
    // before / after comparison: someone else's write in between cannot make this one look like a no-op.
    let mut same = true;
    for kid in ids {
        let added = db::device_keys::add_entry(&state.db, t.id, kid, me.id, me.id, accounts.as_deref()).await?;
        // 已在清單上又帶了 accounts：改成這次的選擇。/ Already listed and `accounts` given: take the new choice.
        let changed = added || (body.get("accounts").is_some() && db::device_keys::set_entry_accounts(&state.db, t.id, kid, accounts.as_deref()).await?);
        same &= !changed;
    }
    if !same {
        state.device_keys.kick(t.id);
    }
    Ok((super::notify::unchanged_if(same), Json(device_json(&state, me.id, &t, &delegated).await?)))
}

#[utoipa::path(patch, path = "/api/reverse/server/{id}/device-keys/{key_id}", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("key_id" = i64, Path, description = "User key id")), request_body = super::schemas::DeviceKeyAccounts, responses((status = 200, body = super::schemas::DeviceKeys), (status = 400, description = "Bad account ids (code bad_accounts)", body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn set_accounts(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path((id, key_id)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<(super::notify::Unchanged, Json<Value>)> {
    let (t, eff) = access(&state, me.id, id).await?;
    let entry = db::device_keys::entries_for_tunnel(&state.db, t.id).await?.into_iter().find(|e| e.user_key_id == key_id);
    let Some(entry) = entry else { return Err(ApiError::not_found("This key is not in the device's key list")) };
    if entry.user_id != me.id {
        require_manager(eff)?;
    }
    let accounts = chosen_accounts(&state, &t, &body).await?;
    let same = !db::device_keys::set_entry_accounts(&state.db, t.id, key_id, accounts.as_deref()).await?;
    if !same {
        state.device_keys.kick(t.id);
    }
    Ok((super::notify::unchanged_if(same), Json(device_json(&state, me.id, &t, &delegated).await?)))
}

#[utoipa::path(delete, path = "/api/reverse/server/{id}/device-keys/{key_id}", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("key_id" = i64, Path, description = "User key id")), responses((status = 200, body = super::schemas::DeviceKeys), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn remove(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path((id, key_id)): Path<(i64, i64)>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    let entry = db::device_keys::entries_for_tunnel(&state.db, t.id).await?.into_iter().find(|e| e.user_key_id == key_id);
    let Some(entry) = entry else { return Err(ApiError::not_found("This key is not in the device's key list")) };
    if entry.user_id != me.id {
        require_manager(eff)?;
    }
    db::device_keys::delete_entry(&state.db, t.id, key_id).await?;
    state.device_keys.kick(t.id);
    Ok(Json(device_json(&state, me.id, &t, &delegated).await?))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-keys/sync", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::DeviceKeys), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "Device offline (code device_offline); or the tunnel is being deleted (code deleting)", body = super::schemas::ErrorBody)))]
async fn sync_now(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    // 同步在自己的 task 裡跑完：請求被切斷（關分頁、前面的代理逾時）時 handler 的 future 會被丟掉，同步不能停在「紀錄寫了、
    // 檔案還沒寫」的中間。
    // The sync finishes in a task of its own: when the request is cut (a closed tab, a proxy timing out) the handler's
    // future is dropped, and the sync must not stop half way between the record and the file.
    let (st, tunnel_id) = (state.clone(), t.id);
    let outcome = tokio::spawn(async move { dk::sync_tunnel(&st, tunnel_id, true).await }).await.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")))?;
    match outcome.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))? {
        dk::SyncOutcome::Offline => Err(coded(StatusCode::CONFLICT, "device_offline", "The device is offline; changes will be applied when it reconnects.")),
        dk::SyncOutcome::Deleting => Err(deleting()),
        dk::SyncOutcome::Done { .. } => {
            // 同步只碰有金鑰要處理的帳號；面板上的其他帳號也要重讀，「裝置上實際有什麼」才是現在的。
            // The sync only touches accounts with work to do; re-read the rest so the panel shows the device as it is now.
            let desired = dk::desired(&state.db, &t).await?;
            let accounts = visible_accounts(&state, &t, me.id, eff.satisfies(Permission::Admin), &desired).await?;
            refresh_snapshots(&state, &t, &accounts, FRESH).await;
            Ok(Json(device_json(&state, me.id, &t, &delegated).await?))
        }
    }
}

/// 平台分不出來、這台又有 Windows 的跡象：不知道帳號讀哪個檔，手動移除與還原都不寫（同步這時也不寫，見
/// `device_keys::sync_tunnel`）。/ The platform cannot be told on a device with signs of Windows: which file the account
/// reads is unknown, so a manual removal or restore writes nothing (nor does the sync, see `device_keys::sync_tunnel`).
async fn refuse_unknown_platform(state: &AppState, t: &db::tunnels::Tunnel, platform: &dk::platform::Platform) -> ApiResult<()> {
    if platform.error.is_some() && dk::windows_signs(state, t).await? {
        return Err(coded(StatusCode::CONFLICT, "platform_unknown", "Telepy cannot tell yet which accounts on this Windows device are administrators, so it cannot tell which key file to change. Try again once the device answers."));
    }
    Ok(())
}

/// 通道正在刪除時的回答（與刪除本身的 409 同一個 code）。/ The answer while the tunnel is being deleted (the same code
/// as the delete's own 409).
fn deleting() -> ApiError {
    coded(StatusCode::CONFLICT, "deleting", "This tunnel is being deleted.")
}

/// 稽核用：bare → (金鑰 id, 金鑰名, 擁有者)。
async fn telepy_keys(state: &AppState) -> ApiResult<HashMap<String, (i64, String, String)>> {
    Ok(db::keys::all_with_owner(&state.db)
        .await?
        .into_iter()
        .filter_map(|(id, key, name, _uid, username)| parse_public_key(&key).map(|p| (p.bare, (id, name, username))))
        .collect())
}

/// 稽核要讀的帳號：隧道上的 OS 帳號 ∪ Telepy 裝過金鑰的帳號。
async fn audit_accounts(state: &AppState, t: &Tunnel) -> ApiResult<Vec<String>> {
    let mut set: BTreeSet<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
    set.extend(db::device_keys::installed_for_tunnel(&state.db, t.id).await?.into_iter().map(|i| i.username));
    Ok(set.into_iter().collect())
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/authorized-keys", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::AuthorizedKeysAudit), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "Device offline (code device_offline)", body = super::schemas::ErrorBody)))]
async fn audit(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    require_manager(eff)?;
    if !dk::online(&state, t.reverse_port) {
        return Err(coded(StatusCode::CONFLICT, "device_offline", "The device is offline."));
    }
    let accounts = audit_accounts(&state, &t).await?;
    let service: BTreeSet<String> = dk::service_bares(&state, t.id).await?;
    let telepy = telepy_keys(&state).await?;
    let snap = snapshot(&state, &t).await?;
    let managed: BTreeSet<(String, String)> = snap.installed.iter().map(|i| (i.username.clone(), i.key_bare.clone())).collect();

    let dev = Device::of(&t);
    let reads = accounts.iter().map(|acct| {
        let state = state.clone();
        let acct = acct.clone();
        async move {
            let r = async {
                let f: AuthorizedKeysFile = AuthorizedKeysFile::open(&state, &acct, dev, false, false).await?;
                let exists = f.exists();
                anyhow::Ok((exists, f.read().await?))
            }
            .await;
            (acct, r)
        }
    });
    let results = tokio::time::timeout(AUDIT_TIMEOUT, futures::future::join_all(reads))
        .await
        .map_err(|_| coded(StatusCode::GATEWAY_TIMEOUT, "timeout", "Timed out reading authorized_keys from the device."))?;

    let mut out = Vec::new();
    for (acct, r) in results {
        match r {
            Err(e) => out.push(json!({ "username": acct, "ok": false, "error": format!("{e:#}"), "exists": false, "lines": [] })),
            Ok((exists, content)) => {
                let lines: Vec<Value> = parse_authorized_keys(&content)
                    .into_iter()
                    .filter(|l| !l.raw.trim().is_empty() && !l.raw.trim_start().starts_with('#'))
                    .map(|l| {
                        let Some(k) = l.key else {
                            return json!({ "line_no": l.line_no, "kind": "invalid", "raw": l.raw.chars().take(120).collect::<String>() });
                        };
                        let in_list = snap.desired.get(&acct).is_some_and(|d| d.contains_key(&k.bare));
                        let (kind, owner) = if service.contains(&k.bare) {
                            ("service", None)
                        } else if managed.contains(&(acct.clone(), k.bare.clone())) {
                            ("managed", telepy.get(&k.bare))
                        } else if let Some(o) = telepy.get(&k.bare) {
                            ("telepy_user", Some(o))
                        } else {
                            ("unknown", None)
                        };
                        json!({
                            "line_no": l.line_no,
                            "kind": kind,
                            "key_type": k.label,
                            "bits": k.bits,
                            "fingerprint": k.fingerprint,
                            "comment": if k.comment.is_empty() { None } else { Some(k.comment) },
                            "options": l.options,
                            "in_list": in_list,
                            "owner": owner.map(|(_, _, u)| u.clone()),
                            "key_name": owner.map(|(_, n, _)| n.clone()),
                        })
                    })
                    .collect();
                out.push(json!({ "username": acct, "ok": true, "error": null, "exists": exists, "lines": lines }));
            }
        }
    }
    Ok(Json(json!({ "tunnel_id": t.id, "accounts": out })))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/authorized-keys/remove", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::AuthorizedKeyRemove, responses((status = 200, body = super::schemas::AuthorizedKeyRemoved), (status = 400, description = "Service key (code service_key) or bad request", body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "In the device key list (code in_key_list) or device offline (code device_offline); or the tunnel is being deleted (code deleting); or which accounts are Windows administrators cannot be told yet (code platform_unknown)", body = super::schemas::ErrorBody)))]
async fn audit_remove(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    require_manager(eff)?;
    // `fingerprint`：一把（找不到 / 不能移時回錯誤）；`fingerprints`：一次多把，不能移的列在 `skipped`。
    // One key (errors as before) or a batch (`fingerprints`; what can't be removed is listed in `skipped`).
    let batch = body.get("fingerprints").is_some();
    let fps = if batch { batch_fingerprints(&body)? } else { json_str(&body, "fingerprint").into_iter().collect() };
    let (Some(acct), false) = (json_str(&body, "username"), fps.is_empty()) else {
        return Err(coded(StatusCode::BAD_REQUEST, "bad_request", "username and fingerprint are required"));
    };
    if !audit_accounts(&state, &t).await?.contains(&acct) {
        return Err(ApiError::not_found("Unknown account for this tunnel"));
    }
    if !dk::online(&state, t.reverse_port) {
        return Err(coded(StatusCode::CONFLICT, "device_offline", "The device is offline."));
    }
    let held = state.device_keys.lock_device(&state, t.id).await.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    // 刪除中的通道不再改裝置上的金鑰檔（同 `sync_tunnel`；拿到鎖之後才看）。/ No key file changes on a tunnel being
    // deleted (as `sync_tunnel`; checked once the lock is held).
    if operation::changing(&t) == Some(Kind::Delete) {
        return Err(deleting());
    }
    // 平台只問一次：開檔與「哪些帳號共用這個檔」用同一份答案。/ The platform is asked once: opening the file and
    // "which accounts share it" use the same answer.
    let platform = state.device_keys.platform(&state, Device::of(&t), &acct).await;
    refuse_unknown_platform(&state, &t, &platform).await?;
    let file = AuthorizedKeysFile::open_on(&state, &acct, Device::of(&t), false, true, &platform).await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
    held.still_holds(&state, t.id).await.map_err(|e| coded(StatusCode::CONFLICT, "device_error", format!("{e:#}")))?;
    let content = file.read().await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
    // 每一條通道的服務金鑰都保護（不只這條的）：移掉、之後又還原的話，會在那條通道刪除後把它裝回去（#734）。
    // Every tunnel's service key is protected (not only this one's): removed and later restored, it would come back
    // after that tunnel's delete (#734).
    let service: BTreeSet<String> = dk::all_service_bares(&state).await?;
    let desired: BTreeMap<String, _> = dk::desired(&state.db, &t).await?;
    let mut listed: BTreeSet<String> = desired.get(&acct).map(|d| d.keys().cloned().collect()).unwrap_or_default();
    // 共用同一個檔的別的帳號（Windows 管理員）還要的金鑰也算「在清單上」：從這個帳號的卡片移掉它，等於把那個帳號的拿掉。
    // Keys the accounts sharing this file (Windows administrators) still want count as listed too: removing one from
    // this account's card would take it from that account.
    listed.extend(dk::mates_keys(&platform, &acct, &desired));
    let plan = plan_removal(&content, &fps, &service, &listed);
    if !batch {
        match plan.skipped.first().map(|(_, code)| *code) {
            Some("not_found") => return Err(ApiError::not_found("That key is not in this account's authorized_keys")),
            Some("service_key") => return Err(coded(StatusCode::BAD_REQUEST, "service_key", "This is Telepy's service key; removing it would cut Telepy off from this account.")),
            Some(_) => return Err(coded(StatusCode::CONFLICT, "in_key_list", "This key is in the device's key list; remove it from the list instead.")),
            None => {}
        }
    }
    let mut removed = 0;
    let mut removal_id = None;
    if !plan.remove.is_empty() {
        let (new, lines) = remove_key_lines(&content, &plan.remove);
        file.write(&new).await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
        // 只有記在這個檔（或沒記檔案）的紀錄跟著走：記在別的檔的那份還在那個檔裡，紀錄拿掉就再也沒人移得掉。/ Only records
        // of this very file (or with no file) go: a record of another file still has its line there, and without the
        // record nothing could ever remove it.
        let records = db::device_keys::installed_for_tunnel(&state.db, t.id).await?;
        for bare in &plan.remove {
            if records.iter().any(|r| r.username == acct && &r.key_bare == bare && r.file.as_deref().is_none_or(|f| f == file.path())) {
                db::device_keys::installed_delete(&state.db, t.id, &acct, bare).await?;
            }
        }
        removed = lines.len();
        // 記下移掉的行，7 天內可還原。/ Keep the removed lines so the removal can be undone for 7 days.
        let machine = dk::machine_key(&state, t.id).await.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
        let removal = db::device_keys::NewRemoval { username: &acct, file: file.path(), machine: &machine, lines: &lines, keys: plan.remove.len(), removed_by_id: me.id, removed_by: &me.username };
        removal_id = Some(db::device_keys::removal_insert(&state.db, t.id, removal).await?);
        tracing::info!(tunnel_id = t.id, account = %acct, keys = plan.remove.len(), lines = removed, by = %me.username, "device keys: removed keys from authorized_keys");
        let audience = super::notify::tunnel_audience(&state, &t).await?;
        state.hub.notify_users(audience, &json!({ "action": "DEVICE-KEYS-UPDATED", "tunnel_id": t.id }));
    }
    let skipped: Vec<Value> = plan.skipped.iter().map(|(fp, code)| json!({ "fingerprint": fp, "code": code })).collect();
    Ok(Json(json!({ "removed": removed, "keys": plan.remove.len(), "skipped": skipped, "removal_id": removal_id })))
}

fn removal_json(r: &db::device_keys::Removal, tz: i32) -> Value {
    json!({
        "id": r.id,
        "username": r.username,
        "keys": r.keys,
        "lines": r.raw_lines().len(),
        "removed_by": r.removed_by,
        "removed_at": db_to_iso(&r.removed_at, tz),
        "restored_at": r.restored_at.as_deref().map(|at| db_to_iso(at, tz)),
    })
}

/// 面板的「最近的移除」最多列這麼多筆。/ How many recent removals the panel lists.
const REMOVALS_LIMIT: i64 = 50;

#[utoipa::path(get, path = "/api/reverse/server/{id}/authorized-keys/removals", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::AuthorizedKeyRemovals), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn audit_removals(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    require_manager(eff)?;
    let tz = state.config.tz_offset_minutes;
    let rows = db::device_keys::removals_for_tunnel(&state.db, t.id, REMOVALS_LIMIT).await?;
    Ok(Json(json!({ "tunnel_id": t.id, "retention_days": db::device_keys::REMOVAL_RETENTION_DAYS, "removals": rows.iter().map(|r| removal_json(r, tz)).collect::<Vec<_>>() })))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/authorized-keys/restore/{removal_id}", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("removal_id" = i64, Path, description = "Removal record id (from the remove response or the removals list)")), responses((status = 200, body = super::schemas::AuthorizedKeyRestored), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "Device offline (code device_offline); or the tunnel is being deleted (code deleting); or which accounts are Windows administrators cannot be told yet (code platform_unknown); or the lines came from another file or machine (code file_moved / machine_changed)", body = super::schemas::ErrorBody)))]
async fn audit_restore(State(state): State<AppState>, AuthUser(me): AuthUser, Path((id, removal_id)): Path<(i64, i64)>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    require_manager(eff)?;
    let Some(record) = db::device_keys::removal_by_id(&state.db, t.id, removal_id).await? else {
        return Err(ApiError::not_found("No such removal (records are kept for 7 days)"));
    };
    if !dk::online(&state, t.reverse_port) {
        return Err(coded(StatusCode::CONFLICT, "device_offline", "The device is offline."));
    }
    let held = state.device_keys.lock_device(&state, t.id).await.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    // 刪除中的通道不再改裝置上的金鑰檔（同 `sync_tunnel`；拿到鎖之後才看）。/ No key file changes on a tunnel being
    // deleted (as `sync_tunnel`; checked once the lock is held).
    if operation::changing(&t) == Some(Kind::Delete) {
        return Err(deleting());
    }
    let platform = state.device_keys.platform(&state, Device::of(&t), &record.username).await;
    refuse_unknown_platform(&state, &t, &platform).await?;
    let file = AuthorizedKeysFile::open_on(&state, &record.username, Device::of(&t), true, true, &platform).await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
    held.still_holds(&state, t.id).await.map_err(|e| coded(StatusCode::CONFLICT, "device_error", format!("{e:#}")))?;
    // 只寫回當初移除的那個檔（#734）：帳號現在讀的若已經是別的檔（升級成管理員、家目錄搬了），寫進去等於在別的地方授權。
    // Written back only to the file the lines were removed from (#734): if the account now reads another file (promoted
    // to administrator, a moved home), writing there would authorize the lines somewhere else.
    // 換了機器（接受了新的 host key）：同一個路徑也是另一台的檔，不寫。記這兩欄之前的移除說不出是哪個檔，也不寫。
    // Another machine (a new host key accepted): the same path is another machine's file, so nothing is written. A
    // removal made before these were recorded cannot tell which file it came from: nothing either.
    let machine_now = dk::machine_key(&state, t.id).await.map_err(|e| ApiError::error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    // 一定要有、而且是同一台。/ It must be there and be the same machine.
    if record.machine.as_deref() != Some(machine_now.as_str()) {
        return Err(coded(StatusCode::CONFLICT, "machine_changed", "These lines were removed on the machine this tunnel led to before its host key changed; nothing was restored."));
    }
    match record.file.as_deref() {
        Some(from) if from == file.path() => {}
        Some(from) => return Err(coded(StatusCode::CONFLICT, "file_moved", format!("These lines were removed from {from}, which this account no longer uses; nothing was restored."))),
        None => return Err(coded(StatusCode::CONFLICT, "file_moved", "This removal does not say which file it came from (it is older than that record), so nothing was restored.")),
    }
    let content = file.read().await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
    let r = restore_lines(&content, &record.raw_lines());
    if let Some(new) = &r.content {
        file.write(new).await.map_err(|e| coded(StatusCode::BAD_GATEWAY, "device_error", format!("{e:#}")))?;
        tracing::info!(tunnel_id = t.id, account = %record.username, lines = r.restored, by = %me.username, "device keys: restored removed lines to authorized_keys");
        let audience = super::notify::tunnel_audience(&state, &t).await?;
        state.hub.notify_users(audience, &json!({ "action": "DEVICE-KEYS-UPDATED", "tunnel_id": t.id }));
    }
    db::device_keys::removal_mark_restored(&state.db, record.id).await?;
    Ok(Json(json!({ "restored": r.restored, "skipped": r.skipped, "username": record.username })))
}

/// 一次最多移除幾把（1 MiB 的檔案大約一萬把 Ed25519）。/ Batch cap (a 1 MiB file holds about 10k Ed25519 keys).
const MAX_BATCH: usize = 10_000;

/// `fingerprints`：非空、全是字串、不超過 `MAX_BATCH`；重複的只留一個（保留順序）。
fn batch_fingerprints(body: &Value) -> ApiResult<Vec<String>> {
    let bad = || coded(StatusCode::BAD_REQUEST, "bad_request", format!("fingerprints must be a list of 1 to {MAX_BATCH} fingerprints"));
    let list = body.get("fingerprints").and_then(Value::as_array).filter(|l| !l.is_empty() && l.len() <= MAX_BATCH).ok_or_else(bad)?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let fp = v.as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?;
        if seen.insert(fp) {
            out.push(fp.to_string());
        }
    }
    Ok(out)
}

/// `fingerprints`：1 到 [`ssh_check::MAX_OFFERED`] 個 OpenSSH SHA256 指紋（去掉結尾的 `=`、去重、保留順序）。
/// `fingerprints`: 1 to [`ssh_check::MAX_OFFERED`] OpenSSH SHA256 fingerprints (trailing `=` dropped, deduplicated, order kept).
fn offered_fingerprints(body: &Value) -> ApiResult<Vec<String>> {
    let bad = || coded(StatusCode::BAD_REQUEST, "bad_fingerprints", format!("fingerprints must be a list of up to {} SHA256 fingerprints", ssh_check::MAX_OFFERED));
    let list = match body.get("fingerprints") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Array(l)) if l.len() <= ssh_check::MAX_OFFERED => l,
        _ => return Err(bad()),
    };
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for v in list {
        let fp = v.as_str().filter(|s| ssh_check::valid_fingerprint(s)).ok_or_else(bad)?.trim_end_matches('=').to_string();
        if !out.contains(&fp) {
            out.push(fp);
        }
    }
    Ok(out)
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/ssh-check", tag = "Device Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::SshCheckRequest, responses((status = 200, body = super::schemas::SshCheck), (status = 400, description = "Bad fingerprints (code bad_fingerprints)", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn ssh_check(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    let offered = offered_fingerprints(&body)?;
    let tz = state.config.tz_offset_minutes;
    let allowed = permissions::allowed_usernames(&state.db, me.id, &t).await?;
    // 帳號：給了就照給的（不允許也照實回答），沒給就跟終端機一樣挑（預設 / 唯一的那個）。
    // The account: as given (even one you may not use, answered as such), else picked like the terminal does.
    let account: Option<String> = match body.get("account").and_then(Value::as_str).map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => Some(a.to_string()),
        None => permissions::choose_username(&allowed, t.default_username_id, None, &t.host_friendly_name).ok(),
    };
    let account_row = match &account {
        Some(a) => db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().find(|u| &u.username == a),
        None => None,
    };
    let account_allowed = account.as_ref().is_some_and(|a| allowed.iter().any(|u| &u.username == a));

    // 送出的金鑰裡哪幾把是我的（照送出的順序）。/ Which offered keys are mine, in offered order.
    let keys = db::keys::user_keys(&state.db, me.id).await?;
    let parsed: Vec<(&db::keys::UserKey, crate::device_keys::authorized_keys::ParsedKey)> = keys.iter().filter_map(|k| parse_public_key(&k.key).map(|p| (k, p))).collect();
    let mine: Vec<&(&db::keys::UserKey, crate::device_keys::authorized_keys::ParsedKey)> = offered.iter().filter_map(|fp| parsed.iter().find(|(_, p)| &p.fingerprint == fp)).collect();
    let keys_off = !state.features.allowed(&me, crate::features::Feature::KeysPersonal).await?;
    let gateway = ssh_check::gateway_state(keys_off, &mine.iter().map(|(k, p)| ssh_check::Mine { fingerprint: p.fingerprint.clone(), expired: k.expired() }).collect::<Vec<_>>());
    let key_json = |k: &db::keys::UserKey, p: &crate::device_keys::authorized_keys::ParsedKey| {
        json!({ "id": k.id, "name": k.host_friendly_name, "fingerprint": p.fingerprint, "key_type": p.label, "expired": k.expired(), "expires_at": k.expires_at.as_deref().map(|e| db_to_iso(e, tz)) })
    };

    // 裝置那一關：只看過得了 gateway 的金鑰（沒到期的）；挑最可能進得去的那把。
    // The device hop: only keys that pass the gateway (unexpired); the one most likely to get in.
    let mut device = ssh_check::DeviceState::Unknown;
    let mut device_key: Option<Value> = None;
    let mut device_error: Option<String> = None;
    let mut entry_accounts: Option<Option<Vec<i64>>> = None;
    let mut file_read_at: Option<String> = None;
    if let (ssh_check::GatewayState::Ok, true, Some(acct)) = (gateway, account_allowed, account.as_deref()) {
        let snap = snapshot(&state, &t).await?;
        // 讀失敗的不算（快照記在這條通道底下，同一個 port 以前那條的撿不到）。/ Failed reads do not count (snapshots are
        // kept per tunnel, so an earlier tunnel on the same port cannot be picked up).
        let file = state.device_keys.snapshot(Device::of(&t), acct).filter(|s| s.error.is_none());
        file_read_at = file.as_ref().map(|s| s.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        let in_file: Option<BTreeSet<String>> = file.map(|s| parse_authorized_keys(s.content.as_deref().unwrap_or("")).into_iter().filter_map(|l| l.key.map(|k| k.bare)).collect());
        let candidates: Vec<_> = mine.iter().filter(|(k, _)| !k.expired()).collect();
        let states: Vec<(ssh_check::DeviceState, Option<String>)> = candidates
            .iter()
            .map(|(_, p)| {
                let target = snap.targets(&p.bare).into_iter().find(|v| v["username"] == acct);
                let status = target.as_ref().and_then(|v| v["status"].as_str().map(str::to_string));
                let error = target.as_ref().and_then(|v| v["error"].as_str().map(str::to_string));
                (ssh_check::device_state(status.as_deref(), in_file.as_ref().map(|s| s.contains(&p.bare))), error)
            })
            .collect();
        let best = ssh_check::best(&states.iter().map(|(s, _)| *s).collect::<Vec<_>>()).and_then(|i| Some((*candidates.get(i)?, states.get(i)?)));
        if let Some(((k, p), (best_state, best_error))) = best {
            device = *best_state;
            device_error = best_error.clone();
            device_key = Some(key_json(k, p));
            let direct = db::device_keys::effective_entries_for_tunnel(&state.db, t.id).await?.into_iter().find(|e| e.is_direct() && e.user_id == me.id && e.user_key_id == k.id);
            entry_accounts = direct.map(|e| e.account_ids());
        }
    }
    let step_up = t.require_step_up && !state.step_up.recent(me.id);
    let online = dk::online(&state, t.reverse_port);
    let reach = permissions::can_reach_device(Some(eff), !allowed.is_empty());
    let problems = ssh_check::problems(&ssh_check::Facts { gateway, reach, account_allowed, step_up, online, device });
    // 這把金鑰放上清單時那一列要選的帳號（null = 不用改）。/ The accounts its list entry should name (null = no change).
    let place = match (&device_key, &account_row) {
        (Some(_), Some(a)) if matches!(device, ssh_check::DeviceState::NotListed | ssh_check::DeviceState::NotOnDevice) => {
            ssh_check::place_accounts(entry_accounts.as_ref().map(|o| o.as_deref()), a.id).map(|ids| json!(ids))
        }
        _ => None,
    };
    let registered = keys.iter().filter(|k| !k.expired()).count();
    Ok(Json(json!({
        "ready": problems.is_empty(),
        "problems": problems,
        "tunnel": { "id": t.id, "name": t.host_friendly_name, "online": online, "require_step_up": t.require_step_up },
        "account": { "username": account, "id": account_row.as_ref().map(|a| a.id), "allowed": account_allowed },
        "gateway": gateway,
        "matched": mine.iter().map(|(k, p)| key_json(k, p)).collect::<Vec<_>>(),
        "registered": registered,
        "device": {
            "state": device,
            "key": device_key,
            "error": device_error,
            "listed_accounts": entry_accounts.flatten(),
            "file_read_at": file_read_at,
            "place_accounts": place,
        },
        "step_up": { "required": t.require_step_up, "confirmed": t.require_step_up && !step_up, "window_secs": crate::step_up::WINDOW.as_secs() },
        "reach": reach,
    })))
}

#[utoipa::path(get, path = "/api/reverse/user/keys/devices", tag = "Device Keys", security(("bearer" = [])), responses((status = 200, body = Vec<super::schemas::KeyDevice>)))]
async fn my_devices(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    // BTreeMap：金鑰依 id 排，裝置依名稱排，輸出才是固定的。/ Ordered maps so the output is deterministic.
    let mine: BTreeMap<i64, String> = db::keys::user_keys(&state.db, me.id).await?.into_iter().filter_map(|k| parse_public_key(&k.key).map(|p| (k.id, p.bare))).collect();
    // (隧道, 金鑰) → 這把金鑰在那台裝置上的每一列（直接 + 群組授予）。/ (tunnel, key) → its entries there.
    let entries = db::device_keys::effective_entries_for_user(&state.db, me.id).await?;
    let mut in_list: HashMap<(i64, i64), Vec<&db::device_keys::Entry>> = HashMap::new();
    for e in &entries {
        in_list.entry((e.tunnel_id, e.user_key_id)).or_default().push(e);
    }
    let my_groups = db::groups::tunnel_group_of(&state.db, me.id).await?;
    let (my_shares, _) = db::sharing::permission_context(&state.db, me.id).await?;
    let mut tunnels = db::tunnels::visible_to(&state.db, me.id).await?;
    tunnels.sort_by(|a, b| a.host_friendly_name.to_lowercase().cmp(&b.host_friendly_name.to_lowercase()).then(a.id.cmp(&b.id)));
    let mut out = Vec::new();
    for t in tunnels {
        let Some(eff) = permissions::effective(me.id, t.user_id, my_shares.get(&t.id).map(String::as_str)) else { continue };
        let allowed = permissions::allowed_usernames(&state.db, me.id, &t).await?;
        let accounts: Vec<String> = allowed.iter().map(|u| u.username.clone()).collect();
        let account_list: Vec<Value> = allowed.iter().map(|u| json!({ "id": u.id, "username": u.username })).collect();
        let has_entries = in_list.keys().any(|(tid, _)| *tid == t.id);
        let snap = if has_entries { Some(snapshot(&state, &t).await?) } else { None };
        let keys: Vec<Value> = mine
            .iter()
            .filter_map(|(kid, bare)| in_list.get(&(t.id, *kid)).map(|list| (kid, bare, list)))
            .map(|(kid, bare, list)| {
                let direct = list.iter().find(|e| e.is_direct());
                json!({
                    "user_key_id": kid,
                    "accounts": direct.and_then(|d| d.account_ids()),
                    "direct": direct.is_some(),
                    "groups": group_sources(list),
                    "targets": snap.as_ref().map(|s| s.targets(bare)).unwrap_or_default(),
                })
            })
            .collect();
        out.push(json!({
            "tunnel_id": t.id,
            "host_friendly_name": t.host_friendly_name,
            "group_id": my_groups.get(&t.id),
            "online": dk::online(&state, t.reverse_port),
            "role": eff.label(),
            "accounts": accounts,
            "account_list": account_list,
            "keys": keys,
        }));
    }
    Ok(Json(Value::Array(out)))
}

/// 建立隧道時的 `key_list`：`"mine"` = 清單從我所有的金鑰開始；`"empty"`（預設）= 空清單。
pub fn key_list_choice(body: &Value) -> ApiResult<bool> {
    match body.get("key_list") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(s)) if s == "empty" => Ok(false),
        Some(Value::String(s)) if s == "mine" => Ok(true),
        Some(_) => Err(ApiError::field("key_list", "Must be \"mine\" or \"empty\".")),
    }
}

/// `key_list = "mine"`：把建立者的每一把金鑰放進新裝置的清單（之後新增的金鑰要自己勾）。
pub async fn seed_key_list(state: &AppState, tunnel_id: i64, user_id: i64) -> ApiResult<()> {
    for k in db::keys::user_keys(&state.db, user_id).await? {
        db::device_keys::add_entry(&state.db, tunnel_id, k.id, user_id, user_id, None).await?;
    }
    state.device_keys.kick(tunnel_id);
    Ok(())
}
