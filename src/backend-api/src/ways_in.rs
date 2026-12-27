//! 一個帳號現在能用哪些方式登入。規則：任何會拿掉登入方式的動作（刪 passkey、管理員重設兩步驟、解除單一登入連結、
//! 刪除或關掉單一登入提供者）都不能讓還在用的帳號一個方式都不剩。判斷是純函式（`WaysIn`），讀 DB 在 `of`。
//! Which ways an account can sign in with right now. The rule: nothing that takes a way in away (deleting a passkey,
//! an admin's two-step reset, unlinking single sign-on, deleting or switching off a provider) may leave an active
//! account with none. The decisions are pure (`WaysIn`); `of` reads the database.
//!
//! 第二因素（驗證器 app、復原碼）不是登入方式；passkey 是（免帳號登入）。Google 連結只在這台伺服器設了 Google 登入時才算，
//! 單一登入連結只在提供者開著時才算。
//! Second factors (authenticator app, recovery codes) are not ways in; a passkey is (passwordless sign-in). A Google
//! link only counts while this server has Google sign-in set up, an SSO link only while its provider is switched on.

use serde_json::{json, Value};

use crate::db::users::User;
use crate::state::AppState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsoWay {
    pub provider_id: i64,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaysIn {
    pub password: bool,
    pub passkeys: usize,
    /// 連了 Google 帳號，而且這台伺服器有 Google 登入。/ Linked to Google, and this server has Google sign-in.
    pub google: bool,
    pub sso: Vec<SsoWay>,
}

impl WaysIn {
    /// 開著的單一登入；關掉的誰都放不進來。/ The single sign-on providers that are on; one that is off lets nobody in.
    pub fn sso_on(&self) -> impl Iterator<Item = &SsoWay> {
        self.sso.iter().filter(|s| s.enabled)
    }

    fn usable_sso(&self, except: Option<i64>) -> usize {
        self.sso_on().filter(|s| Some(s.provider_id) != except).count()
    }

    /// 現在能用的方式有幾種（passkey 算一種）。/ How many ways in work right now (passkeys count as one).
    pub fn count(&self) -> usize {
        usize::from(self.password).saturating_add(usize::from(self.passkeys > 0)).saturating_add(usize::from(self.google)).saturating_add(self.usable_sso(None))
    }

    /// passkey 以外還有沒有路。/ Whether anything besides passkeys gets them in.
    pub fn beyond_passkeys(&self) -> bool {
        self.password || self.google || self.usable_sso(None) > 0
    }

    /// 刪掉一把 passkey 之後還進得來嗎。/ Still a way in after one passkey goes.
    pub fn after_removing_a_passkey(&self) -> bool {
        self.passkeys > 1 || self.beyond_passkeys()
    }

    /// 所有 passkey 都拿掉之後（管理員重設兩步驟）。/ After every passkey goes (an admin's two-step reset).
    pub fn after_removing_passkeys(&self) -> bool {
        self.beyond_passkeys()
    }

    /// 這個提供者不能用之後（解除連結、刪除或關掉提供者）。/ After this provider stops being a way in.
    pub fn after_losing_provider(&self, provider_id: i64) -> bool {
        self.password || self.passkeys > 0 || self.google || self.usable_sso(Some(provider_id)) > 0
    }

    pub fn json(&self) -> Value {
        json!({
            "password": self.password,
            "passkeys": self.passkeys,
            "google": self.google,
            "sso": self.sso_on().map(|s| json!({"id": s.provider_id, "name": s.name})).collect::<Vec<_>>(),
        })
    }
}

/// 讀這個帳號的登入方式。/ Read the account's ways in.
pub async fn of(state: &AppState, user: &User) -> sqlx::Result<WaysIn> {
    let passkeys = crate::db::mfa::passkeys_for_user(&state.db, user.id).await?.len();
    let google_linked = crate::db::users::social_for(&state.db, user.id, "google").await?.is_some();
    let sso: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT p.id, p.name, p.enabled FROM social_account s JOIN telepy_oidc_provider p ON s.provider = 'oidc:' || p.id WHERE s.user_id = ? ORDER BY p.id",
    )
    .bind(user.id)
    .fetch_all(&state.db.read)
    .await?;
    Ok(WaysIn {
        // 過期的臨時密碼登入不了，不算一條路。/ An expired temporary password signs nobody in: not a way in.
        password: crate::api::passwords::has_password(user) && !crate::api::passwords::temporary_expired(state, user.id).await?,
        passkeys,
        google: google_linked && state.config.google_client().is_some(),
        sso: sso.into_iter().map(|(provider_id, name, enabled)| SsoWay { provider_id, name, enabled }).collect(),
    })
}

/// 這個提供者一旦不能用，哪些還在用的帳號就一個方式都不剩（名字照字母排）。/ Active accounts left with no way in
/// once this provider stops working, by name.
pub async fn stranded_by_provider(state: &AppState, provider_id: i64) -> sqlx::Result<Vec<String>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT DISTINCT user_id FROM social_account WHERE provider = ?").bind(format!("oidc:{provider_id}")).fetch_all(&state.db.read).await?;
    let mut out = Vec::new();
    for id in ids {
        let Some(user) = crate::db::users::person_by_id(&state.db, id).await? else { continue };
        if !user.is_active {
            continue;
        }
        if !of(state, &user).await?.after_losing_provider(provider_id) {
            out.push(user.username);
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sso(id: i64, enabled: bool) -> SsoWay {
        SsoWay { provider_id: id, name: format!("p{id}"), enabled }
    }

    #[test]
    fn passkeys() {
        let only_one = WaysIn { passkeys: 1, ..Default::default() };
        assert!(!only_one.after_removing_a_passkey());
        assert!(!only_one.after_removing_passkeys());
        let two = WaysIn { passkeys: 2, ..Default::default() };
        assert!(two.after_removing_a_passkey());
        assert!(!two.after_removing_passkeys());
        let with_password = WaysIn { password: true, passkeys: 1, ..Default::default() };
        assert!(with_password.after_removing_passkeys());
        // 關掉的提供者不算路。/ A switched-off provider is no way in.
        let off = WaysIn { passkeys: 1, sso: vec![sso(3, false)], ..Default::default() };
        assert!(!off.after_removing_a_passkey());
        let on = WaysIn { passkeys: 1, sso: vec![sso(3, true)], ..Default::default() };
        assert!(on.after_removing_passkeys());
    }

    #[test]
    fn providers() {
        let only = WaysIn { sso: vec![sso(1, true)], ..Default::default() };
        assert!(!only.after_losing_provider(1));
        assert!(only.after_losing_provider(2));
        let two = WaysIn { sso: vec![sso(1, true), sso(2, true)], ..Default::default() };
        assert!(two.after_losing_provider(1));
        let other_off = WaysIn { sso: vec![sso(1, true), sso(2, false)], ..Default::default() };
        assert!(!other_off.after_losing_provider(1));
        assert!(WaysIn { google: true, sso: vec![sso(1, true)], ..Default::default() }.after_losing_provider(1));
        assert_eq!(WaysIn { password: true, passkeys: 3, google: true, sso: vec![sso(1, true), sso(2, false)] }.count(), 4);
    }
}
