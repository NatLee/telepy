//! 多個 API 區域共用的型別：錯誤本文、狀態、使用者參照、IP 位置、二階段驗證證明等。
//! Types several API areas share: error bodies, status, user references, IP geo, two-factor proof.

use super::*;

#[derive(ToSchema)]
#[schema(description = "Error body: custom views use {error}, DRF-style views use {detail}; field validation errors are {field: [message]}")]
pub struct ErrorBody {
    pub error: Option<String>,
    pub detail: Option<String>,
    /// Which error it is, for programs; only some have one (`cannot_keep`, `reauth_required`, `token_scope`, …)
    #[schema(example = "cannot_keep")]
    pub code: Option<String>,
}

#[derive(ToSchema)]
pub struct Status {
    pub status: String,
}

#[derive(ToSchema)]
#[schema(description = "Either the token pair, or — when the account has a passkey or an authenticator app — a two-factor challenge to finish with POST /api/auth/mfa/verify")]
pub struct LoginResponse {
    pub refresh_token: Option<String>,
    pub access_token: Option<String>,
    pub mfa_required: Option<bool>,
    pub mfa_token: Option<String>,
    #[schema(example = json!(["passkey", "totp", "recovery_code"]))]
    pub methods: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct UserRef {
    pub id: i64,
    pub username: String,
}

/// 網頁終端機斷線後還留著 shell：從何時起、何時結束。/ A web terminal whose shell is kept after a drop: since when, until when.
#[derive(ToSchema)]
pub struct DetachedShell {
    #[schema(example = "2026-10-27T01:02:03.123456Z")]
    pub since: String,
    #[schema(example = "2026-10-27T01:07:03.123456Z")]
    pub ends_at: String,
}

/// IP 的位址範圍與（有離線 GeoIP 資料庫時的）國家 / 網路業者。/ Address scope plus country / network owner when a GeoIP database is installed.
#[derive(ToSchema)]
pub struct IpGeo {
    /// public / private / loopback / link_local / shared_nat / reserved —— 裝置是非 public 通常代表前面有 proxy 吃掉了真實來源。
    #[schema(example = "public")]
    pub scope: String,
    /// ISO 3166-1 alpha-2
    #[schema(example = "TW")]
    pub country: Option<String>,
    #[schema(example = "Chunghwa Telecom Co., Ltd.")]
    pub org: Option<String>,
    #[schema(example = 3462)]
    pub asn: Option<i64>,
    /// DB-IP / MaxMind（顯示出處用）。/ Data source, for attribution.
    pub source: Option<String>,
}

#[derive(ToSchema)]
pub struct UsernameEntry {
    pub id: i64,
    pub username: String,
    pub created_by: Option<String>,
    pub created_by_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct AvailableUser {
    pub id: i64,
    pub username: String,
    pub email: String,
    /// 帳號還能用嗎（被停用的也列出來，但標明）。/ Whether the account works (disabled ones are listed, marked).
    pub is_active: bool,
}

#[derive(ToSchema)]
pub struct SameMachineTunnel {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct AiUserRef {
    pub id: i64,
    pub username: Option<String>,
}

/// 能確認是本人的登入提供者。/ A sign-in provider that can confirm it's you.
#[derive(ToSchema)]
pub struct ConfirmingProvider {
    /// google: `POST /api/auth/google/confirm`; sso: `POST /api/auth/oidc/links/{id}/confirm`
    #[schema(example = "sso")]
    pub kind: String,
    /// sso: the provider's id
    pub id: Option<i64>,
    #[schema(example = "Okta")]
    pub name: String,
    /// google: the client ID its button takes
    pub client_id: Option<String>,
}

#[derive(ToSchema)]
#[schema(description = "Two-factor error: {error, code}; code is mfa_expired, mfa_invalid, mfa_locked, reauth_required (with methods), password_required or recent_sign_in_required (with providers), passkey_failed, passkey_unavailable or mfa_enrollment_required (with missing)")]
pub struct MfaError {
    pub error: String,
    #[schema(example = "reauth_required")]
    pub code: String,
    pub methods: Option<Vec<String>>,
    /// password_required, recent_sign_in_required: who can confirm it's you right now, without a new sign-in (empty: nobody)
    pub providers: Option<Vec<ConfirmingProvider>>,
    /// mfa_enrollment_required: the second factors the account must set up first (`totp`, `passkey`)
    pub missing: Option<Vec<String>>,
}

#[derive(ToSchema)]
#[schema(description = "A second-factor proof: {method: totp|recovery_code, code} or {method: passkey, challenge_id, credential}")]
pub struct MfaProof {
    #[schema(example = "totp")]
    pub method: String,
    pub code: Option<String>,
    pub challenge_id: Option<String>,
    /// PublicKeyCredential JSON from navigator.credentials.get()
    #[schema(value_type = Option<Object>)]
    pub credential: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct NamedRef {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct ApiCallSummary {
    pub calls_24h: i64,
    pub calls_7d: i64,
    /// Calls with a status of 400 or more in the last 7 days
    pub errors_7d: i64,
    pub last_call_at: Option<String>,
    pub last_status: Option<i64>,
}
