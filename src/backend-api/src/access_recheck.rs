//! 失去權限就結束進行中的 session：不只網頁終端機，每一種「使用中」都算——檔案管理、遠端瀏覽器、遠端桌面、
//! 網頁內 RustDesk、筆電經 gateway 的 ssh、看別人的終端機（MCP agent 的 session / 瀏覽器由 `crate::ai` 自己的規則收）。
//! 每筆「使用中」（[`crate::presence`]）用純函式 [`lost`] 判斷它的主人還有沒有那種 session 需要的權限，沒有就走
//! 即時 session 的結束路徑（[`crate::presence::Presence::end_because`]），所以每種 session 自己的收尾照跑：socket 以
//! 4009 關（原因 [`ENDED_BY`]）、gateway 丟掉 direct-tcpip 的橋、遠端桌面 / RustDesk 收掉、`*_close` 事件寫為什麼，
//! 本人收到 `SESSION-ENDED {reason, kind}`。
//! 觸發點：存取一變就 [`kick`]（取消分享、離開、分享到期、降權限、允許清單變小、帳號改名 / 刪除、暫時授權結束、
//! 帳號停用、斷線政策改成 never、功能權限寫入），加上每 10 秒的 [`run`] 接住其他的（群組變動、站台上限…）。
//!
//! Losing access ends live sessions of every kind, not only web terminals: files, remote browser, desktop, RustDesk,
//! laptop SSH through the gateway and terminal watchers (MCP agent sessions / browsers keep `crate::ai`'s own rule).
//! For each presence entry the pure [`lost`] decides whether its owner still has what that session needs; if not,
//! it is ended through the live-session path, so each kind's own teardown runs (4009 with [`ENDED_BY`], the gateway
//! drops the bridge, desktop / RustDesk stop, the close event says why) and the person gets `SESSION-ENDED`.
//! Triggers: [`kick`] right after every access change, plus the 10 s [`run`] loop for the rest.

use crate::util::JsonAt;
use std::collections::{HashMap, HashSet};

use serde_json::json;

use crate::access_change::{self, Actor, Ask, Change, Stopped};
use crate::db;
use crate::error::ApiResult;
use crate::features::{Feature, Policy as FeaturePolicy};
use crate::permissions::{self, Effective, Permission};
use crate::presence::{Ending, Kind};
use crate::state::AppState;
use crate::terminal_detach::{grace_for, Decider};
use crate::util::plural;
use crate::webhooks::{self, Event};

/// 誰結束的（`SESSION-ENDED.by`、socket 的 4009 原因）。/ Who ended it (`SESSION-ENDED.by`, the 4009 reason).
pub const ENDED_BY: &str = "Telepy (access changed)";

/// 一個進行中的 session，判斷要用的部分。/ The parts of a live session the decision needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionView<'a> {
    pub kind: Kind,
    pub user_id: i64,
    /// 登入的裝置帳號（終端機 / 檔案 / 遠端瀏覽器 / 遠端桌面 / RustDesk 的跳板帳號）。/ The device account it runs as.
    pub account: Option<&'a str>,
    /// 區網主機的終端機（另外要 `network`）。/ A LAN-host terminal (also needs `network`).
    pub lan: bool,
    /// 斷線保留中的終端機。/ A detached web terminal.
    pub detached: bool,
    /// 看別人的終端機時，被看的那個人。/ For a watcher: whose shell.
    pub watched_user: Option<i64>,
    /// 筆電的 ssh：登入時用的個人金鑰現在不在了（None = 還在，或這種 session 不是用金鑰登入的）。
    /// Laptop SSH: the personal key that signed it in is gone now (None = still there, or a kind no key signs in).
    pub key_gone: Option<KeyGone>,
}

/// 登入時用的個人金鑰怎麼不在了。/ How the personal key that signed a session in went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyGone {
    /// 在 Telepy 被刪掉（或換成另一把、帳號沒了）。/ Deleted in Telepy (or replaced by another, or its account is gone).
    Removed,
    /// 到期了。/ Its time ran out.
    Expired,
}

impl KeyGone {
    /// 寫進事件、告訴本人的那句。/ The sentence for the log and for the person.
    pub fn why(self) -> &'static str {
        match self {
            Self::Removed => "the SSH key it signed in with was deleted",
            Self::Expired => "the SSH key it signed in with has expired",
        }
    }
}

/// 這把金鑰（`類型 base64`）現在還是不是這個人沒到期的個人金鑰；不是的話是哪一種。gateway 開通道前、以及重新檢查
/// 進行中的 session 時問的是同一個問題。
/// Whether this key (`type base64`) is still an unexpired personal key of this person, and if not, which way it went.
/// The gateway asks it before it opens a channel, the recheck of live sessions asks the same.
pub async fn key_gone(pool: &db::Db, user_id: i64, bare: &str) -> sqlx::Result<Option<KeyGone>> {
    let like = db::tunnels::key_pattern(bare);
    if db::keys::user_key_owner_by_prefix(pool, &like).await? == Some(user_id) {
        return Ok(None);
    }
    Ok(Some(if db::keys::expired_user_key_by_prefix(pool, &like).await?.is_some() { KeyGone::Expired } else { KeyGone::Removed }))
}

/// 這個人現在對這條隧道還有什麼（[`recheck`] 從資料庫讀出來）。/ What the person has on the tunnel, as of now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessNow {
    /// 帳號還啟用著。/ The account is still active.
    pub active: bool,
    pub is_superuser: bool,
    /// 對隧道的有效權限（None = 看不到了：沒分享、隧道不見了）。/ Effective permission (None = no longer visible).
    pub eff: Option<Effective>,
    /// 現在能用的裝置帳號。/ The device accounts they may use now.
    pub accounts: Vec<String>,
    /// 被關掉的功能。/ Features turned off for them.
    pub features_off: Vec<Feature>,
    /// 斷線保留中的終端機現在的保留時間（[`crate::terminal_detach::effective`]；連著的不看）。
    /// The grace as of now, for a detached terminal (unused otherwise).
    pub grace: (u64, Decider),
}

/// 一個 session 為什麼不能再開著。/ Why a session may not stay open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// 帳號被停用。/ The account was disabled.
    Account,
    /// 這種 session 需要的功能被關掉了。/ The feature this kind of session needs was turned off.
    Feature(Feature),
    /// 分享被收回（或隧道不見了）。/ The share ended (or the tunnel is gone).
    Tunnel,
    /// 登入帳號被拿掉了（允許清單變小、權限降低、帳號被刪 / 改名）；筆電 ssh = 一個允許帳號都沒有了。
    /// The login account was taken away; for laptop SSH: no allowed account left.
    Login,
    /// 看終端機：不再是這條隧道的 owner / ADMIN（也不是管理員）。/ A watcher no longer manages the tunnel.
    NotManager,
    /// 斷線中，而隧道政策（`never`）或站台現在說「斷線就結束」。/ Detached, and the tunnel or the site now says "end at once".
    DetachOff,
    /// 筆電的 ssh：登入時用的個人金鑰被刪掉 / 到期了。刪金鑰是筆電不見時做的事：只擋之後的登入，那台筆電手上開著的
    /// 就會一直開著。
    /// Laptop SSH: the personal key that signed it in was deleted / has expired. Deleting a key is what one does when
    /// a laptop is lost: were only later sign-ins refused, what that laptop has open would stay open.
    Key(KeyGone),
}

impl Lost {
    /// `SESSION-ENDED.reason`。/ The `SESSION-ENDED` reason.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account_disabled",
            Self::Feature(_) => "feature_disabled",
            Self::Tunnel | Self::NotManager => "access_removed",
            Self::Login => "login_removed",
            Self::DetachOff => "detach_off",
            Self::Key(KeyGone::Removed) => "key_removed",
            Self::Key(KeyGone::Expired) => "key_expired",
        }
    }

    /// 寫進結束事件的那句。/ The sentence for the close event.
    pub fn why(self) -> String {
        match self {
            Self::Account => "the account was disabled".into(),
            Self::Feature(f) => format!("{} was turned off for this account", f.label()),
            Self::Tunnel => "access to the tunnel was removed".into(),
            Self::Login => "the login account is no longer allowed".into(),
            Self::NotManager => "they no longer manage this tunnel".into(),
            Self::DetachOff => "this tunnel no longer keeps disconnected shells".into(),
            Self::Key(gone) => gone.why().into(),
        }
    }
}

/// 純函式：這個 session 還能不能開著。帳號 → 功能 → 各種 session 自己要的權限：
/// - 終端機 / 檔案 / 遠端瀏覽器 / 遠端桌面 / RustDesk：VIEW + 登入的帳號還在允許清單裡；
/// - 筆電經 gateway 的 ssh：登入時用的個人金鑰還在，加上 gateway 放行的同一條規則（[`permissions::can_reach_device`]）；
/// - 看終端機：還是這條隧道的 owner / ADMIN 或管理員（[`crate::terminal_watch::may_watch`]）；
/// - 斷線保留中的終端機另外看保留時間：只有隧道政策或站台說「立刻結束」才收（使用者自己後來改成 0 不影響）；
/// - MCP agent：不在這裡判斷（`crate::ai` 的 reaper 有自己的規則，含 OAuth 授權）。
///
/// Pure: may the session stay? Account → feature → what each kind needs (VIEW + its account still allowed; laptop
/// SSH = the key that signed it in is still there, then the gateway's own admission rule; watchers = still owner / ADMIN / superuser; detached terminals also check
/// the grace). MCP agent sessions are left to `crate::ai`.
pub fn lost(s: &SessionView<'_>, a: &AccessNow) -> Option<Lost> {
    if s.kind == Kind::Ai {
        return None;
    }
    if !a.active {
        return Some(Lost::Account);
    }
    if let Some(f) = Feature::needed_by(s.kind, s.lan).into_iter().find(|f| a.features_off.contains(f)) {
        return Some(Lost::Feature(f));
    }
    match s.kind {
        Kind::Watch => {
            if a.eff.is_none() && !a.is_superuser {
                return Some(Lost::Tunnel);
            }
            if !crate::terminal_watch::may_watch(a.eff, a.is_superuser, s.user_id, s.watched_user.unwrap_or(0)) {
                return Some(Lost::NotManager);
            }
            None
        }
        Kind::Ssh => {
            if let Some(gone) = s.key_gone {
                return Some(Lost::Key(gone));
            }
            if a.eff.is_none() {
                return Some(Lost::Tunnel);
            }
            (!permissions::can_reach_device(a.eff, !a.accounts.is_empty())).then_some(Lost::Login)
        }
        _ => {
            if !a.eff.is_some_and(|e| e.satisfies(Permission::View)) {
                return Some(Lost::Tunnel);
            }
            // 沒記帳號的（不該發生）只看隧道。/ No account recorded (should not happen): the tunnel check only.
            if s.account.is_some_and(|acc| !a.accounts.iter().any(|x| x == acc)) {
                return Some(Lost::Login);
            }
            if s.kind == Kind::Terminal && s.detached && a.grace.0 == 0 && a.grace.1 != Decider::User {
                return Some(Lost::DetachOff);
            }
            None
        }
    }
}

/// 純函式：只看一條隧道 / 一個人時，這筆在不在範圍內。/ Pure: is the entry within the (tunnel, user) scope?
pub fn in_scope(tunnel_id: Option<i64>, user_id: Option<i64>, entry_tunnel: i64, entry_user: i64) -> bool {
    tunnel_id.is_none_or(|t| t == entry_tunnel) && user_id.is_none_or(|u| u == entry_user)
}

/// 這個人對這條隧道現在的存取（讀不到 = None：寧可留著，下一輪再看）。/ The access as of now (None on a read error).
async fn access_now(state: &AppState, policy: Option<&FeaturePolicy>, user_id: i64, tunnel_id: i64) -> Option<AccessNow> {
    let gone = |active: bool, is_superuser: bool| AccessNow { active, is_superuser, eff: None, accounts: vec![], features_off: vec![], grace: (0, Decider::User) };
    let Some(user) = db::users::by_id(&state.db, user_id).await.ok()?.filter(|u| u.is_active) else {
        return Some(gone(false, false));
    };
    let features_off: Vec<Feature> = match policy {
        Some(p) => Feature::ALL.into_iter().filter(|f| !p.allowed(&user, *f)).collect(),
        None => vec![],
    };
    let Some(tunnel) = db::tunnels::by_id(&state.db, tunnel_id).await.ok()? else {
        return Some(AccessNow { features_off, ..gone(true, user.is_superuser) });
    };
    let eff = permissions::effective_for(&state.db, user.id, &tunnel).await.ok()?;
    let accounts = permissions::allowed_usernames(&state.db, user.id, &tunnel).await.ok()?.into_iter().map(|u| u.username).collect();
    Some(AccessNow { active: true, is_superuser: user.is_superuser, eff, accounts, features_off, grace: (1, Decider::User) })
}

/// 結束了什麼（[`recheck`] 的回報）。/ What a recheck ended.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Ended {
    /// 網頁 / 筆電的 session（含斷線保留中的終端機）。/ Web / laptop sessions, detached terminals included.
    pub sessions: usize,
    /// MCP agent 的 session 與瀏覽器。/ MCP agent sessions and browsers.
    pub agent_sessions: usize,
}

/// 重新檢查進行中的 session（可只看一條隧道或一個人），失去存取的就結束。`by` = 誰結束的（[`ENDED_BY`]，
/// 功能權限寫入時是那位管理員）。
/// Re-check live sessions (optionally one tunnel or one person) and end the ones whose access is gone. `by` = who
/// ended them ([`ENDED_BY`], or the admin who changed a feature).
pub async fn recheck(state: &AppState, tunnel_id: Option<i64>, user_id: Option<i64>, by: &str) -> Ended {
    let entries: Vec<_> = state.presence.all().into_iter().filter(|e| in_scope(tunnel_id, user_id, e.tunnel_id, e.user_id)).collect();
    let mut out = Ended::default();
    if !entries.is_empty() {
        out.sessions = recheck_entries(state, entries, by).await;
    }
    // session 先結束（各自說了原因），再關掉不能再當那個人的 gateway 連線：上面沒有任何 session 的也關。
    // Sessions end first (each with its reason), then the gateway connections that may no longer be that person are
    // closed, those with nothing on them included.
    // 只看一條通道的檢查不必做：一條連線還能不能當那個人，看的是金鑰、帳號、功能，跟哪一條通道無關。
    // Not for a look at one tunnel: whether a connection may still be that person is about the key, the account and
    // the feature, never about a tunnel.
    if tunnel_id.is_none() {
        state.gateway.cut_persons_gone(user_id).await;
    }
    out.agent_sessions = crate::ai::recheck(state, tunnel_id, user_id).await;
    out
}

async fn recheck_entries(state: &AppState, entries: Vec<crate::presence::Entry>, by: &str) -> usize {
    let shells: HashMap<u64, crate::terminal_detach::ShellRef> = state.shells.list().into_iter().map(|s| (s.presence_id, s)).collect();
    // agent 開的遠端瀏覽器也是一筆「使用中」，但歸 `crate::ai` 管。/ Agent browsers have presence too, but `crate::ai` owns them.
    let agent_browsers: HashSet<u64> = state.ai.browsers.list().iter().map(|b| b.presence_id()).collect();
    let policy = state.features.policy().await.ok();
    let mut cache: HashMap<(i64, i64), Option<AccessNow>> = HashMap::new();
    // 同一把金鑰登入的幾個 session 只問一次（讀不到 = 當作還在，下一輪再看）。
    // Sessions signed in with one key ask once (unreadable = taken as still there, the next pass looks again).
    let mut keys: HashMap<(i64, String), Option<KeyGone>> = HashMap::new();
    let mut ended: usize = 0;
    for e in entries {
        if e.kind == Kind::Ai || agent_browsers.contains(&e.id) {
            continue;
        }
        let shell = shells.get(&e.id);
        let key_gone = match e.key.as_ref().filter(|_| e.kind == Kind::Ssh) {
            Some(key) => match keys.get(&(e.user_id, key.clone())) {
                Some(known) => *known,
                None => {
                    let gone = key_gone(&state.db, e.user_id, key).await.ok().flatten();
                    keys.insert((e.user_id, key.clone()), gone);
                    gone
                }
            },
            None => None,
        };
        let view = SessionView {
            kind: e.kind,
            user_id: e.user_id,
            account: shell.map(|s| s.account.as_str()).or(e.account.as_deref()),
            lan: shell.is_some_and(|s| s.lan_host.is_some()),
            detached: e.detached.is_some() || shell.is_some_and(|s| s.detached),
            watched_user: e.watching.as_ref().map(|w| w.user_id),
            key_gone,
        };
        let key = (e.user_id, e.tunnel_id);
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(key) {
            slot.insert(access_now(state, policy.as_deref(), e.user_id, e.tunnel_id).await);
        }
        let Some(Some(mut access)) = cache.get(&key).cloned() else { continue };
        if view.kind == Kind::Terminal && view.detached && access.active {
            access.grace = grace_for(state, e.user_id, e.tunnel_id).await;
        }
        let Some(why) = lost(&view, &access) else { continue };
        if state.presence.end_because(e.id, by, &why.why()) != Ending::Now {
            continue;
        }
        ended = ended.saturating_add(1);
        let kind = e.kind.as_str();
        tracing::info!(session = e.id, kind, user_id = e.user_id, tunnel_id = e.tunnel_id, reason = why.as_str(), "live session ended: access changed");
        let mut msg = json!({ "action": "SESSION-ENDED", "tunnel_id": e.tunnel_id, "kind": kind, "by": by,
                              "reason": why.as_str(), "detached": view.detached,
                              "details": format!("Your {kind} session ended: {}", why.why()) });
        if let Lost::Feature(f) = why {
            msg.put("feature", json!(f.id()));
        }
        state.hub.notify_user(e.user_id, &msg);
    }
    ended
}

/// 停用一個帳號會切掉什麼（[`disable_preview`] 的預估、[`disable`] 的實際結果）。
/// What disabling an account cuts: the preview's estimate and, after [`disable`], what was done.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DisableImpact {
    /// 撤銷的網頁登入（每個瀏覽器一個；開著的頁面以 4010 關掉）。/ Web sign-ins revoked (open pages close with 4010).
    pub web_sessions: usize,
    /// 結束的進行中 session（終端機含斷線保留中的、檔案、瀏覽器、桌面、RustDesk、筆電 ssh、看終端機）。
    /// Live sessions ended (terminals incl. detached, files, browser, desktop, RustDesk, laptop SSH, watching).
    pub live_sessions: usize,
    /// 關掉的 MCP agent session 與瀏覽器。/ MCP agent sessions and browsers closed.
    pub agent_sessions: usize,
    /// 暫停的個人 API token（還在清單上，重新啟用帳號就恢復）。/ Personal API tokens suspended (kept; back on re-enable).
    pub api_tokens: usize,
    /// 暫停的已連接 app（OAuth 授權，同上）。/ Connected apps (OAuth grants) suspended, likewise.
    pub connected_apps: usize,
    /// Telepy 替他裝在裝置上的金鑰（會被移除；離線的裝置等它回來）。/ Keys Telepy installed for them on devices.
    pub device_keys: DeviceKeyImpact,
    /// 他在別人通道上建的通道 token（撤銷，重新啟用也不會回來）。/ Tunnel tokens they made on others' tunnels (revoked for good).
    pub machine_tokens: usize,
}

/// 停用帳號時要從裝置拿掉的金鑰：幾台裝置（其中幾台離線、上線後才移除）、幾個帳號。手動加的不算（Telepy 不碰）。
/// The keys disabling takes off devices: how many devices (how many of them offline, cleaned when they reconnect)
/// and login accounts. Lines added by hand are not counted (Telepy never touches them).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DeviceKeyImpact {
    pub devices: usize,
    pub accounts: usize,
    pub offline_devices: usize,
}

impl DeviceKeyImpact {
    /// 純函式：(隧道, 帳號) 列 + 哪些隧道在線 → 數字。/ Pure: (tunnel, account) rows + which tunnels are online.
    pub fn count(rows: &[(i64, String)], online: &HashSet<i64>) -> Self {
        let devices: HashSet<i64> = rows.iter().map(|(t, _)| *t).collect();
        let accounts: HashSet<(i64, &str)> = rows.iter().map(|(t, a)| (*t, a.as_str())).collect();
        DeviceKeyImpact { devices: devices.len(), accounts: accounts.len(), offline_devices: devices.iter().filter(|t| !online.contains(t)).count() }
    }
}

/// 這個人的金鑰被 Telepy 裝在哪些裝置上。/ Where Telepy installed this person's keys.
async fn device_key_impact(state: &AppState, user_id: i64) -> sqlx::Result<DeviceKeyImpact> {
    let rows = db::device_keys::installed_accounts_of_user(&state.db, user_id).await?;
    let mut online = HashSet::new();
    for t in rows.iter().map(|(t, _)| *t).collect::<HashSet<_>>() {
        if let Some(tunnel) = db::tunnels::by_id(&state.db, t).await? {
            if crate::device_keys::online(state, tunnel.reverse_port) {
                online.insert(t);
            }
        }
    }
    Ok(DeviceKeyImpact::count(&rows, &online))
}

/// 帳號停用 / 重新啟用：馬上同步他的金鑰在的每台裝置（在線的幾秒內就清掉或裝回，離線的等 15 秒一輪的檢查）。
/// An account was disabled or enabled again: sync every device holding (or listing) their keys right away.
pub async fn kick_device_keys(state: &AppState, user_id: i64) -> sqlx::Result<()> {
    let mut tunnels: HashSet<i64> = db::device_keys::effective_entries_for_user(&state.db, user_id).await?.into_iter().map(|e| e.tunnel_id).collect();
    tunnels.extend(db::device_keys::installed_accounts_of_user(&state.db, user_id).await?.into_iter().map(|(t, _)| t));
    state.device_keys.kick_many(tunnels);
    Ok(())
}

impl DisableImpact {
    pub fn json(&self) -> serde_json::Value {
        json!({
            "web_sessions": self.web_sessions,
            "live_sessions": self.live_sessions,
            "agent_sessions": self.agent_sessions,
            "api_tokens": self.api_tokens,
            "connected_apps": self.connected_apps,
            "device_keys": {
                "devices": self.device_keys.devices,
                "accounts": self.device_keys.accounts,
                "offline_devices": self.device_keys.offline_devices,
            },
            "machine_tokens": self.machine_tokens,
        })
    }

    /// 當場結束的，給紀錄用；一樣都沒有就是空的。暫停的 token 和 app 不在裡面（什麼都沒有結束），撤銷的通道 token 有自己的一行。
    /// What ended on the spot, for the log; empty when nothing did. Suspended tokens and apps are not in it (nothing of them ended), and a
    /// revoked tunnel token has a line of its own.
    fn ended(&self) -> String {
        let some = |n: usize, one: &str, many: &str| (n > 0).then(|| plural(n, one, many));
        let sessions: Vec<String> = [some(self.live_sessions, "live session", "live sessions"), some(self.agent_sessions, "agent session", "agent sessions")].into_iter().flatten().collect();
        let sessions = (!sessions.is_empty()).then(|| format!("{} ended", sessions.join(" and ")));
        let parts: Vec<String> = [some(self.web_sessions, "browser signed out", "browsers signed out"), sessions].into_iter().flatten().collect();
        if parts.is_empty() { String::new() } else { format!(": {}", parts.join(", ")) }
    }
}

/// 只數 token 與 app（停用時兩者都不撤銷，只是暫停）。/ Count tokens and apps (suspended, never revoked).
async fn suspended_counts(state: &AppState, user_id: i64) -> sqlx::Result<(usize, usize)> {
    let tokens = db::api_tokens::active_count(&state.db, user_id).await?.max(0) as usize;
    let apps = db::oauth::active_grants_for_user(&state.db, user_id).await?.len();
    Ok((tokens, apps))
}

/// 他在別人通道上建的、還有效的通道 token。/ Live tunnel tokens they made on tunnels they don't own.
async fn machine_tokens_made(state: &AppState, user_id: i64) -> sqlx::Result<usize> {
    let mut n: usize = 0;
    for k in db::api_tokens::live_machine_with_creator(&state.db, None).await?.into_iter().filter(|k| k.created_by == Some(user_id)) {
        if let Some(t) = k.machine_tunnel_id {
            if db::tunnels::by_id(&state.db, t).await?.is_some_and(|t| t.user_id != user_id) {
                n = n.saturating_add(1);
            }
        }
    }
    Ok(n)
}

/// 停用之前：會切掉多少（不改任何東西）。/ Before disabling: how much would be cut (changes nothing).
pub async fn disable_preview(state: &AppState, user_id: i64) -> sqlx::Result<DisableImpact> {
    let agent_browsers: HashSet<u64> = state.ai.browsers.list().iter().map(|b| b.presence_id()).collect();
    let mine: Vec<_> = state.presence.all().into_iter().filter(|e| e.user_id == user_id).collect();
    let live = mine.iter().filter(|e| e.kind != Kind::Ai && !agent_browsers.contains(&e.id)).count();
    let agents = state.ai.list().iter().filter(|s| s.user_id == user_id).count().saturating_add(state.ai.browsers.list().iter().filter(|b| b.user_id == user_id).count());
    let (api_tokens, connected_apps) = suspended_counts(state, user_id).await?;
    Ok(DisableImpact {
        web_sessions: db::web_sessions::active_for_user(&state.db, user_id).await?.len(),
        live_sessions: live,
        agent_sessions: agents,
        api_tokens,
        connected_apps,
        device_keys: device_key_impact(state, user_id).await?,
        machine_tokens: machine_tokens_made(state, user_id).await?,
    })
}

/// 停用一個帳號：他建的群組跟著暫停、在別人通道上建的通道 token 撤銷（`access_change::run`），撤銷所有網頁登入（原因
/// `disabled`：開著的頁面 4010、access token 立刻失效），結束他所有進行中的 session（原因 `account_disabled`）與 MCP agent
/// session。個人 API token 與已連接的 app 不撤銷：解析時就因帳號停用而拒絕，重新啟用帳號就回來。網頁登入不會回來（要重新登入）。
/// 本來就停用著的什麼都不做，回 None；最後一位管理員不停用（`Unfit::LastAdministrator`）。稽核日誌的那一行在這裡寫，所以管理員做的和公司帳號同步
/// 做的是同一種寫法。
/// Switches an account off: the groups they made pause with it and the tunnel tokens they made on others' tunnels are
/// revoked (`access_change::run`), every web sign-in is revoked (reason `disabled`: open pages get 4010, access tokens stop
/// at once), and every live session (reason `account_disabled`) and MCP agent session ends. API tokens and connected apps
/// are not revoked: they are refused while the account is disabled and come back when it is enabled again. Web sign-ins do
/// not come back. For an account that is already off nothing is done, and it returns None; the last administrator is never
/// switched off (`Unfit::LastAdministrator`). The audit log's line is written here, so it reads the same whether an
/// administrator did it or the company directory.
pub async fn disable(state: &AppState, by: Actor, user_id: i64) -> Result<Option<DisableImpact>, Stopped> {
    // 先數：停用之後的金鑰同步會把這些紀錄清掉。/ Counted first: the key sync that follows clears these rows.
    let device_keys = device_key_impact(state, user_id).await?;
    let done = access_change::run(state, Ask::new(by.clone(), vec![Change::Active { person: user_id, on: false }])).await?;
    let Some(name) = done.switched(user_id) else { return Ok(None) };
    let mut impact = DisableImpact { device_keys, machine_tokens: done.tokens_revoked, ..DisableImpact::default() };
    // 帳號已經停用了：後面有一步沒做成，那一行也要寫，說得出已經切掉的。
    // The account is off by now: should a later step fail, the line is written all the same and tells what was cut.
    let cut = cut_off(state, user_id, &mut impact).await;
    state.gateway.event("user_disabled", None, None, None, format!("{by} disabled {name}{}", impact.ended())).await;
    cut?;
    Ok(Some(impact))
}

/// 停用之後要結束的：登入、進行中的 session，和他在裝置上的金鑰。/ What ends once an account is off: sign-ins, live sessions, and their keys on devices.
async fn cut_off(state: &AppState, user_id: i64, impact: &mut DisableImpact) -> ApiResult<()> {
    impact.web_sessions = crate::auth::sessions::revoke_all(state, user_id, None, "disabled").await?;
    let ended = recheck(state, None, Some(user_id), ENDED_BY).await;
    (impact.live_sessions, impact.agent_sessions) = (ended.sessions, ended.agent_sessions);
    (impact.api_tokens, impact.connected_apps) = suspended_counts(state, user_id).await?;
    Ok(kick_device_keys(state, user_id).await?)
}

/// 啟用一個帳號：他建的群組又算數了，他的金鑰回到清單上的裝置。本來就啟用著的什麼都不做。
///
/// 自己註冊、還在等或被拒絕的帳號：直接啟用就是收下這筆申請，申請列一起結束（否則清單還說它在等；被拒絕的用過再停用，7 天清理會
/// 把整個帳號刪掉）。
///
/// Switches an account on: the groups they made count again and their keys go back onto the listed devices. For an account that
/// is already on nothing is done.
///
/// A sign-up that was still waiting, or declined: enabling it directly accepts it, so the request ends too (left behind, the
/// list kept saying it waits, and a declined one that was used and disabled again lost the whole account to the 7-day purge).
pub async fn enable(state: &AppState, by: Actor, user_id: i64) -> ApiResult<()> {
    let done = access_change::run(state, Ask::new(by.clone(), vec![Change::Active { person: user_id, on: true }])).await?;
    let Some(name) = done.switched(user_id) else { return Ok(()) };
    let asked = db::registrations::forget(&state.db, user_id).await;
    let (kind, sign_up) = match &asked {
        Ok(Some(status)) if status == "pending" => ("registration", ", whose sign-up was waiting for approval"),
        Ok(Some(_)) => ("registration", ", whose sign-up had been declined"),
        _ => ("user_enabled", ""),
    };
    state.gateway.event(kind, None, None, None, format!("{by} enabled {name}{sign_up}")).await;
    if asked?.is_some() {
        state.webhooks.emit(Event::new(webhooks::Kind::UserCreated).data(json!({ "user": name, "via": "registration", "by": by.name() })).link("/tunnels/admin/users"));
    }
    Ok(kick_device_keys(state, user_id).await?)
}

/// 存取剛變過：在背景馬上重新檢查（範圍內沒有任何 session 就什麼都不做）。
/// Access just changed: re-check in the background (nothing to do when nobody is connected).
pub fn kick(state: &AppState, tunnel_id: Option<i64>, user_id: Option<i64>) {
    if state.presence.all().is_empty() && state.ai.list().is_empty() && state.ai.browsers.list().is_empty() && state.gateway.person_conns() == 0 {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        recheck(&state, tunnel_id, user_id, ENDED_BY).await;
    });
}

/// 每 10 秒全部檢查一次，接住沒有馬上 kick 的變動（暫時授權到期、群組變動、站台上限改成 0…）。
/// Every 10 s, catch changes nobody kicked for (temporary grants ending, group changes, the site ceiling set to 0, …).
pub async fn run(state: AppState) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let entries = state.presence.all();
        if !entries.is_empty() {
            recheck_entries(&state, entries, ENDED_BY).await;
        }
        state.gateway.cut_persons_gone(None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_key_impact_counts_devices_accounts_and_offline_ones() {
        let rows = vec![(1, "pi".to_string()), (1, "root".to_string()), (2, "pi".to_string()), (3, "admin".to_string())];
        let online: HashSet<i64> = [1, 3].into_iter().collect();
        assert_eq!(DeviceKeyImpact::count(&rows, &online), DeviceKeyImpact { devices: 3, accounts: 4, offline_devices: 1 });
        assert_eq!(DeviceKeyImpact::count(&[], &online), DeviceKeyImpact::default());
    }

    #[test]
    fn the_log_tells_what_a_disabled_account_lost_on_the_spot() {
        for ((web_sessions, live_sessions, agent_sessions), want) in [
            ((0, 0, 0), ""),
            ((1, 0, 0), ": 1 browser signed out"),
            ((0, 2, 0), ": 2 live sessions ended"),
            ((0, 0, 1), ": 1 agent session ended"),
            ((2, 1, 0), ": 2 browsers signed out, 1 live session ended"),
            ((2, 2, 1), ": 2 browsers signed out, 2 live sessions and 1 agent session ended"),
        ] {
            assert_eq!(DisableImpact { web_sessions, live_sessions, agent_sessions, api_tokens: 3, ..DisableImpact::default() }.ended(), want);
        }
    }

    fn ok() -> AccessNow {
        AccessNow {
            active: true,
            is_superuser: false,
            eff: Some(Effective::Shared(Permission::View)),
            accounts: vec!["ubuntu".into()],
            features_off: vec![],
            grace: (300, Decider::User),
        }
    }

    fn view(kind: Kind, account: Option<&str>) -> SessionView<'_> {
        SessionView { kind, user_id: 7, account, lan: false, detached: false, watched_user: None, key_gone: None }
    }

    #[test]
    fn a_disabled_account_ends_everything_but_agent_sessions() {
        let off = AccessNow { active: false, ..ok() };
        for k in [Kind::Terminal, Kind::Files, Kind::Browser, Kind::Desktop, Kind::RustDesk, Kind::Ssh, Kind::Watch] {
            assert_eq!(lost(&view(k, Some("ubuntu")), &off), Some(Lost::Account), "{k:?}");
        }
        assert_eq!(lost(&view(Kind::Ai, None), &off), None, "agent sessions follow crate::ai");
        assert_eq!(Lost::Account.as_str(), "account_disabled");
    }

    #[test]
    fn account_bound_sessions_need_view_and_their_account() {
        for k in [Kind::Terminal, Kind::Files, Kind::Browser, Kind::Desktop, Kind::RustDesk] {
            assert_eq!(lost(&view(k, Some("ubuntu")), &ok()), None, "{k:?}");
            assert_eq!(lost(&view(k, Some("root")), &ok()), Some(Lost::Login), "{k:?}: the account left the allow-list");
            assert_eq!(lost(&view(k, Some("ubuntu")), &AccessNow { eff: None, accounts: vec![], ..ok() }), Some(Lost::Tunnel), "{k:?}: unshared");
        }
    }

    #[test]
    fn each_kind_needs_its_feature() {
        let no = |f: Feature| AccessNow { features_off: vec![f], ..ok() };
        assert_eq!(lost(&view(Kind::Files, Some("ubuntu")), &no(Feature::Files)), Some(Lost::Feature(Feature::Files)));
        assert_eq!(lost(&view(Kind::Files, Some("ubuntu")), &no(Feature::Terminal)), None, "another feature doesn't matter");
        assert_eq!(lost(&view(Kind::Browser, Some("ubuntu")), &no(Feature::RemoteBrowser)), Some(Lost::Feature(Feature::RemoteBrowser)));
        assert_eq!(lost(&view(Kind::Desktop, Some("ubuntu")), &no(Feature::RemoteDesktop)), Some(Lost::Feature(Feature::RemoteDesktop)));
        assert_eq!(lost(&view(Kind::RustDesk, Some("ubuntu")), &no(Feature::RemoteDesktop)), Some(Lost::Feature(Feature::RemoteDesktop)));
        assert_eq!(lost(&view(Kind::Ssh, None), &no(Feature::KeysPersonal)), Some(Lost::Feature(Feature::KeysPersonal)));
        let lan = SessionView { lan: true, ..view(Kind::Terminal, Some("ubuntu")) };
        assert_eq!(lost(&lan, &no(Feature::Network)), Some(Lost::Feature(Feature::Network)), "a LAN-host shell also needs network");
        assert_eq!(lost(&view(Kind::Terminal, Some("ubuntu")), &no(Feature::Network)), None);
        assert_eq!(Lost::Feature(Feature::Files).why(), format!("{} was turned off for this account", Feature::Files.label()));
    }

    #[test]
    fn laptop_ssh_follows_the_gateway_rule() {
        let ssh = view(Kind::Ssh, None);
        assert_eq!(lost(&ssh, &ok()), None, "a sharee with an account");
        assert_eq!(lost(&ssh, &AccessNow { accounts: vec![], ..ok() }), Some(Lost::Login), "status only now");
        assert_eq!(lost(&ssh, &AccessNow { eff: Some(Effective::Shared(Permission::Admin)), accounts: vec![], ..ok() }), None, "ADMIN without accounts");
        assert_eq!(lost(&ssh, &AccessNow { eff: Some(Effective::Owner), accounts: vec![], ..ok() }), None, "the owner");
        assert_eq!(lost(&ssh, &AccessNow { eff: None, accounts: vec![], ..ok() }), Some(Lost::Tunnel), "unshared");
    }

    /// 登入時用的金鑰不在了：筆電的 ssh 就斷，就算這個人對通道的權限一點沒變；說的是金鑰，不是權限。
    /// The key that signed it in is gone: the laptop ssh ends although nothing changed in the person's access to the
    /// tunnel, and the reason names the key, not the access.
    #[test]
    fn laptop_ssh_ends_with_the_key_that_signed_it_in() {
        // (金鑰怎麼沒的, 現在的存取, 判斷, 告訴本人的原因, 那一句)
        // (how the key went, the access as of now, the verdict, the reason told, the sentence)
        let owner = AccessNow { eff: Some(Effective::Owner), ..ok() };
        let cases = [
            (Some(KeyGone::Removed), ok(), Some(Lost::Key(KeyGone::Removed)), "key_removed", "the SSH key it signed in with was deleted"),
            (Some(KeyGone::Expired), ok(), Some(Lost::Key(KeyGone::Expired)), "key_expired", "the SSH key it signed in with has expired"),
            (Some(KeyGone::Removed), owner.clone(), Some(Lost::Key(KeyGone::Removed)), "key_removed", "the SSH key it signed in with was deleted"),
            (Some(KeyGone::Removed), AccessNow { eff: None, accounts: vec![], ..ok() }, Some(Lost::Key(KeyGone::Removed)), "key_removed", "the SSH key it signed in with was deleted"),
            (Some(KeyGone::Removed), AccessNow { active: false, ..ok() }, Some(Lost::Account), "account_disabled", "the account was disabled"),
            (None, owner, None, "", ""),
        ];
        for (key_gone, access, want, reason, why) in cases {
            let got = lost(&SessionView { key_gone, ..view(Kind::Ssh, None) }, &access);
            assert_eq!(got, want, "{key_gone:?} {access:?}");
            assert_eq!(got.map(|l| (l.as_str(), l.why())), want.map(|_| (reason, why.to_string())), "{key_gone:?}");
        }
        // 別種 session 不是用金鑰登入的：不看。/ Other kinds are signed in by no key: not looked at.
        assert_eq!(lost(&SessionView { key_gone: Some(KeyGone::Removed), ..view(Kind::Terminal, Some("ubuntu")) }, &ok()), None);
    }

    #[test]
    fn watchers_must_still_manage_the_tunnel() {
        let w = SessionView { watched_user: Some(9), ..view(Kind::Watch, None) };
        let admin = AccessNow { eff: Some(Effective::Shared(Permission::Admin)), ..ok() };
        assert_eq!(lost(&w, &admin), None);
        assert_eq!(lost(&w, &AccessNow { eff: Some(Effective::Owner), ..ok() }), None);
        assert_eq!(lost(&w, &ok()), Some(Lost::NotManager), "lowered to VIEW");
        assert_eq!(lost(&w, &AccessNow { eff: None, ..ok() }), Some(Lost::Tunnel), "unshared");
        assert_eq!(lost(&w, &AccessNow { eff: None, is_superuser: true, ..ok() }), None, "superusers watch anything");
        assert_eq!(lost(&w, &AccessNow { features_off: vec![Feature::Terminal], ..admin }), Some(Lost::Feature(Feature::Terminal)));
        assert_eq!(Lost::NotManager.as_str(), "access_removed");
    }

    #[test]
    fn the_detach_policy_only_touches_detached_terminals() {
        let never = AccessNow { grace: (0, Decider::Tunnel), ..ok() };
        let t = view(Kind::Terminal, Some("ubuntu"));
        let detached = SessionView { detached: true, ..t.clone() };
        assert_eq!(lost(&t, &never), None, "an attached shell stays");
        assert_eq!(lost(&detached, &never), Some(Lost::DetachOff));
        assert_eq!(lost(&detached, &AccessNow { grace: (0, Decider::Site), ..ok() }), Some(Lost::DetachOff), "the site switched it off");
        assert_eq!(lost(&detached, &AccessNow { grace: (0, Decider::User), ..ok() }), None, "your own later choice keeps what is kept");
        assert_eq!(lost(&detached, &ok()), None);
        assert_eq!(lost(&SessionView { detached: true, ..view(Kind::Files, Some("ubuntu")) }, &never), None, "not a terminal");
        assert_eq!(Lost::DetachOff.as_str(), "detach_off");
    }

    #[test]
    fn order_account_then_feature_then_access() {
        let all_bad = AccessNow { active: false, eff: None, accounts: vec![], features_off: vec![Feature::Files], ..ok() };
        assert_eq!(lost(&view(Kind::Files, Some("ubuntu")), &all_bad), Some(Lost::Account));
        let no_feature_no_share = AccessNow { eff: None, accounts: vec![], features_off: vec![Feature::Files], ..ok() };
        assert_eq!(lost(&view(Kind::Files, Some("ubuntu")), &no_feature_no_share), Some(Lost::Feature(Feature::Files)));
    }

    #[test]
    fn scope() {
        assert!(in_scope(None, None, 1, 2));
        assert!(in_scope(Some(1), None, 1, 2));
        assert!(!in_scope(Some(3), None, 1, 2));
        assert!(in_scope(None, Some(2), 1, 2));
        assert!(!in_scope(Some(1), Some(5), 1, 2));
    }
}
