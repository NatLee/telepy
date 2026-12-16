//! 密碼（`api::passwords`）：變更、重設連結、臨時密碼（建立使用者在 `users.rs`）。
//! Passwords (`api::passwords`): change, reset links, temporary passwords (creating users is in `users.rs`).

use super::*;

// ---------------------------------------------------------------- passwords (`api::passwords`)

#[derive(ToSchema)]
pub struct PasswordChangeRequest {
    /// Required when the account has a password; leave it out to set a first one on an account without
    pub current_password: Option<String>,
    #[schema(example = "a long passphrase")]
    pub new_password: String,
    /// Sign out every other browser (default true)
    pub sign_out_others: Option<bool>,
    /// Setting a first password on an account that has a second factor
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct PasswordChanged {
    pub changed: bool,
    /// How many other browsers were signed out
    pub signed_out: i64,
}

/// `{error, code}`; a rule failure adds `rule` (too_short / too_long / same_as_username / unchanged), `min`, `max`;
/// `password_managed_elsewhere` adds `kind` (scim / sso) and `provider`.
#[derive(ToSchema)]
pub struct PasswordError {
    pub error: String,
    #[schema(example = "password_rule")]
    pub code: String,
    #[schema(example = "too_short")]
    pub rule: Option<String>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    #[schema(example = "sso")]
    pub kind: Option<String>,
    pub provider: Option<String>,
}

#[derive(ToSchema)]
pub struct PasswordLinkToken {
    /// The part after `#` in the link
    pub token: String,
}

#[derive(ToSchema)]
pub struct PasswordLinkInfo {
    pub username: String,
    #[schema(example = "2026-12-11T09:00:00Z")]
    pub expires_at: String,
    #[schema(example = "reset")]
    pub purpose: String,
}

#[derive(ToSchema)]
pub struct PasswordLinkRedeem {
    pub token: String,
    pub password: String,
}

#[derive(ToSchema)]
pub struct PasswordLinkDone {
    pub username: String,
}

#[derive(ToSchema)]
pub struct PasswordLinkSummary {
    pub created_at: String,
    pub expires_at: String,
    /// Who sent it; null = the server command
    pub created_by: Option<String>,
}

#[derive(ToSchema)]
pub struct PasswordPendingState {
    /// A temporary password is waiting to be replaced
    pub password: bool,
    /// Two-step sign-in has to be set up again
    pub factor: bool,
    /// Until when the temporary password signs in (7 days after it was set); null without one
    pub expires_at: Option<String>,
    /// The temporary password ran out: set another one or send a reset link
    pub expired: bool,
}

#[derive(ToSchema)]
pub struct PasswordManagedBy {
    #[schema(example = "scim")]
    pub kind: String,
    pub provider: String,
}

#[derive(ToSchema)]
pub struct UserPasswordState {
    pub has_password: bool,
    pub second_factor: bool,
    pub managed_by: Option<PasswordManagedBy>,
    pub link: Option<PasswordLinkSummary>,
    pub pending: PasswordPendingState,
}

#[derive(ToSchema)]
pub struct PasswordLinkRequest {
    /// Seconds, 3600–604800 (default 259200 = 3 days)
    pub expires_in: Option<i64>,
    /// Sign the person out of every browser now (default true)
    pub sign_out: Option<bool>,
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct PasswordLinkCreated {
    /// Shown once
    pub token: String,
    #[schema(example = "/account-setup#3q2-7…")]
    pub path: String,
    /// The full link when the server knows its public address
    pub url: Option<String>,
    pub expires_at: String,
    pub signed_out: i64,
}

#[derive(ToSchema)]
pub struct TemporaryPasswordRequest {
    pub password: String,
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct TemporaryPasswordSet {
    pub signed_out: i64,
    /// The account had two-step sign-in, which is now removed
    pub factors_removed: bool,
    /// Until when the temporary password signs in (7 days from now)
    pub expires_at: Option<String>,
}
